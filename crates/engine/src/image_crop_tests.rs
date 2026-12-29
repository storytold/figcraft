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

/// The image's rectangle on the page `[x0, y0, x1, y1]` (fill 0, an upright crop).
fn image_on_page(s: &Session, id: NodeId) -> [f64; 4] {
    let doc = s.doc().unwrap();
    let n = doc.node(id).unwrap();
    let PaintKind::Image(img) = &n.fills[0].kind else { panic!("image fill") };
    let (x0, y0, x1, y1) = figcraft_color::ImagePaint::crop_rect(img.crop.unwrap());
    let w = doc.world_transform(id);
    let (a, b) = (w * figcraft_geom::Point::new(x0 * n.width, y0 * n.height), w * figcraft_geom::Point::new(x1 * n.width, y1 * n.height));
    [a.x, a.y, b.x, b.y]
}

fn size(s: &Session, id: NodeId) -> (f64, f64) {
    let n = s.doc().unwrap().node(id).unwrap();
    (n.width, n.height)
}

fn close(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// Crop mode's aspect ratios (`image.cropRatio`): the layer's box takes the ratio, on the image,
/// which stays where it is on the page; one undo step each. A ratio that isn't one is refused.
#[test]
fn a_crop_ratio_reshapes_the_box_and_leaves_the_image_in_place() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    ex(&mut s, "image.crop", json!({"ids": [layer]}));
    let image = image_on_page(&s, layer);
    for (ratio, want) in [(json!("1:1"), 1.0), (json!("16:9"), 16.0 / 9.0), (json!(0.5), 0.5), (json!("original"), 2.0)] {
        let steps = undo_steps(&s);
        ex(&mut s, "image.cropRatio", json!({"ids": [layer], "ratio": ratio}));
        let (w, h) = size(&s, layer);
        assert!((w / h - want).abs() < 1e-6, "{ratio}: {w}×{h}");
        assert!(close(image_on_page(&s, layer), image), "{ratio}: the image stays where it is");
        let t = s.doc().unwrap().world_transform(layer);
        let (a, b) = (t * figcraft_geom::Point::ZERO, t * figcraft_geom::Point::new(w, h));
        assert!(
            a.x >= image[0] - 1e-6 && a.y >= image[1] - 1e-6 && b.x <= image[2] + 1e-6 && b.y <= image[3] + 1e-6,
            "{ratio}: the box stays on the image"
        );
        assert_eq!(undo_steps(&s), steps + 1, "{ratio}: one undo step");
    }
    let doc = s.doc().unwrap().clone();
    for bad in [json!("free"), json!("1:0"), json!(-1), json!(null)] {
        assert!(s.execute("image.cropRatio", &json!({"ids": [layer], "ratio": bad})).is_err(), "{bad}");
    }
    assert_eq!(s.doc().unwrap(), &doc, "a refused ratio changes nothing");
}

/// Crop mode's slider (`image.cropZoom`): the image grows within the box, which stays as it is, and
/// keeps covering it; zoom 1 is the image just covering the box. One undo step.
#[test]
fn crop_zoom_scales_the_image_within_the_box() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    ex(&mut s, "image.crop", json!({"ids": [layer]}));
    let (before, boxed, steps) = (image_on_page(&s, layer), size(&s, layer), undo_steps(&s));
    ex(&mut s, "image.cropZoom", json!({"ids": [layer], "zoom": 2}));
    let zoomed = image_on_page(&s, layer);
    assert!(zoomed[2] - zoomed[0] > before[2] - before[0] && zoomed[3] - zoomed[1] > before[3] - before[1], "the image grows");
    assert_eq!(size(&s, layer), boxed, "the box stays");
    assert_eq!(undo_steps(&s), steps + 1, "one undo step");
    ex(&mut s, "image.cropZoom", json!({"ids": [layer], "zoom": 1}));
    let covers = image_on_page(&s, layer);
    assert!(covers[0] <= 1e-6 && covers[1] <= 1e-6 && covers[2] >= boxed.0 - 1e-6 && covers[3] >= boxed.1 - 1e-6, "{covers:?} covers the box");
    assert!((covers[3] - covers[1] - boxed.1).abs() < 1e-6 || (covers[2] - covers[0] - boxed.0).abs() < 1e-6, "just covers it");
    assert!(s.execute("image.cropZoom", &json!({"ids": [layer], "zoom": "big"})).is_err());
}

/// A size bound to a variable lets go of it when a crop ratio reshapes the box, as a resize makes
/// it, so the ratio holds; the variable stays as it was.
#[test]
fn a_crop_ratio_detaches_a_bound_size() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    ex(&mut s, "variable.createCollection", json!({"name": "Tokens"}));
    ex(&mut s, "variable.create", json!({"collection": "Tokens", "name": "side", "type": "number", "value": 200}));
    ex(&mut s, "variable.bind", json!({"ids": [layer], "field": "width", "variable": "side"}));
    ex(&mut s, "image.crop", json!({"ids": [layer]}));
    let variables = s.doc().unwrap().variables.clone();
    let r = ex(&mut s, "image.cropRatio", json!({"ids": [layer], "ratio": "1:1"}));
    let (w, h) = size(&s, layer);
    assert!((w - h).abs() < 1e-6, "square: {w}×{h}");
    assert_eq!((r["width"].as_f64().unwrap(), r["height"].as_f64().unwrap()), (w, h), "it reports the size the layer took");
    assert!(s.doc().unwrap().node(layer).unwrap().bound.is_empty(), "the width lets go of the variable");
    assert_eq!(s.doc().unwrap().variables, variables, "the variable is left alone");
}

/// In auto layout, a box the layer's maximum size won't let it take is refused, for a ratio and
/// for Resize to fit, and nothing changes; one that fits is taken as asked.
#[test]
fn crop_box_edits_the_auto_layout_wont_allow_are_refused() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    let frame = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 300}))["id"]).unwrap();
    ex(&mut s, "node.reparent", json!({"ids": [layer], "parent": frame}));
    ex(&mut s, "node.set", json!({"ids": [frame], "props": {"layout": "horizontal"}}));
    ex(&mut s, "node.set", json!({"ids": [layer], "props": {"maxWidth": 200}}));
    ex(&mut s, "image.crop", json!({"ids": [layer]}));
    let doc = s.doc().unwrap().clone();
    // 16:9 at the box's area and the whole picture are both wider than 200.
    for (cmd, p) in [("image.cropRatio", json!({"ids": [layer], "ratio": "16:9"})), ("image.resizeToFit", json!({"ids": [layer]}))] {
        let err = s.execute(cmd, &p).unwrap_err();
        assert!(matches!(err, crate::EngineError::Disabled(..)) && err.to_string().contains("auto layout"), "{cmd}: {err}");
        assert_eq!(s.doc().unwrap(), &doc, "{cmd}: nothing changes");
    }
    let r = ex(&mut s, "image.cropRatio", json!({"ids": [layer], "ratio": "1:1"}));
    assert_eq!((r["width"].as_f64().unwrap(), r["height"].as_f64().unwrap()), size(&s, layer), "1:1 fits and is taken");
}

/// Crop mode's box edits keep the limits any resize has: a layer in an instance keeps its place
/// (both edits move its box), and a library copy can't be edited. Each is refused and nothing
/// changes.
#[test]
fn crop_box_edits_respect_instances_and_library_copies() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    let frame = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 300}))["id"]).unwrap();
    ex(&mut s, "node.reparent", json!({"ids": [layer], "parent": frame}));
    let main = id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap();
    let instance = id_of(&ex(&mut s, "instance.create", json!({"component": main, "x": 600, "y": 0}))["id"]).unwrap();
    let copy = crate::components::tests::copy_of(&s, instance, layer);
    // Another layer of the file stands for a library copy.
    let remote = image_layer(&mut s);
    let ds = s.ds_mut().unwrap();
    let doc = std::sync::Arc::make_mut(&mut ds.doc);
    let store = doc.ensure_library_store();
    doc.reparent(remote, store, None).unwrap();
    for id in [copy, remote] {
        for (cmd, p) in [("image.cropRatio", json!({"ids": [id], "ratio": "1:1"})), ("image.resizeToFit", json!({"ids": [id]}))] {
            let doc = s.doc().unwrap().clone();
            assert!(s.execute(cmd, &p).is_err(), "{cmd} on {id:?} is refused");
            assert_eq!(s.doc().unwrap(), &doc, "{cmd} on {id:?}: nothing changes");
        }
    }
}

/// Ratios too far out to draw a box for are refused, and nothing changes.
#[test]
fn extreme_crop_ratios_are_refused() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    ex(&mut s, "image.crop", json!({"ids": [layer]}));
    let doc = s.doc().unwrap().clone();
    for ratio in [json!(1e300), json!(1e-300), json!(f64::MAX), json!("1e308:1e-308"), json!("1:inf"), json!("1e-320:1")] {
        assert!(s.execute("image.cropRatio", &json!({"ids": [layer], "ratio": ratio})).is_err(), "{ratio}");
        assert_eq!(s.doc().unwrap(), &doc, "{ratio}: nothing changes");
    }
}

/// Resize to fit (`image.resizeToFit`): the layer takes the image's whole rectangle, so it has the
/// image's proportions and the picture stays where it is on the page. One undo step. A layer
/// without an image fill is refused.
#[test]
fn resize_to_fit_sizes_the_layer_to_the_image() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    ex(&mut s, "image.crop", json!({"ids": [layer]}));
    ex(&mut s, "image.cropRatio", json!({"ids": [layer], "ratio": "1:1"}));
    let (image, steps) = (image_on_page(&s, layer), undo_steps(&s));
    ex(&mut s, "image.resizeToFit", json!({"ids": [layer]}));
    let (w, h) = size(&s, layer);
    assert!(((image[2] - image[0]) / (image[3] - image[1]) - w / h).abs() < 1e-6, "the image's proportions: {w}×{h}");
    assert!(close(image_on_page(&s, layer), image), "the image stays where it is");
    let origin = s.doc().unwrap().world_transform(layer) * figcraft_geom::Point::ZERO;
    assert!((origin.x - image[0]).abs() < 1e-6 && (origin.y - image[1]).abs() < 1e-6, "the box is the image's");
    assert_eq!(undo_steps(&s), steps + 1, "one undo step");
    let rect = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 400, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    let err = s.execute("image.resizeToFit", &json!({"ids": [rect]})).unwrap_err();
    assert!(matches!(err, crate::EngineError::Disabled(..)), "{err}");
}
