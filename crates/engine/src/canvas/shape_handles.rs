//! Shape handles: the on-canvas handles that round a selected rectangle's, frame's, polygon's or
//! star's corners and set a star's ratio.
//!
//! - **Radius**: a rectangle or frame has one inside each corner; a polygon or star one inside its
//!   top point. Each sits on the corner's bisector at the centre of the corner's arc (at least
//!   [`INSET_PX`] in, so it can be grabbed at radius 0). Dragging it along the bisector sets the
//!   radius of every corner; with Alt, only that corner of a rectangle or frame (the documentation
//!   is silent on Alt).
//! - **Count**: a polygon's or star's sits on its first point clockwise from the top; dragging it
//!   sets the count from the pointer's angle about the centre, measured clockwise from the top
//!   point: `round(360 / angle)`, clamped to 3 to 60 (measured in Figma's web app, 2026-11-12; a
//!   polygon's maximum wasn't read).
//! - **Ratio**: a star's sits on its first inner point; dragging it towards or away from the
//!   centre sets the inner radius as a share of the outer one.
//! - **FontSize**: a text layer's sits on the middle of its box's bottom edge; dragging it down
//!   makes the text bigger and up smaller, scaling it about its top-left corner as the Scale tool
//!   does (font size, pixel line height and letter spacing together), the font size on whole
//!   pixels.
//!
//! Positions are in page coordinates and work for rotated and flipped layers at any zoom; the
//! handles hide on layers smaller than [`MIN_PX`] on screen (text: [`crate::tools::SMALL_BOX_PX`]).
//! The Move tool's gesture (`tools.rs`) writes the result through `node.set` (`cornerRadius`,
//! `topLeftRadius`…, `innerRadius`, `pointCount`; text: [`scale_text`]), one undo step per drag.

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use figcraft_geom::{Affine, Point, Vec2};
use serde::Serialize;
use serde_json::{Map, Value, json};

/// One shape handle: a corner's radius (corner index: tl, tr, br, bl; 0 for a polygon's or
/// star's top point), a star's ratio, a polygon's or star's point count or a text's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ShapeHandle {
    Radius { corner: usize },
    Ratio,
    Count,
    FontSize,
}

/// Layers smaller than this on screen (either side, in pixels) show no shape handles.
pub const MIN_PX: f64 = 48.0;
/// How far in from its corner a handle sits at least (screen pixels).
pub const INSET_PX: f64 = 10.0;
/// The fewest and most points the Count handle sets (a star's range in the help center).
const COUNT_MIN: f64 = 3.0;
const COUNT_MAX: f64 = 60.0;
/// How near the pointer must be to pick a handle (screen pixels).
const HIT_PX: f64 = 6.0;

/// A corner as its handle sees it (local coordinates): the point, the unit bisector into the
/// shape, the half-angle there, and the largest radius that fits.
struct Corner {
    at: Point,
    into: Vec2,
    half: f64,
    max_r: f64,
}

impl Corner {
    /// Its handle for radius `r` at `inset` local units in at least.
    fn handle(&self, r: f64, inset: f64) -> Point {
        self.at + self.into * (r.clamp(0.0, self.max_r) / self.half.sin()).max(inset)
    }

    /// The radius a handle dragged to local point `q` sets.
    fn radius(&self, q: Point) -> f64 {
        ((q - self.at).dot(self.into) * self.half.sin()).clamp(0.0, self.max_r)
    }
}

/// The corner at `cur` between `prev` and `next` (a polygon's), `None` when degenerate.
fn corner(prev: Point, cur: Point, next: Point) -> Option<Corner> {
    let (v1, v2) = (prev - cur, next - cur);
    let (l1, l2) = (v1.hypot(), v2.hypot());
    if l1 < 1e-9 || l2 < 1e-9 {
        return None;
    }
    let into = v1 / l1 + v2 / l2;
    let half = (v1 / l1).dot(v2 / l2).clamp(-1.0, 1.0).acos() / 2.0;
    (into.hypot() > 1e-9 && half > 1e-6).then(|| Corner { at: cur, into: into.normalize(), half, max_r: l1.min(l2) / 2.0 * half.tan() })
}

/// The corners of `n` that have handles, with their current radii.
fn corners(n: &Node) -> Vec<(Corner, f64)> {
    let (w, h) = (n.width, n.height);
    let r = n.corners.radii;
    match n.kind {
        NodeKind::Polygon { count } => top(&figcraft_geom::polygon_points(w, h, count), r[0]),
        NodeKind::Star { count, inner_ratio } => top(&figcraft_geom::star_points(w, h, count, inner_ratio), r[0]),
        _ if n.kind.has_independent_corners() => {
            let max_r = w.min(h) / 2.0;
            let quarter = std::f64::consts::FRAC_PI_4;
            [(0.0, 0.0, 1.0, 1.0), (w, 0.0, -1.0, 1.0), (w, h, -1.0, -1.0), (0.0, h, 1.0, -1.0)]
                .iter()
                .zip(r)
                .map(|(&(x, y, dx, dy), r)| (Corner { at: Point::new(x, y), into: Vec2::new(dx, dy).normalize(), half: quarter, max_r }, r))
                .collect()
        }
        _ => vec![],
    }
}

/// A polygon's or star's top point (its first) as a corner.
fn top(pts: &[Point], r: f64) -> Vec<(Corner, f64)> {
    match (pts.last(), pts.first(), pts.get(1)) {
        (Some(p), Some(c), Some(n)) => corner(*p, *c, *n).map(|c| (c, r)).into_iter().collect(),
        _ => vec![],
    }
}

/// The node whose handles show: the only selected layer, unlocked, visible and at least
/// [`MIN_PX`] on screen; with its local → page transform and the local inset.
fn target<'a>(doc: &'a Document, sel: &[NodeId], zoom: f64) -> Option<(NodeId, &'a Node, Affine, f64)> {
    let [id] = sel else { return None };
    let n = doc.node(*id)?;
    let t = doc.world_transform(*id);
    let s = t.determinant().abs().sqrt();
    let ok = !n.locked && n.visible && zoom.is_finite() && zoom > 0.0 && s.is_finite() && s > 1e-9;
    (ok && n.width.min(n.height) * s * zoom >= MIN_PX && n.kind.has_corner_radius() && !matches!(n.kind, NodeKind::Vector { .. })).then_some((
        *id,
        n,
        t,
        INSET_PX / (zoom * s),
    ))
}

/// The selected text whose size handle shows (only it, not locked nor in a locked layer, visible, at least
/// [`crate::tools::SMALL_BOX_PX`] tall on screen so a press on a short text still moves it), with
/// its local → page transform.
fn text_target<'a>(doc: &'a Document, sel: &[NodeId], zoom: f64) -> Option<(&'a Node, Affine)> {
    let [id] = sel else { return None };
    let n = doc.node(*id)?;
    let t = doc.world_transform(*id);
    let s = t.determinant().abs().sqrt();
    let ok = !crate::tools::locked_in(doc, *id)
        && n.visible
        && matches!(n.kind, NodeKind::Text(_))
        && zoom.is_finite()
        && zoom > 0.0
        && s.is_finite()
        && s > 1e-9;
    (ok && n.height * s * zoom >= crate::tools::SMALL_BOX_PX).then_some((n, t))
}

/// The sizes a text imported at a high or low zoom, already under 1 or over 5000, can be dragged to.
const IMPORTED_SIZES: (f64, f64) = (0.01, figcraft_doc::MAX_DRAWN_SIZE);

/// Scale text `id` (in the drag's starting document) for its size handle pressed at page point
/// `start` and dragged to `p` at `zoom`: the bottom edge moves with the pointer, the top-left corner
/// stays, and the font size lands on whole pixels, as far as every run stays within 1 to 5000 (each
/// keeps its share of it), or within [`IMPORTED_SIZES`] when a scaled import is outside that already.
/// Below 1 it isn't rounded. Within [`crate::tools::DRAG_SLOP_PX`] of the press along the text's
/// height nothing changes, so an unsteady press or a sideways drag keeps an odd size.
pub fn scale_text(doc: &mut Document, id: NodeId, start: Point, p: Point, zoom: f64) -> crate::Result<()> {
    let Some(n) = doc.node(id) else { return Ok(()) };
    let NodeKind::Text(t) = &n.kind else { return Ok(()) };
    let world = doc.world_transform(id);
    let (a, b) = (world.inverse() * start, world.inverse() * p);
    let dy = b.y - a.y;
    // Only travel along the text's height counts: a sideways drag keeps an odd size too.
    if (world * Point::new(a.x, b.y) - world * a).hypot() * zoom < crate::tools::DRAG_SLOP_PX {
        return Ok(());
    }
    let sizes = || std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)).map(|s| s.font_size);
    let (lo, hi, base) = (sizes().fold(f64::INFINITY, f64::min), sizes().fold(0.0, f64::max), t.style.font_size);
    let size = base * (n.height + dy) / n.height;
    let least = if lo < 1.0 { IMPORTED_SIZES.0.min(lo) } else { 1.0 };
    let most = if hi > 5000.0 { IMPORTED_SIZES.1.max(hi) } else { 5000.0 };
    // The sizes the base can take with every run between those (none when runs are too far apart in
    // size to fit together).
    let whole = |size: f64, round: fn(f64) -> f64| if size < 1.0 { size } else { round(size) };
    let (min, max) = (whole(base * least / lo, f64::ceil), whole(base * most / hi, f64::floor));
    if !(size.is_finite() && lo > 0.0 && base > 0.0 && min <= max) {
        return Ok(());
    }
    let target = whole(size, f64::round).clamp(min, max);
    let before: Vec<f64> = sizes().collect();
    crate::cmd::arrange::scale_node(doc, id, target / base)?;
    // `base * (target / base)` can miss `target` by a rounding error (49 to 1 gives 0.999…): pin
    // what was the base size to `target` and keep every run between the limits.
    if let NodeKind::Text(t) = &mut doc.get_mut(id)?.kind {
        let pin = |st: &mut figcraft_doc::TextStyle, b: f64| st.font_size = if b == base { target } else { st.font_size.clamp(least, most) };
        pin(&mut t.style, base);
        for (r, b) in t.runs.iter_mut().zip(before.into_iter().skip(1)) {
            pin(&mut r.style, b);
        }
    }
    Ok(())
}

/// A star's ratio handle (local) for `ratio`.
fn ratio_point(n: &Node, count: u32, ratio: f64) -> Option<Point> {
    figcraft_geom::star_points(n.width, n.height, count, ratio).get(1).copied()
}

/// The Count handle (local): a polygon's vertex 1 or a star's outer point 1, the first clockwise
/// from the top.
fn count_point(n: &Node) -> Option<Point> {
    match n.kind {
        NodeKind::Polygon { count } => figcraft_geom::polygon_points(n.width, n.height, count).get(1).copied(),
        NodeKind::Star { count, inner_ratio } => figcraft_geom::star_points(n.width, n.height, count, inner_ratio).get(2).copied(),
        _ => None,
    }
}

/// The count a pointer at local point `q` sets: `round(360 / angle)` for its clockwise angle from
/// the top about the centre, on the unit circle the shape's box maps from; finite for any `q`.
fn count_at(n: &Node, q: Point) -> Option<f64> {
    let (rx, ry) = (n.width / 2.0, n.height / 2.0);
    if rx.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) || ry.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let (x, y) = (q.x / rx - 1.0, q.y / ry - 1.0);
    // On the centre there is no direction (atan2 of two zeros would read as 180 degrees): treat it
    // as no angle, the most points.
    if x.hypot(y) < 1e-9 {
        return Some(COUNT_MAX);
    }
    let angle = x.atan2(-y).rem_euclid(std::f64::consts::TAU).to_degrees();
    let count = (360.0 / angle.max(1e-9)).round();
    count.is_finite().then(|| count.clamp(COUNT_MIN, COUNT_MAX))
}

/// The shape handles of the selection at `zoom` (screen pixels per page unit): each handle and
/// where it is (page coordinates).
pub fn handles(doc: &Document, sel: &[NodeId], zoom: f64) -> Vec<(ShapeHandle, [f64; 2])> {
    if let Some((n, t)) = text_target(doc, sel, zoom) {
        let q = t * Point::new(n.width / 2.0, n.height);
        return vec![(ShapeHandle::FontSize, [q.x, q.y])];
    }
    let Some((_, n, t, inset)) = target(doc, sel, zoom) else { return vec![] };
    let pt = |p: Point| {
        let q = t * p;
        [q.x, q.y]
    };
    let mut out: Vec<(ShapeHandle, [f64; 2])> =
        corners(n).iter().enumerate().map(|(i, (c, r))| (ShapeHandle::Radius { corner: i }, pt(c.handle(*r, inset)))).collect();
    if let NodeKind::Star { count, inner_ratio } = n.kind
        && let Some(p) = ratio_point(n, count, inner_ratio)
    {
        out.push((ShapeHandle::Ratio, pt(p)));
    }
    if let Some(p) = count_point(n) {
        out.push((ShapeHandle::Count, pt(p)));
    }
    out
}

/// The shape handle under page point `p` (the nearest), with its layer.
pub fn hit(doc: &Document, sel: &[NodeId], p: Point, zoom: f64) -> Option<(NodeId, ShapeHandle)> {
    let id = *sel.first()?;
    handles(doc, sel, zoom)
        .into_iter()
        .map(|(h, q)| (h, (Point::new(q[0], q[1]) - p).hypot()))
        .filter(|(_, d)| *d <= HIT_PX / zoom)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| (id, h))
}

/// The `node.set` props for handle `h` of layer `id` dragged to page point `p` (`alt`: only that
/// corner of a rectangle or frame).
pub fn drag(doc: &Document, id: NodeId, h: ShapeHandle, p: Point, alt: bool) -> Option<Map<String, Value>> {
    let n = doc.node(id)?;
    let q = doc.world_transform(id).inverse() * p;
    if !(q.x.is_finite() && q.y.is_finite()) {
        return None;
    }
    match h {
        ShapeHandle::Radius { corner } => {
            let r = corners(n).get(corner)?.0.radius(q);
            let key = if alt && n.kind.has_independent_corners() {
                ["topLeftRadius", "topRightRadius", "bottomRightRadius", "bottomLeftRadius"].get(corner).copied()?
            } else {
                "cornerRadius"
            };
            Some(Map::from_iter([(key.to_string(), json!(r))]))
        }
        ShapeHandle::Count => {
            count_point(n)?;
            Some(Map::from_iter([("pointCount".to_string(), json!(count_at(n, q)?))]))
        }
        ShapeHandle::Ratio => {
            let NodeKind::Star { count, .. } = n.kind else { return None };
            // Along the inner point's ray, measured on the unit circle the star's box maps from.
            let (rx, ry) = (n.width / 2.0, n.height / 2.0);
            let dir = ratio_point(n, count, 1.0)?;
            let ray = Vec2::new(dir.x / rx - 1.0, dir.y / ry - 1.0);
            let k = Vec2::new(q.x / rx - 1.0, q.y / ry - 1.0).dot(ray) / ray.hypot2().max(1e-12);
            k.is_finite().then(|| Map::from_iter([("innerRadius".to_string(), json!(k.clamp(0.001, 1.0)))]))
        }
        // A scale, not one property: see `scale_text`.
        ShapeHandle::FontSize => None,
    }
}

/// The live readout while dragging `h` of `id`: the corner's radius, the star's ratio in percent,
/// the point count or the font size.
pub fn value(doc: &Document, id: NodeId, h: ShapeHandle) -> Option<f64> {
    let n = doc.node(id)?;
    let v = match (h, &n.kind) {
        (ShapeHandle::Ratio, NodeKind::Star { inner_ratio, .. }) => inner_ratio * 100.0,
        (ShapeHandle::Count, NodeKind::Polygon { count }) | (ShapeHandle::Count, NodeKind::Star { count, .. }) => f64::from(*count),
        (ShapeHandle::FontSize, NodeKind::Text(t)) => t.style.font_size,
        (ShapeHandle::Radius { corner }, _) => corners(n).into_iter().nth(corner).map(|(c, r)| r.clamp(0.0, c.max_r))?,
        _ => return None,
    };
    Some((v * 10.0).round() / 10.0)
}

/// Where handle `h` of `id` is now at `zoom` (the readout's anchor while dragging).
pub fn handle_at(doc: &Document, id: NodeId, h: ShapeHandle, zoom: f64) -> Option<[f64; 2]> {
    handles(doc, &[id], zoom).into_iter().find(|(x, _)| *x == h).map(|(_, at)| at)
}

/// The readout of a shape handle drag: the handle, its value and where it is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ShapeHint {
    pub handle: ShapeHandle,
    pub value: f64,
    pub at: [f64; 2],
}
