//! Curves as the system's own graphics (Core Graphics) draw them on pages that come from an app that
//! draws with it ([`Document::system_drawing`](figcraft_doc::Document::system_drawing)): as straight
//! pieces. A small circle's edge then lies up to a sixth of a pixel inside the true one, which shows as a
//! lighter rim round icons and buttons. The rule was measured on what that public framework draws.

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
