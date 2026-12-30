//! The Assets panel's design-system map: opened by its command (first in the Actions palette), it
//! lists an undocumented component in the check list and what a component nests, its rows read as
//! named, selectable list items, and clicking a row selects that component.

use egui::accesskit::Role;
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
    // A screen reader hears each row as its component and detail, and whether it is selected.
    let row = |u: &mut Ui| {
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        nodes.into_iter().map(|(_, n)| n).find(|n| n.role() == Role::ListBoxOption && n.label() == Some("Card, Uses Button")).expect("Card's row")
    };
    assert_eq!(row(&mut u).is_selected(), Some(false));
    let at = text_center(&shapes, "Uses Button");
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![card], "clicking Card's row selects it");
    assert_eq!(row(&mut u).is_selected(), Some(true));
}

#[test]
fn the_actions_palette_offers_the_map_first_and_opens_it() {
    for q in ["design system map", "component dependencies", "component.map"] {
        let mut u = Ui::new(Session::new());
        let keys: Vec<String> = crate::menus::command_sections(q).into_iter().flat_map(|(_, rows)| rows).map(|r| r.key).collect();
        // The data-only command would close the palette and show nothing.
        assert!(!keys.contains(&"command:component.map".to_string()), "{q}: {keys:?}");
        if q == "component.map" {
            continue;
        }
        assert_eq!(keys.first().map(String::as_str), Some("command:designSystem.open"), "{q}: {keys:?}");
        crate::menus::run_action(&mut u.app, &keys[0]);
        assert!(u.app.ui.design_map, "{q}: the map opens");
    }
}
