//! A frame that doesn't clip its content strokes under its children, so a child laid over its edge
//! covers the border (#2931); a clipping frame strokes over them.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeKind, StrokeAlign};

use crate::{Pixmap, View, render_nodes_into};

/// The colour at a point on the top edge of a frame with a black 4px inside stroke, under a red
/// child laid across that edge, the frame clipping its content or not.
fn edge_pixel(clip: bool) -> (u8, u8, u8) {
    let mut d = Document::new("strokes");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "F", 100.0, 100.0, 100.0, 100.0).unwrap();
    let c = d.create(f, NodeKind::Rectangle, "C", 20.0, -10.0, 60.0, 20.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    let n = d.get_mut(f).unwrap();
    (n.clip, n.strokes) = (clip, vec![Paint::solid(Color::BLACK)]);
    (n.stroke.weight, n.stroke.align) = (4.0, StrokeAlign::Inside);
    let mut pix = Pixmap::new(300, 300).unwrap();
    render_nodes_into(&d, &[f], &View { origin: (0.0, 0.0), scale: 1.0, width: 300, height: 300 }, &mut pix);
    let px = pix.pixel(150, 102).unwrap();
    (px.red(), px.green(), px.blue())
}

#[test]
fn an_unclipped_frames_children_cover_its_stroke() {
    let (r, g, b) = edge_pixel(false);
    assert!(r > 200 && g < 50 && b < 50, "the child shows over the border: {:?}", (r, g, b));
}

#[test]
fn a_clipping_frames_stroke_covers_its_children() {
    let (r, g, b) = edge_pixel(true);
    assert!(r < 50 && g < 50 && b < 50, "the border shows over the child: {:?}", (r, g, b));
}
