//! Draw and hold (#2641): a marker or highlighter stroke held still for a moment before it is let
//! go becomes the clean shape it roughly is: a straight line, an arrow, a rectangle or an ellipse.
//! The shape stays ink, so it erases, lassos, recolours and resizes like any other stroke.

use figcraft_geom::kurbo::{Ellipse, PathEl};
use figcraft_geom::{BezPath, Point, Rect, Shape, Vec2};

/// How long (milliseconds) the pointer rests before a stroke turns into a shape.
pub(crate) const HOLD_MS: u64 = 500;
/// How far (screen pixels) the pointer may wander and still count as resting.
pub(crate) const HOLD_SLOP_PX: f64 = 4.0;
/// A stroke smaller than this on screen (pixels) is left as drawn.
pub(crate) const MIN_SHAPE_PX: f64 = 12.0;

/// How far the stroke may stray from the clean shape, as a share of its size.
const LINE_SLACK: f64 = 0.1;
const OUTLINE_SLACK: f64 = 0.12;
/// How far to each side of the shaft an arrow's wings reach, at least, as a share of how far the
/// head reaches from the tip.
const WING_SPREAD: f64 = 0.3;
/// A loop's box turned less than this (radians, 5°) from level is taken as level: a hand-drawn
/// box is rarely quite straight.
const LEVEL_SNAP: f64 = 5.0 * std::f64::consts::PI / 180.0;

/// Where a marker or highlighter stroke's pointer came to rest and when, and the shape the stroke
/// became once it rested long enough.
#[derive(Clone, Debug, Default)]
pub(crate) struct InkHold {
    pub(crate) rest: Option<(Point, web_time::Instant)>,
    /// The rest was already tried: a stroke that is no shape isn't tried again until it moves.
    pub(crate) tried: bool,
    pub(crate) shape: Option<BezPath>,
}

/// The clean shape the stroke through `points` (page points) roughly is, as a path in page
/// points; `None` when it is none of them or smaller than `min` (page units) across.
pub(crate) fn clean_shape(points: &[Point], min: f64) -> Option<BezPath> {
    if points.len() < 3 || points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    let bounds = points.iter().map(|p| Rect::from_points(*p, *p)).reduce(|a, b| a.union(b))?;
    let size = bounds.width().max(bounds.height());
    if size < min.max(1e-6) {
        return None;
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    let length: f64 = points.windows(2).map(|w| (w[1] - w[0]).hypot()).sum();
    if (last - first).hypot() < 0.25 * size && length > 1.8 * size { closed_shape(points, min) } else { open_shape(points, min) }
}

/// A loop: the rectangle or the ellipse of the smallest box around it, turned as the loop is
/// (level when it is within a few degrees of level), whichever it follows more closely. Narrow
/// loops count as long as they are `min` across.
fn closed_shape(points: &[Point], min: f64) -> Option<BezPath> {
    let angle = box_angle(points);
    let turn = |p: Point| rotate(p.to_vec2(), -angle).to_point();
    let local: Vec<Point> = points.iter().map(|p| turn(*p)).collect();
    let b = local.iter().map(|p| Rect::from_points(*p, *p)).reduce(|a, b| a.union(b))?;
    let (w, h) = (b.width(), b.height());
    if w.min(h) < min.max(1e-6) {
        return None;
    }
    // A loop that leaves most of its box empty (a triangle, a figure eight) is neither.
    if shoelace(points).abs() < 0.6 * w * h {
        return None;
    }
    let (c, rx, ry) = (b.center(), w / 2.0, h / 2.0);
    // How far the stroke strays is measured against the box's size as a whole, so a narrow box's
    // short sides don't make every wobble count double.
    let scale = (rx * ry).sqrt();
    let n = local.len() as f64;
    let off_box =
        local.iter().map(|p| (p.x - b.x0).abs().min((p.x - b.x1).abs()).min((p.y - b.y0).abs().min((p.y - b.y1).abs()))).sum::<f64>() / n / scale;
    let off_ellipse = local.iter().map(|p| off_ellipse(*p - c, rx, ry)).sum::<f64>() / n / scale;
    if off_box.min(off_ellipse) > OUTLINE_SLACK {
        return None;
    }
    // Recognised in the box as drawn; made level when it was within a few degrees of level,
    // about the same centre and with the same sides.
    let centre = rotate(c.to_vec2(), angle).to_point();
    let made = level_snapped(angle);
    let place = |p: Point| centre + rotate(p - c, made);
    let mut path = BezPath::new();
    if off_box <= off_ellipse {
        path.move_to(place(Point::new(b.x0, b.y0)));
        for p in [(b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1), (b.x0, b.y0)] {
            path.line_to(place(p.into()));
        }
    } else {
        // The ink stays an open stroke: it ends where it starts instead of closing.
        for el in Ellipse::new(centre, (rx, ry), made).path_elements(0.1) {
            if el != PathEl::ClosePath {
                path.push(el);
            }
        }
    }
    Some(path)
}

/// How far the point `v` from an ellipse's centre is from its outline (radii `rx`, `ry`), near
/// enough: the outline's level-set distance.
fn off_ellipse(v: Vec2, rx: f64, ry: f64) -> f64 {
    let f = (v.x / rx).hypot(v.y / ry);
    if f < 1e-9 {
        return rx.min(ry);
    }
    let grad = (v.x / (rx * rx)).hypot(v.y / (ry * ry)) / f;
    (f - 1.0).abs() / grad.max(1e-12)
}

/// `angle` (radians, within a quarter turn) made level when it is within [`LEVEL_SNAP`] of level.
fn level_snapped(angle: f64) -> f64 {
    let quarter = std::f64::consts::FRAC_PI_2;
    let nearest = (angle / quarter).round() * quarter;
    if (angle - nearest).abs() < LEVEL_SNAP { nearest } else { angle }
}

/// The angle (radians, within a quarter turn) of the smallest-area box around `points`: one of
/// its sides lies along an edge of their convex hull.
fn box_angle(points: &[Point]) -> f64 {
    let hull = convex_hull(points);
    let area = |angle: f64| {
        let r = hull.iter().map(|p| rotate(p.to_vec2(), -angle).to_point()).map(|p| Rect::from_points(p, p)).reduce(|a, b| a.union(b));
        r.map_or(f64::INFINITY, |r| r.area())
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    let best = (0..hull.len())
        .map(|i| (hull[(i + 1) % hull.len()] - hull[i]).atan2().rem_euclid(quarter))
        .map(|a| (a, area(a)))
        .fold((0.0, area(0.0)), |best, next| if next.1 < best.1 { next } else { best });
    best.0
}

/// The convex hull of `points`, counter-clockwise (Andrew's monotone chain).
fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: Point, a: Point, b: Point| (a - o).cross(b - o);
    let mut hull: Vec<Point> = Vec::with_capacity(2 * pts.len());
    for pass in [pts.clone(), pts.iter().rev().copied().collect()] {
        let start = hull.len();
        for p in pass {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

/// An open stroke: a line from its start to the point furthest from it, and an arrow when the
/// stroke turns back there to draw a head: a wing on each side of the shaft, behind the tip. A
/// stroke that only runs back along itself or hooks to one side is neither.
fn open_shape(points: &[Point], min: f64) -> Option<BezPath> {
    let a = points[0];
    // The tip is where the stroke first gets (nearly) as far as it goes: drawing a head comes back
    // to it after the first wing.
    let far = points.iter().map(|p| (*p - a).hypot()).fold(0.0, f64::max);
    let (tip_at, tip) = points.iter().copied().enumerate().find(|(_, p)| (*p - a).hypot() >= 0.97 * far)?;
    let span = tip - a;
    let len = span.hypot();
    if len < min.max(1e-6) {
        return None;
    }
    let dir = span / len;
    let normal = Vec2::new(-dir.y, dir.x);
    let shaft = &points[..=tip_at];
    if shaft.iter().any(|p| (*p - a).dot(normal).abs() > LINE_SLACK * len) {
        return None;
    }
    let tail = &points[tip_at + 1..];
    let reach = tail.iter().map(|p| (*p - tip).hypot()).fold(0.0, f64::max);
    let mut path = BezPath::new();
    path.move_to(a);
    if reach < 0.1 * len {
        // A line, as long as the stroke went.
        let end = points.iter().copied().max_by(|p, q| (*p - a).hypot().total_cmp(&(*q - a).hypot())).unwrap_or(tip);
        path.line_to(end);
        return Some(path);
    }
    path.line_to(tip);
    // A head: what follows the tip stays near it and behind it, and spreads out to both sides.
    if reach > 0.5 * len || tail.iter().any(|p| (*p - a).dot(dir) > len + LINE_SLACK * len) {
        return None;
    }
    let spread = (WING_SPREAD * reach).max(0.5 * LINE_SLACK * len);
    let wing_on = |side: f64| tail.iter().any(|p| (*p - a).dot(dir) < len && side * (*p - a).dot(normal) >= spread);
    if !(wing_on(1.0) && wing_on(-1.0)) {
        return None;
    }
    let head = reach.clamp(0.12 * len, 0.35 * len);
    let back = -dir;
    let wing = |turn: f64| tip + rotate(back, turn) * head;
    path.move_to(wing(std::f64::consts::FRAC_PI_6));
    path.line_to(tip);
    path.line_to(wing(-std::f64::consts::FRAC_PI_6));
    Some(path)
}

fn rotate(v: Vec2, angle: f64) -> Vec2 {
    let (s, c) = angle.sin_cos();
    Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// The signed area the closed polygon through `points` encloses.
fn shoelace(points: &[Point]) -> f64 {
    let n = points.len();
    (0..n).map(|i| points[i].to_vec2().cross(points[(i + 1) % n].to_vec2())).sum::<f64>() / 2.0
}

/// The points to preview `path` with (page points), its curves flattened, and where each piece
/// after the first starts among them (an arrow's head is a piece apart from its shaft). The points
/// keep within `tolerance` of the curves.
pub(crate) fn preview_points(path: &BezPath, tolerance: f64) -> (Vec<[f64; 2]>, Vec<usize>) {
    let (mut out, mut breaks) = (Vec::new(), Vec::new());
    figcraft_geom::kurbo::flatten(path.iter(), tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            if !out.is_empty() {
                breaks.push(out.len());
            }
            out.push([p.x, p.y]);
        }
        PathEl::LineTo(p) => out.push([p.x, p.y]),
        _ => {}
    });
    (out, breaks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(n: usize, f: impl Fn(f64) -> (f64, f64)) -> Vec<Point> {
        (0..=n).map(|i| f(i as f64 / n as f64 * std::f64::consts::TAU)).map(Point::from).collect()
    }

    fn lines(path: &BezPath) -> usize {
        path.elements().iter().filter(|e| matches!(e, PathEl::LineTo(_))).count()
    }

    fn curves(path: &BezPath) -> usize {
        path.elements().iter().filter(|e| matches!(e, PathEl::CurveTo(..) | PathEl::QuadTo(..))).count()
    }

    #[test]
    fn a_wobbly_loop_round_a_box_becomes_a_rectangle() {
        let mut pts = Vec::new();
        for (a, b) in [((0.0, 0.0), (200.0, 3.0)), ((200.0, 3.0), (197.0, 120.0)), ((197.0, 120.0), (2.0, 118.0)), ((2.0, 118.0), (4.0, 5.0))] {
            for i in 0..20 {
                let t = f64::from(i) / 20.0;
                let wobble = if i % 2 == 0 { 2.0 } else { -2.0 };
                pts.push(Point::new(a.0 + (b.0 - a.0) * t + wobble, a.1 + (b.1 - a.1) * t - wobble));
            }
        }
        let path = clean_shape(&pts, 10.0).expect("a rectangle");
        assert_eq!((lines(&path), curves(&path)), (4, 0), "{path:?}");
        let b = path.bounding_box();
        assert!(b.width() > 180.0 && b.height() > 100.0, "about as big as drawn: {b:?}");
    }

    /// A wobbly loop round the corners `c` (in order, back to the first), ten samples a side.
    fn wobbly_loop(c: &[(f64, f64)], wobble: f64) -> Vec<Point> {
        let mut pts = Vec::new();
        for (k, w) in c.windows(2).enumerate() {
            for i in 0..10_u32 {
                let t = f64::from(i) / 10.0;
                let d = if (i % 2 == 0) == (k % 2 == 0) { wobble } else { -wobble };
                pts.push(Point::new(w[0].0 + (w[1].0 - w[0].0) * t + d, w[0].1 + (w[1].1 - w[0].1) * t - d));
            }
        }
        pts.push(Point::new(c[0].0 + wobble, c[0].1));
        pts
    }

    /// The corners of a recognised rectangle, and the angle (radians) of its first side.
    fn corners(path: &BezPath) -> (Vec<Point>, f64) {
        let pts: Vec<Point> =
            path.elements().iter().filter_map(|e| if let PathEl::MoveTo(p) | PathEl::LineTo(p) = e { Some(*p) } else { None }).collect();
        let angle = (pts[1] - pts[0]).atan2();
        (pts, angle)
    }

    #[test]
    fn turned_and_narrow_rectangles_are_rectangles() {
        // A square turned 45°: a diamond on the page.
        let diamond = wobbly_loop(&[(100.0, 0.0), (200.0, 100.0), (100.0, 200.0), (0.0, 100.0), (100.0, 0.0)], 1.5);
        let path = clean_shape(&diamond, 10.0).expect("a turned square");
        assert_eq!((lines(&path), curves(&path)), (4, 0), "{path:?}");
        let (pts, angle) = corners(&path);
        let quarter = std::f64::consts::FRAC_PI_2;
        let off_level = angle.rem_euclid(quarter).min(quarter - angle.rem_euclid(quarter));
        assert!(off_level > 0.6, "it stays turned: {angle}");
        assert!(pts.iter().all(|p| (p.x - 100.0).abs() + (p.y - 100.0).abs() < 115.0), "its corners where drawn: {pts:?}");
        // Long and narrow, 200 × 30.
        let narrow = wobbly_loop(&[(0.0, 0.0), (200.0, 0.0), (200.0, 30.0), (0.0, 30.0), (0.0, 0.0)], 2.0);
        let path = clean_shape(&narrow, 10.0).expect("a narrow rectangle");
        assert_eq!((lines(&path), curves(&path)), (4, 0), "{path:?}");
        let b = path.bounding_box();
        assert!(b.width() > 190.0 && b.height() > 25.0 && b.height() < 40.0, "{b:?}");
        // Drawn a little crooked, it comes out level.
        let (s, c) = (0.04_f64).sin_cos();
        let tilted: Vec<(f64, f64)> =
            [(0.0, 0.0), (200.0, 0.0), (200.0, 120.0), (0.0, 120.0), (0.0, 0.0)].iter().map(|(x, y)| (x * c - y * s, x * s + y * c)).collect();
        let path = clean_shape(&wobbly_loop(&tilted, 1.0), 10.0).expect("a crooked box");
        let (_, angle) = corners(&path);
        assert!(off_level_by(angle) < 1e-9, "level: {angle}");
    }

    /// How far (radians) `angle` is from level.
    fn off_level_by(angle: f64) -> f64 {
        let r = angle.rem_euclid(std::f64::consts::FRAC_PI_2);
        r.min(std::f64::consts::FRAC_PI_2 - r)
    }

    #[test]
    fn a_narrow_rectangle_turned_just_under_the_snap_comes_out_level() {
        // 200 × 20 turned 4°: level, its box would be mostly empty; the turned box it was drawn in
        // is full, so it is a rectangle, then made level.
        let (s, c) = 4.0_f64.to_radians().sin_cos();
        let turned: Vec<(f64, f64)> =
            [(0.0, 0.0), (200.0, 0.0), (200.0, 20.0), (0.0, 20.0), (0.0, 0.0)].iter().map(|(x, y)| (x * c - y * s, x * s + y * c)).collect();
        let path = clean_shape(&wobbly_loop(&turned, 0.5), 10.0).expect("a narrow, slightly turned rectangle");
        assert_eq!((lines(&path), curves(&path)), (4, 0), "{path:?}");
        let (_, angle) = corners(&path);
        assert!(off_level_by(angle) < 1e-9, "level: {angle}");
        let b = path.bounding_box();
        assert!(b.width() > 190.0 && b.height() > 15.0 && b.height() < 30.0, "as long and as narrow as drawn: {b:?}");
    }

    #[test]
    fn a_turned_oval_is_a_turned_ellipse() {
        let (s, c) = (0.6_f64).sin_cos();
        let pts = around(80, |t| {
            let (x, y) = (100.0 * t.cos(), 30.0 * t.sin());
            (x * c - y * s, x * s + y * c)
        });
        let path = clean_shape(&pts, 10.0).expect("an ellipse");
        assert!(curves(&path) > 0 && lines(&path) == 0, "{path:?}");
        let b = path.bounding_box();
        let want = pts.iter().map(|p| Rect::from_points(*p, *p)).reduce(|a, b| a.union(b)).unwrap();
        assert!((b.width() - want.width()).abs() < 8.0 && (b.height() - want.height()).abs() < 8.0, "{b:?} vs {want:?}");
    }

    #[test]
    fn a_wobbly_round_loop_becomes_an_ellipse() {
        let pts = around(80, |t| (150.0 + 100.0 * t.cos() + 3.0 * (7.0 * t).sin(), 60.0 + 50.0 * t.sin()));
        let path = clean_shape(&pts, 10.0).expect("an ellipse");
        assert!(curves(&path) > 0 && lines(&path) == 0, "{path:?}");
    }

    #[test]
    fn a_rough_line_becomes_straight_and_a_head_makes_an_arrow() {
        let line: Vec<Point> = (0..=40).map(|i| Point::new(f64::from(i) * 5.0, if i % 3 == 0 { 4.0 } else { -3.0 })).collect();
        let path = clean_shape(&line, 10.0).expect("a line");
        assert_eq!(lines(&path), 1);
        assert!(path.bounding_box().width() >= 199.0, "as long as drawn: {path:?}");
        let mut arrow = line.clone();
        arrow.extend([Point::new(180.0, -20.0), Point::new(199.0, 0.0), Point::new(180.0, 20.0)]);
        let path = clean_shape(&arrow, 10.0).expect("an arrow");
        assert_eq!(lines(&path), 3, "a shaft and two wings: {path:?}");
        // The preview draws the head apart from the shaft, as the stroke will be.
        let (points, breaks) = preview_points(&path, 0.25);
        assert_eq!(breaks.len(), 1, "{points:?} {breaks:?}");
        assert!(points[breaks[0]][0] < points[breaks[0] - 1][0], "the head's piece starts behind the tip: {points:?}");
    }

    #[test]
    fn running_back_along_a_line_or_hooking_its_end_makes_no_arrow() {
        let line: Vec<Point> = (0..=40).map(|i| Point::new(f64::from(i) * 5.0, 0.0)).collect();
        let mut back = line.clone();
        back.extend((1..=8).map(|i| Point::new(200.0 - f64::from(i) * 5.0, 1.0)));
        assert!(clean_shape(&back, 10.0).is_none(), "retraced along the shaft");
        let mut hook = line.clone();
        hook.extend([Point::new(195.0, 12.0), Point::new(185.0, 22.0), Point::new(175.0, 26.0)]);
        assert!(clean_shape(&hook, 10.0).is_none(), "a hook to one side");
    }

    #[test]
    fn scribbles_and_specks_stay_as_drawn() {
        let zigzag: Vec<Point> = (0..=20).map(|i| Point::new(f64::from(i) * 10.0, if i % 2 == 0 { 0.0 } else { 80.0 })).collect();
        assert!(clean_shape(&zigzag, 10.0).is_none(), "a zigzag");
        let triangle = [(0.0, 0.0), (200.0, 0.0), (100.0, 170.0), (0.0, 2.0)];
        let triangle: Vec<Point> = triangle
            .windows(2)
            .flat_map(|w| {
                (0..10).map(move |i| Point::new(w[0].0 + (w[1].0 - w[0].0) * f64::from(i) / 10.0, w[0].1 + (w[1].1 - w[0].1) * f64::from(i) / 10.0))
            })
            .collect();
        assert!(clean_shape(&triangle, 10.0).is_none(), "a triangle");
        let speck = around(20, |t| (t.cos() * 2.0, t.sin() * 2.0));
        assert!(clean_shape(&speck, 10.0).is_none(), "smaller than the minimum");
        assert!(clean_shape(&[Point::ZERO, Point::new(f64::NAN, 0.0), Point::new(50.0, 0.0)], 10.0).is_none());
        assert!(clean_shape(&[Point::ZERO; 5], 10.0).is_none(), "a dot");
    }
}
