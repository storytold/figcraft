//! Widget field settings (plugin API 14): a placeholder shown while a field is empty and never its
//! value, a maximum length that typing, pasting and `widget.setText` keep, and single-line fields
//! where Enter ends the edit and line breaks become spaces; on the canvas, on boards and in a
//! presented prototype's copy. The test plugin outputs its input; on a field edit it draws nothing
//! (the host keeps the value), on a click it redraws with the field empty.

use serde_json::{Value, json};

use crate::components::tests::{ex, idv, node};
use crate::plugins_tests::{install, undo_len};
use crate::tools::{PointerEvent, PointerKind};
use crate::widget_input_tests::manifest;
use crate::widgets::{click_on, field_value, set_text_on};
use crate::widgets_tests::{W, err, state};
use crate::{Session, textedit};
use figcraft_doc::{Document, NodeId};

const ID: &str = "org.test.form";
const PLACEHOLDER: &str = "Type here";

/// A form widget: a one-line label field of at most 5 characters with a placeholder, a free field
/// with only a placeholder, and a clickable square.
fn look() -> Value {
    json!({"root": {"type": "frame", "name": "Form", "layout": "vertical", "gap": 8, "padding": 10, "fill": "#FFFFFF", "children": [
        {"type": "text", "name": "Label", "field": "label", "text": "", "placeholder": PLACEHOLDER, "maxLength": 5, "singleLine": true,
         "size": 14, "width": 120, "color": "#111111"},
        {"type": "text", "name": "Notes", "field": "notes", "text": "", "placeholder": "Notes", "size": 14, "width": 120, "color": "#111111"},
        {"type": "rectangle", "target": "inc", "width": 20, "height": 20, "fill": "#0D99FF"},
    ]}})
}

fn form() -> Vec<u8> {
    let mut w = W::default();
    let field = w.has(r#""field":""#);
    let draw = w.render(&look());
    w.build(&format!("(if {field} (then (return (i32.const 0)))) {draw}"))
}

fn session() -> (Session, NodeId) {
    let mut s = Session::new();
    install(&mut s, manifest(ID, 14), &form());
    let w = idv(&ex(&mut s, "widget.insert", json!({"plugin": ID, "x": 40, "y": 40})));
    (s, w)
}

/// Widget `w`'s `i`th layer in `doc`: its characters, its value as a field, and whether its
/// characters are drawn dimmer than the layer's own fills.
fn field_in(doc: &Document, w: NodeId, i: usize) -> (String, String, bool) {
    let n = doc.node(doc.node(w).unwrap().children[i]).unwrap();
    let t = n.kind.text().unwrap();
    let own = n.fills.first().map_or(1.0, |p| p.opacity);
    let dim = t.style.fills.as_ref().and_then(|f| f.first()).is_some_and(|p| p.opacity < own);
    (t.characters.clone(), field_value(doc, n.id).unwrap(), dim)
}

fn label(s: &Session, w: NodeId) -> (String, String, bool) {
    field_in(s.doc().unwrap(), w, 0)
}

fn shows_placeholder() -> (String, String, bool) {
    (PLACEHOLDER.into(), String::new(), true)
}

fn shows(v: &str) -> (String, String, bool) {
    (v.into(), v.into(), false)
}

/// Start editing widget `w`'s `i`th layer, as a double-click on it does.
fn edit(s: &mut Session, w: NodeId, i: usize) {
    let id = node(s, w).children[i];
    ex(s, "text.edit.begin", json!({"id": id}));
}

#[test]
fn a_placeholder_shows_while_a_field_is_empty_and_is_never_its_value() {
    let (mut s, w) = session();
    assert_eq!((label(&s, w), state(&mut s, w)), (shows_placeholder(), json!({})));
    let undo = undo_len(&s);
    ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "Hi"}));
    assert_eq!((label(&s, w), state(&mut s, w)), (shows("Hi"), json!({"label": "Hi"})), "a value shows in the field's own colour");
    let r = ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": ""}));
    assert_eq!((label(&s, w), r["state"].clone()), (shows_placeholder(), json!({"label": ""})), "emptied, it shows the placeholder again");
    assert_eq!(undo_len(&s), undo + 2);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(label(&s, w), shows("Hi"));
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(label(&s, w), shows_placeholder());
    // Editing an empty field starts empty, in its own colour; ending without typing changes nothing.
    edit(&mut s, w, 0);
    assert_eq!(label(&s, w), shows(""), "the text being edited is empty");
    // The canvas still draws the placeholder while the field is empty, and only then.
    let drawn = |s: &Session| textedit::placeholder_doc(s).map(|d| field_in(&d, w, 0));
    assert_eq!(drawn(&s), Some(shows_placeholder()));
    ex(&mut s, "text.edit.insert", json!({"text": "x"}));
    assert_eq!(drawn(&s), None);
    ex(&mut s, "text.edit.key", json!({"key": "Backspace"}));
    assert_eq!(drawn(&s), Some(shows_placeholder()), "emptied again while typing");
    ex(&mut s, "text.edit.end", json!({}));
    assert_eq!((label(&s, w), state(&mut s, w), undo_len(&s)), (shows_placeholder(), json!({}), undo));
    // Typing and then deleting it all leaves the field empty: the plugin hears of an empty value.
    edit(&mut s, w, 1);
    ex(&mut s, "text.edit.insert", json!({"text": "Some notes"}));
    ex(&mut s, "text.edit.end", json!({}));
    assert_eq!((field_in(s.doc().unwrap(), w, 1), state(&mut s, w)), (shows("Some notes"), json!({"notes": "Some notes"})));
    edit(&mut s, w, 1);
    ex(&mut s, "text.edit.key", json!({"key": "Backspace"}));
    ex(&mut s, "text.edit.end", json!({}));
    assert_eq!((field_in(s.doc().unwrap(), w, 1), state(&mut s, w)), (("Notes".into(), String::new(), true), json!({"notes": ""})));
    // A redraw with an empty field shows the placeholder, and a saved file keeps it as it is.
    ex(&mut s, "widget.click", json!({"id": w, "target": "inc"}));
    assert_eq!(label(&s, w), shows_placeholder());
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&bytes).unwrap();
    assert_eq!(field_in(&back, w, 0), shows_placeholder());
}

#[test]
fn a_maximum_length_stops_typing_and_pasting_and_set_text_refuses_past_it() {
    let (mut s, w) = session();
    edit(&mut s, w, 0);
    ex(&mut s, "text.edit.insert", json!({"text": "abcdefgh"}));
    assert_eq!(label(&s, w).0, "abcde", "typing stops at the limit");
    ex(&mut s, "text.edit.insert", json!({"text": "x"}));
    assert_eq!(label(&s, w).0, "abcde", "nothing more goes in");
    // A selection makes room for what replaces it; a rich paste is cut short too.
    ex(&mut s, "text.edit.key", json!({"key": "Backspace"}));
    ex(&mut s, "text.edit.key", json!({"key": "Backspace"}));
    let rich = textedit::RichText { text: "XYZ".into(), spans: Vec::new(), images: Default::default() };
    textedit::insert_rich(&mut s, &rich).unwrap();
    assert_eq!(label(&s, w).0, "abcXY");
    ex(&mut s, "text.edit.key", json!({"key": "SelectAll"}));
    ex(&mut s, "text.edit.insert", json!({"text": "123456"}));
    ex(&mut s, "text.edit.end", json!({}));
    assert_eq!(state(&mut s, w), json!({"label": "12345"}));
    // Through the command: a longer value is refused and changes nothing.
    let undo = undo_len(&s);
    assert!(err(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "abcdef"})).contains("longer than 5"));
    assert_eq!((state(&mut s, w), undo_len(&s)), (json!({"label": "12345"}), undo));
    ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "éèêëē"}));
    assert_eq!(label(&s, w), shows("éèêëē"), "characters, not bytes");
    // A field without a limit takes what it took before.
    let long = "n".repeat(1000);
    assert_eq!(ex(&mut s, "widget.setText", json!({"id": w, "field": "notes", "value": long}))["state"]["notes"], json!(long));
}

#[test]
fn enter_ends_a_single_line_field_and_line_breaks_become_spaces() {
    let (mut s, w) = session();
    let undo = undo_len(&s);
    edit(&mut s, w, 0);
    ex(&mut s, "text.edit.insert", json!({"text": "a\r\nb"}));
    assert_eq!(label(&s, w).0, "a b", "a pasted line break is a space");
    // As the keyboard does it.
    textedit::key(&mut s, "Enter", false, false, false).unwrap();
    assert!(s.ds().unwrap().text_edit.is_none(), "Enter ends the edit");
    assert_eq!((state(&mut s, w), s.selection(), undo_len(&s)), (json!({"label": "a b"}), vec![w], undo + 1));
    assert!(
        err(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "cc\ndd\ne"})).contains("longer than 5"),
        "joined lines still have to fit"
    );
    assert_eq!(ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "c\r\nd"}))["state"]["label"], "c d");
    // A multi-line field keeps its lines and Enter starts a new one.
    edit(&mut s, w, 1);
    ex(&mut s, "text.edit.insert", json!({"text": "one"}));
    ex(&mut s, "text.edit.key", json!({"key": "Enter"}));
    ex(&mut s, "text.edit.insert", json!({"text": "two"}));
    ex(&mut s, "text.edit.end", json!({}));
    assert_eq!(state(&mut s, w)["notes"], "one\ntwo");
}

#[test]
fn a_field_takes_typed_list_marks_as_text_like_set_text() {
    let (mut s, w) = session();
    // Typed a character at a time, "- " and "1. " stay as typed instead of starting a list.
    edit(&mut s, w, 1);
    for c in ["-", " ", "a", "\n", "1", ".", " ", "b"] {
        ex(&mut s, "text.edit.insert", json!({"text": c}));
    }
    ex(&mut s, "text.edit.end", json!({}));
    let typed = state(&mut s, w)["notes"].clone();
    let set = ex(&mut s, "widget.setText", json!({"id": w, "field": "notes", "value": "- a\n1. b"}))["state"]["notes"].clone();
    assert_eq!((typed, set), (json!("- a\n1. b"), json!("- a\n1. b")));
}

#[test]
fn field_settings_need_api_14() {
    let mut s = Session::new();
    // An API 13 plugin (widget timers) keeps plain fields.
    install(&mut s, manifest("org.test.older", 13), &form());
    assert!(err(&mut s, "widget.insert", json!({"plugin": "org.test.older"})).contains("need plugin API 14"));
    assert!(ex(&mut s, "widget.list", json!({}))["widgets"].as_array().unwrap().is_empty(), "rolled back");
    // Settings forged into a file are checked like a plugin's: junk reads as none.
    let (mut s, w) = session();
    let first = node(&s, w).children[0];
    for junk in ["not json", r#"{"maxLength": 0}"#, r#"{"placeholder": "a\nb", "singleLine": true}"#] {
        s.ds_mut().unwrap().doc_mut().get_mut(first).unwrap().plugin_data.insert("figcraft.widget.field.options".into(), junk.into());
        assert!(!crate::widgets::field_options(s.doc().unwrap(), first).is_set(), "{junk}");
    }
    let r = ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "no limit\nnow"}));
    assert_eq!(r["state"]["label"], "no limit\nnow");
}

#[test]
fn layers_of_one_field_keep_the_strictest_settings() {
    // A file can show one field in layers whose settings differ (a plugin can't): here the first
    // layer has none and the second is one line of at most 3 characters.
    let (mut s, w) = session();
    let (first, second) = (node(&s, w).children[0], node(&s, w).children[1]);
    {
        let doc = s.ds_mut().unwrap().doc_mut();
        doc.get_mut(first).unwrap().plugin_data.remove("figcraft.widget.field.options");
        let n = doc.get_mut(second).unwrap();
        n.plugin_data.insert("figcraft.widget.field".into(), "label".into());
        n.plugin_data.insert("figcraft.widget.field.options".into(), r#"{"maxLength": 3, "singleLine": true}"#.into());
    }
    assert!(err(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "abcd"})).contains("longer than 3"));
    assert_eq!(ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "a\nb"}))["state"]["label"], "a b");
    // Typing into the unrestricted layer keeps the other's limits too.
    edit(&mut s, w, 0);
    ex(&mut s, "text.edit.insert", json!({"text": "x\nyzzz"}));
    assert_eq!(label(&s, w).0, "x y");
    textedit::key(&mut s, "Enter", false, false, false).unwrap();
    assert_eq!(state(&mut s, w)["label"], "x y");
}

#[test]
fn field_settings_work_on_a_board() {
    let mut s = Session::new();
    install(&mut s, manifest(ID, 14), &form());
    ex(&mut s, "file.newBoard", json!({}));
    let w = idv(&ex(&mut s, "widget.insert", json!({"plugin": ID, "x": 400, "y": 40})));
    assert_eq!(label(&s, w), shows_placeholder());
    let field = node(&s, w).children[0];
    // A fixed size, so the field has an area to click on even where no font lays its text out.
    ex(&mut s, "node.set", json!({"id": field, "props": {"textAutoResize": "none", "width": 120, "height": 20}}));
    let p = s.doc().unwrap().world_bounds(field).unwrap().center();
    let at = |kind| PointerEvent::at(kind, p.x, p.y, 1.0);
    s.pointer(&at(PointerKind::Down)).unwrap();
    s.pointer(&at(PointerKind::Up)).unwrap();
    s.pointer(&at(PointerKind::Down)).unwrap();
    s.pointer(&at(PointerKind::DoubleClick)).unwrap();
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.id), Some(field), "a double-click edits the field");
    assert_eq!(label(&s, w), shows(""));
    ex(&mut s, "text.edit.insert", json!({"text": "On a\nboard"}));
    ex(&mut s, "text.edit.key", json!({"key": "Enter"}));
    assert_eq!(state(&mut s, w), json!({"label": "On a "}));
}

#[test]
fn a_presented_prototype_shows_the_placeholder_on_its_own_copy() {
    let (mut s, w) = session();
    ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "Hi"}));
    let undo = undo_len(&s);
    // The click redraws the prototype's copy with the field empty: it shows the placeholder there.
    let mut t = crate::widgets::CopyTimers::default();
    let shown = s.doc().unwrap().clone();
    let (copy, _) = click_on(&mut s, shown, w, "inc", &mut t).unwrap();
    assert_eq!(field_in(&copy, w, 0), shows_placeholder());
    assert_eq!((label(&s, w), undo_len(&s)), (shows("Hi"), undo), "the file stays as it was");
    // A field typed in there takes its value on the copy alone, within its settings.
    let field = copy.node(w).unwrap().children[0];
    assert!(set_text_on(&mut s, copy.clone(), field, "toolong", &mut t).unwrap_err().to_string().contains("longer than 5"));
    let (copy, out) = set_text_on(&mut s, copy, field, "a\nb", &mut t).unwrap();
    assert_eq!((out["state"]["label"].clone(), field_in(&copy, w, 0)), (json!("a b"), shows("a b")));
    let (copy, _) = set_text_on(&mut s, copy, field, "", &mut t).unwrap();
    assert_eq!(field_in(&copy, w, 0), shows_placeholder());
    assert_eq!((label(&s, w), state(&mut s, w), undo_len(&s)), (shows("Hi"), json!({"label": "Hi"}), undo));
    assert!(set_text_on(&mut s, copy, w, "x", &mut t).is_err(), "only a field takes text");
}
