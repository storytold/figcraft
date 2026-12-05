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

fn assert_euler_near(actual: [f64; 3], expected: [f64; 3], what: &str) {
    for ((axis, got), want) in ["X", "Y", "Z"].iter().zip(actual).zip(expected) {
        assert!((got - want).abs() <= 0.1, "{what}: {axis} expected {want}, got {got} (all {actual:?})");
    }
}

fn assert_matrix_near(actual: [[f64; 3]; 3], expected: [[f64; 3]; 3], what: &str) {
    for (row, (got_row, want_row)) in actual.iter().zip(expected).enumerate() {
        for (column, (got, want)) in got_row.iter().zip(want_row).enumerate() {
            let tolerance = 1e-9 * want.abs().max(1.0);
            assert!((got - want).abs() <= tolerance, "{what}: [{row}][{column}] expected {want}, got {got}");
        }
    }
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
    // Positive Z is clockwise on screen: the top-right corner swings down and right.
    assert!(top_right.y > H / 2.0, "positive Z drops the right edge: {}", top_right.y);
    assert!(top_right.x > W, "positive Z pulls the right edge right: {}", top_right.x);

    // The same convention in the matrix: a quarter turn sends +x to screen-down (+y in the y-down
    // projection frame).
    let quarter = rotation_matrix([0.0, 0.0, 90.0]);
    assert_near(quarter[0][0], 0.0, "a quarter turn sends x to y");
    assert_near(quarter[1][0], 1.0, "a quarter turn sends x to screen-down");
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

#[test]
fn z_is_depth_without_rotation() {
    // At rest R[2] is [0, 0, 1], so every local point sits at the layer's depth.
    for origin in [[0.0, 0.0], [50.0, 50.0], [100.0, 100.0], [25.0, 75.0]] {
        for corner in corners() {
            let z = transform_3d_z([0.0, 0.0, 0.0], 100.0, origin, W, H, corner.x, corner.y);
            assert_near(z, 100.0, "an unrotated layer keeps every local point at its depth");
        }
    }
    let centre = transform_3d_z([0.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H, W / 2.0, H / 2.0);
    assert_near(centre, 0.0, "zero depth is zero z");
}

#[test]
fn quarter_turns_move_points_into_z() {
    // X = 90 leaves z = y - pivot.y: above the pivot turns away, below turns toward the viewer.
    let above = transform_3d_z([90.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H, W / 2.0, 0.0);
    let below = transform_3d_z([90.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H, W / 2.0, H);
    assert_near(above, -H / 2.0, "a point above the pivot turns away from the viewer");
    assert_near(below, H / 2.0, "a point below the pivot turns toward the viewer");

    // Y = 90 leaves z = pivot.x - x: left of the pivot comes nearer.
    let left = transform_3d_z([0.0, 90.0, 0.0], 0.0, [50.0, 50.0], W, H, 0.0, H / 2.0);
    assert_near(left, W / 2.0, "a point left of the pivot turns toward the viewer");

    // With an off-centre origin the same point measures from the moved pivot.
    let from_top = transform_3d_z([90.0, 0.0, 0.0], 0.0, [50.0, 0.0], W, H, W / 2.0, H);
    assert_near(from_top, H, "the pivot moves to the clamped origin");
}

#[test]
fn a_centred_origin_keeps_the_centre_at_the_rotation_depth() {
    // A pure Z turn leaves the layer's normal pointing at the viewer, so the centre stays at `depth`.
    let turned = transform_3d_z([0.0, 0.0, 60.0], 100.0, [50.0, 50.0], W, H, W / 2.0, H / 2.0);
    assert_near(turned, 100.0, "an in-plane turn leaves the centre at its depth");

    // An X or Y turn tilts the normal, so the centre's Z is `depth` times R[2][2] = cos X cos Y.
    // At rest that factor is 1; at 90 degrees the plane is edge-on and the centre's Z is zero.
    for rotation in [[45.0, 0.0, 0.0], [0.0, 30.0, 0.0], [30.0, 20.0, 0.0], [90.0, 0.0, 0.0], [0.0, 90.0, 0.0]] {
        let z = transform_3d_z(rotation, 100.0, [50.0, 50.0], W, H, W / 2.0, H / 2.0);
        assert_near(z, 100.0 * transform_3d_determinant(rotation), "the centre's z uses the face's own scale");
        assert!((0.0..=100.0).contains(&z), "a tilt up to 90 degrees keeps the centre between 0 and depth: {z}");
    }
}

#[test]
fn non_finite_inputs_keep_z_finite() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for rotation in [[bad, 0.0, 0.0], [0.0, bad, 0.0], [0.0, 0.0, bad], [bad, bad, bad]] {
            for (origin, size) in [([50.0, 50.0], [W, H]), ([bad, bad], [bad, bad])] {
                let z = transform_3d_z(rotation, bad, origin, size[0], size[1], bad, bad);
                assert!(z.is_finite(), "z is finite for rotation {rotation:?}, origin {origin:?}, size {size:?}");
            }
        }
    }

    // Each non-finite input falls back to its default, as in the affine.
    let base = transform_3d_z([45.0, 30.0, 20.0], 50.0, [50.0, 50.0], W, H, 20.0, 80.0);
    assert!(base.is_finite(), "the reference z is finite");
    let bad_angles = transform_3d_z([f64::NAN, f64::INFINITY, f64::NEG_INFINITY], 50.0, [50.0, 50.0], W, H, 20.0, 80.0);
    assert_near(bad_angles, 50.0, "non-finite angles fall back to zero");
    let bad_depth = transform_3d_z([45.0, 30.0, 20.0], f64::NAN, [50.0, 50.0], W, H, 20.0, 80.0);
    let zero_depth = transform_3d_z([45.0, 30.0, 20.0], 0.0, [50.0, 50.0], W, H, 20.0, 80.0);
    assert_near(bad_depth, zero_depth, "non-finite depth falls back to zero");
    for bad in [f64::NAN, f64::INFINITY] {
        let bad_origin = transform_3d_z([45.0, 30.0, 20.0], 50.0, [bad, bad], W, H, 20.0, 80.0);
        assert_near(bad_origin, base, "non-finite origin defaults to the centre");
        let bad_point = transform_3d_z([45.0, 30.0, 20.0], 50.0, [50.0, 50.0], W, H, bad, bad);
        let zero_point = transform_3d_z([45.0, 30.0, 20.0], 50.0, [50.0, 50.0], W, H, 0.0, 0.0);
        assert_near(bad_point, zero_point, "non-finite point falls back to the local origin");
        let bad_size = transform_3d_z([45.0, 30.0, 20.0], 50.0, [50.0, 50.0], bad, bad, 20.0, 80.0);
        let empty = transform_3d_z([45.0, 30.0, 20.0], 50.0, [50.0, 50.0], 0.0, 0.0, 20.0, 80.0);
        assert_near(bad_size, empty, "non-finite size is an empty box");
    }
}

#[test]
fn rotation_matrix_is_the_identity_at_rest() {
    let identity = rotation_matrix([0.0, 0.0, 0.0]);
    for (row, expected) in identity.iter().zip([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]) {
        assert_eq!(*row, expected, "zero degrees is the identity");
    }
}

#[test]
fn rotation_matrix_stays_orthonormal() {
    // Rows of a rotation are unit length and perpendicular to each other, and the determinant is
    // +1: the matrix keeps lengths and handedness for any angles.
    for rotation in [
        [0.0, 0.0, 0.0],
        [45.0, 0.0, 0.0],
        [0.0, 30.0, 0.0],
        [0.0, 0.0, 60.0],
        [45.0, 30.0, 20.0],
        [180.0, 0.0, 0.0],
        [90.0, 90.0, 90.0],
        [-120.0, 240.0, 15.0],
    ] {
        let m = rotation_matrix(rotation);
        for (i, row) in m.iter().enumerate() {
            assert_near(row[0] * row[0] + row[1] * row[1] + row[2] * row[2], 1.0, "row {i} is unit length");
            for (j, other) in m.iter().enumerate().skip(i + 1) {
                let dot = row[0] * other[0] + row[1] * other[1] + row[2] * other[2];
                assert_near(dot, 0.0, &format!("rows {i} and {j} are perpendicular for {rotation:?}"));
            }
        }
        let determinant = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        assert_near(determinant, 1.0, "the rotation keeps handedness for {rotation:?}");

        // The projection uses the same rows, so its 2×2 part is the matrix's top-left corner.
        let [a, b, c, d, _, _] = transform_3d_affine(rotation, 0.0, [50.0, 50.0], W, H).as_coeffs();
        assert_near(a, m[0][0], "the affine's first column follows the matrix");
        assert_near(b, m[1][0], "the affine's first column follows the matrix");
        assert_near(c, m[0][1], "the affine's second column follows the matrix");
        assert_near(d, m[1][1], "the affine's second column follows the matrix");
    }
}

#[test]
fn non_finite_rotation_matrix_angles_fall_back_to_zero() {
    let identity = rotation_matrix([0.0, 0.0, 0.0]);
    for rotation in [[f64::NAN, 0.0, 0.0], [0.0, f64::INFINITY, 0.0], [0.0, 0.0, f64::NEG_INFINITY], [f64::NAN, f64::INFINITY, f64::NEG_INFINITY]] {
        assert_eq!(rotation_matrix(rotation), identity, "non-finite angles count as zero");
    }
}

#[test]
fn local_rotation_matches_the_observed_panel_evidence() {
    // Behaviour note captures 06 and 07: from X 60 / Y 60 / Z 0, dragging the pink (X) ring along
    // its projected curve, then a short second drag, gives these panel readings.
    let first = rotate_euler_local([60.0, 60.0, 0.0], [1.0, 0.0, 0.0], 160.8);
    assert_euler_near(first, [-154.86, -54.87, -29.67], "first pink-ring drag");
    let second = rotate_euler_local([-154.86, -54.87, -29.67], [1.0, 0.0, 0.0], -16.35);
    assert_euler_near(second, [-175.02, -44.79, -45.2], "second pink-ring drag");
}

#[test]
fn local_rotation_at_rest_turns_only_its_own_axis() {
    assert_euler_near(rotate_euler_local([0.0; 3], [1.0, 0.0, 0.0], 60.0), [60.0, 0.0, 0.0], "local X");
    assert_euler_near(rotate_euler_local([0.0; 3], [0.0, 1.0, 0.0], 60.0), [0.0, 60.0, 0.0], "local Y");
    assert_euler_near(rotate_euler_local([0.0; 3], [0.0, 0.0, 1.0], 60.0), [0.0, 0.0, 60.0], "local Z");
}

#[test]
fn local_rotation_keeps_the_dragged_axis_fixed() {
    // A post-rotation about local X only turns the other two axes: the X ring's normal, the first
    // matrix column, stays put. Local Y and Z leave their own columns alone the same way.
    let rotation = [30.0, 20.0, 10.0];
    let before = rotation_matrix(rotation);
    for (axis, column) in [([1.0, 0.0, 0.0], 0), ([0.0, 1.0, 0.0], 1), ([0.0, 0.0, 1.0], 2)] {
        let after = rotation_matrix(rotate_euler_local(rotation, axis, 37.0));
        for row in 0..3 {
            assert_near(after[row][column], before[row][column], &format!("local {axis:?} keeps matrix column {column}"));
        }
    }
}

#[test]
fn local_rotation_keeps_gimbal_lock_and_non_finite_input_finite() {
    // Y = ±90 collapses X and Z onto one axis. Every result must stay finite and normalised.
    let inputs = [
        ([0.0, 90.0, 45.0], [1.0, 0.0, 0.0], 30.0),
        ([10.0, -90.0, -45.0], [0.0, 0.0, 1.0], -30.0),
        ([90.0, 90.0, 90.0], [0.0, 1.0, 0.0], 720.0),
        ([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], f64::INFINITY),
        ([0.0, f64::INFINITY, 0.0], [0.0, 0.0, 0.0], 30.0),
        ([0.0; 3], [f64::NAN, 0.0, 0.0], 30.0),
        ([0.0; 3], [f64::INFINITY, 0.0, 0.0], 30.0),
        ([0.0; 3], [1.0, 0.0, 0.0], f64::NAN),
    ];
    for (rotation, axis, angle) in inputs {
        let result = rotate_euler_local(rotation, axis, angle);
        assert!(result.iter().all(|v| v.is_finite()), "angles stay finite for {rotation:?}, {axis:?}, {angle}");
        assert!(result.iter().all(|v| *v > -180.0 && *v <= 180.0), "angles are normalised for {rotation:?}, {axis:?}, {angle}: {result:?}");
    }

    // At the lock the matrix round-trips: the chosen X/Z split gives back the same orientation.
    for rotation in [[0.0, 90.0, 45.0], [0.0, -90.0, -45.0]] {
        let split = rotate_euler_local(rotation, [1.0, 0.0, 0.0], 0.0);
        assert_matrix_near(rotation_matrix(split), rotation_matrix(rotation), "gimbal split round-trips");
    }

    // A whole turn leaves the orientation where it started.
    let whole = rotate_euler_local([30.0, 20.0, 10.0], [1.0, 0.0, 0.0], 360.0);
    assert_euler_near(whole, [30.0, 20.0, 10.0], "a whole turn is no turn");
}

#[test]
fn local_rotation_uses_the_clockwise_z_sense() {
    // Two quarter turns about local Z are a half turn, with positive Z matching the panel's
    // clockwise convention.
    let half = rotate_euler_local([0.0, 0.0, 90.0], [0.0, 0.0, 1.0], 90.0);
    assert_euler_near(half, [0.0, 0.0, 180.0], "two quarter turns make a half turn");
}

#[test]
fn the_3d_matrix_projects_like_the_affine() {
    let cases = [([0.0, 0.0, 0.0], 0.0), ([45.0, 30.0, 15.0], 12.0), ([90.0, 0.0, 0.0], -8.0), ([180.0, 60.0, 0.0], 3.0)];
    for (rotation, depth) in cases {
        for origin in [[0.0, 0.0], [50.0, 50.0], [100.0, 25.0]] {
            let matrix = transform_3d_matrix(rotation, depth, origin, W, H).project();
            let affine = transform_3d_affine(rotation, depth, origin, W, H);
            for corner in corners() {
                assert_point_near(matrix * corner, affine * corner, "the 4×4 effect projects like the 2D affine");
            }
        }
    }
}

#[test]
fn composing_in_3d_differs_from_projecting_each_layer() {
    // A parent tilted about X and a child tilted about Y: keeping Z between them is not the same
    // as projecting the parent first and the child inside that projection.
    let parent = transform_3d_matrix([45.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H);
    let child = transform_3d_matrix([0.0, 45.0, 0.0], 0.0, [50.0, 50.0], W, H);
    let preserved = (parent * child).project();
    let flattened = parent.project() * child.project();
    assert!(
        corners().iter().any(|p| ((preserved * *p) - (flattened * *p)).hypot() > 1.0),
        "composing in 3D keeps a different shape than flattening each layer"
    );
}

#[test]
fn a_scene_transform_keeps_z_until_projected() {
    let space = SceneXf::Space(transform_3d_matrix([90.0, 0.0, 0.0], 0.0, [50.0, 50.0], W, H));
    let projected = space.project();
    // A point above the origin is moved in Z, not painted at its flat place.
    let top = space.map_point(Point::new(50.0, 0.0));
    assert!((top.y - 50.0).abs() < 1e-9, "the X=90 plane is edge-on in Y: {top:?}");
    assert!(projected.determinant().abs() < 1e-9, "the projected plane is edge-on");
    let moved = space.translate(10.0, 20.0).map_point(Point::new(50.0, 50.0));
    assert!((moved.x - 60.0).abs() < 1e-9 && (moved.y - 70.0).abs() < 1e-9, "translate moves the scene: {moved:?}");
}

#[test]
fn z_origin_is_clamped_to_the_layer_box() {
    // Out-of-box origins clamp to the edges, exactly as the affine's pivot does.
    for (raw, clamped) in [([-20.0, -30.0], [0.0, 0.0]), ([150.0, 150.0], [100.0, 100.0])] {
        let raw_z = transform_3d_z([45.0, 0.0, 0.0], 0.0, raw, W, H, 10.0, 20.0);
        let clamped_z = transform_3d_z([45.0, 0.0, 0.0], 0.0, clamped, W, H, 10.0, 20.0);
        assert_near(raw_z, clamped_z, "an out-of-box origin uses the clamped pivot");
    }
    let top_left = transform_3d_z([90.0, 0.0, 0.0], 0.0, [-20.0, -30.0], W, H, 0.0, 0.0);
    assert_near(top_left, 0.0, "origin below 0 clamps to the top-left corner");
    let bottom_right = transform_3d_z([90.0, 0.0, 0.0], 0.0, [150.0, 150.0], W, H, W, H);
    assert_near(bottom_right, 0.0, "origin past 100 clamps to the bottom-right corner");
}
