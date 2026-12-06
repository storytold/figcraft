//! The Typography section's Type settings popover in the whole app: Escape closes it and keeps the
//! selection (unless it cancels an axis drag), it closes with the Typography section it opens from,
//! and a taller tab neither moves it nor changes its height.

use egui::{Event, Key, PointerButton, Pos2, Shape, vec2};
use serde_json::json;

use figcraft_doc::NodeKind;

use crate::live_tests::Harness;

/// A press and release of Escape (a second press with no release between reads as a key repeat).
fn escape() -> Vec<Event> {
    let key = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    vec![key(true), key(false)]
}

/// The harness with a text layer selected and its Type settings opened from their button.
fn opened() -> (Harness, figcraft_doc::NodeId) {
    opened_with(json!({}))
}

/// [`opened`] with the text layer's `props`.
fn opened_with(props: serde_json::Value) -> (Harness, figcraft_doc::NodeId) {
    let (mut h, _) = Harness::new();
    let text = h.app.session.execute("text.create", &json!({"text": "Type", "props": props})).unwrap();
    let text = figcraft_doc::NodeId(text["id"].as_u64().unwrap_or_default());
    h.app.session.execute("select.set", &json!({"ids": [text]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.type_settings_button.expect("the Typography section shows its Type settings button");
    h.click(btn.center());
    // Each tab is measured on a frame of its own before it shows.
    h.frames(4);
    assert!(h.app.ui.type_settings.is_some(), "the button opens Type settings");
    (h, text)
}

/// An installed variable font with a weight axis (family, a visible axis's name), if any.
fn variable_font() -> Option<(String, String)> {
    figcraft_text::scan_system_fonts();
    ["Bahnschrift", "Segoe UI Variable", "Roboto Flex", "Inter", "Cantarell", "Source Sans 3", "Open Sans", "Noto Sans"]
        .into_iter()
        .filter_map(|fam| figcraft_text::find_face(fam, "Regular").filter(|f| f.family.eq_ignore_ascii_case(fam) && f.is_variable()))
        .find_map(|f| f.axes.iter().find(|a| !a.hidden && a.tag == "wght").map(|a| (f.family.clone(), a.name.clone())))
}

/// Where the text `label` was painted inside the open popover: (its left edge, its centre).
fn painted(h: &mut Harness, label: &str) -> (f32, Pos2) {
    let rect = card(h);
    h.frames(1)
        .iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label && rect.contains(t.pos) => Some((t.pos.x, t.pos + t.galley.size() / 2.0)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label} is painted in the popover"))
}

fn card(h: &Harness) -> egui::Rect {
    h.app.ui.type_settings.as_ref().map(|s| s.pop.rect).expect("Type settings are open")
}

#[test]
fn a_taller_tab_neither_moves_nor_resizes_type_settings() {
    let Some((family, _)) = variable_font() else {
        eprintln!("no variable font installed; skipping");
        return;
    };
    let (mut h, _) = opened_with(json!({"fontFamily": family}));
    // Reopened on the Variable tab (it opens on the last one chosen), which needn't be the tallest.
    let (_, at) = painted(&mut h, "Variable");
    h.click(at);
    let btn = h.app.ui.type_settings_button.expect("the button");
    for _ in 0..2 {
        h.click(btn.center());
        h.frames(4);
    }
    let first = card(&h);
    for tab in ["Basics", "Details", "Variable"] {
        let (_, at) = painted(&mut h, tab);
        h.click(at);
        h.frames(2);
        assert_eq!(card(&h), first, "{tab}: the same place and height");
    }
}

#[test]
fn escape_cancelling_an_axis_drag_keeps_type_settings_open() {
    let Some((family, axis)) = variable_font() else {
        eprintln!("no variable font installed; skipping");
        return;
    };
    let (mut h, text) = opened_with(json!({"fontFamily": family}));
    let (_, at) = painted(&mut h, "Variable");
    h.click(at);
    h.frames(2);
    // The slider follows the axis name's 84 pt column and a 6 pt gap.
    let (left, label) = painted(&mut h, &axis);
    let from = Pos2::new(left + 84.0 + 6.0 + 8.0, label.y);
    let press = |pressed| Event::PointerButton { pos: from, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    h.frame(vec![Event::PointerMoved(from), press(true)]);
    for dx in [10.0, 20.0, 30.0] {
        h.frame(vec![Event::PointerMoved(from + vec2(dx, 0.0))]);
    }
    assert!(h.app.ui.text_preview.is_some(), "the drag previews the axis");
    h.frame(escape());
    h.frame(vec![press(false)]);
    h.frames(2);
    assert!(h.app.ui.type_settings.is_some(), "the Escape was the drag's: Type settings stay open");
    assert_eq!(h.app.session.selection(), vec![text], "and the text stays selected");
    let doc = h.app.session.doc().unwrap();
    let NodeKind::Text(t) = &doc.node(text).unwrap().kind else { panic!("a text layer") };
    assert!(t.style.variations.is_empty(), "the cancelled drag set nothing: {:?}", t.style.variations);
    h.frame(escape());
    h.frames(1);
    assert!(h.app.ui.type_settings.is_none(), "the next Escape closes them");
}

#[test]
fn the_type_settings_button_toggles_the_popover() {
    let (mut h, _) = opened();
    let btn = h.app.ui.type_settings_button.expect("the button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.type_settings.is_none(), "the button toggles it shut");
}

#[test]
fn escape_closes_type_settings_and_keeps_the_selection() {
    let (mut h, text) = opened();
    h.frame(escape());
    h.frames(1);
    assert!(h.app.ui.type_settings.is_none(), "Escape closes Type settings");
    assert_eq!(h.app.session.selection(), vec![text], "Escape keeps the selection");
}

#[test]
fn type_settings_close_with_the_typography_section() {
    let (mut h, text) = opened();
    // Deselected without a press (a command, the keyboard): the section goes, and the popover with it.
    h.app.session.execute("select.set", &json!({"ids": []})).unwrap();
    h.frames(2);
    assert!(h.app.ui.type_settings.is_none(), "closed with the section");
    h.app.session.execute("select.set", &json!({"ids": [text]})).unwrap();
    h.frames(2);
    assert!(h.app.ui.type_settings.is_none(), "selecting the text again doesn't reopen it");
}
