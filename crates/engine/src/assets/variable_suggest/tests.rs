//! `variable.suggest`: exact and near matches, the layer's modes, bound and unmatched values left
//! out, text styles and enabled libraries.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn rect(s: &mut Session, props: Value) -> NodeId {
    idv(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "props": props})))
}

fn var(s: &mut Session, collection: &str, name: &str, kind: &str, value: Value) {
    ex(s, "variable.create", json!({"collection": collection, "name": name, "type": kind, "value": value}));
}

/// The suggestions for the whole file.
fn suggest(s: &mut Session) -> Vec<Value> {
    ex(s, "variable.suggest", json!({"scope": "file"}))["suggestions"].as_array().unwrap().clone()
}

/// The names of what matches `property` of `node`, nearest first (empty: not listed).
fn names(rows: &[Value], node: NodeId, property: &str) -> Vec<String> {
    rows.iter()
        .filter(|r| r["node"] == json!(node.0) && r["property"] == property)
        .flat_map(|r| r["matches"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()))
        .collect()
}

fn listed(rows: &[Value], node: NodeId) -> bool {
    rows.iter().any(|r| r["node"] == json!(node.0))
}

#[test]
fn unbound_values_list_the_variables_holding_them() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    var(&mut s, "T", "brand", "color", json!("#FF0000"));
    var(&mut s, "T", "space", "number", json!(16));
    let loose = rect(&mut s, json!({"fill": "#FF0000", "cornerRadius": 16}));
    let bound = rect(&mut s, json!({"fill": "#FF0000", "cornerRadius": 16}));
    ex(&mut s, "variable.bind", json!({"ids": [bound], "field": "fill", "variable": "brand"}));
    ex(&mut s, "variable.bind", json!({"ids": [bound], "field": "cornerRadius", "variable": "space"}));
    let unmatched = rect(&mut s, json!({"fill": "#00FF00", "cornerRadius": 40}));
    let rows = suggest(&mut s);
    assert_eq!(names(&rows, loose, "fills/0/color"), ["brand"]);
    assert_eq!(names(&rows, loose, "cornerRadius"), ["space"]);
    assert!(!listed(&rows, bound), "bound properties are not reported: {rows:?}");
    assert!(!listed(&rows, unmatched), "values nothing matches are not reported: {rows:?}");
    let m = &rows.iter().find(|r| r["node"] == json!(loose.0) && r["property"] == "cornerRadius").unwrap()["matches"][0];
    assert_eq!((m["type"].as_str(), m["collection"].as_str(), m["exact"].as_bool()), (Some("variable"), Some("T"), Some(true)));
    // Read-only: nothing changed, nothing to undo into.
    assert!(s.doc().unwrap().node(loose).unwrap().bound.is_empty());
}

#[test]
fn exact_matches_come_before_near_ones_within_the_tolerance() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    var(&mut s, "T", "near red", "color", json!("#FC0000"));
    var(&mut s, "T", "red", "color", json!("#FF0000"));
    var(&mut s, "T", "far red", "color", json!("#E00000"));
    var(&mut s, "T", "gap 15", "number", json!(15));
    var(&mut s, "T", "gap 16", "number", json!(16));
    var(&mut s, "T", "gap 24", "number", json!(24));
    let r = rect(&mut s, json!({"fill": "#FF0000", "cornerRadius": 16}));
    let near = rect(&mut s, json!({"fill": "#FE0000", "cornerRadius": 17}));
    let rows = suggest(&mut s);
    assert_eq!(names(&rows, r, "fills/0/color"), ["red", "near red"], "the far colour is past the tolerance");
    assert_eq!(names(&rows, r, "cornerRadius"), ["gap 16", "gap 15"]);
    assert_eq!(names(&rows, near, "fills/0/color"), ["red", "near red"], "nearest first");
    let m = &rows.iter().find(|x| x["node"] == json!(near.0) && x["property"] == "cornerRadius").unwrap()["matches"];
    assert_eq!(m[0]["name"], "gap 16");
    assert_eq!(m[0]["exact"], false);
}

#[test]
fn variables_are_read_in_the_mode_the_layer_resolves_to() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut s, "variable.addMode", json!({"collection": "Theme", "name": "Dark"}));
    ex(
        &mut s,
        "variable.create",
        json!({"collection": "Theme", "name": "surface", "type": "color", "values": {"Mode 1": "#FFFFFF", "Dark": "#111111"}}),
    );
    let dark = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    ex(&mut s, "node.set", json!({"id": dark, "props": {"fills": []}}));
    ex(&mut s, "variable.setMode", json!({"ids": [dark], "collection": "Theme", "mode": "Dark"}));
    let inside =
        idv(&ex(&mut s, "shape.rectangle", json!({"parent": dark, "x": 0, "y": 0, "width": 10, "height": 10, "props": {"fill": "#111111"}})));
    let outside = rect(&mut s, json!({"fill": "#111111"}));
    let rows = suggest(&mut s);
    assert_eq!(names(&rows, inside, "fills/0/color"), ["surface"], "the dark frame's layers see the dark value");
    assert!(!listed(&rows, outside), "the page's default mode holds white: {rows:?}");
}

#[test]
fn unstyled_text_lists_the_text_style_it_matches() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "text.create", json!({"text": "Title", "x": 0, "y": 0})));
    ex(&mut s, "style.create", json!({"type": "text", "name": "Body", "from": a}));
    let b = idv(&ex(&mut s, "text.create", json!({"text": "Other", "x": 0, "y": 50})));
    let rows = suggest(&mut s);
    assert_eq!(names(&rows, b, "textStyle"), ["Body"]);
    ex(&mut s, "node.set", json!({"id": b, "props": {"fontSize": 99}}));
    assert!(names(&suggest(&mut s), b, "textStyle").is_empty(), "a text differing from the style isn't offered it");
}

#[test]
fn enabled_libraries_offer_their_variables_until_copied_in() {
    let d = std::env::temp_dir().join(format!("figcraft-suggest-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("tokens.figcraft").to_string_lossy().into_owned();
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Tokens"}));
    var(&mut lib, "Tokens", "accent", "color", json!("#3366FF"));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let r = rect(&mut s, json!({"fill": "#3366FF"}));
    let rows = suggest(&mut s);
    let m = &rows.iter().find(|x| x["node"] == json!(r.0)).expect("the library variable matches")["matches"];
    assert_eq!((m[0]["name"].as_str(), m[0]["library"].as_str()), (Some("accent"), Some(lid.as_str())));
    // Copied in, it is this file's variable and listed once.
    ex(&mut s, "library.importVariable", json!({"library": lid, "variable": "accent"}));
    let rows = suggest(&mut s);
    let m = rows.iter().find(|x| x["node"] == json!(r.0)).unwrap()["matches"].as_array().unwrap().clone();
    assert_eq!(m.len(), 1, "{m:?}");
    assert!(m[0].get("library").is_none());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_scope_limits_the_layers() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    var(&mut s, "T", "brand", "color", json!("#FF0000"));
    let a = rect(&mut s, json!({"fill": "#FF0000"}));
    let b = rect(&mut s, json!({"fill": "#FF0000"}));
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let rows = ex(&mut s, "variable.suggest", json!({"scope": "selection"}))["suggestions"].as_array().unwrap().clone();
    assert!(listed(&rows, a) && !listed(&rows, b));
    assert!(s.execute("variable.suggest", &json!({"scope": "everything"})).is_err());
}
