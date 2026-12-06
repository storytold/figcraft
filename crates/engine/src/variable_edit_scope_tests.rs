//! A variable edit re-resolves only the layers that can read it differently (#3027): a colour picker
//! dragged on a variable edits it every frame, and redoing every bound layer of a large file each
//! time froze the app for seconds.

use figcraft_doc::NodeId;
use serde_json::json;

use crate::Session;
use crate::derived::{binding_scope, revalued_variables};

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

#[test]
fn a_variable_edit_resolves_the_layers_bound_to_it_and_its_alias_only() {
    let (mut s, [brand, link, other]) = tokens();
    let before = s.doc().unwrap().clone();
    ex(&mut s, "variable.set", json!({"variable": "brand", "value": "#AA0000"}));
    let scope = binding_scope(s.doc().unwrap(), &before, &Default::default()).unwrap();
    assert!(scope.contains(&brand) && scope.contains(&link), "{scope:?}");
    assert!(!scope.contains(&other), "{scope:?}");
}

#[test]
fn a_colour_edit_leaves_the_bound_layers_inside_out() {
    let (mut s, [brand, _, _]) = tokens();
    let f = NodeId(ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100}))["id"].as_u64().unwrap());
    ex(&mut s, "node.reparent", json!({"ids": [brand.0], "parent": f.0}));
    let c = bound_rect(&mut s, "other");
    ex(&mut s, "node.reparent", json!({"ids": [c.0], "parent": f.0}));
    ex(&mut s, "variable.bind", json!({"ids": [f.0], "field": "fill", "variable": "brand"}));
    let before = s.doc().unwrap().clone();
    ex(&mut s, "variable.set", json!({"variable": "brand", "value": "#AA0000"}));
    let scope = binding_scope(s.doc().unwrap(), &before, &Default::default()).unwrap();
    assert!(scope.contains(&f) && scope.contains(&brand), "{scope:?}");
    assert!(!scope.contains(&c), "{scope:?}");
    // With its size bound too it applies that again, which can resize what's inside.
    ex(&mut s, "variable.create", json!({"collection": "Tokens", "name": "size", "type": "number", "value": 100}));
    ex(&mut s, "variable.bind", json!({"ids": [f.0], "field": "width", "variable": "size"}));
    let before = s.doc().unwrap().clone();
    ex(&mut s, "variable.set", json!({"variable": "brand", "value": "#00AA00"}));
    let scope = binding_scope(s.doc().unwrap(), &before, &Default::default()).unwrap();
    assert!(scope.contains(&c), "{scope:?}");
}

#[test]
fn a_bound_child_keeps_its_value_when_a_bound_parent_resizes_it() {
    // The child made before its parent and moved in, too: parents resolve first.
    for child_first in [false, true] {
        let mut s = Session::new();
        ex(&mut s, "variable.createCollection", json!({"name": "Size"}));
        ex(&mut s, "variable.create", json!({"collection": "Size", "name": "a", "type": "number", "value": 100}));
        ex(&mut s, "variable.create", json!({"collection": "Size", "name": "b", "type": "number", "value": 50}));
        let rect = |s: &mut Session| NodeId(ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50}))["id"].as_u64().unwrap());
        let early = child_first.then(|| rect(&mut s));
        let f = NodeId(ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100}))["id"].as_u64().unwrap());
        let c = early.unwrap_or_else(|| rect(&mut s));
        ex(&mut s, "node.reparent", json!({"ids": [c.0], "parent": f.0}));
        ex(&mut s, "node.set", json!({"id": c.0, "props": {"constraints": {"horizontal": "leftRight"}}}));
        ex(&mut s, "variable.bind", json!({"ids": [f.0], "field": "width", "variable": "a"}));
        ex(&mut s, "variable.bind", json!({"ids": [c.0], "field": "width", "variable": "b"}));
        ex(&mut s, "variable.set", json!({"variable": "a", "value": 200}));
        let doc = s.doc().unwrap();
        assert!(doc.node(f).unwrap().width > doc.node(c).unwrap().width * 2.0, "the child stays at b (made first: {child_first})");
    }
}
