//! Orthographic projection of a flat layer rotated in 3D.
//!
//! Behaviour source: `plan/figma-3d-transform-behaviour.md` sections 3, 4, 9 and 12 — rotation
//! X/Y/Z foreshorten the layer about its origin (section 4), an edge-on layer has a zero-area
//! projection and a half turn shows the back face (section 9), and the origin is a percentage of
//! the layer's own box (section 12). The projection is orthographic with y-down screen
//! coordinates and z toward the viewer, so a flat layer's 3D result is a 2D [`Affine`].

use kurbo::Affine;

/// Orthographic projection of a 3D rotation of a flat w×h layer about `origin` (percent), with
/// the layer plane translated by `depth` along local Z.
///
/// `rotation_deg` is X, Y and Z Euler angles in degrees, composed as `Rz * Ry * Rx` (X applied
/// first). The origin is clamped to `0..=100`; non-finite inputs fall back to their defaults
/// (zero degrees, zero depth, a centred origin, an empty box).
pub fn transform_3d_affine(rotation_deg: [f64; 3], depth: f64, origin: [f64; 2], width: f64, height: f64) -> Affine {
    let rows = rotation_matrix(rotation_deg);
    let [m00, m01, m02] = rows[0];
    let [m10, m11, m12] = rows[1];
    let [px, py] = pivot(origin, width, height);
    let depth = finite_or_zero(depth);
    // Keep the pivot fixed in the projection and carry its depth translation.
    let tx = px - (m00 * px + m01 * py) + m02 * depth;
    let ty = py - (m10 * px + m11 * py) + m12 * depth;
    // kurbo stores coefficients column-major (`[a, b, c, d]` is `[[a, c], [b, d]]`), so the
    // row-major matrix from the contract is passed as its columns here.
    Affine::new([m00, m10, m01, m11, tx, ty])
}

/// Whether the projected front face is turned away (determinant of the 2x2 part < 0).
pub fn transform_3d_is_back_facing(rotation_deg: [f64; 3]) -> bool {
    transform_3d_determinant(rotation_deg) < 0.0
}

/// The projected 2x2 determinant; 0 means edge-on.
pub fn transform_3d_determinant(rotation_deg: [f64; 3]) -> f64 {
    let [[a, b, _], [c, d, _], _] = rotation_matrix(rotation_deg);
    a * d - b * c
}

/// The Z coordinate after the effect: local point `(x, y, 0)`, rotated, with `depth` along local Z.
///
/// Uses the same rotation, pivot and sanitising as [`transform_3d_affine`]. Z grows toward the
/// viewer, so a larger result is nearer.
pub fn transform_3d_z(rotation_deg: [f64; 3], depth: f64, origin: [f64; 2], width: f64, height: f64, x: f64, y: f64) -> f64 {
    let [_, _, [m20, m21, m22]] = rotation_matrix(rotation_deg);
    let [px, py] = pivot(origin, width, height);
    m20 * (finite_or_zero(x) - px) + m21 * (finite_or_zero(y) - py) + m22 * finite_or_zero(depth)
}

/// The rows of `R = Rz * Ry * Rx`, row-major: the 3D rotation the effect applies to a flat layer.
///
/// `rotation_deg` is X, Y and Z Euler angles in degrees, with X applied first. Non-finite angles
/// count as zero, as in [`transform_3d_affine`].
pub fn rotation_matrix(rotation_deg: [f64; 3]) -> [[f64; 3]; 3] {
    let [x, y, z] = rotation_deg.map(|deg| finite_or_zero(deg).to_radians());
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    [[cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx], [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx], [-sy, cy * sx, cy * cx]]
}

/// The pivot in the layer's local box: `origin` percent along each axis, clamped to the box.
fn pivot(origin: [f64; 2], width: f64, height: f64) -> [f64; 2] {
    let [x, y] = origin.map(|pct| if pct.is_finite() { pct.clamp(0.0, 100.0) } else { 50.0 });
    [finite_or_zero(width) * x / 100.0, finite_or_zero(height) * y / 100.0]
}

/// `v`, or 0 when it is NaN or infinite.
fn finite_or_zero(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}
