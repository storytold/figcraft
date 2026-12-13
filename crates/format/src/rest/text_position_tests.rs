//! REST import of superscript and subscript: the `SUPS` / `SUBS` toggles in `opentypeFlags` set
//! where the characters of the base style and of each override sit (#2338). Fixtures are
//! synthetic, written by hand from the published schema.

use figcraft_doc::{NodeKind, TextData, TextPosition};
use serde_json::{Value, json};

use super::{import, no_images};

fn imported(characters: &str, style: Value, overrides: Value, table: Value) -> TextData {
    let file = json!({"name": "Fixture", "schemaVersion": 0, "document": {"id": "0:0", "name": "Document", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page", "type": "CANVAS", "children": [
            {"id": "1", "name": "T", "type": "TEXT", "relativeTransform": [[1, 0, 0], [0, 1, 0]], "size": {"x": 200, "y": 20},
             "characters": characters, "style": style, "characterStyleOverrides": overrides, "styleOverrideTable": table}
        ]}
    ]}});
    let (doc, warnings) = import(&file, &no_images).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    match doc.nodes().find(|n| n.name == "T").map(|n| &n.kind) {
        Some(NodeKind::Text(td)) => TextData::clone(td),
        other => panic!("{other:?}"),
    }
}

fn positions(td: &TextData) -> Vec<TextPosition> {
    (0..td.char_count()).map(|i| td.position_of(td.style_at(i))).collect()
}

#[test]
fn an_override_raises_or_lowers_only_its_characters() {
    // "$9(1) H2O": the "(1)" is superscript, the "2" subscript, the rest on the line.
    let td = imported(
        "$9(1) H2O",
        json!({"fontSize": 16, "opentypeFlags": {"LIGA": 0}}),
        json!([0, 0, 1, 1, 1, 0, 0, 2, 0]),
        json!({"1": {"opentypeFlags": {"SUPS": 1}}, "2": {"opentypeFlags": {"SUBS": 1}}}),
    );
    let (none, sup, sub) = (TextPosition::None, TextPosition::Superscript, TextPosition::Subscript);
    assert_eq!(positions(&td), [none, none, sup, sup, sup, none, none, sub, none]);
    assert_eq!(td.features.get("liga"), Some(&false), "other features stay the layer's");
}

#[test]
fn an_override_can_put_characters_of_a_raised_layer_back_on_the_line() {
    let td = imported(
        "abcd",
        json!({"opentypeFlags": {"SUPS": 1}}),
        json!([0, 1, 2, 3]),
        // Turned off; switched to subscript; an override that changes something else.
        json!({"1": {"opentypeFlags": {"SUPS": 0}}, "2": {"opentypeFlags": {"SUPS": 0, "SUBS": 1}}, "3": {"fontSize": 20}}),
    );
    let (none, sup, sub) = (TextPosition::None, TextPosition::Superscript, TextPosition::Subscript);
    assert_eq!(positions(&td), [sup, none, sub, sup]);
    assert!(!td.features.contains_key("sups") && !td.features.contains_key("subs"), "the position lives on the characters: {:?}", td.features);
}
