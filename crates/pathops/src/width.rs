//! Variable width strokes: a path measured by length, and the outline of a stroke whose width
//! follows a [`WidthProfile`] along each subpath.
//!
//! The path is flattened into polylines (sampled densely enough for the width to vary smoothly),
//! each point is offset along the polyline's normals by the interpolated half-width of that side
//! (the two sides can differ: one-sided widths), the sides are joined (round, miter or bevel on the
//! outer side, through the centre on the inner side) and capped. The result may overlap itself;
//! fill it with the non-zero rule.

use figcraft_doc::{StrokeCap, StrokeJoin, StrokeProps, WidthProfile};
use figcraft_geom::kurbo::{self, BezPath, PathEl, Point, Shape as _, Vec2};
use figcraft_geom::measure::FLATTEN_TOL;
/// The most points the outline works with; longer paths fall back to a uniform stroke.
pub use figcraft_geom::measure::MAX_SAMPLES as MAX_WIDTH_SAMPLES;
pub use figcraft_geom::measure::{Polyline, polylines};

/// Every subpath gets at least this many width samples, so the width varies smoothly along long
/// straight runs.
const SAMPLES_PER_SUBPATH: f64 = 128.0;
/// The most dashes a dashed stroke makes ([`dashes_fit`]).
const MAX_DASHES: usize = 20_000;

/// The nearest point of the stroke path to `p`: (subpath index, t by length, distance).
pub fn nearest(lines: &[Polyline], p: Point) -> Option<(usize, f64, f64)> {
    lines.iter().enumerate().filter_map(|(i, l)| l.nearest(p).map(|(t, d)| (i, t, d))).min_by(|a, b| a.2.total_cmp(&b.2))
}

/// Half-widths at a sample: `[along the normal, against it]`. The normal is the direction turned
/// clockwise on screen (y down), so the first is the right side looking along the path.
type Half = [f64; 2];

/// The half-width of `h` on side `sigma` (+1 = along the normal).
fn on(h: Half, sigma: f64) -> f64 {
    if sigma > 0.0 { h[0] } else { h[1] }
}

/// One straight piece of an offset polyline: its ends, the half-widths there, its direction and
/// normal, and the join of a point of its own at its start (`None` takes the layer's).
struct Seg {
    a: Point,
    b: Point,
    ha: Half,
    hb: Half,
    d: Vec2,
    n: Vec2,
    join: Option<StrokeJoin>,
}

#[derive(Clone, Copy)]
struct Style {
    join: StrokeJoin,
    miter_limit: f64,
    cap_start: StrokeCap,
    cap_end: StrokeCap,
}

/// Points of an arc around `c` from the direction of `from` turning by `sweep` radians, with the
/// radius going from `r0` to `r1` (ends excluded).
pub(crate) fn arc(out: &mut Vec<Point>, c: Point, from: Vec2, sweep: f64, r0: f64, r1: f64) {
    let r = r0.max(r1);
    if r <= FLATTEN_TOL || !sweep.is_finite() {
        return;
    }
    let step = 2.0 * (1.0 - FLATTEN_TOL / r).clamp(-1.0, 1.0).acos();
    let n = ((sweep.abs() / step.max(1e-3)).ceil() as usize).clamp(2, 64);
    let a0 = from.atan2();
    for k in 1..n {
        let f = k as f64 / n as f64;
        out.push(c + Vec2::from_angle(a0 + sweep * f) * (r0 + (r1 - r0) * f));
    }
}

/// The corner between segments `p` and `c` on side `sigma` (+1 = the normal's side).
fn join(out: &mut Vec<Point>, p: &Seg, c: &Seg, sigma: f64, style: Style) {
    let (phb, cha) = (on(p.hb, sigma), on(c.ha, sigma));
    let pe = p.b + p.n * (sigma * phb);
    let cs = c.a + c.n * (sigma * cha);
    out.push(pe);
    let (cross, dot) = (p.d.cross(c.d), p.d.dot(c.d));
    if cross.abs() < 1e-12 && dot > 0.0 {
        out.push(cs);
        return;
    }
    // Turning towards the normal puts that side inside the corner.
    let outer = if cross.abs() < 1e-12 { sigma < 0.0 } else { cross * sigma < 0.0 };
    let v = c.a;
    if outer {
        let theta = if cross.abs() < 1e-12 { std::f64::consts::PI } else { cross.atan2(dot) };
        match c.join.unwrap_or(style.join) {
            StrokeJoin::Round => arc(out, v, pe - v, theta, phb, cha),
            StrokeJoin::Miter => {
                let half = (theta / 2.0).cos();
                let bis = p.n + c.n;
                if half > 1e-6 && 1.0 / half <= style.miter_limit && bis.hypot() > 1e-9 {
                    out.push(v + bis * (sigma * (phb + cha) / 2.0 / half / bis.hypot()));
                }
            }
            StrokeJoin::Bevel => {}
        }
    } else {
        // Through the centre: keeps the winding right when segments are shorter than the width.
        out.push(v);
    }
    out.push(cs);
}

/// One side of the offset polyline (`sigma` = +1 along the normals, -1 against).
fn side(segs: &[Seg], sigma: f64, closed: bool, style: Style) -> Vec<Point> {
    let mut out = Vec::with_capacity(segs.len() * 3 + 2);
    for (j, s) in segs.iter().enumerate() {
        let prev = if j == 0 { closed.then(|| segs.last()).flatten() } else { segs.get(j - 1) };
        match prev {
            Some(p) => join(&mut out, p, s, sigma, style),
            None => out.push(s.a + s.n * (sigma * on(s.ha, sigma))),
        }
    }
    if !closed && let Some(l) = segs.last() {
        out.push(l.b + l.n * (sigma * on(l.hb, sigma)));
    }
    out
}

/// A cap at `c` facing `dir` (unit, outwards) from the `dir.turn_90()` side, `from` wide, to the
/// other side, `to` wide. Lopsided ends are capped around the middle of the end.
fn cap(out: &mut Vec<Point>, c: Point, dir: Vec2, from: f64, to: f64, kind: StrokeCap) {
    let n = dir.turn_90();
    let (m, r) = (c + n * ((from - to) / 2.0), (from + to) / 2.0);
    match kind.shape() {
        StrokeCap::Square => {
            out.push(m + n * r + dir * r);
            out.push(m - n * r + dir * r);
        }
        StrokeCap::Round => arc(out, m, n, -std::f64::consts::PI, r, r),
        _ => {}
    }
}

pub(crate) fn push_contour(path: &mut BezPath, pts: impl IntoIterator<Item = Point>) {
    let mut it = pts.into_iter();
    let Some(first) = it.next() else { return };
    path.move_to(first);
    for p in it {
        path.line_to(p);
    }
    path.close_path();
}

/// Outline one piece (a subpath or a dash) with its half-widths. `joins` are the joins of points
/// of their own by sample (missing or `None`: the layer's).
fn outline_piece(path: &mut BezPath, pts: &[Point], hw: &[Half], joins: &[Option<StrokeJoin>], closed: bool, style: Style) {
    let segs: Vec<Seg> = pts
        .windows(2)
        .zip(hw.windows(2))
        .enumerate()
        .filter_map(|(i, (p, h))| {
            let (a, b) = (p[0], p[1]);
            let len = (b - a).hypot();
            (len > 1e-9).then(|| {
                let d = (b - a) / len;
                Seg { a, b, ha: h[0], hb: h[1], d, n: d.turn_90(), join: joins.get(i).copied().flatten() }
            })
        })
        .collect();
    let (Some(first), Some(last)) = (segs.first(), segs.last()) else {
        // A zero-length piece is a dot with round caps.
        let r = hw.first().map_or(0.0, |h| (h[0] + h[1]) / 2.0);
        if let Some(p) = pts.first()
            && style.cap_start.shape() == StrokeCap::Round
            && r > 0.0
        {
            path.extend(kurbo::Shape::path_elements(&kurbo::Circle::new(*p, r), FLATTEN_TOL));
        }
        return;
    };
    let left = side(&segs, 1.0, closed, style);
    let right = side(&segs, -1.0, closed, style);
    if closed {
        push_contour(path, left);
        push_contour(path, right.into_iter().rev());
        return;
    }
    let mut ring = left;
    cap(&mut ring, last.b, last.d, last.hb[0], last.hb[1], style.cap_end);
    ring.extend(right.into_iter().rev());
    cap(&mut ring, first.a, -first.d, first.ha[1], first.ha[0], style.cap_start);
    push_contour(path, ring);
}

/// Split a sampled polyline into dashes (`pattern` alternates dash and gap lengths), `offset` into
/// the pattern at its start.
fn dashes(pts: &[Point], hw: &[Half], pattern: &[f64], offset: f64) -> Vec<(Vec<Point>, Vec<Half>)> {
    let mut out = Vec::new();
    let Some(&first) = pattern.first() else { return out };
    let (mut idx, mut left, mut on) = (0usize, (first - offset).max(0.0), true);
    let mut cur: (Vec<Point>, Vec<Half>) = (pts.iter().take(1).copied().collect(), hw.iter().take(1).copied().collect());
    for (p, h) in pts.windows(2).zip(hw.windows(2)) {
        let (a, b, ha, hb) = (p[0], p[1], h[0], h[1]);
        let len = (b - a).hypot();
        let mut used = 0.0;
        while len - used > left {
            used += left;
            let f = if len > 0.0 { used / len } else { 0.0 };
            let (q, hq) = (a.lerp(b, f), [ha[0] + (hb[0] - ha[0]) * f, ha[1] + (hb[1] - ha[1]) * f]);
            if on {
                cur.0.push(q);
                cur.1.push(hq);
                out.push(std::mem::take(&mut cur));
                if out.len() >= MAX_DASHES {
                    return out;
                }
            } else {
                cur = (vec![q], vec![hq]);
            }
            on = !on;
            idx = (idx + 1) % pattern.len();
            left = pattern.get(idx).copied().unwrap_or(first);
        }
        left -= len - used;
        if on {
            cur.0.push(b);
            cur.1.push(hb);
        }
    }
    if on && !cur.0.is_empty() {
        out.push(cur);
    }
    out
}

/// The dash pattern a stroke uses (odd lengths repeat twice), or `None` for a solid stroke.
pub fn dash_pattern(props: &StrokeProps) -> Option<Vec<f64>> {
    let dashes: Vec<f64> = props.dashes.iter().copied().filter(|d| d.is_finite() && *d >= 0.0).collect();
    if dashes.is_empty() || dashes.iter().sum::<f64>() <= 0.01 {
        return None;
    }
    Some(if dashes.len() % 2 == 1 { [dashes.clone(), dashes].concat() } else { dashes })
}

/// How a line `len` long draws `pattern` (from [`dash_pattern`]): the pattern and how far into it
/// the line starts. An open line starts and ends with a half-length dash, so a whole number of
/// patterns fits it exactly, dashes and gaps scaled together, and it starts halfway through the
/// first dash. A closed line has no ends: it runs the pattern as it is.
pub fn line_dashes(len: f64, closed: bool, pattern: &[f64]) -> (Vec<f64>, f64) {
    let total: f64 = pattern.iter().sum();
    if closed || !(len > 1e-9 && total > 0.0) {
        return (pattern.to_vec(), 0.0);
    }
    // A hair under a whole number is that number: a pattern already fitted stays as it is, also
    // after a trip through a file that rounds it.
    let scale = len / ((len / total + 0.01).floor().max(1.0) * total);
    let fitted: Vec<f64> = pattern.iter().map(|d| d * scale).collect();
    let offset = fitted.first().map_or(0.0, |d| d / 2.0);
    (fitted, offset)
}

/// [`line_dashes`] for a subpath.
pub fn subpath_dashes(sub: &BezPath, pattern: &[f64]) -> (Vec<f64>, f64) {
    let closed = matches!(sub.elements().last(), Some(PathEl::ClosePath));
    line_dashes(sub.perimeter(DASH_ACCURACY), closed, pattern)
}

/// How exactly a subpath is measured to fit its dashes (the stroke's own tolerance).
const DASH_ACCURACY: f64 = 0.05;

/// Whether `pattern` (from [`dash_pattern`]) makes at most [`MAX_DASHES`] dashes along `len`;
/// past that a stroke draws solid instead of one outline per dash (#1060).
pub(crate) fn dashes_fit(len: f64, pattern: &[f64]) -> bool {
    dash_count(len, pattern) < MAX_DASHES as f64
}

/// About how many dashes `pattern` makes along `len`.
fn dash_count(len: f64, pattern: &[f64]) -> f64 {
    len / pattern.iter().sum::<f64>() * (pattern.len() as f64)
}

/// Resample a polyline so no step is longer than `max_step`; returns the points, the length at
/// each and where each of the line's own points went, or `None` past the sample budget.
fn resample(line: &Polyline, max_step: f64, budget: &mut usize) -> Option<(Vec<Point>, Vec<f64>, Vec<usize>)> {
    let mut pts: Vec<Point> = Vec::with_capacity(line.points.len());
    let mut lens: Vec<f64> = Vec::with_capacity(line.points.len());
    let mut at: Vec<usize> = Vec::with_capacity(line.points.len());
    for (i, p) in line.points.iter().enumerate() {
        let s = line.lengths.get(i).copied().unwrap_or(0.0);
        if let (Some(&prev), Some(&ps)) = (pts.last(), lens.last()) {
            let n = ((s - ps) / max_step).ceil().clamp(1.0, MAX_WIDTH_SAMPLES as f64) as usize;
            for k in 1..n {
                let f = k as f64 / n as f64;
                pts.push(Point::lerp(prev, *p, f));
                lens.push(ps + (s - ps) * f);
            }
        }
        at.push(pts.len());
        pts.push(*p);
        lens.push(s);
        if pts.len() > *budget {
            return None;
        }
    }
    *budget -= pts.len();
    Some((pts, lens, at))
}

/// Whether a width profile's outliner can sample every subpath of `path` within its budget.
pub(crate) fn resamples_within_budget(path: &BezPath) -> bool {
    let mut budget = MAX_WIDTH_SAMPLES;
    polylines(path)
        .is_some_and(|lines| lines.iter().filter(|l| l.length() > 1e-9).all(|l| resample(l, l.length() / SAMPLES_PER_SUBPATH, &mut budget).is_some()))
}

/// The filled outline of a stroke of `width` along `path` whose width follows `profile` (its
/// scales multiply `width`). `None` when the path is invalid or too long (the caller strokes it
/// uniformly instead).
pub fn variable_outline(path: &BezPath, width: f64, props: &StrokeProps, profile: &WidthProfile) -> Option<BezPath> {
    if !(width.is_finite() && width > 0.0) {
        return Some(BezPath::new());
    }
    let lines = polylines(path)?;
    let mut outliner = Outliner::new(width, props, profile);
    let mut out = BezPath::new();
    for line in &lines {
        let style = outliner.style;
        outliner.line(&mut out, line, style, &[])?;
    }
    Some(out)
}

/// A run of a stroke path whose points have caps and joins of their own (see
/// [`variable_outline_runs`]).
pub(crate) struct StyledRun<'a> {
    /// The run's path: one subpath.
    pub path: &'a BezPath,
    /// The caps at its start and end.
    pub caps: [StrokeCap; 2],
    /// The join of each point it passes through, in order (`StrokeRun::points`: one for the start
    /// and one for the end of each segment of the path); `None` takes the layer's.
    pub joins: Vec<Option<StrokeJoin>>,
}

/// [`variable_outline`] of a path given run by run, each subpath a run: a run ends with its own
/// caps, and a point with a join of its own turns with it, scaled to the width there. The width
/// follows `profile` along each run as along a subpath of [`variable_outline`].
pub(crate) fn variable_outline_runs(runs: &[StyledRun], width: f64, props: &StrokeProps, profile: &WidthProfile) -> Option<BezPath> {
    variable_outline_spans(runs, width, props, profile, &[], &mut SampleBudget::default())
}

/// One flattening and resampling allowance for the stroke, even if its pieces
/// are painted separately. Failure on any piece drops the whole profile.
pub(super) struct SampleBudget {
    flat: usize,
    samples: usize,
}

impl Default for SampleBudget {
    fn default() -> Self {
        Self { flat: MAX_WIDTH_SAMPLES, samples: MAX_WIDTH_SAMPLES }
    }
}

/// As above, measuring a split run over its part of the unsplit stroke.
pub(super) fn variable_outline_spans(
    runs: &[StyledRun],
    width: f64,
    props: &StrokeProps,
    profile: &WidthProfile,
    spans: &[[f64; 2]],
    budget: &mut SampleBudget,
) -> Option<BezPath> {
    if !(width.is_finite() && width > 0.0) {
        return Some(BezPath::new());
    }
    let mut outliner = Outliner::new(width, props, profile);
    let mut out = BezPath::new();
    outliner.budget = budget.samples;
    for (i, run) in runs.iter().enumerate() {
        outliner.span = spans.get(i).copied().unwrap_or([0.0, 1.0]);
        let [cap_start, cap_end] = run.caps;
        let style = Style { cap_start, cap_end, ..outliner.style };
        match run_line(run.path, &run.joins, &mut budget.flat)? {
            Some((line, joins)) => outliner.line(&mut out, &line, style, &joins)?,
            // Not one subpath: the layer's joins, its samples taken from the same budget.
            None => {
                let lines = polylines(run.path)?;
                budget.flat = budget.flat.checked_sub(lines.iter().map(|l| l.points.len()).sum())?;
                for line in &lines {
                    outliner.line(&mut out, line, style, &[])?;
                }
            }
        }
    }
    budget.samples = outliner.budget;
    Some(out)
}

/// A run's flattened line and the joins of its points of their own by index into the line.
pub(crate) type RunLine = (Polyline, Vec<(usize, StrokeJoin)>);

/// A run's path (one subpath) flattened, with the joins of its points of their own by index into
/// the line: each point is where its segment of the path ends, so points that share a position
/// keep their own joins (none when the segments and `joins` don't match up). `Some(None)` when the
/// path is not one subpath.
///
/// Its samples come out of `budget`, as [`polylines`] bounds them: every sample counts, also
/// those too close to the last one to keep; a path with more elements than is left is refused
/// before anything is flattened, and a curve stops flattening as soon as the samples pass it.
/// `None` past the budget.
pub(crate) fn run_line(path: &BezPath, joins: &[Option<StrokeJoin>], budget: &mut usize) -> Option<Option<RunLine>> {
    let limit = *budget;
    if !figcraft_geom::measure::finite_path(path) || path.elements().len() > limit {
        return None;
    }
    let mut count = 0usize;
    let mut line = Polyline::default();
    let push = |line: &mut Polyline, p: Point| match (line.points.last(), line.lengths.last()) {
        (Some(&last), Some(&len)) => {
            let d = (p - last).hypot();
            if d > 1e-9 {
                line.points.push(p);
                line.lengths.push(len + d);
            }
        }
        _ => {
            line.points.push(p);
            line.lengths.push(0.0);
        }
    };
    // Where each point of the run is in the line.
    let mut ends: Vec<usize> = Vec::with_capacity(joins.len());
    let (mut start, mut pen) = (Point::ZERO, Point::ZERO);
    for (i, el) in path.elements().iter().enumerate() {
        count += 1;
        if count > limit {
            return None;
        }
        match *el {
            PathEl::MoveTo(p) if i == 0 => {
                (start, pen) = (p, p);
                push(&mut line, p);
            }
            PathEl::MoveTo(_) => {
                *budget -= count;
                return Some(None);
            }
            PathEl::LineTo(p) => {
                push(&mut line, p);
                pen = p;
            }
            PathEl::QuadTo(_, end) | PathEl::CurveTo(_, _, end) => {
                // The element itself was counted above; its flattened pieces count from here.
                count -= 1;
                let mut over = false;
                kurbo::flatten([PathEl::MoveTo(pen), *el], FLATTEN_TOL, |f| {
                    if over {
                        return;
                    }
                    if let PathEl::LineTo(q) = f {
                        count += 1;
                        if count > limit {
                            over = true;
                            return;
                        }
                        push(&mut line, q);
                    }
                });
                if over {
                    return None;
                }
                pen = end;
            }
            PathEl::ClosePath => {
                push(&mut line, start);
                line.closed = line.points.len() >= 3;
                continue;
            }
        }
        ends.push(line.points.len().saturating_sub(1));
    }
    *budget -= count;
    if ends.len() != joins.len() {
        return Some(Some((line, Vec::new())));
    }
    // A closed line turns at its first point too; an open one only between its ends.
    let corners = if line.closed { 0..ends.len().saturating_sub(1) } else { 1..ends.len().saturating_sub(1) };
    let at: Vec<(usize, StrokeJoin)> = corners.filter_map(|k| Some((*ends.get(k)?, (*joins.get(k)?)?))).collect();
    Some(Some((line, at)))
}

/// Outlines polylines one at a time, within the sample and dash budgets of a whole stroke.
struct Outliner {
    width: f64,
    profile: WidthProfile,
    span: [f64; 2],
    style: Style,
    pattern: Option<Vec<f64>>,
    budget: usize,
    /// The dashes of all subpaths together stay within MAX_DASHES; the rest draw solid.
    dash_budget: f64,
}

impl Outliner {
    fn new(width: f64, props: &StrokeProps, profile: &WidthProfile) -> Self {
        let [cap_start, cap_end] = props.band_caps();
        Outliner {
            width,
            profile: profile.sanitized(),
            span: [0.0, 1.0],
            style: Style { join: props.join, miter_limit: props.miter_limit.clamp(1.0, 100.0), cap_start, cap_end },
            pattern: dash_pattern(props),
            budget: MAX_WIDTH_SAMPLES,
            dash_budget: MAX_DASHES as f64,
        }
    }

    /// Outline `line` into `out` with `style`, its points at `joins` (indices into `line.points`)
    /// turning with their own join. `None` past the sample budget.
    fn line(&mut self, out: &mut BezPath, line: &Polyline, style: Style, joins: &[(usize, StrokeJoin)]) -> Option<()> {
        let len = line.length();
        if len <= 1e-9 {
            return Some(());
        }
        let [start, end] = self.span;
        // Share the original run's sampling budget instead of spending it per dash.
        let samples = (SAMPLES_PER_SUBPATH * (end - start).abs()).max(1.0);
        let (pts, lens, at) = resample(line, len / samples, &mut self.budget)?;
        let hw: Vec<Half> = lens
            .iter()
            .map(|s| {
                let t = start + (end - start) * (s / len);
                let t = if (0.0..=1.0).contains(&t) { t } else { t.rem_euclid(1.0) };
                let (left, right) = self.profile.sides_at(t);
                let mut half = [0.5 * self.width * right, 0.5 * self.width * left];
                if end < start {
                    half.reverse();
                }
                half
            })
            .collect();
        // Budgeted by the pattern as fitted to this line (a short line still takes a whole pattern).
        let fit = self.pattern.as_ref().map(|pat| line_dashes(len, line.closed, pat));
        let used = fit.as_ref().map_or(0.0, |(pat, _)| dash_count(len, pat).max(pat.len() as f64));
        match fit {
            Some((pat, offset)) if used < self.dash_budget && dashes_fit(len, &pat) => {
                self.dash_budget -= used;
                for (p, h) in dashes(&pts, &hw, &pat, offset) {
                    outline_piece(out, &p, &h, &[], false, style);
                }
            }
            _ => {
                // The joins by sample: each line point's sample takes its join.
                let mut by_sample = vec![None; if joins.is_empty() { 0 } else { pts.len() }];
                for &(i, j) in joins {
                    if let Some(x) = at.get(i).and_then(|s| by_sample.get_mut(*s)) {
                        *x = Some(j);
                    }
                }
                outline_piece(out, &pts, &hw, &by_sample, line.closed, style);
            }
        }
        Some(())
    }
}
