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

/// A double-click whose second press and release came in one frame: the canvas sends only the
/// double-click after the first click.
fn quick_double_click(s: &mut Session, id: NodeId, (x, y): (f64, f64)) {
    let p = page(s, id, x, y);
    for kind in [PointerKind::Down, PointerKind::Up, PointerKind::DoubleClick] {
        s.pointer(&ev(kind, p.x, p.y)).unwrap();
    }
}

/// [`double_click`] without Shift.
fn plain_double_click(s: &mut Session, id: NodeId, at: (f64, f64)) {
    double_click(s, id, at, false);
}

/// A way a double-click at a local point of a layer reaches the session.
type DoubleClick = fn(&mut Session, NodeId, (f64, f64));

/// Both ways a double-click reaches the session.
const DOUBLE_CLICKS: [DoubleClick; 2] = [plain_double_click, quick_double_click];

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
fn select_island_expands_a_segment_to_just_its_connected_points() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    let n = net(&s, id);
    ex(&mut s, "vector.edit.select", json!({"vertices": []}));
    assert!(s.execute("vector.edit.selectIsland", &json!({})).is_err());
    let right = island(&n, &RIGHT);
    let segment = n.segments.iter().position(|seg| right.contains(&seg.a)).unwrap();
    ex(&mut s, "vector.edit.select", json!({"segments": [segment]}));
    let depth = s.undo_depth().0;
    ex(&mut s, "vector.edit.selectIsland", json!({}));
    assert_eq!(selected(&s), right);
    assert!(ve(&s).segments.is_empty());
    assert_eq!(s.undo_depth().0, depth);
}

#[test]
fn select_island_follows_selected_points_in_each_edited_layer() {
    let mut s = Session::new();
    let a = two_islands(&mut s);
    let b = two_islands(&mut s);
    ex(&mut s, "vector.edit.begin", json!({"ids": [a, b]}));
    let left = island(&net(&s, a), &LEFT);
    let right = island(&net(&s, b), &RIGHT);
    ex(&mut s, "vector.edit.select", json!({"id": a, "vertices": [left[0]]}));
    ex(&mut s, "vector.edit.select", json!({"id": b, "vertices": [right[0]], "add": true}));
    ex(&mut s, "vector.edit.selectIsland", json!({}));
    let edit = ve(&s);
    assert_eq!(edit.id, b);
    assert_eq!(edit.vertices, right);
    assert_eq!(edit.others[0].id, a);
    assert_eq!(edit.others[0].vertices, left);
}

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
    for double_click in DOUBLE_CLICKS {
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
        double_click(&mut s, id, (250.0, 0.0));
        let n = net(&s, id);
        assert_eq!(n, before, "the first click's point at the midpoint is taken back");
        assert_eq!(s.undo_depth(), history, "undo and redo history as they were");
        assert!(s.ds().unwrap().interaction.is_none() && !s.click_pending(), "nothing left open");
        assert_eq!(selected(&s), island(&n, &RIGHT));
        // Redo still brings back the left point, and not one the double-click added.
        assert!(s.redo().unwrap());
        let n = net(&s, id);
        assert!(n.vertices.iter().any(|v| (v.x - 50.0).abs() < 1e-6 && v.y.abs() < 1e-6));
        assert!(!n.vertices.iter().any(|v| (v.x - 250.0).abs() < 1e-6 && v.y.abs() < 1e-6));
    }
}

#[test]
fn a_midpoint_click_adds_its_point_once_it_is_no_double_click() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    let before = net(&s, id);
    let depth = s.undo_depth().0;
    let p = page(&s, id, 250.0, 0.0);
    s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
    // The point shows while the click waits; the double-click time over, it is an undo step.
    assert!(s.click_pending());
    assert!(net(&s, id).vertices.len() > before.vertices.len());
    assert_eq!(s.undo_depth().0, depth);
    s.settle_click().unwrap();
    assert!(!s.click_pending() && s.ds().unwrap().interaction.is_none());
    assert_eq!(s.undo_depth().0, depth + 1);
    assert!(net(&s, id).vertices.len() > before.vertices.len());
    // Anything else (here a command) keeps it as well.
    assert!(s.undo().unwrap());
    s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
    ex(&mut s, "vector.edit.tool", json!({"tool": "move"}));
    assert_eq!(s.undo_depth().0, depth + 1);
    assert!(net(&s, id).vertices.len() > before.vertices.len());
}

#[test]
fn viewing_a_version_right_after_a_midpoint_click_keeps_the_point_as_an_undo_step() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    ex(&mut s, "file.saveVersion", json!({"name": "Before"}));
    let before = net(&s, id);
    let p = page(&s, id, 250.0, 0.0);
    s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
    assert!(s.click_pending());
    ex(&mut s, "version.preview", json!({"index": 0}));
    ex(&mut s, "version.exitPreview", json!({}));
    assert!(!s.click_pending());
    assert_eq!(net(&s, id).vertices.len(), before.vertices.len() + 1);
    assert!(s.undo().unwrap());
    assert_eq!(net(&s, id), before, "Undo takes the point back");
}

#[test]
fn an_automatic_checkpoint_waits_for_a_midpoint_click() {
    // With and without the second press reaching the session.
    for second_press in [true, false] {
        let mut s = Session::new();
        let id = two_islands(&mut s);
        let before = net(&s, id);
        let history = s.undo_depth();
        let versions = s.ds().unwrap().versions.len();
        let p = page(&s, id, 250.0, 0.0);
        s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
        s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
        // The checkpoint comes due between the clicks: it neither keeps nor saves the point.
        let r = ex(&mut s, "version.autosave", json!({}));
        assert_eq!((r["saved"].as_bool(), r["deferred"].as_bool()), (Some(false), Some(true)));
        assert!(s.click_pending());
        assert_eq!(s.ds().unwrap().versions.len(), versions);
        if second_press {
            s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
        }
        s.pointer(&ev(PointerKind::DoubleClick, p.x, p.y)).unwrap();
        assert_eq!(net(&s, id), before);
        assert_eq!(s.undo_depth(), history);
        assert_eq!(selected(&s), island(&before, &RIGHT));
        // Asked again afterwards, it saves the document as it is: without the point.
        let r = ex(&mut s, "version.autosave", json!({}));
        assert_eq!(r["saved"].as_bool(), Some(true));
        let v = s.ds().unwrap().versions.last().unwrap().clone();
        ex(&mut s, "version.preview", json!({"id": v.id}));
        assert_eq!(net(&s, id), before, "the checkpoint has no added point");
    }
}

#[test]
fn reading_the_edit_state_leaves_a_midpoint_click_waiting() {
    // With and without the second press reaching the session.
    for second_press in [true, false] {
        let mut s = Session::new();
        let id = two_islands(&mut s);
        let before = net(&s, id);
        let history = s.undo_depth();
        // The double-click's first click, then queries, then the rest of the double-click.
        let p = page(&s, id, 250.0, 0.0);
        s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
        s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
        for q in ["vector.edit.state", "vector.edit.bounds", "version.list"] {
            ex(&mut s, q, json!({}));
            assert!(s.click_pending(), "{q} keeps nothing");
        }
        assert_eq!(s.undo_depth(), history);
        if second_press {
            s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
        }
        s.pointer(&ev(PointerKind::DoubleClick, p.x, p.y)).unwrap();
        assert_eq!(net(&s, id), before);
        assert_eq!(s.undo_depth(), history);
        assert_eq!(selected(&s), island(&before, &RIGHT));
    }
}

#[test]
fn a_press_again_on_a_new_midpoint_drags_it_in_the_same_step() {
    let mut s = Session::new();
    let id = two_islands(&mut s);
    let depth = s.undo_depth().0;
    let p = page(&s, id, 250.0, 0.0);
    s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
    s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, p.x, p.y - 20.0)).unwrap();
    s.pointer(&ev(PointerKind::Move, p.x, p.y - 40.0)).unwrap();
    s.pointer(&ev(PointerKind::Up, p.x, p.y - 40.0)).unwrap();
    assert_eq!(s.undo_depth().0, depth + 1, "adding and dragging the point is one step");
    let n = net(&s, id);
    assert_eq!(n.vertices.len(), 7);
    let w = s.doc().unwrap().world_transform(id);
    assert!(n.vertices.iter().any(|v| ((w * v.point()) - Point::new(p.x, p.y - 40.0)).hypot() < 1.0), "the new point went with the drag");
}

#[test]
fn a_midpoint_double_click_with_a_full_history_changes_nothing() {
    for double_click in DOUBLE_CLICKS {
        let mut s = Session::new();
        for x in [500, 700] {
            ex(&mut s, "shape.rectangle", json!({"x": x, "y": 500, "width": 50, "height": 50}));
        }
        let id = two_islands(&mut s);
        // The history is at its limit: a step for the point would push the oldest one out.
        let full = s.undo_depth().0;
        assert!(full > 1);
        s.ds_mut().unwrap().history.limit = full;
        let before = net(&s, id);
        let labels = s.undo_labels(full);
        double_click(&mut s, id, (250.0, 0.0));
        assert_eq!(net(&s, id), before);
        assert_eq!(s.undo_depth(), (full, 0));
        assert_eq!(s.undo_labels(full), labels, "the oldest step is still there");
        assert_eq!(selected(&s), island(&before, &RIGHT));
    }
}

#[test]
fn a_midpoint_double_click_in_a_live_session_sends_nothing() {
    use crate::live_tests::{push, relay, serve, session};
    for double_click in DOUBLE_CLICKS {
        let (mut s, script) = session();
        s.execute("collab.host", &json!({})).unwrap();
        let (mut server, me, welcome) = serve(s.doc().unwrap());
        push(&script, vec![welcome]);
        s.live_poll();
        let id = two_islands(&mut s);
        s.live_sync();
        push(&script, relay(&script, &mut server, me));
        s.live_poll();
        script.lock().unwrap().msgs.clear();
        let before = net(&s, id);
        let history = s.undo_depth();
        double_click(&mut s, id, (250.0, 0.0));
        s.live_sync();
        assert!(script.lock().unwrap().msgs.is_empty(), "nothing synced");
        assert_eq!(net(&s, id), before);
        assert_eq!(s.undo_depth(), history);
        assert_eq!(selected(&s), island(&before, &RIGHT));
        // With nothing selected (no transform box over the edge), a click there does add the
        // point, synced once it is kept.
        let off = page(&s, id, 150.0, 300.0);
        s.pointer(&ev(PointerKind::Down, off.x, off.y)).unwrap();
        s.pointer(&ev(PointerKind::Up, off.x, off.y)).unwrap();
        let p = page(&s, id, 250.0, 0.0);
        s.pointer(&ev(PointerKind::Down, p.x, p.y)).unwrap();
        s.pointer(&ev(PointerKind::Up, p.x, p.y)).unwrap();
        assert!(s.click_pending());
        s.live_sync();
        assert!(script.lock().unwrap().msgs.is_empty(), "not while the click waits");
        s.settle_click().unwrap();
        s.live_sync();
        assert_eq!(script.lock().unwrap().msgs.len(), 1);
    }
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
