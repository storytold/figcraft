//! FigCraft geometry.
//!
//! Re-exports [`kurbo`] and adds the shape builders a design tool needs: rectangles with independent
//! corner radii and corner smoothing (the "squircle" continuous-curvature corner), regular polygons
//! and stars (with rounded and smoothed vertices), and ellipse arcs / rings. Coordinates are y-down.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub use kurbo;
pub use kurbo::{Affine, BezPath, Point, Rect, Shape, Size, Vec2};

use kurbo::ParamCurve;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub mod measure;
mod simplify;
mod smooth;
mod transform;
pub use simplify::simplify_path;
pub use smooth::smooth_stroke;
pub use transform::*;

/// Corner radii in clockwise order from the top-left: `[tl, tr, br, bl]`.
pub type Radii = [f64; 4];

/// How the outline joins two sides at a rectangle's corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CornerStyle {
    #[default]
    Round,
    Chamfer,
    Concave,
    /// A square notch: the corner cut out as a square of the radius's side.
    Notch,
}

impl CornerStyle {
    pub fn is_round(&self) -> bool {
        *self == Self::Round
    }
}

/// The largest magnitude a shape builder takes for a size, radius or angle. kurbo subdivides an
/// arc in proportion to the sixth root of its radius, so an uncapped radius means an unbounded
/// number of segments: 1e36 is about a million cubics and 1e60 never returns. Sizes come from
/// files and commands, so they are capped here (the sanity bound `measure::finite_path` uses).
pub const MAX_COORD: f64 = 1e9;

/// `v` as a usable size, radius or angle: NaN and infinities are 0 and the magnitude is capped at
/// [`MAX_COORD`].
fn bounded(v: f64) -> f64 {
    if v.is_finite() { v.clamp(-MAX_COORD, MAX_COORD) } else { 0.0 }
}

/// The tolerance an arc of radius `r` is turned into cubics with: a hundredth of a unit, or a
/// millionth of the radius once that is more. kurbo's cubic count grows with radius ÷ tolerance,
/// so a fixed tolerance let a radius of 1e300 ask for more cubics than memory holds.
pub fn arc_tolerance(r: f64) -> f64 {
    // An infinite radius (finite inputs can overflow on the way, 1e300 squared) gets an infinite
    // tolerance: kurbo's count is then NaN, which it floors to its minimum of a few cubics.
    if r.is_finite() { (r.abs() * 1e-6).max(0.01) } else { f64::INFINITY }
}

/// Largest coordinate, radius or other number SVG path data may carry ([`svg_path`]).
pub const MAX_SVG_COORD: f64 = 1e9;

/// `d` (SVG path data) as a path. A number past [`MAX_SVG_COORD`] is refused before parsing: the
/// parser turns an arc into cubics by its radius at a fixed tolerance, so a radius of 1e300 would
/// be unbounded work and memory on the way to geometry that is refused anyway.
pub fn svg_path(d: &str) -> Result<BezPath, String> {
    if number_past(d, MAX_SVG_COORD) {
        return Err(format!("path data holds a number too large (past {MAX_SVG_COORD:e})"));
    }
    BezPath::from_svg(d).map_err(|e| e.to_string())
}

/// Whether a number in SVG path data `d` lies past ±`max` (or isn't finite). Numbers are split as
/// the SVG grammar does (`1-2` and `.5.5` are two each; `1e-3` is one).
fn number_past(d: &str, max: f64) -> bool {
    fn big(cur: &mut String, max: f64) -> bool {
        let big = cur.parse::<f64>().is_ok_and(|v| v.is_nan() || v.abs() > max);
        cur.clear();
        big
    }
    let (mut cur, mut dot, mut exp) = (String::new(), false, false);
    // Whether the command is an arc, and how many numbers it has had: the 4th and 5th of each
    // seven are flags, single `0`/`1` characters that may run into the next number unseparated.
    let (mut arc, mut idx) = (false, 0usize);
    for c in d.chars() {
        if cur.is_empty() && arc && matches!(idx % 7, 3 | 4) && matches!(c, '0' | '1') {
            idx += 1;
            (dot, exp) = (false, false);
            continue;
        }
        let continues = match c {
            '0'..='9' => true,
            '.' => !dot && !exp,
            'e' | 'E' => !exp && cur.chars().any(|c| c.is_ascii_digit()),
            '+' | '-' => cur.ends_with(['e', 'E']),
            _ => false,
        };
        if continues {
            dot |= c == '.';
            exp |= matches!(c, 'e' | 'E');
            cur.push(c);
            continue;
        }
        idx += cur.chars().any(|c| c.is_ascii_digit()) as usize;
        if big(&mut cur, max) {
            return true;
        }
        if c.is_ascii_alphabetic() {
            (arc, idx) = (matches!(c, 'A' | 'a'), 0);
        }
        (dot, exp) = (c == '.', false);
        if matches!(c, '+' | '-' | '.') {
            cur.push(c);
        }
    }
    big(&mut cur, max)
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

/// A rectangle path at the origin with per-corner radii and corner smoothing (0..=1, Figma's
/// "Corner smoothing"; 0.6 is the iOS look).
///
/// Radii are fitted with [`fit_radii`] so adjacent corners never overlap; when smoothing doesn't
/// fit, it is reduced first, then the radius.
pub fn rounded_rect(width: f64, height: f64, radii: Radii, smoothing: f64) -> BezPath {
    styled_rect(width, height, radii, smoothing, CornerStyle::Round)
}

/// A rectangle with editable corner cuts. Smoothing applies to round corners.
pub fn styled_rect(width: f64, height: f64, radii: Radii, smoothing: f64, style: CornerStyle) -> BezPath {
    cornered_rect(width, height, radii, smoothing, style, false)
}

/// [`rounded_rect`] with each side of a corner smoothed as far as that side has room, not both only
/// as far as the shorter one allows: a capsule's ends ease into its long sides.
pub fn rounded_rect_by_side(width: f64, height: f64, radii: Radii, smoothing: f64) -> BezPath {
    cornered_rect(width, height, radii, smoothing, CornerStyle::Round, true)
}

fn cornered_rect(width: f64, height: f64, radii: Radii, smoothing: f64, style: CornerStyle, by_side: bool) -> BezPath {
    let w = bounded(width).max(0.0);
    let h = bounded(height).max(0.0);
    let mut path = BezPath::new();
    if w <= 0.0 && h <= 0.0 {
        return path;
    }
    let s = if style.is_round() { bounded(smoothing).clamp(0.0, 1.0) } else { 0.0 };
    let radii = fit_corner_radii(w, h, radii, style);
    if radii.iter().all(|r| *r <= 0.0) {
        path.move_to((0.0, 0.0));
        path.line_to((w, 0.0));
        path.line_to((w, h));
        path.line_to((0.0, h));
        path.close_path();
        return path;
    }
    // Corners clockwise starting top-right, each: (corner, incoming edge direction, outgoing).
    let corners: [(Point, Vec2, Vec2, f64); 4] = [
        (Point::new(w, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), radii[1]),
        (Point::new(w, h), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0), radii[2]),
        (Point::new(0.0, h), Vec2::new(-1.0, 0.0), Vec2::new(0.0, -1.0), radii[3]),
        (Point::new(0.0, 0.0), Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0), radii[0]),
    ];
    // Each corner's profile along the side it is reached by and the one it is left by.
    let (across, down) = corner_room(w, h, radii);
    let profiles = |i: usize, r: f64| {
        let (x, y) = if by_side { (across[i], down[i]) } else { (across[i].min(down[i]), across[i].min(down[i])) };
        let (x, y) = (corner_profile(r, s, x), corner_profile(r, s, y));
        if i % 2 == 1 { (x, y) } else { (y, x) }
    };
    // Start on the top edge just after the top-left corner.
    path.move_to((profiles(0, radii[0]).1.p, 0.0));
    for (i, (c, din, dout, r)) in corners.into_iter().enumerate() {
        if style.is_round() {
            append_corner(&mut path, c, din, dout, profiles((i + 1) % 4, r));
        } else if r == 0.0 {
            path.line_to(c);
        } else {
            let from = c - din * r;
            let to = c + dout * r;
            path.line_to(from);
            if style == CornerStyle::Chamfer {
                path.line_to(to);
            } else if style == CornerStyle::Notch {
                path.line_to(from + dout * r);
                path.line_to(to);
            } else {
                // An inward quarter circle centred on the original corner.
                let handle = 0.552_284_749_830_793_6 * r;
                path.curve_to(from + dout * handle, to - din * handle, to);
            }
        }
    }
    path.close_path();
    path
}

/// The radii `[tl, tr, br, bl]` a `width`×`height` rectangle draws: each side is shared by two
/// corners, and only when their radii add up to more than that side are both scaled down to fill
/// it exactly; a corner takes the tighter of its two sides. So a radius may reach past half the
/// shorter side when its neighbours are small (a 32 next to a 4 on a 37 tall side stays 32), and
/// equal radii still stop at half the shorter side (a capsule). Negative and non-finite radii are 0.
pub fn fit_radii(width: f64, height: f64, radii: Radii) -> Radii {
    let (w, h) = (bounded(width).max(0.0), bounded(height).max(0.0));
    let r = radii.map(|r| bounded(r).max(0.0));
    let scale = |a: f64, b: f64, side: f64| if a + b > side { side / (a + b) } else { 1.0 };
    let (top, right, bottom, left) = (scale(r[0], r[1], w), scale(r[1], r[2], h), scale(r[2], r[3], w), scale(r[3], r[0], h));
    [r[0] * top.min(left), r[1] * top.min(right), r[2] * right.min(bottom), r[3] * bottom.min(left)]
}

/// The radii `[tl, tr, br, bl]` a `width`×`height` rectangle with corners of `style` draws:
/// [`fit_radii`], then opposite notches or concave corners scaled down so they don't cross.
pub fn fit_corner_radii(width: f64, height: f64, radii: Radii, style: CornerStyle) -> Radii {
    let (w, h) = (bounded(width).max(0.0), bounded(height).max(0.0));
    fit_cuts(w, h, fit_radii(w, h, radii), style)
}

/// `fit_radii` output for corners of `style` that reach into the shape far enough to meet the
/// corner diagonally across: a pair of square notches meets once its radii add up to more than
/// the longer side, a pair of concave quarter circles once they add up to more than the diagonal.
/// Such a pair is scaled down to just touch. Round corners and chamfers can't cross that way.
fn fit_cuts(w: f64, h: f64, mut r: Radii, style: CornerStyle) -> Radii {
    let reach = match style {
        CornerStyle::Notch => w.max(h),
        CornerStyle::Concave => w.hypot(h),
        CornerStyle::Round | CornerStyle::Chamfer => return r,
    };
    for (a, b) in [(0, 2), (1, 3)] {
        let sum = r[a] + r[b];
        if sum > reach {
            let k = reach / sum;
            (r[a], r[b]) = (r[a] * k, r[b] * k);
        }
    }
    r
}

/// How far along its sides, across and down, each corner of `fit_radii` output may reach with its
/// smoothing: its share of each side, split in proportion to the two radii there (half for equal
/// radii).
fn corner_room(w: f64, h: f64, r: Radii) -> (Radii, Radii) {
    let share = |own: f64, other: f64, side: f64| if own + other > 0.0 { side * own / (own + other) } else { side };
    (
        [share(r[0], r[1], w), share(r[1], r[0], w), share(r[2], r[3], w), share(r[3], r[2], w)],
        [share(r[0], r[3], h), share(r[1], r[2], h), share(r[2], r[1], h), share(r[3], r[0], h)],
    )
}

/// The smoothed-corner profile along one corner (lengths measured from the corner point).
#[derive(Clone, Copy, Debug)]
struct CornerProfile {
    r: f64,
    /// Total length the corner occupies along each edge.
    p: f64,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
}

fn corner_profile(r: f64, smoothing: f64, max_p: f64) -> CornerProfile {
    let r = r.max(0.0);
    if r <= 0.0 {
        return CornerProfile { r: 0.0, p: 0.0, a: 0.0, b: 0.0, c: 0.0, d: 0.0 };
    }
    let mut s = smoothing;
    // Reduce smoothing first when the smoothed corner doesn't fit along the edge.
    if (1.0 + s) * r > max_p {
        s = (max_p / r - 1.0).clamp(0.0, s);
    }
    let r = r.min(max_p);
    let p = ((1.0 + s) * r).min(max_p);
    let arc_measure = 90.0 * (1.0 - s);
    let arc_section_length = (arc_measure / 2.0).to_radians().sin() * r * std::f64::consts::SQRT_2;
    let angle_alpha = (90.0 - arc_measure) / 2.0;
    let p3_to_p4 = r * (angle_alpha / 2.0).to_radians().tan();
    let angle_beta = 45.0 * s;
    let c = p3_to_p4 * angle_beta.to_radians().cos();
    let d = c * angle_beta.to_radians().tan();
    let b = ((p - arc_section_length - c - d) / 3.0).max(0.0);
    let a = 2.0 * b;
    CornerProfile { r, p, a, b, c, d }
}

/// The `corner` reached along `din` with the profile `to` and left along `dout` with `from`.
fn append_corner(path: &mut BezPath, corner: Point, din: Vec2, dout: Vec2, (to, from): (CornerProfile, CornerProfile)) {
    // position = corner - back * din + side * dout
    let at = |back: f64, side: f64| corner - din * back + dout * side;
    if to.r <= 0.0 {
        path.line_to(corner);
        return;
    }
    let CornerProfile { r, p, a, b, c, d } = to;
    let start = at(p, 0.0);
    path.line_to(start);
    let p3 = at(p - a - b - c, d);
    if a + b + c > 1e-9 {
        path.curve_to(at(p - a, 0.0), at(p - a - b, 0.0), p3);
    }
    let CornerProfile { p, a, b, c, d, .. } = from;
    let p4 = at(d, p - a - b - c);
    let center = at(r, r);
    let a0 = (p3 - center).atan2();
    let a1 = (p4 - center).atan2();
    let mut sweep = a1 - a0;
    while sweep <= -PI {
        sweep += TAU;
    }
    while sweep > PI {
        sweep -= TAU;
    }
    if sweep.abs() > 1e-9 {
        let arc = kurbo::Arc::new(center, (r, r), a0, sweep, 0.0);
        arc.to_cubic_beziers(arc_tolerance(r), |p1, p2, p| path.curve_to(p1, p2, p));
    }
    let end = at(0.0, p);
    if a + b + c > 1e-9 {
        path.curve_to(at(0.0, p - a - b), at(0.0, p - a), end);
    } else {
        path.line_to(end);
    }
}

/// The vertices of a regular polygon with `count` sides inscribed in the `width`×`height` box,
/// first vertex at the top centre (Figma's polygon).
pub fn polygon_points(width: f64, height: f64, count: u32) -> Vec<Point> {
    let n = count.clamp(3, 120);
    let (rx, ry) = (bounded(width) / 2.0, bounded(height) / 2.0);
    (0..n)
        .map(|i| {
            let t = -FRAC_PI_2 + TAU * f64::from(i) / f64::from(n);
            Point::new(rx + rx * t.cos(), ry + ry * t.sin())
        })
        .collect()
}

/// The vertices of a star with `count` points and `inner_ratio` (0..1) inner radius.
pub fn star_points(width: f64, height: f64, count: u32, inner_ratio: f64) -> Vec<Point> {
    let n = count.clamp(3, 120);
    let k = bounded(inner_ratio).clamp(0.001, 1.0);
    let (rx, ry) = (bounded(width) / 2.0, bounded(height) / 2.0);
    (0..n * 2)
        .map(|i| {
            let t = -FRAC_PI_2 + PI * f64::from(i) / f64::from(n);
            let f = if i % 2 == 0 { 1.0 } else { k };
            Point::new(rx + rx * f * t.cos(), ry + ry * f * t.sin())
        })
        .collect()
}

/// A closed polygon through `points` with every vertex rounded by `radius` (clamped so arcs fit).
pub fn rounded_polygon(points: &[Point], radius: f64) -> BezPath {
    let mut path = BezPath::new();
    let n = points.len();
    if n < 2 {
        return path;
    }
    let radius = bounded(radius).max(0.0);
    if radius <= 0.0 || n < 3 {
        for (i, p) in points.iter().enumerate() {
            if i == 0 {
                path.move_to(*p);
            } else {
                path.line_to(*p);
            }
        }
        path.close_path();
        return path;
    }
    // For each vertex: the tangent points on its two edges and the bezier between them.
    let mut corners: Vec<(Point, Point, Point, Point)> = Vec::with_capacity(n);
    for i in 0..n {
        let (Some(prev), Some(cur), Some(next)) = (points.get((i + n - 1) % n), points.get(i), points.get((i + 1) % n)) else {
            continue;
        };
        let v1 = *prev - *cur;
        let v2 = *next - *cur;
        let (l1, l2) = (v1.hypot(), v2.hypot());
        if l1 < 1e-9 || l2 < 1e-9 {
            corners.push((*cur, *cur, *cur, *cur));
            continue;
        }
        let (u1, u2) = (v1 / l1, v2 / l2);
        let cos = u1.dot(u2).clamp(-1.0, 1.0);
        let angle = cos.acos();
        if angle < 1e-6 || (PI - angle) < 1e-6 {
            corners.push((*cur, *cur, *cur, *cur));
            continue;
        }
        let mut t = radius / (angle / 2.0).tan();
        let max_t = (l1.min(l2)) / 2.0;
        let mut r = radius;
        if t > max_t {
            r = r * max_t / t;
            t = max_t;
        }
        let a = *cur + u1 * t;
        let b = *cur + u2 * t;
        // Cubic arc approximation: handle length k*r with k = 4/3 tan(theta/4), theta = PI - angle.
        let theta = PI - angle;
        let k = 4.0 / 3.0 * (theta / 4.0).tan() * r;
        let c1 = a - u1 * k;
        let c2 = b - u2 * k;
        corners.push((a, c1, c2, b));
    }
    for (i, (a, c1, c2, b)) in corners.iter().enumerate() {
        if i == 0 {
            path.move_to(*a);
        } else {
            path.line_to(*a);
        }
        path.curve_to(*c1, *c2, *b);
    }
    path.close_path();
    path
}

/// [`rounded_polygon`] with corner smoothing (0..=1, as [`rounded_rect`] takes it): each rounded
/// vertex keeps a circular arc over `1 - smoothing` of its turn and eases into both edges with
/// curves that start `1 + smoothing` times the plain corner's length from the vertex. As in
/// [`rounded_rect`], when a smoothed corner doesn't fit in half of its shorter edge, smoothing is
/// reduced first, then the radius. Without smoothing this is [`rounded_polygon`].
pub fn smoothed_polygon(points: &[Point], radius: f64, smoothing: f64) -> BezPath {
    let s = bounded(smoothing).clamp(0.0, 1.0);
    let radius = bounded(radius).max(0.0);
    let n = points.len();
    if s <= 0.0 || radius <= 0.0 || n < 3 {
        return rounded_polygon(points, radius);
    }
    let mut path = BezPath::new();
    for i in 0..n {
        let (Some(prev), Some(cur), Some(next)) = (points.get((i + n - 1) % n), points.get(i), points.get((i + 1) % n)) else {
            continue;
        };
        let (v1, v2) = (*prev - *cur, *next - *cur);
        let (l1, l2) = (v1.hypot(), v2.hypot());
        let corner = if l1 < 1e-9 || l2 < 1e-9 { None } else { smooth_corner(*cur, v1 / l1, v2 / l2, l1.min(l2) / 2.0, radius, s) };
        let Some(k) = corner else {
            line_or_move(&mut path, *cur);
            continue;
        };
        line_or_move(&mut path, k.start);
        match k.ease_in {
            Some((h1, h2)) => path.curve_to(h1, h2, k.p3),
            None => path.line_to(k.p3),
        }
        if k.sweep.abs() > 1e-9 {
            kurbo::Arc::new(k.center, (k.r, k.r), k.a0, k.sweep, 0.0).to_cubic_beziers(arc_tolerance(k.r), |p1, p2, q| path.curve_to(p1, p2, q));
        }
        match k.ease_out {
            Some((h1, h2)) => path.curve_to(h1, h2, k.end),
            None => path.line_to(k.end),
        }
    }
    path.close_path();
    path
}

/// One smoothed corner as [`smoothed_polygon`] draws it: it starts at `start` on the first edge,
/// eases into a circular arc at `p3` (through handles `ease_in`, or straight when `None`), follows
/// the arc of radius `r` about `center` from angle `a0` through `sweep` to `p4`, and eases out to
/// `end` on the second edge.
struct SmoothCorner {
    start: Point,
    ease_in: Option<(Point, Point)>,
    p3: Point,
    center: Point,
    r: f64,
    a0: f64,
    sweep: f64,
    p4: Point,
    ease_out: Option<(Point, Point)>,
    end: Point,
}

/// The smoothed corner at `cur` between edges that leave it along unit directions `u1` and `u2`,
/// with `max_p` of room along each: `None` where the edges run straight on or fold back.
fn smooth_corner(cur: Point, u1: Vec2, u2: Vec2, max_p: f64, radius: f64, s: f64) -> Option<SmoothCorner> {
    let angle = u1.dot(u2).clamp(-1.0, 1.0).acos();
    if angle < 1e-6 || (PI - angle) < 1e-6 {
        return None;
    }
    // The plain corner's length along each edge, then the fit: smoothing first, then the radius.
    let mut r = radius;
    let mut t = r / (angle / 2.0).tan();
    let mut sm = s;
    if (1.0 + sm) * t > max_p {
        sm = (max_p / t - 1.0).clamp(0.0, sm);
    }
    if t > max_p {
        r *= max_p / t;
        t = max_p;
    }
    let p = ((1.0 + sm) * t).min(max_p);
    // Each easing curve covers `beta` of the turn and ends on the arc at `back` along the edge
    // and `side` across it; its last handle points along the arc there.
    let beta = (PI - angle) * sm / 2.0;
    let back = t - r * beta.sin();
    let side = r * (1.0 - beta.cos());
    let c = r * (beta / 2.0).tan() * beta.cos();
    let b = ((p - back - c) / 3.0).max(0.0);
    let a = 2.0 * b;
    let bisector = (u1 + u2).normalize();
    let center = cur + bisector * (r / (angle / 2.0).sin());
    // A point `along` an edge from the vertex and `across` it toward the arc's center.
    let at = |u: Vec2, along: f64, across: f64| cur + u * along + (bisector - u * bisector.dot(u)).normalize() * across;
    let p3 = at(u1, back, side);
    let p4 = at(u2, back, side);
    let eased = a + b + c > 1e-9;
    let a0 = (p3 - center).atan2();
    let mut sweep = (p4 - center).atan2() - a0;
    while sweep <= -PI {
        sweep += TAU;
    }
    while sweep > PI {
        sweep -= TAU;
    }
    Some(SmoothCorner {
        start: at(u1, p, 0.0),
        ease_in: eased.then(|| (at(u1, p - a, 0.0), at(u1, p - a - b, 0.0))),
        p3,
        center,
        r,
        a0,
        sweep,
        p4,
        ease_out: eased.then(|| (at(u2, p - a - b, 0.0), at(u2, p - a, 0.0))),
        end: at(u2, p, 0.0),
    })
}

/// The curves of one corner rounded by `radius` with corner smoothing (0..=1) at `corner`, between
/// two straight edges that leave it along unit directions `u1` and `u2` with `max_p` of room along
/// each. The curves follow the profile of [`smoothed_polygon`], with the circular part as one
/// cubic, and run from the point on the `u1` edge to the point on the `u2` edge; a straight piece
/// has its handles on its ends. As in the polygon, smoothing is reduced first when the corner does
/// not fit, then the radius. `None` for a corner that is not rounded, or where the edges run
/// straight on or fold back.
pub fn smoothed_corner(corner: Point, u1: Vec2, u2: Vec2, max_p: f64, radius: f64, smoothing: f64) -> Option<Vec<kurbo::CubicBez>> {
    let (s, radius, max_p) = (finite(smoothing).clamp(0.0, 1.0), finite(radius).max(0.0), finite(max_p).max(0.0));
    let usable = |u: Vec2| u.x.is_finite() && u.y.is_finite() && u.hypot() > 1e-9;
    if radius <= 0.0 || max_p <= 0.0 || !usable(u1) || !usable(u2) || !(corner.x.is_finite() && corner.y.is_finite()) {
        return None;
    }
    let k = smooth_corner(corner, u1 / u1.hypot(), u2 / u2.hypot(), max_p, radius, s)?;
    let piece = |p0: Point, handles: Option<(Point, Point)>, p3: Point| {
        let (h1, h2) = handles.unwrap_or((p0, p3));
        kurbo::CubicBez::new(p0, h1, h2, p3)
    };
    let mut out = vec![piece(k.start, k.ease_in, k.p3)];
    if k.sweep.abs() > 1e-9 {
        // The arc as one cubic: handles of 4/3·tan(θ/4)·r along the circle's tangents at its ends.
        let h = 4.0 / 3.0 * (k.sweep.abs() / 4.0).tan() * k.r * k.sweep.signum();
        let tangent = |a: f64| Vec2::new(-a.sin(), a.cos());
        out.push(kurbo::CubicBez::new(k.p3, k.p3 + tangent(k.a0) * h, k.p4 - tangent(k.a0 + k.sweep) * h, k.p4));
    }
    out.push(piece(k.p4, k.ease_out, k.end));
    out.retain(|q| (q.p3 - q.p0).hypot() > 1e-9 || (q.p1 - q.p0).hypot() > 1e-9 || (q.p2 - q.p3).hypot() > 1e-9);
    let finite_point = |p: &Point| p.x.is_finite() && p.y.is_finite();
    let ok = out.iter().all(|q| [q.p0, q.p1, q.p2, q.p3].iter().all(finite_point));
    (ok && !out.is_empty()).then_some(out)
}

/// Starts `path` at `p`, or continues it there with a straight segment.
fn line_or_move(path: &mut BezPath, p: Point) {
    if path.elements().is_empty() {
        path.move_to(p);
    } else {
        path.line_to(p);
    }
}

/// Whether an ellipse of this `sweep` (radians) goes all the way round: a whole ellipse or ring,
/// without the sharp corners where an arc's ends meet its sides.
pub fn full_sweep(sweep: f64) -> bool {
    bounded(sweep).abs() >= TAU - 1e-9
}

/// An ellipse in the `width`×`height` box; with arc data, a pie/arc/ring: `start` and `sweep` in
/// radians (clockwise from 3 o'clock, y-down) and `inner` radius ratio 0..1.
pub fn ellipse(width: f64, height: f64, start: f64, sweep: f64, inner: f64) -> BezPath {
    let (rx, ry) = (bounded(width).max(0.0) / 2.0, bounded(height).max(0.0) / 2.0);
    let c = Point::new(rx, ry);
    let sweep = bounded(sweep).clamp(-TAU, TAU);
    let start = bounded(start);
    let inner = bounded(inner).clamp(0.0, 1.0);
    let full = full_sweep(sweep);
    let tol = arc_tolerance(rx.max(ry));
    let mut path = BezPath::new();
    // A whole turn as an arc with these radii: kurbo's `Ellipse` recovers its radii from an
    // affine map, which overflows to infinity for radii near f64's limit (and infinite cubics).
    // Four cubics through the right, bottom, left and top extremes (clockwise from 3 o'clock),
    // the same four anchors an ellipse has when edited as a vector; an arc subdivided by
    // tolerance would give five or six.
    let whole = |rx: f64, ry: f64| {
        const K: f64 = 0.552_284_749_830_793_4;
        let (kx, ky) = (rx * K, ry * K);
        let mut p = BezPath::new();
        p.move_to(c + Vec2::new(rx, 0.0));
        p.curve_to(c + Vec2::new(rx, ky), c + Vec2::new(kx, ry), c + Vec2::new(0.0, ry));
        p.curve_to(c + Vec2::new(-kx, ry), c + Vec2::new(-rx, ky), c + Vec2::new(-rx, 0.0));
        p.curve_to(c + Vec2::new(-rx, -ky), c + Vec2::new(-kx, -ry), c + Vec2::new(0.0, -ry));
        p.curve_to(c + Vec2::new(kx, -ry), c + Vec2::new(rx, -ky), c + Vec2::new(rx, 0.0));
        p.close_path();
        p
    };
    if full && inner <= 0.0 {
        return whole(rx, ry);
    }
    if full {
        // A ring: outer clockwise, inner counter-clockwise.
        path.extend(whole(rx, ry).elements().iter().copied());
        let inner_path = whole(rx * inner, ry * inner);
        path.extend(inner_path.reverse_subpaths().elements().iter().copied());
        return path;
    }
    let outer = kurbo::Arc::new(c, (rx, ry), start, sweep, 0.0);
    path.move_to(c + Vec2::new(rx * start.cos(), ry * start.sin()));
    outer.to_cubic_beziers(tol, |p1, p2, p| path.curve_to(p1, p2, p));
    if inner > 0.0 {
        let end = start + sweep;
        path.line_to(c + Vec2::new(rx * inner * end.cos(), ry * inner * end.sin()));
        let back = kurbo::Arc::new(c, (rx * inner, ry * inner), end, -sweep, 0.0);
        back.to_cubic_beziers(tol, |p1, p2, p| path.curve_to(p1, p2, p));
    } else {
        path.line_to(c);
    }
    path.close_path();
    path
}

/// Trait helper: reverse every subpath of a path.
pub trait ReverseSubpaths {
    fn reverse_subpaths(&self) -> BezPath;
}

impl ReverseSubpaths for BezPath {
    fn reverse_subpaths(&self) -> BezPath {
        let mut out = BezPath::new();
        for seg_path in split_subpaths(self) {
            let segs: Vec<kurbo::PathSeg> = seg_path.segments().collect();
            let Some(last) = segs.last() else { continue };
            out.move_to(last.end());
            for s in segs.iter().rev() {
                match s.reverse() {
                    kurbo::PathSeg::Line(l) => out.line_to(l.p1),
                    kurbo::PathSeg::Quad(q) => out.quad_to(q.p1, q.p2),
                    kurbo::PathSeg::Cubic(c) => out.curve_to(c.p1, c.p2, c.p3),
                }
            }
            if matches!(seg_path.elements().last(), Some(kurbo::PathEl::ClosePath)) {
                out.close_path();
            }
        }
        out
    }
}

/// Split a path into its subpaths.
pub fn split_subpaths(path: &BezPath) -> Vec<BezPath> {
    let mut out = Vec::new();
    let mut cur = BezPath::new();
    for el in path.elements() {
        if let kurbo::PathEl::MoveTo(_) = el
            && !cur.elements().is_empty()
        {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(*el);
    }
    if !cur.elements().is_empty() {
        out.push(cur);
    }
    out
}

/// Bounding box of a set of points (`None` when empty).
pub fn points_bounds(points: impl IntoIterator<Item = Point>) -> Option<Rect> {
    let mut it = points.into_iter();
    let first = it.next()?;
    Some(it.fold(Rect::from_points(first, first), |r, p| r.union_pt(p)))
}

/// The axis-aligned bounds of `rect` after `xf`.
pub fn transform_rect_bbox(xf: Affine, rect: Rect) -> Rect {
    let pts = [Point::new(rect.x0, rect.y0), Point::new(rect.x1, rect.y0), Point::new(rect.x1, rect.y1), Point::new(rect.x0, rect.y1)];
    points_bounds(pts.into_iter().map(|p| xf * p)).unwrap_or(Rect::ZERO)
}

/// The tight bounding box of the ellipse inscribed in `rect` after `xf`. Where
/// [`transform_rect_bbox`] takes the box of the rect's four corners, this takes the inscribed
/// ellipse's own extremes: with `xf`'s coeffs `[a, b, c, d, e, f]` (x' = a*x + c*y + e), the
/// centre is `xf * rect.center()`, the half width `hypot(a*rx, c*ry)` and the half height
/// `hypot(b*rx, d*ry)`.
pub fn transform_ellipse_bbox(xf: Affine, rect: Rect) -> Rect {
    let [a, b, c, d, ..] = xf.as_coeffs();
    let center = xf * rect.center();
    let (rx, ry) = (rect.width() / 2.0, rect.height() / 2.0);
    Rect::from_center_size(center, Size::new(2.0 * (a * rx).hypot(c * ry), 2.0 * (b * rx).hypot(d * ry)))
}

#[cfg(test)]
mod tests;
