//! A Fill linked to a colour style shows as one row, the style's swatch and name, not the style's
//! name over a row of the paint's own hex value (#3624); detaching the style brings the paint's
//! own row back.

use egui::accesskit::Role;
use egui::{Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// A selected rectangle whose fill is linked to the colour style "Brand/primary".
fn styled_rect() -> (Ui, NodeId) {
    let mut s = Session::new();
    let r = NodeId(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap());
    s.execute("style.create", &json!({"type": "paint", "name": "Brand/primary", "value": "#00FF00"})).unwrap();
    s.execute("style.apply", &json!({"ids": [r], "style": "Brand/primary", "target": "fill"})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, r)
}

/// The accessible controls after a frame: role, label, value and centre.
fn controls(u: &mut Ui) -> Vec<(Role, String, String, Pos2)> {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes
        .iter()
        .map(|(_, n)| {
            let at = n.bounds().map_or(pos2(0.0, 0.0), |b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
            (n.role(), n.label().unwrap_or_default().to_string(), n.value().unwrap_or_default().to_string(), at)
        })
        .collect()
}

fn button(c: &[(Role, String, String, Pos2)], name: &str) -> Option<Pos2> {
    c.iter().find(|(r, l, _, _)| *r == Role::Button && l == name).map(|(_, _, _, p)| *p)
}

/// The Fill section's controls, between its + and the Stroke section's.
fn fill_section(c: &[(Role, String, String, Pos2)]) -> Vec<(Role, String, String, Pos2)> {
    let (top, bottom) = (button(c, "Add fill").expect("Add fill"), button(c, "Add stroke").expect("Add stroke"));
    c.iter().filter(|(_, _, _, p)| p.y > top.y + 2.0 && p.y < bottom.y - 2.0).cloned().collect()
}

/// The rows of the section: the distinct heights of its controls' centres.
fn rows(section: &[(Role, String, String, Pos2)]) -> usize {
    let mut ys: Vec<f32> = section.iter().map(|(_, _, _, p)| p.y).collect();
    ys.sort_by(f32::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 8.0);
    ys.len()
}

#[test]
fn a_styled_fill_is_one_row_without_a_hex_field() {
    let (mut u, r) = styled_rect();
    let fill = fill_section(&controls(&mut u));
    assert_eq!(rows(&fill), 1, "the style and its colour share one row: {fill:?}");
    assert!(fill.iter().any(|(role, _, v, _)| *role == Role::ComboBox && v == "Brand/primary"), "the style's name shows: {fill:?}");
    assert!(!fill.iter().any(|(role, ..)| *role == Role::TextInput), "no hex field beside the style: {fill:?}");
    // Detaching keeps the colour as the layer's own paint, with its hex row.
    let detach = button(&fill, "Detach style").expect("a Detach style button");
    u.button(detach, true);
    u.button(detach, false);
    assert!(u.app.session.doc().unwrap().node(r).unwrap().styles.fill.is_none(), "the style is detached");
    let fill = fill_section(&controls(&mut u));
    assert!(fill.iter().any(|(role, ..)| *role == Role::TextInput), "the paint's own hex field is back: {fill:?}");
    assert!(!fill.iter().any(|(role, _, v, _)| *role == Role::ComboBox && v == "Brand/primary"));
}
