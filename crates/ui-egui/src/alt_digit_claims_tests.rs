//! The Alt+digit chords the canvas claims from the UI runtime, which on Windows and Linux takes every other Alt+digit
//! as Alt+numpad character entry, follow the keymap in force: a key given in the Keyboard shortcuts panel reaches its
//! command, a default the user removed goes back to character entry, and Reset all claims the defaults again.

use craft_keymap::Chord;
use egui::{Key, Modifiers};
use figcraft_engine::Session;
use figcraft_engine::keymap::{KEYS, display, primary};

use crate::framework::alt_digit_claims;
use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::click_button;
use crate::shortcuts_tests::{press, user_keys};

const ID: &str = "libraries.open";

fn claimed(spec: &str) -> bool {
    alt_digit_claims().contains(&Chord::parse(spec).expect("a chord"))
}

/// The command's row in the shortcuts panel, as assistive technology names it.
fn row(changed: bool) -> String {
    let title = KEYS.iter().find(|b| b.id == ID).expect("a default binding").title();
    let keys = primary(ID, crate::shortcuts::platform()).map_or_else(|| "No shortcut".to_string(), |k| display(k, crate::shortcuts::platform()));
    format!("{title}, {keys}{}", if changed { ", changed" } else { "" })
}

#[test]
fn the_canvas_claims_the_alt_digit_keys_of_the_keymap_in_force() {
    let _keys = user_keys();
    let mut u = Ui::new(Session::new());
    let defaults = alt_digit_claims();
    assert!(claimed("Alt+3") && !claimed("Alt+5"), "Libraries has Alt+3 by default, and Alt+5 is free: {defaults:?}");

    // Alt+5 recorded in the shortcuts panel is claimed in place of Alt+3, so it runs the command.
    u.app.ui.shortcuts_panel = true;
    u.app.ui.shortcuts_query = "libraries".into();
    click_button(&mut u, &row(false));
    press(&mut u, Key::Num5, Modifiers::ALT);
    assert_eq!(primary(ID, crate::shortcuts::platform()), Some("Alt+5"), "the panel recorded Alt+5");
    assert!(claimed("Alt+5") && !claimed("Alt+3"));
    // Escape lets the command go, then closes the panel.
    press(&mut u, Key::Escape, Modifiers::NONE);
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert!(!u.app.ui.shortcuts_panel && !u.app.ui.libraries);
    // The runtime goes by the keys a pass declared from the next frame on.
    u.frame(vec![]);
    press(&mut u, Key::Num5, Modifiers::ALT);
    assert!(u.app.ui.libraries, "Alt+5 opens Libraries");

    // A default Alt+digit the user removed goes back to character entry.
    u.app.ui.shortcuts_panel = true;
    click_button(&mut u, &row(true));
    press(&mut u, Key::Escape, Modifiers::NONE);
    click_button(&mut u, "Remove shortcut");
    assert!(primary(ID, crate::shortcuts::platform()).is_none());
    assert!(!claimed("Alt+3") && !claimed("Alt+5"));

    click_button(&mut u, "Reset all");
    assert_eq!(alt_digit_claims(), defaults, "Reset all claims the defaults again");
}
