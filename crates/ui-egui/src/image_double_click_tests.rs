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
