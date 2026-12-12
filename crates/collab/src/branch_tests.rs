//! Server-side shared branch sync: capability gating, access control, hostile input and id-space
//! validation, undo of deleted peer layers, aggregate wire-size caps, journal replay, state
//! restore, and concurrent edits.

use figcraft_doc::ids::STYLE_ID_PREFIX;
use figcraft_doc::{Document, NodeGuid, NodeId, NodeKind, Style, StyleKind};

use crate::change::{Change, Entry, Json, Prop};
use crate::message::{Access, BranchEvent, BranchReq, BranchStatus, ClientMsg, Hello, MAX_SHARED_BRANCHES, ServerMsg, SharedBranch};
use crate::{Client, Journal, Limits, Outgoing, Replica, Server};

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

/// A branch carrying tokenless (zero-token) layers serializes identity-exactly: state →
/// restore → state is the same state, zero tokens included, instead of the restore deriving
/// fresh tokens the main snapshot path never produces.
#[test]
fn a_zero_token_branch_survives_state_and_restore() {
    let (mut d, _, frame, _) = doc();
    for id in d.ids().collect::<Vec<_>>() {
        d.node_mut(id).unwrap().guid = NodeGuid::ZERO;
    }
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    // The branch head adds a tokenless layer to the legacy document, in the editor's id space
    // (as a real branch edit from that client would allocate it).
    let mut head_doc = d.clone();
    head_doc.set_client_id(editor);
    let added = head_doc.create(frame, NodeKind::Rectangle, "BranchRect", 0.0, 0.0, 10.0, 10.0).unwrap();
    head_doc.node_mut(added).unwrap().guid = NodeGuid::ZERO;
    let head_diff = crate::diff::diff_restoring(&Replica::new(d.clone()), &head_doc).unwrap().changes;
    // A restoring diff carries the zero token explicitly.
    assert!(
        head_diff.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, _)| *p == Prop::Guid))),
        "explicit zero in the branch diff: {head_diff:?}"
    );
    let out = s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), head_diff));
    // A branch rejection arrives as BranchEvent::Rejected, which a Refused-only check would
    // wave through — require the Created event itself (and no rejection either way).
    let branch_events: Vec<&BranchEvent> = out
        .iter()
        .filter_map(|o| match o {
            Outgoing::All(ServerMsg::Branch(ev)) | Outgoing::To(_, ServerMsg::Branch(ev)) | Outgoing::Others(_, ServerMsg::Branch(ev)) => Some(&**ev),
            _ => None,
        })
        .collect();
    assert!(branch_events.iter().any(|ev| matches!(ev, BranchEvent::Created { .. })), "the branch was created: {out:?}");
    assert!(branch_events.iter().all(|ev| !matches!(ev, BranchEvent::Rejected { .. })), "and not rejected: {out:?}");
    let saved = s.state().unwrap();
    let restored = Server::restore(saved.clone(), "tok", Limits::default()).unwrap();
    assert_eq!(restored.state().unwrap(), saved, "branch serialization round-trips identity-exactly (zero tokens included)");
}

/// A branch edit committing a tokenless (explicit zero) layer broadcasts and journals that zero
/// explicitly — the committed diff is serialized restoring-style like snapshots, so peers and
/// replay keep the zero instead of deriving a nonzero token for it.
#[test]
fn a_branch_edit_commits_an_explicit_zero_token() {
    let (mut d, _, frame, _) = doc();
    for id in d.ids().collect::<Vec<_>>() {
        d.node_mut(id).unwrap().guid = NodeGuid::ZERO;
    }
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    let mut head_doc = d.clone();
    head_doc.set_client_id(editor);
    let added = head_doc.create(frame, NodeKind::Rectangle, "BranchRect", 0.0, 0.0, 10.0, 10.0).unwrap();
    head_doc.node_mut(added).unwrap().guid = NodeGuid::ZERO;
    let mut change = make_rect_change(added, frame, "BranchRect");
    if let Change::Create { props, .. } = &mut change {
        props.push((Prop::Guid, Json::of(&NodeGuid::ZERO).unwrap()));
    }
    let out = s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![change] })));
    let edited: Vec<&Change> = out
        .iter()
        .filter_map(|o| match o {
            Outgoing::All(ServerMsg::Branch(ev)) | Outgoing::To(_, ServerMsg::Branch(ev)) | Outgoing::Others(_, ServerMsg::Branch(ev)) => match &**ev
            {
                BranchEvent::Edited { changes, .. } => Some(changes.iter().collect::<Vec<_>>()),
                _ => None,
            },
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        edited.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&NodeGuid::ZERO).unwrap()))),
        "the broadcast creation carries the explicit zero: {out:?}"
    );
    let saved = s.state().unwrap();
    let restored = Server::restore(saved.clone(), "tok", Limits::default()).unwrap();
    assert_eq!(restored.state().unwrap(), saved, "and the journal/state round-trip keeps it");
}

/// A legacy peer deletes a branch layer and undoes the deletion with a tokenless restoration:
/// the branch tombstone rejoins the deleted layer's token before it applies, so the head, the
/// broadcast (Guid intact for capable peers, stripped from the legacy author's ack) and the
/// journaled diff all keep the original identity instead of deriving a new one.
#[test]
fn a_tokenless_branch_restoration_rejoins_the_deleted_token() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    // The legacy peer joins with a hello that never announced tokens (its welcome carries no
    // capability, and no signals are delivered to it here).
    let mut h = hello("Legacy");
    h.client_version = crate::message::client_version().replace(" node-guid", "");
    let (legacy_id, out) = s.join(h).unwrap();
    let welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, w @ ServerMsg::Welcome { .. }) => Some(w),
            _ => None,
        })
        .unwrap();
    let _legacy_client = Client::join(welcome).unwrap();

    // Capable editor creates the layer on the branch, token explicit.
    let mut head_doc = d.clone();
    head_doc.set_client_id(editor);
    let added = head_doc.create(frame, NodeKind::Rectangle, "BranchRect", 0.0, 0.0, 10.0, 10.0).unwrap();
    let guid = head_doc.node(added).unwrap().guid;
    assert!(!guid.is_zero());
    let mut create = make_rect_change(added, frame, "BranchRect");
    if let Change::Create { props, .. } = &mut create {
        props.push((Prop::Guid, Json::of(&guid).unwrap()));
    }
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create] })));

    // Legacy peer deletes it on the branch.
    s.receive(legacy_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: added }] })));

    // …and undoes the deletion with a tokenless restoration.
    let restore = make_rect_change(added, frame, "BranchRect");
    let out = s.receive(legacy_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![restore] })));
    let edited_for = |to: u32| -> Vec<Change> {
        out.iter()
            .filter_map(|o| match o {
                Outgoing::To(id, ServerMsg::Branch(ev)) if *id == to => match &**ev {
                    BranchEvent::Edited { changes, .. } => Some(changes.clone()),
                    _ => None,
                },
                _ => None,
            })
            .flatten()
            .collect()
    };
    let has_guid = |changes: &[Change]| {
        changes.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&guid).unwrap())))
    };
    let has_any_guid =
        |changes: &[Change]| changes.iter().any(|c| matches!(c, Change::Create { props, .. } if props.iter().any(|(p, _)| *p == Prop::Guid)));
    assert!(has_guid(&edited_for(editor)), "capable peer's broadcast carries the rejoined token: {out:?}");
    assert!(!has_any_guid(&edited_for(legacy_id)), "the legacy author's ack has it stripped: {out:?}");
    let saved = s.state().unwrap();
    assert!(
        saved.branches[0].head_diff.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&guid).unwrap()))),
        "the serialized head diff carries it too: {:?}",
        saved.branches[0].head_diff
    );
    let restored = Server::restore(saved.clone(), "tok", Limits::default()).unwrap();
    assert_eq!(restored.state().unwrap(), saved, "and the round-trip keeps it");
}

/// A layer created and deleted on a branch leaves no trace in either wire diff, so its
/// tombstone (id + token) must ride along in the saved state: after a save/restore, a legacy
/// peer's tokenless undo is still accepted (the id is remembered as deleted) and rejoins the
/// original token in the head, the broadcast and the serialized diff.
#[test]
fn a_deleted_branch_layers_token_survives_a_state_restore() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    let mut head_doc = d.clone();
    head_doc.set_client_id(editor);
    let added = head_doc.create(frame, NodeKind::Rectangle, "BranchRect", 0.0, 0.0, 10.0, 10.0).unwrap();
    let guid = head_doc.node(added).unwrap().guid;
    assert!(!guid.is_zero());
    let mut create = make_rect_change(added, frame, "BranchRect");
    if let Change::Create { props, .. } = &mut create {
        props.push((Prop::Guid, Json::of(&guid).unwrap()));
    }
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create] })));
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: added }] })));

    // Save and restore: the wire diffs no longer mention the layer at all.
    let saved = s.state().unwrap();
    assert!(saved.branches[0].head_diff.iter().all(|c| c.node() != Some(added)), "compacted away: {:?}", saved.branches[0].head_diff);
    let mut s = Server::restore(saved, "tok", Limits::default()).unwrap();
    let editor = join_editor(&mut s, "Ada");
    let mut h = hello("Legacy");
    h.client_version = crate::message::client_version().replace(" node-guid", "");
    let (legacy_id, out) = s.join(h).unwrap();
    let _welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, w @ ServerMsg::Welcome { .. }) => Some(w),
            _ => None,
        })
        .unwrap();

    let restore = make_rect_change(added, frame, "BranchRect");
    let out = s.receive(legacy_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![restore] })));
    let edited_for_editor: Vec<Change> = out
        .iter()
        .filter_map(|o| match o {
            Outgoing::To(id, ServerMsg::Branch(ev)) if *id == editor => match &**ev {
                BranchEvent::Edited { changes, .. } => Some(changes.clone()),
                _ => None,
            },
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        edited_for_editor.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&guid).unwrap()))),
        "accepted with the tombstone token rejoined: {out:?}"
    );
    let saved2 = s.state().unwrap();
    assert!(
        saved2.branches[0].head_diff.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&guid).unwrap()))),
        "the serialized head keeps it: {:?}",
        saved2.branches[0].head_diff
    );
}

/// A branch created with a head diff that deletes an existing base layer seeds the tombstone
/// set (and its tokens) from both diffs' applications: an unrelated committed edit afterwards
/// must not prune the token away before a tokenless restoration rejoins it.
#[test]
fn a_branch_create_seeding_a_deleted_layer_keeps_its_tombstone() {
    let (d, _, frame, rect) = doc();
    let guid = d.node(rect).unwrap().guid;
    assert!(!guid.is_zero());
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    let out = s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), vec![Change::Delete { id: rect }]));
    assert!(
        out.iter().any(|o| matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Created { .. }))),
        "created: {out:?}"
    );
    // An unrelated committed edit (its prune must keep the seeded tombstone).
    let rename = vec![Change::Set { id: frame, prop: Prop::Name, value: Json::of("F2").unwrap() }];
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: rename })));
    // Tokenless restoration of the base layer the head diff deleted.
    let restore = make_rect_change(rect, frame, "Rect");
    let out = s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![restore] })));
    assert!(
        out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Rejected { .. }))),
        "restoration accepted: {out:?}"
    );
    let saved = s.state().unwrap();
    // The layer is back in the head (its restoration sets are there) with no Guid write carrying
    // a different token: base and head agree on the seeded token, so the diff is silent on it.
    assert!(
        saved.branches[0].head_diff.iter().any(|c| matches!(c, Change::Set { id, prop: Prop::Width, .. } if *id == rect)),
        "restored in the head diff: {:?}",
        saved.branches[0].head_diff
    );
    assert!(
        saved.branches[0]
            .head_diff
            .iter()
            .all(|c| !matches!(c, Change::Set { id, prop: Prop::Guid, value } if *id == rect && *value != Json::of(&guid).unwrap())),
        "no different token written for it: {:?}",
        saved.branches[0].head_diff
    );
}

/// An update-from-main that resurrects a branch-deleted zero-token layer (conflict picked from
/// main) must rejoin the tombstone zero before applying: the ordinary diff that produced the
/// restoration omits the zero property, and deriving on apply would resurrect the layer with a
/// nonzero token instead of its claimed (zero) identity.
#[test]
fn update_from_main_restores_a_zero_token_layer_as_zero() {
    let (mut d, _, frame, rect) = doc();
    for id in d.ids().collect::<Vec<_>>() {
        d.node_mut(id).unwrap().guid = NodeGuid::ZERO;
    }
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    // Branch deletes the (zero-token) layer.
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: rect }] })));
    // Main renamed it; updating the branch from main picks main's side: the layer comes back
    // renamed, its creation arriving tokenless (an ordinary diff omits the zero property).
    let restored = make_rect_change(rect, frame, "Renamed");
    let base_changes = vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of("Renamed").unwrap() }];
    let out =
        s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain { id: "b1".into(), base_changes, head_changes: vec![restored] })));
    assert!(
        out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Rejected { .. }))),
        "update accepted: {out:?}"
    );
    let saved = s.state().unwrap();
    // The layer is back in the head (its restoration sets are there), and no Guid write carries
    // a derived nonzero token for it: base and head both hold the zero.
    assert!(
        saved.branches[0].head_diff.iter().any(|c| matches!(c, Change::Set { id, prop: Prop::Width, .. } if *id == rect)),
        "restored in the head diff (its creation props differ from base): {:?}",
        saved.branches[0].head_diff
    );
    assert!(
        saved.branches[0]
            .head_diff
            .iter()
            .all(|c| !matches!(c, Change::Set { id, prop: Prop::Guid, value } if *id == rect && *value != Json::of(&NodeGuid::ZERO).unwrap())),
        "no derived token written for it: {:?}",
        saved.branches[0].head_diff
    );
    let restored = Server::restore(saved.clone(), "tok", Limits::default()).unwrap();
    assert_eq!(restored.state().unwrap(), saved, "and the round-trip keeps it zero");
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
