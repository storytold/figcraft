//! A variable edit re-resolves only the layers that can read it differently (#3027): a colour picker
//! dragged on a variable edits it every frame, and redoing every bound layer of a large file each
//! time froze the app for seconds.

use figcraft_doc::NodeId;
use serde_json::json;

use crate::Session;
use crate::derived::revalued_variables;

fn ex(s: &mut Session, cmd: &str, p: serde_json::Value) -> serde_json::Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn bound_rect(s: &mut Session, variable: &str) -> NodeId {
    let r = NodeId(ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10}))["id"].as_u64().unwrap());
    ex(s, "variable.bind", json!({"ids": [r.0], "field": "fill", "variable": variable}));
    r
}

fn fill(s: &Session, r: NodeId) -> String {
    s.doc().unwrap().node(r).unwrap().fills[0].solid_color().unwrap().to_hex()
}

/// `brand`, `link` (an alias of it) and `other`, each bound to a rectangle.
fn tokens() -> (Session, [NodeId; 3]) {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Tokens"}));
    ex(&mut s, "variable.create", json!({"collection": "Tokens", "name": "brand", "type": "color", "value": "#112233"}));
    ex(&mut s, "variable.create", json!({"collection": "Tokens", "name": "link", "type": "color", "value": {"alias": "brand"}}));
    ex(&mut s, "variable.create", json!({"collection": "Tokens", "name": "other", "type": "color", "value": "#445566"}));
    let rects = ["brand", "link", "other"].map(|v| bound_rect(&mut s, v));
    (s, rects)
}

#[test]
fn a_variable_edit_revalues_it_and_what_reads_it_only() {
    let (mut s, _) = tokens();
    let before = s.doc().unwrap().variables.clone();
    ex(&mut s, "variable.set", json!({"variable": "brand", "value": "#AA0000"}));
    let vars = &s.doc().unwrap().variables;
    let id = |name: &str| vars.get(name).unwrap().id.clone();
    let revalued = revalued_variables(vars, &before).unwrap();
    assert!(revalued.contains(&id("brand")) && revalued.contains(&id("link")), "{revalued:?}");
    assert!(!revalued.contains(&id("other")), "{revalued:?}");
    // A new mode can change any value read from its collection.
    let before = vars.clone();
    ex(&mut s, "variable.addMode", json!({"collection": "Tokens", "name": "Dark"}));
    assert_eq!(revalued_variables(&s.doc().unwrap().variables, &before), None);
}

#[test]
fn layers_bound_to_an_edited_variable_or_its_alias_follow_it() {
    let (mut s, [brand, link, other]) = tokens();
    let (was, kept) = (fill(&s, brand), fill(&s, other));
    ex(&mut s, "variable.set", json!({"variable": "brand", "value": "#AA0000"}));
    assert_ne!(fill(&s, brand), was);
    assert_eq!(fill(&s, link), fill(&s, brand));
    assert_eq!(fill(&s, other), kept);
}
