//! A layer's 3D transform effect in the renderer: the projected layer is what paints, an edge-on
//! or turned-away layer paints nothing, and the ordinary 2D transform stays outside the 3D effect.
//! Scenes are one red 100 × 100 rectangle on a white 200 × 200 view at 1×.

use figcraft_color::Paint;
use figcraft_doc::{Document, Effect, EffectKind, NodeId, Transform3D};
use figcraft_geom::Affine;
use tiny_skia::Pixmap;

use super::paint_behaviour_tests::{hex, page, px, rect, render};

/// The rectangle's painted pixels: (left, top, right, bottom), inclusive.
#[derive(Clone, Copy, Debug)]
struct Ink {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl Ink {
    fn width(&self) -> u32 {
        self.x1 - self.x0 + 1
    }
    fn height(&self) -> u32 {
        self.y1 - self.y0 + 1
    }
}

/// What is not the white page.
fn ink(p: &Pixmap) -> Option<Ink> {
    let mut out: Option<Ink> = None;
    for y in 0..p.height() {
        for x in 0..p.width() {
            if px(p, x, y) == [255, 255, 255] {
                continue;
            }
            out = Some(match out {
                Some(b) => Ink { x0: b.x0.min(x), y0: b.y0.min(y), x1: b.x1.max(x), y1: b.y1.max(y) },
                None => Ink { x0: x, y0: y, x1: x, y1: y },
            });
        }
    }
    out
}

/// A 100 × 100 red rectangle at (50, 50).
fn scene() -> (Document, NodeId) {
    let (mut d, p) = page();
    let r = rect(&mut d, p, (50.0, 50.0, 100.0, 100.0), vec![Paint::solid(hex("FF0000"))]);
    (d, r)
}

/// Replace `id`'s effects with one visible 3D transform.
fn set_3d(d: &mut Document, id: NodeId, rotation: [f64; 3], origin: [f64; 2], backface: bool) {
    let effect = Effect { kind: EffectKind::Transform3D(Transform3D { rotation, depth: 0.0, origin, backface }), visible: true };
    d.get_mut(id).unwrap().effects = vec![effect];
}

/// Turn `id` by `degrees` about its own centre (the ordinary 2D rotation).
fn turn_2d(d: &mut Document, id: NodeId, degrees: f64) {
    let n = d.get_mut(id).unwrap();
    let (cx, cy) = (n.width / 2.0, n.height / 2.0);
    n.transform = n.transform * Affine::translate((cx, cy)) * Affine::rotate(degrees.to_radians()) * Affine::translate((-cx, -cy));
}

#[test]
fn an_x_rotation_foreshortens_the_painted_area() {
    let (mut d, r) = scene();
    let flat = ink(&render(&d)).expect("the plain rectangle paints");
    set_3d(&mut d, r, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    let tilted = ink(&render(&d)).expect("a 45° front face paints");
    // Orthographic, about the centre: the width stays, the height is the cosine.
    assert!(tilted.width().abs_diff(flat.width()) <= 1, "{tilted:?} against {flat:?}: the width stays");
    assert!(tilted.height() * 10 < flat.height() * 8, "{tilted:?}: 45° is shorter than 80% of {flat:?}");
    // The export frames the projected layer, not its 2D box.
    let exported = crate::render_node(&d, r, 1.0).expect("an export of the layer");
    assert_eq!(exported.width(), flat.width(), "the export keeps the width");
    assert!(exported.height() < flat.height(), "the export takes the projected height");
}

#[test]
fn an_edge_on_layer_paints_nothing() {
    let (mut d, r) = scene();
    // Backface shown or hidden, an edge-on layer has no front face to see.
    for backface in [true, false] {
        set_3d(&mut d, r, [90.0, 0.0, 0.0], [50.0, 50.0], backface);
        assert!(ink(&render(&d)).is_none(), "X = 90° with backface {backface}");
    }
}

#[test]
fn a_half_turn_shows_the_back_face_only_when_allowed() {
    let (mut d, r) = scene();
    let flat = ink(&render(&d)).expect("the plain rectangle paints");
    set_3d(&mut d, r, [180.0, 0.0, 0.0], [50.0, 50.0], true);
    let back = ink(&render(&d)).expect("X = 180° with its back face shown still paints");
    // The square is symmetric: a half turn about its centre paints the same area, upside down.
    assert!(back.width().abs_diff(flat.width()) <= 1, "{back:?} against {flat:?}: the width stays");
    assert!(back.height().abs_diff(flat.height()) <= 1, "{back:?} against {flat:?}: the height stays");
    set_3d(&mut d, r, [180.0, 0.0, 0.0], [50.0, 50.0], false);
    assert!(ink(&render(&d)).is_none(), "backface off hides the turned-away face");
}

#[test]
fn a_2d_rotation_composes_outside_the_3d_effect() {
    let (mut d, r) = scene();
    turn_2d(&mut d, r, 30.0);
    let turned = ink(&render(&d)).expect("the 2D-turned rectangle paints");
    set_3d(&mut d, r, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    let both = ink(&render(&d)).expect("the turned and tilted rectangle paints");
    // The tilt follows the layer's turned local vertical, so the result is narrower than the turn
    // alone; a page-vertical compression after the turn would leave the width unchanged.
    assert!(both.width() + 5 < turned.width(), "{both:?} against {turned:?}: the local vertical's tilt narrows the turn");
    assert!(both.height() + 5 < turned.height(), "{both:?} against {turned:?}: the tilt shortens the turn");
    // It is not just the tilt either: the 2D turn still widens and lengthens the projection.
    let (mut only3d, r3) = scene();
    set_3d(&mut only3d, r3, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    let tilted = ink(&render(&only3d)).expect("the tilted rectangle paints");
    assert!(both.width() > tilted.width() + 5, "{both:?} against {tilted:?}: the 2D turn still widens it");
    assert!(both.height() > tilted.height() + 5, "{both:?} against {tilted:?}: the 2D turn still lengthens it");
}

#[test]
fn the_origin_moves_where_the_projection_pivots() {
    let (mut d, r) = scene();
    set_3d(&mut d, r, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    let centre = ink(&render(&d)).expect("a centre-origin tilt paints");
    set_3d(&mut d, r, [45.0, 0.0, 0.0], [50.0, 0.0], true);
    let top = ink(&render(&d)).expect("a top-origin tilt paints");
    // Pivoting on the top edge keeps the top edge where it was: the compressed face hangs below it.
    assert!(top.y0 + 8 < centre.y0, "{top:?} against {centre:?}: the top edge stays put");
    assert!(top.y1 + 8 < centre.y1, "{top:?} against {centre:?}: the whole face moves up");
    assert!(top.x0.abs_diff(centre.x0) <= 1, "{top:?} against {centre:?}: x does not move");
    assert!(top.height().abs_diff(centre.height()) <= 2, "{top:?} against {centre:?}: the same projected height");
}
