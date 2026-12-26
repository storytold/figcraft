//! Replace math with result (`text.calculate`): math typed into text layers becomes its value,
//! variables read in the layer's modes, and other text is left as it was.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::{NodeId, NodeKind};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn text(s: &mut Session, chars: &str, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"type": "text", "text": chars});
    if let Some(f) = parent {
        p["parent"] = json!(f);
    }
    id_of(&ex(s, "node.create", p)["id"]).unwrap()
}

fn chars(s: &Session, id: NodeId) -> String {
    match &s.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Text(t) => t.characters.clone(),
        _ => panic!("not text"),
    }
}

#[test]
fn math_becomes_its_result_and_other_text_stays() {
    let mut s = Session::new();
    let sum = text(&mut s, "(1920 - 2 * 24) / 3", None);
    let joined = text(&mut s, "\"Total: \" + 3 * 5", None);
    let words = text(&mut s, "Hello there", None);
    let r = ex(&mut s, "text.calculate", json!({"ids": [sum, joined, words]}));
    assert_eq!(chars(&s, sum), "624");
    assert_eq!(chars(&s, joined), "Total: 15");
    assert_eq!(chars(&s, words), "Hello there");
    assert_eq!(r["skipped"].as_array().map(Vec::len), Some(1), "{r}");
    // One undo step puts every layer back.
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(chars(&s, sum), "(1920 - 2 * 24) / 3");
    assert_eq!(chars(&s, joined), "\"Total: \" + 3 * 5");
}

#[test]
fn variables_read_in_the_layers_mode() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Spacing", "modes": ["Compact", "Roomy"]}));
    ex(&mut s, "variable.create", json!({"collection": "Spacing", "name": "gap", "type": "number", "value": 8}));
    ex(&mut s, "variable.set", json!({"variable": "gap", "mode": "Roomy", "value": 20}));
    let frame = id_of(&ex(&mut s, "node.create", json!({"type": "frame", "width": 200, "height": 200}))["id"]).unwrap();
    ex(&mut s, "variable.setMode", json!({"ids": [frame], "collection": "Spacing", "mode": "Roomy"}));
    let outside = text(&mut s, "gap * 2", None);
    let inside = text(&mut s, "gap * 2", Some(frame));
    // Selecting the frame reaches the text inside it, once even when it is selected too.
    let r = ex(&mut s, "text.calculate", json!({"ids": [outside, frame, inside]}));
    assert_eq!(r["calculated"].as_array().map(Vec::len), Some(2), "{r}");
    assert_eq!(chars(&s, outside), "16");
    assert_eq!(chars(&s, inside), "40");
}

#[test]
fn nothing_that_is_math_is_refused_and_changes_nothing() {
    let mut s = Session::new();
    let words = text(&mut s, "Sign in", None);
    let div = text(&mut s, "1 / 0", None);
    assert!(s.execute("text.calculate", &json!({"ids": [words, div]})).is_err());
    assert_eq!(chars(&s, words), "Sign in");
    assert_eq!(chars(&s, div), "1 / 0");
}

#[test]
fn a_latex_equation_becomes_editable_linear_math_and_undo_restores_the_source() {
    let mut s = Session::new();
    let source = r"\frac{-b\pm\sqrt{b^2-4ac}}{2a}";
    let eq = text(&mut s, source, None);
    let response = ex(&mut s, "text.convertEquation", json!({"id": eq}));
    let rendered = chars(&s, eq);
    assert_eq!(response["text"], rendered);
    assert!(rendered.contains('±') && rendered.contains('√') && rendered.contains('/') && rendered.contains("2a"), "{rendered}");
    assert!(!rendered.contains('\\'));
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(chars(&s, eq), source);
}

#[test]
fn converting_selected_math_keeps_surrounding_text_and_refuses_unsupported_commands() {
    let mut s = Session::new();
    let id = text(&mut s, r"π: $\alpha$ or \unknownmath{x}", None);
    crate::textedit::begin(&mut s, id, Some(3), false).unwrap();
    crate::textedit::set_caret(&mut s, 11, true).unwrap();
    ex(&mut s, "text.convertEquation", json!({}));
    let converted = chars(&s, id);
    assert_eq!(converted, r"π: α or \unknownmath{x}");
    crate::textedit::set_caret(&mut s, 8, false).unwrap();
    crate::textedit::set_caret(&mut s, converted.chars().count(), true).unwrap();
    let selection = crate::textedit::selected_range(&s);
    assert!(s.execute("text.convertEquation", &json!({})).is_err());
    assert_eq!(crate::textedit::selected_range(&s), selection);
    assert_eq!(chars(&s, id), converted);
}
