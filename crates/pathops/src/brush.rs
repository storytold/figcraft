//! Brushes: strokes drawn with a shape instead of a band. A stretch brush bends one shape along
//! each subpath; a scatter brush drops copies of a shape along it, spaced by the stroke weight and
//! jittered in size, rotation and distance from the path by a seeded (repeatable) sequence. The
//! shapes are the built-in presets below, drawn in code, or a closed vector layer's outline the
//! brush carries ([`normalized`] into brush units). A width profile (pen pressure) scales the
//! brush along the path. The result may overlap itself; fill it with the non-zero rule.

use crate::width::{Polyline, polylines};
use figcraft_doc::{Brush, StrokeCap, StrokeJoin, StrokeProps, StrokeRun, VectorNetwork};
use figcraft_geom::kurbo::{self, Affine, BezPath, PathEl, Point, Shape as _, Vec2};
use figcraft_geom::measure::{SubpathEnds, polylines_with_ends};

/// What a preset does with its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushKind {
    Stretch,
    Scatter,
}

/// A built-in brush: id (saved in files), label, kind.
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: BrushKind,
}

/// The built-in brushes, stretch first.
pub const PRESETS: &[Preset] = &[
    Preset { id: "taper", label: "Taper", kind: BrushKind::Stretch },
    Preset { id: "ink", label: "Ink", kind: BrushKind::Stretch },
    Preset { id: "ribbon", label: "Ribbon", kind: BrushKind::Stretch },
    Preset { id: "bristle", label: "Bristle", kind: BrushKind::Stretch },
    Preset { id: "dots", label: "Dots", kind: BrushKind::Scatter },
    Preset { id: "stars", label: "Stars", kind: BrushKind::Scatter },
    Preset { id: "confetti", label: "Confetti", kind: BrushKind::Scatter },
    Preset { id: "leaves", label: "Leaves", kind: BrushKind::Scatter },
];

/// The most copies a scatter brush makes along a whole path; denser spacing spreads them out.
pub const MAX_COPIES: usize = 5_000;
/// Along-path steps of a stretched shape, per subpath.
const STRETCH_STEPS: usize = 512;
/// Path elements a stretch brush draws over the whole path, caps and joins included: each subpath
/// gets an even share, so a detailed shape or many subpaths get fewer steps along it each (and the
/// shape's silhouette when even one step is too many).
pub const MAX_STRETCH_POINTS: usize = 131_072;
/// The smallest share of [`MAX_STRETCH_POINTS`] a subpath is drawn with (room for a silhouette
/// with some width along it); a path with more subpaths than that allows draws as a plain stroke.
pub const MIN_STRETCH_SHARE: usize = 16;

/// The most path elements a brush made from a vector layer may have (more draw as no brush).
pub const MAX_CUSTOM_ELEMENTS: usize = 1_024;
/// The longest saved outline of a brush made from a vector layer, in bytes of path data.
const MAX_CUSTOM_PATH: usize = 256 * 1024;
/// The most shape elements a scatter brush draws along a whole path (fewer copies of a detailed
/// shape).
const MAX_SCATTER_ELEMENTS: usize = 200_000;

/// The built-in brush `id`.
pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// What `brush` draws: its kind and its shape in brush units (see [`shape`]), a built-in one or
/// the one it carries. `None` for an unknown preset or a carried shape that is no brush shape.
pub fn unit(brush: &Brush) -> Option<(BrushKind, BezPath)> {
    match &brush.custom {
        Some(c) => {
            let kind = if c.scatter { BrushKind::Scatter } else { BrushKind::Stretch };
            if c.path.len() > MAX_CUSTOM_PATH {
                return None;
            }
            // Fitted again: a shape from a file or a script draws within the brush's reach too.
            Some((kind, normalized(&BezPath::from_svg(&c.path).ok()?, kind)?))
        }
        None => preset(&brush.preset).and_then(|p| Some((p.kind, shape(p.id)?))),
    }
}

/// `path`, a closed outline, fitted to brush units: a stretch shape to x 0..1 along the path and
/// y -0.5..0.5 across it (one stroke weight), a scatter shape centred on the origin within a
/// circle one unit across. `None` when it isn't closed, has no area or more than
/// [`MAX_CUSTOM_ELEMENTS`] elements.
pub fn normalized(path: &BezPath, kind: BrushKind) -> Option<BezPath> {
    let els = path.elements();
    if els.is_empty() || els.len() > MAX_CUSTOM_ELEMENTS {
        return None;
    }
    // Every subpath closed: each move comes after a close (or first), and the path ends closed.
    let closed = els.windows(2).all(|w| !matches!(w[1], PathEl::MoveTo(_)) || matches!(w[0], PathEl::ClosePath))
        && matches!(els.last(), Some(PathEl::ClosePath));
    let b = path.bounding_box();
    if !closed || !b.is_finite() || b.width() <= 1e-9 || b.height() <= 1e-9 {
        return None;
    }
    // Filled by the non-zero rule: contours wound opposite ways can cancel in the signed area while
    // both are filled, so a path whose signed area comes to nothing is measured by its silhouette.
    let least = 1e-9 * b.area();
    let filled = || crate::normalize_with_rule(path, false).is_ok_and(|s| figcraft_geom::split_subpaths(&s).iter().any(|c| c.area().abs() >= least));
    if path.area().abs() < least && !filled() {
        return None;
    }
    let xf = match kind {
        BrushKind::Stretch => Affine::scale_non_uniform(1.0 / b.width(), 1.0 / b.height()) * Affine::translate((-b.x0, -b.center().y)),
        BrushKind::Scatter => {
            let c = b.center();
            let mut r: f64 = 0.0;
            kurbo::flatten(path.iter(), 1e-3 * b.width().max(b.height()), |el| {
                if let PathEl::MoveTo(q) | PathEl::LineTo(q) = el {
                    r = r.max((q - c).hypot());
                }
            });
            Affine::scale(0.5 / r.max(1e-12)) * Affine::translate(-c.to_vec2())
        }
    };
    Some(xf * path)
}

/// A preset's shape: stretch shapes span x 0..1 along the path and y -0.5..0.5 across it (one
/// stroke weight); scatter shapes are about one unit wide, centred on the origin, pointing along x.
fn shape(id: &str) -> Option<BezPath> {
    let mut p = BezPath::new();
    match id {
        "taper" => {
            p.move_to((0.0, 0.0));
            p.curve_to((0.3, -0.5), (0.7, -0.5), (1.0, 0.0));
            p.curve_to((0.7, 0.5), (0.3, 0.5), (0.0, 0.0));
            p.close_path();
        }
        // A blunt start, uneven edges and a long tail.
        "ink" => band(&mut p, |x| {
            let w = (x / 0.04).min(1.0) * ((1.0 - x) / 0.3).min(1.0);
            (-0.5 * w + 0.04 * (9.0 * std::f64::consts::PI * x).sin() * w, 0.45 * w + 0.04 * (13.0 * std::f64::consts::PI * x + 1.0).sin() * w)
        }),
        // Edges that cross three times: a twisting ribbon.
        "ribbon" => band(&mut p, |x| {
            let c = 0.5 * (3.0 * std::f64::consts::PI * x).cos();
            (-c, c)
        }),
        // Four thin strands with ragged ends.
        "bristle" => {
            for k in 0..4 {
                let (k, y) = (f64::from(k), -0.375 + 0.25 * f64::from(k));
                let (x0, x1) = (0.03 * k, 1.0 - 0.04 * (3.0 - k));
                let mut s = BezPath::new();
                band(&mut s, |x| {
                    let u = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
                    let h = 0.09 * (std::f64::consts::PI * u).sin().max(0.0).sqrt();
                    (y - h, y + h)
                });
                p.extend(s);
            }
        }
        "dots" => p.extend(kurbo::Shape::path_elements(&kurbo::Circle::new((0.0, 0.0), 0.5), 0.01)),
        "stars" => {
            let pts = figcraft_geom::star_points(1.0, 1.0, 5, 0.4);
            for (i, q) in pts.iter().enumerate() {
                let q = Point::new(q.x - 0.5, q.y - 0.5);
                if i == 0 { p.move_to(q) } else { p.line_to(q) }
            }
            p.close_path();
        }
        "confetti" => p.extend(kurbo::Shape::path_elements(&kurbo::Rect::new(-0.3, -0.3, 0.3, 0.3), 0.01)),
        "leaves" => {
            p.move_to((-0.5, 0.0));
            p.curve_to((-0.2, -0.3), (0.2, -0.3), (0.5, 0.0));
            p.curve_to((0.2, 0.3), (-0.2, 0.3), (-0.5, 0.0));
            p.close_path();
        }
        _ => return None,
    }
    Some(p)
}

/// A closed band from x 0 to 1 between edges `f(x) = (top, bottom)`.
fn band(p: &mut BezPath, f: impl Fn(f64) -> (f64, f64)) {
    const N: usize = 64;
    let xs = (0..=N).map(|i| i as f64 / N as f64);
    for (i, x) in xs.clone().enumerate() {
        let q = (x, f(x).0);
        if i == 0 { p.move_to(q) } else { p.line_to(q) }
    }
    for x in xs.rev() {
        p.line_to((x, f(x).1));
    }
    p.close_path();
}

/// A repeatable pseudo-random number in 0..1 for copy `i`, channel `k` (splitmix64).
pub(crate) fn rand(seed: u32, i: u64, k: u64) -> f64 {
    let mut z = u64::from(seed) ^ i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ k.wrapping_mul(0xD1B5_4A32_D192_ED03);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// The stroke of `path` drawn with `brush` at `width` (the profile, if any, scales it along each
/// subpath). `None` for an unknown preset or a path too long to measure.
pub fn outline(path: &BezPath, width: f64, props: &StrokeProps, brush: &Brush) -> Option<BezPath> {
    outline_marked(path, width, props, brush, None)
}

/// [`outline`] with the caps and joins of the points `marks` holds: a stretch brush draws a
/// point's join where it bends there and a point's cap where an open subpath starts or ends on
/// it; a scatter brush, which has no edges to join, draws the caps only, each a whole disc or
/// square centred on the end.
pub(crate) fn outline_marked(path: &BezPath, width: f64, props: &StrokeProps, brush: &Brush, marks: Option<&Marks>) -> Option<BezPath> {
    let (kind, mut unit) = unit(brush)?;
    // Reversed, a stretch shape is turned end for end (half a turn about its middle), so it runs
    // from the path's end; scatter copies turn one by one as they are laid.
    if brush.reversed && kind == BrushKind::Stretch {
        unit.apply_affine(Affine::new([-1.0, 0.0, 0.0, -1.0, 1.0, 0.0]));
    }
    // Each line's own caps and joins (none when `marks` doesn't describe this path).
    let (lines, marked) = match marks {
        Some(m) => {
            let (tracked, subpaths) = polylines_with_ends(path)?;
            let marked = m.on(&tracked, subpaths);
            (tracked.into_iter().map(|(line, _)| line).collect(), marked)
        }
        None => (polylines(path)?, Vec::new()),
    };
    // Sanitized once: at most 64 points, so each sample's symmetry scan stays cheap.
    let profile = props.profile().map(|pr| pr.sanitized());
    let scale = |t: f64| width * profile.as_ref().map_or(1.0, |pr| pr.scale_at(t));
    let mut out = BezPath::new();
    match kind {
        BrushKind::Stretch => {
            // Each line gets an even share of the budget: half for the bent outline (an element
            // per outline point and subpath, plus `steps` per unit the outline travels along x),
            // the rest for its caps and joins.
            // A path with more lines than the budget has shares for draws as a plain stroke.
            let share = MAX_STRETCH_POINTS / lines.len().max(1);
            if share < MIN_STRETCH_SHARE {
                return None;
            }
            let room = share / 2;
            let flat = coarse(&unit, &flattened(&unit), room);
            let used = flat.len() + flat.iter().filter(|f| f.0).count();
            let travel: f64 = flat.windows(2).map(|w| (w[1].1.x - w[0].1.x).abs()).sum();
            let steps = (room.saturating_sub(used) as f64 / travel.max(1e-9)).floor().clamp(1.0, STRETCH_STEPS as f64) as usize;
            for (k, line) in lines.iter().enumerate() {
                let limit = out.elements().len() + share;
                stretch(&mut out, &flat, line, steps, &scale);
                if let Some(lm) = marked.get(k) {
                    // Caps first: where the share runs out, the last joins are the ones left out.
                    let mut extra = BezPath::new();
                    for (at_end, cap) in [(false, lm.caps[0]), (true, lm.caps[1])] {
                        let x = if at_end { 1.0 - EDGE } else { EDGE };
                        end_cap(&mut extra, line, cap, at_end, &section(&unit, x), false, &scale);
                    }
                    let left = limit.saturating_sub(out.elements().len());
                    stretch_joins(&mut extra, &unit, line, lm, props.miter_limit.clamp(1.0, 100.0), &scale, left);
                    append_within(&mut out, &extra, limit);
                }
            }
        }
        BrushKind::Scatter => {
            // A stroke too short for a single copy draws as a plain stroke.
            if !scatter(&mut out, &unit, &lines, width, brush, &scale) {
                return None;
            }
            // Copies are about one weight across: the cap's whole shape as wide, centred on the
            // end (there is no band to end), wound as the copies are.
            let across = [(-0.5, 0.5, unit.winding(Point::ZERO))];
            for (line, lm) in lines.iter().zip(&marked) {
                for (at_end, cap) in [(false, lm.caps[0]), (true, lm.caps[1])] {
                    end_cap(&mut out, line, cap, at_end, &across, true, &scale);
                }
            }
        }
    }
    Some(out)
}

/// How far in from a stretch shape's ends its width there is measured (its outline closes on the
/// very ends).
const EDGE: f64 = 1e-4;
/// The thinnest piece (in stroke units) a cap or join is drawn for.
const THINNEST: f64 = 1e-6;

/// The caps and joins of a vector network's points, followed along the runs its stroke path is
/// made of ([`VectorNetwork::stroke_path_runs`]), so each applies to its own point only, however
/// many other points share its place.
pub(crate) struct Marks {
    runs: Vec<StrokeRun>,
    /// Per point of the (rounded) network: its cap, and its join where it has two segments (where
    /// the stroke can bend).
    points: Vec<(Option<StrokeCap>, Option<StrokeJoin>)>,
    caps: bool,
}

/// One stroke path line's own caps and joins: at its start and end (open lines), at its bends
/// (polyline point index), and where a closed line comes back to its start.
#[derive(Default)]
pub(crate) struct LineMarks {
    caps: [Option<StrokeCap>; 2],
    joins: Vec<(usize, StrokeJoin)>,
    seam: Option<StrokeJoin>,
}

impl Marks {
    /// `None` when no point of `net` has a cap or join of its own.
    pub(crate) fn new(net: &VectorNetwork) -> Option<Marks> {
        if !net.vertices.iter().any(|v| v.cap.is_some() || v.join.is_some()) {
            return None;
        }
        // The network the stroke path is drawn from: rounded points drawn in.
        let mut drawn = std::borrow::Cow::Borrowed(net);
        for _ in 0..4 {
            match drawn.rounded() {
                Some(r) => drawn = std::borrow::Cow::Owned(r),
                None => break,
            }
        }
        let mut degrees = vec![0usize; drawn.vertices.len()];
        for s in &drawn.segments {
            for v in [s.a, s.b] {
                if let Some(d) = degrees.get_mut(v) {
                    *d += 1;
                }
            }
        }
        let points = drawn.vertices.iter().zip(&degrees).map(|(x, d)| (x.cap, x.join.filter(|_| *d == 2))).collect();
        let caps = drawn.vertices.iter().any(|v| v.cap.is_some());
        Some(Marks { runs: drawn.stroke_path_runs(), points, caps })
    }

    fn cap(&self, v: usize) -> Option<StrokeCap> {
        self.points.get(v).and_then(|x| x.0)
    }

    fn join(&self, v: usize) -> Option<StrokeJoin> {
        self.points.get(v).and_then(|x| x.1)
    }

    /// The caps and joins of each of `lines` (the stroke path's polylines, with where their
    /// elements end, out of `subpaths` subpaths), or none at all when they are not this network's
    /// stroke path.
    pub(crate) fn on(&self, lines: &[(Polyline, SubpathEnds)], subpaths: usize) -> Vec<LineMarks> {
        if subpaths != self.runs.len() {
            return Vec::new();
        }
        lines.iter().map(|(line, ends)| self.runs.get(ends.subpath).map(|run| self.line(line, ends, run)).unwrap_or_default()).collect()
    }

    /// The caps and joins of `run` on its polyline `line`: each segment of the run is one element
    /// of its subpath, so the point it ends on is the polyline point that element ends on.
    fn line(&self, line: &Polyline, ends: &SubpathEnds, run: &StrokeRun) -> LineMarks {
        let mut lm = LineMarks::default();
        // One element per segment, and a closing one for a closed run; otherwise the run is not
        // this subpath.
        let segments = run.points.len().saturating_sub(1);
        if ends.ends.len() != segments + usize::from(run.closed) {
            return lm;
        }
        let last = line.points.len().saturating_sub(1);
        for (&v, &i) in run.points.iter().skip(1).zip(&ends.ends) {
            // Points on no bend: the start or end of the line (a segment with no length before
            // or after it), or one already joined (a point with no length to the next).
            if i == 0 || i >= last || lm.joins.last().is_some_and(|(j, _)| *j == i) {
                continue;
            }
            if let Some(j) = self.join(v) {
                lm.joins.push((i, j));
            }
        }
        if line.closed {
            lm.seam = self.join(run.start);
        } else {
            lm.caps = [self.cap(run.start), self.cap(run.end)];
        }
        lm
    }

    /// Arrowheads at the ends of the open runs: a point's own arrow cap, and (`layer`) the
    /// layer's at the stroke's first start and last end where the point has no cap of its own.
    /// `None` when no point has a cap (the layer's arrowheads are drawn as without point styles).
    pub(crate) fn arrowheads(&self, weight: f64, props: &StrokeProps, layer: bool) -> Option<BezPath> {
        if !self.caps {
            return None;
        }
        let open: Vec<&StrokeRun> = self.runs.iter().filter(|r| !r.closed).collect();
        let last = open.len().saturating_sub(1);
        let mut out = BezPath::new();
        for (k, run) in open.iter().enumerate() {
            let ends = [(false, run.start, layer && k == 0, props.cap_start), (true, run.end, layer && k == last, props.cap_end)];
            for (at_end, v, outer, own) in ends {
                let cap = self.cap(v).unwrap_or(if outer { own } else { StrokeCap::None });
                if cap.is_arrow()
                    && let Some(head) = crate::arrowhead(&run.path, cap, weight, at_end)
                {
                    out.extend(head.elements().iter().copied());
                }
            }
        }
        Some(out)
    }
}

/// Where `unit` crosses the line at `x`: its pieces across, (top, bottom, winding inside), paired
/// even-odd.
fn section(unit: &BezPath, x: f64) -> Vec<(f64, f64, i32)> {
    let mut ys = Vec::new();
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    let mut cross = |a: Point, b: Point| {
        if (a.x <= x) != (b.x <= x) {
            ys.push(a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x));
        }
    };
    kurbo::flatten(unit.iter(), 0.002, |el| match el {
        PathEl::MoveTo(q) => (start, last) = (q, q),
        PathEl::LineTo(q) => {
            cross(last, q);
            last = q;
        }
        PathEl::ClosePath => {
            cross(last, start);
            last = start;
        }
        _ => {}
    });
    ys.sort_by(f64::total_cmp);
    ys.chunks_exact(2)
        .filter(|c| c[1] - c[0] > THINNEST)
        .map(|c| (c[0], c[1], unit.winding(Point::new(x, (c[0] + c[1]) / 2.0))))
        .filter(|s| s.2 != 0)
        .collect()
}

/// Adds the contour `pts` to `out`, wound as `winding` (checked at `inside`, a point inside it),
/// so non-zero filling unites it with the brush around it.
fn push_wound(out: &mut BezPath, mut pts: Vec<Point>, inside: Point, winding: i32) {
    let mut c = BezPath::new();
    crate::width::push_contour(&mut c, pts.iter().copied());
    let w = c.winding(inside);
    if w != 0 && w.signum() != winding.signum() {
        pts.reverse();
        c = BezPath::new();
        crate::width::push_contour(&mut c, pts);
    }
    out.extend(c);
}

/// The joins of the points where the stretched brush along `line` bends (`lm`), each drawn by
/// [`corner`] on the brush's cross-section there. Where a closed line comes back to its start the
/// brush ends and starts again: that corner joins both its end's and its start's cross-sections.
/// Joins stop once `out` holds `limit` elements.
fn stretch_joins(out: &mut BezPath, unit: &BezPath, line: &Polyline, lm: &LineMarks, miter_limit: f64, scale: &dyn Fn(f64) -> f64, limit: usize) {
    let len = line.length();
    if len <= 1e-9 {
        return;
    }
    for &(i, join) in &lm.joins {
        if out.elements().len() >= limit {
            return;
        }
        let (Some(&a), Some(&p), Some(&b), Some(&at)) =
            (i.checked_sub(1).and_then(|j| line.points.get(j)), line.points.get(i), line.points.get(i + 1), line.lengths.get(i))
        else {
            continue;
        };
        let t = at / len;
        corner(out, [a, p, b], join, miter_limit, &section(unit, t), scale(t));
    }
    let n = line.points.len();
    if let Some(join) = lm.seam.filter(|_| line.closed && out.elements().len() < limit)
        && let (Some(&a), Some(&p), Some(&b)) = (n.checked_sub(2).and_then(|j| line.points.get(j)), line.points.first(), line.points.get(1))
    {
        // Both ends' pieces, wound alike: they overlap each other, and only touch the brush.
        let mut pieces = Vec::new();
        for (x, t) in [(1.0 - EDGE, 1.0), (EDGE, 0.0)] {
            let s = scale(t);
            pieces.extend(section(unit, x).into_iter().map(|(y0, y1, _)| (y0 * s, y1 * s, 1)));
        }
        corner(out, [a, p, b], join, miter_limit, &pieces, 1.0);
    }
}

/// The join at `p` between the lines from `a` and to `b`: on the outside of the bend, each of
/// `pieces` (the brush's cross-section there, in stroke units with their winding, scaled by `s`)
/// is joined round, mitred or bevelled (the inside overlaps already).
fn corner(out: &mut BezPath, [a, p, b]: [Point; 3], join: StrokeJoin, miter_limit: f64, pieces: &[(f64, f64, i32)], s: f64) {
    let (d1, d2) = (p - a, b - p);
    if d1.hypot() < 1e-12 || d2.hypot() < 1e-12 {
        return;
    }
    let (d1, d2) = (d1.normalize(), d2.normalize());
    let (cross, dot) = (d1.cross(d2), d1.dot(d2));
    if cross.abs() < 1e-9 && dot > 0.0 {
        return;
    }
    let (n1, n2) = (d1.turn_90(), d2.turn_90());
    // The outer side (+1 along the normals), turned through by `sweep`; a path that doubles
    // back has both sides outside.
    let sides: &[(f64, f64)] =
        if cross.abs() < 1e-9 { &[(1.0, -std::f64::consts::PI), (-1.0, std::f64::consts::PI)] } else { &[(-cross.signum(), cross.atan2(dot))] };
    for &(sigma, sweep) in sides {
        let half = (sweep / 2.0).cos();
        let mitred = join == StrokeJoin::Miter && half > 1e-6 && 1.0 / half <= miter_limit;
        // How far out along the bend's middle the join reaches, in radii.
        let reach = match join {
            StrokeJoin::Round => 1.0,
            _ if mitred => 1.0 / half,
            _ => half,
        };
        if reach < 1e-6 {
            continue;
        }
        let (s1, s2) = (n1 * sigma, n2 * sigma);
        let mid = Vec2::from_angle(s1.atan2() + sweep / 2.0);
        let rim = |pts: &mut Vec<Point>, r: f64| {
            pts.push(p + s1 * r);
            match join {
                StrokeJoin::Round => crate::width::arc(pts, p, s1, sweep, r, r),
                _ if mitred => pts.push(p + mid * (r / half)),
                _ => {}
            }
            pts.push(p + s2 * r);
        };
        for &(y0, y1, winding) in pieces {
            let (u0, u1) = (y0 * sigma, y1 * sigma);
            let (r_in, r_out) = (u0.min(u1).max(0.0) * s, u0.max(u1) * s);
            if r_out - r_in <= THINNEST * s.max(1.0) {
                continue;
            }
            let mut pts = Vec::new();
            rim(&mut pts, r_out);
            if r_in > 0.0 {
                let mut inner = Vec::new();
                rim(&mut inner, r_in);
                pts.extend(inner.into_iter().rev());
            } else {
                pts.push(p);
            }
            push_wound(out, pts, p + mid * ((r_in + r_out) / 2.0 * reach), winding);
        }
    }
}

/// A point's `cap` where an open `line` starts (or ends, `at_end`), on each piece of the brush's
/// cross-section there (`across`, in stroke units with their winding): a round or square end past
/// the line's end, as wide as the piece. `whole` draws the cap's whole shape centred on the end
/// instead (a disc or a square), for brushes with no band to end.
fn end_cap(
    out: &mut BezPath,
    line: &Polyline,
    cap: Option<StrokeCap>,
    at_end: bool,
    across: &[(f64, f64, i32)],
    whole: bool,
    scale: &dyn Fn(f64) -> f64,
) {
    if line.closed {
        return;
    }
    let n = line.points.len();
    let (end, next) = if at_end { (n.checked_sub(1), n.checked_sub(2)) } else { (Some(0), Some(1)) };
    let (Some(&p), Some(&q)) = (end.and_then(|i| line.points.get(i)), next.and_then(|i| line.points.get(i))) else { return };
    let Some(cap) = cap.map(StrokeCap::shape).filter(|c| *c != StrokeCap::None) else { return };
    let dir = p - q;
    if dir.hypot() < 1e-12 {
        return;
    }
    let dir = dir.normalize();
    // Across the end, measured along `dir.turn_90()`: the path's normal at the end, against it
    // at the start.
    let (side, sign) = (dir.turn_90(), if at_end { 1.0 } else { -1.0 });
    let s = scale(if at_end { 1.0 } else { 0.0 });
    for &(y0, y1, winding) in across {
        let (a, b) = ((y0 * sign).min(y1 * sign) * s, (y0 * sign).max(y1 * sign) * s);
        let r = (b - a) / 2.0;
        if r <= THINNEST * s.max(1.0) {
            continue;
        }
        let m = p + side * ((a + b) / 2.0);
        let mut pts = vec![p + side * b];
        for back in if whole { [false, true].as_slice() } else { [false].as_slice() } {
            // The outer half, past the end, then (whole) the inner half, back over it.
            let (side, dir) = if *back { (-side, -dir) } else { (side, dir) };
            match cap {
                StrokeCap::Square => pts.extend([m + side * r + dir * r, m - side * r + dir * r]),
                _ => crate::width::arc(&mut pts, m, side, -std::f64::consts::PI, r, r),
            }
            if !*back {
                pts.push(p + side * a);
            }
        }
        let inside = if whole { m } else { m + dir * (r / 2.0) };
        push_wound(out, pts, inside, winding);
    }
}

/// `unit` as straight edges: each point, starting a subpath (`true`) or continuing it, with every
/// subpath closed back to its start.
fn flattened(unit: &BezPath) -> Vec<(bool, Point)> {
    let mut out = Vec::new();
    let mut start = Point::ZERO;
    kurbo::flatten(unit.iter(), 0.002, |el| match el {
        PathEl::MoveTo(q) => {
            start = q;
            out.push((true, q));
        }
        PathEl::LineTo(q) => out.push((false, q)),
        // The closing edge bends with the path too (a polygon's last side is often only implied).
        PathEl::ClosePath => out.push((false, start)),
        _ => {}
    });
    out
}

/// The most columns a shape's silhouette ([`coarse`]) is measured in.
const SILHOUETTE_COLUMNS: usize = 256;

/// `flat` ([`flattened`] `unit`) within `room` (at least 8) elements once stretched a single step
/// along x (a point each and a close per subpath): as it is when it fits, else the shape's
/// silhouette (a full-width band where it has none), so what it covers stays covered. The
/// silhouette is measured over each of a few columns' whole width, not at one place in it, and
/// drawn through the columns' edges at the wider extent of the two columns there: between two
/// edges the band then covers all its column holds, a narrow spike included.
fn coarse(unit: &BezPath, flat: &[(bool, Point)], room: usize) -> Vec<(bool, Point)> {
    let cost = flat.len() + flat.iter().filter(|p| p.0).count();
    if cost <= room {
        return flat.to_vec();
    }
    // A point per column edge on each side (at most one more than the columns), closing back to the
    // start.
    let columns = (room.saturating_sub(6) / 2).clamp(1, SILHOUETTE_COLUMNS);
    let n = columns as f64;
    // Each column's extent across: every edge's part within the column, at its two ends.
    let mut span = vec![(f64::INFINITY, f64::NEG_INFINITY); columns];
    for w in flat.windows(2) {
        let ((_, a), (starts, b)) = (w[0], w[1]);
        let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
        if starts || hi < 0.0 || lo > 1.0 {
            continue;
        }
        let first = (lo * n).floor().clamp(0.0, n - 1.0) as usize;
        let last = (hi * n).floor().clamp(0.0, n - 1.0) as usize;
        for (c, s) in span.iter_mut().enumerate().take(last + 1).skip(first) {
            let (x0, x1) = ((c as f64 / n).max(lo), ((c + 1) as f64 / n).min(hi));
            let y = |x: f64| a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x);
            let (ya, yb) = if (b.x - a.x).abs() < 1e-12 { (a.y, b.y) } else { (y(x0), y(x1)) };
            *s = (s.0.min(ya).min(yb), s.1.max(ya).max(yb));
        }
    }
    let covered = |c: usize| span.get(c).copied().filter(|s| s.0 <= s.1);
    let mut tops = Vec::new();
    for k in 0..=columns {
        let sides = [k.checked_sub(1).and_then(covered), covered(k)];
        let (t, b) = sides.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |acc, s| (acc.0.min(s.0), acc.1.max(s.1)));
        if t <= b {
            tops.push((k as f64 / n, t, b));
        }
    }
    // Wound as the shape is where it is first found across.
    let winding = (0..columns).find_map(|c| section(unit, (c as f64 + 0.5) / n).first().map(|p| p.2)).unwrap_or(1);
    if tops.is_empty() {
        tops.push((0.5, -0.5, 0.5));
    }
    let (first, last) = (tops[0], tops[tops.len() - 1]);
    let head = (first.0 > 0.0).then_some((0.0, first.1, first.2));
    let tail = (last.0 < 1.0).then_some((1.0, last.1, last.2));
    let ends: Vec<(f64, f64, f64)> = head.into_iter().chain(tops).chain(tail).collect();
    let mut pts: Vec<Point> = ends.iter().map(|&(x, t, _)| Point::new(x, t)).collect();
    pts.extend(ends.iter().rev().map(|&(x, _, b)| Point::new(x, b)));
    // Wound as the shape is, so it unites with the caps and joins drawn on its sections.
    let mut c = BezPath::new();
    crate::width::push_contour(&mut c, pts.iter().copied());
    // Tested between its first two points (at least two: the band always spans some width).
    let (e0, e1) = (ends[0], ends.get(1).copied().unwrap_or(ends[0]));
    let inside = Point::new((e0.0 + e1.0) / 2.0, (e0.1 + e0.2 + e1.1 + e1.2) / 4.0);
    if c.winding(inside).signum() != winding.signum() {
        pts.reverse();
    }
    let start = pts[0];
    pts.push(start);
    pts.into_iter().enumerate().map(|(i, p)| (i == 0, p)).collect()
}

/// Appends whole subpaths of `extra` to `out`, in order, while `out` stays within `limit` elements.
fn append_within(out: &mut BezPath, extra: &BezPath, limit: usize) {
    for sub in extra.elements().chunk_by(|_, b| !matches!(b, PathEl::MoveTo(_))) {
        if out.elements().len() + sub.len() > limit {
            break;
        }
        out.extend(sub.iter().copied());
    }
}

/// The outline `flat` ([`flattened`]) bent along `line` in at most `steps` steps along it per unit
/// of x: x by length, y across at the scaled width.
fn stretch(out: &mut BezPath, flat: &[(bool, Point)], line: &Polyline, steps: usize, scale: &dyn Fn(f64) -> f64) {
    let map = |q: Point| line.at(q.x).map(|(p, n)| p + n * (q.y * scale(q.x)));
    let mut last = Point::ZERO;
    for (k, &(first, q)) in flat.iter().enumerate() {
        if first {
            if k > 0 {
                out.close_path();
            }
            if let Some(m) = map(q) {
                out.move_to(m);
            }
        } else {
            // Short steps along x so the shape bends with the path.
            let n = (((q.x - last.x).abs() * steps as f64).ceil() as usize).clamp(1, steps);
            for i in 1..=n {
                if let Some(m) = map(last.lerp(q, i as f64 / n as f64)) {
                    out.line_to(m);
                }
            }
        }
        last = q;
    }
    if !flat.is_empty() {
        out.close_path();
    }
}

/// Copies of `unit` along `lines`, `brush.spacing` weights apart, jittered, and whether any was
/// laid. Each line starts its own copies half a spacing in, while all of them fit the budget of
/// copies. Otherwise (too many copies, or no line long enough for one) they run along the whole
/// stroke, one line after the other, spaced out as far as the budget needs, so it holds however
/// many lines the path has. Reversed, they are laid from the last line's end back to the first
/// line's start, each pointing back along the path.
fn scatter(out: &mut BezPath, unit: &BezPath, lines: &[Polyline], width: f64, brush: &Brush, scale: &dyn Fn(f64) -> f64) -> bool {
    let total: f64 = lines.iter().map(Polyline::length).sum();
    let b = brush.sanitized();
    let copies = MAX_COPIES.min(MAX_SCATTER_ELEMENTS / unit.elements().len().max(1)).max(1);
    let spacing = (b.spacing * width).max(1e-3);
    // How many copies each line laid on its own would take.
    let own = |len: f64| if len > spacing / 2.0 { ((len - spacing / 2.0) / spacing).floor() + 1.0 } else { 0.0 };
    let wanted: f64 = lines.iter().map(|l| own(l.length())).sum();
    let each_line = wanted >= 1.0 && wanted <= copies as f64;
    let step = if each_line { spacing } else { spacing.max(total / copies as f64) };
    // The copy's number along the whole stroke (also what its jitter is drawn from).
    let mut i = 0u64;
    // How far along the whole stroke the line being laid starts.
    let mut start = 0.0;
    // Reversed: lines from the last, each read from its end, where the path's left is its other side.
    let (sign, ordered): (f64, Vec<&Polyline>) = if b.reversed { (-1.0, lines.iter().rev().collect()) } else { (1.0, lines.iter().collect()) };
    for line in ordered {
        let len = line.length();
        let mut s = if each_line { step / 2.0 } else { step / 2.0 + i as f64 * step - start };
        start += len;
        while s < len && i < copies as u64 {
            let t = 0.5 + sign * (s / len - 0.5);
            if let Some((p, n)) = line.at(t) {
                let n = n * sign;
                let r = |k| rand(b.seed, i, k) * 2.0 - 1.0;
                let size = scale(t) * (1.0 + b.size_jitter * r(0)).max(0.05);
                let dir = Vec2::new(n.y, -n.x);
                let angle = dir.atan2() + b.rotation_jitter * std::f64::consts::PI * r(1);
                let at = p + n * (b.scatter * width * r(2));
                let xf = Affine::translate(at.to_vec2()) * Affine::rotate(angle) * Affine::scale(size);
                out.extend(unit.iter().map(|el| xf * el));
            }
            i += 1;
            s += step;
        }
    }
    i > 0
}
