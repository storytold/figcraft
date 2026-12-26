//! Calibrated, finite affine transforms in dial-local coordinates.
use super::core::PointMilli;

const TURN: u32 = 360_000_000;
pub const MAX_DIM: f64 = 8192.0;
const MAX_COEFF: f64 = 1_000_000.0;
const PIVOT_TOLERANCE: f64 = 0.005;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryError {
    InvalidSize,
    InvalidPoint,
    InvalidMatrix,
    InvalidAngle,
    PivotNotAtAnchor,
}

pub fn validate_size(size: [f64; 2]) -> Result<(), GeometryError> {
    if size.iter().all(|v| v.is_finite() && *v > 0.0 && *v <= MAX_DIM) { Ok(()) } else { Err(GeometryError::InvalidSize) }
}

fn point(p: PointMilli) -> [f64; 2] {
    [f64::from(p.x) / 1000.0, f64::from(p.y) / 1000.0]
}

pub fn validate_point(p: PointMilli, size: [f64; 2]) -> Result<(), GeometryError> {
    validate_size(size)?;
    let [x, y] = point(p);
    if x < 0.0 || x > size[0] || y < 0.0 || y > size[1] { Err(GeometryError::InvalidPoint) } else { Ok(()) }
}

pub fn validate_matrix(m: [f64; 6]) -> Result<(), GeometryError> {
    if !m.iter().all(|v| v.is_finite() && v.abs() <= MAX_COEFF) {
        return Err(GeometryError::InvalidMatrix);
    }
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-9 {
        return Err(GeometryError::InvalidMatrix);
    }
    Ok(())
}

fn at(m: [f64; 6], p: [f64; 2]) -> [f64; 2] {
    [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
}

/// Explicit calibration: source author angle and axle are not guessed from the layer name or box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    source: [f64; 6],
    pivot: PointMilli,
    anchor: PointMilli,
    authored_angle: u32,
}

impl Calibration {
    pub fn new(
        source: [f64; 6],
        pivot: PointMilli,
        anchor: PointMilli,
        authored_angle: u32,
        layer_size: [f64; 2],
        dial_size: [f64; 2],
    ) -> Result<Self, GeometryError> {
        validate_matrix(source)?;
        validate_point(pivot, layer_size)?;
        validate_point(anchor, dial_size)?;
        if authored_angle >= TURN {
            return Err(GeometryError::InvalidAngle);
        }
        let actual = at(source, point(pivot));
        let expected = point(anchor);
        if (actual[0] - expected[0]).hypot(actual[1] - expected[1]) > PIVOT_TOLERANCE {
            return Err(GeometryError::PivotNotAtAnchor);
        }
        Ok(Self { source, pivot, anchor, authored_angle })
    }

    /// R(theta - author_angle) * source linear part, then solve translation for the axle.
    /// In y-down coordinates, positive rotation moves an upward-pointing hand toward the right.
    pub fn pose(self, target_angle: u32) -> Result<[f64; 6], GeometryError> {
        if target_angle >= TURN {
            return Err(GeometryError::InvalidAngle);
        }
        let delta = (f64::from(target_angle) - f64::from(self.authored_angle)) / 1_000_000.0;
        let (sin, cos) = delta.to_radians().sin_cos();
        let [a, b, c, d, _, _] = self.source;
        let [a, b, c, d] = [cos * a - sin * b, sin * a + cos * b, cos * c - sin * d, sin * c + cos * d];
        let [px, py] = point(self.pivot);
        let [ax, ay] = point(self.anchor);
        let m = [a, b, c, d, ax - a * px - c * py, ay - b * px - d * py];
        validate_matrix(m)?;
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: PointMilli = PointMilli { x: 10_000, y: 80_000 };
    const A: PointMilli = PointMilli { x: 100_000, y: 100_000 };
    const SOURCE: [f64; 6] = [0.0, 1.0, -1.0, 0.0, 180.0, 90.0];

    fn close(a: [f64; 2], b: [f64; 2]) {
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-7);
    }

    #[test]
    fn rotated_source_is_not_rotated_twice_and_keeps_axle() {
        let c = Calibration::new(SOURCE, P, A, 90_000_000, [20.0, 100.0], [200.0, 200.0]).unwrap();
        for angle in [0, 90_000_000, 180_000_000, 270_000_000, 359_999_999] {
            close(at(c.pose(angle).unwrap(), point(P)), point(A));
        }
        close(at(c.pose(0).unwrap(), [10.0, 0.0]), [100.0, 20.0]);
        close(at(c.pose(90_000_000).unwrap(), [10.0, 0.0]), [180.0, 100.0]);
        close(at(c.pose(180_000_000).unwrap(), [10.0, 0.0]), [100.0, 180.0]);
        close(at(c.pose(270_000_000).unwrap(), [10.0, 0.0]), [20.0, 100.0]);
        assert_eq!(c.pose(90_000_000).unwrap(), SOURCE);
    }

    #[test]
    fn rejects_singular_nonfinite_wrong_axle_and_bad_dimensions() {
        assert_eq!(validate_matrix([1.0, 0.0, 0.0, 0.0, 0.0, 0.0]), Err(GeometryError::InvalidMatrix));
        assert_eq!(validate_matrix([f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0]), Err(GeometryError::InvalidMatrix));
        let bad = PointMilli { x: 100_000, y: 90_000 };
        assert_eq!(Calibration::new(SOURCE, P, bad, 90_000_000, [20.0, 100.0], [200.0, 200.0]), Err(GeometryError::PivotNotAtAnchor));
        assert_eq!(validate_point(P, [20.0, 70.0]), Err(GeometryError::InvalidPoint));
        assert_eq!(validate_size([0.0, 2.0]), Err(GeometryError::InvalidSize));
        assert_eq!(validate_size([MAX_DIM + 1.0, 2.0]), Err(GeometryError::InvalidSize));
        let c = Calibration::new(SOURCE, P, A, 90_000_000, [20.0, 100.0], [200.0, 200.0]).unwrap();
        assert_eq!(c.pose(TURN), Err(GeometryError::InvalidAngle));
    }
}
