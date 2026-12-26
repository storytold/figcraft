//! Curves as the system's own graphics (Core Graphics) draw them on pages that come from an app that
//! draws with it ([`Document::system_drawing`](figcraft_doc::Document::system_drawing)): as straight
//! pieces. A small circle's edge then lies up to a sixth of a pixel inside the true one, which shows as a
//! lighter rim round icons and buttons. The rule was measured on what that public framework draws.

use figcraft_geom::kurbo::{PathEl, PathSeg};
use figcraft_geom::{BezPath, Point as Pt, Shape, Vec2};
use tiny_skia::{Path, PathBuilder, PathSegment, Point, Transform};

/// A curve is halved while either of its handles' bends (how far a handle is from the middle of its
/// neighbours, twice; device pixels, the larger of across and down) is over this.
const BEND: f32 = 0.16;
/// The most times a curve is halved.
const MAX_HALVINGS: u32 = 10;

/// `path` with its curves as the straight pieces the system draws them as through `xf` (to device
/// pixels); `None` for a path without curves.
pub(crate) fn chords(path: &Path, xf: Transform) -> Option<Path> {
    if !path.segments().any(|s| matches!(s, PathSegment::QuadTo(..) | PathSegment::CubicTo(..))) {
        return None;
    }
    let mut out = PathBuilder::new();
    let mut from = Point::zero();
    for s in path.segments() {
        match s {
            PathSegment::MoveTo(p) => out.move_to(p.x, p.y),
            PathSegment::LineTo(p) => out.line_to(p.x, p.y),
            PathSegment::QuadTo(c, p) => {
                let third = |a: Point| Point::from_xy(a.x + (c.x - a.x) * 2.0 / 3.0, a.y + (c.y - a.y) * 2.0 / 3.0);
                halve([from, third(from), third(p), p], xf, MAX_HALVINGS, &mut out);
            }
            PathSegment::CubicTo(a, b, p) => halve([from, a, b, p], xf, MAX_HALVINGS, &mut out),
            PathSegment::Close => out.close(),
        }
        if let PathSegment::MoveTo(p) | PathSegment::LineTo(p) | PathSegment::QuadTo(_, p) | PathSegment::CubicTo(_, _, p) = s {
            from = p;
        }
    }
    out.finish()
}

/// The straight pieces of the curve `p`, from its start, into `out`.
fn halve(p: [Point; 4], xf: Transform, left: u32, out: &mut PathBuilder) {
    let bend = |a: Point, b: Point, c: Point| {
        let (x, y) = (a.x - 2.0 * b.x + c.x, a.y - 2.0 * b.y + c.y);
        (x * xf.sx + y * xf.kx).abs().max((x * xf.ky + y * xf.sy).abs())
    };
    let [a, b, c, d] = p;
    // Not finite: one piece.
    let bends = bend(a, b, c).max(bend(b, c, d)) > BEND;
    if left == 0 || !bends {
        out.line_to(d.x, d.y);
        return;
    }
    let mid = |a: Point, b: Point| Point::from_xy((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let (ab, bc, cd) = (mid(a, b), mid(b, c), mid(c, d));
    let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
    let m = mid(abc, bcd);
    halve([a, ab, abc, m], xf, left - 1, out);
    halve([m, bcd, cd, d], xf, left - 1, out);
}

/// `path` grown by `by` (shrunk where that is negative) as one shape, its rounded corners longer in
/// radius by as much and its square ones square: for one closed convex shape (a rounded box, a
/// circle, a capsule). `None` for any other path, or one that shrinks past a corner's radius or to nothing,
/// or (unless `square`) one with a square corner.
pub(crate) fn grown(path: &BezPath, by: f64, square: bool) -> Option<BezPath> {
    let sides = sides(path)?;
    // Clockwise on screen or not: which way is out.
    let turn = path.area().signum();
    if !(by.is_finite() && turn != 0.0) {
        return None;
    }
    let out = |along: Vec2| Vec2::new(along.y, -along.x) * (turn * by);
    let moved = |s: &Side| -> Option<Side> {
        let (from, to) = (s.from + out(s.leaves), s.to + out(s.arrives));
        let (was, is) = (s.to - s.from, to - from);
        // Turned round: nothing is left of it.
        if was.dot(is) <= 0.0 {
            return None;
        }
        let k = is.hypot() / was.hypot();
        let handles = s.handles.map(|(a, b)| (from + (a - s.from) * k, to + (b - s.to) * k));
        Some(Side { from, to, handles, ..*s })
    };
    let wide = sides.iter().map(moved).collect::<Option<Vec<_>>>()?;
    let mut starts = Vec::with_capacity(wide.len());
    for (i, s) in wide.iter().enumerate() {
        let before = wide.get((i + wide.len() - 1) % wide.len())?;
        let bend = before.arrives.cross(s.leaves);
        // A square corner between two straight sides: where they meet.
        starts.push(if bend.abs() < 1e-3 {
            s.from
        } else if square && bend * turn > 0.0 && before.arrives.dot(s.leaves) > -1e-3 && before.handles.is_none() && s.handles.is_none() {
            before.to + before.arrives * ((s.from - before.to).cross(s.leaves) / bend)
        } else {
            return None;
        });
    }
    let mut path = BezPath::new();
    for (i, (s, start)) in wide.iter().zip(&starts).enumerate() {
        // Shrunk past where its neighbours meet, a straight side runs backwards: nothing is left.
        let next = starts.get((i + 1) % starts.len())?;
        if s.handles.is_none() && (*next - *start).dot(s.leaves) < 1e-9 {
            return None;
        }
        if i == 0 {
            path.move_to(*start);
        } else {
            path.line_to(*start);
        }
        if let Some((a, b)) = s.handles {
            path.curve_to(a, b, s.to);
        }
    }
    path.close_path();
    Some(path)
}

/// A straight or curved piece of a shape's outline, and the (unit) directions it leaves and arrives in.
struct Side {
    from: Pt,
    to: Pt,
    handles: Option<(Pt, Pt)>,
    leaves: Vec2,
    arrives: Vec2,
}

/// The sides of `path`, one closed convex shape of a few straight and cubic pieces; `None` for any other.
fn sides(path: &BezPath) -> Option<Vec<Side>> {
    const MOST: usize = 64;
    let turn = path.area().signum();
    let mut sides: Vec<Side> = Vec::new();
    for (i, seg) in path.segments().enumerate() {
        let (from, to, handles) = match seg {
            PathSeg::Line(l) => (l.p0, l.p1, None),
            PathSeg::Cubic(c) => (c.p0, c.p3, Some((c.p1, c.p2))),
            PathSeg::Quad(_) => return None,
        };
        if i >= MOST || sides.last().is_some_and(|s| (s.to - from).hypot() > 1e-9) {
            return None;
        }
        if (to - from).hypot() < 1e-9 {
            continue;
        }
        let (a, b) = handles.unwrap_or((to, from));
        let (first, middle, last) = (a - from, if handles.is_some() { b - a } else { to - from }, to - b);
        // Bends one way only, by less than half a turn.
        if handles.is_some() && (first.cross(middle) * turn < -1e-6 || middle.cross(last) * turn < -1e-6 || first.dot(last) < -1e-6) {
            return None;
        }
        let unit = |v: Vec2| (v.hypot() > 1e-9).then(|| v / v.hypot());
        sides.push(Side { from, to, handles, leaves: unit(first)?, arrives: unit(last)? });
    }
    let closed = path.elements().iter().filter(|e| matches!(e, PathEl::MoveTo(_))).count() == 1
        && sides.first().zip(sides.last()).is_some_and(|(a, z)| (z.to - a.from).hypot() < 1e-9);
    closed.then_some(sides)
}
