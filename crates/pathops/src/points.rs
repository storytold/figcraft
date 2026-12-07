//! Strokes of vector networks whose points have caps and joins of their own: the stroke is drawn
//! run by run (a run ends at end points, junctions and points with a join of their own), each run
//! taking the caps of the points it ends at, and each point's own join is drawn over the break.
//!
//! A dashed stroke keeps the dashes it has without point styles: a dash that runs through a point
//! with a join of its own is cut there and that join drawn over the cut, and a dash at the start or
//! end of an open line takes the cap of the point there, if it has one. Every other dash end keeps
//! the dash cap.

use figcraft_doc::{StrokeCap, StrokeProps, StrokeRun, VectorNetwork};
use figcraft_geom::kurbo::{self, BezPath, Cap, ParamCurve as _, PathEl, PathSeg, Point};

use crate::{kcap, kjoin};

/// How close a dash's point must be to a vector point to be at it.
const AT: f64 = 1e-6;

/// A network ready to stroke with its points' styles: rounded points drawn in, its runs and each
/// point's segment count.
pub(crate) struct Styled {
    net: VectorNetwork,
    runs: Vec<StrokeRun>,
    degrees: Vec<usize>,
    /// Points sorted by x, to find the point a dash passes (`at`).
    by_x: Vec<(f64, usize)>,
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
        Some(Styled { net, runs, degrees, by_x })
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

    /// The first point at `p` that `keep` accepts.
    fn at(&self, p: Point, keep: impl Fn(usize) -> bool) -> Option<usize> {
        let from = self.by_x.partition_point(|(x, _)| *x < p.x - AT);
        self.by_x
            .get(from..)?
            .iter()
            .take_while(|(x, _)| *x <= p.x + AT)
            .map(|(_, v)| *v)
            .find(|v| keep(*v) && self.net.vertices.get(*v).is_some_and(|x| (x.point() - p).hypot() <= AT))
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
        let all: Vec<bool> = (0..self.net.vertices.len()).map(|v| self.breaks(v)).collect();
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
        // The points a dash runs through, which draw their own join.
        let mut through = vec![false; self.net.vertices.len()];
        for sub in figcraft_geom::split_subpaths(path) {
            let closed = matches!(sub.elements().last(), Some(PathEl::ClosePath));
            // An open line's ends: where it is and the cap of the point there, if it has one.
            let own_cap = |p: Option<Point>| {
                let p = p.filter(|_| !closed)?;
                let cap = self.at(p, |v| !self.breaks(v) && self.net.vertices.get(v).is_some_and(|x| x.cap.is_some()))?;
                Some((p, self.net.vertices.get(cap)?.cap?))
            };
            let first = sub.segments().next().map(|s| s.start());
            let last = sub.segments().last().map(|s| s.end());
            let ends = [own_cap(first), own_cap(last)];
            let (dashes, offset) = crate::width::subpath_dashes(&sub, pattern);
            let dashed: BezPath = kurbo::dash(sub.iter(), offset, &dashes).collect();
            for dash in figcraft_geom::split_subpaths(&dashed) {
                let (pieces, ring) = self.cut(&dash, &mut through);
                let n = pieces.len();
                for (i, piece) in pieces.iter().enumerate() {
                    let segs: Vec<PathSeg> = piece.segments().collect();
                    let cap_of = |at_end: bool| -> StrokeCap {
                        // Ends cut at a point's join are drawn by the join.
                        if ring || (if at_end { i + 1 < n } else { i > 0 }) {
                            return StrokeCap::None;
                        }
                        let p = if at_end { segs.last().map(|s| s.end()) } else { segs.first().map(|s| s.start()) };
                        let own = ends.iter().flatten().find(|(q, _)| p.is_some_and(|p| (p - *q).hypot() <= AT)).map(|(_, c)| *c);
                        own.unwrap_or(caps[usize::from(at_end)])
                    };
                    let style = style.clone().with_start_cap(kcap(cap_of(false))).with_end_cap(kcap(cap_of(true)));
                    out.extend(kurbo::stroke(piece.iter(), &style, &opts, 0.05).elements().iter().copied());
                }
            }
        }
        out.extend(self.joins(width, miter, &through).elements().iter().copied());
        out
    }

    /// `dash` cut at the points with a join of their own it runs through (marked in `through`), and
    /// whether every cut piece ends at such a point (a closed dash cut at least once).
    fn cut(&self, dash: &BezPath, through: &mut [bool]) -> (Vec<BezPath>, bool) {
        // A whole subpath in one dash comes closed, with a zero-length line back to its start
        // after the close: segments of no length are left out.
        let segs: Vec<PathSeg> = dash.segments().filter(|s| s.start() != s.end() || !matches!(s, PathSeg::Line(_))).collect();
        let closed = dash.elements().iter().any(|e| matches!(e, PathEl::ClosePath));
        let mut pieces: Vec<Vec<PathSeg>> = vec![Vec::new()];
        for (i, s) in segs.iter().enumerate() {
            if let Some(cur) = pieces.last_mut() {
                cur.push(*s);
            }
            // A dash that ends at a point stops there; one that goes on runs through it.
            if (i + 1 < segs.len() || closed)
                && let Some(v) = self.at(s.end(), |v| self.breaks(v))
            {
                if let Some(t) = through.get_mut(v) {
                    *t = true;
                }
                pieces.push(Vec::new());
            }
        }
        if pieces.len() == 1 {
            return (vec![dash.clone()], false);
        }
        // A closed dash goes on through its start: its last piece runs into the first.
        if closed
            && let Some(tail) = pieces.pop()
            && let Some(head) = pieces.first_mut()
        {
            let rest = std::mem::take(head);
            *head = tail.into_iter().chain(rest).collect();
        }
        let pieces = pieces.into_iter().filter(|p| !p.is_empty()).map(|p| BezPath::from_path_segments(p.into_iter())).collect();
        (pieces, closed)
    }

    /// The joins of the points `drawn` marks that have one of their own: a short corner along its
    /// two segments stroked with that join.
    fn joins(&self, width: f64, miter: f64, drawn: &[bool]) -> BezPath {
        let mut out = BezPath::new();
        let draws = |v: usize| drawn.get(v).copied().unwrap_or(false) && self.breaks(v);
        let reach = (width * 0.05).max(0.2);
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
            let Some(join) = x.join.filter(|_| draws(v)) else { continue };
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
