//! The search at the top of a slot's fill menu and of the Preferred components menu, driven
//! through egui headless, as in the instance-swap menus (#1338): typing filters the components by
//! name, Enter picks one (filling the slot, or ticking a preferred component while the menu stays
//! open) and Escape clears the search, then closes the menu.

use egui::accesskit::{Node, Role};
use egui::{Key, Pos2};
use figcraft_doc::{NodeId, NodeKind, PropDef};
use figcraft_engine::Session;
use serde_json::json;

use crate::component_swap_default_tests::{centre, click, id, tree};
use crate::component_swap_search_tests::{component, key, shown, typed};
use crate::layers_drag_tests::Ui;

fn labelled(u: &mut Ui) -> Vec<Pos2> {
    tree(u).iter().filter(|n| n.label().is_some() && n.bounds().is_some()).map(centre).collect()
}

/// A "Card" component with a slot "Content" that prefers "Star", components "Heart", "Star" and
/// "Glyph 1" to "Glyph 12", and an instance of Card. Returns (session, card, instance, star).
fn setup() -> (Session, NodeId, NodeId, NodeId) {
    setup_with(12)
}

/// [`setup`] with "Glyph 1" to "Glyph `glyphs`".
fn setup_with(glyphs: usize) -> (Session, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let comp = |s: &mut Session, name: &str, k: usize| {
        let f =
            id(s.execute("frame.create", &json!({"x": 400 + (k % 10) * 40, "y": (k / 10) * 40, "width": 24, "height": 24, "name": name})).unwrap());
        id(s.execute("component.create", &json!({"ids": [f]})).unwrap())
    };
    comp(&mut s, "Heart", 0);
    let star = comp(&mut s, "Star", 1);
    for k in 1..=glyphs {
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

/// Selects the instance and opens its Content slot's fill menu. Returns (ui, instance, the menu's
/// field, what was on screen before the menu opened).
fn open_slot_menu() -> (Ui, NodeId, Pos2, Vec<Pos2>) {
    let (mut s, _, inst, _) = setup();
    s.execute("select.set", &json!({"ids": [inst.0]})).unwrap();
    let mut u = ui(s);
    let combo = tree(&mut u)
        .into_iter()
        .find(|n| n.role() == Role::ComboBox && n.value() == Some("Empty") && n.bounds().is_some())
        .map(|n| centre(&n))
        .expect("the instance's Content slot has a fill menu");
    let before = labelled(&mut u);
    click(&mut u, combo);
    (u, inst, combo, before)
}

#[test]
fn the_slot_menu_filters_both_groups_and_fills_the_slot_with_the_keyboard() {
    let (mut u, inst, _, before) = open_slot_menu();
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
    let (mut u, inst, combo, before) = open_slot_menu();
    key(&mut u, Key::Escape);
    assert!(!shown(&mut u, &before, "Select slot"), "with nothing to clear Escape closes the menu");
    assert!(slot_content(&u, inst).is_empty());
    click(&mut u, combo);
    typed(&mut u, "glyph 1");
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(slot_content(&u, inst), ["Glyph 10"], "the second of Glyph 1, Glyph 10…");
}

/// A temporary file path for test `tag`.
fn temp_file(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("figcraft-slot-lib-{tag}-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()))
}

/// Publishes a library with a "Badge" component to `path`. Returns (library id, Badge's id there).
fn publish_badge(path: &std::path::Path) -> (String, NodeId) {
    let mut kit = Session::new();
    let f = id(kit.execute("frame.create", &json!({"x": 0, "y": 0, "width": 24, "height": 24, "name": "Badge"})).unwrap());
    let badge = id(kit.execute("component.create", &json!({"ids": [f]})).unwrap());
    let library = kit.execute("library.publish", &json!({})).unwrap()["id"].as_str().unwrap().to_string();
    kit.execute("file.saveAs", &json!({"path": path})).unwrap();
    (library, badge)
}

/// The only child of `slot` (failing unless it has exactly one), an instance: (it, its main, the
/// main's library source).
fn only_linked_child(s: &Session, slot: NodeId) -> (NodeId, NodeId, Option<(String, NodeId)>) {
    let doc = s.doc().unwrap();
    let [child] = doc.node(slot).unwrap().children[..] else { panic!("not exactly one child in the slot") };
    let Some(NodeKind::Instance { component, .. }) = doc.node(child).map(|n| &n.kind) else { panic!("not an instance") };
    (child, *component, figcraft_engine::library::library_source(doc, *component).map(|(l, k)| (l.to_string(), k)))
}

/// With the library at `path` enabled, selects the instance's empty Content slot, searches its
/// picker for Badge and picks it. Returns (ui, slot).
fn fill_slot_from_library(path: &std::path::Path) -> (Ui, NodeId) {
    let (mut s, _, inst, _) = setup();
    s.execute("library.add", &json!({"path": path})).unwrap();
    let slot = {
        let doc = s.doc().unwrap();
        doc.subtree(inst).into_iter().find(|d| doc.node(*d).is_some_and(|n| n.name == "Content")).unwrap()
    };
    s.execute("select.set", &json!({"ids": [slot.0]})).unwrap();
    let mut u = ui(s);
    let combo = tree(&mut u).into_iter().find(|n| n.role() == Role::ComboBox && n.value() == Some("Empty") && n.bounds().is_some());
    let combo = combo.expect("the selected slot's picker");
    let before = labelled(&mut u);
    click(&mut u, centre(&combo));
    typed(&mut u, "badge");
    assert!(shown(&mut u, &before, "Badge"), "the library's component, never used in this file, is offered");
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    (u, slot)
}

#[test]
fn the_slot_picker_fills_the_slot_with_one_linked_instance_of_an_unused_library_component() {
    let (path, file) = (temp_file("kit"), temp_file("consumer"));
    let (library, badge) = publish_badge(&path);
    let (mut u, slot) = fill_slot_from_library(&path);
    assert_eq!(only_linked_child(&u.app.session, slot).2, Some((library.clone(), badge)));
    u.app.session.execute("file.saveAs", &json!({"path": file})).unwrap();
    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path": file})).unwrap();
    assert_eq!(only_linked_child(&reopened, slot).2, Some((library, badge)), "still linked once reopened");
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(path);
}

#[test]
fn one_undo_takes_back_a_library_component_put_in_a_slot() {
    let path = temp_file("undo");
    publish_badge(&path);
    let (mut u, slot) = fill_slot_from_library(&path);
    let (_, main, _) = only_linked_child(&u.app.session, slot);
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(slot).unwrap().children.is_empty(), "the slot is empty again");
    assert!(!doc.contains(main), "the imported component is gone too");
    let _ = std::fs::remove_file(path);
}

/// The label of the widget that has the keyboard.
fn focused(u: &mut Ui) -> Option<String> {
    let update = u.frame_output(vec![]).platform_output.accesskit_update?;
    update.nodes.iter().find(|(k, _)| *k == update.focus).and_then(|(_, n)| n.label().map(str::to_string))
}

/// With Heart filling the slot and "star" typed in its menu (Enter on the search would insert
/// Star), Tab to the command `name` and press Enter. Returns (ui, instance, slot).
fn enter_on_slot_command(name: &str) -> (Ui, NodeId, NodeId) {
    let (mut s, _, inst, _) = setup();
    let slot = {
        let doc = s.doc().unwrap();
        doc.subtree(inst).into_iter().find(|d| doc.node(*d).is_some_and(|n| n.name == "Content")).unwrap()
    };
    let heart = s.doc().unwrap().nodes().find(|n| n.name == "Heart").unwrap().id;
    s.execute("instance.slotInsert", &json!({"id": slot.0, "component": heart.0})).unwrap();
    s.execute("select.set", &json!({"ids": [inst.0]})).unwrap();
    let mut u = ui(s);
    let combo = tree(&mut u)
        .into_iter()
        // Not the Export section's Layout choice ("Each layer's own settings").
        .find(|n| n.role() == Role::ComboBox && n.label() != Some("Layout") && n.value().is_some_and(|v| v.contains("layer")) && n.bounds().is_some())
        .expect("the filled slot's menu");
    click(&mut u, centre(&combo));
    typed(&mut u, "star");
    for _ in 0..20 {
        if focused(&mut u).as_deref() == Some(name) {
            break;
        }
        key(&mut u, Key::Tab);
    }
    assert_eq!(focused(&mut u).as_deref(), Some(name), "Tab reaches {name}");
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    (u, inst, slot)
}

#[test]
fn enter_on_select_slot_selects_the_slot_instead_of_inserting_a_match() {
    let (u, inst, slot) = enter_on_slot_command("Select slot");
    assert_eq!(slot_content(&u, inst), ["Heart"], "nothing inserted");
    assert_eq!(u.app.session.selection(), [slot]);
}

#[test]
fn enter_on_reset_slot_resets_the_slot_instead_of_inserting_a_match() {
    let (u, inst, _) = enter_on_slot_command("Reset slot");
    assert!(slot_content(&u, inst).is_empty(), "back to the main's (empty) content, nothing inserted");
}

#[test]
fn enter_on_clear_slot_empties_the_slot_instead_of_inserting_a_match() {
    let (u, inst, slot) = enter_on_slot_command("Clear slot");
    assert!(slot_content(&u, inst).is_empty(), "cleared, nothing inserted");
    assert!(figcraft_engine::components::slot_edited(u.app.session.doc().unwrap(), slot), "empty on purpose");
}

fn preferred(u: &Ui, card: NodeId) -> Vec<NodeId> {
    match u.app.session.doc().unwrap().node(card).map(|n| &n.kind) {
        Some(NodeKind::Component { props, .. }) => match props.get("Content") {
            Some(PropDef::Slot { preferred, .. }) => preferred.clone(),
            other => panic!("not a slot: {other:?}"),
        },
        _ => panic!("not a component"),
    }
}

/// Selects `card`, opens its slot's Edit property window and the Preferred components menu in it;
/// returns what was on screen before the menu opened.
fn open_preferred(s: Session, card: NodeId) -> (Ui, Vec<Pos2>) {
    let mut s = s;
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
    // The frame the app draws after a menu opens: the search field holds on to the arrows from then on.
    u.frame(vec![]);
    (u, before)
}

/// Where the menu's row `name` is on screen.
fn row_at(u: &mut Ui, before: &[Pos2], name: &str) -> Option<Pos2> {
    tree(u).iter().find(|n| n.label() == Some(name) && n.bounds().is_some() && !before.contains(&centre(n))).map(centre)
}

#[test]
fn the_preferred_menu_filters_and_toggles_with_the_keyboard_staying_open() {
    let (s, card, _, star) = setup();
    let (mut u, before) = open_preferred(s, card);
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

#[test]
fn ticking_with_enter_far_down_the_list_keeps_it_scrolled_there() {
    let (s, card, _, star) = setup_with(60);
    let (mut u, before) = open_preferred(s, card);
    // Step far past the rows that fit, and tick that one: the list scrolls to it.
    for _ in 0..40 {
        key(&mut u, Key::ArrowDown);
    }
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    let ticked = *preferred(&u, card).last().unwrap();
    assert_ne!(ticked, star);
    let name = u.app.session.doc().unwrap().node(ticked).unwrap().name.clone();
    let at = row_at(&mut u, &before, &format!("✓ {name}")).expect("still open, the row ticked");
    // Scrolled back to the top, the 41st row would be far below the menu, off the screen.
    let search = tree(&mut u).into_iter().find(|n| n.role() == Role::TextInput && !before.contains(&centre(n))).map(|n| centre(&n)).unwrap();
    assert!(at.y > search.y && at.y - search.y < 400.0, "the row ticked stays in view in the menu: {search:?} → {at:?}");
    // Enter again unticks it, where it is.
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(preferred(&u, card), [star]);
    assert_eq!(row_at(&mut u, &before, &name), Some(at), "the list stays where it was");
    // The next one down ticks as well.
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    let next = *preferred(&u, card).last().unwrap();
    assert_ne!(next, ticked, "another one ticked");
    let next = u.app.session.doc().unwrap().node(next).unwrap().name.clone();
    let below = row_at(&mut u, &before, &format!("✓ {next}")).expect("the second one ticked, on screen");
    assert!(below.y > search.y && below.y - search.y < 400.0, "in view in the menu: {search:?} → {below:?}");
}

#[test]
fn after_a_click_on_a_preferred_component_typing_searches_again() {
    let (s, card, _, star) = setup();
    let (mut u, before) = open_preferred(s, card);
    let heart = row_at(&mut u, &before, "Heart").expect("Heart in the menu");
    click(&mut u, heart);
    u.frame(vec![]);
    assert_eq!(preferred(&u, card), [star, component(&u, "Heart")]);
    assert!(shown(&mut u, &before, "✓ Heart"), "still open, Heart ticked");
    // The search has the keyboard again: typing filters straight away.
    typed(&mut u, "glyph 3");
    assert!(shown(&mut u, &before, "Glyph 3"));
    assert!(!shown(&mut u, &before, "✓ Heart") && !shown(&mut u, &before, "✓ Star"), "the rest are filtered out");
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(preferred(&u, card), [star, component(&u, "Heart"), component(&u, "Glyph 3")]);
}
