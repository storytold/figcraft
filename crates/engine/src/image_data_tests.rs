//! `image.data`: a layer's image paint, or an image by its key, comes back as the file's own
//! bytes (never re-encoded), so a read-only plugin can inspect what `image.replace` would swap.

use base64::Engine as _;
use serde_json::json;

use crate::Session;

#[test]
fn image_data_returns_the_original_bytes_by_layer_and_by_key() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let png = {
        let image = image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8 * 80, y as u8 * 90, 7, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let b64 = base64::engine::general_purpose::STANDARD;
    let placed = s.execute("image.place", &json!({"data": b64.encode(&png)})).unwrap();
    let by_layer = s.execute("image.data", &json!({"ids": [placed["id"]]})).unwrap();
    assert_eq!(b64.decode(by_layer["data"].as_str().unwrap()).unwrap(), png, "the bytes placed, unchanged");
    assert_eq!((&by_layer["format"], &by_layer["width"], &by_layer["height"]), (&json!("png"), &json!(3), &json!(2)));
    let by_key = s.execute("image.data", &json!({"image": placed["image"]})).unwrap();
    assert_eq!(by_key, by_layer);

    let rect = s.execute("node.create", &json!({"type": "rectangle", "width": 10, "height": 10})).unwrap();
    assert!(s.execute("image.data", &json!({"ids": [rect["id"]]})).is_err(), "no image paint");
    assert!(s.execute("image.data", &json!({"image": "nope"})).is_err(), "unknown key");

    // A text shows its characters' fills, not the layer's.
    let text = s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 0})).unwrap();
    s.execute("fill.set", &json!({"ids": [text["id"]], "color": "#FF0000"})).unwrap();
    s.execute("text.style", &json!({"id": text["id"], "start": 0, "end": 2, "textFills": [{"type": "image", "image": placed["image"]}]})).unwrap();
    assert_eq!(s.execute("image.data", &json!({"ids": [text["id"]]})).unwrap(), by_layer, "the characters' image fill");
}
