//! Original, deliberately unrelated colours make double adjustment and stale pixels detectable.
use super::*;
use crate::Session;
use figcraft_color::{ImageFilters, ImagePaint, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::json;

fn png(color: [u8; 4], width: u32) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(width, 8, image::Rgba(color)).write_to(&mut buf, image::ImageFormat::Png).unwrap();
    buf.into_inner()
}

const SOURCE: [u8; 4] = [15, 139, 73, 255];
const AUTHORED: [u8; 4] = [224, 71, 127, 255];

#[test]
fn supplied_originals_share_a_decoded_pixel_allowance() {
    let first = png(SOURCE, 3);
    let other = png(AUTHORED, 4);
    let rows = json!({
        (figcraft_format::fig::image_reference(&first)): STANDARD.encode(first),
        (figcraft_format::fig::image_reference(&other)): STANDARD.encode(other),
    });
    assert_eq!(supplied_with_pixels(Some(&rows), 56).unwrap().len(), 2);
    assert_eq!(supplied_with_pixels(Some(&rows), 55).unwrap_err(), "image data exceeds the paste decoded pixel limit");
}

fn fixture() -> (String, Value, ImageFilters) {
    let filters = ImageFilters {
        exposure: 0.25,
        contrast: -0.25,
        saturation: 0.375,
        temperature: 0.5,
        tint: -0.5,
        highlights: 0.125,
        shadows: -0.25,
        model: figcraft_color::ImageFilterModel::DesignArchive,
    };
    let mut source = Document::new("Original");
    let bytes = png(SOURCE, 8);
    let row = json!({"imageRef":figcraft_format::fig::image_reference(&bytes),"filters":filters.rendition_settings(),"data":STANDARD.encode(png(AUTHORED,8))});
    let (hash, _, _) = figcraft_format::add_image(&mut source, bytes).unwrap();
    let id = source.create(source.first_page().unwrap(), NodeKind::Rectangle, "Swatch", 0., 0., 8., 8.).unwrap();
    let mut paint = Paint::image(hash, ImageScaleMode::Fill);
    let PaintKind::Image(img) = &mut paint.kind else { panic!("expected an image paint on the test swatch") };
    img.filters = filters;
    source.get_mut(id).unwrap().fills = vec![paint];
    (STANDARD.encode(figcraft_format::fig::export(&source, None).unwrap().0), row, filters)
}

fn swatch(doc: &Document) -> NodeId {
    doc.nodes().find(|n| n.name == "Swatch").unwrap().id
}

fn image(doc: &Document) -> &ImagePaint {
    let PaintKind::Image(img) = &doc.get(swatch(doc)).unwrap().fills[0].kind else { panic!("expected an image paint on the test swatch") };
    img
}

fn set_filters(doc: &mut Document, filters: ImageFilters) {
    let PaintKind::Image(img) = &mut doc.get_mut(swatch(doc)).unwrap().fills[0].kind else { panic!("expected an image paint on the test swatch") };
    img.filters = filters;
}

fn pixel(doc: &Document) -> [u8; 4] {
    let p = figcraft_render::render_node(doc, swatch(doc), 1.).unwrap().pixel(4, 4).unwrap();
    [p.red(), p.green(), p.blue(), p.alpha()]
}

fn svg_pixel(doc: &Document) -> [u8; 4] {
    let svg = figcraft_svg::export_svg(doc, &[swatch(doc)], &Default::default()).unwrap();
    let (_, data) = svg.split_once("data:image/png;base64,").unwrap();
    let (data, _) = data.split_once('"').unwrap();
    image::load_from_memory(&STANDARD.decode(data).unwrap()).unwrap().to_rgba8().get_pixel(4, 4).0
}

fn approximates(result: &Value) -> bool {
    result["warnings"].as_array().into_iter().flatten().any(|w| w.as_str().is_some_and(|w| w.contains("approximate renderer")))
}

#[test]
fn matching_rendition_preserves_exact_pixels_and_editable_original_across_save_copy_and_undo() {
    let (data, row, filters) = fixture();
    let mut session = Session::new();
    let out = session.execute("edit.pasteDesignLayers", &json!({"data":data,"imageRenditions":[row]})).unwrap();
    assert!(!approximates(&out), "{out}");
    let doc = session.doc().unwrap();
    assert_eq!(image(doc).filters, filters);
    assert_eq!(pixel(doc), AUTHORED);
    let original = image(doc).image.clone();
    assert_eq!(doc.images[&original].bytes().unwrap().as_slice(), png(SOURCE, 8));
    let native = figcraft_format::save_bytes(doc, None).unwrap();
    let (mut back, issues) = figcraft_format::load_bytes(&native).unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(pixel(&back), AUTHORED);
    assert_eq!(svg_pixel(&back), AUTHORED);
    set_filters(&mut back, ImageFilters { exposure: 0.5, ..filters });
    assert_ne!(pixel(&back), AUTHORED);
    assert_eq!(svg_pixel(&back), pixel(&back));
    set_filters(&mut back, ImageFilters::NONE);
    assert_eq!(pixel(&back), SOURCE);
    set_filters(&mut back, filters);
    assert_eq!(pixel(&back), AUTHORED);

    let (fig, _) = figcraft_format::fig::export(&back, None).unwrap();
    let (foreign, _) = figcraft_format::fig::import(&fig, "Exported").unwrap();
    assert_eq!(image(&foreign).filters, filters);
    assert_eq!(foreign.images[&image(&foreign).image].bytes().unwrap().as_slice(), png(SOURCE, 8));

    let id = swatch(session.doc().unwrap());
    session.execute("edit.copy", &json!({"ids":[id]})).unwrap();
    assert_eq!(session.clipboard.images.len(), 2);
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(!session.doc().unwrap().nodes().any(|n| n.name == "Swatch"));
    session.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(pixel(session.doc().unwrap()), AUTHORED);
}

#[test]
fn unmatched_source_settings_or_size_fall_back_and_wrong_sidecars_never_modify_the_document() {
    let (data, row, _) = fixture();
    for problem in ["reference", "dimensions", "settings", "corrupt PNG"] {
        let mut changed = row.clone();
        match problem {
            "reference" => changed["imageRef"] = json!("0".repeat(40)),
            "dimensions" => changed["data"] = json!(STANDARD.encode(png(AUTHORED, 7))),
            "corrupt PNG" => changed["data"] = json!(STANDARD.encode(b"partial")),
            _ => changed["filters"]["exposure"] = json!(0.25001),
        }
        let mut session = Session::new();
        let out = session.execute("edit.pasteDesignLayers", &json!({"data":data,"imageRenditions":[changed]})).unwrap();
        assert!(!approximates(&out), "{problem}: the calibrated model renders a valid fill without a sidecar: {out}");
        assert!(image(session.doc().unwrap()).rendition.is_none());
        assert_ne!(pixel(session.doc().unwrap()), AUTHORED);
    }
    let mut session = Session::new();
    session.execute("edit.pasteDesignLayers", &json!({"data":data})).unwrap();
    let doc = session.doc_mut().unwrap();
    let mut damaged = row.clone();
    damaged["data"] = json!(STANDARD.encode(b"partial"));
    assert!(apply_renditions(doc, &json!([row, damaged])).is_err());
    assert!(image(doc).rendition.is_none());
    let id = swatch(doc);
    doc.get_mut(id).unwrap().fills[0].visible = false;
    assert_eq!(apply_renditions(doc, &json!([row])).unwrap(), 1);
    assert!(!doc.get(id).unwrap().fills[0].visible);
    doc.get_mut(id).unwrap().fills[0].visible = true;
    assert_eq!(pixel(doc), AUTHORED);
}

#[test]
fn ordinary_paste_with_only_raw_art_uses_archive_model_and_preserves_it_on_reopen() {
    use figcraft_color::ImageFilterModel;
    let (data, _, _) = fixture();
    let mut s = Session::new();
    let out = s.execute("edit.pasteDesignLayers", &json!({"data": data})).unwrap();
    assert!(!approximates(&out));
    let id = swatch(s.doc().unwrap());
    let saved = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (doc, _) = figcraft_format::load_bytes(&saved).unwrap();
    let f = image(&doc).filters;
    assert_eq!(f.model, ImageFilterModel::DesignArchive);
    assert!(image(&doc).rendition.is_none());
    let rendered = pixel(&doc);
    assert_ne!(rendered, SOURCE);
    assert_eq!(rendered, svg_pixel(&doc));
    let mut copy = doc.clone();
    set_filters(&mut copy, f.in_model(ImageFilterModel::DesignApi));
    assert_eq!(pixel(&copy), rendered, "public and binary units draw identically");
    let api_roundtrip = figcraft_format::fig::export(&copy, None).unwrap().0;
    let (back, _) = figcraft_format::fig::import(&api_roundtrip, "Back").unwrap();
    assert!((image(&back).filters.contrast - f.contrast).abs() < 1e-6);
    assert_eq!(pixel(&back), rendered);
    set_filters(&mut copy, ImageFilters { model: ImageFilterModel::Native, ..f });
    assert_ne!(pixel(&copy), rendered, "native and design caches are distinct");
    s.execute("image.adjust", &json!({"ids":[id],"filters":{"contrast":1.0}})).unwrap();
    assert!((image(s.doc().unwrap()).filters.contrast - 0.3).abs() < 1e-6);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(pixel(s.doc().unwrap()), rendered);
}
