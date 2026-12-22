//! A double-click on an image layer on the canvas crops its image and opens the image fill in
//! the colour picker, whose Crop paint shows its crop handles on the canvas.

use base64::Engine as _;
use egui::{Event, Modifiers, PointerButton, Pos2};
use figcraft_color::{ImageScaleMode, PaintKind};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::colorpicker::PickerTarget;
use crate::layers_drag_tests::Ui;

/// A selected 200 × 150 image layer.
fn image_layer() -> (Ui, NodeId) {
    let image = image::RgbaImage::from_fn(200, 100, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    let mut s = Session::new();
    let id = s.execute("file.import", &json!({"data": data, "name": "photo.png", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap();
    let id = NodeId(id);
    s.execute("node.set", &json!({"ids": [id], "props": {"height": 150}})).unwrap();
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    (u, id)
}

fn double_click(u: &mut Ui, p: Pos2) {
    let mut events = vec![Event::PointerMoved(p)];
    for _ in 0..2 {
        for pressed in [true, false] {
            events.push(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
    }
    for e in events {
        u.frame(vec![e]);
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

#[test]
fn a_double_click_on_an_image_opens_its_fill_cropped_in_the_picker() {
    let (mut u, id) = image_layer();
    let p = u.app.to_screen(100.0, 75.0);
    double_click(&mut u, p);
    assert_eq!(u.app.ui.picker, Some(PickerTarget::Paint { fills: true, index: 0, ids: vec![id] }), "the image fill is open in the picker");
    assert!(u.app.ui.crop.is_none(), "the picker shows the crop handles; crop mode would close it");
    let doc = u.app.session.doc().unwrap();
    let PaintKind::Image(img) = &doc.node(id).unwrap().fills[0].kind else { panic!("image fill") };
    assert_eq!(img.scale_mode, ImageScaleMode::Crop);
    assert!(u.app.session.ds().unwrap().vector_edit.is_none());
}

/// The image fill's crop and the layer's size.
fn crop_state(u: &Ui, id: NodeId) -> ([f64; 6], f64, f64) {
    let n = u.app.session.doc().unwrap().node(id).unwrap();
    let PaintKind::Image(img) = &n.fills[0].kind else { panic!("image fill") };
    (img.crop.expect("a crop"), n.width, n.height)
}

/// After the double-click the image's corner handles are the picker's own (#3347): its corner
/// outside the layer and its corner on the layer's edge scale the picture inside the layer, which
/// keeps its size and stays selected, with the fill still open in the picker.
#[test]
fn after_a_double_click_the_images_corners_scale_it_inside_the_layer() {
    // A 200 × 100 image filling the 200 × 150 layer is 300 × 150, from x = -50 to x = 250.
    for corner in [(250.0, 150.0), (-50.0, 0.0)] {
        let (mut u, id) = image_layer();
        let middle = u.app.to_screen(100.0, 75.0);
        double_click(&mut u, middle);
        let target = Some(PickerTarget::Paint { fills: true, index: 0, ids: vec![id] });
        assert_eq!(u.app.ui.picker, target);
        let (before, w, h) = crop_state(&u, id);
        let from = u.app.to_screen(corner.0, corner.1);
        let to = from + (from - middle) * 0.2;
        u.drag_to(from, to);
        u.button(to, false);
        u.frame(vec![]);
        let (after, w1, h1) = crop_state(&u, id);
        assert_eq!((w1, h1), (w, h), "{corner:?}: the layer keeps its size");
        assert_ne!(after, before, "{corner:?}: the corner scaled the picture");
        assert_eq!(u.app.session.selection(), vec![id], "{corner:?}: the layer stays selected");
        assert_eq!(u.app.ui.picker, target, "{corner:?}: the fill stays open in the picker");
    }
}

/// A pasted image's picture is its layer's box, so its corners are the layer's (#3347): after the
/// double-click, a corner and a side crop the layer with the picture held still, as in crop mode,
/// and the layer stays selected with its fill open in the picker.
#[test]
fn after_a_double_click_on_a_pasted_image_its_corners_and_sides_crop_it() {
    let (mut u, id) = image_layer();
    u.app.run("node.set", json!({"ids": [id], "props": {"height": 100}}));
    u.frame(vec![]);
    let middle = u.app.to_screen(100.0, 50.0);
    double_click(&mut u, middle);
    let target = Some(PickerTarget::Paint { fills: true, index: 0, ids: vec![id] });
    assert_eq!(u.app.ui.picker, target);
    let (before, ..) = crop_state(&u, id);
    for (from, to, size) in [((200.0, 100.0), (150.0, 75.0), (150.0, 75.0)), ((150.0, 40.0), (120.0, 40.0), (120.0, 75.0))] {
        let (a, b) = (u.app.to_screen(from.0, from.1), u.app.to_screen(to.0, to.1));
        u.drag_to(a, b);
        u.button(b, false);
        u.frame(vec![]);
        let (after, w, h) = crop_state(&u, id);
        assert!((w - size.0).abs() < 1e-6 && (h - size.1).abs() < 1e-6, "{from:?}: cropped to {w} x {h}");
        // The picture is held still: the layer shows the same share of it per pixel, from the same top left.
        assert!((after[0] * 200.0 - before[0] * w).abs() < 1e-6 && (after[3] * 100.0 - before[3] * h).abs() < 1e-6, "{before:?} -> {after:?}");
        assert!((after[4] - before[4]).abs() < 1e-9 && (after[5] - before[5]).abs() < 1e-9, "{before:?} -> {after:?}");
        assert_eq!(u.app.session.selection(), vec![id], "{from:?}: the layer stays selected");
        assert_eq!(u.app.ui.picker, target, "{from:?}: the fill stays open in the picker");
    }
}
