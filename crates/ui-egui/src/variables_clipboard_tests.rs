//! Copying variables in the Local variables window: Cmd/Ctrl+C copies the selected rows, Cmd/Ctrl+V
//! over the window pastes them into the focused collection or the one shown, in this file or another, as one undo step.

use std::sync::{Arc, Mutex};

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, text_center};

/// A clipboard that keeps what was copied where the test can read it.
struct Copied(Arc<Mutex<Vec<String>>>);

impl crate::Services for Copied {
    fn clipboard_get_text(&mut self) -> Option<String> {
        self.0.lock().ok()?.last().cloned()
    }

    fn clipboard_set_text(&mut self, s: &str) {
        if let Ok(mut copied) = self.0.lock() {
            copied.push(s.to_string());
        }
    }
}

fn click(u: &mut Ui, p: Pos2, button: PointerButton, m: Modifiers) {
    u.frame_with(vec![Event::PointerMoved(p)], m);
    for pressed in [true, false] {
        u.frame_with(vec![Event::PointerButton { pos: p, button, pressed, modifiers: m }], m);
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

fn row(u: &mut Ui, name: &str) -> Pos2 {
    text_center(&flat(&u.frame_output(vec![]).shapes), name)
}

/// The names and default-mode values of the active file's variables, in their stored order.
fn variables(u: &Ui) -> Vec<(String, Option<figcraft_doc::VariableValue>)> {
    let vars = &u.app.session.doc().unwrap().variables;
    vars.variables
        .iter()
        .map(|v| (v.name.clone(), vars.collection_by_id(&v.collection).and_then(|c| v.values.get(&c.modes[0].id)).cloned()))
        .collect()
}

#[test]
fn two_nonadjacent_variables_copied_paste_into_another_files_collection_and_undo_together() {
    cross_file_paste(Paste::OverWindow);
}

#[test]
fn undo_after_paste_with_a_focused_collection_row() {
    cross_file_paste(Paste::FocusedRow);
}

#[test]
fn collection_menu_pastes_the_selected_variables_into_the_clicked_collection() {
    cross_file_paste(Paste::Menu);
}

enum Paste {
    OverWindow,
    FocusedRow,
    Menu,
}

fn cross_file_paste(paste: Paste) {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Source"})).unwrap();
    for (n, v) in [("alpha", 1), ("beta", 2), ("gamma", 3)] {
        s.execute("variable.create", &json!({"collection": "Source", "name": n, "type": "number", "value": v})).unwrap();
    }
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.screen = vec2(1440.0, 900.0);
    u.app.services = Box::new(Copied(copied.clone()));
    u.app.ui.variables = Some(Default::default());
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let source = variables(&u);
    let alpha = row(&mut u, "alpha");
    click(&mut u, alpha, PointerButton::Primary, Modifiers::NONE);
    let gamma = row(&mut u, "gamma");
    click(&mut u, gamma, PointerButton::Primary, Modifiers::COMMAND);
    if matches!(paste, Paste::Menu) {
        click(&mut u, gamma, PointerButton::Secondary, Modifiers::NONE);
        let copy = row(&mut u, "Copy");
        click(&mut u, copy, PointerButton::Primary, Modifiers::NONE);
    } else {
        u.frame_with(vec![Event::Copy], Modifiers::COMMAND);
    }
    let text = copied.lock().unwrap().last().cloned().expect("the selection is on the clipboard");

    u.app.run("file.new", json!({}));
    if !matches!(paste, Paste::OverWindow) {
        u.app.run("variable.createCollection", json!({"name": "Other collection"}));
    }
    u.app.run("variable.createCollection", json!({"name": "Target"}));
    u.app.run("variable.create", json!({"collection": "Target", "name": "kept", "type": "string", "value": "hi"}));
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let before = variables(&u);
    match paste {
        Paste::OverWindow => {
            let kept = row(&mut u, "kept");
            u.frame(vec![Event::PointerMoved(kept)]);
            u.frame_with(vec![Event::Paste(text)], Modifiers::COMMAND);
        }
        Paste::Menu => {
            let target = row(&mut u, "Target");
            click(&mut u, target, PointerButton::Secondary, Modifiers::NONE);
            let paste = row(&mut u, "Paste");
            click(&mut u, paste, PointerButton::Primary, Modifiers::NONE);
        }
        Paste::FocusedRow => {
            let other = row(&mut u, "Other collection");
            click(&mut u, other, PointerButton::Primary, Modifiers::NONE);
            assert!(u.app.ui.variables.as_ref().unwrap().order.is_empty(), "the displayed collection is empty");
            // Tab also visits controls in the app behind the window.
            for _ in 0..200 {
                for pressed in [true, false] {
                    u.frame(vec![Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
                }
                if crate::a11y::focused_name(&u.ctx) == "Target" {
                    break;
                }
            }
            assert!(u.app.ui.variables.as_ref().unwrap().order.is_empty(), "Tab leaves the empty collection displayed");
            assert_eq!(crate::a11y::focused_name(&u.ctx), "Target");
            u.frame_with(vec![Event::Paste(text)], Modifiers::COMMAND);
        }
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let pasted = variables(&u);
    assert_eq!(pasted[1..], [source[0].clone(), source[2].clone()], "exactly the two copied, with their names and values");
    let st = u.app.ui.variables.as_ref().unwrap();
    assert_eq!(st.selected.len(), 2, "the pasted variables are selected");
    let vars = &u.app.session.doc().unwrap().variables;
    assert!(vars.variables.iter().all(|v| v.collection == vars.collection("Target").unwrap().id));

    if matches!(paste, Paste::FocusedRow) {
        assert_eq!(crate::a11y::focused_name(&u.ctx), "Target");
    }
    for pressed in [true, false] {
        u.frame_with(vec![Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND }], Modifiers::COMMAND);
    }
    assert_eq!(variables(&u), before, "one undo takes both away");
    u.app.run("doc.nextTab", json!({}));
    assert_eq!(variables(&u), source, "the originals stay");
}

#[test]
fn menu_and_keyboard_copy_mixed_selections_in_table_order() {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Base"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Base", "name": "inherited", "type": "number", "value": 1})).unwrap();
    s.execute("variable.extendCollection", &json!({"collection": "Base", "name": "Extended"})).unwrap();
    for name in ["first local", "second local"] {
        s.execute("variable.create", &json!({"collection": "Extended", "name": name, "type": "number", "value": 2})).unwrap();
    }
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.app.ui.variables = Some(crate::dialogs::variables_panel::Editor::on(Some("Extended".into())));
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let second = row(&mut u, "second local");
    click(&mut u, second, PointerButton::Primary, Modifiers::NONE);
    let inherited = row(&mut u, "inherited");
    click(&mut u, inherited, PointerButton::Primary, Modifiers::COMMAND);
    for names in [vec!["inherited", "second local"], vec!["inherited", "first local", "second local"]] {
        if names.len() == 3 {
            let first = row(&mut u, "first local");
            click(&mut u, first, PointerButton::Primary, Modifiers::COMMAND);
        }
        u.frame_with(vec![Event::Copy], Modifiers::COMMAND);
        click(&mut u, inherited, PointerButton::Secondary, Modifiers::NONE);
        let copy = row(&mut u, "Copy");
        click(&mut u, copy, PointerButton::Primary, Modifiers::NONE);
        let mut texts = copied.lock().unwrap();
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0], texts[1]);
        let payload: serde_json::Value = serde_json::from_str(&texts[0]).unwrap();
        let rows = payload["figcraftVariables"].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), names);
        texts.clear();
    }
}
