//! The "+" under a selected variant: it adds a copy beside the variant, named after its value
//! with " copy", selects it and opens that value in the Design panel for typing a new one.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// Three 24 × 24 icon variants (`name=globe`, `card`, `box`) in a set, the last one selected.
fn icons() -> (Ui, Vec<NodeId>) {
    let mut s = Session::new();
    let mut variants = Vec::new();
    for (i, name) in ["globe", "card", "box"].iter().enumerate() {
        let f =
            s.execute("frame.create", &json!({"x": 100.0 + i as f64 * 44.0, "y": 100, "width": 24, "height": 24})).unwrap()["id"].as_u64().unwrap();
        s.execute("node.set", &json!({"ids": [f], "props": {"name": format!("name={name}")}})).unwrap();
        let c = s.execute("component.create", &json!({"ids": [f]})).unwrap()["id"].as_u64().unwrap();
        variants.push(NodeId(c));
    }
    s.execute("component.combineVariants", &json!({"ids": variants})).unwrap();
    s.execute("select.set", &json!({"ids": [variants[2]]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, variants)
}

/// The middle of each accessible node with `role` whose label (or value) is `text`.
pub(crate) fn find(u: &mut Ui, role: Role, text: &str) -> Vec<Pos2> {
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == role && (n.label() == Some(text) || n.value() == Some(text)))
        .filter_map(|n| n.bounds())
        .map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .collect()
}

/// The "+" under the selected variant (the Design panel may have an Add variant button too).
fn plus(u: &mut Ui, v: NodeId) -> Pos2 {
    let b = u.app.session.doc().unwrap().world_bounds(v).unwrap();
    let under = u.app.to_screen((b.x0 + b.x1) / 2.0, b.y1);
    let found = find(u, Role::Button, "Add variant");
    found.into_iter().filter(|p| p.y > under.y).min_by(|a, b| a.distance(under).total_cmp(&b.distance(under))).expect("the + under the variant")
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    u.frame(vec![]);
}

fn name(u: &Ui, id: NodeId) -> String {
    u.app.session.doc().unwrap().node(id).unwrap().name.clone()
}

fn key(u: &mut Ui, key: Key) {
    u.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![]);
}

#[test]
fn the_plus_under_a_variant_adds_a_copy_beside_it_to_type_a_name_for() {
    let (mut u, v) = icons();
    let p = plus(&mut u, v[2]);
    click(&mut u, p);
    let sel = u.app.session.ds().unwrap().selection.clone();
    assert_eq!(sel.len(), 1);
    let copy = sel[0];
    assert_ne!(copy, v[2], "the copy is selected");
    assert_eq!(name(&u, copy), "name=box copy");
    let (b, c) = {
        let doc = u.app.session.doc().unwrap();
        (doc.world_bounds(v[2]).unwrap(), doc.world_bounds(copy).unwrap())
    };
    assert_eq!((c.x0 - b.x1, c.y0), (20.0, b.y0), "beside the variant");
    assert!(!find(&mut u, Role::TextInput, "box copy").is_empty(), "its value is open for typing");
    // Typing replaces the value (it is selected), Enter renames the variant.
    u.frame(vec![Event::Text("bag".into())]);
    key(&mut u, Key::Enter);
    assert_eq!(name(&u, copy), "name=bag");
    assert!(u.app.ui.variant_value_edit.is_none());
    assert!(find(&mut u, Role::TextInput, "bag").is_empty(), "the field is a dropdown again");
}

#[test]
fn escape_keeps_the_copys_name() {
    let (mut u, v) = icons();
    let p = plus(&mut u, v[2]);
    click(&mut u, p);
    let copy = u.app.session.ds().unwrap().selection[0];
    u.frame(vec![Event::Text("bag".into())]);
    key(&mut u, Key::Escape);
    assert_eq!(name(&u, copy), "name=box copy");
    assert!(u.app.ui.variant_value_edit.is_none());
}
