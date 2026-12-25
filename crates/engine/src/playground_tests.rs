//! The component playground: a component tried with other variant, boolean and text property
//! values and other slot content on a copy. The code and the preview follow the values; the document, the selection and
//! the undo history don't change.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::params::id_of;
use crate::{EngineError, Session};
use figcraft_doc::{Document, NodeId, NodeKind};

fn id(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// A "Button" set with variants State=Rest (blue) and State=Hover (red), each holding a label
/// (text property "Label") and an icon (boolean property "Icon"); an instance of it. Returns
/// (set, instance).
fn button(s: &mut Session) -> (NodeId, NodeId) {
    let mut comps = Vec::new();
    for (i, (state, fill)) in [("Rest", "#0000FF"), ("Hover", "#FF0000")].into_iter().enumerate() {
        let f = id(run(
            s,
            "frame.create",
            json!({"x": 200 * i, "y": 0, "width": 120, "height": 40, "name": format!("State={state}"), "props": {"fill": fill}}),
        ));
        let label = id(run(s, "text.create", json!({"text": "Buy", "x": 40, "y": 10, "parent": f, "name": "Label"})));
        let icon = id(run(
            s,
            "shape.ellipse",
            json!({"x": 8, "y": 8, "width": 24, "height": 24, "parent": f, "props": {"fill": "#FFFFFF", "name": "Icon"}}),
        ));
        let c = id(run(s, "component.create", json!({"ids": [f]})));
        run(s, "component.addProperty", json!({"id": c, "name": "Label", "type": "text", "default": "Buy"}));
        run(s, "component.addProperty", json!({"id": c, "name": "Icon", "type": "boolean", "default": true}));
        run(s, "component.bindProperty", json!({"id": label, "property": "Label", "field": "characters"}));
        run(s, "component.bindProperty", json!({"id": icon, "property": "Icon", "field": "visible"}));
        comps.push(c);
    }
    let set = id(run(s, "component.combineVariants", json!({"ids": comps})));
    let inst = id(run(s, "instance.create", json!({"component": set, "x": 0, "y": 300})));
    (set, inst)
}

fn value<'a>(out: &'a Value, name: &str) -> &'a Value {
    out["properties"].as_array().unwrap().iter().find(|p| p["name"] == name).map(|p| &p["value"]).unwrap_or(&Value::Null)
}

#[test]
fn the_playground_tries_values_without_touching_the_document() {
    let mut s = Session::new();
    let (set, inst) = button(&mut s);
    let (before, undo, selection) = (s.ds().unwrap().doc.clone(), s.undo_depth(), s.selection().to_vec());
    // As the instance is: the default variant, its label, its icon.
    let out = run(&mut s, "component.playground", json!({"id": inst}));
    assert_eq!((value(&out, "State"), value(&out, "Label"), value(&out, "Icon")), (&json!("Rest"), &json!("Buy"), &json!(true)));
    let rest = out["code"].as_str().unwrap().to_string();
    // Other values: the reported values and the code follow.
    let props = json!({"State": "Hover", "Label": "Pay now", "Icon": false});
    let out = run(&mut s, "component.playground", json!({"id": inst, "properties": props}));
    assert_eq!((value(&out, "State"), value(&out, "Label"), value(&out, "Icon")), (&json!("Hover"), &json!("Pay now"), &json!(false)));
    let code = out["code"].as_str().unwrap();
    assert!(code != rest && code.contains("Pay now"), "{code}");
    // From the set or one of its variants: the same playground, starting from the defaults.
    for target in [set, s.doc().unwrap().node(set).unwrap().children[1]] {
        let out = run(&mut s, "component.playground", json!({"id": target, "properties": {"Label": "Hi"}}));
        assert_eq!(value(&out, "Label"), &json!("Hi"), "{target}");
    }
    // An instance with values of its own starts from them.
    run(&mut s, "instance.setProperties", json!({"ids": [inst], "properties": {"Label": "Mine"}}));
    let (before2, undo2) = (s.ds().unwrap().doc.clone(), s.undo_depth());
    assert_eq!(value(&run(&mut s, "component.playground", json!({"id": inst, "properties": {"Icon": false}})), "Label"), &json!("Mine"));
    // Nothing changed: the same document, undo history and selection.
    assert!(Arc::ptr_eq(&before2, &s.ds().unwrap().doc) && undo2 == s.undo_depth());
    assert!(!Arc::ptr_eq(&before, &before2) && undo != undo2, "(only the instance edit above did)");
    assert_eq!(s.selection(), selection);
}

#[test]
fn the_preview_shows_the_values() {
    let mut s = Session::new();
    let (_, inst) = button(&mut s);
    let doc = s.doc().unwrap().clone();
    let pixel = |values: Value, x: u32, y: u32| {
        let (copy, shown) = crate::playground::build(&doc, inst, values.as_object().unwrap()).unwrap();
        let pix = figcraft_render::render_node(&copy, shown, 1.0).unwrap();
        let i = ((y * pix.width() + x) * 4) as usize;
        [pix.data()[i], pix.data()[i + 1], pix.data()[i + 2]]
    };
    // (values, pixel, colour, why)
    for (values, at, want, why) in [
        (json!({}), (100, 5), [0, 0, 255], "the rest variant is blue"),
        (json!({"State": "Hover"}), (100, 5), [255, 0, 0], "the hover variant is red"),
        (json!({}), (20, 20), [255, 255, 255], "the icon shows"),
        (json!({"Icon": false}), (20, 20), [0, 0, 255], "the icon is hidden: the fill shows"),
    ] {
        assert_eq!(pixel(values.clone(), at.0, at.1), want, "{values}: {why}");
    }
    // A PNG on request.
    let dir = std::env::temp_dir().join(format!("figcraft-playground-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.png");
    let out = run(&mut s, "component.playground", json!({"id": inst, "path": path.to_string_lossy(), "scale": 1}));
    assert_eq!((out["width"].as_f64(), out["height"].as_f64()), (Some(120.0), Some(40.0)));
    assert!(std::fs::read(&path).unwrap().starts_with(b"\x89PNG"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_is_no_component_or_no_value_is_refused() {
    let mut s = Session::new();
    let (_, inst) = button(&mut s);
    let r = id(run(&mut s, "shape.rectangle", json!({"x": 500, "y": 500, "width": 10, "height": 10})));
    assert!(s.execute("component.playground", &json!({"id": r})).unwrap_err().to_string().contains("select an instance"));
    assert!(s.execute("component.playground", &json!({"id": inst, "properties": {"State": "Nope"}})).is_err());
    assert!(s.execute("component.playground", &json!({"id": inst, "language": "cobol"})).is_err());
    let before = s.ds().unwrap().doc.clone();
    for j in [json!(null), json!(true), json!(-1), json!("x"), json!([1, [2]]), json!({"a": {"b": 1}}), json!("y".repeat(5000))] {
        for p in [
            json!({"id": j}),
            json!({"id": inst, "properties": j}),
            json!({"id": inst, "properties": {"Label": j, "Icon": j, "State": j}}),
            json!({"id": inst, "language": j, "scale": j}),
        ] {
            let r = s.execute("component.playground", &p);
            assert!(!matches!(r, Err(EngineError::Internal { .. })), "{p}: {r:?}");
        }
    }
    assert!(Arc::ptr_eq(&before, &s.ds().unwrap().doc));
}

/// The slot tests' "Card" (its "Content" slot, 280×140 at 10,50, made green, holding a grey 100×40
/// "Placeholder" at its top-left) and "Chip" (a red dot at 2,2) components, and an instance of the
/// card. Returns (card, chip, instance).
fn card(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let (card, _, content, _) = crate::slot_tests::slot_card(s);
    run(s, "node.set", json!({"id": content, "props": {"fill": "#00FF00"}}));
    let (chip, _) = crate::slot_tests::chip(s);
    let inst = id(run(s, "instance.create", json!({"component": card, "x": 0, "y": 600})));
    (card, chip, inst)
}

/// The colour of the playground preview of `target` with `values` at (x, y), and what its
/// "Content" slot holds (an instance as its component).
fn slot_preview(doc: &Document, target: NodeId, values: Value, x: u32, y: u32) -> ([u8; 3], Vec<NodeId>) {
    let (copy, shown) = crate::playground::build(doc, target, values.as_object().unwrap()).unwrap();
    let pix = figcraft_render::render_node(&copy, shown, 1.0).unwrap();
    let i = ((y * pix.width() + x) * 4) as usize;
    let slot = crate::components::slots_of(&copy, shown).into_iter().find(|(_, n)| n == "Content").unwrap().0;
    let held = copy
        .node(slot)
        .unwrap()
        .children
        .iter()
        .map(|k| match &copy.node(*k).unwrap().kind {
            NodeKind::Instance { component, .. } => *component,
            _ => *k,
        })
        .collect();
    ([pix.data()[i], pix.data()[i + 1], pix.data()[i + 2]], held)
}

#[test]
fn a_slot_is_tried_filled_with_a_component_or_empty() {
    let mut s = Session::new();
    let (card, chip, inst) = card(&mut s);
    let (set, _) = button(&mut s);
    let (before, undo, selection) = (s.ds().unwrap().doc.clone(), s.undo_depth(), s.selection().to_vec());
    let doc = s.doc().unwrap().clone();
    let rest = crate::components::default_variant(&doc, set).unwrap();
    // The dot of a chip put at the slot's top-left lands on (20, 60), over the placeholder.
    let (grey, red, green) = ([0xCC, 0xCC, 0xCC], [255, 0, 0], [0, 255, 0]);
    for target in [inst, card] {
        let (px, held) = slot_preview(&doc, target, json!({}), 20, 60);
        assert_eq!((px, held.len()), (grey, 1), "{target}: the main's default content");
        assert_eq!(slot_preview(&doc, target, json!({"Content": chip}), 20, 60), (red, vec![chip]), "{target}: filled with the chip");
        assert_eq!(slot_preview(&doc, target, json!({"Content": set}), 20, 60).1, vec![rest], "{target}: a set gives its default variant");
        for empty in [json!(null), json!("")] {
            assert_eq!(slot_preview(&doc, target, json!({"Content": empty}), 20, 60), (green, vec![]), "{target}: {empty} leaves it empty");
        }
    }
    // The command reports the slot as the playground's instance holds it.
    let slot_value = |out: &Value| (value(out, "Content")["edited"].clone(), value(out, "Content")["layers"].clone());
    let out = run(&mut s, "component.playground", json!({"id": inst, "properties": {"Content": chip}}));
    assert_eq!(slot_value(&out), (json!(true), json!(1)));
    let out = run(&mut s, "component.playground", json!({"id": inst, "properties": {"Content": null}}));
    assert_eq!(slot_value(&out), (json!(true), json!(0)));
    let out = run(&mut s, "component.playground", json!({"id": inst}));
    assert_eq!(slot_value(&out), (json!(false), json!(1)));
    // Nothing changed: the same document, undo history and selection.
    assert!(Arc::ptr_eq(&before, &s.ds().unwrap().doc) && undo == s.undo_depth());
    assert_eq!(s.selection(), selection);
}

#[test]
fn a_standalone_components_layer_names_are_no_variants() {
    let mut s = Session::new();
    let (card, chip, inst) = card(&mut s);
    // A layer named like a variant ("Content=Default") in a component that is in no set.
    run(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 4, "height": 4, "parent": card, "name": "Content=Default"}));
    let doc = s.doc().unwrap().clone();
    for target in [inst, card] {
        assert_eq!(slot_preview(&doc, target, json!({"Content": chip}), 20, 60), ([255, 0, 0], vec![chip]), "{target}: filled with the chip");
        assert_eq!(slot_preview(&doc, target, json!({"Content": null}), 20, 60), ([0, 255, 0], vec![]), "{target}: left empty");
    }
}

/// The x, width and height of the layer named `name` in `root`'s subtree.
fn geometry(doc: &Document, root: NodeId, name: &str) -> (f64, f64, f64) {
    let n = doc.subtree(root).into_iter().filter_map(|d| doc.node(d)).find(|n| n.name == name).unwrap();
    (n.transform.translation().x, n.width, n.height)
}

#[test]
fn a_cleared_hugging_slot_shrinks_and_the_auto_layout_around_it_follows() {
    let mut s = Session::new();
    // A "Bar" laid out in a row and hugging it: a hugging "Content" slot holding a 100×40
    // placeholder, then a 30×20 "Tail".
    let f = id(run(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 100, "name": "Bar"})));
    let content = id(run(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": f, "name": "Content"})));
    run(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 40, "parent": content, "props": {"name": "Placeholder"}}));
    run(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 30, "height": 20, "parent": f, "props": {"name": "Tail"}}));
    let hug = json!({"layout": "horizontal", "padding": 0, "gap": 0, "sizingH": "hug", "sizingV": "hug"});
    run(&mut s, "node.set", json!({"id": content, "props": hug}));
    run(&mut s, "node.set", json!({"id": f, "props": hug}));
    let bar = id(run(&mut s, "component.create", json!({"ids": [f]})));
    run(&mut s, "component.makeSlot", json!({"id": content}));
    let doc = s.doc().unwrap().clone();
    let shown = |values: Value| crate::playground::build(&doc, bar, values.as_object().unwrap()).unwrap();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let (full, i) = shown(json!({}));
    let ((x, w, h), tail) = (geometry(&full, i, "Content"), geometry(&full, i, "Tail").0);
    assert!(near(x, 0.0) && near(w, 100.0) && near(h, 40.0) && near(tail, 100.0), "as the main has it: {x} {w}×{h}, tail at {tail}");
    let (empty, i) = shown(json!({"Content": null}));
    let (_, w, h) = geometry(&empty, i, "Content");
    // The slot shrinks to nothing and the tail moves up to where it starts; the bar hugs them.
    assert!(w < 100.0 && h < 40.0, "the slot hugs no content: {w}×{h}");
    let tail = geometry(&empty, i, "Tail").0;
    assert!(near(tail, w), "the tail follows the slot: {tail}, {w}");
    let bar = empty.get(i).unwrap();
    assert!(near(bar.width, w + 30.0) && near(bar.height, h.max(20.0)), "the bar hugs them: {}×{}", bar.width, bar.height);
}

#[test]
fn a_slot_value_waits_for_a_variant_that_has_the_slot() {
    let mut s = Session::new();
    let (_, chip, _) = card(&mut s);
    // A "Panel" set: State=Open has a "Body" slot, State=Closed has none.
    let mut comps = Vec::new();
    for (i, state) in ["Open", "Closed"].into_iter().enumerate() {
        let f = id(run(&mut s, "frame.create", json!({"x": 1000 + 400 * i, "y": 0, "width": 300, "height": 200, "name": format!("State={state}")})));
        let body = (state == "Open")
            .then(|| id(run(&mut s, "frame.create", json!({"x": 10, "y": 10, "width": 200, "height": 100, "parent": f, "name": "Body"}))));
        let c = id(run(&mut s, "component.create", json!({"ids": [f]})));
        if let Some(body) = body {
            run(&mut s, "component.makeSlot", json!({"id": body}));
        }
        comps.push(c);
    }
    let set = id(run(&mut s, "component.combineVariants", json!({"ids": comps})));
    let inst = id(run(&mut s, "instance.create", json!({"component": set, "x": 1000, "y": 600})));
    let before = s.ds().unwrap().doc.clone();
    let body = |out: &Value| value(out, "Body").clone();
    // Closed: the slot isn't there, and what is tried in it is kept without a fault.
    let closed = run(&mut s, "component.playground", json!({"id": inst, "properties": {"State": "Closed", "Body": chip}}));
    assert_eq!((value(&closed, "State"), body(&closed)), (&json!("Closed"), Value::Null));
    // Open again: the same value fills it.
    let open = run(&mut s, "component.playground", json!({"id": inst, "properties": {"State": "Open", "Body": chip}}));
    assert_eq!((body(&open)["edited"].clone(), body(&open)["layers"].clone()), (json!(true), json!(1)));
    assert!(Arc::ptr_eq(&before, &s.ds().unwrap().doc));
}

#[test]
fn a_name_is_a_slot_only_in_the_variants_that_have_it_as_one() {
    let mut s = Session::new();
    let (_, chip, _) = card(&mut s);
    // A "Tile" set combined from two components that both have a "Content": Kind=Text a text
    // property, Kind=Slot a slot.
    let mut comps = Vec::new();
    for (i, kind) in ["Text", "Slot"].into_iter().enumerate() {
        let f = id(run(&mut s, "frame.create", json!({"x": 1000 + 400 * i, "y": 0, "width": 300, "height": 200, "name": format!("Kind={kind}")})));
        let c = if kind == "Text" {
            let label = id(run(&mut s, "text.create", json!({"text": "Hello", "x": 10, "y": 10, "parent": f, "name": "Label"})));
            let c = id(run(&mut s, "component.create", json!({"ids": [f]})));
            run(&mut s, "component.addProperty", json!({"id": c, "name": "Content", "type": "text", "default": "Hello"}));
            run(&mut s, "component.bindProperty", json!({"id": label, "property": "Content", "field": "characters"}));
            c
        } else {
            let body = id(run(&mut s, "frame.create", json!({"x": 10, "y": 10, "width": 200, "height": 100, "parent": f, "name": "Content"})));
            let c = id(run(&mut s, "component.create", json!({"ids": [f]})));
            run(&mut s, "component.makeSlot", json!({"id": body}));
            c
        };
        comps.push(c);
    }
    let set = id(run(&mut s, "component.combineVariants", json!({"ids": comps})));
    let before = s.ds().unwrap().doc.clone();
    let text = run(&mut s, "component.playground", json!({"id": set, "properties": {"Kind": "Text", "Content": "Hi"}}));
    assert_eq!(value(&text, "Content"), &json!("Hi"), "a text property on the variant that has one");
    let filled = run(&mut s, "component.playground", json!({"id": set, "properties": {"Kind": "Slot", "Content": chip}}));
    assert_eq!((value(&filled, "Content")["edited"].clone(), value(&filled, "Content")["layers"].clone()), (json!(true), json!(1)));
    let refused = s.execute("component.playground", &json!({"id": set, "properties": {"Kind": "Slot", "Content": "Hi"}}));
    assert!(refused.is_err_and(|e| e.to_string().contains("`Content`")), "text is no component for the slot");
    assert!(Arc::ptr_eq(&before, &s.ds().unwrap().doc));
    // An instance of Kind=Text holding its own text tries Kind=Slot with the slot's default content.
    let inst = id(run(&mut s, "instance.create", json!({"component": comps[0], "x": 1000, "y": 600})));
    run(&mut s, "instance.setProperties", json!({"ids": [inst], "properties": {"Content": "Bye"}}));
    let before = s.ds().unwrap().doc.clone();
    let switched = run(&mut s, "component.playground", json!({"id": inst, "properties": {"Kind": "Slot"}}));
    assert_eq!(value(&switched, "Content")["edited"], json!(false), "the text is no slot content");
    assert!(Arc::ptr_eq(&before, &s.ds().unwrap().doc));
}

#[test]
fn a_slot_refuses_what_is_no_component() {
    let mut s = Session::new();
    let (_, chip, inst) = card(&mut s);
    let r = id(run(&mut s, "shape.rectangle", json!({"x": 500, "y": 500, "width": 10, "height": 10})));
    let before = s.ds().unwrap().doc.clone();
    for (v, why) in [
        (json!(r), "a rectangle"),
        (json!(inst), "an instance"),
        (json!(999_999), "no layer"),
        (json!("nope"), "no id"),
        (json!(true), "a boolean"),
        (json!({"a": 1}), "an object"),
    ] {
        let r = s.execute("component.playground", &json!({"id": inst, "properties": {"Content": v}}));
        let err = r.as_ref().err().unwrap_or_else(|| panic!("{why}: should be refused"));
        assert!(!matches!(err, EngineError::Internal { .. }) && err.to_string().contains("`Content`"), "{why}: {err}");
    }
    // A good value still works after the refused ones, and the file never changed.
    run(&mut s, "component.playground", json!({"id": inst, "properties": {"Content": chip}}));
    assert!(Arc::ptr_eq(&before, &s.ds().unwrap().doc));
}

#[test]
fn a_connected_component_shows_its_snippet_with_the_tried_values() {
    let mut s = Session::new();
    let (set, inst) = button(&mut s);
    let template = "<Button state={State} icon={Icon}>{Label}</Button>";
    run(&mut s, "codeConnect.set", json!({"id": set, "importPath": "@acme/ui", "name": "Button", "template": template}));
    let swift = "Button(state: {State}, icon: {Icon ? \".on\" : \".off\"}, label: {Label})";
    run(&mut s, "codeConnect.set", json!({"id": set, "language": "swiftui", "importPath": "AcmeUI", "template": swift}));
    let (before, undo) = (s.ds().unwrap().doc.clone(), s.undo_depth());
    let code = |s: &mut Session, target: NodeId, props: Value, lang: &str| {
        let out = run(s, "component.playground", json!({"id": target, "properties": props, "language": lang}));
        assert_eq!(out["connected"], lang != "compose", "{lang}");
        out["code"].as_str().unwrap().to_string()
    };
    let react = |body: &str| format!("import {{ Button }} from \"@acme/ui\";\n\n{body}\n");
    // The instance as it is, then each tried value changing the snippet: never generated code.
    assert_eq!(code(&mut s, inst, json!({}), "react"), react("<Button state=\"Rest\" icon={true}>{\"Buy\"}</Button>"));
    assert_eq!(code(&mut s, inst, json!({"State": "Hover"}), "react"), react("<Button state=\"Hover\" icon={true}>{\"Buy\"}</Button>"));
    let tried = code(&mut s, inst, json!({"State": "Hover", "Icon": false, "Label": "Pay now"}), "react");
    assert_eq!(tried, react("<Button state=\"Hover\" icon={false}>{\"Pay now\"}</Button>"));
    // From the set too. Values are escaped for the language, never run.
    let odd = code(&mut s, set, json!({"Label": "{x} \"q\" </Button>"}), "react");
    assert!(odd.contains("{\"{x} \\\"q\\\" </Button>\"}</Button>"), "{odd}");
    let sw = code(&mut s, set, json!({"Icon": false, "Label": "Say \"hi\""}), "swiftui");
    assert_eq!(sw, "import AcmeUI\n\nButton(state: .rest, icon: .off, label: \"Say \\\"hi\\\"\")\n");
    // A language it isn't connected in stays generated.
    assert!(code(&mut s, inst, json!({"Label": "Pay now"}), "compose").contains("@Composable"));
    assert!(Arc::ptr_eq(&before, &s.ds().unwrap().doc) && undo == s.undo_depth());
}
