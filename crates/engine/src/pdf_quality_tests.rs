//! PDF image quality: what a PDF export compresses its images by, in RGB and CMYK, through one-off
//! exports and a layer's own export settings, kept in the saved file.

use base64::Engine as _;
use figcraft_doc::{NodeId, PdfImageQuality};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

/// A 400 × 300 frame (selected) holding a detailed photograph (noise, a PNG) and a line of text.
fn session() -> (Session, NodeId) {
    session_with(image::ImageFormat::Png)
}

/// [`session`] with the photograph in `format`.
fn session_with(format: image::ImageFormat) -> (Session, NodeId) {
    let mut s = Session::new();
    let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300, "name": "Poster"})).unwrap()["id"]).unwrap();
    let mut seed = 0x2545_f491_u32;
    let photo = image::RgbImage::from_fn(400, 300, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [r, g, b, _] = seed.to_le_bytes();
        image::Rgb([r, g, b])
    });
    let mut file = Vec::new();
    photo.write_to(&mut std::io::Cursor::new(&mut file), format).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(&file);
    s.execute("image.place", &json!({"data": data, "x": 0, "y": 0, "width": 400, "height": 300, "parent": f})).unwrap();
    s.execute("text.create", &json!({"text": "Selectable", "x": 20, "y": 20, "parent": f})).unwrap();
    s.set_selection(vec![f]);
    (s, f)
}

fn pdf(r: &Value) -> Vec<u8> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    bytes
}

/// `base` with the keys of `extra` added.
fn with(mut base: Value, extra: &Value) -> Value {
    if let (Value::Object(m), Value::Object(e)) = (&mut base, extra) {
        m.extend(e.clone());
    }
    base
}

/// `f` as a PDF at `quality` (none: the default), with the print options in `print`.
fn export(s: &mut Session, f: NodeId, quality: Option<&str>, print: &Value) -> Vec<u8> {
    let p = with(json!({"ids": [f], "format": "pdf"}), print);
    let p = match quality {
        Some(q) => with(p, &json!({"pdfQuality": q})),
        None => p,
    };
    pdf(&s.execute("file.export", &p).unwrap())
}

/// The page's MediaBox, and whether the text is real (selectable) text: a font with a Unicode map.
fn page_and_text(pdf: &[u8]) -> (String, bool) {
    let t = String::from_utf8_lossy(pdf);
    let media = t.split("/MediaBox").nth(1).and_then(|m| m.split(']').next()).unwrap_or_default().to_string();
    (media, t.contains("/ToUnicode"))
}

#[test]
fn lower_quality_makes_smaller_files_with_the_same_pages_and_text() {
    // A PNG and a WebP (both written into the file as compressed pixels, so their own size is no
    // measure of the file's), and CMYK colour, which a JPEG can't carry.
    for (format, print) in
        [(image::ImageFormat::Png, json!({})), (image::ImageFormat::WebP, json!({})), (image::ImageFormat::Png, json!({"cmyk": true}))]
    {
        let (mut s, f) = session_with(format);
        let [low, medium, high] = ["low", "medium", "high"].map(|q| export(&mut s, f, Some(q), &print));
        assert!(low.len() < medium.len() && medium.len() < high.len(), "{format:?} {print}: {} {} {}", low.len(), medium.len(), high.len());
        assert_eq!(export(&mut s, f, None, &print).len(), medium.len(), "{format:?} {print}: medium is the default");
        let page = page_and_text(&high);
        assert!(!page.0.is_empty() && page.1, "{format:?} {print}: {page:?}");
        for file in [&low, &medium] {
            assert_eq!(page_and_text(file), page, "{format:?} {print}");
        }
    }
}

#[test]
fn bad_qualities_are_refused() {
    let (mut s, f) = session();
    for bad in [json!("best"), json!(1), json!(true)] {
        assert!(s.execute("file.export", &json!({"ids": [f], "format": "pdf", "pdfQuality": bad})).is_err(), "{bad}");
        assert!(s.execute("export.add", &json!({"ids": [f], "setting": {"format": "pdf", "pdfQuality": bad}})).is_err(), "{bad}");
    }
    assert!(s.doc().unwrap().node(f).unwrap().exports.is_empty(), "nothing added by a refused setting");
}

#[test]
fn an_export_setting_keeps_its_quality_through_save_and_reopen() {
    for (name, print) in [("rgb", json!({})), ("cmyk", json!({"cmyk": true}))] {
        reopened_batch_uses_the_saved_quality(name, &print);
    }
}

/// A PDF export setting with the print options in `print`, set to low quality, saved, reopened and
/// exported in a batch.
fn reopened_batch_uses_the_saved_quality(name: &str, print: &Value) {
    let (mut s, f) = session();
    s.execute("export.add", &json!({"ids": [f], "setting": with(json!({"format": "pdf"}), print)})).unwrap();
    let quality = |s: &Session| s.doc().unwrap().node(f).unwrap().exports[0].pdf_quality;
    assert_eq!(quality(&s), PdfImageQuality::Medium);
    s.execute("export.update", &json!({"ids": [f], "index": 0, "pdfQuality": "low"})).unwrap();
    assert_eq!(quality(&s), PdfImageQuality::Low);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(quality(&s), PdfImageQuality::Medium, "undone");
    s.execute("edit.redo", &json!({})).unwrap();
    let dir = std::env::temp_dir().join(format!("figcraft-pdf-quality-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("poster.figcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": path})).unwrap();
    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": path})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    // Every layer with export settings on the page, in one batch.
    let r = t.execute("file.exportLayers", &json!({})).unwrap();
    let files = r["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{r}");
    let batch = pdf(&files[0]);
    let f = id_of(&files[0]["id"]).unwrap();
    assert_eq!(t.doc().unwrap().node(f).unwrap().exports[0].pdf_quality, PdfImageQuality::Low);
    let (low, high) = (export(&mut t, f, Some("low"), print), export(&mut t, f, Some("high"), print));
    assert_eq!(batch.len(), low.len(), "{name}: exported at its own low quality");
    assert!(batch.len() < high.len(), "{name}");
    assert_eq!(page_and_text(&batch), page_and_text(&high), "{name}");
}
