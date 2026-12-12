//! Images and GIFs attached to comments: `comment.add` and `comment.reply` keep them as the file's
//! images, `comment.list` reports them, they save and reopen, and a file that is too large or
//! damaged (or one too many) is refused with the reason, leaving the file as it was.

use std::io::Cursor;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;

fn encoded(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([40, 120, 200, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn item(bytes: &[u8], name: &str) -> Value {
    json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes), "name": name})
}

fn listed(s: &mut Session) -> Value {
    s.execute("comment.list", &json!({"page": "all"})).unwrap()["comments"][0].clone()
}

#[test]
fn attached_images_are_listed_and_saved_with_the_file() {
    let mut s = Session::new();
    let version = s.execute("file.saveVersion", &json!({"name": "Before the review"})).unwrap();
    let png = encoded(30, 20, image::ImageFormat::Png);
    let c = s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Like this?", "attachments": [item(&png, "idea.png")]})).unwrap();
    let id = c["id"].as_u64().unwrap();
    // A reply may be images alone.
    let mut gif = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
        for shade in [60, 200] {
            encoder.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(8, 6, image::Rgba([shade, 0, 0, 255])))).unwrap();
        }
    }
    s.execute("comment.reply", &json!({"link": c["link"], "attachments": [item(&gif, "loop.gif")]})).unwrap();

    let l = listed(&mut s);
    let first = &l["attachments"][0];
    assert_eq!((first["name"].as_str(), first["width"].as_u64(), first["height"].as_u64()), (Some("idea.png"), Some(30), Some(20)));
    let reply = &l["replies"][0];
    assert_eq!(reply["text"], "");
    assert_eq!(reply["attachments"][0]["name"], "loop.gif");
    let keys: Vec<String> = [first, &reply["attachments"][0]].iter().map(|a| a["image"].as_str().unwrap().to_string()).collect();
    assert!(keys.iter().all(|k| s.doc().unwrap().images.contains_key(k)), "kept as the file's images");

    s.execute("version.restore", &json!({"id":version["id"]})).unwrap();
    let saved = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&saved).unwrap();
    let c = back.comment(id).unwrap();
    assert_eq!(c.first.attachments, s.doc().unwrap().comment(id).unwrap().first.attachments);
    assert_eq!(c.replies[0].attachments.len(), 1);
    for (key, original) in keys.iter().zip([&png, &gif]) {
        assert_eq!(back.images[key].bytes().as_deref(), Some(original), "the original bytes reopen with the file");
    }
}

#[test]
fn too_large_damaged_or_too_many_files_are_refused_and_nothing_changes() {
    let mut s = Session::new();
    let png = encoded(4, 4, image::ImageFormat::Png);
    let before = (s.doc().unwrap().comments.len(), s.doc().unwrap().images.len());
    let add = |s: &mut Session, attachments: Vec<Value>| s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "t", "attachments": attachments}));

    let big = vec![0u8; usize::try_from(figcraft_doc::Attachment::MAX_BYTES).unwrap() + 1];
    let e = add(&mut s, vec![item(&png, "ok.png"), item(&big, "huge.png")]).unwrap_err().to_string();
    assert!(e.contains("huge.png") && e.contains("MB"), "{e}");

    let mut jpeg = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(16, 16, image::Rgb([20, 40, 60])).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let mut jpeg = jpeg.into_inner();
    jpeg.pop();
    let e = add(&mut s, vec![item(&jpeg, "cut.jpg")]).unwrap_err().to_string();
    assert!(e.contains("cut.jpg") && e.contains("truncated"), "{e}");

    let mut bad_end = png.clone();
    *bad_end.last_mut().unwrap() ^= 1;
    let e = add(&mut s, vec![item(&bad_end, "end.png")]).unwrap_err().to_string();
    assert!(e.contains("end.png") && e.contains("damaged PNG"), "{e}");

    let damaged = png[..png.len() - 12].to_vec();
    let e = add(&mut s, vec![item(&damaged, "broken.png")]).unwrap_err().to_string();
    assert!(e.contains("broken.png"), "{e}");

    let e = add(&mut s, vec![item(b"not an image at all", "notes.txt")]).unwrap_err().to_string();
    assert!(e.contains("notes.txt"), "{e}");

    let mut gif = encoded(4, 4, image::ImageFormat::Gif);
    gif.pop(); // The first frame is intact, but the next frame is cut short.
    gif.extend_from_slice(&[0x2c, 0, 0]);
    let e = add(&mut s, vec![item(&gif, "cut.gif")]).unwrap_err().to_string();
    assert!(e.contains("cut.gif") && e.contains("GIF"), "{e}");

    let many = vec![item(&png, "a.png"); figcraft_doc::Attachment::MAX_PER_MESSAGE + 1];
    assert!(add(&mut s, many).is_err());

    assert_eq!((s.doc().unwrap().comments.len(), s.doc().unwrap().images.len()), before, "a refused message leaves nothing behind");
    // Without images, a message still needs text.
    assert!(s.execute("comment.add", &json!({"x": 0, "y": 0, "text": " "})).is_err());
}

#[test]
fn an_attached_image_stays_in_use_while_a_thread_shows_it() {
    let mut s = Session::new();
    let png = encoded(4, 4, image::ImageFormat::Png);
    s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "t", "attachments": [item(&png, "")]})).unwrap();
    let key = listed(&mut s)["attachments"][0]["image"].as_str().unwrap().to_string();
    assert!(figcraft_doc::used_images(s.doc().unwrap()).contains(&key));
}
