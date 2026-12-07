//! `image.crop` (Object ▸ Crop image, the right-click menu and the image fill row): the layer's
//! top visible image fill (or the one `index` names) switches to Crop with the picture left where
//! its old mode drew it, as one undo step, and the canvas is asked to enter crop mode. A layer
//! without an image fill, or several layers, are refused with a reason and nothing changes.

use base64::Engine as _;
use figcraft_color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A 200×100 synthetic image layer (every pixel differs), resized to 200×150 so Fill and Fit
/// place the picture differently.
pub(crate) fn image_layer(s: &mut Session) -> NodeId {
    let image = image::RgbaImage::from_fn(200, 100, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    let id = id_of(&ex(s, "file.import", json!({"data": data, "name": "crop.png", "x": 0, "y": 0}))["id"]).unwrap();
    ex(s, "node.set", json!({"ids": [id], "props": {"height": 150}}));
    id
}

fn fills(s: &Session, id: NodeId) -> Vec<Paint> {
    s.doc().unwrap().node(id).unwrap().fills.clone()
}

fn set_mode(s: &mut Session, id: NodeId, mode: ImageScaleMode) {
    let mut f = fills(s, id);
    let PaintKind::Image(img) = &mut f[0].kind else { panic!("image fill") };
    img.scale_mode = mode;
    ex(s, "node.set", json!({"ids": [id], "props": {"fills": f}}));
}

fn pixels(s: &Session, id: NodeId) -> Vec<u8> {
    figcraft_render::render_node(s.doc().unwrap(), id, 1.0).unwrap().data().to_vec()
}

fn undo_steps(s: &Session) -> usize {
    s.ds().unwrap().history.undo.len()
}

#[test]
fn crop_image_switches_to_crop_keeping_the_picture_as_one_undo_step() {
    for mode in [ImageScaleMode::Fill, ImageScaleMode::Fit, ImageScaleMode::Crop] {
        let mut s = Session::new();
        let layer = image_layer(&mut s);
        set_mode(&mut s, layer, mode);
        let (before, doc_before, steps) = (pixels(&s, layer), s.doc().unwrap().clone(), undo_steps(&s));
        s.ui_requests.clear();
        let r = ex(&mut s, "image.crop", json!({}));
        assert_eq!(r, json!({"id": layer, "index": 0}), "{mode:?}");
        let PaintKind::Image(img) = &fills(&s, layer)[0].kind else { panic!("image fill") };
        assert_eq!(img.scale_mode, ImageScaleMode::Crop, "{mode:?}");
        assert_eq!(pixels(&s, layer), before, "{mode:?}: the picture stays where it was");
        let asked: Vec<_> = s.ui_requests.iter().filter(|u| u.kind == "image.crop").map(|u| u.data.clone()).collect();
        assert_eq!(asked, vec![json!({"id": layer, "index": 0})], "{mode:?}: the canvas enters crop mode");
        if mode == ImageScaleMode::Crop {
            assert_eq!(undo_steps(&s), steps, "already cropped: nothing to undo");
            continue;
        }
        assert_eq!(undo_steps(&s), steps + 1, "{mode:?}: one undo step");
        ex(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc().unwrap(), &doc_before, "{mode:?}: undo restores the fill");
    }
}

#[test]
fn crop_image_takes_the_top_visible_image_fill_or_the_one_named() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    let mut f = fills(&s, layer);
    let image = f[0].clone();
    let mut hidden = image.clone();
    hidden.visible = false;
    // Bottom to top: image, image, solid, hidden image.
    f = vec![image.clone(), image, Paint::solid(figcraft_color::Color::BLACK), hidden];
    ex(&mut s, "node.set", json!({"ids": [layer], "props": {"fills": f}}));
    assert_eq!(ex(&mut s, "image.crop", json!({"ids": [layer]}))["index"], 1, "the top visible image fill");
    let modes =
        |s: &Session| fills(s, layer).iter().map(|p| if let PaintKind::Image(i) = &p.kind { Some(i.scale_mode) } else { None }).collect::<Vec<_>>();
    assert_eq!(modes(&s), [Some(ImageScaleMode::Fill), Some(ImageScaleMode::Crop), None, Some(ImageScaleMode::Fill)]);
    assert_eq!(ex(&mut s, "image.crop", json!({"ids": [layer], "index": 0}))["index"], 0, "an image fill by index");
    assert_eq!(modes(&s)[0], Some(ImageScaleMode::Crop));
    let err = s.execute("image.crop", &json!({"ids": [layer], "index": 2})).unwrap_err().to_string();
    assert!(err.contains("not an image"), "{err}");
    let err = s.execute("image.crop", &json!({"ids": [layer], "index": 9})).unwrap_err().to_string();
    assert!(err.contains("no fill at that index"), "{err}");
}

#[test]
fn crop_image_is_refused_without_one_image_layer() {
    let mut s = Session::new();
    let rect = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 300, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    let layer = image_layer(&mut s);
    let doc = s.doc().unwrap().clone();
    s.ui_requests.clear();
    for (ids, why) in [(json!([rect]), "no image fill"), (json!([rect, layer]), "select one layer")] {
        let err = s.execute("image.crop", &json!({"ids": ids})).unwrap_err();
        assert!(matches!(&err, crate::EngineError::Disabled(..)) && err.to_string().contains(why), "{err}");
    }
    assert_eq!(s.doc().unwrap(), &doc, "nothing changes");
    assert!(s.ui_requests.is_empty(), "no crop mode");
}

/// `image.replace`: the image changes and everything set on the paint stays; a paint that isn't an
/// image becomes one; one undo step. Bytes that aren't an image are refused and nothing changes.
#[test]
fn replacing_an_image_keeps_its_fill_mode_crop_and_adjustments() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    ex(&mut s, "image.crop", json!({"ids": [layer]}));
    ex(&mut s, "image.adjust", json!({"ids": [layer], "filters": {"contrast": 0.25}}));
    let image_of = |s: &Session| match &fills(s, layer)[0].kind {
        PaintKind::Image(i) => i.clone(),
        other => panic!("not an image: {other:?}"),
    };
    let before = image_of(&s);
    let png = |r: u8| {
        let image = image::RgbaImage::from_pixel(10, 10, image::Rgba([r, 0, 0, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
    };
    let r = ex(&mut s, "image.replace", json!({"ids": [layer], "data": png(1)}));
    assert_eq!((r["changed"].clone(), r["width"].clone()), (json!(1), json!(10)), "{r}");
    let after = image_of(&s);
    assert_ne!(after.image, before.image);
    assert_eq!(r["image"], json!(after.image));
    assert_eq!((after.scale_mode, after.crop, after.filters), (ImageScaleMode::Crop, before.crop, before.filters));
    assert!(s.doc().unwrap().images.contains_key(&after.image));
    s.undo().unwrap();
    assert_eq!(image_of(&s).image, before.image, "one undo step");

    // A solid paint at `index` becomes an image filling the layer; a stroke by `target`.
    let solid = crate::params::id_of(
        &ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 300, "width": 40, "height": 40, "props": {"fill": "#ff0000"}}))["id"],
    )
    .unwrap();
    assert!(s.execute("image.replace", &json!({"ids": [solid], "data": png(2)})).is_err(), "no image paint to replace");
    ex(&mut s, "image.replace", json!({"ids": [solid], "index": 0, "data": png(2)}));
    assert!(matches!(&fills(&s, solid)[0].kind, PaintKind::Image(i) if i.scale_mode == ImageScaleMode::Fill));
    ex(&mut s, "node.set", json!({"ids": [solid], "props": {"stroke": "#000000"}}));
    ex(&mut s, "image.replace", json!({"ids": [solid], "target": "stroke", "index": 0, "data": png(3)}));
    assert!(matches!(s.doc().unwrap().node(solid).unwrap().strokes[0].kind, PaintKind::Image(_)));

    // Refused: nothing that decodes, no paint there, neither data nor path.
    let junk = base64::engine::general_purpose::STANDARD.encode(b"not an image");
    let now = fills(&s, solid);
    assert!(s.execute("image.replace", &json!({"ids": [solid], "index": 0, "data": junk})).is_err());
    assert!(s.execute("image.replace", &json!({"ids": [solid], "index": 9, "data": png(4)})).is_err());
    assert!(s.execute("image.replace", &json!({"ids": [solid], "index": 0})).is_err());
    assert_eq!(fills(&s, solid), now);
}

/// `image.replace` reaches a colour style's paint and paint slots (a text range's fill), keeping
/// what is set on the paint, each as one undo step; a layer using the style follows it.
#[test]
fn replacing_an_image_in_a_style_or_a_text_range_keeps_its_settings() {
    let png = |r: u8| {
        let image = image::RgbaImage::from_pixel(6, 6, image::Rgba([r, 9, 0, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
    };
    let image_in = |paint: &Paint| match &paint.kind {
        PaintKind::Image(i) => i.clone(),
        other => panic!("not an image: {other:?}"),
    };
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    set_mode(&mut s, layer, ImageScaleMode::Fit);
    ex(&mut s, "image.adjust", json!({"ids": [layer], "filters": {"tint": 0.5}}));
    let paint = fills(&s, layer)[0].clone();

    // A colour style, and a layer using it.
    let style = ex(&mut s, "style.create", json!({"type": "paint", "name": "Photo", "value": [paint.clone()]}))["id"].as_str().unwrap().to_string();
    let user = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 400, "width": 40, "height": 40}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"ids": [user], "props": {"fillStyle": style}}));
    let style_paint = |s: &Session| match &s.doc().unwrap().style(&style).unwrap().kind {
        figcraft_doc::StyleKind::Paint { paints } => paints[0].clone(),
        _ => panic!("a paint style"),
    };
    let steps = undo_steps(&s);
    ex(&mut s, "image.replace", json!({"style": style, "index": 0, "data": png(1)}));
    let after = image_in(&style_paint(&s));
    assert_ne!(after.image, image_in(&paint).image);
    assert_eq!((after.scale_mode, after.filters), (ImageScaleMode::Fit, image_in(&paint).filters));
    assert_eq!(image_in(&fills(&s, user)[0]).image, after.image, "the layer using the style follows it");
    assert_eq!(undo_steps(&s), steps + 1, "one undo step");

    // A text range's own fill.
    let text = id_of(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 500}))["id"]).unwrap();
    ex(&mut s, "text.style", json!({"id": text, "start": 0, "end": 2, "textFills": [paint.clone()]}));
    let range_fill = |s: &Session, at: usize| s.doc().unwrap().node(text).unwrap().kind.text().unwrap().style_at(at).fills.clone();
    let slot = json!([{"id": text, "fills": true, "index": 0, "range": [0, 2]}]);
    ex(&mut s, "image.replace", json!({"slots": slot, "data": png(2)}));
    let after = image_in(&range_fill(&s, 0).unwrap()[0]);
    assert_ne!(after.image, image_in(&paint).image);
    assert_eq!((after.scale_mode, after.filters), (ImageScaleMode::Fit, image_in(&paint).filters));
    assert!(range_fill(&s, 3).is_none(), "the other characters keep the layer's fill");

    // A range over characters whose image paints differ: each keeps its own settings and fills.
    let mut tiled = paint.clone();
    if let PaintKind::Image(i) = &mut tiled.kind {
        i.scale_mode = ImageScaleMode::Tile;
        i.filters.contrast = -0.5;
    }
    let over = Paint::solid(figcraft_color::Color::BLACK);
    ex(&mut s, "text.style", json!({"id": text, "start": 2, "end": 5, "textFills": [tiled.clone(), over.clone()]}));
    let first = range_fill(&s, 0).unwrap();
    let slot = json!([{"id": text, "fills": true, "index": 0, "range": [0, 5]}]);
    ex(&mut s, "image.replace", json!({"slots": slot, "data": png(4)}));
    let (head, tail) = (range_fill(&s, 0).unwrap(), range_fill(&s, 3).unwrap());
    let (a, b) = (image_in(&head[0]), image_in(&tail[0]));
    assert_eq!(a.image, b.image, "both spans show the new image");
    assert_ne!(a.image, image_in(&first[0]).image);
    assert_eq!((a.scale_mode, a.filters), (image_in(&first[0]).scale_mode, image_in(&first[0]).filters), "the first span keeps its settings");
    assert_eq!((b.scale_mode, b.filters), (ImageScaleMode::Tile, image_in(&tiled).filters), "the second span keeps its own");
    assert_eq!((head.len(), &tail[1]), (1, &over), "each span keeps its other fills");

    // Refused: two ways of naming the paint, no such style, a slot that isn't there.
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("image.replace", &json!({"ids": [layer], "style": style, "data": png(3)})).is_err());
    assert!(s.execute("image.replace", &json!({"style": "nope", "data": png(3)})).is_err());
    let stale = json!([{"id": text, "fills": true, "index": 4, "range": [0, 2]}]);
    assert!(s.execute("image.replace", &json!({"slots": stale, "data": png(3)})).is_err());
    assert_eq!(s.doc().unwrap(), &doc, "nothing changes");
}

/// A double-click on the one selected image layer, as the Move tool gets it: down, up, down, then
/// the double-click.
pub(crate) fn double_click(s: &mut Session, x: f64, y: f64) {
    use crate::tools::{PointerEvent, PointerKind};
    for kind in [PointerKind::Down, PointerKind::Up, PointerKind::Down, PointerKind::DoubleClick, PointerKind::Up] {
        s.pointer(&PointerEvent::at(kind, x, y, 1.0)).unwrap();
    }
}

#[test]
fn a_double_click_on_an_image_crops_it_with_the_fill_open_in_the_picker() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    ex(&mut s, "select.set", json!({"ids": [layer]}));
    let before = pixels(&s, layer);
    s.ui_requests.clear();
    double_click(&mut s, 100.0, 75.0);
    let PaintKind::Image(img) = &fills(&s, layer)[0].kind else { panic!("image fill") };
    assert_eq!(img.scale_mode, ImageScaleMode::Crop, "the image is cropped");
    assert_eq!(pixels(&s, layer), before, "the picture stays where it was");
    assert!(s.ds().unwrap().vector_edit.is_none(), "not the layer's points");
    let asked: Vec<_> = s.ui_requests.iter().filter(|u| u.kind == "image.crop").map(|u| u.data.clone()).collect();
    assert_eq!(asked, vec![json!({"id": layer, "index": 0, "picker": true})], "the fill opens in the picker");
    assert_eq!(s.selection(), vec![layer]);
}

#[test]
fn a_double_click_on_a_shape_without_an_image_still_edits_its_points() {
    let mut s = Session::new();
    let r = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}))["id"]).unwrap();
    ex(&mut s, "select.set", json!({"ids": [r]}));
    s.ui_requests.clear();
    double_click(&mut s, 50.0, 50.0);
    assert!(s.ds().unwrap().vector_edit.is_some(), "a plain shape enters vector edit");
    assert!(s.ui_requests.iter().all(|u| u.kind != "image.crop"));
}
