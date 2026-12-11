//! `file.import` for placing several images in turn: `files` places them all side by side in one
//! undo step, `target` makes an image a shape's fill, and `width` sizes it keeping its proportions.

use base64::Engine as _;
use figcraft_color::PaintKind;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A 200×100 PNG as base64.
fn png() -> String {
    let image = image::RgbaImage::from_fn(200, 100, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
}

fn layers(s: &Session) -> usize {
    let ds = s.ds().unwrap();
    ds.doc.node(ds.page).unwrap().children.len()
}

#[test]
fn place_all_puts_the_images_side_by_side_in_one_undo_step() {
    let mut s = Session::new();
    let before = layers(&s);
    let files: Vec<Value> = (0..3).map(|i| json!({"data": png(), "name": format!("p{i}.png")})).collect();
    let out = ex(&mut s, "file.import", json!({"files": files, "x": 0, "y": 0}));
    let ids: Vec<_> = out["ids"].as_array().unwrap().iter().filter_map(id_of).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(s.ds().unwrap().selection, ids);
    let doc = &s.ds().unwrap().doc;
    let bounds: Vec<_> = ids.iter().map(|id| doc.world_bounds(*id).unwrap()).collect();
    assert!(bounds.windows(2).all(|w| w[0].x1 < w[1].x0 && w[0].y0 == w[1].y0), "a row without overlaps: {bounds:?}");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(layers(&s), before, "one undo takes all of them away");
}

#[test]
fn a_target_shape_gets_the_image_as_its_fill() {
    let mut s = Session::new();
    let rect = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    let before = layers(&s);
    ex(&mut s, "file.import", json!({"data": png(), "name": "p.png", "target": rect}));
    assert_eq!(layers(&s), before, "no layer of its own");
    let node = s.ds().unwrap().doc.node(rect).unwrap();
    assert!(matches!(node.fills.last().map(|f| &f.kind), Some(PaintKind::Image(_))));
}

#[test]
fn a_width_keeps_the_images_proportions() {
    let mut s = Session::new();
    let out = ex(&mut s, "file.import", json!({"data": png(), "name": "p.png", "x": 0, "y": 0, "width": 400}));
    assert!(out["width"].as_f64().unwrap() > out["height"].as_f64().unwrap() * 1.9);
    assert_eq!(out["width"].as_f64(), Some(400.0));
}

#[test]
fn files_with_a_design_file_or_an_svg_among_them_change_nothing() {
    let mut s = Session::new();
    let pages = s.doc().unwrap().pages.len();
    let before = layers(&s);
    let other = base64::engine::general_purpose::STANDARD.encode(b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>");
    for name in ["other.figcraft", "icon.svg"] {
        let files = json!([{"data": png(), "name": "p.png"}, {"data": other, "name": name}]);
        assert!(s.execute("file.import", &json!({"files": files})).is_err(), "{name}");
        assert_eq!((s.doc().unwrap().pages.len(), layers(&s)), (pages, before), "{name}: nothing came in");
    }
}

#[test]
fn files_refuse_another_file_or_unknown_keys() {
    let mut s = Session::new();
    let one = json!({"data": png(), "name": "p.png"});
    assert!(s.execute("file.import", &json!({"files": [one], "data": png()})).is_err());
    assert!(s.execute("file.import", &json!({"files": [{"data": png(), "name": "p.png", "files": []}]})).is_err());
    assert!(s.execute("file.import", &json!({"files": []})).is_err());
}
