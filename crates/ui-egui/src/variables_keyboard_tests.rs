//! The Local variables window from the keyboard alone: Shift+F10 opens the focused row's menu,
//! Escape or a pick gives the keyboard back to the row, Move to moves a group, and Alt+Up and
//! Alt+Down move the variable or the collection whose row has it.

use egui::{Event, Key, Modifiers};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// The window open on "Theme", the first of three collections.
fn window() -> Ui {
    let mut s = Session::new();
    for c in ["Theme", "Second", "Third"] {
        s.execute("variable.createCollection", &json!({"name": c})).unwrap();
    }
    for n in ["color/brand/red", "color/green", "color/blue", "space/small"] {
        s.execute("variable.create", &json!({"collection": "Theme", "name": n, "type": "number", "value": 1})).unwrap();
    }
    let mut u = Ui::new(s);
    u.app.ui.variables = Some(Default::default());
    for _ in 0..10 {
        u.frame(vec![]);
    }
    u
}

fn press(u: &mut Ui, key: Key, m: Modifiers) {
    for pressed in [true, false] {
        u.frame_with(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m }], m);
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

fn keys(u: &mut Ui, keys: &[Key]) {
    for k in keys {
        press(u, *k, Modifiers::NONE);
    }
}

/// The accessible name of what has the keyboard.
fn focused(u: &Ui) -> String {
    crate::a11y::focused_name(&u.ctx)
}

fn tab_to(u: &mut Ui, name: &str) {
    // Tab also goes round the app behind the window.
    for _ in 0..200 {
        press(u, Key::Tab, Modifiers::NONE);
        if focused(u) == name {
            return;
        }
    }
    panic!("Tab never reaches {name}");
}

/// Down, in an open menu, to its item `name`.
fn down_to(u: &mut Ui, name: &str) {
    for _ in 0..20 {
        if focused(u) == name {
            return;
        }
        press(u, Key::ArrowDown, Modifiers::NONE);
    }
    panic!("Down never reaches {name}");
}

fn menu(u: &mut Ui) {
    press(u, Key::F10, Modifiers::SHIFT);
}

fn menu_open(u: &Ui) -> bool {
    egui::Popup::is_any_open(&u.ctx)
}

fn variables(u: &Ui) -> Vec<String> {
    u.app.session.doc().unwrap().variables.variables.iter().map(|v| v.name.clone()).collect()
}

fn collections(u: &Ui) -> Vec<String> {
    u.app.session.doc().unwrap().variables.collections.iter().map(|c| c.name.clone()).collect()
}

#[test]
fn a_rows_menu_opens_from_the_keyboard_and_gives_it_back() {
    for (row, first) in [("Second", "Rename"), ("brand", "Rename group"), ("green", "Edit variable")] {
        let mut u = window();
        tab_to(&mut u, "green");
        keys(&mut u, &[Key::Enter]);
        tab_to(&mut u, row);
        menu(&mut u);
        assert!(menu_open(&u), "{row}: Shift+F10 opens its menu");
        assert_eq!(focused(&u), first, "{row}: the menu's first item has the keyboard");
        keys(&mut u, &[Key::Escape]);
        assert!(!menu_open(&u), "{row}: Escape closes the menu");
        assert_eq!(focused(&u), row, "the row has the keyboard again");
        assert_eq!(u.app.ui.variables.as_ref().unwrap().selected.len(), 1, "{row}: that Escape leaves the selection alone");
        keys(&mut u, &[Key::Escape]);
        assert!(u.app.ui.variables.as_ref().unwrap().selected.is_empty(), "{row}: the next one clears it");
    }
}

#[test]
fn extended_mode_menu_opens_the_import_picker_from_the_keyboard() {
    struct Picker;
    impl crate::Services for Picker {
        fn pick_open(&mut self, title: &str, exts: &[&str]) -> crate::DialogFuture {
            assert_eq!(title, "Import variables");
            assert_eq!(exts, ["json"]);
            Box::pin(std::future::pending())
        }
    }

    let mut u = window();
    u.app.services = Box::new(Picker);
    u.app.run("variable.addMode", json!({"collection": "Theme", "name": "Dark"})).unwrap();
    u.app.run("variable.extendCollection", json!({"collection": "Theme"})).unwrap();
    tab_to(&mut u, "Theme (extended)");
    keys(&mut u, &[Key::Enter]);
    tab_to(&mut u, "Dark");
    menu(&mut u);
    assert_eq!(focused(&u), "Import into this mode…");
    keys(&mut u, &[Key::Escape]);
    assert_eq!(focused(&u), "Dark");
    menu(&mut u);
    keys(&mut u, &[Key::Enter]);
    assert!(u.app.pending_dialog.is_some());
}

#[test]
fn a_collection_moves_one_place_and_keeps_the_keyboard() {
    let mut u = window();
    tab_to(&mut u, "Second");
    press(&mut u, Key::ArrowDown, Modifiers::ALT);
    assert_eq!(collections(&u), ["Theme", "Third", "Second"]);
    assert_eq!(focused(&u), "Second");
    press(&mut u, Key::ArrowDown, Modifiers::ALT);
    assert_eq!(collections(&u), ["Theme", "Third", "Second"], "it is last");
    // From the menu, which has no Move down for the last one.
    menu(&mut u);
    down_to(&mut u, "Move up");
    keys(&mut u, &[Key::ArrowDown]);
    assert_ne!(focused(&u), "Move down");
    keys(&mut u, &[Key::ArrowUp, Key::Enter]);
    assert_eq!(collections(&u), ["Theme", "Second", "Third"]);
    assert_eq!(focused(&u), "Second");
    press(&mut u, Key::ArrowUp, Modifiers::ALT);
    assert_eq!(collections(&u), ["Second", "Theme", "Third"]);
}

#[test]
fn move_to_takes_a_group_where_a_drop_would_in_one_undo_step() {
    let mut u = window();
    let before = variables(&u);
    tab_to(&mut u, "brand");
    menu(&mut u);
    down_to(&mut u, "Move to");
    keys(&mut u, &[Key::ArrowRight]);
    // Every group it can go to, by its full path: not its own place in `color`.
    assert_eq!(focused(&u), "All variables");
    let item = u.ctx.memory(|m| m.focused()).and_then(|id| u.ctx.read_response(id)).unwrap();
    assert!(item.rect.width() < 200.0, "the submenu fits its items: {:?}", item.rect);
    keys(&mut u, &[Key::ArrowDown]);
    assert_eq!(focused(&u), "space");
    keys(&mut u, &[Key::Enter]);
    assert!(!menu_open(&u));
    assert!(variables(&u).contains(&"space/brand/red".to_string()), "{:?}", variables(&u));
    assert_eq!(focused(&u), "brand", "the keyboard goes along with the group");
    u.app.run("edit.undo", json!({}));
    assert_eq!(variables(&u), before, "one undo step");

    tab_to(&mut u, "brand");
    menu(&mut u);
    down_to(&mut u, "Move to");
    keys(&mut u, &[Key::ArrowRight, Key::Enter]);
    assert!(variables(&u).contains(&"brand/red".to_string()), "out of its parent, to the top level: {:?}", variables(&u));
    assert_eq!(focused(&u), "brand");
}

/// Click the item that has the keyboard.
fn click_focused(u: &mut Ui) {
    let pos = u.ctx.memory(|m| m.focused()).and_then(|id| u.ctx.read_response(id)).unwrap().rect.center();
    u.frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

#[test]
fn a_click_in_move_to_gives_the_keyboard_back_to_the_group() {
    let mut u = window();
    tab_to(&mut u, "brand");
    menu(&mut u);
    down_to(&mut u, "Move to");
    keys(&mut u, &[Key::ArrowRight, Key::ArrowDown]);
    click_focused(&mut u);
    assert!(!menu_open(&u));
    assert!(variables(&u).contains(&"space/brand/red".to_string()), "{:?}", variables(&u));
    assert_eq!(focused(&u), "brand");
}

#[test]
fn alt_arrows_move_the_variable_whose_row_has_the_keyboard() {
    let mut u = window();
    tab_to(&mut u, "green");
    press(&mut u, Key::ArrowDown, Modifiers::ALT);
    let at = |u: &Ui, n: &str| variables(u).iter().position(|v| v == n).unwrap();
    assert!(at(&u, "color/green") > at(&u, "color/blue"), "{:?}", variables(&u));
    assert_eq!(focused(&u), "green");
    press(&mut u, Key::ArrowUp, Modifiers::ALT);
    assert!(at(&u, "color/green") < at(&u, "color/blue"), "{:?}", variables(&u));
}

#[test]
fn one_variable_moves_to_a_new_group_of_its_own_and_keeps_the_keyboard() {
    let mut u = window();
    tab_to(&mut u, "green");
    menu(&mut u);
    down_to(&mut u, "Move to new group");
    keys(&mut u, &[Key::Enter]);
    assert!(variables(&u).contains(&"color/New group/green".to_string()), "{:?}", variables(&u));
    assert_eq!(focused(&u), "green");
}

#[test]
fn a_searched_variable_still_shows_after_it_moves_to_a_new_group() {
    let mut u = window();
    // The search field has no name to look for: it comes after the last collection.
    tab_to(&mut u, "Third");
    keys(&mut u, &[Key::Tab]);
    u.frame(vec![Event::Text("color/green".into())]);
    tab_to(&mut u, "green");
    menu(&mut u);
    down_to(&mut u, "Move to new group");
    keys(&mut u, &[Key::Enter]);
    // Its new name, color/New group/green, isn't what was searched for.
    assert!(variables(&u).contains(&"color/New group/green".to_string()), "{:?}", variables(&u));
    assert_eq!(focused(&u), "green");
    assert_eq!(u.app.ui.variables.as_ref().unwrap().selected.len(), 1, "still selected");
}

#[test]
fn a_rename_or_a_delete_from_the_keyboard_leaves_it_on_a_row() {
    let mut u = window();
    tab_to(&mut u, "brand");
    menu(&mut u);
    keys(&mut u, &[Key::Enter, Key::Escape]);
    assert_eq!(focused(&u), "brand", "a rename given up leaves the keyboard on the row");

    menu(&mut u);
    keys(&mut u, &[Key::Enter]);
    u.frame_with(
        vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }],
        Modifiers::COMMAND,
    );
    u.frame(vec![Event::Text("logo".into())]);
    keys(&mut u, &[Key::Enter]);
    assert!(variables(&u).contains(&"color/logo/red".to_string()), "{:?}", variables(&u));
    assert_eq!(focused(&u), "logo", "the renamed group's row");

    menu(&mut u);
    down_to(&mut u, "Delete group");
    keys(&mut u, &[Key::Enter]);
    assert!(!variables(&u).iter().any(|v| v.contains("logo")));
    assert_eq!(focused(&u), "Theme", "its collection's row, as the group is gone");

    tab_to(&mut u, "green");
    menu(&mut u);
    down_to(&mut u, "Delete variable");
    keys(&mut u, &[Key::Enter]);
    assert!(!variables(&u).contains(&"color/green".to_string()));
    assert_eq!(focused(&u), "Theme", "the same for a variable");
}
