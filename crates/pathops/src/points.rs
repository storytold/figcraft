//! Strokes of vector networks whose points have caps and joins of their own: the stroke is drawn
//! run by run (a run ends at end points, junctions and points with a join of their own), each run
//! taking the caps of the points it ends at, and each point's own join is drawn over the break.
//!
//! A dashed stroke keeps the dashes it has without point styles: a dash that runs through a point
//! with a join of its own is cut there and that join drawn over the cut, and a dash at the start or
//! end of an open line takes the cap of the point there, if it has one. Every other dash end keeps
//! the dash cap.

use figcraft_doc::{StrokeCap, StrokeProps, StrokeRun, VectorNetwork};
use figcraft_geom::kurbo::{self, BezPath, Cap, ParamCurve as _, ParamCurveArclen as _, PathEl, PathSeg, Point};

use crate::{kcap, kjoin};

/// How close a dash's point must be to a vector point to be at it.
const AT: f64 = 1e-6;

/// A network ready to stroke with its points' styles: rounded points drawn in, its runs and each
/// point's segment count.
pub(crate) struct Styled {
    net: VectorNetwork,
    runs: Vec<StrokeRun>,
    degrees: Vec<usize>,
    /// Points sorted by x, to find the points a subpath may start at.
    by_x: Vec<(f64, usize)>,
    /// Each point's segments and the point at their other end.
    adjacent: Vec<Vec<(usize, usize)>>,
}

/// How exactly dashes are measured along their segments.
const ARCLEN_ACCURACY: f64 = 1e-6;

/// A subpath of the stroke path with the points it passes: `verts[i]` starts `segs[i]` and the
/// last ends it (the first again when `closed`), `lens` their lengths, `total` all of it.
struct Traced {
    segs: Vec<PathSeg>,
    lens: Vec<f64>,
    verts: Vec<usize>,
    closed: bool,
    total: f64,
    /// How near along the line counts as at a place.
    eps: f64,
}

impl Traced {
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
                let c: f64 = self.lens.iter().take(ring_at).sum();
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

impl Styled {
    /// `None` when no point has a style of its own, or the stroke is variable or a brush.
    /// shortcut: variable-width and brush strokes keep the layer's caps and joins at every point; stroke them run by run too if asked for.
    /// Joins equal to the layer do not require styled runs; stored overrides remain unchanged.
    pub(crate) fn new(net: &VectorNetwork, props: &StrokeProps) -> Option<Styled> {
        if !net.has_point_styles(props.join) || props.profile().is_some() || props.brush.is_some() {
            return None;
        }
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
        let mut by_x: Vec<(f64, usize)> =
            net.vertices.iter().enumerate().filter(|(_, x)| x.x.is_finite() && x.y.is_finite()).map(|(i, x)| (x.x, i)).collect();
        by_x.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut adjacent: Vec<Vec<(usize, usize)>> = vec![Vec::new(); net.vertices.len()];
        for (i, s) in net.segments.iter().enumerate() {
            if let Some(l) = adjacent.get_mut(s.a) {
                l.push((i, s.b));
            }
            if s.b != s.a
                && let Some(l) = adjacent.get_mut(s.b)
            {
                l.push((i, s.a));
            }
        }
        Some(Styled { net, runs, degrees, by_x, adjacent })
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
        if !props.dashes.is_empty() {
            // Too many dashes draws solid, as without point styles.
            if let Some(pattern) = crate::stroke_dashes(path, props) {
                return self.dashed(path, width, props, &pattern);
            }
        }
        let mut out = BezPath::new();
        let miter = props.miter_limit.clamp(1.0, 100.0);
        for run in &self.runs {
            let style = kurbo::Stroke::new(width)
                .with_join(kjoin(props.join))
                .with_miter_limit(miter)
                .with_start_cap(kcap(self.cap_at(run.start, props.cap_start)))
                .with_end_cap(kcap(self.cap_at(run.end, props.cap_end)));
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
        let mut used = vec![false; self.net.segments.len()];
        for sub in figcraft_geom::split_subpaths(path) {
            let (dashes, offset) = crate::width::subpath_dashes(&sub, pattern);
            let traced = self.trace(&sub, &mut used);
            let Some(t) = traced.filter(|t| t.styled(self)) else {
                // No point of its own on this subpath (or one it can't be followed through the
                // network): dashed as without point styles.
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

    /// Subpath `sub` of the stroke path followed through the network: the points it passes, in
    /// order. Points can lie on top of each other, so it goes by the segments joining them
    /// (`used` keeps each segment to one subpath); `None` when it can't be followed.
    fn trace(&self, sub: &BezPath, used: &mut [bool]) -> Option<Traced> {
        let segs: Vec<PathSeg> = sub.segments().collect();
        let first = segs.first()?;
        let closed = matches!(sub.elements().last(), Some(PathEl::ClosePath));
        let near = |p: Point, q: Point| (p - q).hypot() <= AT * (1.0 + p.x.abs().max(p.y.abs()));
        let starts: Vec<usize> = self.all_at(first.start()).collect();
        for start in starts {
            let mut verts = vec![start];
            let mut taken = Vec::new();
            for seg in &segs {
                let Some(&cur) = verts.last() else { break };
                // An unused segment from here whose other end and middle are this one's.
                // (A curve's middle is the same whichever way it runs.)
                let next = self.adjacent.get(cur).into_iter().flatten().find(|(si, other)| {
                    !used.get(*si).copied().unwrap_or(true)
                        && !taken.contains(si)
                        && self.net.vertices.get(*other).is_some_and(|o| near(o.point(), seg.end()))
                        && self.net.cubic(*si).is_some_and(|c| near(c.eval(0.5), seg.eval(0.5)))
                });
                let Some(&(si, other)) = next else { break };
                taken.push(si);
                verts.push(other);
            }
            if verts.len() == segs.len() + 1 {
                for si in taken {
                    if let Some(u) = used.get_mut(si) {
                        *u = true;
                    }
                }
                let lens: Vec<f64> = segs.iter().map(|s| s.arclen(ARCLEN_ACCURACY)).collect();
                let total = lens.iter().sum();
                let eps = 1e-9 * (1.0 + f64::abs(total));
                return Some(Traced { segs, lens, verts, closed, total, eps });
            }
        }
        None
    }

    /// Every point at `p`.
    fn all_at(&self, p: Point) -> impl Iterator<Item = usize> + '_ {
        let from = self.by_x.partition_point(|(x, _)| *x < p.x - AT);
        self.by_x
            .get(from..)
            .unwrap_or_default()
            .iter()
            .take_while(move |(x, _)| *x <= p.x + AT)
            .map(|(_, v)| *v)
            .filter(move |v| self.net.vertices.get(*v).is_some_and(|x| (x.point() - p).hypot() <= AT))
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
        let mut c = 0.0;
        for k in 0..if t.closed { 2 * n } else { n } {
            let (Some(seg), Some(len)) = (t.segs.get(k % n), t.lens.get(k % n)) else { break };
            let (s, e) = (a.max(c), b.min(c + len));
            if e > s {
                let at = |d: f64| if *len > 0.0 { seg.inv_arclen(d, ARCLEN_ACCURACY) } else { 0.0 };
                let (t0, t1) = (if s <= c { 0.0 } else { at(s - c) }, if e >= c + len { 1.0 } else { at(e - c) });
                if let Some(p) = pieces.last_mut() {
                    p.push(if t0 == 0.0 && t1 == 1.0 { *seg } else { seg.subsegment(t0..t1) });
                }
            }
            c += len;
            // The point this segment ends at, when the dash goes on past it.
            if c > a + t.eps
                && c < b - t.eps
                && let Some(&v) = t.verts.get(k % n + 1)
                && self.breaks(v)
            {
                bounds.push(c);
                cut_at.push(v);
                pieces.push(Vec::new());
            }
            if c >= b {
                break;
            }
        }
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
    /// along its two segments, no longer than that reach, stroked with that join.
    fn joins(&self, width: f64, miter: f64, drawn: &[Option<f64>]) -> BezPath {
        let mut out = BezPath::new();
        let limit = |v: usize| drawn.get(v).copied().flatten().filter(|_| self.breaks(v));
        let draws = |v: usize| limit(v).is_some();
        let base = (width * 0.05).max(0.2);
        // Segments per point, built once (a scan of every segment per point is quadratic); like `incident`, a loop segment counts at its `a` end only.
        // Only points that draw a join of their own get a list.
        let mut incident: std::collections::HashMap<usize, Vec<(usize, bool)>> =
            (0..self.net.vertices.len()).filter(|v| draws(*v)).map(|v| (v, Vec::new())).collect();
        for (i, s) in self.net.segments.iter().enumerate() {
            if let Some(list) = incident.get_mut(&s.a) {
                list.push((i, true));
            }
            if s.b != s.a
                && let Some(list) = incident.get_mut(&s.b)
            {
                list.push((i, false));
            }
        }
        for (v, x) in self.net.vertices.iter().enumerate() {
            let Some((join, reach)) = x.join.zip(limit(v)) else { continue };
            let reach = base.min(reach);
            let Some([(s1, a1), (s2, a2)]) = incident.get(&v).map(Vec::as_slice) else { continue };
            let (Some(d1), Some(d2)) = (self.net.tangent_out(*s1, *a1), self.net.tangent_out(*s2, *a2)) else { continue };
            let p = x.point();
            let mut corner = BezPath::new();
            corner.move_to(p + d1 * reach);
            corner.line_to(p);
            corner.line_to(p + d2 * reach);
            let style = kurbo::Stroke::new(width).with_join(kjoin(join)).with_miter_limit(miter).with_caps(Cap::Butt);
            out.extend(kurbo::stroke(corner.iter(), &style, &kurbo::StrokeOpts::default(), 0.05).elements().iter().copied());
        }
        out
    }

    /// Arrowheads at run ends: a point's own arrow cap, and the layer's at the stroke's first start
    /// and last end (as without point styles).
    pub(crate) fn arrowheads(&self, weight: f64, props: &StrokeProps) -> BezPath {
        let mut out = BezPath::new();
        let last = self.runs.iter().filter(|r| !r.closed).count().saturating_sub(1);
        for (k, run) in self.runs.iter().filter(|r| !r.closed).enumerate() {
            let start = self.cap_at(run.start, if k == 0 { props.cap_start } else { StrokeCap::None });
            let end = self.cap_at(run.end, if k == last { props.cap_end } else { StrokeCap::None });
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
}
