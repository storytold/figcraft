//! Layout grids of a frame inside another frame draw on the canvas like a top-level frame's
//! (#3259), at any depth, unless a layer above hides them.

use egui::Shape;
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;
use crate::live_tests::flat;

fn id(v: &Value) -> NodeId {
    serde_json::from_value(v["id"].clone()).unwrap()
}

fn frame(s: &mut Session, x: f64, y: f64, w: f64, h: f64, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"x": x, "y": y, "width": w, "height": h});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id(&s.execute("frame.create", &p).unwrap())
}

/// Four columns in a green no other layer draws.
fn columns(s: &mut Session, f: NodeId) {
    let grid = json!({"kind": "columns", "count": 4, "gutter": 10, "align": "stretch", "color": {"r": 0.0, "g": 1.0, "b": 0.0, "a": 0.5}});
    s.execute("node.set", &json!({"ids": [f], "props": {"grids": [grid]}})).unwrap();
}

/// The columns of layout grids drawn on the canvas.
fn drawn_columns(u: &mut Ui) -> usize {
    let mut out = None;
    for _ in 0..3 {
        out = Some(u.frame_output(vec![]));
    }
    let green = crate::theme::doc_c32(&u.ctx, figcraft_color::Color::new(0.0, 1.0, 0.0, 0.5));
    flat(&out.unwrap().shapes).iter().filter(|s| matches!(s, Shape::Rect(r) if r.fill == green)).count()
}

#[test]
fn a_nested_frames_layout_grid_draws() {
    let mut s = Session::new();
    let outer = frame(&mut s, 0.0, 0.0, 400.0, 300.0, None);
    let inner = frame(&mut s, 20.0, 20.0, 200.0, 150.0, Some(outer));
    columns(&mut s, inner);
    s.execute("select.set", &json!({"ids": []})).unwrap();
    let mut u = Ui::new(s);
    assert_eq!(drawn_columns(&mut u), 4, "the child frame's columns draw");
    u.app.run("view.layoutGrids", json!({"on": false}));
    assert_eq!(drawn_columns(&mut u), 0, "hiding layout grids hides nested ones too");
}

#[test]
fn grids_draw_at_every_depth_and_on_parent_and_child_alike() {
    let mut s = Session::new();
    let outer = frame(&mut s, 0.0, 0.0, 400.0, 300.0, None);
    let mid = frame(&mut s, 10.0, 10.0, 300.0, 200.0, Some(outer));
    let inner = frame(&mut s, 10.0, 10.0, 200.0, 100.0, Some(mid));
    columns(&mut s, outer);
    columns(&mut s, inner);
    s.execute("select.set", &json!({"ids": []})).unwrap();
    let mut u = Ui::new(s);
    assert_eq!(drawn_columns(&mut u), 8, "the top-level frame's and the grandchild's columns draw");
    let doc = u.app.session.doc().unwrap();
    assert_eq!(crate::canvas::overlays::grid_frames(doc, &[outer]), vec![outer, inner], "parents before children");
}

#[test]
fn a_hidden_parent_hides_its_childrens_grids() {
    let mut s = Session::new();
    let outer = frame(&mut s, 0.0, 0.0, 400.0, 300.0, None);
    let mid = frame(&mut s, 10.0, 10.0, 300.0, 200.0, Some(outer));
    let inner = frame(&mut s, 10.0, 10.0, 200.0, 100.0, Some(mid));
    columns(&mut s, inner);
    s.execute("node.set", &json!({"ids": [mid], "props": {"visible": false}})).unwrap();
    s.execute("select.set", &json!({"ids": []})).unwrap();
    let mut u = Ui::new(s);
    assert_eq!(drawn_columns(&mut u), 0);
}
