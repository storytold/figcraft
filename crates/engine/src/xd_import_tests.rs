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

/// Text with a width and an automatic height wraps, with its first baseline where XD drew it.
#[test]
fn xd_auto_height_text_is_measured() {
    let mut text = centred_text();
    text["text"]["paragraphs"][0]["lines"][0][0]["y"] = 30.into();
    text["text"]["frame"] = json!({"type": "autoHeight", "width": 80});
    text["text"]["rawText"] = "A paragraph long enough to wrap onto several lines".into();
    // Larger text further down doesn't move the first line.
    text["meta"] = json!({"ux": {"rangedStyles": [{"length": 40, "fontSize": 24}, {"length": 10, "fontSize": 60}]}});
    let mut s = Session::new();
    open(&mut s, &xd(json!([text])));
    let doc = s.doc().unwrap();
    let label = doc.nodes().find(|n| n.name == "Label").unwrap();
    let NodeKind::Text(t) = &label.kind else { panic!("not text") };
    let laid_out = figcraft_text::layout_cached(t, Some(80.0), None);
    assert!((label.width, label.height) == (80.0, laid_out.height), "{} x {}", label.width, label.height);
    let at = doc.world_transform(label.id) * Point::ORIGIN;
    assert_eq!(at.x, 300.0);
    if let Some(line) = laid_out.lines.first() {
        assert!((at.y + line.baseline - 230.0).abs() < 1e-6, "{at:?} + {}", line.baseline);
    }
}

/// The pages take the interface's canvas colour, told before the file opens or after (a file the
/// app is started with).
#[test]
fn xd_pages_take_the_theme() {
    for told_first in [true, false] {
        let mut s = Session::new();
        if told_first {
            s.set_ui_dark(true);
        }
        open(&mut s, &xd(json!([centred_text()])));
        s.set_ui_dark(true);
        let doc = s.doc().unwrap();
        let NodeKind::Page { background, .. } = doc.node(doc.pages[0]).unwrap().kind else { panic!("not a page") };
        assert_eq!(background, s.new_page_background(), "told first: {told_first}");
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
