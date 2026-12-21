//! Cutting a nested frame's layout grids to the outline of each frame that clips it, as the page
//! is drawn: rounded, bevelled, concave and notched corners and rotated frames included. Egui
//! clips only to rectangles and fills only convex shapes, so an outline is split into convex
//! pieces (horizontal trapezoids between its vertices) and each grid line and band is cut against
//! them. A cut band is filled as one mesh, so the pieces show no seams where they meet.

use egui::{Color32, Mesh, Pos2, Vec2, pos2, vec2};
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
        // Heights apart by rounding only (a circle's flattened points) are one: a strip between
        // them would have no area.
        let same = tolerance.abs() * 1e-3;
        ys.dedup_by(|b, a| *b - *a <= same);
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

    /// The parts of segment `a`–`b` inside the area, each drawn once: a line along the side two
    /// pieces share lies in both, and drawn from each it would show darker.
    pub(super) fn segment(&self, a: Point, b: Point) -> Vec<(Point, Point)> {
        let sb = figcraft_geom::Rect::from_points(a, b);
        let mut spans: Vec<(f64, f64)> = self
            .0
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
                (t1 > t0).then_some((t0, t1))
            })
            .collect();
        spans.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut merged: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
        for (t0, t1) in spans {
            match merged.last_mut() {
                Some(last) if t0 <= last.1 + 1e-9 => last.1 = last.1.max(t1),
                _ => merged.push((t0, t1)),
            }
        }
        merged.into_iter().map(|(t0, t1)| (a.lerp(b, t0), a.lerp(b, t1))).collect()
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
                // A part with no area (where the polygon's side runs along a strip's) has nothing
                // to fill, and its edges would be smoothed across the parts beside it.
                let size = pb.width() + pb.height();
                (out.len() >= 3 && area(&out) > 1e-9 * size * size).then_some(out)
            })
            .collect()
    }
}

/// A polygon's area, whichever way it winds.
pub(super) fn area(poly: &[Point]) -> f64 {
    sides(poly).map(|(a, b)| a.to_vec2().cross(b.to_vec2())).sum::<f64>().abs() / 2.0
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

/// How close two screen coordinates are to count as one (points).
const SAME: f32 = 1e-3;

/// One fill of colour `col` over the convex `pieces` of a cut band (screen points), smoothed only
/// along its outside: a strip `feather` wide fades out past every edge except where two pieces
/// meet. The pieces only meet along horizontal lines (the clip areas' strips), and each filled as a
/// shape of its own would fade there too and show a seam across the band.
pub(super) fn band_mesh(pieces: &[Vec<Pos2>], col: Color32, feather: f32) -> Mesh {
    // Pieces with no area fill nothing and would only add smoothing across their neighbours.
    let pieces: Vec<&Vec<Pos2>> = pieces.iter().filter(|p| p.len() >= 3 && screen_area(p) > f64::from(SAME * SAME)).collect();
    let centre = |p: &[Pos2]| p.iter().fold(Vec2::ZERO, |s, q| s + q.to_vec2()) / p.len() as f32;
    let centres: Vec<Vec2> = pieces.iter().map(|p| centre(p)).collect();
    let mut mesh = Mesh::default();
    for p in &pieces {
        let base = mesh.vertices.len() as u32;
        p.iter().for_each(|q| mesh.colored_vertex(*q, col));
        for i in 1..p.len() as u32 - 1 {
            mesh.add_triangle(base, base + i, base + i + 1);
        }
    }
    for (k, p) in pieces.iter().enumerate() {
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let d = b - a;
            if d.length() < SAME {
                continue;
            }
            // Outward: away from the piece's centre.
            let mut n = vec2(d.y, -d.x).normalized();
            if n.dot(centres[k] - a.to_vec2()) > 0.0 {
                n = -n;
            }
            if d.y.abs() >= SAME {
                fade(&mut mesh, a, b, n * feather, col);
                continue;
            }
            // A horizontal side fades only where no piece on its other side meets it.
            let above = centres[k].y < a.y;
            let met: Vec<(f32, f32)> = pieces
                .iter()
                .zip(&centres)
                .filter(|(_, c)| (c.y < a.y) != above)
                .flat_map(|(q, _)| {
                    (0..q.len()).map(|j| (q[j], q[(j + 1) % q.len()])).filter(|(s, t)| (s.y - a.y).abs() < SAME && (t.y - a.y).abs() < SAME)
                })
                .map(|(s, t)| (s.x.min(t.x), s.x.max(t.x)))
                .collect();
            for (x0, x1) in uncovered((a.x.min(b.x), a.x.max(b.x)), &met) {
                fade(&mut mesh, pos2(x0, a.y), pos2(x1, a.y), n * feather, col);
            }
        }
    }
    mesh
}

/// A screen polygon's area, measured from its first point in f64 so a small piece far from the
/// origin keeps its area.
pub(super) fn screen_area(p: &[Pos2]) -> f64 {
    let Some(o) = p.first() else { return 0.0 };
    let rel = |q: &Pos2| (f64::from(q.x - o.x), f64::from(q.y - o.y));
    (0..p.len()).map(|i| (rel(&p[i]), rel(&p[(i + 1) % p.len()]))).map(|(a, b)| a.0 * b.1 - a.1 * b.0).sum::<f64>().abs() / 2.0
}

/// A strip from side `a`–`b` (colour `col`) out by `out`, fading to clear.
fn fade(mesh: &mut Mesh, a: Pos2, b: Pos2, out: Vec2, col: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(a, col);
    mesh.colored_vertex(b, col);
    mesh.colored_vertex(b + out, Color32::TRANSPARENT);
    mesh.colored_vertex(a + out, Color32::TRANSPARENT);
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

/// The parts of span `s` that none of `cover` covers.
fn uncovered(s: (f32, f32), cover: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut cover: Vec<(f32, f32)> = cover.iter().filter(|c| c.1 > s.0 && c.0 < s.1).copied().collect();
    cover.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out = Vec::new();
    let mut at = s.0;
    for (c0, c1) in cover {
        if c0 > at + SAME {
            out.push((at, c0));
        }
        at = at.max(c1);
    }
    if s.1 > at + SAME {
        out.push((at, s.1));
    }
    out
}
