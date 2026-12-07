//! Draw and hold (#2641): a marker or highlighter stroke held still before it is let go becomes
//! the clean shape it roughly is, still ink, in one undo step; one let go at once stays as drawn.

use std::time::Duration;

use figcraft_doc::{BoardItem, NodeId};
use serde_json::json;

use crate::Session;
use crate::board_tests::board;
use crate::tools::{PointerEvent, PointerKind};

/// A rough loop round the box (0, 0)–(200, 120), the pointer left down at its end.
fn rough_box(s: &mut Session, tool: &str) {
    s.execute("tool.set", &json!({"tool": tool})).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Down, 0.0, 0.0, 1.0)).unwrap();
    let corners = [(0.0, 0.0), (200.0, 4.0), (196.0, 120.0), (3.0, 117.0), (2.0, 3.0)];
    for w in corners.windows(2) {
        for i in 1..=10 {
            let t = f64::from(i) / 10.0;
            let wobble = if i % 2 == 0 { 2.0 } else { -2.0 };
            let (x, y) = (w[0].0 + (w[1].0 - w[0].0) * t + wobble, w[0].1 + (w[1].1 - w[0].1) * t);
            s.pointer(&PointerEvent::at(PointerKind::Move, x, y, 1.0)).unwrap();
        }
    }
}

fn last_ink(s: &Session) -> NodeId {
    s.doc().unwrap().nodes().filter(|n| n.board == Some(BoardItem::Ink)).map(|n| n.id).max().expect("a stroke")
}

fn anchors(s: &Session, id: NodeId) -> usize {
    crate::vectoredit::network(s.doc().unwrap(), id).map_or(0, |net| net.vertices.len())
}

#[test]
fn a_stroke_held_still_becomes_a_clean_shape_and_one_let_go_stays_as_drawn() {
    let mut s = board();
    // Let go at once: the freehand stroke.
    rough_box(&mut s, "marker");
    s.pointer(&PointerEvent::at(PointerKind::Up, 2.0, 3.0, 1.0)).unwrap();
    let drawn = last_ink(&s);
    assert!(s.ink_hold_wait().is_none(), "no stroke under way");
    // Held still past the wait: a rectangle, still ink, one undo step.
    rough_box(&mut s, "marker");
    let at = PointerEvent::at(PointerKind::Move, 4.0, 3.0, 1.0);
    assert!(s.ink_hold_wait().is_some(), "the canvas is asked for a frame while it rests");
    s.ink_hold(&at, web_time::Instant::now() + Duration::from_secs(2)).unwrap();
    assert!(s.ink_hold_wait().is_none(), "tried once");
    // Moving on after the shape came doesn't change it.
    s.pointer(&PointerEvent::at(PointerKind::Move, 300.0, 300.0, 1.0)).unwrap();
    let undo = s.undo_depth().0;
    s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 300.0, 1.0)).unwrap();
    assert_eq!(s.undo_depth().0, undo + 1, "one undo step");
    let held = last_ink(&s);
    assert_ne!(held, drawn);
    assert!(anchors(&s, held) < anchors(&s, drawn), "clean corners: {} vs {}", anchors(&s, held), anchors(&s, drawn));
    let doc = s.doc().unwrap();
    let b = doc.world_bounds(held).unwrap();
    assert!(b.x1 < 260.0 && b.y1 < 180.0, "where the loop was, not where the pointer went after: {b:?}");
    assert!(b.width() > 150.0 && b.height() > 90.0, "about as big as drawn: {b:?}");
}

#[test]
fn a_scribble_held_still_stays_as_drawn_and_goes_on() {
    let mut s = board();
    s.execute("tool.set", &json!({"tool": "highlighter"})).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Down, 0.0, 0.0, 1.0)).unwrap();
    for i in 1..=20 {
        let y = if i % 2 == 0 { 0.0 } else { 80.0 };
        s.pointer(&PointerEvent::at(PointerKind::Move, f64::from(i) * 10.0, y, 1.0)).unwrap();
    }
    let at = PointerEvent::at(PointerKind::Move, 200.0, 0.0, 1.0);
    s.ink_hold(&at, web_time::Instant::now() + Duration::from_secs(2)).unwrap();
    assert!(s.tool.ink_hold.shape.is_none(), "a zigzag is no shape");
    s.pointer(&PointerEvent::at(PointerKind::Move, 260.0, 40.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 260.0, 40.0, 1.0)).unwrap();
    let b = s.doc().unwrap().world_bounds(last_ink(&s)).unwrap();
    assert!(b.x1 > 240.0, "the stroke went on after the rest: {b:?}");
}

#[test]
fn a_pointer_left_still_sends_the_repeated_move_that_makes_the_shape() {
    let mut s = board();
    rough_box(&mut s, "marker");
    // The last move, (4, 3), sent again as a held pointer does: skipped while the rest is young.
    let still = PointerEvent::at(PointerKind::Move, 4.0, 3.0, 1.0);
    s.pointer(&still).unwrap();
    assert!(s.tool.ink_hold.shape.is_none(), "not yet");
    // The rest began long enough ago: the same move now goes through and makes the shape.
    let (at, _) = s.tool.ink_hold.rest.expect("resting");
    let long_ago = web_time::Instant::now().checked_sub(Duration::from_secs(2)).expect("a clock two seconds old");
    s.tool.ink_hold.rest = Some((at, long_ago));
    assert_eq!(s.ink_hold_wait(), Some(Duration::ZERO), "a frame is due now");
    s.pointer(&still).unwrap();
    assert!(s.tool.ink_hold.shape.is_some(), "the box became a rectangle without the pointer moving");
    assert!(s.ink_hold_wait().is_none(), "and no more frames are asked for");
}

/// Hold the stroke under way still at (x, y) long enough to be tried as a shape.
fn hold(s: &mut Session, x: f64, y: f64) {
    s.ink_hold(&PointerEvent::at(PointerKind::Move, x, y, 1.0), web_time::Instant::now() + Duration::from_secs(2)).unwrap();
}

#[test]
fn a_shape_cancelled_leaves_the_next_pencil_stroke_whole() {
    let mut s = board();
    rough_box(&mut s, "marker");
    hold(&mut s, 4.0, 3.0);
    assert!(s.tool.ink_hold.shape.is_some(), "the box became a rectangle");
    s.escape().unwrap();
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    let before = s.doc().unwrap().nodes().map(|n| n.id).max();
    for (k, x) in [(PointerKind::Down, 0.0), (PointerKind::Move, 100.0), (PointerKind::Move, 200.0), (PointerKind::Up, 300.0)] {
        s.pointer(&PointerEvent::at(k, x, 400.0 + x / 10.0, 1.0)).unwrap();
    }
    let doc = s.doc().unwrap();
    let made = doc.nodes().map(|n| n.id).max();
    assert_ne!(made, before, "a stroke was made");
    let b = doc.world_bounds(made.unwrap()).unwrap();
    assert!(b.width() > 250.0, "the whole drag, not its first point: {b:?}");
}

#[test]
fn shift_stops_the_rest_and_letting_it_go_starts_a_new_one() {
    let mut s = board();
    rough_box(&mut s, "marker");
    assert!(s.ink_hold_wait().is_some(), "resting");
    let shifted = PointerEvent { shift: true, ..PointerEvent::at(PointerKind::Move, 4.0, 3.0, 1.0) };
    s.pointer(&shifted).unwrap();
    assert!(s.ink_hold_wait().is_none(), "no frames asked for while Shift is held");
    s.pointer(&PointerEvent::at(PointerKind::Move, 4.0, 3.0, 1.0)).unwrap();
    let wait = s.ink_hold_wait().expect("a new rest once Shift is let go");
    assert!(!wait.is_zero(), "the rest starts afresh: {wait:?}");
}

#[test]
fn a_held_marker_arrow_previews_its_head_apart_from_its_shaft() {
    let mut s = board();
    s.execute("tool.set", &json!({"tool": "marker"})).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Down, 0.0, 0.0, 1.0)).unwrap();
    let head = [(180.0, -20.0), (200.0, 0.0), (180.0, 20.0)];
    for (x, y) in (1..=20).map(|i| (f64::from(i) * 10.0, 0.0)).chain(head) {
        s.pointer(&PointerEvent::at(PointerKind::Move, x, y, 1.0)).unwrap();
    }
    hold(&mut s, 180.0, 20.0);
    assert!(s.tool.ink_hold.shape.is_some(), "an arrow");
    assert_eq!(s.tool.overlay.pen_breaks.len(), 1, "the shaft and the head: {:?}", s.tool.overlay.pen);
    s.pointer(&PointerEvent::at(PointerKind::Up, 180.0, 20.0, 1.0)).unwrap();
    assert!(s.tool.overlay.pen_breaks.is_empty(), "cleared with the preview");
}
