//! Through the whole app: the Type settings popover opens with its right edge on the Design
//! panel's left edge, at its button's height, and stays there while its tabs switch.

use egui::{Pos2, RawInput, Rect, vec2};
use figcraft_engine::Session;
use figcraft_ui_egui::{FigApp, NoServices};
use serde_json::json;

#[test]
fn type_settings_opens_against_the_design_panels_left_edge() {
    let mut s = Session::new();
    let text = s.execute("text.create", &json!({"text": "Type"})).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": [text]})).unwrap();
    let ctx = figcraft_ui_egui::framework::headless_context();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let mut placed = Vec::new();
    for i in 0..12 {
        if i == 3 {
            figcraft_ui_egui::typography::open_type_settings(&mut app);
        }
        let raw =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(i as f64 / 60.0), ..Default::default() };
        app.before_input(&ctx);
        let mut out = ctx.run_ui(raw, |ui| app.ui(ui));
        out.textures_delta.clear();
        // From its first visible frame (its tabs are measured on invisible ones before).
        if out.shapes.iter().any(|c| titled(&c.shape)) {
            placed.extend(app.ui.type_settings.as_ref().map(|s| s.pop.rect));
        }
    }
    let panel = app.ui.right_panel_rect.expect("the Design panel is drawn");
    let first = placed.first().copied().expect("the popover shows");
    assert!(placed.len() > 3, "it shows on the frames after it measured itself: {placed:?}");
    assert!((first.max.x - panel.min.x).abs() < 0.5, "its right edge {} on the panel's left edge {}", first.max.x, panel.min.x);
    assert!(placed.iter().all(|r| *r == first), "it stays put: {placed:?}");
}

/// Whether `shape` paints the popover's title.
fn titled(shape: &egui::Shape) -> bool {
    match shape {
        egui::Shape::Text(t) => t.galley.text() == "Type settings",
        egui::Shape::Vec(v) => v.iter().any(titled),
        _ => false,
    }
}
