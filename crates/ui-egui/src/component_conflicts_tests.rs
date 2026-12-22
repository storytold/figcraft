//! The Design panel's warning about variants that share property values, driven through egui
//! headless: it comes with Select conflicting variants, on the set and on a conflicting variant,
//! and one click selects every variant in the conflicting groups; and its warning about variant
//! names that aren't `Property=Value` pairs, until they are renamed.

use egui::accesskit::Node;
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::component_swap_default_tests::{centre, click, tree};
use crate::layers_drag_tests::Ui;

const WARNING: &str = "Some variants have the same property values: give each one a unique combination";
const SELECT: &str = "Select conflicting variants";

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A component set made from frames with these names, side by side; the set is selected.
fn set_of(names: &[&str]) -> (Session, NodeId) {
    let mut s = Session::new();
    let frames: Vec<NodeId> = names
        .iter()
        .enumerate()
        .map(|(k, name)| id(s.execute("frame.create", &json!({"x": k * 100, "y": 20, "width": 80, "height": 40, "name": name})).unwrap()))
        .collect();
    let set = id(s.execute("component.createSet", &json!({"ids": frames})).unwrap());
    (s, set)
}

fn variants(s: &Session, set: NodeId) -> Vec<NodeId> {
    let mut v = s.doc().unwrap().node(set).unwrap().children.clone();
    v.sort();
    v
}

/// A button's label, or a text label's value.
fn shown(nodes: &[Node], text: &str) -> bool {
    nodes.iter().any(|n| (n.label() == Some(text) || n.value() == Some(text)) && n.bounds().is_some())
}

fn press(u: &mut Ui, nodes: &[Node], label: &str) {
    let b = nodes.iter().find(|n| n.label() == Some(label) && n.bounds().is_some()).expect(label);
    click(u, centre(b));
    u.frame(vec![]);
}

fn selection(u: &Ui) -> Vec<NodeId> {
    let mut sel = u.app.session.selection().to_vec();
    sel.sort();
    sel
}

#[test]
fn a_set_of_three_cards_selects_its_conflicting_variants() {
    let (s, set) = set_of(&["Card", "Card", "Card"]);
    let all = variants(&s, set);
    assert_eq!(all.len(), 3);
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    assert!(shown(&nodes, WARNING), "the set warns about its variants");
    press(&mut u, &nodes, SELECT);
    assert_eq!(selection(&u), all, "one click selects all three variants");
}

#[test]
fn a_conflicting_variant_offers_the_button_too() {
    let (mut s, set) = set_of(&["Card", "Card", "Card"]);
    let all = variants(&s, set);
    s.execute("select.set", &json!({"ids": [all[1]]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    assert!(shown(&nodes, WARNING), "the variant warns");
    press(&mut u, &nodes, SELECT);
    assert_eq!(selection(&u), all);
}

#[test]
fn only_the_variants_that_conflict_are_selected() {
    let (s, set) = set_of(&["Size=S", "Size=S", "Size=L"]);
    let doc = s.doc().unwrap();
    let small: Vec<NodeId> = variants(&s, set).into_iter().filter(|v| doc.node(*v).unwrap().name == "Size=S").collect();
    assert_eq!(small.len(), 2);
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    press(&mut u, &nodes, SELECT);
    assert_eq!(selection(&u), small, "the unique variant stays unselected");
}

#[test]
fn a_variant_named_without_a_property_is_flagged_until_renamed() {
    const INVALID: &str = "Some variant names aren't Property=Value pairs, so their values can't be chosen: rename them";
    let (mut s, set) = set_of(&["State=Idle", "State=Busy"]);
    let busy = variants(&s, set)[1];
    s.execute("node.set", &json!({"ids": [busy], "props": {"name": "Busy"}})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    assert!(shown(&nodes, INVALID) && !shown(&nodes, WARNING), "the set flags the name, not a conflict");
    press(&mut u, &nodes, "Select invalid variants");
    assert_eq!(selection(&u), vec![busy], "the button selects the malformed variant");
    assert!(shown(&tree(&mut u), INVALID), "the variant itself warns too");
    u.app.session.execute("node.set", &json!({"ids": [busy], "props": {"name": "State=Busy"}})).unwrap();
    assert!(!shown(&tree(&mut u), INVALID), "renaming it clears the warning");
}

#[test]
fn a_set_without_conflicts_shows_neither() {
    let (s, set) = set_of(&["Size=S", "Size=M", "Size=L"]);
    let first = variants(&s, set)[0];
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    assert!(shown(&nodes, "Properties"), "the set's properties are shown");
    assert!(!shown(&nodes, WARNING) && !shown(&nodes, SELECT), "the set has no warning or button");
    u.app.session.execute("select.set", &json!({"ids": [first]})).unwrap();
    let nodes = tree(&mut u);
    assert!(shown(&nodes, "Select component set"), "the variant's section is shown");
    assert!(!shown(&nodes, WARNING) && !shown(&nodes, SELECT), "a variant has no warning or button");
}
