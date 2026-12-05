//! 3D transform composition: identity effects change nothing, the 2D transform stays outside the
//! 3D one, back faces and edge-on views are hidden, and render bounds, hit testing and the marquee
//! follow the projected shape. The helper the depth order sorts by reports each layer's projected
//! centre Z, and picking follows the same direct-child depth order the renderer paints in (a
//! visible mask keeps document order).

use crate::*;
use figcraft_geom::{Point, Rect};

/// A visible effect carrying `t`.
fn effect(t: Transform3D) -> Effect {
    Effect { kind: EffectKind::Transform3D(t), visible: true }
}

fn rotation(x: f64, y: f64, z: f64) -> Transform3D {
    Transform3D { rotation: [x, y, z], ..Transform3D::default() }
}

/// A standalone rectangle with one 3D effect.
fn rect_with(t: Transform3D) -> Node {
    let mut n = Node::new(NodeId(1), NodeKind::Rectangle, "Rect", 200.0, 100.0);
    n.effects.push(effect(t));
    n
}

/// A page with one 200 × 100 rectangle at (100, 100), and the rectangle's id.
fn rect_doc() -> (Document, NodeId) {
    let mut d = Document::new("3d");
    let page = d.first_page().unwrap();
    let r = d.create(page, NodeKind::Rectangle, "Rect", 100.0, 100.0, 200.0, 100.0).unwrap();
    (d, r)
}

/// A page with two overlapping 300 × 300 rectangles: `first` at (0, 0) and `second` at
/// (100, 100), in document order.
fn overlapping_rects() -> (Document, NodeId, NodeId, NodeId) {
    let mut d = Document::new("3d depth");
    let page = d.first_page().unwrap();
    let first = d.create(page, NodeKind::Rectangle, "First", 0.0, 0.0, 300.0, 300.0).unwrap();
    let second = d.create(page, NodeKind::Rectangle, "Second", 100.0, 100.0, 300.0, 300.0).unwrap();
    (d, page, first, second)
}

/// A 3D effect that only moves a layer along local Z by `depth`.
fn at_depth(depth: f64) -> Transform3D {
    Transform3D { depth, ..Transform3D::default() }
}

#[test]
fn identity_3d_effect_leaves_the_render_transform_alone() {
    let (mut d, r) = rect_doc();
    let flat = d.world_transform(r);
    d.get_mut(r).unwrap().effects.push(effect(Transform3D::default()));
    assert_eq!(d.world_render_transform(r), flat);
    assert_eq!(d.parent_render_transform(r), Affine::IDENTITY);
    assert!(!d.node(r).unwrap().transform_3d_hidden());
}

#[test]
fn x_rotation_changes_the_render_transform_but_not_the_2d_one() {
    let (mut d, r) = rect_doc();
    let flat = d.world_transform(r);
    d.get_mut(r).unwrap().effects.push(effect(rotation(45.0, 0.0, 0.0)));
    assert_eq!(d.world_transform(r), flat);
    assert_ne!(d.world_render_transform(r), flat);
}

#[test]
fn two_d_rotation_stays_outside_the_3d_effect() {
    let (mut d, r) = rect_doc();
    let two_d = Affine::rotate(std::f64::consts::FRAC_PI_6); // 30°
    d.get_mut(r).unwrap().transform = two_d;
    let rotated = d.world_transform(r);
    d.get_mut(r).unwrap().effects.push(effect(rotation(45.0, 0.0, 0.0)));
    let local_3d = d.node(r).unwrap().transform_3d_affine();
    let both = d.world_render_transform(r);
    // The 3D effect acts in the layer's local space, inside the 2D rotation.
    assert_eq!(both, rotated * local_3d);
    assert_ne!(both, local_3d * rotated);
    // Its compression follows the layer's rotated local vertical, not the page's.
    let down = |xf: Affine| {
        let a = xf * Point::new(100.0, 0.0);
        let b = xf * Point::new(100.0, 100.0);
        (b - a).hypot()
    };
    assert!(down(both) < down(rotated));
}

#[test]
fn back_faces_and_edge_on_views_are_hidden() {
    // Backface off hides the face turned away at 180°; backface on (the default) shows it.
    assert!(rect_with(Transform3D { backface: false, ..rotation(180.0, 0.0, 0.0) }).transform_3d_hidden());
    assert!(!rect_with(rotation(180.0, 0.0, 0.0)).transform_3d_hidden());
    // At 90° the face is edge-on: nothing to draw whatever backface says.
    assert!(rect_with(rotation(90.0, 0.0, 0.0)).transform_3d_hidden());
    assert!(rect_with(Transform3D { backface: false, ..rotation(90.0, 0.0, 0.0) }).transform_3d_hidden());

    // No effect, or no visible one, hides nothing.
    let mut nothing = Node::new(NodeId(1), NodeKind::Rectangle, "Rect", 200.0, 100.0);
    assert!(!nothing.transform_3d_hidden());
    let mut invisible = effect(Transform3D { backface: false, ..rotation(180.0, 0.0, 0.0) });
    invisible.visible = false;
    nothing.effects.push(invisible);
    assert!(!nothing.transform_3d_hidden());

    // The first visible 3D effect is the one used.
    let mut two = rect_with(rotation(45.0, 0.0, 0.0));
    two.effects.push(effect(rotation(180.0, 0.0, 0.0)));
    assert!(!two.transform_3d_hidden());
}

#[test]
fn render_bounds_follow_a_3d_rotation() {
    let (mut d, r) = rect_doc();
    let flat = d.world_bounds(r).unwrap();
    d.get_mut(r).unwrap().effects.push(effect(rotation(45.0, 0.0, 0.0)));
    assert_eq!(d.world_bounds(r).unwrap(), flat);
    let projected = d.world_render_bounds(r).unwrap();
    // The tilt about the centre shortens the height and keeps the width and place.
    assert!(projected.height() < flat.height());
    assert!((projected.width() - flat.width()).abs() < 1e-9);
    assert!((projected.center().y - flat.center().y).abs() < 1e-9);
}

#[test]
fn a_parent_3d_effect_carries_its_children() {
    let mut d = Document::new("3d");
    let page = d.first_page().unwrap();
    let f = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 400.0, 300.0).unwrap();
    let r = d.create(f, NodeKind::Rectangle, "Rect", 100.0, 100.0, 200.0, 100.0).unwrap();
    let flat = d.world_transform(r);
    d.get_mut(f).unwrap().effects.push(effect(rotation(45.0, 0.0, 0.0)));
    assert_eq!(d.world_transform(r), flat);
    assert_eq!(d.parent_render_transform(r), d.world_render_transform(f));
    assert_eq!(d.world_render_transform(r), d.world_render_transform(f) * d.node(r).unwrap().render_transform());
    assert_eq!(d.parent_render_transform(f), Affine::IDENTITY);
}

#[test]
fn hit_testing_follows_the_projected_shape() {
    let (mut d, r) = rect_doc();
    let page = d.first_page().unwrap();
    let flat = d.world_bounds(r).unwrap();
    d.get_mut(r).unwrap().effects.push(effect(rotation(45.0, 0.0, 0.0)));
    // The Design panel's box stays the ordinary 2D one.
    assert_eq!(d.world_bounds(r).unwrap(), flat);

    // The centre of the tilt is still over the layer.
    assert_eq!(d.hit_test(page, flat.center(), 0.0, None), Some(r));

    // A 45° X tilt leaves the top of the 2D box empty: a click there misses the layer.
    let projected = d.world_render_bounds(r).unwrap();
    let just_outside = Point::new(flat.center().x, projected.y0 - 1.0);
    assert!(just_outside.y > flat.y0, "the point is inside the 2D box but outside the projection");
    assert_eq!(d.hit_test(page, just_outside, 0.0, None), None);

    // Without the effect that same point is over the layer, so it was the projection that moved it.
    d.get_mut(r).unwrap().effects.clear();
    assert_eq!(d.hit_test(page, just_outside, 0.0, None), Some(r));
}

#[test]
fn hit_testing_reaches_a_projected_corner_outside_the_2d_box() {
    let (mut d, r) = rect_doc();
    let page = d.first_page().unwrap();
    let flat = d.world_bounds(r).unwrap();
    d.get_mut(r).unwrap().effects.push(effect(rotation(0.0, 0.0, 45.0)));
    // The diamond's right corner sticks out past the unrotated box, where the 2D box test misses.
    let vertex = d.world_render_transform(r) * Point::new(200.0, 0.0);
    let centre = flat.center();
    let inside = Point::new(vertex.x + (centre.x - vertex.x) * 0.05, vertex.y + (centre.y - vertex.y) * 0.05);
    assert!(inside.x > flat.x1, "the point is inside the projection but outside the 2D box");
    assert_eq!(d.hit_test(page, inside, 0.0, None), Some(r));

    d.get_mut(r).unwrap().effects.clear();
    assert_eq!(d.hit_test(page, inside, 0.0, None), None);
}

#[test]
fn a_back_facing_layer_with_backface_off_is_not_hit() {
    let (mut d, r) = rect_doc();
    let page = d.first_page().unwrap();
    let centre = d.world_bounds(r).unwrap().center();

    // The default shows the back face at 180°, so the layer can still be clicked.
    d.get_mut(r).unwrap().effects.push(effect(rotation(180.0, 0.0, 0.0)));
    assert_eq!(d.hit_test(page, centre, 0.0, None), Some(r));

    // With Backface off the turned-away layer is neither drawn nor hit.
    d.get_mut(r).unwrap().effects[0] = effect(Transform3D { backface: false, ..rotation(180.0, 0.0, 0.0) });
    assert_eq!(d.hit_test(page, centre, 0.0, None), None);

    // Edge-on at 90° shows nothing, whatever Backface says.
    d.get_mut(r).unwrap().effects[0] = effect(rotation(90.0, 0.0, 0.0));
    assert_eq!(d.hit_test(page, centre, 0.0, None), None);
}

#[test]
fn a_marquee_uses_the_projected_box_and_outline() {
    let (mut d, r) = rect_doc();
    let page = d.first_page().unwrap();
    let flat = d.world_bounds(r).unwrap();
    d.get_mut(r).unwrap().effects.push(effect(rotation(0.0, 0.0, 45.0)));
    // The Design panel's box stays the ordinary 2D one.
    assert_eq!(d.world_bounds(r).unwrap(), flat);

    // The diamond's right corner sticks out past the 2D box, where a small marquee touches it...
    let vertex = d.world_render_transform(r) * Point::new(200.0, 0.0);
    assert!(vertex.x > flat.x1, "the corner is outside the 2D box");
    let hit = Rect::new(vertex.x - 2.0, vertex.y - 2.0, vertex.x + 2.0, vertex.y + 2.0);
    assert_eq!(geometry::marquee(&d, page, hit, None), vec![r]);

    // ...and the same marquee misses once the effect is gone.
    d.get_mut(r).unwrap().effects.clear();
    assert!(geometry::marquee(&d, page, hit, None).is_empty());
}

#[test]
fn a_marquee_skips_a_back_facing_layer_with_backface_off() {
    let (mut d, r) = rect_doc();
    let page = d.first_page().unwrap();
    let around = Rect::new(195.0, 145.0, 205.0, 155.0);

    // The default shows the back face at 180°, so the marquee takes the layer.
    d.get_mut(r).unwrap().effects.push(effect(rotation(180.0, 0.0, 0.0)));
    assert_eq!(geometry::marquee(&d, page, around, None), vec![r]);

    // With Backface off the turned-away layer is not drawn and the marquee skips it.
    d.get_mut(r).unwrap().effects[0] = effect(Transform3D { backface: false, ..rotation(180.0, 0.0, 0.0) });
    assert!(geometry::marquee(&d, page, around, None).is_empty());
}

#[test]
fn page_render_bounds_follow_a_tilted_layer() {
    let (mut d, r) = rect_doc();
    let page = d.first_page().unwrap();
    let flat = d.page_content_bounds(page).unwrap();
    d.get_mut(r).unwrap().effects.push(effect(rotation(45.0, 0.0, 0.0)));
    let rendered = d.page_render_bounds(page).unwrap();
    // The tilt about the centre shortens the page's render height; the 2D bounds are unchanged.
    assert!(rendered.height() < flat.height());
    assert!((rendered.width() - flat.width()).abs() < 1e-9);
    assert_eq!(d.page_content_bounds(page).unwrap(), flat);
}

#[test]
fn page_render_bounds_grow_for_a_rotated_diamond() {
    let (mut d, r) = rect_doc();
    let page = d.first_page().unwrap();
    let flat = d.page_content_bounds(page).unwrap();
    d.get_mut(r).unwrap().effects.push(effect(rotation(0.0, 0.0, 45.0)));
    let rendered = d.page_render_bounds(page).unwrap();
    // The diamond's corners stick out past the 2D box on every side.
    assert!(rendered.width() > flat.width());
    assert!(rendered.height() > flat.height());
    assert!(rendered.x0 < flat.x0 && rendered.x1 > flat.x1);
    assert!(rendered.y0 < flat.y0 && rendered.y1 > flat.y1);
}

#[test]
fn an_empty_page_has_no_render_bounds() {
    let d = Document::new("empty");
    let page = d.first_page().unwrap();
    assert_eq!(d.page_render_bounds(page), None);
    assert_eq!(d.page_content_bounds(page), None);
}

#[test]
fn a_layer_without_a_3d_effect_has_no_visible_3d_and_lies_at_z_zero() {
    let n = Node::new(NodeId(1), NodeKind::Rectangle, "Rect", 200.0, 100.0);
    assert!(!n.has_visible_3d());
    assert_eq!(n.transform_3d_center_z(), 0.0);
}

#[test]
fn depth_moves_the_centre_z() {
    let n = rect_with(Transform3D { depth: 100.0, ..Transform3D::default() });
    assert!(n.has_visible_3d());
    assert!((n.transform_3d_center_z() - 100.0).abs() < 1e-9);
}

#[test]
fn layers_with_different_depths_order_by_their_centre_z() {
    let behind = rect_with(Transform3D { depth: 0.0, ..Transform3D::default() });
    let in_front = rect_with(Transform3D { depth: 100.0, ..Transform3D::default() });
    assert!(in_front.transform_3d_center_z() > behind.transform_3d_center_z());

    // The layer with the greater depth is the nearer one; swapping the depths flips the order.
    let swapped = rect_with(Transform3D { depth: -100.0, ..Transform3D::default() });
    assert!(swapped.transform_3d_center_z() < behind.transform_3d_center_z());
}

#[test]
fn an_off_centre_origin_moves_the_centre_z_at_ninety_degrees() {
    // A 90° X turn puts the layer's local vertical along Z. About its centre the centre stays at
    // depth 0; about a pivot on its top edge the centre projects off that plane.
    let centred = rect_with(rotation(90.0, 0.0, 0.0));
    let off_centre = rect_with(Transform3D { origin: [50.0, 0.0], ..rotation(90.0, 0.0, 0.0) });
    assert_eq!(centred.transform_3d_center_z(), 0.0);
    assert!(off_centre.transform_3d_center_z() > 0.0);
}

#[test]
fn an_invisible_3d_effect_is_ignored() {
    let mut n = Node::new(NodeId(1), NodeKind::Rectangle, "Rect", 200.0, 100.0);
    let mut hidden = effect(Transform3D { depth: 100.0, ..Transform3D::default() });
    hidden.visible = false;
    n.effects.push(hidden);
    assert!(!n.has_visible_3d());
    assert_eq!(n.transform_3d_center_z(), 0.0);

    // The first visible 3D effect after it is the one used.
    n.effects.push(effect(Transform3D { depth: 25.0, ..Transform3D::default() }));
    assert!(n.has_visible_3d());
    assert!((n.transform_3d_center_z() - 25.0).abs() < 1e-9);
}

#[test]
fn a_click_picks_the_layer_the_depth_order_paints_on_top() {
    let (mut d, page, first, second) = overlapping_rects();
    let overlap = Point::new(150.0, 150.0);
    // Document order alone would pick the later layer, which paints on top.
    assert_eq!(d.hit_test(page, overlap, 0.0, None), Some(second));

    // `first` at Depth 100 is painted over `second` at Depth 0, so the click picks it.
    d.get_mut(first).unwrap().effects.push(effect(at_depth(100.0)));
    d.get_mut(second).unwrap().effects.push(effect(at_depth(0.0)));
    assert_eq!(d.hit_test(page, overlap, 0.0, None), Some(first));

    // Swapping the depths swaps what is picked.
    d.get_mut(first).unwrap().effects[0] = effect(at_depth(0.0));
    d.get_mut(second).unwrap().effects[0] = effect(at_depth(100.0));
    assert_eq!(d.hit_test(page, overlap, 0.0, None), Some(second));
}

#[test]
fn the_layer_list_follows_the_depth_order() {
    let (mut d, page, first, second) = overlapping_rects();
    let overlap = Point::new(150.0, 150.0);
    let listed = |d: &Document| -> Vec<NodeId> { geometry::layers_at(d, page, overlap, 0.0, None).into_iter().map(|(id, _)| id).collect() };
    // Without 3D the list is paint order: the document-top layer first.
    assert_eq!(listed(&d), vec![second, first]);

    // The Depth 100 layer is painted on top, so it is listed first too.
    d.get_mut(first).unwrap().effects.push(effect(at_depth(100.0)));
    d.get_mut(second).unwrap().effects.push(effect(at_depth(0.0)));
    assert_eq!(listed(&d), vec![first, second]);
}

#[test]
fn equal_centre_z_keeps_document_order() {
    let (mut d, page, first, second) = overlapping_rects();
    for id in [first, second] {
        d.get_mut(id).unwrap().effects.push(effect(at_depth(0.0)));
    }
    assert_eq!(d.paint_order_3d(page), vec![first, second]);
    // The document-top layer stays on top, and stays the one a click picks.
    assert_eq!(d.hit_test(page, Point::new(150.0, 150.0), 0.0, None), Some(second));
}

#[test]
fn a_mask_keeps_document_order() {
    let mut d = Document::new("3d mask");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 400.0, 400.0).unwrap();
    let under = d.create(frame, NodeKind::Rectangle, "Under", 0.0, 0.0, 300.0, 300.0).unwrap();
    let mask = d.create(frame, NodeKind::Rectangle, "Mask", 0.0, 0.0, 300.0, 300.0).unwrap();
    let content = d.create(frame, NodeKind::Rectangle, "Content", 100.0, 100.0, 300.0, 300.0).unwrap();
    d.get_mut(mask).unwrap().is_mask = true;
    d.get_mut(under).unwrap().effects.push(effect(at_depth(100.0)));
    d.get_mut(content).unwrap().effects.push(effect(at_depth(0.0)));

    // A masked run is not split: a depth sort across the mask would clip other layers.
    assert_eq!(d.paint_order_3d(frame), d.node(frame).unwrap().paint_order().collect::<Vec<_>>());
    assert_eq!(d.paint_order_3d(frame), vec![under, mask, content]);

    // The sorted content stays above the mask in document order, so a click picks it.
    assert_eq!(d.hit_test(page, Point::new(150.0, 150.0), 0.0, None), Some(content));
}

#[test]
fn an_invisible_mask_does_not_block_the_depth_order() {
    let (mut d, page, first, second) = overlapping_rects();
    let mask = d.create(page, NodeKind::Rectangle, "Invisible mask", 0.0, 0.0, 300.0, 300.0).unwrap();
    let n = d.get_mut(mask).unwrap();
    n.is_mask = true;
    n.visible = false;
    d.get_mut(first).unwrap().effects.push(effect(at_depth(100.0)));
    d.get_mut(second).unwrap().effects.push(effect(at_depth(0.0)));

    // An invisible mask paints nothing, so it is no paint-run barrier: the plain block still
    // sorts by depth and the click reaches the Depth 100 layer.
    assert_eq!(d.paint_order_3d(page), vec![second, mask, first]);
    assert_eq!(d.hit_test(page, Point::new(150.0, 150.0), 0.0, None), Some(first));
}

#[test]
fn a_flattening_layer_stops_the_3d_search() {
    let mut d = Document::new("3d boundary");
    let page = d.first_page().unwrap();
    let outer = d.create(page, NodeKind::Frame, "Outer", 0.0, 0.0, 300.0, 300.0).unwrap();
    let inner = d.create(outer, NodeKind::Frame, "Inner", 0.0, 0.0, 200.0, 200.0).unwrap();
    let child = d.create(inner, NodeKind::Rectangle, "Child", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(child).unwrap().effects.push(effect(rotation(30.0, 0.0, 0.0)));

    d.get_mut(inner).unwrap().preserve_3d = false;
    assert!(!d.has_3d_descendant(outer), "a flat layer keeps its 3D children to itself");
    assert!(d.has_3d_descendant(inner), "the flat layer owns the 3D below it");
    assert!(!d.preserves_3d_children(inner), "a flat layer is not limited to 3D effects");

    d.get_mut(inner).unwrap().preserve_3d = true;
    assert!(d.has_3d_descendant(outer), "preserving the middle layer lets the outer one see the 3D");
}

#[test]
fn an_unknown_parent_has_no_children_in_depth_order() {
    let d = Document::new("empty");
    assert!(d.paint_order_3d(NodeId(9999)).is_empty());
}

#[test]
fn a_layer_preserves_3d_by_default_and_can_turn_flat() {
    let mut d = Document::new("3d preserve");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 200.0).unwrap();
    let child = d.create(frame, NodeKind::Rectangle, "Child", 50.0, 50.0, 100.0, 100.0).unwrap();
    d.get_mut(child).unwrap().effects.push(effect(rotation(30.0, 0.0, 0.0)));

    assert!(d.node(frame).unwrap().preserve_3d, "a new container preserves 3D");
    assert!(d.has_3d_descendant(frame));
    assert!(d.preserves_3d_children(frame));

    d.get_mut(frame).unwrap().preserve_3d = false;
    assert!(!d.preserves_3d_children(frame), "turning flat lifts the effect limit");
    let flat = serde_json::to_value(d.node(frame).unwrap()).unwrap();
    assert_eq!(flat.get("preserve_3d"), Some(&serde_json::Value::Bool(false)), "only the flat choice is written");

    d.get_mut(frame).unwrap().preserve_3d = true;
    let kept = serde_json::to_value(d.node(frame).unwrap()).unwrap();
    assert!(kept.get("preserve_3d").is_none(), "the default is left out of the file");
}

#[test]
fn a_preserved_parent_composes_its_childs_3d_before_projecting() {
    let mut d = Document::new("3d composition");
    let page = d.first_page().unwrap();
    let parent = d.create(page, NodeKind::Frame, "Parent", 0.0, 0.0, 200.0, 200.0).unwrap();
    let child = d.create(parent, NodeKind::Rectangle, "Child", 50.0, 50.0, 100.0, 100.0).unwrap();
    d.get_mut(parent).unwrap().effects.push(effect(rotation(45.0, 0.0, 0.0)));
    d.get_mut(child).unwrap().effects.push(effect(rotation(0.0, 45.0, 0.0)));

    let parent_m = d.node(parent).unwrap().render_matrix_3d();
    let child_m = d.node(child).unwrap().render_matrix_3d();
    let preserved = d.world_render_transform(child);
    assert_eq!(preserved, (parent_m * child_m).project(), "the child's rotation composes in the parent's 3D space");

    d.get_mut(parent).unwrap().preserve_3d = false;
    let flattened = d.world_render_transform(child);
    assert_eq!(flattened, parent_m.project() * child_m.project(), "turning flat projects each layer on its own");
    assert_ne!(preserved, flattened, "the two nesting modes differ");
}

#[test]
fn a_preserved_3d_container_drops_its_other_effects() {
    let mut d = Document::new("3d effects");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 200.0).unwrap();
    let child = d.create(frame, NodeKind::Rectangle, "Child", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(child).unwrap().effects.push(effect(rotation(20.0, 0.0, 0.0)));
    {
        let n = d.get_mut(frame).unwrap();
        n.effects.push(Effect::drop_shadow());
        n.effects.push(Effect::transform_3d());
    }
    let removed = d.enforce_preserve_3d(frame);
    assert_eq!(removed, vec!["Drop shadow"]);
    assert_eq!(d.node(frame).unwrap().effects.len(), 1);
    assert!(d.node(frame).unwrap().effects[0].kind.is_3d(), "only the 3D effect stays");
}

#[test]
fn a_preserved_parent_sorts_children_by_composed_z() {
    let mut d = Document::new("3d nested order");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 200.0).unwrap();
    let top = d.create(frame, NodeKind::Rectangle, "Top", 0.0, 0.0, 100.0, 100.0).unwrap();
    let bottom = d.create(frame, NodeKind::Rectangle, "Bottom", 0.0, 100.0, 100.0, 100.0).unwrap();
    d.get_mut(frame).unwrap().effects.push(effect(rotation(-90.0, 0.0, 0.0)));

    assert_eq!(d.paint_order_3d(frame), vec![bottom, top], "the upper child is nearer after the parent's negative X turn");
    d.get_mut(frame).unwrap().preserve_3d = false;
    assert_eq!(d.paint_order_3d(frame), vec![top, bottom], "flat children keep document order");
}
