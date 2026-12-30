//! `file.import` for placing several images in turn: `files` places them all side by side in one
//! undo step, `target` makes an image a shape's fill, and `width` or `drag` sizes it keeping its
//! proportions.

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

/// A drag mostly down makes the image as tall as the drag at its proportions; one up and to the
/// left puts its far corner at the press.
#[test]
fn a_drag_sizes_the_image_by_its_proportions_in_any_direction() {
    let mut s = Session::new();
    let out = ex(&mut s, "file.import", json!({"data": png(), "name": "p.png", "x": 0, "y": 0, "drag": [10, 200]}));
    assert!((out["height"].as_f64().unwrap() - 200.0).abs() < 1e-6, "{out}");
    assert!(out["width"].as_f64().unwrap() > out["height"].as_f64().unwrap() * 1.9, "{out}");
    let out = ex(&mut s, "file.import", json!({"data": png(), "name": "p.png", "x": 500, "y": 500, "drag": [350, 480]}));
    let b = s.ds().unwrap().doc.world_bounds(id_of(&out["id"]).unwrap()).unwrap();
    assert!((b.x1 - 500.0).abs() < 1e-6 && (b.y1 - 500.0).abs() < 1e-6 && (b.width() - 150.0).abs() < 1e-6, "{b:?}");
    assert!(s.execute("file.import", &json!({"data": png(), "name": "p.png", "drag": [1, 2], "width": 10})).is_err());
    for drag in [json!([1, 2, "x"]), json!([1, "2"]), json!([1, 2, 3]), json!([1]), json!({"x": 1, "y": 2})] {
        assert!(s.execute("file.import", &json!({"data": png(), "name": "p.png", "drag": drag})).is_err(), "{drag}");
    }
}

/// A 40×20 JPEG whose EXIF orientation (6) says to show it turned a quarter.
fn turned_jpeg() -> Vec<u8> {
    let image = image::RgbImage::from_pixel(40, 20, image::Rgb([200, 40, 40]));
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let jpeg = jpeg.into_inner();
    // APP1 "Exif": a little-endian TIFF header and one IFD entry, Orientation (0x0112) = 6.
    let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
    tiff.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let len = u16::try_from(app1.len() + 2).unwrap().to_be_bytes();
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1, len[0], len[1]]);
    out.extend_from_slice(&app1);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// What a preview of an image still to place reads its proportions from is what placing it gives
/// the layer, for a photo whose orientation is stored apart from its pixels and for one that
/// needs its own reader.
#[test]
fn an_image_to_place_has_the_proportions_it_is_placed_at() {
    let heif = base64::engine::general_purpose::STANDARD.decode(crate::heic_import_tests::turned_photo()).unwrap();
    for (name, bytes) in [("turned.jpg", turned_jpeg()), ("turned.heic", heif)] {
        let data = crate::cmd::create::image_to_place(bytes.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut s = Session::new();
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let out = ex(&mut s, "file.import", json!({"data": encoded, "name": name, "x": 0, "y": 0}));
        let placed = out["width"].as_f64().unwrap() / out["height"].as_f64().unwrap();
        let previewed = f64::from(data.width) / f64::from(data.height);
        assert!((placed - previewed).abs() < 0.01, "{name}: placed {placed}, previewed {previewed}");
    }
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
