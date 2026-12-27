//! Dev Mode in the UI, driven headless (the harness is `present_tests`'): the compare view opens
//! from `dev.compare {show}`, switches to the overlay and closes with Escape before the focus view
//! does; the focus view's Escape; the annotation filter; the playground's instance-swap and slot
//! menus.

use egui::accesskit::{Node, Role};
use egui::{Event, Key, MouseWheelUnit, Pos2, TouchPhase, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::dev_compare::Mode;
use crate::dev_mode::CategoryFilter;
use crate::present_tests::{Ui, id};

fn setup() -> (Ui, figcraft_doc::NodeId, figcraft_doc::NodeId) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "Login"})).unwrap());
    let r = id(&s
        .execute("shape.rectangle", &json!({"x": 20, "y": 300, "width": 120, "height": 40, "parent": f, "props": {"fill": "#FF0000"}}))
        .unwrap());
    s.execute("node.set", &json!({"id": f, "props": {"devStatus": "readyForDev"}})).unwrap();
    s.execute("node.set", &json!({"id": r, "props": {"fill": "#00AA00", "width": 160}})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    (u, f, r)
}

#[test]
fn compare_view_opens_switches_and_closes_before_the_focus_view() {
    let (mut u, f, _) = setup();
    u.run("dev.focus", json!({"id": f}));
    u.run("dev.compare", json!({"id": f, "show": true}));
    assert_eq!(u.app.inspect()["devCompare"]["id"], json!(f.0));
    assert_eq!(u.app.inspect()["devFocus"], json!(f.0));
    if let Some(c) = u.app.ui.dev.compare.as_mut() {
        c.mode = Mode::Overlay;
        c.split = 0.3;
    }
    u.frames(2, Vec::new);
    assert_eq!(u.app.inspect()["devCompare"]["mode"], json!("overlay"));
    // Escape closes the compare view only; the next one leaves the focus view.
    let at = pos2(700.0, 450.0);
    u.key(at, Key::Escape);
    u.frame(vec![]);
    assert!(u.app.ui.dev.compare.is_none());
    assert_eq!(u.app.inspect()["devFocus"], json!(f.0));
    u.key(at, Key::Escape);
    u.frame(vec![]);
    assert_eq!(u.app.inspect()["devFocus"], json!(null));
}

#[test]
fn compare_view_follows_edits_and_resolving() {
    let (mut u, f, r) = setup();
    u.run("dev.compare", json!({"id": f, "show": true}));
    u.run("node.set", json!({"id": r, "props": {"height": 48}}));
    u.frames(2, Vec::new);
    assert!(u.app.ui.dev.compare.is_some(), "still open after an edit");
    u.run("dev.resolveChange", json!({"ids": [f]}));
    u.frames(2, Vec::new);
    // Nothing changed since: the view says so instead of comparing.
    assert!(u.app.ui.dev.compare.is_some());
    u.run("edit.delete", json!({"ids": [f]}));
    u.frames(2, Vec::new);
    assert!(u.app.ui.dev.compare.is_none(), "closes when its frame is gone");
}

#[test]
fn annotation_filter_and_categories_panel() {
    let (mut u, _, r) = setup();
    u.run("annotation.add", json!({"id": r, "label": "Tap target", "category": "Accessibility"}));
    u.run("annotation.add", json!({"id": r, "label": "Plain"}));
    u.run("select.set", json!({"ids": []}));
    for f in [CategoryFilter::All, CategoryFilter::Uncategorized, CategoryFilter::Only("accessibility".into())] {
        u.app.ui.dev.categories = f.clone();
        u.frames(2, Vec::new);
        assert_eq!(u.app.inspect()["annotationFilter"], json!(f.id()));
    }
    let doc = u.app.session.doc().unwrap().clone();
    assert_eq!(CategoryFilter::parse(&doc, "Accessibility"), Some(CategoryFilter::Only("accessibility".into())));
    assert_eq!(CategoryFilter::parse(&doc, "none"), Some(CategoryFilter::Uncategorized));
    assert_eq!(CategoryFilter::parse(&doc, "nope"), None);
}

#[test]
fn the_assets_list_shows_a_slice_with_a_preview_name_and_export_format() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200, "name": "Login"})).unwrap());
    s.execute("shape.rectangle", &json!({"x": 20, "y": 20, "width": 80, "height": 40, "parent": f, "props": {"fill": "#FF0000"}})).unwrap();
    // A slice with one export setting: its own format is what the row offers first.
    let slice = id(&s.execute("node.create", &json!({"type": "slice", "x": 10, "y": 10, "width": 100, "height": 60, "name": "Avatar"})).unwrap());
    s.execute("export.add", &json!({"ids": [slice], "setting": {"format": "webp", "size": "2x"}})).unwrap();
    s.execute("select.set", &json!({"ids": [slice]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    let out = u.frame_output(vec![]);
    let nodes: Vec<egui::accesskit::Node> =
        out.platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect();
    let find = |role: egui::accesskit::Role, label: &str| {
        nodes.iter().find(|n| n.role() == role && n.label() == Some(label)).unwrap_or_else(|| panic!("no {role:?} named {label:?}"))
    };
    // The row exports by a click, and the format under the name is a dropdown.
    find(egui::accesskit::Role::Button, "Export Avatar");
    let fmt = find(egui::accesskit::Role::ComboBox, "Format");
    assert_eq!(fmt.value(), Some("WebP"));
    assert_eq!(fmt.is_expanded(), Some(false));
    // A format picked there stays after the document changes.
    let at = centre(fmt);
    click(&mut u, at);
    let svg = tree(&mut u).into_iter().find(|n| n.label() == Some("SVG")).expect("SVG in the format menu");
    click(&mut u, centre(&svg));
    let revision = u.app.session.ds().unwrap().revision;
    u.app.session.execute("node.set", &json!({"ids": [slice], "props": {"name": "Avatar"}})).unwrap();
    u.app.session.execute("node.set", &json!({"ids": [f], "props": {"name": "Sign in"}})).unwrap();
    assert_ne!(u.app.session.ds().unwrap().revision, revision);
    let fmt = tree(&mut u).into_iter().find(|n| n.role() == Role::ComboBox && n.label() == Some("Format")).unwrap();
    assert_eq!(fmt.value(), Some("SVG"));
}

/// A "Button" component whose nested "Heart" instance is its instance-swap property "Icon", a
/// second icon "Star", and an instance of the button selected in the Inspect tab. Returns (ui,
/// instance, heart, star).
fn swap_setup() -> (crate::layers_drag_tests::Ui, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let icon = |s: &mut Session, name: &str, x: i32| {
        let f = id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 24, "height": 24, "name": name})).unwrap());
        id(&s.execute("component.create", &json!({"ids": [f]})).unwrap())
    };
    let (heart, star) = (icon(&mut s, "Heart", 0), icon(&mut s, "Star", 40));
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 100, "width": 120, "height": 40, "name": "Button"})).unwrap());
    let nested = id(&s.execute("instance.create", &json!({"component": heart, "x": 8, "y": 108, "parent": f})).unwrap());
    let button = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap());
    s.execute("component.addProperty", &json!({"id": button, "name": "Icon", "type": "instanceSwap", "default": heart, "layer": nested})).unwrap();
    let inst = id(&s.execute("instance.create", &json!({"component": button, "x": 0, "y": 300})).unwrap());
    s.execute("select.set", &json!({"ids": [inst]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    (u, inst, heart, star)
}

fn tree(u: &mut crate::layers_drag_tests::Ui) -> Vec<Node> {
    u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes.into_iter().map(|(_, n)| n).collect()
}

fn centre(n: &Node) -> Pos2 {
    let b = n.bounds().unwrap();
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

fn click(u: &mut crate::layers_drag_tests::Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
}

/// The playground's dropdown for property `name`, scrolled into view.
fn playground_combo(u: &mut crate::layers_drag_tests::Ui, name: &str) -> Option<Node> {
    playground_control(u, Role::ComboBox, name)
}

/// The playground's control with `role` for property `name`, scrolled into view.
fn playground_control(u: &mut crate::layers_drag_tests::Ui, role: Role, name: &str) -> Option<Node> {
    for _ in 0..20 {
        let combo = tree(u).into_iter().find(|n| n.role() == role && n.label() == Some(name))?;
        if centre(&combo).y < 860.0 {
            return Some(combo);
        }
        let wheel = Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Unknown,
            delta: vec2(0.0, -100.0),
            phase: TouchPhase::Move,
            modifiers: Default::default(),
        };
        u.frame(vec![Event::PointerMoved(pos2(1300.0, 500.0)), wheel]);
        for _ in 0..30 {
            u.frame(vec![]);
        }
    }
    None
}

#[test]
fn the_playground_swaps_an_instance_in_the_preview_only() {
    let (mut u, inst, heart, star) = swap_setup();
    let (doc, undo) = (u.app.session.ds().unwrap().doc.clone(), u.app.session.undo_depth());
    let combo = playground_combo(&mut u, "Icon").expect("the playground has a dropdown for the instance-swap property");
    assert_eq!(combo.value(), Some("Heart"));
    // Open it and pick Star: the item that wasn't there before the menu opened.
    let before: Vec<Pos2> = tree(&mut u).iter().filter(|n| n.label() == Some("Star")).map(centre).collect();
    click(&mut u, centre(&combo));
    let item = tree(&mut u).into_iter().find(|n| n.label() == Some("Star") && !before.contains(&centre(n))).expect("Star in the menu");
    click(&mut u, centre(&item));
    let combo = playground_combo(&mut u, "Icon").unwrap();
    assert_eq!(combo.value(), Some("Star"), "the playground shows the swapped icon");
    // The file isn't touched: the instance still has the heart, nothing to undo.
    assert!(std::sync::Arc::ptr_eq(&doc, &u.app.session.ds().unwrap().doc));
    assert_eq!(u.app.session.undo_depth(), undo);
    let props = u.app.session.execute("component.properties", &json!({"id": inst})).unwrap();
    assert_eq!(props["properties"][0]["value"], json!(heart.0), "{star:?}");
}

/// A "Card" component whose "Content" frame is a slot holding a rectangle, "Chip", "Badge" and
/// "Ring" components, and an instance of the card selected in the Inspect tab. Returns (ui, card,
/// badge, ring).
fn slot_setup() -> (crate::layers_drag_tests::Ui, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let comp = |s: &mut Session, name: &str, x: i32| {
        let f = id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 40, "height": 20, "name": name})).unwrap());
        id(&s.execute("component.create", &json!({"ids": [f]})).unwrap())
    };
    let (_, badge, ring) = (comp(&mut s, "Chip", 0), comp(&mut s, "Badge", 60), comp(&mut s, "Ring", 120));
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 100, "width": 300, "height": 200, "name": "Card"})).unwrap());
    let content = id(&s.execute("frame.create", &json!({"x": 10, "y": 150, "width": 280, "height": 140, "parent": f, "name": "Content"})).unwrap());
    s.execute("shape.rectangle", &json!({"x": 10, "y": 150, "width": 100, "height": 40, "parent": content})).unwrap();
    let card = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap());
    s.execute("component.makeSlot", &json!({"id": content})).unwrap();
    let inst = id(&s.execute("instance.create", &json!({"component": card, "x": 0, "y": 400})).unwrap());
    s.execute("select.set", &json!({"ids": [inst]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    (u, card, badge, ring)
}

#[test]
fn the_playground_slot_menu_searches_and_keeps_what_was_tried_when_a_pick_is_refused() {
    use crate::component_swap_search_tests::{key, shown, typed};
    let (mut u, card, badge, ring) = slot_setup();
    let doc = u.app.session.ds().unwrap().doc.clone();
    let combo = playground_combo(&mut u, "Content").expect("the playground has a dropdown for the slot");
    assert_eq!(combo.value(), Some("Default content"));
    let before: Vec<Pos2> = tree(&mut u).iter().filter(|n| n.label().is_some()).map(centre).collect();
    // Search by keyboard: the search field has it once the menu opens.
    click(&mut u, centre(&combo));
    assert!(shown(&mut u, &before, "Chip") && shown(&mut u, &before, "Badge") && shown(&mut u, &before, "Empty"));
    typed(&mut u, "chi");
    assert!(!shown(&mut u, &before, "Badge"), "filtered out");
    key(&mut u, Key::Enter);
    assert_eq!(playground_combo(&mut u, "Content").unwrap().value(), Some("Chip"));
    assert!(std::sync::Arc::ptr_eq(&doc, &u.app.session.ds().unwrap().doc), "the file isn't touched");
    // A pick that can't be tried (the badge is deleted before its preview is made) says why and
    // keeps what was tried before.
    let refusal = |u: &mut crate::layers_drag_tests::Ui| {
        tree(u).into_iter().find(|n| n.role() == Role::Status && n.label().is_some_and(|l| l.contains("`Content`")))
    };
    assert!(refusal(&mut u).is_none());
    let at = centre(&playground_combo(&mut u, "Content").unwrap());
    click(&mut u, at);
    let item = tree(&mut u).into_iter().find(|n| n.label() == Some("Badge") && !before.contains(&centre(n))).expect("Badge in the menu");
    click(&mut u, centre(&item));
    let selection = u.app.session.selection().to_vec();
    u.app.session.execute("edit.delete", &json!({"ids": [badge]})).unwrap();
    u.app.session.execute("select.set", &json!({"ids": selection})).unwrap();
    assert!(refusal(&mut u).is_some(), "the reason is shown");
    assert_eq!(playground_combo(&mut u, "Content").unwrap().value(), Some("Chip"), "the chip stays");
    // A slot that takes only its preferred components lists only those.
    u.app.session.execute("component.editProperty", &json!({"id": card, "name": "Content", "preferred": [ring], "preferredOnly": true})).unwrap();
    let at = centre(&playground_combo(&mut u, "Content").unwrap());
    click(&mut u, at);
    assert!(shown(&mut u, &before, "Ring") && !shown(&mut u, &before, "Chip"));
}

/// A component made of a frame "Kind=`kind`" (the `i`th, side by side) holding a text layer, or a
/// "Content" frame with a rectangle in it when `slot`. Returns (component, inner layer).
fn tile(s: &mut Session, i: usize, kind: &str, slot: bool) -> (NodeId, NodeId) {
    let (x, y) = (400 * i, 100);
    let f = id(&s.execute("frame.create", &json!({"x": x, "y": y, "width": 300, "height": 200, "name": format!("Kind={kind}")})).unwrap());
    let inner = if slot {
        let c = id(&s.execute("frame.create", &json!({"x": x + 10, "y": 110, "width": 200, "height": 100, "parent": f, "name": "Content"})).unwrap());
        s.execute("shape.rectangle", &json!({"x": x + 10, "y": 110, "width": 100, "height": 40, "parent": c})).unwrap();
        c
    } else {
        id(&s.execute("text.create", &json!({"text": "Hello", "x": x + 10, "y": 110, "parent": f})).unwrap())
    };
    (id(&s.execute("component.create", &json!({"ids": [f]})).unwrap()), inner)
}

/// A component "`name`" off to the side.
fn small_component(s: &mut Session, name: &str, x: i32) -> NodeId {
    let f = id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 40, "height": 20, "name": name})).unwrap());
    id(&s.execute("component.create", &json!({"ids": [f]})).unwrap())
}

/// `comps` combined into a "Kind" set, and an instance of the first selected in the Inspect tab.
fn inspect_variants(mut s: Session, comps: &[NodeId]) -> crate::layers_drag_tests::Ui {
    s.execute("component.combineVariants", &json!({"ids": comps})).unwrap();
    let inst = id(&s.execute("instance.create", &json!({"component": comps[0], "x": 0, "y": 400})).unwrap());
    s.execute("select.set", &json!({"ids": [inst]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    u
}

/// Pick `option` in the playground's "Kind" variant dropdown.
fn pick_kind(u: &mut crate::layers_drag_tests::Ui, option: &str) {
    let before: Vec<Pos2> = tree(u).iter().filter(|n| n.label().is_some()).map(centre).collect();
    let at = centre(&playground_combo(u, "Kind").expect("the variant dropdown"));
    click(u, at);
    let item = tree(u).into_iter().find(|n| n.label() == Some(option) && !before.contains(&centre(n))).expect("the option in the menu");
    click(u, centre(&item));
}

/// Whether the playground says a `Content` value was refused.
fn content_refused(u: &mut crate::layers_drag_tests::Ui) -> bool {
    tree(u).into_iter().any(|n| n.role() == Role::Status && n.label().is_some_and(|l| l.contains("`Content`")))
}

#[test]
fn the_playground_switches_to_a_variant_that_has_a_tried_text_name_as_a_slot() {
    use crate::component_swap_search_tests::{key, typed};
    // A "Kind" set whose Kind=Text has a text property "Content" and Kind=Slot a slot "Content",
    // a "Chip" component, and an instance of Kind=Text.
    let mut s = Session::new();
    small_component(&mut s, "Chip", 0);
    let (text, inner) = tile(&mut s, 0, "Text", false);
    s.execute("component.addProperty", &json!({"id": text, "name": "Content", "type": "text", "default": "Hello"})).unwrap();
    s.execute("component.bindProperty", &json!({"id": inner, "property": "Content", "field": "characters"})).unwrap();
    let (slot, inner) = tile(&mut s, 1, "Slot", true);
    s.execute("component.makeSlot", &json!({"id": inner})).unwrap();
    let mut u = inspect_variants(s, &[text, slot]);
    // Try a text on Kind=Text.
    let field = |u: &mut crate::layers_drag_tests::Ui| playground_control(u, Role::TextInput, "Content");
    let at = centre(&field(&mut u).expect("the text field"));
    click(&mut u, at);
    typed(&mut u, "Hi");
    key(&mut u, Key::Enter);
    let tried = field(&mut u).and_then(|n| n.value().map(str::to_string));
    assert!(tried.as_deref().is_some_and(|v| v.contains("Hi")), "{tried:?}");
    // Switch to Kind=Slot: the text isn't sent to the slot, so the variant is shown.
    pick_kind(&mut u, "Slot");
    assert!(!content_refused(&mut u), "nothing refused");
    assert_eq!(playground_combo(&mut u, "Kind").unwrap().value(), Some("Slot"));
    // The slot is filled without a reset.
    let at = centre(&playground_combo(&mut u, "Content").expect("the slot dropdown"));
    click(&mut u, at);
    typed(&mut u, "chip");
    key(&mut u, Key::Enter);
    assert_eq!(playground_combo(&mut u, "Content").unwrap().value(), Some("Chip"));
    assert!(!content_refused(&mut u));
}

#[test]
fn the_playground_switches_to_a_variant_whose_slot_refuses_the_tried_component() {
    use crate::component_swap_search_tests::{key, typed};
    // Kind=A and Kind=C have a slot "Content" that takes only Chip, Kind=B one that takes only Ring.
    let mut s = Session::new();
    let (chip, ring) = (small_component(&mut s, "Chip", 0), small_component(&mut s, "Ring", 60));
    let comps: Vec<NodeId> = [("A", chip), ("B", ring), ("C", chip)]
        .into_iter()
        .enumerate()
        .map(|(i, (kind, only))| {
            let (c, inner) = tile(&mut s, i, kind, true);
            s.execute("component.makeSlot", &json!({"id": inner})).unwrap();
            s.execute("component.editProperty", &json!({"id": c, "name": "Content", "preferred": [only], "preferredOnly": true})).unwrap();
            c
        })
        .collect();
    let mut u = inspect_variants(s, &comps);
    let at = centre(&playground_combo(&mut u, "Content").expect("the slot dropdown"));
    click(&mut u, at);
    typed(&mut u, "chip");
    key(&mut u, Key::Enter);
    assert_eq!(playground_combo(&mut u, "Content").unwrap().value(), Some("Chip"));
    // Kind=C takes the chip too: it stays.
    pick_kind(&mut u, "C");
    assert_eq!(playground_combo(&mut u, "Kind").unwrap().value(), Some("C"));
    assert_eq!(playground_combo(&mut u, "Content").unwrap().value(), Some("Chip"), "a fitting pick is kept");
    // Kind=B doesn't: it shows with its default content, nothing refused.
    pick_kind(&mut u, "B");
    assert!(!content_refused(&mut u), "nothing refused");
    assert_eq!(playground_combo(&mut u, "Kind").unwrap().value(), Some("B"));
    assert_eq!(playground_combo(&mut u, "Content").unwrap().value(), Some("Default content"));
}

#[test]
fn the_playground_switches_from_an_empty_slot_to_a_variant_with_an_unlisted_text_of_its_name() {
    // Kind=Slot has a slot "Content", Kind=Text a text property "Content" bound to no layer.
    let mut s = Session::new();
    let (slot, inner) = tile(&mut s, 0, "Slot", true);
    s.execute("component.makeSlot", &json!({"id": inner})).unwrap();
    let (text, _) = tile(&mut s, 1, "Text", false);
    s.execute("component.addProperty", &json!({"id": text, "name": "Content", "type": "text", "default": "Hello"})).unwrap();
    let mut u = inspect_variants(s, &[slot, text]);
    // Try the slot empty.
    let before: Vec<Pos2> = tree(&mut u).iter().filter(|n| n.label().is_some()).map(centre).collect();
    let at = centre(&playground_combo(&mut u, "Content").expect("the slot dropdown"));
    click(&mut u, at);
    let item = tree(&mut u).into_iter().find(|n| n.label() == Some("Empty") && !before.contains(&centre(n))).expect("Empty in the menu");
    click(&mut u, centre(&item));
    assert_eq!(playground_combo(&mut u, "Content").unwrap().value(), Some("Empty"));
    // Kind=Text is shown: the empty slot isn't sent to its text property.
    pick_kind(&mut u, "Text");
    assert!(!content_refused(&mut u), "nothing refused");
    assert_eq!(playground_combo(&mut u, "Kind").unwrap().value(), Some("Text"));
}

#[test]
fn the_annotation_tool_opens_the_inspect_tab_with_the_note_field_focused() {
    let (mut u, _, r) = setup();
    u.app.ui.right_tab = crate::RightTab::Design;
    u.frames(2, Vec::new);
    u.run("tool.annotation", json!({"id": r}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.right_tab, crate::RightTab::Inspect, "the request shows the Inspect tab");
    let field = egui::Id::unique(("annot_new", r)).with("te");
    assert!(u.ctx.memory(|m| m.has_focus(field)), "the layer's new-note field has the caret");
    assert_eq!(u.app.ui.dev.focus_new_note, None, "the focus request is spent");
    // Asking again while already on the Inspect tab does not toggle it away.
    u.run("tool.annotation", json!({"id": r}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.right_tab, crate::RightTab::Inspect);
    assert!(u.ctx.memory(|m| m.has_focus(field)), "the field has the caret again");
    assert_eq!(u.app.ui.dev.focus_new_note, None, "and the request is spent");
}

/// A request for a layer that isn't selected (or is gone) does not wait to take the keyboard later.
#[test]
fn a_note_request_for_a_layer_that_is_not_selected_is_dropped() {
    let (mut u, _, r) = setup();
    u.app.session.execute("select.set", &json!({"ids": []})).unwrap();
    u.frames(2, Vec::new);
    u.app.session.request_ui("annotation.new", json!({"id": r}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.dev.focus_new_note, None);
}

/// Choosing the Annotation tool from the toolbar on the Inspect tab keeps the tab (an editing tool
/// would leave it for Design) and asks for the selected layer's note.
#[test]
fn the_toolbar_keeps_the_inspect_tab_for_the_annotation_tool() {
    let (mut u, _, r) = setup();
    u.app.session.execute("select.set", &json!({"ids": [r]})).unwrap();
    crate::toolbar::choose(&mut u.app, figcraft_engine::ToolId::Annotation);
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.right_tab, crate::RightTab::Inspect);
    assert!(u.ctx.memory(|m| m.has_focus(egui::Id::unique(("annot_new", r)).with("te"))), "the note field has the caret");
    crate::toolbar::choose(&mut u.app, figcraft_engine::ToolId::Rectangle);
    assert_eq!(u.app.ui.right_tab, crate::RightTab::Design, "a drawing tool leaves it");
}

#[test]
fn a_rule_draft_belongs_to_its_document_and_outlives_a_refusal() {
    let (mut u, f, _) = setup();
    let gone = NodeId(999_999);
    let field = crate::dev_mode::rule_draft(&u.app, gone);
    u.ctx.data_mut(|d| d.insert_temp(field, "Cards stack".to_string()));
    crate::dev_mode::add_rule(&mut u.app, &u.ctx, gone, "Cards stack");
    assert_eq!(u.ctx.data(|d| d.get_temp::<String>(field)).as_deref(), Some("Cards stack"), "a refused rule keeps its text");
    let field = crate::dev_mode::rule_draft(&u.app, f);
    u.ctx.data_mut(|d| d.insert_temp(field, "Cards stack".to_string()));
    crate::dev_mode::add_rule(&mut u.app, &u.ctx, f, "Cards stack");
    assert_eq!(u.ctx.data(|d| d.get_temp::<String>(field)), None, "an added rule clears it");
    // Another document's layer with the same id has a draft of its own.
    u.run("file.new", json!({}));
    assert_ne!(crate::dev_mode::rule_draft(&u.app, f), field);
}

#[test]
fn a_typed_rule_stays_when_the_field_loses_focus() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "Home"})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let te = crate::dev_mode::rule_editor(&u.app, f).with("te");
    u.ctx.memory_mut(|m| m.request_focus(te));
    u.frame(vec![]);
    u.frame(vec![Event::Text("Cards stack".into())]);
    // Click something else in the panel: the field loses focus as it does in use.
    let mobile = tree(&mut u).into_iter().find(|n| n.role() == Role::Button && n.label() == Some("Mobile")).expect("the Mobile button");
    click(&mut u, centre(&mobile));
    u.frame(vec![]);
    let draft = u.ctx.data(|d| d.get_temp::<String>(crate::dev_mode::rule_draft(&u.app, f)));
    assert_eq!(draft.as_deref(), Some("Cards stack"));
}

#[test]
fn inspect_lists_only_open_threads_for_the_selected_frame_and_opens_one() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x":0,"y":0,"width":200,"height":200})).unwrap());
    let child = id(&s.execute("shape.rectangle", &json!({"parent":f,"x":20,"y":20,"width":80,"height":80})).unwrap());
    let first = s.execute("comment.add", &json!({"x":30,"y":30,"anchor":child,"text":"Check contrast"})).unwrap()["id"].as_u64().unwrap();
    s.execute("comment.add", &json!({"x":150,"y":150,"text":"Check margin"})).unwrap();
    let closed = s.execute("comment.add", &json!({"x":10,"y":10,"text":"Already fixed"})).unwrap();
    s.execute("comment.resolve", &json!({"id":closed["id"]})).unwrap();
    s.execute("comment.add", &json!({"x":500,"y":500,"text":"Outside"})).unwrap();
    s.execute("select.set", &json!({"ids":[f]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let label = "Unresolved comments (2)";
    let menu = tree(&mut u).into_iter().find(|n| n.label() == Some(label) && n.role() == Role::Button).expect("Inspect feedback");
    assert_eq!(menu.is_expanded(), Some(false));
    let press = |u: &mut crate::layers_drag_tests::Ui, key, modifiers| {
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        u.frame(vec![event(true), event(false)]);
        u.frame(vec![]);
    };
    press(&mut u, Key::F6, egui::Modifiers::SHIFT);
    for _ in 0..50 {
        if crate::a11y::focused_name(&u.ctx) == label {
            break;
        }
        press(&mut u, Key::Tab, egui::Modifiers::NONE);
    }
    assert_eq!(crate::a11y::focused_name(&u.ctx), label);
    press(&mut u, Key::Enter, egui::Modifiers::NONE);
    u.frame(vec![]);
    let rows: Vec<_> = tree(&mut u).into_iter().filter(|n| n.role() == Role::MenuItem).collect();
    let contains = |needle: &str| rows.iter().any(|n| n.label().is_some_and(|s| s.contains(needle)));
    assert!(contains("Check margin"));
    assert!(!contains("Already fixed") && !contains("Outside"));
    let item = rows.iter().find(|n| n.label().is_some_and(|s| s.contains("Check contrast"))).unwrap();
    click(&mut u, centre(item));
    u.frame(vec![]);
    assert_eq!(u.app.ui.comments.open, Some(first));
    assert_eq!(u.app.ui.right_tab, crate::RightTab::Inspect);
    u.app.run("comment.resolve", json!({"id":first}));
    assert!(tree(&mut u).iter().any(|n| n.label() == Some("Unresolved comments (1)")));
}

/// The Status section's Focus view button.
fn focus_button(u: &mut crate::layers_drag_tests::Ui) -> Node {
    tree(u).into_iter().find(|n| n.role() == Role::Button && n.label() == Some("Focus view")).expect("the Focus view button")
}

#[test]
fn focus_view_in_a_version_preview_is_disabled_and_says_why() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "Login"})).unwrap());
    s.execute("node.set", &json!({"id": f, "props": {"devStatus": "readyForDev"}})).unwrap();
    s.execute("file.saveVersion", &json!({"name": "Ready"})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    assert!(!focus_button(&mut u).is_disabled(), "usable on the current version");
    u.app.run("version.preview", json!({"index": 0}));
    u.app.run("select.set", json!({"ids": [f]}));
    let button = focus_button(&mut u);
    assert!(button.is_disabled(), "screen readers hear it is unavailable");
    let shown = crate::field_ellipsis_tests::hover(&mut u, centre(&button));
    assert!(shown.iter().any(|t| t == "Go back to the current version to use focus view"), "the tooltip says why: {shown:?}");
    assert!(!shown.iter().any(|t| t == "Show only this on the canvas"), "not the usual tooltip");
}

/// The text the field whose editor is `te` shows, as assistive technology reads it.
fn shown(u: &mut crate::layers_drag_tests::Ui, te: egui::Id) -> String {
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let field = nodes.into_iter().find(|(at, _)| *at == te.accesskit_id()).expect("the field").1;
    field.value().unwrap_or_default().to_string()
}

/// `n` frames with no input.
fn idle(u: &mut crate::layers_drag_tests::Ui, n: usize) {
    for _ in 0..n {
        u.frame(vec![]);
    }
}

/// A frame named `name`, marked desktop and selected, with the Inspect tab drawn.
fn marked_frame(u: &mut crate::layers_drag_tests::Ui, name: &str) -> NodeId {
    let f = id(&u.app.run("frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": name})).unwrap());
    u.app.run("responsive.set", json!({"ids": [f], "viewport": "desktop"}));
    u.app.run("select.set", json!({"ids": [f]}));
    idle(u, 3);
    f
}

#[test]
fn an_unfinished_group_edit_stays_with_its_document() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    let a = marked_frame(&mut u, "Home");
    let field = tree(&mut u).into_iter().find(|n| n.label() == Some("Design it's a version of")).expect("the group field");
    click(&mut u, centre(&field));
    u.frame(vec![Event::Text("Alpha".into())]);
    // Left unfinished: another document opens, with a layer of the same id.
    u.app.run("file.new", json!({}));
    let b = marked_frame(&mut u, "Pricing");
    assert_eq!(a, b, "the same layer id in both documents");
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    u.frame(vec![enter(true), enter(false)]);
    idle(&mut u, 2);
    let group = u.app.session.doc().unwrap().node(b).unwrap().plugin_data.get("figcraft.viewportGroup").cloned();
    assert_ne!(group.as_deref(), Some("Alpha"), "the other document's edit didn't land here");
}

#[test]
fn a_rule_left_typed_when_the_section_hid_isnt_added_unseen() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    let f = marked_frame(&mut u, "Home");
    let te = crate::dev_mode::rule_editor(&u.app, f).with("te");
    u.ctx.memory_mut(|m| m.request_focus(te));
    u.frame(vec![]);
    u.frame(vec![Event::Text("Stale".into())]);
    // The section goes while the field has focus, then comes back.
    u.app.run("select.set", json!({"ids": []}));
    idle(&mut u, 3);
    u.app.run("select.set", json!({"ids": [f]}));
    idle(&mut u, 3);
    let add = tree(&mut u).into_iter().find(|n| n.role() == Role::Button && n.label() == Some("Add rule")).expect("Add rule");
    click(&mut u, centre(&add));
    idle(&mut u, 2);
    let rules = u.app.session.doc().unwrap().node(f).unwrap().annotations.len();
    assert_eq!(rules, 0, "nothing the field doesn't show is added");
    // Nor does it come back when the field is edited again.
    u.ctx.memory_mut(|m| m.request_focus(te));
    idle(&mut u, 2);
    assert_eq!(shown(&mut u, te), "", "the field starts from what it showed");
}

#[test]
fn a_rule_added_while_its_field_keeps_focus_is_added_once() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    let f = marked_frame(&mut u, "Home");
    let te = crate::dev_mode::rule_editor(&u.app, f).with("te");
    u.ctx.memory_mut(|m| m.request_focus(te));
    u.frame(vec![]);
    u.frame(vec![Event::Text("Cards stack".into())]);
    // An assistive Click activates the button without taking focus from the field.
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let add = nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some("Add rule")).expect("Add rule").0;
    let activate = || {
        Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: add,
            data: None,
        })
    };
    u.frame(vec![activate()]);
    idle(&mut u, 2);
    assert!(u.ctx.memory(|m| m.has_focus(te)), "the field kept focus");
    assert_eq!(u.app.session.doc().unwrap().node(f).unwrap().annotations.len(), 1);
    assert_eq!(shown(&mut u, te), "", "the field clears once the rule is added");
    u.frame(vec![activate()]);
    idle(&mut u, 2);
    assert_eq!(u.app.session.doc().unwrap().node(f).unwrap().annotations.len(), 1, "a second activation adds nothing");
}

/// Developer Mode's toolbar has an Annotation button: named with its key, pressed while the tool
/// is chosen, chosen by a click as by Shift+T, left with V or Escape; the design toolbar has none.
#[test]
fn the_annotation_button_shows_in_developer_mode_and_chooses_the_tool() {
    // Nothing selected: with a layer selected the tool would hand the keyboard to its note field.
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    u.ctx.enable_accesskit();
    let button = |u: &mut crate::layers_drag_tests::Ui| tree(u).into_iter().find(|n| n.role() == Role::Button && n.label() == Some("Annotation"));
    assert!(button(&mut u).is_none(), "not on the design toolbar");
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let b = button(&mut u).expect("the Annotation button in Developer Mode");
    assert_eq!(b.keyboard_shortcut(), Some(crate::toolbar::pretty_shortcut("Shift+T").as_str()));
    assert_eq!(b.toggled(), Some(egui::accesskit::Toggled::False));
    // A click chooses the tool, as Shift+T does, and keeps Developer Mode.
    click(&mut u, centre(&b));
    idle(&mut u, 2);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Annotation);
    assert_eq!(u.app.ui.right_tab, crate::RightTab::Inspect);
    assert_eq!(button(&mut u).unwrap().toggled(), Some(egui::accesskit::Toggled::True), "shown active");
    // A press on the empty canvas gives it the keyboard and keeps the tool. Then V leaves it;
    // Shift+T chooses it again and Escape leaves it.
    let canvas = u.app.canvas.rect.center();
    click(&mut u, canvas);
    idle(&mut u, 2);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Annotation, "an empty-canvas press keeps the tool");
    for (key, modifiers) in [(Key::V, egui::Modifiers::NONE), (Key::T, egui::Modifiers::SHIFT), (Key::Escape, egui::Modifiers::NONE)] {
        u.frame(vec![Event::PointerMoved(canvas)]);
        let k = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        u.frame_with(vec![k(true), k(false)], modifiers);
        idle(&mut u, 2);
        let want = if key == Key::T { figcraft_engine::ToolId::Annotation } else { figcraft_engine::ToolId::Move };
        assert_eq!(u.app.session.tool.tool, want, "after {key:?}");
    }
    assert_eq!(button(&mut u).unwrap().toggled(), Some(egui::accesskit::Toggled::False));
}
