//! The style picker: name folders, new style names, and the popover drawn headless (list, grid,
//! editor), committing a typed name when it closes.

use egui::{Id, Pos2, RawInput, Rect, vec2};
use figcraft_engine::Session;
use serde_json::json;

use super::*;
use crate::{FigApp, NoServices};

#[test]
fn names_split_into_folders() {
    assert_eq!((folder("Brand/Blue/500"), leaf("Brand/Blue/500")), ("Brand/Blue", "500"));
    assert_eq!((folder("Danger"), leaf("Danger")), ("", "Danger"));
    assert_eq!((folder(" Brand / Primary "), leaf(" Brand / Primary ")), ("Brand", "Primary"));
    let mut d = Document::new("d");
    assert_eq!(next_name(&d, "Color"), "Color 1");
    for n in ["Color 1", "Color 2"] {
        d.styles.push(Style {
            stroke_settings: Default::default(),
            id: n.into(),
            name: n.into(),
            description: String::new(),
            kind: StyleKind::Paint { paints: vec![] },
            bound: Default::default(),
        });
    }
    assert_eq!(next_name(&d, "Color"), "Color 3");
    assert!(StyleSlot::Fill.holds(&StyleKind::Paint { paints: vec![] }) && !StyleSlot::Effect.holds(&StyleKind::Paint { paints: vec![] }));
    for s in [StyleSlot::Fill, StyleSlot::Stroke, StyleSlot::Effect, StyleSlot::Grid, StyleSlot::Text] {
        assert_eq!(StyleSlot::parse(s.key()), Some(s));
    }
    assert!(StyleSlot::Text.holds(&StyleKind::Text { style: Default::default(), paragraph: Default::default() }) && StyleSlot::Text.has_grid());
}

fn frame(ctx: &egui::Context, app: &mut FigApp, t: &mut f64) {
    frame_with(ctx, app, t, vec![]);
}

fn frame_with(ctx: &egui::Context, app: &mut FigApp, t: &mut f64, events: Vec<egui::Event>) {
    *t += 1.0 / 60.0;
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(*t), events, ..Default::default() };
    app.before_input(ctx);
    let mut out = ctx.run_ui(input, |ui| app.ui(ui));
    out.textures_delta.clear();
}

#[test]
fn picker_draws_every_view_and_commits_a_typed_name_on_close() {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    for (name, c) in [("Brand/Primary", "#0D99FF"), ("Brand/Accent", "#FFC700"), ("Danger", "#F24822")] {
        s.execute("style.create", &json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": c}]})).unwrap();
    }
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("style.apply", &json!({"ids": [r], "style": "Brand/Primary", "target": "fill"})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let ctx = crate::framework::headless_context();
    let mut t = 0.0;
    for slot in [StyleSlot::Fill, StyleSlot::Stroke, StyleSlot::Effect, StyleSlot::Grid, StyleSlot::Text] {
        open_for_selection(&mut app, slot, None);
        for grid in [false, true] {
            app.ui.style_grid = grid;
            for _ in 0..3 {
                frame(&ctx, &mut app, &mut t);
            }
            assert_eq!(app.ui.style_picker.as_ref().map(Picker::slot), Some(slot), "{slot:?} stays open");
        }
    }
    // Folders fold.
    app.ui.style_folds.insert("Brand".into());
    frame(&ctx, &mut app, &mut t);
    // The editor; a name typed there is written when the picker closes (here: a new selection).
    open_for_selection(&mut app, StyleSlot::Fill, Some("Brand/Accent"));
    frame(&ctx, &mut app, &mut t);
    let edit = app.ui.style_picker.as_mut().and_then(|p| p.edit.as_mut()).expect("editing");
    edit.name = "Brand/Gold".into();
    app.run("select.none", json!({}));
    frame(&ctx, &mut app, &mut t);
    assert!(app.ui.style_picker.is_none(), "a new selection closes the picker");
    let doc = app.session.doc().unwrap();
    assert!(doc.style("Brand/Gold").is_some(), "{:?}", doc.styles.iter().map(|s| &s.name).collect::<Vec<_>>());
}

/// A session with a text layer and text styles "Type/Heading" and "Type/Body" (the layer uses Body).
fn text_session() -> (Session, figcraft_doc::NodeId) {
    let mut s = Session::new();
    let t = figcraft_engine::params::id_of(&s.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0})).unwrap()["id"]).unwrap();
    s.execute(
        "style.create",
        &json!({"type": "text", "name": "Type/Heading", "value": {"fontFamily": "Inter", "fontStyle": "Bold", "fontSize": 32}}),
    )
    .unwrap();
    s.execute("style.create", &json!({"type": "text", "name": "Type/Body", "value": {"fontFamily": "Inter", "fontSize": 14}})).unwrap();
    s.execute("style.apply", &json!({"ids": [t], "style": "Type/Body"})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    (s, t)
}

/// Asserts hovering a text style previews it without an edit, leaving the popover restores
/// the value, and clicking applies one undo step and closes the picker.
#[test]
fn text_styles_preview_on_hover_and_apply_on_click() {
    let (s, t) = text_session();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let ctx = crate::framework::headless_context();
    let mut time = 0.0;
    open_for_selection(&mut app, StyleSlot::Text, None);
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut time);
    }
    let area = ctx.memory(|m| m.area_rect(Id::unique("style_picker_area"))).expect("the picker shows");
    let size = |app: &FigApp| app.session.doc().unwrap().node(t).unwrap().kind.text().unwrap().style.font_size;
    let undo = app.session.ds().unwrap().history.undo.len();
    // Down the popover until a style row previews on the canvas: the heading (listed first).
    let mut over = None;
    for y in (area.min.y as i32..area.max.y as i32).step_by(4) {
        let p = Pos2::new(area.center().x - 40.0, y as f32);
        frame_with(&ctx, &mut app, &mut time, vec![egui::Event::PointerMoved(p)]);
        frame(&ctx, &mut app, &mut time);
        if figcraft_engine::textpreview::active(&app.session) {
            over = Some(p);
            break;
        }
    }
    let p = over.expect("a hovered text style previews");
    assert_eq!(size(&app), 32.0, "the canvas shows the hovered style");
    assert_eq!(app.session.ds().unwrap().history.undo.len(), undo, "a preview is no edit");
    // Away from the popover the preview ends.
    frame_with(&ctx, &mut app, &mut time, vec![egui::Event::PointerMoved(Pos2::new(600.0, 600.0))]);
    frame(&ctx, &mut app, &mut time);
    assert!(!figcraft_engine::textpreview::active(&app.session));
    assert_eq!(size(&app), 14.0);
    // A click applies it: one undo step, and the picker closes.
    let press = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame_with(&ctx, &mut app, &mut time, vec![egui::Event::PointerMoved(p)]);
    frame_with(&ctx, &mut app, &mut time, vec![press(true)]);
    frame_with(&ctx, &mut app, &mut time, vec![press(false)]);
    frame(&ctx, &mut app, &mut time);
    assert_eq!(size(&app), 32.0);
    assert_eq!(app.session.ds().unwrap().history.undo.len(), undo + 1);
    assert!(app.ui.style_picker.is_none());
    let doc = app.session.doc().unwrap();
    assert_eq!(doc.node(t).unwrap().styles.text.as_deref(), doc.style("Type/Heading").map(|s| s.id.as_str()));
}

/// Asserts hovering a colour style and a colour variable in a text's fill picker each previews
/// on the text without an edit, and leaving the popover puts the fill back (#3043).
#[test]
fn colour_styles_and_variables_preview_on_hover() {
    let (mut s, t) = text_session();
    s.execute("style.create", &json!({"type": "paint", "name": "Shade/500", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#F24822"})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    app.ui.style_grid = false;
    let ctx = crate::framework::headless_context();
    let mut time = 0.0;
    open_for_selection(&mut app, StyleSlot::Fill, None);
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut time);
    }
    let area = ctx.memory(|m| m.area_rect(Id::unique("style_picker_area"))).expect("the picker shows");
    let fills = |app: &FigApp| format!("{:?}", app.session.doc().unwrap().node(t).unwrap().fills);
    let (before, undo) = (fills(&app), app.session.ds().unwrap().history.undo.len());
    // Down the popover, noting each fill a hovered row previews: the style's, then the variable's.
    let mut previews = std::collections::BTreeSet::new();
    for y in (area.min.y as i32..area.max.y as i32).step_by(4) {
        frame_with(&ctx, &mut app, &mut time, vec![egui::Event::PointerMoved(Pos2::new(area.center().x - 40.0, y as f32))]);
        frame(&ctx, &mut app, &mut time);
        if figcraft_engine::textpreview::active(&app.session) {
            previews.insert(fills(&app));
        }
    }
    assert!(previews.len() >= 2 && !previews.contains(&before), "the style and the variable each preview: {previews:?}");
    assert_eq!(app.session.ds().unwrap().history.undo.len(), undo, "a preview is no edit");
    frame_with(&ctx, &mut app, &mut time, vec![egui::Event::PointerMoved(Pos2::new(600.0, 600.0))]);
    frame(&ctx, &mut app, &mut time);
    assert!(!figcraft_engine::textpreview::active(&app.session));
    assert_eq!(fills(&app), before);
}

#[test]
fn chars_linked_to_several_styles_show_mixed() {
    let (mut s, t) = text_session();
    s.execute("style.apply", &json!({"ids": [t], "style": "Type/Heading", "start": 0, "end": 2})).unwrap();
    let app = FigApp::new(s, Box::new(NoServices));
    let doc = app.session.doc().unwrap().clone();
    assert_eq!(text_link(&app, &doc, &[t]), None, "mixed");
    let mut app = app;
    // Editing the first two chars: they link to one style.
    figcraft_engine::textedit::begin(&mut app.session, t, Some(0), false).unwrap();
    figcraft_engine::textedit::set_caret(&mut app.session, 2, true).unwrap();
    let doc = app.session.doc().unwrap().clone();
    assert_eq!(text_link(&app, &doc, &[t]), Some(doc.style("Type/Heading").map(|s| s.id.clone())));
    // The panel draws the chip ("Mixed" when the edit spans both).
    figcraft_engine::textedit::set_caret(&mut app.session, 4, true).unwrap();
    let ctx = crate::framework::headless_context();
    let mut time = 0.0;
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut time);
    }
    let doc = app.session.doc().unwrap().clone();
    assert_eq!(text_link(&app, &doc, &[t]), None);
}

#[test]
fn a_click_in_the_colour_picker_keeps_the_style_editor_open() {
    use crate::layers_drag_tests::Ui;
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    let mut u = Ui::new(s);
    open_for_selection(&mut u.app, StyleSlot::Fill, Some("Brand"));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let id = u.app.session.doc().unwrap().style("Brand").unwrap().id.clone();
    u.app.ui.picker = Some(crate::colorpicker::PickerTarget::Style { id, index: 0 });
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let cp = u.ctx.memory(|m| m.area_rect(crate::colorpicker::window_id())).expect("colour picker shows");
    let p = cp.center();
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    assert!(u.app.ui.style_picker.is_some(), "the style editor stays open while the colour picker is used");
    assert!(
        matches!(u.app.ui.picker, Some(crate::colorpicker::PickerTarget::Style { .. })),
        "the colour picker stays open too: {:?}",
        u.app.ui.picker
    );
}

/// #2043: the list follows its rows while the picker is open. A search that narrows it shrinks
/// the popover, and clearing the search grows it back to the full list (egui offers an area the
/// size it had last frame, so the list used to stay a few rows high).
#[test]
fn the_style_list_grows_back_after_a_search_narrows_it() {
    use crate::layers_drag_tests::Ui;
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    for i in 0..30 {
        let name = format!("Blue/{}", 100 + 10 * i);
        s.execute("style.create", &json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    }
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    open_for_selection(&mut u.app, StyleSlot::Fill, None);
    let height = |u: &mut Ui| {
        for _ in 0..5 {
            u.frame(vec![]);
        }
        u.app.ui.style_picker_popover.as_ref().expect("the style picker shows").rect.height()
    };
    let open = height(&mut u);
    assert!(open > 300.0, "the picker lists the styles: {open}");
    u.app.ui.style_picker.as_mut().expect("open").query = "Blue/100".into();
    let narrowed = height(&mut u);
    assert!(narrowed < open - 100.0, "a search for one style shrinks it: {open} → {narrowed}");
    u.app.ui.style_picker.as_mut().expect("open").query.clear();
    let again = height(&mut u);
    assert!((again - open).abs() < 1.0, "clearing the search grows it back: {open} → {again}");
}

/// #2043: egui keeps an area's size after it closes, so a picker opened once on a short list (the
/// effect styles, none yet) opened again on the colour styles a few rows high.
#[test]
fn the_style_list_opened_after_a_short_one_shows_every_style_it_fits() {
    use crate::layers_drag_tests::Ui;
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    for i in 0..30 {
        let name = format!("Blue/{}", 100 + 10 * i);
        s.execute("style.create", &json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    }
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    let height = |u: &mut Ui, slot: StyleSlot| {
        open_for_selection(&mut u.app, slot, None);
        for _ in 0..5 {
            u.frame(vec![]);
        }
        let h = u.app.ui.style_picker_popover.as_ref().expect("the style picker shows").rect.height();
        u.app.ui.style_picker = None;
        u.app.ui.style_picker_popover = None;
        u.frame(vec![]);
        h
    };
    let first = height(&mut u, StyleSlot::Fill);
    let short = height(&mut u, StyleSlot::Effect);
    assert!(short < first - 100.0, "no effect styles: {short}");
    let again = height(&mut u, StyleSlot::Fill);
    assert!((again - first).abs() < 1.0, "the colour styles as tall as the first time: {first} → {again}");
}

#[test]
fn local_style_drops_move_into_the_folder_above() {
    let st = |id: &str, name: &str| Style {
        stroke_settings: Default::default(),
        id: id.into(),
        name: name.into(),
        description: String::new(),
        kind: StyleKind::Paint { paints: vec![] },
        bound: Default::default(),
    };
    let (a, b, c) = (st("a", "Top"), st("b", "Brand/One"), st("c", "Brand/Two"));
    let shown = [&a, &b, &c];
    // `Top` dropped between One and Two: into Brand, before Two.
    assert_eq!(drop_move(&shown, &shown, 0, 1), Some(json!({"styles": ["a"], "folder": "Brand", "before": "c"})));
    // Two dropped at the top: the folder of the style below it (none), before Top.
    assert_eq!(drop_move(&shown, &shown, 2, 0), Some(json!({"styles": ["c"], "folder": "", "before": "a"})));
    // One dropped last: Brand, at the end.
    assert_eq!(drop_move(&shown, &shown, 1, 2), Some(json!({"styles": ["b"], "folder": "Brand"})));
    assert_eq!(drop_move(&shown, &shown, 5, 0), None);
}

#[test]
fn local_styles_list_draws_by_type_and_folder() {
    let mut s = Session::new();
    for (ty, name, value) in
        [("paint", "Brand/Primary", json!(["#0D99FF"])), ("paint", "Danger", json!(["#F24822"])), ("text", "Type/Body", json!({"fontSize": 14}))]
    {
        s.execute("style.create", &json!({"type": ty, "name": name, "value": value})).unwrap();
    }
    let mut app = FigApp::new(s, Box::new(NoServices));
    let ctx = crate::framework::headless_context();
    let mut t = 0.0;
    // Nothing selected: the Design panel shows the page, with Local styles; a folder rename in
    // progress draws its field.
    let primary = app.session.doc().unwrap().style("Brand/Primary").unwrap().id.clone();
    ctx.data_mut(|d| d.insert_temp(folder_rename_id(), primary));
    for _ in 0..3 {
        frame(&ctx, &mut app, &mut t);
    }
    edit_local_for_test(&mut app, &ctx);
    frame(&ctx, &mut app, &mut t);
    let editing = app.ui.style_picker.as_ref().and_then(|p| p.edit.as_ref()).map(|e| e.name.clone());
    assert_eq!(editing.as_deref(), Some("Danger"), "a local style opens in the style editor");
}

fn style_key(u: &mut crate::layers_drag_tests::Ui, key: egui::Key, modifiers: egui::Modifiers) {
    for pressed in [true, false] {
        u.frame_with(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }], modifiers);
    }
    u.frame(vec![]);
}

fn style_click(u: &mut crate::layers_drag_tests::Ui, pos: Pos2, button: egui::PointerButton, modifiers: egui::Modifiers) {
    for pressed in [true, false] {
        u.frame_with(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed, modifiers }], modifiers);
    }
}

fn picked_rows(u: &mut crate::layers_drag_tests::Ui) -> Vec<String> {
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    u.app
        .session
        .doc()
        .unwrap()
        .styles
        .iter()
        .filter_map(|style| {
            let row = nodes
                .iter()
                .map(|(_, n)| n)
                .find(|n| n.role() == egui::accesskit::Role::ListBoxOption && n.label() == Some(style.name.as_str()))
                .unwrap();
            row.is_selected().unwrap().then(|| style.name.clone())
        })
        .collect()
}

#[test]
fn local_style_range_and_folder_draft_stay_in_their_type_and_file() {
    use egui::{Modifiers, PointerButton};
    let mut s = Session::new();
    for (kind, name, value) in [
        ("text", "Body", json!({"fontSize": 14})),
        ("paint", "One", json!(["#112233"])),
        ("paint", "Two", json!(["#223344"])),
        ("paint", "Three", json!(["#334455"])),
    ] {
        s.execute("style.create", &json!({"type": kind, "name": name, "value": value})).unwrap();
    }
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.ctx.enable_accesskit();
    let texts = drawn_texts(&mut u);
    for name in ["Body", "Three"] {
        style_click(&mut u, text_at(&texts, name), PointerButton::Primary, Modifiers::COMMAND);
        assert_eq!(picked_rows(&mut u), [name]);
    }
    style_click(&mut u, text_at(&texts, "One"), PointerButton::Primary, Modifiers::SHIFT);
    assert_eq!(picked_rows(&mut u), ["One", "Two", "Three"]);
    style_click(&mut u, text_at(&texts, "Two"), PointerButton::Primary, Modifiers::COMMAND);
    assert_eq!(picked_rows(&mut u), ["One", "Three"]);
    style_click(&mut u, text_at(&texts, "One"), PointerButton::Secondary, Modifiers::NONE);
    let item = text_at(&drawn_texts(&mut u), "New folder");
    click(&mut u, item);
    u.frame(vec![]);
    u.frame(vec![egui::Event::Text("First file".into())]);
    assert!(u.ctx.text_edit_focused(), "the original tab is naming a folder");
    u.app.session.execute("file.duplicate", &json!({})).unwrap();
    u.frame(vec![]);
    assert!(picked_rows(&mut u).is_empty());
    assert!(!u.ctx.text_edit_focused(), "the copied tab has no pending folder");
    style_key(&mut u, egui::Key::Enter, Modifiers::NONE);
    let names: Vec<_> = u.app.session.doc().unwrap().styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Body", "One", "Two", "Three"]);
}

#[test]
fn local_style_folder_can_be_named_entirely_from_the_keyboard() {
    use egui::{Key, Modifiers};
    let mut u = many_styles(StyleSlot::Fill, "", 3, None);
    u.app.run("select.none", json!({}));
    u.frame(vec![]);
    style_key(&mut u, Key::F6, Modifiers::NONE);
    for target in ["Style 00", "Style 02"] {
        for _ in 0..160 {
            if crate::a11y::focused_name(&u.ctx) == target {
                break;
            }
            style_key(&mut u, Key::Tab, Modifiers::NONE);
        }
        assert_eq!(crate::a11y::focused_name(&u.ctx), target);
        style_key(&mut u, Key::Space, Modifiers::NONE);
    }
    assert_eq!(picked_rows(&mut u), ["Style 00", "Style 02"]);
    style_key(&mut u, Key::F10, Modifiers::SHIFT);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Edit style");
    let texts = drawn_texts(&mut u);
    for (name, selected) in [("Style 00", true), ("Style 01", false), ("Style 02", true)] {
        let row = text_at(&texts, name);
        assert_eq!(texts.iter().any(|(text, p)| text == "✓" && p.x > row.x && (p.y - row.y).abs() < 2.0), selected, "{name}");
    }
    for item in ["Copy style", "New folder"] {
        style_key(&mut u, Key::ArrowDown, Modifiers::NONE);
        assert_eq!(crate::a11y::focused_name(&u.ctx), item);
    }
    style_key(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![egui::Event::Text("Tones".into())]);
    style_key(&mut u, Key::Enter, Modifiers::NONE);
    let names: Vec<_> = u.app.session.doc().unwrap().styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Tones/Style 00", "Tones/Style 02", "Style 01"]);
}

#[test]
fn a_new_folder_gathers_the_picked_local_styles_in_one_undoable_step() {
    let mut s = Session::new();
    let mut linked = Vec::new();
    for (name, c) in [("Red", "#F24822"), ("Primary/Red", "#14AE5C"), ("Blue", "#0D99FF")] {
        s.execute("style.create", &json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": c}]})).unwrap();
        let r = figcraft_engine::params::id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"])
            .unwrap();
        s.execute("style.apply", &json!({"ids": [r], "style": name, "target": "fill"})).unwrap();
        linked.push(r);
    }
    s.execute("select.none", &json!({})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let texts = drawn_texts(&mut u);
    // Ctrl/⌘-click picks Red and Blue (no editor opens).
    for name in ["Red", "Blue"] {
        let p = text_at(&texts, name);
        style_click(&mut u, p, egui::PointerButton::Primary, egui::Modifiers::COMMAND);
    }
    u.frame(vec![]);
    assert!(u.app.ui.style_picker.is_none(), "picking doesn't open the style editor");
    // Right-click one of them: New folder, typed in place.
    let blue = text_at(&texts, "Blue");
    style_click(&mut u, blue, egui::PointerButton::Secondary, egui::Modifiers::NONE);
    let item = text_at(&drawn_texts(&mut u), "New folder");
    click(&mut u, item);
    u.frame(vec![]);
    u.frame(vec![egui::Event::Text("///".into())]);
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    let before: Vec<_> = u.app.session.doc().unwrap().styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(before, ["Red", "Primary/Red", "Blue"]);
    u.frame(vec![egui::Event::Text(" / Primary // ".into())]);
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    let after: Vec<_> = u.app.session.doc().unwrap().styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(after, ["Red", "Primary/Red", "Blue"]);
    assert!(u.ctx.text_edit_focused());
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Folder already exists. Choose a different name."));
    u.frame(vec![egui::Event::Text("Tones".into())]);
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    let names = |u: &crate::layers_drag_tests::Ui| {
        let doc = u.app.session.doc().unwrap();
        linked
            .iter()
            .map(|r| doc.node(*r).and_then(|n| StyleSlot::Fill.linked(n)).and_then(|id| doc.style(&id).map(|st| st.name.clone())))
            .collect::<Vec<_>>()
    };
    // Both picked styles are in the folder, still linked to their layers, listed together.
    assert_eq!(names(&u), [Some("Tones/Red".to_string()), Some("Primary/Red".into()), Some("Tones/Blue".into())]);
    let doc = u.app.session.doc().unwrap();
    let groups = by_folder(library::local_styles(doc));
    let tones = groups.iter().find(|(f, _)| *f == "Tones").map(|(_, l)| l.iter().map(|s| s.name.as_str()).collect::<Vec<_>>());
    assert_eq!(tones, Some(vec!["Tones/Red", "Tones/Blue"]));
    // One undo restores both names.
    u.app.run("edit.undo", json!({}));
    assert_eq!(names(&u), [Some("Red".to_string()), Some("Primary/Red".into()), Some("Blue".into())]);
}

#[test]
fn renaming_a_folder_in_one_style_type_leaves_the_same_folder_of_another_type() {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand/Red", "value": [{"type": "solid", "color": "#F24822"}]})).unwrap();
    s.execute("style.create", &json!({"type": "text", "name": "Brand/Body", "value": {"fontFamily": "Inter", "fontSize": 14}})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    // Text styles are listed first, so the colour section's caption is the last "Brand".
    let texts = drawn_texts(&mut u);
    let paint_folder = texts.iter().rev().find(|(t, _)| t == "Brand").map(|(_, p)| *p).unwrap();
    style_click(&mut u, paint_folder, egui::PointerButton::Secondary, egui::Modifiers::NONE);
    let item = text_at(&drawn_texts(&mut u), "Rename folder");
    click(&mut u, item);
    u.frame(vec![]);
    style_key(&mut u, egui::Key::A, egui::Modifiers::COMMAND);
    u.frame(vec![egui::Event::Text("Palette".into())]);
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    let names: Vec<_> = u.app.session.doc().unwrap().styles.iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["Palette/Red", "Brand/Body"]);
}

#[test]
fn a_new_folder_refuses_a_folder_the_list_shows_or_a_path_the_move_would_cut() {
    let style = |id: &str, name: &str| Style {
        stroke_settings: Default::default(),
        id: id.into(),
        name: name.into(),
        description: String::new(),
        kind: StyleKind::Text { style: TextStyle::default(), paragraph: Default::default() },
        bound: Default::default(),
    };
    // An imported name keeps the spaces around its slash; the list shows it in "Primary".
    let styles = [style("a", "Red"), style("b", "Primary / Red"), style("c", "Blue"), style("d", " Brand / Blue /500")];
    let shown: Vec<&Style> = styles.iter().collect();
    let picked = ["a".to_string(), "c".to_string()];
    for taken in ["Primary", " Primary ", "Brand", "Brand/Blue"] {
        assert!(new_folder(&shown, &picked, &styles[0], taken).is_err(), "{taken}");
    }
    assert!(new_folder(&shown, &picked, &styles[0], "Prim").is_ok(), "a folder name that only starts the same is free");
    // A path past the name limit would be cut inside a folder name.
    let deep = "x".repeat(figcraft_engine::cmd::variables::NAME_MAX - 1);
    let inner = [style("e", &format!("{deep}/Red")), style("f", &format!("{deep}/Blue"))];
    let shown: Vec<&Style> = inner.iter().collect();
    let picked = ["e".to_string(), "f".to_string()];
    assert!(new_folder(&shown, &picked, &inner[0], "Tones").is_err());
}

fn edit_local_for_test(app: &mut FigApp, ctx: &egui::Context) {
    let mut out = ctx.run_ui(RawInput::default(), |ui| edit_local(app, ui, StyleSlot::Fill, "Danger"));
    out.textures_delta.clear();
}

/// Commits `typed` in the text style editor's field `field` ("ts_lh" / "ts_ls") with Enter and
/// returns the redefined style, if any.
fn commit_text_field(def: &TextStyle, field: &str, typed: &str) -> Option<TextStyle> {
    let ctx = crate::framework::headless_context();
    ctx.data_mut(|d| d.insert_temp(Id::unique((field, "S")).with("editing"), typed.to_string()));
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))), events: vec![enter], ..Default::default() };
    let mut f = Frame { act: None, hover: None, budget: 0 };
    let doc = Document::new("d");
    let style = Style {
        stroke_settings: Default::default(),
        id: "S".into(),
        name: "S".into(),
        description: String::new(),
        kind: StyleKind::Text { style: def.clone(), paragraph: Default::default() },
        bound: Default::default(),
    };
    let mut out = ctx.run_ui(input, |ui| text_properties(ui, &doc, &style, def, &mut f));
    out.textures_delta.clear();
    match f.act {
        Some(Act::SetText(id, d)) if id == "S" => Some(d),
        _ => None,
    }
}

#[test]
fn a_text_styles_list_title_takes_only_its_font_family_and_fits_its_row() {
    use figcraft_doc::{LetterSpacing, LineHeight, TextCase, TextDecoration};
    let plain = TextStyle { font_family: "Playfair Display".into(), ..Default::default() };
    let odd = [
        TextStyle { font_style: "Bold Italic".into(), ..plain.clone() },
        TextStyle { font_size: 120.0, line_height: LineHeight::Pixels(100.0), ..plain.clone() },
        TextStyle { font_size: 2.0, line_height: LineHeight::Percent(1000.0), ..plain.clone() },
        TextStyle { letter_spacing: LetterSpacing::Pixels(80.0), case: TextCase::Upper, decoration: TextDecoration::Strikethrough, ..plain.clone() },
        TextStyle { variations: [("wdth".to_string(), 25.0)].into(), ..plain.clone() },
    ];
    let expected = list_title_style(&plain);
    assert_eq!(expected.font_family, "Playfair Display", "drawn in its own font family");
    // A generous natural ratio: the drawn line still fits inside the row.
    assert!(expected.line_height.resolve(expected.font_size, 1.5) < f64::from(TEXT_ROW_H));
    for def in &odd {
        assert_eq!(list_title_style(def), expected, "nothing but the font carries over: {def:?}");
    }
}

#[test]
fn a_text_styles_sample_tile_ignores_its_line_height() {
    use figcraft_doc::LineHeight;
    for line_height in [LineHeight::Pixels(100.0), LineHeight::Percent(1000.0)] {
        let def = TextStyle { font_size: 120.0, line_height, ..Default::default() };
        let shown = sample_style(&def, 24.0);
        assert!(shown.line_height.resolve(shown.font_size, 1.5) < f64::from(TILE.y), "{line_height:?}");
    }
}

#[test]
fn text_style_editor_commits_line_height_and_letter_spacing() {
    use figcraft_doc::{LetterSpacing, LineHeight};
    let def = TextStyle { line_height: LineHeight::Auto, letter_spacing: LetterSpacing::Percent(0.0), ..Default::default() };
    let lh = |def: &TextStyle, s: &str| commit_text_field(def, "ts_lh", s).map(|d| d.line_height);
    let ls = |def: &TextStyle, s: &str| commit_text_field(def, "ts_ls", s).map(|d| d.letter_spacing);
    assert_eq!(lh(&def, "150%"), Some(LineHeight::Percent(150.0)));
    assert_eq!(lh(&def, "24px"), Some(LineHeight::Pixels(24.0)));
    assert_eq!(lh(&def, "24"), Some(LineHeight::Pixels(24.0)));
    let pct = TextStyle { line_height: LineHeight::Percent(120.0), ..def.clone() };
    assert_eq!(lh(&pct, "130"), Some(LineHeight::Percent(130.0)), "a bare number keeps percent");
    assert_eq!(lh(&pct, "Auto"), Some(LineHeight::Auto));
    assert_eq!(ls(&def, "2%"), Some(LetterSpacing::Percent(2.0)));
    assert_eq!(ls(&def, "1.5px"), Some(LetterSpacing::Pixels(1.5)));
    assert_eq!(ls(&def, "3"), Some(LetterSpacing::Percent(3.0)));
    // Only the edited property changes.
    let d = commit_text_field(&def, "ts_lh", "150%").expect("redefined");
    assert_eq!(TextStyle { line_height: def.line_height, ..d }, def);
    assert_eq!(lh(&def, "abc"), None);
}

/// A session with the text style "Body" (Inter Regular 14) and number and string variables to
/// bind to its fields; `bind` binds them all first.
fn text_variables_session(bind: bool) -> crate::layers_drag_tests::Ui {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "text", "name": "Body", "value": {"fontFamily": "Inter", "fontStyle": "Regular", "fontSize": 14}}))
        .unwrap();
    s.execute("variable.createCollection", &json!({"name": "Type", "modes": ["Base"]})).unwrap();
    for (name, ty, value) in [
        ("Body size", "number", json!(18)),
        ("Body leading", "number", json!(24)),
        ("Body tracking", "number", json!(1)),
        ("Body font", "string", json!("Inter")),
        ("Body weight", "string", json!("Bold")),
        ("Body weight number", "number", json!(700)),
    ] {
        s.execute("variable.create", &json!({"collection": "Type", "name": name, "type": ty, "values": {"Base": value}})).unwrap();
    }
    for (name, scope) in [
        ("Body size", "FONT_SIZE"),
        ("Body leading", "LINE_HEIGHT"),
        ("Body tracking", "LETTER_SPACING"),
        ("Body font", "FONT_FAMILY"),
        ("Body weight number", "FONT_WEIGHT"),
    ] {
        s.execute("variable.update", &json!({"variable": name, "scopes": [scope]})).unwrap();
    }
    if bind {
        for (field, var) in [
            ("fontSize", "Body size"),
            ("lineHeight", "Body leading"),
            ("letterSpacing", "Body tracking"),
            ("fontFamily", "Body font"),
            ("fontStyle", "Body weight"),
        ] {
            s.execute("style.bind", &json!({"style": "Body", "field": field, "variable": var})).unwrap();
        }
    }
    let mut u = crate::layers_drag_tests::Ui::new(s);
    open_for_selection(&mut u.app, StyleSlot::Text, Some("Body"));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.style_picker.as_ref().is_some_and(|p| p.edit.is_some()), "the text style editor is open");
    u
}

/// The left edge of the style editor's content: the shared popover's slot, inside its margin.
fn editor_left(u: &mut crate::layers_drag_tests::Ui) -> f32 {
    u.frame_output(vec![]);
    u.app.ui.style_picker_popover.as_ref().expect("the editor's popover").slot.min.x
}

/// The texts drawn in one frame, with their centers.
fn drawn_texts(u: &mut crate::layers_drag_tests::Ui) -> Vec<(String, Pos2)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for c in u.frame_output(vec![]).shapes {
        walk(&c.shape, &mut out);
    }
    out
}

fn text_at(texts: &[(String, Pos2)], s: &str) -> Pos2 {
    texts
        .iter()
        .find(|(t, _)| t == s)
        .map(|(_, p)| *p)
        .unwrap_or_else(|| panic!("no text {s:?} in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>()))
}

/// Hover `p` (variable buttons show on hover), then press and release there.
fn click(u: &mut crate::layers_drag_tests::Ui, p: Pos2) {
    u.frame(vec![egui::Event::PointerMoved(p)]);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// The name of the variable on `field` of the style "Body".
fn bound_to(u: &crate::layers_drag_tests::Ui, field: &str) -> Option<String> {
    let doc = u.app.session.doc().unwrap();
    doc.style("Body").unwrap().bound.get(field).map(|v| doc.variables.get(v).map_or_else(|| v.clone(), |x| x.name.clone()))
}

#[test]
fn text_style_editor_shows_bound_fields_as_variables_and_detaches_them() {
    let mut u = text_variables_session(true);
    let left = editor_left(&mut u);
    let texts = drawn_texts(&mut u);
    let half = (W - 8.0) / 2.0;
    // (field, variable shown in its place, right edge of the field: full width or half)
    let fields = [
        ("fontFamily", "Body font", W),
        ("fontStyle", "Body weight", half),
        ("fontSize", "Body size", W),
        ("lineHeight", "Body leading", half),
        ("letterSpacing", "Body tracking", W),
    ];
    let at: Vec<f32> = fields.iter().map(|(_, name, _)| text_at(&texts, name).y).collect();
    for ((field, name, right), y) in fields.iter().zip(at) {
        assert_eq!(bound_to(&u, field).as_deref(), Some(*name));
        // The chip's detach button sits at its right end.
        click(&mut u, Pos2::new(left + right - 11.0, y));
        assert_eq!(bound_to(&u, field), None, "{field} is detached");
    }
    assert!(u.app.ui.style_picker.is_some(), "the editor stays open");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

#[test]
fn the_weight_menu_binds_a_number_variable_as_font_weight() {
    let mut u = text_variables_session(false);
    let left = editor_left(&mut u);
    let in_editor = |u: &mut crate::layers_drag_tests::Ui| -> Vec<(String, Pos2)> {
        drawn_texts(u).into_iter().filter(|(_, p)| p.x > left && p.x < left + W).collect()
    };
    let texts = in_editor(&mut u);
    click(&mut u, text_at(&texts, "Regular"));
    let texts = drawn_texts(&mut u);
    click(&mut u, text_at(&texts, "Apply variable"));
    assert!(crate::variable_ui::picker_open(&u.ctx), "the variable picker opens");
    let texts = drawn_texts(&mut u);
    assert!(texts.iter().any(|(t, _)| t == "Body weight"), "string variables are offered");
    assert!(!texts.iter().any(|(t, _)| t == "Body font" || t == "Body leading"), "other fields' variables are not");
    click(&mut u, text_at(&texts, "Body weight number"));
    assert_eq!(bound_to(&u, "fontWeight").as_deref(), Some("Body weight number"));
    assert_eq!(bound_to(&u, "fontStyle"), None);
    let font_style = || {
        let doc = u.app.session.doc().unwrap();
        let Some(StyleKind::Text { style: def, .. }) = doc.style("Body").map(|s| s.kind.clone()) else { panic!("a text style") };
        def.font_style
    };
    assert_eq!(font_style(), "Bold");
    // The chip shows it in the style slot; clicking it lists the string variable too, and picking that
    // replaces the number: fontStyle is bound and fontWeight is not.
    for _ in 0..2 {
        u.frame(vec![]);
    }
    let texts = in_editor(&mut u);
    click(&mut u, text_at(&texts, "Body weight number"));
    assert!(crate::variable_ui::picker_open(&u.ctx), "the chip opens the weight picker");
    let texts = drawn_texts(&mut u);
    assert!(texts.iter().any(|(t, _)| t == "Body weight"), "the string variable is offered beside the number one");
    click(&mut u, text_at(&texts, "Body weight"));
    assert_eq!(bound_to(&u, "fontStyle").as_deref(), Some("Body weight"));
    assert_eq!(bound_to(&u, "fontWeight"), None, "the name replaced the number");
    // The chip's detach button clears the binding.
    for _ in 0..2 {
        u.frame(vec![]);
    }
    let texts = in_editor(&mut u);
    let chip = text_at(&texts, "Body weight");
    click(&mut u, Pos2::new(left + (W - 8.0) / 2.0 - 11.0, chip.y));
    assert_eq!(bound_to(&u, "fontStyle"), None, "the face name is detached");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

#[test]
fn text_style_editor_binds_variables_from_its_fields() {
    let mut u = text_variables_session(false);
    let left = editor_left(&mut u);
    let texts = drawn_texts(&mut u);
    let half = (W - 8.0) / 2.0;
    let size_row = text_at(&texts, "Size").y;
    let spacing = {
        let doc = u.app.session.doc().unwrap();
        let Some(StyleKind::Text { style: def, .. }) = doc.style("Body").map(|s| &s.kind) else { panic!("a text style") };
        def.letter_spacing.label()
    };
    let in_editor: Vec<_> = texts.iter().filter(|(_, p)| p.x > left && p.x < left + W).cloned().collect();
    let spacing_row = text_at(&in_editor, &spacing).y;
    // Size, line height and letter spacing: the variable button at the field's right end.
    for (field, name, x, y) in [
        ("fontSize", "Body size", left + W - 11.0, size_row),
        ("lineHeight", "Body leading", left + half - 11.0, spacing_row),
        ("letterSpacing", "Body tracking", left + W - 11.0, spacing_row),
    ] {
        click(&mut u, Pos2::new(x, y));
        assert!(crate::variable_ui::picker_open(&u.ctx), "{field}: the variable picker opens");
        let texts = drawn_texts(&mut u);
        assert!(!texts.iter().any(|(t, _)| t == "Body weight"), "{field} offers number variables only");
        click(&mut u, text_at(&texts, name));
        assert_eq!(bound_to(&u, field).as_deref(), Some(name));
    }
    // Font and font style: Apply variable at the top of their menus.
    for (field, shown, name) in [("fontFamily", "Inter", "Body font"), ("fontStyle", "Regular", "Body weight")] {
        // The menu's label, not the same name in the Local styles list behind the editor.
        let texts: Vec<_> = drawn_texts(&mut u).into_iter().filter(|(_, p)| p.x > left && p.x < left + W).collect();
        click(&mut u, text_at(&texts, shown));
        let texts = drawn_texts(&mut u);
        click(&mut u, text_at(&texts, "Apply variable"));
        assert!(crate::variable_ui::picker_open(&u.ctx), "{field}: the variable picker opens");
        let texts = drawn_texts(&mut u);
        // "Body size" shows once, on the size field's chip: the picker doesn't list it.
        assert_eq!(texts.iter().filter(|(t, _)| t == "Body size").count(), 1, "{field} does not offer the size variable");
        click(&mut u, text_at(&texts, name));
        assert_eq!(bound_to(&u, field).as_deref(), Some(name));
    }
    let doc = u.app.session.doc().unwrap();
    let Some(StyleKind::Text { style: def, .. }) = doc.style("Body").map(|s| &s.kind) else { panic!("a text style") };
    assert_eq!((def.font_size, def.font_style.as_str()), (18.0, "Bold"), "the style takes the variables' values");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// A session with the effect style "Depth" (a drop shadow), the grid style "Columns" (a column
/// grid), number variables to bind to their fields ("Lift" scoped to effect numbers, "Track" to
/// font sizes) and the editor of `style` open on slot `slot`.
fn effect_grid_session(slot: StyleSlot, style: &str) -> crate::layers_drag_tests::Ui {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "effect", "name": "Depth", "value": [{"type": "dropShadow"}]})).unwrap();
    s.execute("style.create", &json!({"type": "grid", "name": "Columns", "value": [{"kind": "columns", "count": 12, "gutter": 16, "offset": 8}]}))
        .unwrap();
    s.execute("variable.createCollection", &json!({"name": "Space", "modes": ["Base"]})).unwrap();
    for (name, value, scope) in [("Lift", 6, "EFFECT_FLOAT"), ("Track", 4, "FONT_SIZE")] {
        s.execute("variable.create", &json!({"collection": "Space", "name": name, "type": "number", "values": {"Base": value}})).unwrap();
        s.execute("variable.update", &json!({"variable": name, "scopes": [scope]})).unwrap();
    }
    let mut u = crate::layers_drag_tests::Ui::new(s);
    open_for_selection(&mut u.app, slot, Some(style));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.style_picker.as_ref().is_some_and(|p| p.edit.is_some()), "the {style} editor is open");
    u
}

/// The name of the variable on `field` of style `style`.
fn bound_on(u: &crate::layers_drag_tests::Ui, style: &str, field: &str) -> Option<String> {
    let doc = u.app.session.doc().unwrap();
    doc.style(style).unwrap().bound.get(field).map(|v| doc.variables.get(v).map_or_else(|| v.clone(), |x| x.name.clone()))
}

/// Each `(label, field)` row of the open editor of `style` binds `var` from the variable button its
/// row shows on hover (the picker offering `var` and not `not_offered`), then detaches it from its chip.
fn binds_and_detaches_rows(u: &mut crate::layers_drag_tests::Ui, style: &str, rows: &[(&str, &str)], var: &str, not_offered: Option<&str>) {
    let left = editor_left(u);
    let in_editor = |u: &mut crate::layers_drag_tests::Ui| -> Vec<(String, Pos2)> {
        drawn_texts(u).into_iter().filter(|(_, p)| p.x > left && p.x < left + W).collect()
    };
    for (label, field) in rows {
        let y = text_at(&in_editor(u), label).y;
        click(u, Pos2::new(left + W - 13.0, y));
        assert!(crate::variable_ui::picker_open(&u.ctx), "{field}: the variable picker opens");
        let texts = drawn_texts(u);
        if let Some(other) = not_offered {
            assert!(!texts.iter().any(|(t, _)| t == other), "{field} does not offer {other}");
        }
        click(u, text_at(&texts, var));
        assert_eq!(bound_on(u, style, field).as_deref(), Some(var), "{field} is bound");
        for _ in 0..2 {
            u.frame(vec![]);
        }
        // The row shows the variable's chip at its end; a click on it detaches the variable.
        let chip = text_at(&in_editor(u), var);
        assert!((chip.y - y).abs() < 2.0, "{field}: the chip is on its row");
        click(u, chip);
        assert_eq!(bound_on(u, style, field), None, "{field} is detached");
    }
    assert!(u.app.ui.style_picker.is_some(), "the editor stays open");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

#[test]
fn effect_style_editor_binds_and_detaches_a_shadows_offsets_blur_and_spread() {
    let mut u = effect_grid_session(StyleSlot::Effect, "Depth");
    let rows = [("X", "effects/0/offsetX"), ("Y", "effects/0/offsetY"), ("Blur", "effects/0/radius"), ("Spread", "effects/0/spread")];
    // Effect fields offer the variables scoped to effects, not one scoped to font sizes.
    binds_and_detaches_rows(&mut u, "Depth", &rows, "Lift", Some("Track"));
}

#[test]
fn grid_style_editor_binds_and_detaches_a_column_grids_count_gutter_and_offset() {
    let mut u = effect_grid_session(StyleSlot::Grid, "Columns");
    let rows = [("Count", "layoutGrids/0/count"), ("Gutter", "layoutGrids/0/gutter"), ("Offset", "layoutGrids/0/offset")];
    // Layout grid fields take any number variable.
    binds_and_detaches_rows(&mut u, "Columns", &rows, "Track", None);
}

#[test]
fn a_tall_effect_styles_properties_scroll_to_their_last_field_in_a_short_window() {
    let mut s = Session::new();
    let shadows: Vec<_> = (0..8).map(|_| json!({"type": "dropShadow"})).collect();
    s.execute("style.create", &json!({"type": "effect", "name": "Stack", "value": shadows})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "Space", "modes": ["Base"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Space", "name": "Lift", "type": "number", "values": {"Base": 6}})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.screen = vec2(1440.0, 560.0);
    open_for_selection(&mut u.app, StyleSlot::Effect, Some("Stack"));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let left = editor_left(&mut u);
    let in_editor = |u: &mut crate::layers_drag_tests::Ui| -> Vec<(String, Pos2)> {
        drawn_texts(u).into_iter().filter(|(_, p)| p.x > left && p.x < left + W).collect()
    };
    // The buttons below the properties stay in the window.
    let delete = text_at(&in_editor(&mut u), "Delete");
    assert!(delete.y < u.screen.y, "Delete at {} is in the {} pt window", delete.y, u.screen.y);
    // Scrolled to the end, the last shadow's spread row (the first effect: the list shows the top
    // one first) is above the buttons and binds from its variable button.
    let over = Pos2::new(left + W / 2.0, delete.y - 60.0);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: vec2(0.0, -400.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    };
    u.frame(vec![egui::Event::PointerMoved(over)]);
    for _ in 0..6 {
        u.frame(vec![wheel.clone()]);
    }
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let texts = in_editor(&mut u);
    let delete = text_at(&texts, "Delete");
    let last = texts.iter().filter(|(t, p)| t == "Spread" && p.y < delete.y).map(|(_, p)| p.y).fold(f32::MIN, f32::max);
    assert!(last > delete.y - 60.0, "the last Spread row ({last}) shows just above the buttons ({})", delete.y);
    click(&mut u, Pos2::new(left + W - 13.0, last));
    assert!(crate::variable_ui::picker_open(&u.ctx), "the variable picker opens");
    let texts = drawn_texts(&mut u);
    click(&mut u, text_at(&texts, "Lift"));
    assert_eq!(bound_on(&u, "Stack", "effects/0/spread").as_deref(), Some("Lift"));
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

#[test]
fn a_square_grid_shows_its_count_gutter_and_offset_only_when_bound() {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "grid", "name": "Square", "value": [{"kind": "grid", "size": 8}]})).unwrap();
    let g = s.doc().unwrap().style("Square").unwrap().clone();
    let StyleKind::Grid { grids } = &g.kind else { panic!("a grid style") };
    assert!(grid_number_fields(&g, &grids[0], 0).is_empty(), "a square grid has only its size");
    s.execute("variable.createCollection", &json!({"name": "Space", "modes": ["Base"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Space", "name": "Gap", "type": "number", "values": {"Base": 4}})).unwrap();
    s.execute("style.bind", &json!({"style": "Square", "field": "layoutGrids/0/gutter", "variable": "Gap"})).unwrap();
    let g = s.doc().unwrap().style("Square").unwrap().clone();
    let StyleKind::Grid { grids } = &g.kind else { panic!("a grid style") };
    let shown: Vec<String> = grid_number_fields(&g, &grids[0], 0).into_iter().map(|(_, f, _)| f).collect();
    assert_eq!(shown, ["layoutGrids/0/gutter"], "a bound field shows so its chip can detach it");
}

#[test]
fn a_centered_grid_shows_its_offset_only_when_bound() {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "grid", "name": "Mid", "value": [{"kind": "columns", "count": 4, "size": 60, "align": "center"}]}))
        .unwrap();
    let fields = |s: &Session| -> Vec<String> {
        let g = s.doc().unwrap().style("Mid").unwrap().clone();
        let StyleKind::Grid { grids } = &g.kind else { panic!("a grid style") };
        grid_number_fields(&g, &grids[0], 0).into_iter().map(|(_, f, _)| f).collect()
    };
    assert_eq!(fields(&s), ["layoutGrids/0/count", "layoutGrids/0/gutter"], "a centered grid ignores its offset");
    s.execute("variable.createCollection", &json!({"name": "Space", "modes": ["Base"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Space", "name": "Gap", "type": "number", "values": {"Base": 4}})).unwrap();
    s.execute("style.bind", &json!({"style": "Mid", "field": "layoutGrids/0/offset", "variable": "Gap"})).unwrap();
    assert!(fields(&s).contains(&"layoutGrids/0/offset".to_string()), "a bound offset shows so its chip can detach it");
}

#[test]
fn a_fixed_size_grid_counted_zero_shows_auto() {
    let mut s = Session::new();
    let value = json!([{"kind": "columns", "count": 0, "size": 60, "align": "center"}, {"kind": "rows", "count": 0}]);
    s.execute("style.create", &json!({"type": "grid", "name": "Fit", "value": value})).unwrap();
    let g = s.doc().unwrap().style("Fit").unwrap().clone();
    let StyleKind::Grid { grids } = &g.kind else { panic!("a grid style") };
    let count = |i: usize| grid_number_fields(&g, &grids[i], i).into_iter().find(|(l, _, _)| *l == tr("Count")).expect("a Count row").2;
    assert_eq!(count(0), tr("Auto"), "fixed-size columns counted 0 fit as many as there is room for");
    assert_ne!(count(1), tr("Auto"), "a stretched grid has at least one band");
}

/// The label and description of the control that has the keyboard.
fn focused_node(u: &mut crate::layers_drag_tests::Ui) -> (String, String) {
    let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    let node = update.nodes.iter().find(|(id, _)| *id == update.focus).map(|(_, n)| n);
    node.map(|n| (n.label().unwrap_or_default().to_string(), n.description().unwrap_or_default().to_string())).unwrap_or_default()
}

/// Tab until the focused control is named `label` and its description holds `about`.
fn tab_to(u: &mut crate::layers_drag_tests::Ui, label: &str, about: &str) {
    tab_to_nth(u, label, about, 1);
}

/// Tab until the `n`th control named `label` whose description holds `about` has the keyboard.
fn tab_to_nth(u: &mut crate::layers_drag_tests::Ui, label: &str, about: &str, n: usize) {
    let mut seen = 0;
    for _ in 0..200 {
        let (l, d) = focused_node(u);
        if l == label && d.contains(about) {
            seen += 1;
            if seen == n {
                return;
            }
        }
        style_key(u, egui::Key::Tab, egui::Modifiers::NONE);
    }
    panic!("Tab never reached {label:?} ({about}) {n} times");
}

/// The top and bottom of the control that has the keyboard, once a scroll it asked for settled.
fn focused_span(u: &mut crate::layers_drag_tests::Ui) -> (f32, f32) {
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    let node = update.nodes.iter().find(|(id, _)| *id == update.focus).map(|(_, n)| n).expect("a focused control");
    let b = node.bounds().expect("the focused control's bounds");
    (b.y0 as f32, b.y1 as f32)
}

/// Put the keyboard in the open editor's name field (style `name`), then park the pointer away
/// from the editor.
fn focus_editor(u: &mut crate::layers_drag_tests::Ui, name: &str) {
    let left = editor_left(u);
    let field = drawn_texts(u).into_iter().find(|(t, p)| t == name && p.x > left && p.x < left + W).expect("the name field").1;
    click(u, field);
    u.frame(vec![egui::Event::PointerMoved(Pos2::new(2.0, 2.0))]);
}

#[test]
fn a_grid_styles_fields_bind_and_detach_from_the_keyboard() {
    let mut u = effect_grid_session(StyleSlot::Grid, "Columns");
    u.ctx.enable_accesskit();
    // With the pointer away from the editor, its variable buttons still take the keyboard.
    focus_editor(&mut u, "Columns");
    tab_to(&mut u, "Apply variable", "Gutter");
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(crate::variable_ui::picker_open(&u.ctx), "the variable picker opens for the gutter");
    // The picker has the keyboard: Tab goes to its variables and Enter picks one.
    assert_ne!(focused_node(&mut u).0, "Apply variable", "the keyboard moves into the picker");
    tab_to(&mut u, "Track", "");
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(!crate::variable_ui::picker_open(&u.ctx), "picking closes the variable picker");
    assert_eq!(bound_on(&u, "Columns", "layoutGrids/0/gutter").as_deref(), Some("Track"));
    // The keyboard is back on the field: its chip, named by its variable, says its row and that
    // it detaches.
    let (label, about) = focused_node(&mut u);
    assert!(label == "Track" && about.contains("Gutter"), "the gutter's chip has the keyboard ({label}: {about})");
    assert!(about.contains("detach"), "the chip says it detaches");
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(bound_on(&u, "Columns", "layoutGrids/0/gutter"), None, "the gutter is detached");
    let (label, about) = focused_node(&mut u);
    assert!(label == "Apply variable" && about.contains("Gutter"), "the gutter's button has the keyboard ({label}: {about})");
    // One Escape closes the picker, not the editor, and gives the keyboard back to the field.
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(crate::variable_ui::picker_open(&u.ctx), "the variable picker opens again");
    style_key(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!crate::variable_ui::picker_open(&u.ctx), "Escape closes the variable picker");
    assert!(u.app.ui.style_picker.as_ref().is_some_and(|p| p.edit.is_some()), "the editor stays open");
    let (label, about) = focused_node(&mut u);
    assert!(label == "Apply variable" && about.contains("Gutter"), "the gutter's button has the keyboard again ({label}: {about})");
    assert_eq!(bound_on(&u, "Columns", "layoutGrids/0/gutter"), None, "nothing was bound");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// The editor of a centered column grid style "Mid" whose offset is bound to "Gap".
fn centered_grid_editor() -> crate::layers_drag_tests::Ui {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "grid", "name": "Mid", "value": [{"kind": "columns", "count": 4, "size": 60, "align": "center"}]}))
        .unwrap();
    s.execute("variable.createCollection", &json!({"name": "Space", "modes": ["Base"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Space", "name": "Gap", "type": "number", "values": {"Base": 4}})).unwrap();
    s.execute("style.bind", &json!({"style": "Mid", "field": "layoutGrids/0/offset", "variable": "Gap"})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.ctx.enable_accesskit();
    open_for_selection(&mut u.app, StyleSlot::Grid, Some("Mid"));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.style_picker.as_ref().is_some_and(|p| p.edit.is_some()), "the Mid editor is open");
    u
}

#[test]
fn detaching_a_field_that_leaves_with_its_row_keeps_the_keyboard_and_escape() {
    let mut u = centered_grid_editor();
    focus_editor(&mut u, "Mid");
    tab_to(&mut u, "Gap", "Offset");
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(bound_on(&u, "Mid", "layoutGrids/0/offset"), None, "the offset is detached");
    // A centered grid ignores its offset, so its row is gone: the grid's size takes the keyboard.
    let (label, about) = focused_node(&mut u);
    assert!(
        label == "Apply variable" && about.contains("Columns") && !about.contains("Offset"),
        "the grid's size has the keyboard ({label}: {about})"
    );
    style_key(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(u.app.ui.style_picker.as_ref().is_none_or(|p| p.edit.is_none()), "Escape still closes the editor");
}

#[test]
fn escape_closes_only_a_variable_picker_opened_by_pointer() {
    let mut u = centered_grid_editor();
    let left = editor_left(&mut u);
    let y = text_at(&drawn_texts(&mut u).into_iter().filter(|(_, p)| p.x > left && p.x < left + W).collect::<Vec<_>>(), "Gutter").y;
    click(&mut u, Pos2::new(left + W - 13.0, y));
    assert!(crate::variable_ui::picker_open(&u.ctx), "the variable picker opens for the gutter");
    style_key(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!crate::variable_ui::picker_open(&u.ctx), "Escape closes the variable picker");
    assert!(u.app.ui.style_picker.as_ref().is_some_and(|p| p.edit.is_some()), "the editor stays open");
    style_key(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(u.app.ui.style_picker.as_ref().is_none_or(|p| p.edit.is_none()), "the next Escape closes the editor");
}

#[test]
fn tabbing_to_a_hidden_field_scrolls_its_row_into_view() {
    let mut s = Session::new();
    let shadows: Vec<_> = (0..8).map(|_| json!({"type": "dropShadow"})).collect();
    s.execute("style.create", &json!({"type": "effect", "name": "Stack", "value": shadows})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "Space", "modes": ["Base"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Space", "name": "Lift", "type": "number", "values": {"Base": 6}})).unwrap();
    // The last shadow row's spread (the first effect: the list shows the top one first) is bound.
    s.execute("style.bind", &json!({"style": "Stack", "field": "effects/0/spread", "variable": "Lift"})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.ctx.enable_accesskit();
    u.screen = vec2(1440.0, 560.0);
    open_for_selection(&mut u.app, StyleSlot::Effect, Some("Stack"));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let left = editor_left(&mut u);
    let delete = text_at(&drawn_texts(&mut u).into_iter().filter(|(_, p)| p.x > left && p.x < left + W).collect::<Vec<_>>(), "Delete");
    assert!(delete.y < u.screen.y, "the editor's buttons are in the window");
    let shows = |(top, bottom): (f32, f32), what: &str| {
        assert!(top > 0.0 && bottom < delete.y, "{what} ({top}..{bottom}) shows above the buttons ({})", delete.y)
    };
    focus_editor(&mut u, "Stack");
    // The next to last shadow's spread button, below the properties' fold, comes into view.
    tab_to_nth(&mut u, "Apply variable", "Spread", 7);
    shows(focused_span(&mut u), "the 7th Spread button");
    // So does the last one's chip.
    tab_to(&mut u, "Lift", "Spread");
    shows(focused_span(&mut u), "the last Spread chip");
    // Detached from the keyboard, its button takes the keyboard in view and binds again.
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(bound_on(&u, "Stack", "effects/0/spread"), None);
    shows(focused_span(&mut u), "the last Spread button");
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    tab_to(&mut u, "Lift", "");
    style_key(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(bound_on(&u, "Stack", "effects/0/spread").as_deref(), Some("Lift"));
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// A library "Type" (modes Base and Large) publishing `Lib size` (a font size: 20, 32), `Lib font`
/// (a family) and `Lib color`, saved to `dir`; a file with the text style "Body" on a text layer
/// inside a frame, the library enabled, saved there too. Returns (the library's session, its path,
/// the file's path, the frame, the text layer).
fn library_type_files(dir: &std::path::Path) -> (Session, String, String, figcraft_doc::NodeId, figcraft_doc::NodeId) {
    let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let (library, file) = (path("type.figcraft"), path("site.figcraft"));
    let mut lib = Session::new();
    lib.execute("variable.createCollection", &json!({"name": "Type", "modes": ["Base", "Large"]})).unwrap();
    for (name, ty, values, scope) in [
        ("Lib size", "number", json!({"Base": 20, "Large": 32}), Some("FONT_SIZE")),
        ("Lib font", "string", json!({"Base": "Inter", "Large": "Inter"}), Some("FONT_FAMILY")),
        ("Lib color", "color", json!({"Base": "#FF0000", "Large": "#00FF00"}), None),
    ] {
        lib.execute("variable.create", &json!({"collection": "Type", "name": name, "type": ty, "values": values})).unwrap();
        if let Some(sc) = scope {
            lib.execute("variable.update", &json!({"variable": name, "scopes": [sc]})).unwrap();
        }
    }
    lib.execute("library.publish", &json!({})).unwrap();
    lib.execute("file.saveAs", &json!({"path": library})).unwrap();
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap()["id"].clone();
    let t = s.execute("text.create", &json!({"text": "Hello", "x": 10, "y": 10, "parent": f})).unwrap()["id"].clone();
    s.execute("style.create", &json!({"type": "text", "name": "Body", "value": {"fontFamily": "Inter", "fontStyle": "Regular", "fontSize": 14}}))
        .unwrap();
    s.execute("style.apply", &json!({"ids": [t], "style": "Body"})).unwrap();
    s.execute("library.add", &json!({"path": library})).unwrap();
    s.execute("file.saveAs", &json!({"path": file})).unwrap();
    let id = |v: &serde_json::Value| figcraft_engine::params::id_of(v).unwrap();
    (lib, library, file, id(&f), id(&t))
}

#[test]
fn a_style_field_binds_a_library_variable_from_the_editor() {
    let dir = std::env::temp_dir().join(format!("figcraft-style-library-var-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let (mut lib, library, file, frame_id, text_id) = library_type_files(&dir);
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": file})).unwrap();
    s.execute("select.set", &json!({"ids": [text_id]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    open_for_selection(&mut u.app, StyleSlot::Text, Some("Body"));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let left = editor_left(&mut u);
    let size_row = text_at(&drawn_texts(&mut u), "Size").y;
    click(&mut u, Pos2::new(left + W - 11.0, size_row));
    assert!(crate::variable_ui::picker_open(&u.ctx), "the variable picker opens");
    let texts = drawn_texts(&mut u);
    let shown: Vec<&String> = texts.iter().map(|t| &t.0).collect();
    // The library's variables, under its name, within the field's scopes.
    assert!(texts.iter().any(|(t, _)| t.ends_with(" · Type")), "the library's collection is captioned: {shown:?}");
    assert!(!texts.iter().any(|(t, _)| t == "Lib font" || t == "Lib color"), "other scopes and types aren't offered: {shown:?}");
    click(&mut u, text_at(&texts, "Lib size"));
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);

    let size_of = |s: &Session, id| s.doc().unwrap().node(id).unwrap().kind.text().unwrap().style.font_size;
    let bound_copy = |s: &Session| -> Option<String> {
        let doc = s.doc().unwrap();
        let v = doc.style("Body")?.bound.get("fontSize")?;
        figcraft_engine::library::is_remote_variable(doc, v).then(|| doc.variables.get_by_id(v).map(|x| x.name.clone())).flatten()
    };
    // Bound to a read-only linked copy; the style and its layer take the value.
    assert_eq!(bound_copy(&u.app.session).as_deref(), Some("Lib size"));
    assert_eq!(size_of(&u.app.session, text_id), 20.0);
    // One undo step takes the binding and the copy back.
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(bound_copy(&u.app.session), None);
    assert!(u.app.session.doc().unwrap().variables.variables.is_empty(), "the copy goes with the binding");
    u.app.session.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(bound_copy(&u.app.session).as_deref(), Some("Lib size"));

    // A layer using the style resolves it in its mode.
    let lid = u.app.session.doc().unwrap().libraries.enabled[0].id.clone();
    u.app.session.execute("library.setVariableMode", &json!({"library": lid, "collection": "Type", "mode": "Large", "ids": [frame_id]})).unwrap();
    assert_eq!(size_of(&u.app.session, text_id), 32.0);

    // Saved and reopened, the binding stays; the library's update reaches the layer.
    u.app.session.execute("file.save", &json!({})).unwrap();
    let mut t = Session::new();
    t.execute("file.open", &json!({"path": file})).unwrap();
    assert_eq!(bound_copy(&t).as_deref(), Some("Lib size"));
    assert_eq!(size_of(&t, text_id), 32.0);
    lib.execute("variable.set", &json!({"variable": "Lib size", "mode": "Large", "value": 40})).unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    lib.execute("file.save", &json!({})).unwrap();
    t.execute("library.acceptUpdates", &json!({})).unwrap();
    assert_eq!(bound_copy(&t).as_deref(), Some("Lib size"), "the binding survives the update");
    assert_eq!(size_of(&t, text_id), 40.0);
    let _ = (std::fs::remove_dir_all(&dir), library);
}

/// The picker's 24 pt icon buttons paint their glyphs at 16 pt; a smaller button keeps a smaller one
/// (#2238).
#[test]
fn style_picker_icon_buttons_paint_16pt() {
    use crate::header_icon_size_tests::{painted_rects, paints_icon_at_button_size};
    use crate::icons::Icon;
    for icon in [Icon::Plus, Icon::Detach, Icon::ChevronLeft] {
        let painted = painted_rects(None, |ui| {
            menu_icon(ui, Rect::from_min_size(egui::pos2(20.0, 20.0), vec2(24.0, 24.0)), icon, "x", false);
        });
        assert!(paints_icon_at_button_size(&painted, icon), "{icon:?} is not 16 pt");
    }
}

#[test]
fn fill_opens_the_linked_style_in_its_library_and_reuses_the_tab() {
    let path = std::env::temp_dir().join(format!("figcraft-style-source-{}.figcraft", std::process::id()));
    let mut publisher = Session::new();
    publisher.execute("style.create", &json!({"type": "paint", "name": "Sand", "value": "#ffcc00"})).unwrap();
    publisher.execute("style.create", &json!({"type": "paint", "name": "Ocean", "value": "#00ffff"})).unwrap();
    let sand = publisher.doc().unwrap().style("Sand").unwrap().id.clone();
    let source = publisher.doc().unwrap().style("Ocean").unwrap().id.clone();
    publisher.execute("library.publish", &json!({})).unwrap();
    publisher.execute("file.saveAs", &json!({"path": path})).unwrap();

    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "paint", "name": "Paper", "value": "#ffffff"})).unwrap();
    let local = s.execute("style.create", &json!({"type": "paint", "name": "Ocean", "value": "#ff0000"})).unwrap();
    assert_eq!(local["id"], source.as_str());
    let rect = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": [rect]})).unwrap();
    s.execute("library.add", &json!({"path": path})).unwrap();
    let library = s.doc().unwrap().libraries.enabled[0].id.clone();
    s.execute("library.applyStyle", &json!({"library": library, "style": source, "target": "fill", "ids": [rect]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let follow = |u: &mut crate::layers_drag_tests::Ui, grid| {
        u.app.ui.style_grid = grid;
        open_for_selection(&mut u.app, StyleSlot::Fill, None);
        let button = crate::panel_width_tests::control(u, egui::accesskit::Role::Button, "Open style in library").unwrap();
        click(u, button);
        assert_eq!(u.app.session.docs.len(), 2);
        assert_eq!(u.app.session.active, 1);
        u.app.ui.style_picker.as_ref().and_then(|p| p.edit.clone())
    };
    let edit = follow(&mut u, false).unwrap();
    assert_eq!((&edit.id, edit.name.as_str()), (&source, "Ocean"));
    u.app.run("style.update", json!({"style": sand, "name": source})).unwrap();
    let paint = text_at(&drawn_texts(&mut u), "00FFFF  100%");
    click(&mut u, paint);
    assert!(matches!(&u.app.ui.picker, Some(PickerTarget::Style { id, .. }) if id == &source));
    // A description typed in the source's editor stays in the source when the consumer comes back
    // to the front with the editor still open.
    u.app.ui.style_picker.as_mut().and_then(|p| p.edit.as_mut()).unwrap().description = "From the library".into();
    u.app.run("doc.switch", json!({"index": 0})).unwrap();
    u.frame(vec![]);
    assert!(u.app.ui.style_picker.is_none(), "the editor closes with its file");
    assert!(u.app.ui.picker.is_none(), "its paint editor closes too");
    let description = |u: &crate::layers_drag_tests::Ui, i: usize| by_id(&u.app.session.docs[i].doc, &source).unwrap().description.clone();
    assert_eq!((description(&u, 0), description(&u, 1)), (String::new(), "From the library".into()));

    // An unsaved rename shows, and an earlier style named as the target's id is not it.
    u.app.run("doc.switch", json!({"index": 1})).unwrap();
    assert!(by_id(u.app.session.doc().unwrap(), &sand).unwrap().description.is_empty());
    u.app.run("style.update", json!({"style": source, "name": "Renamed"})).unwrap();
    u.app.run("doc.switch", json!({"index": 0})).unwrap();
    let edit = follow(&mut u, true).unwrap();
    assert_eq!((&edit.id, edit.name.as_str()), (&source, "Renamed"));

    // The source tab in a window of its own: that window comes to the front with the editor.
    u.ctx.set_embed_viewports(false);
    let window = crate::windows::open(&mut u.app, &u.ctx, Some(1), None, None).unwrap();
    u.app.windows.focused = 0;
    u.frame(vec![]);
    // Even from Home: the window leaves it for the editor, as a tab click does.
    crate::windows::as_window(&mut u.app, window, |app| app.ui.home = true).unwrap();
    open_for_selection(&mut u.app, StyleSlot::Fill, None);
    let button = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Open style in library").unwrap();
    click(&mut u, button);
    assert_eq!(u.app.session.docs.len(), 2, "the tab is reused");
    assert!(u.app.ui.style_picker.is_none(), "the consumer's window opens no editor");
    assert_eq!(u.app.windows.focused, window);
    let draw_source = |u: &mut crate::layers_drag_tests::Ui| {
        let viewport_id = crate::windows::viewport(window);
        let mut input = RawInput { viewport_id, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, u.screen)), ..Default::default() };
        input.viewports.insert(viewport_id, Default::default());
        let mut output = u.ctx.run_ui(input, |ui| crate::windows::draw(&mut u.app, window, ui));
        output.textures_delta.clear();
        crate::windows::as_window(&mut u.app, window, |app| app.ui.style_picker.take().and_then(|p| p.edit)).unwrap()
    };
    let edit = draw_source(&mut u).unwrap();
    assert_eq!((&edit.id, edit.name.as_str()), (&source, "Renamed"));
    assert_eq!(crate::windows::as_window(&mut u.app, window, |app| app.ui.home), Some(false));

    // A deleted source style is reported, not opened.
    crate::windows::as_window(&mut u.app, window, |app| app.run("style.delete", json!({"style": source})).unwrap());
    open_for_selection(&mut u.app, StyleSlot::Fill, None);
    let button = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Open style in library").unwrap();
    click(&mut u, button);
    assert!(draw_source(&mut u).is_none());
    let message = crate::windows::as_window(&mut u.app, window, |app| app.ui.toast.as_ref().map(|(message, _)| message.clone())).flatten();
    assert_eq!(message.as_deref(), Some("The style is no longer in this library"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_reopened_files_text_styles_picker_lists_its_librarys_styles_without_the_assets_tab() {
    let dir = std::env::temp_dir().join(format!("figcraft-picker-library-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let (library, file) = (dir.join("ds.figcraft"), dir.join("site.figcraft"));
    let mut publisher = Session::new();
    publisher.execute("style.create", &json!({"type": "text", "name": "Display", "value": {"fontFamily": "Inter", "fontSize": 48}})).unwrap();
    publisher.execute("library.publish", &json!({})).unwrap();
    publisher.execute("file.saveAs", &json!({"path": library})).unwrap();
    let mut site = Session::new();
    site.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0})).unwrap();
    site.execute("style.create", &json!({"type": "text", "name": "Body", "value": {"fontFamily": "Inter", "fontSize": 14}})).unwrap();
    site.execute("library.add", &json!({"path": library})).unwrap();
    site.execute("file.saveAs", &json!({"path": file})).unwrap();

    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path": file})).unwrap();
    let text = reopened.doc().unwrap().nodes().find(|n| matches!(n.kind, figcraft_doc::NodeKind::Text(_))).unwrap().id;
    reopened.execute("select.set", &json!({"ids": [text]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(reopened);
    open_for_selection(&mut u.app, StyleSlot::Text, None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let texts = drawn_texts(&mut u);
    let _ = std::fs::remove_dir_all(&dir);
    let (display, body) = ("48/Auto", "14/Auto");
    let shows = |texts: &[(String, Pos2)], s: &str| texts.iter().any(|(t, _)| t == s);
    assert!(shows(&texts, display) && shows(&texts, body), "every source by default: {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>());

    let choose = |u: &mut crate::layers_drag_tests::Ui, from: &str, to: &str| {
        let at = text_at(&drawn_texts(u), from);
        u.button(at, true);
        u.button(at, false);
        let texts = drawn_texts(u);
        let item = texts.iter().rev().find(|(t, _)| t.trim_start_matches(['✓', ' ']) == to).unwrap_or_else(|| panic!("{to} in the menu")).1;
        u.button(item, true);
        u.button(item, false);
        drawn_texts(u)
    };
    let texts = choose(&mut u, "All libraries", "This file");
    assert!(shows(&texts, body) && !shows(&texts, display), "This file: its own styles only");
    let texts = choose(&mut u, "This file", "Untitled");
    assert!(shows(&texts, display) && !shows(&texts, body), "a library: its styles only");
    assert!(u.app.ui.style_picker.is_some(), "choosing a source keeps the picker open");
}

#[test]
fn a_library_that_cant_be_read_is_tried_again_only_after_the_refresh_interval() {
    let mut s = Session::new();
    s.doc_mut().unwrap().libraries_mut().enabled.push(figcraft_doc::LibraryLink {
        id: "elsewhere".into(),
        name: "Elsewhere".into(),
        path: "file://server/share/ds.figcraft".into(),
        relative: String::new(),
        version: 0,
    });
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let checked = |u: &crate::layers_drag_tests::Ui| u.ctx.data(|d| d.get_temp::<f64>(Id::unique("asset_libraries_checked")));
    u.frame(vec![]);
    let first = checked(&u).expect("the first frame tries the library");
    for _ in 0..10 {
        u.frame(vec![]);
    }
    assert_eq!(checked(&u), Some(first), "a refused library doesn't make every frame read again");
}

/// A selected rectangle (a text layer for [`StyleSlot::Text`]) with `count` styles of `slot`'s
/// kind, named "{folder}Style 00", "{folder}Style 01", …, and the one at `applied` linked to it.
fn many_styles(slot: StyleSlot, folder: &str, count: usize, applied: Option<usize>) -> crate::layers_drag_tests::Ui {
    let mut s = Session::new();
    let id = if slot == StyleSlot::Text {
        s.execute("text.create", &json!({"x": 0, "y": 0, "text": "Hello"})).unwrap()["id"].clone()
    } else {
        s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone()
    };
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    for i in 0..count {
        let name = format!("{folder}Style {i:02}");
        let q = if slot == StyleSlot::Text {
            json!({"type": "text", "name": name, "from": id})
        } else {
            json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": "#0D99FF"}]})
        };
        s.execute("style.create", &q).unwrap();
    }
    if let Some(i) = applied {
        let mut q = json!({"ids": [id], "style": format!("{folder}Style {i:02}")});
        if slot.paints() {
            q["target"] = json!(slot.key());
        }
        s.execute("style.apply", &q).unwrap();
    }
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u
}

/// Open the picker for `slot` of the selection and let it settle (it lays out unseen first).
fn open_settled(u: &mut crate::layers_drag_tests::Ui, slot: StyleSlot) {
    open_for_selection(&mut u.app, slot, None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

/// The open picker's row (or tile) of the style `name`, and the bottom of the search field over
/// its list, as `(row top, row bottom, list top)`.
fn row_in_list(u: &mut crate::layers_drag_tests::Ui, name: &str) -> (f32, f32, f32) {
    use egui::accesskit::Role;
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let row = nodes.iter().map(|(_, n)| n).find(|n| n.role() == Role::RadioButton && n.label() == Some(name));
    let b = row.unwrap_or_else(|| panic!("no picker row {name:?}")).bounds().expect("row bounds");
    let search_label = if u.app.ui.style_picker.as_ref().unwrap().slot.paints() { "Search color styles and variables" } else { "Search" };
    let search = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == Role::TextInput && n.label() == Some(search_label))
        .and_then(|n| n.bounds())
        .expect("the search field over the list");
    (b.y0 as f32, b.y1 as f32, search.y1 as f32)
}

/// Whether the open picker's row of the style `name` is marked as the one in use.
fn marked(u: &mut crate::layers_drag_tests::Ui, name: &str) -> bool {
    use egui::accesskit::{Role, Toggled};
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let row = nodes.iter().map(|(_, n)| n).find(|n| n.role() == Role::RadioButton && n.label() == Some(name));
    row.unwrap_or_else(|| panic!("no picker row {name:?}")).toggled() == Some(Toggled::True)
}

/// The height of the list's viewport, under the search field.
const LIST_H: f32 = 320.0;

#[test]
fn colour_and_text_style_pickers_open_with_the_applied_style_in_the_middle_of_the_list() {
    for slot in [StyleSlot::Fill, StyleSlot::Stroke, StyleSlot::Text] {
        for grid in [false, true] {
            // Enough styles that the grid scrolls too.
            let mut u = many_styles(slot, "", 160, Some(80));
            u.app.ui.style_grid = grid;
            open_settled(&mut u, slot);
            let (top, bottom, list) = row_in_list(&mut u, "Style 80");
            let middle = list + LIST_H / 2.0;
            let off = (top + bottom) / 2.0 - middle;
            assert!(off.abs() <= ROW_H, "{slot:?} grid={grid}: the applied style is centred in the list: {top}..{bottom}, list middle {middle}");
            assert!(marked(&mut u, "Style 80"), "{slot:?} grid={grid}: and marked");
        }
    }
}

#[test]
fn an_applied_style_near_either_end_shows_without_scrolling_past_the_list() {
    for slot in [StyleSlot::Fill, StyleSlot::Text] {
        // Near the top: the list can't scroll above its first row to centre it.
        let mut u = many_styles(slot, "", 60, Some(1));
        open_settled(&mut u, slot);
        let (first, _, list) = row_in_list(&mut u, "Style 00");
        let (top, bottom, _) = row_in_list(&mut u, "Style 01");
        assert!(first >= list && first < list + ROW_H, "{slot:?}: the list starts at its first row ({first}, list top {list})");
        assert!(top > list && bottom < list + LIST_H, "{slot:?}: the applied style is in view: {top}..{bottom}");
        // Near the bottom: nor below its last.
        let mut u = many_styles(slot, "", 60, Some(58));
        open_settled(&mut u, slot);
        let (_, last, list) = row_in_list(&mut u, "Style 59");
        let (top, bottom, _) = row_in_list(&mut u, "Style 58");
        assert!(
            last > list + LIST_H - TEXT_ROW_H && last <= list + LIST_H + ROW_H,
            "{slot:?}: the list ends at its last row ({last}, list top {list})"
        );
        assert!(top > list && bottom <= list + LIST_H + ROW_H, "{slot:?}: the applied style is in view: {top}..{bottom}");
    }
}

#[test]
fn with_no_style_applied_the_picker_opens_at_the_top_of_the_list() {
    for slot in [StyleSlot::Fill, StyleSlot::Text] {
        // Opened once at a style far down the list, closed, then opened with none applied.
        let mut u = many_styles(slot, "", 60, Some(50));
        open_settled(&mut u, slot);
        let (top, _, list) = row_in_list(&mut u, "Style 50");
        assert!(top > list && top < list + LIST_H, "{slot:?}: first opened at the applied style");
        u.app.ui.style_picker = None;
        u.frame(vec![]);
        let ids = u.app.session.selection();
        u.app.run("style.detach", json!({"ids": ids, "which": slot.key()}));
        open_settled(&mut u, slot);
        let (first, _, list) = row_in_list(&mut u, "Style 00");
        assert!(first >= list && first < list + ROW_H, "{slot:?}: the list opens at its top, not where it was left ({first}, list top {list})");
        assert!(!marked(&mut u, "Style 50"));
    }
}

#[test]
fn an_applied_style_in_a_collapsed_folder_opens_its_folder() {
    let mut u = many_styles(StyleSlot::Fill, "Brand/", 60, Some(40));
    u.app.ui.style_folds.insert("Brand".into());
    open_settled(&mut u, StyleSlot::Fill);
    assert!(!u.app.ui.style_folds.contains("Brand"), "the folder holding the applied style opens");
    let (top, bottom, list) = row_in_list(&mut u, "Brand/Style 40");
    assert!(top > list && bottom < list + LIST_H, "and the style is in view: {top}..{bottom}, list top {list}");
}

/// The marks (paths, meshes, lines and circles) one frame paints inside the style picker.
fn picker_marks(u: &mut crate::layers_drag_tests::Ui) -> Vec<egui::Shape> {
    fn walk(shape: &egui::Shape, area: Rect, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, area, out)),
            egui::Shape::Path(_) | egui::Shape::Mesh(_) | egui::Shape::LineSegment { .. } | egui::Shape::Circle(_)
                if area.contains_rect(shape.visual_bounding_rect()) =>
            {
                out.push(shape.clone())
            }
            _ => {}
        }
    }
    let shapes = u.frame_output(vec![]).shapes;
    let area = u.ctx.memory(|m| m.area_rect(Id::unique("style_picker_area"))).expect("the picker shows");
    let mut out = Vec::new();
    shapes.iter().for_each(|c| walk(&c.shape, area, &mut out));
    out
}

/// Asserts the applied colour style is checked in the grid view as in the list view, and that
/// nothing is checked once the style is detached (#3112).
#[test]
fn the_applied_colour_style_is_checked_in_the_list_and_the_grid() {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    for (name, c) in [("Brand/Primary", "#0D99FF"), ("Brand/Accent", "#FFC700"), ("Danger", "#F24822")] {
        s.execute("style.create", &json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": c}]})).unwrap();
    }
    s.execute("style.apply", &json!({"ids": [r], "style": "Brand/Accent", "target": "fill"})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    // The badge is the picker's only circle (its colour fades in with the popover).
    let marks = |u: &mut crate::layers_drag_tests::Ui, grid: bool| {
        u.app.ui.style_grid = grid;
        open_for_selection(&mut u.app, StyleSlot::Fill, None);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let shapes = picker_marks(u);
        let badges = shapes.iter().filter(|s| matches!(s, egui::Shape::Circle(_))).count();
        (shapes.len(), badges)
    };
    let (list_on, _) = marks(&mut u, false);
    let (grid_on, grid_badges) = marks(&mut u, true);
    assert_eq!(grid_badges, 1, "the grid checks the applied swatch");
    u.app.run("style.detach", json!({"ids": [r], "which": "fill"}));
    let (list_off, _) = marks(&mut u, false);
    let (grid_off, grid_badges_off) = marks(&mut u, true);
    assert_eq!(grid_badges_off, 0, "nothing is checked without a style");
    assert!(list_on > list_off, "the list checks the applied row: {list_on} marks, {list_off} after detaching");
    assert!(grid_on > grid_off + 1, "the badge carries a check: {grid_on} marks, {grid_off} after detaching");
}

#[test]
fn the_stroke_editor_can_share_and_release_weight_from_the_selection() {
    use crate::layers_drag_tests::Ui;
    use egui::accesskit::Role;
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x":0,"y":0,"width":20,"height":20})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"ids":[r],"props":{"strokes":["#ff0000"],"strokeWeight":7}})).unwrap();
    s.execute("style.create", &json!({"type":"stroke","name":"Rules","from":r})).unwrap();
    s.execute("select.set", &json!({"ids":[r]})).unwrap();
    let mut u = Ui::new(s);
    open_for_selection(&mut u.app, StyleSlot::Stroke, Some("Rules"));
    for enabled in [true, false] {
        let p = crate::panel_width_tests::control(&mut u, Role::CheckBox, "Stroke weight").expect("weight checkbox");
        click(&mut u, p);
        let doc = u.app.session.doc().unwrap();
        let style = doc.style("Rules").unwrap();
        assert_eq!(style.stroke_settings.weight.is_some(), enabled);
        assert!(style.stroke_settings.align.is_none());
    }
}
