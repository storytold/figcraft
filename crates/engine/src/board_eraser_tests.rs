//! The Eraser's two modes (#2641): the stroke eraser takes whole strokes, the point eraser cuts
//! only the part of a stroke under it, in one undo step; `tool.eraser {mode, size}`.

use figcraft_doc::{BoardItem, NodeKind};
use figcraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::board_tests::board;
use crate::tools::{PointerEvent, PointerKind};

/// A marker stroke from (0, y) to (300, y) through the Marker tool.
fn stroke(s: &mut Session, y: f64) {
    s.execute("tool.set", &json!({"tool": "marker"})).unwrap();
    for (k, x) in [(PointerKind::Down, 0.0), (PointerKind::Move, 100.0), (PointerKind::Move, 200.0), (PointerKind::Up, 300.0)] {
        s.pointer(&PointerEvent::at(k, x, y, 1.0)).unwrap();
    }
}

/// Drag the Eraser down across x = `x`, from y = -50 to 50 (page units at 100%).
fn erase_across(s: &mut Session, x: f64) {
    for (k, y) in [(PointerKind::Down, -50.0), (PointerKind::Move, 0.0), (PointerKind::Up, 50.0)] {
        s.pointer(&PointerEvent::at(k, x, y, 1.0)).unwrap();
    }
}

/// The ink strokes' boxes on the page, and how many separate pieces each holds.
fn inks(s: &Session) -> Vec<(Rect, usize)> {
    let doc = s.doc().unwrap();
    doc.nodes()
        .filter(|n| n.board == Some(BoardItem::Ink))
        .map(|n| {
            let NodeKind::Vector { network } = &n.kind else { panic!("ink is a vector") };
            let ends = network.vertices.len() - network.segments.len();
            (doc.world_bounds(n.id).unwrap(), ends)
        })
        .collect()
}

#[test]
fn the_point_eraser_cuts_a_stroke_and_the_stroke_eraser_takes_it_whole() {
    let mut s = board();
    stroke(&mut s, 0.0);
    let before = inks(&s);
    assert_eq!(before.len(), 1);
    let r = s.execute("tool.eraser", &json!({"mode": "point", "size": "small"})).unwrap();
    assert_eq!((r["mode"].as_str(), r["size"].as_str()), (Some("point"), Some("small")));
    let undo = s.undo_depth().0;
    erase_across(&mut s, 150.0);
    let after = inks(&s);
    assert_eq!(after.len(), 1, "still one stroke layer");
    assert_eq!(after[0].1, 2, "in two pieces");
    assert!((after[0].0.width() - before[0].0.width()).abs() < 1.0, "both ends kept: {:?} vs {:?}", after[0].0, before[0].0);
    assert_eq!(s.undo_depth().0, undo + 1, "one step");
    // Through one end: the stroke only gets shorter.
    erase_across(&mut s, 0.0);
    let shorter = inks(&s);
    assert!(shorter[0].0.x0 > after[0].0.x0, "the start is gone: {:?}", shorter[0].0);
    // The stroke eraser (the mode is kept until changed) takes what is left whole.
    s.execute("tool.eraser", &json!({"mode": "stroke"})).unwrap();
    erase_across(&mut s, 250.0);
    assert!(inks(&s).is_empty(), "the whole stroke is gone");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(inks(&s).len(), 1, "undo brings it back");
}

/// The point eraser takes a stroke with nothing left, leaves shapes and text alone, and a bigger
/// size cuts a wider gap; an unknown mode or size is refused.
#[test]
fn the_point_eraser_only_takes_ink() {
    let mut s = board();
    let shape = s.execute("board.shape", &json!({"x": 100, "y": -40, "width": 100, "height": 80})).unwrap();
    stroke(&mut s, 0.0);
    let gap = |s: &mut Session, size: &str, y: f64| {
        stroke(s, y);
        s.execute("tool.eraser", &json!({"mode": "point", "size": size})).unwrap();
        for (k, yy) in [(PointerKind::Down, y - 50.0), (PointerKind::Move, y), (PointerKind::Up, y + 50.0)] {
            s.pointer(&PointerEvent::at(k, 150.0, yy, 1.0)).unwrap();
        }
        let doc = s.doc().unwrap();
        let ink = doc.nodes().find(|n| n.board == Some(BoardItem::Ink) && doc.world_bounds(n.id).is_some_and(|b| (b.center().y - y).abs() < 20.0));
        let NodeKind::Vector { network } = &ink.expect("the stroke").kind else { panic!("ink is a vector") };
        // What is left of it: its runs' lengths.
        network.segments.iter().map(|g| (network.vertices[g.b].point() - network.vertices[g.a].point()).hypot()).sum::<f64>()
    };
    let (small, large) = (gap(&mut s, "small", 500.0), gap(&mut s, "large", 700.0));
    assert!(large < small, "a large eraser cuts a wider gap: {large} left vs {small}");
    assert!(s.doc().unwrap().contains(figcraft_doc::NodeId(shape["id"].as_u64().unwrap())), "the shape stays");
    // A short stroke under the eraser goes whole.
    s.execute("tool.set", &json!({"tool": "marker"})).unwrap();
    for (k, x) in [(PointerKind::Down, 1000.0), (PointerKind::Move, 1002.0), (PointerKind::Up, 1004.0)] {
        s.pointer(&PointerEvent::at(k, x, 0.0, 1.0)).unwrap();
    }
    let count = inks(&s).len();
    s.execute("tool.eraser", &json!({"mode": "point", "size": "large"})).unwrap();
    for (k, y) in [(PointerKind::Down, -10.0), (PointerKind::Move, 0.0), (PointerKind::Up, 10.0)] {
        s.pointer(&PointerEvent::at(k, 1002.0, y, 1.0)).unwrap();
    }
    assert_eq!(inks(&s).len(), count - 1, "nothing left of it: gone");
    assert!(s.execute("tool.eraser", &json!({"mode": "pixel"})).is_err());
    assert!(s.execute("tool.eraser", &json!({"size": "huge"})).is_err());
}
