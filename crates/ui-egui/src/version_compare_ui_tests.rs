//! The window comparing two versions, driven headless (the harness is `present_tests`'): it opens
//! from `version.compare {show}` with both versions and the property changes, follows a new pick,
//! closes with Escape, and closes when a version it compares is deleted.

use egui::{Key, pos2};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui, id};

/// Every text painted in a frame.
fn texts(out: &egui::FullOutput) -> Vec<String> {
    fn walk(shape: &egui::Shape, into: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, into)),
            egui::Shape::Text(t) => into.push(t.galley.text().to_string()),
            _ => {}
        }
    }
    let mut out_texts = Vec::new();
    out.shapes.iter().for_each(|c| walk(&c.shape, &mut out_texts));
    out_texts
}

/// A frame holding a red "Button", saved as "One"; then blue, saved as "Two"; then wider.
fn setup() -> (Ui, Value, Value) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Screen"})).unwrap());
    let r = id(&s
        .execute(
            "shape.rectangle",
            &json!({"x": 20, "y": 20, "width": 50, "height": 50, "parent": f, "props": {"name": "Button", "fill": "#FF0000"}}),
        )
        .unwrap());
    let one = s.execute("file.saveVersion", &json!({"name": "One"})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"id": r, "props": {"fill": "#0000FF"}})).unwrap();
    let two = s.execute("file.saveVersion", &json!({"name": "Two"})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"id": r, "props": {"width": 80}})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    (u, one, two)
}

#[test]
fn compare_window_shows_both_versions_follows_picks_and_closes() {
    let (mut u, one, two) = setup();
    u.run("version.compare", json!({"from": one, "to": two, "show": true}));
    u.frame(vec![]);
    let state = &u.app.inspect()["versionCompare"];
    assert_eq!((&state["from"], &state["to"]), (&one, &two));
    let shown = texts(&u.frame_output(vec![]));
    assert!(shown.iter().any(|t| t == "One") && shown.iter().any(|t| t == "Two"), "both versions are labelled: {shown:?}");
    assert!(shown.iter().any(|t| t.starts_with("fill ") && t.contains('→')), "the fill change is listed: {shown:?}");
    assert!(!shown.iter().any(|t| t.starts_with("width ")), "the later width change isn't in these versions");

    // Comparing with the current file instead lists the width change.
    if let Some(v) = u.app.ui.version_compare.as_mut() {
        v.to = None;
    }
    u.frame(vec![]);
    let shown = texts(&u.frame_output(vec![]));
    assert!(shown.iter().any(|t| t.starts_with("width ") && t.contains('→')), "{shown:?}");
    assert_eq!(u.app.inspect()["versionCompare"]["to"], Value::Null);

    u.key(pos2(700.0, 450.0), Key::Escape);
    u.frame(vec![]);
    assert!(u.app.ui.version_compare.is_none());
}

#[test]
fn compare_window_closes_when_its_version_is_deleted() {
    let (mut u, one, _) = setup();
    u.run("version.compare", json!({"from": one, "show": true}));
    u.frames(2, Vec::new);
    assert!(u.app.ui.version_compare.is_some());
    u.run("version.delete", json!({"id": one}));
    u.frames(2, Vec::new);
    assert!(u.app.ui.version_compare.is_none());
}
