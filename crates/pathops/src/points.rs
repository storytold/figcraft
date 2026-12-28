//! Strokes of vector networks whose points have caps and joins of their own: the stroke is drawn
//! run by run (a run ends at end points, junctions and points with a join of their own), each run
//! taking the caps of the points it ends at, and each point's own join is drawn over the break.
//!
//! A dashed stroke keeps the dashes it has without point styles: a dash that runs through a point
//! with a join of its own is cut there and that join drawn over the cut, and a dash at the start or
//! end of an open line takes the cap of the point there, if it has one. Every other dash end keeps
//! the dash cap.

use figcraft_doc::{Segment, StrokeCap, StrokeJoin, StrokeProps, StrokeRun, VectorNetwork, Vertex, WidthProfile};
use figcraft_geom::kurbo::{self, BezPath, Cap, ParamCurve as _, ParamCurveArclen as _, PathEl, PathSeg, Point};

use crate::width::{StyledRun, variable_outline_runs};
use crate::{kcap, kjoin};

/// A network ready to stroke with its points' styles: rounded points drawn in, its runs and each
/// point's segment count.
pub(crate) struct Styled {
    net: VectorNetwork,
    runs: Vec<StrokeRun>,
    degrees: Vec<usize>,
    /// The runs of the network's stroke path ([`VectorNetwork::stroke_path_runs`]), in its order,
    /// with the points each passes: unbroken by points' joins.
    plain: Vec<StrokeRun>,
}

/// How exactly dashes are measured along their segments.
const ARCLEN_ACCURACY: f64 = 1e-6;

/// A subpath of the stroke path with the points it passes: `verts[i]` starts `segs[i]` and the
/// last ends it (the first again when `closed`), `lens` their lengths, `starts` how far along
/// each starts, `total` all of it.
struct Traced {
    segs: Vec<PathSeg>,
    lens: Vec<f64>,
    starts: Vec<f64>,
    verts: Vec<usize>,
    closed: bool,
    total: f64,
    /// How near along the line counts as at a place.
    eps: f64,
}

impl Traced {
    /// Subpath `sub` with the points of `run`, the run of the network that drew it; `None` when
    /// they don't match (a path that isn't the network's stroke path).
    fn of(sub: &BezPath, run: &StrokeRun, net: &VectorNetwork) -> Option<Traced> {
        let segs: Vec<PathSeg> = sub.segments().collect();
        let closed = matches!(sub.elements().last(), Some(PathEl::ClosePath));
        if segs.len() + 1 != run.points.len() || closed != run.closed {
            return None;
        }
        let at = |p: Point, v: usize| net.vertices.get(v).is_some_and(|x| (x.point() - p).hypot() <= 1e-9 * (1.0 + p.x.abs().max(p.y.abs())));
        let ends = segs.iter().zip(run.points.windows(2));
        if !ends.into_iter().all(|(s, w)| at(s.start(), w[0]) && at(s.end(), w[1])) {
            return None;
        }
        let lens: Vec<f64> = segs.iter().map(|s| s.arclen(ARCLEN_ACCURACY)).collect();
        let starts: Vec<f64> = lens.iter().scan(0.0, |c, l| Some(std::mem::replace(c, *c + l))).collect();
        let total = lens.iter().sum();
        let eps = 1e-9 * (1.0 + f64::abs(total));
        Some(Traced { segs, lens, starts, verts: run.points.clone(), closed, total, eps })
    }

    /// Walk from distance `a` to `b`, including a wrap through the start of a loop.
    /// Keep the index even for a zero-length edge so a point can still cut a run.
    fn visit(&self, a: f64, b: f64, mut visit: impl FnMut(usize, Option<PathSeg>, f64)) {
        let n = self.segs.len();
        let first = self.starts.partition_point(|s| *s <= a).saturating_sub(1);
        let mut c = self.starts.get(first).copied().unwrap_or(0.0);
        for k in first..if self.closed { 2 * n } else { n } {
            let i = k % n;
            let (Some(seg), Some(&len)) = (self.segs.get(i), self.lens.get(i)) else { break };
            let (s, e) = (a.max(c), b.min(c + len));
            let piece = (e > s).then(|| {
                let t0 = if s <= c { 0.0 } else { seg.inv_arclen(s - c, ARCLEN_ACCURACY) };
                let t1 = if e >= c + len { 1.0 } else { seg.inv_arclen(e - c, ARCLEN_ACCURACY) };
                if t0 == 0.0 && t1 == 1.0 { *seg } else { seg.subsegment(t0..t1) }
            });
            c += len;
            visit(i, piece, c);
            if c >= b {
                break;
            }
        }
    }

    /// Whether a point on it has a style of its own: a join where it goes on, a cap at an open end.
    fn styled(&self, st: &Styled) -> bool {
        let cap = |v: Option<&usize>| v.and_then(|v| st.net.vertices.get(*v)).is_some_and(|x| x.cap.is_some());
        self.verts.iter().any(|v| st.breaks(*v)) || (!self.closed && (cap(self.verts.first()) || cap(self.verts.last())))
    }

    /// The index in `verts` of the first point with a join of its own (0 when none).
    fn ring_start(&self, st: &Styled) -> usize {
        self.verts.iter().position(|v| st.breaks(*v)).unwrap_or(0)
    }

    /// Where the dashes of `dashes` (alternating dash and gap lengths, `offset` into them at the
    /// start) lie along it, as `kurbo::dash` places them: `(from, to, ring)`. On a closed line the
    /// dash over its start runs on from the last one into the first (`to` past `total`), and a dash
    /// all the way round is a ring from `verts[ring_at]`.
    fn intervals(&self, dashes: &[f64], offset: f64, ring_at: usize) -> Vec<(f64, f64, bool)> {
        let period: f64 = dashes.iter().sum();
        let mut out: Vec<(f64, f64, bool)> = Vec::new();
        if !(period > 0.0 && period.is_finite() && self.total > 0.0 && dashes.iter().all(|d| d.is_finite() && *d >= 0.0)) {
            return out;
        }
        let (mut idx, mut on) = (0usize, true);
        let mut left = dashes.first().copied().unwrap_or(0.0);
        let mut skip = if offset.is_finite() { offset.rem_euclid(period) } else { 0.0 };
        while skip > 0.0 {
            if skip >= left {
                skip -= left;
                idx = (idx + 1) % dashes.len();
                on = !on;
                left = dashes.get(idx).copied().unwrap_or(0.0);
            } else {
                left -= skip;
                skip = 0.0;
            }
        }
        let mut pos = 0.0;
        // Bounded: the pattern was checked to make few enough dashes ([`crate::stroke_dashes`]).
        let mut steps = 0usize;
        while pos < self.total && steps < 1_000_000 {
            steps += 1;
            let end = (pos + left).min(self.total);
            if on && end > pos {
                out.push((pos, end, false));
            }
            pos = end;
            idx = (idx + 1) % dashes.len();
            on = !on;
            left = dashes.get(idx).copied().unwrap_or(0.0);
        }
        if self.closed
            && let (Some(&(a0, b0, _)), Some(&(an, bn, _))) = (out.first(), out.last())
        {
            if out.len() == 1 && a0 <= self.eps && b0 >= self.total - self.eps {
                // All the way round: from a point with a join of its own back to it.
                let c = self.starts.get(ring_at).copied().unwrap_or(0.0);
                return vec![(c, c + self.total, true)];
            }
            if out.len() > 1 && a0 <= self.eps && bn >= self.total - self.eps {
                out.remove(0);
                if let Some(last) = out.last_mut() {
                    *last = (an, b0 + self.total, false);
                }
            }
        }
        out
    }
}

/// The original edge for clipping and the portion of its complete run's width profile.
#[derive(Clone, Copy)]
pub(super) struct Origin {
    pub edge: usize,
    pub span: [f64; 2],
}

/// Profile positions in the orientation each edge was stored in, before splitting
/// the network by colour. The traversal of a run may reverse individual edges.
pub(super) fn profile_spans(net: &VectorNetwork) -> Option<Vec<[f64; 2]>> {
    let mut spans = vec![[0.0, 1.0]; net.segments.len()];
    for run in net.stroke_path_runs() {
        let t = Traced::of(&run.path, &run, net)?;
        if t.total <= 1e-9 {
            continue;
        }
        for (i, &edge) in run.segments.iter().enumerate() {
            let a = *t.starts.get(i)?;
            let mut range = [a / t.total, (a + t.lens.get(i)?) / t.total];
            if net.segments.get(edge)?.a != *run.points.get(i)? {
                range.reverse();
            }
            *spans.get_mut(edge)? = range;
        }
    }
    Some(spans)
}

/// Fit the pattern to each original run before splitting it into colours.
pub(super) fn dashed_edges(net: &VectorNetwork, props: &StrokeProps, pattern: &[f64]) -> Option<(VectorNetwork, Vec<Origin>)> {
    let mut out = VectorNetwork::default();
    let mut sources = Vec::new();
    let caps = props.band_caps();
    for run in net.stroke_path_runs() {
        let t = Traced::of(&run.path, &run, net)?;
        let (dashes, offset) = crate::width::subpath_dashes(&run.path, pattern);
        let cap = |at_end: bool, real_end: bool| {
            let point = if at_end { run.end } else { run.start };
            let cap = caps[usize::from(at_end)];
            // Layer arrows are drawn once on the original path, at full pen
            // width. Only explicit vertex caps belong to the tapered band.
            let dash = if cap.is_arrow() { StrokeCap::None } else { cap };
            if !run.closed && real_end { net.vertices.get(point).and_then(|v| v.cap).unwrap_or(dash) } else { dash }
        };
        for (a, b, ring) in t.intervals(&dashes, offset, 0) {
            let first = out.vertices.len();
            let mut last = None;
            t.visit(a, b, |i, piece, end| {
                let (Some(piece), Some(&source)) = (piece, run.segments.get(i)) else { return };
                let from = last.unwrap_or_else(|| {
                    let p = piece.start();
                    let mut v = Vertex::new(p.x, p.y);
                    if ring {
                        v.join = net.vertices.get(run.start).and_then(|v| v.join);
                    } else {
                        v.cap = Some(cap(false, a <= t.eps));
                    }
                    out.vertices.push(v);
                    first
                });
                let to = if ring && end >= b - t.eps {
                    first
                } else {
                    let p = piece.end();
                    let mut v = Vertex::new(p.x, p.y);
                    if end < b - t.eps {
                        v.join = run.points.get(i + 1).and_then(|v| net.vertices.get(*v)).and_then(|v| v.join);
                    } else {
                        v.cap = Some(cap(true, b >= t.total - t.eps));
                    }
                    out.vertices.push(v);
                    out.vertices.len() - 1
                };
                let mut s = Segment::line(from, to);
                if let PathSeg::Cubic(c) = piece {
                    s.ta = (c.p1.x - c.p0.x, c.p1.y - c.p0.y);
                    s.tb = (c.p2.x - c.p3.x, c.p2.y - c.p3.y);
                }
                s.stroke = net.segments.get(source).and_then(|s| s.stroke);
                out.segments.push(s);
                // A dash across a closed run's seam visits its first edges again.
                let offset = if end > t.total + t.eps { t.total } else { 0.0 };
                let start = end - t.lens.get(i).copied().unwrap_or(0.0);
                let span = [(start.max(a) - offset) / t.total, (end.min(b) - offset) / t.total];
                sources.push(Origin { edge: source, span });
                last = Some(to);
            });
        }
    }
    Some((out, sources))
}

/// Short stroked turn for a join at a break in the path. Keeping the two
/// arms on their segments also keeps the join out of neighbouring dash gaps.
pub(super) fn turn(net: &VectorNetwork, v: usize, [s1, s2]: [usize; 2], width: f64, reach: f64, join: StrokeJoin, miter: f64) -> Option<BezPath> {
    let length = |s: usize| net.cubic(s).map_or(0.0, |c| c.arclen(ARCLEN_ACCURACY));
    let reach = (width * 0.05).max(0.2).min(reach).min(length(s1)).min(length(s2));
    if reach.is_nan() || reach <= 0.0 {
        return None;
    }
    let direction = |i| net.tangent_out(i, net.segments.get(i)?.a == v);
    let (d1, d2) = (direction(s1)?, direction(s2)?);
    if (d1 + d2).hypot() < 1e-9 {
        return None;
    }
    let p = net.vertices.get(v)?.point();
    let mut corner = BezPath::new();
    corner.move_to(p + d1 * reach);
    corner.line_to(p);
    corner.line_to(p + d2 * reach);
    let style = kurbo::Stroke::new(width).with_join(kjoin(join)).with_miter_limit(miter).with_caps(Cap::Butt);
    Some(kurbo::stroke(corner.iter(), &style, &kurbo::StrokeOpts::default(), 0.05))
}

/// Keep profile distances from the original runs when outlining their pieces.
/// The parts carry explicit caps at every cut, as in the other styled strokes.
pub(super) fn profiled_edges(
    net: &VectorNetwork,
    props: &StrokeProps,
    spans: &[[f64; 2]],
    budget: &mut crate::width::SampleBudget,
) -> Option<BezPath> {
    let profile = props.profile()?;
    if spans.is_empty() || spans.len() != net.segments.len() {
        return None;
    }
    let st = Styled::of(net, props);
    let area = st.variable(props.weight, props, profile, spans, budget)?;
    let heads = st.variable_arrowheads(props.weight, props, &profile.sanitized(), false, spans);
    Some(crate::with_heads(area, heads, false))
}

// A colour change can reverse a stored edge in the new run. Both the band
// and its point caps must sample the same end and the same side of the pen.
fn oriented_span(net: &VectorNetwork, run: &StrokeRun, spans: &[[f64; 2]], i: usize) -> Option<[f64; 2]> {
    if spans.is_empty() {
        return Some([0.0, 1.0]);
    }
    let edge = *run.segments.get(i)?;
    let mut span = *spans.get(edge)?;
    if net.segments.get(edge)?.a != *run.points.get(i)? {
        span.reverse();
    }
    Some(span)
}

impl Styled {
    /// `None` when no point has a style of its own, or the stroke is a brush, or dashed and
    /// variable-width at once.
    /// shortcut: dashed variable-width strokes keep the layer's caps and joins at every point; stroke them run by run too if asked for.
    /// A brush draws the points' own caps and joins itself (`brush::Marks`).
    /// Joins equal to the layer do not require styled runs; stored overrides remain unchanged.
    pub(crate) fn new(net: &VectorNetwork, props: &StrokeProps) -> Option<Styled> {
        let dashed_variable = !props.dashes.is_empty() && props.profile().is_some();
        if !net.has_point_styles(props.join) || dashed_variable || props.brush.is_some() {
            return None;
        }
        Some(Self::of(net, props))
    }

    fn of(net: &VectorNetwork, props: &StrokeProps) -> Self {
        let mut net = net.rounded().unwrap_or_else(|| net.clone());
        for vertex in &mut net.vertices {
            if vertex.join == Some(props.join) {
                vertex.join = None;
            }
        }
        let runs = net.stroke_runs();
        let mut degrees = vec![0usize; net.vertices.len()];
        for s in &net.segments {
            for v in [s.a, s.b] {
                if let Some(d) = degrees.get_mut(v) {
                    *d += 1;
                }
            }
        }
        let plain = net.stroke_path_runs();
        Styled { net, runs, degrees, plain }
    }

    /// Whether point `v` breaks a run to draw its own join.
    fn breaks(&self, v: usize) -> bool {
        self.degrees.get(v) == Some(&2) && self.net.vertices.get(v).is_some_and(|x| x.join.is_some())
    }

    /// The cap where a run ends at point `v`: none at a join of its own, else the point's, else
    /// `layer`.
    fn cap_at(&self, v: usize, layer: StrokeCap) -> StrokeCap {
        if self.breaks(v) { StrokeCap::None } else { self.net.vertices.get(v).and_then(|x| x.cap).unwrap_or(layer) }
    }

    /// The stroke of `path` (the network's stroke path) centred at `width`.
    pub(crate) fn outline(&self, path: &BezPath, width: f64, props: &StrokeProps) -> BezPath {
        if let Some(out) = props.profile().and_then(|p| self.variable(width, props, p, &[], &mut crate::width::SampleBudget::default())) {
            return out;
        }
        if !props.dashes.is_empty() {
            // Too many dashes draws solid, as without point styles.
            if let Some(pattern) = crate::stroke_dashes(path, props) {
                return self.dashed(path, width, props, &pattern);
            }
        }
        let mut out = BezPath::new();
        let miter = props.miter_limit.clamp(1.0, 100.0);
        // The band's caps where a point has none of its own: a dashed stroke drawn solid (too many
        // dashes) keeps its Dash cap, as it does without point styles.
        let [layer_start, layer_end] = props.band_caps();
        for run in &self.runs {
            let style = kurbo::Stroke::new(width)
                .with_join(kjoin(props.join))
                .with_miter_limit(miter)
                .with_start_cap(kcap(self.cap_at(run.start, layer_start)))
                .with_end_cap(kcap(self.cap_at(run.end, layer_end)));
            out.extend(kurbo::stroke(run.path.iter(), &style, &kurbo::StrokeOpts::default(), 0.05).elements().iter().copied());
        }
        let all: Vec<Option<f64>> = (0..self.net.vertices.len()).map(|v| self.breaks(v).then_some(f64::INFINITY)).collect();
        out.extend(self.joins(width, miter, &all).elements().iter().copied());
        out
    }

    /// The dashed stroke of `path` centred at `width`: dashed with `pattern` as
    /// [`crate::stroke_center`] dashes it, each dash cut at the points with a join of their own it
    /// runs through, and a point's own cap where an open line starts or ends at it in a dash.
    fn dashed(&self, path: &BezPath, width: f64, props: &StrokeProps, pattern: &[f64]) -> BezPath {
        let caps = props.band_caps();
        let miter = props.miter_limit.clamp(1.0, 100.0);
        let style = kurbo::Stroke::new(width).with_join(kjoin(props.join)).with_miter_limit(miter);
        let opts = kurbo::StrokeOpts::default();
        let mut out = BezPath::new();
        // How far the dashes reach on either side of each point they run through, which draws its
        // own join no further than that.
        let mut through: Vec<Option<f64>> = vec![None; self.net.vertices.len()];
        let subs = figcraft_geom::split_subpaths(path);
        // Each subpath is a run of the network, in order, unless `path` isn't its stroke path.
        let runs = Some(&self.plain).filter(|r| r.len() == subs.len());
        for (k, sub) in subs.iter().enumerate() {
            let (dashes, offset) = crate::width::subpath_dashes(sub, pattern);
            let traced = runs.and_then(|r| r.get(k)).and_then(|run| Traced::of(sub, run, &self.net));
            let Some(t) = traced.filter(|t| t.styled(self)) else {
                // No point of its own on this subpath (or a path that isn't the network's):
                // dashed as without point styles.
                let style = style.clone().with_start_cap(kcap(caps[0])).with_end_cap(kcap(caps[1])).with_dashes(offset, dashes);
                out.extend(kurbo::stroke(sub.iter(), &style, &opts, 0.05).elements().iter().copied());
                continue;
            };
            for (a, b, ring) in t.intervals(&dashes, offset, t.ring_start(self)) {
                let (pieces, cuts) = self.pieces(&t, a, b, ring);
                for (v, reach) in cuts {
                    if let Some(r) = through.get_mut(v) {
                        *r = Some(r.map_or(reach, |x| x.min(reach)));
                    }
                }
                let n = pieces.len();
                for (i, piece) in pieces.into_iter().enumerate() {
                    let cap_of = |at_end: bool| -> StrokeCap {
                        // Ends cut at a point's join are drawn by the join.
                        if ring || (if at_end { i + 1 < n } else { i > 0 }) {
                            return StrokeCap::None;
                        }
                        // An open line's own start or end: the cap of the point there, if it has one.
                        let end = if at_end { (b >= t.total - t.eps).then(|| t.verts.last()) } else { (a <= t.eps).then(|| t.verts.first()) };
                        let own = end.flatten().filter(|_| !t.closed).and_then(|v| self.net.vertices.get(*v)).and_then(|x| x.cap);
                        own.unwrap_or(caps[usize::from(at_end)])
                    };
                    let style = style.clone().with_start_cap(kcap(cap_of(false))).with_end_cap(kcap(cap_of(true)));
                    let piece = BezPath::from_path_segments(piece.into_iter());
                    out.extend(kurbo::stroke(piece.iter(), &style, &opts, 0.05).elements().iter().copied());
                }
            }
        }
        out.extend(self.joins(width, miter, &through).elements().iter().copied());
        out
    }

    /// The dash from `a` to `b` along `t` (past its length on a closed line: on through its start)
    /// cut at the points with a join of their own it runs through, with each such point and how far
    /// the dash reaches on its shorter side. A `ring` goes all the way round from one such point
    /// back to it.
    fn pieces(&self, t: &Traced, a: f64, b: f64, ring: bool) -> (Vec<Vec<PathSeg>>, Vec<(usize, f64)>) {
        let n = t.segs.len();
        let mut pieces: Vec<Vec<PathSeg>> = vec![Vec::new()];
        // Where the pieces start and end, along the line.
        let mut bounds = vec![a];
        let mut cut_at = Vec::new();
        t.visit(a, b, |i, piece, c| {
            if let (Some(p), Some(seg)) = (pieces.last_mut(), piece) {
                p.push(seg);
            }
            // The point this segment ends at, when the dash goes on past it.
            if c > a + t.eps
                && c < b - t.eps
                && let Some(&v) = t.verts.get(i + 1)
                && self.breaks(v)
            {
                bounds.push(c);
                cut_at.push(v);
                pieces.push(Vec::new());
            }
        });
        bounds.push(b);
        let lens: Vec<f64> = bounds.windows(2).map(|w| w[1] - w[0]).collect();
        let mut cuts: Vec<(usize, f64)> = cut_at
            .into_iter()
            .enumerate()
            .map(|(i, v)| (v, lens.get(i).copied().unwrap_or(0.0).min(lens.get(i + 1).copied().unwrap_or(0.0))))
            .collect();
        if ring && let (Some(v), Some(first), Some(last)) = (t.verts.get(t.ring_start(self) % n), lens.first(), lens.last()) {
            cuts.push((*v, first.min(*last)));
        }
        pieces.retain(|p| !p.is_empty());
        (pieces, cuts)
    }

    /// The joins of the points `drawn` gives a reach for that have one of their own: a short corner
    /// along its two segments, no longer than that reach nor than either segment, stroked with that
    /// join.
    fn joins(&self, width: f64, miter: f64, drawn: &[Option<f64>]) -> BezPath {
        let mut out = BezPath::new();
        let limit = |v: usize| drawn.get(v).copied().flatten().filter(|_| self.breaks(v));
        let draws = |v: usize| limit(v).is_some();
        // Segments per point, built once (a scan of every segment per point is quadratic); like `incident`, a loop segment counts at its `a` end only.
        // Only points that draw a join of their own get a list.
        let mut incident: std::collections::HashMap<usize, Vec<usize>> =
            (0..self.net.vertices.len()).filter(|v| draws(*v)).map(|v| (v, Vec::new())).collect();
        for (i, s) in self.net.segments.iter().enumerate() {
            if let Some(list) = incident.get_mut(&s.a) {
                list.push(i);
            }
            if s.b != s.a
                && let Some(list) = incident.get_mut(&s.b)
            {
                list.push(i);
            }
        }
        for (v, x) in self.net.vertices.iter().enumerate() {
            let Some((join, reach)) = x.join.zip(limit(v)) else { continue };
            let Some(&[s1, s2]) = incident.get(&v).map(Vec::as_slice) else { continue };
            if let Some(corner) = turn(&self.net, v, [s1, s2], width, reach, join, miter) {
                out.extend(corner.elements().iter().copied());
            }
        }
        out
    }

    /// The stroke with its width following `profile` along each subpath of the stroke path, as
    /// without point styles, each run capped with its end points' caps and each point with a join
    /// of its own turning with it. `None` when the path is too long (stroked uniformly instead).
    fn variable(
        &self,
        width: f64,
        props: &StrokeProps,
        profile: &WidthProfile,
        spans: &[[f64; 2]],
        budget: &mut crate::width::SampleBudget,
    ) -> Option<BezPath> {
        let runs = &self.plain;
        let styled: Vec<StyledRun> = runs
            .iter()
            .map(|run| StyledRun {
                path: &run.path,
                caps: if run.closed { [StrokeCap::None; 2] } else { [self.cap_at(run.start, props.cap_start), self.cap_at(run.end, props.cap_end)] },
                joins: run.points.iter().map(|v| self.net.vertices.get(*v).and_then(|x| x.join)).collect(),
            })
            .collect();
        if spans.is_empty() {
            return variable_outline_runs(&styled, width, props, profile);
        }
        let mut ranges = Vec::with_capacity(runs.len());
        for run in runs {
            let oriented = |i| oriented_span(&self.net, run, spans, i);
            let [from, next] = oriented(0)?;
            let [_, mut to] = oriented(run.segments.len().checked_sub(1)?)?;
            // Remapping vertices can start a closed run halfway round its
            // original path. Equal endpoints then mean one whole turn.
            if run.closed && to == from {
                to += if next < from { -1.0 } else { 1.0 };
            } else if next > from && to < from {
                to += 1.0;
            } else if next < from && to > from {
                to -= 1.0;
            }
            ranges.push([from, to]);
        }
        crate::width::variable_outline_spans(&styled, width, props, profile, &ranges, budget)
    }

    /// Arrowheads at run ends: a point's own arrow cap, and the layer's at the stroke's first start
    /// and last end (as without point styles). With a width profile a point's own arrowhead is
    /// sized to the width at its end and centred on the middle of that end. Without `layer_ends`
    /// (a closed shape, whose open runs still end at points) only the points' own are drawn.
    pub(crate) fn arrowheads(&self, weight: f64, props: &StrokeProps, layer_ends: bool) -> BezPath {
        if let Some(profile) = props.profile() {
            return self.variable_arrowheads(weight, props, &profile.sanitized(), layer_ends, &[]);
        }
        let mut out = BezPath::new();
        // By the stroke path's own runs: a point's join breaks a run to draw it, which mustn't
        // move the stroke's first start or last end (a point added in the middle of a line comes
        // after both its ends).
        let last = self.plain.iter().filter(|r| !r.closed).count().saturating_sub(1);
        for (k, run) in self.plain.iter().filter(|r| !r.closed).enumerate() {
            let start = self.cap_at(run.start, if k == 0 && layer_ends { props.cap_start } else { StrokeCap::None });
            let end = self.cap_at(run.end, if k == last && layer_ends { props.cap_end } else { StrokeCap::None });
            for (at_end, cap) in [(false, start), (true, end)] {
                if cap.is_arrow()
                    && let Some(head) = crate::arrowhead(&run.path, cap, weight, at_end)
                {
                    out.extend(head.elements().iter().copied());
                }
            }
        }
        out
    }

    /// [`Self::arrowheads`] of a stroke whose width follows `profile` along each subpath of the
    /// stroke path: the layer's at the first start and last end as without point styles, a point's
    /// own at the width of the stroke there.
    fn variable_arrowheads(&self, weight: f64, props: &StrokeProps, profile: &WidthProfile, layer_ends: bool, spans: &[[f64; 2]]) -> BezPath {
        let mut out = BezPath::new();
        let last = self.plain.iter().filter(|r| !r.closed).count().saturating_sub(1);
        for (k, run) in self.plain.iter().filter(|r| !r.closed).enumerate() {
            let (first, final_) = (layer_ends && k == 0, layer_ends && k == last);
            for (at_end, v, layer) in [(false, run.start, first.then_some(props.cap_start)), (true, run.end, final_.then_some(props.cap_end))] {
                let own = self.net.vertices.get(v).and_then(|x| x.cap).filter(|_| !self.breaks(v));
                let head = match (own, layer) {
                    (Some(cap), _) if cap.is_arrow() => {
                        let i = if at_end { run.segments.len().saturating_sub(1) } else { 0 };
                        oriented_span(&self.net, run, spans, i).and_then(|span| scaled_arrowhead(&run.path, cap, weight, at_end, profile, span))
                    }
                    (None, Some(cap)) if cap.is_arrow() => crate::arrowhead(&run.path, cap, weight, at_end),
                    _ => None,
                };
                if let Some(head) = head {
                    out.extend(head.elements().iter().copied());
                }
            }
        }
        out
    }
}

/// The arrowhead for `cap` at one end of `path` (one subpath), sized to the stroke's width there
/// (`weight` scaled by `profile`) and centred on the middle of that end, as the band's own cap is.
fn scaled_arrowhead(path: &BezPath, cap: StrokeCap, weight: f64, at_end: bool, profile: &WidthProfile, span: [f64; 2]) -> Option<BezPath> {
    let (left, right) = profile.sides_at(span[usize::from(at_end)]);
    let (left, right) = if span[1] < span[0] { (right, left) } else { (left, right) };
    let w = weight * (left + right) / 2.0;
    if !(w.is_finite() && w > 0.0) {
        return None;
    }
    let (_, outward) = crate::path_end(path, at_end)?;
    // The right side (looking along the path) is `right` wide, the left `left`: the middle of the
    // end is off the path towards the wider one.
    let along = if at_end { outward } else { -outward };
    let shift = along.turn_90() * (weight * (right - left) / 4.0);
    let head = crate::arrowhead(path, cap, w, at_end)?;
    Some(kurbo::Affine::translate(shift) * head)
}
