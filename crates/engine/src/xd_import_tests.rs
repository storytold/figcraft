//! `.xd` files through the file commands. The importer's own tests (fixtures built in code) are in
//! `figcraft_format::xd`.

use std::io::Write;

use base64::Engine;
use serde_json::{Value, json};

use figcraft_doc::NodeKind;
use figcraft_doc::geom::Point;

use crate::Session;

/// A minimal `.xd` zip: one artboard "Board" at (100, 50), 400 × 300, holding `layers` (in
/// document coordinates).
fn xd(layers: Value) -> Vec<u8> {
    let manifest = json!({"children": [{"path": "artwork", "children": [
        {"path": "artboard-a", "name": "Board", "uxdesign#bounds": {"x": 100, "y": 50, "width": 400, "height": 300}}
    ]}]});
    let board = json!({"children": [{"type": "artboard", "artboard": {"children": layers}}]});
    let mut out = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let o = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            ("mimetype", "application/vnd.adobe.sparkler.project+dcxucf".to_string()),
            ("manifest", manifest.to_string()),
            ("artwork/artboard-a/graphics/graphicContent.agc", board.to_string()),
        ] {
            z.start_file(name, o).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    out
}

/// Centred point text anchored at document (300, 200): 200, 150 inside the board.
fn centred_text() -> Value {
    json!({"type": "text", "name": "Label", "transform": {"a": 1, "b": 0, "c": 0, "d": 1, "tx": 300, "ty": 200},
        "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}}},
                  "font": {"family": "Sans", "style": "Regular", "size": 24}, "textAttributes": {"paragraphAlign": "center"}},
        "text": {"frame": {"type": "positioned"}, "paragraphs": [{"lines": [[{"x": -10, "y": 0, "from": 0, "to": 13}]]}], "rawText": "Hello, world!"}})
}

fn open(s: &mut Session, bytes: &[u8]) -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    s.execute("file.open", &json!({"data": data, "name": "design.xd"})).unwrap()
}

#[test]
fn xd_files_open_with_point_text_on_its_anchor() {
    let mut s = Session::new();
    let r = open(&mut s, &xd(json!([centred_text()])));
    assert_eq!(r["summary"]["pages"], 1, "{r}");
    let doc = s.doc().unwrap();
    let board = doc.nodes().find(|n| n.name == "Board").unwrap();
    assert!(board.kind.is_frame_like());
    let label = doc.nodes().find(|n| n.name == "Label").unwrap();
    let NodeKind::Text(t) = &label.kind else { panic!("not text") };
    assert_eq!(t.characters, "Hello, world!");
    let at = doc.world_transform(label.id) * Point::ORIGIN;
    let anchor = doc.world_transform(board.id) * Point::new(200.0, 150.0);
    assert!((at.x + label.width / 2.0 - anchor.x).abs() < 1e-6, "centred on the anchor: {at:?} width {}", label.width);
    if let Some(line) = figcraft_text::layout_cached(t, None, None).lines.first() {
        assert!((at.y + line.baseline - anchor.y).abs() < 1e-6, "first baseline on the anchor: {at:?} + {}", line.baseline);
    }
}

#[test]
fn xd_import_appends_its_page_and_damaged_files_fail_cleanly() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let before = s.doc().unwrap().pages.len();
    let data = base64::engine::general_purpose::STANDARD.encode(xd(json!([centred_text()])));
    let r = s.execute("file.import", &json!({"data": data, "name": "more.xd"})).unwrap();
    assert!(r["summary"]["layers"].as_u64().unwrap() >= 2, "{r}");
    assert_eq!(s.doc().unwrap().pages.len(), before + 1);
    let mut broken = xd(json!([]));
    broken.truncate(broken.len() / 2);
    let data = base64::engine::general_purpose::STANDARD.encode(broken);
    assert!(s.execute("file.open", &json!({"data": data, "name": "broken.xd"})).is_err());
}

/// Opens every `.xd` file in `FIGCRAFT_XD_SAMPLES` (a local folder; skipped when unset).
#[test]
fn local_xd_samples_open() {
    let Ok(dir) = std::env::var("FIGCRAFT_XD_SAMPLES") else { return };
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "xd")).collect();
    assert!(!files.is_empty(), "no .xd files in {dir}");
    for path in files {
        let mut s = Session::new();
        let r = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        println!("{}: {} warnings {}", path.display(), r["summary"], r["warnings"]);
        assert!(r["summary"]["layers"].as_u64().unwrap() > 0);
    }
}

/// A component's main and a use whose label says something else (the override the file records).
fn component_file() -> Vec<u8> {
    let bg = json!({"type": "shape", "name": "Bg", "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 255}}}},
        "shape": {"type": "rect", "x": 0, "y": 0, "width": 80, "height": 40}});
    let label = |s: &str| {
        json!({"type": "text", "name": "Label", "transform": {"a": 1, "b": 0, "c": 0, "d": 1, "tx": 10, "ty": 10},
            "style": {"font": {"family": "Sans", "style": "Regular", "size": 14}},
            "text": {"frame": {"type": "area", "width": 60, "height": 20}, "rawText": s}})
    };
    let at = |x: f64| json!({"a": 1, "b": 0, "c": 0, "d": 1, "tx": x, "ty": 100});
    let main = json!({"type": "syncRef", "name": "Button", "syncSourceGuid": "B1", "transform": at(120.0),
        "meta": {"ux": {"symbolId": "B1", "isMaster": true}}, "group": {"children": [bg.clone(), label("Go")]}});
    let other = json!({"type": "syncRef", "name": "Buy", "syncSourceGuid": "B1", "transform": at(300.0),
        "meta": {"ux": {"symbolId": "B1"}}, "group": {"children": [bg.clone(), label("Buy now")]}});
    let mut bytes = xd(json!([main, other]));
    // The definition, in the shared resources.
    let def = json!({"resources": {"meta": {"ux": {"symbols": [{"type": "syncRef", "name": "Button", "meta": {"ux": {"symbolId": "B1"}},
        "group": {"children": [bg, label("Go")]}}]}}}});
    let mut z = zip::ZipWriter::new_append(std::io::Cursor::new(&mut bytes)).unwrap();
    z.start_file("resources/graphics/graphicContent.agc", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(def.to_string().as_bytes()).unwrap();
    z.finish().unwrap();
    bytes
}

#[test]
fn xd_component_uses_open_linked_to_their_main_with_their_overrides() {
    let mut s = Session::new();
    open(&mut s, &component_file());
    let doc = s.doc().unwrap();
    let inst = doc.nodes().find(|n| n.name == "Buy").unwrap();
    let NodeKind::Instance { component, .. } = inst.kind else { panic!("not an instance: {:?}", inst.kind) };
    let in_inst = |name: &str| doc.subtree(inst.id).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == name).unwrap();
    let in_main = |name: &str| doc.subtree(component).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == name).unwrap();
    for name in ["Bg", "Label"] {
        assert_eq!(in_inst(name).source, Some(in_main(name).id), "{name} mirrors the main's layer");
    }
    assert!(in_inst("Bg").overrides.is_empty(), "{:?}", in_inst("Bg").overrides);
    assert!(!in_inst("Label").overrides.is_empty(), "the other label is an override");
    // An edit to the main reaches the use, and its own label stays.
    let (bg, main_label) = (in_main("Bg").id, in_main("Label").id);
    s.execute("node.set", &json!({"ids": [bg, main_label], "props": {"opacity": 0.5}})).unwrap();
    let doc = s.doc().unwrap();
    let inst = doc.nodes().find(|n| n.name == "Buy").unwrap();
    let in_inst = |name: &str| doc.subtree(inst.id).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == name).unwrap();
    assert!((in_inst("Bg").opacity - 0.5).abs() < 1e-6, "the main's change reaches its instance");
    let NodeKind::Text(t) = &in_inst("Label").kind else { panic!("not text") };
    assert_eq!(t.characters, "Buy now");
}
