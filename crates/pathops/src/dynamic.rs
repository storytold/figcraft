//! Dynamic strokes: the path a stroke follows moved from side to side like a hand-drawn line.
//! Knots spaced by the frequency along each subpath take a repeatable (seeded) offset of up to the
//! wiggle across it; between them the offset runs straight (no smoothing) or along a round curve
//! through the knots (full smoothing). A closed subpath's offsets wrap round, so it still closes.
//! Each subpath wobbles by itself alone (seeded where it starts), so a path wobbles the same
//! whether it is stroked whole or in parts, as text is stroked a style at a time.

use crate::brush::rand;
use crate::width::{self, MAX_WIDTH_SAMPLES, Polyline};
use figcraft_doc::{DynamicStroke, StrokeProps, StrokeRun, VectorNetwork};
use figcraft_geom::kurbo::{BezPath, Point, Vec2};
use figcraft_geom::measure::polylines_with_ends;

/// The most knots one subpath wobbles through; a denser frequency spreads them out.
const MAX_KNOTS: usize = 5_000;
/// Straight steps between two knots, so a smoothed wobble draws round.
const STEPS_PER_KNOT: usize = 8;

/// `path` wobbled by `props`' dynamic stroke, as polylines no longer than the brush and
/// width-profile passes that stroke it next can measure. `None` when it stays as it is: no
/// wobble, or a path too long to measure or wobble.
pub fn wobble(path: &BezPath, props: &StrokeProps) -> Option<BezPath> {
    wobble_tracked(path, props, &[]).map(|(path, _)| path)
}

/// Wobble whole runs before splitting at dash or paint boundaries. Each straight
/// step inherits its source edge's paint and clips against the unwobbled fill.
pub(super) fn wobble_edges(net: &VectorNetwork, props: &StrokeProps) -> Option<(VectorNetwork, Vec<usize>)> {
    props.dynamic.as_ref()?;
    let runs = net.stroke_path_runs();
    let mut path = BezPath::new();
    for run in &runs {
        path.extend(run.path.elements().iter().copied());
    }
    let (path, sources) = wobble_tracked(&path, props, &runs)?;
    let mut out = VectorNetwork::from_path(&path);
    if out.segments.len() != sources.len() {
        return None;
    }
    for (segment, &source) in out.segments.iter_mut().zip(&sources) {
        segment.stroke = net.segments.get(source)?.stroke;
    }
    Some((out, sources))
}

fn wobble_tracked(path: &BezPath, props: &StrokeProps, runs: &[StrokeRun]) -> Option<(BezPath, Vec<usize>)> {
    let d = props.dynamic.as_deref()?.sanitized();
    if d.wiggle <= 0.0 {
        return None;
    }
    let (lines, _) = polylines_with_ends(path)?;
    let gap = 100.0 / d.frequency;
    let mut knots: Vec<usize> = lines.iter().map(|(l, _)| ((l.length() / gap).round() as usize).clamp(1, MAX_KNOTS)).collect();
    // Every point of the path stays, and each subpath may close with one more segment.
    let room = MAX_WIDTH_SAMPLES.saturating_sub(lines.iter().map(|(l, _)| l.points.len() + 1).sum::<usize>());
    let total: usize = knots.iter().sum();
    let mut steps = if total * STEPS_PER_KNOT <= room {
        STEPS_PER_KNOT
    } else if total <= room {
        room / total
    } else {
        // shortcut: past the budget the knots thin out over the whole path, so its parts stroked
        // apart would wobble differently; only paths of tens of thousands of knots get here.
        knots.iter_mut().for_each(|k| *k = (*k * room / total).max(1));
        1
    };
    if knots.iter().sum::<usize>() * steps > room {
        return None;
    }
    loop {
        let mut out = BezPath::new();
        let mut sources = Vec::new();
        for ((line, ends), k) in lines.iter().zip(&knots) {
            let run = runs.get(ends.subpath);
            wobble_line(&mut out, line, *k, steps, &d, |i, count| {
                if let Some(run) = run {
                    let edge = ends.ends.partition_point(|&end| end <= i);
                    if let Some(&source) = run.segments.get(edge) {
                        sources.extend(std::iter::repeat_n(source, count));
                    }
                }
            });
        }
        // A width profile samples every subpath again, at least so often: past its budget the
        // wobble draws coarser (fewer steps, then fewer knots) rather than lose the profile.
        if props.profile().is_none() || width::resamples_within_budget(&out) {
            return Some((out, sources));
        }
        if steps > 1 {
            steps /= 2;
        } else if knots.iter().any(|k| *k > 1) {
            knots.iter_mut().for_each(|k| *k = (*k / 2).max(1));
        } else {
            return None;
        }
    }
}

/// A subpath's own seed: where it starts and how long it is (to 1/64 unit, so the same outline
/// built twice seeds the same).
fn seed(line: &Polyline) -> u64 {
    let q = |v: f64| (v * 64.0).round() as i64 as u64;
    let start = line.points.first().copied().unwrap_or_default();
    q(start.x) ^ q(start.y).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ q(line.length()).wrapping_mul(0xD1B5_4A32_D192_ED03)
}

/// The offset across a line `len` long at `s` along it, through `knots` knots (`closed`: the last
/// is the first), seeded `k`.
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

/// One subpath `line` wobbled through `knots` knots, `steps` straight steps apart.
fn wobble_line(out: &mut BezPath, line: &Polyline, knots: usize, steps: usize, d: &DynamicStroke, mut record: impl FnMut(usize, usize)) {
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
    let k = seed(line);
    let off = |s: f64| offset(s, len, knots, line.closed, k, d);
    let step = len / (knots * steps) as f64;
    let mut pts: Vec<Point> = Vec::with_capacity(line.points.len() + knots * STEPS_PER_KNOT);
    let mut m = 1usize;
    let segments = line.points.windows(2).zip(line.lengths.windows(2)).zip(&normals);
    for (i, ((p, l), &n)) in segments.enumerate() {
        let start = pts.len();
        pts.push(p[0] + at_point(i) * off(l[0]));
        while (m as f64) * step < l[1] {
            let s = m as f64 * step;
            if s > l[0] {
                pts.push(p[0].lerp(p[1], (s - l[0]) / (l[1] - l[0]).max(1e-12)) + n * off(s));
            }
            m += 1;
        }
        record(i, pts.len() - start);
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
