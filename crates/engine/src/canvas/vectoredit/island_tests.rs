//! A double-click on a point or segment selects its island (the connected part of the network).

use serde_json::json;

use super::tests::{ev, ex, net, ve, vertex_at};
use super::*;
use crate::tools::{Gesture, PointerEvent, PointerKind};

/// Two triangles in one layer, in edit mode: (0,0) (100,0) (100,100) and (200,0) (300,0) (300,100).
fn two_islands(s: &mut Session) -> NodeId {
    let r = ex(s, "vector.create", json!({"path": "M 0 0 L 100 0 L 100 100 Z M 200 0 L 300 0 L 300 100 Z", "x": 0, "y": 0}));
    let id = crate::params::id_of(&r["id"]).unwrap();
    ex(s, "vector.edit.begin", json!({"id": id}));
    id
}

/// Where local point (x, y) of `id` is on the page.
fn page(s: &Session, id: NodeId, x: f64, y: f64) -> Point {
    s.doc().unwrap().world_transform(id) * Point::new(x, y)
}

/// A double-click at local point (x, y) of `id`, as the canvas sends it: two presses, the first
/// released, then the double-click in place of the second release.
fn double_click(s: &mut Session, id: NodeId, (x, y): (f64, f64), shift: bool) {
    let p = page(s, id, x, y);
    let at = |kind| PointerEvent { shift, ..ev(kind, p.x, p.y) };
    s.pointer(&at(PointerKind::Down)).unwrap();
    s.pointer(&at(PointerKind::Up)).unwrap();
    s.pointer(&at(PointerKind::Down)).unwrap();
    s.pointer(&at(PointerKind::DoubleClick)).unwrap();
}

fn selected(s: &Session) -> Vec<usize> {
    let mut v = ve(s).vertices;
    v.sort_unstable();
    v
}

fn island(n: &VectorNetwork, pts: &[(f64, f64)]) -> Vec<usize> {
    let mut v: Vec<usize> = pts.iter().map(|(x, y)| vertex_at(n, *x, *y)).collect();
    v.sort_unstable();
    v
}

const LEFT: [(f64, f64); 3] = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)];
const RIGHT: [(f64, f64); 3] = [(200.0, 0.0), (300.0, 0.0), (300.0, 100.0)];

#[test]
fn double_clicking_a_point_selects_its_island_only() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    let before = net(&s, id);
    let depth = s.undo_depth().0;
    double_click(&mut s, id, (100.0, 100.0), false);
    let n = net(&s, id);
    assert_eq!(selected(&s), island(&n, &LEFT));
    assert_eq!(n, before, "the double-click's presses leave the points where they were");
    assert_eq!(s.undo_depth().0, depth, "selecting adds no undo step");
    assert!(s.ds().unwrap().vector_edit.is_some(), "edit mode goes on");
}

#[test]
fn double_clicking_a_segment_selects_its_island() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    // A quarter of the way along the top edge of the right triangle: clear of its midpoint, where a
    // press would add a point.
    double_click(&mut s, id, (225.0, 0.0), false);
    let n = net(&s, id);
    assert_eq!(n.vertices.len(), 6, "no point added");
    assert_eq!(selected(&s), island(&n, &RIGHT));
    assert!(ve(&s).segments.is_empty());
}

#[test]
fn double_clicking_a_midpoint_keeps_no_point_from_its_first_click() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    let before = net(&s, id);
    // A point added at the left triangle's top midpoint and undone: a step to redo.
    let left = page(&s, id, 50.0, 0.0);
    s.pointer(&ev(PointerKind::Down, left.x, left.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, left.x, left.y)).unwrap();
    assert!(s.undo().unwrap());
    assert_eq!(net(&s, id), before);
    let history = s.undo_depth();
    assert_eq!(history.1, 1);
    double_click(&mut s, id, (250.0, 0.0), false);
    let n = net(&s, id);
    assert_eq!(n, before, "the first click's point at the midpoint is taken back");
    assert_eq!(s.undo_depth(), history, "undo and redo history as they were");
    assert_eq!(selected(&s), island(&n, &RIGHT));
    // Redo still brings back the left point, and not the one the double-click added.
    assert!(s.redo().unwrap());
    let n = net(&s, id);
    assert!(n.vertices.iter().any(|v| (v.x - 50.0).abs() < 1e-6 && v.y.abs() < 1e-6));
    assert!(!n.vertices.iter().any(|v| (v.x - 250.0).abs() < 1e-6 && v.y.abs() < 1e-6));
    assert!(s.undo().unwrap());
    // With nothing selected (no transform box over the edge), a single click there still adds the
    // point.
    let off = page(&s, id, 150.0, 300.0);
    s.pointer(&ev(PointerKind::Down, off.x, off.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, off.x, off.y)).unwrap();
    assert!(selected(&s).is_empty());
    let p = page(&s, id, 250.0, 0.0);
    s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
    assert!(net(&s, id).vertices.len() > before.vertices.len());
}

#[test]
fn a_midpoint_double_click_with_a_full_history_changes_nothing() {
    let mut s = Session::new();
    for x in [500, 700] {
        ex(&mut s, "shape.rectangle", json!({"x": x, "y": 500, "width": 50, "height": 50}));
    }
    let id = two_islands(&mut s);
    // The history is at its limit: the point's step pushes the oldest one out.
    let full = s.undo_depth().0;
    assert!(full > 1);
    s.ds_mut().unwrap().history.limit = full;
    let before = net(&s, id);
    let labels = s.undo_labels(full);
    double_click(&mut s, id, (250.0, 0.0), false);
    assert_eq!(net(&s, id), before);
    assert_eq!(s.undo_depth(), (full, 0));
    assert_eq!(s.undo_labels(full), labels, "the oldest step is back");
    assert_eq!(selected(&s), island(&before, &RIGHT));
}

#[test]
fn a_double_click_on_the_transform_box_edge_ends_its_gesture() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    // The right triangle's points selected: its top edge runs along the transform box's.
    double_click(&mut s, id, (300.0, 100.0), false);
    let before = net(&s, id);
    let depth = s.undo_depth().0;
    let p = page(&s, id, 225.0, 0.0);
    for kind in [PointerKind::Down, PointerKind::Up, PointerKind::Down] {
        s.pointer(&ev(kind, p.x, p.y)).unwrap();
    }
    assert!(matches!(s.tool.gesture, Gesture::Vector(VGesture::BoxScale { .. })), "the press scales: {:?}", s.tool.gesture);
    s.pointer(&ev(PointerKind::DoubleClick, p.x, p.y)).unwrap();
    assert!(matches!(s.tool.gesture, Gesture::None));
    assert!(s.ds().unwrap().interaction.is_none(), "no edit left open");
    assert_eq!(net(&s, id), before);
    assert_eq!(s.undo_depth().0, depth);
    assert_eq!(selected(&s), island(&before, &RIGHT));
}

#[test]
fn shift_double_click_adds_an_island_to_the_selection() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    double_click(&mut s, id, (0.0, 0.0), false);
    double_click(&mut s, id, (300.0, 100.0), true);
    let n = net(&s, id);
    let mut all = island(&n, &LEFT);
    all.extend(island(&n, &RIGHT));
    all.sort_unstable();
    assert_eq!(selected(&s), all);
    // Without Shift the other island replaces it.
    double_click(&mut s, id, (0.0, 0.0), false);
    assert_eq!(selected(&s), island(&n, &LEFT));
}

#[test]
fn a_double_click_off_the_points_still_leaves_edit_mode() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    double_click(&mut s, id, (150.0, 300.0), false);
    assert!(s.ds().unwrap().vector_edit.is_none());
}

#[test]
fn parts_of_an_empty_network_are_none() {
    assert!(ops::parts(&VectorNetwork::default()).is_empty());
}
