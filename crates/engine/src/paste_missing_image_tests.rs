//! Layers pasted from another design app whose image the clipboard doesn't carry (#1646): the
//! paste names them (`missingImages`), and they keep their image's name. Design data made by our
//! own `.fig` export: its canvas alone, as a clipboard carries it, and the whole file with images.

use std::io::Read;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

/// A `.fig` export of a page with "Photo" (an image fill) and "Plain" (a solid fill).
fn exported() -> Vec<u8> {
    let mut s = Session::new();
    let photo = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 80, "height": 60})).unwrap()["id"]).unwrap();
    let plain = id_of(&s.execute("shape.rectangle", &json!({"x": 100, "y": 0, "width": 80, "height": 60})).unwrap()["id"]).unwrap();
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 40, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let doc = s.doc_mut().unwrap();
    let (hash, _, _) = figcraft_format::add_image(doc, png).unwrap();
    let n = doc.get_mut(photo).unwrap();
    n.name = "Photo".into();
    n.fills = vec![figcraft_color::Paint::image(hash, figcraft_color::ImageScaleMode::Fit)];
    n.fills[0].opacity = 0.65;
    doc.get_mut(plain).unwrap().name = "Plain".into();
    let r = s.execute("file.export", &json!({"format": "fig"})).unwrap();
    base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap()
}

/// Just the canvas of a `.fig` file: the design data a clipboard carries, without the images.
fn canvas_only(fig: &[u8]) -> Vec<u8> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(fig)).unwrap();
    let mut out = Vec::new();
    z.by_name("canvas.fig").unwrap().read_to_end(&mut out).unwrap();
    out
}

fn paste(data: &[u8]) -> Value {
    let mut s = Session::new();
    s.execute("edit.pasteDesignLayers", &json!({"data": base64::engine::general_purpose::STANDARD.encode(data)})).unwrap()
}

#[test]
fn layers_whose_image_the_clipboard_lacks_are_named() {
    let fig = exported();
    let r = paste(&canvas_only(&fig));
    assert_eq!(r["missingImages"], json!(["Photo"]), "{r}");
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("missing-image placeholder")), "{r}");
    // With its images, nothing is missing.
    let r = paste(&fig);
    assert!(r.get("missingImages").is_none(), "{r}");
}

#[test]
fn supplied_pixels_follow_the_source_paint_and_undo_with_the_layers() {
    let fig = exported();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&fig)).unwrap();
    let name = archive.file_names().filter_map(Result::ok).find(|n| n.starts_with("images/") && !n.ends_with('/')).unwrap().into_owned();
    let mut image = vec![];
    archive.by_name(&name).unwrap().read_to_end(&mut image).unwrap();
    let key = figcraft_format::fig::image_reference(&image);
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut s = Session::new();
    let mut wrong = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]))
        .write_to(&mut std::io::Cursor::new(&mut wrong), image::ImageFormat::Png)
        .unwrap();
    let unmatched = Session::new()
        .execute("edit.pasteDesignLayers", &json!({"data": b64.encode(canvas_only(&fig)), "imageData": {(&key): b64.encode(wrong)}}))
        .unwrap();
    assert_eq!(unmatched["missingImages"], json!(["Photo"]));
    let result =
        s.execute("edit.pasteDesignLayers", &json!({"data": b64.encode(canvas_only(&fig)), "imageData": {(&key): b64.encode(&image)}})).unwrap();
    assert!(result.get("missingImages").is_none(), "{result}");
    let doc = s.doc().unwrap();
    let pasted = doc.nodes().find(|n| n.name == "Photo").unwrap();
    let (actual, _) = figcraft_format::fig::try_import_pasted(&fig, "Source").unwrap().unwrap();
    let source = actual.nodes().find(|n| n.name == "Photo").unwrap();
    assert_eq!(pasted.fills, source.fills);
    let pixels = doc.images.get(&figcraft_format::image_hash(&image)).unwrap().bytes().unwrap();
    assert_eq!(*pixels, image);
    let pasted_id = pasted.id;
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!s.doc().unwrap().contains(pasted_id));
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(s.doc().unwrap().contains(pasted_id));
    assert_eq!(*s.doc().unwrap().images.get(&figcraft_format::image_hash(&image)).unwrap().bytes().unwrap(), image);
}

#[test]
fn metadata_keeps_valid_source_image_references_in_large_copies() {
    let key = "aa".repeat(20);
    let source = |file: &str| {
        let metadata =
            json!({"fileKey": file, "imageHashes": {(&key): "https://s3-alpha-sig.figma.com/image", "../bad": "bad"}, "padding": "x".repeat(70000)});
        format!("(figmeta){}(/figmeta)", base64::engine::general_purpose::STANDARD.encode(metadata.to_string()))
    };
    let meta = crate::cmd::edit::design_clipboard_metadata(&source("File1")).unwrap();
    assert_eq!(meta.images.len(), 1);
    assert!(meta.images.contains_key(&key));
    assert!(crate::cmd::edit::design_clipboard_metadata(&source("../File1")).is_none());
}

#[test]
fn repeat_keeps_layers_without_retaining_signed_urls_in_history() {
    use crate::cmd::edit::{CLIP_CLOSE, CLIP_OPEN};
    let b64 = base64::engine::general_purpose::STANDARD;
    let meta = b64
        .encode(json!({"fileKey":"File1", "imageHashes":{("3".repeat(40)):"https://s3-alpha-sig.figma.com/private?signature=example"}}).to_string());
    let html = format!("(figmeta){meta}(/figmeta){CLIP_OPEN}{}{CLIP_CLOSE}", b64.encode(canvas_only(&exported())));
    let mut s = Session::new();
    s.execute("edit.pasteDesignLayers", &json!({"html":html})).unwrap();
    let (_, again) = s.last_command.as_ref().unwrap();
    assert!(again.get("html").is_none());
    assert_eq!(again["fileKey"], "File1");
    assert!(!s.journal.iter().any(|(_, p)| p.get("html").is_some()));
    let before = s.doc().unwrap().nodes().count();
    s.execute("edit.repeat", &json!({})).unwrap();
    assert!(s.doc().unwrap().nodes().count() > before);
}

#[test]
fn a_pasted_image_is_clipped_by_an_implicit_closed_mask_outline() {
    use figcraft_color::{Color, ImageScaleMode, Paint};
    use figcraft_doc::{Document, MaskType, NodeKind, VectorNetwork};
    use figcraft_geom::Point;
    let mut source = Document::new("Clipping");
    let page = source.first_page().unwrap();
    let group = source.create(page, NodeKind::Group, "Cutout", 0., 0., 32., 32.).unwrap();
    let points = [Point::new(0., 0.), Point::new(32., 0.), Point::new(32., 8.), Point::new(0., 32.)];
    let mut outline = VectorNetwork::from_points(&points, true);
    outline.regions.clear();
    outline.segments.swap(1, 3); // Storage order does not determine the contour.
    let mask = source.create(group, NodeKind::Vector { network: outline.into() }, "Clip", 0., 0., 32., 32.).unwrap();
    let shape = source.get_mut(mask).unwrap();
    shape.is_mask = true;
    shape.mask_type = MaskType::Vector;
    shape.fills = vec![Paint::solid(Color::BLACK)];
    let photo = source.create(group, NodeKind::Rectangle, "Picture", 0., 0., 32., 32.).unwrap();
    let mut image = vec![];
    image::RgbaImage::from_pixel(2, 3, image::Rgba([190, 35, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut image), image::ImageFormat::Png)
        .unwrap();
    let (hash, _, _) = figcraft_format::add_image(&mut source, image.clone()).unwrap();
    source.get_mut(photo).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Crop)];
    let fig = figcraft_format::fig::export(&source, None).unwrap().0;
    let mut s = Session::new();
    let b64 = base64::engine::general_purpose::STANDARD;
    s.execute(
        "edit.pasteDesignLayers",
        &json!({"data":b64.encode(canvas_only(&fig)), "imageData":{(figcraft_format::fig::image_reference(&image)):b64.encode(image)}}),
    )
    .unwrap();
    let doc = s.doc().unwrap();
    let group = doc.nodes().find(|n| n.name == "Cutout").unwrap();
    let pix = figcraft_render::render_node(doc, group.id, 1.0).unwrap();
    let inside = pix.pixel(4, 4).unwrap();
    assert!(inside.alpha() > 250 && inside.red() > inside.green(), "the image shows inside the outline");
    assert_eq!(pix.pixel(29, 27).unwrap().alpha(), 0, "the image outside the contour is clipped");
}
