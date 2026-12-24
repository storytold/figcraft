//! Server-side shared branch sync: capability gating, access control, hostile input and id-space
//! validation, undo of deleted peer layers, aggregate wire-size caps, journal replay, state
//! restore, and concurrent edits.

use figcraft_doc::ids::STYLE_ID_PREFIX;
use figcraft_doc::{Document, NodeGuid, NodeId, NodeKind, Style, StyleKind};

use crate::change::{Change, Entry, Json, Prop};
use crate::message::{Access, BranchEvent, BranchReq, BranchStatus, ClientMsg, Hello, MAX_SHARED_BRANCHES, ServerMsg, SharedBranch};
use crate::server::MAX_DELETED;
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

fn review_req(id: &str, reviewer: &str, decision: figcraft_doc::branch_review::Decision) -> ClientMsg {
    let review = figcraft_doc::branch_review::BranchReview { decision, note: String::new() };
    ClientMsg::Branch(Box::new(BranchReq::Review { id: id.into(), reviewer: reviewer.into(), review }))
}

/// A hello from a build that reads shared branches but not their reviews.
fn older_hello(name: &str) -> Hello {
    let mut h = hello(name);
    h.client_version = h.client_version.split_whitespace().filter(|w| *w != crate::message::BRANCH_REVIEWS).collect::<Vec<_>>().join(" ");
    h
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

/// Journal replay follows the same tombstone rule as the live paths: a layer recreated by a
/// replayed branch edit — and again by a replayed update-from-main — leaves the deleted set
/// and the guid map, exactly as it did live, so replayed state equals the source state.
#[test]
fn journal_replay_forgets_tombstones_for_recreated_branch_layers() {
    let (d, _, frame, _) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut server, "Ada");
    let initial = server.state().unwrap();
    server.journaling(true);
    server.receive(a, create_req("b1", "Replay", server.seq(), Vec::new(), Vec::new()));
    let added = NodeId((u64::from(a) << 32) | 10);
    let edit = |server: &mut Server, changes: Vec<Change>| {
        server.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes })));
    };
    edit(&mut server, vec![make_rect_change(added, frame, "Card")]);
    edit(&mut server, vec![Change::Delete { id: added }]);
    // Restored by a branch edit, deleted again, restored by an update-from-main.
    edit(&mut server, vec![make_rect_change(added, frame, "Card")]);
    edit(&mut server, vec![Change::Delete { id: added }]);
    server.receive(
        a,
        ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
            id: "b1".into(),
            base_changes: Vec::new(),
            head_changes: vec![make_rect_change(added, frame, "Card")],
        })),
    );
    let source = server.state().unwrap();
    assert!(
        source.branch_deleted_guids.get("b1").is_none_or(|m| !m.contains_key(&added)),
        "live paths forgot the recreated layer: {:?}",
        source.branch_deleted_guids
    );
    let journal = server.take_journal();
    let mut replayed = Server::restore(initial, "tok", Limits::default()).unwrap();
    for entry in journal {
        replayed.replay(entry).unwrap();
    }
    assert_eq!(replayed.state().unwrap(), source, "replay forgot it too (edit and update-from-main alike)");
}

/// A saved state whose branch tombstones name a layer the head has again (written before the
/// prune rule, or by a path that missed it) restores without that stale entry — while the
/// genuinely deleted layer keeps its token and restores through the usual tokenless undo.
#[test]
fn a_restored_state_forgets_tombstones_for_layers_the_head_has() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    let mut head_doc = d.clone();
    head_doc.set_client_id(editor);
    let deleted_layer = head_doc.create(frame, NodeKind::Rectangle, "Gone", 0.0, 0.0, 10.0, 10.0).unwrap();
    let guid = head_doc.node(deleted_layer).unwrap().guid;
    assert!(!guid.is_zero());
    let mut create = make_rect_change(deleted_layer, frame, "Gone");
    if let Change::Create { props, .. } = &mut create {
        props.push((Prop::Guid, Json::of(&guid).unwrap()));
    }
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create] })));
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: deleted_layer }] })));
    // A layer still present in the head.
    let present = NodeId((u64::from(editor) << 32) | 11);
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(present, frame, "Here")] })));
    let mut saved = s.state().unwrap();
    saved.branch_deleted_guids.get_mut("b1").unwrap().insert(present, NodeGuid(99));
    let mut restored = Server::restore(saved, "tok", Limits::default()).unwrap();
    let after = restored.state().unwrap();
    assert!(!after.branch_deleted_guids["b1"].contains_key(&present), "stale tombstone for a head layer dropped: {:?}", after.branch_deleted_guids);
    assert_eq!(after.branch_deleted_guids["b1"].get(&deleted_layer), Some(&guid), "the real tombstone stays");
    // Its tokenless restoration still rejoins the original token after the restart.
    let mut h = hello("Legacy");
    h.client_version = crate::message::client_version().replace(" node-guid", "");
    let (legacy_id, _) = restored.join(h).unwrap();
    let out = restored.receive(
        legacy_id,
        ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(deleted_layer, frame, "Gone")] })),
    );
    assert!(
        out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Rejected { .. }))),
        "restoration accepted: {out:?}"
    );
    let saved2 = restored.state().unwrap();
    assert!(
        saved2.branches[0]
            .head_diff
            .iter()
            .any(|c| matches!(c, Change::Create { id, props, .. } if *id == deleted_layer && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&guid).unwrap()))),
        "restored with its token: {:?}",
        saved2.branches[0].head_diff
    );
}

/// Branch tombstones stay capped on every path that grows them: a saved state over the cap
/// restores capped (lowest first), and an update-from-main deleting another layer past the cap
/// keeps it capped instead of persisting the excess past the next compaction.
#[test]
fn branch_tombstones_stay_capped_through_restore_and_update_from_main() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let editor = join_editor(&mut s, "Ada");
    s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    let layer = NodeId((u64::from(editor) << 32) | 10);
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(layer, frame, "Card")] })));
    let mut saved = s.state().unwrap();
    let base_id = 1_000_000u64;
    saved
        .branch_deleted_guids
        .insert("b1".into(), (0..MAX_DELETED as u64 + 10).map(|i| (NodeId(base_id + i), NodeGuid(u128::from(i) + 1000))).collect());
    let mut restored = Server::restore(saved, "tok", Limits::default()).unwrap();
    let ids = |srv: &Server| -> Vec<NodeId> { srv.state().unwrap().branch_deleted_guids["b1"].keys().copied().collect() };
    let kept = ids(&restored);
    assert_eq!(kept.len(), MAX_DELETED, "restore caps the saved tombstones");
    assert_eq!(kept[0], NodeId(base_id + 10), "the lowest went first");
    let editor2 = join_editor(&mut restored, "Bo");
    let out = restored.receive(
        editor2,
        ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
            id: "b1".into(),
            base_changes: Vec::new(),
            head_changes: vec![Change::Delete { id: layer }],
        })),
    );
    assert!(
        out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Rejected { .. }))),
        "update accepted: {out:?}"
    );
    let kept = ids(&restored);
    assert_eq!(kept.len(), MAX_DELETED, "update-from-main stays capped");
    assert!(kept.contains(&layer), "the newly deleted layer is remembered");
    assert!(!kept.contains(&NodeId(base_id + 10)), "the next lowest went instead");
}

/// Base and head tombstones stay apart: main's layer X(g1) is replaced on the branch by
/// X(g2), the branch layer is deleted (head tombstone g2), main deletes its X(g1) and the
/// branch updates from main with only a base deletion. The base capture must not overwrite
/// the head tombstone — a later tokenless branch undo rejoins g2 (the head layer's token),
/// never g1 (the base layer's).
#[test]
fn update_from_main_keeps_base_and_head_tombstone_tokens_apart() {
    let (d, _, frame, rect) = doc();
    let g1 = d.node(rect).unwrap().guid;
    let g2 = NodeGuid(43_000_002);
    assert!(!g1.is_zero() && g1 != g2);
    let mut s = Server::new(d.clone(), "tok", Limits::default());
    let (editor, out) = join_as(&mut s, hello("Ada"), Access::Edit);
    let welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, w @ ServerMsg::Welcome { .. }) => Some(w),
            _ => None,
        })
        .unwrap();
    let mut client = Client::join(welcome).unwrap();
    s.receive(editor, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    // Branch replaces X(g1) with X(g2), then deletes it.
    let mut replacement = make_rect_change(rect, frame, "Rect");
    if let Change::Create { props, .. } = &mut replacement {
        props.push((Prop::Guid, Json::of(&g2).unwrap()));
    }
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: rect }, replacement] })));
    s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: rect }] })));
    // Main deletes its X(g1).
    let mut main_doc = client.document().clone();
    main_doc.remove(rect).unwrap();
    let msg = client.edit(&main_doc).unwrap().expect("the main deletion");
    s.receive(editor, msg);
    // Update from main: the deletion lands on the base only (the head already deleted X).
    let out = s.receive(
        editor,
        ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
            id: "b1".into(),
            base_changes: vec![Change::Delete { id: rect }],
            head_changes: Vec::new(),
        })),
    );
    assert!(
        out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Rejected { .. }))),
        "update accepted: {out:?}"
    );
    let saved = s.state().unwrap();
    assert_eq!(saved.branch_deleted_guids["b1"].get(&rect), Some(&g2), "head tombstone is the replacement's token");
    assert_eq!(saved.branch_base_deleted_guids["b1"].get(&rect), Some(&g1), "base tombstone is main's token");
    let restored = Server::restore(saved.clone(), "tok", Limits::default()).unwrap();
    assert_eq!(restored.state().unwrap(), saved, "the split tombstones persist through save/restore");
    // A legacy peer's tokenless undo on the branch rejoins the head token, g2 — not g1.
    let mut h = hello("Legacy");
    h.client_version = crate::message::client_version().replace(" node-guid", "");
    let (legacy_id, _) = s.join(h).unwrap();
    let out =
        s.receive(legacy_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(rect, frame, "Rect")] })));
    let carries = |g: &NodeGuid| {
        out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branch(ev)) if *to == editor && matches!(&**ev, BranchEvent::Edited { changes, .. } if changes.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == rect && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(g).unwrap()))))))
    };
    assert!(carries(&g2), "the restoration rejoins the head token g2: {out:?}");
    assert!(!carries(&g1), "and never the base token g1: {out:?}");
}

/// A delete-create-delete branch edit nets to deleting the original layer in the canonical
/// diff, but its tombstone is the recreated layer's token: that delta rides in the journal
/// entry, so replaying it restores the same tombstone (and a tokenless restoration after
/// recovery rejoins the same token as before the restart).
#[test]
fn a_delete_create_delete_edit_keeps_its_tombstone_token_through_journal_replay() {
    let (d, _, frame, rect) = doc();
    let g1 = d.node(rect).unwrap().guid;
    let g2 = NodeGuid(43_000_003);
    assert!(!g1.is_zero() && g1 != g2);
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    let initial = s.state().unwrap();
    s.journaling(true);
    s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    let mut replacement = make_rect_change(rect, frame, "Rect");
    if let Change::Create { props, .. } = &mut replacement {
        props.push((Prop::Guid, Json::of(&g2).unwrap()));
    }
    s.receive(
        a,
        ClientMsg::Branch(Box::new(BranchReq::Edit {
            id: "b1".into(),
            changes: vec![Change::Delete { id: rect }, replacement, Change::Delete { id: rect }],
        })),
    );
    let source = s.state().unwrap();
    assert_eq!(source.branch_deleted_guids["b1"].get(&rect), Some(&g2), "live tombstone is the recreated token");
    let journal = s.take_journal();
    assert!(
        journal.iter().any(|j| matches!(j, Journal::BranchEdit { deleted_guids, .. } if deleted_guids.get(&rect) == Some(&g2))),
        "the journal entry carries the tombstone delta: {journal:?}"
    );
    let mut replayed = Server::restore(initial, "tok", Limits::default()).unwrap();
    for entry in journal {
        replayed.replay(entry).unwrap();
    }
    let replayed_state = replayed.state().unwrap();
    assert_eq!(replayed_state.branch_deleted_guids["b1"].get(&rect), Some(&g2), "after replay the tombstone is still g2, not g1");
    assert_eq!(replayed_state, source, "and the whole state matches the unrestarted server");
    // Tokenless restoration after recovery rejoins g2, exactly as it would have without one.
    let mut h = hello("Legacy");
    h.client_version = crate::message::client_version().replace(" node-guid", "");
    let (legacy_id, _) = replayed.join(h).unwrap();
    let out = replayed
        .receive(legacy_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(rect, frame, "Rect")] })));
    // The legacy author's own ack has the token stripped (it can't decode the property);
    // acceptance is the Edited echo, and the server head below proves which token rejoined.
    assert!(
        out.iter().any(|o| matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Edited { changes, .. } if changes.iter().any(|c| matches!(c, Change::Create { id, .. } if *id == rect))))),
        "restoration accepted after recovery: {out:?}"
    );
    let saved = replayed.state().unwrap();
    assert!(
        saved.branches[0]
            .head_diff
            .iter()
            .any(|c| matches!(c, Change::Set { id, prop: Prop::Guid, value } if *id == rect && *value == Json::of(&g2).unwrap())),
        "restored with g2 after recovery: {:?}",
        saved.branches[0].head_diff
    );
}

/// The same netting on an update-from-main's head changes: the head delta in the journal
/// entry carries the recreated-then-deleted layer's token through replay.
#[test]
fn a_delete_create_delete_update_keeps_its_tombstone_token_through_journal_replay() {
    let (d, _, frame, rect) = doc();
    let g1 = d.node(rect).unwrap().guid;
    let g2 = NodeGuid(43_000_004);
    assert!(!g1.is_zero() && g1 != g2);
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    let initial = s.state().unwrap();
    s.journaling(true);
    s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    let mut replacement = make_rect_change(rect, frame, "Rect");
    if let Change::Create { props, .. } = &mut replacement {
        props.push((Prop::Guid, Json::of(&g2).unwrap()));
    }
    let out = s.receive(
        a,
        ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
            id: "b1".into(),
            base_changes: Vec::new(),
            head_changes: vec![Change::Delete { id: rect }, replacement, Change::Delete { id: rect }],
        })),
    );
    assert!(
        out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Rejected { .. }))),
        "update accepted: {out:?}"
    );
    let source = s.state().unwrap();
    assert_eq!(source.branch_deleted_guids["b1"].get(&rect), Some(&g2), "live head tombstone is g2");
    let journal = s.take_journal();
    assert!(
        journal.iter().any(|j| matches!(j, Journal::BranchUpdateFromMain { head_deleted_guids, .. } if head_deleted_guids.get(&rect) == Some(&g2))),
        "the journal entry carries the head delta: {journal:?}"
    );
    let mut replayed = Server::restore(initial, "tok", Limits::default()).unwrap();
    for entry in journal {
        replayed.replay(entry).unwrap();
    }
    assert_eq!(replayed.state().unwrap(), source, "replay keeps g2 and the whole state");
}

/// A branch edit that only creates and deletes a layer in one batch nets to an empty
/// document diff, but it commits anyway: the new tombstone is lasting state another editor's
/// restoration depends on. A truly no-op edit (no document change, no tombstone change)
/// still echoes without a revision or a journal entry.
#[test]
fn a_create_delete_only_branch_edit_commits_its_tombstone() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    s.journaling(true);
    s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    let added = NodeId((u64::from(a) << 32) | 21);
    let guid = NodeGuid(44_000_001);
    let mut create = make_rect_change(added, frame, "Temp");
    if let Change::Create { props, .. } = &mut create {
        props.push((Prop::Guid, Json::of(&guid).unwrap()));
    }
    let out = s.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create, Change::Delete { id: added }] })));
    assert!(
        out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branch(ev)) if *to == a && matches!(&**ev, BranchEvent::Edited { rev: 1, .. }))),
        "committed at rev 1 despite the empty document diff: {out:?}"
    );
    let saved = s.state().unwrap();
    assert_eq!(saved.branches[0].rev, 1);
    assert_eq!(saved.branch_deleted_guids["b1"].get(&added), Some(&guid), "the tombstone committed");
    // A full no-op (same-value rename) echoes at the same revision and journals nothing.
    let out = s.receive(
        a,
        ClientMsg::Branch(Box::new(BranchReq::Edit {
            id: "b1".into(),
            changes: vec![Change::Set { id: frame, prop: Prop::Name, value: Json::of("Frame").unwrap() }],
        })),
    );
    assert!(
        out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branch(ev)) if *to == a && matches!(&**ev, BranchEvent::Edited { rev: 1, changes, .. } if changes.is_empty()))),
        "no-op echoed at rev 1: {out:?}"
    );
    let journal = s.take_journal();
    assert_eq!(journal.iter().filter(|j| matches!(j, Journal::BranchEdit { .. })).count(), 1, "only the tombstone commit was journaled: {journal:?}");
    // Another editor can restore the layer by id, rejoining its token.
    let b = join_editor(&mut s, "Bo");
    let out = s.receive(b, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(added, frame, "Temp")] })));
    assert!(
        out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branch(ev)) if *to == b && matches!(&**ev, BranchEvent::Edited { changes, .. } if changes.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&guid).unwrap())))))),
        "restoration accepted with the tombstone token: {out:?}"
    );
}

/// A branch created with an initial head diff that creates and deletes a layer in the
/// editor's own space: the live branch remembers the tombstone, and the journal keeps it
/// (as metadata beside the canonical creation entry, whose net diffs show neither operation),
/// so journal-only recovery still lets another editor restore the layer by id.
#[test]
fn a_branch_created_with_a_create_delete_diff_keeps_its_tombstone_through_journal_replay() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    let initial = s.state().unwrap();
    s.journaling(true);
    let added = NodeId((u64::from(a) << 32) | 22);
    let guid = NodeGuid(44_000_002);
    let mut create = make_rect_change(added, frame, "Temp");
    if let Change::Create { props, .. } = &mut create {
        props.push((Prop::Guid, Json::of(&guid).unwrap()));
    }
    let out = s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), vec![create, Change::Delete { id: added }]));
    assert!(
        out.iter().any(|o| matches!(o, Outgoing::All(ServerMsg::Branch(ev)) | Outgoing::To(_, ServerMsg::Branch(ev)) | Outgoing::Others(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Created { .. }))),
        "branch created: {out:?}"
    );
    let source = s.state().unwrap();
    assert_eq!(source.branch_deleted_guids["b1"].get(&added), Some(&guid), "live branch remembers the tombstone");
    let journal = s.take_journal();
    assert!(
        journal
            .iter()
            .any(|j| matches!(j, Journal::BranchCreateDeletedGuids { head_deleted_guids, .. } if head_deleted_guids.get(&added) == Some(&guid))),
        "the creation's tombstones ride in the journal: {journal:?}"
    );
    let mut replayed = Server::restore(initial, "tok", Limits::default()).unwrap();
    for entry in journal {
        replayed.replay(entry).unwrap();
    }
    assert_eq!(replayed.state().unwrap(), source, "journal-only recovery keeps the tombstone");
    let b = join_editor(&mut replayed, "Bo");
    let out =
        replayed.receive(b, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(added, frame, "Temp")] })));
    assert!(
        out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branch(ev)) if *to == b && matches!(&**ev, BranchEvent::Edited { changes, .. } if changes.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&guid).unwrap())))))),
        "another editor restores it after recovery, token rejoined: {out:?}"
    );
}

/// A snapshot's recorded branch tombstones are the only truth: main gaining an explicit-zero
/// layer after the branch was made makes the saved main-to-base diff read as a deletion, but
/// the branch never deleted that layer. Restore must not capture it as a base tombstone —
/// a legacy update-from-main then derives on both sides, identically before and after restart.
#[test]
fn a_snapshot_does_not_invent_base_tombstones_from_later_main_layers() {
    let (d, _, frame, rect) = doc();
    let mut main0 = d.clone();
    main0.remove(rect).unwrap();
    let mut s = Server::new(main0, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), Vec::new()));
    // Main gains the explicit-zero layer after the branch was made.
    let x = NodeId((u64::from(a) << 32) | 77);
    let mut create = make_rect_change(x, frame, "X");
    if let Change::Create { props, .. } = &mut create {
        props.push((Prop::Guid, Json::of(&NodeGuid::ZERO).unwrap()));
    }
    s.receive(a, ClientMsg::Changes { base_seq: s.seq(), batch_id: 9001, changes: vec![create] });
    assert_eq!(s.document().node(x).unwrap().guid, NodeGuid::ZERO);
    let saved = s.state().unwrap();
    let mut restored = Server::restore(saved, "tok", Limits::default()).unwrap();
    assert!(!restored.state().unwrap().branch_base_deleted_guids["b1"].contains_key(&x), "the wire diff's Delete did not become a base tombstone");
    assert!(!restored.state().unwrap().branch_deleted_guids["b1"].contains_key(&x));
    // Identical tokenless legacy updates on the live and the restored server.
    for srv in [&mut s, &mut restored] {
        let mut h = hello("Legacy");
        h.client_version = crate::message::client_version().replace(" node-guid", "");
        let (legacy_id, _) = srv.join(h).unwrap();
        let tokenless = make_rect_change(x, frame, "X");
        let out = srv.receive(
            legacy_id,
            ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain {
                id: "b1".into(),
                base_changes: vec![tokenless.clone()],
                head_changes: vec![tokenless],
            })),
        );
        assert!(
            out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(&**ev, BranchEvent::Rejected { .. }))),
            "legacy update accepted: {out:?}"
        );
    }
    assert_eq!(restored.state().unwrap(), s.state().unwrap(), "restart changed no identities (both sides derived the same token)");
    let st = restored.state().unwrap();
    assert!(
        st.branches[0]
            .base_diff
            .iter()
            .any(|c| matches!(c, Change::Set { id, prop: Prop::Guid, value } if *id == x && *value != Json::of(&NodeGuid::ZERO).unwrap())),
        "base holds the derived token, not the snapshot zero: {:?}",
        st.branches[0].base_diff
    );
    assert!(
        st.branches[0]
            .head_diff
            .iter()
            .all(|c| !matches!(c, Change::Set { id, prop: Prop::Guid, value } if *id == x && *value != Json::of(&NodeGuid::ZERO).unwrap())),
        "head agrees with base (no Guid write against it): {:?}",
        st.branches[0].head_diff
    );
}

/// An interrupted compaction (a newer snapshot in place, the old log replayed over it):
/// `BranchCreate` is skipped because the snapshot already carries the branch, and its
/// creation tombstone delta must be skipped with it — the layer was deleted at creation
/// (g_old), restored with a new token and deleted again before the snapshot, so the
/// snapshot's tombstone (g_new) is the truth and replaying the creation delta over it
/// would resurrect g_old. Journal-only recovery (branch created by the replay) is unaffected.
#[test]
fn replaying_an_old_log_over_a_newer_snapshot_keeps_the_newer_tombstone() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    let initial = s.state().unwrap();
    s.journaling(true);
    let added = NodeId((u64::from(a) << 32) | 31);
    let g_old = NodeGuid(45_000_001);
    let g_new = NodeGuid(45_000_002);
    let mut created = make_rect_change(added, frame, "Temp");
    if let Change::Create { props, .. } = &mut created {
        props.push((Prop::Guid, Json::of(&g_old).unwrap()));
    }
    s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), vec![created, Change::Delete { id: added }]));
    // Restored with a new token, then deleted again: the live tombstone is g_new.
    let mut restored = make_rect_change(added, frame, "Temp");
    if let Change::Create { props, .. } = &mut restored {
        props.push((Prop::Guid, Json::of(&g_new).unwrap()));
    }
    s.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![restored] })));
    s.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![Change::Delete { id: added }] })));
    let source = s.state().unwrap();
    assert_eq!(source.branch_deleted_guids["b1"].get(&added), Some(&g_new), "live tombstone is the new token");
    let journal = s.take_journal();
    // Interrupted compaction: restore the snapshot that already covers everything, then
    // replay the old log over it.
    let mut recovered = Server::restore(source.clone(), "tok", Limits::default()).unwrap();
    for entry in journal {
        recovered.replay(entry).unwrap();
    }
    assert_eq!(
        recovered.state().unwrap().branch_deleted_guids["b1"].get(&added),
        Some(&g_new),
        "the creation delta did not overwrite the newer tombstone"
    );
    assert_eq!(recovered.state().unwrap(), source, "and the whole state is the snapshot's");
    // Journal-only recovery over the pre-branch snapshot still applies the creation delta.
    let mut replayed = Server::restore(initial, "tok", Limits::default()).unwrap();
    let journal = {
        // Rebuild the journal from a fresh run of the same creation to replay from scratch.
        let mut again = Server::new(doc().0, "tok", Limits::default());
        let a2 = join_editor(&mut again, "Ada");
        again.journaling(true);
        let mut created2 = make_rect_change(added, frame, "Temp");
        if let Change::Create { props, .. } = &mut created2 {
            props.push((Prop::Guid, Json::of(&g_old).unwrap()));
        }
        // The added id sits in the first editor's space; the second run's editor is also id 1.
        again.receive(a2, create_req("b1", "B", again.seq(), Vec::new(), vec![created2, Change::Delete { id: added }]));
        again.take_journal()
    };
    for entry in journal {
        replayed.replay(entry).unwrap();
    }
    assert_eq!(
        replayed.state().unwrap().branch_deleted_guids["b1"].get(&added),
        Some(&g_old),
        "a branch created by this replay takes its creation tombstone"
    );
    // And a tokenless restoration after the interrupted-compaction recovery rejoins g_new.
    let mut h = hello("Legacy");
    h.client_version = crate::message::client_version().replace(" node-guid", "");
    let (legacy_id, _) = recovered.join(h).unwrap();
    recovered
        .receive(legacy_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(added, frame, "Temp")] })));
    let saved = recovered.state().unwrap();
    assert!(
        saved.branches[0]
            .head_diff
            .iter()
            .any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&g_new).unwrap()))),
        "restored with the snapshot's token: {:?}",
        saved.branches[0].head_diff
    );
}

/// The same gate on the tombstone-only-edit route: a branch created with `[Create X(g1),
/// Delete X]`, then a `[Create X(g2), Delete X]` edit commits g2 at rev 1; a snapshot
/// covering rev 1 followed by replay of the old log must keep g2 (the creation delta is
/// skipped for a snapshot-carried branch, exactly as its skipped creation entry is), and a
/// tokenless restoration after recovery rejoins g2.
#[test]
fn replaying_an_old_log_over_a_snapshot_keeps_a_tombstone_only_edits_token() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    s.journaling(true);
    let added = NodeId((u64::from(a) << 32) | 32);
    let g1 = NodeGuid(45_000_011);
    let g2 = NodeGuid(45_000_012);
    let create_with = |guid: NodeGuid| {
        let mut c = make_rect_change(added, frame, "Temp");
        if let Change::Create { props, .. } = &mut c {
            props.push((Prop::Guid, Json::of(&guid).unwrap()));
        }
        c
    };
    s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), vec![create_with(g1), Change::Delete { id: added }]));
    s.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create_with(g2), Change::Delete { id: added }] })));
    let source = s.state().unwrap();
    assert_eq!(source.branches[0].rev, 1, "the tombstone-only edit committed at rev 1");
    assert_eq!(source.branch_deleted_guids["b1"].get(&added), Some(&g2), "live tombstone is g2");
    let journal = s.take_journal();
    let mut recovered = Server::restore(source.clone(), "tok", Limits::default()).unwrap();
    for entry in journal {
        recovered.replay(entry).unwrap();
    }
    assert_eq!(recovered.state().unwrap().branch_deleted_guids["b1"].get(&added), Some(&g2), "the creation delta did not overwrite g2 with g1");
    assert_eq!(recovered.state().unwrap(), source);
    let mut h = hello("Legacy");
    h.client_version = crate::message::client_version().replace(" node-guid", "");
    let (legacy_id, _) = recovered.join(h).unwrap();
    recovered
        .receive(legacy_id, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![make_rect_change(added, frame, "Temp")] })));
    let saved = recovered.state().unwrap();
    assert!(
        saved.branches[0]
            .head_diff
            .iter()
            .any(|c| matches!(c, Change::Create { id, props, .. } if *id == added && props.iter().any(|(p, v)| *p == Prop::Guid && *v == Json::of(&g2).unwrap()))),
        "tokenless restoration after recovery rejoins g2: {:?}",
        saved.branches[0].head_diff
    );
}

/// The creation marker is consumed when its delta applies: replaying the same journal a
/// second time on the same server instance skips the branch creation (it exists) and the
/// edits (revision guard), and must not reapply the creation tombstones over the newer
/// token the first replay (and the live server) settled on.
#[test]
fn replaying_the_same_journal_twice_does_not_reapply_creation_tombstones() {
    let (d, _, frame, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join_editor(&mut s, "Ada");
    let initial = s.state().unwrap();
    s.journaling(true);
    let added = NodeId((u64::from(a) << 32) | 33);
    let g1 = NodeGuid(45_000_021);
    let g2 = NodeGuid(45_000_022);
    let create_with = |guid: NodeGuid| {
        let mut c = make_rect_change(added, frame, "Temp");
        if let Change::Create { props, .. } = &mut c {
            props.push((Prop::Guid, Json::of(&guid).unwrap()));
        }
        c
    };
    s.receive(a, create_req("b1", "B", s.seq(), Vec::new(), vec![create_with(g1), Change::Delete { id: added }]));
    s.receive(a, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create_with(g2), Change::Delete { id: added }] })));
    let source = s.state().unwrap();
    assert_eq!(source.branch_deleted_guids["b1"].get(&added), Some(&g2), "live tombstone is g2");
    let journal = s.take_journal();
    let mut recovered = Server::restore(initial, "tok", Limits::default()).unwrap();
    for entry in journal.clone() {
        recovered.replay(entry).unwrap();
    }
    assert_eq!(recovered.state().unwrap(), source, "the first replay recovers the live state");
    for entry in journal {
        recovered.replay(entry).unwrap();
    }
    assert_eq!(recovered.state().unwrap().branch_deleted_guids["b1"].get(&added), Some(&g2), "the second replay did not reapply the creation delta");
    assert_eq!(recovered.state().unwrap(), source, "and the whole state is unchanged");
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
fn an_older_editor_keeps_shared_branches_until_one_is_under_review() {
    use figcraft_doc::branch_review::Decision;
    let (d, _, frame, _) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let ada = join_editor(&mut server, "Ada");
    server.receive(ada, create_req("b1", "Header", server.seq(), Vec::new(), Vec::new()));
    server.receive(ada, create_req("b2", "Footer", server.seq(), Vec::new(), Vec::new()));
    // With no branch under review, an older build gets the branches as it always did, and
    // nothing about reviews it can't read.
    let (old, out) = join_as(&mut server, older_hello("Old"), Access::Edit);
    assert!(out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branches(list)) if *to == old && list.len() == 2)));
    let review_event = |o: &Outgoing, to: u32| matches!(o, Outgoing::To(t, ServerMsg::Branch(ev)) if *t == to && matches!(**ev, BranchEvent::ReviewsReady | BranchEvent::Reviews { .. } | BranchEvent::Reviewed { .. }));
    assert!(!out.iter().any(|o| review_event(o, old)));
    // It merges its way: the main edit, then the branch's state.
    let edit = ClientMsg::Changes {
        base_seq: server.seq(),
        batch_id: 1,
        changes: vec![Change::Set { id: frame, prop: Prop::Name, value: Json::of("Merged header").unwrap() }],
    };
    server.receive(old, edit);
    let merged = server.receive(old, ClientMsg::Branch(Box::new(BranchReq::SetState { id: "b1".into(), status: BranchStatus::Merged })));
    assert!(merged.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branch(ev)) if *to == ada && matches!(**ev, BranchEvent::State { status: BranchStatus::Merged, .. }))));
    assert_eq!(server.document().node(frame).unwrap().name, "Merged header");
    // No review starts while it is here: it couldn't wait for one before merging.
    let refused = server.receive(ada, review_req("b2", "Lee", Decision::Requested));
    assert!(matches!(&refused[..], [Outgoing::To(to, ServerMsg::Branch(ev))] if *to == ada && matches!(**ev, BranchEvent::ReviewRejected { .. })));
    assert!(server.state().unwrap().reviews.get("b2").is_none_or(|rows| rows.is_empty()));
    // Once it has left, reviews start, and the older build comes back to main alone.
    server.leave(old);
    let accepted = server.receive(ada, review_req("b2", "Lee", Decision::Requested));
    assert!(accepted.iter().any(|o| review_event(o, ada)));
    let (again, out) = join_as(&mut server, older_hello("Old"), Access::Edit);
    assert!(!out.iter().any(|o| matches!(o, Outgoing::To(to, ServerMsg::Branches(_)) if *to == again)));
    assert!(!out.iter().any(|o| review_event(o, again)));
    // A current editor never merges in two steps.
    let two_step = server.receive(ada, ClientMsg::Branch(Box::new(BranchReq::SetState { id: "b2".into(), status: BranchStatus::Merged })));
    assert!(is_rejected(&two_step, ada));
}

#[test]
fn older_viewers_and_commenters_do_not_hold_reviews_up() {
    use figcraft_doc::branch_review::Decision;
    let (d, ..) = doc();
    let mut server = Server::new(d, "tok", Limits::default());
    let ada = join_editor(&mut server, "Ada");
    server.receive(ada, create_req("b", "Header", server.seq(), Vec::new(), Vec::new()));
    // They can't merge at all, so they stay connected while a review starts.
    let (viewer, _) = join_as(&mut server, older_hello("Val"), Access::View);
    let (commenter, _) = join_as(&mut server, older_hello("Cam"), Access::Comment);
    let out = server.receive(ada, review_req("b", "Lee", Decision::Requested));
    assert!(!out.iter().any(|o| matches!(o, Outgoing::To(_, ServerMsg::Branch(ev)) if matches!(**ev, BranchEvent::ReviewRejected { .. }))));
    assert!(server.state().unwrap().reviews.get("b").is_some_and(|rows| rows.contains_key("Lee")));
    assert!(server.peers().any(|p| p.client_id == viewer) && server.peers().any(|p| p.client_id == commenter));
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

#[test]
fn a_main_only_editor_still_resumes_after_a_restart() {
    let (doc, _, _, _) = doc();
    let mut server = Server::new(doc, "tok", Limits::default());
    let owner = join_editor(&mut server, "Owner");
    server.receive(owner, create_req("b", "Branch", server.seq(), vec![], vec![]));
    server.receive(owner, review_req("b", "Lee", figcraft_doc::branch_review::Decision::Requested));
    let older = || {
        let mut h = hello("Older editor");
        h.client_version = h.client_version.split_whitespace().filter(|w| *w != crate::message::BRANCH_REVIEWS).collect::<Vec<_>>().join(" ");
        h
    };
    let before = server.state().unwrap();
    server.journaling(true);
    let (old, _) = join_as(&mut server, older(), Access::Edit);
    let (session, seq) = (before.session, server.seq());
    let back = |client_id| Hello { resume: Some(crate::message::Resume { session, client_id, seq, secret: 7 }), ..older() };
    // Restarted from a snapshot taken since, or from an older one and the journal.
    let from_snapshot = Server::restore(server.state().unwrap(), "tok", Limits::default()).unwrap();
    let mut from_journal = Server::restore(before, "tok", Limits::default()).unwrap();
    for entry in server.take_journal() {
        from_journal.replay(entry).unwrap();
    }
    for mut restarted in [from_snapshot, from_journal] {
        assert!(restarted.join_as(back(old), Access::Edit).is_ok(), "admitted without branches, it may come back");
        // Without that record, an older editor's queue could hold half of a branch merge.
        assert!(restarted.join_as(back(owner), Access::Edit).is_err());
    }
}

#[test]
fn review_responses_belong_to_the_invited_editor() {
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (doc, _, frame, _) = doc();
    let mut server = Server::new(doc, "tok", Limits::default());
    let owner = join_editor(&mut server, "Owner");
    let lee = join_editor(&mut server, "Lee");
    let (viewer, _) = join_as(&mut server, hello("Lee"), Access::View);
    server.receive(owner, create_req("b", "Branch", server.seq(), vec![], vec![]));
    let request = |decision| {
        ClientMsg::Branch(Box::new(BranchReq::Review {
            id: "b".into(),
            reviewer: "Lee".into(),
            review: BranchReview { decision, note: String::new() },
        }))
    };
    server.receive(owner, request(Decision::Requested));
    let mut old_hello = hello("Older editor");
    old_hello.client_version =
        old_hello.client_version.split_whitespace().filter(|w| *w != crate::message::BRANCH_REVIEWS).collect::<Vec<_>>().join(" ");
    let (old, welcome) = join_as(&mut server, old_hello, Access::Edit);
    assert!(!welcome.iter().any(|o| matches!(o, Outgoing::To(_, ServerMsg::Branches(_)))));
    let split_merge = ClientMsg::Branch(Box::new(BranchReq::SetState { id: "b".into(), status: BranchStatus::Merged }));
    let edit_main = |seq, batch, name: &str| ClientMsg::Changes {
        base_seq: seq,
        batch_id: batch,
        changes: vec![Change::Set { id: frame, prop: Prop::Name, value: Json::of(name).unwrap() }],
    };
    server.receive(old, edit_main(server.seq(), 1, "Before decision"));
    assert_eq!(server.document().node(frame).unwrap().name, "Before decision");
    server.receive(lee, request(Decision::ChangesRequested));
    assert!(server.receive(old, split_merge.clone()).is_empty());
    let untagged = edit_main(server.seq(), 2, "After decision");
    let before = server.seq();
    server.receive(old, untagged.clone());
    assert_eq!(server.seq(), before + 1);
    assert_eq!(server.document().node(frame).unwrap().name, "After decision");
    assert!(server.receive(old, split_merge).is_empty());
    assert_eq!(server.state().unwrap().branches[0].status, BranchStatus::Active);
    let seq = server.seq();
    server.receive(owner, untagged);
    assert_eq!(server.seq(), seq + 1, "current editors can still edit main");
    let pending = server.state().unwrap();
    for peer in [owner, viewer] {
        let out = server.receive(peer, request(Decision::Approved));
        assert!(matches!(&out[..], [Outgoing::To(to, ServerMsg::Branch(ev))] if *to == peer && matches!(**ev, BranchEvent::ReviewRejected { .. })));
        assert_eq!(server.state().unwrap(), pending);
    }
    server.journaling(true);
    server.receive(lee, request(Decision::Approved));
    let mut restored = Server::restore(pending, "tok", Limits::default()).unwrap();
    for entry in server.take_journal() {
        restored.replay(entry).unwrap();
    }
    assert_eq!(restored.state().unwrap().reviews["b"]["Lee"].decision, Decision::Approved);

    // Main and branch state also recover together when the server has only its journal.
    server.receive(
        owner,
        ClientMsg::Merge {
            id: "b".into(),
            rev: server.state().unwrap().branches[0].rev,
            confirmed: false,
            base_seq: server.seq(),
            batch_id: 3,
            changes: vec![],
        },
    );
    let entries = server.take_journal();
    assert!(matches!(&entries[..], [Journal::BranchMerge { .. }]));
    for entry in entries {
        restored.replay(entry).unwrap();
    }
    assert_eq!(restored.state().unwrap(), server.state().unwrap());
}

#[test]
fn legacy_resume_requires_a_known_main_only_connection() {
    let (doc, ..) = doc();
    let mut server = Server::new(doc, "tok", Limits::default());
    let owner = join_editor(&mut server, "Owner");
    server.receive(owner, create_req("b", "Draft", 0, vec![], vec![]));
    server.receive(owner, review_req("b", "Lee", figcraft_doc::branch_review::Decision::Requested));
    let mut legacy = Hello { client_version: "0.19 branches".into(), ..hello("Guest") };
    let (id, welcome) = server.join(legacy.clone()).unwrap();
    let Some(Outgoing::To(_, w)) = welcome.into_iter().next() else { panic!("no welcome") };
    legacy.resume = Some(Client::join(w).unwrap().resume());
    server.leave(id);
    assert_eq!(server.join(legacy.clone()).unwrap().0, id);
    // A snapshot without the record (written before it was kept) cannot tell: a previously
    // issued ID might have queued a split merge after an upgrade.
    let mut state = server.state().unwrap();
    assert!(state.main_only.contains(&id));
    state.main_only.clear();
    let mut restarted = Server::restore(state, "tok", Limits::default()).unwrap();
    assert!(matches!(restarted.join(legacy.clone()), Err(ServerMsg::Refused { .. })));
    legacy.resume = None;
    assert!(restarted.join(legacy).is_ok());
}

#[test]
fn capacity_refused_branch_merge_leaves_no_checkpoint_on_snapshot_resume() {
    let (doc, _, frame, rect) = doc();
    let mut server = Server::new(doc, "tok", Limits { max_log_batches: 0, ..Default::default() });
    let (peer, out) = server.join(hello("Ada")).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    let mut c = Client::join(welcome).unwrap();
    server.receive(peer, create_req("b", "Draft", 0, vec![], vec![]));
    let rev = server.state().unwrap().branches[0].rev;
    let mut doc = c.document().clone();
    doc.node_mut(rect).unwrap().name = "Branch edit".into();
    let Some(ClientMsg::Merge { batch_id, .. }) = c.merge_branch(&doc, "b", rev, false).unwrap() else { panic!() };
    // Capacity is checked by the hub before the merge is admitted. Its reply is lost.
    server.journaling(true);
    let out = server.refuse_batch(peer, batch_id, "File capacity reached".into(), vec![]);
    assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Reject { .. })]));
    assert!(matches!(server.take_journal().as_slice(), [Journal::Refused { .. }]));
    // An edit made after it waits for the merge's decision.
    doc.node_mut(frame).unwrap().name = "Smaller edit".into();
    assert!(c.edit(&doc).unwrap().is_none());
    server.leave(peer);
    let ClientMsg::Hello(h) = c.reconnect(hello("Ada")) else { panic!() };
    let (peer, out) = server.join(h).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    for msg in c.receive(welcome, &crate::NoRecompute).unwrap() {
        server.receive(peer, msg);
    }
    assert!(c.take_merges().is_empty());
    assert_eq!(c.document().node(frame).unwrap().name, "Smaller edit");
    assert_eq!(server.document().node(frame).unwrap().name, "Smaller edit", "sent once the merge was refused");
    assert_ne!(c.document().node(rect).unwrap().name, "Branch edit");
    assert_eq!(server.state().unwrap().branches[0].status, BranchStatus::Active);
}

#[test]
fn a_frame_deleted_once_a_refused_merge_emptied_it_keeps_its_layers_on_main() {
    // The merge moves the rectangle out of the frame, or deletes it; the frame, empty then, is
    // deleted while the merge waits for its decision.
    let moved = |d: &mut Document, page: NodeId, rect: NodeId| d.reparent(rect, page, None).unwrap();
    let deleted = |d: &mut Document, _: NodeId, rect: NodeId| d.remove(rect).unwrap();
    for merge in [&moved as &dyn Fn(&mut Document, NodeId, NodeId), &deleted] {
        let (server, _, page, frame, rect) = after_a_refused_merge(merge, &|d, _, frame| d.remove(frame).unwrap());
        // Here the frame still holds the rectangle: deleting it would delete a layer nobody deleted.
        assert_eq!(server.document().node(rect).unwrap().parent, Some(frame));
        assert!(server.document().node(frame).is_some());
        assert_eq!(server.document().node(page).unwrap().name, "Renamed page", "what doesn't build on the merge goes out");
    }
}

#[test]
fn a_layer_reordered_where_a_refused_merge_moved_it_keeps_its_old_siblings_order() {
    // The merge moves the rectangle out of the frame, where another layer stays, below the frame
    // on the page; the rectangle is then put above the frame while the merge waits for its
    // decision.
    let moved = |d: &mut Document, page: NodeId, rect: NodeId| {
        for at in [300.0, 400.0, 500.0] {
            d.create(page, NodeKind::Frame, "Later", at, 0.0, 50.0, 50.0).unwrap();
        }
        d.reparent(rect, page, Some(0)).unwrap();
    };
    let (server, _, _, frame, rect) = after_a_refused_merge(&moved, &|d, page, _| {
        let rect = d.node(page).unwrap().children[0];
        d.reparent(rect, page, None).unwrap();
    });
    let kids = &server.document().node(frame).unwrap().children;
    assert_eq!(kids.first(), Some(&rect), "the frame's layers keep their order");
    assert_eq!(server.document().node(rect).unwrap().parent, Some(frame));
}

#[test]
fn a_layer_added_to_a_frame_a_refused_merge_took_a_layer_out_of_stays_beside_it() {
    // The merge deletes the rectangle; a new layer is drawn in its frame while the merge waits.
    let (server, c, _, frame, rect) = after_a_refused_merge(&|d, _, rect| d.remove(rect).unwrap(), &|d, _, frame| {
        d.create(frame, NodeKind::Rectangle, "New", 10.0, 60.0, 20.0, 20.0).unwrap();
    });
    for main in [server.document(), c.document()] {
        let kids = &main.node(frame).unwrap().children;
        assert!(kids.contains(&rect), "the refused merge's deletion is undone");
        assert!(kids.iter().any(|k| main.node(*k).unwrap().name == "New"), "the layer drawn meanwhile is kept");
    }
}

#[test]
fn a_layer_linked_to_a_style_a_refused_merge_brought_links_to_nothing_on_main() {
    // The merge brings a paint style; a layer of main is linked to it while the merge waits.
    let styled = |d: &mut Document, _: NodeId, _: NodeId| {
        let id = d.new_style_id();
        d.styles.push(Style {
            id,
            name: "Brand".into(),
            description: String::new(),
            kind: StyleKind::Paint { paints: Vec::new() },
            bound: Default::default(),
        });
    };
    let (server, c, page, frame, _) = after_a_refused_merge(&styled, &|d, _, frame| {
        let style = d.styles.last().unwrap().id.clone();
        d.node_mut(frame).unwrap().styles.fill = Some(style);
    });
    for main in [server.document(), c.document()] {
        assert!(main.styles.is_empty(), "the style stays with the refused merge");
        assert_eq!(main.node(frame).unwrap().styles.fill, None, "no layer links to a style main lacks");
        assert_eq!(main.node(page).unwrap().name, "Renamed page", "what doesn't build on the merge goes out");
    }
}

/// A server and a client on the test document with one more layer in its frame (above the
/// rectangle): `merge` makes the branch's change (given the page and the rectangle) and merges it;
/// `after` edits main (given the page and the frame) while the merge waits, the page is renamed,
/// and then the server refuses the merge. The client, and the ids: page, frame, rectangle.
fn after_a_refused_merge(
    merge: &dyn Fn(&mut Document, NodeId, NodeId),
    after: &dyn Fn(&mut Document, NodeId, NodeId),
) -> (Server, Client, NodeId, NodeId, NodeId) {
    let (mut doc, page, frame, rect) = doc();
    doc.create(frame, NodeKind::Rectangle, "Other", 60.0, 10.0, 40.0, 40.0).unwrap();
    let mut server = Server::new(doc, "tok", Limits::default());
    let (peer, out) = server.join(hello("Ada")).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    let mut c = Client::join(welcome).unwrap();
    server.receive(peer, create_req("b", "Draft", 0, vec![], vec![]));
    let rev = server.state().unwrap().branches[0].rev;
    let mut doc = c.document().clone();
    merge(&mut doc, page, rect);
    let Some(ClientMsg::Merge { batch_id, .. }) = c.merge_branch(&doc, "b", rev, false).unwrap() else { panic!() };
    after(&mut doc, page, frame);
    assert!(c.edit(&doc).unwrap().is_none());
    doc.node_mut(page).unwrap().name = "Renamed page".into();
    assert!(c.edit(&doc).unwrap().is_none());
    for out in server.refuse_batch(peer, batch_id, "Changes requested".into(), vec![]) {
        let Outgoing::To(_, msg) = out else { continue };
        for msg in c.receive(msg, &crate::NoRecompute).unwrap() {
            server.receive(peer, msg);
        }
    }
    (server, c, page, frame, rect)
}

#[test]
fn a_merge_whose_refusal_the_server_no_longer_remembers_is_not_taken_as_accepted() {
    let (doc, _, _, rect) = doc();
    let mut server = Server::new(doc, "tok", Limits { max_log_batches: 0, ..Default::default() });
    let (peer, out) = server.join(hello("Ada")).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    let mut c = Client::join(welcome).unwrap();
    server.receive(peer, create_req("b", "Draft", 0, vec![], vec![]));
    let rev = server.state().unwrap().branches[0].rev;
    let mut doc = c.document().clone();
    doc.node_mut(rect).unwrap().name = "Branch edit".into();
    let Some(ClientMsg::Merge { batch_id, .. }) = c.merge_branch(&doc, "b", rev, false).unwrap() else { panic!() };
    // Refused, its reply lost; another editor's accepted edit moves the file past what the log
    // keeps, and so many later refusals follow that the merge's is forgotten.
    let _ = server.refuse_batch(peer, batch_id, "File capacity reached".into(), vec![]);
    let (other, out) = server.join(hello("Bo")).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    let mut bo = Client::join(welcome).unwrap();
    let mut theirs = bo.document().clone();
    theirs.name = "Renamed by Bo".into();
    server.receive(other, bo.edit(&theirs).unwrap().unwrap());
    for later in 1..=crate::message::MAX_REFUSED as u64 {
        let _ = server.refuse_batch(peer, batch_id + later, "File capacity reached".into(), vec![]);
    }
    server.leave(peer);
    let ClientMsg::Hello(h) = c.reconnect(hello("Ada")) else { panic!() };
    let (_, out) = server.join(h).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    c.receive(welcome, &crate::NoRecompute).unwrap();
    assert!(c.take_merges().is_empty(), "no merged version of what may have been refused");
    assert_eq!(c.document().name, "Renamed by Bo");
    assert_ne!(c.document().node(rect).unwrap().name, "Branch edit");
    assert_eq!(server.state().unwrap().branches[0].status, BranchStatus::Active);
}

#[test]
fn a_review_whose_decision_would_outgrow_a_message_is_refused_before_it_is_kept() {
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let review = BranchReview { decision: Decision::Requested, note: "Check the spacing. ".repeat(100) };
    let size = |m: ServerMsg| crate::message::encode(&m).unwrap().len();
    // The list of the branch's reviews fits; the decision, which also names its author and the
    // branch's revision, doesn't.
    let list = size(ServerMsg::Branch(Box::new(BranchEvent::Reviews { id: "b".into(), reviewers: [("Lee".to_owned(), review.clone())].into() })));
    let decision = size(ServerMsg::Branch(Box::new(BranchEvent::Reviewed {
        id: "b".into(),
        rev: 2,
        author: 1,
        reviewer: "Lee".into(),
        review: review.clone(),
    })));
    assert!(decision > list);
    let (doc, ..) = doc();
    let mut server = Server::new(doc, "tok", Limits { max_message_bytes: list, ..Default::default() });
    let owner = join_editor(&mut server, "Owner");
    server.receive(owner, create_req("b", "Draft", 0, vec![], vec![]));
    assert!(server.state().unwrap().branches[0].rev < 100 && owner < 100, "the sizes above hold");
    let out = server.receive(owner, ClientMsg::Branch(Box::new(BranchReq::Review { id: "b".into(), reviewer: "Lee".into(), review })));
    assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Branch(e))] if matches!(**e, BranchEvent::ReviewRejected { .. })), "{out:?}");
    assert!(server.state().unwrap().reviews.get("b").is_none_or(|r| r.is_empty()), "nothing was kept");
}

#[test]
fn a_merge_waits_until_earlier_main_edits_are_decided() {
    let (doc, _, _, rect) = doc();
    let mut server = Server::new(doc, "tok", Limits::default());
    let (peer, out) = server.join(hello("Ada")).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    let mut c = Client::join(welcome).unwrap();
    server.receive(peer, create_req("b", "Draft", 0, vec![], vec![]));
    let rev = server.state().unwrap().branches[0].rev;
    // An older main edit already carries the branch's change, so a merge built on it would omit it.
    let mut d = c.document().clone();
    d.node_mut(rect).unwrap().name = "Branch edit".into();
    let Some(ClientMsg::Changes { batch_id, .. }) = c.edit(&d).unwrap() else { panic!() };
    assert!(c.merge_branch(&d, "b", rev, false).is_err());
    for out in server.refuse_batch(peer, batch_id, "refused".into(), vec![]) {
        let Outgoing::To(_, reject) = out else { panic!() };
        c.receive(reject, &crate::NoRecompute).unwrap();
    }
    let Some(ClientMsg::Merge { changes, .. }) = c.merge_branch(&d, "b", rev, false).unwrap() else { panic!() };
    assert!(!changes.is_empty(), "the refused edit's change goes with the merge");
}
