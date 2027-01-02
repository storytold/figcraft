//! Vector networks: vertices joined by curved segments, any number of segments per vertex, plus
//! filled regions made of closed loops.

use figcraft_color::Paint;
use figcraft_geom::kurbo::{CubicBez, ParamCurve, ParamCurveArclen, ParamCurveDeriv};
use figcraft_geom::{Affine, BezPath, Point, Vec2};
use serde::{Deserialize, Serialize};

use crate::{StrokeCap, StrokeJoin};

/// How a vertex's two bezier handles follow each other when one is dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum HandleMirroring {
    /// Handles move independently (a corner).
    #[default]
    None,
    /// The other handle stays opposite but keeps its own length.
    Angle,
    /// The other handle mirrors angle and length (a symmetric smooth point).
    AngleAndLength,
}

impl HandleMirroring {
    pub fn id(self) -> &'static str {
        match self {
            HandleMirroring::None => "none",
            HandleMirroring::Angle => "angle",
            HandleMirroring::AngleAndLength => "angleAndLength",
        }
    }
    pub fn from_id(s: &str) -> Option<Self> {
        [HandleMirroring::None, HandleMirroring::Angle, HandleMirroring::AngleAndLength].into_iter().find(|m| m.id().eq_ignore_ascii_case(s))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vertex {
    pub x: f64,
    pub y: f64,
    /// Per-vertex corner radius (0 = sharp).
    #[serde(default)]
    pub radius: f64,
    /// Handle mirroring; `None` infers it from the handles (see [`VectorNetwork::mirroring`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<HandleMirroring>,
    /// The cap where a stroke ends at this point; `None` takes the layer's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<StrokeCap>,
    /// The join where the stroke turns at this point; `None` takes the layer's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<StrokeJoin>,
}

impl Vertex {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y, radius: 0.0, mirror: None, cap: None, join: None }
    }
    pub fn point(&self) -> Point {
        Point::new(self.x, self.y)
    }
}

/// Stroke settings local to one editable edge. An absent field follows the layer,
/// including later changes to its paint or weight. Transparent ink hides only this edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SegmentStroke {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<figcraft_color::Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
}

impl SegmentStroke {
    /// Exact paint and weight for grouping edges and comparing mirror records.
    pub fn to_bits(self) -> (Option<[u32; 4]>, Option<u64>) {
        (self.color.map(|c| [c.r, c.g, c.b, c.a].map(f32::to_bits)), self.weight.map(f64::to_bits))
    }
}

/// A segment from vertex `a` to `b` with tangent handles relative to each end vertex.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub a: usize,
    pub b: usize,
    #[serde(default)]
    pub ta: (f64, f64),
    #[serde(default)]
    pub tb: (f64, f64),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<SegmentStroke>,
}

impl Segment {
    pub fn line(a: usize, b: usize) -> Self {
        Self { a, b, ta: (0.0, 0.0), tb: (0.0, 0.0), stroke: None }
    }
    pub fn is_straight(&self) -> bool {
        self.ta == (0.0, 0.0) && self.tb == (0.0, 0.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WindingRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// The paint coordinate frame retained when a region moves or its vector is refit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionPaintSpace {
    /// Width of the box that defines paint coordinates.
    pub width: f64,
    /// Height of the box that defines paint coordinates.
    pub height: f64,
    /// Maps paint-local coordinates into this network's local coordinates.
    pub transform: Affine,
}

/// A filled region: loops of segment indices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Region {
    pub loops: Vec<Vec<usize>>,
    #[serde(default)]
    pub winding: WindingRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fills: Option<Vec<Paint>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint_space: Option<RegionPaintSpace>,
    /// The shared paint style `fills` follow: they hold a copy of its paints, kept current as a
    /// layer's linked fills are. Without the style they are drawn as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_style: Option<crate::StyleId>,
    /// Variables bound to `fills`, by field as a layer's paint bindings are named
    /// (`fills/<i>/color`, `fills/<i>/stops/<j>/color`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub bound: std::collections::BTreeMap<String, crate::VariableId>,
}

impl Region {
    /// Whether the region's fills follow a shared style or variables.
    pub fn is_linked(&self) -> bool {
        self.fill_style.is_some() || !self.bound.is_empty()
    }

    /// Take `source`'s fills with what they follow (its style link and variable bindings): a region
    /// cut or rebuilt from another keeps its paints live.
    pub fn take_fills_of(&mut self, source: &Region) {
        self.fills.clone_from(&source.fills);
        self.fill_style.clone_from(&source.fill_style);
        self.bound.clone_from(&source.bound);
    }

    /// The fills edited by hand: they follow no style or variable any more.
    pub fn unlink(&mut self) {
        self.fill_style = None;
        self.bound.clear();
    }

    /// Paint box and transform, falling back to the current node box for old or invalid metadata.
    pub fn paint_frame(&self, width: f64, height: f64) -> (f64, f64, Affine) {
        let Some(frame) = self.paint_space else { return (width, height, Affine::IDENTITY) };
        let coefficients = frame.transform.as_coeffs();
        let valid = frame.width.is_finite()
            && frame.height.is_finite()
            && frame.width > 0.0
            && frame.height > 0.0
            && coefficients.iter().all(|value| value.is_finite())
            && frame.transform.determinant().is_finite()
            && frame.transform.determinant() != 0.0
            && frame.transform.inverse().as_coeffs().iter().all(|value| value.is_finite());
        if valid { (frame.width, frame.height, frame.transform) } else { (width, height, Affine::IDENTITY) }
    }
}

/// A rounded point as drawn: point `v` moves to `a` (on segment `s1`), and the curves of `chain`
/// lead from there to where segment `s2` starts again (one arc, or a smoothed corner's easing
/// curves and arc). `cut1`/`cut2`: where each segment is cut, in its own parameter (curved
/// segments keep the rest of their curve).
struct Corner {
    v: usize,
    s1: usize,
    s1_at_a: bool,
    s2: usize,
    s2_at_a: bool,
    a: Point,
    chain: Vec<CornerCurve>,
    cut1: f64,
    cut2: f64,
}

/// Where point `v` turns between its two segments, for rounding it: `r` its radius, `s1`/`s2` the
/// segments (`a1`/`a2` whether `v` is their `a` end), `c1`/`c2` them as curves running away from
/// `v`, `u1`/`u2` the directions they leave in, `angle` between those, and `l1`/`l2` their lengths.
struct Turn {
    v: usize,
    r: f64,
    s1: usize,
    a1: bool,
    s2: usize,
    a2: bool,
    c1: CubicBez,
    c2: CubicBez,
    u1: Vec2,
    u2: Vec2,
    angle: f64,
    l1: f64,
    l2: f64,
}

/// One curve of a rounded point: its handles at its start (`ta`) and its end (`tb`), relative to
/// those ends, and the point it ends at.
struct CornerCurve {
    ta: (f64, f64),
    tb: (f64, f64),
    end: Point,
}

impl From<CubicBez> for CornerCurve {
    fn from(q: CubicBez) -> Self {
        Self { ta: (q.p1.x - q.p0.x, q.p1.y - q.p0.y), tb: (q.p2.x - q.p3.x, q.p2.y - q.p3.y), end: q.p3 }
    }
}

/// Accuracy of arc lengths along curved segments (local units).
const ARCLEN_ACC: f64 = 1e-6;

/// A run of the stroke (see [`VectorNetwork::stroke_runs`]): its path and the points it starts and
/// ends at (the same point when it is closed).
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeRun {
    pub path: BezPath,
    pub start: usize,
    pub end: usize,
    pub closed: bool,
    /// The points it passes through in order, from `start` to `end` (a closed run's `start` again
    /// at the end): `points[i]` starts its `i`th segment. Points on top of each other stay apart
    /// here, as the path alone can't keep them.
    pub points: Vec<usize>,
    /// Original edge between each consecutive pair in `points`, in traversal order.
    /// Two curves with the same endpoints can carry different strokes.
    pub segments: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct VectorNetwork {
    pub vertices: Vec<Vertex>,
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub regions: Vec<Region>,
}

/// Point the subpath's last segment (the only one ending at the fresh vertex `from`) at `to`,
/// so merging a duplicate endpoint doesn't rescan the segments of earlier subpaths.
fn redirect_last_segment(net: &mut VectorNetwork, loop_segs: &[usize], from: usize, to: usize) {
    if let Some(s) = loop_segs.last().and_then(|i| net.segments.get_mut(*i))
        && s.b == from
    {
        s.b = to;
    }
}

/// Which segments are in a loop, and which segments join each pair of points: the lookups
/// [`VectorNetwork::closing_segment`] reads, built once per pass by [`VectorNetwork::loop_index`].
pub struct LoopIndex {
    in_loop: Vec<bool>,
    by_ends: std::collections::BTreeMap<(usize, usize), Vec<usize>>,
}

impl VectorNetwork {
    /// A network from a polyline / polygon.
    pub fn from_points(points: &[Point], closed: bool) -> Self {
        let vertices: Vec<Vertex> = points.iter().map(|p| Vertex::new(p.x, p.y)).collect();
        let n = vertices.len();
        let mut segments: Vec<Segment> = (1..n).map(|i| Segment::line(i - 1, i)).collect();
        let mut regions = Vec::new();
        if closed && n > 2 {
            segments.push(Segment::line(n - 1, 0));
            regions.push(Region { loops: vec![(0..segments.len()).collect()], winding: WindingRule::NonZero, ..Default::default() });
        }
        Self { vertices, segments, regions }
    }

    /// Whether the network is one region's outline and nothing else: each segment once in its loops,
    /// which end where they start, with a side that is filled and one that isn't.
    pub fn is_one_outline(&self) -> bool {
        let [region] = self.regions.as_slice() else { return false };
        let mut used = vec![0u8; self.segments.len()];
        for i in region.loops.iter().flatten() {
            if let Some(u) = used.get_mut(*i) {
                *u = u.saturating_add(1);
            }
        }
        used.iter().all(|u| *u == 1)
            && (region.loops.len() == 1 || region.winding == WindingRule::EvenOdd)
            && region.loops.iter().all(|lp| self.loop_end(lp).is_some_and(|end| Some(end) == self.loop_start(lp)))
    }

    /// A network from a bezier path: each subpath becomes a chain (closed subpaths a loop + region).
    pub fn from_path(path: &BezPath) -> Self {
        use figcraft_geom::kurbo::PathEl;
        let mut net = VectorNetwork::default();
        let mut loop_segs: Vec<usize> = Vec::new();
        let mut first_v: Option<usize> = None;
        let mut cur_v: Option<usize> = None;
        let mut all_loops: Vec<Vec<usize>> = Vec::new();
        let push_v = |net: &mut VectorNetwork, p: Point| -> usize {
            net.vertices.push(Vertex::new(p.x, p.y));
            net.vertices.len() - 1
        };
        // A subpath that ends back on its start point without a ClosePath (e.g. ellipse outlines)
        // is closed too, so it keeps its fill.
        let close_open =
            |net: &mut VectorNetwork, loop_segs: &mut Vec<usize>, all_loops: &mut Vec<Vec<usize>>, first_v: Option<usize>, cur_v: Option<usize>| {
                let (Some(a), Some(f)) = (cur_v, first_v) else { return };
                let (Some(pa), Some(pf)) = (net.vertices.get(a).map(Vertex::point), net.vertices.get(f).map(Vertex::point)) else { return };
                if a == f || loop_segs.len() < 2 || (pa - pf).hypot() > 1e-6 || a + 1 != net.vertices.len() {
                    return;
                }
                redirect_last_segment(net, loop_segs, a, f);
                net.vertices.pop();
                all_loops.push(std::mem::take(loop_segs));
            };
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => {
                    close_open(&mut net, &mut loop_segs, &mut all_loops, first_v, cur_v);
                    loop_segs.clear();
                    let v = push_v(&mut net, p);
                    first_v = Some(v);
                    cur_v = Some(v);
                }
                PathEl::LineTo(p) => {
                    let Some(a) = cur_v else { continue };
                    let b = push_v(&mut net, p);
                    net.segments.push(Segment::line(a, b));
                    loop_segs.push(net.segments.len() - 1);
                    cur_v = Some(b);
                }
                PathEl::QuadTo(c, p) => {
                    let Some(a) = cur_v else { continue };
                    let Some(pa) = net.vertices.get(a).map(Vertex::point) else { continue };
                    let c1 = pa + (c - pa) * (2.0 / 3.0);
                    let c2 = p + (c - p) * (2.0 / 3.0);
                    let b = push_v(&mut net, p);
                    net.segments.push(Segment { a, b, ta: (c1.x - pa.x, c1.y - pa.y), tb: (c2.x - p.x, c2.y - p.y), stroke: None });
                    loop_segs.push(net.segments.len() - 1);
                    cur_v = Some(b);
                }
                PathEl::CurveTo(c1, c2, p) => {
                    let Some(a) = cur_v else { continue };
                    let Some(pa) = net.vertices.get(a).map(Vertex::point) else { continue };
                    let b = push_v(&mut net, p);
                    net.segments.push(Segment { a, b, ta: (c1.x - pa.x, c1.y - pa.y), tb: (c2.x - p.x, c2.y - p.y), stroke: None });
                    loop_segs.push(net.segments.len() - 1);
                    cur_v = Some(b);
                }
                PathEl::ClosePath => {
                    let (Some(a), Some(f)) = (cur_v, first_v) else { continue };
                    let close_pt = net.vertices.get(a).map(Vertex::point);
                    let first_pt = net.vertices.get(f).map(Vertex::point);
                    // The end vertex lands on the start (up to float noise): merge them.
                    let same = matches!((close_pt, first_pt), (Some(c), Some(f)) if (c - f).hypot() <= 1e-6);
                    if same && a != f {
                        // Merge the duplicate end vertex into the first one.
                        redirect_last_segment(&mut net, &loop_segs, a, f);
                        if a + 1 == net.vertices.len() {
                            net.vertices.pop();
                        }
                    } else if a != f {
                        net.segments.push(Segment::line(a, f));
                        loop_segs.push(net.segments.len() - 1);
                    }
                    if !loop_segs.is_empty() {
                        all_loops.push(std::mem::take(&mut loop_segs));
                    }
                    cur_v = Some(f);
                }
            }
        }
        close_open(&mut net, &mut loop_segs, &mut all_loops, first_v, cur_v);
        if !all_loops.is_empty() {
            net.regions.push(Region { loops: all_loops, winding: WindingRule::NonZero, ..Default::default() });
        }
        net
    }

    /// Segments touching vertex `v`: (segment index, `true` when `v` is the segment's `a` end).
    pub fn incident(&self, v: usize) -> Vec<(usize, bool)> {
        self.segments
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                if s.a == v {
                    Some((i, true))
                } else if s.b == v {
                    Some((i, false))
                } else {
                    None
                }
            })
            .collect()
    }

    /// The handle (relative to its vertex) at one end of a segment.
    pub fn handle(&self, seg: usize, start: bool) -> Option<(f64, f64)> {
        let s = self.segments.get(seg)?;
        Some(if start { s.ta } else { s.tb })
    }

    pub fn set_handle(&mut self, seg: usize, start: bool, t: (f64, f64)) {
        if let Some(s) = self.segments.get_mut(seg) {
            if start {
                s.ta = t;
            } else {
                s.tb = t;
            }
        }
    }

    /// The vertex's handle mirroring: its explicit setting, else inferred from its two handles
    /// (opposite and equal → angle and length, opposite → angle, otherwise none).
    pub fn mirroring(&self, v: usize) -> HandleMirroring {
        if let Some(m) = self.vertices.get(v).and_then(|x| x.mirror) {
            return m;
        }
        let inc = self.incident(v);
        let [(s1, a1), (s2, a2)] = inc.as_slice() else { return HandleMirroring::None };
        let (Some(h1), Some(h2)) = (self.handle(*s1, *a1), self.handle(*s2, *a2)) else { return HandleMirroring::None };
        let (l1, l2) = (h1.0.hypot(h1.1), h2.0.hypot(h2.1));
        if l1 < 1e-9 || l2 < 1e-9 {
            return HandleMirroring::None;
        }
        // Opposite directions: the cross product is ~0 and the dot product negative.
        let cross = (h1.0 * h2.1 - h1.1 * h2.0) / (l1 * l2);
        let dot = (h1.0 * h2.0 + h1.1 * h2.1) / (l1 * l2);
        if cross.abs() > 1e-3 || dot > -0.999 {
            HandleMirroring::None
        } else if (l1 - l2).abs() <= 1e-6 * l1.max(l2).max(1.0) {
            HandleMirroring::AngleAndLength
        } else {
            HandleMirroring::Angle
        }
    }

    /// Segment `i` as a cubic bezier.
    pub fn cubic(&self, i: usize) -> Option<figcraft_geom::kurbo::CubicBez> {
        let (a, c1, c2, b) = self.seg_points(self.segments.get(i)?)?;
        Some(figcraft_geom::kurbo::CubicBez::new(a, c1, c2, b))
    }

    /// How often each edge occurs in a region loop. For stroke alignment, see
    /// [`Self::stroke_boundaries`], which also accounts for the fill rule.
    pub fn loop_uses(&self) -> Vec<usize> {
        let mut uses = vec![0usize; self.segments.len()];
        for &i in self.regions.iter().flat_map(|r| r.loops.iter().flatten()) {
            if let Some(u) = uses.get_mut(i) {
                *u += 1;
            }
        }
        uses
    }

    /// One closed loop of segments as a path.
    pub fn loop_path(&self, lp: &[usize]) -> BezPath {
        let mut path = BezPath::new();
        self.append_loop(&mut path, lp);
        path
    }

    /// Whether the rendered fill covers `p` (the renderer fills every region with one rule: even-odd
    /// when any region asks for it).
    pub fn fill_contains(&self, p: Point) -> bool {
        self.fill_path_contains(&self.fill_path(), p)
    }

    pub(crate) fn fill_path_contains(&self, path: &BezPath, p: Point) -> bool {
        use figcraft_geom::Shape;
        let w = path.winding(p);
        if self.regions.iter().any(|r| r.winding == WindingRule::EvenOdd) { w % 2 != 0 } else { w != 0 }
    }

    fn seg_points(&self, s: &Segment) -> Option<(Point, Point, Point, Point)> {
        let a = self.vertices.get(s.a)?.point();
        let b = self.vertices.get(s.b)?.point();
        Some((a, Point::new(a.x + s.ta.0, a.y + s.ta.1), Point::new(b.x + s.tb.0, b.y + s.tb.1), b))
    }

    fn push_seg(&self, path: &mut BezPath, s: &Segment, reversed: bool) {
        let Some((a, c1, c2, b)) = self.seg_points(s) else { return };
        let (c1, c2, b) = if reversed { (c2, c1, a) } else { (c1, c2, b) };
        if s.is_straight() {
            path.line_to(b);
        } else {
            path.curve_to(c1, c2, b);
        }
    }

    /// The network with its rounded points drawn in: each sharp point with a corner radius becomes
    /// an arc between its two segments. The radius shrinks so the arc fits: a segment whose other
    /// end is rounded too is shared, half for each end, as a polygon's sides are, and one whose
    /// other end stays sharp can be used whole (as in Figma, #2334). A curved segment is cut where
    /// the arc meets it and keeps the rest of its curve, the arc leaving along its direction there.
    /// `None` when no point is rounded.
    pub fn rounded(&self) -> Option<VectorNetwork> {
        self.rounded_smoothed(0.0)
    }

    /// [`Self::rounded`] with the layer's corner smoothing (0..=1): a rounded point between two
    /// straight segments that both belong to a region's loops gets a smoothed corner, drawn with
    /// the profile of a smoothed polygon's corners (`figcraft_geom::smoothed_corner`). Other
    /// rounded points (on open branches, or next to a curved segment) keep the plain arc, and a
    /// point without a radius stays sharp. Without smoothing this is [`Self::rounded`].
    pub fn rounded_smoothed(&self, smoothing: f64) -> Option<VectorNetwork> {
        if !self.vertices.iter().any(|v| v.radius > 0.0) {
            return None;
        }
        let smoothing = if smoothing.is_finite() { smoothing.clamp(0.0, 1.0) } else { 0.0 };
        let mut incident: Vec<Vec<(usize, bool)>> = vec![Vec::new(); self.vertices.len()];
        for (i, s) in self.segments.iter().enumerate() {
            for (v, at_a) in [(s.a, true), (s.b, false)] {
                if let Some(l) = incident.get_mut(v) {
                    l.push((i, at_a));
                }
            }
        }
        // The segments that bound a closed region, where corners take smoothing.
        let mut on_loop = vec![false; if smoothing > 0.0 { self.segments.len() } else { 0 }];
        for &i in self.regions.iter().flat_map(|r| r.loops.iter().flatten()) {
            if let Some(x) = on_loop.get_mut(i) {
                *x = true;
            }
        }
        let turns: Vec<Option<Turn>> = (0..self.vertices.len()).map(|v| self.turn(v, incident.get(v)?)).collect();
        let rounds: Vec<bool> = turns.iter().map(Option::is_some).collect();
        let corners: Vec<Corner> = turns.iter().flatten().filter_map(|t| self.corner(t, smoothing, &on_loop, &rounds)).collect();
        let mut out = self.clone();
        for v in &mut out.vertices {
            v.radius = 0.0;
        }
        // Curved segments keep the part of their curve between the cuts at their ends.
        let mut cuts: Vec<(f64, f64)> = vec![(0.0, 1.0); self.segments.len()];
        for c in &corners {
            for (s, at_a, t) in [(c.s1, c.s1_at_a, c.cut1), (c.s2, c.s2_at_a, c.cut2)] {
                if let Some(k) = cuts.get_mut(s) {
                    if at_a {
                        k.0 = t;
                    } else {
                        k.1 = t;
                    }
                }
            }
        }
        for (i, &(t0, t1)) in cuts.iter().enumerate() {
            let (Some(c), Some(s)) = (self.cubic(i), out.segments.get_mut(i)) else { continue };
            if (t0, t1) == (0.0, 1.0) || s.is_straight() {
                continue;
            }
            let q = c.subsegment(t0..t1);
            s.ta = (q.p1.x - q.p0.x, q.p1.y - q.p0.y);
            s.tb = (q.p2.x - q.p3.x, q.p2.y - q.p3.y);
        }
        // Each rounded point's curves in order from `s1`'s side, by point.
        let mut by_vertex: std::collections::BTreeMap<usize, (usize, Vec<usize>)> = std::collections::BTreeMap::new();
        for c in corners {
            if let Some(v) = out.vertices.get_mut(c.v) {
                (v.x, v.y) = (c.a.x, c.a.y);
            }
            let first = self.segments.get(c.s1).and_then(|s| s.stroke);
            let last = self.segments.get(c.s2).and_then(|s| s.stroke);
            // Each leg keeps its paint up to the middle of the corner. Reordering
            // the two segments must not move a colour change or hide a whole arc.
            let mut chain = c.chain;
            if first != last && chain.len() % 2 == 1 {
                let mid = chain.len() / 2;
                let start = mid.checked_sub(1).and_then(|i| chain.get(i)).map_or(c.a, |q| q.end);
                if let Some(&CornerCurve { ta, tb, end }) = chain.get(mid) {
                    let q = CubicBez::new(start, start + Vec2::new(ta.0, ta.1), end + Vec2::new(tb.0, tb.1), end);
                    chain.splice(mid..=mid, [CornerCurve::from(q.subsegment(0.0..0.5)), CornerCurve::from(q.subsegment(0.5..1.0))]);
                }
            }
            let mut from = c.v;
            let mut arcs = Vec::with_capacity(chain.len());
            let half = chain.len() / 2;
            for (i, CornerCurve { ta, tb, end }) in chain.into_iter().enumerate() {
                out.vertices.push(Vertex::new(end.x, end.y));
                let to = out.vertices.len() - 1;
                let stroke = if i < half { first } else { last };
                out.segments.push(Segment { a: from, b: to, ta, tb, stroke });
                arcs.push(out.segments.len() - 1);
                from = to;
            }
            if let Some(s) = out.segments.get_mut(c.s2) {
                if c.s2_at_a {
                    s.a = from;
                } else {
                    s.b = from;
                }
            }
            by_vertex.insert(c.v, (c.s1, arcs));
        }
        // The curves go between the two segments wherever a loop walks through the point, in the
        // order the loop meets them. Each loop is rebuilt in one pass, so a polygon with many
        // rounded corners isn't quadratic.
        let index = self.loop_index();
        for lp in out.regions.iter_mut().flat_map(|r| r.loops.iter_mut()) {
            if lp.is_empty() {
                continue;
            }
            let start_v = self.loop_start(lp).unwrap_or(0);
            let mut rebuilt = Vec::with_capacity(lp.len() + by_vertex.len().min(lp.len()) + 1);
            let mut cur = start_v;
            let closing = self.closing_segment(lp, &index);
            for &x in lp.iter().chain(closing.iter()) {
                rebuilt.push(x);
                let Some(s) = self.segments.get(x) else { continue };
                cur = if s.a == cur { s.b } else { s.a };
                if let Some((s1, arcs)) = by_vertex.get(&cur) {
                    if x == *s1 {
                        rebuilt.extend(arcs.iter().copied());
                    } else {
                        rebuilt.extend(arcs.iter().rev().copied());
                    }
                }
            }
            *lp = rebuilt;
        }
        Some(out)
    }

    /// The point loop `lp` is walked from: the end of its first segment that its second does not share. When they share
    /// both, it is where the renderer starts, so that rounding a hole of two segments keeps it a hole.
    fn loop_start(&self, lp: &[usize]) -> Option<usize> {
        let first = self.segments.get(*lp.first()?)?;
        let is_shared = |v: usize| lp.get(1).and_then(|&i| self.segments.get(i)).is_some_and(|second| second.a == v || second.b == v);
        let starts_at_b = is_shared(first.a) && !(is_shared(first.b) && self.fills_by_region());
        Some(if starts_at_b { first.b } else { first.a })
    }

    /// Whether the renderer fills the regions one by one, as fills or a paint space of their own ask for, and not all in one
    /// path. A loop of two segments winds one way in the first and the other way in the second.
    pub fn fills_by_region(&self) -> bool {
        self.regions.iter().any(|r| r.fills.is_some() || r.paint_space.is_some())
    }

    /// The point loop `lp` ends at, walked from its [start](Self::loop_start): the same one where it
    /// closes. `None` where its segments don't follow each other.
    fn loop_end(&self, lp: &[usize]) -> Option<usize> {
        lp.iter().try_fold(self.loop_start(lp)?, |at, &x| {
            let s = self.segments.get(x)?;
            if s.a == at { Some(s.b) } else { (s.b == at).then_some(s.a) }
        })
    }

    /// The lookups [`Self::closing_segment`] needs, built once for a pass over every loop.
    pub fn loop_index(&self) -> LoopIndex {
        let mut in_loop = vec![false; self.segments.len()];
        for &x in self.regions.iter().flat_map(|r| r.loops.iter().flatten()) {
            if let Some(f) = in_loop.get_mut(x) {
                *f = true;
            }
        }
        let mut by_ends: std::collections::BTreeMap<(usize, usize), Vec<usize>> = std::collections::BTreeMap::new();
        for (i, s) in self.segments.iter().enumerate() {
            by_ends.entry((s.a.min(s.b), s.a.max(s.b))).or_default().push(i);
        }
        LoopIndex { in_loop, by_ends }
    }

    /// The segment that joins the two ends of an open loop `lp` when it is in no loop of its own
    /// (and the only such segment): a corner cut off by a segment drawn before the corner point was
    /// deleted leaves the loop open there, and the stroke follows that segment. Only a loop that
    /// walks in order as one continuous chain has one. Rounding walks it as the loop's last
    /// segment, so the points at the loop's ends are cut by arcs as the stroke's are, and deleting
    /// points or segments puts it into the loop (#1951). `index` is this network's [`Self::loop_index`],
    /// shared by every loop of one pass.
    pub fn closing_segment(&self, lp: &[usize], index: &LoopIndex) -> Option<usize> {
        let start_v = self.loop_start(lp)?;
        let cur = self.loop_end(lp)?;
        if cur == start_v {
            return None;
        }
        let mut joining =
            index.by_ends.get(&(cur.min(start_v), cur.max(start_v)))?.iter().copied().filter(|&i| !index.in_loop.get(i).copied().unwrap_or(false));
        let first = joining.next()?;
        joining.next().is_none().then_some(first)
    }

    /// How point `v` (its `incident` segments) turns, if it is rounded: it has a radius and two
    /// segments that neither run on smoothly nor fold back there.
    fn turn(&self, v: usize, incident: &[(usize, bool)]) -> Option<Turn> {
        let r = self.vertices.get(v)?.radius;
        let [(s1, a1), (s2, a2)] = *incident else { return None };
        if !(r > 0.0 && r.is_finite()) || s1 == s2 {
            return None;
        }
        let (c1, c2) = (self.outward(s1, a1)?, self.outward(s2, a2)?);
        let (u1, u2) = (start_dir(&c1)?, start_dir(&c2)?);
        let angle = u1.dot(u2).clamp(-1.0, 1.0).acos();
        if angle < 1e-6 || std::f64::consts::PI - angle < 1e-6 {
            return None;
        }
        let (l1, l2) = (length(&c1), length(&c2));
        if !(l1 > 1e-9 && l2 > 1e-9) {
            return None;
        }
        Some(Turn { v, r, s1, a1, s2, a2, c1, c2, u1, u2, angle, l1, l2 })
    }

    /// How far along segment `s` (`l` long) from its `a` end (`at_a`) or its `b` end the corner
    /// there may reach: all of it when the other end stays sharp, half when that end is rounded
    /// too (`rounds`, by point) and takes the other half.
    fn room(&self, s: usize, at_a: bool, l: f64, rounds: &[bool]) -> f64 {
        let far = self.segments.get(s).map(|x| if at_a { x.b } else { x.a });
        if far.and_then(|f| rounds.get(f)).copied().unwrap_or(false) { l / 2.0 } else { l }
    }

    /// The corner of a rounded point (`p`, see [`Self::turn`]); it reaches along each segment as
    /// far as [`Self::room`] allows (`rounds`: which points are rounded). With `smoothing`, a point
    /// between two straight segments that are both `on_loop` gets a smoothed corner.
    fn corner(&self, p: &Turn, smoothing: f64, on_loop: &[bool], rounds: &[bool]) -> Option<Corner> {
        let &Turn { v, r, s1, a1, s2, a2, c1, c2, u1, u2, angle, l1, l2 } = p;
        let reach = self.room(s1, a1, l1, rounds).min(self.room(s2, a2, l2, rounds));
        let own = |at_a: bool, t: f64| if at_a { t } else { 1.0 - t };
        let closed = |s: usize| on_loop.get(s).copied().unwrap_or(false);
        if smoothing > 0.0
            && is_line(&c1)
            && is_line(&c2)
            && closed(s1)
            && closed(s2)
            && let Some(curves) = figcraft_geom::smoothed_corner(c1.p0, u1, u2, reach, r, smoothing)
            && let (Some(first), Some(last)) = (curves.first(), curves.last())
        {
            let (a, b) = (first.p0, last.p3);
            let chain = curves.into_iter().map(CornerCurve::from).collect();
            let (cut1, cut2) = ((a - c1.p0).hypot() / l1, (b - c2.p0).hypot() / l2);
            return Some(Corner { v, s1, s1_at_a: a1, s2, s2_at_a: a2, a, chain, cut1: own(a1, cut1), cut2: own(a2, cut2) });
        }
        let t = (r / (angle / 2.0).tan()).min(reach);
        let ((a, d1, k1), (b, d2, k2)) = (trim(&c1, t, l1), trim(&c2, t, l2));
        // A cubic arc: handles of 4/3·tan(φ/4)·ρ along each end's direction, φ the turn between
        // them and ρ the radius of the circle through both ends (the corner radius between lines).
        let turn = (-d1.dot(d2)).clamp(-1.0, 1.0).acos();
        let chord = (b - a).hypot();
        let k = if turn < 1e-9 { chord / 3.0 } else { 4.0 / 3.0 * (turn / 4.0).tan() * chord / (2.0 * (turn / 2.0).sin()) };
        if !(k.is_finite() && a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) {
            return None;
        }
        Some(Corner {
            v,
            s1,
            s1_at_a: a1,
            s2,
            s2_at_a: a2,
            a,
            chain: vec![CornerCurve { ta: (d1.x * k, d1.y * k), tb: (d2.x * k, d2.y * k), end: b }],
            cut1: own(a1, k1),
            cut2: own(a2, k2),
        })
    }

    /// Segment `seg` as a cubic running away from its `a` end (`at_a`) or from its `b` end.
    fn outward(&self, seg: usize, at_a: bool) -> Option<CubicBez> {
        let c = self.cubic(seg)?;
        Some(if at_a { c } else { CubicBez::new(c.p3, c.p2, c.p1, c.p0) })
    }

    /// The unit direction segment `seg` leaves its `a` end (`at_a`) or its `b` end in.
    pub fn tangent_out(&self, seg: usize, at_a: bool) -> Option<Vec2> {
        start_dir(&self.outward(seg, at_a)?)
    }

    /// An explicit region list replaces the layer's fills, even when empty.
    pub fn has_visible_region(&self, layer: &[Paint]) -> bool {
        let inherited = layer.iter().any(|p| p.visible);
        self.regions.iter().any(|r| r.fills.as_ref().map_or(inherited, |fills| fills.iter().any(|p| p.visible)))
    }

    /// Whether painting this network needs more than the layer's stroke.
    pub fn has_segment_strokes(&self) -> bool {
        self.segments.iter().any(|s| s.stroke.is_some())
    }

    /// Whether any point has a stroke cap of its own or a join other than the layer's `layer_join`.
    pub fn has_point_styles(&self, layer_join: StrokeJoin) -> bool {
        self.vertices.iter().any(|v| v.cap.is_some() || v.join.is_some_and(|j| j != layer_join))
    }

    /// The fill path: every region's loops.
    pub fn fill_path(&self) -> BezPath {
        if let Some(r) = self.rounded() {
            return r.fill_path();
        }
        let mut path = BezPath::new();
        for region in &self.regions {
            for lp in &region.loops {
                self.append_loop(&mut path, lp);
            }
        }
        path
    }

    fn append_loop(&self, path: &mut BezPath, lp: &[usize]) {
        // Walk the loop, orienting each segment to continue from the previous end vertex.
        let segs: Vec<&Segment> = lp.iter().filter_map(|i| self.segments.get(*i)).collect();
        let Some(first) = segs.first() else { return };
        let start_v = match segs.get(1) {
            Some(second) if first.a == second.a || first.a == second.b => first.b,
            _ => first.a,
        };
        let Some(start) = self.vertices.get(start_v) else { return };
        path.move_to(start.point());
        let mut cur = start_v;
        for s in segs {
            if s.a == cur {
                self.push_seg(path, s, false);
                cur = s.b;
            } else {
                self.push_seg(path, s, true);
                cur = s.a;
            }
        }
        path.close_path();
    }

    /// The stroke path: segments chained into maximal open runs (vertices of degree 2 continue a
    /// run); closed loops come out closed.
    pub fn stroke_path(&self) -> BezPath {
        let mut path = BezPath::new();
        for run in self.stroke_path_runs() {
            path.extend(run.path.elements().iter().copied());
        }
        path
    }

    /// The stroke as runs for points with caps and joins of their own (rounded points drawn in):
    /// like [`Self::stroke_path`], but a run also breaks at a point with a join of its own (left
    /// open there, so the join can be drawn on its own).
    pub fn stroke_runs(&self) -> Vec<StrokeRun> {
        if let Some(r) = self.rounded() {
            return r.stroke_runs();
        }
        self.runs(&|v| self.vertices.get(v).is_some_and(|x| x.join.is_some()))
    }

    /// The runs of [`Self::stroke_path`], one per subpath in the same order (rounded points drawn
    /// in), with the points each passes through.
    pub fn stroke_path_runs(&self) -> Vec<StrokeRun> {
        if let Some(r) = self.rounded() {
            return r.stroke_path_runs();
        }
        self.runs(&|_| false)
    }

    /// Segments chained into runs: a run goes on through points of degree 2 unless `breaks` says
    /// to stop there; a run that comes back to its start without a break is closed.
    fn runs(&self, breaks: &dyn Fn(usize) -> bool) -> Vec<StrokeRun> {
        let mut out = Vec::new();
        let mut used = vec![false; self.segments.len()];
        let mut degrees = vec![0usize; self.vertices.len()];
        for s in &self.segments {
            for v in [s.a, s.b] {
                if let Some(d) = degrees.get_mut(v) {
                    *d += 1;
                }
            }
        }
        let degree = |v: usize| degrees.get(v).copied().unwrap_or(0);
        // Each vertex's segments in segment order, and how far down that list the used ones reach,
        // so finding the next unused segment never rescans the whole network.
        let mut adjacent: Vec<Vec<(usize, bool)>> = vec![Vec::new(); self.vertices.len()];
        for (i, s) in self.segments.iter().enumerate() {
            if let Some(l) = adjacent.get_mut(s.a) {
                l.push((i, false));
            }
            if s.b != s.a
                && let Some(l) = adjacent.get_mut(s.b)
            {
                l.push((i, true));
            }
        }
        let mut cursor = vec![0usize; self.vertices.len()];
        let mut remaining = self.segments.len();
        let mut next_from = |v: usize, used: &[bool]| -> Option<(usize, bool)> {
            let list = adjacent.get(v)?;
            let at = cursor.get_mut(v)?;
            while let Some(&(i, rev)) = list.get(*at) {
                if !used.get(i).copied().unwrap_or(true) {
                    return Some((i, rev));
                }
                *at += 1;
            }
            None
        };
        let stop = |v: usize| degree(v) != 2 || breaks(v);
        // Start runs at endpoints, junctions and breaks first, then whatever remains (pure loops).
        let mut starts: Vec<usize> = (0..self.vertices.len()).filter(|v| stop(*v)).collect();
        starts.extend((0..self.vertices.len()).filter(|v| !stop(*v)));
        for v0 in starts {
            if remaining == 0 {
                break;
            }
            while let Some((si, rev)) = next_from(v0, &used) {
                let Some(start) = self.vertices.get(v0) else { break };
                let mut path = BezPath::new();
                path.move_to(start.point());
                let mut cur = v0;
                let mut points = vec![v0];
                let mut segments = Vec::new();
                let mut closed = false;
                let mut seg = Some((si, rev));
                while let Some((i, r)) = seg {
                    if let Some(u) = used.get_mut(i)
                        && !*u
                    {
                        *u = true;
                        remaining = remaining.saturating_sub(1);
                    }
                    let Some(s) = self.segments.get(i) else { break };
                    self.push_seg(&mut path, s, r);
                    cur = if r { s.a } else { s.b };
                    points.push(cur);
                    segments.push(i);
                    if cur == v0 && !breaks(v0) {
                        path.close_path();
                        closed = true;
                        break;
                    }
                    seg = if stop(cur) { None } else { next_from(cur, &used) };
                }
                out.push(StrokeRun { path, start: v0, end: cur, closed, points, segments });
            }
        }
        out
    }

    /// Translate/scale every vertex and handle (used when the node is resized).
    pub fn scale(&mut self, sx: f64, sy: f64) {
        for v in &mut self.vertices {
            v.x *= sx;
            v.y *= sy;
        }
        for s in &mut self.segments {
            s.ta = (s.ta.0 * sx, s.ta.1 * sy);
            s.tb = (s.tb.0 * sx, s.tb.1 * sy);
        }
        let scale = Affine::scale_non_uniform(sx, sy);
        for region in &mut self.regions {
            if let Some(frame) = &mut region.paint_space {
                frame.transform = scale * frame.transform;
            }
        }
    }

    pub fn translate(&mut self, dx: f64, dy: f64) {
        for v in &mut self.vertices {
            v.x += dx;
            v.y += dy;
        }
        let translate = Affine::translate((dx, dy));
        for region in &mut self.regions {
            if let Some(frame) = &mut region.paint_space {
                frame.transform = translate * frame.transform;
            }
        }
    }

    /// Bounds of the curves.
    pub fn bounds(&self) -> Option<figcraft_geom::Rect> {
        use figcraft_geom::Shape;
        let p = self.stroke_path();
        if p.elements().is_empty() { None } else { Some(p.bounding_box()) }
    }

    /// Remove segments that reference missing vertices, and regions referencing missing segments.
    pub fn sanitize(&mut self) {
        let nv = self.vertices.len();
        let keep: Vec<bool> = self.segments.iter().map(|s| s.a < nv && s.b < nv).collect();
        if keep.iter().all(|k| *k) {
            let ns = self.segments.len();
            for r in &mut self.regions {
                r.loops.retain(|l| l.iter().all(|i| *i < ns));
            }
            return;
        }
        let mut remap = vec![usize::MAX; self.segments.len()];
        let mut out = Vec::new();
        for (i, s) in self.segments.iter().enumerate() {
            if keep.get(i).copied().unwrap_or(false) {
                if let Some(m) = remap.get_mut(i) {
                    *m = out.len();
                }
                out.push(*s);
            }
        }
        self.segments = out;
        for r in &mut self.regions {
            r.loops.retain(|l| l.iter().all(|i| remap.get(*i).is_some_and(|m| *m != usize::MAX)));
            for l in &mut r.loops {
                for i in l.iter_mut() {
                    *i = remap.get(*i).copied().unwrap_or(0);
                }
            }
        }
    }
}

/// The direction a curve leaves its start in: along its first handle, else toward its second
/// control point or its end; `None` for a curve of no length.
fn start_dir(c: &CubicBez) -> Option<Vec2> {
    [c.p1 - c.p0, c.p2 - c.p0, c.p3 - c.p0].into_iter().find(|d| d.hypot() > 1e-9).map(|d| d / d.hypot())
}

/// Whether a cubic is a straight segment (no handles).
fn is_line(c: &CubicBez) -> bool {
    c.p1 == c.p0 && c.p2 == c.p3
}

fn length(c: &CubicBez) -> f64 {
    if is_line(c) { (c.p3 - c.p0).hypot() } else { c.arclen(ARCLEN_ACC) }
}

/// The point `t` along curve `c` (`len` long) from its start, the unit direction back toward the
/// start there, and its parameter.
fn trim(c: &CubicBez, t: f64, len: f64) -> (Point, Vec2, f64) {
    if is_line(c) {
        let u = (c.p3 - c.p0) / len;
        return (c.p0 + u * t, -u, t / len);
    }
    let k = c.inv_arclen(t, ARCLEN_ACC).clamp(0.0, 1.0);
    let d = c.deriv().eval(k).to_vec2();
    let back = if d.hypot() > 1e-9 { -d / d.hypot() } else { start_dir(c).map(|u| -u).unwrap_or_default() };
    (c.eval(k), back, k)
}
