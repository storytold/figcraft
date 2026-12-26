//! Pasting into a text edit: characters FigCraft copied keep their formatting, while
//! Shift/Alt+Cmd/Ctrl+V and text from other apps take the style at the caret.
use std::cell::RefCell;
use std::rc::Rc;

use egui::{Event, Key, Modifiers};
use figcraft_doc::{NodeId, TextData};
use figcraft_engine::{Session, textedit};
use serde_json::json;

use crate::layers_drag_tests::Ui;

struct Clipboard(Rc<RefCell<String>>);

impl crate::Services for Clipboard {
    fn clipboard_set_text(&mut self, text: &str) {
        *self.0.borrow_mut() = text.to_string();
    }
    fn clipboard_get_text(&mut self) -> Option<String> {
        Some(self.0.borrow().clone())
    }
}

fn text(u: &Ui, id: NodeId) -> TextData {
    u.app.session.doc().unwrap().node(id).unwrap().kind.text().unwrap().clone()
}

fn layer(s: &mut Session, chars: &str, size: f64, y: f64) -> NodeId {
    NodeId(s.execute("text.create", &json!({"text": chars, "x": 0, "y": y, "props": {"fontSize": size}})).unwrap()["id"].as_u64().unwrap())
}

fn copy_the_bold_word() -> (Ui, NodeId, Rc<RefCell<String>>) {
    let mut s = Session::new();
    let source = layer(&mut s, "Bold plain", 24.0, 0.0);
    let target = layer(&mut s, "Target", 12.0, 100.0);
    textedit::begin(&mut s, source, Some(0), false).unwrap();
    textedit::set_caret(&mut s, 4, true).unwrap();
    s.execute("text.bold", &json!({})).unwrap();
    let mut u = Ui::new(s);
    let clipboard = Rc::new(RefCell::new(String::new()));
    u.app.services = Box::new(Clipboard(clipboard.clone()));
    u.frame(vec![Event::Copy]);
    textedit::end(&mut u.app.session).unwrap();
    textedit::begin(&mut u.app.session, target, Some(6), false).unwrap();
    (u, target, clipboard)
}

#[test]
fn pasting_copied_text_brings_its_formatting() {
    let (mut u, target, clipboard) = copy_the_bold_word();
    assert_eq!(*clipboard.borrow(), "Bold");
    u.frame(vec![Event::Paste("Bold".into())]);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetBold");
    assert_eq!((t.style_at(6).font_style.as_str(), t.style_at(6).font_size), ("Bold", 24.0), "the copied characters keep their look");
    assert_eq!((t.style_at(0).font_style.as_str(), t.style_at(0).font_size), ("Regular", 12.0), "the text around them keeps its own");
}

#[test]
fn alt_cmd_v_pastes_the_characters_in_the_style_at_the_caret() {
    let (mut u, target, _) = copy_the_bold_word();
    let held = Modifiers { alt: true, command: true, mac_cmd: true, ..Modifiers::NONE };
    let v = Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: true, repeat: false, modifiers: held };
    u.frame_with(vec![v], held);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetBold");
    assert_eq!((t.style_at(6).font_style.as_str(), t.style_at(6).font_size), ("Regular", 12.0), "the destination's look");
    assert!(t.runs.is_empty());
}

#[test]
fn text_copied_elsewhere_pastes_in_the_style_at_the_caret() {
    let (mut u, target, _) = copy_the_bold_word();
    u.frame(vec![Event::Paste("From a browser".into())]);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetFrom a browser");
    assert!(t.runs.is_empty(), "nothing FigCraft copied: plain text");
}

fn painted(s: &mut Session, id: NodeId, hex: &str) {
    let paint = figcraft_color::Paint::solid(figcraft_color::Color::from_hex(hex).unwrap());
    s.ds_mut().unwrap().doc_mut().get_mut(id).unwrap().fills = vec![paint];
}

fn color_at(u: &Ui, id: NodeId, i: usize) -> Option<figcraft_color::Color> {
    let n = u.app.session.doc().unwrap().node(id).unwrap();
    let fills = n.kind.text().unwrap().style_at(i).fills.clone().unwrap_or_else(|| n.fills.clone());
    fills.first().and_then(figcraft_color::Paint::solid_color)
}

fn red_source_and_black_target() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let source = layer(&mut s, "Red", 24.0, 0.0);
    let target = layer(&mut s, "Target", 12.0, 100.0);
    painted(&mut s, source, "#FF0000");
    painted(&mut s, target, "#000000");
    let mut u = Ui::new(s);
    u.app.services = Box::new(Clipboard(Rc::new(RefCell::new(String::new()))));
    (u, source, target)
}

#[test]
fn copied_characters_keep_the_colour_of_their_layer() {
    let (mut u, source, target) = red_source_and_black_target();
    textedit::begin(&mut u.app.session, source, Some(0), false).unwrap();
    textedit::set_caret(&mut u.app.session, 3, true).unwrap();
    u.frame(vec![Event::Copy]);
    textedit::end(&mut u.app.session).unwrap();
    textedit::begin(&mut u.app.session, target, Some(6), false).unwrap();
    u.frame(vec![Event::Paste("Red".into())]);
    assert_eq!(text(&u, target).characters, "TargetRed");
    assert_eq!(color_at(&u, target, 6), figcraft_color::Color::from_hex("#FF0000"), "the copied characters stay red");
    assert_eq!(color_at(&u, target, 0), figcraft_color::Color::from_hex("#000000"), "the target's own text stays black");
    assert_eq!(text(&u, target).style_at(6).font_size, 24.0);
}

#[test]
fn a_copied_text_layer_pastes_into_an_edit_with_its_look() {
    let (mut u, source, target) = red_source_and_black_target();
    u.app.session.execute("select.set", &json!({"ids": [source.0]})).unwrap();
    u.frame(vec![Event::Copy]);
    textedit::begin(&mut u.app.session, target, Some(6), false).unwrap();
    u.frame(vec![Event::Paste("Red".into())]);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetRed");
    assert_eq!(t.style_at(6).font_size, 24.0);
    assert_eq!(color_at(&u, target, 6), figcraft_color::Color::from_hex("#FF0000"));
    assert_eq!(t.style_at(0).font_size, 12.0);
}

#[test]
fn shift_cmd_v_pastes_the_characters_in_the_style_at_the_caret() {
    let (mut u, target, _) = copy_the_bold_word();
    let held = Modifiers { shift: true, command: true, mac_cmd: true, ..Modifiers::NONE };
    let v = Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: true, repeat: false, modifiers: held };
    u.frame_with(vec![v], held);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetBold");
    assert!(t.runs.is_empty(), "the destination's look");
}

#[test]
fn shift_insert_is_an_ordinary_paste_and_keeps_the_formatting() {
    let (mut u, target, _) = copy_the_bold_word();
    u.frame_with(vec![Event::Paste("Bold".into())], Modifiers::SHIFT);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetBold");
    assert_eq!(t.style_at(6).font_style, "Bold");
}

#[test]
fn the_chord_matches_the_style_though_its_keys_are_up_by_the_paste() {
    let (mut u, target, _) = copy_the_bold_word();
    let chord = Modifiers { shift: true, command: true, mac_cmd: true, ..Modifiers::NONE };
    let v = Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: true, repeat: false, modifiers: chord };
    u.frame_with(vec![v, Event::Paste("Bold".into())], Modifiers::NONE);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetBold");
    assert!(t.runs.is_empty(), "the destination's look");
}

/// Editing "one two" with chars `a..b` selected, the properties of a bold label copied and other
/// characters on the system clipboard.
fn copied_properties(a: usize, b: usize) -> (Ui, NodeId) {
    let mut s = Session::new();
    let label = layer(&mut s, "Label", 24.0, 0.0);
    s.execute("node.set", &json!({"ids": [label.0], "props": {"fontStyle": "Bold"}})).unwrap();
    s.execute("edit.copyProperties", &json!({"id": label.0})).unwrap();
    let target = layer(&mut s, "one two", 12.0, 100.0);
    textedit::begin(&mut s, target, Some(a), false).unwrap();
    textedit::set_caret(&mut s, b, true).unwrap();
    let mut u = Ui::new(s);
    u.app.services = Box::new(Clipboard(Rc::new(RefCell::new("junk".into()))));
    (u, target)
}

const PROPS_CHORD: Modifiers = Modifiers { alt: true, command: true, mac_cmd: true, ..Modifiers::NONE };

fn props_key() -> Event {
    Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: true, repeat: false, modifiers: PROPS_CHORD }
}

#[test]
fn alt_cmd_v_pastes_copied_properties_onto_the_selected_word() {
    let _keys = crate::shortcuts_tests::user_keys();
    let (mut u, target) = copied_properties(4, 7);
    u.frame_with(vec![props_key()], PROPS_CHORD);
    let t = text(&u, target);
    assert_eq!(t.characters, "one two", "the clipboard's characters stay out");
    assert_eq!(t.style_at(5).font_style, "Bold");
    assert_eq!(t.style_at(0).font_style, "Regular", "only the word changes");
}

#[test]
fn the_browsers_paste_event_with_the_chord_pastes_properties_at_the_caret() {
    let _keys = crate::shortcuts_tests::user_keys();
    let (mut u, target) = copied_properties(2, 2);
    u.frame_with(vec![props_key(), Event::Paste("junk".into())], PROPS_CHORD);
    let t = text(&u, target);
    assert_eq!(t.characters, "one two", "the clipboard's characters stay out");
    assert_eq!(t.style_at(0).font_style, "Bold", "the run at the caret takes the copy");
}

#[test]
fn a_reassigned_paste_properties_shortcut_takes_over_while_editing() {
    let _keys = crate::shortcuts_tests::user_keys();
    let (mut u, target) = copied_properties(4, 7);
    u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "keys": ["Alt+Shift+F9"]}));
    u.frame_with(vec![props_key()], PROPS_CHORD);
    let old_chord = text(&u, target);
    let held = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
    let f9 = Event::Key { key: Key::F9, physical_key: Some(Key::F9), pressed: true, repeat: false, modifiers: held };
    u.frame_with(vec![f9], held);
    let new_chord = text(&u, target);
    // Back to the default before asserting, so a failure leaves no other test with these keys.
    u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "reset": true}));

    assert_eq!(old_chord.characters, "one junk", "the old chord pastes the characters, matching the style");
    assert_eq!(old_chord.style_at(5).font_style, "Regular");
    assert_eq!(new_chord.characters, "one junk", "the new chord pastes no characters");
    assert_eq!(new_chord.style_at(5).font_style, "Bold", "and gives the run at the caret the copied look");
}

#[test]
fn during_a_composition_the_chord_is_the_imes() {
    let _keys = crate::shortcuts_tests::user_keys();
    // On the desktop the chord comes alone; in the browser with a paste event.
    for paste in [None, Some(Event::Paste("junk".into()))] {
        let (mut u, target) = copied_properties(4, 7);
        textedit::preedit(&mut u.app.session, "k", None).unwrap();
        let events = [Some(props_key()), paste, Some(Event::Ime(egui::ImeEvent::Commit("か".into())))];
        u.frame_with(events.into_iter().flatten().collect(), PROPS_CHORD);
        let t = text(&u, target);
        assert_eq!(t.characters, "one か", "only the composition lands, no clipboard characters");
        assert!(t.spans().iter().all(|(_, _, st)| st.font_style != "Bold"), "no properties pasted");
    }
}

#[test]
fn paste_properties_on_cmd_v_takes_the_desktops_paste_event() {
    let _keys = crate::shortcuts_tests::user_keys();
    let cmd = Modifiers { command: true, mac_cmd: true, ..Modifiers::NONE };
    let pressed = Event::ModifiersChanged(cmd);
    let let_go = Event::ModifiersChanged(Modifiers::NONE);
    // The desktop sends Cmd/Ctrl+V as a paste event alone (its keys swallowed), an image paste
    // event for an image, and Cmd/Ctrl can be let go before the frame handles it. A clipboard
    // that answers later hands the payload over in a later frame, the keys up by then; the
    // browser's image paste takes the key away, and its image comes frames later too.
    let mut cases: Vec<(Vec<Event>, Modifiers, Event)> = Vec::new();
    for paste in [Event::Paste("junk".into()), Event::PasteImage(Default::default())] {
        cases.push((vec![pressed.clone(), paste.clone(), let_go.clone()], Modifiers::NONE, let_go.clone()));
        cases.push((vec![pressed.clone(), let_go.clone()], Modifiers::NONE, paste.clone()));
    }
    cases.push((Vec::new(), cmd, Event::PasteImage(Default::default())));
    let mut runs = Vec::new();
    for (request, held, delivered) in cases {
        let (mut u, target) = copied_properties(4, 7);
        u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "keys": ["Cmd+V"], "replace": true}));
        u.frame_with(request, held);
        u.frame_with(vec![delivered], Modifiers::NONE);
        let pasted = text(&u, target);
        u.app.run("edit.undo", json!({}));
        runs.push((pasted, text(&u, target)));
        // Back to the defaults before asserting, so a failure leaves no other test with these keys.
        u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "reset": true}));
        u.app.run("pref.shortcut", json!({"id": "edit.paste", "reset": true}));
    }

    for (pasted, undone) in runs {
        assert_eq!(pasted.characters, "one two", "the clipboard's characters stay out");
        assert_eq!(pasted.style_at(5).font_style, "Bold", "the word takes the copied look");
        assert_eq!(pasted.style_at(0).font_style, "Regular", "only the word");
        assert_eq!((undone.characters.as_str(), undone.style_at(5).font_style.as_str()), ("one two", "Regular"), "one undo takes it back");
    }
}

#[test]
fn input_beside_the_properties_chord_keeps_its_own_meaning() {
    let _keys = crate::shortcuts_tests::user_keys();
    let (mut u, target) = copied_properties(4, 7);
    u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "keys": ["Alt+Shift+F9"]}));
    let held = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
    let f9 = Event::Key { key: Key::F9, physical_key: Some(Key::F9), pressed: true, repeat: false, modifiers: held };
    let x = Event::Key { key: Key::X, physical_key: Some(Key::X), pressed: true, repeat: false, modifiers: Modifiers::NONE };
    // F9 types nothing: the letter typed after it in the same frame is the letter's.
    u.frame_with(vec![f9, x, Event::Text("x".into())], Modifiers::NONE);
    let typed = text(&u, target);
    u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "reset": true}));
    assert_eq!(typed.characters, "one x");
}

#[test]
fn a_rich_paste_beside_the_default_properties_chord_keeps_its_formatting() {
    let _keys = crate::shortcuts_tests::user_keys();
    let (mut u, target, _) = copy_the_bold_word();
    // The target's own look copied: the chord's paste leaves "Target" as it is.
    u.app.session.execute("edit.copyProperties", &json!({"id": target.0})).unwrap();
    // The browser's chord, its key and its own paste event, then an ordinary paste of FigCraft's
    // copied characters, in one frame.
    let chord = [props_key(), Event::Paste("Bold".into()), Event::ModifiersChanged(Modifiers::NONE)];
    u.frame_with(chord.into_iter().chain([Event::Paste("Bold".into())]).collect(), Modifiers::NONE);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetBold");
    assert_eq!((t.style_at(6).font_style.as_str(), t.style_at(6).font_size), ("Bold", 24.0), "the pasted characters keep their look");
}

#[test]
fn a_desktop_paste_after_the_properties_chord_in_one_frame_keeps_its_formatting() {
    let _keys = crate::shortcuts_tests::user_keys();
    let (mut u, target, _) = copy_the_bold_word();
    u.app.session.clipboard.props = Some(json!({"fontSize": 40}));
    u.app.session.clipboard.props_source_doc = u.app.session.ds().unwrap().uid;
    // On the desktop the chord's keys come through, press and release, with no paste event; a plain
    // Cmd/Ctrl+V then comes as a paste event alone.
    let cmd = Modifiers { command: true, mac_cmd: true, ..Modifiers::NONE };
    let release = Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: false, repeat: false, modifiers: PROPS_CHORD };
    u.frame_with(vec![props_key(), release, Event::ModifiersChanged(cmd), Event::Paste("Bold".into())], cmd);
    let t = text(&u, target);
    assert_eq!(t.characters, "TargetBold", "the paste lands");
    assert_eq!(t.style_at(0).font_size, 40.0, "the properties went on the run at the caret");
    assert_eq!((t.style_at(6).font_style.as_str(), t.style_at(6).font_size), ("Bold", 24.0), "the pasted characters keep their look");
}

#[test]
fn a_paste_before_the_properties_chord_in_one_frame_still_lands() {
    let _keys = crate::shortcuts_tests::user_keys();
    let (mut u, target) = copied_properties(4, 7);
    u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "keys": ["Alt+Shift+F9"]}));
    let held = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
    let f9 = Event::Key { key: Key::F9, physical_key: Some(Key::F9), pressed: true, repeat: false, modifiers: held };
    u.frame_with(vec![Event::Paste("junk".into()), f9], held);
    let t = text(&u, target);
    u.app.run("pref.shortcut", json!({"id": "edit.pasteProperties", "reset": true}));

    assert_eq!(t.characters, "one junk", "the paste lands");
    assert_eq!(t.style_at(5).font_style, "Bold", "and then the properties");
}
