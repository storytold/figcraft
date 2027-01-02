//! Linking REST-imported frames to library components by key (#2442): a kit's REST JSON is
//! published as a library, and a screen's REST JSON, whose instances of the kit's components come
//! in as frames, links them once the library is added.

use base64::Engine as _;
use figcraft_doc::*;
use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{ex, healthy};

fn at(x: f64, y: f64) -> Value {
    json!([[1, 0, x], [0, 1, y]])
}

fn label(id: &str, s: &str, prop: &str) -> Value {
    json!({"id": id, "name": "Label", "type": "TEXT", "characters": s, "style": {"fontSize": 14}, "relativeTransform": at(10.0, 10.0),
           "size": {"x": 60, "y": 20}, "componentPropertyReferences": {"characters": prop}})
}

fn rest(name: &str, layers: Value, components: Value) -> Value {
    json!({"name": name, "document": {"id": "0:0", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page", "type": "CANVAS", "children": layers}
    ]}, "components": components})
}

/// The kit: a Button (its Label's text set by a text property, whether it shows by a boolean one)
/// and a Card holding a Button.
fn kit() -> Value {
    let mut main_label = label("1:2", "Button", "Label#1:3");
    main_label["componentPropertyReferences"]["visible"] = json!("Shown#1:4");
    rest(
        "Kit",
        json!([
            {"id": "1:1", "name": "Button", "type": "COMPONENT", "relativeTransform": at(0.0, 0.0), "size": {"x": 80, "y": 40},
             "componentPropertyDefinitions": {"Label#1:3": {"type": "TEXT", "defaultValue": "Button"},
                                              "Shown#1:4": {"type": "BOOLEAN", "defaultValue": true}},
             "children": [main_label]},
            {"id": "2:1", "name": "Card", "type": "COMPONENT", "relativeTransform": at(0.0, 100.0), "size": {"x": 200, "y": 100},
             "children": [{"id": "2:2", "name": "Button", "type": "INSTANCE", "componentId": "1:1", "relativeTransform": at(20.0, 20.0),
                           "size": {"x": 80, "y": 40}, "children": [label("I2:2;1:2", "Button", "Label#1:3")]}]}
        ]),
        json!({"1:1": {"key": "key-button", "name": "Button"}, "2:1": {"key": "key-card", "name": "Card"}}),
    )
}

/// The screen: a Button set to "Go", a Card, a Header main holding a Button and an instance of
/// it, and an instance of a component no library has.
fn screen() -> Value {
    let button = |id: &str, name: &str, text: &str, x: f64| {
        json!({"id": id, "name": name, "type": "INSTANCE", "componentId": "40:1", "relativeTransform": at(x, 0.0), "size": {"x": 80, "y": 40},
               "componentProperties": {"Label#1:3": {"type": "TEXT", "value": text}},
               "children": [label(&format!("I{id};1:2"), text, "Label#1:3")]})
    };
    rest(
        "Screen",
        json!([
            button("5:1", "Go", "Go", 0.0),
            {"id": "6:1", "name": "Promo", "type": "INSTANCE", "componentId": "40:2", "relativeTransform": at(0.0, 100.0), "size": {"x": 200, "y": 100},
             "children": [{"id": "I6:1;2:2", "name": "Button", "type": "INSTANCE", "componentId": "40:1", "relativeTransform": at(20.0, 20.0),
                           "size": {"x": 80, "y": 40}, "children": [label("I6:1;2:2;1:2", "Button", "Label#1:3")]}]},
            {"id": "7:1", "name": "Header", "type": "COMPONENT", "relativeTransform": at(0.0, 300.0), "size": {"x": 300, "y": 60},
             "children": [button("7:2", "Back", "Back", 10.0)]},
            {"id": "8:1", "name": "Header copy", "type": "INSTANCE", "componentId": "7:1", "relativeTransform": at(0.0, 400.0), "size": {"x": 300, "y": 60},
             "children": [button("I8:1;7:2", "Back", "Back", 10.0)]},
            {"id": "9:1", "name": "Lost", "type": "INSTANCE", "componentId": "40:9", "relativeTransform": at(400.0, 0.0), "size": {"x": 10, "y": 10}}
        ]),
        json!({"40:1": {"key": "key-button", "remote": true}, "40:2": {"key": "key-card", "remote": true},
               "40:9": {"key": "key-elsewhere", "remote": true}}),
    )
}

fn open(s: &mut Session, v: &Value, name: &str) -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(v).unwrap());
    ex(s, "file.open", json!({"data": data, "name": name}))
}

fn layer<'a>(doc: &'a Document, name: &str, pick: impl Fn(&Node) -> bool) -> &'a Node {
    doc.nodes().find(|n| n.name == name && !doc.is_remote(n.id) && pick(n)).unwrap_or_else(|| panic!("no {name}"))
}

/// The main `n` is an instance of, when it is one.
fn main_of(n: &Node) -> Option<NodeId> {
    match n.kind {
        NodeKind::Instance { component, .. } => Some(component),
        _ => None,
    }
}

/// The characters of the text under `id`.
fn shown_text(doc: &Document, id: NodeId) -> String {
    doc.subtree(id)
        .into_iter()
        .find_map(|i| match &doc.node(i)?.kind {
            NodeKind::Text(t) => Some(t.characters.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Publish the kit (with `publish`'s params) and save it in a folder of its own; its path.
fn published_kit(folder: &str, publish: Value) -> String {
    let dir = std::env::temp_dir().join(format!("figcraft-relink-{folder}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut lib = Session::new();
    open(&mut lib, &kit(), "kit.json");
    ex(&mut lib, "library.publish", publish);
    let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    path
}

#[test]
fn frames_link_to_the_library_components_of_their_key() {
    let kit = published_kit("all", json!({}));
    let mut s = Session::new();
    open(&mut s, &screen(), "screen.json");
    let err = s.execute("library.relink", &json!({})).unwrap_err().to_string();
    assert!(err.contains("library.add"), "{err}");
    ex(&mut s, "library.add", json!({"path": kit}));
    let out = ex(&mut s, "library.relink", json!({}));
    assert_eq!(out["unlinked"], json!(1), "{out}");
    healthy(&s);

    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true);
    let button = main_of(go).expect("Go is an instance");
    assert!(doc.is_remote(button) && doc.node(button).unwrap().name == "Button", "of the library's Button");
    assert!(!go.plugin_data.contains_key(FIGMA_MAIN_KEY) && !go.plugin_data.contains_key(FIGMA_MAIN_PROPS));
    let NodeKind::Instance { props, .. } = &go.kind else { panic!("{:?}", go.kind) };
    assert_eq!(props.get("Label"), Some(&json!("Go")), "its text property is set as the import had it");
    assert_eq!(shown_text(doc, go.id), "Go");

    // A Card's Button is an instance of the same Button, inside the Card instance.
    let promo = layer(doc, "Promo", |_| true);
    assert!(main_of(promo).is_some_and(|c| doc.is_remote(c)));
    let inner = doc.subtree(promo.id).into_iter().skip(1).find_map(|i| doc.node(i).and_then(main_of));
    assert_eq!(inner, Some(button));

    // The Header main's Button, and with it the one in the Header instance.
    let header = layer(doc, "Header", |n| matches!(n.kind, NodeKind::Component { .. }));
    let copy = layer(doc, "Header copy", |_| true);
    for holder in [header.id, copy.id] {
        let back = doc.node(holder).unwrap().children[0];
        assert_eq!(doc.node(back).and_then(main_of), Some(button), "{}", doc.node(holder).unwrap().name);
        assert_eq!(shown_text(doc, back), "Back");
    }

    let lost = layer(doc, "Lost", |_| true);
    assert!(matches!(lost.kind, NodeKind::Frame) && lost.plugin_data.contains_key(FIGMA_MAIN_KEY), "no library has it");

    // Running it again links nothing and adds no undo step: one undo puts the frames back.
    assert_eq!(ex(&mut s, "library.relink", json!({}))["linked"], json!(0));
    ex(&mut s, "edit.undo", json!({}));
    let go = layer(s.doc().unwrap(), "Go", |_| true);
    assert!(matches!(go.kind, NodeKind::Frame) && go.plugin_data.contains_key(FIGMA_MAIN_KEY));
}

#[test]
fn relinking_a_changed_button_updates_existing_header_copies_in_one_edit() {
    let kit = published_kit("nested-drift", json!({}));
    for change in ["added", "removed", "renamed"] {
        let mut v = screen();
        for index in [2, 3] {
            let layers = &mut v["document"]["children"][0]["children"][index]["children"][0]["children"];
            match change {
                "added" => *layers = json!([]),
                "removed" => {
                    let id = if index == 2 { "7:9" } else { "I8:1;7:9" };
                    layers.as_array_mut().unwrap().push(json!({"type": "RECTANGLE", "name": "Retired", "id": id}));
                }
                _ => layers[0]["name"] = json!("Old caption"),
            }
        }
        let mut s = Session::new();
        open(&mut s, &v, "screen.json");
        ex(&mut s, "library.add", json!({"path": kit}));
        let copy = layer(s.doc().unwrap(), "Header copy", |_| true).id;
        let before = s.doc().unwrap().subtree(copy);
        let out = ex(&mut s, "library.relink", json!({}));
        assert_eq!(out["unlinked"], json!(1), "{change}: {out}");
        let check = |s: &Session| {
            healthy(s);
            let doc = s.doc().unwrap();
            let button = main_of(layer(doc, "Go", |_| true)).unwrap();
            assert!(doc.is_remote(button));
            let header = layer(doc, "Header", |_| true).id;
            assert_eq!(doc.node(copy).and_then(main_of), Some(header));
            for holder in [header, copy] {
                let back = doc.node(doc.node(holder).unwrap().children[0]).unwrap();
                assert_eq!(main_of(back), Some(button));
                assert_eq!(back.children.len(), 1);
                assert_eq!(doc.node(back.children[0]).unwrap().name, "Label");
                assert_eq!(shown_text(doc, back.id), "Back");
            }
        };
        check(&s);
        ex(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc().unwrap().subtree(copy), before);
        ex(&mut s, "edit.redo", json!({}));
        check(&s);
    }
}

#[test]
fn a_component_the_library_holds_only_as_a_dependency_is_not_linked() {
    // The Button is left out of the publish, so it is in the snapshot only because the Card uses it.
    let kit = published_kit("card-only", json!({"exclude": ["Button"]}));
    let mut s = Session::new();
    open(&mut s, &screen(), "screen.json");
    ex(&mut s, "library.add", json!({"path": kit}));
    ex(&mut s, "library.relink", json!({}));
    healthy(&s);
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true);
    assert!(matches!(go.kind, NodeKind::Frame) && go.plugin_data.contains_key(FIGMA_MAIN_KEY), "the library doesn't offer the Button");
    assert!(main_of(layer(doc, "Promo", |_| true)).is_some_and(|c| doc.is_remote(c)), "it offers the Card");
}

#[test]
fn a_label_edited_after_the_import_keeps_the_edit() {
    let kit = published_kit("edited", json!({}));
    let mut s = Session::new();
    open(&mut s, &screen(), "screen.json");
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true).id;
    let label = doc.subtree(go).into_iter().find(|i| matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Text(_)))).unwrap();
    ex(&mut s, "text.set", json!({"id": label, "characters": "Submit"}));
    ex(&mut s, "library.add", json!({"path": kit}));
    ex(&mut s, "library.relink", json!({}));
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true);
    let NodeKind::Instance { props, .. } = &go.kind else { panic!("{:?}", go.kind) };
    assert_eq!(props.get("Label"), Some(&json!("Submit")), "the edit wins over the value kept at import");
    assert_eq!(shown_text(doc, go.id), "Submit");
}

#[test]
fn a_label_edited_after_an_import_that_kept_no_values_keeps_the_edit() {
    let kit = published_kit("edited-bare", json!({}));
    let mut bare = screen();
    bare["document"]["children"][0]["children"][0].as_object_mut().unwrap().remove("componentProperties");
    let mut s = Session::new();
    open(&mut s, &bare, "screen.json");
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true);
    assert!(!go.plugin_data.contains_key(FIGMA_MAIN_PROPS), "the import kept no values");
    let label = doc.subtree(go.id).into_iter().find(|i| matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Text(_)))).unwrap();
    ex(&mut s, "text.set", json!({"id": label, "characters": "Submit"}));
    ex(&mut s, "library.add", json!({"path": kit}));
    ex(&mut s, "library.relink", json!({}));
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true);
    let NodeKind::Instance { props, .. } = &go.kind else { panic!("{:?}", go.kind) };
    assert_eq!(props.get("Label"), Some(&json!("Submit")), "the edit wins over the main's default");
    assert_eq!(shown_text(doc, go.id), "Submit");
}

#[test]
fn a_label_renamed_and_edited_after_the_import_keeps_the_edit() {
    let kit = published_kit("renamed", json!({}));
    let mut s = Session::new();
    open(&mut s, &screen(), "screen.json");
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true).id;
    let label = doc.subtree(go).into_iter().find(|i| matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Text(_)))).unwrap();
    ex(&mut s, "object.rename", json!({"ids": [label], "name": "Caption"}));
    ex(&mut s, "text.set", json!({"id": label, "characters": "Submit"}));
    ex(&mut s, "library.add", json!({"path": kit}));
    ex(&mut s, "library.relink", json!({}));
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true);
    let NodeKind::Instance { props, .. } = &go.kind else { panic!("{:?}", go.kind) };
    assert_eq!(props.get("Label"), Some(&json!("Submit")), "the renamed layer's edit wins over the value kept at import");
    assert_eq!(shown_text(doc, go.id), "Submit");
}

#[test]
fn a_label_hidden_after_the_import_stays_hidden() {
    let kit = published_kit("hidden", json!({}));
    let mut s = Session::new();
    open(&mut s, &screen(), "screen.json");
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true).id;
    let label = doc.subtree(go).into_iter().find(|i| matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Text(_)))).unwrap();
    assert!(!doc.node(label).unwrap().prop_refs.contains_key("visible"), "the screen's label is found by its place, not a binding");
    ex(&mut s, "object.toggleVisible", json!({"ids": [label], "visible": false}));
    ex(&mut s, "library.add", json!({"path": kit}));
    ex(&mut s, "library.relink", json!({}));
    let doc = s.doc().unwrap();
    let go = layer(doc, "Go", |_| true);
    let NodeKind::Instance { props, .. } = &go.kind else { panic!("{:?}", go.kind) };
    assert_eq!(props.get("Shown"), Some(&json!(false)), "the hidden label wins over the main's default");
    let text = doc.subtree(go.id).into_iter().filter_map(|i| doc.node(i)).find(|n| matches!(n.kind, NodeKind::Text(_))).unwrap();
    assert!(!text.visible);
}

#[test]
fn relinking_uses_the_library_layer_id_when_a_label_and_swapped_icon_were_renamed() {
    let dir = std::env::temp_dir().join(format!("figcraft-relink-renamed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let library = dir.join("kit.figcraft");
    let screen = dir.join("screen.figcraft");
    let mut kit = Session::new();
    let kit_json = rest(
        "Kit",
        json!([
            {"type": "COMPONENT", "id": "1:1", "name": "Dot"},
            {"type": "COMPONENT", "id": "1:2", "name": "Star"},
            {"type": "COMPONENT", "id": "2:1", "name": "Button", "children": [
                {"type": "INSTANCE", "id": "2:2", "name": "Icon", "componentId": "1:1"},
                {"type": "TEXT", "id": "2:3", "name": "Label", "characters": "Button"},
                {"type": "TEXT", "id": "2:4", "name": "Hint", "characters": "Hint"}
            ]}
        ]),
        json!({"1:1": {"key": "dot"}, "1:2": {"key": "star"}, "2:1": {"key": "button"}}),
    );
    open(&mut kit, &kit_json, "kit.json");
    ex(&mut kit, "library.publish", json!({}));
    ex(&mut kit, "file.saveAs", json!({"path": library}));
    let screen_json = rest(
        "Screen",
        json!([{"type": "INSTANCE", "id": "5:1", "componentId": "40:1", "name": "Action", "children": [
            {"type": "TEXT", "id": "I5:1;2:4", "name": "Extra", "characters": "Irreversible"},
            {"type": "INSTANCE", "id": "I5:1;2:2", "name": "Star", "componentId": "40:2"},
            {"type": "TEXT", "id": "I5:1;2:3", "name": "Delete", "characters": "Delete"}
        ]}]),
        json!({"40:1": {"key": "button", "remote": true}, "40:2": {"key": "star", "remote": true}}),
    );
    let mut imported = Session::new();
    open(&mut imported, &screen_json, "screen.json");
    ex(&mut imported, "file.saveAs", json!({"path": screen}));
    let mut s = Session::new();
    ex(&mut s, "file.open", json!({"path": screen}));
    ex(&mut s, "library.add", json!({"path": library}));
    let out = ex(&mut s, "library.relink", json!({}));
    assert_eq!(out["linked"], 2, "{out}");
    let doc = s.doc().unwrap();
    let action = layer(doc, "Action", |n| main_of(n).is_some());
    let children: Vec<_> = action.children.iter().filter_map(|i| doc.node(*i)).collect();
    let text: Vec<_> = children.iter().filter_map(|n| Some(n.kind.text()?.characters.as_str())).collect();
    assert_eq!(text, ["Delete", "Irreversible"], "the library's order with the screen's edits");
    let icon = children.iter().find_map(|n| main_of(n)).unwrap();
    assert_eq!(doc.node(icon).unwrap().name, "Star");
    healthy(&s);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn relinking_a_button_whose_library_label_was_renamed_takes_the_library_name() {
    let kit = published_kit("renamed-label", json!({}));
    let mut v = screen();
    // The Header main's Back button: its label carries the name the library had at export.
    v["document"]["children"][0]["children"][2]["children"][0]["children"][0]["name"] = json!("Old caption");
    let mut s = Session::new();
    open(&mut s, &v, "screen.json");
    ex(&mut s, "library.add", json!({"path": kit}));
    ex(&mut s, "library.relink", json!({}));
    let doc = s.doc().unwrap();
    let header = layer(doc, "Header", |n| matches!(n.kind, NodeKind::Component { .. })).id;
    let back = doc.node(doc.node(header).unwrap().children[0]).unwrap();
    assert!(main_of(back).is_some_and(|c| doc.is_remote(c)), "Back links to the library's Button");
    let label = doc.node(back.children[0]).unwrap();
    assert_eq!(
        label.name,
        "Label",
        "overrides {:?}, source {:?}, library layer {:?}",
        label.overrides,
        label.source,
        label.plugin_data.get(FIGMA_LIBRARY_LAYER)
    );
}

#[test]
fn replacing_a_missing_component_keeps_placement_and_recovers_properties() {
    let mut s = Session::new();
    open(&mut s, &kit(), "Kit.json");
    let button = layer(s.doc().unwrap(), "Button", |n| matches!(n.kind, NodeKind::Component { .. })).id;
    let frame = NodeId(ex(&mut s, "frame.create", json!({"x": 180, "y": 45, "width": 130, "height": 55}))["id"].as_u64().unwrap());
    let swap = json!({"ids":[frame],"component":button});
    assert!(s.execute("instance.swap", &swap).is_err());
    let n = s.doc_mut().unwrap().get_mut(frame).unwrap();
    let bounds = (n.transform, n.width, n.height);
    n.plugin_data.insert(figcraft_format::rest::MISSING_COMPONENT.into(), "true".into());
    n.plugin_data.insert(FIGMA_MAIN_PROPS.into(), json!({"Label#5:6":"Continue", "Shown":false}).to_string());
    ex(&mut s, "instance.swap", swap.clone());
    let doc = s.doc().unwrap();
    let restored = doc.get(frame).unwrap();
    assert_eq!(main_of(restored), Some(button));
    assert_eq!((restored.transform, restored.width, restored.height), bounds);
    assert_eq!(shown_text(doc, frame), "Continue");
    assert!(!doc.get(restored.children[0]).unwrap().visible);
    assert!(!restored.plugin_data.contains_key(figcraft_format::rest::MISSING_COMPONENT));
    healthy(&s);
    ex(&mut s, "edit.undo", json!({}));
    let original = s.doc().unwrap().get(frame).unwrap();
    assert!(matches!(original.kind, NodeKind::Frame) && original.children.is_empty());
    assert!(original.plugin_data.contains_key(FIGMA_MAIN_PROPS));
    ex(&mut s, "text.create", json!({"parent":frame,"text":"Keep me","x":0,"y":0}));
    assert!(s.execute("instance.swap", &swap).is_err());
    assert_eq!(shown_text(s.doc().unwrap(), frame), "Keep me");
}
