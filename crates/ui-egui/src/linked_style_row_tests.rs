//! A Fill linked to a colour style shows the style's name in its paint rows, where a paint's hex
//! value is, instead of a row of its own above them (#3624). The rows keep their actions (copy,
//! visibility, remove) without the style being detached, and each paint of the style has its row.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;

/// A selected rectangle whose fill is linked to the colour style "Brand/primary" of `paints`.
fn styled_rect(paints: Value) -> (Ui, NodeId) {
    let mut s = Session::new();
    let r = NodeId(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap());
    s.execute("style.create", &json!({"type": "paint", "name": "Brand/primary", "value": paints})).unwrap();
    s.execute("style.apply", &json!({"ids": [r], "style": "Brand/primary", "target": "fill"})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, r)
}

type Control = (Role, String, String, Pos2);

/// The accessible controls after a frame: role, label, value and centre.
fn controls(u: &mut Ui) -> Vec<Control> {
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

/// Where the controls named `name` are.
fn buttons(c: &[Control], name: &str) -> Vec<Pos2> {
    c.iter().filter(|(_, l, _, _)| l == name).map(|(_, _, _, p)| *p).collect()
}

/// The Fill section's controls, between its + and the Stroke section's.
fn fill_section(c: &[Control]) -> Vec<Control> {
    let (top, bottom) = (buttons(c, "Add fill")[0], buttons(c, "Add stroke")[0]);
    c.iter().filter(|(_, _, _, p)| p.y > top.y + 2.0 && p.y < bottom.y - 2.0).cloned().collect()
}

/// The rows of the section: the distinct heights of its controls' centres.
fn rows(section: &[Control]) -> usize {
    let mut ys: Vec<f32> = section.iter().map(|(_, _, _, p)| p.y).collect();
    ys.sort_by(f32::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 8.0);
    ys.len()
}

/// The style's name in the section's rows, as their chips show it.
fn style_chips(section: &[Control]) -> Vec<Pos2> {
    section.iter().filter(|(r, _, v, _)| *r == Role::ComboBox && v == "Brand/primary").map(|(_, _, _, p)| *p).collect()
}

fn click(u: &mut Ui, p: Pos2) {
    u.frame(vec![Event::PointerMoved(p)]);
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    u.frame(vec![]);
}

#[test]
fn a_styled_fill_is_one_row_with_the_styles_name_and_the_rows_actions() {
    let (mut u, r) = styled_rect(json!("#00FF00"));
    let fill = fill_section(&controls(&mut u));
    assert_eq!(rows(&fill), 1, "the style and its colour share one row: {fill:?}");
    assert_eq!(style_chips(&fill).len(), 1, "the style's name shows: {fill:?}");
    assert!(!fill.iter().any(|(role, ..)| *role == Role::TextInput), "no hex field beside the style: {fill:?}");
    for action in ["Toggle visibility", "Remove", "Hide from exports"] {
        assert_eq!(buttons(&fill, action).len(), 1, "the row keeps {action}: {fill:?}");
    }
    // Detach style shows with the pointer over the row, or the keyboard on the chip, so Tab reaches it.
    assert!(buttons(&fill, "Detach style").is_empty(), "the chip has the room while nothing is over it: {fill:?}");
    u.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("style_paint", true, 0usize))));
    assert_eq!(buttons(&fill_section(&controls(&mut u)), "Detach style").len(), 1, "the keyboard on the chip shows Detach style");
    u.ctx.memory_mut(|m| m.surrender_focus(egui::Id::unique(("style_paint", true, 0usize))));
    let chip = style_chips(&fill)[0];
    u.frame(vec![Event::PointerMoved(chip)]);
    // Detaching keeps the colour as the layer's own paint, with its hex field.
    let detach = buttons(&fill_section(&controls(&mut u)), "Detach style")[0];
    click(&mut u, detach);
    assert!(u.app.session.doc().unwrap().node(r).unwrap().styles.fill.is_none(), "the style is detached");
    let fill = fill_section(&controls(&mut u));
    assert!(fill.iter().any(|(role, ..)| *role == Role::TextInput), "the paint's own hex field is back: {fill:?}");
    assert!(style_chips(&fill).is_empty());
}

#[test]
fn a_styled_fill_row_copies_its_paint_and_keeps_the_style() {
    let (mut u, r) = styled_rect(json!("#00FF00"));
    let at = style_chips(&fill_section(&controls(&mut u)))[0];
    // The row's background, in the panel's left margin where no control is.
    let panel = u.app.ui.right_panel_rect.expect("the Design panel is open");
    click(&mut u, pos2(panel.min.x + 6.0, at.y));
    u.frame(vec![Event::Copy]);
    let (fills, paint) = u.app.session.clipboard.paint.clone().expect("the fill is on the clipboard");
    let n = u.app.session.doc().unwrap().node(r).unwrap().clone();
    assert!(fills && paint == n.fills[0], "the styled paint was copied");
    assert!(n.styles.fill.is_some(), "copying leaves the style linked");
}

#[test]
fn each_paint_of_a_styled_fill_has_its_row() {
    let (mut u, _) = styled_rect(json!([{"type": "solid", "color": "#00FF00"}, {"type": "solid", "color": "#0000FF"}]));
    let fill = fill_section(&controls(&mut u));
    assert_eq!(rows(&fill), 2, "a row for each paint, none for the style alone: {fill:?}");
    assert_eq!(style_chips(&fill).len(), 2, "each row names the style: {fill:?}");
    let swatches = fill.iter().filter(|(r, l, _, _)| *r == Role::ColorWell && l == "Edit colour").count();
    assert_eq!(swatches, 2, "each paint's swatch opens its colour: {fill:?}");
    assert_eq!(buttons(&fill, "Remove").len(), 2);
}

#[test]
fn a_variable_picked_from_a_rows_chip_binds_that_paint_only() {
    let (mut u, r) = styled_rect(json!([{"type": "solid", "color": "#00FF00"}, {"type": "solid", "color": "#0000FF"}]));
    u.app.run("variable.createCollection", json!({"name": "Theme"}));
    u.app.run("variable.create", json!({"collection": "Theme", "name": "brand", "type": "color", "value": "#FF0000"}));
    // The top paint's row (index 1) comes first, above the first paint's (index 0).
    let mut chips = style_chips(&fill_section(&controls(&mut u)));
    chips.sort_by(|a, b| a.y.total_cmp(&b.y));
    click(&mut u, chips[0]);
    assert!(u.app.ui.style_picker.is_some(), "the chip opens the style picker");
    let row = controls(&mut u).into_iter().find(|(role, l, _, _)| *role == Role::RadioButton && l == "brand").expect("the variable's row");
    click(&mut u, row.3);
    let n = u.app.session.doc().unwrap().node(r).unwrap().clone();
    let bound = |i| figcraft_engine::cmd::lists::paint_binding_key(&n, true, i).and_then(|k| n.bound.get(k)).is_some();
    assert!(bound(1), "the row's paint is bound: {:?}", n.bound);
    assert!(!bound(0), "the first paint is left alone: {:?}", n.bound);
}

/// A selected text "Hello" with the colour style "Brand/primary" linked to its fill and, with
/// `variable`, the colour variable "brand" bound to it as well, whose characters were all
/// coloured red while editing, as the selected text's Fill row does it: they have a fill of their
/// own. Returns the text as it is then and the red's hex code.
fn overridden_text(variable: bool) -> (Ui, figcraft_doc::Node, String) {
    let mut s = Session::new();
    let t = NodeId(s.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    s.execute("style.create", &json!({"type": "paint", "name": "Brand/primary", "value": "#00FF00"})).unwrap();
    s.execute("style.apply", &json!({"ids": [t], "style": "Brand/primary", "target": "fill"})).unwrap();
    if variable {
        s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
        let v = s.execute("variable.create", &json!({"collection": "Theme", "name": "brand", "type": "color", "value": "#0000FF"})).unwrap();
        let v = v["id"].as_str().unwrap().to_string();
        s.doc_mut().unwrap().get_mut(t).unwrap().bound.insert("fill".into(), v);
    }
    s.execute("text.edit.begin", &json!({"id": t})).unwrap();
    s.execute("text.style", &json!({"id": t, "start": 0, "end": 5, "textFills": [{"type": "solid", "color": "#FF0000"}]})).unwrap();
    s.execute("text.edit.end", &json!({})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let n = s.doc().unwrap().node(t).unwrap().clone();
    let red = figcraft_color::Color::from_hex("#FF0000").unwrap().to_hex();
    let shown = figcraft_engine::cmd::lists::character_fills(&n).and_then(|f| f.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()));
    assert_eq!(shown.as_deref(), Some(red.as_str()), "the setup: the characters show red");
    let u = Ui::new(s);
    u.ctx.enable_accesskit();
    (u, n, red)
}

#[test]
fn a_text_whose_characters_have_their_own_fill_shows_that_fill() {
    let (mut u, n, red) = overridden_text(false);
    assert!(n.styles.fill.is_some(), "the setup: the layer keeps its style");
    let fill = fill_section(&controls(&mut u));
    assert!(style_chips(&fill).is_empty(), "the characters' red is not shown as the style's: {fill:?}");
    assert!(fill.iter().any(|(role, _, v, _)| *role == Role::TextInput && *v == red), "the red shows as its hex: {fill:?}");
    assert!(!buttons(&fill, "Detach style").is_empty(), "the style stays in reach on a row of its own: {fill:?}");
}

#[test]
fn a_text_whose_characters_have_their_own_fill_does_not_show_the_layers_variable() {
    let (mut u, n, red) = overridden_text(true);
    assert!(n.bound.contains_key("fill"), "the setup: the layer keeps its variable: {:?}", n.bound);
    let fill = fill_section(&controls(&mut u));
    assert!(!fill.iter().any(|(role, _, v, _)| *role == Role::ComboBox && v == "brand"), "the red is not shown as the variable's: {fill:?}");
    assert!(fill.iter().any(|(role, _, v, _)| *role == Role::TextInput && *v == red), "the red shows as its hex: {fill:?}");
}

/// A selected image layer of two image fills, both from the colour style "Brand/primary".
fn styled_images() -> (Ui, NodeId) {
    let (mut u, layer, _) = crate::crop_image_tests::setup();
    let doc = u.app.session.doc_mut().unwrap();
    let n = doc.get_mut(layer).unwrap();
    let first = n.fills[0].clone();
    n.fills.push(first);
    u.app.run("style.create", json!({"type": "paint", "name": "Brand/primary", "from": layer.0}));
    u.app.run("style.apply", json!({"ids": [layer], "style": "Brand/primary", "target": "fill"}));
    assert!(u.app.session.doc().unwrap().node(layer).unwrap().styles.fill.is_some(), "the setup: the images' style is linked");
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, layer)
}

/// The width of the chip naming the style at `at`.
fn chip_width(u: &mut Ui, at: Pos2) -> f64 {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let chip = nodes.iter().map(|(_, n)| n).find(|n| {
        n.role() == Role::ComboBox && n.value() == Some("Brand/primary") && n.bounds().is_some_and(|b| (b.y0..b.y1).contains(&f64::from(at.y)))
    });
    chip.and_then(|n| n.bounds()).map_or(0.0, |b| b.x1 - b.x0)
}

#[test]
fn a_styled_image_row_keeps_its_name_and_crops_its_own_image() {
    let (mut u, layer) = styled_images();
    let fill = fill_section(&controls(&mut u));
    let mut chips = style_chips(&fill);
    chips.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(chips.len(), 2, "a row for each image: {fill:?}");
    // The lower row is the first image's (index 0); the top one is what the layer crops by default.
    let lower = chips[1];
    let before = chip_width(&mut u, lower);
    u.frame(vec![Event::PointerMoved(lower)]);
    assert!(chip_width(&mut u, lower) >= before, "the pointer over the row leaves the name its room");
    let fill = fill_section(&controls(&mut u));
    assert!(buttons(&fill, "Detach style").is_empty(), "Detach style is in the row's menu, not beside Crop: {fill:?}");
    let crop = buttons(&fill, "Crop image").into_iter().find(|p| (p.y - lower.y).abs() < 8.0).expect("the row's Crop image button");
    click(&mut u, crop);
    assert_eq!(u.app.ui.crop, Some((layer, 0)), "the row's own image is cropped");
}

#[test]
fn a_texts_characters_image_fill_keeps_crop_and_alt_text() {
    let (mut u, image, _) = crate::crop_image_tests::setup();
    let r = u.app.run("text.create", json!({"text": "Hello", "x": 0, "y": 200})).expect("a text");
    let t = NodeId(r["id"].as_u64().unwrap());
    // Every character shares an image fill of its own (with its alt text); the layer's fill is
    // the default solid one.
    let doc = u.app.session.doc_mut().unwrap();
    let mut paint = doc.node(image).unwrap().fills[0].clone();
    if let figcraft_color::PaintKind::Image(img) = &mut paint.kind {
        img.alt = "Sky".into();
    }
    if let figcraft_doc::NodeKind::Text(td) = &mut doc.get_mut(t).unwrap().kind {
        td.style.fills = Some(vec![paint]);
    }
    u.app.run("select.set", json!({"ids": [t]}));
    u.ctx.enable_accesskit();
    let fill = fill_section(&controls(&mut u));
    let alt = fill.iter().find(|(role, l, _, _)| *role == Role::TextInput && l == "Alt text");
    assert_eq!(alt.map(|(_, _, v, _)| v.as_str()), Some("Sky"), "the characters' image's alt text: {fill:?}");
    let crop = buttons(&fill, "Crop image").first().copied().expect("the image's Crop image button");
    click(&mut u, crop);
    assert_eq!(u.app.ui.crop, Some((t, 0)), "the text's image is cropped");
}
