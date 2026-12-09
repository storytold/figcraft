//! `image.vectorize` (Object ▸ Vectorize, the right-click menu): an image layer becomes a group of
//! filled vector layers in its place, drawing what the image did, as one undo step; transparent
//! areas get no shape; the original can be kept hidden; layers without an image are refused.

use base64::Engine as _;
use figcraft_color::PaintKind;
use figcraft_doc::{NodeId, NodeKind};
use figcraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A 120 × 80 picture, clear in its top 20 rows, red on the left and blue on the right below,
/// placed at (50, 40) and stretched to 240 × 160.
fn image_layer(s: &mut Session) -> NodeId {
    let image = image::RgbaImage::from_fn(120, 80, |x, y| match (x, y) {
        (_, y) if y < 20 => image::Rgba([0, 0, 0, 0]),
        (x, _) if x < 60 => image::Rgba([230, 20, 20, 255]),
        _ => image::Rgba([20, 30, 220, 255]),
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    let id = id_of(&ex(s, "file.import", json!({"data": data, "name": "art.png", "x": 50, "y": 40}))["id"]).unwrap();
    ex(s, "node.set", json!({"ids": [id], "props": {"width": 240, "height": 160}}));
    id
}

/// The colour drawn at page point (x, y) by `ids`.
fn color_at(s: &Session, ids: &[NodeId], x: f64, y: f64) -> [u8; 4] {
    let pix = figcraft_render::render_area(s.doc().unwrap(), ids, Rect::new(x, y, x + 1.0, y + 1.0), 1.0).unwrap();
    let d = pix.data();
    [d[0], d[1], d[2], d[3]]
}

#[test]
fn an_image_becomes_a_group_of_colour_layers_drawing_the_same_as_one_undo_step() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    let page = s.ds().unwrap().page;
    let steps = s.ds().unwrap().history.undo.len();
    let r = ex(&mut s, "image.vectorize", json!({"ids": [layer], "colors": 4}));
    let group = id_of(&r["ids"][0]).unwrap();
    let doc = s.doc().unwrap();
    assert!(!doc.contains(layer), "the image layer is replaced");
    let g = doc.node(group).unwrap();
    assert!(matches!(g.kind, NodeKind::Group) && g.parent == Some(page));
    assert_eq!(g.children.len(), 2, "red and blue, not the blend along their edge");
    assert!(g.children.iter().all(|c| matches!(doc.node(*c).unwrap().kind, NodeKind::Vector { .. })));
    assert!(doc.node(*g.children.first().unwrap()).unwrap().fills.iter().all(|f| matches!(f.kind, PaintKind::Solid { .. })));
    // Where it was, without the clear top quarter.
    let b = doc.world_bounds(group).unwrap();
    assert!((b.x0 - 50.0).abs() < 2.0 && (b.x1 - 290.0).abs() < 2.0 && (b.y1 - 200.0).abs() < 2.0, "{b:?}");
    assert!((b.y0 - 80.0).abs() < 2.0, "nothing traced in the clear rows: {b:?}");
    // It draws what the image drew.
    let red = color_at(&s, &[group], 100.0, 150.0);
    let blue = color_at(&s, &[group], 250.0, 150.0);
    assert!(red[0] > 200 && red[2] < 60 && red[3] == 255, "{red:?}");
    assert!(blue[2] > 200 && blue[0] < 60 && blue[3] == 255, "{blue:?}");
    assert_eq!(color_at(&s, &[group], 150.0, 60.0)[3], 0, "the clear area stays clear");
    assert_eq!(s.selection().to_vec(), vec![group]);
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    ex(&mut s, "edit.undo", json!({}));
    let doc = s.doc().unwrap();
    assert!(doc.contains(layer) && !doc.contains(group), "undo brings the image back");
}

#[test]
fn keep_original_hides_the_image_under_the_result() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    let r = ex(&mut s, "image.vectorize", json!({"ids": [layer], "keepOriginal": true, "colors": 1}));
    let group = id_of(&r["ids"][0]).unwrap();
    let doc = s.doc().unwrap();
    assert!(!doc.node(layer).unwrap().visible, "kept, hidden");
    assert_eq!(doc.node(group).unwrap().children.len(), 1, "one colour asked for");
    assert!(doc.index_in_parent(group) > doc.index_in_parent(layer), "the result sits above it");
}

#[test]
fn layers_without_an_image_and_bad_options_are_refused() {
    let mut s = Session::new();
    let layer = image_layer(&mut s);
    let rect = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10}))["id"]).unwrap();
    let page = s.ds().unwrap().page;
    let before = s.doc().unwrap().node(page).unwrap().children.clone();
    for p in [json!({"ids": [rect]}), json!({"ids": [layer, rect]}), json!({"ids": [layer], "colors": 0}), json!({"ids": [layer], "detail": 2})] {
        assert!(s.execute("image.vectorize", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc().unwrap().node(page).unwrap().children, before, "nothing changed");
}
