//! The design-system map (`component.map`): which components use which as nested instances, and
//! which lack a description or documentation link.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

/// A component named `name` made of a frame holding an instance of each of `uses`.
fn component(s: &mut Session, name: &str, x: f64, uses: &[NodeId]) -> NodeId {
    let f = idv(&ok(s, "frame.create", json!({"x": x, "y": 0, "width": 200, "height": 100, "name": name})));
    for u in uses {
        ok(s, "instance.create", json!({"component": u, "parent": f, "x": x, "y": 0}));
    }
    idv(&ok(s, "component.create", json!({"ids": [f]})))
}

/// The map's row for `id`.
fn row(map: &Value, id: NodeId) -> Value {
    map["components"].as_array().unwrap().iter().find(|r| id_of(&r["id"]) == Some(id)).cloned().unwrap_or_else(|| panic!("no row for {id}: {map}"))
}

fn ids(v: &Value) -> Vec<NodeId> {
    v.as_array().unwrap().iter().filter_map(id_of).collect()
}

#[test]
fn the_map_shows_which_components_nest_which_and_what_lacks_documentation() {
    let mut s = Session::new();
    // A "Button" set of two variants, documented on the set.
    let v: Vec<NodeId> = ["State=Default", "State=Hover"].iter().enumerate().map(|(i, n)| component(&mut s, n, 300.0 * i as f64, &[])).collect();
    let button = idv(&ok(&mut s, "component.combineVariants", json!({"ids": v})));
    ok(
        &mut s,
        "node.set",
        json!({"id": button, "props": {"name": "Button", "description": "Primary action", "docsUrl": "https://example.com/button"}}),
    );
    // Card nests a hover Button; Page nests a Card (whose Button is Card's, not Page's).
    let card = component(&mut s, "Card", 0.0, &[v[1]]);
    ok(&mut s, "node.set", json!({"id": card, "props": {"description": "Groups content"}}));
    let page = component(&mut s, "Page", 600.0, &[card]);

    let map = ok(&mut s, "component.map", json!({}));
    let names: Vec<&str> = map["components"].as_array().unwrap().iter().filter_map(|r| r["name"].as_str()).collect();
    assert_eq!(names, ["Button", "Card", "Page"], "sets and lone components, by name; variants count as their set");
    assert_eq!(ids(&row(&map, card)["uses"]), [button], "Card → Button");
    assert_eq!(ids(&row(&map, button)["usedBy"]), [card]);
    assert_eq!(ids(&row(&map, page)["uses"]), [card], "a layer of a nested instance counts for its own main only");
    assert!(ids(&row(&map, button)["uses"]).is_empty());

    let missing = |id| row(&map, id)["missing"].clone();
    assert_eq!(missing(button), json!([]), "a documented set");
    assert_eq!(missing(card), json!(["docsUrl"]));
    assert_eq!(missing(page), json!(["description", "docsUrl"]));
}
