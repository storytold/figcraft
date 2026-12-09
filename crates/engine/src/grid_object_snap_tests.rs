//! With Snap to pixel grid on, a layer moved, resized or drawn inside a frame with layout grids
//! snaps to the grid's lines and to the other layers' edges alike; whole pixels apply where
//! neither is in reach (#2566).

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn add(s: &mut Session, cmd: &str, r: (f64, f64, f64, f64), parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"x": r.0, "y": r.1, "width": r.2, "height": r.3});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id_of(&ex(s, cmd, p)["id"]).unwrap()
}

fn drag(s: &mut Session, a: (f64, f64), b: (f64, f64)) {
    for (kind, (x, y)) in [(PointerKind::Down, a), (PointerKind::Move, b), (PointerKind::Up, b)] {
        s.pointer(&PointerEvent::at(kind, x, y, 1.0)).unwrap();
    }
}

/// A frame at page (100, 100) 400×300 with five stretched columns (gutter 20: a column edge at
/// page x 184), `r` at page (110, 300) 20×20 and `other` at page x 210..240 inside it.
fn scene(s: &mut Session) -> (NodeId, NodeId) {
    let f = add(s, "frame.create", (100.0, 100.0, 400.0, 300.0), None);
    ex(s, "node.set", json!({"ids": [f], "props": {"grids": [{"kind": "columns", "count": 5, "gutter": 20, "align": "stretch"}]}}));
    let r = add(s, "shape.rectangle", (10.0, 200.0, 20.0, 20.0), Some(f));
    add(s, "shape.rectangle", (110.0, 50.0, 30.0, 30.0), Some(f));
    ex(s, "select.none", json!({}));
    (f, r)
}

fn left(s: &Session, n: NodeId) -> f64 {
    s.doc().unwrap().world_bounds(n).unwrap().x0
}

#[test]
fn moving_snaps_to_grid_lines_and_layers_with_the_pixel_grid_on() {
    // (left edge dragged to, where it lands, derivation)
    let rows: Vec<(f64, f64, &str)> = vec![
        (182.6, 184.0, "near a column edge it lands on the column edge"),
        (208.7, 210.0, "near another layer's edge it lands on that edge"),
        (130.4, 130.0, "away from both it lands on a whole pixel"),
    ];
    for (to, want, why) in rows {
        let mut s = Session::new();
        let (_, r) = scene(&mut s);
        assert!(s.ds().unwrap().view.snap_pixel && s.ds().unwrap().view.snap_objects);
        drag(&mut s, (120.0, 310.0), (to + 10.0, 310.0));
        assert!((left(&s, r) - want).abs() < 1e-6, "{why}: {}", left(&s, r));
    }
}

#[test]
fn drawing_inside_a_frame_snaps_to_its_grid_and_layers() {
    // (pointer released at x, the new shape's right edge, derivation)
    let rows: Vec<(f64, f64, &str)> = vec![
        (182.6, 184.0, "near a column edge the drawn edge lands on it"),
        (208.7, 210.0, "near another layer's edge the drawn edge lands on it"),
        (196.4, 196.0, "away from both it lands on a whole pixel"),
    ];
    for (to, want, why) in rows {
        let mut s = Session::new();
        scene(&mut s);
        ex(&mut s, "tool.rectangle", json!({}));
        drag(&mut s, (150.0, 250.0), (to, 280.0));
        let b = s.doc().unwrap().world_bounds(s.selection()[0]).unwrap();
        assert!((b.x1 - want).abs() < 1e-6, "{why}: {b:?}");
    }
}
