//! The search at the top of a slot's fill menu and of the Preferred components menu, driven
//! through egui headless, as in the instance-swap menus (#1338): typing filters the components by
//! name, Enter picks one (filling the slot, or ticking a preferred component while the menu stays
//! open) and Escape clears the search, then closes the menu.

use egui::accesskit::{Node, Role};
use egui::{Event, Key, Modifiers, Pos2};
use figcraft_doc::{NodeId, NodeKind, PropDef};
use figcraft_engine::Session;
use serde_json::json;

use crate::component_swap_default_tests::{centre, click, tree};
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn key(u: &mut Ui, key: Key) {
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }
}

fn typed(u: &mut Ui, text: &str) {
    u.frame(vec![Event::Text(text.into())]);
    u.frame(vec![]);
}

/// Whether the menu shows a row or text `name` (one that wasn't on screen, at `before`, before it
/// opened).
fn shown(u: &mut Ui, before: &[Pos2], name: &str) -> bool {
    tree(u).iter().any(|n| n.label().or(n.value()) == Some(name) && n.bounds().is_some() && !before.contains(&centre(n)))
}

fn labelled(u: &mut Ui) -> Vec<Pos2> {
    tree(u).iter().filter(|n| n.label().is_some() && n.bounds().is_some()).map(centre).collect()
}

/// A "Card" component with a slot "Content" that prefers "Star", components "Heart", "Star" and
/// "Glyph 1" to "Glyph 12", and an instance of Card. Returns (session, card, instance, star).
fn setup() -> (Session, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let mut comp = |s: &mut Session, name: &str, k: usize| {
        let f =
            id(s.execute("frame.create", &json!({"x": 400 + (k % 10) * 40, "y": (k / 10) * 40, "width": 24, "height": 24, "name": name})).unwrap());
        id(s.execute("component.create", &json!({"ids": [f]})).unwrap())
    };
    comp(&mut s, "Heart", 0);
    let star = comp(&mut s, "Star", 1);
    for k in 1..=12 {
        comp(&mut s, &format!("Glyph {k}"), k + 1);
    }
    let card = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 120, "name": "Card"})).unwrap());
    let content = id(s.execute("frame.create", &json!({"x": 10, "y": 10, "width": 180, "height": 100, "parent": card, "name": "Content"})).unwrap());
    let card = id(s.execute("component.create", &json!({"ids": [card]})).unwrap());
    s.execute("component.makeSlot", &json!({"id": content, "name": "Content", "preferred": [star.0]})).unwrap();
    let inst = id(s.execute("instance.create", &json!({"component": card.0, "x": 0, "y": 300})).unwrap());
    (s, card, inst, star)
}

fn ui(s: Session) -> Ui {
    let u = Ui::new(s);
    u.ctx.enable_accesskit();
    u
}

/// The components filling the instance's slot, by name.
fn slot_content(u: &Ui, inst: NodeId) -> Vec<String> {
    let doc = u.app.session.doc().unwrap();
    let slot = doc.subtree(inst).into_iter().find(|d| doc.node(*d).is_some_and(|n| n.name == "Content")).unwrap();
    doc.node(slot)
        .unwrap()
        .children
        .iter()
        .filter_map(|c| match doc.node(*c).map(|n| &n.kind) {
            Some(NodeKind::Instance { component, .. }) => doc.node(*component).map(|m| m.name.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_slot_menu_filters_both_groups_and_fills_the_slot_with_the_keyboard() {
    let (mut s, _, inst, _) = setup();
    s.execute("select.set", &json!({"ids": [inst.0]})).unwrap();
    let mut u = ui(s);
    let combo = tree(&mut u)
        .into_iter()
        .find(|n| n.role() == Role::ComboBox && n.value() == Some("Empty") && n.bounds().is_some())
        .expect("the instance's Content slot has a fill menu");
    let before = labelled(&mut u);
    click(&mut u, centre(&combo));
    for name in ["Preferred", "All components", "Heart", "Glyph 1", "Select slot"] {
        assert!(shown(&mut u, &before, name), "{name} in the open menu");
    }
    // Typing filters the Preferred and All components groups; a group without a match drops out,
    // and Select slot stays below.
    typed(&mut u, "gLyPh 1");
    assert!(shown(&mut u, &before, "Glyph 1") && shown(&mut u, &before, "Glyph 12"));
    assert!(!shown(&mut u, &before, "Heart") && !shown(&mut u, &before, "Glyph 2"), "the rest are filtered out");
    assert!(!shown(&mut u, &before, "Preferred"), "Star doesn't match");
    assert!(shown(&mut u, &before, "Select slot"), "the commands stay under the list");
    typed(&mut u, "x");
    assert!(shown(&mut u, &before, "No matching components"));
    // Escape clears the search; the menu stays open with everything again.
    key(&mut u, Key::Escape);
    assert!(shown(&mut u, &before, "Preferred") && shown(&mut u, &before, "Heart"));
    // Star matches in both groups: Enter picks the first (the preferred one) and closes the menu.
    typed(&mut u, "star");
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(slot_content(&u, inst), ["Star"], "Enter inserts the match into the slot");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    assert!(!shown(&mut u, &before, "Select slot"), "picking closes the menu");
}

#[test]
fn the_slot_menu_steps_to_a_match_and_escape_closes_it_when_empty() {
    let (mut s, _, inst, _) = setup();
    s.execute("select.set", &json!({"ids": [inst.0]})).unwrap();
    let mut u = ui(s);
    let combo = tree(&mut u).into_iter().find(|n| n.role() == Role::ComboBox && n.value() == Some("Empty")).unwrap();
    let before = labelled(&mut u);
    click(&mut u, centre(&combo));
    key(&mut u, Key::Escape);
    assert!(!shown(&mut u, &before, "Select slot"), "with nothing to clear Escape closes the menu");
    assert!(slot_content(&u, inst).is_empty());
    click(&mut u, centre(&combo));
    typed(&mut u, "glyph 1");
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(slot_content(&u, inst), ["Glyph 10"], "the second of Glyph 1, Glyph 10…");
}

fn preferred(u: &Ui, card: NodeId) -> Vec<NodeId> {
    match u.app.session.doc().unwrap().node(card).map(|n| &n.kind) {
        Some(NodeKind::Component { props, .. }) => match props.get("Content") {
            Some(PropDef::Slot { preferred }) => preferred.clone(),
            other => panic!("not a slot: {other:?}"),
        },
        _ => panic!("not a component"),
    }
}

fn component(u: &Ui, name: &str) -> NodeId {
    let doc = u.app.session.doc().unwrap();
    doc.nodes().find(|n| n.name == name && matches!(n.kind, NodeKind::Component { .. })).unwrap().id
}

#[test]
fn the_preferred_menu_filters_and_toggles_with_the_keyboard_staying_open() {
    let (mut s, card, _, star) = setup();
    s.execute("select.set", &json!({"ids": [card.0]})).unwrap();
    let mut u = ui(s);
    let edit = tree(&mut u).into_iter().find(|n| n.label() == Some("Edit property") && n.bounds().is_some()).expect("the slot's edit button");
    click(&mut u, centre(&edit));
    u.frame(vec![]);
    assert_eq!(u.app.ui.prop_edit.as_ref().map(|e| e.name.as_str()), Some("Content"));
    let menu: Node = tree(&mut u)
        .into_iter()
        .find(|n| n.value().is_some_and(|v| v.starts_with("1 preferred")) && n.bounds().is_some())
        .expect("the preferred menu");
    let before = labelled(&mut u);
    click(&mut u, centre(&menu));
    assert!(shown(&mut u, &before, "✓ Star") && shown(&mut u, &before, "Heart"), "ticked and unticked components");
    typed(&mut u, "GLYPH 1");
    assert!(shown(&mut u, &before, "Glyph 1") && shown(&mut u, &before, "Glyph 11"));
    assert!(!shown(&mut u, &before, "Heart") && !shown(&mut u, &before, "✓ Star"), "the rest are filtered out");
    // Enter ticks the first match and the menu stays open with the search, to tick another.
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    let glyph1 = component(&u, "Glyph 1");
    assert_eq!(preferred(&u, card), [star, glyph1]);
    assert!(shown(&mut u, &before, "✓ Glyph 1"), "still open, Glyph 1 ticked");
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(preferred(&u, card), [star, glyph1, component(&u, "Glyph 10")]);
    // Enter on a ticked one unticks it.
    key(&mut u, Key::ArrowUp);
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(preferred(&u, card), [star, component(&u, "Glyph 10")]);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    // Escape clears the search, then closes the menu, leaving the Edit property window open.
    key(&mut u, Key::Escape);
    assert!(shown(&mut u, &before, "Heart") && shown(&mut u, &before, "✓ Star"));
    key(&mut u, Key::Escape);
    assert!(!shown(&mut u, &before, "Heart"), "closed");
    assert_eq!(u.app.ui.prop_edit.as_ref().map(|e| e.name.as_str()), Some("Content"), "the window stays");
}
