//! The Check designs window: Apply binds a row's layer to the match picked for it, Apply to all
//! binds every row as one undo step, bound layers leave the list, and an empty list says so.

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::export_preview_tests::{click, labelled};
use crate::layers_drag_tests::Ui;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn rect(s: &mut Session, props: Value) -> NodeId {
    crate::present_tests::id(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "props": props})))
}

fn opened(s: Session) -> Ui {
    let mut u = Ui::new(s);
    crate::check_designs::open(&mut u.app);
    u.frame(vec![]);
    u.frame(vec![]);
    u
}

fn press(u: &mut Ui, text: &str) {
    let shown = labelled(u);
    let at = shown.iter().find(|(t, _)| t == text).map(|x| x.1).unwrap_or_else(|| panic!("{text:?} in {shown:?}"));
    click(u, at);
}

fn rows(u: &Ui) -> &[crate::check_designs::Row] {
    &u.app.ui.check_designs.as_ref().expect("the window is open").rows
}

fn bound_to(u: &Ui, id: NodeId, variable: &Value) -> bool {
    u.app.session.doc().unwrap().node(id).unwrap().bound.values().any(|v| json!(v) == *variable)
}

#[test]
fn apply_binds_the_layer_to_the_picked_variable_and_the_row_goes() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "red", "type": "color", "value": "#FF0000"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "near red", "type": "color", "value": "#FC0000"}));
    let r = rect(&mut s, json!({"fill": "#FF0000"}));
    let mut u = opened(s);
    let [row] = rows(&u) else { panic!("one hard-coded fill: {:?}", rows(&u)) };
    assert_eq!(row.matches.len(), 2, "both variables match: {row:?}");
    // The user picks the second match; Apply binds that one.
    let near = row.matches[1]["id"].clone();
    u.app.ui.check_designs.as_mut().unwrap().rows[0].picked = 1;
    press(&mut u, "Apply");
    assert!(bound_to(&u, r, &near), "the fill is bound to the picked variable");
    u.frame(vec![]);
    assert!(rows(&u).is_empty(), "the bound layer leaves the list");
    let texts: Vec<String> = labelled(&mut u).into_iter().map(|(t, _)| t).collect();
    assert!(texts.iter().any(|t| t.starts_with("Nothing found")), "an empty list says so: {texts:?}");
}

#[test]
fn apply_to_all_binds_every_row_in_one_undo_step() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "space", "type": "number", "value": 16}));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "value": "#00FF00"}));
    let a = rect(&mut s, json!({"cornerRadius": 16}));
    let b = rect(&mut s, json!({"fill": "#00FF00"}));
    let mut u = opened(s);
    assert!(rows(&u).len() >= 2, "a radius and a fill: {:?}", rows(&u));
    let undo = u.app.session.undo_depth().0;
    press(&mut u, "Apply to all");
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(a).unwrap().bound.contains_key("cornerRadius"), "the radius is bound");
    assert!(doc.node(b).unwrap().styles.fill.is_some(), "the fill takes the paint style");
    assert_eq!(u.app.session.undo_depth().0, undo + 1, "one undo step");
    u.frame(vec![]);
    assert!(rows(&u).is_empty(), "nothing is left to bind: {:?}", rows(&u));
    // Undo brings the values back, and the list follows.
    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert!(rows(&u).len() >= 2, "listed again after undo: {:?}", rows(&u));
}

/// The step's name in the undo history, which `document.inspect` reports, isn't translated.
#[test]
fn apply_to_all_names_its_undo_step_in_english() {
    let _ru = crate::i18n::scoped_test_language("ru");
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "space", "type": "number", "value": 16}));
    rect(&mut s, json!({"cornerRadius": 16}));
    rect(&mut s, json!({"cornerRadius": 16}));
    let mut u = opened(s);
    assert!(rows(&u).len() >= 2, "two radii: {:?}", rows(&u));
    press(&mut u, crate::i18n::tr("Apply to all"));
    assert_eq!(u.app.session.undo_labels(1), ["Apply suggestions"]);
}

#[test]
fn apply_to_all_keeps_a_text_layers_variable_over_a_text_style_that_would_drop_it() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    let a = crate::present_tests::id(&ex(&mut s, "text.create", json!({"text": "Title", "x": 0, "y": 0})));
    let size = s.doc().unwrap().node(a).unwrap().kind.text().unwrap().style.font_size;
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "size", "type": "number", "value": size}));
    ex(&mut s, "style.create", json!({"type": "text", "name": "Body", "from": a}));
    let b = crate::present_tests::id(&ex(&mut s, "text.create", json!({"text": "Other", "x": 0, "y": 50})));
    let mut u = opened(s);
    let of_b: Vec<&str> = rows(&u).iter().filter(|r| r.node == b.0).map(|r| r.property.as_str()).collect();
    assert!(of_b.contains(&"fontSize") && of_b.contains(&"textStyle"), "both are offered: {of_b:?}");
    let undo = u.app.session.undo_depth().0;
    press(&mut u, "Apply to all");
    let doc = u.app.session.doc().unwrap();
    let n = doc.node(b).unwrap();
    assert!(n.bound.contains_key("fontSize"), "the font size stays bound: {:?}", n.bound);
    assert!(n.styles.text.is_none(), "the text style, which would drop it, is left");
    assert_eq!(u.app.session.undo_depth().0, undo + 1, "one undo step");
}

#[test]
fn a_picked_match_is_kept_by_its_library_not_only_its_id() {
    let m = |library: &str| json!({"type": "variable", "id": "VariableID:1", "name": "red", "library": library});
    let row = |picked| crate::check_designs::Row {
        node: 7,
        name: "Box".into(),
        property: "fills/0/color".into(),
        value: json!("#FF0000"),
        matches: vec![m("a"), m("b")],
        picked,
    };
    let before = [row(1)];
    let mut after = [row(0)];
    crate::check_designs::keep_picks(&before, &mut after);
    assert_eq!(after[0].picked, 1, "library b's variable stays picked, not a's of the same id");
}

#[test]
fn nothing_applies_while_an_edit_is_in_progress() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "space", "type": "number", "value": 16}));
    let a = rect(&mut s, json!({"cornerRadius": 16}));
    let mut u = opened(s);
    assert_eq!(rows(&u).len(), 1);
    u.app.session.begin_interaction("Edit").unwrap();
    u.app.session.execute("node.set", &json!({"id": a, "props": {"name": "Moved"}})).unwrap();
    u.frame(vec![]);
    assert!(u.app.ui.check_designs.as_ref().unwrap().stale, "the list waits for the edit");
    press(&mut u, "Apply to all");
    assert!(u.app.session.doc().unwrap().node(a).unwrap().bound.is_empty(), "nothing is bound from a list that waits");
    u.app.session.commit_interaction().unwrap();
    u.frame(vec![]);
    assert!(!u.app.ui.check_designs.as_ref().unwrap().stale, "listed again once the edit is over");
}

/// A window listing one radius, and the radius's layer.
fn waiting_window() -> (Ui, NodeId) {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "space", "type": "number", "value": 16}));
    let a = rect(&mut s, json!({"cornerRadius": 16}));
    let u = opened(s);
    assert_eq!(rows(&u).len(), 1);
    (u, a)
}

fn stale(u: &Ui) -> bool {
    u.app.ui.check_designs.as_ref().expect("the window is open").stale
}

#[test]
fn a_cancelled_edit_lets_the_list_apply_again() {
    let (mut u, a) = waiting_window();
    u.app.session.begin_interaction("Edit").unwrap();
    u.app.session.execute("node.set", &json!({"id": a, "props": {"name": "Moved"}})).unwrap();
    u.frame(vec![]);
    assert!(stale(&u), "the list waits for the edit");
    u.app.session.cancel_interaction().unwrap();
    u.frame(vec![]);
    assert!(!stale(&u), "back at the listed version, the rows hold again");
    press(&mut u, "Apply to all");
    assert!(u.app.session.doc().unwrap().node(a).unwrap().bound.contains_key("cornerRadius"), "Apply to all works again");
}

#[test]
fn a_preview_ended_without_a_change_lets_the_list_apply_again() {
    let (mut u, a) = waiting_window();
    figcraft_engine::textpreview::show(&mut u.app.session, "node.set", &json!({"id": a, "props": {"name": "Previewed"}})).unwrap();
    u.frame(vec![]);
    assert!(stale(&u), "the list waits for the preview");
    assert!(figcraft_engine::textpreview::end(&mut u.app.session));
    u.frame(vec![]);
    assert!(!stale(&u), "back at the listed version, the rows hold again");
    press(&mut u, "Apply to all");
    assert!(u.app.session.doc().unwrap().node(a).unwrap().bound.contains_key("cornerRadius"), "Apply to all works again");
}
