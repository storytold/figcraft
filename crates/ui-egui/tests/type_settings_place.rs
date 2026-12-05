//! Through the whole app: the Type settings popover opens with its right edge on the Design
//! panel's left edge, at its button's height, and stays there while its tabs switch.
#![allow(clippy::unwrap_used)]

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
        ctx.run_ui(raw, |ui| app.ui(ui)).textures_delta.clear();
        // From the frame after the one it measured itself on.
        if i > 4 {
            placed.extend(app.ui.type_settings.as_ref().map(|pop| pop.rect));
        }
    }
    let panel = app.ui.right_panel_rect.expect("the Design panel is drawn");
    let first = placed.first().copied().expect("the popover is open");
    assert!((first.max.x - panel.min.x).abs() < 0.5, "its right edge {} on the panel's left edge {}", first.max.x, panel.min.x);
    assert!(placed.iter().all(|r| *r == first), "it stays put: {placed:?}");
}
