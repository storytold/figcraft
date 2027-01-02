//! Diffing and applying documents directly (the engine-level round trips run real commands).

use std::collections::BTreeMap;
use std::sync::Arc;

use figcraft_color::{Color, Paint};
use figcraft_doc::{Comment, DesignPreset, DevSnapshot, Document, ImageData, MAX_DISABLED, Message, Node, NodeId, NodeKind, Style, StyleKind};

use crate::change::{Change, DocProp, Entry, Json, Prop};
use crate::replica::{Mode, Replica};
use crate::{Error, diff, message};

/// `apply(diff(a, b), a) == b`, positions included, also after an encode/decode round trip.
fn round_trip(a: &Replica, b: &Document) -> Vec<Change> {
    let d = diff(a, b).unwrap();
    let mut r = a.clone();
    r.apply(&d.changes, Mode::Strict).unwrap();
    assert_eq!(r.document(), b, "{:#?}", d.changes);
    assert_eq!(r, d.replica, "positions agree");
    let wire: Vec<Change> = message::decode(&message::encode(&d.changes).unwrap(), usize::MAX).unwrap();
    assert_eq!(wire, d.changes, "binary round trip");
    let json: Vec<Change> = message::decode_json(&message::encode_json(&d.changes).unwrap(), usize::MAX).unwrap();
    assert_eq!(json, d.changes, "JSON round trip");
    d.changes
}

fn rect(doc: &mut Document, parent: NodeId, name: &str) -> NodeId {
    doc.create(parent, NodeKind::Rectangle, name, 0.0, 0.0, 10.0, 10.0).unwrap()
}

fn setup() -> (Replica, NodeId, NodeId, Vec<NodeId>) {
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let frame = doc.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 200.0).unwrap();
    let kids = (0..5).map(|i| rect(&mut doc, frame, &format!("R{i}"))).collect();
    (Replica::new(doc), page, frame, kids)
}

#[test]
fn property_edits_send_only_what_changed() {
    let (a, _, _, kids) = setup();
    let mut b = a.document().clone();
    b.get_mut(kids[1]).unwrap().opacity = 0.5;
    b.get_mut(kids[1]).unwrap().fills = vec![Paint::solid(Color::from_rgb8_const(1, 2, 3))];
    let changes = round_trip(&a, &b);
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| matches!(c, Change::Set { id, prop: Prop::Opacity | Prop::Fills, .. } if *id == kids[1])));
    assert!(round_trip(&a, a.document()).is_empty(), "nothing changed");
}

#[test]
fn design_review_settings_round_trip_and_reach_a_snapshot() {
    let (a, _, _, _) = setup();
    let mut b = a.document().clone();
    b.design_review.preset = DesignPreset::Strict;
    b.design_review.grid = 8.0;
    let changes = round_trip(&a, &b);
    assert!(changes.contains(&Change::SetDoc { prop: DocProp::DesignReview, value: Json::of(&b.design_review).unwrap() }));
    let snapshot = diff(&Replica::new(Document::without_pages("")), &b).unwrap().changes;
    assert!(snapshot.iter().any(|c| matches!(c, Change::SetDoc { prop: DocProp::DesignReview, .. })), "a snapshot carries the review settings");
}

#[test]
fn an_edit_past_the_review_limits_is_refused_but_a_snapshot_clamps() {
    let (a, _, _, _) = setup();
    // An edit peer trying to hand the file tens of thousands of radii is refused at apply.
    let mut b = a.document().clone();
    b.design_review.preset = DesignPreset::Strict;
    b.design_review.grid = 8.0;
    b.design_review.radii = (0..40).map(|i| i as f64).collect();
    b.design_review.brand = vec![Color::from_rgb8_const(1, 2, 3); 40];
    b.design_review.disabled = vec!["radius.off-scale".into()];
    let mut r = a.clone();
    let change = Change::SetDoc { prop: DocProp::DesignReview, value: Json::of(&b.design_review).unwrap() };
    let err = r.apply(std::slice::from_ref(&change), Mode::Strict).unwrap_err().to_string();
    assert!(err.contains("pass the 32 limit `design.configure` keeps"), "{err}");
    // A snapshot holding settings over the limits (an old file's) opens clamped to what fits:
    // the preset, grid and disabled rules exactly as saved, the lists to the limit.
    let snap = diff(&Replica::new(Document::without_pages("")), &b).unwrap().changes;
    let (r2, left_out, clamped) = Replica::from_snapshot_leaving_out(snap).unwrap();
    assert!(clamped, "the settings needed clamping, and the caller is told");
    assert_eq!(left_out, 0, "nothing needed leaving out");
    let cfg = &r2.document().design_review;
    assert_eq!(cfg.preset, DesignPreset::Strict, "the preset survives");
    assert_eq!(cfg.grid, 8.0, "the grid survives");
    assert_eq!(cfg.disabled, vec!["radius.off-scale".to_string()], "the disabled rules survive");
    assert_eq!(cfg.radii, (0..32).map(|i| i as f64).collect::<Vec<_>>(), "the radii keep their first 32");
    assert_eq!(cfg.brand, vec![Color::from_rgb8_const(1, 2, 3); 32], "the brand colours keep their first 32");
}

#[test]
fn an_edit_with_too_many_disabled_rules_is_refused_and_a_snapshot_truncates_them() {
    let (a, _, _, _) = setup();
    let mut b = a.document().clone();
    b.design_review.disabled = (0..200).map(|i| format!("rule.{i}")).collect();
    let mut r = a.clone();
    let change = Change::SetDoc { prop: DocProp::DesignReview, value: Json::of(&b.design_review).unwrap() };
    let err = r.apply(std::slice::from_ref(&change), Mode::Strict).unwrap_err().to_string();
    assert!(err.contains("200 disabled rules pass the 64 limit `design.configure` keeps"), "{err}");
    // A snapshot with a longer list opens with the ones that fit, not without the settings.
    let snap = diff(&Replica::new(Document::without_pages("")), &b).unwrap().changes;
    let (r2, left_out, clamped) = Replica::from_snapshot_leaving_out(snap).unwrap();
    assert!(clamped);
    assert_eq!(left_out, 0, "nothing needed leaving out");
    let cfg = &r2.document().design_review;
    assert_eq!(cfg.disabled.len(), MAX_DISABLED, "the list keeps its first {MAX_DISABLED}");
    assert_eq!(cfg.disabled.first().map(String::as_str), Some("rule.0"));
}

#[test]
fn creations_moves_reorders_and_deletions_round_trip() {
    let (a, page, frame, kids) = setup();
    let mut b = a.document().clone();
    // A new group with a new child inside the frame, one rectangle moved into it, one deleted,
    // one reordered to the bottom, one moved to the page.
    let g = b.create(frame, NodeKind::Group, "G", 5.0, 5.0, 1.0, 1.0).unwrap();
    let inner = rect(&mut b, g, "Inner");
    b.place(kids[0], g, 0).unwrap();
    b.remove(kids[1]).unwrap();
    b.reorder(kids[4], 0).unwrap();
    b.place(kids[2], page, 0).unwrap();
    let changes = round_trip(&a, &b);
    let creates: Vec<NodeId> = changes.iter().filter_map(|c| if let Change::Create { id, .. } = c { Some(*id) } else { None }).collect();
    assert_eq!(creates, vec![g, inner], "parents before children");
    assert!(changes.contains(&Change::Delete { id: kids[1] }));
    // kids[3] kept its place and key.
    assert!(!changes.iter().any(|c| c.node() == Some(kids[3])));
}

#[test]
fn deleting_a_subtree_sends_one_delete_and_moves_out_first() {
    let (a, page, frame, kids) = setup();
    let mut b = a.document().clone();
    b.place(kids[0], page, 0).unwrap();
    b.remove(frame).unwrap();
    let changes = round_trip(&a, &b);
    let deletes: Vec<&Change> = changes.iter().filter(|c| matches!(c, Change::Delete { .. })).collect();
    assert_eq!(deletes, vec![&Change::Delete { id: frame }]);
    let moved = changes.iter().position(|c| matches!(c, Change::Set { id, prop: Prop::Parent, .. } if *id == kids[0])).unwrap();
    let deleted = changes.iter().position(|c| matches!(c, Change::Delete { .. })).unwrap();
    assert!(moved < deleted);
}

#[test]
fn pages_add_reorder_and_delete() {
    let (a, page, _, _) = setup();
    let mut b = a.document().clone();
    let p2 = b.add_page("Two");
    let p3 = b.add_page("Three");
    rect(&mut b, p3, "On three");
    b.pages = vec![p3, page, p2];
    let after = round_trip(&a, &b);
    assert!(after.iter().any(|c| matches!(c, Change::Create { id, parent: None, .. } if *id == p3)));
    let a2 = diff(&a, &b).unwrap().replica;
    let mut c = b.clone();
    c.remove(page).unwrap();
    round_trip(&a2, &c);
}

#[test]
fn kind_changes_and_transforms_round_trip() {
    let (a, _, frame, kids) = setup();
    let mut b = a.document().clone();
    b.get_mut(frame).unwrap().kind = NodeKind::Component { description: "A card".into(), props: BTreeMap::new(), prop_order: Vec::new() };
    b.get_mut(kids[0]).unwrap().kind = NodeKind::Ellipse { start: 0.0, sweep: 3.0, inner: 0.25 };
    b.get_mut(kids[0]).unwrap().transform = figcraft_geom::Affine::new([0.5, 0.1, -0.1, 2.0, 1.0 / 3.0, -7.25]);
    round_trip(&a, &b);
}

fn style(id: &str) -> Style {
    Style {
        stroke_settings: Default::default(),
        id: id.into(),
        name: format!("S {id}"),
        description: String::new(),
        kind: StyleKind::Paint { paints: vec![Paint::solid(Color::BLACK)] },
        bound: Default::default(),
    }
}

#[test]
fn timeline_settings_round_trip() {
    let (a, page, _, _) = setup();
    let mut b = a.document().clone();
    b.timelines.insert(page, figcraft_doc::anim::motion::TimelineSettings { duration_ms: 4000, fps: 24, looping: true });
    let changes = round_trip(&a, &b);
    assert!(matches!(changes.as_slice(), [Change::Put { entry: Entry::Timeline(p), .. }] if *p == page), "{changes:#?}");
    assert!(round_trip(&a, a.document()).is_empty(), "a file without timeline settings sends nothing");
    // Each page's timeline is its own entry, so two pages are two changes.
    let a2 = diff(&a, &b).unwrap().replica;
    let mut c = b.clone();
    let other = c.add_page("Second");
    c.timelines.insert(other, figcraft_doc::anim::motion::TimelineSettings { duration_ms: 1000, fps: 12, looping: false });
    let changes = round_trip(&a2, &c);
    assert!(
        changes.iter().any(|ch| matches!(ch, Change::Put { entry: Entry::Timeline(p), .. } if *p == other)),
        "the new page's timeline travels on its own: {changes:#?}"
    );
    assert!(
        !changes.iter().any(|ch| matches!(ch, Change::Put { entry: Entry::Timeline(p), .. } if *p == page)),
        "the page set up earlier is not sent again"
    );
}

#[test]
fn document_level_data_round_trips() {
    let (a, page, _, kids) = setup();
    let mut b = a.document().clone();
    b.name = "Renamed".into();
    b.document_colors.push(Color::from_rgb8_const(9, 9, 9));
    b.styles = vec![style("s1"), style("s2"), style("s3")];
    b.comments.push(Comment {
        id: 7,
        page,
        x: 1.0,
        y: 2.0,
        anchor: None,
        // An area comment reaches the others with its region.
        area: Some([30.0, 0.0, 0.0, 40.0]),
        first: Message { author: "Ada".into(), text: "Hi".into(), created: 1, edited: 0, reactions: vec![], agent: false },
        resolved: false,
        // An AI agent's reply reaches the others with its name and marker.
        replies: vec![Message { agent: true, ..Message::new("Claude (agent)", "Done", 2) }],
        read_by: None,
    });
    b.images.insert("hash".into(), ImageData::new(Arc::new(vec![1, 2, 3, 250]), 2, 1));
    let snap = DevSnapshot { nodes: vec![Arc::new(b.node(kids[0]).unwrap().clone())] };
    b.dev_snapshots.insert(kids[0], Arc::new(snap));
    let changes = round_trip(&a, &b);
    assert!(changes.contains(&Change::SetDoc { prop: DocProp::Name, value: Json::of("Renamed").unwrap() }));
    let a2 = diff(&a, &b).unwrap().replica;
    // Edit one style, remove one, reorder: per-entry changes plus the order.
    let mut c = b.clone();
    c.styles[0].name = "First".into();
    c.styles.remove(1);
    c.styles.reverse();
    c.images.clear();
    c.comments[0].resolved = true;
    let changes = round_trip(&a2, &c);
    assert!(changes.contains(&Change::Remove { entry: Entry::Style("s2".into()) }));
    assert!(changes.contains(&Change::Remove { entry: Entry::Image("hash".into()) }));
    assert!(changes.iter().any(|ch| matches!(ch, Change::SetDoc { prop: DocProp::StyleOrder, .. })));
    // Duplicate ids fall back to the whole list.
    let a3 = diff(&a2, &c).unwrap().replica;
    let mut d = c.clone();
    d.styles.push(style("s1"));
    let changes = round_trip(&a3, &d);
    assert!(matches!(changes.as_slice(), [Change::SetDoc { prop: DocProp::Styles, .. }]));
}

/// A creation with no token property (a pre-token peer's batch, or a pre-token snapshot) lands
/// on the same token on every replica that applies it, and replaying such a snapshot from
/// scratch after a restart changes no token.
#[test]
fn a_tokenless_creation_replays_to_the_same_guid_everywhere() {
    let (a, _, frame, _) = setup();
    let mut b = a.document().clone();
    let kid = rect(&mut b, frame, "Replayed");
    let changes = diff(&a, &b).unwrap().changes;
    assert!(
        changes.iter().any(|c| matches!(c, Change::Create { props, .. } if props.iter().any(|(p, _)| *p == Prop::Guid))),
        "the diff carries the token: {changes:?}"
    );
    // The same changes as a pre-token peer sent them: token properties left out.
    let strip = |cs: &[Change]| {
        cs.iter()
            .map(|c| match c {
                Change::Create { id, kind, parent, position, props } => Change::Create {
                    id: *id,
                    kind: kind.clone(),
                    parent: *parent,
                    position: position.clone(),
                    props: props.iter().filter(|(p, _)| *p != Prop::Guid).cloned().collect(),
                },
                other => other.clone(),
            })
            .collect::<Vec<Change>>()
    };
    let (mut r1, mut r2) = (a.clone(), a.clone());
    r1.apply(&strip(&changes), Mode::Strict).unwrap();
    r2.apply(&strip(&changes), Mode::Strict).unwrap();
    let g1 = r1.document().node(kid).unwrap().guid;
    assert!(!g1.is_zero());
    assert_eq!(g1, r2.document().node(kid).unwrap().guid, "same change, same token");

    // And a tokenless snapshot replayed twice from scratch (a restart) agrees with itself.
    let snap = strip(&r1.snapshot().unwrap());
    let back1 = Replica::from_snapshot(snap.clone()).unwrap();
    let back2 = Replica::from_snapshot(snap).unwrap();
    assert_eq!(back1.document().node(kid).unwrap().guid, back2.document().node(kid).unwrap().guid);
    assert_eq!(back1, back2);
}

/// A snapshot is an identity-exact serialization: a legacy (tokenless) document's layers keep
/// their explicit zero tokens through snapshot → restore → snapshot, exactly as a server holds
/// them. Derivation is only for creations that arrive genuinely tokenless from elsewhere.
#[test]
fn a_legacy_snapshot_round_trips_with_its_zero_tokens() {
    let (a, _, _, _) = setup();
    let mut legacy = a.document().clone();
    for id in legacy.ids().collect::<Vec<_>>() {
        legacy.node_mut(id).unwrap().guid = figcraft_doc::NodeGuid::ZERO;
    }
    let snap = Replica::new(legacy.clone()).snapshot().unwrap();
    assert!(
        snap.iter().any(|c| matches!(c, Change::Create { props, .. } if props.iter().any(|(p, _) | *p == Prop::Guid))),
        "the zero token travels explicitly in a snapshot: {snap:?}"
    );
    let back = Replica::from_snapshot(snap.clone()).unwrap();
    assert_eq!(back.document(), &legacy, "restore reproduces the tokenless document exactly");
    assert_eq!(back.snapshot().unwrap(), snap, "snapshot again is the same snapshot");
}

/// A snapshot that arrives genuinely tokenless (built by a pre-token peer, token properties
/// stripped) derives a real token per layer on replay: nonzero, the same on every replay, and
/// different across layers. Once derived, the token travels as a property: editing the layer
/// and snapshotting again keeps it (never re-derived from changed content).
#[test]
fn a_truly_tokenless_snapshot_replays_to_derived_tokens() {
    let (a, _, frame, _) = setup();
    let snap = a.snapshot().unwrap();
    let stripped: Vec<Change> = snap
        .iter()
        .map(|c| match c {
            Change::Create { id, kind, parent, position, props } => Change::Create {
                id: *id,
                kind: kind.clone(),
                parent: *parent,
                position: position.clone(),
                props: props.iter().filter(|(p, _)| *p != Prop::Guid).cloned().collect(),
            },
            other => other.clone(),
        })
        .collect();
    let one = Replica::from_snapshot(stripped.clone()).unwrap();
    let two = Replica::from_snapshot(stripped).unwrap();
    assert_eq!(one, two, "replaying the same tokenless snapshot agrees with itself");
    let guids: Vec<_> = one.document().nodes().map(|n| n.guid).collect();
    assert!(guids.iter().all(|g| !g.is_zero()), "derived, not the shared zero: {guids:?}");
    let distinct: std::collections::BTreeSet<_> = guids.iter().collect();
    assert_eq!(distinct.len(), guids.len(), "each layer derives its own token: {guids:?}");

    // The derived token is carried, not re-derived: rename the frame, snapshot, restore.
    let derived = one.document().node(frame).unwrap().guid;
    let mut renamed = one.clone();
    renamed.document_mut().node_mut(frame).unwrap().name = "Renamed".into();
    let back = Replica::from_snapshot(renamed.snapshot().unwrap()).unwrap();
    assert_eq!(back.document().node(frame).unwrap().guid, derived, "carried, not re-derived from new content");
}

#[test]
fn snapshots_rebuild_the_same_state() {
    let (a, page, frame, _) = setup();
    let mut b = a.document().clone();
    b.add_page("Second");
    b.name = "Snap".into();
    b.reorder(frame, 0).unwrap();
    rect(&mut b, page, "Top");
    b.styles.push(style("s"));
    let r = diff(&a, &b).unwrap().replica;
    let snap = r.snapshot().unwrap();
    let back = Replica::from_snapshot(snap).unwrap();
    assert_eq!(back, r);
    assert!(Replica::from_snapshot(Vec::new()).is_err(), "a snapshot needs a page");
}

#[test]
fn diffing_costs_the_size_of_the_edit() {
    let mut doc = Document::new("Big");
    let page = doc.first_page().unwrap();
    let ids: Vec<NodeId> = (0..20_000).map(|i| rect(&mut doc, page, &format!("R{i}"))).collect();
    let a = Replica::new(doc);
    let mut b = a.document().clone();
    b.get_mut(ids[123]).unwrap().name = "Edited".into();
    let t = std::time::Instant::now();
    let changes = round_trip(&a, &b);
    assert_eq!(changes.len(), 1);
    // Inserting one layer in the middle writes one key; its siblings keep theirs.
    let mut c = a.document().clone();
    let n = Node::new(c.alloc_id(), NodeKind::Ellipse { start: 0.0, sweep: 1.0, inner: 0.0 }, "Mid", 1.0, 1.0);
    c.insert(n, page, Some(10_000)).unwrap();
    let changes = round_trip(&a, &c);
    assert_eq!(changes.len(), 1);
    assert!(t.elapsed().as_secs_f64() < 5.0, "debug builds included");
}

#[test]
fn keys_respace_before_they_grow_long() {
    let (mut a, _, frame, _) = setup();
    // Keep inserting at the same spot: keys would grow, so the parent is re-spaced now and then.
    for i in 0..400 {
        let mut b = a.document().clone();
        let n = Node::new(b.alloc_id(), NodeKind::Rectangle, format!("N{i}"), 1.0, 1.0);
        b.insert(n, frame, Some(1)).unwrap();
        round_trip(&a, &b);
        a = diff(&a, &b).unwrap().replica;
    }
    assert!(a.positions().values().all(|k| k.len() <= crate::frac::KEY_RESPACE_LEN));
}

#[test]
fn invalid_changes_are_refused_and_lenient_mode_skips_them() {
    let (a, page, frame, kids) = setup();
    let set = |id: NodeId, prop: Prop, v: serde_json::Value| Change::Set { id, prop, value: Json(v) };
    let frame_kind = || Json::of(&NodeKind::Frame).unwrap();
    let bad: Vec<(Change, &str)> = vec![
        (set(NodeId(999), Prop::Name, "x".into()), "unknown node"),
        (set(kids[0], Prop::Opacity, "loud".into()), "wrong type"),
        (set(kids[0], Prop::Opacity, 2.0.into()), "out of range"),
        (set(kids[0], Prop::Width, (-1.0).into()), "negative size"),
        (set(frame, Prop::Parent, serde_json::json!(kids[0])), "into a leaf"),
        (set(frame, Prop::Parent, serde_json::Value::Null), "a frame without a parent"),
        (set(page, Prop::Parent, serde_json::json!(frame)), "a page into a frame"),
        (set(kids[0], Prop::Position, "not a key".into()), "bad key"),
        (set(kids[0], Prop::Kind, serde_json::json!({"type": "page"})), "becoming a page"),
        (set(frame, Prop::Kind, serde_json::json!({"type": "rectangle"})), "a leaf with children"),
        (Change::Create { id: kids[0], kind: frame_kind(), parent: Some(page), position: "a5".into(), props: vec![] }, "existing id"),
        (Change::Create { id: NodeId(500), kind: frame_kind(), parent: None, position: "a5".into(), props: vec![] }, "parentless frame"),
        (Change::Create { id: NodeId(500), kind: frame_kind(), parent: Some(NodeId(404)), position: "a5".into(), props: vec![] }, "missing parent"),
        (Change::Delete { id: page }, "the last page"),
        (Change::Put { entry: Entry::Style("a".into()), value: Json::of(&style("b")).unwrap() }, "entry id mismatch"),
    ];
    for (c, why) in bad {
        let mut r = a.clone();
        assert!(r.apply(std::slice::from_ref(&c), Mode::Strict).is_err(), "{why}: {c:?}");
        let mut r = a.clone();
        let out = r.apply(&[c, set(kids[0], Prop::Name, "ok".into())], Mode::Lenient).unwrap();
        assert!(out.skipped <= 1, "{why}");
        assert_eq!(r.document().node(kids[0]).unwrap().name, "ok");
    }
    // A cycle.
    let mut r = a.clone();
    let inner = Change::Create { id: NodeId(600), kind: frame_kind(), parent: Some(frame), position: "a9".into(), props: vec![] };
    let cycle = set(frame, Prop::Parent, serde_json::json!(600));
    assert!(matches!(r.apply(&[inner, cycle], Mode::Strict), Err(Error::Invalid(_))));
    // Deleting what's already gone does nothing.
    let mut r = a.clone();
    assert!(r.apply(&[Change::Delete { id: NodeId(12345) }, Change::Remove { entry: Entry::Comment(1) }], Mode::Strict).is_ok());
}

/// Where `id` goes among `kids`, as placement worked before it searched: after every other sibling
/// that sorts before it by `(key, id)`, counted one by one.
fn place_counting(kids: &mut Vec<NodeId>, keys: &BTreeMap<NodeId, String>, id: NodeId) {
    kids.retain(|c| *c != id);
    let key = |c: NodeId| keys.get(&c).map_or("", String::as_str);
    let at = kids.iter().filter(|c| (key(**c), **c) < (key(id), id)).count();
    kids.insert(at, id);
}

#[test]
fn many_sibling_placements_keep_the_order_of_counting_them() {
    // The reference counts, so it's quadratic: placing 20,000 here took 20 s before the search
    // and 0.3 s after (debug build).
    const N: u64 = 5_000;
    let mut doc = Document::new("Order");
    let page = doc.first_page().unwrap();
    let parents = [page, doc.create(page, NodeKind::Frame, "A", 0.0, 0.0, 10.0, 10.0).unwrap()];
    let mut r = Replica::new(doc);
    let mut rng = crate::sim::Rng::new(1065);
    // Few whole keys and the fractions between them: many ties (broken by id), many fractions.
    let whole = crate::frac::n_between(None, None, 12).unwrap();
    let mut pool = whole.clone();
    pool.extend(whole.windows(2).map(|w| crate::frac::between(Some(&w[0]), Some(&w[1])).unwrap()));
    let mut keys: BTreeMap<NodeId, String> = parents.iter().map(|p| (*p, r.key(*p).to_string())).collect();
    let mut kids: BTreeMap<NodeId, Vec<NodeId>> = parents.iter().map(|p| (*p, r.document().node(*p).unwrap().children.clone())).collect();
    let mut parent_of = BTreeMap::new();
    // One batch of creations in a scrambled id order, under either parent.
    let mut creates = Vec::new();
    for i in 0..N {
        let (id, p, key) = (NodeId(1_000_000 + (i * 7919) % N), parents[rng.below(2)], pool[rng.below(pool.len())].clone());
        keys.insert(id, key.clone());
        parent_of.insert(id, p);
        place_counting(kids.get_mut(&p).unwrap(), &keys, id);
        creates.push(Change::Create { id, kind: Json::of(&NodeKind::Rectangle).unwrap(), parent: Some(p), position: key, props: vec![] });
    }
    // Then a batch of moves: to another key (often a tie), or under either parent (its own too).
    let mut moves = Vec::new();
    for _ in 0..N / 2 {
        let id = NodeId(1_000_000 + rng.below(N as usize) as u64);
        if rng.chance(0.5) {
            let key = pool[rng.below(pool.len())].clone();
            keys.insert(id, key.clone());
            place_counting(kids.get_mut(&parent_of[&id]).unwrap(), &keys, id);
            moves.push(Change::Set { id, prop: Prop::Position, value: Json::of(&key).unwrap() });
        } else {
            let p = parents[rng.below(2)];
            let old = parent_of.insert(id, p).unwrap();
            kids.get_mut(&old).unwrap().retain(|c| *c != id);
            place_counting(kids.get_mut(&p).unwrap(), &keys, id);
            moves.push(Change::Set { id, prop: Prop::Parent, value: Json::of(&Some(p)).unwrap() });
        }
    }
    r.apply(&creates, Mode::Strict).unwrap();
    r.apply(&moves, Mode::Strict).unwrap();
    for p in parents {
        assert_eq!(r.document().node(p).unwrap().children, kids[&p], "children of {p}");
    }
}

#[test]
fn a_chain_of_new_nested_layers_is_created_parents_first() {
    let (a, _, frame, _) = setup();
    let mut b = a.document().clone();
    let mut parent = frame;
    for i in 0..400 {
        parent = b.create(parent, NodeKind::Frame, &format!("F{i}"), 0.0, 0.0, 10.0, 10.0).unwrap();
    }
    assert_eq!(round_trip(&a, &b).iter().filter(|c| matches!(c, Change::Create { .. })).count(), 400);
}
