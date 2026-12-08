//! Strokes of vector networks whose points have caps and joins of their own: the stroke is drawn
//! run by run (a run ends at end points, junctions and points with a join of their own), each run
//! taking the caps of the points it ends at, and each point's own join is drawn over the break.

use figcraft_doc::{StrokeCap, StrokeProps, StrokeRun, VectorNetwork, WidthProfile};
use figcraft_geom::kurbo::{self, BezPath, Cap};

use crate::width::{StyledRun, variable_outline_runs};
use crate::{kcap, kjoin};

/// A network ready to stroke with its points' styles: rounded points drawn in, its runs and each
/// point's segment count.
pub(crate) struct Styled {
    net: VectorNetwork,
    runs: Vec<StrokeRun>,
    degrees: Vec<usize>,
}

impl Styled {
    /// `None` when no point has a style of its own, or the stroke is dashed or a brush.
    /// shortcut: dashed and brush strokes keep the layer's caps and joins at every point; stroke them run by run too if asked for.
    /// Joins equal to the layer do not require styled runs; stored overrides remain unchanged.
    pub(crate) fn new(net: &VectorNetwork, props: &StrokeProps) -> Option<Styled> {
        if !net.has_point_styles(props.join) || !props.dashes.is_empty() || props.brush.is_some() {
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
        Some(Styled { net, runs, degrees })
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

    /// The stroke centred at `width`.
    pub(crate) fn outline(&self, width: f64, props: &StrokeProps) -> BezPath {
        if let Some(out) = props.profile().and_then(|p| self.variable(width, props, p)) {
            return out;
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
        // Each point's own join: a short corner along its two segments stroked with that join.
        let reach = (width * 0.05).max(0.2);
        // Segments per point, built once (a scan of every segment per point is quadratic); like `incident`, a loop segment counts at its `a` end only.
        // Only points that draw a join of their own get a list.
        let mut incident: std::collections::HashMap<usize, Vec<(usize, bool)>> =
            (0..self.net.vertices.len()).filter(|v| self.breaks(*v)).map(|v| (v, Vec::new())).collect();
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
            let Some(join) = x.join.filter(|_| self.breaks(v)) else { continue };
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

    /// The stroke with its width following `profile` along each subpath of the stroke path, as
    /// without point styles, each run capped with its end points' caps and each point with a join
    /// of its own turning with it. `None` when the path is too long (stroked uniformly instead).
    fn variable(&self, width: f64, props: &StrokeProps, profile: &WidthProfile) -> Option<BezPath> {
        let runs = self.net.stroke_path_runs();
        let styled: Vec<StyledRun> = runs
            .iter()
            .map(|run| StyledRun {
                path: &run.path,
                caps: if run.closed { [StrokeCap::None; 2] } else { [self.cap_at(run.start, props.cap_start), self.cap_at(run.end, props.cap_end)] },
                joins: run.points.iter().map(|v| self.net.vertices.get(*v).and_then(|x| x.join)).collect(),
            })
            .collect();
        variable_outline_runs(&styled, width, props, profile)
    }

    /// Arrowheads at run ends: a point's own arrow cap, and the layer's at the stroke's first start
    /// and last end (as without point styles). With a width profile a point's own arrowhead is
    /// sized to the width at its end and centred on the middle of that end. Without `layer_ends`
    /// (a closed shape, whose open runs still end at points) only the points' own are drawn.
    pub(crate) fn arrowheads(&self, weight: f64, props: &StrokeProps, layer_ends: bool) -> BezPath {
        if let Some(profile) = props.profile() {
            return self.variable_arrowheads(weight, props, &profile.sanitized(), layer_ends);
        }
        let mut out = BezPath::new();
        let last = self.runs.iter().filter(|r| !r.closed).count().saturating_sub(1);
        for (k, run) in self.runs.iter().filter(|r| !r.closed).enumerate() {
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
    fn variable_arrowheads(&self, weight: f64, props: &StrokeProps, profile: &WidthProfile, layer_ends: bool) -> BezPath {
        let mut out = BezPath::new();
        let runs: Vec<StrokeRun> = self.net.stroke_path_runs().into_iter().filter(|r| !r.closed).collect();
        let last = runs.len().saturating_sub(1);
        for (k, run) in runs.iter().enumerate() {
            let (first, final_) = (layer_ends && k == 0, layer_ends && k == last);
            for (at_end, v, layer) in [(false, run.start, first.then_some(props.cap_start)), (true, run.end, final_.then_some(props.cap_end))] {
                let own = self.net.vertices.get(v).and_then(|x| x.cap).filter(|_| !self.breaks(v));
                let head = match (own, layer) {
                    (Some(cap), _) if cap.is_arrow() => scaled_arrowhead(&run.path, cap, weight, at_end, profile),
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
fn scaled_arrowhead(path: &BezPath, cap: StrokeCap, weight: f64, at_end: bool, profile: &WidthProfile) -> Option<BezPath> {
    let (left, right) = profile.sides_at(if at_end { 1.0 } else { 0.0 });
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
