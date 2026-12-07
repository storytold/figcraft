//! A text's variable font axis values go into a `.fig` export as the design file keeps them:
//! `fontVariations` on the text and on each run's style override, each axis's OpenType tag packed
//! big-endian, its name and its value (a Figma file stores `wght` as 2003265652, `slnt` as
//! 1936486004).

use figcraft_doc::{Document, NodeKind, StyleRun, TextData};
use serde_json::{Value, json};

use super::export;

fn exported_layer(doc: &Document, name: &str) -> (Value, Vec<String>) {
    let (bytes, warnings) = export(doc, None).unwrap();
    let archive = super::Archive::open(&bytes).unwrap();
    let (schema, body) = super::decode_canvas(&archive.canvas).unwrap();
    let message = schema.decode_message(schema.find("Message").unwrap(), &body).unwrap();
    let value = super::debug_json(&message);
    let layer = value["nodeChanges"].as_array().unwrap().iter().find(|n| n["name"] == name).unwrap().clone();
    (layer, warnings)
}

#[test]
fn a_texts_axis_values_are_written_by_tag_on_the_text_and_its_runs() {
    let mut text = TextData::new("Hi there");
    text.style.font_family = "Inter".into();
    text.style.variations.insert("wght".into(), 330.0);
    text.style.variations.insert("slnt".into(), -5.0);
    text.style.variations.insert("GRAD".into(), 50.0);
    let mut bold = text.style.clone();
    bold.variations.insert("wght".into(), 650.0);
    text.runs = vec![StyleRun { start: 3, end: 8, style: bold }];
    let mut doc = Document::new("Axes");
    doc.create(doc.first_page().unwrap(), NodeKind::Text(text.into()), "Label", 0.0, 0.0, 100.0, 30.0).unwrap();
    let (layer, warnings) = exported_layer(&doc, "Label");
    assert!(warnings.is_empty(), "axis values are written: {warnings:?}");
    assert_eq!(
        layer["fontVariations"],
        json!([
            {"axisTag": 1_196_572_996, "axisName": "GRAD", "value": 50.0},
            {"axisTag": 1_936_486_004, "axisName": "Slant", "value": -5.0},
            {"axisTag": 2_003_265_652, "axisName": "Weight", "value": 330.0},
        ])
    );
    let rows = layer["textData"]["styleOverrideTable"].as_array().unwrap();
    let wght = rows[0]["fontVariations"].as_array().unwrap().iter().find(|a| a["axisName"] == "Weight").unwrap().clone();
    assert_eq!(wght["value"], 650.0);
}

#[test]
fn a_text_without_axis_values_writes_none() {
    let mut doc = Document::new("No axes");
    doc.create(doc.first_page().unwrap(), NodeKind::Text(TextData::new("x").into()), "Plain", 0.0, 0.0, 100.0, 30.0).unwrap();
    let (layer, _) = exported_layer(&doc, "Plain");
    assert!(layer.get("fontVariations").is_none(), "{layer}");
}
