//! `pref.importAssetsAtZoom` (#4286): an imported image or SVG takes its own size on the screen, at
//! any zoom.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::{Session, params::id_of};

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40"><rect x="10" y="10" width="50" height="20" fill="none" stroke="#000" stroke-width="2"/></svg>"##;

fn file(name: &str) -> Value {
    let bytes = if name.ends_with("svg") {
        SVG.as_bytes().to_vec()
    } else {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(100, 40).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    json!({"name": name, "data": base64::engine::general_purpose::STANDARD.encode(bytes), "x": 30, "y": 60})
}

fn session(on: bool, zoom: f64) -> Session {
    let mut s = Session::new();
    s.execute("pref.importAssetsAtZoom", &json!({"on": on})).unwrap();
    s.ds_mut().unwrap().view.zoom = zoom;
    s
}

fn with(mut p: Value, key: &str, value: Value) -> Value {
    p[key] = value;
    p
}

/// Position and size of the layer that importing `p` adds.
fn placed(s: &mut Session, p: &Value) -> (f64, f64, f64, f64) {
    let id = id_of(&s.execute("file.import", p).unwrap()["id"]).unwrap();
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    (b.x0, b.y0, b.width(), b.height())
}

#[test]
fn an_import_keeps_its_size_on_the_screen_when_the_preference_is_on() {
    for name in ["photo.png", "mark.svg"] {
        for zoom in [0.25, 1.0, 4.0] {
            assert_eq!(placed(&mut session(false, zoom), &file(name)), (30.0, 60.0, 100.0, 40.0), "{name}, off, at {zoom}");
            let on = placed(&mut session(true, zoom), &file(name));
            assert_eq!(on, (30.0, 60.0, 100.0 / zoom, 40.0 / zoom), "{name}, on, at {zoom}");
        }
    }
}

#[test]
fn a_scaled_svg_scales_its_artwork_and_stays_centred() {
    for as_group in [false, true] {
        let mut s = session(true, 0.5);
        s.execute("pref.importAssetsAsGroups", &json!({"on": as_group})).unwrap();
        let id = id_of(&s.execute("file.import", &with(file("mark.svg"), "center", json!(true))).unwrap()["id"]).unwrap();
        let doc = s.doc().unwrap();
        let art = doc.node(doc.get(id).unwrap().children[0]).unwrap();
        assert_eq!((art.width, art.height, art.stroke.weight), (100.0, 40.0, 4.0), "as a group: {as_group}");
        // The frame is 200 x 80 around 30, 60, and the artwork 20 inside it.
        let b = doc.world_bounds(art.id).unwrap();
        assert_eq!((b.x0, b.y0), (-50.0, 40.0), "as a group: {as_group}");
    }
}

#[test]
fn a_given_size_wins_and_several_images_scale_side_by_side() {
    let mut s = session(true, 0.5);
    let png = file("photo.png");
    assert_eq!(placed(&mut s, &with(png.clone(), "width", json!(50))).2, 50.0);
    assert_eq!(placed(&mut s, &with(png.clone(), "drag", json!([130, 100]))).2, 100.0);
    assert_eq!(s.execute("image.place", &json!({"data": png["data"]})).unwrap()["width"], json!(100.0));

    let one = json!({"name": "photo.png", "data": png["data"]});
    let ids = s.execute("file.import", &json!({"files": [one, one], "x": 0, "y": 0})).unwrap()["ids"].clone();
    let doc = s.doc().unwrap();
    let boxes: Vec<_> = ids.as_array().unwrap().iter().map(|id| doc.world_bounds(id_of(id).unwrap()).unwrap()).collect();
    assert!(boxes.iter().all(|b| b.width() == 200.0), "{boxes:?}");
    assert!(boxes[1].x0 - boxes[0].x1 > 30.0, "the space between them scales too: {boxes:?}");
}

#[test]
fn an_svg_pasted_to_replace_a_layer_scales_too() {
    let mut s = session(true, 0.5);
    let rect = s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap()["id"].clone();
    let ids = s.execute("edit.pasteReplace", &json!({"svg": SVG, "ids": [rect]})).unwrap()["ids"].clone();
    let b = s.doc().unwrap().world_bounds(id_of(&ids[0]).unwrap()).unwrap();
    assert_eq!((b.width(), b.height()), (200.0, 80.0));
}
