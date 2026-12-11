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

#[test]
fn a_run_at_its_named_instance_under_a_text_with_axis_values_says_so() {
    let mut text = TextData::new("Hi there");
    text.style.variations.insert("wght".into(), 330.0);
    let mut plain = text.style.clone();
    plain.variations.clear();
    text.runs = vec![StyleRun { start: 3, end: 8, style: plain }];
    let mut doc = Document::new("Reset");
    doc.create(doc.first_page().unwrap(), NodeKind::Text(text.into()), "Label", 0.0, 0.0, 100.0, 30.0).unwrap();
    let (layer, _) = exported_layer(&doc, "Label");
    let rows = layer["textData"]["styleOverrideTable"].as_array().unwrap();
    assert_eq!(rows[0]["fontVariations"], json!([]), "an empty list, not a missing one the text's would fill");
}

#[test]
fn an_instance_that_clears_its_mains_axis_values_overrides_them_with_none() {
    let mut doc = Document::new("Instance reset");
    let page = doc.first_page().unwrap();
    let component = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new(), docs_url: String::new() };
    let main = doc.create(page, component, "Card", 0.0, 0.0, 200.0, 40.0).unwrap();
    let mut text = TextData::new("Title");
    text.style.variations.insert("wght".into(), 330.0);
    let main_text = doc.create(main, NodeKind::Text(text.clone().into()), "Title", 0.0, 0.0, 200.0, 30.0).unwrap();
    let inst = doc.create(page, NodeKind::Instance { component: main, props: Default::default() }, "Card copy", 0.0, 100.0, 200.0, 40.0).unwrap();
    text.style.variations.clear();
    let copy = doc.create(inst, NodeKind::Text(text.into()), "Title", 0.0, 0.0, 200.0, 30.0).unwrap();
    doc.node_mut(copy).unwrap().source = Some(main_text);
    doc.node_mut(copy).unwrap().overrides.insert("textStyle".into());
    let (layer, _) = exported_layer(&doc, "Card copy");
    let overrides = layer["symbolData"]["symbolOverrides"].as_array().cloned().unwrap_or_default();
    assert!(overrides.iter().any(|o| o["fontVariations"] == json!([])), "the cleared axis values are an override: {overrides:?}");
}

#[test]
fn an_axis_with_an_unwritable_tag_is_left_out_with_a_warning() {
    let mut text = TextData::new("x");
    text.style.variations.insert("wght".into(), 330.0);
    text.style.variations.insert("w\u{7f}ht".into(), 5.0);
    let mut doc = Document::new("Bad tag");
    doc.create(doc.first_page().unwrap(), NodeKind::Text(text.into()), "Label", 0.0, 0.0, 100.0, 30.0).unwrap();
    let (layer, warnings) = exported_layer(&doc, "Label");
    assert_eq!(layer["fontVariations"].as_array().map(Vec::len), Some(1));
    assert!(warnings.iter().any(|w| w.contains("variable font axes")), "{warnings:?}");
}
