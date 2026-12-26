//! Original in-memory artwork for the solid background command (#245).

use base64::Engine as _;
use figcraft_color::PaintKind;
use figcraft_doc::NodeId;
use serde_json::json;

use crate::Session;

fn import(s: &mut Session, pixels: &image::RgbaImage) -> NodeId {
    let mut bytes = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    let result = s.execute("file.import", &json!({"data":data, "name":"ring.png"})).unwrap();
    crate::params::id_of(&result["id"]).unwrap()
}

fn key(s: &Session, id: NodeId) -> &str {
    let PaintKind::Image(img) = &s.doc().unwrap().get(id).unwrap().fills[0].kind else { panic!() };
    &img.image
}

#[test]
fn remove_only_the_connected_backdrop_and_keep_shared_pixels_and_undo() {
    let mut s = Session::new();
    let white = image::Rgba([255; 4]);
    let ink = image::Rgba([30, 60, 120, 255]);
    let ring = image::RgbaImage::from_fn(7, 7, |x, y| if x.abs_diff(3) + y.abs_diff(3) == 2 { ink } else { white });
    let (a, b) = (import(&mut s, &ring), import(&mut s, &ring));
    let original = key(&s, a).to_owned();
    assert_eq!(key(&s, b), original);
    s.execute("image.removeSolidBackground", &json!({"id":a})).unwrap();
    let bytes = s.doc().unwrap().images[key(&s, a)].bytes().unwrap();
    let result = image::load_from_memory(&bytes).unwrap().into_rgba8();
    assert_eq!(result.dimensions(), ring.dimensions());
    assert_eq!(result.get_pixel(1, 1)[3], 0);
    assert_eq!(*result.get_pixel(3, 3), white);
    assert_eq!(*result.get_pixel(3, 1), ink);
    assert_eq!(key(&s, b), original);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(key(&s, a), original);
}

#[test]
fn reject_a_mixed_border_or_a_blank_image_without_an_edit() {
    let mut s = Session::new();
    let mut pixels = image::RgbaImage::from_pixel(5, 5, image::Rgba([245, 245, 245, 255]));
    for mixed in [false, true] {
        if mixed {
            pixels.put_pixel(2, 0, image::Rgba([1, 1, 1, 255]));
        }
        let id = import(&mut s, &pixels);
        let before = s.ds().unwrap().history.undo.len();
        let original = key(&s, id).to_owned();
        assert!(matches!(s.execute("image.removeSolidBackground", &json!({"id":id})), Err(crate::EngineError::Disabled(..))));
        assert_eq!(key(&s, id), original);
        assert_eq!(s.ds().unwrap().history.undo.len(), before);
    }
}
