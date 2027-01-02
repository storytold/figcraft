//! The server's ordering and validation, and the client's reconciliation, message by message.

use figcraft_doc::{Document, Node, NodeGuid, NodeId, NodeKind};

use crate::change::{Change, DocProp, Entry, Json, Prop};
use crate::message::{CatchUp, ClientMsg, Hello, PROTOCOL, Presence, ServerMsg, Signal, client_version, reads_design_review, reads_node_guid};
use crate::replica::Mode;
use crate::{Client, Limits, NoRecompute, Outgoing, Server};

fn hello(token: &str) -> Hello {
    let ClientMsg::Hello(h) = Client::hello("f", token, "Ada", "#FF8800") else { panic!("not a hello") };
    h
}

fn doc() -> (Document, NodeId, NodeId) {
    let mut d = Document::new("Shared");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0).unwrap();
    (d, page, frame)
}

/// Join and return the client built from its welcome, told what the server reads (its own
/// signals after the welcome).
fn join(server: &mut Server) -> Client {
    let (id, out) = server.join(hello("tok")).unwrap();
    let mut out = out.into_iter();
    let Some(Outgoing::To(to, welcome)) = out.next() else { panic!("no welcome") };
    assert_eq!(to, id);
    let mut c = Client::join(welcome).unwrap();
    for o in out {
        if let Outgoing::To(to, m @ ServerMsg::Signal { .. }) = o
            && to == id
        {
            c.receive(m, &NoRecompute).unwrap();
        }
    }
    c
}

/// The message the server sends `to` among `out`.
fn for_client(out: &[Outgoing], to: u32) -> Vec<ServerMsg> {
    out.iter()
        .filter_map(|o| match o {
            Outgoing::To(t, m) if *t == to => Some(m.clone()),
            Outgoing::All(m) => Some(m.clone()),
            Outgoing::Others(not, m) if *not != to => Some(m.clone()),
            _ => None,
        })
        .collect()
}

/// A hello whose `client_version` says exactly `version` (what an older or newer build announces).
fn hello_of(version: &str) -> Hello {
    Hello { client_version: version.to_string(), ..hello("tok") }
}

/// The changes an `Accepted` relay or catch-up carries, or none.
fn accepted_changes(msgs: &[ServerMsg]) -> Vec<&Change> {
    msgs.iter()
        .filter_map(|m| match m {
            ServerMsg::Changes(a) => Some(a.changes.iter().collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn edit(c: &mut Client, f: impl FnOnce(&mut Document)) -> ClientMsg {
    let mut d = c.document().clone();
    f(&mut d);
    c.edit(&d).unwrap().expect("a change")
}

#[test]
fn segment_stroke_returns_on_legacy_undo_after_restarting_a_session_or_branch() {
    use crate::message::{BranchEvent, BranchReq};
    use figcraft_doc::{SegmentStroke, VectorNetwork};
    use figcraft_geom::Point;
    // A branch broadcasts its net diff. If a current editor changes or clears the
    // stroke and deletes the vector together, that diff contains just a delete.
    let basic = [(true, false), (false, false), (true, true), (false, true)].map(|(branch, replay)| (branch, replay, None));
    for (branch, replay, change) in basic.into_iter().chain([(true, true, Some(true)), (true, true, Some(false))]) {
        let (mut d, page, _) = doc();
        let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(8.0, 0.0), Point::new(8.0, 5.0)], false);
        let old_kind = Json::of(&NodeKind::Vector { network: net.clone().into() }).unwrap();
        net.segments[1].stroke = Some(SegmentStroke { color: Some(figcraft_doc::color::Color::BLACK), weight: Some(6.0) });
        let id = d.create(page, NodeKind::Vector { network: net.clone().into() }, "Corner", 0.0, 0.0, 8.0, 5.0).unwrap();
        if let Some(painted) = change {
            net.segments[1].stroke = painted.then_some(SegmentStroke { color: None, weight: Some(12.0) });
        }
        let expected = NodeKind::Vector { network: net.into() };
        let mut s = Server::new(d, "tok", Limits::default());
        let older = client_version().replace(" segment-strokes", "");
        let (old, _) = s.join(hello_of(&older)).unwrap();
        let edit = |change| {
            if branch {
                ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![change] }))
            } else {
                ClientMsg::Changes { base_seq: 0, batch_id: 1, changes: vec![change] }
            }
        };
        if branch {
            s.receive(
                old,
                ClientMsg::Branch(Box::new(BranchReq::Create {
                    id: "b1".into(),
                    name: "Work".into(),
                    time: 1_700_000_000,
                    base_seq: 0,
                    base_diff: vec![],
                    head_diff: vec![],
                })),
            );
        }
        let initial = s.state().unwrap();
        s.journaling(true);
        if change.is_some() {
            let current = join(&mut s);
            let set = Change::Set { id, prop: Prop::Kind, value: Json::of(&expected).unwrap() };
            let changes = vec![set, Change::Delete { id }];
            s.receive(current.id(), ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes })));
        } else {
            s.receive(old, edit(Change::Delete { id }));
        }
        let snapshot = if replay { initial } else { s.state().unwrap() };
        let bytes = crate::message::encode(&snapshot).unwrap();
        let log = s.take_journal();
        let mut s = Server::restore(crate::message::decode(&bytes, bytes.len()).unwrap(), "tok", Limits::default()).unwrap();
        if replay {
            for record in log {
                let bytes = crate::message::encode(&record).unwrap();
                s.replay(crate::message::decode(&bytes, bytes.len()).unwrap()).unwrap();
            }
        }
        let watcher = join(&mut s);
        let (old, _) = s.join(hello_of(&older)).unwrap();
        let undo = Change::Create { id, kind: old_kind, parent: Some(page), position: "a0".into(), props: vec![] };
        let out = s.receive(old, edit(undo));
        if branch {
            let restored = for_client(&out, watcher.id()).into_iter().any(|m| {
                let ServerMsg::Branch(ev) = m else { return false };
                let BranchEvent::Edited { changes, .. } = *ev else { return false };
                changes.iter().any(|c| matches!(c, Change::Create { id: i, kind, .. } if *i == id && *kind == Json::of(&expected).unwrap()))
            });
            assert!(restored, "the branch broadcast should include the last edge settings, replay={replay}, change={change:?}");
        } else {
            assert_eq!(s.document().node(id).unwrap().kind, expected);
        }
    }
}

#[test]
fn segment_stroke_branch_recovery_keeps_the_deletion_and_paint_in_one_record() {
    use crate::message::{BranchReq, decode, encode};
    use figcraft_doc::{Repeat, RepeatKind, SegmentStroke, VectorNetwork};
    use figcraft_geom::Point;
    for action in ["create", "edit", "update"] {
        let (mut d, page, _) = doc();
        let mut net = VectorNetwork::from_points(&[Point::ZERO, Point::new(8.0, 0.0)], false);
        let id = d.create(page, NodeKind::Vector { network: net.clone().into() }, "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        net.segments[0].stroke = Some(SegmentStroke { color: None, weight: Some(6.0) });
        let value = Json::of(&NodeKind::Vector { network: net.into() }).unwrap();
        let group = d.create(page, NodeKind::Group, "Ring", 0.0, 0.0, 10.0, 10.0).unwrap();
        let repeat = |count| Some(Box::new(Repeat { kind: RepeatKind::Radial, count, offset: 20.0 }));
        d.get_mut(group).unwrap().repeat = repeat(8);
        let changes = vec![
            Change::Set { id, prop: Prop::Kind, value },
            Change::Delete { id },
            Change::Set { id: group, prop: Prop::Repeat, value: Json::of(&repeat(12)).unwrap() },
            Change::Delete { id: group },
        ];
        let mut s = Server::new(d, "tok", Limits::default());
        let editor = join(&mut s).id();
        let create =
            |head_diff| BranchReq::Create { id: "b1".into(), name: "Work".into(), time: 1_700_000_000, base_seq: 0, base_diff: vec![], head_diff };
        if action != "create" {
            s.receive(editor, ClientMsg::Branch(Box::new(create(vec![]))));
        }
        let initial = s.state().unwrap();
        s.journaling(true);
        let request = match action {
            "create" => create(changes),
            "edit" => BranchReq::Edit { id: "b1".into(), changes },
            _ => BranchReq::UpdateFromMain { id: "b1".into(), base_changes: changes.clone(), head_changes: changes },
        };
        s.receive(editor, ClientMsg::Branch(Box::new(request)));
        let expected = s.state().unwrap();
        let (base, head) = expected.branch_deleted_strokes.get("b1").unwrap();
        assert!(!head.is_empty() && (action != "update" || !base.is_empty()));
        assert_eq!(expected.branch_deleted_repeats["b1"][&group].count, 12, "live branch {action}");
        let from_snapshot = Server::restore(expected.clone(), "tok", Limits::default()).unwrap();
        assert_eq!(from_snapshot.state().unwrap().branch_deleted_repeats, expected.branch_deleted_repeats, "snapshot {action}");
        // A crash leaves just the first complete record on disk.
        let bytes = encode(&s.take_journal().into_iter().next().unwrap()).unwrap();
        let mut recovered = Server::restore(initial, "tok", Limits::default()).unwrap();
        recovered.replay(decode(&bytes, bytes.len()).unwrap()).unwrap();
        assert_eq!(recovered.state().unwrap(), expected, "interrupted branch {action}");
    }
}

#[test]
fn legacy_undo_rejects_lost_edges_but_a_new_generation_starts_clean() {
    use figcraft_doc::{SegmentStroke, VectorNetwork};
    use figcraft_geom::Point;
    let (mut d, page, _) = doc();
    let mut net = VectorNetwork::from_points(&[Point::ZERO, Point::new(8.0, 0.0)], false);
    let kind = Json::of(&NodeKind::Vector { network: net.clone().into() }).unwrap();
    net.segments[0].stroke = Some(SegmentStroke { color: None, weight: Some(6.0) });
    let id = d.create(page, NodeKind::Vector { network: net.into() }, "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
    let mut s = Server::new(d, "tok", Limits::default());
    let (old, _) = s.join(hello_of(&client_version().replace(" segment-strokes", ""))).unwrap();
    s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![Change::Delete { id }] });
    assert!(!s.document().contains(id));
    let create = |kind, props| Change::Create { id, kind, parent: Some(page), position: "a0".into(), props };
    let mut reversed = VectorNetwork::from_points(&[Point::ZERO, Point::new(8.0, 0.0)], false);
    reversed.segments[0].a = 1;
    reversed.segments[0].b = 0;
    let other = Json::of(&NodeKind::Vector { network: reversed.into() }).unwrap();
    let (reason, _) = rejected(&mut s, old, vec![create(other, vec![])]);
    assert!(reason.contains("segment"), "{reason}");
    // A replacement in the same batch would immediately wipe the restored ink.
    let set = Change::Set { id, prop: Prop::Kind, value: kind.clone() };
    let (reason, _) = rejected(&mut s, old, vec![create(kind.clone(), vec![]), set]);
    assert!(reason.contains("segment"), "{reason}");
    let guid = NodeGuid::fresh();
    let new = create(kind.clone(), vec![(Prop::Guid, Json::of(&guid).unwrap())]);
    s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![new] });
    let n = s.document().node(id).unwrap();
    assert_eq!(n.guid, guid);
    assert_eq!(Json::of(&n.kind).unwrap(), kind);
}

#[test]
fn legacy_segment_stroke_transfers_reject_a_loss_in_either_direction() {
    use crate::message::{BranchEvent, BranchReq};
    use figcraft_doc::{SegmentStroke, VectorNetwork};
    use figcraft_geom::Point;
    let (d, page, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let editor = join(&mut s).id();
    let (old, _) = s.join(hello_of(&client_version().replace(" segment-strokes", ""))).unwrap();
    let mut net = VectorNetwork::from_points(&[Point::ZERO, Point::new(8.0, 0.0)], false);
    let plain = Json::of(&NodeKind::Vector { network: net.clone().into() }).unwrap();
    net.segments[0].stroke = Some(SegmentStroke { color: None, weight: Some(6.0) });
    let styled = Json::of(&NodeKind::Vector { network: net.into() }).unwrap();
    let create = |id, kind| Change::Create { id, kind, parent: Some(page), position: "a5".into(), props: vec![] };
    let branch_id = NodeId((u64::from(editor) << 32) | 10);
    let branch = BranchReq::Create {
        id: "b1".into(),
        name: "Work".into(),
        time: 1_700_000_000,
        base_seq: 0,
        base_diff: vec![],
        head_diff: vec![create(branch_id, styled.clone())],
    };
    s.receive(editor, ClientMsg::Branch(Box::new(branch)));
    assert_eq!(s.state().unwrap().branches.len(), 1);
    let transfer = create(branch_id, plain.clone());
    for changes in [vec![transfer.clone()], vec![transfer, Change::Delete { id: branch_id }]] {
        let (reason, _) = rejected(&mut s, old, changes);
        assert!(reason.contains("segment"), "{reason}");
    }

    // First sight of a styled main layer on the branch. Neither side has a tombstone.
    let main_id = NodeId((u64::from(editor) << 32) | 11);
    s.receive(editor, ClientMsg::Changes { base_seq: 0, batch_id: 1, changes: vec![create(main_id, styled.clone())] });
    assert!(s.document().contains(main_id));
    let before = s.state().unwrap();
    for base in [plain.clone(), styled] {
        let update = BranchReq::UpdateFromMain {
            id: "b1".into(),
            base_changes: vec![create(main_id, base)],
            head_changes: vec![create(main_id, plain.clone())],
        };
        let out = s.receive(old, ClientMsg::Branch(Box::new(update)));
        assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Branch(ev))] if matches!(ev.as_ref(), BranchEvent::Rejected { .. })));
        assert_eq!(s.state().unwrap(), before);
    }
    // A new vector created by the legacy editor never had edge overrides.
    let fresh = NodeId((u64::from(old) << 32) | 10);
    s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![create(fresh, plain)] });
    assert!(s.document().contains(fresh));
}

#[test]
fn legacy_segment_stroke_transfers_also_protect_existing_vectors() {
    use crate::message::{BranchEvent, BranchReq, BranchStatus, BranchVersionEvent, BranchVersionReq, SharedVersion};
    use figcraft_doc::{SegmentStroke, VectorNetwork};
    use figcraft_geom::Point;

    // Both documents already have the layer. The merge sends Kind, not Create.
    let (mut d, page, _) = doc();
    let mut net = VectorNetwork::from_points(&[Point::ZERO, Point::new(8.0, 0.0)], false);
    let id = d.create(page, NodeKind::Vector { network: net.clone().into() }, "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
    let mut s = Server::new(d, "tok", Limits::default());
    let editor = join(&mut s).id();
    let (old, _) = s.join(hello_of(&client_version().replace(" segment-strokes", ""))).unwrap();
    let replace = |net: VectorNetwork| Change::Set { id, prop: Prop::Kind, value: Json::of(&NodeKind::Vector { network: net.into() }).unwrap() };
    net.vertices[1].y = 1.0;
    let stripped = replace(net.clone());
    net.segments[0].stroke = Some(SegmentStroke { color: None, weight: Some(6.0) });
    let styled = replace(net);
    for (branch, head_diff) in [("b1", vec![styled.clone()]), ("b2", vec![])] {
        let create =
            BranchReq::Create { id: branch.into(), name: branch.into(), time: 1_700_000_000, base_seq: s.seq(), base_diff: vec![], head_diff };
        s.receive(editor, ClientMsg::Branch(Box::new(create)));
    }
    assert_eq!(s.state().unwrap().branches.len(), 2);
    let (reason, _) = rejected(&mut s, old, vec![stripped.clone()]);
    assert!(reason.contains("segment"), "{reason}");

    // Closed branches should not keep main's plain vector locked for older clients.
    let archive = BranchReq::SetState { id: "b1".into(), status: BranchStatus::Archived };
    s.receive(editor, ClientMsg::Branch(Box::new(archive)));
    s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![stripped.clone()] });
    let NodeKind::Vector { network } = &s.document().node(id).unwrap().kind else { panic!() };
    assert_eq!(network.vertices[1].y, 1.0);

    // A current editor can bring the complete change to main. The second branch
    // still has the original on both sides, so both need the guard on update.
    s.receive(editor, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![styled.clone()] });
    let NodeKind::Vector { network } = &s.document().node(id).unwrap().kind else { panic!() };
    assert!(network.has_segment_strokes());
    let before = s.state().unwrap();
    for base in [stripped.clone(), styled] {
        let update = BranchReq::UpdateFromMain { id: "b2".into(), base_changes: vec![base], head_changes: vec![stripped.clone()] };
        let out = s.receive(old, ClientMsg::Branch(Box::new(update)));
        assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Branch(ev))] if matches!(ev.as_ref(), BranchEvent::Rejected { .. })));
        assert_eq!(s.state().unwrap(), before);
    }

    // The branch can still edit its own plain vector without taking anything from main.
    let edit = BranchReq::Edit { id: "b2".into(), changes: vec![stripped.clone()] };
    let out = s.receive(old, ClientMsg::Branch(Box::new(edit)));
    assert!(for_client(&out, editor).iter().any(|m| matches!(m, ServerMsg::Branch(ev) if matches!(ev.as_ref(), BranchEvent::Edited { .. }))));
    let version =
        SharedVersion { id: "v1".into(), name: "Local".into(), description: String::new(), time: 1_700_000_001, auto: false, diff: vec![stripped] };
    let save = BranchVersionReq::Save { branch: "b2".into(), base_rev: 0, version };
    let out = s.receive(old, ClientMsg::BranchVersion(Box::new(save)));
    assert!(
        for_client(&out, old).iter().any(|m| matches!(m, ServerMsg::BranchVersion(ev) if matches!(ev.as_ref(), BranchVersionEvent::Saved { .. })))
    );
}

mod segment_stroke_branches {
    use super::*;
    use crate::message::{BranchEvent, BranchReq, BranchStatus, BranchVersionEvent, BranchVersionReq, SharedVersion};
    use figcraft_doc::{SegmentStroke, VectorNetwork, color::Color};
    use figcraft_geom::Point;

    fn path(y: f64, stroke: Option<SegmentStroke>) -> NodeKind {
        let mut network = VectorNetwork::from_points(&[Point::ZERO, Point::new(8.0, y)], false);
        network.segments[0].stroke = stroke;
        NodeKind::Vector { network: network.into() }
    }

    fn ink(weight: f64) -> SegmentStroke {
        SegmentStroke { color: None, weight: Some(weight) }
    }

    fn branch_path(editor: u32, page: NodeId, stroke: Option<SegmentStroke>) -> Change {
        Change::Create {
            id: NodeId((u64::from(editor) << 32) | 10),
            kind: Json::of(&path(0.0, stroke)).unwrap(),
            parent: Some(page),
            position: "a5".into(),
            props: vec![(Prop::Guid, Json::of(&NodeGuid::ZERO).unwrap())],
        }
    }

    fn clients(d: Document) -> (Server, u32, u32) {
        let mut s = Server::new(d, "tok", Limits::default());
        let editor = join(&mut s).id();
        let (old, _) = s.join(hello_of(&client_version().replace(" segment-strokes", ""))).unwrap();
        (s, editor, old)
    }

    fn start(s: &mut Server, editor: u32, head_diff: Vec<Change>) {
        let req = BranchReq::Create { id: "b1".into(), name: "Work".into(), time: 1, base_seq: s.seq(), base_diff: vec![], head_diff };
        s.receive(editor, ClientMsg::Branch(Box::new(req)));
        assert_eq!(s.state().unwrap().branches[0].status, BranchStatus::Active);
    }

    fn finish(status: BranchStatus) -> ClientMsg {
        ClientMsg::Branch(Box::new(BranchReq::SetState { id: "b1".into(), status }))
    }

    fn save(id: &str, diff: Vec<Change>) -> ClientMsg {
        let version = SharedVersion { id: id.into(), name: "Checkpoint".into(), description: String::new(), time: 2, auto: false, diff };
        ClientMsg::BranchVersion(Box::new(BranchVersionReq::Save { branch: "b1".into(), base_rev: 0, version }))
    }

    fn refused_save(s: &mut Server, old: u32, diff: Vec<Change>) {
        let before = s.state().unwrap();
        let out = s.receive(old, save("v2", diff));
        assert!(
            matches!(out.as_slice(), [Outgoing::To(to, ServerMsg::BranchVersion(ev))] if *to == old
            && matches!(ev.as_ref(), BranchVersionEvent::Rejected { retry: false, .. })),
            "{out:?}"
        );
        assert_eq!(s.state().unwrap(), before);
    }

    fn check_branch_restore(previous: Option<SegmentStroke>, current: Option<SegmentStroke>) {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, previous), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![]);
        s.receive(editor, ClientMsg::Changes { base_seq: 0, batch_id: next_batch(), changes: vec![Change::Delete { id }] });
        assert!(!s.document().contains(id));
        let moved = path(1.0, current);
        let changes = vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&moved).unwrap() }];
        s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes })));
        assert!(!s.state().unwrap().branches[0].head_diff.is_empty());

        let restore =
            |kind: &NodeKind| Change::Create { id, kind: Json::of(kind).unwrap(), parent: Some(page), position: "a5".into(), props: vec![] };
        let (reason, _) = rejected(&mut s, old, vec![restore(&path(1.0, None))]);
        assert!(reason.contains("segment"), "{reason}");
        s.receive(editor, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![restore(&moved)] });
        assert_eq!(s.document().node(id).unwrap().kind, moved);
        // Once the edge settings are on main, even the old editor can finish.
        s.receive(old, finish(BranchStatus::Merged));
        assert_eq!(s.state().unwrap().branches[0].status, BranchStatus::Merged);
    }

    #[test]
    fn restoring_a_path_deleted_on_main_must_include_the_new_branch_stroke() {
        check_branch_restore(None, Some(ink(6.0)));
    }

    #[test]
    fn restoring_a_path_from_the_branch_cannot_substitute_mains_older_weight() {
        check_branch_restore(Some(ink(2.0)), Some(ink(6.0)));
    }

    #[test]
    fn restoring_a_path_from_the_branch_cannot_bring_back_a_cleared_stroke() {
        check_branch_restore(Some(ink(2.0)), None);
    }

    #[test]
    fn legacy_undo_on_main_allows_equal_strokes_and_ignores_archived_branches() {
        for archive in [false, true] {
            let (mut d, page, _) = doc();
            let original = path(0.0, Some(ink(2.0)));
            let id = d.create(page, original.clone(), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
            let (mut s, editor, old) = clients(d);
            let branch = path(0.0, Some(ink(if archive { 6.0 } else { 2.0 })));
            start(&mut s, editor, vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&branch).unwrap() }]);
            if archive {
                s.receive(old, finish(BranchStatus::Archived));
                assert_eq!(s.state().unwrap().branches[0].status, BranchStatus::Archived);
            }
            s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![Change::Delete { id }] });
            assert!(!s.document().contains(id));
            let undo = Change::Create { id, kind: Json::of(&path(0.0, None)).unwrap(), parent: Some(page), position: "a5".into(), props: vec![] };
            s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![undo] });
            assert_eq!(s.document().node(id).unwrap().kind, original);
        }
    }

    fn check_missing_stroke(rename: bool) {
        let (mut d, page, frame) = doc();
        let original = path(0.0, Some(ink(2.0)));
        let id = d.create(page, original.clone(), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        let stroke = if rename { SegmentStroke { color: Some(Color::BLACK), ..ink(2.0) } } else { ink(6.0) };
        let mut diff = vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&path(0.0, Some(stroke))).unwrap() }];
        let name = Change::Set { id: frame, prop: Prop::Name, value: Json::of("Renamed").unwrap() };
        if rename {
            diff.push(name.clone());
        }
        start(&mut s, editor, diff);
        if rename {
            s.receive(old, ClientMsg::Changes { base_seq: 0, batch_id: next_batch(), changes: vec![name] });
            assert_eq!(s.document().node(frame).unwrap().name, "Renamed");
        }
        let before = s.state().unwrap();
        s.journaling(true);
        let out = s.receive(old, finish(BranchStatus::Merged));
        let [Outgoing::To(to, ServerMsg::Branch(error)), Outgoing::To(client, ServerMsg::Branch(current))] = out.as_slice() else {
            panic!("expected a rejection and a state correction for the sender, got {out:?}");
        };
        assert_eq!((*to, *client), (old, old));
        assert!(matches!(error.as_ref(), BranchEvent::Rejected { id, reason } if id == "b1" && reason.contains("segment")));
        assert!(matches!(current.as_ref(), BranchEvent::State { id, author, rev, status: BranchStatus::Active }
            if id == "b1" && *author == old && *rev == before.branches[0].rev));
        assert!(s.take_journal().is_empty());
        assert_eq!(s.state().unwrap(), before);

        // A capable editor may choose main. Archiving does not claim a merge.
        let (from, status) = if rename { (editor, BranchStatus::Merged) } else { (old, BranchStatus::Archived) };
        s.receive(from, finish(status));
        assert_eq!(s.state().unwrap().branches[0].status, status);
        assert_eq!(s.document().node(id).unwrap().kind, original);
    }

    #[test]
    fn a_weight_only_edit_cannot_be_merged_by_a_state_change_alone() {
        check_missing_stroke(false);
    }

    #[test]
    fn a_rename_on_main_does_not_confirm_the_branch_colour() {
        check_missing_stroke(true);
    }

    #[test]
    fn a_stroke_changed_only_on_main_does_not_prevent_a_merge() {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, Some(ink(2.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![]);
        let changed = path(0.0, Some(ink(6.0)));
        let changes = vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&changed).unwrap() }];
        s.receive(editor, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes });
        s.receive(old, finish(BranchStatus::Merged));
        assert_eq!(s.state().unwrap().branches[0].status, BranchStatus::Merged);
        assert_eq!(s.document().node(id).unwrap().kind, changed);
    }

    #[test]
    fn a_checkpoint_cannot_omit_a_stroke_only_edit_from_its_diff() {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, None), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&path(0.0, Some(ink(6.0)))).unwrap() }]);
        refused_save(&mut s, old, vec![]);
        // A capable editor may intentionally save the earlier, unstyled base.
        s.receive(editor, save("v2", vec![]));
        assert!(s.state().unwrap().branch_versions[0].versions[0].diff.is_empty());
    }

    #[test]
    fn a_checkpoint_keeps_the_stroke_of_a_vector_known_only_to_this_branch() {
        let (d, page, _) = doc();
        let (mut s, editor, old) = clients(d);
        let create = |stroke| branch_path(editor, page, stroke);
        start(&mut s, editor, vec![create(Some(ink(6.0)))]);
        refused_save(&mut s, old, vec![create(None)]);

        let diff = s.state().unwrap().branches[0].head_diff.clone();
        let out = s.receive(editor, save("v1", diff.clone()));
        assert!(for_client(&out, editor).iter().any(|m| matches!(m, ServerMsg::BranchVersion(ev)
            if matches!(ev.as_ref(), BranchVersionEvent::Saved { version, .. } if version.diff == diff))));
        let restored = Server::restore(s.state().unwrap(), "tok", Limits::default()).unwrap();
        assert_eq!(restored.state().unwrap().branch_versions[0].versions[0].diff, diff);
    }

    #[test]
    fn an_older_version_can_be_the_only_source_of_the_edge_settings() {
        let (d, page, _) = doc();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![]);
        let create = |stroke| branch_path(editor, page, stroke);
        s.receive(editor, save("v1", vec![create(Some(ink(6.0)))]));
        assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 1);
        refused_save(&mut s, old, vec![create(None)]);
        let restore = |c| ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![c] }));
        let out = s.receive(old, restore(create(None)));
        assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Branch(ev))] if matches!(ev.as_ref(), BranchEvent::Rejected { .. })));
        s.receive(editor, restore(create(Some(ink(6.0)))));
        let state = s.state().unwrap();
        assert_eq!(state.branches[0].head_diff, state.branch_versions[0].versions[0].diff);
    }

    fn branch_edit(change: Change) -> ClientMsg {
        ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![change] }))
    }

    fn branch_head(s: &Server) -> Document {
        let state = s.state().unwrap();
        let mut replica = s.replica().clone();
        replica.apply(&state.branches[0].base_diff, Mode::Lenient).unwrap();
        replica.apply(&state.branches[0].head_diff, Mode::Lenient).unwrap();
        replica.document().clone()
    }

    #[test]
    fn an_explicit_new_generation_does_not_inherit_the_branch_or_checkpoint_stroke() {
        for on_branch in [false, true] {
            let (mut d, page, _) = doc();
            let id = d.create(page, path(0.0, Some(ink(6.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
            let (mut s, editor, old) = clients(d);
            start(&mut s, editor, vec![]);
            s.receive(editor, save("v1", vec![]));
            assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 1);
            let edit = |change| {
                if on_branch { branch_edit(change) } else { ClientMsg::Changes { base_seq: 0, batch_id: next_batch(), changes: vec![change] } }
            };
            s.receive(old, edit(Change::Delete { id }));
            let guid = NodeGuid::fresh();
            let plain = path(0.0, None);
            let props = vec![(Prop::Guid, Json::of(&guid).unwrap())];
            s.receive(old, edit(Change::Create { id, kind: Json::of(&plain).unwrap(), parent: Some(page), position: "a5".into(), props }));
            let doc = if on_branch { branch_head(&s) } else { s.document().clone() };
            let node = doc.node(id).unwrap();
            assert_eq!(node.guid, guid);
            assert_eq!(node.kind, plain);
        }
    }

    #[test]
    fn a_kind_write_after_create_keeps_the_explicit_new_generation() {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, Some(ink(6.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![]);
        s.receive(editor, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: vec![Change::Delete { id }] });
        assert!(!s.document().contains(id));
        let guid = NodeGuid::fresh();
        let props = vec![(Prop::Guid, Json::of(&guid).unwrap())];
        let moved = path(1.0, None);
        let changes = vec![
            Change::Create { id, kind: Json::of(&path(0.0, None)).unwrap(), parent: Some(page), position: "a5".into(), props },
            Change::Set { id, prop: Prop::Kind, value: Json::of(&moved).unwrap() },
        ];
        s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes });
        let node = s.document().node(id).expect("a new generation can be created and edited in one batch");
        assert_eq!(node.guid, guid);
        assert_eq!(node.kind, moved);
    }

    #[test]
    fn a_kind_write_after_a_tokenless_create_cannot_hide_a_lost_stroke() {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, Some(ink(6.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, _, old) = clients(d);
        let changes = vec![
            Change::Delete { id },
            Change::Create { id, kind: Json::of(&path(0.0, None)).unwrap(), parent: Some(page), position: "a5".into(), props: vec![] },
            Change::Set { id, prop: Prop::Kind, value: Json::of(&path(1.0, None)).unwrap() },
        ];
        let (reason, _) = rejected(&mut s, old, changes);
        assert!(reason.contains("segment"), "{reason}");
    }

    #[test]
    fn updating_from_main_cannot_restore_an_old_branch_weight_on_a_plain_path() {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, None), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&path(0.0, Some(ink(2.0)))).unwrap() }]);
        s.receive(editor, branch_edit(Change::Delete { id }));
        assert!(!branch_head(&s).contains(id));
        let plain = path(1.0, None);
        let base = Change::Set { id, prop: Prop::Kind, value: Json::of(&plain).unwrap() };
        s.receive(editor, ClientMsg::Changes { base_seq: 0, batch_id: next_batch(), changes: vec![base.clone()] });
        assert_eq!(s.document().node(id).unwrap().kind, plain);
        let head = Change::Create { id, kind: Json::of(&plain).unwrap(), parent: Some(page), position: "a5".into(), props: vec![] };
        let update = BranchReq::UpdateFromMain { id: "b1".into(), base_changes: vec![base], head_changes: vec![head] };
        let before = s.state().unwrap();
        let out = s.receive(old, ClientMsg::Branch(Box::new(update.clone())));
        assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Branch(ev))] if matches!(ev.as_ref(), BranchEvent::Rejected { .. })));
        assert_eq!(s.state().unwrap(), before);
        s.receive(editor, ClientMsg::Branch(Box::new(update)));
        assert_eq!(branch_head(&s).node(id).unwrap().kind, plain);
    }

    fn check_version_restore(stroke: Option<SegmentStroke>) {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, Some(ink(2.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![]);
        let moved = Json::of(&path(1.0, stroke)).unwrap();
        let version = Change::Set { id, prop: Prop::Kind, value: moved.clone() };
        s.receive(editor, save("v1", vec![version.clone()]));
        s.receive(editor, branch_edit(Change::Delete { id }));
        let before = s.state().unwrap();
        assert!(before.branch_versions[0].versions[0].diff.contains(&version));
        assert!(before.branches[0].head_diff.contains(&Change::Delete { id }));
        let restore = |kind| branch_edit(Change::Create { id, kind, parent: Some(page), position: "a5".into(), props: vec![] });
        let out = s.receive(old, restore(Json::of(&path(1.0, None)).unwrap()));
        assert!(
            matches!(out.as_slice(), [Outgoing::To(to, ServerMsg::Branch(ev))]
            if *to == old && matches!(ev.as_ref(), BranchEvent::Rejected { .. })),
            "{out:?}"
        );
        assert_eq!(s.state().unwrap(), before);
        s.receive(editor, restore(moved));
        assert!(s.state().unwrap().branches[0].head_diff.contains(&version));
        if stroke.is_none() {
            return;
        }

        // After an explicit clear, a local undo on this exact path looks
        // identical to an old editor stripping the saved version's ink.
        let plain = Json::of(&path(1.0, None)).unwrap();
        let clear = Change::Set { id, prop: Prop::Kind, value: plain.clone() };
        s.receive(editor, branch_edit(clear.clone()));
        assert!(s.state().unwrap().branches[0].head_diff.contains(&clear));
        s.receive(old, branch_edit(Change::Delete { id }));
        let out = s.receive(old, restore(plain.clone()));
        assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Branch(ev))] if matches!(ev.as_ref(), BranchEvent::Rejected { .. })));
        s.receive(editor, restore(plain));
        assert!(s.state().unwrap().branches[0].head_diff.contains(&clear));
    }

    #[test]
    fn restoring_a_version_cannot_substitute_the_deleted_heads_older_weight() {
        check_version_restore(Some(ink(6.0)));
    }

    #[test]
    fn restoring_a_version_cannot_bring_back_a_cleared_stroke() {
        check_version_restore(None);
    }

    mod deleted_main {
        use super::*;

        struct Layer {
            id: NodeId,
            page: NodeId,
            guid: NodeGuid,
        }

        impl Layer {
            fn create(&self, weight: Option<f64>, guid: Option<NodeGuid>) -> Change {
                self.create_kind(path(0.0, weight.map(ink)), guid)
            }

            fn create_kind(&self, kind: NodeKind, guid: Option<NodeGuid>) -> Change {
                let props = guid.into_iter().map(|g| (Prop::Guid, Json::of(&g).unwrap())).collect();
                Change::Create { id: self.id, kind: Json::of(&kind).unwrap(), parent: Some(self.page), position: "a5".into(), props }
            }
        }

        fn main_edit(s: &mut Server, author: u32, change: Change) {
            let seq = s.seq();
            s.receive(author, ClientMsg::Changes { base_seq: seq, batch_id: next_batch(), changes: vec![change] });
            assert_eq!(s.seq(), seq + 1);
        }

        fn after_delete(weight: Option<f64>) -> (Server, u32, u32, Layer) {
            let (d, page, _) = doc();
            let (mut s, editor, old) = clients(d);
            start(&mut s, editor, vec![]);
            let layer = Layer { id: NodeId((u64::from(editor) << 32) | 10), page, guid: NodeGuid::fresh() };
            main_edit(&mut s, editor, layer.create(weight, Some(layer.guid)));
            assert_eq!(s.document().node(layer.id).unwrap().kind, path(0.0, weight.map(ink)));
            main_edit(&mut s, editor, Change::Delete { id: layer.id });
            assert!(!s.document().contains(layer.id));
            (s, editor, old, layer)
        }

        fn update(base_changes: Vec<Change>, head_changes: Vec<Change>) -> ClientMsg {
            ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain { id: "b1".into(), base_changes, head_changes }))
        }

        fn refused(s: &mut Server, old: u32, request: ClientMsg) {
            let before = s.state().unwrap();
            s.journaling(true);
            let out = s.receive(old, request);
            assert!(
                matches!(out.as_slice(), [Outgoing::To(to, ServerMsg::Branch(ev))] if *to == old
                    && matches!(ev.as_ref(), BranchEvent::Rejected { .. })),
                "{out:?}"
            );
            assert_eq!(s.state().unwrap(), before);
            assert!(s.take_journal().is_empty());
        }

        mod reused_id {
            use super::*;
            use crate::Journal;

            fn initial(weight: Option<f64>) -> (Server, u32, u32, Layer) {
                let (mut d, page, _) = doc();
                let id = d.create(page, path(0.0, weight.map(ink)), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
                let layer = Layer { id, page, guid: d.node(id).unwrap().guid };
                let (mut s, editor, old) = clients(d);
                start(&mut s, editor, vec![]);
                (s, editor, old, layer)
            }

            // The branch remembers the first generation, main only the second.
            fn reused(previous: Option<f64>, current: Option<f64>) -> (Server, u32, u32, Layer, NodeGuid) {
                let (mut s, editor, old, layer) = initial(previous);
                let delete = Change::Delete { id: layer.id };
                main_edit(&mut s, editor, delete.clone());
                s.receive(editor, update(vec![delete.clone()], vec![delete.clone()]));
                let guid = NodeGuid::fresh();
                main_edit(&mut s, editor, layer.create(current, Some(guid)));
                main_edit(&mut s, editor, delete);
                let state = s.state().unwrap();
                assert_eq!(state.branch_base_deleted_guids["b1"][&layer.id], layer.guid);
                assert_eq!(state.branch_deleted_guids["b1"][&layer.id], layer.guid);
                assert_eq!(state.deleted_guids[&layer.id], guid);
                (s, editor, old, layer, guid)
            }

            fn accepted(s: &mut Server, author: u32, changes: Vec<Change>, id: NodeId, guid: NodeGuid, kind: NodeKind) {
                let before = s.state().unwrap();
                s.journaling(true);
                s.receive(author, update(changes.clone(), changes));
                let head = branch_head(s);
                let node = head.node(id).unwrap();
                assert_eq!(node.guid, guid);
                assert_eq!(node.kind, kind);
                let journal = s.take_journal();
                assert!(matches!(journal.as_slice(), [Journal::BranchUpdateFromMain { rev: 2, .. }]));
                let mut replay = Server::restore(before, "tok", Limits::default()).unwrap();
                for record in journal {
                    replay.replay(record).unwrap();
                }
                assert_eq!(replay.state().unwrap(), s.state().unwrap());
            }

            mod legacy_identity {
                use super::*;

                fn without_tokens(s: &mut Server) -> u32 {
                    let version = client_version().replace(" segment-strokes", "").replace(" node-guid", "");
                    s.join(hello_of(&version)).unwrap().0
                }

                fn kind(id: NodeId, y: f64, weight: Option<f64>) -> Change {
                    Change::Set { id, prop: Prop::Kind, value: Json::of(&path(y, weight.map(ink))).unwrap() }
                }

                fn token(id: NodeId, guid: NodeGuid) -> Change {
                    Change::Set { id, prop: Prop::Guid, value: Json::of(&guid).unwrap() }
                }

                // Both sides of the branch still hold G1. Only main saw G2.
                fn delayed(previous: Option<f64>, current: Option<f64>, y: f64) -> (Server, u32, u32, Layer, NodeGuid) {
                    let (mut s, editor, old, layer) = initial(previous);
                    let guid = NodeGuid::fresh();
                    let delete = Change::Delete { id: layer.id };
                    main_edit(&mut s, editor, delete.clone());
                    main_edit(&mut s, editor, layer.create(current, Some(guid)));
                    main_edit(&mut s, editor, kind(layer.id, y, current));
                    main_edit(&mut s, editor, delete);
                    assert_eq!(s.state().unwrap().deleted_guids[&layer.id], guid);
                    assert_eq!(branch_head(&s).node(layer.id).unwrap().guid, layer.guid);
                    (s, editor, old, layer, guid)
                }

                #[test]
                fn a_kind_only_diff_cannot_borrow_the_receivers_generation() {
                    let (mut s, editor, _, layer, guid) = delayed(None, Some(6.0), 1.0);
                    let old = without_tokens(&mut s);
                    let from = crate::Replica::new(branch_head(&s));
                    let mut visible = from.document().clone();
                    let n = visible.get_mut(layer.id).unwrap();
                    n.guid = guid;
                    n.kind = path(1.0, None);
                    let diff = crate::diff_restoring(&from, &visible).unwrap().changes;
                    assert!(diff.contains(&token(layer.id, guid)));
                    let edits = crate::change::strip_guid_changes(diff);
                    assert_eq!(edits, vec![kind(layer.id, 1.0, None)]);
                    refused(&mut s, old, update(edits.clone(), edits.clone()));
                    refused(&mut s, old, update(edits.clone(), vec![]));
                    refused(&mut s, old, update(vec![], edits.clone()));
                    s.receive(editor, update(edits.clone(), edits));
                    assert_eq!(branch_head(&s).node(layer.id).unwrap().kind, path(1.0, None));
                }

                #[test]
                fn a_later_delete_or_skipped_duplicate_does_not_hide_a_replacement() {
                    let (s, _, _, layer, _) = delayed(None, Some(6.0), 1.0);
                    let mut s = Server::restore(s.state().unwrap(), "tok", Limits::default()).unwrap();
                    let old = without_tokens(&mut s);
                    let mut edits = vec![kind(layer.id, 1.0, None), layer.create(None, Some(layer.guid))];
                    refused(&mut s, old, update(edits.clone(), edits.clone()));
                    edits.push(Change::Delete { id: layer.id });
                    refused(&mut s, old, update(edits.clone(), edits));
                }

                #[test]
                fn a_guid_only_diff_still_transfers_a_vector() {
                    let (mut s, _, old, layer, guid) = delayed(None, Some(6.0), 0.0);
                    for g in [guid, NodeGuid::ZERO] {
                        let edits = vec![token(layer.id, g)];
                        refused(&mut s, old, update(edits.clone(), edits));
                    }
                }

                #[test]
                fn explicit_guid_before_or_after_kind_keeps_a_distinct_generation_independent() {
                    for reverse in [false, true] {
                        let (mut s, _, old, layer, guid) = delayed(None, Some(6.0), 1.0);
                        let fresh = NodeGuid::fresh();
                        let edits = |g| {
                            let mut edits = vec![token(layer.id, g), kind(layer.id, 1.0, None)];
                            if reverse {
                                edits.reverse();
                            }
                            update(edits.clone(), edits)
                        };
                        refused(&mut s, old, edits(guid));
                        refused(&mut s, old, edits(NodeGuid::ZERO));
                        s.receive(old, edits(fresh));
                        assert_eq!(branch_head(&s).node(layer.id).unwrap().guid, fresh);
                    }
                }

                #[test]
                fn an_invisible_change_of_generation_can_leave_a_rename_or_an_empty_diff() {
                    for (before, after) in [(None, Some(6.0)), (Some(2.0), Some(6.0)), (Some(2.0), None), (Some(2.0), Some(2.0))] {
                        let (mut s, _, _, layer, _) = delayed(before, after, 0.0);
                        let old = without_tokens(&mut s);
                        if before != after {
                            refused(&mut s, old, update(vec![], vec![]));
                            let rename = Change::Set { id: layer.id, prop: Prop::Name, value: Json::of("Path 2").unwrap() };
                            refused(&mut s, old, update(vec![rename.clone()], vec![rename]));
                        } else {
                            s.receive(old, update(vec![], vec![]));
                            assert_eq!(s.state().unwrap().branches[0].rev, 1);
                        }
                        s.receive(old, update(vec![Change::Delete { id: layer.id }], vec![]));
                        assert!(s.state().unwrap().branches[0].base_diff.is_empty());
                        assert_eq!(branch_head(&s).node(layer.id).unwrap().kind, path(0.0, before.map(ink)));
                    }
                }

                #[test]
                fn an_empty_update_cannot_keep_old_ink_when_a_live_replacement_is_plain() {
                    let (mut s, editor, _, layer) = initial(Some(2.0));
                    let old = without_tokens(&mut s);
                    main_edit(&mut s, editor, Change::Delete { id: layer.id });
                    main_edit(&mut s, editor, layer.create(None, Some(NodeGuid::fresh())));
                    refused(&mut s, old, update(vec![], vec![]));
                }

                #[test]
                fn a_plain_replacement_on_the_branch_cannot_be_ignored_by_a_save_or_a_merge() {
                    let (mut s, editor, _, layer) = initial(Some(2.0));
                    let old = without_tokens(&mut s);
                    s.receive(editor, branch_edit(token(layer.id, NodeGuid::fresh())));
                    s.receive(editor, branch_edit(kind(layer.id, 0.0, None)));
                    let before = s.state().unwrap();
                    s.journaling(true);
                    let out = s.receive(old, finish(BranchStatus::Merged));
                    let [Outgoing::To(to, ServerMsg::Branch(error)), Outgoing::To(client, ServerMsg::Branch(current))] = out.as_slice() else {
                        panic!("expected a rejection and a state correction for the sender, got {out:?}");
                    };
                    assert_eq!((*to, *client), (old, old));
                    assert!(matches!(error.as_ref(), BranchEvent::Rejected { .. }));
                    assert!(matches!(current.as_ref(), BranchEvent::State { status: BranchStatus::Active, rev, .. }
                        if *rev == before.branches[0].rev));
                    assert_eq!(s.state().unwrap(), before);
                    refused_save(&mut s, old, vec![]);
                    assert!(s.take_journal().is_empty());
                }

                #[test]
                fn a_checkpoint_cannot_use_the_base_token_for_a_deleted_replacement_head() {
                    let (mut s, editor, _, layer) = initial(None);
                    let old = without_tokens(&mut s);
                    s.receive(editor, branch_edit(token(layer.id, NodeGuid::fresh())));
                    s.receive(editor, branch_edit(kind(layer.id, 1.0, Some(6.0))));
                    s.receive(editor, branch_edit(Change::Delete { id: layer.id }));
                    s.journaling(true);
                    refused_save(&mut s, old, vec![kind(layer.id, 1.0, None)]);
                    refused_save(&mut s, old, vec![]);
                    assert!(s.take_journal().is_empty());
                    s.receive(old, save("v1", vec![Change::Delete { id: layer.id }]));
                    assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 1);
                }

                #[test]
                fn a_history_restore_checks_the_source_but_ordinary_branch_edits_and_saves_remain_local() {
                    let (mut s, editor, _, layer, _) = delayed(None, Some(6.0), 1.0);
                    let old = without_tokens(&mut s);
                    s.receive(editor, save("v1", vec![token(layer.id, NodeGuid::fresh()), kind(layer.id, 1.0, Some(6.0))]));
                    refused(&mut s, old, branch_edit(kind(layer.id, 1.0, None)));
                    refused_save(&mut s, old, vec![kind(layer.id, 1.0, None)]);
                    let local = kind(layer.id, 2.0, None);
                    s.receive(old, branch_edit(local.clone()));
                    assert_eq!(branch_head(&s).node(layer.id).unwrap().kind, path(2.0, None));
                    s.receive(old, save("v2", vec![local]));
                    assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 2);
                }

                #[test]
                fn a_tokenless_merge_into_an_existing_layer_checks_the_active_branch() {
                    let (mut s, editor, _, layer) = initial(None);
                    let old = without_tokens(&mut s);
                    s.receive(editor, branch_edit(token(layer.id, NodeGuid::fresh())));
                    s.receive(editor, branch_edit(kind(layer.id, 1.0, Some(6.0))));
                    let stripped = kind(layer.id, 1.0, None);
                    s.journaling(true);
                    let (reason, _) = rejected(&mut s, old, vec![stripped.clone()]);
                    assert!(reason.contains("segment"));
                    assert!(matches!(s.take_journal().as_slice(), [Journal::Refused { .. }]));
                    s.receive(editor, finish(BranchStatus::Archived));
                    main_edit(&mut s, old, stripped);
                }

                #[test]
                fn a_branch_head_replacement_does_not_inherit_the_base_diffs_explicit_token() {
                    let (mut s, _, old, layer, _) = delayed(None, Some(6.0), 1.0);
                    let create = |head_diff| {
                        ClientMsg::Branch(Box::new(BranchReq::Create {
                            id: "b2".into(),
                            name: "Delayed".into(),
                            time: 2,
                            base_seq: 0,
                            base_diff: vec![layer.create(None, Some(layer.guid))],
                            head_diff,
                        }))
                    };
                    let replacement = kind(layer.id, 1.0, None);
                    refused(&mut s, old, create(vec![replacement.clone()]));
                    s.receive(old, create(vec![token(layer.id, layer.guid), replacement]));
                    assert_eq!(s.state().unwrap().branches.len(), 2);
                }

                fn other_shape(layer: &Layer, guid: NodeGuid) -> Change {
                    let points = [Point::ZERO, Point::new(4.0, 0.0), Point::new(8.0, 1.0)];
                    let network = VectorNetwork::from_points(&points, false);
                    layer.create_kind(NodeKind::Vector { network: network.into() }, Some(guid))
                }

                mod retargeted_undo {
                    use super::*;

                    fn deleted(branch: bool) -> (Server, u32, Layer) {
                        let (mut d, page, _) = doc();
                        let id = d.create(page, path(0.0, Some(ink(2.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
                        let layer = Layer { id, page, guid: d.node(id).unwrap().guid };
                        let (mut s, editor, old) = clients(d);
                        if branch {
                            start(&mut s, editor, vec![]);
                            s.receive(editor, branch_edit(Change::Delete { id }));
                        } else {
                            main_edit(&mut s, editor, Change::Delete { id });
                        }
                        (s, old, layer)
                    }

                    fn edit(changes: Vec<Change>) -> ClientMsg {
                        ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes }))
                    }

                    fn apply(s: &mut Server, old: u32, branch: bool, changes: Vec<Change>) -> Document {
                        let before = s.state().unwrap();
                        let request = if branch { edit(changes) } else { ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes } };
                        s.journaling(true);
                        s.receive(old, request);
                        let records = s.take_journal();
                        assert!(matches!(records.as_slice(), [Journal::Accepted(_) | Journal::BranchEdit { .. }]));
                        let mut replay = Server::restore(before, "tok", Limits::default()).unwrap();
                        for record in records {
                            replay.replay(record).unwrap();
                        }
                        assert_eq!(replay.state().unwrap(), s.state().unwrap());
                        if branch { branch_head(s) } else { s.document().clone() }
                    }

                    #[test]
                    fn returning_to_the_saved_or_unknown_generation_restores_ink() {
                        for branch in [false, true] {
                            for zero in [false, true] {
                                let (mut s, old, layer) = deleted(branch);
                                let guid = if zero { NodeGuid::ZERO } else { layer.guid };
                                let changes = vec![layer.create(None, Some(NodeGuid::fresh())), token(layer.id, guid)];
                                let doc = apply(&mut s, old, branch, changes);
                                let node = doc.node(layer.id).unwrap();
                                assert_eq!(node.guid, guid);
                                assert_eq!(node.kind, path(0.0, Some(ink(2.0))));
                            }
                        }
                    }

                    #[test]
                    fn a_new_generation_stays_plain_even_after_a_temporary_match() {
                        for branch in [false, true] {
                            let (saved, _, layer) = deleted(branch);
                            for first in [None, Some(NodeGuid::ZERO), Some(layer.guid)] {
                                let mut s = Server::restore(saved.state().unwrap(), "tok", Limits::default()).unwrap();
                                let version = client_version().replace(" segment-strokes", "");
                                let (old, _) = s.join(hello_of(&version)).unwrap();
                                let fresh = NodeGuid::fresh();
                                let changes = vec![layer.create(None, first), token(layer.id, fresh)];
                                let doc = apply(&mut s, old, branch, changes);
                                let node = doc.node(layer.id).unwrap();
                                assert_eq!(node.guid, fresh);
                                assert_eq!(node.kind, path(0.0, None));
                            }
                        }
                    }

                    #[test]
                    fn only_the_last_successful_creation_and_token_write_count() {
                        let (mut s, old, layer) = deleted(true);
                        let id = layer.id;
                        let changes = vec![
                            layer.create(None, Some(layer.guid)),
                            kind(id, 1.0, None),
                            Change::Delete { id },
                            layer.create(None, Some(NodeGuid::fresh())),
                            token(id, NodeGuid::fresh()),
                            token(id, layer.guid),
                            layer.create(None, Some(NodeGuid::fresh())),
                            Change::Set { id, prop: Prop::Guid, value: Json::of("not a guid").unwrap() },
                            Change::Set { id, prop: Prop::Kind, value: Json::of("not a kind").unwrap() },
                        ];
                        let doc = apply(&mut s, old, true, changes);
                        assert_eq!(doc.node(id).unwrap().guid, layer.guid);
                        assert_eq!(doc.node(id).unwrap().kind, path(0.0, Some(ink(2.0))));
                    }

                    #[test]
                    fn a_second_deletion_and_restart_keep_the_restored_strokes() {
                        for branch in [false, true] {
                            let (mut s, old, layer) = deleted(branch);
                            let id = layer.id;
                            let mut changes = vec![layer.create(None, Some(NodeGuid::fresh())), token(id, NodeGuid::ZERO), Change::Delete { id }];
                            if branch {
                                changes.push(token(id, NodeGuid::fresh()));
                            }
                            assert!(!apply(&mut s, old, branch, changes).contains(id));
                            let mut s = Server::restore(s.state().unwrap(), "tok", Limits::default()).unwrap();
                            let old = without_tokens(&mut s);
                            let doc = apply(&mut s, old, branch, vec![layer.create(None, None)]);
                            let node = doc.node(id).unwrap();
                            assert!(node.guid.is_zero());
                            assert_eq!(node.kind, path(0.0, Some(ink(2.0))));
                        }
                    }

                    #[test]
                    fn a_late_token_cannot_bypass_topology_or_kind_checks() {
                        for branch in [false, true] {
                            let (mut s, old, layer) = deleted(branch);
                            let fresh = NodeGuid::fresh();
                            let id = layer.id;
                            let restore = token(id, layer.guid);
                            let create = layer.create(None, Some(fresh));
                            for changes in [
                                vec![other_shape(&layer, fresh), restore.clone()],
                                vec![create.clone(), kind(id, 1.0, None), restore.clone()],
                                vec![create.clone(), restore.clone(), kind(id, 1.0, None)],
                            ] {
                                if branch {
                                    refused(&mut s, old, edit(changes));
                                } else {
                                    s.journaling(true);
                                    let (reason, _) = rejected(&mut s, old, changes);
                                    assert!(reason.contains("segment"));
                                    assert!(matches!(s.take_journal().as_slice(), [Journal::Refused { .. }]));
                                }
                            }
                            let changes = vec![other_shape(&layer, layer.guid), token(id, fresh), kind(id, 1.0, None)];
                            let doc = apply(&mut s, old, branch, changes);
                            assert_eq!(doc.node(id).unwrap().kind, path(1.0, None));
                        }
                    }

                    #[test]
                    fn restoration_on_either_branch_side_still_checks_the_transfer_source() {
                        let (mut s, _, old, layer, source) = reused(Some(2.0), Some(6.0));
                        let create = layer.create(None, Some(NodeGuid::fresh()));
                        let local = vec![create.clone(), token(layer.id, layer.guid)];
                        for end in [NodeGuid::ZERO, source] {
                            let stale = vec![create.clone(), token(layer.id, end)];
                            refused(&mut s, old, update(local.clone(), stale.clone()));
                            refused(&mut s, old, update(stale, local.clone()));
                        }
                        accepted(&mut s, old, local, layer.id, layer.guid, path(0.0, Some(ink(2.0))));
                    }

                    #[test]
                    fn deleting_a_parent_captures_only_the_final_generation() {
                        for branch in [false, true] {
                            for restore in [true, false] {
                                let (mut s, old, layer) = deleted(branch);
                                let parent = s.document().nodes().find(|n| matches!(n.kind, NodeKind::Frame)).unwrap().id;
                                let fresh = NodeGuid::fresh();
                                let (first, last) = if restore { (fresh, layer.guid) } else { (layer.guid, fresh) };
                                let changes = vec![
                                    layer.create(None, Some(first)),
                                    token(layer.id, last),
                                    Change::Set { id: layer.id, prop: Prop::Parent, value: Json::of(&Some(parent)).unwrap() },
                                    Change::Delete { id: parent },
                                ];
                                assert!(!apply(&mut s, old, branch, changes).contains(layer.id));
                                let doc = apply(&mut s, old, branch, vec![layer.create(None, None)]);
                                let node = doc.node(layer.id).unwrap();
                                assert_eq!(node.guid, last);
                                assert_eq!(node.kind, path(0.0, restore.then_some(ink(2.0))));
                            }
                        }
                    }

                    #[test]
                    fn a_transfer_deleted_in_the_same_batch_checks_the_live_sources_ink() {
                        for current in [None, Some(6.0), Some(2.0)] {
                            let (mut s, editor, old, layer) = initial(current);
                            let delete = Change::Delete { id: layer.id };
                            s.receive(editor, branch_edit(kind(layer.id, 0.0, Some(2.0))));
                            s.receive(editor, branch_edit(delete.clone()));
                            let rev = s.state().unwrap().branches[0].rev;
                            let request = update(vec![], vec![layer.create(None, None), delete]);
                            if current == Some(2.0) {
                                s.receive(old, request);
                                assert_eq!(s.state().unwrap().branches[0].rev, rev + 1);
                            } else {
                                refused(&mut s, old, request);
                            }
                        }
                    }

                    #[test]
                    fn oversize_restorations_stop_at_the_existing_batch_limit() {
                        let (s, _, layer) = deleted(false);
                        let limits = Limits { max_changes: 1, ..Limits::default() };
                        let mut s = Server::restore(s.state().unwrap(), "tok", limits).unwrap();
                        let old = without_tokens(&mut s);
                        let changes = vec![other_shape(&layer, layer.guid), token(layer.id, layer.guid)];
                        let (reason, _) = rejected(&mut s, old, changes);
                        assert!(reason.contains("changes in one batch"), "{reason}");
                    }

                    #[test]
                    fn a_capable_editor_can_still_clear_local_ink() {
                        let (mut s, editor, _, layer, _) = reused(Some(2.0), Some(6.0));
                        let changes = vec![layer.create(None, Some(NodeGuid::fresh())), token(layer.id, layer.guid)];
                        accepted(&mut s, editor, changes, layer.id, layer.guid, path(0.0, None));
                    }
                }

                #[test]
                fn a_zero_token_cannot_force_incompatible_undo_or_prevent_a_capable_reset() {
                    let (mut s, editor, old, layer, _) = reused(Some(2.0), Some(6.0));
                    refused(&mut s, old, branch_edit(other_shape(&layer, NodeGuid::ZERO)));
                    s.receive(editor, branch_edit(layer.create(None, Some(NodeGuid::ZERO))));
                    assert_eq!(branch_head(&s).node(layer.id).unwrap().kind, path(0.0, None));
                }

                #[test]
                fn a_branch_undo_with_explicit_zero_restores_local_ink_and_replays() {
                    let (mut s, _, old, layer, _) = reused(Some(2.0), Some(6.0));
                    let before = s.state().unwrap();
                    s.journaling(true);
                    s.receive(old, branch_edit(layer.create(None, Some(NodeGuid::ZERO))));
                    let head = branch_head(&s);
                    let n = head.node(layer.id).unwrap();
                    assert_eq!(n.kind, path(0.0, Some(ink(2.0))));
                    assert!(n.guid.is_zero());
                    let records = s.take_journal();
                    assert!(matches!(records.as_slice(), [Journal::BranchEdit { .. }]));
                    let mut replay = Server::restore(before, "tok", Limits::default()).unwrap();
                    for record in records {
                        replay.replay(record).unwrap();
                    }
                    assert_eq!(replay.state().unwrap(), s.state().unwrap());
                }

                #[test]
                fn a_main_undo_restores_ink_when_either_token_is_zero() {
                    for saved_zero in [false, true] {
                        let (mut d, page, _) = doc();
                        let id = d.create(page, path(0.0, Some(ink(6.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
                        let layer = Layer { id, page, guid: d.node(id).unwrap().guid };
                        if saved_zero {
                            d.get_mut(id).unwrap().guid = NodeGuid::ZERO;
                        }
                        let (mut s, editor, old) = clients(d);
                        main_edit(&mut s, editor, Change::Delete { id });
                        let guid = if saved_zero { layer.guid } else { NodeGuid::ZERO };
                        main_edit(&mut s, old, layer.create(None, Some(guid)));
                        let node = s.document().node(id).unwrap();
                        assert_eq!(node.kind, path(0.0, Some(ink(6.0))));
                        assert_eq!(node.guid, guid);
                    }
                }

                #[test]
                fn zero_on_a_transfer_must_preserve_the_source_and_the_local_undo_record() {
                    let (mut s, _, old, layer, _) = reused(Some(2.0), Some(6.0));
                    let edits = vec![layer.create(None, Some(NodeGuid::ZERO))];
                    refused(&mut s, old, update(edits.clone(), edits));
                    let (mut s, _, old, layer, _) = reused(Some(2.0), Some(2.0));
                    let edits = vec![layer.create(None, Some(NodeGuid::ZERO))];
                    accepted(&mut s, old, edits, layer.id, NodeGuid::ZERO, path(0.0, Some(ink(2.0))));
                }
            }

            #[test]
            fn a_tokenless_update_cannot_borrow_the_previous_generations_guid() {
                let (mut s, editor, old, layer, guid) = reused(None, Some(6.0));
                let unknown = vec![layer.create(None, None)];
                refused(&mut s, old, update(unknown.clone(), unknown));
                for token in [guid, NodeGuid::ZERO] {
                    let stripped = vec![layer.create(None, Some(token))];
                    refused(&mut s, old, update(stripped.clone(), stripped));
                }
                // A capable editor can choose this generation and clear its ink.
                accepted(&mut s, editor, vec![layer.create(None, Some(guid))], layer.id, guid, path(0.0, None));
            }

            #[test]
            fn identity_evidence_is_separate_for_the_base_and_head() {
                let (mut s, _, old, layer, _) = reused(None, Some(6.0));
                let explicit = vec![layer.create(None, Some(layer.guid))];
                let missing = vec![layer.create(None, None)];
                refused(&mut s, old, update(missing.clone(), explicit.clone()));
                refused(&mut s, old, update(explicit.clone(), missing));
                accepted(&mut s, old, explicit, layer.id, layer.guid, path(0.0, None));
            }

            #[test]
            fn the_last_create_determines_identity_even_after_a_kind_write_or_delete() {
                let (mut s, _, old, layer, _) = reused(None, Some(6.0));
                let id = layer.id;
                let earlier = layer.create(None, Some(NodeGuid::fresh()));
                let moved = Change::Set { id, prop: Prop::Kind, value: Json::of(&path(1.0, None)).unwrap() };
                let mut batch = vec![earlier, Change::Delete { id }, layer.create(None, None), moved];
                refused(&mut s, old, update(batch.clone(), batch.clone()));
                batch.push(Change::Delete { id });
                refused(&mut s, old, update(batch.clone(), batch));
            }

            #[test]
            fn a_skipped_creation_cannot_supply_a_missing_token() {
                let (mut s, _, old, layer, _) = reused(None, Some(6.0));
                let unknown = layer.create(None, None);
                let explicit = layer.create(None, Some(layer.guid));
                let changes = vec![unknown.clone(), explicit.clone()];
                refused(&mut s, old, update(changes.clone(), changes));
                // The inverse order keeps the first creation's known identity.
                accepted(&mut s, old, vec![explicit, unknown], layer.id, layer.guid, path(0.0, None));
            }

            #[test]
            fn a_skipped_creation_cannot_cancel_undo_protection() {
                let (mut s, _, old, layer, _) = reused(Some(2.0), None);
                let set = Change::Set { id: layer.id, prop: Prop::Kind, value: Json::of(&path(1.0, None)).unwrap() };
                let changes = vec![layer.create(None, None), layer.create(None, Some(NodeGuid::fresh())), set];
                let edit = BranchReq::Edit { id: "b1".into(), changes };
                refused(&mut s, old, ClientMsg::Branch(Box::new(edit)));
            }

            #[test]
            fn a_fresh_generation_after_undo_can_take_its_own_kind() {
                let (mut s, _, old, layer, _) = reused(Some(2.0), Some(6.0));
                let id = layer.id;
                let guid = NodeGuid::fresh();
                let kind = path(1.0, None);
                let set = Change::Set { id, prop: Prop::Kind, value: Json::of(&kind).unwrap() };
                let batch = vec![layer.create(None, None), Change::Delete { id }, layer.create(None, Some(guid)), set];
                accepted(&mut s, old, batch, id, guid, kind);
            }

            #[test]
            fn restoring_old_ink_must_respect_weight_changes_and_clears() {
                for current in [Some(6.0), None] {
                    let (mut s, _, old, layer, _) = reused(Some(2.0), current);
                    let changes = vec![layer.create(None, None)];
                    refused(&mut s, old, update(changes.clone(), changes));
                }
            }

            #[test]
            fn a_matching_tokenless_undo_preserves_identity_and_ink_on_replay() {
                for weight in [None, Some(2.0)] {
                    let (mut s, _, old, layer, _) = reused(weight, weight);
                    let changes = vec![layer.create(None, None)];
                    accepted(&mut s, old, changes, layer.id, layer.guid, path(0.0, weight.map(ink)));
                }
            }

            #[test]
            fn a_local_undo_does_not_authorise_stripping_an_explicitly_different_layer() {
                let (mut s, _, old, layer, guid) = reused(None, Some(6.0));
                refused(&mut s, old, branch_edit(layer.create(None, Some(guid))));
                s.receive(old, branch_edit(layer.create(None, None)));
                assert_eq!(branch_head(&s).node(layer.id).unwrap().guid, layer.guid);
            }

            #[test]
            fn a_checkpoint_from_a_different_generation_cannot_hide_behind_the_base_id() {
                let (mut s, editor, old, layer) = initial(None);
                let delete = Change::Delete { id: layer.id };
                let guid = NodeGuid::fresh();
                main_edit(&mut s, editor, delete.clone());
                main_edit(&mut s, editor, layer.create(Some(6.0), Some(guid)));
                main_edit(&mut s, editor, delete.clone());
                s.journaling(true);
                for token in [Some(guid), None] {
                    refused_save(&mut s, old, vec![delete.clone(), layer.create(None, token)]);
                }
                assert!(s.take_journal().is_empty());
                s.receive(old, save("v1", vec![delete, layer.create(None, Some(NodeGuid::fresh()))]));
                assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 1);
            }

            #[test]
            fn a_history_restore_checks_the_original_request_after_restart() {
                let (mut s, editor, _, layer) = initial(None);
                let delete = Change::Delete { id: layer.id };
                let painted = layer.create(Some(6.0), Some(NodeGuid::fresh()));
                s.receive(editor, save("v1", vec![delete.clone(), painted]));
                s.receive(editor, branch_edit(delete));
                assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 1);
                let mut s = Server::restore(s.state().unwrap(), "tok", Limits::default()).unwrap();
                let (old, _) = s.join(hello_of(&client_version().replace(" segment-strokes", ""))).unwrap();
                refused(&mut s, old, branch_edit(layer.create(None, None)));
                s.receive(old, branch_edit(layer.create(None, Some(layer.guid))));
                assert_eq!(branch_head(&s).node(layer.id).unwrap().guid, layer.guid);
            }

            #[test]
            fn a_tokenless_merge_into_main_cannot_borrow_mains_deleted_guid() {
                let (mut s, editor, old, layer) = initial(None);
                let delete = Change::Delete { id: layer.id };
                let changes = vec![delete.clone(), layer.create(Some(6.0), Some(NodeGuid::fresh()))];
                s.receive(editor, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes })));
                assert_eq!(branch_head(&s).node(layer.id).unwrap().kind, path(0.0, Some(ink(6.0))));
                main_edit(&mut s, editor, delete);
                s.journaling(true);
                let (reason, _) = rejected(&mut s, old, vec![layer.create(None, None)]);
                assert!(reason.contains("segment"));
                // Main records the refused batch for reconnect, never an accepted change.
                assert!(matches!(s.take_journal().as_slice(), [Journal::Refused { client, .. }] if *client == old));
                main_edit(&mut s, old, layer.create(None, Some(layer.guid)));
                assert_eq!(s.document().node(layer.id).unwrap().guid, layer.guid);
            }
        }

        #[test]
        fn a_transfer_prepared_before_deletion_cannot_lose_the_stroke_on_either_side() {
            let (mut s, editor, old, layer) = after_delete(Some(6.0));
            let stale = vec![layer.create(None, Some(layer.guid))];
            refused(&mut s, old, update(stale.clone(), stale.clone()));
            refused(&mut s, old, update(stale.clone(), vec![]));
            refused(&mut s, old, update(vec![], stale.clone()));

            let unknown = vec![layer.create(None, None)];
            refused(&mut s, old, update(unknown.clone(), unknown));

            // A capable editor may deliberately omit the stroke.
            s.receive(editor, update(stale.clone(), stale));
            assert_eq!(branch_head(&s).node(layer.id).unwrap().kind, path(0.0, None));
        }

        #[test]
        fn a_restart_and_a_later_kind_write_cannot_hide_a_tokenless_transfer() {
            let (s, _, _, layer) = after_delete(Some(6.0));
            let mut s = Server::restore(s.state().unwrap(), "tok", Limits::default()).unwrap();
            let (old, _) = s.join(hello_of(&client_version().replace(" segment-strokes", ""))).unwrap();
            let moved = Change::Set { id: layer.id, prop: Prop::Kind, value: Json::of(&path(1.0, None)).unwrap() };
            let changes = vec![layer.create(None, None), moved];
            refused(&mut s, old, update(changes.clone(), changes));
        }

        #[test]
        fn a_create_then_delete_cannot_store_a_stripped_undo_record() {
            let (mut s, _, old, layer) = after_delete(Some(6.0));
            let changes = vec![layer.create(None, None), Change::Delete { id: layer.id }];
            refused(&mut s, old, update(changes.clone(), changes));
        }

        #[test]
        fn restoring_then_deleting_an_edge_must_keep_the_same_undo_record() {
            for clear in [false, true] {
                let (mut d, page, _) = doc();
                let id = d.create(page, path(0.0, Some(ink(2.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
                let layer = Layer { id, page, guid: d.node(id).unwrap().guid };
                let (mut s, editor, old) = clients(d);
                start(&mut s, editor, vec![]);
                if clear {
                    main_edit(&mut s, editor, Change::Set { id, prop: Prop::Kind, value: Json::of(&path(0.0, None)).unwrap() });
                }
                main_edit(&mut s, editor, Change::Delete { id });
                s.receive(editor, update(vec![Change::Delete { id }], vec![Change::Delete { id }]));
                assert_eq!(s.state().unwrap().branches[0].rev, 1);
                let undo = vec![layer.create(None, None), Change::Delete { id }];
                let request = update(undo.clone(), undo);
                if clear {
                    refused(&mut s, old, request);
                } else {
                    s.receive(old, request);
                    assert_eq!(s.state().unwrap().branches[0].rev, 2);
                }
            }
        }

        #[test]
        fn a_delayed_branch_creation_cannot_strip_the_deleted_source() {
            let (mut s, _, old, layer) = after_delete(Some(6.0));
            let req = BranchReq::Create {
                id: "b2".into(),
                name: "Delayed".into(),
                time: 2,
                base_seq: 1,
                base_diff: vec![layer.create(None, Some(layer.guid))],
                head_diff: vec![],
            };
            refused(&mut s, old, ClientMsg::Branch(Box::new(req)));
        }

        #[test]
        fn an_edit_bringing_the_layer_to_a_branch_checks_the_deleted_source() {
            let (mut s, _, old, layer) = after_delete(Some(6.0));
            refused(&mut s, old, branch_edit(layer.create(None, Some(layer.guid))));
        }

        #[test]
        fn a_delayed_checkpoint_cannot_strip_a_layer_deleted_only_on_main() {
            let (mut s, _, old, layer) = after_delete(Some(6.0));
            s.journaling(true);
            refused_save(&mut s, old, vec![layer.create(None, Some(layer.guid))]);
            assert!(s.take_journal().is_empty());
        }

        #[test]
        fn a_deleted_plain_path_and_a_new_generation_remain_available() {
            for weight in [None, Some(6.0)] {
                let (mut s, _, old, layer) = after_delete(weight);
                let guid = if weight.is_some() { NodeGuid::fresh() } else { layer.guid };
                let changes = vec![layer.create(None, Some(guid))];
                s.receive(old, update(changes.clone(), changes));
                let head = branch_head(&s);
                let node = head.node(layer.id).unwrap();
                assert_eq!(node.guid, guid);
                assert_eq!(node.kind, path(0.0, None));
            }
        }

        #[test]
        fn an_empty_update_cannot_skip_a_weight_change_before_deletion() {
            for last in [Some(6.0), None, Some(2.0)] {
                let (mut d, page, _) = doc();
                let id = d.create(page, path(0.0, Some(ink(2.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
                let (mut s, editor, old) = clients(d);
                let local = path(1.0, Some(ink(9.0)));
                start(&mut s, editor, vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&local).unwrap() }]);
                let paint = Change::Set { id, prop: Prop::Kind, value: Json::of(&path(0.0, last.map(ink))).unwrap() };
                main_edit(&mut s, editor, paint);
                main_edit(&mut s, editor, Change::Delete { id });
                if last == Some(2.0) {
                    s.receive(old, update(vec![], vec![]));
                    assert_eq!(s.state().unwrap().branches[0].rev, 1);
                } else {
                    refused(&mut s, old, update(vec![], vec![]));
                }

                // Taking main's deletion for the base can still keep the local head.
                s.receive(old, update(vec![Change::Delete { id }], vec![]));
                assert!(s.state().unwrap().branches[0].base_diff.is_empty());
                assert_eq!(branch_head(&s).node(id).unwrap().kind, local);
            }
        }

        #[test]
        fn a_deleted_branch_layer_does_not_lock_local_edits_to_a_live_main_path() {
            let (mut d, page, _) = doc();
            let id = d.create(page, path(0.0, None), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
            let (mut s, editor, old) = clients(d);
            let painted = path(0.0, Some(ink(6.0)));
            start(&mut s, editor, vec![Change::Set { id, prop: Prop::Kind, value: Json::of(&painted).unwrap() }]);
            s.receive(editor, branch_edit(Change::Delete { id }));
            assert!(!branch_head(&s).contains(id));
            let local = path(1.0, None);
            main_edit(&mut s, old, Change::Set { id, prop: Prop::Kind, value: Json::of(&local).unwrap() });
            assert_eq!(s.document().node(id).unwrap().kind, local);
        }
    }

    mod delayed_strokes {
        use super::*;

        fn update(base_changes: Vec<Change>, head_changes: Vec<Change>) -> ClientMsg {
            ClientMsg::Branch(Box::new(BranchReq::UpdateFromMain { id: "b1".into(), base_changes, head_changes }))
        }

        fn refused_update(s: &mut Server, old: u32, request: ClientMsg) {
            let before = s.state().unwrap();
            s.journaling(true);
            let out = s.receive(old, request);
            assert!(
                matches!(out.as_slice(), [Outgoing::To(to, ServerMsg::Branch(ev))] if *to == old
                    && matches!(ev.as_ref(), BranchEvent::Rejected { reason, .. } if reason.contains("segment") && reason.contains("reconnect"))),
                "{out:?}"
            );
            assert_eq!(s.state().unwrap(), before);
            assert!(s.take_journal().is_empty());
        }

        fn check_update(rename: bool) {
            let (mut d, page, frame) = doc();
            let original = path(0.0, Some(ink(2.0)));
            let id = d.create(page, original.clone(), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
            let (mut s, editor, old) = clients(d);
            start(&mut s, editor, vec![]);
            let painted = path(0.0, Some(ink(6.0)));
            let paint = Change::Set { id, prop: Prop::Kind, value: Json::of(&painted).unwrap() };
            let name = Change::Set { id: frame, prop: Prop::Name, value: Json::of("Renamed").unwrap() };
            let visible: Vec<_> = rename.then_some(name).into_iter().collect();
            let mut changes = visible.clone();
            changes.push(paint);
            s.receive(editor, ClientMsg::Changes { base_seq: 0, batch_id: next_batch(), changes: changes.clone() });
            assert_eq!(s.document().node(id).unwrap().kind, painted);

            refused_update(&mut s, old, update(visible.clone(), visible.clone()));
            // The new base and the merged head must both account for the ink.
            refused_update(&mut s, old, update(changes.clone(), visible.clone()));
            refused_update(&mut s, old, update(visible.clone(), changes.clone()));

            // A capable editor can take main as the base and keep the branch's
            // own weight. The next legacy update has no change from main to miss.
            s.receive(editor, update(changes, visible));
            let branch = &s.state().unwrap().branches[0];
            assert!(branch.base_diff.is_empty());
            assert_eq!(branch_head(&s).node(id).unwrap().kind, original);
            s.receive(old, update(vec![], vec![]));
            assert_eq!(s.state().unwrap().branches[0].rev, branch.rev + 1);
            assert_eq!(branch_head(&s).node(id).unwrap().kind, original);
        }

        #[test]
        fn an_empty_update_cannot_omit_a_weight_change_on_main() {
            check_update(false);
        }

        #[test]
        fn a_rename_in_an_update_does_not_cover_a_weight_change_on_main() {
            check_update(true);
        }

        #[test]
        fn a_cleared_override_cannot_be_skipped_but_an_explicit_deletion_still_works() {
            let (mut d, page, _) = doc();
            let id = d.create(page, path(0.0, Some(ink(2.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
            let (mut s, editor, old) = clients(d);
            start(&mut s, editor, vec![]);
            let plain = path(0.0, None);
            let clear = Change::Set { id, prop: Prop::Kind, value: Json::of(&plain).unwrap() };
            s.receive(editor, ClientMsg::Changes { base_seq: 0, batch_id: next_batch(), changes: vec![clear] });
            assert_eq!(s.document().node(id).unwrap().kind, plain);
            refused_update(&mut s, old, update(vec![], vec![]));

            let delete = vec![Change::Delete { id }];
            s.receive(editor, ClientMsg::Changes { base_seq: s.seq(), batch_id: next_batch(), changes: delete.clone() });
            assert!(!s.document().contains(id));
            s.receive(old, update(delete.clone(), delete));
            let branch = &s.state().unwrap().branches[0];
            assert_eq!(branch.rev, 1);
            assert!(branch.base_diff.is_empty());
            assert!(!branch_head(&s).contains(id));
        }

        #[test]
        fn a_checkpoint_in_flight_must_not_lose_the_deleted_branch_vectors_stroke() {
            let (d, page, _) = doc();
            let (mut s, editor, old) = clients(d);
            let id = NodeId((u64::from(editor) << 32) | 10);
            let guid = NodeGuid::fresh();
            let create = |stroke, token: Option<NodeGuid>| {
                let props = token.into_iter().map(|g| (Prop::Guid, Json::of(&g).unwrap())).collect();
                Change::Create { id, kind: Json::of(&path(0.0, stroke)).unwrap(), parent: Some(page), position: "a5".into(), props }
            };
            start(&mut s, editor, vec![create(Some(ink(6.0)), Some(guid))]);
            let complete = s.state().unwrap().branches[0].head_diff.clone();
            let stripped = create(None, Some(guid));
            s.receive(editor, branch_edit(Change::Delete { id }));
            assert!(!branch_head(&s).contains(id));
            s.journaling(true);
            refused_save(&mut s, old, vec![stripped]);
            refused_save(&mut s, old, vec![create(None, None)]);
            assert!(s.take_journal().is_empty());

            // A newer editor can still save the actual checkpoint. An older
            // editor can save a deletion or a distinct, explicitly new layer.
            s.receive(editor, save("v1", complete.clone()));
            s.receive(old, save("v2", vec![]));
            s.receive(old, save("v3", vec![create(None, Some(NodeGuid::fresh()))]));
            let history = &s.state().unwrap().branch_versions[0].versions;
            assert_eq!(history.len(), 3);
            assert_eq!(history[0].diff, complete);
            assert!(history[1].diff.is_empty());
        }

        #[test]
        fn a_deleted_heads_stroke_may_differ_from_what_an_empty_checkpoint_inherits() {
            for last in [Some(ink(2.0)), Some(ink(6.0)), None] {
                let (mut d, page, _) = doc();
                let id = d.create(page, path(0.0, Some(ink(2.0))), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
                let (mut s, editor, old) = clients(d);
                let paint = Change::Set { id, prop: Prop::Kind, value: Json::of(&path(0.0, last)).unwrap() };
                start(&mut s, editor, vec![paint]);
                s.receive(editor, branch_edit(Change::Delete { id }));
                assert!(!branch_head(&s).contains(id));
                let inherited = last == Some(ink(2.0));
                if !inherited {
                    refused_save(&mut s, old, vec![]);
                }
                s.receive(if inherited { old } else { editor }, save("v1", vec![]));
                assert!(s.state().unwrap().branch_versions[0].versions[0].diff.is_empty());
            }
        }

        #[test]
        fn a_plain_branch_only_path_may_be_saved_after_deletion() {
            let (d, page, _) = doc();
            let (mut s, editor, old) = clients(d);
            let plain = branch_path(editor, page, None);
            start(&mut s, editor, vec![plain.clone()]);
            let Change::Create { id, .. } = &plain else { panic!() };
            s.receive(editor, branch_edit(Change::Delete { id: *id }));
            assert!(!branch_head(&s).contains(*id));
            s.receive(old, save("v1", vec![plain]));
            assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 1);
        }
    }

    #[test]
    fn a_styled_checkpoint_does_not_block_local_edits_saves_or_undo_of_a_different_shape() {
        let (mut d, page, _) = doc();
        let id = d.create(page, path(0.0, None), "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
        let (mut s, editor, old) = clients(d);
        start(&mut s, editor, vec![]);
        let replace = |y, stroke| Change::Set { id, prop: Prop::Kind, value: Json::of(&path(y, stroke)).unwrap() };
        s.receive(editor, save("v1", vec![replace(1.0, Some(ink(6.0)))]));
        assert_eq!(s.state().unwrap().branch_versions[0].versions.len(), 1);
        let local = replace(2.0, None);
        s.receive(old, branch_edit(local.clone()));
        assert!(s.state().unwrap().branches[0].head_diff.contains(&local));
        s.receive(old, save("v2", vec![local.clone()]));
        assert!(s.state().unwrap().branch_versions[0].versions[1].diff.contains(&local));
        s.receive(old, branch_edit(Change::Delete { id }));
        assert!(s.state().unwrap().branches[0].head_diff.contains(&Change::Delete { id }));
        let undo = Change::Create { id, kind: Json::of(&path(2.0, None)).unwrap(), parent: Some(page), position: "a5".into(), props: vec![] };
        s.receive(old, branch_edit(undo));
        assert!(s.state().unwrap().branches[0].head_diff.contains(&local));
    }
}

#[test]
fn legacy_vector_replacement_cannot_erase_a_segment_stroke() {
    use crate::message::{BranchEvent, BranchReq};
    use figcraft_doc::{SegmentStroke, VectorNetwork};
    use figcraft_geom::Point;
    let (mut d, page, _) = doc();
    let mut network = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(8.0, 0.0)], false);
    network.segments[0].stroke = Some(SegmentStroke { color: None, weight: Some(6.0) });
    let id = d.create(page, NodeKind::Vector { network: network.clone().into() }, "Path", 0.0, 0.0, 8.0, 1.0).unwrap();
    let mut s = Server::new(d, "tok", Limits::default());
    let (old, _) = s.join(hello_of("0.18.1 signals hosting comments packed")).unwrap();
    let rename = Change::Set { id, prop: Prop::Name, value: Json::of("Renamed").unwrap() };
    s.receive(old, ClientMsg::Changes { base_seq: s.seq(), batch_id: 1, changes: vec![rename] });
    assert_eq!(s.document().node(id).unwrap().name, "Renamed");
    // The old editor moved a point. It has no field for the edge weight.
    network.vertices[1].y = 1.0;
    network.segments[0].stroke = None;
    let value = Json::of(&NodeKind::Vector { network: network.into() }).unwrap();
    let replace = Change::Set { id, prop: Prop::Kind, value };
    let (reason, fixes) = rejected(&mut s, old, vec![replace.clone()]);
    assert!(reason.contains("segment"), "{reason}");
    assert!(!fixes.is_empty());
    // The final document has no vector to compare. Its deletion would
    // permanently record the unstyled replacement as the state for Undo.
    let changes = vec![replace.clone(), Change::Delete { id }];
    let (reason, _) = rejected(&mut s, old, changes.clone());
    assert!(reason.contains("segment"), "{reason}");
    assert!(s.state().unwrap().deleted_strokes.is_empty());
    let (peer, _) = s.join(hello_of(&client_version().replace(" segment-strokes", ""))).unwrap();
    let create =
        BranchReq::Create { id: "b1".into(), name: "Work".into(), time: 1_700_000_000, base_seq: s.seq(), base_diff: vec![], head_diff: vec![] };
    s.receive(peer, ClientMsg::Branch(Box::new(create)));
    let before = s.state().unwrap();
    assert_eq!(before.branches.len(), 1);
    let out = s.receive(peer, ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes })));
    assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Branch(ev))] if matches!(ev.as_ref(), BranchEvent::Rejected { .. })));
    assert_eq!(s.state().unwrap(), before);
    // A client that understands the field can intentionally clear it.
    let current = join(&mut s);
    s.receive(current.id(), ClientMsg::Changes { base_seq: s.seq(), batch_id: 1, changes: vec![replace] });
    let NodeKind::Vector { network } = &s.document().node(id).unwrap().kind else { panic!("expected the original vector") };
    assert!(network.segments[0].stroke.is_none());
    assert_eq!(network.vertices[1].y, 1.0);
}

#[test]
fn joining_checks_protocol_token_and_room() {
    let (d, _, _) = doc();
    let mut s = Server::new(d, "tok", Limits { max_peers: 2, ..Limits::default() });
    assert!(matches!(s.join(Hello { protocol: PROTOCOL + 1, ..hello("tok") }), Err(ServerMsg::Refused { .. })));
    assert!(matches!(s.join(hello("nope")), Err(ServerMsg::Refused { .. })));
    assert!(matches!(s.join(Hello { name: "x".repeat(65), ..hello("tok") }), Err(ServerMsg::Refused { .. })));
    let a = join(&mut s);
    let (b_id, out) = s.join(hello("tok")).unwrap();
    assert!(
        out.contains(&Outgoing::Others(b_id, ServerMsg::PeerJoined(crate::Peer { client_id: b_id, name: "Ada".into(), color: "#FF8800".into() })))
    );
    assert!(matches!(s.join(hello("tok")), Err(ServerMsg::Refused { .. })), "full");
    assert_ne!(a.id(), b_id);
    assert_eq!(a.document(), s.document(), "the welcome carries the document");
    assert_eq!(a.view(), s.replica());
    // Leaving frees the seat and tells the others.
    assert_eq!(s.leave(b_id), vec![Outgoing::Others(b_id, ServerMsg::PeerLeft { client_id: b_id })]);
    assert!(s.leave(b_id).is_empty());
    assert!(s.join(hello("tok")).is_ok());
}

#[test]
fn client_ids_skip_spaces_used_in_the_file() {
    let (mut d, page, _) = doc();
    d.insert(Node::new(NodeId((7 << 32) | 3), NodeKind::Rectangle, "from session 7", 1.0, 1.0), page, None).unwrap();
    let mut s = Server::new(d, "tok", Limits::default());
    assert_eq!(join(&mut s).id(), 8);
}

#[test]
fn batches_are_ordered_echoed_and_rebroadcast() {
    let (d, page, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut a = join(&mut s);
    let mut b = join(&mut s);
    let msg = edit(&mut a, |d| {
        d.create(frame, NodeKind::Rectangle, "R", 1.0, 2.0, 3.0, 4.0).unwrap();
    });
    assert_eq!(a.pending(), 1);
    let out = s.receive(a.id(), msg);
    assert_eq!(s.seq(), 1);
    for m in for_client(&out, a.id()) {
        assert!(a.receive(m, &NoRecompute).unwrap().is_empty());
    }
    for m in for_client(&out, b.id()) {
        b.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(a.pending(), 0);
    assert_eq!(a.view(), s.replica());
    assert_eq!(b.view(), s.replica());
    // The new node's id is in a's space.
    let r = s.document().node(frame).unwrap().children[0];
    assert_eq!(r.0 >> 32, u64::from(a.id()));
    // Ping, ack, presence.
    assert_eq!(s.receive(a.id(), ClientMsg::Ping), vec![Outgoing::To(a.id(), ServerMsg::Pong)]);
    assert!(s.receive(a.id(), ClientMsg::Ack { seq: 99 }).is_empty());
    assert_eq!(s.acked(a.id()), Some(1));
    let p = Presence { cursor: Some((page, 1.0, 2.0)), ..Default::default() };
    let out = s.receive(a.id(), ClientMsg::Presence(p.clone()));
    for m in for_client(&out, b.id()) {
        b.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(b.presence_of(a.id()), Some(&p));
    assert!(for_client(&out, a.id()).is_empty(), "not echoed");
    // Out-of-place messages.
    assert!(matches!(s.receive(a.id(), ClientMsg::Hello(hello("tok"))).as_slice(), [Outgoing::To(_, ServerMsg::Refused { .. })]));
    assert!(matches!(s.receive(999, ClientMsg::Ping).as_slice(), [Outgoing::To(999, ServerMsg::Refused { .. })]));
}

/// A new batch id (the server ignores a batch id it already processed).
fn next_batch() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn rejected(s: &mut Server, from: u32, changes: Vec<Change>) -> (String, Vec<Change>) {
    let batch = next_batch();
    let before = s.replica().clone();
    let out = s.receive(from, ClientMsg::Changes { base_seq: s.seq(), batch_id: batch, changes });
    assert_eq!(s.replica(), &before, "nothing applied");
    match out.as_slice() {
        [Outgoing::To(to, ServerMsg::Reject { batch_id, reason, fixes })] if *to == from && *batch_id == batch => (reason.clone(), fixes.clone()),
        other => panic!("not rejected: {other:?}"),
    }
}

#[test]
fn invalid_batches_are_rejected_whole() {
    let (d, page, frame) = doc();
    let mut s = Server::new(d, "tok", Limits { max_changes: 3, ..Limits::default() });
    let a = join(&mut s);
    let me = u64::from(a.id());
    let create = |id: u64, parent: NodeId| Change::Create {
        id: NodeId(id),
        kind: Json::of(&NodeKind::Frame).unwrap(),
        parent: Some(parent),
        position: "a5".into(),
        props: vec![],
    };
    let set = |id: NodeId, prop: Prop, v: serde_json::Value| Change::Set { id, prop, value: Json(v) };
    // Someone else's id space, or the old ids of the file.
    rejected(&mut s, a.id(), vec![create(((me + 1) << 32) | 1, frame)]);
    rejected(&mut s, a.id(), vec![create(77, frame)]);
    // A valid change with an invalid one: neither applies.
    let (reason, _) = rejected(&mut s, a.id(), vec![set(frame, Prop::Name, "ok".into()), set(NodeId(4242), Prop::Name, "x".into())]);
    assert!(reason.contains("deleted by someone else"), "{reason}");
    // A cycle through a new frame.
    rejected(&mut s, a.id(), vec![create((me << 32) | 1, frame), set(frame, Prop::Parent, serde_json::json!((me << 32) | 1))]);
    // Too many changes; based on the future.
    rejected(&mut s, a.id(), vec![set(frame, Prop::Name, "a".into()); 4]);
    let out = s.receive(a.id(), ClientMsg::Changes { base_seq: 5, batch_id: next_batch(), changes: vec![] });
    assert!(matches!(out.as_slice(), [Outgoing::To(_, ServerMsg::Reject { .. })]));
    // Deleting the last page.
    rejected(&mut s, a.id(), vec![Change::Delete { id: page }]);
    assert_eq!(s.seq(), 0);
}

#[test]
fn deleted_nodes_can_come_back_but_ids_are_never_handed_out_twice() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut a = join(&mut s);
    let b = join(&mut s);
    let gone = s.replica().clone();
    let snap = crate::replica::create_change(gone.document().node(frame).unwrap(), gone.key(frame)).unwrap();
    // b deletes the frame (an old id); a brings it back, as undo would.
    let out = s.receive(b.id(), ClientMsg::Changes { base_seq: 0, batch_id: 1, changes: vec![Change::Delete { id: frame }] });
    assert!(matches!(out.as_slice(), [Outgoing::All(ServerMsg::Changes(..))]));
    for m in for_client(&out, a.id()) {
        a.receive(m, &NoRecompute).unwrap();
    }
    let out = s.receive(a.id(), ClientMsg::Changes { base_seq: 1, batch_id: 1, changes: vec![snap.clone()] });
    assert!(matches!(out.as_slice(), [Outgoing::All(ServerMsg::Changes(..))]), "{out:?}");
    assert_eq!(s.document(), gone.document());
}

#[test]
fn a_viewers_refused_deletion_gets_no_repair() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let (id, out) = s.join_as(hello("tok"), crate::message::Access::View).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!() };
    let mut v = Client::join(welcome).unwrap();
    let del = edit(&mut v, |d| d.remove(frame).unwrap());
    let (reason, fixes) = rejected(
        &mut s,
        id,
        match del {
            ClientMsg::Changes { changes, .. } => changes,
            _ => panic!(),
        },
    );
    assert_eq!(reason, crate::VIEW_ONLY);
    assert!(fixes.is_empty(), "{fixes:?}");
}

#[test]
fn fixes_roll_a_rejected_client_back_to_the_server_state() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut a = join(&mut s);
    let mut b = join(&mut s);
    // b deletes the frame; meanwhile a renames it and adds a rectangle inside.
    let del = edit(&mut b, |d| d.remove(frame).unwrap());
    let mine = edit(&mut a, |d| {
        d.get_mut(frame).unwrap().name = "Mine".into();
        d.create(frame, NodeKind::Rectangle, "R", 0.0, 0.0, 5.0, 5.0).unwrap();
    });
    let optimistic = a.view().clone();
    let out_b = s.receive(b.id(), del);
    let out_a = s.receive(a.id(), mine);
    let [Outgoing::To(_, ServerMsg::Reject { fixes, .. })] = out_a.as_slice() else { panic!("{out_a:?}") };
    // A client without a confirmed copy can roll back with the fixes: they delete what the server
    // doesn't have (b's delete arrives first on a's connection).
    let mut rolled = optimistic.clone();
    let ServerMsg::Changes(crate::Accepted { changes, .. }) = &for_client(&out_b, a.id())[0] else { panic!() };
    rolled.apply(changes, Mode::Lenient).unwrap();
    rolled.apply(fixes, Mode::Lenient).unwrap();
    assert_eq!(rolled.document(), s.document());
    // The real client replays from its confirmed copy instead.
    for m in for_client(&out_b, a.id()).into_iter().chain(for_client(&out_a, a.id())) {
        a.receive(m, &NoRecompute).unwrap();
    }
    for m in for_client(&out_b, b.id()) {
        b.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(a.pending(), 0);
    assert_eq!(a.view(), s.replica());
    assert_eq!(b.view(), s.replica());
}

#[test]
fn a_refused_deep_delete_restores_each_node_once_in_linear_time() {
    const DEPTH: usize = 20_000;
    let (mut d, _, frame) = doc();
    let mut chain = vec![frame];
    while chain.len() < DEPTH {
        let parent = *chain.last().unwrap();
        chain.push(d.create(parent, NodeKind::Frame, "F", 0.0, 0.0, 1.0, 1.0).unwrap());
    }
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join(&mut s);
    // Every node of the chain deleted, plus a rename of a node nobody has: refused whole.
    let missing = NodeId(u64::MAX >> 1);
    let mut changes: Vec<Change> = chain.iter().map(|&id| Change::Delete { id }).collect();
    changes.push(Change::Set { id: missing, prop: Prop::Name, value: Json("x".into()) });
    // As many comment threads put, each twice: they go back to not existing, once each.
    let put = |c: u64| Change::Put { entry: Entry::Comment(c), value: Json(serde_json::json!({})) };
    changes.extend((1..=DEPTH as u64).chain(1..=DEPTH as u64).map(put));
    let started = std::time::Instant::now();
    let (_, fixes) = rejected(&mut s, a.id(), changes);
    let took = started.elapsed();
    assert_eq!(fixes.first(), Some(&Change::Delete { id: missing }));
    let restored: Vec<NodeId> = fixes[1..=DEPTH]
        .iter()
        .map(|c| match c {
            Change::Create { id, .. } => *id,
            other => panic!("not a creation: {other:?}"),
        })
        .collect();
    assert_eq!(restored, chain, "each deleted node comes back once, parents first");
    let removed: Vec<Change> = (1..=DEPTH as u64).map(|c| Change::Remove { entry: Entry::Comment(c) }).collect();
    assert_eq!(fixes[DEPTH + 1..], removed[..], "each entry once, in batch order");
    // Walking every deleted node's subtree again and comparing each fix with all the earlier
    // ones took 27 s in a debug build; once each takes 0.1 s.
    assert!(took < std::time::Duration::from_secs(10), "{took:?}");
}

#[test]
fn remote_batches_apply_under_pending_ones() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut a = join(&mut s);
    let mut b = join(&mut s);
    // a renames the frame and b moves it, at the same time; b's lands first.
    let rename = edit(&mut a, |d| d.get_mut(frame).unwrap().name = "A's name".into());
    let mv = edit(&mut b, |d| d.get_mut(frame).unwrap().transform = figcraft_geom::Affine::translate((50.0, 0.0)));
    let out_b = s.receive(b.id(), mv);
    for m in for_client(&out_b, a.id()) {
        a.receive(m, &NoRecompute).unwrap();
    }
    // a sees b's move and keeps its own pending rename.
    let n = a.document().node(frame).unwrap();
    assert_eq!((n.name.as_str(), n.transform.translation().x), ("A's name", 50.0));
    assert_eq!(a.pending(), 1);
    let out_a = s.receive(a.id(), rename);
    for m in for_client(&out_a, a.id()) {
        a.receive(m, &NoRecompute).unwrap();
    }
    for m in for_client(&out_b, b.id()).into_iter().chain(for_client(&out_a, b.id())) {
        b.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(a.view(), s.replica());
    assert_eq!(b.view(), s.replica());
    // Messages out of order are protocol errors.
    let stale = ServerMsg::Changes(crate::Accepted { seq: 1, author: b.id(), batch_id: 1, changes: vec![] });
    assert!(a.receive(stale, &NoRecompute).is_err());
    assert!(a.receive(ServerMsg::Reject { batch_id: 9, reason: String::new(), fixes: vec![] }, &NoRecompute).is_err());
    assert!(Client::join(ServerMsg::Pong).is_err());
}

#[test]
fn junk_batches_never_panic_and_never_corrupt_the_document() {
    use crate::change::{DocProp, Entry};
    use crate::sim::Rng;
    let (d, _, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join(&mut s);
    let me = u64::from(a.id());
    let mut rng = Rng::new(5);
    let values = [
        serde_json::json!(null),
        serde_json::json!(-1),
        serde_json::json!(1e300),
        serde_json::json!("a0V"),
        serde_json::json!("x"),
        serde_json::json!([1, 2, 3]),
        serde_json::json!({"type": "frame"}),
        serde_json::json!({"type": "page"}),
        serde_json::json!({"type": "polygon", "count": 4_000_000_000u64}),
        serde_json::json!([1.0, 0.0, 0.0, 1.0, 5.0, 5.0]),
        serde_json::json!(true),
    ];
    for round in 0..3000u64 {
        let ids: Vec<NodeId> = s.document().ids().collect();
        let id = |rng: &mut Rng| match rng.below(3) {
            0 => NodeId((me << 32) | rng.below(50) as u64),
            1 => NodeId(rng.below(10) as u64),
            _ => rng.pick(&ids).copied().unwrap_or(NodeId(1)),
        };
        let v = |rng: &mut Rng| Json(rng.pick(&values).cloned().unwrap_or_default());
        let n = 1 + rng.below(4);
        let mut changes = Vec::new();
        for _ in 0..n {
            let target = id(&mut rng);
            let parent = if rng.chance(0.2) { None } else { Some(id(&mut rng)) };
            changes.push(match rng.below(7) {
                0 => {
                    Change::Create { id: target, kind: v(&mut rng), parent, position: ["a0", "a1", "Zz", "bad"][rng.below(4)].into(), props: vec![] }
                }
                1 | 2 => Change::Set { id: target, prop: *rng.pick(Prop::FIELDS).unwrap_or(&Prop::Name), value: v(&mut rng) },
                3 => Change::Set {
                    id: target,
                    prop: if rng.chance(0.5) { Prop::Parent } else { Prop::Position },
                    value: Json(serde_json::json!(id(&mut rng).0)),
                },
                4 => Change::Delete { id: target },
                5 => Change::SetDoc {
                    prop: [DocProp::Name, DocProp::StyleOrder, DocProp::Libraries, DocProp::CurrentPage][rng.below(4)],
                    value: v(&mut rng),
                },
                _ => Change::Put { entry: Entry::Comment(rng.below(3) as u64), value: v(&mut rng) },
            });
        }
        let _ = s.receive(a.id(), ClientMsg::Changes { base_seq: s.seq(), batch_id: round + 1, changes });
        assert!(s.document().validate().is_empty(), "{:?}", s.document().validate());
    }
}

#[test]
fn the_client_version_announces_the_design_review() {
    assert!(reads_design_review(&client_version()));
    assert!(!reads_design_review("0.18.0 signals hosting comments packed"));
}

/// A capable editor, a peer built before the review existed, and a mixed batch: the old peer
/// hears the same batch without the review-setting edit, the new peer hears it whole.
#[test]
fn a_review_edit_reaches_only_the_peers_that_read_it() {
    let (d, _, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let capable = join(&mut s);
    let (old_id, out) = s.join(hello_of("0.18.0 signals hosting comments packed")).unwrap();
    let old = {
        let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
        Client::join(welcome).unwrap()
    };
    assert_eq!(old.id(), old_id);

    // One batch: rename the document (everyone) and set the review grid (capable peers only).
    let batch = vec![
        Change::SetDoc { prop: DocProp::Name, value: Json::of("Renamed").unwrap() },
        Change::SetDoc { prop: DocProp::DesignReview, value: Json(serde_json::json!({"preset": "strict", "grid": 8.0})) },
    ];
    let out = s.receive(capable.id(), ClientMsg::Changes { base_seq: s.seq(), batch_id: 1, changes: batch });
    let for_old = for_client(&out, old.id());
    assert!(accepted_changes(&for_old).iter().all(|c| !c.is_design_review()), "the old peer's copy carries no review edit: {:?}", for_old);
    assert!(
        accepted_changes(&for_old).iter().any(|c| matches!(c, Change::SetDoc { prop: DocProp::Name, .. })),
        "the old peer still hears the rename: {:?}",
        for_old
    );
    let for_new = for_client(&out, capable.id());
    assert_eq!(accepted_changes(&for_new).len(), 2, "the capable peer hears both: {for_new:?}");

    // A capable newcomer's catch-up (a fresh join, so a delta snapshot) carries the settings.
    let (_, out) = s.join(hello("tok")).unwrap();
    let Some(Outgoing::To(_, welcome @ ServerMsg::Welcome { .. })) =
        out.into_iter().find(|o| matches!(o, Outgoing::To(_, ServerMsg::Welcome { .. })))
    else {
        panic!("no welcome");
    };
    let joined = Client::join(welcome).unwrap();
    assert!(!joined.document().design_review.is_default(), "capable newcomer carries design review settings");

    // An old newcomer's catch-up carries none, and still has the rename.
    let (_, out) = s.join(hello_of("0.18.0 signals hosting comments packed")).unwrap();
    let Some(Outgoing::To(_, ServerMsg::Welcome { catch_up, .. })) =
        out.into_iter().find(|o| matches!(o, Outgoing::To(_, ServerMsg::Welcome { .. })))
    else {
        panic!("no welcome");
    };
    let crate::message::CatchUp::Snapshot(changes) = catch_up else { panic!("not a snapshot") };
    assert!(changes.iter().all(|c| !c.is_design_review()), "{changes:?}");
    assert!(changes.iter().any(|c| matches!(c, Change::SetDoc { prop: DocProp::Name, .. })), "{changes:?}");
}

/// The token equivalent of [`a_review_edit_reaches_only_the_peers_that_read_it`]: a capable
/// peer's creations and token edits reach a peer built before tokens existed with the token left
/// out (the creation itself still arrives), and a newcomer that doesn't announce `node-guid`
/// catches up with a filtered snapshot instead of the cached delta snapshot (whose guid deltas
/// it couldn't decode).
#[test]
fn a_capable_peers_tokens_reach_only_peers_that_read_them() {
    assert!(reads_node_guid(&client_version()));
    // An otherwise current peer that just doesn't announce the token word.
    let old_version = client_version().replace(" node-guid", "");
    assert!(!reads_node_guid(&old_version));
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    // `join` dropped the server's ready_for signals; deliver the token one a real join receives,
    // so this client's batches carry tokens (until then it strips them, see the client-side test).
    capable.receive(ServerMsg::Signal { client_id: capable.id(), signal: Signal::ready_for(Signal::NODE_GUID) }, &NoRecompute).unwrap();
    let (old_id, out) = s.join(hello_of(&old_version)).unwrap();
    let old = {
        let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
        Client::join(welcome).unwrap()
    };
    assert_eq!(old.id(), old_id);
    let carries_guid = |ms: &[ServerMsg]| {
        accepted_changes(ms).iter().any(|c| match c {
            Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Guid),
            Change::Set { prop: Prop::Guid, .. } => true,
            _ => false,
        })
    };

    // The capable peer makes a layer: its batch carries the token property.
    let msg = edit(&mut capable, |d| {
        d.create(frame, NodeKind::Rectangle, "Made", 0.0, 0.0, 10.0, 10.0).unwrap();
    });
    let ClientMsg::Changes { changes, .. } = &msg else { panic!("not a batch") };
    assert!(
        changes.iter().any(|c| matches!(c, Change::Create { props, .. } if props.iter().any(|(p, _)| *p == Prop::Guid))),
        "the author's batch carries the token: {changes:?}"
    );
    let made = changes.iter().find_map(|c| c.node()).expect("the creation");
    let out = s.receive(capable.id(), msg);
    let for_old = for_client(&out, old.id());
    assert!(!carries_guid(&for_old), "no token reaches the old peer: {for_old:?}");
    assert!(
        accepted_changes(&for_old).iter().any(|c| matches!(c, Change::Create { id, .. } if *id == made)),
        "the layer itself still arrives: {for_old:?}"
    );
    let for_new = for_client(&out, capable.id());
    assert!(carries_guid(&for_new), "the capable peer hears the token whole: {for_new:?}");

    // A token-only edit is left out entirely for the old peer (an empty batch, still sequenced).
    let msg = edit(&mut capable, |d| d.get_mut(made).unwrap().guid = NodeGuid::fresh());
    let out = s.receive(capable.id(), msg);
    let for_old = for_client(&out, old.id());
    assert!(accepted_changes(&for_old).is_empty(), "nothing readable in a token-only batch: {for_old:?}");
    assert!(for_old.iter().any(|m| matches!(m, ServerMsg::Changes(_))), "the old peer still takes the sequence step: {for_old:?}");

    // A newcomer that doesn't announce the token catches up with a snapshot (never the cached
    // delta snapshot), with no token property anywhere and the layer itself present.
    let (_, out) = s.join(hello_of(&old_version)).unwrap();
    let Some(Outgoing::To(_, ServerMsg::Welcome { catch_up, .. })) =
        out.into_iter().find(|o| matches!(o, Outgoing::To(_, ServerMsg::Welcome { .. })))
    else {
        panic!("no welcome");
    };
    let CatchUp::Snapshot(changes) = catch_up else { panic!("not a snapshot") };
    assert!(
        changes.iter().all(|c| match c {
            Change::Create { props, .. } => props.iter().all(|(p, _)| *p != Prop::Guid),
            Change::Set { prop: Prop::Guid, .. } => false,
            _ => true,
        }),
        "{changes:?}"
    );
    assert!(changes.iter().any(|c| matches!(c, Change::Create { id, .. } if *id == made)), "{changes:?}");

    // A capable newcomer still gets the delta snapshot, token included.
    let (_, out) = s.join(hello("tok")).unwrap();
    let Some(Outgoing::To(_, welcome @ ServerMsg::Welcome { .. })) =
        out.into_iter().find(|o| matches!(o, Outgoing::To(_, ServerMsg::Welcome { .. })))
    else {
        panic!("no welcome");
    };
    let joined = Client::join(welcome).unwrap();
    assert_eq!(joined.document().node(made).unwrap().guid, s.document().node(made).unwrap().guid);
}

/// Tokens are captured as each delete lands, not from the pre-batch tree: a layer moved into a
/// subtree this same batch deletes (or created inside it) is tombstoned with its token too, and
/// a tokenless restoration of it rejoins that identity.
#[test]
fn a_layer_moved_into_a_deleted_subtree_keeps_its_token_in_the_tombstone() {
    let (mut d, page, frame) = doc();
    let x = d.create(page, NodeKind::Rectangle, "X", 50.0, 0.0, 10.0, 10.0).unwrap();
    let x_guid = d.node(x).unwrap().guid;
    let mut s = Server::new(d, "tok", Limits::default());
    let a = join(&mut s);
    let y = NodeId((u64::from(a.id()) << 32) | 77);
    let batch = vec![
        Change::Create {
            id: y,
            kind: Json::of(&NodeKind::Rectangle).unwrap(),
            parent: Some(frame),
            position: "a0".into(),
            props: vec![(Prop::Name, Json::of("Y").unwrap())],
        },
        Change::Set { id: x, prop: Prop::Parent, value: Json::of(&Some(frame)).unwrap() },
        Change::Delete { id: frame },
    ];
    let out = s.receive(a.id(), ClientMsg::Changes { base_seq: 0, batch_id: 1, changes: batch });
    assert!(out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Refused { .. }))), "accepted: {out:?}");
    assert!(!s.document().contains(x) && !s.document().contains(y) && !s.document().contains(frame));
    let tombstones = &s.state().unwrap().deleted_guids;
    assert_eq!(tombstones.get(&x), Some(&x_guid), "moved-in layer tombstoned with its token");
    let y_guid = tombstones.get(&y).copied().expect("created-in-batch layer tombstoned too");
    assert!(!y_guid.is_zero());

    // A tokenless restoration of the moved-in layer rejoins its token.
    let restore = Change::Create {
        id: x,
        kind: Json::of(&NodeKind::Rectangle).unwrap(),
        parent: Some(page),
        position: "a0".into(),
        props: vec![(Prop::Name, Json::of("X").unwrap())],
    };
    let out = s.receive(a.id(), ClientMsg::Changes { base_seq: 1, batch_id: 2, changes: vec![restore] });
    assert!(out.iter().all(|o| !matches!(o, Outgoing::To(_, ServerMsg::Refused { .. }))), "restoration accepted: {out:?}");
    assert_eq!(s.document().node(x).unwrap().guid, x_guid, "restoration kept the moved-in layer's token");
}

/// The other direction of the same negotiation: a client doesn't know the server reads layer
/// tokens until the server says so (a `ready_for(nodeGuid)` signal after the welcome). Until
/// then its batches leave the token properties out — an older server couldn't decode them at
/// all — and once told, they ride along.
#[test]
fn a_client_strips_tokens_until_the_server_says_it_reads_them() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    // A welcome that carries no token capability (the hello never announced node-guid), and no
    // signals delivered after it: this client is exactly as informed as one talking to a
    // server from before tokens existed.
    let old_version = client_version().replace(" node-guid", "");
    let (_, out) = s.join(hello_of(&old_version)).unwrap();
    let welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, w @ ServerMsg::Welcome { .. }) => Some(w),
            _ => None,
        })
        .unwrap();
    let mut c = Client::join(welcome).unwrap();
    let carries_guid = |changes: &[Change]| {
        changes.iter().any(|ch| match ch {
            Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Guid),
            Change::Set { prop: Prop::Guid, .. } => true,
            _ => false,
        })
    };
    let msg = edit(&mut c, |d| {
        d.create(frame, NodeKind::Rectangle, "Made", 0.0, 0.0, 10.0, 10.0).unwrap();
    });
    let ClientMsg::Changes { changes, .. } = &msg else { panic!("not a batch") };
    assert!(!carries_guid(changes), "no token rides before the server says it reads them: {changes:?}");
    let seq = s.seq();
    let _ = s.receive(c.id(), msg);
    assert_eq!(s.seq(), seq + 1, "the stripped batch still takes its sequence step");

    // The server says it reads tokens.
    c.receive(ServerMsg::Signal { client_id: c.id(), signal: Signal::ready_for(Signal::NODE_GUID) }, &NoRecompute).unwrap();
    let msg = edit(&mut c, |d| {
        d.create(frame, NodeKind::Rectangle, "Made2", 20.0, 0.0, 10.0, 10.0).unwrap();
    });
    let ClientMsg::Changes { changes, .. } = &msg else { panic!("not a batch") };
    assert!(carries_guid(changes), "tokens ride along once the server said so: {changes:?}");

    // And a fresh join's answers really carry the announcement.
    let (_, out) = s.join(hello("tok")).unwrap();
    assert!(
        out.iter().any(
            |o| matches!(o, Outgoing::To(_, ServerMsg::Signal { signal, .. }) if signal.kind == Signal::READY && signal.text == Signal::NODE_GUID)
        ),
        "join announces node-guid: {out:?}"
    );
}

/// A repeat edit the server missed before a disconnect goes out whole on the reconnect: the
/// welcome itself says the server reads repeats, so the replay right after it (before the
/// separate `ready_for(repeat)` signal arrives) doesn't strip the repeat.
#[test]
fn a_repeat_edit_queued_over_a_reconnect_is_replayed_whole() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut c = join(&mut s);
    assert!(c.server_reads_repeat());
    let mut group = None;
    let _lost = edit(&mut c, |d| {
        let g = d.create(frame, NodeKind::Group, "Ring", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(g).unwrap().repeat = Some(Box::new(figcraft_doc::Repeat { kind: figcraft_doc::RepeatKind::Radial, count: 8, offset: 20.0 }));
        group = Some(g);
    });
    let group = group.unwrap();
    c.disconnect();
    s.leave(c.id());
    let ClientMsg::Hello(h) = c.reconnect(hello("tok")) else { panic!("not a hello") };
    let (id, out) = s.join(h).unwrap();
    // Only the welcome, as a poll that ends before the signals after it.
    let Some(Outgoing::To(to, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    assert_eq!(to, id);
    for m in c.receive(welcome, &NoRecompute).unwrap() {
        let _ = s.receive(id, m);
    }
    assert!(s.document().node(group).is_some_and(|n| n.repeat.as_ref().is_some_and(|r| r.count == 8)), "the server got the repeat");
}

/// Repeats are negotiated the same way: a client doesn't send a group's repeat (nor lets the app
/// edit one, see `server_reads_repeat`) until the server says it reads them, and a server of this
/// build says so to a client that announces repeats.
#[test]
fn a_client_strips_repeats_until_the_server_says_it_reads_them() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let old_version = client_version().replace(" repeat", "");
    let (_, out) = s.join(hello_of(&old_version)).unwrap();
    assert!(
        !out.iter().any(|o| matches!(o, Outgoing::To(_, ServerMsg::Signal { signal, .. }) if signal.text == Signal::REPEAT)),
        "no repeat announcement to a client that doesn't know them: {out:?}"
    );
    let welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, w @ ServerMsg::Welcome { .. }) => Some(w),
            _ => None,
        })
        .unwrap();
    let mut c = Client::join(welcome).unwrap();
    let carries_repeat = |msg: &ClientMsg| match msg {
        ClientMsg::Changes { changes, .. } => changes.iter().any(|ch| match ch {
            Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Repeat),
            Change::Set { prop: Prop::Repeat, .. } => true,
            _ => false,
        }),
        _ => panic!("not a batch"),
    };
    let repeat = |count| Some(Box::new(figcraft_doc::Repeat { kind: figcraft_doc::RepeatKind::Radial, count, offset: 20.0 }));
    let msg = edit(&mut c, |d| {
        let g = d.create(frame, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(g).unwrap().repeat = repeat(8);
    });
    assert!(!c.server_reads_repeat());
    assert!(!carries_repeat(&msg), "no repeat rides before the server says it reads them: {msg:?}");

    c.receive(ServerMsg::Signal { client_id: c.id(), signal: Signal::ready_for(Signal::REPEAT) }, &NoRecompute).unwrap();
    assert!(c.server_reads_repeat());
    let msg = edit(&mut c, |d| {
        let g = d.create(frame, NodeKind::Group, "G2", 20.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(g).unwrap().repeat = repeat(4);
    });
    assert!(carries_repeat(&msg), "repeats ride along once the server said so: {msg:?}");

    let (_, out) = s.join(hello_of(&client_version())).unwrap();
    assert!(
        out.iter()
            .any(|o| matches!(o, Outgoing::To(_, ServerMsg::Signal { signal, .. }) if signal.kind == Signal::READY && signal.text == Signal::REPEAT)),
        "join announces repeat: {out:?}"
    );
}

/// A legacy peer deletes a layer and undoes the deletion: its restoration goes out tokenless
/// (stripped for a server it believes older), but the server's tombstone rejoins the deleted
/// layer's token before applying and relaying, so capable peers keep the identity instead of
/// deriving a new one.
#[test]
fn a_tokenless_restoration_rejoins_the_deleted_layers_token() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    // The legacy peer joins with a hello that never announced tokens (its welcome carries no
    // capability, and no signals are delivered to it here): its sends strip, its receipts strip.
    let old_version = client_version().replace(" node-guid", "");
    let (_, out) = s.join(hello_of(&old_version)).unwrap();
    let welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, w @ ServerMsg::Welcome { .. }) => Some(w),
            _ => None,
        })
        .unwrap();
    let mut legacy = Client::join(welcome).unwrap();
    let deliver = |c: &mut Client, out: &[Outgoing]| {
        for m in for_client(out, c.id()) {
            c.receive(m, &NoRecompute).unwrap();
        }
    };

    let msg = edit(&mut capable, |d| {
        d.create(frame, NodeKind::Rectangle, "Made", 0.0, 0.0, 10.0, 10.0).unwrap();
    });
    let ClientMsg::Changes { changes, .. } = &msg else { panic!("not a batch") };
    let made = changes.iter().find_map(|c| c.node()).expect("the creation");
    let out = s.receive(capable.id(), msg);
    deliver(&mut capable, &out);
    deliver(&mut legacy, &out);
    let guid = s.document().node(made).unwrap().guid;
    assert!(!guid.is_zero(), "the server holds a real token for the layer");

    let msg = edit(&mut legacy, |d| {
        d.remove(made).unwrap();
    });
    let out = s.receive(legacy.id(), msg);
    deliver(&mut capable, &out);
    deliver(&mut legacy, &out);
    assert!(s.document().node(made).is_none());
    assert_eq!(s.state().unwrap().deleted_guids.get(&made), Some(&guid), "the tombstone remembers the token");

    let msgs = legacy.undo(&NoRecompute).unwrap();
    let undo_msg = msgs.into_iter().find(|m| matches!(m, ClientMsg::Changes { .. })).expect("the undo batch");
    let ClientMsg::Changes { changes, .. } = &undo_msg else { panic!("not a batch") };
    assert!(
        changes.iter().all(|c| !matches!(c, Change::Create { props, .. } if props.iter().any(|(p, _)| *p == Prop::Guid))),
        "tokenless on the wire: {changes:?}"
    );
    let out = s.receive(legacy.id(), undo_msg);
    assert_eq!(s.document().node(made).unwrap().guid, guid, "the server rejoins the tombstone identity");
    deliver(&mut capable, &out);
    assert_eq!(capable.document().node(made).unwrap().guid, guid, "capable peer keeps the same token");
}

/// A review-only batch advances the server sequence for every peer. An older peer must still be
/// sent the accepted batch, empty as it is, or it falls a sequence behind and refuses what
/// follows.
#[test]
fn a_review_only_batch_keeps_an_older_peer_in_step() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    let (old_id, out) = s.join(hello_of("0.18.0 signals hosting comments packed")).unwrap();
    let mut old = {
        let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
        Client::join(welcome).unwrap()
    };
    assert_eq!(old.id(), old_id);

    // Only the review settings change, so this batch has nothing for the older peer.
    let msg = edit(&mut capable, |d| d.design_review.grid = 8.0);
    let ClientMsg::Changes { changes, .. } = &msg else { panic!("not a batch") };
    assert!(!changes.is_empty() && changes.iter().all(Change::is_design_review), "review only: {changes:?}");
    let out = s.receive(capable.id(), msg);
    assert_eq!(s.seq(), 1);
    let to_old = for_client(&out, old.id());
    let empty = to_old.iter().any(|m| matches!(m, ServerMsg::Changes(a) if a.changes.is_empty()));
    assert!(empty, "the older peer is told the batch happened: {to_old:?}");
    for m in for_client(&out, capable.id()) {
        capable.receive(m, &NoRecompute).unwrap();
    }
    for m in to_old {
        old.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(old.seq(), s.seq());

    // The next ordinary edit still lands for it.
    let msg = edit(&mut capable, |d| {
        d.create(frame, NodeKind::Rectangle, "After", 0.0, 0.0, 10.0, 10.0).unwrap();
    });
    let out = s.receive(capable.id(), msg);
    for m in for_client(&out, capable.id()) {
        capable.receive(m, &NoRecompute).unwrap();
    }
    for m in for_client(&out, old.id()) {
        old.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(old.seq(), s.seq());
    assert_eq!(old.document().node(frame).map(|n| n.children.len()), Some(1), "the new node is there");
}

/// The same batch through the other catch-up path: a peer that was away comes back with a delta,
/// and the review-only batch is there as an accepted batch with nothing in it for it, so its
/// sequence carries on and the edits after it apply.
#[test]
fn a_review_only_batch_is_an_empty_delta_for_a_peer_that_was_away() {
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    let (old_id, out) = s.join(hello_of("0.18.0 signals hosting comments packed")).unwrap();
    let mut old = {
        let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
        Client::join(welcome).unwrap()
    };
    assert_eq!(old.id(), old_id);

    // One ordinary edit, so the peer's resume point sits before the review-only batch.
    let msg = edit(&mut capable, |d| {
        d.create(frame, NodeKind::Rectangle, "Before", 0.0, 0.0, 10.0, 10.0).unwrap();
    });
    let out = s.receive(capable.id(), msg);
    for m in for_client(&out, capable.id()) {
        capable.receive(m, &NoRecompute).unwrap();
    }
    for m in for_client(&out, old.id()) {
        old.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(old.seq(), 1);

    // It drops; only the review settings change while it is away.
    old.disconnect();
    let msg = edit(&mut capable, |d| d.design_review.grid = 8.0);
    let out = s.receive(capable.id(), msg);
    for m in for_client(&out, capable.id()) {
        capable.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(s.seq(), 2);

    // It comes back: the delta holds the batch, empty, and its sequence carries on.
    let ClientMsg::Hello(h) = old.reconnect(hello_of("0.18.0 signals hosting comments packed")) else {
        panic!("not a hello");
    };
    let (id, out) = s.join(h).unwrap();
    assert_eq!(id, old.id());
    let welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(to, w @ ServerMsg::Welcome { .. }) if to == id => Some(w),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no welcome"));
    assert!(
        matches!(&welcome, ServerMsg::Welcome { catch_up: CatchUp::Delta(list), .. } if list.len() == 1 && list[0].changes.is_empty()),
        "{welcome:?}"
    );
    old.receive(welcome, &NoRecompute).unwrap();
    assert_eq!(old.seq(), s.seq());

    // And the next ordinary edit still applies.
    let msg = edit(&mut capable, |d| {
        d.create(frame, NodeKind::Rectangle, "After", 0.0, 20.0, 10.0, 10.0).unwrap();
    });
    let out = s.receive(capable.id(), msg);
    for m in for_client(&out, old.id()) {
        old.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(old.seq(), s.seq());
    assert_eq!(old.document().node(frame).map(|n| n.children.len()), Some(2), "both nodes are there");
}

/// Document plugin data reaches the peers that read it, never one built before it (which gets the
/// same batch without it, still in step), and a store past the limits is refused.
#[test]
fn plugin_data_reaches_only_the_peers_that_read_it() {
    let (d, _, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    let older = client_version().replace(" plugin-data", "");
    assert!(!crate::message::reads_plugin_data(&older) && crate::message::reads_plugin_data(&client_version()));
    let (_, out) = s.join(hello_of(&older)).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    let mut old = Client::join(welcome).unwrap();

    let msg = edit(&mut capable, |d| {
        d.name = "Renamed".into();
        d.plugin_data.entry("org.example.sync".into()).or_default().insert("k".into(), "v".into());
    });
    let out = s.receive(capable.id(), msg);
    let to_old = for_client(&out, old.id());
    let is_plugin_data = |c: &&Change| matches!(c, Change::Put { entry: Entry::PluginData(..), .. });
    assert!(!accepted_changes(&to_old).iter().any(is_plugin_data), "{to_old:?}");
    assert_eq!(accepted_changes(&to_old).len(), 1, "the older peer still hears the rename");
    for m in to_old {
        old.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!((old.seq(), old.document().name.as_str()), (s.seq(), "Renamed"));
    assert!(old.document().plugin_data.is_empty());
    assert_eq!(s.document().plugin_data["org.example.sync"]["k"], "v");

    // A newcomer of this build gets it in its catch-up; an older one doesn't.
    let joined = join(&mut s);
    assert_eq!(joined.document().plugin_data, s.document().plugin_data);
    let (_, out) = s.join(hello_of(&older.replace(" delta-snapshot", ""))).unwrap();
    let Some(Outgoing::To(_, ServerMsg::Welcome { catch_up: CatchUp::Snapshot(changes), .. })) = out.into_iter().next() else {
        panic!("no snapshot")
    };
    assert!(!changes.iter().any(|c| is_plugin_data(&c)), "{changes:?}");

    // Two people writing other keys of the same plugin at once both keep their write.
    let mut other = joined;
    let mine = edit(&mut capable, |d| _ = d.plugin_data.get_mut("org.example.sync").unwrap().insert("mine".into(), "1".into()));
    let theirs = edit(&mut other, |d| _ = d.plugin_data.get_mut("org.example.sync").unwrap().insert("theirs".into(), "2".into()));
    s.receive(capable.id(), mine);
    s.receive(other.id(), theirs);
    assert_eq!(s.document().plugin_data["org.example.sync"].len(), 3, "{:?}", s.document().plugin_data);

    // Junk is refused: a key with a control character, a value past the limit.
    let id = "org.example.sync".to_string();
    for (batch_id, key, value) in [(9, "bad\u{7}", "v".to_string()), (10, "big", "x".repeat(figcraft_doc::plugin_store::MAX_PLUGIN_VALUE + 1))] {
        let changes = vec![Change::Put { entry: Entry::PluginData(id.clone(), key.into()), value: Json::of(&value).unwrap() }];
        let out = s.receive(capable.id(), ClientMsg::Changes { base_seq: s.seq(), batch_id, changes });
        assert!(for_client(&out, capable.id()).iter().any(|m| matches!(m, ServerMsg::Reject { .. })), "{key}");
    }
    // So is a batch whose keys together pass what one plugin may keep.
    let full = "x".repeat(figcraft_doc::plugin_store::MAX_PLUGIN_VALUE);
    let put = |k: usize| Change::Put { entry: Entry::PluginData("org.example.full".into(), format!("k{k}")), value: Json::of(&full).unwrap() };
    let out = s.receive(capable.id(), ClientMsg::Changes { base_seq: s.seq(), batch_id: 11, changes: (0..4).map(put).collect() });
    assert!(for_client(&out, capable.id()).iter().any(|m| matches!(m, ServerMsg::Reject { .. })));
    let out = s.receive(capable.id(), ClientMsg::Changes { base_seq: s.seq(), batch_id: 12, changes: (0..3).map(put).collect() });
    assert!(!for_client(&out, capable.id()).iter().any(|m| matches!(m, ServerMsg::Reject { .. })), "three fit");
    assert_eq!(s.document().plugin_data["org.example.sync"].len(), 3);
    assert_eq!(s.document().plugin_data["org.example.full"].len(), 3);
}

/// A group's repeat reaches the peers that read it. One built before it gets the same batches
/// without the repeat (still in step), and a catch-up it can decode: never a delta snapshot.
#[test]
fn a_repeat_reaches_only_the_peers_that_read_it() {
    use figcraft_doc::{Repeat, RepeatKind};
    let (d, _, frame) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    let older = client_version().replace(" repeat", "");
    assert!(!crate::message::reads_repeat(&older) && crate::message::reads_repeat(&client_version()));
    let (_, out) = s.join(hello_of(&older)).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    let mut old = Client::join(welcome).unwrap();
    let is_repeat = |c: &&Change| match c {
        Change::Set { prop, .. } => *prop == Prop::Repeat,
        Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Repeat),
        _ => false,
    };
    let rep = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 8, offset: 30.0 }));

    // A new repeated group, then a repeat put on a layer that is already there.
    let mut group = None;
    let msg = edit(&mut capable, |d| {
        let g = d.create(frame, NodeKind::Group, "Ring", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(g).unwrap().repeat = rep.clone();
        group = Some(g);
    });
    let group = group.unwrap();
    for m in for_client(&s.receive(capable.id(), msg), old.id()) {
        assert!(!accepted_changes(std::slice::from_ref(&m)).iter().any(is_repeat), "{m:?}");
        old.receive(m, &NoRecompute).unwrap();
    }
    let msg = edit(&mut capable, |d| d.get_mut(frame).unwrap().repeat = rep.clone());
    for m in for_client(&s.receive(capable.id(), msg), old.id()) {
        assert!(!accepted_changes(std::slice::from_ref(&m)).iter().any(is_repeat), "{m:?}");
        old.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(old.seq(), s.seq());
    assert!(old.document().node(group).is_some_and(|n| n.repeat.is_none()), "the group arrives, without its repeat");
    assert!(s.document().node(group).is_some_and(|n| n.repeat == rep));

    // A newcomer of this build gets the repeats; an older one gets a catch-up without them,
    // and no delta snapshot even though it announces reading those.
    let joined = join(&mut s);
    assert!(joined.document().node(frame).is_some_and(|n| n.repeat == rep));
    assert!(crate::message::reads_delta_snapshot(&older));
    let (_, out) = s.join(hello_of(&older)).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    let ServerMsg::Welcome { catch_up, .. } = &welcome else { panic!("not a welcome") };
    let base = match catch_up {
        CatchUp::Lean { base, .. } => base.as_ref(),
        c => c,
    };
    assert!(!matches!(base, CatchUp::DeltaSnapshot(_)), "{base:?}");
    let late = Client::join(welcome).unwrap();
    assert!(late.document().node(group).is_some_and(|n| n.repeat.is_none()));
    assert!(late.document().node(frame).is_some_and(|n| n.repeat.is_none()));
}

/// A refused batch's repair reaches a peer built before repeats in a form it reads: a repeated
/// group its refused deletion brings back comes without its repeat, and the peer applies it.
#[test]
fn a_repair_for_an_older_peer_leaves_out_the_repeat() {
    use figcraft_doc::{Repeat, RepeatKind};
    let (mut d, page, frame) = doc();
    let group = d.create(page, NodeKind::Group, "Ring", 200.0, 0.0, 10.0, 10.0).unwrap();
    d.create(group, NodeKind::Rectangle, "Petal", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(group).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 8, offset: 30.0 }));
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    let older = client_version().replace(" repeat", "");
    let (_, out) = s.join(hello_of(&older)).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    let mut old = Client::join(welcome).unwrap();

    // The frame goes; meanwhile the older peer deletes the repeated group and adds a layer to the
    // frame, so its whole batch is refused and the group has to come back.
    let del = edit(&mut capable, |d| d.remove(frame).unwrap());
    let mine = edit(&mut old, |d| {
        d.remove(group).unwrap();
        d.create(frame, NodeKind::Rectangle, "R", 0.0, 0.0, 5.0, 5.0).unwrap();
    });
    let out_del = s.receive(capable.id(), del);
    let out_old = s.receive(old.id(), mine);
    let [Outgoing::To(_, ServerMsg::Reject { fixes, .. })] = out_old.as_slice() else { panic!("{out_old:?}") };
    let has_repeat = |c: &Change| match c {
        Change::Set { prop, .. } => *prop == Prop::Repeat,
        Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Repeat),
        _ => false,
    };
    assert!(fixes.iter().any(|c| matches!(c, Change::Create { id, .. } if *id == group)), "the group comes back: {fixes:?}");
    assert!(!fixes.iter().any(has_repeat), "{fixes:?}");
    for m in for_client(&out_del, old.id()).into_iter().chain(for_client(&out_old, old.id())) {
        old.receive(m, &NoRecompute).unwrap();
    }
    assert_eq!(old.pending(), 0);
    assert!(old.document().node(group).is_some_and(|n| n.repeat.is_none()), "back, without its repeat");
}

/// A peer built before repeats deletes a repeated group and undoes it: its restoration can't carry
/// the repeat, so the server gives it back from the deleted group, and the group returns repeated
/// for everyone who reads repeats (a restart in between included).
#[test]
fn an_older_peers_undo_brings_a_repeated_group_back_repeated() {
    use figcraft_doc::{Repeat, RepeatKind};
    let (mut d, page, _) = doc();
    let group = d.create(page, NodeKind::Group, "Ring", 200.0, 0.0, 10.0, 10.0).unwrap();
    d.create(group, NodeKind::Rectangle, "Petal", 0.0, 0.0, 10.0, 10.0).unwrap();
    let rep = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 8, offset: 30.0 }));
    d.get_mut(group).unwrap().repeat = rep.clone();
    let mut s = Server::new(d, "tok", Limits::default());
    let mut capable = join(&mut s);
    let older = client_version().replace(" repeat", "");
    let (_, out) = s.join(hello_of(&older)).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    let mut old = Client::join(welcome).unwrap();
    let deliver = |c: &mut Client, out: &[Outgoing]| {
        for m in for_client(out, c.id()) {
            c.receive(m, &NoRecompute).unwrap();
        }
    };

    let msg = edit(&mut old, |d| d.remove(group).unwrap());
    let out = s.receive(old.id(), msg);
    deliver(&mut capable, &out);
    deliver(&mut old, &out);
    assert!(s.document().node(group).is_none());
    // Saved and restored meanwhile: the deleted group's repeat is kept with the session.
    let mut s = Server::restore(s.state().unwrap(), "tok", Limits::default()).unwrap();
    for c in [&capable, &old] {
        let version = if c.id() == old.id() { older.clone() } else { client_version() };
        s.join(Hello { resume: Some(c.resume()), ..hello_of(&version) }).unwrap();
    }

    let msgs = old.undo(&NoRecompute).unwrap();
    let undo = msgs.into_iter().find(|m| matches!(m, ClientMsg::Changes { .. })).expect("the undo batch");
    let out = s.receive(old.id(), undo);
    assert_eq!(s.document().node(group).map(|n| n.repeat.clone()), Some(rep.clone()), "back with its repeat");
    deliver(&mut capable, &out);
    assert_eq!(capable.document().node(group).map(|n| n.repeat.clone()), Some(rep), "for the peers that read it too");
}

/// The shared-branch counterpart: an older peer deletes a repeated group on a branch and undoes
/// it with a restoration that can't carry the repeat; the branch's tombstone gives it back, after
/// a save and restore too.
#[test]
fn an_older_peers_branch_undo_brings_a_repeated_group_back_repeated() {
    use crate::message::{BranchEvent, BranchReq};
    use figcraft_doc::{Repeat, RepeatKind};
    let (d, page, _) = doc();
    let mut s = Server::new(d, "tok", Limits::default());
    let capable = join(&mut s);
    let branch = |changes: Vec<Change>| ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes }));
    let create_branch = ClientMsg::Branch(Box::new(BranchReq::Create {
        id: "b1".into(),
        name: "B".into(),
        time: 1_700_000_000,
        base_seq: s.seq(),
        base_diff: Vec::new(),
        head_diff: Vec::new(),
    }));
    s.receive(capable.id(), create_branch);
    let rep = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 8, offset: 30.0 }));
    let group = NodeId((u64::from(capable.id()) << 32) | 500);
    let create = |repeat: bool| {
        let mut props =
            vec![(Prop::Name, Json::of("Ring").unwrap()), (Prop::Width, Json::of(&10.0f64).unwrap()), (Prop::Height, Json::of(&10.0f64).unwrap())];
        if repeat {
            props.push((Prop::Repeat, Json::of(&rep).unwrap()));
        }
        Change::Create { id: group, kind: Json::of(&NodeKind::Group).unwrap(), parent: Some(page), position: "a0".into(), props }
    };
    s.receive(capable.id(), branch(vec![create(true)]));
    let older = client_version().replace(" repeat", "");
    let (old, _) = s.join(hello_of(&older)).unwrap();
    s.receive(old, branch(vec![Change::Delete { id: group }]));

    // Saved and restored meanwhile: the branch's repeat tombstone is kept with the session.
    let mut s = Server::restore(s.state().unwrap(), "tok", Limits::default()).unwrap();
    let capable = join(&mut s);
    let (old, _) = s.join(hello_of(&older)).unwrap();

    let out = s.receive(old, branch(vec![create(false)]));
    let has_repeat = |changes: &[Change]| {
        changes.iter().any(|c| matches!(c, Change::Create { id, props, .. } if *id == group && props.iter().any(|(p, v)| *p == Prop::Repeat && *v == Json::of(&rep).unwrap())))
    };
    let for_capable: Vec<Change> = for_client(&out, capable.id())
        .into_iter()
        .filter_map(|m| match m {
            ServerMsg::Branch(ev) => match *ev {
                BranchEvent::Edited { changes, .. } => Some(changes),
                _ => None,
            },
            _ => None,
        })
        .flatten()
        .collect();
    assert!(has_repeat(&for_capable), "the branch's peers get the group back repeated: {out:?}");
    let saved = s.state().unwrap();
    assert!(has_repeat(&saved.branches[0].head_diff), "and so does the branch's head: {:?}", saved.branches[0].head_diff);
}
