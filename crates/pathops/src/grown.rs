//! A rounded box's outline grown by a width of its own on each side, its corners as smooth as the
//! box's: the outer edge of a border outside a box ([`crate::side_strokes_along`]).

use figcraft_geom::kurbo::{BezPath, CubicBez, ParamCurve, ParamCurveDeriv, PathEl, Point};

/// One axis of a corner: coordinates within `radius` of the side at `side` (0, or the box's
/// length) are stretched away from the box's middle so that the side itself moves out by `by`.
#[derive(Clone, Copy)]
struct Axis {
    side: f64,
    radius: f64,
    by: f64,
}

impl Axis {
    /// Where the stretch starts: the end of the corner's radius.
    fn edge(self) -> f64 {
        if self.side > 0.0 { self.side - self.radius } else { self.radius }
    }

    fn stretches(self, v: f64) -> bool {
        self.radius > 0.0 && (v - self.side).abs() < self.radius
    }

    /// `v` moved: stretched, or left where it is.
    fn map(self, v: f64, stretch: bool) -> f64 {
        if stretch { self.edge() + (v - self.edge()) * (self.radius + self.by) / self.radius } else { v }
    }
}

/// The parameter at which `c`, monotone in `f`, passes `at`.
fn crossing(c: CubicBez, f: fn(Point) -> f64, at: f64) -> Option<f64> {
    let (from, to) = (f(c.p0) - at, f(c.p3) - at);
    if from * to >= 0.0 {
        return None;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..50 {
        let mid = f64::midpoint(lo, hi);
        if (f(c.eval(mid)) - at) * from > 0.0 { lo = mid } else { hi = mid }
    }
    Some(f64::midpoint(lo, hi))
}

/// `outline`, the clockwise outline of a `w` × `h` box with corner `radii` `[tl, tr, br, bl]`, with
/// its sides `[top, right, bottom, left]` moved out by `by`. A rounded corner is stretched into an
/// ellipse over its radius and unchanged past it, so along a side that doesn't move the outline
/// stays what it was; a square corner stays square.
pub(crate) fn grown_by_side(outline: &BezPath, (w, h): (f64, f64), radii: [f64; 4], by: [f64; 4]) -> BezPath {
    let [t, r, b, l] = by;
    let [tl, tr, br, bl] = radii;
    let (left, right) = (|radius| Axis { side: 0.0, radius, by: l }, |radius| Axis { side: w, radius, by: r });
    let (top, bottom) = (|radius| Axis { side: 0.0, radius, by: t }, |radius| Axis { side: h, radius, by: b });
    // Ends of straight parts lie on the sides, past every radius.
    let slack = 1e-9 * w.max(h);
    let on = |v: f64, len: f64, before: f64, after: f64| {
        if v < slack {
            -before
        } else if v > len - slack {
            len + after
        } else {
            v
        }
    };
    let end = |p: Point| Point::new(on(p.x, w, l, r), on(p.y, h, t, b));
    let mut out = BezPath::new();
    let mut last = Point::ORIGIN;
    for el in outline.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                out.move_to(end(p));
                last = p;
            }
            PathEl::LineTo(p) => {
                out.line_to(end(p));
                last = p;
            }
            PathEl::CurveTo(p1, p2, p3) => {
                let c = CubicBez::new(last, p1, p2, p3);
                // Clockwise round the box, the way a corner is run through tells which one it is.
                let way = c.deriv().eval(0.5).to_vec2();
                let (x, y) = match (way.x >= 0.0, way.y >= 0.0) {
                    (true, true) => (right(tr), top(tr)),
                    (false, true) => (right(br), bottom(br)),
                    (false, false) => (left(bl), bottom(bl)),
                    (true, false) => (left(tl), top(tl)),
                };
                let mut cuts = [Some(0.0), crossing(c, |p| p.x, x.edge()), crossing(c, |p| p.y, y.edge()), Some(1.0)];
                cuts.sort_by(|a, b| a.unwrap_or(0.0).total_cmp(&b.unwrap_or(0.0)));
                let mut from = 0.0;
                for to in cuts.into_iter().flatten().filter(|to| *to > 0.0) {
                    let part = c.subsegment(from..to);
                    let mid = part.eval(0.5);
                    let at = |p: Point| Point::new(x.map(p.x, x.stretches(mid.x)), y.map(p.y, y.stretches(mid.y)));
                    out.curve_to(at(part.p1), at(part.p2), at(part.p3));
                    from = to;
                }
                last = p3;
            }
            PathEl::QuadTo(_, p) => last = p,
            PathEl::ClosePath => out.close_path(),
        }
    }
    out
}
