//! Copying a style from the Local styles list into another file: Copy style in a style's menu puts
//! its definition on the system clipboard, and Cmd/Ctrl+V in another file adds it to that file's
//! styles as a style of its own, with no layer.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Event, Modifiers, PointerButton, Pos2};
use figcraft_doc::{Effect, Style};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, text_center, texts};
use crate::{Services, TextFuture};

/// The test machine's system clipboard.
struct Clip(Rc<RefCell<Option<String>>>);

impl Services for Clip {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.borrow_mut() = Some(s.to_string());
    }
    fn clipboard_get_text(&mut self) -> Option<String> {
        self.0.borrow().clone()
    }
}

/// The browser's system clipboard: it is read only without waiting.
struct Browser(Rc<RefCell<Option<String>>>);

impl Services for Browser {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.borrow_mut() = Some(s.to_string());
    }
    fn clipboard_get_html(&mut self) -> Option<String> {
        panic!("a style paste must finish before reading other clipboard formats");
    }
    fn clipboard_read_text(&mut self) -> TextFuture {
        Box::pin(std::future::ready(self.0.borrow().clone().map(Some).ok_or(())))
    }
}

/// A key press and release with `modifiers`, a frame each.
fn press(u: &mut Ui, key: egui::Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        u.frame_with(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }], modifiers);
    }
}

/// F6 until `region` has the keyboard.
fn to_region(u: &mut Ui, region: crate::a11y::Region) {
    for _ in 0..4 {
        if u.app.ui.nav.region == region {
            return;
        }
        press(u, egui::Key::F6, Modifiers::NONE);
    }
    assert_eq!(u.app.ui.nav.region, region);
}

/// A click with `button` at `p` and the frames after it; the shapes of the last.
fn click(u: &mut Ui, p: Pos2, button: PointerButton) -> Vec<egui::Shape> {
    for _ in 0..3 {
        u.frame(vec![Event::PointerMoved(p)]);
    }
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE }]);
    }
    flat(&u.frame_output(vec![]).shapes)
}

/// Show file `name`, as clicking its tab does.
fn switch(u: &mut Ui, name: &str) {
    let i = u.app.session.docs.iter().position(|d| d.doc.name == name).unwrap();
    u.app.run("doc.switch", json!({"index": i}));
    u.frame(vec![]);
}

/// Copy style from the menu of the Local styles row showing `label`, in the file shown.
fn copy_style(u: &mut Ui, label: &str) {
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let menu = click(u, text_center(&shapes, label), PointerButton::Secondary);
    click(u, text_center(&menu, "Copy style"), PointerButton::Primary);
}

/// Cmd/Ctrl+V with the system clipboard's text, as the desktop shell delivers it.
fn paste(u: &mut Ui, clip: &Rc<RefCell<Option<String>>>) {
    let text = clip.borrow().clone().unwrap_or_default();
    u.frame(vec![Event::Paste(text)]);
    u.frame(vec![]);
}

fn styles(u: &Ui) -> Vec<Style> {
    u.app.session.doc().unwrap().styles.clone()
}

/// File "Source" with an effect style of two shadows, a text style with paragraph settings and a
/// colour style, and file "Target" (shown) without styles; the system clipboard.
fn setup() -> (Ui, Rc<RefCell<Option<String>>>) {
    let mut s = Session::empty();
    s.execute("file.new", &json!({"name": "Source"})).unwrap();
    let shadows = vec![Effect::of_type("dropShadow").unwrap(), Effect::of_type("innerShadow").unwrap()];
    s.execute("style.create", &json!({"type": "effect", "name": "Elevation", "value": shadows})).unwrap();
    let text = json!({"fontFamily": "Inter", "fontSize": 32, "paragraphSpacing": 12, "listStyle": "numbered"});
    s.execute("style.create", &json!({"type": "text", "name": "Heading", "description": "Titles", "value": text})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand/Primary", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    s.execute("file.new", &json!({"name": "Target"})).unwrap();
    let mut u = Ui::new(s);
    let clip = Rc::new(RefCell::new(None));
    u.app.services = Box::new(Clip(clip.clone()));
    u.frame(vec![]);
    (u, clip)
}

#[test]
fn a_copied_style_pastes_into_another_file_as_an_independent_style_at_the_end() {
    let (mut u, clip) = setup();
    u.app.run("style.create", json!({"type": "grid", "name": "Existing", "value": []})).unwrap();
    let mut previous = "Existing";
    let nodes_before = u.app.session.doc().unwrap().ids().count();
    for label in ["Elevation", "Heading", "Primary"] {
        switch(&mut u, "Source");
        copy_style(&mut u, label);
        switch(&mut u, "Target");
        paste(&mut u, &clip);
        let rows = flat(&u.frame_output(vec![]).shapes);
        assert!(text_center(&rows, previous).y < text_center(&rows, label).y, "{label} appears below {previous}");
        previous = label;
        assert!(u.app.ui.last_error.is_none(), "{label}: {:?}", u.app.ui.last_error);
    }
    switch(&mut u, "Source");
    let source = styles(&u);
    switch(&mut u, "Target");
    let target = styles(&u);
    assert_eq!(target.len(), 4, "each paste adds one style");
    assert_eq!(target[0].name, "Existing", "pasted styles go after the file's own");
    for (src, dst) in source.iter().zip(&target[1..]) {
        assert_eq!((&dst.name, &dst.description, &dst.kind), (&src.name, &src.description, &src.kind), "the definition comes over whole, in order");
    }
    assert_eq!(u.app.session.doc().unwrap().ids().count(), nodes_before, "a pasted style makes no layer");

    // Editing the pasted copy leaves the source's style as it was.
    u.app.run("style.update", json!({"style": target[1].id, "value": [Effect::of_type("layerBlur").unwrap()]}));
    assert_ne!(styles(&u)[1].kind, source[0].kind);
    switch(&mut u, "Source");
    assert_eq!(styles(&u), source);
}

#[test]
fn a_copied_style_is_never_pasted_as_a_text_layer() {
    let (mut u, clip) = setup();
    switch(&mut u, "Source");
    copy_style(&mut u, "Elevation");
    let nodes = u.app.session.doc().unwrap().ids().count();
    paste(&mut u, &clip);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.ids().count(), nodes, "no layer");
    assert_eq!(doc.styles.iter().filter(|s| s.name == "Elevation").count(), 2, "pasted into its own file, it is a second style");
}

#[test]
fn pasting_into_an_empty_file_shows_one_editable_effect_style() {
    let (mut u, clip) = setup();
    switch(&mut u, "Source");
    let source = styles(&u).remove(0);
    copy_style(&mut u, "Elevation");
    switch(&mut u, "Target");
    let nodes = u.app.session.doc().unwrap().ids().count();
    paste(&mut u, &clip);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.ids().count(), nodes);
    assert_eq!(doc.styles.len(), 1);
    assert_eq!(doc.styles[0].kind, source.kind);
    let rows = flat(&u.frame_output(vec![]).shapes);
    assert_eq!(texts(&rows).iter().filter(|(label, _, _)| label == "Elevation").count(), 1);
    let editor = click(&mut u, text_center(&rows, "Elevation"), PointerButton::Primary);
    assert!(texts(&editor).iter().any(|(label, _, _)| label == "Description"));
}

#[test]
fn truncated_style_paste_reports_an_error_even_with_copied_layers() {
    let (mut u, clip) = setup();
    u.app.run("shape.rectangle", json!({})).unwrap();
    u.app.run("edit.copy", json!({})).unwrap();
    let nodes = u.app.session.doc().unwrap().ids().count();
    switch(&mut u, "Source");
    copy_style(&mut u, "Elevation");
    clip.borrow_mut().as_mut().unwrap().pop();
    switch(&mut u, "Target");
    paste(&mut u, &clip);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.ids().count(), nodes);
    assert!(doc.styles.is_empty());
    assert!(u.app.ui.last_error.is_some());
}

#[test]
fn pasted_image_style_applies_after_reopening_the_destination() {
    let (mut u, clip) = setup();
    switch(&mut u, "Source");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(3, 2, image::Rgba([12, 34, 56, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let bytes = png.into_inner();
    let (hash, _, _) = figcraft_format::add_image(u.app.session.doc_mut().unwrap(), bytes.clone()).unwrap();
    let paint = figcraft_color::Paint::image(hash, figcraft_color::ImageScaleMode::Fit);
    u.app.run("style.create", json!({"type": "paint", "name": "Photo", "value": [paint]})).unwrap();
    copy_style(&mut u, "Photo");
    // Whitespace keeps the payload valid while taking it past the editor input limit.
    let padding = " ".repeat(craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT);
    clip.borrow_mut().as_mut().unwrap().insert_str(crate::widgets::style_picker::STYLE_CLIP.len(), &padding);
    switch(&mut u, "Target");
    paste(&mut u, &clip);
    let archive = figcraft_format::save_bytes(u.app.session.doc().unwrap(), None).unwrap();
    let (doc, _) = figcraft_format::load_bytes(&archive).unwrap();
    let mut reopened = Session::with_document(doc);
    let id = reopened.execute("shape.rectangle", &json!({})).unwrap()["id"].clone();
    reopened.execute("style.apply", &json!({"ids": [id], "style": "Photo", "target": "fill"})).unwrap();
    let doc = reopened.doc().unwrap();
    let rect = doc.node(serde_json::from_value(id).unwrap()).unwrap();
    assert_eq!(rect.fills, [paint]);
    let figcraft_color::PaintKind::Image(img) = &rect.fills[0].kind else { panic!("expected image fill") };
    assert_eq!(doc.images[&img.image].bytes().unwrap().as_slice(), bytes);
}

#[test]
fn a_paste_appends_below_existing_type_and_folder_groups() {
    let (mut u, clip) = setup();
    let paint = |c: &str| json!([{"type": "solid", "color": c}]);
    u.app.run("style.create", json!({"type": "paint", "name": "Brand/Primary", "value": paint("#0D99FF")})).unwrap();
    u.app.run("style.create", json!({"type": "effect", "name": "Shadow", "value": [Effect::of_type("dropShadow").unwrap()]})).unwrap();
    u.app.run("style.create", json!({"type": "paint", "name": "Brand/Accent", "value": paint("#FF0000")})).unwrap();
    u.app.run("style.create", json!({"type": "grid", "name": "Baseline", "value": []})).unwrap();
    for pasted in [false, true] {
        if pasted {
            switch(&mut u, "Source");
            copy_style(&mut u, "Elevation");
            switch(&mut u, "Target");
            paste(&mut u, &clip);
        }
        let rows = flat(&u.frame_output(vec![]).shapes);
        let all = texts(&rows);
        assert_eq!(all.iter().filter(|(label, _, _)| label == "Brand").count(), 1);
        let y = |label| text_center(&rows, label).y;
        assert!(y("Brand") < y("Primary") && y("Primary") < y("Accent"));
        assert!(y("Accent") < y("Shadow") && y("Shadow") < y("Baseline"));
        if pasted {
            assert!(y("Baseline") < y("Elevation"));
        }
    }
}

#[test]
fn pasted_effect_drags_across_a_grid_section_into_an_effect_folder() {
    let (mut u, clip) = setup();
    for (kind, name) in [("grid", "Layout/Baseline"), ("effect", "Depth/Shadow")] {
        u.app.run("style.create", json!({"type": kind, "name": name, "value": []})).unwrap();
    }
    switch(&mut u, "Source");
    copy_style(&mut u, "Elevation");
    switch(&mut u, "Target");
    paste(&mut u, &clip);
    let rows = flat(&u.frame_output(vec![]).shapes);
    let before = styles(&u);
    let from = u.ctx.read_response(crate::list_drag::grip_id("local_styles", 2)).unwrap().rect.center();
    assert!(from.y > text_center(&rows, "Baseline").y);
    let grid = text_center(&rows, "Baseline");
    u.drag_to(from, grid);
    u.button(grid, false);
    assert_eq!(styles(&u), before);

    let after_shadow = text_center(&rows, "Shadow") + egui::vec2(0.0, 5.0);
    u.drag_to(from, after_shadow);
    u.button(after_shadow, false);
    let moved = styles(&u);
    assert_eq!(moved[2].id, before[2].id);
    assert_eq!(moved[2].name, "Depth/Elevation");
    let rows = flat(&u.frame_output(vec![]).shapes);
    assert!(text_center(&rows, "Shadow").y < text_center(&rows, "Elevation").y);
    assert!(text_center(&rows, "Elevation").y < text_center(&rows, "Baseline").y);
}

#[test]
fn paste_to_replace_after_copying_a_style_preserves_the_selected_layer() {
    let (mut u, _) = setup();
    u.app.run("shape.rectangle", json!({})).unwrap();
    u.app.run("edit.copy", json!({})).unwrap();
    switch(&mut u, "Source");
    copy_style(&mut u, "Elevation");
    switch(&mut u, "Target");
    u.app.run("shape.ellipse", json!({})).unwrap();
    let chosen = u.app.session.selection()[0];
    crate::menus::invoke(&mut u.app, "edit.pasteReplace");
    u.frame(vec![]);
    assert!(u.app.session.doc().unwrap().node(chosen).is_some());
    assert_eq!(u.app.session.selection(), [chosen]);
}

#[test]
fn a_style_is_copied_from_its_row_with_the_keyboard() {
    let (mut u, clip) = setup();
    switch(&mut u, "Source");
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    // F6 to the Design panel, then Tab along it.
    to_region(&mut u, crate::a11y::Region::Properties);
    for _ in 0..100 {
        if crate::a11y::focused_name(&u.ctx) == "Elevation" {
            break;
        }
        press(&mut u, egui::Key::Tab, Modifiers::NONE);
    }
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Elevation", "the style's row takes the keyboard, named as it shows");
    u.frame_with(vec![Event::Copy], Modifiers::COMMAND);
    let shortcut_copy = clip.borrow_mut().take().expect("the focused row owns the copy shortcut");
    press(&mut u, egui::Key::F10, Modifiers::SHIFT);
    u.frame(vec![]);
    for _ in 0..8 {
        if crate::a11y::focused_name(&u.ctx) == "Copy style" {
            break;
        }
        press(&mut u, egui::Key::ArrowDown, Modifiers::NONE);
    }
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Copy style", "the row's menu has the keyboard");
    press(&mut u, egui::Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    assert!(clip.borrow().as_deref().is_some_and(|t| t.starts_with(crate::widgets::style_picker::STYLE_CLIP)));
    assert_eq!(clip.borrow().as_deref(), Some(shortcut_copy.as_str()), "shortcut and menu copy the same definition");
    to_region(&mut u, crate::a11y::Region::Canvas);
    let ctrl =
        if crate::shortcuts::platform() == figcraft_engine::keymap::Platform::Mac { Modifiers::CTRL } else { Modifiers::CTRL | Modifiers::COMMAND };
    press(&mut u, egui::Key::Tab, ctrl);
    assert_eq!(u.app.session.doc().unwrap().name, "Target");
    paste(&mut u, &clip);
    assert_eq!(styles(&u).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Elevation"]);
}

#[test]
fn a_menu_paste_reads_a_style_before_other_formats_and_keeps_its_file() {
    let (mut u, _) = setup();
    let clip = Rc::new(RefCell::new(None));
    u.app.services = Box::new(Browser(clip.clone()));
    // An older layer copy, which a paste without the clipboard's text would fall back on.
    u.app.run("shape.rectangle", json!({})).unwrap();
    u.app.run("edit.copy", json!({})).unwrap();
    u.app.run("edit.delete", json!({})).unwrap();
    let nodes = u.app.session.doc().unwrap().ids().count();
    switch(&mut u, "Source");
    copy_style(&mut u, "Elevation");
    switch(&mut u, "Target");
    crate::menus::paste_from_menu(&mut u.app, Some((10.0, 10.0)));
    u.app.run("page.add", json!({})).unwrap();
    let nodes_after_page = u.app.session.doc().unwrap().ids().count();
    assert!(nodes_after_page > nodes);
    switch(&mut u, "Source");
    assert_eq!(styles(&u).len(), 3);
    switch(&mut u, "Target");
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.ids().count(), nodes_after_page, "no layer");
    assert_eq!(doc.styles.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Elevation"]);
    // Denying the next read must not paste the older layer either.
    *clip.borrow_mut() = None;
    crate::menus::paste_from_menu(&mut u.app, Some((10.0, 10.0)));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().ids().count(), nodes_after_page);
    assert!(u.app.ui.toast.as_ref().is_some_and(|(msg, _)| msg.contains("Couldn't read the clipboard")));
}

/// A browser that refuses every clipboard read.
struct Denied;

impl Services for Denied {
    fn clipboard_read_text(&mut self) -> TextFuture {
        Box::pin(std::future::ready(Err(())))
    }
}

#[test]
fn a_refused_read_still_pastes_copied_layers_until_a_style_is_copied() {
    let (mut u, _) = setup();
    u.app.services = Box::new(Denied);
    u.app.run("shape.rectangle", json!({})).unwrap();
    crate::menus::invoke(&mut u.app, "edit.copy");
    let nodes = u.app.session.doc().unwrap().ids().count();
    crate::menus::paste_from_menu(&mut u.app, Some((300.0, 200.0)));
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.ids().count() > nodes, "Paste here pasted the copied rectangle");
    let pasted = u.app.session.selection()[0];
    let at = doc.node(pasted).unwrap().transform.translation();
    assert_eq!((at.x, at.y), (300.0, 200.0), "at the clicked point");

    switch(&mut u, "Source");
    copy_style(&mut u, "Elevation");
    switch(&mut u, "Target");
    let nodes = u.app.session.doc().unwrap().ids().count();
    crate::menus::paste_from_menu(&mut u.app, Some((300.0, 200.0)));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().ids().count(), nodes, "the older layer copy stays put");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(msg, _)| msg.contains("Couldn't read the clipboard")));
}

#[test]
fn an_injected_copy_style_keeps_the_users_copied_layers() {
    let (mut u, _) = setup();
    u.app.services = Box::new(Denied);
    u.app.run("shape.rectangle", json!({})).unwrap();
    crate::menus::invoke(&mut u.app, "edit.copy");
    switch(&mut u, "Source");
    u.app.control_synthetic = true;
    copy_style(&mut u, "Elevation");
    u.app.control_synthetic = false;
    switch(&mut u, "Target");
    let nodes = u.app.session.doc().unwrap().ids().count();
    crate::menus::paste_from_menu(&mut u.app, Some((300.0, 200.0)));
    u.frame(vec![]);
    assert!(u.app.session.doc().unwrap().ids().count() > nodes, "Paste here still pastes the copied rectangle");
}

#[test]
fn delayed_canvas_paste_is_cancelled_when_the_page_changes() {
    let (mut u, clip) = setup();
    *clip.borrow_mut() = Some("plain text".into());
    crate::menus::paste_from_menu(&mut u.app, Some((10.0, 10.0)));
    let old_page = u.app.session.page().unwrap();
    u.app.run("page.add", json!({})).unwrap();
    assert_ne!(old_page, u.app.session.page().unwrap());
    let nodes = u.app.session.doc().unwrap().ids().count();
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().ids().count(), nodes);
}

#[test]
fn a_colour_row_only_moves_within_its_section() {
    let (mut u, _) = setup();
    for name in ["Brand/Primary", "Brand/Accent"] {
        u.app.run("style.create", json!({"type": "paint", "name": name, "value": ["#FF0000"]})).unwrap();
    }
    u.app.run("style.create", json!({"type": "effect", "name": "Depth/Shadow", "value": []})).unwrap();
    let before = styles(&u);
    let rows = flat(&u.frame_output(vec![]).shapes);
    let grip = crate::list_drag::grip_id("local_styles", 0);
    let from = u.ctx.read_response(grip).unwrap().rect.center();
    let shadow = text_center(&rows, "Shadow");
    u.drag_to(from, shadow);
    u.button(shadow, false);
    assert_eq!(styles(&u), before);

    let below_accent = text_center(&rows, "Accent") + egui::vec2(0.0, 5.0);
    u.drag_to(from, below_accent);
    u.button(below_accent, false);
    let names: Vec<_> = styles(&u).into_iter().filter(|s| s.kind.type_name() == "paint").map(|s| s.name).collect();
    assert_eq!(names, ["Brand/Accent", "Brand/Primary"]);
}
