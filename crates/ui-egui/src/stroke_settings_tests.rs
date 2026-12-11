//! The stroke's advanced settings popover, off the stroke row's dots button: it opens and toggles
//! on a real press and release, it stays open for a selection whose stroke settings differ, and
//! Escape in one of its fields ends that edit before it closes the popover.

use egui::{Event, Key};
use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::live_tests::Harness;

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap_or_default())
}

/// A press and release of Escape (a second press with no release between reads as a key repeat).
fn escape() -> Vec<Event> {
    let key = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    vec![key(true), key(false)]
}

#[test]
fn the_stroke_rows_dots_button_opens_the_advanced_stroke_settings() {
    let (mut h, _) = Harness::new();
    let rect = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [rect]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [rect]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "the dots button opens the advanced stroke settings");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_none(), "the button toggles them shut");
}

#[test]
fn the_stroke_settings_open_from_the_button_when_the_layers_settings_differ() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    let b = id(h.app.session.execute("shape.rectangle", &json!({"x": 100, "y": 0, "width": 40, "height": 40})).unwrap());
    // The same stroke on both (one row, so the dots button is there), different settings.
    h.app.session.execute("stroke.add", &json!({"ids": [a, b]})).unwrap();
    h.app.session.execute("node.set", &json!({"ids": [a], "props": {"strokeWeight": 3}})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "mixed stroke settings keep the popover open");
    // Only the weight differs: the rows of the settings both share show them, not "Mixed".
    let drawn = texts(&h.frames(1));
    for shared in ["Solid", "Miter"] {
        assert!(drawn.iter().any(|(t, _)| t == shared), "{shared} shows though the weights differ");
    }
}

#[test]
fn escape_in_a_popover_field_ends_the_edit_and_leaves_the_popover_open() {
    let (mut h, _) = Harness::new();
    let rect = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [rect]})).unwrap();
    // Dashed, so the popover has its dash and gap number fields.
    h.app.session.execute("node.set", &json!({"ids": [rect], "props": {"dashes": [4.0, 4.0]}})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [rect]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(3);
    let dash = h.ctx.read_response(egui::Id::unique("stroke_dash").with("field")).expect("the dash field is drawn");
    h.click(dash.rect.center());
    h.frames(2);
    // The first Escape ends the field's edit only.
    h.frame(escape());
    h.frames(1);
    assert!(h.app.ui.stroke_settings.is_some(), "Escape in a field leaves the popover open");
    // The second has nothing left to close but the popover.
    h.frame(escape());
    assert!(h.app.ui.stroke_settings.is_none(), "Escape then closes the popover");
}

/// Opens the advanced stroke settings on a new rectangle whose stroke has dash pattern `dashes`.
fn dashed(dashes: &[f64]) -> (Harness, figcraft_doc::NodeId) {
    let (mut h, _) = Harness::new();
    let rect = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [rect]})).unwrap();
    h.app.session.execute("node.set", &json!({"ids": [rect], "props": {"dashes": dashes}})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [rect]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(3);
    (h, rect)
}

/// Types `text` into the number field `field` of the open stroke settings and commits it.
fn type_into(h: &mut Harness, field: &str, text: &str) {
    let r = h.ctx.read_response(egui::Id::unique(field).with("field")).expect("the field is drawn");
    h.click(r.rect.center());
    h.frames(2);
    let key = |pressed| Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    h.frame(vec![key(true), key(false)]);
    h.frame(vec![Event::Text(text.into())]);
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    h.frame(vec![enter(true), enter(false)]);
    h.frames(2);
}

fn dashes_of(h: &Harness, rect: figcraft_doc::NodeId) -> Vec<f64> {
    h.app.session.doc().unwrap().node(rect).unwrap().stroke.dashes.clone()
}

#[test]
fn dash_and_gap_are_linked_by_default_and_edit_together() {
    let (mut h, rect) = dashed(&[4.0, 4.0]);
    type_into(&mut h, "stroke_dash", "10");
    assert_eq!(dashes_of(&h, rect), vec![10.0, 10.0], "the gap follows the dash");
    type_into(&mut h, "stroke_gap", "6");
    assert_eq!(dashes_of(&h, rect), vec![6.0, 6.0], "the dash follows the gap");
}

#[test]
fn the_link_button_unlinks_dash_and_gap() {
    let (mut h, rect) = dashed(&[4.0, 4.0]);
    let dash = h.ctx.read_response(egui::Id::unique("stroke_dash").with("field")).expect("the dash field is drawn").rect;
    let gap = h.ctx.read_response(egui::Id::unique("stroke_gap").with("field")).expect("the gap field is drawn").rect;
    // The link sits right of the two fields, between their rows.
    h.click(egui::pos2(dash.max.x + 8.0 + 12.0, (dash.center().y + gap.center().y) / 2.0));
    h.frames(2);
    type_into(&mut h, "stroke_dash", "10");
    assert_eq!(dashes_of(&h, rect), vec![10.0, 4.0], "unlinked, only the dash changes");
}

#[test]
fn a_dash_and_gap_that_differ_start_unlinked() {
    let (mut h, rect) = dashed(&[10.0, 5.0]);
    type_into(&mut h, "stroke_gap", "3");
    assert_eq!(dashes_of(&h, rect), vec![10.0, 3.0], "the dash keeps its length");
}

/// Clicks the link between the Dash and Gap fields of the open stroke settings.
fn click_link(h: &mut Harness) {
    let dash = h.ctx.read_response(egui::Id::unique("stroke_dash").with("field")).expect("the dash field is drawn").rect;
    let gap = h.ctx.read_response(egui::Id::unique("stroke_gap").with("field")).expect("the gap field is drawn").rect;
    h.click(egui::pos2(dash.max.x + 8.0 + 12.0, (dash.center().y + gap.center().y) / 2.0));
    h.frames(2);
}

/// Adds a rectangle dashed `dashes` to the current document, selects it and opens its stroke settings.
fn select_dashed(h: &mut Harness, dashes: &[f64]) -> figcraft_doc::NodeId {
    let rect = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    h.app.session.execute("node.set", &json!({"ids": [rect], "props": {"strokes": ["#000000"], "dashes": dashes}})).unwrap();
    reselect(h, rect);
    rect
}

/// Selects `rect` and opens its stroke settings.
fn reselect(h: &mut Harness, rect: figcraft_doc::NodeId) {
    h.app.session.execute("select.set", &json!({"ids": [rect]})).unwrap();
    h.frames(2);
    h.app.ui.stroke_settings = crate::right::open_stroke_settings(&h.app);
    h.frames(3);
}

#[test]
fn the_link_holds_for_the_same_layers_selected_in_another_order() {
    let (mut h, a) = dashed(&[4.0, 4.0]);
    let b = select_dashed(&mut h, &[4.0, 4.0]);
    let select = |h: &mut Harness, ids: [figcraft_doc::NodeId; 2]| {
        h.app.session.execute("select.set", &json!({"ids": ids})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection(), ids.to_vec(), "the selection keeps its order");
        h.app.ui.stroke_settings = crate::right::open_stroke_settings(&h.app);
        h.frames(3);
    };
    select(&mut h, [a, b]);
    click_link(&mut h);
    select(&mut h, [b, a]);
    type_into(&mut h, "stroke_dash", "10");
    assert_eq!(dashes_of(&h, a), vec![10.0, 4.0], "still unlinked");
    assert_eq!(dashes_of(&h, b), vec![10.0, 4.0], "still unlinked");
}

#[test]
fn the_link_belongs_to_its_document_and_selection() {
    let (mut h, a) = dashed(&[4.0, 4.0]);
    let first = h.app.session.ds().unwrap().uid;
    click_link(&mut h);
    // Another layer's choice doesn't replace this one's.
    let b = select_dashed(&mut h, &[10.0, 5.0]);
    click_link(&mut h);
    type_into(&mut h, "stroke_dash", "8");
    assert_eq!(dashes_of(&h, b), vec![8.0, 8.0], "linked by its button");
    // A new document's layer with the same id starts linked.
    h.app.session.execute("file.new", &json!({"name": "Other"})).unwrap();
    let other = (0..10).map(|_| select_dashed(&mut h, &[4.0, 4.0])).find(|r| r.0 >= a.0).unwrap();
    assert_eq!(other, a, "node ids repeat across documents");
    type_into(&mut h, "stroke_dash", "10");
    assert_eq!(dashes_of(&h, other), vec![10.0, 10.0], "linked by default in the other document");
    // Back in the first document, the layer unlinked there still is.
    let index = h.app.session.docs.iter().position(|d| d.uid == first).unwrap();
    h.app.session.execute("doc.switch", &json!({"index": index})).unwrap();
    reselect(&mut h, a);
    type_into(&mut h, "stroke_dash", "10");
    assert_eq!(dashes_of(&h, a), vec![10.0, 4.0], "still unlinked");
}

#[test]
fn the_width_profile_dropdown_shows_its_shape_with_nothing_drawn_over_it() {
    let (mut h, _) = Harness::new();
    let rect = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [rect]})).unwrap();
    // The longest preset name: it used to run under the shape drawn on top of it.
    h.app.session.execute("stroke.widthProfile", &json!({"ids": [rect], "preset": "taper"})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [rect]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "the settings are open");
    let shapes = h.frames(1);
    // The profile's shape is the popover's only mesh no taller than a row's text and wider than an icon.
    let previews: Vec<egui::Rect> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Mesh(m) => Some(m.calc_bounds()),
            _ => None,
        })
        .filter(|b| b.height() <= 12.0 && b.width() > 24.0)
        .collect();
    let [preview] = previews.as_slice() else { panic!("one width profile preview is drawn, got {previews:?}") };
    assert!(preview.width() >= 50.0, "the shape has the dropdown's label area to itself: {preview:?}");
    for s in &shapes {
        if let egui::Shape::Text(t) = s {
            assert!(!t.visual_bounding_rect().intersects(*preview), "{:?} is drawn over the width profile's shape", t.galley.text());
        }
    }
}

#[test]
fn the_stroke_settings_close_when_the_new_selection_has_mixed_stroke_lists() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    let b = id(h.app.session.execute("shape.rectangle", &json!({"x": 100, "y": 0, "width": 40, "height": 40})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "the settings are open");
    // One layer stroked, one not: the stroke lists differ, so the Stroke section has no row.
    h.app.session.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    h.frames(3);
    assert!(h.app.ui.stroke_settings.is_none(), "the settings close with the stroke row");
}

#[test]
fn the_stroke_settings_close_when_the_panel_leaves_the_design_tab() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "the settings are open");
    h.app.ui.right_tab = crate::RightTab::Prototype;
    h.frames(3);
    assert!(h.app.ui.stroke_settings.is_none(), "the settings close with the Design panel");
    h.app.ui.right_tab = crate::RightTab::Design;
    h.frames(3);
    assert!(h.app.ui.stroke_settings.is_none(), "returning to Design doesn't reopen them");
}

#[test]
fn the_stroke_settings_stay_open_in_the_motion_inspector_which_draws_the_stroke_row_too() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "the settings are open");
    // Motion mode puts its inspector in the right panel; its Stroke rows are the Design panel's.
    h.app.ui.motion_open = true;
    h.frames(3);
    assert!(h.app.ui.stroke_settings_button.is_some(), "the inspector draws the dots button");
    assert!(h.app.ui.stroke_settings.is_some(), "the settings stay open with the row they open from");
}

#[test]
fn escape_closes_the_stroke_settings_and_keeps_the_selection() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "the settings are open");
    h.frame(escape());
    h.frames(1);
    assert!(h.app.ui.stroke_settings.is_none(), "Escape closes the settings");
    assert_eq!(h.app.session.selection(), vec![a], "Escape keeps the selection");
}

/// The texts the frame drew, with where they were drawn.
fn texts(shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
    shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.visual_bounding_rect())),
            _ => None,
        })
        .collect()
}

#[test]
fn the_width_profile_shows_on_both_tabs() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    let basic = texts(&h.frames(1));
    let count = |all: &[(String, egui::Rect)], s: &str| all.iter().filter(|(t, _)| t == s).count();
    assert_eq!(count(&basic, "Width profile"), 1, "Basic shows the width profile");
    assert_eq!(count(&basic, "Join"), 1, "Basic shows the join");
    let (_, tab) = basic.iter().find(|(t, _)| t == "Brush").cloned().expect("the Brush tab");
    h.click(tab.center());
    h.frames(2);
    let brush = texts(&h.frames(1));
    assert_eq!(count(&brush, "Width profile"), 1, "Brush shows the width profile too");
    assert_eq!(count(&brush, "Brush"), 2, "the Brush tab and its brush row");
    assert_eq!(count(&brush, "Join"), 0, "the join is Basic's");
}

/// Rectangles with a stroke each, selected, with the stroke settings open on their Dynamic tab.
fn dynamic_tab(dynamics: &[Value]) -> (Harness, Vec<NodeId>) {
    let (mut h, _) = Harness::new();
    let ids: Vec<NodeId> = dynamics
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 60 * i, "y": 0, "width": 40, "height": 40})).unwrap());
            h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
            h.app.session.execute("node.set", &json!({"id": a, "props": {"dynamicStroke": d}})).unwrap();
            a
        })
        .collect();
    h.app.session.execute("select.set", &json!({"ids": ids})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    let basic = texts(&h.frames(1));
    let (_, tab) = basic.iter().find(|(t, _)| t == "Dynamic").cloned().expect("the Dynamic tab");
    h.click(tab.center());
    h.frames(2);
    (h, ids)
}

/// Types `typed` into the Dynamic tab's field `field` and presses Enter.
fn type_dynamic(h: &mut Harness, field: &str, typed: &str) {
    let f = h.ctx.read_response(egui::Id::unique(field).with("field")).expect("the field is drawn");
    h.click(f.rect.center());
    h.frames(1);
    h.frame(vec![Event::Text(typed.into())]);
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    h.frame(vec![enter(true), enter(false)]);
    h.frames(2);
}

fn dynamic_of(h: &Harness, a: NodeId) -> Option<figcraft_doc::DynamicStroke> {
    h.app.session.doc().unwrap().node(a).unwrap().stroke.dynamic.as_deref().copied()
}

#[test]
fn the_dynamic_tab_sets_the_wobble_and_a_wiggle_of_zero_ends_it() {
    let (mut h, ids) = dynamic_tab(&[Value::Null]);
    let drawn = texts(&h.frames(1));
    for row in ["Frequency", "Wiggle", "Smoothing"] {
        assert!(drawn.iter().any(|(t, _)| t == row), "the Dynamic tab shows {row}");
    }
    assert!(!drawn.iter().any(|(t, _)| t == "Join"), "the join is Basic's");
    assert_eq!(dynamic_of(&h, ids[0]), None, "a plain stroke until a value is typed");
    // Typing a wiggle wobbles the stroke; a wiggle of 0 makes it plain again.
    for (typed, on) in ["6", "0"].into_iter().zip([true, false]) {
        type_dynamic(&mut h, "dynamic_wiggle", typed);
        assert_eq!(dynamic_of(&h, ids[0]).map(|d| d.wiggle), on.then_some(6.0), "typed {typed}");
    }
}

#[test]
fn a_dynamic_setting_typed_for_layers_that_differ_keeps_their_other_settings() {
    let (mut h, ids) =
        dynamic_tab(&[json!({"frequency": 5, "wiggle": 3, "smoothing": 0.2}), json!({"frequency": 20, "wiggle": 6, "smoothing": 0.2})]);
    type_dynamic(&mut h, "dynamic_frequency", "12");
    let set: Vec<_> = ids.iter().map(|a| dynamic_of(&h, *a).map(|d| (d.frequency, d.wiggle, d.smoothing))).collect();
    assert_eq!(set, [Some((12.0, 3.0, 0.2)), Some((12.0, 6.0, 0.2))]);
}

#[test]
fn the_brush_rows_direction_button_reverses_the_brush() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(2);
    let (_, tab) = texts(&h.frames(1)).into_iter().find(|(t, _)| t == "Brush").expect("the Brush tab");
    h.click(tab.center());
    h.frames(2);
    // Without a brush the dropdown reads "None"; the direction button ends the row's control.
    let shown = texts(&h.frames(1));
    let (_, row) = shown.iter().filter(|(t, _)| t == "Brush").nth(1).cloned().expect("the brush row");
    let (_, none) = shown.iter().find(|(t, r)| t == "None" && (r.center().y - row.center().y).abs() < 6.0).cloned().expect("the brush dropdown");
    let flip = egui::pos2(none.min.x - 8.0 + crate::widgets::SETTING_CONTROL - 12.0, none.center().y);
    let reversed = |h: &Harness| h.app.session.doc().unwrap().node(a).and_then(|n| n.stroke.brush.as_ref()).map(|b| b.reversed);
    h.click(flip);
    h.frames(2);
    assert_eq!(reversed(&h), None, "without a brush there is nothing to reverse");
    h.app.session.execute("stroke.brush", &json!({"ids": [a], "preset": "ink"})).unwrap();
    h.frames(2);
    h.click(flip);
    h.frames(2);
    assert_eq!(reversed(&h), Some(true), "the button reverses the brush");
    assert_eq!(h.app.session.doc().unwrap().node(a).and_then(|n| n.stroke.brush.as_ref()).map(|b| &*b.preset), Some("ink"), "and keeps it");
    h.click(flip);
    h.frames(2);
    assert_eq!(reversed(&h), Some(false), "a second press runs it forward again");
}

#[test]
fn a_press_on_the_popovers_labels_reaches_nothing_under_it() {
    let (mut h, _) = Harness::new();
    let a = id(h.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    h.app.session.execute("stroke.add", &json!({"ids": [a]})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.stroke_settings_button.expect("the stroke row shows its advanced settings button");
    h.click(btn.center());
    h.frames(3);
    let pop = h.app.ui.stroke_settings.as_ref().expect("the settings are open").pop.rect;
    // A row label's place, over the canvas: no control there.
    h.click(egui::pos2(pop.min.x + 20.0, pop.max.y - 20.0));
    h.frames(2);
    assert!(h.app.ui.stroke_settings.is_some(), "a press inside keeps the popover open");
    assert_eq!(h.app.session.selection(), vec![a], "the canvas under it doesn't take the press");
}
