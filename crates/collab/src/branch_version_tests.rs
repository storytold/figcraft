//! The server's side of shared branch version histories: only clients that read them get them,
//! viewers can't change them, a version can't bring in ids from someone else's space, and they
//! survive a restart, from the saved state and from the journal.

use figcraft_doc::{Document, NodeId, NodeKind};

use crate::change::{Change, Json, Prop};
use crate::message::{Access, BranchReq, BranchVersionEvent, BranchVersionReq, ClientMsg, Hello, ServerMsg, SharedVersion};
use crate::{Client, Limits, Outgoing, Server};

fn doc() -> (Document, NodeId) {
    let mut d = Document::new("Shared");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 200.0).unwrap();
    (d, frame)
}

fn hello(name: &str) -> Hello {
    let ClientMsg::Hello(h) = Client::hello("f", "tok", name, "#3366FF") else { panic!("not a hello") };
    h
}

fn rect(id: NodeId, parent: NodeId) -> Change {
    Change::Create {
        id,
        kind: Json::of(&NodeKind::Rectangle).unwrap(),
        parent: Some(parent),
        position: "a0".into(),
        props: vec![(Prop::Name, Json::of("Card").unwrap()), (Prop::Width, Json::of(&50.0f64).unwrap())],
    }
}

fn version(id: &str, name: &str, diff: Vec<Change>) -> SharedVersion {
    SharedVersion { id: id.into(), name: name.into(), description: String::new(), time: 1_700_000_000, auto: false, diff }
}

fn save(branch: &str, v: SharedVersion) -> ClientMsg {
    ClientMsg::BranchVersion(Box::new(BranchVersionReq::Save { branch: branch.into(), base_rev: 0, version: v }))
}

/// A server with branch `b1` made by its first client, who is returned.
fn with_branch() -> (Server, u32, NodeId) {
    let (d, frame) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let (a, _) = server.join(hello("Ada")).unwrap();
    let create = BranchReq::Create { id: "b1".into(), name: "Explore".into(), time: 1, base_seq: 0, base_diff: Vec::new(), head_diff: Vec::new() };
    server.receive(a, ClientMsg::Branch(Box::new(create)));
    (server, a, frame)
}

fn history(outs: &[Outgoing], to: u32) -> Option<Vec<String>> {
    outs.iter().find_map(|o| match o {
        Outgoing::To(t, ServerMsg::BranchVersion(ev)) if *t == to => match ev.as_ref() {
            BranchVersionEvent::History { versions, .. } => Some(versions.iter().map(|v| v.name.clone()).collect()),
            _ => None,
        },
        _ => None,
    })
}

fn rejected(outs: &[Outgoing]) -> bool {
    matches!(outs, [Outgoing::To(_, ServerMsg::BranchVersion(ev))] if matches!(ev.as_ref(), BranchVersionEvent::Rejected { .. }))
}

#[test]
fn only_clients_that_read_branch_histories_get_them() {
    let (mut server, a, frame) = with_branch();
    let mine = NodeId((u64::from(a) << 32) | 5);
    let outs = server.receive(a, save("b1", version("v1", "First", vec![rect(mine, frame)])));
    assert!(
        outs.iter().any(
            |o| matches!(o, Outgoing::To(to, ServerMsg::BranchVersion(ev)) if *to == a && matches!(ev.as_ref(), BranchVersionEvent::Saved { .. }))
        )
    );
    // A client negotiating shared branches without branch histories gets only the branches.
    let (old, old_out) =
        server.join(Hello { client_version: format!("signals branches {}", crate::message::BRANCH_REVIEWS), ..hello("Old") }).unwrap();
    assert!(old_out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branches(_)) if *to == old)));
    assert!(!old_out.iter().any(|o| matches!(o, Outgoing::To(_, ServerMsg::BranchVersion(_)))));
    let outs = server.receive(a, save("b1", version("v2", "Second", Vec::new())));
    assert!(!outs.iter().any(|o| matches!(o, Outgoing::To(to, _) if *to == old)));
    // A newcomer that reads them gets the history after the branches.
    let (b, b_out) = server.join(hello("Bo")).unwrap();
    assert_eq!(history(&b_out, b), Some(vec!["First".to_string(), "Second".to_string()]));
}

#[test]
fn viewers_and_foreign_ids_cant_change_a_branch_history() {
    let (mut server, a, frame) = with_branch();
    let (viewer, _) = server.join_as(hello("Vi"), Access::View).unwrap();
    assert!(rejected(&server.receive(viewer, save("b1", version("v1", "Mine", Vec::new())))));
    // A layer in someone else's id space.
    let (b, _) = server.join(hello("Bo")).unwrap();
    let theirs = NodeId((u64::from(b) << 32) | 9);
    assert!(rejected(&server.receive(a, save("b1", version("v2", "Forged", vec![rect(theirs, frame)])))));
    assert!(rejected(&server.receive(a, save("nope", version("v3", "Lost", Vec::new())))));
    assert!(rejected(&server.receive(a, save("b1", version("../x", "Bad id", Vec::new())))));
    assert!(rejected(&server.receive(a, save("b1", version("v4", " \u{7} ", Vec::new())))));
    let (_, c_out) = server.join(hello("Cy")).unwrap();
    assert!(history(&c_out, server.peers().map(|p| p.client_id).max().unwrap()).is_some_and(|h| h.is_empty()));
}

#[test]
fn a_branch_history_survives_a_restart_from_state_and_from_the_journal() {
    let (mut server, a, frame) = with_branch();
    let snapshot = server.state().unwrap();
    server.journaling(true);
    let mine = NodeId((u64::from(a) << 32) | 5);
    server.receive(a, save("b1", version("v1", "First", vec![rect(mine, frame)])));
    server.receive(a, save("b1", version("v2", "Second", Vec::new())));
    let rename = BranchVersionReq::Rename { branch: "b1".into(), id: "v1".into(), name: "Reviewed".into(), description: "Looks right".into() };
    server.receive(a, ClientMsg::BranchVersion(Box::new(rename)));
    server.receive(a, ClientMsg::BranchVersion(Box::new(BranchVersionReq::Delete { branch: "b1".into(), id: "v2".into() })));
    let journal = server.take_journal();
    for mut restarted in [Server::restore(server.state().unwrap(), "tok", Limits::default()).unwrap(), {
        let mut s = Server::restore(snapshot.clone(), "tok", Limits::default()).unwrap();
        for j in journal.clone() {
            s.replay(j).unwrap();
        }
        s
    }] {
        let (b, outs) = restarted.join(hello("Bo")).unwrap();
        assert_eq!(history(&outs, b), Some(vec!["Reviewed".to_string()]));
        let state = restarted.state().unwrap();
        let v = &state.branch_versions[0].versions[0];
        assert_eq!(v.description, "Looks right");
        assert!(v.diff.iter().any(|c| matches!(c, Change::Create { id, .. } if *id == mine)), "the version keeps its layer");
    }
}

#[test]
fn a_version_made_from_an_older_base_is_sent_again() {
    let (mut server, a, _) = with_branch();
    let update = BranchReq::UpdateFromMain { id: "b1".into(), base_changes: Vec::new(), head_changes: Vec::new() };
    server.receive(a, ClientMsg::Branch(Box::new(update)));
    let outs = server.receive(a, save("b1", version("v1", "Stale", Vec::new())));
    assert!(matches!(
        outs.as_slice(),
        [Outgoing::To(_, ServerMsg::BranchVersion(ev))] if matches!(ev.as_ref(), BranchVersionEvent::Rejected { retry: true, .. })
    ));
    let (_, joined) = server.join(hello("Bo")).unwrap();
    let base_rev = joined
        .iter()
        .find_map(|o| match o {
            Outgoing::To(_, ServerMsg::BranchVersion(ev)) => match ev.as_ref() {
                BranchVersionEvent::History { base_rev, .. } => Some(*base_rev),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    let fresh = BranchVersionReq::Save { branch: "b1".into(), base_rev, version: version("v1", "Fresh", Vec::new()) };
    let outs = server.receive(a, ClientMsg::BranchVersion(Box::new(fresh)));
    assert!(!rejected(&outs), "made from the base the server holds");
}

/// A history message's parts for client `to`: each part's names, its withheld ids and `done`.
fn history_parts(outs: &[Outgoing], to: u32) -> Vec<(Vec<String>, Vec<String>, bool)> {
    outs.iter()
        .filter_map(|o| match o {
            Outgoing::To(t, ServerMsg::BranchVersion(ev)) if *t == to => match ev.as_ref() {
                BranchVersionEvent::History { versions, withheld, done, .. } => {
                    Some((versions.iter().map(|v| v.name.clone()).collect(), withheld.clone(), *done))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_version_at_the_size_limit_comes_back_whole_and_a_rename_cant_push_it_past() {
    let (d, _) = doc();
    let limits = Limits { max_message_bytes: 1_500, ..Limits::default() };
    let mut server = Server::new(d, "tok", limits);
    let (a, _) = server.join(hello("Ada")).unwrap();
    let create = BranchReq::Create { id: "b1".into(), name: "Explore".into(), time: 1, base_seq: 0, base_diff: Vec::new(), head_diff: Vec::new() };
    server.receive(a, ClientMsg::Branch(Box::new(create)));
    // The longest description a save takes: one character more is refused.
    let longest = (0..=2_000)
        .rev()
        .find(|n| {
            let v = SharedVersion { description: "d".repeat(*n), ..version(&format!("v{n}"), "Edge", Vec::new()) };
            !rejected(&server.receive(a, save("b1", v)))
        })
        .unwrap();
    assert!(longest < 2_000, "the limit, not the description's own cap, decides");
    let (b, outs) = server.join(hello("Bo")).unwrap();
    assert_eq!(history_parts(&outs, b), [(vec!["Edge".to_string()], Vec::new(), true)], "sent whole, not withheld");
    // Its metadata can't grow past what a history message carries.
    let rename = BranchVersionReq::Rename { branch: "b1".into(), id: format!("v{longest}"), name: "Edge!".into(), description: "d".repeat(longest) };
    assert!(rejected(&server.receive(a, ClientMsg::BranchVersion(Box::new(rename)))));
    let (c, outs) = server.join(hello("Cy")).unwrap();
    assert_eq!(history_parts(&outs, c), [(vec!["Edge".to_string()], Vec::new(), true)]);
}

#[test]
fn a_version_too_large_after_the_limit_was_lowered_is_named_not_left_out() {
    let (mut server, a, _) = with_branch();
    let big = "B".repeat(crate::message::MAX_SHARED_VERSION_NAME);
    let v = SharedVersion { description: "d".repeat(1_500), ..version("v1", &big, Vec::new()) };
    assert!(!rejected(&server.receive(a, save("b1", v))));
    server.receive(a, save("b1", version("v2", "Small", Vec::new())));
    let state = server.state().unwrap();
    // Lowered below the description, then below the name too.
    for limit in [1_000, 150] {
        let mut lowered = Server::restore(state.clone(), "tok", Limits { max_message_bytes: limit, ..Limits::default() }).unwrap();
        let (b, outs) = lowered.join(hello("Bo")).unwrap();
        for o in &outs {
            if let Outgoing::To(t, msg @ ServerMsg::BranchVersion(_)) = o
                && *t == b
            {
                let n = crate::message::encode(msg).unwrap().len();
                assert!(n <= limit, "a history message of {n} bytes over a limit of {limit}");
            }
        }
        let parts = history_parts(&outs, b);
        let names: Vec<String> = parts.iter().flat_map(|(n, ..)| n.clone()).collect();
        let withheld: Vec<String> = parts.iter().flat_map(|(_, w, _)| w.clone()).collect();
        assert_eq!(names.len(), 2, "every version the server keeps");
        assert!(!names[0].is_empty() && big.starts_with(&names[0]), "named, cut short at most");
        assert_eq!(names[1], "Small", "in order");
        assert_eq!(withheld, ["v1"]);
    }
}

#[test]
fn a_history_larger_than_one_message_is_sent_whole_in_parts() {
    let (d, _) = doc();
    let limits = Limits { max_message_bytes: 5_000, ..Limits::default() };
    let mut server = Server::new(d, "tok", limits);
    let (a, _) = server.join(hello("Ada")).unwrap();
    let create = BranchReq::Create { id: "b1".into(), name: "Explore".into(), time: 1, base_seq: 0, base_diff: Vec::new(), head_diff: Vec::new() };
    server.receive(a, ClientMsg::Branch(Box::new(create)));
    let names: Vec<String> = (0..4).map(|i| format!("V{i}")).collect();
    for n in &names {
        let v = SharedVersion { description: "d".repeat(1_500), ..version(n, n, Vec::new()) };
        assert!(!rejected(&server.receive(a, save("b1", v))));
    }
    let (b, outs) = server.join(hello("Bo")).unwrap();
    let parts: Vec<(Vec<String>, bool)> = outs
        .iter()
        .filter_map(|o| match o {
            Outgoing::To(t, ServerMsg::BranchVersion(ev)) if *t == b => match ev.as_ref() {
                BranchVersionEvent::History { versions, done, .. } => Some((versions.iter().map(|v| v.name.clone()).collect(), *done)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(parts.len() > 1, "more than one message");
    assert!(parts.iter().rev().skip(1).all(|(_, done)| !done) && parts.last().is_some_and(|(_, done)| *done));
    assert_eq!(parts.into_iter().flat_map(|(v, _)| v).collect::<Vec<_>>(), names, "every version, in order");
}
