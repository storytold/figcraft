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
    if (last - first).hypot() < 0.25 * size && length > 1.8 * size { closed_shape(points, bounds, min) } else { open_shape(points, min) }
}

/// A loop: the rectangle or the ellipse of its bounds, whichever it follows more closely.
fn closed_shape(points: &[Point], b: Rect, min: f64) -> Option<BezPath> {
    let (w, h) = (b.width(), b.height());
    if w.min(h) < min.max(0.2 * w.max(h)) {
        return None;
    }
    // A loop that leaves most of its box empty (a triangle, a figure eight) is neither.
    if shoelace(points).abs() < 0.6 * w * h {
        return None;
    }
    let (c, rx, ry) = (b.center(), w / 2.0, h / 2.0);
    let n = points.len() as f64;
    // How far each point is from the box's outline, in half-sizes of the box.
    let off_box =
        points.iter().map(|p| ((p.x - b.x0).abs().min((p.x - b.x1).abs()) / rx).min((p.y - b.y0).abs().min((p.y - b.y1).abs()) / ry)).sum::<f64>()
            / n;
    // And from the ellipse inside it, as a share of its radius at that angle.
    let off_ellipse = points.iter().map(|p| ((p.x - c.x) / rx).hypot((p.y - c.y) / ry) - 1.0).map(f64::abs).sum::<f64>() / n;
    if off_box.min(off_ellipse) > OUTLINE_SLACK {
        return None;
    }
    let mut path = BezPath::new();
    if off_box <= off_ellipse {
        path.move_to((b.x0, b.y0));
        for p in [(b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1), (b.x0, b.y0)] {
            path.line_to(p);
        }
    } else {
        // The ink stays an open stroke: it ends where it starts instead of closing.
        for el in Ellipse::new(c, (rx, ry), 0.0).path_elements(0.1) {
            if el != PathEl::ClosePath {
                path.push(el);
            }
        }
    }
    Some(path)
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
/// after the first starts among them (an arrow's head is a piece apart from its shaft).
pub(crate) fn preview_points(path: &BezPath) -> (Vec<[f64; 2]>, Vec<usize>) {
    let (mut out, mut breaks) = (Vec::new(), Vec::new());
    figcraft_geom::kurbo::flatten(path.iter(), 0.25, |el| match el {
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
        let (points, breaks) = preview_points(&path);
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
