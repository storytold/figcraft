//! The lasso for ink (#2641): a loop drawn around marker and highlighter strokes selects them (and
//! only them), Shift adds to the selection, and the Move tool takes over so they move together.

use figcraft_doc::{BoardItem, NodeId};
use serde_json::json;

use crate::Session;
use crate::board_tests::board;
use crate::tools::{PointerEvent, PointerKind, ToolId};

/// A marker stroke from (x, y) to (x + 200, y).
fn stroke(s: &mut Session, x: f64, y: f64) -> NodeId {
    s.execute("tool.set", &json!({"tool": "marker"})).unwrap();
    for (k, dx) in [(PointerKind::Down, 0.0), (PointerKind::Move, 100.0), (PointerKind::Up, 200.0)] {
        s.pointer(&PointerEvent::at(k, x + dx, y, 1.0)).unwrap();
    }
    let doc = s.doc().unwrap();
    doc.nodes().filter(|n| n.board == Some(BoardItem::Ink)).map(|n| n.id).max().expect("a stroke")
}

/// A lasso loop around the box (x0, y0)–(x1, y1), Shift held or not.
fn lasso(s: &mut Session, (x0, y0, x1, y1): (f64, f64, f64, f64), shift: bool) {
    s.execute("tool.inkLasso", &json!({})).unwrap();
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0 + 1.0)];
    for (i, (x, y)) in corners.into_iter().enumerate() {
        let kind = match i {
            0 => PointerKind::Down,
            4 => PointerKind::Up,
            _ => PointerKind::Move,
        };
        s.pointer(&PointerEvent { shift, ..PointerEvent::at(kind, x, y, 1.0) }).unwrap();
    }
}

#[test]
fn a_loop_selects_the_strokes_inside_it_and_only_ink() {
    let mut s = board();
    let a = stroke(&mut s, 0.0, 0.0);
    let b = stroke(&mut s, 0.0, 100.0);
    let c = stroke(&mut s, 0.0, 400.0);
    s.execute("board.shape", &json!({"x": 20, "y": 30, "width": 60, "height": 40})).unwrap();
    lasso(&mut s, (-20.0, -20.0, 240.0, 140.0), false);
    let mut picked = s.selection();
    picked.sort();
    assert_eq!(picked, vec![a, b], "the two strokes in the loop, not the shape");
    assert_eq!(s.tool.tool, ToolId::Move, "the Move tool takes over");
    // Moved together, in one step.
    let undo = s.undo_depth().0;
    s.execute("transform.move", &json!({"dx": 0, "dy": 50})).unwrap();
    assert_eq!(s.undo_depth().0, undo + 1);
    // Shift adds; a loop round only a small part of a stroke doesn't take it.
    lasso(&mut s, (-20.0, 380.0, 240.0, 420.0), true);
    assert_eq!(s.selection().len(), 3, "added: {:?}", s.selection());
    assert!(s.selection().contains(&c));
    lasso(&mut s, (150.0, 380.0, 240.0, 420.0), false);
    assert!(s.selection().is_empty(), "grazing a stroke takes nothing");
    assert_eq!(s.tool.tool, ToolId::InkLasso, "and the lasso stays");
}
