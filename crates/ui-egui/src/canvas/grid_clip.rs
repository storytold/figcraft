//! Cutting a nested frame's layout grids to the outline of each frame that clips it, as the page
//! is drawn: rounded, bevelled, concave and notched corners and rotated frames included. Egui
//! clips only to rectangles and fills only convex shapes, so an outline is split into convex
//! pieces (horizontal trapezoids between its vertices) and each grid line and band is cut against
//! them.

use figcraft_geom::kurbo::PathEl;
use figcraft_geom::{BezPath, Point};

/// The most outline edges split into pieces; past it the outline's box stands in.
const MAX_EDGES: usize = 2_000;

/// An area as disjoint convex pieces (page coordinates), each with its box.
pub(super) struct ClipArea(Vec<(Vec<Point>, figcraft_geom::Rect)>);

impl ClipArea {
    /// The area inside closed outline `path` (even-odd), flattened to within `tolerance`.
    pub(super) fn of(path: &BezPath, tolerance: f64) -> Self {
        let edges = edges(path, tolerance);
        if edges.len() > MAX_EDGES {
            let b = figcraft_geom::Shape::bounding_box(path);
            return Self(vec![(vec![Point::new(b.x0, b.y0), Point::new(b.x1, b.y0), Point::new(b.x1, b.y1), Point::new(b.x0, b.y1)], b)]);
        }
        let mut ys: Vec<f64> = edges.iter().flat_map(|(a, b)| [a.y, b.y]).filter(|y| y.is_finite()).collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup();
        let mut pieces = Vec::new();
        for w in ys.windows(2) {
            let (y0, y1) = (w[0], w[1]);
            let ym = (y0 + y1) / 2.0;
            let x_at = |(a, b): &(Point, Point), y: f64| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
            let mut across: Vec<(f64, f64, f64)> =
                edges.iter().filter(|(a, b)| a.y.min(b.y) <= ym && a.y.max(b.y) > ym).map(|e| (x_at(e, ym), x_at(e, y0), x_at(e, y1))).collect();
            across.sort_by(|p, q| p.0.total_cmp(&q.0));
            for pair in across.chunks_exact(2) {
                let (l, r) = (pair[0], pair[1]);
                let quad = vec![Point::new(l.1, y0), Point::new(r.1, y0), Point::new(r.2, y1), Point::new(l.2, y1)];
                let b = figcraft_geom::points_bounds(quad.iter().copied()).unwrap_or_default();
                pieces.push((quad, b));
            }
        }
        Self(pieces)
    }

    /// The parts of segment `a`–`b` inside the area.
    pub(super) fn segment(&self, a: Point, b: Point) -> Vec<(Point, Point)> {
        let sb = figcraft_geom::Rect::from_points(a, b);
        self.0
            .iter()
            .filter(|(_, pb)| overlaps(*pb, sb))
            .filter_map(|(piece, _)| {
                let (mut t0, mut t1) = (0.0f64, 1.0f64);
                let s = orientation(piece);
                for (e0, e1) in sides(piece) {
                    // Inside where s × cross(e1 - e0, p - e0) ≥ 0, linear in t along the segment.
                    let f0 = s * (e1 - e0).cross(a - e0);
                    let f1 = s * (e1 - e0).cross(b - e0);
                    if f0 < 0.0 && f1 < 0.0 {
                        return None;
                    }
                    if f0 < 0.0 {
                        t0 = t0.max(f0 / (f0 - f1));
                    } else if f1 < 0.0 {
                        t1 = t1.min(f0 / (f0 - f1));
                    }
                }
                (t1 > t0).then(|| (a.lerp(b, t0), a.lerp(b, t1)))
            })
            .collect()
    }

    /// The parts of convex polygon `poly` inside the area, each convex.
    pub(super) fn polygon(&self, poly: &[Point]) -> Vec<Vec<Point>> {
        let Some(pb) = figcraft_geom::points_bounds(poly.iter().copied()) else { return vec![] };
        self.0
            .iter()
            .filter(|(_, b)| overlaps(*b, pb))
            .filter_map(|(piece, _)| {
                let s = orientation(piece);
                let mut out = poly.to_vec();
                for (e0, e1) in sides(piece) {
                    if out.is_empty() {
                        break;
                    }
                    let inside = |p: Point| s * (e1 - e0).cross(p - e0);
                    let mut next = Vec::with_capacity(out.len() + 1);
                    for (i, &p) in out.iter().enumerate() {
                        let q = out[(i + 1) % out.len()];
                        let (fp, fq) = (inside(p), inside(q));
                        if fp >= 0.0 {
                            next.push(p);
                        }
                        if (fp >= 0.0) != (fq >= 0.0) {
                            next.push(p.lerp(q, fp / (fp - fq)));
                        }
                    }
                    out = next;
                }
                (out.len() >= 3).then_some(out)
            })
            .collect()
    }
}

/// The outline's straight edges (closed per subpath), horizontal ones left out.
fn edges(path: &BezPath, tolerance: f64) -> Vec<(Point, Point)> {
    let mut out = Vec::new();
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    let push = |a: Point, b: Point, out: &mut Vec<(Point, Point)>| {
        if a.y != b.y {
            out.push((a, b));
        }
    };
    figcraft_geom::kurbo::flatten(path.iter(), tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            push(last, start, &mut out);
            (start, last) = (p, p);
        }
        PathEl::LineTo(p) => {
            push(last, p, &mut out);
            last = p;
        }
        PathEl::ClosePath => {
            push(last, start, &mut out);
            last = start;
        }
        _ => {}
    });
    push(last, start, &mut out);
    out
}

/// The polygon's sides, the last back to the first.
fn sides(poly: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    poly.iter().enumerate().map(|(i, p)| (*p, poly[(i + 1) % poly.len()]))
}

/// 1 when the polygon winds so its inside is left of each side (positive cross product), else -1.
fn orientation(poly: &[Point]) -> f64 {
    let area: f64 = sides(poly).map(|(a, b)| a.to_vec2().cross(b.to_vec2())).sum();
    if area >= 0.0 { 1.0 } else { -1.0 }
}

fn overlaps(a: figcraft_geom::Rect, b: figcraft_geom::Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}
