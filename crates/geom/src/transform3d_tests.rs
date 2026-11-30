use super::*;

const W: f64 = 200.0;
const H: f64 = 100.0;

fn assert_near(actual: f64, expected: f64, what: &str) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!((actual - expected).abs() <= tolerance, "{what}: expected {expected}, got {actual}");
}

fn assert_point_near(actual: Point, expected: Point, what: &str) {
    let distance = (actual - expected).hypot();
    let tolerance = 1e-9 * expected.x.abs().max(expected.y.abs()).max(1.0);
    assert!(distance <= tolerance, "{what}: expected {expected:?}, got {actual:?}");
}

fn box_bounds(xf: Affine) -> Rect {
    transform_rect_bbox(xf, Rect::new(0.0, 0.0, W, H))
}

fn corners() -> [Point; 4] {
    [Point::new(0.0, 0.0), Point::new(W, 0.0), Point::new(W, H), Point::new(0.0, H)]
}

#[test]
fn identity_leaves_the_layer_box_unchanged() {
    for origin in [[0.0, 0.0], [50.0, 50.0], [100.0, 100.0], [25.0, 75.0]] {
        let xf = transform_3d_affine([0.0, 0.0, 0.0], 0.0, origin, W, H);
        for corner in corners() {
            assert_point_near(xf * corner, corner, "identity keeps the box in place");
        }
        assert_near(xf.determinant(), 1.0, "identity has unit area");
        assert!(!transform_3d_is_back_facing([0.0, 0.0, 0.0]));
    }
}

#[test]
fn x_rotation_foreshortens_vertically() {
    let xf = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H);
    let bounds = box_bounds(xf);
    assert_near(bounds.width(), W, "width is unchanged by an X rotation");
    assert!(bounds.height() < H * 0.99, "height is foreshortened by an X rotation: {}", bounds.height());
    // Top and bottom edges stay horizontal, and the default origin keeps the centre in place.
    assert_near((xf * Point::new(0.0, 0.0)).y, (xf * Point::new(W, 0.0)).y, "top edge stays horizontal");
    assert_near((xf * Point::new(0.0, H)).y, (xf * Point::new(W, H)).y, "bottom edge stays horizontal");
    assert_point_near(xf * Point::new(W / 2.0, H / 2.0), Point::new(W / 2.0, H / 2.0), "centre pivot");
}

#[test]
fn y_rotation_foreshortens_horizontally() {
    let xf = transform_3d_affine([0.0, 45.0, 0.0], 0.0, [50.0, 50.0], W, H);
    let bounds = box_bounds(xf);
    assert_near(bounds.height(), H, "height is unchanged by a Y rotation");
    assert!(bounds.width() < W * 0.99, "width is foreshortened by a Y rotation: {}", bounds.width());
    // Left and right edges stay vertical, and the default origin keeps the centre in place.
    assert_near((xf * Point::new(0.0, 0.0)).x, (xf * Point::new(0.0, H)).x, "left edge stays vertical");
    assert_near((xf * Point::new(W, 0.0)).x, (xf * Point::new(W, H)).x, "right edge stays vertical");
    assert_point_near(xf * Point::new(W / 2.0, H / 2.0), Point::new(W / 2.0, H / 2.0), "centre pivot");
}

#[test]
fn z_rotation_turns_the_layer_in_plane() {
    let xf = transform_3d_affine([0.0, 0.0, 45.0], 0.0, [50.0, 50.0], W, H);
    let [top_left, top_right, bottom_right, bottom_left] = corners().map(|p| xf * p);
    // A pure in-plane turn keeps every side's length and the area.
    assert_near((top_right - top_left).hypot(), W, "top edge length");
    assert_near((bottom_right - top_right).hypot(), H, "right edge length");
    assert_near((bottom_left - bottom_right).hypot(), W, "bottom edge length");
    assert_near((top_left - bottom_left).hypot(), H, "left edge length");
    assert_near(xf.determinant(), 1.0, "in-plane rotation has unit area");
    // The box is no longer axis-aligned, and the centre is still the pivot.
    let bounds = box_bounds(xf);
    assert!(bounds.width() > W + 1.0, "turned box is wider than the layer: {}", bounds.width());
    assert!(bounds.height() > H + 1.0, "turned box is taller than the layer: {}", bounds.height());
    assert_point_near(xf * Point::new(W / 2.0, H / 2.0), Point::new(W / 2.0, H / 2.0), "centre pivot");
}

#[test]
fn origin_pivots_at_the_expected_edge_points() {
    // 0/0 is the top-left corner: an X tilt keeps the top edge and lifts the bottom edge.
    let top_left = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [0.0, 0.0], W, H);
    assert_point_near(top_left * Point::new(0.0, 0.0), Point::new(0.0, 0.0), "origin 0/0 pivot");
    assert_point_near(top_left * Point::new(W, 0.0), Point::new(W, 0.0), "top edge stays put");
    let bottom_left = top_left * Point::new(0.0, H);
    assert_near(bottom_left.x, 0.0, "bottom-left stays on the left edge");
    assert!(bottom_left.y < H * 0.99, "bottom edge lifts toward the pivot: {}", bottom_left.y);

    // 0/50 is the midpoint of the left edge: a Y turn keeps the left edge and pulls the right in.
    let left_mid = transform_3d_affine([0.0, 45.0, 0.0], 0.0, [0.0, 50.0], W, H);
    assert_point_near(left_mid * Point::new(0.0, H / 2.0), Point::new(0.0, H / 2.0), "origin 0/50 pivot");
    let right_mid = left_mid * Point::new(W, H / 2.0);
    assert_near(right_mid.y, H / 2.0, "right midpoint stays level with the pivot");
    assert!(right_mid.x < W * 0.99, "right edge pulls toward the pivot: {}", right_mid.x);

    // 50/0 is the midpoint of the top edge (behaviour spec section 12).
    let top_mid = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [50.0, 0.0], W, H);
    assert_point_near(top_mid * Point::new(W / 2.0, 0.0), Point::new(W / 2.0, 0.0), "origin 50/0 pivot");
    let bottom_mid = top_mid * Point::new(W / 2.0, H);
    assert_near(bottom_mid.x, W / 2.0, "bottom midpoint stays under the pivot");
    assert!(bottom_mid.y < H * 0.99, "bottom edge lifts toward the pivot: {}", bottom_mid.y);
}

#[test]
fn origin_is_clamped_to_the_layer_box() {
    // Below 0% pivots at the left/top edge; above 100% at the right/bottom edge.
    let clamped_top_left = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [-20.0, -30.0], W, H);
    assert_point_near(clamped_top_left * Point::new(0.0, 0.0), Point::new(0.0, 0.0), "negative origin clamps to 0/0");

    let clamped_bottom_right = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [150.0, 150.0], W, H);
    assert_point_near(clamped_bottom_right * Point::new(W, H), Point::new(W, H), "origin past 100 clamps to 100/100");
}

#[test]
fn half_turn_is_back_facing_and_quarter_turn_is_edge_on() {
    assert!(transform_3d_is_back_facing([180.0, 0.0, 0.0]), "a half turn about X shows the back");
    assert!(transform_3d_is_back_facing([0.0, 180.0, 0.0]), "a half turn about Y shows the back");
    assert!(!transform_3d_is_back_facing([45.0, 0.0, 0.0]), "a forty-five degree tilt still shows the front");
    assert!(transform_3d_determinant([90.0, 0.0, 0.0]).abs() < 1e-9, "X at 90 degrees is edge-on");
    assert!(transform_3d_determinant([0.0, 90.0, 0.0]).abs() < 1e-9, "Y at 90 degrees is edge-on");

    // The determinant and the facing agree with the affine's own linear part.
    for rotation in [[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [0.0, 60.0, 0.0], [45.0, 30.0, 20.0], [120.0, 0.0, 0.0], [180.0, 0.0, 0.0]] {
        let determinant = transform_3d_determinant(rotation);
        let affine = transform_3d_affine(rotation, 0.0, [50.0, 50.0], W, H);
        assert_near(determinant, affine.determinant(), "determinant matches the affine");
        assert_eq!(transform_3d_is_back_facing(rotation), determinant < 0.0);
    }
}

#[test]
fn depth_moves_a_rotated_layer_only() {
    // A front-facing layer at rest: depth alone shifts nothing in the projection.
    let flat = transform_3d_affine([0.0, 0.0, 0.0], 100.0, [50.0, 50.0], W, H);
    for corner in corners() {
        assert_point_near(flat * corner, corner, "depth alone leaves a front-facing layer in place");
    }

    // Once tilted, depth moves the projected layer, by the same vector everywhere.
    let base = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H);
    let deep = transform_3d_affine([45.0, 0.0, 0.0], 100.0, [50.0, 50.0], W, H);
    let shift = deep * Point::new(0.0, 0.0) - base * Point::new(0.0, 0.0);
    assert!(shift.hypot() > 1.0, "depth moves a tilted layer: {shift:?}");
    for corner in corners() {
        assert_point_near(deep * corner, base * corner + shift, "depth is a pure translation");
    }
    assert_near(deep.determinant(), base.determinant(), "depth does not change the projected face");

    // More depth moves the layer further along that direction.
    let deeper = transform_3d_affine([45.0, 0.0, 0.0], 200.0, [50.0, 50.0], W, H);
    let further = deeper * Point::new(0.0, 0.0) - base * Point::new(0.0, 0.0);
    assert_near(further.x, shift.x * 2.0, "depth scales the shift");
    assert_near(further.y, shift.y * 2.0, "depth scales the shift");
}

#[test]
fn non_finite_inputs_are_safe() {
    for (rotation, depth) in [
        ([f64::NAN, 0.0, 0.0], 0.0),
        ([0.0, f64::INFINITY, 0.0], 0.0),
        ([0.0, 0.0, f64::NEG_INFINITY], 0.0),
        ([0.0, 0.0, 0.0], f64::NAN),
        ([0.0, 0.0, 0.0], f64::INFINITY),
    ] {
        let xf = transform_3d_affine(rotation, depth, [f64::NAN, f64::INFINITY], W, H);
        assert!(xf.as_coeffs().iter().all(|v| v.is_finite()), "affine is finite for {rotation:?}, depth {depth}");
        assert!(transform_3d_determinant(rotation).is_finite(), "determinant is finite for {rotation:?}");
        assert!(!transform_3d_is_back_facing(rotation), "non-finite angles are not back-facing");
    }

    // A non-finite angle behaves as zero: the layer is not transformed.
    let bad_angles = transform_3d_affine([f64::NAN, f64::INFINITY, f64::NEG_INFINITY], 0.0, [50.0, 50.0], W, H);
    for corner in corners() {
        assert_point_near(bad_angles * corner, corner, "non-finite angles fall back to zero");
    }

    // A non-finite origin falls back to the centre, and a non-finite depth to zero.
    let bad_origin = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [f64::NAN, f64::INFINITY], W, H);
    assert_point_near(bad_origin * Point::new(W / 2.0, H / 2.0), Point::new(W / 2.0, H / 2.0), "bad origin defaults to the centre");
    let base = transform_3d_affine([45.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H);
    let bad_depth = transform_3d_affine([45.0, 0.0, 0.0], f64::NAN, [50.0, 50.0], W, H);
    for corner in corners() {
        assert_point_near(bad_depth * corner, base * corner, "non-finite depth falls back to zero");
    }

    // A non-finite size is an empty box, not a NaN transform.
    let bad_size = transform_3d_affine([45.0, 30.0, 20.0], 50.0, [50.0, 50.0], f64::NAN, f64::INFINITY);
    assert!(bad_size.as_coeffs().iter().all(|v| v.is_finite()), "non-finite size keeps the affine finite");
}
