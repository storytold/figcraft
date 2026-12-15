//! PDF image quality: what a PDF export compresses its images by, through one-off exports and a
//! layer's own export settings, kept in the saved file.

use base64::Engine as _;
use figcraft_doc::{NodeId, PdfImageQuality};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

/// A 400 × 300 frame (selected) holding a detailed photograph (noise) and a line of text.
fn session() -> (Session, NodeId) {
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
    let mut png = Vec::new();
    photo.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(&png);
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

fn export(s: &mut Session, f: NodeId, quality: &str) -> Vec<u8> {
    pdf(&s.execute("file.export", &json!({"ids": [f], "format": "pdf", "pdfQuality": quality})).unwrap())
}

/// The page's MediaBox, and whether the text is real (selectable) text: a font with a Unicode map.
fn page_and_text(pdf: &[u8]) -> (String, bool) {
    let t = String::from_utf8_lossy(pdf);
    let media = t.split("/MediaBox").nth(1).and_then(|m| m.split(']').next()).unwrap_or_default().to_string();
    (media, t.contains("/ToUnicode"))
}

#[test]
fn lower_quality_makes_smaller_files_with_the_same_pages_and_text() {
    let (mut s, f) = session();
    let [low, medium, high] = ["low", "medium", "high"].map(|q| export(&mut s, f, q));
    assert!(low.len() < medium.len() && medium.len() < high.len(), "{} {} {}", low.len(), medium.len(), high.len());
    let default = pdf(&s.execute("file.export", &json!({"ids": [f], "format": "pdf"})).unwrap());
    assert_eq!(default.len(), medium.len(), "medium is the default");
    let page = page_and_text(&high);
    assert!(!page.0.is_empty() && page.1, "{page:?}");
    for file in [&low, &medium] {
        assert_eq!(page_and_text(file), page);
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
    let (mut s, f) = session();
    s.execute("export.add", &json!({"ids": [f], "setting": {"format": "pdf"}})).unwrap();
    let quality = |s: &Session| s.doc().unwrap().node(f).unwrap().exports[0].pdf_quality;
    assert_eq!(quality(&s), PdfImageQuality::Medium);
    s.execute("export.update", &json!({"ids": [f], "index": 0, "pdfQuality": "low"})).unwrap();
    assert_eq!(quality(&s), PdfImageQuality::Low);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(quality(&s), PdfImageQuality::Medium, "undone");
    s.execute("edit.redo", &json!({})).unwrap();
    let dir = std::env::temp_dir().join(format!("figcraft-pdf-quality-{}", std::process::id()));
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
    let (low, high) = (export(&mut t, f, "low"), export(&mut t, f, "high"));
    assert_eq!(batch.len(), low.len(), "exported at its own low quality");
    assert!(batch.len() < high.len());
}
