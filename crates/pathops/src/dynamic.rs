//! Dynamic strokes: the path a stroke follows moved from side to side like a hand-drawn line.
//! Knots spaced by the frequency along each subpath take a repeatable (seeded) offset of up to the
//! wiggle across it; between them the offset runs straight (no smoothing) or along a round curve
//! through the knots (full smoothing). A closed subpath's offsets wrap round, so it still closes.

use crate::brush::rand;
use crate::width::{Polyline, polylines};
use figcraft_doc::DynamicStroke;
use figcraft_geom::kurbo::{BezPath, Point, Vec2};

/// The most knots a whole path wobbles through; a denser frequency spreads them out.
const MAX_KNOTS: f64 = 5_000.0;
/// Straight steps between two knots, so a smoothed wobble draws round.
const STEPS_PER_KNOT: usize = 8;

/// `path` wobbled by `dynamic`, as polylines. `None` when it stays as it is: no wiggle, or a path
/// too long to measure.
pub fn wobble(path: &BezPath, dynamic: &DynamicStroke) -> Option<BezPath> {
    let d = dynamic.sanitized();
    if d.wiggle <= 0.0 {
        return None;
    }
    let lines = polylines(path)?;
    let total: f64 = lines.iter().map(Polyline::length).sum();
    let gap = (100.0 / d.frequency).max(total / MAX_KNOTS);
    let mut out = BezPath::new();
    for (k, line) in lines.iter().enumerate() {
        wobble_line(&mut out, line, k as u64, gap, &d);
    }
    Some(out)
}

/// The offset across a line `len` long at `s` along it, through `knots` knots (`closed`: the last
/// is the first), the `k`th subpath's.
fn offset(s: f64, len: f64, knots: usize, closed: bool, k: u64, d: &DynamicStroke) -> f64 {
    let last = knots as i64;
    let knot = |j: i64| {
        let j = if closed { j.rem_euclid(last) } else { j.clamp(0, last) };
        (rand(0, j as u64, k) * 2.0 - 1.0) * d.wiggle
    };
    let u = (s / len).clamp(0.0, 1.0) * knots as f64;
    let j = (u.floor() as i64).min(last - 1);
    let f = u - j as f64;
    let [p0, p1, p2, p3] = [knot(j - 1), knot(j), knot(j + 1), knot(j + 2)];
    let straight = p1 + (p2 - p1) * f;
    // Catmull-Rom: round turns that pass through each knot.
    let round = 0.5 * (2.0 * p1 + (p2 - p0) * f + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f * f + (3.0 * (p1 - p2) + p3 - p0) * f * f * f);
    (straight + (round - straight) * d.smoothing).clamp(-d.wiggle, d.wiggle)
}

/// One subpath `line` (the `k`th) wobbled through knots about `gap` apart.
fn wobble_line(out: &mut BezPath, line: &Polyline, k: u64, gap: f64, d: &DynamicStroke) {
    let len = line.length();
    // Each segment's unit normal.
    let normals: Vec<Vec2> = line.points.windows(2).map(|w| (w[1] - w[0]).turn_90() / (w[1] - w[0]).hypot().max(1e-12)).collect();
    let (Some(&first), Some(&last)) = (normals.first(), normals.last()) else { return };
    if len <= 1e-9 {
        return;
    }
    // A point's normal: between its two segments' (a closed line's start meets its last segment).
    let at_point = |i: usize| {
        let before = i.checked_sub(1).and_then(|b| normals.get(b).copied()).or(line.closed.then_some(last));
        let after = normals.get(i).copied().or(line.closed.then_some(first));
        match (before, after) {
            (Some(a), Some(b)) if (a + b).hypot() > 1e-9 => (a + b).normalize(),
            (a, b) => b.or(a).unwrap_or(first),
        }
    };
    let knots = ((len / gap).round() as usize).max(1);
    let off = |s: f64| offset(s, len, knots, line.closed, k, d);
    let step = len / (knots * STEPS_PER_KNOT) as f64;
    let mut pts: Vec<Point> = Vec::with_capacity(line.points.len() + knots * STEPS_PER_KNOT);
    let mut m = 1usize;
    let segments = line.points.windows(2).zip(line.lengths.windows(2)).zip(&normals);
    for (i, ((p, l), &n)) in segments.enumerate() {
        pts.push(p[0] + at_point(i) * off(l[0]));
        while (m as f64) * step < l[1] {
            let s = m as f64 * step;
            if s > l[0] {
                pts.push(p[0].lerp(p[1], (s - l[0]) / (l[1] - l[0]).max(1e-12)) + n * off(s));
            }
            m += 1;
        }
    }
    // A closed line's last point is its first again: the offsets wrap round to meet it.
    if !line.closed
        && let Some(&end) = line.points.last()
    {
        pts.push(end + at_point(line.points.len() - 1) * off(len));
    }
    let mut it = pts.into_iter();
    if let Some(p) = it.next() {
        out.move_to(p);
    }
    it.for_each(|p| out.line_to(p));
    if line.closed {
        out.close_path();
    }
}
