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
    // The caret leaving the query and coming back keeps it dismissed.
    for k in [Key::ArrowLeft, Key::ArrowLeft, Key::ArrowLeft, Key::ArrowRight, Key::ArrowRight, Key::ArrowRight] {
        press(&mut u, k);
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.ds().unwrap().text_edit.as_ref().unwrap().caret, 6);
    assert!(!u.app.ui.board_mention.active(), "still dismissed after the caret left and came back");
    press(&mut u, Key::Enter);
    assert_eq!(text(&u, t).characters, "Ask @a\n", "with the picker closed Enter types a new line");

    // The dismissed `@` deleted and typed again at the same place offers names again.
    for _ in 0..3 {
        press(&mut u, Key::Backspace);
    }
    u.frame(vec![]);
    assert_eq!(text(&u, t).characters, "Ask ");
    u.frame(vec![Event::Text("@a".into())]);
    u.frame(vec![]);
    assert!(u.app.ui.board_mention.active(), "a new @ is not the dismissed one");
}

#[test]
fn enter_right_after_a_mention_types_a_new_line() {
    let (mut u, t) = typing();
    u.app.session.execute("board.mention", &json!({"name": "Ann Lee"})).unwrap();
    let after = "Ask @Ann Lee".chars().count();
    figcraft_engine::textedit::set_caret(&mut u.app.session, after, false).unwrap();
    u.frame(vec![]);
    assert!(!u.app.ui.board_mention.active(), "a mention's @ starts no query");
    press(&mut u, Key::Enter);
    let td = text(&u, t);
    assert_eq!(td.characters, "Ask @Ann Lee\n ");
    assert_eq!(td.mentions().into_iter().map(|(_, n)| n).collect::<Vec<_>>(), ["Ann Lee"], "the mention is left as it was");
}

#[test]
fn a_mention_made_elsewhere_on_the_board_while_the_picker_is_open_is_offered() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let other = NodeId(s.execute("board.sticky", &json!({"x": 400, "y": 0, "text": "@Gus"})).unwrap()["text"].as_u64().unwrap());
    let t = NodeId(s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": ""})).unwrap()["text"].as_u64().unwrap());
    figcraft_engine::textedit::begin(&mut s, t, Some(0), false).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![Event::Text("@g".into())]);
    u.frame(vec![]);
    assert!(u.app.ui.board_mention.names().is_empty(), "nobody is mentioned yet");
    // Someone else makes the other sticky's text a mention.
    let doc = u.app.session.doc_mut().unwrap();
    doc.get_mut(other).unwrap().kind.text_mut().unwrap().mark_mention(0, 4, "Gus", |_| {});
    u.frame(vec![]);
    assert_eq!(u.app.ui.board_mention.names(), ["Gus"]);
    // And then edits it back to plain text: the only mention of Gus is gone.
    let doc = u.app.session.doc_mut().unwrap();
    doc.get_mut(other).unwrap().kind.text_mut().unwrap().replace_range(2, 3, "x");
    u.frame(vec![]);
    assert!(u.app.ui.board_mention.names().is_empty(), "nobody is mentioned any more");
    // A second `@` reuses what was read too: only the first one read the whole board.
    u.frame(vec![Event::Text(" @".into())]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.board_mention.board_scans(), 1, "the board was read once, as the first @ was typed");

    // Its board closed, the picker lets go of the version it kept.
    assert!(u.app.ui.board_mention.holds_document());
    let board = u.app.session.ds().unwrap().uid;
    let index = u.app.session.docs.iter().position(|d| d.uid == board).unwrap();
    u.app.session.execute("file.close", &json!({"index": index, "force": true})).unwrap();
    u.frame(vec![]);
    assert!(!u.app.ui.board_mention.holds_document());
}

#[test]
fn f6_moves_the_keyboard_on_from_a_name_and_the_picker_lets_it_go() {
    let (mut u, _) = typing();
    u.frame(vec![Event::Text("@an".into())]);
    u.frame(vec![]);
    press(&mut u, Key::ArrowDown);
    u.frame(vec![]);
    let option = u.ctx.memory(|m| m.focused());
    assert!(option.is_some() && option != crate::a11y::canvas_id(&u.ctx));
    press(&mut u, Key::F6);
    u.frame(vec![]);
    u.frame(vec![]);
    let now = u.ctx.memory(|m| m.focused());
    assert!(u.app.ui.board_mention.active(), "the picker is still open");
    assert!(now.is_some() && now != option, "the keyboard went on to the next region and stayed there");
}

#[test]
fn the_arrows_give_the_keyboard_to_the_name_they_reach_and_typing_goes_on() {
    let (mut u, t) = typing();
    u.frame(vec![Event::Text("@an".into())]);
    u.frame(vec![]);
    let canvas = crate::a11y::canvas_id(&u.ctx);
    assert!(canvas.is_some() && u.ctx.memory(|m| m.focused()) == canvas, "the canvas has the keyboard while typing");
    press(&mut u, Key::ArrowDown);
    u.frame(vec![]);
    let option = u.ctx.memory(|m| m.focused());
    assert!(option.is_some() && option != canvas, "the name reached has the keyboard");
    assert!(!crate::a11y::field_focused(&u.ctx), "the canvas keys stay on");
    // Typing goes on in the text; a space doesn't pick the name.
    u.frame(vec![Event::Text("n ".into())]);
    u.frame(vec![]);
    assert_eq!(text(&u, t).characters, "Ask @ann ");
    u.frame(vec![Event::Text("@an".into())]);
    u.frame(vec![]);
    press(&mut u, Key::ArrowDown);
    u.frame(vec![]);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(text(&u, t).mentions().len(), 1, "Enter took the name");
    assert_eq!(u.ctx.memory(|m| m.focused()), canvas, "the canvas has the keyboard back");
}

#[test]
fn a_peer_renamed_while_the_picker_is_open_is_offered_by_the_new_name() {
    let (mut h, _) = crate::live_tests::Harness::new();
    h.app.session.execute("file.newBoard", &json!({})).unwrap();
    h.joined();
    h.sync();
    let s = &mut h.app.session;
    let t = NodeId(s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": ""})).unwrap()["text"].as_u64().unwrap());
    figcraft_engine::textedit::begin(s, t, Some(0), false).unwrap();
    figcraft_engine::textedit::insert(s, "@ha").unwrap();
    h.frames(2);
    assert_eq!(h.app.ui.board_mention.names(), ["Hana"], "the person in the live session");
    h.app.session.live_mut().unwrap().peers.get_mut(&1).unwrap().name = "Hanako".into();
    h.frames(2);
    assert_eq!(h.app.ui.board_mention.names(), ["Hanako"]);
}
