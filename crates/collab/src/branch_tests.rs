//! Server-side shared branch sync: capability gating, access control, hostile input and id-space
//! validation, undo of deleted peer layers, aggregate wire-size caps, journal replay, state
//! restore, and concurrent edits.

use figcraft_doc::ids::STYLE_ID_PREFIX;
use figcraft_doc::{Document, NodeId, NodeKind, Style, StyleKind};

use crate::change::{Change, Entry, Json, Prop};
use crate::message::{Access, BranchEvent, BranchReq, BranchStatus, ClientMsg, Hello, MAX_SHARED_BRANCHES, ServerMsg, SharedBranch};
use crate::{Client, Journal, Limits, Outgoing, Server};

fn doc() -> (Document, NodeId, NodeId, NodeId) {
    let mut d = Document::new("Shared");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 200.0).unwrap();
    let rect = d.create(frame, NodeKind::Rectangle, "Rect", 10.0, 10.0, 40.0, 40.0).unwrap();
    (d, page, frame, rect)
}

fn hello(name: &str) -> Hello {
    let ClientMsg::Hello(h) = Client::hello("f", "tok", name, "#3366FF") else { panic!("not a hello") };
    h
}

fn join_as(server: &mut Server, h: Hello, access: Access) -> (u32, Vec<Outgoing>) {
    server.join_as(h, access).unwrap()
}

fn join_editor(server: &mut Server, name: &str) -> u32 {
    join_as(server, hello(name), Access::Edit).0
}

fn create_req(id: &str, name: &str, base_seq: u64, base_diff: Vec<Change>, head_diff: Vec<Change>) -> ClientMsg {
    ClientMsg::Branch(Box::new(BranchReq::Create { id: id.into(), name: name.into(), time: 1_700_000_000, base_seq, base_diff, head_diff }))
}

fn make_rect_change(id: NodeId, parent: NodeId, name: &str) -> Change {
    Change::Create {
        id,
        kind: Json::of(&NodeKind::Rectangle).unwrap(),
        parent: Some(parent),
        position: "a0".into(),
        props: vec![(Prop::Name, Json::of(name).unwrap()), (Prop::Width, Json::of(&50.0f64).unwrap()), (Prop::Height, Json::of(&50.0f64).unwrap())],
    }
}

fn put_style(id: String) -> Change {
    let style = Style {
        id: id.clone(),
        name: "Forged".into(),
        description: String::new(),
        kind: StyleKind::Paint { paints: Vec::new() },
        bound: Default::default(),
    };
    Change::Put { entry: Entry::Style(id), value: Json::of(&style).unwrap() }
}

fn is_rejected(outs: &[Outgoing], sender: u32) -> bool {
    matches!(
        outs,
        [Outgoing::To(to, ServerMsg::Branch(ev))] if *to == sender && matches!(ev.as_ref(), BranchEvent::Rejected { .. })
    )
}

#[test]
fn shared_branches_capability_gates_older_clients() {
    let (d, _, _, _) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    // Older client does not announce the `branches` capability.
    let (old_id, old_out) = join_as(&mut server, Hello { client_version: "0.15.0 signals".into(), ..hello("Old") }, Access::Edit);
    assert!(!old_out.iter().any(|o| matches!(o, Outgoing::To(_, ServerMsg::Branches(_)))));
    // Modern clients receive the initial branch list after Welcome.
    let (a_id, a_out) = join_as(&mut server, hello("Ada"), Access::Edit);
    assert!(a_out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branches(list)) if *to == a_id && list.is_empty())));
    let (b_id, _) = join_as(&mut server, hello("Bo"), Access::Edit);
    // Creating a branch broadcasts to branch-capable peers (including sender confirmation) and
    // never to older clients; `client` is stamped from `from`.
    let outs = server.receive(a_id, create_req("b1", "Header", server.seq(), Vec::new(), Vec::new()));
    assert!(!outs.iter().any(|o| matches!(o, Outgoing::To(to, _) if *to == old_id)));
    assert!(outs.iter().any(|o| matches!(
        o,
        Outgoing::To(to, ServerMsg::Branch(ev))
            if *to == a_id && matches!(ev.as_ref(), BranchEvent::Created { author, branch } if *author == a_id && branch.client == a_id)
    )));
    assert!(outs.iter().any(|o| matches!(
        o,
        Outgoing::To(to, ServerMsg::Branch(ev))
            if *to == b_id && matches!(ev.as_ref(), BranchEvent::Created { author, branch } if *author == a_id && branch.client == a_id)
    )));
}

#[test]
fn view_and_comment_clients_cannot_mutate_shared_branches() {
    let (d, _, _, rect) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let editor = join_editor(&mut server, "Ada");
    let (viewer, _) = join_as(&mut server, hello("Val"), Access::View);
    let (commenter, _) = join_as(&mut server, hello("Cam"), Access::Comment);
    server.receive(editor, create_req("b1", "Feature", server.seq(), Vec::new(), Vec::new()));
    let before = server.state().unwrap();
    for limited in [viewer, commenter] {
        assert!(is_rejected(&server.receive(limited, create_req("b2", "Sneaky", server.seq(), Vec::new(), Vec::new())), limited));
        assert!(is_rejected(
            &server.receive(
                limited,
                ClientMsg::Branch(Box::new(BranchReq::Edit {
                    id: "b1".into(),
                    changes: vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of("Hacked").unwrap() }],
                }))
            ),
            limited
        ));
        assert!(is_rejected(
            &server.receive(
                limited,
                ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
                    id: "b1".into(),
                    base_changes: Vec::new(),
                    head_changes: vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of("Hacked").unwrap() }],
                }))
            ),
            limited
        ));
        assert!(is_rejected(
            &server.receive(limited, ClientMsg::Branch(Box::new(BranchReq::SetState { id: "b1".into(), status: BranchStatus::Archived }))),
            limited
        ));
    }
    assert_eq!(server.state().unwrap(), before);
}

#[test]
fn shared_branch_rejects_hostile_ids_names_limits_images_and_foreign_spaces() {
    let (d, _, frame, rect) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let b = join_editor(&mut server, "Bo");
    // Bad ids and empty/control-only names are rejected with an explicit Rejected event.
    for bad_id in ["", "../escape", "has space", &"x".repeat(65)] {
        assert!(is_rejected(&server.receive(a, create_req(bad_id, "Valid", server.seq(), Vec::new(), Vec::new())), a));
    }
    assert!(is_rejected(&server.receive(a, create_req("ok-id", " \n\t ", server.seq(), Vec::new(), Vec::new())), a));
    // Create one valid branch to test mutations against.
    assert!(!is_rejected(&server.receive(a, create_req("b1", "Clean", server.seq(), Vec::new(), Vec::new())), a));
    // Invalid geometry (opacity out of 0..=1) and invalid image keys are rejected on branch edit.
    let bad_opacity = Change::Set { id: rect, prop: Prop::Opacity, value: Json::of(&2.5f64).unwrap() };
    assert!(is_rejected(&server.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![bad_opacity] }))), a));
    let bad_image = Change::Put {
        entry: Entry::Image("../evil".into()),
        value: Json::of(&serde_json::json!({"width": 1, "height": 1, "bytes": "AA=="})).unwrap(),
    };
    assert!(is_rejected(&server.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![bad_image] }))), a));
    // Client B cannot smuggle a node or style in client A's id space via create, edit or updateFromMain.
    let foreign_node = NodeId((u64::from(a) << 32) | 500);
    let foreign_style = format!("{STYLE_ID_PREFIX}{}", (u64::from(a) << 32) | 501);
    assert!(is_rejected(
        &server.receive(b, create_req("smuggle-node", "S", server.seq(), Vec::new(), vec![make_rect_change(foreign_node, frame, "S")])),
        b
    ));
    assert!(is_rejected(&server.receive(b, create_req("smuggle-style", "S", server.seq(), Vec::new(), vec![put_style(foreign_style.clone())])), b));
    assert!(is_rejected(
        &server
            .receive(b, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(foreign_node, frame, "S")] }))),
        b
    ));
    assert!(is_rejected(
        &server.receive(b, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![put_style(foreign_style.clone())] }))),
        b
    ));
    assert!(is_rejected(
        &server.receive(
            b,
            ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
                id: "b1".into(),
                base_changes: Vec::new(),
                head_changes: vec![make_rect_change(foreign_node, frame, "S")],
            }))
        ),
        b
    ));
    assert!(is_rejected(
        &server.receive(
            b,
            ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
                id: "b1".into(),
                base_changes: Vec::new(),
                head_changes: vec![put_style(foreign_style.clone())],
            }))
        ),
        b
    ));
    // Because the branch rejected them, main still rejects client B creating client A's ids.
    let reject_node =
        server.receive(b, ClientMsg::Changes { base_seq: server.seq(), batch_id: 1, changes: vec![make_rect_change(foreign_node, frame, "S")] });
    assert!(matches!(reject_node.as_slice(), [Outgoing::To(to, ServerMsg::Reject { .. })] if *to == b));
    let reject_style = server.receive(b, ClientMsg::Changes { base_seq: server.seq(), batch_id: 2, changes: vec![put_style(foreign_style)] });
    assert!(matches!(reject_style.as_slice(), [Outgoing::To(to, ServerMsg::Reject { .. })] if *to == b));
    // Branch count is capped at MAX_SHARED_BRANCHES and the 65th gets an explicit Rejected event.
    for i in 1..MAX_SHARED_BRANCHES {
        assert!(!is_rejected(&server.receive(a, create_req(&format!("cap-{i}"), "B", server.seq(), Vec::new(), Vec::new())), a));
    }
    assert!(is_rejected(&server.receive(a, create_req("over-cap", "Overflow", server.seq(), Vec::new(), Vec::new())), a));
}

#[test]
fn shared_branch_undo_can_restore_a_peer_created_layer_and_style() {
    let (d, _, frame, _) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let b = join_editor(&mut server, "Bo");
    server.receive(a, create_req("b1", "Undo", server.seq(), Vec::new(), Vec::new()));
    // Ada creates a layer and a style on the branch.
    let ada_node = NodeId((u64::from(a) << 32) | 42);
    let ada_style = format!("{STYLE_ID_PREFIX}{}", (u64::from(a) << 32) | 43);
    assert!(!is_rejected(
        &server.receive(
            a,
            ClientMsg::Branch(Box::new(BranchReq::Edit {
                id: "b1".into(),
                changes: vec![make_rect_change(ada_node, frame, "AdaCard"), put_style(ada_style.clone())],
            }))
        ),
        a
    ));
    // Bo deletes both on the branch.
    assert!(!is_rejected(
        &server.receive(
            b,
            ClientMsg::Branch(Box::new(BranchReq::Edit {
                id: "b1".into(),
                changes: vec![Change::Delete { id: ada_node }, Change::Remove { entry: Entry::Style(ada_style.clone()) }],
            }))
        ),
        b
    ));
    // Bo undoes the deletion (re-creating Ada's ids): server accepts both restorations.
    let outs = server.receive(
        b,
        ClientMsg::Branch(Box::new(BranchReq::Edit {
            id: "b1".into(),
            changes: vec![make_rect_change(ada_node, frame, "AdaCard"), put_style(ada_style)],
        })),
    );
    assert!(!is_rejected(&outs, b));
    assert!(outs.iter().any(|o| matches!(
        o,
        Outgoing::To(to, ServerMsg::Branch(ev)) if *to == a && matches!(ev.as_ref(), BranchEvent::Edited { id, changes, .. } if id == "b1" && !changes.is_empty())
    )));
}

#[test]
fn shared_branch_aggregate_wire_size_is_bounded() {
    let (d, _, frame, _) = doc();
    let mut server = Server::new(d, "tok", Limits { max_message_bytes: 512, ..Limits::default() });
    let a = join_editor(&mut server, "Ada");
    assert!(!is_rejected(&server.receive(a, create_req("b1", "Small", server.seq(), Vec::new(), Vec::new())), a));
    let huge_name = "X".repeat(600);
    let huge_node = NodeId((u64::from(a) << 32) | 1);
    let outs = server
        .receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(huge_node, frame, &huge_name)] })));
    assert!(is_rejected(&outs, a), "oversized branch edit must be rejected before bloating ServerMsg::Branches");
    // Joining client receives a ServerMsg::Branches frame that fits within max_message_bytes.
    let (_, join_out) = join_as(&mut server, hello("Bo"), Access::Edit);
    let branches_msg = join_out.into_iter().find_map(|o| match o {
        Outgoing::To(_, m @ ServerMsg::Branches(_)) => Some(m),
        _ => None,
    });
    let encoded = crate::message::encode(&branches_msg.unwrap()).unwrap();
    assert!(encoded.len() <= 512, "encoded branches frame {} > 512", encoded.len());
}

/// Who updated a branch from main reaches a client that reads it before the branches (so one back
/// from a disconnect knows whether its update was taken), and never an older client.
#[test]
fn who_updated_a_branch_goes_before_the_branches_to_clients_that_read_it() {
    let (d, _, _, rect) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    server.receive(a, create_req("b1", "Updated", server.seq(), Vec::new(), Vec::new()));
    let name = Change::Set { id: rect, prop: Prop::Name, value: Json::of("MainRect").unwrap() };
    let update = BranchReq::UpdateFromMain { id: "b1".into(), base_changes: vec![name.clone()], head_changes: vec![name] };
    server.receive(a, ClientMsg::Branch(Box::new(update)));
    let updates = |outs: &[Outgoing]| {
        outs.iter().enumerate().find_map(|(i, o)| match o {
            Outgoing::To(_, ServerMsg::Branch(e)) => match e.as_ref() {
                BranchEvent::Updates { updates, .. } => Some((i, updates.clone())),
                _ => None,
            },
            _ => None,
        })
    };
    let branches = |outs: &[Outgoing]| outs.iter().position(|o| matches!(o, Outgoing::To(_, ServerMsg::Branches(_))));
    let (_, outs) = join_as(&mut server, hello("Bo"), Access::Edit);
    let (at, by) = updates(&outs).expect("who updated the branch");
    assert!(branches(&outs).is_some_and(|b| at < b), "before the branches");
    assert!(by.iter().any(|(author, _)| *author == a));
    let older = crate::message::client_version().replace(" branch-updates", "");
    let (_, outs) = join_as(&mut server, Hello { client_version: older, ..hello("Old") }, Access::Edit);
    assert!(branches(&outs).is_some());
    assert!(updates(&outs).is_none(), "an older client can't read it");
}

#[test]
fn shared_branch_journal_replay_and_state_round_trip() {
    let (d, _, frame, rect) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let _b = join_editor(&mut server, "Bo");
    let initial = server.state().unwrap();
    server.journaling(true);
    server.receive(a, create_req("b1", "Replay", server.seq(), Vec::new(), Vec::new()));
    let added = NodeId((u64::from(a) << 32) | 10);
    server.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(added, frame, "Card")] })));
    server.receive(
        a,
        ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
            id: "b1".into(),
            base_changes: vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of("MainRect").unwrap() }],
            head_changes: vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of("MainRect").unwrap() }],
        })),
    );
    server.receive(a, ClientMsg::Branch(Box::new(BranchReq::SetState { id: "b1".into(), status: BranchStatus::Archived })));
    let journal = server.take_journal();
    // Verify each branch operation actually produced a journal record and updated server state.
    assert!(matches!(journal.first(), Some(Journal::BranchCreate(_))));
    assert!(journal.iter().any(|j| matches!(j, Journal::BranchEdit { id, rev: 1, .. } if id == "b1")));
    assert!(journal.iter().any(|j| matches!(j, Journal::BranchUpdateFromMain { id, rev: 2, .. } if id == "b1")));
    assert!(journal.iter().any(|j| matches!(j, Journal::BranchState { id, rev: 3, status: BranchStatus::Archived } if id == "b1")));
    let source = server.state().unwrap();
    assert_eq!(source.branches.len(), 1);
    assert_eq!(source.branches[0].rev, 3);
    assert_eq!(source.branches[0].status, BranchStatus::Archived);
    assert!(!source.branches[0].base_diff.is_empty());
    assert!(!source.branches[0].head_diff.is_empty());
    let mut replayed = Server::restore(initial, "tok", Limits::default()).unwrap();
    for entry in journal {
        replayed.replay(entry).unwrap();
    }
    assert_eq!(replayed.state().unwrap(), source);
    // Restoring a snapshot with a u32::MAX branch client id does not saturate next_client.
    let mut state = source;
    state.branches.push(SharedBranch {
        id: "max-client".into(),
        name: "Max".into(),
        time: 0,
        client: u32::MAX,
        status: BranchStatus::Active,
        rev: 0,
        base_diff: Vec::new(),
        head_diff: Vec::new(),
    });
    let mut restored = Server::restore(state, "tok", Limits::default()).unwrap();
    let next_id = join_editor(&mut restored, "Cy");
    assert!(next_id < u32::MAX);
}

#[test]
fn concurrent_edits_on_a_shared_branch_converge_and_echo_to_sender() {
    let (d, _, frame, rect) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let b = join_editor(&mut server, "Bo");
    server.receive(a, create_req("b1", "CoEdit", server.seq(), Vec::new(), Vec::new()));
    // Ada deletes rect on the branch; Bo concurrently edits the deleted rect AND renames frame.
    let del_outs = server.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: rect }] })));
    assert!(!is_rejected(&del_outs, a));
    let outs = server.receive(
        b,
        ClientMsg::Branch(Box::new(BranchReq::Edit {
            id: "b1".into(),
            changes: vec![
                Change::Set { id: rect, prop: Prop::Name, value: Json::of("Stale").unwrap() },
                Change::Set { id: frame, prop: Prop::Name, value: Json::of("Kept").unwrap() },
            ],
        })),
    );
    // The stale edit to the deleted node is skipped while the valid edit to frame echoes to BOTH
    // Ada and Bo in server order.
    for peer in [a, b] {
        assert!(outs.iter().any(|o| matches!(
            o,
            Outgoing::To(to, ServerMsg::Branch(ev))
                if *to == peer && matches!(ev.as_ref(), BranchEvent::Edited { id, changes, .. } if id == "b1" && changes.len() == 1)
        )));
    }
    // A newcomer gets the converged branch (rect gone, frame renamed to "Kept").
    let (_, c_out) = join_as(&mut server, hello("Cy"), Access::Edit);
    let branches = c_out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, ServerMsg::Branches(list)) => Some(list),
            _ => None,
        })
        .unwrap();
    assert_eq!(branches.len(), 1);
    let mut rep = server.replica().clone();
    rep.apply(&branches[0].base_diff, crate::Mode::Lenient).unwrap();
    rep.apply(&branches[0].head_diff, crate::Mode::Lenient).unwrap();
    assert!(!rep.document().contains(rect));
    assert_eq!(rep.document().node(frame).unwrap().name, "Kept");
}

/// On a shared branch too, a peer built before saved brushes that changes the weight of a stroke
/// drawn with one (sending it back without the outline it couldn't read) keeps the outline, and
/// taking the brush off still takes it off.
#[test]
fn an_older_peer_editing_a_branch_stroke_keeps_its_brush_outline() {
    let (d, _, _, rect) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let older = crate::message::client_version().replace(" brushes", "");
    let (old_id, _) = join_as(&mut server, Hello { client_version: older, ..hello("Old") }, Access::Edit);
    let a_id = join_editor(&mut server, "Ada");
    let shape = figcraft_doc::BrushShape { name: "Star".into(), scatter: true, path: "M0 -0.5L0.3 0.4L-0.3 0.4Z".into() };
    let brush = figcraft_doc::Brush { custom: Some(Box::new(shape)), ..figcraft_doc::Brush::new("Star") };
    let mut stroke = server.document().node(rect).unwrap().stroke.clone();
    stroke.brush = Some(brush.clone());
    let set = |s: &figcraft_doc::StrokeProps| Change::Set { id: rect, prop: Prop::Stroke, value: Json::of(s).unwrap() };
    assert!(!is_rejected(&server.receive(a_id, create_req("b1", "Brushes", server.seq(), Vec::new(), vec![set(&stroke)])), a_id));
    let edit = |server: &mut Server, s: &figcraft_doc::StrokeProps| {
        let outs = server.receive(old_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![set(s)] })));
        assert!(!is_rejected(&outs, old_id), "{outs:?}");
    };
    // The branch's head, as a newcomer builds it.
    let head_stroke = |server: &mut Server| {
        let (_, out) = join_as(server, hello("Cy"), Access::Edit);
        let list = out.into_iter().find_map(|o| if let Outgoing::To(_, ServerMsg::Branches(l)) = o { Some(l) } else { None }).unwrap();
        let mut rep = server.replica().clone();
        rep.apply(&list[0].base_diff, crate::Mode::Lenient).unwrap();
        rep.apply(&list[0].head_diff, crate::Mode::Lenient).unwrap();
        rep.document().node(rect).unwrap().stroke.clone()
    };

    // What an older build sends back: the stroke as it read it, without the outline.
    let mut read = stroke.clone();
    read.weight = 4.0;
    read.brush.as_mut().unwrap().custom = None;
    edit(&mut server, &read);
    let head = head_stroke(&mut server);
    assert_eq!((head.weight, head.brush.as_ref()), (4.0, Some(&brush)), "the weight changes, the brush stays whole");

    read.brush = None;
    edit(&mut server, &read);
    assert_eq!(head_stroke(&mut server).brush, None, "taking the brush off still does");
}

/// A brush saved as new, as a peer's edit carries it.
fn new_brush(name: &str, path: &str) -> Change {
    let mut value = Json::of(&figcraft_doc::BrushShape { name: name.into(), scatter: false, path: path.into() }).unwrap();
    if let serde_json::Value::Object(o) = &mut value.0 {
        o.insert("new".into(), serde_json::Value::Bool(true));
    }
    Change::Put { entry: Entry::Brush(name.into()), value }
}

/// Two people saving different outlines under one name on a shared branch: the first is kept and
/// the second is refused, naming the brush, rather than dropped without a word.
#[test]
fn a_brush_saved_meanwhile_on_a_shared_branch_is_refused_by_name() {
    let (d, _, _, _) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let b = join_editor(&mut server, "Bo");
    server.receive(a, create_req("b1", "Brushes", server.seq(), Vec::new(), Vec::new()));
    let edit = |server: &mut Server, who: u32, c: Change| {
        server.receive(who, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![c] })))
    };
    assert!(!is_rejected(&edit(&mut server, a, new_brush("Star", "M0 -0.5L1 0L0 0.5Z")), a));
    let outs = edit(&mut server, b, new_brush("Star", "M0 0.5L1 0L0 -0.5Z"));
    assert!(
        matches!(outs.as_slice(), [Outgoing::To(to, ServerMsg::Branch(ev))]
            if *to == b && matches!(ev.as_ref(), BranchEvent::Rejected { reason, .. } if reason.contains("Star"))),
        "{outs:?}"
    );
}

/// A layer drawn with a saved brush that reaches a shared branch from main through an older peer's
/// update (which carries the stroke without the outline it couldn't read) keeps its outline.
#[test]
fn an_older_peers_update_from_main_keeps_brush_outlines() {
    let (d, _, _, rect) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let older = crate::message::client_version().replace(" brushes", "");
    let (old_id, _) = join_as(&mut server, Hello { client_version: older, ..hello("Old") }, Access::Edit);
    let a_id = join_editor(&mut server, "Ada");
    server.receive(a_id, create_req("b1", "Brushes", server.seq(), Vec::new(), Vec::new()));
    // Main draws the rectangle with a saved brush after the branch was made.
    let shape = figcraft_doc::BrushShape { name: "Star".into(), scatter: true, path: "M0 -0.5L0.3 0.4L-0.3 0.4Z".into() };
    let brush = figcraft_doc::Brush { custom: Some(Box::new(shape)), ..figcraft_doc::Brush::new("Star") };
    let mut stroke = server.document().node(rect).unwrap().stroke.clone();
    stroke.brush = Some(brush.clone());
    let set = |s: &figcraft_doc::StrokeProps| Change::Set { id: rect, prop: Prop::Stroke, value: Json::of(s).unwrap() };
    let out = server.receive(a_id, ClientMsg::Changes { base_seq: server.seq(), batch_id: 1, changes: vec![set(&stroke)] });
    assert!(out.iter().any(|o| matches!(o, Outgoing::All(ServerMsg::Changes(_)) | Outgoing::To(_, ServerMsg::Changes(_)))), "{out:?}");
    // The older peer brings it into the branch as it read it.
    let mut read = stroke.clone();
    read.brush.as_mut().unwrap().custom = None;
    let update = BranchReq::UpdateFromMain { id: "b1".into(), base_changes: vec![set(&read)], head_changes: vec![set(&read)] };
    assert!(!is_rejected(&server.receive(old_id, ClientMsg::Branch(Box::new(update))), old_id));
    let (_, out) = join_as(&mut server, hello("Cy"), Access::Edit);
    let list = out.into_iter().find_map(|o| if let Outgoing::To(_, ServerMsg::Branches(l)) = o { Some(l) } else { None }).unwrap();
    let mut rep = server.replica().clone();
    rep.apply(&list[0].base_diff, crate::Mode::Lenient).unwrap();
    assert_eq!(rep.document().node(rect).unwrap().stroke.brush, Some(brush.clone()), "the branch's base");
    rep.apply(&list[0].head_diff, crate::Mode::Lenient).unwrap();
    assert_eq!(rep.document().node(rect).unwrap().stroke.brush, Some(brush), "the branch's head");
}

/// A Star brush with outline `path`, as a stroke carries it.
fn star_brush(path: &str) -> figcraft_doc::Brush {
    let shape = figcraft_doc::BrushShape { name: "Star".into(), scatter: true, path: path.into() };
    figcraft_doc::Brush { custom: Some(Box::new(shape)), ..figcraft_doc::Brush::new("Star") }
}

/// The first shared branch's base and head, as a newcomer builds them from what it is sent.
fn branch_docs(server: &mut Server) -> (Document, Document) {
    let (_, out) = join_as(server, hello("Cy"), Access::Edit);
    let list = out.into_iter().find_map(|o| if let Outgoing::To(_, ServerMsg::Branches(l)) = o { Some(l) } else { None }).unwrap();
    let mut rep = server.replica().clone();
    rep.apply(&list[0].base_diff, crate::Mode::Lenient).unwrap();
    let base = rep.document().clone();
    rep.apply(&list[0].head_diff, crate::Mode::Lenient).unwrap();
    (base, rep.document().clone())
}

/// A server whose rectangle draws with `brush`, an older peer and a newer one (`(old, new)`), and a
/// shared branch "b1" made by the newer one.
fn branched(brush: Option<figcraft_doc::Brush>) -> (Server, NodeId, u32, u32) {
    let (mut d, _, _, rect) = doc();
    d.node_mut(rect).unwrap().stroke.brush = brush;
    let mut server = Server::new(d, "tok", Limits::default());
    let older = crate::message::client_version().replace(" brushes", "");
    let (old_id, _) = join_as(&mut server, Hello { client_version: older, ..hello("Old") }, Access::Edit);
    let new_id = join_editor(&mut server, "Ada");
    server.receive(new_id, create_req("b1", "Brushes", server.seq(), Vec::new(), Vec::new()));
    (server, rect, old_id, new_id)
}

fn set_stroke(id: NodeId, s: &figcraft_doc::StrokeProps) -> Change {
    Change::Set { id, prop: Prop::Stroke, value: Json::of(s).unwrap() }
}

/// A stroke as a peer that can't read saved brushes sends it back: without the outline.
fn as_read(s: &figcraft_doc::StrokeProps) -> figcraft_doc::StrokeProps {
    let mut read = s.clone();
    if let Some(b) = read.brush.as_mut() {
        b.custom = None;
    }
    read
}

fn update(server: &mut Server, from: u32, base_changes: Vec<Change>, head_changes: Vec<Change>) -> Vec<Outgoing> {
    server.receive(from, ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain { id: "b1".into(), base_changes, head_changes })))
}

fn rejection(outs: &[Outgoing], to: u32) -> Option<String> {
    outs.iter().find_map(|o| match o {
        Outgoing::To(t, ServerMsg::Branch(ev)) if *t == to => match ev.as_ref() {
            BranchEvent::Rejected { reason, .. } => Some(reason.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// Main replaces the outline of the saved brush a layer draws with, under the same name, after the
/// branch was made. An older peer can't tell, so it can't bring that into the branch, whether it
/// sends nothing for the stroke or only the weight it sees change: its update is refused, naming
/// the brush, and the branch stays as it was rather than drawing an outline main no longer has.
#[test]
fn an_older_peer_cant_update_a_branch_past_a_brush_replaced_on_main() {
    let (old, new) = (star_brush("M0 -0.5L0.3 0.4L-0.3 0.4Z"), star_brush("M0 0.5L0.3 -0.4L-0.3 -0.4Z"));
    for weight_too in [false, true] {
        let (mut server, rect, old_id, new_id) = branched(Some(old.clone()));
        let before = branch_docs(&mut server);
        let mut stroke = server.document().node(rect).unwrap().stroke.clone();
        stroke.brush = Some(new.clone());
        if weight_too {
            stroke.weight = 4.0;
        }
        server.receive(new_id, ClientMsg::Changes { base_seq: server.seq(), batch_id: 1, changes: vec![set_stroke(rect, &stroke)] });
        let changes = if weight_too { vec![set_stroke(rect, &as_read(&stroke))] } else { Vec::new() };
        let why = rejection(&update(&mut server, old_id, changes.clone(), changes), old_id);
        assert!(why.as_deref().is_some_and(|w| w.contains("Star")), "weight too: {weight_too}: {why:?}");
        assert_eq!(branch_docs(&mut server), before, "weight too: {weight_too}");
    }
}

/// A brush main saved without drawing with it: an older peer can't bring it into the branch, so its
/// update is refused, naming it, and the branch's brushes stay as they were; a newer peer's update
/// brings it in.
#[test]
fn an_older_peer_cant_update_a_branch_past_a_brush_saved_on_main() {
    let (mut server, _, old_id, new_id) = branched(None);
    let leaf = new_brush("Leaf", "M0 -0.5L1 0L0 0.5Z");
    server.receive(new_id, ClientMsg::Changes { base_seq: server.seq(), batch_id: 1, changes: vec![leaf.clone()] });
    assert_eq!(server.document().brushes.len(), 1);
    let why = rejection(&update(&mut server, old_id, Vec::new(), Vec::new()), old_id);
    assert!(why.as_deref().is_some_and(|w| w.contains("Leaf")), "{why:?}");
    let names = |d: &Document| d.brushes.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let (base, head) = branch_docs(&mut server);
    assert!(names(&base).is_empty() && names(&head).is_empty(), "the branch's brushes stay as they were");
    assert_eq!(rejection(&update(&mut server, new_id, vec![leaf.clone()], vec![leaf]), new_id), None);
    let (base, head) = branch_docs(&mut server);
    assert_eq!((names(&base), names(&head)), (vec!["Leaf".to_string()], vec!["Leaf".to_string()]));
}

/// The branch replaced the outline of the Star a layer draws with; main changes only that stroke's
/// weight. An older peer's update sends the new weight without the outline: the base keeps main's
/// outline and the head the branch's own, each with the new weight.
#[test]
fn an_older_peers_update_keeps_a_branchs_own_brush_outline() {
    let (old, branch_own) = (star_brush("M0 -0.5L0.3 0.4L-0.3 0.4Z"), star_brush("M0 0.5L0.3 -0.4L-0.3 -0.4Z"));
    let (mut server, rect, old_id, new_id) = branched(Some(old.clone()));
    let mut on_branch = server.document().node(rect).unwrap().stroke.clone();
    on_branch.brush = Some(branch_own.clone());
    let edit = BranchReq::Edit { id: "b1".into(), changes: vec![set_stroke(rect, &on_branch)] };
    assert!(!is_rejected(&server.receive(new_id, ClientMsg::Branch(Box::new(edit))), new_id));
    let mut on_main = server.document().node(rect).unwrap().stroke.clone();
    on_main.weight = 4.0;
    server.receive(new_id, ClientMsg::Changes { base_seq: server.seq(), batch_id: 1, changes: vec![set_stroke(rect, &on_main)] });
    on_branch.weight = 4.0;
    let outs = update(&mut server, old_id, vec![set_stroke(rect, &as_read(&on_main))], vec![set_stroke(rect, &as_read(&on_branch))]);
    assert_eq!(rejection(&outs, old_id), None);
    let (base, head) = branch_docs(&mut server);
    let drawn = |d: &Document| d.node(rect).map(|n| (n.stroke.weight, n.stroke.brush.clone())).unwrap();
    assert_eq!(drawn(&base), (4.0, Some(old)), "the base follows main");
    assert_eq!(drawn(&head), (4.0, Some(branch_own)), "the head keeps the branch's outline");
}

/// The branch reapplies the saved Star (a newer outline than the layer had) while main takes the
/// brush off that layer. An older peer sees the branch's stroke as unchanged and sends main's for
/// both halves: its update is refused, naming the brush, rather than undoing the branch's edit
/// without a conflict, and the branch stays as it was.
#[test]
fn an_older_peers_update_cant_undo_a_branchs_brush_edit_it_cant_see() {
    let (old, saved) = (star_brush("M0 -0.5L0.3 0.4L-0.3 0.4Z"), star_brush("M0 0.5L0.3 -0.4L-0.3 -0.4Z"));
    let (mut d, _, _, rect) = doc();
    d.node_mut(rect).unwrap().stroke.brush = Some(old);
    d.brushes = vec![saved.custom.as_deref().unwrap().clone()];
    let mut server = Server::new(d, "tok", Limits::default());
    let older = crate::message::client_version().replace(" brushes", "");
    let (old_id, _) = join_as(&mut server, Hello { client_version: older, ..hello("Old") }, Access::Edit);
    let new_id = join_editor(&mut server, "Ada");
    server.receive(new_id, create_req("b1", "Brushes", server.seq(), Vec::new(), Vec::new()));
    let mut on_branch = server.document().node(rect).unwrap().stroke.clone();
    on_branch.brush = Some(saved);
    let edit = BranchReq::Edit { id: "b1".into(), changes: vec![set_stroke(rect, &on_branch)] };
    assert!(!is_rejected(&server.receive(new_id, ClientMsg::Branch(Box::new(edit))), new_id));
    let mut on_main = server.document().node(rect).unwrap().stroke.clone();
    on_main.brush = None;
    server.receive(new_id, ClientMsg::Changes { base_seq: server.seq(), batch_id: 1, changes: vec![set_stroke(rect, &on_main)] });
    let before = branch_docs(&mut server);
    let sent = vec![set_stroke(rect, &on_main)];
    let why = rejection(&update(&mut server, old_id, sent.clone(), sent), old_id);
    assert!(why.as_deref().is_some_and(|w| w.contains("Star")), "{why:?}");
    assert_eq!(branch_docs(&mut server), before);
    // Deleting the layer would lose the edit the same way.
    let why = rejection(&update(&mut server, old_id, Vec::new(), vec![Change::Delete { id: rect }]), old_id);
    assert!(why.as_deref().is_some_and(|w| w.contains("Star")), "{why:?}");
}

/// An update from main brings a brush into a branch that someone filled to the limit while the
/// update was on its way: it fits the base but not the head, so the whole update is refused, naming
/// the brush, rather than the head going without it.
#[test]
fn an_update_from_main_that_cant_keep_a_brush_is_refused_whole() {
    let (mut d, _, _, _) = doc();
    d.brushes = (1..figcraft_doc::MAX_BRUSHES)
        .map(|k| figcraft_doc::BrushShape { name: format!("Brush {k}"), scatter: false, path: "M0 -0.5L1 0L0 0.5Z".into() })
        .collect();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let b = join_editor(&mut server, "Bo");
    server.receive(a, create_req("b1", "Brushes", server.seq(), Vec::new(), Vec::new()));
    let leaf = new_brush("Leaf", "M0 -0.5L1 0L0 0.5Z");
    server.receive(a, ClientMsg::Changes { base_seq: server.seq(), batch_id: 1, changes: vec![leaf.clone()] });
    // Meanwhile Bo takes the branch's last place.
    let edit = BranchReq::Edit { id: "b1".into(), changes: vec![new_brush("Wave", "M0 0.5L1 0L0 -0.5Z")] };
    assert!(!is_rejected(&server.receive(b, ClientMsg::Branch(Box::new(edit))), b));
    let before = branch_docs(&mut server);
    let why = rejection(&update(&mut server, a, vec![leaf.clone()], vec![leaf]), a);
    assert!(why.as_deref().is_some_and(|w| w.contains("Leaf")), "{why:?}");
    assert_eq!(branch_docs(&mut server), before, "neither half changes");
}

/// Two people saving different brushes on a shared branch with one place left before the limit:
/// the first takes it and the second is refused, naming its brush and the limit, rather than its
/// save being dropped without a word.
#[test]
fn the_last_brush_place_on_a_shared_branch_is_refused_aloud() {
    let (mut d, _, _, _) = doc();
    d.brushes = (1..figcraft_doc::MAX_BRUSHES)
        .map(|k| figcraft_doc::BrushShape { name: format!("Brush {k}"), scatter: false, path: "M0 -0.5L1 0L0 0.5Z".into() })
        .collect();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let b = join_editor(&mut server, "Bo");
    server.receive(a, create_req("b1", "Brushes", server.seq(), Vec::new(), Vec::new()));
    let edit = |server: &mut Server, who: u32, c: Change| {
        server.receive(who, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![c] })))
    };
    assert!(!is_rejected(&edit(&mut server, a, new_brush("Leaf", "M0 -0.5L1 0L0 0.5Z")), a));
    let outs = edit(&mut server, b, new_brush("Wave", "M0 0.5L1 0L0 -0.5Z"));
    assert!(
        matches!(outs.as_slice(), [Outgoing::To(to, ServerMsg::Branch(ev))]
            if *to == b && matches!(ev.as_ref(), BranchEvent::Rejected { reason, .. }
                if reason.contains("Wave") && reason.contains(&figcraft_doc::MAX_BRUSHES.to_string()))),
        "{outs:?}"
    );
}

/// A branch-capable peer built before document plugin data gets shared branches without it: in the
/// branch list it joins with, and in creations and edits.
#[test]
fn branch_messages_leave_plugin_data_out_for_older_peers() {
    let (d, _, _, _) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let older = crate::message::client_version().replace(" plugin-data", "");
    let (old_id, _) = join_as(&mut server, Hello { client_version: older.clone(), ..hello("Old") }, Access::Edit);
    let a_id = join_editor(&mut server, "Ada");
    let put = |k: &str| Change::Put { entry: Entry::PluginData("org.example".into(), k.into()), value: Json::of("v").unwrap() };
    let has = |c: &[Change]| c.iter().any(|c| matches!(c, Change::Put { entry: Entry::PluginData(..), .. }));
    let sent = |outs: &[Outgoing], to: u32| {
        outs.iter()
            .find_map(|o| match o {
                Outgoing::To(t, ServerMsg::Branch(ev)) if *t == to => match ev.as_ref() {
                    BranchEvent::Created { branch, .. } => Some(branch.head_diff.clone()),
                    BranchEvent::Edited { changes, .. } => Some(changes.clone()),
                    _ => None,
                },
                _ => None,
            })
            .unwrap()
    };
    let outs = server.receive(a_id, create_req("b1", "Data", server.seq(), Vec::new(), vec![put("k")]));
    assert!(has(&sent(&outs, a_id)) && !has(&sent(&outs, old_id)), "{outs:?}");
    let outs = server.receive(a_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![put("k2")] })));
    assert!(has(&sent(&outs, a_id)) && !has(&sent(&outs, old_id)), "{outs:?}");
    // A newcomer of each build gets the list as it can read it.
    let list =
        |outs: Vec<Outgoing>| outs.into_iter().find_map(|o| if let Outgoing::To(_, ServerMsg::Branches(l)) = o { Some(l) } else { None }).unwrap();
    let old_list = list(join_as(&mut server, Hello { client_version: older, ..hello("Old2") }, Access::Edit).1);
    let new_list = list(join_as(&mut server, hello("New"), Access::Edit).1);
    assert!(!has(&old_list[0].head_diff) && has(&new_list[0].head_diff));
}
