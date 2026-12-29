//! Library keys on a REST import (#2442): mains keep the key the response gives them, and an
//! instance of a component the file doesn't hold keeps that component's key and its property
//! values. Fixtures are synthetic, written by hand from the published schema.

use super::*;
use figcraft_doc::{FIGMA_MAIN_KEY, FIGMA_MAIN_PROPS};
use serde_json::json;

fn at(x: f64, y: f64) -> Value {
    json!([[1, 0, x], [0, 1, y]])
}

fn file(layers: Value, components: Value, sets: Value) -> Value {
    json!({"name": "Fixture", "document": {"id": "0:0", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page", "type": "CANVAS", "children": layers}
    ]}, "components": components, "componentSets": sets})
}

fn named<'a>(doc: &'a Document, name: &str) -> &'a Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

#[test]
fn mains_keep_their_library_key() {
    let long = "k".repeat(MAX_KEY + 1);
    let v = file(
        json!([
            {"id": "1:1", "name": "Button", "type": "COMPONENT_SET", "relativeTransform": at(0.0, 0.0), "size": {"x": 100, "y": 50}, "children": [
                {"id": "1:2", "name": "State=Default", "type": "COMPONENT", "relativeTransform": at(0.0, 0.0), "size": {"x": 80, "y": 40}}
            ]},
            {"id": "2:1", "name": "Unkeyed", "type": "COMPONENT", "relativeTransform": at(200.0, 0.0), "size": {"x": 10, "y": 10}},
            {"id": "3:1", "name": "Too long", "type": "COMPONENT", "relativeTransform": at(300.0, 0.0), "size": {"x": 10, "y": 10}}
        ]),
        json!({"1:2": {"key": "variant-key"}, "3:1": {"key": long}}),
        json!({"1:1": {"key": "set-key"}}),
    );
    let (doc, _) = import(&v, &no_images).unwrap();
    let key = |name: &str| named(&doc, name).plugin_data.get("fig.key").cloned();
    assert_eq!(key("Button").as_deref(), Some("set-key"));
    assert_eq!(key("State=Default").as_deref(), Some("variant-key"));
    assert_eq!(key("Unkeyed"), None);
    assert_eq!(key("Too long"), None, "an oversized key is not kept");
}

#[test]
fn an_instance_of_a_library_component_keeps_its_key_and_values() {
    let v = file(
        json!([
            {"id": "5:1", "name": "Save", "type": "INSTANCE", "componentId": "9:1", "relativeTransform": at(0.0, 0.0), "size": {"x": 80, "y": 40},
             "componentProperties": {"Label#1:9": {"type": "TEXT", "value": "Save"}, "Icon#2:0": {"type": "BOOLEAN", "value": false},
                                     "State": {"type": "VARIANT", "value": "Default"}, "Glyph#3:0": {"type": "INSTANCE_SWAP", "value": "7:1"}}},
            {"id": "7:1", "name": "Star", "type": "COMPONENT", "relativeTransform": at(200.0, 0.0), "size": {"x": 24, "y": 24}},
            {"id": "6:1", "name": "Elsewhere", "type": "INSTANCE", "componentId": "9:2", "relativeTransform": at(0.0, 100.0), "size": {"x": 10, "y": 10}}
        ]),
        json!({"9:1": {"key": "button-key", "remote": true}}),
        json!({}),
    );
    let (doc, warnings) = import(&v, &no_images).unwrap();
    let save = named(&doc, "Save");
    assert!(matches!(save.kind, NodeKind::Frame));
    assert_eq!(save.plugin_data.get(FIGMA_MAIN_KEY).map(String::as_str), Some("button-key"));
    let props: Value = serde_json::from_str(&save.plugin_data[FIGMA_MAIN_PROPS]).unwrap();
    assert_eq!(
        props,
        json!({"Label#1:9": "Save", "Icon#2:0": false}),
        "variant values come with the key, and a swap value names a layer only this file has"
    );
    let other = named(&doc, "Elsewhere");
    assert!(other.plugin_data.is_empty(), "a component without a key leaves nothing: {:?}", other.plugin_data);
    assert!(warnings.iter().any(|w| w.contains("aren't in the file")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("keep their component's key")), "{warnings:?}");
}

#[test]
fn only_numeric_layer_ids_under_their_own_keyed_instance_are_kept() {
    let v = file(
        json!([
            {"id": "5:1", "name": "Outer", "type": "INSTANCE", "componentId": "9:1", "children": [
                {"id": "I5:1;2:2", "name": "Icon", "type": "INSTANCE", "componentId": "9:2", "children": [
                    {"id": "I5:1;2:2;1:3", "name": "Shape", "type": "RECTANGLE"},
                    {"id": "I5:1;1:4", "name": "Wrong owner", "type": "RECTANGLE"}
                ]},
                {"id": "I5:1;bad", "name": "Invalid", "type": "TEXT"},
                {"id": format!("I5:1;1:{}", "9".repeat(90)), "name": "Too long", "type": "TEXT"}
            ]},
            {"id": "I5:1;2:7", "name": "Outside", "type": "TEXT"}
        ]),
        json!({"9:1": {"key": "outer"}, "9:2": {"key": "icon"}}),
        json!({}),
    );
    let (doc, _) = import(&v, &no_images).unwrap();
    let local = |name| named(&doc, name).plugin_data.get(figcraft_doc::FIGMA_LIBRARY_LAYER).map(String::as_str);
    assert_eq!(local("Icon"), Some("2:2"));
    assert_eq!(local("Shape"), Some("1:3"));
    for name in ["Wrong owner", "Invalid", "Too long", "Outside"] {
        assert_eq!(local(name), None, "{name}");
    }
}
