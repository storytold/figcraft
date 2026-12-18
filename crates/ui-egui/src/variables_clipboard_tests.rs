//! Copying variables in the Local variables window: Cmd/Ctrl+C copies the selected rows, Cmd/Ctrl+V
//! over the window pastes them into the collection shown, in this file or another, as one undo step.

use std::sync::{Arc, Mutex};

use egui::{Event, Modifiers, Pos2, vec2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, text_center};

/// A clipboard that keeps what was copied where the test can read it.
struct Copied(Arc<Mutex<Vec<String>>>);

impl crate::Services for Copied {
    fn clipboard_set_text(&mut self, s: &str) {
        if let Ok(mut copied) = self.0.lock() {
            copied.push(s.to_string());
        }
    }
}

fn click(u: &mut Ui, p: Pos2, m: Modifiers) {
    u.frame_with(vec![Event::PointerMoved(p)], m);
    for pressed in [true, false] {
        u.frame_with(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: m }], m);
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
    click(&mut u, alpha, Modifiers::NONE);
    let gamma = row(&mut u, "gamma");
    click(&mut u, gamma, Modifiers::COMMAND);
    u.frame_with(vec![Event::Copy], Modifiers::COMMAND);
    let text = copied.lock().unwrap().last().cloned().expect("the selection is on the clipboard");

    u.app.run("file.new", json!({}));
    u.app.run("variable.createCollection", json!({"name": "Target"}));
    u.app.run("variable.create", json!({"collection": "Target", "name": "kept", "type": "string", "value": "hi"}));
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let before = variables(&u);
    let kept = row(&mut u, "kept");
    u.frame(vec![Event::PointerMoved(kept)]);
    u.frame_with(vec![Event::Paste(text)], Modifiers::COMMAND);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let pasted = variables(&u);
    assert_eq!(pasted[1..], [source[0].clone(), source[2].clone()], "exactly the two copied, with their names and values");
    let st = u.app.ui.variables.as_ref().unwrap();
    assert_eq!(st.selected.len(), 2, "the pasted variables are selected");

    u.app.run("edit.undo", json!({}));
    assert_eq!(variables(&u), before, "one undo takes both away");
    u.app.run("doc.nextTab", json!({}));
    assert_eq!(variables(&u), source, "the originals stay");
}
