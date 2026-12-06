//! A double-click on a point or segment selects its island (the connected part of the network).

use serde_json::json;

use super::tests::{ev, ex, net, ve, vertex_at};
use super::*;
use crate::tools::{PointerEvent, PointerKind};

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
