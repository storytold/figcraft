//! Duplicating at a spacing: a copy Alt-dragged off a layer snaps to that layer too (its edges,
//! centres and equal spacing), and Duplicate repeats the last duplicate's offset while its copies
//! are selected, so Alt-drag (or Duplicate and move) then Cmd+D steps out evenly spaced copies.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn rect(s: &mut Session, x: f64, y: f64) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": 100, "height": 100}))["id"]).unwrap()
}

/// Alt-drag from `from` to `to`: returns the copy (the selection afterwards).
fn alt_drag(s: &mut Session, from: (f64, f64), to: (f64, f64)) -> NodeId {
    let ev = |kind, (x, y): (f64, f64)| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, from)).unwrap();
    for k in 1..=4 {
        let t = f64::from(k) / 4.0;
        s.pointer(&ev(PointerKind::Move, (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t))).unwrap();
    }
    s.pointer(&ev(PointerKind::Up, to)).unwrap();
    let sel = s.selection();
    assert_eq!(sel.len(), 1, "one copy selected");
    sel[0]
}

/// Duplicate the selection: the copy.
fn cmd_d(s: &mut Session) -> NodeId {
    let out = ex(s, "edit.duplicate", json!({}));
    id_of(&out["ids"][0]).unwrap()
}

fn at(s: &Session, id: NodeId) -> (f64, f64) {
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    (b.x0, b.y0)
}

#[test]
fn an_alt_dragged_copy_snaps_to_the_layer_it_came_from() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    // 2 px below the original's top edge: within the snap distance.
    let copy = alt_drag(&mut s, (50.0, 50.0), (250.0, 52.0));
    assert_ne!(copy, a);
    assert_eq!(at(&s, copy), (200.0, 0.0), "the copy's top lines up with the original's");
    assert_eq!(at(&s, a), (0.0, 0.0), "the original stays");
}

#[test]
fn an_alt_dragged_copy_spaces_equally_with_the_layer_it_came_from() {
    let mut s = Session::new();
    rect(&mut s, 0.0, 0.0);
    rect(&mut s, 200.0, 0.0);
    // B's copy dropped 2 px short of the 100 gap that A and B have.
    let copy = alt_drag(&mut s, (250.0, 50.0), (448.0, 50.0));
    assert_eq!(at(&s, copy), (400.0, 0.0));
}

#[test]
fn duplicate_repeats_the_step_set_by_moving_the_copy() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    assert_eq!(at(&s, c1), (0.0, 0.0), "the first copy lands in place");
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 150, "y": 20}}));
    let c2 = cmd_d(&mut s);
    assert_eq!(at(&s, c2), (300.0, 40.0), "the next one as far again");
    let c3 = cmd_d(&mut s);
    assert_eq!(at(&s, c3), (450.0, 60.0), "and again");
}

#[test]
fn duplicate_after_an_alt_drag_repeats_its_step() {
    let mut s = Session::new();
    rect(&mut s, 0.0, 0.0);
    let copy = alt_drag(&mut s, (50.0, 50.0), (180.0, 50.0));
    assert_eq!(at(&s, copy), (130.0, 0.0));
    let next = cmd_d(&mut s);
    assert_eq!(at(&s, next), (260.0, 0.0));
}

#[test]
fn duplicate_only_repeats_for_the_last_copies() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 150}}));
    // Another selection forgets it: the original duplicates in place.
    ex(&mut s, "select.set", json!({"ids": [a]}));
    ex(&mut s, "select.set", json!({"ids": [c1]}));
    let c2 = cmd_d(&mut s);
    assert_eq!(at(&s, c2), (150.0, 0.0), "the step was forgotten when the selection changed");
    // An offset given explicitly wins over a remembered one.
    ex(&mut s, "node.set", json!({"ids": [c2], "props": {"x": 300}}));
    let out = ex(&mut s, "edit.duplicate", json!({"dx": 10}));
    let c3 = id_of(&out["ids"][0]).unwrap();
    assert_eq!(at(&s, c3), (310.0, 0.0));
}

#[test]
fn undo_doesnt_let_a_new_layer_take_a_remembered_step() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 150}}));
    ex(&mut s, "edit.undo", json!({}));
    ex(&mut s, "edit.undo", json!({}));
    assert!(!s.doc().unwrap().contains(c1));
    // Undo gives ids back: the new rectangle may well get the undone copy's.
    let r = rect(&mut s, 500.0, 500.0);
    ex(&mut s, "select.set", json!({"ids": [r]}));
    let c = cmd_d(&mut s);
    assert_eq!(at(&s, c), (500.0, 500.0), "a plain duplicate, in place");
}

#[test]
fn the_step_is_measured_in_page_space_inside_a_rotated_frame() {
    let mut s = Session::new();
    let f = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 600, "height": 600}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"ids": [f], "props": {"rotation": 30}}));
    let a = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 50, "width": 40, "height": 40, "parent": f}))["id"]).unwrap();
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 150}}));
    let (p0, p1) = (at(&s, a), at(&s, c1));
    let c2 = cmd_d(&mut s);
    let p2 = at(&s, c2);
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    assert!(close(p2.0 - p1.0, p1.0 - p0.0) && close(p2.1 - p1.1, p1.1 - p0.1), "{p0:?} {p1:?} {p2:?}");
}

#[test]
fn an_alt_drag_into_auto_layout_sets_no_step() {
    let mut s = Session::new();
    let f = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 100}))["id"]).unwrap();
    for i in 0..2 {
        ex(&mut s, "shape.rectangle", json!({"x": i * 60, "y": 0, "width": 50, "height": 30, "parent": f}));
    }
    ex(&mut s, "layout.add", json!({"ids": [f]}));
    ex(&mut s, "select.none", json!({}));
    let kids = s.doc().unwrap().node(f).unwrap().children.clone();
    let b = s.doc().unwrap().world_bounds(kids[0]).unwrap();
    let from = (b.center().x, b.center().y);
    alt_drag(&mut s, from, (from.0 + 70.0, from.1));
    assert!(s.ds().unwrap().last_duplicate.is_none(), "the layout placed the copy: no step to repeat");
    let n = s.doc().unwrap().node(f).unwrap().children.len();
    cmd_d(&mut s);
    assert_eq!(s.doc().unwrap().node(f).unwrap().children.len(), n + 1, "Duplicate still adds one to the flow");
}

/// Drag `from` by `by` with no modifier: moving the selection, not copying it.
fn drag_move(s: &mut Session, from: (f64, f64), by: (f64, f64)) {
    let ev = |kind, (x, y): (f64, f64)| PointerEvent::at(kind, x, y, 1.0);
    s.pointer(&ev(PointerKind::Down, from)).unwrap();
    for k in 1..=4 {
        let t = f64::from(k) / 4.0;
        s.pointer(&ev(PointerKind::Move, (from.0 + by.0 * t, from.1 + by.1 * t))).unwrap();
    }
    s.pointer(&ev(PointerKind::Up, (from.0 + by.0, from.1 + by.1))).unwrap();
}

/// Drag from `from` to `to` in four steps, Alt held at step `k` when `alt(k)` (0: the press, 1–4:
/// the moves, 5: the release).
fn drag_alt_when(s: &mut Session, from: (f64, f64), to: (f64, f64), alt: impl Fn(u8) -> bool) {
    let ev = |k: u8, kind, (x, y): (f64, f64)| PointerEvent { alt: alt(k), ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(0, PointerKind::Down, from)).unwrap();
    for k in 1..=4 {
        let t = f64::from(k) / 4.0;
        s.pointer(&ev(k, PointerKind::Move, (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t))).unwrap();
    }
    s.pointer(&ev(5, PointerKind::Up, to)).unwrap();
}

fn layers(s: &Session) -> usize {
    s.doc().unwrap().node(s.page().unwrap()).unwrap().children.len()
}

fn last_step(s: &Session) -> String {
    s.ds().unwrap().history.undo.last().map(|e| e.label.clone()).unwrap_or_default()
}

#[test]
fn alt_pressed_during_a_drag_turns_the_move_into_a_copy() {
    // #1385: as in other design apps, Alt counts whenever it goes down, not only at the press.
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    // Alt from the third step: the original goes back, a copy lands where the drag ends and snaps
    // to the original (2 px below its top edge).
    drag_alt_when(&mut s, (50.0, 50.0), (250.0, 52.0), |k| k >= 3);
    let copy = s.selection()[0];
    assert_ne!(copy, a);
    assert_eq!((at(&s, a), at(&s, copy)), ((0.0, 0.0), (200.0, 0.0)));
    assert_eq!((layers(&s), last_step(&s).as_str()), (2, "Duplicate"));
    assert!(s.undo().unwrap());
    assert_eq!((layers(&s), at(&s, a)), (1, (0.0, 0.0)), "one undo step");
    // Let go of Alt during the drag: no copy, the original moves (and no longer snaps to where it
    // started, as only a copy does).
    drag_alt_when(&mut s, (50.0, 50.0), (250.0, 52.0), |k| k < 3);
    assert_eq!((layers(&s), s.selection(), at(&s, a)), (1, vec![a], (200.0, 2.0)));
    assert_eq!(last_step(&s), "Move");
    // Down and up again during one drag: a copy, as Alt is held at the end.
    s.undo().unwrap();
    drag_alt_when(&mut s, (50.0, 50.0), (250.0, 52.0), |k| k == 1 || k >= 4);
    assert_eq!((layers(&s), at(&s, a)), (2, (0.0, 0.0)));
    // Alt changed only by the release (no move in between): the release decides.
    s.undo().unwrap();
    drag_alt_when(&mut s, (50.0, 50.0), (250.0, 52.0), |k| k == 5);
    assert_eq!((layers(&s), at(&s, a), last_step(&s).as_str()), (2, (0.0, 0.0), "Duplicate"), "Alt down at the release: a copy");
    s.undo().unwrap();
    drag_alt_when(&mut s, (50.0, 50.0), (250.0, 52.0), |k| k < 5);
    assert_eq!((layers(&s), at(&s, a), last_step(&s).as_str()), (1, (200.0, 2.0), "Move"), "Alt up at the release: a move");
}

/// The reported path (#567): Cmd+D, drag the copy with the mouse, Cmd+D again. The other tests
/// here set the copy's position with `node.set` or Alt-drag it; dragging is how it is usually done,
/// and the step is measured from where the copy ended up, whichever way it got there.
#[test]
fn duplicate_repeats_the_step_set_by_dragging_the_copy() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    assert_eq!(at(&s, c1), (0.0, 0.0), "the first copy lands in place");

    drag_move(&mut s, (50.0, 50.0), (150.0, 20.0));
    assert_eq!(at(&s, c1), (150.0, 20.0), "the drag moved the copy, it did not make another one");
    assert_eq!(s.selection(), vec![c1], "and left it selected");
    assert_eq!(at(&s, a), (0.0, 0.0), "the original stays");

    let c2 = cmd_d(&mut s);
    assert_eq!(at(&s, c2), (300.0, 40.0), "the next one as far again");
    let c3 = cmd_d(&mut s);
    assert_eq!(at(&s, c3), (450.0, 60.0), "and again");
}

/// And a step set with the arrow keys, which is how a small offset is usually made exact.
#[test]
fn duplicate_repeats_a_nudged_step() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "transform.nudge", json!({"dx": 40, "dy": 0}));
    assert_eq!(at(&s, c1), (40.0, 0.0));
    let c2 = cmd_d(&mut s);
    assert_eq!(at(&s, c2), (80.0, 0.0), "the nudge is the step");
}

fn centre(s: &Session, id: NodeId) -> (f64, f64) {
    let c = s.doc().unwrap().world_bounds(id).unwrap().center();
    (c.x, c.y)
}

fn turn(s: &Session, id: NodeId) -> f64 {
    figcraft_geom::rotation_degrees(s.doc().unwrap().world_transform(id))
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn duplicate_repeats_the_copys_move_and_rotation() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 150}}));
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"rotation": -15}}));
    assert!(near(centre(&s, c1).0, 200.0) && near(centre(&s, c1).1, 50.0));
    let (mut prev, mut step) = (centre(&s, c1), (150.0, 0.0));
    for k in 1..=3 {
        let c = cmd_d(&mut s);
        let (x, y) = centre(&s, c);
        // The move turns with the copies: each step is the last one turned -15.
        step = turned(step, -15.0);
        assert!(near(x, prev.0 + step.0) && near(y, prev.1 + step.1), "repeat {k}: centre ({x}, {y})");
        assert!(near(turn(&s, c), -15.0 - 15.0 * f64::from(k)), "repeat {k}: rotation {}", turn(&s, c));
        prev = (x, y);
    }
}

/// `v` turned by `deg` the way a layer's rotation turns it.
fn turned(v: (f64, f64), deg: f64) -> (f64, f64) {
    let p = figcraft_geom::rotate_about(figcraft_geom::Affine::IDENTITY, figcraft_geom::Point::ORIGIN, deg) * figcraft_geom::Point::new(v.0, v.1);
    (p.x, p.y)
}

#[test]
fn a_moved_and_turned_copy_repeats_round_a_closed_ring() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 100}}));
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"rotation": -30}}));
    // Twelve steps of -30 make a full turn: the eleventh repeat lands back on the original.
    let mut last = c1;
    for _ in 0..11 {
        last = cmd_d(&mut s);
    }
    let (back, start) = (centre(&s, last), centre(&s, a));
    assert!((back.0 - start.0).hypot(back.1 - start.1) < 1e-6, "ring closes: {back:?} vs {start:?}");
    assert!(near(turn(&s, last), 0.0), "rotation {}", turn(&s, last));
}

#[test]
fn duplicate_repeats_a_rotation_in_place() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"rotation": 30}}));
    for k in 1..=3 {
        let c = cmd_d(&mut s);
        let (x, y) = centre(&s, c);
        assert!(near(x, 50.0) && near(y, 50.0), "repeat {k}: centre ({x}, {y})");
        assert!(near(turn(&s, c), 30.0 + 30.0 * f64::from(k)), "repeat {k}: rotation {}", turn(&s, c));
    }
}

#[test]
fn duplicate_does_not_step_the_size() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 150}}));
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"width": 120}}));
    let c1_centre = centre(&s, c1);
    for k in 1..=2 {
        let c = cmd_d(&mut s);
        let w = s.doc().unwrap().get(c).unwrap().width;
        assert!(near(w, 120.0), "repeat {k}: width {w}");
        assert!(near(centre(&s, c).0, c1_centre.0 + 150.0 * f64::from(k)), "repeat {k}: centre {:?}", centre(&s, c));
    }
}

#[test]
fn duplicate_turns_several_layers_about_their_selection_centre() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    let b = rect(&mut s, 150.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a, b]}));
    let out = ex(&mut s, "edit.duplicate", json!({}));
    let copies: Vec<NodeId> = out["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    ex(&mut s, "transform.nudge", json!({"dx": 150, "dy": 0}));
    // Turn the pair -15 about its combined centre.
    ex(&mut s, "transform.rotate", json!({"ids": copies, "degrees": -15}));
    let before: Vec<(f64, f64)> = copies.iter().map(|c| centre(&s, *c)).collect();
    let pair_before = s.doc().unwrap().bounds_of(&copies).unwrap().center();
    let again = ex(&mut s, "edit.duplicate", json!({}));
    let next: Vec<NodeId> = again["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    assert_eq!(next.len(), 2);
    let after = s.doc().unwrap().bounds_of(&next).unwrap().center();
    // The +150 move, turned -15 with the pair.
    let step = turned((150.0, 0.0), -15.0);
    assert!(near(after.x, pair_before.x + step.0) && near(after.y, pair_before.y + step.1), "pair centre {after:?}");
    for (i, c) in next.iter().enumerate() {
        assert!(near(turn(&s, *c), -30.0), "layer {i}: rotation {}", turn(&s, *c));
        // Expected: the layer's centre moved by the step, then turned -15 about the moved pair's centre.
        let moved = figcraft_geom::Affine::translate((before[i].0 + step.0, before[i].1 + step.1));
        let want = figcraft_geom::translation(figcraft_geom::rotate_about(moved, after, -15.0));
        let got = centre(&s, *c);
        assert!(near(got.0, want.x) && near(got.1, want.y), "layer {i}: {got:?} vs {want:?}");
    }
}

#[test]
fn a_deselect_forgets_the_duplicate_step() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"x": 150}}));
    ex(&mut s, "select.none", json!({}));
    ex(&mut s, "select.set", json!({"ids": [c1]}));
    let c2 = cmd_d(&mut s);
    assert_eq!(at(&s, c2), (150.0, 0.0), "no step after a deselect: the copy lands in place");
}

#[test]
fn several_uneven_layers_turned_in_place_repeat_the_turn_without_a_move() {
    let mut s = Session::new();
    let wide = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 300, "height": 100}))["id"]).unwrap();
    let ids = [rect(&mut s, 0.0, 200.0), wide];
    ex(&mut s, "select.set", json!({"ids": ids}));
    let out = ex(&mut s, "edit.duplicate", json!({}));
    let copies: Vec<NodeId> = out["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    for c in &copies {
        ex(&mut s, "node.set", json!({"ids": [*c], "props": {"rotation": -45}}));
    }
    let pivot = handle_box_centre(&s, &copies);
    let before: Vec<(f64, f64)> = copies.iter().map(|c| centre(&s, *c)).collect();
    let again = ex(&mut s, "edit.duplicate", json!({}));
    let next: Vec<NodeId> = again["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    for (i, c) in next.iter().enumerate() {
        assert!(near(turn(&s, *c), -90.0), "layer {i}: rotation {}", turn(&s, *c));
        // No move: each layer's centre only turned -45 about the copies' shared centre.
        let want =
            figcraft_geom::translation(figcraft_geom::rotate_about(figcraft_geom::Affine::translate((before[i].0, before[i].1)), pivot, -45.0));
        let got = centre(&s, *c);
        assert!(near(got.0, want.x) && near(got.1, want.y), "layer {i}: {got:?} vs {want:?}");
    }
}

/// The uneven pair the collective-turn tests share: a square and a wide one, selected and duplicated.
fn uneven_pair_and_copies(s: &mut Session) -> Vec<NodeId> {
    let wide = id_of(&ex(s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 300, "height": 100}))["id"]).unwrap();
    let ids = [rect(s, 0.0, 200.0), wide];
    ex(s, "select.set", json!({"ids": ids}));
    let out = ex(s, "edit.duplicate", json!({}));
    out["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect()
}

#[test]
fn several_uneven_layers_turned_together_repeat_the_turn_without_a_move() {
    let mut s = Session::new();
    let copies = uneven_pair_and_copies(&mut s);
    ex(&mut s, "transform.rotate", json!({"ids": copies, "degrees": 90}));
    let pivot = s.doc().unwrap().bounds_of(&copies).unwrap().center();
    let before: Vec<(f64, f64)> = copies.iter().map(|c| centre(&s, *c)).collect();
    let again = ex(&mut s, "edit.duplicate", json!({}));
    let next: Vec<NodeId> = again["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    assert_eq!(next.len(), 2);
    for (i, c) in next.iter().enumerate() {
        assert!(near(turn(&s, *c).abs(), 180.0), "layer {i}: rotation {}", turn(&s, *c));
        let want = figcraft_geom::translation(figcraft_geom::rotate_about(figcraft_geom::Affine::translate((before[i].0, before[i].1)), pivot, 90.0));
        let got = centre(&s, *c);
        assert!(near(got.0, want.x) && near(got.1, want.y), "layer {i}: {got:?} vs {want:?}");
    }
}

#[test]
fn several_uneven_layers_moved_and_turned_together_repeat_both() {
    let mut s = Session::new();
    let copies = uneven_pair_and_copies(&mut s);
    ex(&mut s, "transform.nudge", json!({"dx": 150, "dy": 0}));
    ex(&mut s, "transform.rotate", json!({"ids": copies, "degrees": -15}));
    let pivot = handle_box_centre(&s, &copies);
    let before: Vec<(f64, f64)> = copies.iter().map(|c| centre(&s, *c)).collect();
    let again = ex(&mut s, "edit.duplicate", json!({}));
    let next: Vec<NodeId> = again["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    assert_eq!(next.len(), 2);
    let step = turned((150.0, 0.0), -15.0);
    let moved_pivot = figcraft_geom::Point::new(pivot.x + step.0, pivot.y + step.1);
    for (i, c) in next.iter().enumerate() {
        assert!(near(turn(&s, *c), -30.0), "layer {i}: rotation {}", turn(&s, *c));
        let moved = figcraft_geom::Affine::translate((before[i].0 + step.0, before[i].1 + step.1));
        let want = figcraft_geom::translation(figcraft_geom::rotate_about(moved, moved_pivot, -15.0));
        let got = centre(&s, *c);
        assert!(near(got.0, want.x) && near(got.1, want.y), "layer {i}: {got:?} vs {want:?}");
    }
}

#[test]
fn a_widened_copy_turned_in_place_repeats_the_turn_without_a_move() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"width": 120}}));
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"rotation": -90}}));
    let c1_centre = centre(&s, c1);
    let c2 = cmd_d(&mut s);
    let got = centre(&s, c2);
    assert!(near(got.0, c1_centre.0) && near(got.1, c1_centre.1), "centre {got:?} vs {c1_centre:?}");
    assert!(near(turn(&s, c2).abs(), 180.0), "rotation {}", turn(&s, c2));
    assert!(near(s.doc().unwrap().get(c2).unwrap().width, 120.0));
}

#[test]
fn a_copy_turned_then_widened_repeats_the_turn_without_a_move() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"rotation": -90}}));
    ex(&mut s, "node.set", json!({"ids": [c1], "props": {"width": 120}}));
    let c1_centre = centre(&s, c1);
    let c2 = cmd_d(&mut s);
    let got = centre(&s, c2);
    assert!(near(got.0, c1_centre.0) && near(got.1, c1_centre.1), "centre {got:?} vs {c1_centre:?}");
    assert!(near(turn(&s, c2).abs(), 180.0), "rotation {}", turn(&s, c2));
    assert!(near(s.doc().unwrap().get(c2).unwrap().width, 120.0));
}

/// The centre of the selection's handle box, which is what the Rotate handle turns about.
fn handle_box_centre(s: &Session, ids: &[NodeId]) -> figcraft_geom::Point {
    let q = crate::tools::selection_box(s.doc().unwrap(), ids).unwrap();
    figcraft_geom::Point::new(q.iter().map(|c| c.x).sum::<f64>() / 4.0, q.iter().map(|c| c.y).sum::<f64>() / 4.0)
}

#[test]
fn a_turned_pair_turned_again_about_its_handle_box_repeats_without_a_move() {
    let mut s = Session::new();
    let wide = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 300, "height": 100}))["id"]).unwrap();
    let ids = [rect(&mut s, 0.0, 200.0), wide];
    ex(&mut s, "transform.rotate", json!({"ids": ids, "degrees": 60}));
    ex(&mut s, "select.set", json!({"ids": ids}));
    let out = ex(&mut s, "edit.duplicate", json!({}));
    let copies: Vec<NodeId> = out["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    let p = handle_box_centre(&s, &copies);
    ex(&mut s, "transform.rotate", json!({"ids": copies, "degrees": 30, "cx": p.x, "cy": p.y}));
    let before: Vec<(f64, f64)> = copies.iter().map(|c| centre(&s, *c)).collect();
    let again = ex(&mut s, "edit.duplicate", json!({}));
    let next: Vec<NodeId> = again["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    assert_eq!(next.len(), 2);
    let pivot = handle_box_centre(&s, &next);
    for (i, c) in next.iter().enumerate() {
        assert!(near(turn(&s, *c), 120.0), "layer {i}: rotation {}", turn(&s, *c));
        let want = figcraft_geom::translation(figcraft_geom::rotate_about(figcraft_geom::Affine::translate((before[i].0, before[i].1)), pivot, 30.0));
        let got = centre(&s, *c);
        assert!(near(got.0, want.x) && near(got.1, want.y), "layer {i}: {got:?} vs {want:?}");
    }
}

#[test]
fn several_uneven_layers_turned_together_repeat_about_one_centre_each_time() {
    let mut s = Session::new();
    let mut copies = uneven_pair_and_copies(&mut s);
    ex(&mut s, "transform.rotate", json!({"ids": copies, "degrees": 30}));
    for k in 1..=3 {
        let pivot = handle_box_centre(&s, &copies);
        let before: Vec<(f64, f64)> = copies.iter().map(|c| centre(&s, *c)).collect();
        let again = ex(&mut s, "edit.duplicate", json!({}));
        let next: Vec<NodeId> = again["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
        assert_eq!(next.len(), 2);
        for (i, c) in next.iter().enumerate() {
            assert!(near(turn(&s, *c), 30.0 + 30.0 * f64::from(k)), "repeat {k}, layer {i}: rotation {}", turn(&s, *c));
            let want =
                figcraft_geom::translation(figcraft_geom::rotate_about(figcraft_geom::Affine::translate((before[i].0, before[i].1)), pivot, 30.0));
            let got = centre(&s, *c);
            assert!(near(got.0, want.x) && near(got.1, want.y), "repeat {k}, layer {i}: {got:?} vs {want:?}");
        }
        copies = next;
    }
}

#[test]
fn pre_rotated_uneven_pair_turned_with_no_pivot_repeats_without_a_move() {
    let mut s = Session::new();
    let wide = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 300, "height": 100}))["id"]).unwrap();
    let ids = [rect(&mut s, 0.0, 200.0), wide];
    ex(&mut s, "transform.rotate", json!({"ids": ids, "degrees": 60}));
    ex(&mut s, "select.set", json!({"ids": ids}));
    let out = ex(&mut s, "edit.duplicate", json!({}));
    let copies: Vec<NodeId> = out["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    ex(&mut s, "transform.rotate", json!({"ids": copies, "degrees": 30}));
    let pivot = handle_box_centre(&s, &copies);
    let before: Vec<(f64, f64)> = copies.iter().map(|c| centre(&s, *c)).collect();
    let again = ex(&mut s, "edit.duplicate", json!({}));
    let next: Vec<NodeId> = again["ids"].as_array().unwrap().iter().map(|v| id_of(v).unwrap()).collect();
    assert_eq!(next.len(), 2);
    for (i, c) in next.iter().enumerate() {
        assert!(near(turn(&s, *c), 120.0), "layer {i}: rotation {}", turn(&s, *c));
        let want = figcraft_geom::translation(figcraft_geom::rotate_about(figcraft_geom::Affine::translate((before[i].0, before[i].1)), pivot, 30.0));
        let got = centre(&s, *c);
        assert!(near(got.0, want.x) && near(got.1, want.y), "layer {i}: {got:?} vs {want:?}");
    }
}

#[test]
fn a_flipped_copy_does_not_repeat_a_half_turn() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let c1 = cmd_d(&mut s);
    ex(&mut s, "object.flipH", json!({"ids": [c1]}));
    let c2 = cmd_d(&mut s);
    assert!(near(turn(&s, c2), turn(&s, c1)), "rotation {} vs {}", turn(&s, c2), turn(&s, c1));
}
