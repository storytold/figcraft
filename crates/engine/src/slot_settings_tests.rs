//! Slot settings: item limits, preferred components only, empty slots outlined and items filling
//! the slot, set through `component.editProperty` and enforced on what goes into an instance's slot.

use base64::Engine;
use figcraft_doc::*;
use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{copy_of, ex, healthy, idv, kids, node};
use crate::slot_tests::{chip, props_of, refused, slot_card};
use crate::tools::{PointerEvent, PointerKind, ToolId};

/// Change the Card's "Content" slot (`c`) with `component.editProperty` parameters `p`.
fn set(s: &mut Session, c: NodeId, p: Value) {
    let mut p = p;
    p["id"] = json!(c);
    p["name"] = json!("Content");
    ex(s, "component.editProperty", p);
}

/// A 30×20 "Badge" component at (100, 400) that no slot prefers.
fn badge(s: &mut Session) -> NodeId {
    let f = idv(&ex(s, "frame.create", json!({"x": 100, "y": 400, "width": 30, "height": 20, "name": "Badge"})));
    idv(&ex(s, "component.create", json!({"ids": [f]})))
}

#[test]
fn slot_settings_are_set_by_command_and_survive_reopening() {
    let mut s = Session::new();
    let (c, ..) = slot_card(&mut s);
    let (chip, _) = chip(&mut s);
    let want = json!({"minItems": 1, "maxItems": 3, "preferredOnly": true, "showEmpty": true, "fillItems": true});
    set(&mut s, c, json!({"preferred": [chip], "minItems": 1, "maxItems": 3, "preferredOnly": true, "showEmpty": true, "fillItems": true}));
    let has = |p: &Value| want.as_object().unwrap().iter().all(|(k, v)| p[k] == *v);
    assert!(has(&props_of(&mut s, c)[0]), "{:?}", props_of(&mut s, c));
    // Saved and opened again.
    let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap());
    let mut t = Session::new();
    ex(&mut t, "file.open", json!({"data": data, "name": "slots.figcraft"}));
    assert!(has(&props_of(&mut t, c)[0]), "{:?}", props_of(&mut t, c));
    // 0 or null is no limit.
    set(&mut s, c, json!({"minItems": null, "maxItems": 0}));
    let p = &props_of(&mut s, c)[0];
    assert!(p["minItems"].is_null() && p["maxItems"].is_null(), "{p}");
    // What the settings can't be.
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Label", "type": "text"}));
    for p in [
        json!({"id": c, "name": "Content", "minItems": 4, "maxItems": 2}),
        json!({"id": c, "name": "Content", "maxItems": -1}),
        json!({"id": c, "name": "Content", "maxItems": 1.5}),
        json!({"id": c, "name": "Content", "preferredOnly": "yes"}),
        json!({"id": c, "name": "Label", "fillItems": true}),
    ] {
        refused(&mut s, "component.editProperty", p);
    }
}

#[test]
fn a_slot_for_preferred_components_refuses_others_and_says_why() {
    let mut s = Session::new();
    let (c, _, content, _) = slot_card(&mut s);
    let (chip, _) = chip(&mut s);
    let badge = badge(&mut s);
    set(&mut s, c, json!({"preferred": [chip], "preferredOnly": true}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    // A preferred component goes in.
    let ichip = idv(&ex(&mut s, "instance.slotInsert", json!({"id": islot, "component": chip})));
    assert_eq!(node(&s, ichip).parent, Some(islot));
    // Another component, a plain layer moved in or pasted in: refused, with the reason.
    let err = s.execute("instance.slotInsert", &json!({"id": islot, "component": badge})).unwrap_err().to_string();
    assert!(err.contains("\"Badge\"") && err.contains("\"Content\"") && err.contains("preferred components (Chip)"), "{err}");
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 1000, "y": 0, "width": 20, "height": 20})));
    refused(&mut s, "node.reparent", json!({"ids": [rect], "parent": islot}));
    ex(&mut s, "edit.copy", json!({"ids": [rect]}));
    refused(&mut s, "edit.paste", json!({"parent": islot}));
    // Dragged onto the slot (at 410..690, 50..190): the drop is undone and says why.
    s.set_tool(ToolId::Move);
    s.set_selection(vec![]);
    s.pointer(&PointerEvent::at(PointerKind::Down, 1010.0, 10.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 800.0, 100.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 650.0, 170.0, 1.0)).unwrap();
    let err = s.pointer(&PointerEvent::at(PointerKind::Up, 650.0, 170.0, 1.0)).unwrap_err().to_string();
    assert!(err.contains("\"Content\"") && err.contains("preferred"), "{err}");
    assert_eq!(node(&s, rect).parent, Some(s.page().unwrap()));
    assert_eq!(node(&s, rect).transform.as_coeffs()[4], 1000.0, "back where it was");
    // Swapping the chip already in it for another component: by command, or an Alt-drop.
    refused(&mut s, "instance.swap", json!({"ids": [ichip], "component": badge}));
    let at = s.doc().unwrap().world_bounds(ichip).unwrap().center();
    refused(&mut s, "instance.swapAt", json!({"component": badge, "x": at.x, "y": at.y}));
    // Drawing a shape inside it: undone, saying why.
    let held = kids(&s, islot);
    s.set_tool(ToolId::Rectangle);
    s.pointer(&PointerEvent::at(PointerKind::Down, 600.0, 120.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 630.0, 140.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 660.0, 160.0, 1.0)).unwrap();
    let err = s.pointer(&PointerEvent::at(PointerKind::Up, 660.0, 160.0, 1.0)).unwrap_err().to_string();
    assert!(err.contains("\"Content\"") && err.contains("preferred"), "{err}");
    assert_eq!(kids(&s, islot), held);
    // A path drawn with the Pen, or text typed with the Text tool, inside it: the same.
    s.set_tool(ToolId::Pen);
    for (x, y) in [(600.0, 120.0), (660.0, 160.0)] {
        s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    }
    let err = s.pen_finish().unwrap_err().to_string();
    assert!(err.contains("\"Content\"") && err.contains("preferred"), "{err}");
    assert_eq!(kids(&s, islot), held);
    s.set_tool(ToolId::Text);
    let err = [PointerKind::Down, PointerKind::Up]
        .into_iter()
        .filter_map(|k| s.pointer(&PointerEvent::at(k, 600.0, 150.0, 1.0)).err())
        .map(|e| e.to_string())
        .collect::<String>();
    assert!(err.contains("\"Content\"") && err.contains("preferred"), "{err}");
    assert_eq!(kids(&s, islot), held);
    s.set_tool(ToolId::Move);
    // The main's own slot is the designer's: it takes anything.
    ex(&mut s, "node.reparent", json!({"ids": [rect], "parent": content}));
    healthy(&s);
    // Moving a layer of the main's slot into the instance's own copy of it is putting it in.
    refused(&mut s, "node.reparent", json!({"ids": [rect], "parent": islot}));
    // Without the setting, anything goes in.
    set(&mut s, c, json!({"preferredOnly": false}));
    ex(&mut s, "instance.slotInsert", json!({"id": islot, "component": badge}));
}

#[test]
fn a_slot_for_preferred_components_with_none_picked_takes_nothing() {
    let mut s = Session::new();
    let (c, _, content, _) = slot_card(&mut s);
    let (chip, _) = chip(&mut s);
    set(&mut s, c, json!({"preferredOnly": true}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    let err = s.execute("instance.slotInsert", &json!({"id": islot, "component": chip})).unwrap_err().to_string();
    assert!(err.contains("\"Content\"") && err.contains("none are picked"), "{err}");
    set(&mut s, c, json!({"preferred": [chip]}));
    ex(&mut s, "instance.slotInsert", json!({"id": islot, "component": chip}));
}

#[test]
fn a_slot_at_its_maximum_refuses_more_and_at_its_minimum_keeps_its_layers() {
    let mut s = Session::new();
    let (c, _, content, ph) = slot_card(&mut s);
    let (chip, _) = chip(&mut s);
    set(&mut s, c, json!({"minItems": 1, "maxItems": 2}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    // The default placeholder and one chip fill it.
    ex(&mut s, "instance.slotInsert", json!({"id": islot, "component": chip}));
    assert_eq!(kids(&s, islot).len(), 2);
    let err = s.execute("instance.slotInsert", &json!({"id": islot, "component": chip})).unwrap_err().to_string();
    assert!(err.contains("\"Content\"") && err.contains("at most 2"), "{err}");
    assert_eq!(kids(&s, islot).len(), 2, "rolled back");
    // Replacing what it holds stays inside the limits.
    let only = idv(&ex(&mut s, "instance.slotInsert", json!({"id": islot, "component": chip, "replace": true})));
    assert_eq!(kids(&s, islot), vec![only]);
    // Its last layer can't go.
    let err = s.execute("edit.delete", &json!({"ids": [only]})).unwrap_err().to_string();
    assert!(err.contains("at least 1 layer"), "{err}");
    assert_eq!(kids(&s, islot), vec![only]);
    // Nor go into the main's slot: that change of the main doesn't empty the instance's own content.
    let err = s.execute("node.reparent", &json!({"ids": [only], "parent": content})).unwrap_err().to_string();
    assert!(err.contains("at least 1 layer"), "{err}");
    assert_eq!(kids(&s, islot), vec![only]);
    // Nor can an instance still showing the main's default content give its last layer away.
    let k = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 600})));
    let kslot = copy_of(&s, k, content);
    let err = s.execute("node.reparent", &json!({"ids": kids(&s, kslot), "parent": content})).unwrap_err().to_string();
    assert!(err.contains("at least 1 layer"), "{err}");
    assert_eq!(kids(&s, kslot).len(), 1);
    ex(&mut s, "edit.delete", json!({"ids": [k]}));
    // The main's default content isn't limited, and an instance still showing it follows.
    let j = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 300})));
    let jslot = copy_of(&s, j, content);
    for _ in 0..2 {
        ex(&mut s, "edit.duplicate", json!({"ids": [ph]}));
    }
    assert_eq!(kids(&s, content).len(), 3);
    assert_eq!(kids(&s, jslot).len(), 3, "the instance follows its main past the maximum");
    healthy(&s);
}

/// A point inside instance slot `slot`, right of its default content.
fn in_slot(s: &Session, slot: NodeId) -> (f64, f64) {
    let b = s.doc().unwrap().world_bounds(slot).unwrap();
    (b.x1 - 30.0, b.center().y)
}

#[test]
fn pen_and_text_layers_drawn_in_a_slot_become_its_content_and_fill_it() {
    let mut s = Session::new();
    let (c, _, content, ph) = slot_card(&mut s);
    ex(&mut s, "layout.add", json!({"ids": [content], "direction": "vertical"}));
    set(&mut s, c, json!({"fillItems": true}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    let held = kids(&s, islot);
    let (x, y) = in_slot(&s, islot);
    s.set_tool(ToolId::Pen);
    for (x, y) in [(x - 10.0, y - 5.0), (x + 10.0, y + 5.0)] {
        s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    }
    s.pen_finish().unwrap();
    let (x, y) = in_slot(&s, islot);
    s.set_tool(ToolId::Text);
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    crate::textedit::insert(&mut s, "Hi").unwrap();
    crate::textedit::end(&mut s).unwrap();
    // A text box dragged out there keeps filling across, its drawn height fixed.
    let (x, y) = in_slot(&s, islot);
    s.set_tool(ToolId::Text);
    s.pointer(&PointerEvent::at(PointerKind::Down, x - 60.0, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, x - 30.0, y + 20.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, x, y + 30.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y + 30.0, 1.0)).unwrap();
    crate::textedit::insert(&mut s, "Box").unwrap();
    crate::textedit::end(&mut s).unwrap();
    let put: Vec<NodeId> = kids(&s, islot).into_iter().filter(|k| !held.contains(k)).collect();
    assert_eq!(put.len(), 3, "the path and both texts went into the slot");
    for id in &put {
        assert_eq!(node(&s, *id).child_layout.sizing_h, Sizing::Fill, "{:?}", node(&s, *id).kind);
    }
    let dragged = node(&s, put[2]);
    assert!(matches!(dragged.kind, NodeKind::Text(_)) && dragged.child_layout.sizing_v == Sizing::Fixed);
    // They are the instance's own: a change of the main's slot leaves them there.
    ex(&mut s, "edit.duplicate", json!({"ids": [ph]}));
    assert!(put.iter().all(|p| kids(&s, islot).contains(p)), "{:?}", kids(&s, islot));
    healthy(&s);
}

#[test]
fn emptying_the_last_text_a_slot_needs_keeps_it_and_says_why() {
    let mut s = Session::new();
    let (c, _, content, _) = slot_card(&mut s);
    set(&mut s, c, json!({"minItems": 1}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    let (x, y) = in_slot(&s, islot);
    s.set_tool(ToolId::Text);
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    crate::textedit::insert(&mut s, "Hi").unwrap();
    crate::textedit::end(&mut s).unwrap();
    let held = kids(&s, islot);
    ex(&mut s, "edit.delete", json!({"ids": [held[0]]}));
    let text = kids(&s, islot)[0];
    assert!(matches!(node(&s, text).kind, NodeKind::Text(_)));
    crate::textedit::begin(&mut s, text, None, false).unwrap();
    crate::textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    s.message = None;
    crate::textedit::end(&mut s).unwrap();
    assert_eq!(kids(&s, islot), vec![text], "the emptied text stays");
    assert!(s.message.as_deref().is_some_and(|m| m.contains("at least 1 layer")), "{:?}", s.message);
    // A new text box left empty in the slot just goes.
    s.set_tool(ToolId::Text);
    s.pointer(&PointerEvent::at(PointerKind::Down, x - 100.0, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x - 100.0, y, 1.0)).unwrap();
    crate::textedit::end(&mut s).unwrap();
    assert_eq!(kids(&s, islot), vec![text]);
    healthy(&s);
}

/// A new text box left empty in a slot goes without taking back an agent's edit made meanwhile,
/// which stays a step of its own (#3925).
#[test]
fn a_new_text_box_left_empty_in_a_slot_keeps_an_agents_edit() {
    let mut s = Session::new();
    let (c, _, content, _) = slot_card(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    let other = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 600, "width": 10, "height": 10})));
    let held = kids(&s, islot);
    let steps = s.undo_depth().0;
    let (x, y) = in_slot(&s, islot);
    s.set_tool(ToolId::Text);
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    assert_ne!(kids(&s, islot), held, "the text box went into the slot");
    s.execute_as(Some("Claude"), "command.batch", &json!({"commands": [{"command": "edit.delete", "params": {"ids": [other]}}]})).unwrap();
    crate::textedit::end(&mut s).unwrap();
    assert_eq!(kids(&s, islot), held, "the empty text box goes");
    assert!(s.doc().unwrap().node(other).is_none(), "the agent's deletion stays");
    assert_eq!(s.undo_depth().0, steps + 1, "a step, the deletion's");
    s.undo().unwrap();
    assert!(s.doc().unwrap().node(other).is_some());
    assert_eq!(kids(&s, islot), held);
    healthy(&s);
}

#[test]
fn layers_put_in_a_filling_slot_fill_it_across_its_direction() {
    let mut s = Session::new();
    let (c, _, content, _) = slot_card(&mut s);
    let (chip, _) = chip(&mut s);
    ex(&mut s, "layout.add", json!({"ids": [content], "direction": "vertical"}));
    set(&mut s, c, json!({"fillItems": true}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    let ichip = idv(&ex(&mut s, "instance.slotInsert", json!({"id": islot, "component": chip})));
    let n = node(&s, ichip);
    assert_eq!((n.child_layout.sizing_h, n.child_layout.sizing_v), (Sizing::Fill, Sizing::Fixed));
    assert!(n.width > 40.0, "wider than the chip's own 40: {}", n.width);
    // Without the setting a layer keeps its own size.
    set(&mut s, c, json!({"fillItems": false}));
    let other = idv(&ex(&mut s, "instance.slotInsert", json!({"id": islot, "component": chip})));
    assert_eq!(node(&s, other).child_layout.sizing_h, Sizing::Fixed);
    healthy(&s);
}
