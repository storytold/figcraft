//! The @mention picker while typing in board text, driven through egui headless: an `@` offers the
//! names `board.people` lists (not your own), the arrows choose, Enter puts the chosen one in as a
//! mention instead of a new line, and Escape closes the picker and goes on typing.

use egui::{Event, Key, Modifiers};
use figcraft_doc::{NodeId, TextData};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

fn press(u: &mut Ui, key: Key) {
    u.frame(vec![
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
}

fn text(u: &Ui, id: NodeId) -> TextData {
    u.app.session.doc().unwrap().node(id).unwrap().kind.text().unwrap().clone()
}

/// A board with people in its comments and a sticky being typed in, its caret at the end.
fn typing() -> (Ui, NodeId) {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s.execute("comment.add", &json!({"x": 0, "y": -300, "text": "Hi", "author": "Ann Lee"})).unwrap();
    s.execute("comment.add", &json!({"x": 0, "y": -600, "text": "Hi", "author": "Andy"})).unwrap();
    let t = NodeId(s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "Ask "})).unwrap()["text"].as_u64().unwrap());
    figcraft_engine::textedit::begin(&mut s, t, Some(4), false).unwrap();
    (Ui::new(s), t)
}

#[test]
fn an_at_offers_names_and_enter_puts_the_chosen_one_in_as_a_mention() {
    let (mut u, t) = typing();
    u.frame(vec![Event::Text("@an".into())]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.board_mention.names(), ["Andy", "Ann Lee"], "the names starting with what follows the @");
    press(&mut u, Key::ArrowDown);
    press(&mut u, Key::Enter);
    let td = text(&u, t);
    assert_eq!(td.characters, "Ask @Ann Lee ", "Enter took the name, not a new line");
    assert_eq!(td.mentions().into_iter().map(|(_, n)| n).collect::<Vec<_>>(), ["Ann Lee"]);
    assert!(!u.app.ui.board_mention.active(), "the picker closed");
    assert!(u.app.session.ds().unwrap().text_edit.is_some(), "typing goes on");
}

#[test]
fn escape_closes_the_picker_and_keeps_typing() {
    let (mut u, t) = typing();
    u.frame(vec![Event::Text("@a".into())]);
    u.frame(vec![]);
    assert!(u.app.ui.board_mention.active());
    press(&mut u, Key::Escape);
    u.frame(vec![]);
    assert!(!u.app.ui.board_mention.active(), "dismissed for this @");
    assert!(u.app.session.ds().unwrap().text_edit.is_some(), "Escape closed only the picker");
    press(&mut u, Key::Enter);
    assert_eq!(text(&u, t).characters, "Ask @a\n", "with the picker closed Enter types a new line");
}
