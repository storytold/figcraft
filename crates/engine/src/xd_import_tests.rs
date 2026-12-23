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

/// A component's main (whose label differs from the stored definition's), a use whose label says
/// something else (the override the file records) and a use without layers of its own.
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
        "meta": {"ux": {"symbolId": "B1", "isMaster": true}}, "group": {"children": [bg.clone(), label("Go!")]}});
    let other = json!({"type": "syncRef", "name": "Buy", "syncSourceGuid": "B1", "transform": at(300.0),
        "meta": {"ux": {"symbolId": "B1"}}, "group": {"children": [bg.clone(), label("Buy now")]}});
    let bare = json!({"type": "syncRef", "name": "Bare", "syncSourceGuid": "B1", "transform": at(500.0), "meta": {"ux": {"symbolId": "B1"}}});
    let mut bytes = xd(json!([main, other, bare]));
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
    // The use without layers shows the main's, with nothing of its own.
    let bare = doc.nodes().find(|n| n.name == "Bare").unwrap();
    assert!(matches!(bare.kind, NodeKind::Instance { component: c, .. } if c == component), "{:?}", bare.kind);
    for id in doc.subtree(bare.id).into_iter().skip(1) {
        let n = doc.node(id).unwrap();
        assert!(n.source.is_some() && n.overrides.is_empty(), "{}: {:?}", n.name, n.overrides);
    }
    // An edit to the main reaches the uses, and the one's own label stays.
    let (bg, main_label) = (in_main("Bg").id, in_main("Label").id);
    s.execute("node.set", &json!({"ids": [bg, main_label], "props": {"opacity": 0.5}})).unwrap();
    let doc = s.doc().unwrap();
    let layer = |inst: &str, name: &str| {
        let inst = doc.nodes().find(|n| n.name == inst).unwrap();
        doc.subtree(inst.id).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == name).unwrap()
    };
    assert!((layer("Buy", "Bg").opacity - 0.5).abs() < 1e-6, "the main's change reaches its instance");
    let NodeKind::Text(t) = &layer("Buy", "Label").kind else { panic!("not text") };
    assert_eq!(t.characters, "Buy now");
    for name in ["Bg", "Label"] {
        assert!((layer("Bare", name).opacity - 0.5).abs() < 1e-6, "{name} follows the main");
    }
    let NodeKind::Text(t) = &layer("Bare", "Label").kind else { panic!("not text") };
    assert_eq!(t.characters, "Go!", "the main's label, not the stored definition's");
}

#[test]
fn a_resized_or_moved_layer_of_an_xd_component_use_keeps_its_geometry_when_the_main_changes() {
    let rect = |name: &str, x: f64, w: f64| {
        json!({"type": "shape", "name": name, "transform": {"a": 1, "b": 0, "c": 0, "d": 1, "tx": x, "ty": 0},
            "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}}}},
            "shape": {"type": "rect", "x": 0, "y": 0, "width": w, "height": 10}})
    };
    let at = |x: f64| json!({"a": 1, "b": 0, "c": 0, "d": 1, "tx": x, "ty": 100});
    // The use's dot is wider and its mark sits further right than the main's.
    let layers = |dot: f64, mark: f64| json!([rect("Bg", 0.0, 80.0), rect("Dot", 5.0, dot), rect("Mark", mark, 4.0)]);
    let main = json!({"type": "syncRef", "name": "Chip", "syncSourceGuid": "C1", "transform": at(120.0),
        "meta": {"ux": {"symbolId": "C1", "isMaster": true}}, "group": {"children": layers(10.0, 30.0)}});
    let wide = json!({"type": "syncRef", "name": "Wide", "syncSourceGuid": "C1", "transform": at(300.0),
        "meta": {"ux": {"symbolId": "C1"}}, "group": {"children": layers(20.0, 50.0)}});
    let mut s = Session::new();
    open(&mut s, &xd(json!([main, wide])));
    let layer = |s: &Session, root: &str, name: &str| {
        let doc = s.doc().unwrap();
        let root = doc.nodes().find(|n| n.name == root).unwrap();
        let d = doc.subtree(root.id).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == name).unwrap();
        (d.id, d.width, d.transform.translation().x)
    };
    let (main_dot, before, _) = layer(&s, "Chip", "Dot");
    let (main_mark, _, main_x) = layer(&s, "Chip", "Mark");
    let ((_, wide_dot, _), (_, _, wide_x)) = (layer(&s, "Wide", "Dot"), layer(&s, "Wide", "Mark"));
    assert!(wide_dot > before && wide_x > main_x, "the use's dot is the wider one, its mark further right");
    s.execute("node.set", &json!({"ids": [main_dot], "props": {"width": 30}})).unwrap();
    s.execute("node.set", &json!({"ids": [main_mark], "props": {"x": main_x - 20.0}})).unwrap();
    assert!(layer(&s, "Chip", "Dot").1 > wide_dot && layer(&s, "Chip", "Mark").2 < main_x, "the main's dot grew and its mark moved");
    let kept = |s: &Session, when: &str| {
        assert!((layer(s, "Wide", "Dot").1 - wide_dot).abs() < 1e-6, "{when}: the use keeps its own dot's size");
        assert!((layer(s, "Wide", "Mark").2 - wide_x).abs() < 1e-6, "{when}: the use keeps its own mark's place");
    };
    kept(&s, "after the main's edits");
    // A structure edit of the main rebuilds its instances.
    let chip = s.doc().unwrap().nodes().find(|n| n.name == "Chip").unwrap().id;
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 4, "height": 4, "parent": chip})).unwrap();
    kept(&s, "after a rebuild");
}
