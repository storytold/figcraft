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
