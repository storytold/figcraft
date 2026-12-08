//! A white accent on a dark page (#1776): the canvas accent is then white too, so the handles that
//! show a state by being filled (the selected width point, the end of a progressive blur) take a
//! deeper fill than the white of the ones beside them.

use egui::{Color32, Id, Shape};
use figcraft_doc::{BlurType, Effect, NodeId};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::theme::ratio;

/// A dark page, the dark theme and a white accent, then `s` on screen.
fn on_a_dark_page_in_white(mut s: Session) -> Ui {
    s.execute("page.setBackground", &json!({"color": "#1E1E1E"})).unwrap();
    s.execute("view.themeDark", &json!({})).unwrap();
    s.execute("pref.accentColor", &json!({"color": "#FFFFFF"})).unwrap();
    Ui::new(s)
}

/// The fills of the filled circles drawn of radius `r`.
fn circles(out: &egui::FullOutput, r: f32) -> Vec<Color32> {
    crate::live_tests::flat(&out.shapes)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Circle(c) if (c.radius - r).abs() < 0.01 && c.fill != Color32::TRANSPARENT => Some(c.fill),
            _ => None,
        })
        .collect()
}

#[test]
fn a_selected_width_point_stands_apart_from_white_in_a_white_accent() {
    let mut s = Session::new();
    let v = s.execute("vector.create", &json!({"points": [[0, 50], [100, 50]], "closed": false})).unwrap()["id"].as_u64().unwrap();
    s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#000000"], "strokeWeight": 10, "strokeAlign": "center"}})).unwrap();
    s.execute("vector.edit.begin", &json!({"id": v})).unwrap();
    s.execute("vector.edit.tool", &json!({"tool": "width"})).unwrap();
    s.execute("vector.edit.widthPoint", &json!({"t": 0.5, "width": 20})).unwrap();
    let mut u = on_a_dark_page_in_white(s);
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    assert!(u.app.session.ds().unwrap().vector_edit.as_ref().is_some_and(|e| e.width_point.is_some()), "a width point is selected");
    let points = circles(&out, 4.0).into_iter().chain(circles(&out, 5.0)).collect::<Vec<_>>();
    assert!(points.iter().any(|c| ratio(*c, Color32::WHITE) >= 1.5), "the selected width point is filled apart from white: {points:?}");
}

#[test]
fn a_progressive_blurs_filled_end_stands_apart_from_its_hollow_start_in_a_white_accent() {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap();
    {
        let doc = s.doc_mut().unwrap();
        let mut blur = Effect::layer_blur();
        if let Some(b) = blur.blur_mut() {
            b.blur_type = BlurType::Progressive;
        }
        doc.node_mut(NodeId(r)).unwrap().effects.push(blur);
        doc.mark_dirty([NodeId(r)]);
    }
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = on_a_dark_page_in_white(s);
    // The blur's row is open in the Design panel: its handles show on the canvas.
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let ends = circles(&out, 5.0);
    assert!(ends.contains(&Color32::WHITE), "the hollow start is white: {ends:?}");
    assert!(ends.iter().any(|c| ratio(*c, Color32::WHITE) >= 1.5), "the filled end is apart from white: {ends:?}");
}
