//! The Typography section's Type settings popover in the whole app: Escape closes it and keeps the
//! selection, and it closes with the Typography section it opens from.

use egui::{Event, Key};
use serde_json::json;

use crate::live_tests::Harness;

/// A press and release of Escape (a second press with no release between reads as a key repeat).
fn escape() -> Vec<Event> {
    let key = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    vec![key(true), key(false)]
}

/// The harness with a text layer selected and its Type settings opened from their button.
fn opened() -> (Harness, figcraft_doc::NodeId) {
    let (mut h, _) = Harness::new();
    let text = figcraft_doc::NodeId(h.app.session.execute("text.create", &json!({"text": "Type"})).unwrap()["id"].as_u64().unwrap_or_default());
    h.app.session.execute("select.set", &json!({"ids": [text]})).unwrap();
    h.frames(3);
    let btn = h.app.ui.type_settings_button.expect("the Typography section shows its Type settings button");
    h.click(btn.center());
    h.frames(2);
    assert!(h.app.ui.type_settings.is_some(), "the button opens Type settings");
    (h, text)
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
