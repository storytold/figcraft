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
fn file_open_takes_an_avif_as_a_file_of_its_own() {
    let mut s = Session::new();
    ex(&mut s, "file.open", json!({"data": QUADRANTS, "name": "photo.avif"}));
    assert_shows_the_picture(&s);
}

#[test]
fn a_cropped_avif_charges_the_canvas_and_stores_the_display_size() {
    use crate::cmd::edit::design_images::validate_raster;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    // Give the synthetic 33 by 17 fixture above a centred 9 by 5 clean aperture.
    // Replace its 19-byte colour property with a 40-byte crop at the same index.
    let mut bytes = STANDARD.decode(QUADRANTS).unwrap();
    assert_eq!(&bytes[243..247], b"colr");
    let mut crop = Vec::from(*b"\0\0\0\x28clap");
    for v in [9u32, 1, 5, 1, 0, 1, 0, 1] {
        crop.extend(v.to_be_bytes());
    }
    bytes.splice(239..258, crop);
    // Grow meta, iprp and ipco, and move the iloc extent past the new property.
    for offset in [32, 175, 183, 127] {
        let field = &mut bytes[offset..offset + 4];
        let old = u32::from_be_bytes(field[..].try_into().unwrap());
        field.copy_from_slice(&(old + 21).to_be_bytes());
    }
    let (_, w, h) = figcraft_format::prepare_image(bytes.clone()).unwrap();
    assert_eq!((w, h), (9, 5));
    let mut pixels = 33 * 17 - 1;
    assert!(validate_raster(&bytes, &mut pixels).is_err());
    let mut pixels = 33 * 17;
    validate_raster(&bytes, &mut pixels).unwrap();
    assert_eq!(pixels, 0);
    let mut batch = 2 * 33 * 17 - 1;
    validate_raster(&bytes, &mut batch).unwrap();
    assert_eq!(batch, 33 * 17 - 1);
    assert!(validate_raster(&bytes, &mut batch).is_err());
}
