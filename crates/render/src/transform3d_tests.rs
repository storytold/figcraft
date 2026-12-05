//! A layer's 3D transform effect in the renderer: the projected layer is what paints, an edge-on
//! or turned-away layer paints nothing, the ordinary 2D transform stays outside the 3D effect, and
//! overlapping 3D layers paint by the projected Z of their centres, farthest first.
//! Scenes are one red 100 × 100 rectangle on a white 200 × 200 view at 1×, unless a test says
//! otherwise.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, MaskType, NodeId, NodeKind, Transform3D};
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

/// Whether two renders differ in any pixel.
fn differs(a: &Pixmap, b: &Pixmap) -> bool {
    (0..a.height()).any(|y| (0..a.width()).any(|x| px(a, x, y) != px(b, x, y)))
}

/// A 100 × 100 red rectangle at (50, 50).
fn scene() -> (Document, NodeId) {
    let (mut d, p) = page();
    let r = rect(&mut d, p, (50.0, 50.0, 100.0, 100.0), vec![Paint::solid(hex("FF0000"))]);
    (d, r)
}

/// A 100 × 100 parent frame at (50, 50) with a red 100 × 100 child filling its box.
fn nested_scene() -> (Document, NodeId, NodeId) {
    let (mut d, p) = page();
    let parent = d.create(p, NodeKind::Frame, "F", 50.0, 50.0, 100.0, 100.0).unwrap();
    let child = rect(&mut d, parent, (0.0, 0.0, 100.0, 100.0), vec![Paint::solid(hex("FF0000"))]);
    (d, parent, child)
}

/// Replace `id`'s effects with one visible 3D transform.
fn set_3d(d: &mut Document, id: NodeId, rotation: [f64; 3], origin: [f64; 2], backface: bool) {
    let effect = Effect { kind: EffectKind::Transform3D(Transform3D { rotation, depth: 0.0, origin, backface }), visible: true };
    d.get_mut(id).unwrap().effects = vec![effect];
}

/// Give `id` a visible 3D transform that only moves it along local Z by `depth`.
fn set_depth(d: &mut Document, id: NodeId, depth: f64) {
    let effect =
        Effect { kind: EffectKind::Transform3D(Transform3D { rotation: [0.0; 3], depth, origin: [50.0, 50.0], backface: true }), visible: true };
    d.get_mut(id).unwrap().effects = vec![effect];
}

/// Keep `id`'s 3D children in its own space, or flatten them onto its plane.
fn preserve_3d(d: &mut Document, id: NodeId, on: bool) {
    d.get_mut(id).unwrap().preserve_3d = on;
}

/// A colour's painted RGB.
fn rgb(h: &str) -> [u8; 3] {
    let [r, g, b, _] = hex(h).to_rgba8();
    [r, g, b]
}

/// A group on the page holding a red 300 × 300 rectangle at (0, 0) and a blue one at (100, 100):
/// they overlap over the middle of the 200 × 200 view, red first in document order.
fn overlapping_scene() -> (Document, NodeId, NodeId) {
    let (mut d, p) = page();
    let g = d.create(p, NodeKind::Group, "G", 0.0, 0.0, 300.0, 300.0).unwrap();
    let red = rect(&mut d, g, (0.0, 0.0, 300.0, 300.0), vec![Paint::solid(hex("FF0000"))]);
    let blue = rect(&mut d, g, (100.0, 100.0, 300.0, 300.0), vec![Paint::solid(hex("0000FF"))]);
    (d, red, blue)
}

/// The page through the canvas path ([`crate::render_view_single`]) on a white 200 × 200 view at 1×.
fn render_page(d: &Document, page: NodeId) -> Pixmap {
    let view = crate::View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 200 };
    crate::render_view_single(d, page, &view, &crate::Options { background: Some(Color::WHITE), ..Default::default() }).expect("a page render")
}

/// A red 300 × 300 layer under one group and a blue one under another group, both groups at the
/// page origin: the layers overlap over the middle of the 200 × 200 view.
fn different_parents_scene() -> (Document, NodeId, NodeId) {
    let (mut d, p) = page();
    let a = d.create(p, NodeKind::Group, "A", 0.0, 0.0, 300.0, 300.0).unwrap();
    let red = rect(&mut d, a, (0.0, 0.0, 300.0, 300.0), vec![Paint::solid(hex("FF0000"))]);
    let b = d.create(p, NodeKind::Group, "B", 0.0, 0.0, 300.0, 300.0).unwrap();
    let blue = rect(&mut d, b, (100.0, 100.0, 300.0, 300.0), vec![Paint::solid(hex("0000FF"))]);
    (d, red, blue)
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

#[test]
fn a_parents_3d_transform_projects_its_child_the_same_amount() {
    let (mut d, parent, _child) = nested_scene();
    let flat = ink(&render(&d)).expect("the flat child paints");
    set_3d(&mut d, parent, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    let through_parent = ink(&render(&d)).expect("the child under a tilted parent paints");
    // The reference is the same rectangle with the parent's tilt on its own layer: a parent
    // carries its child in its projection rather than flattening it back onto the page.
    let (mut alone, r) = scene();
    set_3d(&mut alone, r, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    let alone = ink(&render(&alone)).expect("the tilted rectangle paints");
    assert!(through_parent.height() + 10 < flat.height(), "{through_parent:?} against {flat:?}: the parent's tilt shortens the child");
    assert!(through_parent.width().abs_diff(alone.width()) <= 1, "{through_parent:?} against {alone:?}: the same width as the parent alone");
    assert!(through_parent.height().abs_diff(alone.height()) <= 2, "{through_parent:?} against {alone:?}: the same height as the parent alone");
}

#[test]
fn a_childs_own_3d_transform_composes_inside_the_parents() {
    let (mut d, parent, child) = nested_scene();
    set_3d(&mut d, parent, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    let parent_only = render(&d);
    set_3d(&mut d, child, [0.0, 45.0, 0.0], [50.0, 50.0], true);
    let preserved = render(&d);
    // Composing the two rotations in 3D keeps a different visible face than flattening the child
    // into the parent's already-projected plane, even where both cover the same bounds.
    preserve_3d(&mut d, parent, false);
    let flattened = render(&d);
    assert!(differs(&preserved, &flattened), "preserving 3D composes the child's rotation before projecting");
    assert!(differs(&preserved, &parent_only), "the child's own tilt changes the face");
}

#[test]
fn two_tilts_about_the_same_axis_are_edge_on_when_preserved() {
    let (mut d, parent, child) = nested_scene();
    set_3d(&mut d, parent, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    set_3d(&mut d, child, [45.0, 0.0, 0.0], [50.0, 50.0], true);
    assert!(ink(&render(&d)).is_none(), "two 45° X tilts compose to 90°: the child is edge-on");
    preserve_3d(&mut d, parent, false);
    assert!(ink(&render(&d)).is_some(), "flattening each layer multiplies their cosines instead");
}

#[test]
fn a_hidden_parent_hides_its_whole_subtree() {
    let (mut d, parent, _child) = nested_scene();
    set_3d(&mut d, parent, [180.0, 0.0, 0.0], [50.0, 50.0], true);
    assert!(ink(&render(&d)).is_some(), "with its back face shown the parent carries the child");
    set_3d(&mut d, parent, [180.0, 0.0, 0.0], [50.0, 50.0], false);
    assert!(ink(&render(&d)).is_none(), "a parent turned away with its back face hidden hides the child");
}

#[test]
fn a_childs_backface_setting_does_not_resurrect_a_hidden_parent() {
    let (mut d, parent, child) = nested_scene();
    // The child would paint inside the flat parent: its own half turn allows the back face.
    set_3d(&mut d, child, [180.0, 0.0, 0.0], [50.0, 50.0], true);
    assert!(ink(&render(&d)).is_some(), "the child paints when the parent is not hidden");
    set_3d(&mut d, parent, [180.0, 0.0, 0.0], [50.0, 50.0], false);
    assert!(ink(&render(&d)).is_none(), "the child's back face setting does not override the hidden parent");
}

#[test]
fn without_3d_document_order_is_unchanged() {
    let (d, _red, _blue) = overlapping_scene();
    assert_eq!(px(&render(&d), 150, 150), rgb("0000FF"), "the later layer paints over the earlier one");
}

#[test]
fn a_nearer_3d_layer_paints_over_a_farther_one() {
    let (mut d, red, blue) = overlapping_scene();
    // Depth 100 is nearer the viewer than depth 0, so the red layer comes forward over the blue
    // one that is later in document order.
    set_depth(&mut d, red, 100.0);
    set_depth(&mut d, blue, 0.0);
    let p = render(&d);
    assert_eq!(px(&p, 150, 150), rgb("FF0000"), "the Depth 100 layer paints over the Depth 0 one");
    assert_eq!(px(&p, 50, 50), rgb("FF0000"), "the red layer still paints where they don't overlap");
}

#[test]
fn swapping_depths_flips_which_layer_is_seen() {
    let (mut d, red, blue) = overlapping_scene();
    set_depth(&mut d, red, 100.0);
    set_depth(&mut d, blue, 0.0);
    assert_eq!(px(&render(&d), 150, 150), rgb("FF0000"), "red is nearest");
    set_depth(&mut d, red, 0.0);
    set_depth(&mut d, blue, 100.0);
    assert_eq!(px(&render(&d), 150, 150), rgb("0000FF"), "with the depths swapped, blue is nearest");
}

#[test]
fn equal_depth_keeps_document_order() {
    let (mut d, red, blue) = overlapping_scene();
    set_depth(&mut d, red, 50.0);
    set_depth(&mut d, blue, 50.0);
    assert_eq!(px(&render(&d), 150, 150), rgb("0000FF"), "equal Z draws in document order, so blue stays on top");
}

#[test]
fn top_level_page_layers_paint_in_depth_order() {
    // The page's own children draw one by one in the canvas and export paths, not through a
    // parent's `draw_children`: they have to sort the same way.
    let (mut d, p) = page();
    let red = rect(&mut d, p, (0.0, 0.0, 300.0, 300.0), vec![Paint::solid(hex("FF0000"))]);
    let blue = rect(&mut d, p, (100.0, 100.0, 300.0, 300.0), vec![Paint::solid(hex("0000FF"))]);
    assert_eq!(px(&render_page(&d, p), 150, 150), rgb("0000FF"), "without 3D the later top-level layer is on top");
    set_depth(&mut d, red, 100.0);
    set_depth(&mut d, blue, 0.0);
    assert_eq!(px(&render_page(&d, p), 150, 150), rgb("FF0000"), "the Depth 100 top-level layer paints over the Depth 0 one");
    // Drawn as a list, as the export and test paths do, the page's children keep that order.
    assert_eq!(px(&render(&d), 150, 150), rgb("FF0000"), "top-level layers keep the depth order when drawn as a list");
}

#[test]
fn different_parents_keep_the_callers_order() {
    // Local centre Z orders siblings only: a selection or export drawing layers from different
    // frames keeps the order it was given.
    let (mut d, red, blue) = different_parents_scene();
    set_depth(&mut d, red, 100.0);
    set_depth(&mut d, blue, 0.0);
    let draw = |ids: &[NodeId]| {
        let mut pix = Pixmap::new(200, 200).unwrap();
        pix.fill(tiny_skia::Color::WHITE);
        let view = crate::View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 200 };
        crate::render_nodes_into(&d, ids, &view, &mut pix);
        px(&pix, 150, 150)
    };
    // Red's local Z is nearer, but the caller passes it first: blue paints last, on top.
    assert_eq!(draw(&[red, blue]), rgb("0000FF"), "layers under different parents keep the caller's order");
    assert_eq!(draw(&[blue, red]), rgb("FF0000"), "the last layer passed paints on top");
}

#[test]
fn a_masked_run_draws_its_content_in_depth_order() {
    let (mut d, p) = page();
    let g = d.create(p, NodeKind::Group, "G", 0.0, 0.0, 300.0, 300.0).unwrap();
    let mask = rect(&mut d, g, (0.0, 0.0, 300.0, 300.0), vec![Paint::solid(hex("808080"))]);
    {
        let n = d.get_mut(mask).unwrap();
        n.is_mask = true;
        n.mask_type = MaskType::Alpha;
    }
    let red = rect(&mut d, g, (0.0, 0.0, 300.0, 300.0), vec![Paint::solid(hex("FF0000"))]);
    let blue = rect(&mut d, g, (100.0, 100.0, 300.0, 300.0), vec![Paint::solid(hex("0000FF"))]);
    set_depth(&mut d, red, 100.0);
    set_depth(&mut d, blue, 0.0);
    assert_eq!(px(&render(&d), 150, 150), rgb("FF0000"), "the masked content is depth-sorted too: red is nearest");
}
