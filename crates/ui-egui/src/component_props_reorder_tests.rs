//! Dragging variant properties in a component set's Properties section, driven through egui
//! headless: a property dragged by its left margin moves in one undo step (its values go with it,
//! instances follow), its fields don't start a drag, and Escape cancels.

use egui::{Event, Pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::list_drag::grip_id;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A selected set whose variants list Size then State (two values each), a shared boolean "Icon",
/// and an instance of the set. Returns (ui, set, instance).
fn setup() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let mut variants = Vec::new();
    let mut icons = Vec::new();
    for (k, name) in ["Size=Small, State=Default", "Size=Large, State=Default", "Size=Small, State=Hover"].iter().enumerate() {
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": k * 60, "width": 80, "height": 40, "name": name})).unwrap());
        // A layer in every variant reads "Icon": an instance lists only the properties its variant uses.
        let icon = id(s.execute("shape.rectangle", &json!({"x": 4, "y": 4, "width": 10, "height": 10, "parent": f})).unwrap());
        icons.push(icon);
        variants.push(id(s.execute("component.create", &json!({"ids": [f]})).unwrap()));
    }
    let set = id(s.execute("component.combineVariants", &json!({"ids": variants})).unwrap());
    s.execute("component.addProperty", &json!({"id": set, "name": "Icon", "type": "boolean", "default": true, "layer": icons[0]})).unwrap();
    for icon in &icons[1..] {
        s.execute("component.bindProperty", &json!({"layer": icon, "property": "Icon"})).unwrap();
    }
    let inst = id(s.execute("instance.create", &json!({"component": set, "x": 400, "y": 0})).unwrap());
    s.execute("select.set", &json!({"ids": [set]})).unwrap();
    (Ui::new(s), set, inst)
}

/// Property names of `id` (a set or an instance), in the order they're listed.
fn names(u: &mut Ui, id: NodeId) -> Vec<String> {
    let props = u.app.session.execute("component.properties", &json!({"id": id})).unwrap();
    props["properties"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect()
}

fn undo_len(u: &Ui) -> usize {
    u.app.session.ds().unwrap().history.undo.len()
}

/// The middle of the grip of variant property `index` (as laid out last frame).
fn grip(u: &Ui, set: NodeId, index: usize) -> Option<Pos2> {
    u.ctx.read_response(grip_id(("variant_props", set), index)).map(|r| r.rect.center())
}

/// Press at `from`, move to `to` in small steps, and leave the button down.
fn drag(u: &mut Ui, from: Pos2, to: Pos2) {
    u.button(from, true);
    for k in 1..=10 {
        u.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 10.0))]);
    }
}

#[test]
fn dragging_a_variant_property_reorders_it_in_one_step() {
    let (mut u, set, inst) = setup();
    assert_eq!(names(&mut u, set), ["Size", "State", "Icon"]);
    let (size, state) = (grip(&u, set, 0).expect("variant properties have a grip"), grip(&u, set, 1).unwrap());
    assert!(size.y < state.y, "listed in order");
    let undo = undo_len(&u);
    // State above Size.
    let to = size - vec2(0.0, 12.0);
    drag(&mut u, state, to);
    assert_eq!(names(&mut u, set), ["Size", "State", "Icon"], "nothing moves before the drop");
    u.button(to, false);
    assert_eq!(names(&mut u, set), ["State", "Size", "Icon"]);
    assert_eq!(names(&mut u, inst), ["State", "Size", "Icon"], "the instance lists the new order");
    let doc = u.app.session.doc().unwrap();
    let first = doc.node(set).unwrap().children[0];
    assert!(doc.node(first).unwrap().name.starts_with("State="), "{}", doc.node(first).unwrap().name);
    assert_eq!(undo_len(&u), undo + 1);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    // Dropped where it is: nothing changes.
    u.frame(vec![]);
    u.frame(vec![]);
    let g = grip(&u, set, 0).unwrap();
    drag(&mut u, g, g + vec2(0.0, 6.0));
    u.button(g + vec2(0.0, 6.0), false);
    assert_eq!(undo_len(&u), undo + 1);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(names(&mut u, set), ["Size", "State", "Icon"]);
}

#[test]
fn a_property_dropped_under_the_last_ones_values_lands_last() {
    let (mut u, set, _) = setup();
    let size = grip(&u, set, 0).unwrap();
    // State's header is 32 high and its values line 18 under it: 44 down is on the values line,
    // below the header's half-row slack, so only an area that takes in the values counts it.
    let state = u.ctx.read_response(grip_id(("variant_props", set), 1)).unwrap().rect;
    let to = Pos2::new(size.x, state.min.y + 44.0);
    drag(&mut u, size, to);
    u.button(to, false);
    assert_eq!(names(&mut u, set), ["State", "Size", "Icon"]);
}

#[test]
fn pressing_the_name_field_does_not_start_a_drag() {
    // A guard: on main there's no grip at all; it fails if the whole row becomes a drag handle.
    let (mut u, set, _) = setup();
    let (size, state) = (grip(&u, set, 0).unwrap(), grip(&u, set, 1).unwrap());
    let undo = undo_len(&u);
    let field = size + vec2(60.0, 0.0);
    drag(&mut u, field, Pos2::new(field.x, state.y + 40.0));
    u.button(Pos2::new(field.x, state.y + 40.0), false);
    assert_eq!(names(&mut u, set), ["Size", "State", "Icon"]);
    assert_eq!(undo_len(&u), undo);
}

#[test]
fn escape_cancels_a_property_drag_and_keeps_the_selection() {
    // A guard: the cancel comes from the shared list drag.
    let (mut u, set, _) = setup();
    let (size, state) = (grip(&u, set, 0).unwrap(), grip(&u, set, 1).unwrap());
    let undo = undo_len(&u);
    let to = size - vec2(0.0, 12.0);
    drag(&mut u, state, to);
    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    u.button(to, false);
    assert_eq!(names(&mut u, set), ["Size", "State", "Icon"]);
    assert_eq!(undo_len(&u), undo);
    assert_eq!(u.app.session.ds().unwrap().selection, [set], "the Escape only cancels the drag");
}

/// The boolean, text, instance swap and slot properties drag by their left margin too, among
/// themselves, in one undo step; the main's instance follows.
#[test]
fn dragging_a_shared_property_reorders_it_in_one_step() {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 120, "height": 40, "name": "Chip"})).unwrap());
    let t = id(s.execute("text.create", &json!({"text": "Label", "x": 4, "y": 4, "parent": f})).unwrap());
    let r = id(s.execute("shape.rectangle", &json!({"x": 60, "y": 4, "width": 10, "height": 10, "parent": f})).unwrap());
    let c = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    s.execute("component.addProperty", &json!({"id": c, "name": "Show icon", "type": "boolean", "layer": r})).unwrap();
    s.execute("component.addProperty", &json!({"id": c, "name": "Label", "type": "text", "layer": t})).unwrap();
    let inst = id(s.execute("instance.create", &json!({"component": c, "x": 400, "y": 0})).unwrap());
    s.execute("select.set", &json!({"ids": [c]})).unwrap();
    let mut u = Ui::new(s);
    let shared = |u: &Ui, i: usize| u.ctx.read_response(grip_id(("shared_props", c), i)).map(|r| r.rect.center());
    let (first, second) = (shared(&u, 0).expect("shared properties have a grip"), shared(&u, 1).unwrap());
    assert!(first.y < second.y);
    let undo = undo_len(&u);
    let to = first - vec2(0.0, 12.0);
    drag(&mut u, second, to);
    u.button(to, false);
    assert_eq!(names(&mut u, c), ["Label", "Show icon"]);
    assert_eq!(names(&mut u, inst), ["Label", "Show icon"], "the instance lists the new order");
    assert_eq!(undo_len(&u), undo + 1);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(names(&mut u, c), ["Show icon", "Label"]);
}

/// A set whose variants are named Size and State and share the properties Label then State (a
/// boolean named as the variant property). Returns (ui, set).
fn same_named_set() -> (Ui, NodeId) {
    let mut s = Session::new();
    let mut variants = Vec::new();
    for (k, name) in ["Size=Small, State=Off", "Size=Large, State=On"].into_iter().enumerate() {
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": k * 100, "width": 80, "height": 40, "name": name})).unwrap());
        let c = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
        s.execute("component.addProperty", &json!({"id": c, "name": "Label", "type": "text", "default": "Go"})).unwrap();
        s.execute("component.addProperty", &json!({"id": c, "name": "State", "type": "boolean", "default": true})).unwrap();
        variants.push(c);
    }
    let set = id(s.execute("component.combineVariants", &json!({"ids": variants})).unwrap());
    s.execute("select.set", &json!({"ids": [set]})).unwrap();
    (Ui::new(s), set)
}

/// The shared row moves, not the variant property it shares its name with.
#[test]
fn dragging_a_shared_property_named_as_a_variant_one_moves_the_shared_one() {
    let (mut u, set) = same_named_set();
    assert_eq!(names(&mut u, set), ["Size", "State", "Label", "State"]);
    let shared = |u: &Ui, i: usize| u.ctx.read_response(grip_id(("shared_props", set), i)).map(|r| r.rect.center());
    let (label, state) = (shared(&u, 0).unwrap(), shared(&u, 1).unwrap());
    let to = label - vec2(0.0, 12.0);
    drag(&mut u, state, to);
    u.button(to, false);
    assert_eq!(names(&mut u, set), ["Size", "State", "State", "Label"]);
}

/// Alt+Up and Alt+Down on a shared property's focused name move it one place, in one undo step,
/// and it keeps the focus.
#[test]
fn alt_arrows_move_a_focused_shared_property() {
    let (mut u, set) = same_named_set();
    let alt = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::ALT };
    let field = |k: &str| egui::Id::unique(("prop_name", set, k)).with("click");
    u.ctx.memory_mut(|m| m.request_focus(field("Label")));
    u.frame(vec![]);
    let undo = undo_len(&u);
    u.frame(vec![alt(egui::Key::ArrowDown)]);
    assert_eq!(names(&mut u, set), ["Size", "State", "State", "Label"]);
    assert_eq!(undo_len(&u), undo + 1);
    u.frame(vec![]);
    assert!(u.ctx.memory(|m| m.has_focus(field("Label"))), "the moved property keeps the focus");
    u.frame(vec![alt(egui::Key::ArrowDown)]);
    assert_eq!(names(&mut u, set), ["Size", "State", "State", "Label"], "the last one goes no further");
    u.frame(vec![alt(egui::Key::ArrowUp)]);
    assert_eq!(names(&mut u, set), ["Size", "State", "Label", "State"]);
}

/// A long property name is cut to one line inside its label box instead of wrapping over the rows
/// above and below (#2022); the name itself stays whole.
#[test]
fn a_long_property_name_stays_on_one_line() {
    let long = "Flag Default label with a long name";
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 120, "height": 40, "name": "Chip"})).unwrap());
    let t = id(s.execute("text.create", &json!({"text": "Label", "x": 4, "y": 4, "parent": f})).unwrap());
    let c = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    s.execute("component.addProperty", &json!({"id": c, "name": long, "type": "text", "layer": t})).unwrap();
    let inst = id(s.execute("instance.create", &json!({"component": c, "x": 400, "y": 0})).unwrap());
    s.execute("select.set", &json!({"ids": [inst]})).unwrap();
    let mut u = Ui::new(s);
    let texts = crate::export_name_tests::painted(&mut u);
    let panel = u.app.ui.right_panel_rect.expect("the right panel shows");
    let labels: Vec<(String, egui::Rect)> = texts.into_iter().filter(|(t, r)| t.starts_with("Flag") && r.min.x >= panel.min.x).collect();
    let [(text, rect)] = labels.as_slice() else { panic!("one property label: {labels:?}") };
    assert!(text.ends_with('…'), "cut with an ellipsis, not {text:?}");
    assert!(rect.height() <= crate::widgets::FIELD_H, "one line, not {} tall", rect.height());
    assert_eq!(names(&mut u, inst), [long], "the name itself stays whole");
}

/// Hovering a value on a variant property's values line has the canvas outline the variants with
/// that value (#3544); leaving the line takes the outlines away.
#[test]
fn hovering_a_variant_value_outlines_the_variants_with_it() {
    use crate::match_preview_tests::outlined;
    let (mut u, set, _) = setup();
    let texts = crate::export_name_tests::painted(&mut u);
    let line = texts.iter().find(|(t, _)| t == "Small, Large").map(|(_, r)| *r).expect("Size's values line");
    // Layer order: Small/Default, Large/Default, Small/Hover.
    let [small, large, small_hover] = u.app.session.doc().unwrap().node(set).unwrap().children[..] else { panic!("three variants") };
    let hover = |u: &mut Ui, x: f32| crate::live_tests::flat(&u.frame_output(vec![Event::PointerMoved(Pos2::new(x, line.center().y))]).shapes);
    let shapes = hover(&mut u, line.min.x + 4.0);
    assert_eq!(u.app.ui.variant_preview, [small, small_hover]);
    assert!(outlined(&u, &shapes, small) && outlined(&u, &shapes, small_hover), "the Small variants are outlined");
    assert!(!outlined(&u, &shapes, large), "a Large one isn't");
    let shapes = hover(&mut u, line.max.x - 4.0);
    assert!(outlined(&u, &shapes, large) && !outlined(&u, &shapes, small), "Large outlines only its variant");
    let shapes = hover(&mut u, line.max.x + 40.0);
    assert!(u.app.ui.variant_preview.is_empty(), "nothing outlined past the values");
    assert!([small, large, small_hover].iter().all(|v| !outlined(&u, &shapes, *v)), "the outlines go with the pointer");
}

/// The value under the pointer is read from the text shown: a list cut short ends at the last
/// character it shows, and the ellipsis or a value cut off entirely is never hit (#3544).
#[test]
fn a_cut_values_line_hits_only_the_values_it_shows() {
    let vals = ["Small".to_string(), "Large".to_string()];
    // One unit a character.
    let hit =
        |shown: &str, x: f32| crate::component_panel::hovered_value(&vals, shown, x, |s| s.chars().count() as f32).map(|(i, r)| (i, r.min, r.max));
    assert_eq!(hit("Small, Large", 2.0), Some((0, 0.0, 5.0)));
    assert_eq!(hit("Small, Large", 6.0), None, "the separator");
    assert_eq!(hit("Small, Large", 9.0), Some((1, 7.0, 12.0)));
    // Cut just after the separator: the ellipsis isn't the next value.
    assert_eq!(hit("Small,…", 6.5), None);
    assert_eq!(hit("Small,…", 2.0), Some((0, 0.0, 5.0)));
    // Cut inside a value: its visible part only.
    assert_eq!(hit("Small, La…", 8.0), Some((1, 7.0, 9.0)));
    assert_eq!(hit("Small, La…", 9.5), None, "the ellipsis");
    assert_eq!(hit("Sma…", 1.0), Some((0, 0.0, 3.0)));
    assert_eq!(hit("…", 0.5), None, "nothing shows");
}
