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
