//! Layout grid columns and rows in a fully opaque colour draw on the canvas as outlines, so they
//! leave the artwork under them visible; translucent ones stay filled bands (#3439).

use egui::{Color32, Shape};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;
use crate::live_tests::flat;

/// A 1080 × 1080 frame with a stretched row and a stretched column, one section each with 68
/// margins, in green at opacity `a` (a colour no other layer draws).
fn frame_with_guides(a: f64) -> (Session, NodeId) {
    let mut s = Session::new();
    let v: Value = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 1080, "height": 1080})).unwrap();
    let f: NodeId = serde_json::from_value(v["id"].clone()).unwrap();
    let color = json!({"r": 0.0, "g": 1.0, "b": 0.0, "a": a});
    let grid = |kind| json!({"kind": kind, "count": 1, "offset": 68, "align": "stretch", "color": color});
    s.execute("node.set", &json!({"ids": [f], "props": {"grids": [grid("rows"), grid("columns")]}})).unwrap();
    s.execute("select.set", &json!({"ids": []})).unwrap();
    (s, f)
}

/// The rectangles the canvas draws in the grids' green at opacity `a`: (filled, outlined with a
/// transparent inside).
fn drawn(a: f64) -> (usize, usize) {
    let (s, _) = frame_with_guides(a);
    let mut u = Ui::new(s);
    let mut out = None;
    for _ in 0..3 {
        out = Some(u.frame_output(vec![]));
    }
    let green = crate::theme::doc_c32(&u.ctx, figcraft_color::Color::new(0.0, 1.0, 0.0, a as f32));
    let shapes = flat(&out.unwrap().shapes);
    let rects = || shapes.iter().filter_map(|s| if let Shape::Rect(r) = s { Some(r) } else { None });
    let filled = rects().filter(|r| r.fill == green).count();
    let outlined = rects().filter(|r| r.fill == Color32::TRANSPARENT && r.stroke.color == green && r.stroke.width > 0.0).count();
    (filled, outlined)
}

#[test]
fn opaque_rows_and_columns_draw_as_outlines() {
    assert_eq!(drawn(1.0), (0, 2), "the opaque row and column are outlined, not filled");
}

#[test]
fn translucent_rows_and_columns_stay_filled() {
    assert_eq!(drawn(0.1), (2, 0), "the translucent row and column are filled bands");
}
