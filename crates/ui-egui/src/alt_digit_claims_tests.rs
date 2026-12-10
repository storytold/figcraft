//! The Alt+digit chords the canvas claims from the UI runtime, which on Windows and Linux takes every other Alt+digit
//! as Alt+numpad character entry, follow the keymap in force: a key given in the Keyboard shortcuts panel reaches its
//! command, a default the user removed goes back to character entry, and Reset all claims the defaults again.

use craft_keymap::Chord;
use egui::{Event, Key, Modifiers};
use figcraft_engine::Session;
use figcraft_engine::keymap::{KEYS, display, primary};

use crate::framework::alt_digit_claims;
use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::{click_button, click_button_now};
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

/// Escape lets the chosen command go, then closes the panel; then a frame, as the runtime goes by the keys a pass
/// declared from the next frame on.
fn close_panel(u: &mut Ui) {
    press(u, Key::Escape, Modifiers::NONE);
    press(u, Key::Escape, Modifiers::NONE);
    assert!(!u.app.ui.shortcuts_panel);
    u.frame(vec![]);
}

/// Alt held while 6 and 3 are typed, then let go: Alt+numpad code 63. The text it typed.
fn alt_code_63(u: &mut Ui) -> String {
    let key = |key, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::ALT };
    for digit in [Key::Num6, Key::Num3] {
        u.frame_with(vec![key(digit, true), key(digit, false)], Modifiers::ALT);
    }
    u.frame_with(vec![], Modifiers::NONE);
    u.ctx.input(|i| i.events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.clone()) } else { None }).collect())
}

#[test]
fn the_canvas_claims_the_alt_digit_keys_of_the_keymap_in_force() {
    let _keys = user_keys();
    let mut u = Ui::new(Session::new());
    let defaults = alt_digit_claims();
    assert!(claimed("Alt+3") && !claimed("Alt+5"), "Libraries has Alt+3 by default, and Alt+5 is free: {defaults:?}");

    // Alt+5 pressed in the very next frame after a click on the row is recorded, and runs the command.
    u.app.ui.shortcuts_panel = true;
    u.app.ui.shortcuts_query = "libraries".into();
    click_button_now(&mut u, &row(false));
    press(&mut u, Key::Num5, Modifiers::ALT);
    assert_eq!(primary(ID, crate::shortcuts::platform()), Some("Alt+5"), "the panel recorded Alt+5");
    assert!(claimed("Alt+5") && !claimed("Alt+3"));
    close_panel(&mut u);
    assert!(!u.app.ui.libraries);
    press(&mut u, Key::Num5, Modifiers::ALT);
    assert!(u.app.ui.libraries, "Alt+5 opens Libraries");
    u.app.ui.libraries = false;

    // The default Alt+3, removed, goes back to character entry.
    u.app.ui.shortcuts_panel = true;
    click_button(&mut u, "Reset all");
    click_button(&mut u, &row(false));
    press(&mut u, Key::Escape, Modifiers::NONE);
    click_button(&mut u, "Remove shortcut");
    assert!(primary(ID, crate::shortcuts::platform()).is_none());
    assert!(!claimed("Alt+3"));
    close_panel(&mut u);
    let typed = alt_code_63(&mut u);
    // macOS has no Alt+numpad entry: the runtime types nothing there.
    if cfg!(not(target_os = "macos")) {
        assert_eq!(typed, "?", "Alt+6, Alt+3 types character 63");
    }
    assert!(!u.app.ui.libraries, "Alt+3 runs nothing");

    // Reset all claims the defaults again, so Alt+3 opens Libraries instead of typing.
    u.app.ui.shortcuts_panel = true;
    click_button(&mut u, "Reset all");
    assert_eq!(alt_digit_claims(), defaults, "Reset all claims the defaults again");
    close_panel(&mut u);
    assert_eq!(alt_code_63(&mut u), "", "a claimed Alt+3 types nothing");
    assert!(u.app.ui.libraries, "Alt+3 opens Libraries again");
}
