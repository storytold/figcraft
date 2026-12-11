//! The Assets panel's design-system map: opened by its command, it lists an undocumented component
//! in the check list and what a component nests, and clicking a row selects that component.

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use figcraft_engine::params::id_of;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};

fn idv(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

#[test]
fn the_map_lists_nesting_and_missing_documentation_and_selects_a_row() {
    let mut s = Session::new();
    let f = idv(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Button"})).unwrap());
    let button = idv(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let f = idv(s.execute("frame.create", &json!({"x": 200, "y": 0, "width": 200, "height": 100, "name": "Card"})).unwrap());
    s.execute("instance.create", &json!({"component": button, "parent": f, "x": 200, "y": 0})).unwrap();
    let card = idv(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    s.execute("node.set", &json!({"id": card, "props": {"description": "Groups content", "docsUrl": "https://example.com/card"}})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.run("designSystem.open", json!({}));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "No description or documentation link"), "Button is in the check list");
    assert!(has_text(&shapes, "Uses Button") && has_text(&shapes, "Used by Card"), "Card → Button");
    // Card's row by its detail line (its name is also the label on the canvas).
    let at = text_center(&shapes, "Uses Button");
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![card], "clicking Card's row selects it");
}
