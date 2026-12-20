//! PDF image quality: what a PDF export compresses its images by, in RGB and CMYK, through one-off
//! exports and a layer's own export settings, kept in the saved file; the frames PDF keeps them.

use base64::Engine as _;
use figcraft_doc::{NodeId, PdfImageQuality};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

/// The picture in the frame, as the file placed.
#[derive(Clone, Copy, Debug)]
enum Photo {
    /// Detailed (noise), as a PNG.
    Png,
    /// Detailed, as a lossy WebP.
    WebP,
    /// Detailed, as an optimized JPEG: quality 25, chroma at half resolution (4:2:0), smaller than
    /// the full-size JPEG low quality tries first.
    Jpeg,
    /// Two flat colours, as a PNG.
    Flat,
}

impl Photo {
    fn pixels(self) -> image::RgbImage {
        let mut seed = 0x2545_f491_u32;
        image::RgbImage::from_fn(400, 300, |x, _| {
            if matches!(self, Photo::Flat) {
                return if x < 200 { image::Rgb([230, 40, 90]) } else { image::Rgb([20, 120, 220]) };
            }
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let [r, g, b, _] = seed.to_le_bytes();
            image::Rgb([r, g, b])
        })
    }

    fn bytes(self) -> Vec<u8> {
        // Both fixtures use Pillow's Image.frombytes("RGB", (160, 120), random.Random(312).randbytes(160 * 120 * 3)).
        // The WebP was saved with quality=3, method=6 and the JPEG with quality=25, optimize=True, subsampling=2.
        match self {
            Photo::WebP => include_bytes!("pdf_quality_tests/noise.webp").to_vec(),
            Photo::Jpeg => include_bytes!("pdf_quality_tests/noise.jpg").to_vec(),
            Photo::Png | Photo::Flat => {
                let mut out = std::io::Cursor::new(Vec::new());
                self.pixels().write_to(&mut out, image::ImageFormat::Png).unwrap();
                out.into_inner()
            }
        }
    }
}

/// The luma sampling factors of a JPEG's frame header (0x22: chroma at half resolution both ways).
fn luma_sampling(jpeg: &[u8]) -> Option<u8> {
    let mut at = 2;
    loop {
        let marker = *jpeg.get(at + 1)?;
        if matches!(marker, 0xC0..=0xC2) {
            return jpeg.get(at + 11).copied();
        }
        at += 2 + usize::from(u16::from_be_bytes([*jpeg.get(at + 2)?, *jpeg.get(at + 3)?]));
    }
}

#[test]
fn compact_sources_are_smaller_than_the_full_size_low_quality_jpeg() {
    let webp = Photo::WebP.bytes();
    let jpeg = Photo::Jpeg.bytes();
    assert_eq!(&webp[12..16], b"VP8 ", "lossy WebP");
    assert_eq!(luma_sampling(&jpeg), Some(0x22), "4:2:0");
    for (name, source) in [("WebP", webp), ("JPEG", jpeg)] {
        let decoded = figcraft_render::images::decode(&source).unwrap();
        let candidate = figcraft_render::encode_jpeg(&decoded, figcraft_doc::color::Color::WHITE, 40).unwrap();
        assert!(source.len() < candidate.len(), "{name}: source {}, candidate {}", source.len(), candidate.len());
    }
}

/// A 400 × 300 frame (selected) holding a detailed photograph (a PNG) and a line of text.
fn session() -> (Session, NodeId) {
    session_with(Photo::Png)
}

/// [`session`] with `photo` in the frame.
fn session_with(photo: Photo) -> (Session, NodeId) {
    let mut s = Session::new();
    let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300, "name": "Poster"})).unwrap()["id"]).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(photo.bytes());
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
    // A PNG and a WebP (written into the file as compressed pixels), a JPEG already smaller than
    // a full-size JPEG at low quality would be, and CMYK colour, which a JPEG can't carry.
    for (photo, print) in [(Photo::Png, json!({})), (Photo::WebP, json!({})), (Photo::Jpeg, json!({})), (Photo::Png, json!({"cmyk": true}))] {
        let (mut s, f) = session_with(photo);
        let [low, medium, high] = ["low", "medium", "high"].map(|q| export(&mut s, f, Some(q), &print));
        assert!(low.len() < medium.len() && medium.len() <= high.len(), "{photo:?} {print}: {} {} {}", low.len(), medium.len(), high.len());
        assert!(low.len() < high.len(), "{photo:?} {print}");
        assert_eq!(export(&mut s, f, None, &print).len(), medium.len(), "{photo:?} {print}: medium is the default");
        if matches!(photo, Photo::WebP) {
            // High embeds decoded WebP pixels. Low can keep every pixel at a smaller embedded size.
            assert!(String::from_utf8_lossy(&low).contains("/Width 160"), "the full-size JPEG fits");
        }
        let page = page_and_text(&high);
        // Without the text's font (Inter) it can't be embedded.
        let has_font = figcraft_text::find_face("Inter", "Regular").is_some();
        assert!(!page.0.is_empty() && (page.1 || !has_font), "{photo:?} {print}: {page:?}");
        for file in [&low, &medium] {
            assert_eq!(page_and_text(file), page, "{photo:?} {print}");
        }
    }
}

#[test]
fn lower_quality_never_makes_a_file_larger() {
    // Flat colours compress better as pixels than as a JPEG: they stay pixels.
    let (mut s, f) = session_with(Photo::Flat);
    let [low, medium, high] = ["low", "medium", "high"].map(|q| export(&mut s, f, Some(q), &json!({})));
    assert!(low.len() <= high.len() && medium.len() <= high.len(), "{} {} {}", low.len(), medium.len(), high.len());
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
    for (name, photo, print) in [
        ("rgb", Photo::Png, json!({})),
        ("jpeg", Photo::Jpeg, json!({})),
        ("webp", Photo::WebP, json!({})),
        ("cmyk", Photo::Png, json!({"cmyk": true})),
    ] {
        reopened_batch_uses_the_saved_quality(name, photo, &print);
    }
}

/// A PDF export setting with the print options in `print`, set to low quality, saved, reopened and
/// exported in a batch.
fn reopened_batch_uses_the_saved_quality(name: &str, photo: Photo, print: &Value) {
    let (mut s, f) = session_with(photo);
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

#[test]
fn the_frames_pdf_keeps_images_at_full_size() {
    let (mut s, f) = session();
    // Whatever the frame's own export setting says.
    s.execute("export.add", &json!({"ids": [f], "setting": {"format": "pdf", "pdfQuality": "low"}})).unwrap();
    let r = s.execute("file.exportFramesPdf", &json!({"outputIntent": true})).unwrap();
    let t = String::from_utf8_lossy(&pdf(&r)).into_owned();
    assert!(t.contains("/GTS_PDFX"), "the output intent stays");
    assert!(t.contains("/Width 400") && t.contains("/Height 300"), "the photo keeps its 400 × 300 pixels");
    // A low-quality export of the same frame keeps fewer.
    let low = String::from_utf8_lossy(&export(&mut s, f, Some("low"), &json!({"outputIntent": true}))).into_owned();
    assert!(!low.contains("/Width 400"));
}
