//! The Fill row of a character range selected in a text: its opacity field sets the range's first
//! paint's opacity (`text.style {textFills}`), keeping the paint's colour, blend, visibility and
//! export setting and the rest of the text's fills. Each edit is an undo step of its own while the
//! text is edited, and the field shows Mixed while the range's first paints differ, taking edits
//! relative to each part's own opacity.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, pos2};
use figcraft_color::{BlendMode, Paint};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// "Hello world", "Hello" red under Multiply and kept out of exports, " world" the layer's own
/// fill; characters `start..end` selected in its editing session.
fn edited_text(start: usize, end: usize) -> (Ui, NodeId) {
    let mut s = Session::new();
    let t = NodeId(s.execute("text.create", &json!({"text": "Hello world", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    let red = json!({"type": "solid", "color": "#FF0000", "blend": "multiply", "showInExport": false});
    s.execute("text.style", &json!({"id": t, "start": 0, "end": 5, "textFills": [red]})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    figcraft_engine::textedit::begin(&mut s, t, Some(start), false).unwrap();
    s.ds_mut().unwrap().text_edit.as_mut().unwrap().caret = end;
    ui_of(s)
}

fn ui_of(s: Session) -> (Ui, NodeId) {
    let t = s.ds().unwrap().text_edit.as_ref().unwrap().id;
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, t)
}

/// The first paint character `i` of text `t` paints with.
fn paint_at(u: &Ui, t: NodeId, i: usize) -> Paint {
    crate::colorpicker::range_fills(u.app.session.doc().unwrap(), t, i).unwrap().remove(0)
}

/// Find a control on the same row as the Fill swatch. The layer has its own Opacity field above it.
fn fill_row_control(u: &mut Ui, name: &str) -> (Pos2, egui::accesskit::Node) {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let centre = |n: &egui::accesskit::Node| n.bounds().map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    let swatch = nodes.iter().find_map(|(_, n)| (n.label() == Some("Edit colour")).then(|| centre(n)).flatten()).expect("the Fill swatch");
    nodes
        .into_iter()
        .map(|(_, n)| n)
        .filter(|n| n.label() == Some(name))
        .find_map(|n| centre(&n).filter(|p| (p.y - swatch.y).abs() < 4.0).map(|p| (p, n)))
        .unwrap_or_else(|| panic!("no {name:?} on the Fill row"))
}

fn range_opacity(u: &mut Ui) -> (Pos2, String) {
    let (p, n) = fill_row_control(u, "Opacity");
    assert_eq!(n.role(), Role::SpinButton);
    (p, n.value().unwrap_or_default().to_string())
}

#[test]
fn caret_shows_the_fill_of_its_run_and_an_edit_stays_in_that_run() {
    let (mut u, t) = edited_text(2, 2);
    assert_eq!(fill_row_control(&mut u, "Edit colour").1.value(), Some("FF0000"));
    let other = paint_at(&u, t, 5);
    type_opacity(&mut u, "50");
    assert_eq!(paint_at(&u, t, 0).opacity, 0.5);
    assert_eq!(paint_at(&u, t, 4).opacity, 0.5);
    assert_eq!(paint_at(&u, t, 5), other);
    figcraft_engine::textedit::set_caret(&mut u.app.session, 6, false).unwrap();
    assert_eq!(range_opacity(&mut u).1, "100%");
}

fn open_caret_picker(u: &mut Ui, t: NodeId) {
    let (p, _) = fill_row_control(u, "Edit colour");
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(crate::colorpicker::PickerTarget::TextRange { id: t, start: 0, end: 5 }));
}

#[test]
fn caret_picker_recolours_only_the_first_fill_of_its_run() {
    let (mut u, t) = edited_text(2, 2);
    let fills = [Paint::solid(figcraft_color::Color::BLACK), paint_at(&u, t, 2)];
    u.app.session.execute("text.style", &json!({"id": t, "start": 0, "end": 11, "textFills": fills})).unwrap();
    u.app.session.execute("text.style", &json!({"id": t, "start": 0, "end": 5, "fontSize": 64})).unwrap();
    open_caret_picker(&mut u, t);
    let picked = figcraft_color::Color::WHITE;
    u.app.session.tool.picked = Some(picked);
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(crate::colorpicker::range_fills(doc, t, 0).unwrap(), [Paint::solid(picked), fills[1].clone()]);
    assert_eq!(crate::colorpicker::range_fills(doc, t, 5).unwrap(), fills);
}

#[test]
fn empty_caret_picker_adds_a_fill_only_when_a_colour_is_chosen() {
    let (mut u, t) = edited_text(2, 2);
    u.app.session.execute("text.style", &json!({"id": t, "start": 0, "end": 5, "textFills": []})).unwrap();
    let other = paint_at(&u, t, 5);
    open_caret_picker(&mut u, t);
    assert!(crate::colorpicker::range_fills(u.app.session.doc().unwrap(), t, 0).unwrap().is_empty());
    u.app.session.tool.picked = Some(figcraft_color::Color::WHITE);
    u.frame(vec![]);
    assert_eq!(paint_at(&u, t, 0), Paint::solid(figcraft_color::Color::WHITE));
    assert_eq!(paint_at(&u, t, 5), other);
}

fn key(u: &mut Ui, key: Key, modifiers: Modifiers) {
    let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    u.frame_with(vec![event(true), event(false)], modifiers);
    u.frame(vec![]);
}

fn click_opacity(u: &mut Ui) {
    let (p, _) = range_opacity(u);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

fn type_opacity(u: &mut Ui, text: &str) {
    click_opacity(u);
    u.frame(vec![Event::Text(text.into())]);
    key(u, Key::Enter, Modifiers::NONE);
}

/// Drag the opacity field's scrub handle (the strip at its left edge) `dx` points; the opacity of
/// character `i` of `t` after each frame of the drag.
fn scrub_opacity(u: &mut Ui, t: NodeId, i: usize, dx: f32) -> Vec<f32> {
    let (centre, _) = range_opacity(u);
    let from = pos2(centre.x - 22.0, centre.y);
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from), press(true, from)]);
    let mut seen = Vec::new();
    for k in 1..=10 {
        u.frame(vec![Event::PointerMoved(pos2(from.x + dx * k as f32 / 10.0, from.y))]);
        seen.push(paint_at(u, t, i).opacity);
    }
    let to = pos2(from.x + dx, from.y);
    u.frame(vec![Event::PointerMoved(to), press(false, to)]);
    u.frame(vec![]);
    seen
}

#[test]
fn typing_an_opacity_sets_only_the_selected_characters_first_paint_in_one_undo_step() {
    let (mut u, t) = edited_text(1, 4);
    let before: Vec<Paint> = (0..11).map(|i| paint_at(&u, t, i)).collect();
    let steps = u.app.session.undo_depth().0;
    type_opacity(&mut u, "50");
    for (i, was) in before.iter().enumerate() {
        let now = paint_at(&u, t, i);
        if (1..4).contains(&i) {
            assert!((now.opacity - 0.5).abs() < 1e-6, "character {i} is half-transparent: {now:?}");
            assert_eq!(Paint { opacity: was.opacity, ..now.clone() }, *was, "character {i} keeps all but its opacity");
        } else {
            assert_eq!(now, *was, "character {i} outside the range is unchanged");
        }
    }
    assert_eq!(paint_at(&u, t, 1).blend, BlendMode::Multiply);
    assert!(!paint_at(&u, t, 1).show_in_export);
    assert_eq!(range_opacity(&mut u).1, "50%");
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "one undo step");
    let te = u.app.session.ds().unwrap().text_edit.clone().expect("the text is still edited");
    assert_eq!((te.anchor, te.caret), (1, 4), "with the characters still selected");
    figcraft_engine::textedit::end(&mut u.app.session).unwrap();
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "leaving the text adds no step");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    let after: Vec<Paint> = (0..11).map(|i| paint_at(&u, t, i)).collect();
    assert_eq!(after, before, "undo restores every character");
}

/// Typing, then two opacity edits in one editing session: the Undo shortcut takes back the
/// latest edit only, then the one before, then the typing.
#[test]
fn the_undo_shortcut_takes_back_the_latest_opacity_edit_and_keeps_the_typing() {
    let mut s = Session::new();
    let t = NodeId(s.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    figcraft_engine::textedit::begin(&mut s, t, Some(5), false).unwrap();
    figcraft_engine::textedit::insert(&mut s, "!").unwrap();
    let te = s.ds_mut().unwrap().text_edit.as_mut().unwrap();
    (te.anchor, te.caret) = (0, 5);
    let (mut u, t) = ui_of(s);
    let chars = |u: &Ui| u.app.session.doc().unwrap().node(t).unwrap().kind.text().unwrap().characters.clone();
    type_opacity(&mut u, "50");
    type_opacity(&mut u, "30");
    assert!((paint_at(&u, t, 0).opacity - 0.3).abs() < 1e-6);
    key(&mut u, Key::Z, Modifiers::COMMAND);
    assert!((paint_at(&u, t, 0).opacity - 0.5).abs() < 1e-6, "the latest edit only: {:?}", paint_at(&u, t, 0));
    assert_eq!(chars(&u), "Hello!", "the typing stays");
    key(&mut u, Key::Z, Modifiers::COMMAND);
    assert_eq!(paint_at(&u, t, 0).opacity, 1.0, "then the edit before");
    assert_eq!(chars(&u), "Hello!");
    key(&mut u, Key::Z, Modifiers::COMMAND);
    assert_eq!(chars(&u), "Hello", "then the typing");
}

#[test]
fn a_range_over_fills_that_differ_shows_mixed_and_a_typed_opacity_keeps_each_colour() {
    // "lo wo": red characters and characters with the layer's fill.
    let (mut u, t) = edited_text(3, 8);
    let (red, layer) = (paint_at(&u, t, 3), paint_at(&u, t, 6));
    assert_ne!(red, layer);
    // Both first paints are opaque: the field shows their shared value.
    assert_eq!(range_opacity(&mut u).1, "100%");
    u.app
        .session
        .execute("text.style", &json!({"id": t, "start": 0, "end": 5, "textFills": [{"type": "solid", "color": "#FF0000", "opacity": 0.25}]}))
        .unwrap();
    assert_ne!(range_opacity(&mut u).1, "100%", "first paints that differ show no single value");
    let red = paint_at(&u, t, 3);
    type_opacity(&mut u, "50");
    for (i, was) in [(3, &red), (4, &red), (6, &layer), (7, &layer)] {
        let now = paint_at(&u, t, i);
        assert!((now.opacity - 0.5).abs() < 1e-6, "character {i}: {now:?}");
        assert_eq!(now.kind, was.kind, "character {i} keeps its colour");
    }
    assert_eq!(paint_at(&u, t, 2), red, "before the range: unchanged");
    assert_eq!(paint_at(&u, t, 8), layer, "after the range: unchanged");
    assert_eq!(range_opacity(&mut u).1, "50%");
}

/// "lo wo" selected over first paints at 25% and 60%.
fn edited_mixed_opacity() -> (Ui, NodeId) {
    let (mut u, t) = edited_text(3, 8);
    for (start, end, opacity) in [(0, 5, 0.25), (5, 11, 0.6)] {
        let paint = json!({"type": "solid", "color": "#FF0000", "opacity": opacity});
        u.app.session.execute("text.style", &json!({"id": t, "start": start, "end": end, "textFills": [paint]})).unwrap();
    }
    // Those fills are a step of their own: editing starts again over them.
    figcraft_engine::textedit::end(&mut u.app.session).unwrap();
    figcraft_engine::textedit::begin(&mut u.app.session, t, Some(3), false).unwrap();
    u.app.session.ds_mut().unwrap().text_edit.as_mut().unwrap().caret = 8;
    (u, t)
}

#[test]
fn caret_run_opacity_drag_continues_past_the_neighbors_opacity() {
    let (mut u, t) = edited_mixed_opacity();
    figcraft_engine::textedit::set_caret(&mut u.app.session, 2, false).unwrap();
    let seen = scrub_opacity(&mut u, t, 3, 100.0);
    assert!(seen.contains(&0.6), "{seen:?}");
    assert_eq!(paint_at(&u, t, 4).opacity, 0.75);
    assert_eq!(paint_at(&u, t, 5).opacity, 0.6);
}

#[test]
fn a_mixed_opacity_steps_and_scrubs_each_part_from_its_own_value() {
    let (mut u, t) = edited_mixed_opacity();
    let opacities = |u: &Ui| (paint_at(u, t, 3).opacity, paint_at(u, t, 6).opacity);
    let (low, high) = opacities(&u);
    let steps = u.app.session.undo_depth().0;
    click_opacity(&mut u);
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    let (a, b) = opacities(&u);
    assert!(a > low && a < high && b > high && b < 1.0, "each steps up from its own: {low} {high} → {a} {b}");
    assert!(((a - low) - (b - high)).abs() < 1e-4, "by the same step");
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "one undo step");
    let (low, high) = opacities(&u);
    let seen = scrub_opacity(&mut u, t, 3, -40.0);
    let (a, b) = opacities(&u);
    assert!(seen.iter().any(|o| *o < low), "live: {seen:?}");
    assert!(a < low && b < high, "both move down: {low} {high} → {a} {b}");
    assert!(((low - a) - (high - b)).abs() < 1e-4, "by the same amount from where the drag began: {low} {high} → {a} {b}");
    assert_eq!(u.app.session.undo_depth().0, steps + 2, "the scrub is one more step");
    assert_eq!(paint_at(&u, t, 2).opacity, 0.25, "before the range: unchanged");
    assert_eq!(paint_at(&u, t, 8).opacity, 0.6, "after the range: unchanged");
}

#[test]
fn scrubbing_the_opacity_is_live_and_one_undo_step() {
    let (mut u, t) = edited_text(0, 5);
    let (before, rest) = (paint_at(&u, t, 0), paint_at(&u, t, 6));
    let steps = u.app.session.undo_depth().0;
    let seen = scrub_opacity(&mut u, t, 0, -60.0);
    let after = paint_at(&u, t, 0);
    assert!(seen.iter().any(|o| *o < before.opacity), "the range changes while the drag goes on: {seen:?}");
    assert!(after.opacity < before.opacity, "{after:?}");
    assert_eq!(after.kind, before.kind, "the colour stays");
    assert_eq!(paint_at(&u, t, 6), rest, "outside the range: unchanged");
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "one undo step");
    assert!(u.app.session.ds().unwrap().text_edit.is_some(), "the text is still edited");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(paint_at(&u, t, 0), before, "undo restores the range");
}

/// Variants edited together: what was typed in one variant's label before an opacity edit reaches
/// the other variant's label, and the typing and the edit are steps of their own.
#[test]
fn typing_before_an_opacity_edit_reaches_the_other_variants_in_a_step_of_its_own() {
    let mut s = Session::new();
    let id = |v: serde_json::Value| NodeId(v["id"].as_u64().unwrap());
    let mut variants = Vec::new();
    let mut labels = Vec::new();
    for (k, size) in ["S", "L"].into_iter().enumerate() {
        let f = id(s
            .execute("frame.create", &json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")}))
            .unwrap());
        labels.push(id(s.execute("text.create", &json!({"text": size, "x": 10, "y": 10, "parent": f, "props": {"name": "Label"}})).unwrap()));
        variants.push(id(s.execute("component.create", &json!({"ids": [f]})).unwrap()));
    }
    s.execute("component.combineVariants", &json!({"ids": variants})).unwrap();
    s.execute("component.multiEditVariants", &json!({"on": true})).unwrap();
    s.execute("select.set", &json!({"ids": [labels[0]]})).unwrap();
    figcraft_engine::textedit::begin(&mut s, labels[0], Some(1), false).unwrap();
    figcraft_engine::textedit::insert(&mut s, "!").unwrap();
    s.ds_mut().unwrap().text_edit.as_mut().unwrap().anchor = 0;
    let (mut u, t) = ui_of(s);
    let chars = |u: &Ui, id: NodeId| u.app.session.doc().unwrap().node(id).unwrap().kind.text().unwrap().characters.clone();
    // A text in a variant has more sections above its Fill: a screen tall enough to show it.
    u.screen.y = 1400.0;
    let steps = u.app.session.undo_depth().0;
    type_opacity(&mut u, "50");
    assert!((paint_at(&u, t, 0).opacity - 0.5).abs() < 1e-6, "{:?}", paint_at(&u, t, 0));
    assert_eq!(chars(&u, labels[1]), "S!", "the typing reached the other variant");
    assert_eq!(u.app.session.undo_depth().0, steps + 2, "the typing and the edit: a step each");
    key(&mut u, Key::Z, Modifiers::COMMAND);
    assert_eq!(paint_at(&u, t, 0).opacity, 1.0, "the edit is taken back");
    assert_eq!((chars(&u, t), chars(&u, labels[1])), ("S!".into(), "S!".into()), "the typing stays, in both");
    key(&mut u, Key::Z, Modifiers::COMMAND);
    assert_eq!((chars(&u, t), chars(&u, labels[1])), ("S".into(), "L".into()), "then the typing");
}

/// "50%" typed into the field draws only the selected glyphs half-transparent, in the canvas's
/// view while they are still selected and in a PNG export: over the white frame they are a
/// lighter blue, the others stay solid. Compared where a system font lays the text out (a machine
/// with none draws nothing there).
#[test]
fn fifty_percent_draws_only_the_selected_glyphs_half_transparent_on_the_canvas_and_in_a_png() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let f = NodeId(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 100})).unwrap()["id"].as_u64().unwrap());
    s.execute("node.set", &json!({"ids": [f], "props": {"fills": ["#FFFFFF"]}})).unwrap();
    let t = NodeId(s.execute("text.create", &json!({"text": "HHHHHH", "x": 10, "y": 10, "parent": f})).unwrap()["id"].as_u64().unwrap());
    s.execute("text.style", &json!({"id": t, "start": 0, "end": 6, "fontSize": 48, "textFills": ["#0000FF"]})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    figcraft_engine::textedit::begin(&mut s, t, Some(0), false).unwrap();
    s.ds_mut().unwrap().text_edit.as_mut().unwrap().caret = 3;
    let (mut u, t) = ui_of(s);
    // A text in a frame has more sections above its Fill: a screen tall enough to show it.
    u.screen.y = 1400.0;
    type_opacity(&mut u, "50%");
    assert!((paint_at(&u, t, 0).opacity - 0.5).abs() < 1e-6, "{:?}", paint_at(&u, t, 0));
    assert_eq!(figcraft_engine::textedit::selected_range(&u.app.session), Some((t, 0, 3)), "still selected");
    if figcraft_text::layout_node(u.app.session.doc().unwrap().node(t).unwrap()).is_none_or(|(l, _)| l.glyphs.is_empty()) {
        return;
    }
    // What the canvas shows: the view of the document it draws (the text being edited included).
    let ds = u.app.session.ds().unwrap();
    let view = figcraft_render::View { origin: (0.0, 0.0), scale: 1.0, width: 400, height: 100 };
    let canvas = figcraft_render::render_view(&u.app.canvas_document(ds).0, ds.page, &view, &Default::default()).unwrap();
    let canvas = image::RgbaImage::from_raw(canvas.width(), canvas.height(), figcraft_render::to_rgba8(&canvas)).unwrap();
    figcraft_engine::textedit::end(&mut u.app.session).unwrap();
    let doc = u.app.session.doc().unwrap().clone();
    let setting = figcraft_doc::ExportSetting::default();
    let (png, _) = figcraft_engine::cmd::file::export_file(&doc, &[f], &setting, 1.0).unwrap();
    let png = image::load_from_memory(&png).unwrap().to_rgba8();
    for (name, img) in [("canvas", &canvas), ("png", &png)] {
        // Blue ink: solid (as drawn at 100%) or half (blue over white at 50%).
        let solid = |p: &image::Rgba<u8>| p.0[2] > 200 && p.0[0] < 40 && p.0[1] < 40;
        let half = |p: &image::Rgba<u8>| p.0[2] > 200 && (100..=160).contains(&p.0[0]) && (100..=160).contains(&p.0[1]);
        let inked: Vec<u32> = img.enumerate_pixels().filter(|(_, _, p)| p.0[0] < 200 && p.0[2] > 200).map(|(x, _, _)| x).collect();
        let (lo, hi) = (inked.iter().min().copied().unwrap(), inked.iter().max().copied().unwrap());
        let mid = (lo + hi) / 2;
        let count = |left: bool, f: &dyn Fn(&image::Rgba<u8>) -> bool| img.enumerate_pixels().filter(|(x, _, p)| (*x < mid) == left && f(p)).count();
        assert_eq!(count(true, &solid), 0, "{name}: the selected glyphs have no solid ink");
        assert!(count(true, &half) > 0, "{name}: the selected glyphs are half-transparent");
        // (Their antialiased edges blend with white too, so only their solid ink tells them.)
        assert!(count(false, &solid) > 0, "{name}: the other glyphs stay solid");
    }
}

/// Deliver the press and release together, then let egui finish dispatching the click.
fn quick_click(u: &mut Ui, at: Pos2) {
    let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(at), button(true), button(false)]);
    u.frame(vec![]);
}

#[test]
fn clicking_another_layer_commits_opacity_to_the_original_range() {
    for held in [false, true] {
        let mut s = Session::new();
        let b = NodeId(s.execute("shape.rectangle", &json!({"x": 0, "y": 200, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap());
        let t = NodeId(s.execute("text.create", &json!({"text": "Hello world", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [t]})).unwrap();
        figcraft_engine::textedit::begin(&mut s, t, Some(0), false).unwrap();
        s.ds_mut().unwrap().text_edit.as_mut().unwrap().caret = 5;
        let (mut u, t) = ui_of(s);
        let b_fill = u.app.session.doc().unwrap().node(b).unwrap().fills.clone();
        let steps = u.app.session.undo_depth().0;
        let row = u.row_at(b);
        click_opacity(&mut u);
        u.frame(vec![Event::Text("50%".into())]);
        if held {
            u.button(row, true);
            u.frame(vec![]);
            u.button(row, false);
            u.frame(vec![]);
        } else {
            quick_click(&mut u, row);
        }
        assert_eq!(u.app.session.selection(), vec![b], "the click selects the other layer (held: {held})");
        assert!((paint_at(&u, t, 0).opacity - 0.5).abs() < 1e-6, "the characters typed for (held: {held}): {:?}", paint_at(&u, t, 0));
        assert_eq!(paint_at(&u, t, 6).opacity, 1.0, "only those (held: {held})");
        assert_eq!(u.app.session.doc().unwrap().node(b).unwrap().fills, b_fill, "the layer clicked keeps its fill (held: {held})");
        assert_eq!(u.app.session.undo_depth().0, steps + 1);
        u.app.session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(paint_at(&u, t, 0).opacity, 1.0, "one undo step (held: {held})");
    }
}

#[test]
fn clearing_the_layer_selection_commits_the_typed_opacity() {
    let (mut u, t) = edited_text(1, 4);
    let below_rows = u.ctx.read_response(egui::Id::unique("layers_empty_space")).unwrap().interact_rect.center();
    click_opacity(&mut u);
    u.frame(vec![Event::Text("50%".into())]);
    quick_click(&mut u, below_rows);
    assert!(u.app.session.selection().is_empty());
    assert_eq!(paint_at(&u, t, 1).opacity, 0.5);
    assert_eq!(paint_at(&u, t, 4).opacity, 1.0);
}

#[test]
fn clicking_hide_from_exports_keeps_the_typed_opacity() {
    let (mut u, t) = edited_text(6, 11);
    let (at, _) = fill_row_control(&mut u, "Hide from exports");
    click_opacity(&mut u);
    u.frame(vec![Event::Text("50%".into())]);
    quick_click(&mut u, at);
    let p = paint_at(&u, t, 7);
    assert!((p.opacity - 0.5).abs() < 1e-6, "the opacity typed stays: {p:?}");
    assert!(!p.show_in_export, "and the characters are kept out of exports: {p:?}");
}

#[test]
fn a_mixed_scrub_only_restyles_when_the_rounded_delta_changes() {
    let (mut u, t) = edited_mixed_opacity();
    let steps = u.app.session.undo_depth().0;
    let (centre, _) = range_opacity(&mut u);
    let from = pos2(centre.x - 22.0, centre.y);
    let to = pos2(from.x - 30.0, from.y);
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from), press(true, from)]);
    for k in 1..=6 {
        u.frame(vec![Event::PointerMoved(pos2(from.x - 5.0 * k as f32, from.y))]);
    }
    let moved = u.app.session.ds().unwrap().doc.clone();
    assert!(paint_at(&u, t, 3).opacity < 0.25, "the scrub went live");
    let near = pos2(to.x + 0.1, to.y);
    for events in [vec![], vec![Event::PointerMoved(near)], vec![press(false, near)]] {
        u.frame(events);
        assert!(std::sync::Arc::ptr_eq(&moved, &u.app.session.ds().unwrap().doc), "the same rounded delta restyles nothing");
    }
    u.frame(vec![]);
    assert!(paint_at(&u, t, 3).opacity < 0.25 && paint_at(&u, t, 6).opacity < 0.6);
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "one undo step");
    assert!(u.app.session.ds().unwrap().text_edit.is_some(), "the text is still edited");
}

#[test]
fn opacity_is_enabled_only_if_some_selected_characters_have_a_fill() {
    let (mut u, t) = edited_text(6, 11);
    u.app.session.execute("text.style", &json!({"id": t, "start": 6, "end": 11, "textFills": []})).unwrap();
    assert!(fill_row_control(&mut u, "Opacity").1.is_disabled());
    assert_eq!(fill_row_control(&mut u, "Edit colour").1.value(), Some("None"));

    // Include one character that inherits the layer's paint.
    u.app.session.ds_mut().unwrap().text_edit.as_mut().unwrap().anchor = 5;
    assert!(!fill_row_control(&mut u, "Opacity").1.is_disabled());
    type_opacity(&mut u, "50%");
    assert_eq!(paint_at(&u, t, 5).opacity, 0.5);
    assert!(crate::colorpicker::range_fills(u.app.session.doc().unwrap(), t, 6).unwrap().is_empty());
}

/// The centre of the control named `name` with `role`.
fn control_at(u: &mut Ui, name: &str, role: Role) -> Pos2 {
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes.iter().find_map(|(_, n)| (n.label() == Some(name) && n.role() == role).then(|| n.bounds()).flatten());
    let b = b.unwrap_or_else(|| panic!("no {role:?} {name:?}"));
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// Type `before` into the range's opacity field, then in one frame deliver `with` and click the
/// control named `name` with `role`; back on the text's file and page, check that characters 1..4
/// took 50% in one undo step (`committed`), or kept their opacity with no step.
fn type_and_navigate(name: &str, role: Role, before: &str, with: Vec<Event>, committed: bool) {
    let mut s = Session::new();
    let first = s.page().unwrap();
    s.execute("page.add", &json!({"name": "Other"})).unwrap();
    s.execute("file.new", &json!({"name": "Other file"})).unwrap();
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    s.execute("page.select", &json!({"id": first})).unwrap();
    let t = NodeId(s.execute("text.create", &json!({"text": "Hello world", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    figcraft_engine::textedit::begin(&mut s, t, Some(1), false).unwrap();
    s.ds_mut().unwrap().text_edit.as_mut().unwrap().caret = 4;
    let (mut u, t) = ui_of(s);
    let at = control_at(&mut u, name, role);
    let steps = u.app.session.undo_depth().0;
    let shown = |u: &Ui| (u.app.session.ds().unwrap().uid, u.app.session.page().unwrap(), u.app.ui.right_tab);
    let start = shown(&u);
    click_opacity(&mut u);
    u.frame(vec![Event::Text(before.into())]);
    let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(with.into_iter().chain([Event::PointerMoved(at), button(true), button(false)]).collect());
    u.frame(vec![]);
    assert_ne!(shown(&u), start, "the click opens {name}");
    // Back to the text's file and page: undo takes back the steps of the page shown.
    u.app.session.execute("doc.switch", &json!({"index": 0})).unwrap();
    u.app.session.execute("page.select", &json!({"id": first})).unwrap();
    if !committed {
        assert_eq!(paint_at(&u, t, 1).opacity, 1.0, "{name}: nothing to commit");
        assert_eq!(u.app.session.undo_depth().0, steps, "{name}: no undo step");
        return;
    }
    assert!((paint_at(&u, t, 1).opacity - 0.5).abs() < 1e-6, "{name}: the characters typed for: {:?}", paint_at(&u, t, 1));
    assert_eq!(paint_at(&u, t, 4).opacity, 1.0, "{name}: only those");
    // A page added ends the text's editing session and is a step of its own; the session is
    // never left open to hold later edits (#3925).
    let added = usize::from(name == "Add new page");
    assert_eq!(u.app.session.undo_depth().0, steps + 1 + added, "{name}: one undo step");
    let pages = u.app.session.doc().unwrap().pages.len();
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(paint_at(&u, t, 1).opacity, 1.0, "{name}: undone in one step");
    assert_eq!(u.app.session.undo_depth().0, steps + added, "{name}: and only that step");
    assert_eq!(u.app.session.doc().unwrap().pages.len(), pages, "{name}: the pages stay");
}

#[test]
fn opening_another_page_file_or_tab_commits_the_typed_opacity() {
    let targets = [("Other", Role::ListBoxOption), ("Prototype", Role::Tab), ("Other file", Role::Tab), ("Add new page", Role::Button)];
    for (name, role) in targets {
        type_and_navigate(name, role, "50%", vec![], true);
    }
}

#[test]
fn typing_in_the_frame_of_the_click_away_is_committed_too() {
    type_and_navigate("Other file", Role::Tab, "5", vec![Event::Text("0".into())], true);
    // A correction: 55, Backspace, 0.
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    type_and_navigate("Other file", Role::Tab, "55", vec![key(Key::Backspace, Modifiers::NONE), Event::Text("0".into())], true);
    // 550: the first digit selected and cut.
    type_and_navigate(
        "Other file",
        Role::Tab,
        "550",
        vec![key(Key::Home, Modifiers::NONE), key(Key::ArrowRight, Modifiers::SHIFT), Event::Cut],
        true,
    );
    // 550 deleted by word (Ctrl on Windows and Linux, Option on macOS), or to the line's start (Cmd).
    for modifiers in [Modifiers::CTRL, Modifiers::ALT, Modifiers::MAC_CMD] {
        type_and_navigate("Other file", Role::Tab, "550", vec![key(Key::Backspace, modifiers)], false);
    }
}

#[test]
fn replaying_typing_edits_at_the_caret_and_selection() {
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let text = |t: &str| Event::Text(t.into());
    let replay = |s: &str, cursor, events: &[Event]| crate::widgets::replay_typing(s.into(), cursor, events, |_| ());
    let mut copied = Vec::new();
    let cut = crate::widgets::replay_typing("550".into(), Some((3, 1)), &[Event::Copy, Event::Cut], |t| copied.push(t));
    assert_eq!((cut.unwrap(), copied), ("5".to_string(), vec!["50".to_string(), "50".to_string()]), "cut and copy take the selection");
    assert_eq!(replay("55%", None, &[key(Key::Backspace, Modifiers::NONE), key(Key::Backspace, Modifiers::NONE), text("0")]).unwrap(), "50");
    assert_eq!(replay("75%", Some((0, 3)), &[text("2")]).unwrap(), "2", "typing replaces the selection");
    assert_eq!(replay("5%", Some((2, 2)), &[key(Key::Home, Modifiers::NONE), key(Key::Delete, Modifiers::NONE), text("8")]).unwrap(), "8%");
    let all = key(Key::A, Modifiers::COMMAND);
    assert_eq!(replay("12", Some((1, 1)), &[key(Key::ArrowLeft, Modifiers::NONE), text("3"), all, text("9")]).unwrap(), "9");
    assert_eq!(replay("12", None, &[text("3"), key(Key::Escape, Modifiers::NONE)]), None, "Escape drops the edit");
    assert_eq!(replay("55%", Some((0, 0)), &[key(Key::Delete, Modifiers::CTRL)]).unwrap(), "%", "Delete by word");
    assert_eq!(replay("55%", Some((2, 2)), &[key(Key::Delete, Modifiers::MAC_CMD)]).unwrap(), "55", "Delete to the line's end");
}

#[test]
fn edits_made_elsewhere_during_a_scrub_stay_with_undo_steps_of_their_own() {
    for batched in [false, true] {
        edits_made_elsewhere_during_a_scrub(batched);
    }
}

/// Recolour the range and rename another layer mid-drag, each as a command or both in a batch.
fn edits_made_elsewhere_during_a_scrub(batched: bool) {
    let mut s = Session::new();
    let r = NodeId(s.execute("shape.rectangle", &json!({"x": 0, "y": 200, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap());
    let t = NodeId(s.execute("text.create", &json!({"text": "Hello world", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    figcraft_engine::textedit::begin(&mut s, t, Some(1), false).unwrap();
    s.ds_mut().unwrap().text_edit.as_mut().unwrap().caret = 4;
    let (mut u, t) = ui_of(s);
    let name = |u: &Ui| u.app.session.doc().unwrap().node(r).unwrap().name.clone();
    let red = |p: &Paint| matches!(p.kind, figcraft_color::PaintKind::Solid { color } if (color.r, color.g, color.b) == (1.0, 0.0, 0.0));
    let (centre, _) = range_opacity(&mut u);
    let from = pos2(centre.x - 22.0, centre.y);
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from), press(true, from)]);
    u.frame(vec![Event::PointerMoved(pos2(from.x - 10.0, from.y))]);
    assert!(paint_at(&u, t, 1).opacity < 1.0, "the scrub is live");
    // The range's colour and another layer's name change while the pointer is down.
    let colour = json!({"id": t, "start": 1, "end": 4, "textFills": [{"type": "solid", "color": "#FF0000"}]});
    let rename = json!({"id": r, "props": {"name": "Renamed"}});
    if batched {
        let commands = json!([{"command": "text.style", "params": colour}, {"command": "node.set", "params": rename}]);
        u.app.session.execute("command.batch", &json!({"commands": commands})).unwrap();
    } else {
        u.app.session.execute("text.style", &colour).unwrap();
        u.app.session.execute("node.set", &rename).unwrap();
    }
    let to = pos2(from.x - 30.0, from.y);
    u.frame(vec![Event::PointerMoved(to)]);
    u.frame(vec![press(false, to)]);
    u.frame(vec![]);
    let p = paint_at(&u, t, 1);
    assert!(p.opacity < 1.0 && red(&p), "batched: {batched}: the scrub and the colour both stay: {p:?}");
    assert_eq!(name(&u), "Renamed", "batched: {batched}: the rename stays through the scrub");
    assert_eq!(u.app.session.undo_labels(3)[0], "Opacity", "batched: {batched}: the scrub is the latest step");

    u.app.session.execute("edit.undo", &json!({})).unwrap();
    let p = paint_at(&u, t, 1);
    assert!(p.opacity == 1.0 && red(&p), "batched: {batched}: undo takes back the whole scrub and keeps the colour: {p:?}");
    assert_eq!(name(&u), "Renamed", "batched: {batched}: and keeps the rename");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_ne!(name(&u), "Renamed", "batched: {batched}: the rename has a step");
    // A batch is one step: the colour went with the rename.
    assert_eq!(red(&paint_at(&u, t, 1)), !batched);
    if !batched {
        u.app.session.execute("edit.undo", &json!({})).unwrap();
        assert!(!red(&paint_at(&u, t, 1)), "and so has the colour");
    }
}

/// A batch mid-drag gives the 25% and 60% parts one paint, merging them: each still takes the
/// drag from its own opacity as the drag began, in the batch's colour.
#[test]
fn parts_merged_by_an_edit_during_a_mixed_scrub_keep_their_own_starting_opacity() {
    let (mut u, t) = edited_mixed_opacity();
    let (centre, _) = range_opacity(&mut u);
    let from = pos2(centre.x - 22.0, centre.y);
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from), press(true, from)]);
    u.frame(vec![Event::PointerMoved(pos2(from.x - 10.0, from.y))]);
    let blue = json!([{"type": "solid", "color": "#0000FF"}]);
    let commands: Vec<_> = [(3, 5), (5, 8)]
        .map(|(start, end)| json!({"command": "text.style", "params": {"id": t, "start": start, "end": end, "textFills": blue}}))
        .into();
    u.app.session.execute("command.batch", &json!({"commands": commands})).unwrap();
    let to = pos2(from.x - 30.0, from.y);
    u.frame(vec![Event::PointerMoved(to)]);
    u.frame(vec![press(false, to)]);
    u.frame(vec![]);
    let (a, b) = (paint_at(&u, t, 3), paint_at(&u, t, 6));
    let is_blue = |p: &Paint| matches!(p.kind, figcraft_color::PaintKind::Solid { color } if (color.r, color.g, color.b) == (0.0, 0.0, 1.0));
    assert!(is_blue(&a) && is_blue(&b), "the batch's paint stays: {a:?} {b:?}");
    assert!(a.opacity < 0.25 && b.opacity < 0.6, "both move down: {} {}", a.opacity, b.opacity);
    assert!(((0.25 - a.opacity) - (0.6 - b.opacity)).abs() < 1e-4, "each from its own: {} {}", a.opacity, b.opacity);
}

/// Whether character `i` of text `t` has fills of its own rather than the layer's.
fn own_fills(u: &Ui, t: NodeId, i: usize) -> bool {
    let doc = u.app.session.doc().unwrap();
    doc.node(t).unwrap().kind.text().unwrap().spans().into_iter().any(|(s, e, st)| s <= i && i < e && st.fills.is_some())
}

#[test]
fn a_scrub_that_leaves_the_opacity_as_it_was_keeps_the_layers_fill_and_adds_no_step() {
    // " world" inherits the layer's fill at 100%.
    let (mut u, t) = edited_text(6, 11);
    let steps = u.app.session.undo_depth().0;
    let seen = scrub_opacity(&mut u, t, 7, 40.0);
    assert!(seen.iter().all(|o| *o == 1.0), "up from 100% stays: {seen:?}");
    assert!(!own_fills(&u, t, 7), "the characters keep the layer's fill");
    assert_eq!(u.app.session.undo_depth().0, steps);

    // Down and back to where the drag began.
    let (centre, _) = range_opacity(&mut u);
    let from = pos2(centre.x - 22.0, centre.y);
    let press = |pressed| Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from), press(true)]);
    for dx in [-10.0, -30.0, -10.0, 0.0] {
        u.frame(vec![Event::PointerMoved(pos2(from.x + dx, from.y))]);
    }
    assert!(!own_fills(&u, t, 7) && paint_at(&u, t, 7).opacity == 1.0, "back at the start, the range is as it was");
    u.frame(vec![press(false)]);
    u.frame(vec![]);
    assert!(!own_fills(&u, t, 7), "the characters keep the layer's fill");
    assert_eq!(u.app.session.undo_depth().0, steps, "no undo step");
}
