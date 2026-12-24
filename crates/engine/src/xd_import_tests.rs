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
    // The definition, in the shared resources.
    let def = json!({"meta": {"ux": {"symbols": [{"type": "syncRef", "name": "Button", "meta": {"ux": {"symbolId": "B1"}},
        "group": {"children": [bg, label("Go")]}}]}}});
    xd_with(json!([main, other, bare]), def)
}

/// [`xd`] with the shared `resources` (definitions, clip paths).
fn xd_with(layers: Value, resources: Value) -> Vec<u8> {
    let mut bytes = xd(layers);
    let mut z = zip::ZipWriter::new_append(std::io::Cursor::new(&mut bytes)).unwrap();
    z.start_file("resources/graphics/graphicContent.agc", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(json!({"resources": resources}).to_string().as_bytes()).unwrap();
    z.finish().unwrap();
    bytes
}

/// A use of component `sid` named `name` at `(x, 100)`, with its own `layers` (none: `null`).
fn xd_use(name: &str, sid: &str, x: f64, master: bool, layers: Value) -> Value {
    let mut u = json!({"type": "syncRef", "name": name, "syncSourceGuid": sid, "transform": {"a": 1, "b": 0, "c": 0, "d": 1, "tx": x, "ty": 100},
        "meta": {"ux": {"symbolId": sid, "isMaster": master}}});
    if !layers.is_null() {
        u["group"] = json!({"children": layers});
    }
    u
}

/// Add a rectangle to the main named `main`: a structure edit, which rebuilds its instances.
fn edit_structure(s: &mut Session, main: &str) {
    let id = s.doc().unwrap().nodes().find(|n| n.name == main && matches!(n.kind, NodeKind::Component { .. })).unwrap().id;
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 4, "height": 4, "parent": id})).unwrap();
}

/// The layers below the one named `root`.
fn layers_in<'d>(doc: &'d figcraft_doc::Document, root: &str) -> Vec<&'d figcraft_doc::Node> {
    let root = doc.nodes().find(|n| n.name == root).unwrap();
    doc.subtree(root.id).into_iter().skip(1).filter_map(|i| doc.node(i)).collect()
}

#[test]
fn xd_uses_with_another_clip_shape_or_outline_than_their_main_keep_theirs_through_a_rebuild() {
    let wave = |d: &str| {
        json!({"type": "shape", "name": "Wave", "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}}}},
            "shape": {"type": "path", "path": d}})
    };
    let clipped = |mut u: Value, clip: &str| {
        u["style"] = json!({"clipPath": {"ref": clip}});
        u
    };
    let layers = json!([
        clipped(xd_use("Badge", "W1", 120.0, true, json!([wave("M0 0L40 0L40 40Z")])), "square"),
        // A round clip over the main's layers, and a triangle of another outline.
        clipped(xd_use("Round", "W1", 200.0, false, Value::Null), "round"),
        xd_use("Wavy", "W1", 300.0, false, json!([wave("M0 0L40 40L0 40Z")])),
    ]);
    let resources = json!({"clipPaths": {
        "square": {"children": [{"type": "shape", "shape": {"type": "rect", "x": 0, "y": 0, "width": 30, "height": 30}}]},
        "round": {"children": [{"type": "shape", "shape": {"type": "circle", "cx": 15, "cy": 15, "r": 15}}]},
    }});
    let mut s = Session::new();
    open(&mut s, &xd_with(layers, resources));
    let shown = |s: &Session| {
        let doc = s.doc().unwrap();
        let mask = layers_in(doc, "Round").into_iter().find(|n| n.is_mask).map(|n| format!("{:?}", n.kind));
        let wave = layers_in(doc, "Wavy").into_iter().find(|n| n.name == "Wave").map(|n| format!("{:?}", n.kind));
        (mask, wave)
    };
    let before = shown(&s);
    assert!(before.0.as_ref().is_some_and(|k| k.starts_with("Ellipse")), "{before:?}");
    edit_structure(&mut s, "Badge");
    assert_eq!(shown(&s), before, "the round clip and the use's own outline stay");
}

#[test]
fn an_xd_use_whose_nested_use_cannot_link_keeps_its_layers_through_a_rebuild() {
    let rect = |name: &str| {
        json!({"type": "shape", "name": name, "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 0}}}},
            "shape": {"type": "rect", "x": 0, "y": 0, "width": 10, "height": 10}})
    };
    let glyph_text = json!({"type": "text", "name": "Glyph", "style": {"font": {"family": "Sans", "style": "Regular", "size": 14}},
        "text": {"frame": {"type": "area", "width": 60, "height": 20}, "rawText": "Sale"}});
    let icon = json!({"type": "syncRef", "name": "Icon", "meta": {"ux": {"symbolId": "I1"}}, "group": {"children": [rect("Glyph")]}});
    // The promo's icon holds a text where the icon's main has a rectangle: that icon is a group.
    let layers = json!([
        xd_use("Card", "C1", 120.0, true, json!([rect("Card bg"), xd_use("Icon", "I1", 0.0, false, json!([rect("Glyph")]))])),
        xd_use("Promo", "C1", 300.0, false, json!([rect("Card bg"), xd_use("Icon", "I1", 0.0, false, json!([glyph_text]))])),
    ]);
    let mut s = Session::new();
    open(&mut s, &xd_with(layers, json!({"meta": {"ux": {"symbols": [icon]}}})));
    let sale = |s: &Session| layers_in(s.doc().unwrap(), "Promo").iter().any(|n| matches!(&n.kind, NodeKind::Text(t) if t.characters == "Sale"));
    assert!(sale(&s), "the promo's text is imported");
    edit_structure(&mut s, "Card");
    assert!(sale(&s), "the promo's text stays after its main is rebuilt");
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
        let doc = s.doc().unwrap();
        let wide = doc.nodes().find(|n| n.name == "Wide").unwrap();
        assert!(!wide.overrides.contains("position"), "{when}: the use's own placement is no override: {:?}", wide.overrides);
    };
    kept(&s, "after the main's edits");
    // A structure edit of the main rebuilds its instances.
    let chip = s.doc().unwrap().nodes().find(|n| n.name == "Chip").unwrap().id;
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 4, "height": 4, "parent": chip})).unwrap();
    kept(&s, "after a rebuild");
}
