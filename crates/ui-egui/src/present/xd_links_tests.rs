//! An `.xd` file's prototype links, opened through `file.open` and played in the presenter.

use std::io::Write;

use base64::Engine;
use egui::{Event, PointerButton, pos2};
use figcraft_doc::proto::{Direction, Transition};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::Ui;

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

#[test]
fn xd_links_play_from_the_home_artboard() {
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
    let data = base64::engine::general_purpose::STANDARD.encode(xd_zip(&[
        ("manifest", manifest),
        ("artwork/artboard-d/graphics/graphicContent.agc", board("d", json!([]))),
        ("artwork/artboard-h/graphics/graphicContent.agc", board("h", json!([button]))),
        ("interactions/interactions.json", links),
    ]));
    let mut s = Session::new();
    let r = s.execute("file.open", &json!({"data": data, "name": "design.xd"})).unwrap();
    assert!(r["warnings"].as_array().is_none_or(Vec::is_empty), "{r}");
    let id = |s: &Session, name: &str| s.doc().unwrap().nodes().find(|n| n.name == name).unwrap().id;
    let (home, detail, go) = (id(&s, "Home"), id(&s, "Detail"), id(&s, "Go"));

    // Presenting with no frame named plays the page's flow: it starts at the named home.
    let mut u = Ui::new(s);
    u.run("proto.present", json!({}));
    let presenter = |u: &Ui| u.app.inspect()["presenter"].clone();
    assert_eq!(presenter(&u)["current"], json!(home), "{}", presenter(&u));

    // A click on the button's hotspot goes to Detail with the link's Push right, at its duration.
    let hot = presenter(&u)["hotspots"].as_array().cloned().unwrap_or_default();
    let rect = hot.iter().find(|h| h["id"] == json!(go)).unwrap_or_else(|| panic!("no hotspot on Go: {hot:?}"))["rect"].clone();
    let at = pos2(
        ((rect[0].as_f64().unwrap() + rect[2].as_f64().unwrap()) / 2.0) as f32,
        ((rect[1].as_f64().unwrap() + rect[3].as_f64().unwrap()) / 2.0) as f32,
    );
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(at)]);
    u.frame(vec![press(true)]);
    u.frame(vec![press(false)]);
    let p = u.app.ui.present.as_ref().unwrap();
    assert_eq!(p.current, detail);
    assert_eq!(p.history.iter().map(|v| v.frame).collect::<Vec<_>>(), [home], "Back returns to Home");
    let anim = p.anim.as_ref().expect("the transition plays");
    assert_eq!(anim.transition, Transition::Push { direction: Direction::Right });
    assert!((anim.dur - 0.3).abs() < 1e-9, "{}", anim.dur);
}
