//! AVIF images go into a design like any other image: Place image, a drop on the canvas and
//! File ▸ Open take them (#2996).

use figcraft_color::{ImageFilters, PaintKind};
use figcraft_doc::NodeKind;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

/// A lossless 33×17 AVIF in four quadrants, red top left and near-white bottom right: craft-libs'
/// `image-codecs/tests/fixtures/avif/quad-444-gbr-lossless.avif`, encoded by libaom (FFmpeg 7.1)
/// from a synthetic source; that folder's README has the command.
const QUADRANTS: &str = "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUEAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAA4AAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAAhAAAAEQAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EgAAAAAAATY29scm5jbHgAAgACAACAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAABAbWRhdAoIOBUgg2gIaAEyLEQAAPBl1mwAY47rU0bn0MqbLwKzpmAOX4eSQsP3YlHgdMvPmMfH3uyYftCU";

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The layer is the picture's size and draws its pixels: red top left, near-white bottom right.
fn assert_shows_the_picture(s: &Session) {
    let doc = s.doc().unwrap();
    let node = doc.nodes().find(|n| matches!(n.kind, NodeKind::Rectangle)).expect("the image's layer");
    assert_eq!((node.width, node.height), (33.0, 17.0));
    let PaintKind::Image(image) = &node.fills[0].kind else { panic!("an image fill") };
    let pixels = figcraft_render::images::get(&image.image, doc.images.get(&image.image), &ImageFilters::default(), doc.color_profile)
        .expect("the AVIF decodes");
    let (red, white) = (pixels.pixel(2, 2).unwrap(), pixels.pixel(30, 15).unwrap());
    assert!(red.red() > 2 * red.green() && red.red() > 2 * red.blue(), "red top left: {red:?}");
    assert!(white.red().min(white.green()).min(white.blue()) > 200, "near-white bottom right: {white:?}");
}

#[test]
fn an_avif_placed_or_dropped_comes_in_as_an_image_layer() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let id = id_of(&ex(&mut s, "file.import", json!({"data": QUADRANTS, "name": "photo.avif", "x": 0, "y": 0}))["id"]).unwrap();
    assert_eq!(s.doc().unwrap().node(id).unwrap().name, "photo");
    assert_shows_the_picture(&s);
}

#[test]
fn comment_attachment_shares_avif_pixels_as_a_portable_png() {
    let mut session = Session::new();
    let post = ex(&mut session, "comment.add", json!({"x": 0, "y": 0, "attachments": [{"name":"photo.avif", "data":QUADRANTS}]}));
    let doc = session.doc().unwrap();
    let attachment = &doc.comment(post["id"].as_u64().unwrap()).unwrap().first.attachments[0];
    let bytes = doc.images[&attachment.image].bytes().unwrap();
    let pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap().to_rgb8();
    assert_eq!(pixels.dimensions(), (33, 17));
    let [r, g, b] = pixels.get_pixel(2, 2).0;
    assert!(r > 200 && g < 80 && b < 80);
}

#[test]
fn file_open_takes_an_avif_as_a_file_of_its_own() {
    let mut s = Session::new();
    ex(&mut s, "file.open", json!({"data": QUADRANTS, "name": "photo.avif"}));
    assert_shows_the_picture(&s);
}
