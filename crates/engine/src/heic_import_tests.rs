//! HEIC and HEIF photos (what iPhones and Macs take) go into a design like any other image: Place
//! image, a drop on the canvas and File ▸ Open take them. The container's rotation is part of the
//! picture, so a photo turned a quarter in its file comes in upright, the layer at the size it
//! shows at.

use base64::Engine as _;
use figcraft_color::{ImageFilters, PaintKind};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A 64×32 HEIC whose left half is white and right half black, stored turned a quarter
/// counter-clockwise (`irot` 1): it shows 32 wide and 64 tall, black above and white below.
pub(crate) fn turned_photo() -> String {
    let sample = |x: u32, _y: u32| if x < 32 { [235, 128, 128] } else { [16, 128, 128] };
    let mut spec = craft_heif::testdata::Spec::new(64, 32, &sample);
    spec.props.push(craft_heif::testdata::Prop::Irot(1));
    base64::engine::general_purpose::STANDARD.encode(craft_heif::testdata::build(&spec))
}

/// The image layer's size, and the brightness of its picture's top and bottom middles.
fn shown(doc: &Document, id: NodeId) -> ((f64, f64), u8, u8) {
    let node = doc.node(id).unwrap();
    let PaintKind::Image(image) = &node.fills[0].kind else { panic!("an image fill") };
    let pixels = figcraft_render::images::get(&image.image, doc.images.get(&image.image), &ImageFilters::default(), doc.color_profile)
        .expect("the photo decodes");
    assert_eq!((pixels.width(), pixels.height()), (32, 64), "the picture decodes upright");
    let red = |y| pixels.pixel(16, y).unwrap().red();
    ((node.width, node.height), red(8), red(56))
}

#[test]
fn a_heic_photo_placed_or_dropped_comes_in_upright_at_the_size_it_shows() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let id = id_of(&ex(&mut s, "file.import", json!({"data": turned_photo(), "name": "IMG_0001.HEIC", "x": 0, "y": 0}))["id"]).unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(id).unwrap().name, "IMG_0001");
    let (size, top, bottom) = shown(doc, id);
    assert_eq!(size, (32.0, 64.0));
    assert!(top < 40 && bottom > 215, "black above, white below: top {top}, bottom {bottom}");
}

#[test]
fn file_open_takes_a_heic_photo_as_a_file_of_its_own() {
    let mut s = Session::new();
    ex(&mut s, "file.open", json!({"data": turned_photo(), "name": "IMG_0002.heic"}));
    let doc = s.doc().unwrap();
    let id = doc.nodes().find(|n| matches!(n.kind, NodeKind::Rectangle)).expect("the photo's layer").id;
    let (size, top, bottom) = shown(doc, id);
    assert_eq!(size, (32.0, 64.0));
    assert!(top < 40 && bottom > 215, "black above, white below: top {top}, bottom {bottom}");
}
