//! Changing a command's keys in the Keyboard shortcuts panel (#2036): a row records the next key
//! pressed while it has the keyboard, a key another command has is asked about first, and the
//! panel resets one command or all of them. The keys are the process's, so one test does it all
//! and leaves the defaults as it found them; it only ever moves keys between commands that have
//! none by default.

use egui::{Key, Modifiers};
use figcraft_engine::Session;
use figcraft_engine::keymap::{display, primary};
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::click_button;
use crate::shortcuts_tests::press;

const KEY: &str = "Alt+Shift+F9";
const ALT_SHIFT: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };

fn key_of(id: &str) -> Option<&'static str> {
    primary(id, crate::shortcuts::platform())
}

fn recording(u: &Ui) -> bool {
    u.app.ui.shortcut_rebind.as_ref().is_some_and(|r| r.id == "file.versionHistory" && r.recording)
}

fn record_history(u: &mut Ui) {
    let keys =
        key_of("file.versionHistory").map_or_else(|| "No shortcut".to_string(), |k| format!("{}, changed", display(k, crate::shortcuts::platform())));
    click_button(u, &format!("Show version history, {keys}"));
    assert!(recording(u), "a click on the row records its key");
}

#[test]
fn select_island_is_searchable_and_can_be_bound() {
    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = Ui::new(Session::new());
    let results = crate::menus::palette_sections(&u.app, "Select Island", crate::menus::PaletteTab::All);
    assert!(results.into_iter().flat_map(|(_, rows)| rows).any(|r| r.key == "command:vector.edit.selectIsland"));
    u.app.ui.shortcuts_panel = true;
    u.app.ui.shortcuts_query = "select island".into();
    click_button(&mut u, "Select Island, No shortcut");
    press(&mut u, Key::F9, ALT_SHIFT);
    assert_eq!(key_of("vector.edit.selectIsland"), Some(KEY));
    click_button(&mut u, "Reset to default");
}

/// Point 0 of a vector made of two separate triangles selected in edit mode, Select Island on `key`.
fn two_islands(key: &str) -> Ui {
    let mut s = Session::new();
    let r = s.execute("vector.create", &json!({"path": "M 0 0 L 100 0 L 100 100 Z M 200 0 L 300 0 L 300 100 Z", "x": 0, "y": 0})).unwrap();
    s.execute("vector.edit.begin", &json!({"id": r["id"]})).unwrap();
    s.execute("vector.edit.select", &json!({"vertices": [0]})).unwrap();
    s.execute("pref.shortcut", &json!({"id": "vector.edit.selectIsland", "keys": [key], "replace": true})).unwrap();
    Ui::new(s)
}

/// The selected points, after checking all 6 are still there.
fn selected_points(u: &Ui) -> Vec<usize> {
    let edit = u.app.session.ds().unwrap().vector_edit.clone().unwrap();
    let net = figcraft_engine::vectoredit::network(u.app.session.doc().unwrap(), edit.id).unwrap();
    assert_eq!(net.vertices.len(), 6, "nothing was cut");
    edit.vertices
}

#[test]
fn select_island_takes_select_all_points_key_in_edit_mode() {
    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = two_islands("Cmd+A");
    press(&mut u, Key::A, Modifiers::COMMAND);
    let v = selected_points(&u);
    assert!(v.contains(&0) && v.len() == 3, "only the point's island: {v:?}");
    u.app.run("pref.shortcutsReset", json!({}));
}

#[test]
fn select_island_takes_clipboard_keys_instead_of_cutting_or_pasting() {
    use egui::Event;
    let _keys = crate::shortcuts_tests::user_keys();
    let x = Event::Key { key: Key::X, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
    // The desktop shell sends these chords as clipboard events only; the browser sends the key
    // too, which selects, and its clipboard event then does nothing.
    for (key, events, held) in [
        ("Cmd+X", vec![Event::Cut], Modifiers::COMMAND),
        ("Cmd+X", vec![x, Event::Cut], Modifiers::COMMAND),
        ("Shift+Delete", vec![Event::Cut], Modifiers::SHIFT),
        ("Cmd+V", vec![Event::Paste("text".into())], Modifiers::COMMAND),
        ("Cmd+V", vec![Event::PasteImage(Default::default())], Modifiers::COMMAND),
    ] {
        let mut u = two_islands(key);
        u.frame_with(events, held);
        let v = selected_points(&u);
        assert!(v.contains(&0) && v.len() == 3, "{key} selects only the point's island: {v:?}");
        u.app.run("pref.shortcutsReset", json!({}));
    }
}

#[test]
fn the_panel_records_a_chord_the_shell_sends_as_a_clipboard_event() {
    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = Ui::new(Session::new());
    u.app.ui.shortcuts_panel = true;
    u.app.ui.shortcuts_query = "select island".into();
    // Cmd/Ctrl+V is asked about, not pasted on the canvas.
    click_button(&mut u, "Select Island, No shortcut");
    u.frame_with(vec![egui::Event::Paste("pasted".into())], Modifiers::COMMAND);
    assert!(u.app.ui.shortcut_rebind.as_ref().is_some_and(|r| r.taken.is_some()), "the recorder took the paste chord");
    assert!(u.app.session.selection().is_empty(), "nothing was pasted");
    click_button(&mut u, "Cancel");
    click_button(&mut u, "Select Island, No shortcut");
    u.frame_with(vec![egui::Event::Cut], Modifiers::COMMAND);
    click_button(&mut u, "Replace");
    assert_eq!(key_of("vector.edit.selectIsland"), Some("Cmd+X"));
    u.app.run("pref.shortcutsReset", json!({}));
}

#[test]
fn the_panel_records_a_new_shortcut_asks_before_taking_one_and_resets() {
    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = Ui::new(Session::new());
    u.app.ui.shortcuts_panel = true;
    // A command without a key shows in a search.
    u.app.ui.shortcuts_query = "version history".into();
    record_history(&mut u);

    // Another command's key: asked about, and nothing runs it meanwhile.
    press(&mut u, Key::K, Modifiers::COMMAND);
    assert!(u.app.ui.palette.is_none(), "the recorder took the key");
    assert!(u.app.ui.shortcut_rebind.as_ref().is_some_and(|r| r.taken.is_some()));
    click_button(&mut u, "Cancel");
    assert!(u.app.ui.shortcut_rebind.is_none() && key_of("file.versionHistory").is_none());
    assert_eq!(key_of("app.actions"), Some("Cmd+K"), "Actions keeps its key");

    // Keys the canvas keeps are refused with a note; a free one is taken.
    record_history(&mut u);
    press(&mut u, Key::ArrowLeft, Modifiers::NONE);
    assert!(recording(&u) && u.app.ui.shortcut_rebind.as_ref().is_some_and(|r| r.note.is_some()));
    press(&mut u, Key::F9, ALT_SHIFT);
    assert_eq!(key_of("file.versionHistory"), Some(KEY));
    assert!(u.app.session.prefs.shortcuts.contains_key("file.versionHistory"), "kept in the preferences");
    assert!(u.app.ui.shortcut_rebind.as_ref().is_some_and(|r| r.id == "file.versionHistory" && !r.recording), "the command stays chosen");
    click_button(&mut u, "Reset to default");
    assert!(key_of("file.versionHistory").is_none());

    // Escape stops recording, again lets the command go, a third time closes the panel; Tab moves
    // on.
    record_history(&mut u);
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert!(!recording(&u) && u.app.ui.shortcut_rebind.is_some());
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert!(u.app.ui.shortcut_rebind.is_none() && u.app.ui.shortcuts_panel);
    record_history(&mut u);
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert!(!recording(&u));

    // Replace takes the key from the command that had it.
    u.app.run("pref.shortcut", json!({"id": "file.revert", "keys": [KEY]}));
    record_history(&mut u);
    press(&mut u, Key::F9, ALT_SHIFT);
    assert!(key_of("file.versionHistory").is_none(), "asked first");
    click_button(&mut u, "Replace");
    assert_eq!((key_of("file.versionHistory"), key_of("file.revert")), (Some(KEY), None));

    click_button(&mut u, "Reset all");
    assert!(u.app.session.prefs.shortcuts.is_empty() && key_of("file.versionHistory").is_none());
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert!(!u.app.ui.shortcuts_panel, "with no command chosen, Escape closes the panel");
}
