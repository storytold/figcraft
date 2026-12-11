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
