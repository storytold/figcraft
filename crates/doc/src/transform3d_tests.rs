//! 3D transform composition: identity effects change nothing, the 2D transform stays outside the
//! 3D one, back faces and edge-on views are hidden, and render bounds, hit testing and the marquee
//! follow the projected shape.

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
