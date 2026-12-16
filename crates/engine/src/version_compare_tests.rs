//! Comparing two saved versions, or a version and the file as it is now (`version.compare`): the
//! changed layers with their property changes, read-only, and bad parameters.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::params::id_of;
use crate::{EngineError, Session};

fn rect(s: &mut Session, x: f64, name: &str) -> figcraft_doc::NodeId {
    let r = s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 10, "height": 10, "props": {"name": name}})).unwrap();
    id_of(&r["id"]).unwrap()
}

fn compare(s: &mut Session, p: Value) -> Value {
    s.execute("version.compare", &p).unwrap()
}

/// The change listed for layer `name`: (added|removed|changed, its property lines).
fn change(c: &Value, name: &str) -> Option<(String, Vec<String>)> {
    let row = c["changes"].as_array()?.iter().find(|r| r["name"] == name)?;
    let props = row["properties"].as_array().map(|ps| ps.iter().filter_map(|p| p["text"].as_str().map(str::to_string)).collect()).unwrap_or_default();
    Some((row["change"].as_str()?.to_string(), props))
}

/// "Box" in v1; v2 makes it wider and adds "Badge"; the file then deletes "Box".
fn history(s: &mut Session) -> (Value, Value) {
    let b = rect(s, 0.0, "Box");
    let v1 = s.execute("file.saveVersion", &json!({"name": "One"})).unwrap();
    s.execute("node.set", &json!({"id": b, "props": {"width": 40}})).unwrap();
    rect(s, 100.0, "Badge");
    let v2 = s.execute("file.saveVersion", &json!({"name": "Two"})).unwrap();
    s.execute("edit.delete", &json!({"ids": [b]})).unwrap();
    (v1, v2)
}

#[test]
fn two_versions_list_the_changed_layers_and_properties() {
    let mut s = Session::new();
    let (v1, v2) = history(&mut s);
    let c = compare(&mut s, json!({"from": v1["id"], "to": v2["id"]}));
    assert_eq!(c["changed"], true);
    assert_eq!((c["from"]["name"].as_str(), c["to"]["name"].as_str()), (Some("One"), Some("Two")));
    let (kind, props) = change(&c, "Box").expect("the widened box is listed");
    assert_eq!(kind, "changed");
    assert!(props.iter().any(|p| p.starts_with("width ") && p.contains('→')), "{props:?}");
    assert_eq!(change(&c, "Badge").map(|c| c.0), Some("added".into()));

    // The other way round, what was added is removed; by index works as by id.
    let back = compare(&mut s, json!({"from": 1, "to": 0}));
    assert_eq!(change(&back, "Badge").map(|c| c.0), Some("removed".into()));
    assert!(back["added"].as_u64() < c["added"].as_u64());

    // A version compared with itself has nothing to list.
    let same = compare(&mut s, json!({"from": v2["id"], "to": v2["id"]}));
    assert_eq!(same["changed"], false);
    assert!(same["changes"].as_array().unwrap().is_empty());
}

#[test]
fn a_version_compares_with_the_current_file() {
    let mut s = Session::new();
    let (v1, v2) = history(&mut s);
    // `to` left out, null or "current": the file as it is now, where the box is gone.
    for p in [json!({"from": v2["id"]}), json!({"from": v2["id"], "to": null}), json!({"from": v2["id"], "to": "current"})] {
        let c = compare(&mut s, p);
        assert!(c["to"].is_null());
        assert_eq!(change(&c, "Box").map(|c| c.0), Some("removed".into()));
        assert_eq!(change(&c, "Badge"), None, "unchanged since the version");
    }
    // The current file can be the older side too.
    let c = compare(&mut s, json!({"from": "current", "to": v1["id"]}));
    assert!(c["from"].is_null());
    assert_eq!(change(&c, "Box").map(|c| c.0), Some("added".into()));

    // While a version is shown in its place, "current" is still the file itself.
    s.execute("version.preview", &json!({"id": v1["id"]})).unwrap();
    let c = compare(&mut s, json!({"from": v1["id"]}));
    assert_eq!(change(&c, "Box").map(|c| c.0), Some("removed".into()));
    assert!(s.ds().unwrap().preview.is_some(), "comparing keeps the version shown");
}

#[test]
fn comparing_edits_nothing() {
    let mut s = Session::new();
    let (v1, _) = history(&mut s);
    let ds = s.ds().unwrap();
    let (doc, versions, undo) = (ds.doc.clone(), ds.versions.len(), ds.history.undo.len());
    compare(&mut s, json!({"from": v1["id"], "show": true}));
    let ds = s.ds().unwrap();
    assert!(Arc::ptr_eq(&doc, &ds.doc), "the document is the same");
    assert_eq!((ds.versions.len(), ds.history.undo.len()), (versions, undo), "no version and no undo step added");
    // `show` asks the app for the compare view of the same two sides.
    let r = s.ui_requests.iter().find(|r| r.kind == "view.versionCompare").expect("the view is requested");
    assert_eq!((&r.data["from"], &r.data["to"]), (&v1["id"], &Value::Null));
}

#[test]
fn bad_sides_are_rejected() {
    let mut s = Session::new();
    rect(&mut s, 0.0, "Box");
    s.execute("file.saveVersion", &json!({"name": "Only"})).unwrap();
    for p in [
        json!({}),
        json!({"from": "nope"}),
        json!({"from": 1}),
        json!({"from": -1}),
        json!({"from": 0.5}),
        json!({"from": 1e300}),
        json!({"from": true}),
        json!({"from": 0, "to": "nope"}),
        json!({"from": 0, "to": 3}),
        json!({"from": 0, "to": ["x"]}),
    ] {
        assert!(matches!(s.execute("version.compare", &p), Err(EngineError::BadParams { .. })), "{p}");
    }
}
