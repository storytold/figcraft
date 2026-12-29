//! Managing a command's shortcut from the Actions palette (#3119): a command row's context menu
//! assigns a key (recorded in the Keyboard shortcuts panel, which asks before taking another
//! command's key), removes it, and resets it. The keys are the process's, so one test does it all
//! and leaves the defaults as it found them; it only moves keys of a command that has none by
//! default.

use egui::{Key, Modifiers};
use figcraft_engine::Session;
use figcraft_engine::keymap::{is_custom, primary};

use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::click_button;
use crate::shortcuts_tests::press;

const ID: &str = "edit.copyAsCss";
const KEY: &str = "Alt+Shift+F7";
const ALT_SHIFT: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };

fn key_of(id: &str) -> Option<&'static str> {
    primary(id, crate::shortcuts::platform())
}

/// The labels the window shows to assistive technology.
fn labels(u: &mut Ui) -> Vec<String> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    update.nodes.iter().filter_map(|(_, n)| n.label().map(str::to_string)).collect()
}

/// Open the palette on the command's row and its context menu from the keyboard; the menu's items.
fn open_menu(u: &mut Ui) -> Vec<String> {
    crate::menus::set_palette(&mut u.app.ui, true);
    u.app.ui.palette = Some("Copy as CSS".into());
    u.frame(vec![]);
    let first = crate::menus::palette_sections(&u.app, "Copy as CSS", crate::menus::PaletteTab::All)
        .into_iter()
        .flat_map(|(_, rows)| rows)
        .next()
        .map(|r| r.key);
    assert_eq!(first.as_deref(), Some("command:edit.copyAsCss"), "the command's row is highlighted");
    press(u, Key::F10, Modifiers::SHIFT);
    let items = ["Assign shortcut…", "Remove shortcut", "Reset shortcut"];
    let shown = labels(u);
    items.iter().filter(|i| shown.iter().any(|l| l == *i)).map(|i| i.to_string()).collect()
}

#[test]
fn a_command_rows_menu_assigns_removes_and_resets_its_shortcut() {
    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = Ui::new(Session::new());
    assert!(key_of(ID).is_none() && !is_custom(ID), "{ID} has no key by default");

    // Without a key there's nothing to remove or reset.
    assert_eq!(open_menu(&mut u), ["Assign shortcut…"]);
    click_button(&mut u, "Assign shortcut…");
    assert!(u.app.ui.palette.is_none(), "assigning leaves the palette for the shortcuts panel");
    assert!(u.app.ui.shortcuts_panel);
    assert!(u.app.ui.shortcut_rebind.as_ref().is_some_and(|r| r.id == ID && r.recording), "its row records");

    // A key another command has is asked about first, and nothing changes until then.
    press(&mut u, Key::K, Modifiers::COMMAND);
    assert!(u.app.ui.palette.is_none(), "the recorder took the key");
    assert!(u.app.ui.shortcut_rebind.as_ref().is_some_and(|r| r.taken.is_some()));
    click_button(&mut u, "Cancel");
    assert!(key_of(ID).is_none());
    assert_eq!(key_of("app.actions"), Some("Cmd+K"), "Actions keeps its key");

    // A free key is taken and kept in the preferences.
    u.app.ui.shortcuts_panel = false;
    u.frame(vec![]);
    open_menu(&mut u);
    click_button(&mut u, "Assign shortcut…");
    press(&mut u, Key::F7, ALT_SHIFT);
    assert_eq!(key_of(ID), Some(KEY));
    assert!(u.app.session.prefs.shortcuts.contains_key(ID), "kept in the preferences");
    u.app.ui.shortcuts_panel = false;
    u.frame(vec![]);

    // Remove: no key, and the palette stays open.
    assert_eq!(open_menu(&mut u), ["Assign shortcut…", "Remove shortcut", "Reset shortcut"]);
    click_button(&mut u, "Remove shortcut");
    assert!(key_of(ID).is_none(), "removed");
    assert!(u.app.ui.palette.is_some(), "the palette stays open");
    // With no default key, no key is the default again: nothing left to remove or reset.
    assert_eq!(open_menu(&mut u), ["Assign shortcut…"]);

    // Reset: back to the default (none).
    u.app.run("pref.shortcut", serde_json::json!({"id": ID, "keys": [KEY]}));
    assert_eq!(open_menu(&mut u), ["Assign shortcut…", "Remove shortcut", "Reset shortcut"]);
    click_button(&mut u, "Reset shortcut");
    assert!(key_of(ID).is_none() && !is_custom(ID) && !u.app.session.prefs.shortcuts.contains_key(ID));

    // An id no command has opens nothing.
    crate::menus::shortcut_action(&mut u.app, "nope.nope", crate::menus::ShortcutAction::Assign);
    assert!(u.app.ui.palette.is_some() && !u.app.ui.shortcuts_panel, "nothing to record for an unknown id");
}
