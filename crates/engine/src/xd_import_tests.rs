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
    xd_zip(&[("manifest", manifest), ("artwork/artboard-a/graphics/graphicContent.agc", board)])
}

/// An `.xd` zip of the JSON `members`.
fn xd_zip(members: &[(&str, Value)]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("mimetype", o).unwrap();
        z.write_all(b"application/vnd.adobe.sparkler.project+dcxucf").unwrap();
        for (name, body) in members {
            z.start_file(*name, o).unwrap();
            z.write_all(body.to_string().as_bytes()).unwrap();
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

#[test]
fn xd_links_play_from_the_home_artboard() {
    use figcraft_doc::proto::{Action, Direction, Transition, Trigger};
    // "Detail" comes first; the file names "Home", the second, as home, and its "Go" button taps through to Detail.
    let manifest = json!({"children": [{"path": "artwork", "children": [
        {"path": "artboard-d", "id": "d", "name": "Detail", "uxdesign#bounds": {"x": 0, "y": 0, "width": 400, "height": 300}},
        {"path": "artboard-h", "id": "h", "name": "Home", "uxdesign#bounds": {"x": 500, "y": 0, "width": 400, "height": 300}}
    ]}]});
    let board = |id: &str, kids: Value| json!({"children": [{"type": "artboard", "id": id, "artboard": {"children": kids}}]});
    let button = json!({"type": "shape", "id": "go", "name": "Go", "transform": {"a": 1, "b": 0, "c": 0, "d": 1, "tx": 510, "ty": 10},
        "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": 0, "g": 0, "b": 255}}}},
        "shape": {"type": "rect", "x": 0, "y": 0, "width": 80, "height": 30}});
    let links = json!({"homeArtboard": "h", "interactions": {"go": [{"data": {"interaction": {"triggerEvent": "tap",
        "action": "artboard-transition", "properties": {"destination": "d", "transition": "push-right", "duration": 0.3}}}}]}});
    let mut s = Session::new();
    let r = open(
        &mut s,
        &xd_zip(&[
            ("manifest", manifest),
            ("artwork/artboard-d/graphics/graphicContent.agc", board("d", json!([]))),
            ("artwork/artboard-h/graphics/graphicContent.agc", board("h", json!([button]))),
            ("interactions/interactions.json", links),
        ]),
    );
    assert!(r["warnings"].as_array().is_none_or(Vec::is_empty), "{r}");
    let doc = s.doc().unwrap();
    let id = |name: &str| doc.nodes().find(|n| n.name == name).unwrap().id;
    let NodeKind::Page { flows, .. } = &doc.node(doc.pages[0]).unwrap().kind else { panic!("not a page") };
    assert_eq!(flows.iter().map(|f| f.start).collect::<Vec<_>>(), [id("Home")], "the flow starts at the named home");
    // Presenting that flow: the button is a hotspot on its first screen, and a click on it goes to Detail.
    let hot = crate::proto_run::hotspots(doc, flows[0].start);
    assert!(hot.iter().any(|(h, _)| *h == id("Go")), "{hot:?}");
    let click = doc.node(id("Go")).unwrap().interactions.iter().find(|i| i.trigger == Trigger::OnClick).expect("a click link");
    assert!(matches!(click.actions[..], [Action::Navigate { dest, .. }] if dest == id("Detail")), "{click:?}");
    assert_eq!((click.transition, click.duration_ms), (Transition::Push { direction: Direction::Right }, 300));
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
