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
    // Every read of the whole board on the way, the picker's own or `board.people`'s, counts.
    let reads = figcraft_engine::board::board_reads;
    let before = reads();
    u.frame(vec![Event::Text("@g".into())]);
    u.frame(vec![]);
    assert!(u.app.ui.board_mention.names().is_empty(), "nobody is mentioned yet");
    assert_eq!(reads(), before + 1, "the first @ read the board");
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
    assert_eq!(reads(), before + 1, "a mention made, a mention gone and a second @ read the board no more");

    // Its board closed, the picker lets go of the version it kept.
    assert!(u.app.ui.board_mention.holds_document());
    let board = u.app.session.ds().unwrap().uid;
    let index = u.app.session.docs.iter().position(|d| d.uid == board).unwrap();
    u.app.session.execute("file.close", &json!({"index": index, "force": true})).unwrap();
    u.frame(vec![]);
    assert!(!u.app.ui.board_mention.holds_document());
}

#[test]
fn your_name_changed_between_two_ats_is_left_out_and_the_old_one_offered() {
    let (mut u, _) = typing();
    u.app.session.execute("pref.userName", &json!({"name": "Ann Lee"})).unwrap();
    u.frame(vec![Event::Text("@an".into())]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.board_mention.names(), ["Andy"], "your own name isn't offered");
    u.app.session.execute("pref.userName", &json!({"name": "Andy"})).unwrap();
    u.frame(vec![Event::Text(" @an".into())]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.board_mention.names(), ["Ann Lee"], "who you are now");
}

#[test]
fn typing_that_takes_away_the_name_with_the_keyboard_gives_it_to_the_one_left() {
    let (mut u, _) = typing();
    u.frame(vec![Event::Text("@an".into())]);
    u.frame(vec![]);
    press(&mut u, Key::ArrowDown);
    u.frame(vec![]);
    let canvas = crate::a11y::canvas_id(&u.ctx);
    let option = u.ctx.memory(|m| m.focused());
    assert!(option.is_some() && option != canvas);
    // "Andy" is first: Ann Lee, the second, has the keyboard. "@ann" leaves only Ann Lee, first.
    u.frame(vec![Event::Text("n".into())]);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.board_mention.names(), ["Ann Lee"]);
    let now = u.ctx.memory(|m| m.focused());
    assert!(now.is_some() && now != canvas && now != option, "the name left has the keyboard");
    assert!(!crate::a11y::field_focused(&u.ctx), "typing goes on");
}

#[test]
fn typing_that_takes_away_a_name_leaves_the_keyboard_where_f6_put_it() {
    let (mut u, _) = typing();
    u.frame(vec![Event::Text("@an".into())]);
    u.frame(vec![]);
    press(&mut u, Key::ArrowDown);
    u.frame(vec![]);
    press(&mut u, Key::F6);
    u.frame(vec![]);
    let elsewhere = u.ctx.memory(|m| m.focused());
    // The text changes while the keyboard is in another region (a command, a peer).
    figcraft_engine::textedit::insert(&mut u.app.session, "n").unwrap();
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.board_mention.names(), ["Ann Lee"]);
    assert_eq!(u.ctx.memory(|m| m.focused()), elsewhere, "the keyboard stays where F6 put it");
}

#[test]
fn a_board_closed_in_another_window_is_let_go_by_that_windows_picker() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s.execute("board.sticky", &json!({"x": 400, "y": 0, "text": "@Gus"})).unwrap();
    let t = NodeId(s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": ""})).unwrap()["text"].as_u64().unwrap());
    let board = s.ds().unwrap().uid;
    let mut u = Ui::new(s);
    // As eframe does where windows are native.
    u.ctx.set_embed_viewports(false);
    let index = u.app.session.docs.iter().position(|d| d.uid == board).unwrap();
    let w = crate::control::handle(&mut u.app, &u.ctx, "window.new", &json!({"index": index})).unwrap()["window"].as_u64().unwrap();
    u.frame(vec![]);
    let holds = |u: &Ui| u.app.windows.list.iter().find(|x| x.id == w).unwrap().pane.ui.board_mention.holds_document();
    crate::windows::as_window(&mut u.app, w, |app| {
        // Another tab keeps the window open once the board closes.
        app.session.execute("file.newBoard", &json!({})).unwrap();
        let k = app.session.docs.iter().position(|d| d.uid == board).unwrap();
        app.session.execute("doc.switch", &json!({"index": k})).unwrap();
        figcraft_engine::textedit::begin(&mut app.session, t, Some(0), false).unwrap();
        figcraft_engine::textedit::insert(&mut app.session, "@g").unwrap();
        crate::board_mention::update_now(app);
    })
    .unwrap();
    assert!(holds(&u), "that window's picker keeps a version of the board");
    crate::windows::as_window(&mut u.app, w, |app| {
        let k = app.session.docs.iter().position(|d| d.uid == board).unwrap();
        app.session.execute("file.close", &json!({"index": k, "force": true})).unwrap();
    })
    .unwrap();
    u.frame(vec![]);
    assert!(u.app.windows.list.iter().any(|x| x.id == w), "the window is still open");
    assert!(!holds(&u), "and its picker let the closed board go");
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
