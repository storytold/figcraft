//! A layer that arrives in a component set becomes a variant of it (#3483): left plain it shows
//! as an option of the set's property, and choosing it does nothing.

use figcraft_doc::{NodeId, NodeKind};
use serde_json::{Value, json};

use crate::{PointerEvent, PointerKind, Session};

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn ex(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap()
}

/// A set at the origin of two variants, "Property 1=Default" and "Property 1=Variant2".
fn set(s: &mut Session) -> NodeId {
    let a = id(&ex(s, "node.create", json!({"type": "component", "x": 0, "y": 0, "width": 100, "height": 40})));
    let b = id(&ex(s, "node.create", json!({"type": "component", "x": 0, "y": 60, "width": 100, "height": 40})));
    id(&ex(s, "component.combineVariants", json!({"ids": [a, b]})))
}

/// The variant of `set` that is `layer` or holds it, and its name.
fn variant_of(s: &Session, set: NodeId, layer_name: &str) -> (NodeId, String) {
    let doc = s.doc().unwrap();
    doc.node(set)
        .unwrap()
        .children
        .iter()
        .map(|c| doc.node(*c).unwrap())
        .find(|n| n.name.ends_with(layer_name))
        .map(|n| {
            assert!(matches!(n.kind, NodeKind::Component { .. }), "{} is {:?}", n.name, n.kind);
            (n.id, n.name.clone())
        })
        .unwrap()
}

#[test]
fn a_layer_moved_into_a_set_becomes_a_variant_an_instance_can_switch_to() {
    let mut s = Session::new();
    let set = set(&mut s);
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 400, "y": 0, "width": 80, "height": 20})));
    ex(&mut s, "node.set", json!({"id": rect, "props": {"name": "Pill"}}));
    let before = s.doc().unwrap().bounds_of(&[rect]).unwrap();
    ex(&mut s, "node.reparent", json!({"ids": [rect], "parent": set}));
    let (variant, name) = variant_of(&s, set, "Pill");
    assert_eq!(name, "Property 1=Pill");
    // The layer stays where it was, now inside its component.
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(rect).unwrap().parent, Some(variant));
    assert_eq!(doc.bounds_of(&[rect]).unwrap(), before);
    // Choosing the option shows it.
    let instance = id(&ex(&mut s, "instance.create", json!({"component": set, "x": 600, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [instance], "properties": {"Property 1": "Pill"}}));
    let doc = s.doc().unwrap();
    assert!(matches!(doc.node(instance).unwrap().kind, NodeKind::Instance { component, .. } if component == variant));
}

#[test]
fn a_frame_becomes_the_variant_itself_and_a_taken_name_is_numbered() {
    let mut s = Session::new();
    let set = set(&mut s);
    let frame = id(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 100, "height": 40})));
    ex(&mut s, "node.set", json!({"id": frame, "props": {"name": "Default"}}));
    ex(&mut s, "node.reparent", json!({"ids": [frame], "parent": set}));
    let (variant, name) = variant_of(&s, set, "Default 2");
    assert_eq!((variant, name.as_str()), (frame, "Property 1=Default 2"));
}

#[test]
fn a_layer_pasted_into_a_set_becomes_a_variant() {
    let mut s = Session::new();
    let set = set(&mut s);
    let text = id(&ex(&mut s, "text.create", json!({"text": "Label", "x": 400, "y": 0})));
    ex(&mut s, "select.set", json!({"ids": [text]}));
    ex(&mut s, "edit.copy", json!({}));
    let pasted = ex(&mut s, "edit.paste", json!({"parent": set}));
    let pasted = NodeId(pasted["ids"][0].as_u64().unwrap());
    let doc = s.doc().unwrap();
    let variant = doc.node(pasted).unwrap();
    assert!(matches!(variant.kind, NodeKind::Component { .. }), "{:?}", variant.kind);
    assert_eq!(variant.parent, Some(set));
}

#[test]
fn a_section_pasted_into_a_set_does_not_resize_it() {
    let mut s = Session::new();
    let set = set(&mut s);
    let size = |s: &Session| {
        let n = s.doc().unwrap().node(set).unwrap();
        (n.width, n.height)
    };
    let before = size(&s);
    let sec = id(&ex(&mut s, "node.create", json!({"type": "section", "x": 900, "y": 0, "width": 400, "height": 300})));
    ex(&mut s, "select.set", json!({"ids": [sec]}));
    ex(&mut s, "edit.copy", json!({}));
    ex(&mut s, "edit.paste", json!({"parent": set}));
    // Adoption leaves a section alone, so there is nothing for the set to grow around.
    assert_eq!(size(&s), before);
}

#[test]
fn a_layer_dragged_into_a_set_becomes_a_variant() {
    let mut s = Session::new();
    let set = set(&mut s);
    // Grow the set so there is empty room in it to let go in.
    ex(&mut s, "node.set", json!({"id": set, "props": {"width": 300, "height": 300}}));
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 600, "y": 0, "width": 40, "height": 40})));
    let at = |s: &Session, id: NodeId| s.doc().unwrap().bounds_of(&[id]).unwrap().center();
    let from = at(&s, rect);
    let set_box = s.doc().unwrap().bounds_of(&[set]).unwrap();
    let to = (set_box.x0 + 220.0, set_box.y0 + 220.0);
    for (kind, (x, y)) in [
        (PointerKind::Down, (from.x, from.y)),
        (PointerKind::Move, ((from.x + to.0) / 2.0, (from.y + to.1) / 2.0)),
        (PointerKind::Move, to),
        (PointerKind::Up, to),
    ] {
        s.pointer(&PointerEvent::at(kind, x, y, 1.0)).unwrap();
    }
    let doc = s.doc().unwrap();
    let variant = doc.node(rect).unwrap().parent.unwrap();
    let node = doc.node(variant).unwrap();
    assert!(matches!(node.kind, NodeKind::Component { .. }), "{:?}", node.kind);
    assert_eq!(node.parent, Some(set));
    // The layer that was selected stays selected through its component.
    assert_eq!(s.selection(), vec![variant]);
}

fn named_set(s: &mut Session, names: &[&str]) -> NodeId {
    let ids: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let c = id(&ex(s, "node.create", json!({"type": "component", "x": 0, "y": 60 * i, "width": 100, "height": 40})));
            ex(s, "node.set", json!({"id": c, "props": {"name": name}}));
            json!(c.0)
        })
        .collect();
    id(&ex(s, "component.combineVariants", json!({"ids": ids})))
}

fn name_of(s: &Session, n: NodeId) -> String {
    s.doc().unwrap().node(n).unwrap().name.clone()
}

#[test]
fn a_component_named_like_a_variant_that_exists_is_told_apart() {
    let mut s = Session::new();
    let set = named_set(&mut s, &["Property 1=Default", "Property 1=Variant2"]);
    let c = id(&ex(&mut s, "node.create", json!({"type": "component", "x": 400, "y": 0, "width": 100, "height": 40})));
    ex(&mut s, "node.set", json!({"id": c, "props": {"name": "Property 1=Default"}}));
    let moved = ex(&mut s, "node.reparent", json!({"ids": [c], "parent": set}));
    assert_eq!(moved["ok"], true);
    assert_ne!(name_of(&s, c), "Property 1=Default");
    // An instance can be switched to each of them.
    let instance = id(&ex(&mut s, "instance.create", json!({"component": set, "x": 600, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [instance], "properties": {"Property 1": "Variant2"}}));
    let value = name_of(&s, c).trim_start_matches("Property 1=").to_string();
    ex(&mut s, "instance.setProperties", json!({"ids": [instance], "properties": {"Property 1": value}}));
    assert!(matches!(s.doc().unwrap().node(instance).unwrap().kind, NodeKind::Instance { component, .. } if component == c));
}

#[test]
fn choosing_a_new_value_in_a_set_of_several_properties_shows_that_variant() {
    let mut s = Session::new();
    let set = named_set(&mut s, &["State=Default, Size=Small, Theme=Light", "State=Hover, Size=Large, Theme=Dark"]);
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 400, "y": 0, "width": 80, "height": 20})));
    ex(&mut s, "node.set", json!({"id": rect, "props": {"name": "Pill"}}));
    ex(&mut s, "node.reparent", json!({"ids": [rect], "parent": set}));
    let variant = s.doc().unwrap().node(rect).unwrap().parent.unwrap();
    // An instance of the second variant (Hover, Large, Dark) is switched to the new option.
    let hover = s.doc().unwrap().node(set).unwrap().children[1];
    let instance = id(&ex(&mut s, "instance.create", json!({"component": hover, "x": 600, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [instance], "properties": {"State": "Pill"}}));
    assert!(matches!(s.doc().unwrap().node(instance).unwrap().kind, NodeKind::Instance { component, .. } if component == variant));
}

#[test]
fn a_named_component_arriving_in_a_set_gets_its_shared_properties() {
    let mut s = Session::new();
    let set = named_set(&mut s, &["State=Default", "State=Hover"]);
    let first = s.doc().unwrap().node(set).unwrap().children[0];
    let label = id(&ex(&mut s, "text.create", json!({"text": "Label", "parent": first})));
    ex(&mut s, "component.addProperty", json!({"id": set, "name": "Label", "type": "text", "layer": label}));
    let c = id(&ex(&mut s, "node.create", json!({"type": "component", "x": 400, "y": 0, "width": 100, "height": 40})));
    ex(&mut s, "node.set", json!({"id": c, "props": {"name": "State=Pressed"}}));
    ex(&mut s, "node.reparent", json!({"ids": [c], "parent": set}));
    let doc = s.doc().unwrap();
    let NodeKind::Component { props, .. } = &doc.node(c).unwrap().kind else { panic!("not a component") };
    assert!(props.contains_key("Label"), "{:?}", props.keys().collect::<Vec<_>>());
}

#[test]
fn reordering_inside_a_set_changes_no_layer() {
    let mut s = Session::new();
    let set = set(&mut s);
    // A plain layer that is already a child of the set (drawn there, say) is not one that arrives.
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"parent": set, "x": 300, "y": 0, "width": 80, "height": 20})));
    assert_eq!(s.doc().unwrap().node(rect).unwrap().parent, Some(set));
    ex(&mut s, "node.reparent", json!({"ids": [rect], "parent": set, "index": 0}));
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(rect).unwrap().parent, Some(set));
    assert!(!matches!(doc.node(rect).unwrap().kind, NodeKind::Component { .. }));
}

#[test]
fn a_layer_that_filled_its_parent_still_fills_its_variant() {
    let mut s = Session::new();
    let set = set(&mut s);
    ex(&mut s, "node.set", json!({"id": set, "props": {"layout": "horizontal", "padding": 0, "gap": 0, "width": 400}}));
    let row = id(&ex(&mut s, "frame.create", json!({"x": 600, "y": 0, "width": 300, "height": 40})));
    ex(&mut s, "node.set", json!({"id": row, "props": {"layout": "horizontal", "padding": 0, "gap": 0}}));
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"parent": row, "width": 50, "height": 20})));
    ex(&mut s, "node.set", json!({"id": rect, "props": {"sizingH": "fill"}}));
    ex(&mut s, "node.reparent", json!({"ids": [rect], "parent": set}));
    let doc = s.doc().unwrap();
    let wrapper = doc.node(rect).unwrap().parent.unwrap();
    assert_eq!(doc.node(wrapper).unwrap().parent, Some(set));
    let (w, r) = (doc.node(wrapper).unwrap().width, doc.node(rect).unwrap().width);
    assert!((w - r).abs() < 0.5, "wrapper {w} wide, its layer {r}");
}

#[test]
fn a_layer_wrapped_in_a_turned_set_keeps_its_size() {
    let mut s = Session::new();
    let set = set(&mut s);
    ex(&mut s, "node.set", json!({"id": set, "props": {"rotation": 45}}));
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 600, "y": 0, "width": 60, "height": 30})));
    ex(&mut s, "node.set", json!({"id": rect, "props": {"rotation": 45}}));
    ex(&mut s, "node.reparent", json!({"ids": [rect], "parent": set}));
    let doc = s.doc().unwrap();
    let wrapper = doc.node(doc.node(rect).unwrap().parent.unwrap()).unwrap();
    assert!((wrapper.width - 60.0).abs() < 1.0 && (wrapper.height - 30.0).abs() < 1.0, "{} x {}", wrapper.width, wrapper.height);
}

#[test]
fn pasting_a_set_as_instances_into_a_set_gives_the_instance() {
    let mut s = Session::new();
    let target = set(&mut s);
    let other = set(&mut s);
    ex(&mut s, "node.set", json!({"id": other, "props": {"x": 800}}));
    ex(&mut s, "select.set", json!({"ids": [other]}));
    ex(&mut s, "edit.copy", json!({}));
    let pasted = ex(&mut s, "edit.paste", json!({"parent": target, "mains": "instances"}));
    let pasted = NodeId(pasted["ids"][0].as_u64().unwrap());
    let doc = s.doc().unwrap();
    assert!(matches!(doc.node(pasted).unwrap().kind, NodeKind::Instance { .. }), "{:?}", doc.node(pasted).unwrap().kind);
}

/// Let go of `layer` (by the pointer) at (`x`, `y`), after a drag with a move halfway.
fn drag_to(s: &mut Session, layer: NodeId, x: f64, y: f64) -> crate::Result<()> {
    let from = s.doc().unwrap().bounds_of(&[layer]).unwrap().center();
    s.pointer(&PointerEvent::at(PointerKind::Down, from.x, from.y, 1.0))?;
    s.pointer(&PointerEvent::at(PointerKind::Move, (from.x + x) / 2.0, (from.y + y) / 2.0, 1.0))?;
    s.pointer(&PointerEvent::at(PointerKind::Move, x, y, 1.0))?;
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0))
}

#[test]
fn a_layer_that_filled_its_parent_still_fills_the_variant_it_was_dragged_into() {
    let mut s = Session::new();
    let set = set(&mut s);
    ex(&mut s, "node.set", json!({"id": set, "props": {"width": 300, "height": 300}}));
    let row = id(&ex(&mut s, "frame.create", json!({"x": 600, "y": 0, "width": 300, "height": 40})));
    ex(&mut s, "node.set", json!({"id": row, "props": {"layout": "horizontal", "padding": 0, "gap": 0}}));
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"parent": row, "width": 50, "height": 20})));
    ex(&mut s, "node.set", json!({"id": rect, "props": {"sizingH": "fill"}}));
    // The layer selected, so the press on it drags it, not its frame.
    ex(&mut s, "select.set", json!({"ids": [rect]}));
    let into = s.doc().unwrap().bounds_of(&[set]).unwrap();
    drag_to(&mut s, rect, into.x0 + 220.0, into.y0 + 220.0).unwrap();
    let doc = s.doc().unwrap();
    let wrapper = doc.node(rect).unwrap().parent.unwrap();
    assert!(matches!(doc.node(wrapper).unwrap().kind, NodeKind::Component { .. }), "{:?}", doc.node(wrapper).unwrap().kind);
    assert_eq!(doc.node(wrapper).unwrap().parent, Some(set));
    // The wrapper stretches it, so resizing the variant resizes the layer with it.
    ex(&mut s, "node.set", json!({"id": wrapper, "props": {"width": 180}}));
    let doc = s.doc().unwrap();
    let (w, r) = (doc.node(wrapper).unwrap().width, doc.node(rect).unwrap().width);
    assert!((w - 180.0).abs() < 0.5 && (w - r).abs() < 0.5, "variant {w} wide, its layer {r}");
}

#[test]
fn a_layer_dragged_into_an_auto_layout_set_becomes_a_variant() {
    let mut s = Session::new();
    let set = set(&mut s);
    ex(&mut s, "node.set", json!({"id": set, "props": {"layout": "horizontal", "padding": 0, "gap": 0}}));
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 600, "y": 0, "width": 40, "height": 40})));
    let into = s.doc().unwrap().bounds_of(&[set]).unwrap().center();
    drag_to(&mut s, rect, into.x, into.y).unwrap();
    let doc = s.doc().unwrap();
    let variant = doc.node(rect).unwrap().parent.unwrap();
    assert_ne!(variant, set, "left plain in the set");
    assert!(matches!(doc.node(variant).unwrap().kind, NodeKind::Component { .. }), "{:?}", doc.node(variant).unwrap().kind);
    assert_eq!(doc.node(variant).unwrap().parent, Some(set));
}

#[test]
fn the_last_layer_of_an_instances_slot_stays_when_dragged_into_a_set() {
    use crate::components::tests::{copy_of, kids};
    use crate::slot_tests::slot_card;
    let mut s = Session::new();
    let (c, _, content, _) = slot_card(&mut s);
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Content", "minItems": 1}));
    let i = id(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let slot = copy_of(&s, i, content);
    let only = kids(&s, slot);
    assert_eq!(only.len(), 1);
    // A set to let go in, away from the card.
    let target = set(&mut s);
    ex(&mut s, "node.set", json!({"id": target, "props": {"x": 1200, "y": 0, "width": 400, "height": 400}}));
    let into = s.doc().unwrap().bounds_of(&[target]).unwrap();
    // The layer selected, so the press on it drags it, not the instance.
    ex(&mut s, "select.set", json!({"ids": [only[0]]}));
    let _ = drag_to(&mut s, only[0], into.x0 + 300.0, into.y0 + 300.0);
    assert_eq!(kids(&s, slot), only, "the slot's last layer went into the set");
    assert_eq!(s.doc().unwrap().node(target).unwrap().children.len(), 2);
}

#[test]
fn variables_naming_two_variants_each_in_part_settle_on_one() {
    use figcraft_doc::VariableValue;
    let mut s = Session::new();
    let set = named_set(&mut s, &["State=A, Size=Small", "State=B, Size=Large"]);
    let kids = s.doc().unwrap().node(set).unwrap().children.clone();
    let inst = id(&ex(&mut s, "instance.create", json!({"component": kids[0], "x": 600, "y": 0})));
    let bindings = [("State".to_string(), VariableValue::String("B".into())), ("Size".to_string(), VariableValue::String("Small".into()))];
    let shown = |s: &Session| match &s.doc().unwrap().node(inst).unwrap().kind {
        NodeKind::Instance { component, .. } => *component,
        other => panic!("{other:?}"),
    };
    // Each refresh reads the same variables; none may switch to the other variant again.
    let mut seen = Vec::new();
    for _ in 0..4 {
        crate::cmd::component::apply_prop_bindings(s.doc_mut().unwrap(), inst, &bindings);
        seen.push(shown(&s));
    }
    assert!(seen.windows(2).all(|w| w[0] == w[1]), "{seen:?}");
    // The first property outweighs the next, and a new value for it is followed.
    assert_eq!(seen[0], kids[1]);
    let back = [("State".to_string(), VariableValue::String("A".into())), ("Size".to_string(), VariableValue::String("Small".into()))];
    crate::cmd::component::apply_prop_bindings(s.doc_mut().unwrap(), inst, &back);
    assert_eq!(shown(&s), kids[0]);
}

#[test]
fn variables_pick_the_variant_matching_the_most_values() {
    use figcraft_doc::VariableValue;
    let mut s = Session::new();
    // The first variant matches only the first property; the second matches the other two.
    let set = named_set(&mut s, &["State=On, Size=S, Theme=Light", "State=Off, Size=L, Theme=Dark"]);
    let kids = s.doc().unwrap().node(set).unwrap().children.clone();
    let inst = id(&ex(&mut s, "instance.create", json!({"component": kids[0], "x": 600, "y": 0})));
    let bindings = [
        ("State".to_string(), VariableValue::String("On".into())),
        ("Size".to_string(), VariableValue::String("L".into())),
        ("Theme".to_string(), VariableValue::String("Dark".into())),
    ];
    let shown = |s: &Session| match &s.doc().unwrap().node(inst).unwrap().kind {
        NodeKind::Instance { component, .. } => *component,
        other => panic!("{other:?}"),
    };
    let mut seen = Vec::new();
    for _ in 0..3 {
        crate::cmd::component::apply_prop_bindings(s.doc_mut().unwrap(), inst, &bindings);
        seen.push(shown(&s));
    }
    assert_eq!(seen, [kids[1]; 3], "two of three values beat one, and a refresh settles");
    // Asked from the other variant too, it is the same one.
    let wanted: std::collections::BTreeMap<String, String> =
        [("State", "On"), ("Size", "L"), ("Theme", "Dark")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let best = crate::components::find_variant_bound(s.doc().unwrap(), set, &wanted, kids[0]);
    assert_eq!(best, Some(kids[1]));
}

#[test]
fn a_group_keeps_its_blend_mode_as_a_variant_and_a_plain_layer_adds_no_option() {
    let mut s = Session::new();
    let set = named_set(&mut s, &["State=A", "State=B"]);
    let a = id(&ex(&mut s, "shape.rectangle", json!({"x": 600, "y": 0, "width": 40, "height": 40})));
    let b = id(&ex(&mut s, "shape.rectangle", json!({"x": 650, "y": 0, "width": 40, "height": 40})));
    let group = id(&ex(&mut s, "object.group", json!({"ids": [a, b]})));
    let doc = s.doc_mut().unwrap();
    doc.reparent(group, set, None).unwrap();
    doc.get_mut(group).unwrap().blend = figcraft_color::BlendMode::Multiply;
    crate::cmd::component::adopt_into_sets(doc, &[(group, None)]).unwrap();
    let node = doc.node(group).unwrap();
    assert!(matches!(node.kind, NodeKind::Component { .. }));
    assert_eq!(node.blend, figcraft_color::BlendMode::Multiply, "the group's blend mode goes with it");
    // A plain layer named like a variant doesn't add its value to the options.
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 700, "y": 0, "width": 40, "height": 40})));
    let doc = s.doc_mut().unwrap();
    doc.reparent(rect, set, None).unwrap();
    doc.get_mut(rect).unwrap().name = "State=Pill".into();
    let options = crate::components::variant_options(doc, set);
    assert!(options.iter().all(|(_, values)| !values.iter().any(|v| v == "Pill")), "{options:?}");
}

#[test]
fn a_plain_layer_named_like_a_variant_is_not_one() {
    let mut s = Session::new();
    let set = named_set(&mut s, &["State=A", "State=B"]);
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 600, "y": 0, "width": 40, "height": 40})));
    let doc = s.doc_mut().unwrap();
    // Put in without becoming a variant, as a file from elsewhere can have it.
    doc.reparent(rect, set, None).unwrap();
    doc.get_mut(rect).unwrap().name = "State=Pill".into();
    let wanted = std::collections::BTreeMap::from([("State".to_string(), "Pill".to_string())]);
    let found = crate::components::find_variant(doc, set, &wanted);
    assert!(found.is_some_and(|f| f != rect), "{found:?}");
    let found = crate::components::find_variant_keeping(doc, set, &wanted, &wanted);
    assert!(found.is_some_and(|f| f != rect), "{found:?}");
}
