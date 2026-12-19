//! Where a per-side border on a rounded rectangle runs: the two edges it is painted between,
//! shared by whatever draws it and whatever hit-tests it.

use crate::{Point, Rect, fit_radii};

/// `(rx, ry)` corner radii `[tl, tr, br, bl]`: a quarter ellipse each, square where both are 0.
pub type CornerPairs = [(f64, f64); 4];

/// A per-side border, like a CSS border: painted inside `outer` and outside `inner`.
#[derive(Clone, Copy, Debug)]
pub struct BorderEdges {
    pub outer: Rect,
    pub outer_radii: CornerPairs,
    /// No hole where the border widths meet or pass each other.
    pub inner: Option<Rect>,
    pub inner_radii: CornerPairs,
    /// The factor the inner radii were shrunk by to fit the hole (1 when they fit as they are).
    pub inner_fit: f64,
}

/// The edges of borders `[top, right, bottom, left]` on a `width` × `height` rectangle with corner
/// radii `[tl, tr, br, bl]`, `out` of each width lying outside the box (0 inside, 0.5 centred, 1
/// outside). The box grows by that part of each side's width, and each non-zero radius with it; the
/// inner edge is inset by the rest, with corners `max(0, R − width)` across and down (square where
/// either is 0), shrunk by one factor where two on an edge add up to more than it, as CSS does.
pub fn border_edges(width: f64, height: f64, radii: [f64; 4], sides: [f64; 4], out: f64) -> BorderEdges {
    let [t, r, b, l] = sides.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
    let radii = fit_radii(width, height, radii);
    // Each corner's radius with the widths across and down it, clockwise from the top-left.
    let corners = [(radii[0], l, t), (radii[1], r, t), (radii[2], r, b), (radii[3], l, b)];
    let outer = Rect::new(-l * out, -t * out, width + r * out, height + b * out);
    let outer_radii = corners.map(|(rr, x, y)| if rr > 0.0 { (rr + x * out, rr + y * out) } else { (0.0, 0.0) });
    let k = 1.0 - out;
    let hole = Rect::new(l * k, t * k, width - r * k, height - b * k);
    if hole.width() <= 0.0 || hole.height() <= 0.0 {
        return BorderEdges { outer, outer_radii, inner: None, inner_radii: [(0.0, 0.0); 4], inner_fit: 1.0 };
    }
    let inset = corners.map(|(rr, x, y)| {
        let (rx, ry) = (rr - x * k, rr - y * k);
        if rx > 0.0 && ry > 0.0 { (rx, ry) } else { (0.0, 0.0) }
    });
    let [tl, tr, br, bl] = inset;
    let edges = [(hole.width(), tl.0 + tr.0), (hole.width(), bl.0 + br.0), (hole.height(), tl.1 + bl.1), (hole.height(), tr.1 + br.1)];
    let fit = edges.iter().filter(|(_, sum)| *sum > 0.0).fold(1.0_f64, |m, (len, sum)| m.min(len / sum));
    BorderEdges { outer, outer_radii, inner: Some(hole), inner_radii: inset.map(|(rx, ry)| (rx * fit, ry * fit)), inner_fit: fit }
}

impl BorderEdges {
    /// Whether `p` is on the border, or within about `tol` of it. Corner smoothing is not taken
    /// into account.
    pub fn covers(&self, p: Point, tol: f64) -> bool {
        self.in_outer(p, tol) && self.out_of_hole(p, tol)
    }

    /// Whether `p` is inside the outer edge, or within about `tol` of it.
    pub fn in_outer(&self, p: Point, tol: f64) -> bool {
        in_corner_rect(self.outer.inflate(tol, tol), grow(self.outer_radii, tol), p)
    }

    /// Whether `p` is outside the hole the border leaves (there is none where the widths meet), or
    /// within about `tol` of its edge.
    pub fn out_of_hole(&self, p: Point, tol: f64) -> bool {
        self.inner.is_none_or(|inner| {
            inner.width() <= 2.0 * tol || inner.height() <= 2.0 * tol || !in_corner_rect(inner.inflate(-tol, -tol), grow(self.inner_radii, -tol), p)
        })
    }
}

/// `radii` grown by `by` (shrunk when negative), square corners staying square.
fn grow(radii: CornerPairs, by: f64) -> CornerPairs {
    radii.map(|(rx, ry)| if rx > 0.0 { ((rx + by).max(0.0), (ry + by).max(0.0)) } else { (rx, ry) })
}

/// Whether `p` is in rectangle `r` with a quarter ellipse at each corner.
fn in_corner_rect(r: Rect, [tl, tr, br, bl]: CornerPairs, p: Point) -> bool {
    if p.x < r.x0 || p.x > r.x1 || p.y < r.y0 || p.y > r.y1 {
        return false;
    }
    // Each corner and the direction of its ellipse's centre from it.
    [(r.x0, r.y0, 1.0, 1.0, tl), (r.x1, r.y0, -1.0, 1.0, tr), (r.x1, r.y1, -1.0, -1.0, br), (r.x0, r.y1, 1.0, -1.0, bl)].iter().all(
        |&(x, y, sx, sy, (rx, ry))| {
            if rx <= 0.0 || ry <= 0.0 {
                return true;
            }
            let (dx, dy) = ((p.x - (x + sx * rx)) * sx, (p.y - (y + sy * ry)) * sy);
            dx >= 0.0 || dy >= 0.0 || (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.0
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_border_lies_between_its_two_edges() {
        // 100 × 60, radius 30, a 20 border at the bottom, outside: the corner is 30 across, 50 down.
        let e = border_edges(100.0, 60.0, [30.0; 4], [0.0, 0.0, 20.0, 0.0], 1.0);
        assert!(e.covers(Point::new(50.0, 70.0), 0.0));
        assert!(!e.covers(Point::new(50.0, 30.0), 2.0), "the hole");
        assert!(!e.covers(Point::new(2.0, 70.0), 2.0), "past the corner");
        // Widths that meet leave no hole, and junk widths count as none.
        let full = border_edges(10.0, 10.0, [0.0; 4], [5.0, 5.0, 5.0, 5.0], 0.0);
        assert!(full.inner.is_none() && full.covers(Point::new(5.0, 5.0), 0.0));
        let junk = border_edges(10.0, 10.0, [0.0; 4], [f64::NAN, -1.0, f64::INFINITY, 0.0], 1.0);
        assert_eq!(junk.outer, Rect::new(0.0, 0.0, 10.0, 10.0));
    }
}
