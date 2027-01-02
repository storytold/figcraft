//! Node geometry: local outline paths, and hit testing with Figma's click-target rules.

use crate::color::{ImagePaint, Paint, PaintKind};
use crate::{Document, Node, NodeId, NodeKind, StrokeAlign};
use figcraft_geom::{BezPath, Point, Rect, Shape};

/// The node's outline in its local space (`None` for groups, booleans, text and pages, whose
/// geometry comes from children or glyphs).
pub fn shape_path(n: &Node) -> Option<BezPath> {
    let (w, h) = (n.width, n.height);
    let c = &n.corners;
    Some(match &n.kind {
        NodeKind::Rectangle
        | NodeKind::Frame
        | NodeKind::Component { .. }
        | NodeKind::ComponentSet { .. }
        | NodeKind::Instance { .. }
        | NodeKind::Section { .. } => figcraft_geom::styled_rect(w, h, c.radii, c.smoothing, c.style),
        NodeKind::Slice => figcraft_geom::rounded_rect(w, h, [0.0; 4], 0.0),
        NodeKind::Ellipse { start, sweep, inner } => figcraft_geom::ellipse(w, h, *start, *sweep, *inner),
        NodeKind::Polygon { count } => figcraft_geom::smoothed_polygon(&figcraft_geom::polygon_points(w, h, *count), c.radii[0], c.smoothing),
        NodeKind::Star { count, inner_ratio } => {
            figcraft_geom::smoothed_polygon(&figcraft_geom::star_points(w, h, *count, *inner_ratio), c.radii[0], c.smoothing)
        }
        NodeKind::Line => {
            let mut p = BezPath::new();
            p.move_to((0.0, 0.0));
            p.line_to((w, 0.0));
            p
        }
        NodeKind::Vector { network } => {
            let net = drawn_network(network, c.smoothing);
            let f = net.fill_path();
            if f.elements().is_empty() { net.stroke_path() } else { f }
        }
        NodeKind::Text(_) => figcraft_geom::rounded_rect(w, h, [0.0; 4], 0.0),
        NodeKind::Page { .. } | NodeKind::Group | NodeKind::BooleanOp { .. } => return None,
    })
}

/// The open/closed path strokes follow (vector networks stroke every segment, filled or not).
pub fn stroke_geometry(n: &Node) -> Option<BezPath> {
    match &n.kind {
        NodeKind::Vector { network } => Some(drawn_network(network, n.corners.smoothing).stroke_path()),
        _ => shape_path(n),
    }
}

/// A vector's `network` as the layer draws it: rounded points drawn in with the layer's corner
/// `smoothing` (see [`VectorNetwork::rounded_smoothed`](crate::VectorNetwork::rounded_smoothed)),
/// or the network itself when no point is rounded.
pub fn drawn_network(network: &crate::VectorNetwork, smoothing: f64) -> std::borrow::Cow<'_, crate::VectorNetwork> {
    match network.rounded_smoothed(smoothing) {
        Some(r) => std::borrow::Cow::Owned(r),
        None => std::borrow::Cow::Borrowed(network),
    }
}

/// Whether the shape's path is closed (fills apply).
pub fn is_closed(n: &Node) -> bool {
    match &n.kind {
        NodeKind::Line => false,
        NodeKind::Vector { network } => !network.regions.is_empty(),
        _ => true,
    }
}

/// How much further than `tol` a stroke with nothing filled reaches: a thin line or stroke-only path
/// is hard to land on with the plain tolerance, so it gets a wider band (5 screen px for the usual 2 px tolerance).
const STROKE_REACH: f64 = 2.5;

/// Whether `pt` hits `n` itself; in `outline` mode (nothing filled on the canvas) a shape only where
/// its outline is.
fn hits_node_itself(doc: &Document, id: NodeId, n: &Node, pt: Point, tol: f64, outline: bool, image: ImageCoverage) -> bool {
    let inv = doc.world_transform(id).inverse();
    let lp = inv * pt;
    // Tolerance in local units (approximate under scale).
    let tol_l = tol;
    match &n.kind {
        NodeKind::Group | NodeKind::BooleanOp { .. } | NodeKind::Page { .. } => false,
        NodeKind::Text(_) | NodeKind::Slice => n.local_rect().inflate(tol_l, tol_l).contains(lp),
        NodeKind::Line => {
            // As far as the stroke reaches: a wobble, brush or width profile reaches past its weight.
            let half = (n.stroke.max_weight() / 2.0).max(tol_l * STROKE_REACH);
            lp.x >= -half && lp.x <= n.width + half && lp.y.abs() <= half
        }
        NodeKind::Frame | NodeKind::Component { .. } | NodeKind::ComponentSet { .. } | NodeKind::Instance { .. } | NodeKind::Section { .. } => {
            in_frame_shape(n, lp, tol_l) || (!outline && hits_outer_border(n, lp, tol_l))
        }
        NodeKind::Vector { network }
            if network.has_segment_strokes() || network.regions.iter().any(|r| r.fills.is_some() || r.paint_space.is_some()) =>
        {
            let drawn = drawn_network(network, n.corners.smoothing);
            let net = drawn.as_ref();
            let has_fill = net.has_visible_region(&n.fills);
            let stroked = n.has_visible_stroke();
            let separate = net.regions.iter().any(|r| r.fills.is_some() || r.paint_space.is_some());
            let styled_edges = net.has_segment_strokes();
            let aligned = styled_edges && !outline && n.stroke.align != StrokeAlign::Center && !net.regions.is_empty();
            let fill = (!outline && (aligned || !separate)).then(|| net.fill_path());
            let inside = fill.as_ref().is_some_and(|p| net.fill_path_contains(p, lp));
            if !outline && separate {
                for (i, region) in net.regions.iter().enumerate().rev() {
                    let paints = region.fills.as_deref().unwrap_or(&n.fills);
                    if paints.iter().any(|p| paint_covers(p, n, lp, image)) && net.region_contains(i, lp) {
                        return true;
                    }
                }
            } else if inside && (if has_fill { fills_cover(n, lp, image) } else { !stroked }) {
                // Inherited fills share a winding rule across regions, even when an edge changes colour.
                return true;
            }
            let stroke_only = stroked && !has_fill;
            let tolerance = if stroke_only { tol_l * STROKE_REACH } else { tol_l };
            if styled_edges {
                use figcraft_geom::kurbo::ParamCurveNearest;
                let painted = n.has_inherited_stroke_paint();
                let boundaries = fill
                    .as_ref()
                    .filter(|_| aligned)
                    .map(|p| net.stroke_boundaries(p, &n.stroke, painted, crate::VectorNetwork::MAX_STROKE_CLIP_ELEMENTS));
                return net.segments.iter().enumerate().any(|(i, segment)| {
                    let style = segment.stroke.unwrap_or_default();
                    let visible = style.color.map_or(painted, |c| c.a > 0.0);
                    let weight = style.weight.unwrap_or(n.stroke.weight);
                    // Only the fill boundary is stroked at twice the width and clipped to one side.
                    let boundary = boundaries.as_ref().and_then(|edges| edges.get(i)).copied().unwrap_or(false);
                    let clipped = boundary && inside != (n.stroke.align == StrokeAlign::Inside);
                    let reach = if outline || !visible || weight <= 0.0 || clipped {
                        tolerance
                    } else {
                        (n.stroke.max_weight_at(if boundary { weight * 2.0 } else { weight }) / 2.0).max(tolerance)
                    };
                    net.cubic(i).is_some_and(|c| c.nearest(lp, 0.01).distance_sq <= reach * reach)
                });
            }
            let path = net.stroke_path();
            let reach = (n.stroke.max_weight() / 2.0).max(tolerance);
            path.bounding_box().inflate(reach, reach).contains(lp) && near_path(&path, lp, reach)
        }
        // Outline mode shows no border widths, so there only the outline counts.
        _ => shape_path(n).is_some_and(|path| {
            (!outline && hits_side_strokes(n, &path, lp, tol_l))
                || hits_path(n, &path, lp, tol_l, !outline && is_closed(n) && fills_point(n, &path, lp), image)
        }),
    }
}

/// Whether local point `lp` is in frame `n`'s box, its corners applied: where it shows its layers.
fn in_frame_shape(n: &Node, lp: Point, tol: f64) -> bool {
    n.local_rect().inflate(tol, tol).contains(lp)
        && (n.corners.style.is_round() || shape_path(n).is_some_and(|path| path.contains(lp) || (tol > 0.0 && near_path(&path, lp, tol))))
}

/// Whether `lp` is where clipping frame `n` shows its layers: in its shape, rounded corners cutting
/// them off, so a layer under the cut part of a corner is no click target there.
fn in_clip_shape(n: &Node, lp: Point) -> bool {
    n.local_rect().contains(lp) && shape_path(n).is_none_or(|path| path.winding(lp) != 0)
}

/// Whether `lp` is on the part of frame `n`'s border that lies outside its box, where the renderer
/// paints it: per-side widths are [`hits_side_strokes`]'s, and a single width is the stroke
/// as the renderer's `stroke_area` has it: for a plain box with round or square corners the
/// ring between the box grown by the width (a square corner stays a sharp miter whatever the miter
/// limit) and the box; otherwise the shape outlined with the node's own joins, miter limit and
/// dashes, cut to the outside of the shape. A width profile is read where the pointer is
/// ([`profiled_covers`]); a brush widens the stroke to the widest it gets all along it.
fn hits_outer_border(n: &Node, lp: Point, tol: f64) -> bool {
    let out = match n.stroke.align {
        StrokeAlign::Inside => return false,
        StrokeAlign::Center => 0.5,
        StrokeAlign::Outside => 1.0,
    };
    let sides = n.stroke.sides.filter(|_| n.kind.has_independent_corners());
    // Square and round per-side borders are painted at the widths as set; a width profile or a
    // brush widens a single width and cut-corner sides.
    let as_set = sides.is_some() && (n.corners.uniform() == Some(0.0) || n.corners.style.is_round());
    let widest = sides.map_or_else(|| n.stroke.weight.max(0.0), |sides| sides.into_iter().fold(0.0, f64::max))
        * if as_set { 1.0 } else { n.stroke.reach_scale() };
    // No border reaches past the box grown by its widest side, and a miter tip beyond that by its
    // limit: most points stop here.
    let tip = if n.stroke.join == crate::StrokeJoin::Miter { n.stroke.miter_limit.clamp(1.0, 100.0) } else { 1.0 };
    let reach = widest * out * tip + tol;
    if !n.has_visible_stroke() || !n.local_rect().inflate(reach, reach).contains(lp) {
        return false;
    }
    let Some(path) = shape_path(n) else { return false };
    if sides.is_some() {
        return hits_side_strokes(n, &path, lp, tol);
    }
    let weight = n.stroke.weight;
    // Only what lies outside the shape: its own part of the border is where it is hit already.
    let outside = path.winding(lp) == 0 || near_path(&path, lp, tol);
    let on = |p: &BezPath| p.winding(lp) != 0 || near_path(p, lp, tol);
    if let Some(ring) = outside_ring(n, weight) {
        return outside && on(&ring);
    }
    if let Some(hit) = profiled_covers(n, &path, lp, weight, tol) {
        return outside && hit;
    }
    let weight = weight * n.stroke.reach_scale();
    let band = centred_band(n, &path, if n.stroke.align == StrokeAlign::Center { weight } else { weight * 2.0 });
    outside && on(&band)
}

/// The box of frame `n` grown by `weight`, with its corners grown with it (square ones stay
/// square, sharp), where the renderer draws an outside stroke as a ring of two outlines: a plain
/// stroke, not centred, on a box with round corners and no smoothing, and not a join other than
/// miter against a square corner.
fn outside_ring(n: &Node, weight: f64) -> Option<BezPath> {
    let props = &n.stroke;
    let plain = props.dashes.is_empty() && props.profile().is_none() && props.brush.is_none();
    let boxy = matches!(
        n.kind,
        NodeKind::Rectangle
            | NodeKind::Frame
            | NodeKind::Component { .. }
            | NodeKind::ComponentSet { .. }
            | NodeKind::Instance { .. }
            | NodeKind::Section { .. }
    );
    let miter_ok = props.join == crate::StrokeJoin::Miter || !n.corners.radii.contains(&0.0);
    if !(plain && boxy && props.align == StrokeAlign::Outside && miter_ok && n.corners.style.is_round() && n.corners.smoothing == 0.0) {
        return None;
    }
    let radii = figcraft_geom::fit_radii(n.width, n.height, n.corners.radii).map(|r| if r > 0.0 { r + weight } else { 0.0 });
    let mut ring = figcraft_geom::rounded_rect(n.width + 2.0 * weight, n.height + 2.0 * weight, radii, 0.0);
    ring.apply_affine(figcraft_geom::Affine::translate((-weight, -weight)));
    Some(ring)
}

/// Whether the fill of `n`, drawn as `path`, covers `lp` (vectors follow the rule of
/// [`VectorNetwork::fill_contains`](crate::VectorNetwork::fill_contains) on the network as drawn: even-odd when any
/// region asks for it).
fn fills_point(n: &Node, path: &BezPath, lp: Point) -> bool {
    match &n.kind {
        NodeKind::Vector { network } => drawn_network(network, n.corners.smoothing).fill_contains(lp),
        _ => path.winding(lp) != 0,
    }
}

/// Whether local point `lp` hits `n` drawn as `path`: `inside` it (counted when it's filled, or
/// draws nothing at all), or within reach of its outline (its stroke, else the tolerance).
fn hits_path(n: &Node, path: &BezPath, lp: Point, tol: f64, inside: bool, image: ImageCoverage) -> bool {
    let filled = n.fills.iter().any(|f| f.visible);
    if inside && (if filled { fills_cover(n, lp, image) } else { !n.has_visible_stroke() }) {
        return true;
    }
    // Only a stroke with nothing filled gets the wider band: a filled shape's edge keeps the plain one.
    let stroke_only = n.has_visible_stroke() && !filled;
    // A per-side border replaces the overall weight ([`hits_side_strokes`] has its widths).
    let per_side = n.stroke.sides.is_some() && n.kind.has_independent_corners();
    let half_weight = if per_side { 0.0 } else { n.stroke.max_weight() / 2.0 };
    let reach = half_weight.max(if stroke_only { tol * STROKE_REACH } else { tol });
    if !path.bounding_box().inflate(reach, reach).contains(lp) {
        return false;
    }
    near_path(path, lp, reach)
}

/// Whether `lp` is on one of `n`'s per-side borders, across its whole width, where the renderer
/// paints it (`path` is the shape's outline).
fn hits_side_strokes(n: &Node, path: &BezPath, lp: Point, tol: f64) -> bool {
    let Some(sides) = n.stroke.sides.filter(|_| n.kind.has_independent_corners() && n.has_visible_stroke()) else { return false };
    let [t, r, b, l] = sides.map(|w| w.max(0.0));
    // How much of each width lies outside the box.
    let out = match n.stroke.align {
        StrokeAlign::Inside => 0.0,
        StrokeAlign::Center => 0.5,
        StrokeAlign::Outside => 1.0,
    };
    if t + r + b + l <= 0.0 {
        return false;
    }
    // Square corners: the renderer paints a strip for each side, as wide as the side says even
    // where that is more than the box.
    if n.corners.uniform() == Some(0.0) {
        return square_border_covers(n, [t, r, b, l], out, lp, tol);
    }
    // Round corners: the edges the renderer paints between.
    if n.corners.style.is_round() {
        return round_border_covers(n, path, [t, r, b, l], out, lp, tol);
    }
    cut_border_covers(n, path, [t, r, b, l], lp, tol)
}

/// Whether `lp` is on the border of `n` with square corners: the strips the renderer paints
/// (`rect_side_strokes`), top and bottom across the whole width of the border and left and right
/// between them, filled even-odd, so where two strips overlap nothing is painted.
fn square_border_covers(n: &Node, sides: [f64; 4], out: f64, lp: Point, tol: f64) -> bool {
    let [t, r, b, l] = sides;
    let (x0, y0, x1, y1) = (-l * out, -t * out, n.width + r * out, n.height + b * out);
    let strips = [
        (t > 0.0).then(|| Rect::new(x0, y0, x1, y0 + t)),
        (b > 0.0).then(|| Rect::new(x0, y1 - b, x1, y1)),
        (l > 0.0).then(|| Rect::new(x0, y0 + t, x0 + l, y1 - b)),
        (r > 0.0).then(|| Rect::new(x1 - r, y0 + t, x1, y1 - b)),
    ];
    // A strip squeezed to nothing between the others can come out inverted: it is the same area.
    let painted = |p: Point| strips.iter().flatten().filter(|s| s.abs().contains(p)).count() % 2 == 1;
    painted(lp) || (tol > 0.0 && [(tol, 0.0), (-tol, 0.0), (0.0, tol), (0.0, -tol)].iter().any(|(dx, dy)| painted(Point::new(lp.x + dx, lp.y + dy))))
}

/// Whether `lp` is on the border of `n` with round (or square) corners, between the edges
/// `sides` (see [`figcraft_geom::border_edges`]). Those edges know no corner smoothing, so a
/// smoothed corner is held to its own outline: an inside border lies in the shape, and a border
/// reaching outside lies within its widest side of it.
fn round_border_covers(n: &Node, path: &BezPath, sides: [f64; 4], out: f64, lp: Point, tol: f64) -> bool {
    let edges = figcraft_geom::border_edges(n.width, n.height, n.corners.radii, sides, out);
    if n.corners.smoothing <= 0.0 {
        return edges.covers(lp, tol);
    }
    // As the renderer draws it: each edge is smoothed where all its corners are circular, else
    // it is a plain quarter-ellipse rectangle, and the border is what lies in the outer edge and
    // out of the hole. An inside border's outer edge is the shape's own outline.
    let smoothed = |r: Rect, radii: [(f64, f64); 4]| {
        radii.iter().all(|(rx, ry)| rx == ry).then(|| {
            let mut p = figcraft_geom::rounded_rect(r.width(), r.height(), radii.map(|(rx, _)| rx), n.corners.smoothing);
            p.apply_affine(figcraft_geom::Affine::translate((r.x0, r.y0)));
            p
        })
    };
    let on = |p: &BezPath| p.winding(lp) != 0 || near_path(p, lp, tol);
    let in_outer = match n.stroke.align {
        StrokeAlign::Inside => on(path),
        _ => smoothed(edges.outer, edges.outer_radii).map_or_else(|| edges.in_outer(lp, tol), |p| on(&p)),
    };
    in_outer
        && match edges.inner {
            None => true,
            Some(hole) => {
                smoothed(hole, edges.inner_radii).map_or_else(|| edges.out_of_hole(lp, tol), |p| p.winding(lp) == 0 || near_path(&p, lp, tol))
            }
        }
}

/// `path` stroked `width` wide centred on it, with the node's own joins, miter limit and dashes:
/// what the renderer outlines, so a miter tip is where it is painted and a dash gap is empty.
pub(crate) fn centred_band(n: &Node, path: &BezPath, width: f64) -> BezPath {
    use figcraft_geom::kurbo::{Cap, Join, Stroke, StrokeOpts, stroke};
    let join = match n.stroke.join {
        crate::StrokeJoin::Miter => Join::Miter,
        crate::StrokeJoin::Bevel => Join::Bevel,
        crate::StrokeJoin::Round => Join::Round,
    };
    let cap = |c: crate::StrokeCap| match c.shape() {
        crate::StrokeCap::Round => Cap::Round,
        crate::StrokeCap::Square => Cap::Square,
        _ => Cap::Butt,
    };
    let [start, end] = n.stroke.band_caps();
    let style = Stroke::new(width.clamp(0.0, 1.0e6))
        .with_join(join)
        .with_miter_limit(n.stroke.miter_limit.clamp(1.0, 100.0))
        .with_start_cap(cap(start))
        .with_end_cap(cap(end));
    let opts = StrokeOpts::default();
    let Some(pattern) = border_dashes(n, path) else { return stroke(path.iter(), &style, &opts, 0.05) };
    // The pattern restarts on each subpath, and a closed one runs it as it is.
    let mut out = BezPath::new();
    for sub in figcraft_geom::split_subpaths(path) {
        let closed = matches!(sub.elements().last(), Some(figcraft_geom::kurbo::PathEl::ClosePath));
        let (dashes, offset) = if closed { (pattern.clone(), 0.0) } else { open_dashes(sub.perimeter(0.05), &pattern) };
        out.extend(stroke(sub.iter(), &style.clone().with_dashes(offset, dashes), &opts, 0.05));
    }
    out
}

/// The most dashes the renderer makes of a dashed stroke; past that it draws solid.
const MAX_DASHES: f64 = 20_000.0;

/// The dash pattern the renderer strokes `path` with under `n`'s stroke (`pathops`' `stroke_dashes`),
/// or `None` when it draws solid.
fn border_dashes(n: &Node, path: &BezPath) -> Option<Vec<f64>> {
    let dashes: Vec<f64> = n.stroke.dashes.iter().copied().filter(|d| d.is_finite() && *d >= 0.0).collect();
    if dashes.is_empty() || dashes.iter().sum::<f64>() <= 0.01 {
        return None;
    }
    let pattern = if dashes.len() % 2 == 1 { [dashes.clone(), dashes].concat() } else { dashes };
    // A zero-length dash is a dot where its cap draws one.
    let dots = n.stroke.band_caps().into_iter().any(|c| c.shape() == crate::StrokeCap::Round) || n.stroke.dash_cap == Some(crate::StrokeCap::Square);
    let pattern: Vec<f64> = pattern.into_iter().map(|d| if dots && d == 0.0 { 1e-3 } else { d }).collect();
    let subpaths = path.elements().iter().filter(|e| matches!(e, figcraft_geom::kurbo::PathEl::MoveTo(_))).count() as f64;
    let total: f64 = pattern.iter().sum();
    let length = path.perimeter(1.0) + subpaths * total;
    (length / total * (pattern.len() as f64) < MAX_DASHES).then_some(pattern)
}

/// How an open line `len` long draws `pattern`: whole patterns, dashes and gaps scaled together,
/// starting halfway through the first dash (as `pathops`' `line_dashes`).
fn open_dashes(len: f64, pattern: &[f64]) -> (Vec<f64>, f64) {
    let total: f64 = pattern.iter().sum();
    if !(len > 1e-9 && total > 0.0) {
        return (pattern.to_vec(), 0.0);
    }
    let scale = len / ((len / total + 0.01).floor().max(1.0) * total);
    let fitted: Vec<f64> = pattern.iter().map(|d| d * scale).collect();
    let offset = fitted.first().map_or(0.0, |d| d / 2.0);
    (fitted, offset)
}

/// Whether `lp` is on the border of `n` with cut corners (chamfered, concave…), where the
/// renderer outlines the shape at each side's width (centred; twice the width cut to the inside
/// or the outside of the shape) and keeps each side's stroke to its own part of the shape, between
/// the lines from the corners to the middle.
fn cut_border_covers(n: &Node, path: &BezPath, sides: [f64; 4], lp: Point, tol: f64) -> bool {
    let (w, h) = (n.width, n.height);
    // A width profile or a brush makes the stroke wider than its weight somewhere along it: the
    // widest it gets bounds where anything can be painted. A plain width profile is then read at
    // the pointer (`profiled_reach`); a brush has no position along the path, so it keeps the
    // widest everywhere.
    let wide = n.stroke.reach_scale();
    let local = n.stroke.brush.is_none() && n.stroke.profile().is_some();
    let widest = sides.into_iter().fold(0.0, f64::max) * wide;
    let sides = if local { sides } else { sides.map(|s| s * wide) };
    // How far from the outline a miter tip can reach.
    let tip = if n.stroke.join == crate::StrokeJoin::Miter { n.stroke.miter_limit.clamp(1.0, 100.0) } else { 1.0 };
    let reach = widest * tip + tol;
    if !path.bounding_box().inflate(reach, reach).contains(lp) {
        return false;
    }
    let inside = path.winding(lp) != 0;
    let on_outline = near_path(path, lp, tol);
    let mid = w.min(h) / 2.0;
    let centre = [(mid, mid), (w - mid, mid), (w - mid, h - mid), (mid, h - mid)];
    let even = sides.iter().all(|s| *s == sides[0]);
    let nearest = if local { profile_position(path, lp) } else { None };
    sides.into_iter().enumerate().filter(|(_, weight)| *weight > 0.0).any(|(i, weight)| {
        let (band, in_band) = match (local, &nearest) {
            // How far the painted stroke reaches from the outline where the pointer is: the
            // profile's width at the nearest point, on the side the pointer is on. An inside or
            // outside border paints twice that and keeps the half on its own side.
            (true, Some(at)) => (BezPath::new(), at.distance <= profile_reach(n, at, weight) + tol),
            (true, None) => (BezPath::new(), false),
            _ => {
                let band = centred_band(n, path, if n.stroke.align == StrokeAlign::Center { weight } else { weight * 2.0 });
                let hit = band.winding(lp) != 0 || near_path(&band, lp, tol);
                (band, hit)
            }
        };
        // Inside and outside keep the half of the band on that side of the outline.
        let on_side = match n.stroke.align {
            StrokeAlign::Center => true,
            StrokeAlign::Inside => inside || on_outline,
            StrokeAlign::Outside => !inside || on_outline,
        };
        if !(in_band && on_side) {
            return false;
        }
        if even {
            return true;
        }
        let b = if local { path.bounding_box().inflate(widest, widest) } else { band.bounding_box() };
        let pad = 1.0 + (-b.x0).max(-b.y0).max(b.x1 - w).max(b.y1 - h).max(0.0);
        let corner = [(-pad, -pad), (w + pad, -pad), (w + pad, h + pad), (-pad, h + pad)];
        let next = (i + 1) % 4;
        let mut part = BezPath::new();
        part.move_to(corner[i]);
        part.line_to(corner[next]);
        part.line_to(centre[next]);
        part.line_to(centre[i]);
        part.close_path();
        part.winding(lp) != 0
    })
}

/// How far from the outline a stroke of `weight` (a border side's width, or the stroke's)
/// reaches at `at` under `n`'s width profile, on the side of the path the pointer is: a centred
/// stroke has half of it each side, and an inside or outside one is painted double and cut to its
/// side.
fn profile_reach(n: &Node, at: &ProfilePosition, weight: f64) -> f64 {
    let (l, r) = n.stroke.profile().map_or((1.0, 1.0), |p| p.sides_at(at.t));
    let side = if at.left { l } else { r };
    if n.stroke.align == StrokeAlign::Center { weight * side / 2.0 } else { weight * side }
}

/// Whether a stroke of `weight` under `n`'s width profile covers `lp` (within `tol`), the profile
/// read at the point of `path` nearest to it. `None` where there is no profile to read, or a brush
/// that has its own shape.
fn profiled_covers(n: &Node, path: &BezPath, lp: Point, weight: f64, tol: f64) -> Option<bool> {
    if n.stroke.brush.is_some() || n.stroke.profile().is_none() {
        return None;
    }
    Some(profile_position(path, lp).is_some_and(|at| at.distance <= profile_reach(n, &at, weight) + tol))
}

/// Where `lp` stands against `path` for a width profile: how far the nearest point of the path
/// is, how far along its subpath that point lies (0 to 1, by length, as the profile counts it)
/// and whether `lp` is on the left of the path there (looking along it on screen, y down).
struct ProfilePosition {
    distance: f64,
    t: f64,
    left: bool,
}

fn profile_position(path: &BezPath, lp: Point) -> Option<ProfilePosition> {
    use figcraft_geom::kurbo::{ParamCurve, ParamCurveArclen, ParamCurveDeriv, ParamCurveNearest, PathEl, PathSeg};
    // The segments of each subpath on its own, a closed one with its closing line.
    let mut subpaths: Vec<Vec<PathSeg>> = Vec::new();
    let (mut start, mut cur) = (Point::ZERO, Point::ZERO);
    for el in path.elements() {
        let seg = match *el {
            PathEl::MoveTo(p) => {
                subpaths.push(Vec::new());
                (start, cur) = (p, p);
                continue;
            }
            PathEl::LineTo(p) => PathSeg::Line(figcraft_geom::kurbo::Line::new(cur, p)),
            PathEl::QuadTo(a, p) => PathSeg::Quad(figcraft_geom::kurbo::QuadBez::new(cur, a, p)),
            PathEl::CurveTo(a, b, p) => PathSeg::Cubic(figcraft_geom::kurbo::CubicBez::new(cur, a, b, p)),
            PathEl::ClosePath => {
                if cur.distance(start) < 1e-9 {
                    continue;
                }
                PathSeg::Line(figcraft_geom::kurbo::Line::new(cur, start))
            }
        };
        cur = if matches!(el, PathEl::ClosePath) { start } else { seg.end() };
        subpaths.last_mut()?.push(seg);
    }
    const ACC: f64 = 0.05;
    let mut best: Option<ProfilePosition> = None;
    for segs in subpaths.iter().filter(|s| !s.is_empty()) {
        let lengths: Vec<f64> = segs.iter().map(|s| s.arclen(ACC)).collect();
        let total: f64 = lengths.iter().sum();
        let mut before = 0.0;
        for (seg, len) in segs.iter().zip(&lengths) {
            let near = seg.nearest(lp, ACC);
            let distance = near.distance_sq.sqrt();
            if best.as_ref().is_none_or(|b| distance < b.distance) {
                let along = before + seg.subsegment(0.0..near.t).arclen(ACC);
                let d = match seg {
                    PathSeg::Line(l) => l.p1 - l.p0,
                    PathSeg::Quad(q) => q.deriv().eval(near.t).to_vec2(),
                    PathSeg::Cubic(c) => c.deriv().eval(near.t).to_vec2(),
                };
                let to_point = lp - seg.eval(near.t);
                best = Some(ProfilePosition {
                    distance,
                    t: if total > 1e-12 { (along / total).clamp(0.0, 1.0) } else { 0.0 },
                    // The left normal of a direction (dx, dy) on screen is (dy, -dx).
                    left: d.y * to_point.x - d.x * to_point.y > 0.0,
                });
            }
            before += len;
        }
    }
    best
}

/// Whether a visible fill of `n` covers local point `lp`: an image fill only where its pixels show.
fn fills_cover(n: &Node, lp: Point, image: ImageCoverage) -> bool {
    n.fills.iter().any(|f| paint_covers(f, n, lp, image))
}

/// Whether paint `f` of `n` covers `lp`; an image counts as covered when `image` can't tell.
fn paint_covers(f: &Paint, n: &Node, lp: Point, image: ImageCoverage) -> bool {
    f.visible
        && match &f.kind {
            PaintKind::Image(p) => f.opacity > 0.0 && image.and_then(|sample| sample(p, n, lp)).unwrap_or(true),
            _ => true,
        }
}

/// Whether image paint `paint` of `n` shows local point `lp`, sampled by the caller since this crate can't decode images; `None` (no sampler, or no answer) counts as covered.
pub type ImageCoverage<'a> = Option<&'a dyn Fn(&ImagePaint, &Node, Point) -> Option<bool>>;

/// A boolean group's computed result outline in its local space (filled even-odd), or `None` to
/// hit-test its operands instead. Boolean operations live above this crate: callers that can
/// compute results pass them in; `None` for the whole argument hit-tests operands everywhere.
pub type BoolResult<'a> = Option<&'a dyn Fn(NodeId, &Node) -> Option<BezPath>>;

/// The outline a vector mask layer masks with, in its local space, and whether it fills
/// even-odd (`None`: no outline, nothing shows through). The renderer that draws masks lives above
/// this crate: [`set_mask_outline`] hands its account to hit testing.
pub type MaskOutline = fn(&Document, &Node) -> Option<(BezPath, bool)>;

static MASK_OUTLINE: std::sync::OnceLock<MaskOutline> = std::sync::OnceLock::new();

/// Hit testing goes through vector masks by `outline` (the renderer's, set once; later calls
/// change nothing). Without it, this crate works the outline out itself, as near as it can
/// (text by its box; shapes that cancel in the renderer's fill don't here).
pub fn set_mask_outline(outline: MaskOutline) {
    let _ = MASK_OUTLINE.set(outline);
}

/// With a result for boolean group `id`, whether `pt` hits it (`None`: no result, test operands).
fn hits_result(doc: &Document, id: NodeId, n: &Node, pt: Point, tol: f64, result: BoolResult, outline: bool, image: ImageCoverage) -> Option<bool> {
    let path = result.and_then(|f| f(id, n))?;
    let lp = doc.world_transform(id).inverse() * pt;
    Some(hits_path(n, &path, lp, tol, !outline && path.winding(lp) % 2 != 0, image))
}

fn near_path(path: &BezPath, p: Point, dist: f64) -> bool {
    use figcraft_geom::kurbo::ParamCurveNearest;
    path.segments().any(|s| s.nearest(p, 0.01).distance_sq <= dist * dist)
}

/// The innermost visible, unlocked node under `pt` (page coordinates), honouring clip content;
/// boolean groups are hit where their `result` is.
pub fn hit_leaf(doc: &Document, page: NodeId, pt: Point, tol: f64, result: BoolResult) -> Option<NodeId> {
    hit_leaf_opts(doc, page, pt, tol, result, HitOpts::default(), None)
}

/// [`hit_leaf`] with `opts` (a deep pick reaches through unfilled nested frames, see [`HitOpts::deep`]) and an `image` sampler (see [`ImageCoverage`]).
pub fn hit_leaf_opts(doc: &Document, page: NodeId, pt: Point, tol: f64, result: BoolResult, opts: HitOpts, image: ImageCoverage) -> Option<NodeId> {
    let p = doc.node(page)?;
    p.children.iter().rev().find_map(|c| hit_rec(doc, *c, pt, tol, 0, result, None, opts, image).filter(|_| !masked_out_by(doc, p, *c, pt, result)))
}

/// Whether child `c` of `parent` is masked at `pt`: a visible mask below it (the nearest mask
/// below it, a hidden one masks nothing) doesn't cover the point, so nothing of `c` shows there.
pub fn masked_out(doc: &Document, parent: &Node, c: NodeId, pt: Point) -> bool {
    masked_out_by(doc, parent, c, pt, None)
}

/// [`masked_out`] with boolean groups in a vector mask covering where their `result` is.
fn masked_out_by(doc: &Document, parent: &Node, c: NodeId, pt: Point, result: BoolResult) -> bool {
    if !doc.has_masks() {
        return false;
    }
    let below = parent.children.iter().position(|k| *k == c).and_then(|i| parent.children.get(..i)).unwrap_or(&[]);
    let mask = below.iter().rev().filter_map(|k| doc.node(*k).map(|n| (*k, n))).find(|(_, n)| n.is_mask);
    mask.is_some_and(|(m, n)| n.visible && !lets_through(doc, m, n, pt, 0, result))
}

/// Whether mask `id` lets what it masks show at `pt`: where it covers, unless it is fully
/// transparent (a vector mask masks with its outline, whatever its opacity).
fn lets_through(doc: &Document, id: NodeId, n: &Node, pt: Point, depth: usize, result: BoolResult) -> bool {
    if n.mask_type == crate::MaskType::Vector {
        // The renderer's own outline and fill rule where it was handed over, else this crate's
        // account of it.
        if let Some(outline) = MASK_OUTLINE.get() {
            return outline(doc, n).is_some_and(|(path, even_odd)| {
                let w = path.winding(doc.world_transform(id).inverse() * pt);
                if even_odd { w % 2 != 0 } else { w != 0 }
            });
        }
        return outline_covers(doc, id, n, pt, depth, result);
    }
    n.opacity > 0.0 && covers(doc, id, n, pt, depth, result)
}

/// The points in `n`'s coordinates of the world that each copy of its layers takes `pt` back to,
/// where the copy's layers sit uncopied (just `pt` without a shown repeat).
fn copy_points(doc: &Document, id: NodeId, n: &Node, pt: Point) -> Vec<Point> {
    let world = doc.world_transform(id);
    let mut copies = Vec::new();
    crate::each_repeat(doc, n, |t| copies.push(world * t.inverse() * world.inverse() * pt));
    copies
}

/// Whether `pt` is inside layer `id`'s outline as a vector mask draws it, the renderer's subtree
/// outline: however its layers are painted or how transparent, a group, frame, component or
/// instance with layers is the shapes of its shown layers in each copy (and a frame's own box
/// where it is filled); anything else is its own shape (an empty frame's box, painted or not; a
/// vector's regions that have a shown paint, or its fill under the network's rule; a boolean
/// group's result where `result` gives it, else its operands; text by its box).
fn outline_covers(doc: &Document, id: NodeId, n: &Node, pt: Point, depth: usize, result: BoolResult) -> bool {
    // The renderer's nesting cap for outlines.
    if depth > 64 {
        return false;
    }
    let lp = doc.world_transform(id).inverse() * pt;
    let layers = |doc: &Document| {
        copy_points(doc, id, n, pt).into_iter().any(|q| {
            n.children.iter().filter_map(|c| doc.node(*c).map(|k| (*c, k))).any(|(c, k)| k.visible && outline_covers(doc, c, k, q, depth + 1, result))
        })
    };
    match &n.kind {
        NodeKind::Group | NodeKind::Frame | NodeKind::Component { .. } | NodeKind::Instance { .. } if !n.children.is_empty() => {
            (n.kind.is_frame_like() && n.fills.iter().any(|f| f.visible) && shape_path(n).is_some_and(|p| p.winding(lp) != 0)) || layers(doc)
        }
        NodeKind::BooleanOp { .. } => match result.and_then(|f| f(id, n)) {
            Some(path) => path.winding(lp) % 2 != 0,
            None => layers(doc),
        },
        NodeKind::Text(_) => n.local_rect().contains(lp),
        NodeKind::Vector { network } => {
            let drawn = drawn_network(network, n.corners.smoothing);
            let net = drawn.as_ref();
            if network.regions.iter().any(|r| r.fills.is_some() || r.paint_space.is_some()) {
                net.regions
                    .iter()
                    .enumerate()
                    .any(|(i, region)| region.fills.as_deref().unwrap_or(&n.fills).iter().any(|p| p.visible) && net.region_contains(i, lp))
            } else {
                net.fill_contains(lp)
            }
        }
        _ => shape_path(n).is_some_and(|p| p.winding(lp) != 0),
    }
}

/// Whether a stroke of mask `n` marks it: a visible one with some opacity and colour, and for a
/// luminance mask one that isn't black.
fn strokes_mark(n: &Node) -> bool {
    /// Whether `color` draws in mask `n`: it shows, and in a luminance mask is not black.
    fn marks(n: &Node, color: figcraft_color::Color) -> bool {
        color.a > 0.0 && (n.mask_type != crate::MaskType::Luminance || color.luminance() > 0.0)
    }
    n.strokes.iter().any(|p| {
        p.visible
            && p.opacity > 0.0
            && match &p.kind {
                PaintKind::Solid { color } => marks(n, *color),
                // A gradient marks where one of its colours does.
                PaintKind::Gradient(g) => g.stops.iter().any(|s| marks(n, s.color)),
                _ => true,
            }
    })
}

/// What the strokes of mask `n` paint at one point, drawn bottom to top.
struct StrokeInk {
    /// Something that draws in the mask is there (not black, in a luminance mask).
    marks: bool,
    /// An opaque black covers everything under it there, fill included.
    black: bool,
}

/// The colour `p` paints at local point `lp` of node `n`, its opacity in the alpha; `None` where
/// that can't be told (an image, a pattern, an angular or diamond gradient).
fn paint_colour_at(p: &Paint, n: &Node, lp: Point) -> Option<figcraft_color::Color> {
    use figcraft_color::GradientKind;
    let opacity = p.opacity.clamp(0.0, 1.0);
    let with_opacity = |c: figcraft_color::Color| c.with_alpha(c.a * opacity);
    match &p.kind {
        PaintKind::Solid { color } => Some(with_opacity(*color)),
        PaintKind::Gradient(g) if matches!(g.kind, GradientKind::Linear | GradientKind::Radial) => {
            // The unit box the renderer maps its handles to: (0,0) is the start, (1,0) the end of the
            // main axis and (0,1) the end of the secondary one.
            let (w, h) = (n.width.max(1e-6), n.height.max(1e-6));
            let (f, t, k) = ((g.from.0 * w, g.from.1 * h), (g.to.0 * w, g.to.1 * h), (g.width.0 * w, g.width.1 * h));
            let frame = figcraft_geom::Affine::new([t.0 - f.0, t.1 - f.1, k.0 - f.0, k.1 - f.1, f.0, f.1]);
            if frame.determinant().abs() < 1e-12 {
                return None;
            }
            let u = frame.inverse() * lp;
            let along = if g.kind == GradientKind::Linear { u.x } else { u.x.hypot(u.y) };
            Some(with_opacity(g.sample(along.clamp(0.0, 1.0) as f32)))
        }
        _ => None,
    }
}

/// What the strokes of `n` paint at `lp`, each over the ones below it by its blend mode: an opaque
/// stroke covers what is under it, a partly transparent one leaves it showing, and a black one in
/// a luminance mask draws nothing except where it covers (black Screen or Lighten changes nothing).
fn stroke_ink(n: &Node, lp: Point) -> StrokeInk {
    use figcraft_color::BlendMode;
    let luminance = n.mask_type == crate::MaskType::Luminance;
    let (mut marks, mut black) = (false, false);
    for p in n.strokes.iter().filter(|p| p.visible && p.opacity > 0.0) {
        let Some(c) = paint_colour_at(p, n, lp) else {
            // Not told here: it may draw.
            (marks, black) = (true, false);
            continue;
        };
        if c.a <= 0.0 {
            continue;
        }
        let shows = !luminance || c.luminance() > 0.0;
        let opaque = c.a >= 0.999;
        match p.blend {
            BlendMode::Normal | BlendMode::PassThrough => {
                if opaque {
                    (marks, black) = (shows, !shows);
                } else if shows {
                    (marks, black) = (true, false);
                }
            }
            // Darkening: black over anything is black; a colour over black stays black.
            BlendMode::Darken | BlendMode::Multiply | BlendMode::PlusDarker | BlendMode::ColorBurn => {
                if !shows {
                    if opaque {
                        (marks, black) = (false, true);
                    }
                } else if !black {
                    marks = true;
                }
            }
            // Lightening: black changes nothing, and a colour lifts what is under it.
            BlendMode::Lighten | BlendMode::Screen | BlendMode::PlusLighter | BlendMode::ColorDodge => {
                if shows {
                    (marks, black) = (true, false);
                }
            }
            _ => {
                if shows {
                    (marks, black) = (true, false);
                }
            }
        }
    }
    StrokeInk { marks, black }
}

/// Whether the stroke of `n` is painted at local point `lp`: per-side widths where they are
/// painted, else the stroke on its side of the outline (the profile read where the pointer is).
fn stroke_area(n: &Node, path: &BezPath, lp: Point) -> bool {
    if !n.has_visible_stroke() {
        return false;
    }
    if n.stroke.sides.is_some() && n.kind.has_independent_corners() {
        return hits_side_strokes(n, path, lp, 0.0);
    }
    let inside = path.winding(lp) != 0;
    match n.stroke.align {
        StrokeAlign::Inside if !inside => return false,
        StrokeAlign::Outside if inside => return false,
        _ => {}
    }
    let weight = n.stroke.weight;
    if n.stroke.align == StrokeAlign::Outside
        && let Some(ring) = outside_ring(n, weight)
    {
        return ring.winding(lp) != 0;
    }
    if let Some(hit) = profiled_covers(n, path, lp, weight, 0.0) {
        return hit;
    }
    let weight = weight * n.stroke.reach_scale();
    centred_band(n, path, if n.stroke.align == StrokeAlign::Center { weight } else { weight * 2.0 }).winding(lp) != 0
}

/// Whether mask layer `n` (a shape or a frame with a stroke) draws at `pt`: its fill, and where
/// its stroke is painted, what the strokes paint there in draw order.
fn painted_mask_covers(doc: &Document, id: NodeId, n: &Node, pt: Point) -> bool {
    let lp = doc.world_transform(id).inverse() * pt;
    let Some(path) = shape_path(n) else { return hits_node_itself(doc, id, n, pt, 0.0, false, None) };
    // A frame is its box; a shape is what its own fills cover.
    let fill = if n.kind.is_frame_like() {
        in_frame_shape(n, lp, 0.0)
    } else {
        let mut bare = n.clone();
        bare.strokes.clear();
        bare.stroke.sides = None;
        bare.stroke.weight = 0.0;
        n.fills.iter().any(|f| f.visible) && hits_node_itself(doc, id, &bare, pt, 0.0, false, None)
    };
    if !stroke_area(n, &path, lp) {
        return fill;
    }
    let ink = stroke_ink(n, lp);
    !ink.black && (ink.marks || fill)
}

/// Whether mask `id` draws at `pt` (its shape, or for a group or frame what its layers draw:
/// shown masks among them, and what lies over a mask only where that mask covers the point).
fn covers(doc: &Document, id: NodeId, n: &Node, pt: Point, depth: usize, result: BoolResult) -> bool {
    if depth >= 512 {
        return false;
    }
    // A boolean group draws its result, not its operands (a cutter's area is a hole in it).
    if matches!(n.kind, NodeKind::BooleanOp { .. })
        && let Some(hit) = hits_result(doc, id, n, pt, 0.0, result, false, None)
    {
        return hit;
    }
    let paintable =
        n.kind.is_frame_like() || matches!(n.kind, NodeKind::Rectangle | NodeKind::Ellipse { .. } | NodeKind::Polygon { .. } | NodeKind::Star { .. });
    let itself = if n.has_visible_stroke() && paintable {
        painted_mask_covers(doc, id, n, pt)
    } else if n.has_visible_stroke() && !strokes_mark(n) {
        // A stroke that draws nothing (no opacity, or black in a luminance mask) masks nothing: the
        // mask is what its own fills cover.
        let mut bare = n.clone();
        bare.strokes.clear();
        bare.stroke.sides = None;
        bare.stroke.weight = 0.0;
        n.fills.iter().any(|f| f.visible) && hits_node_itself(doc, id, &bare, pt, 0.0, false, None)
    } else {
        hits_node_itself(doc, id, n, pt, 0.0, false, None)
    };
    if itself {
        return true;
    }
    // Each copy of a repeated group's layers.
    copy_points(doc, id, n, pt).into_iter().any(|q| {
        // Whether the nearest mask so far lets the point through (as in `masked_out`, a hidden one
        // masks nothing); each child's coverage is worked out once.
        let mut through = true;
        for c in &n.children {
            let Some(k) = doc.node(*c) else { continue };
            if k.is_mask {
                through = !k.visible || lets_through(doc, *c, k, q, depth + 1, result);
                if k.visible && k.show_mask && k.opacity > 0.0 && through {
                    return true;
                }
            } else if through && k.visible && k.opacity > 0.0 && covers(doc, *c, k, q, depth + 1, result) {
                return true;
            }
        }
        false
    })
}

/// Like [`hit_leaf`], but only within layer `root` (it included).
pub fn hit_in(doc: &Document, root: NodeId, pt: Point, tol: f64, result: BoolResult) -> Option<NodeId> {
    hit_in_opts(doc, root, pt, tol, result, HitOpts::default(), None)
}

/// [`hit_in`] with `opts` (see [`hit_leaf_opts`]).
pub fn hit_in_opts(doc: &Document, root: NodeId, pt: Point, tol: f64, result: BoolResult, opts: HitOpts, image: ImageCoverage) -> Option<NodeId> {
    hit_rec(doc, root, pt, tol, 0, result, None, opts, image)
}

/// [`hit_leaf`] (or [`hit_in`] for a `root` that isn't a page) in outline mode: shapes are hit
/// where their outlines are, so a click inside one reaches the layers drawn behind it.
///
/// `also` is what outline mode draws besides the shapes: hidden layers are hit like the others
/// when it shows them, and every layer on the edge of its box when it shows object bounds.
pub fn hit_outlines(doc: &Document, root: NodeId, pt: Point, tol: f64, result: BoolResult, also: OutlineHits) -> Option<NodeId> {
    match doc.node(root) {
        Some(p) if p.is_page() => p.children.iter().rev().find_map(|c| hit_rec(doc, *c, pt, tol, 0, result, Some(also), HitOpts::default(), None)),
        _ => hit_rec(doc, root, pt, tol, 0, result, Some(also), HitOpts::default(), None),
    }
}

/// What outline mode shows besides the shapes' outlines (see [`hit_outlines`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutlineHits {
    pub hidden: bool,
    pub bounds: bool,
}

/// Whether `pt` is within `tol` of the edge of `n`'s box.
fn on_box_edge(doc: &Document, id: NodeId, n: &Node, pt: Point, tol: f64) -> bool {
    let lp = doc.world_transform(id).inverse() * pt;
    let r = n.local_rect();
    r.inflate(tol, tol).contains(lp) && !(r.width() > 2.0 * tol && r.height() > 2.0 * tol && r.inflate(-tol, -tol).contains(lp))
}

/// Options for the hit tests that the plain pick never sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitOpts {
    /// Reach locked layers (and what a locked frame holds) too. A click, hover or marquee never
    /// does; the Select layer list does.
    pub locked: bool,
    /// A deep pick (Cmd/Ctrl held): a frame, component or instance nested in another layer is hit
    /// only where it has a visible fill, not across its whole box (its stroke doesn't count), so
    /// the pick reaches the layers under an unfilled overlay such as a device chrome instance.
    /// Boards (top-level frames and frames directly in a section) keep their box, as on a plain
    /// pick. Observed in the reference app with synthetic files.
    pub deep: bool,
}

/// Whether `pt` hits `n` itself for a pick with `opts` ([`hits_node_itself`], but see
/// [`HitOpts::deep`]).
fn hits_self(doc: &Document, id: NodeId, n: &Node, pt: Point, tol: f64, outline: bool, opts: HitOpts, image: ImageCoverage) -> bool {
    !sees_through(doc, n, outline, opts) && hits_node_itself(doc, id, n, pt, tol, outline, image)
}

/// Whether a deep pick looks through frame `n` (a frame inside another one, with nothing filled)
/// instead of taking it.
fn sees_through(doc: &Document, n: &Node, outline: bool, opts: HitOpts) -> bool {
    opts.deep
        && !outline
        && n.kind.is_frame_like()
        && !n.is_board_atom()
        && !is_board(doc, n)
        && !n.fills.iter().any(|f| f.visible && f.opacity > 0.0)
}

/// Whether `n` sits on the page or directly in a section: a top-level frame, which a pick
/// treats like an artboard.
fn is_board(doc: &Document, n: &Node) -> bool {
    n.parent.and_then(|p| doc.node(p)).is_none_or(|p| p.is_page() || matches!(p.kind, NodeKind::Section { .. }))
}

fn hit_rec(
    doc: &Document,
    id: NodeId,
    pt: Point,
    tol: f64,
    depth: usize,
    result: BoolResult,
    also: Option<OutlineHits>,
    opts: HitOpts,
    image: ImageCoverage,
) -> Option<NodeId> {
    if depth > 512 {
        return None;
    }
    let n = doc.node(id)?;
    let outline = also.is_some();
    if (!n.visible && !also.is_some_and(|a| a.hidden)) || n.locked && !opts.locked {
        return None;
    }
    if let NodeKind::Section { contents_hidden: true } = n.kind {
        return hits_node_itself(doc, id, n, pt, tol, outline, image).then_some(id);
    }
    let clips = n.clip && n.kind.is_frame_like();
    // Clipping follows the frame's shape, not its image's pixels. Nothing inside shows past it,
    // only a border drawn outside the box.
    if clips {
        let lp = doc.world_transform(id).inverse() * pt;
        if !in_clip_shape(n, lp) {
            // Past the clip only the frame itself is there: its border, or the cut part of its box.
            // That is `hits_node_itself` already: it is not worked out a second time.
            let own = in_frame_shape(n, lp, 0.0) || (!outline && hits_outer_border(n, lp, tol));
            return (own && !sees_through(doc, n, outline, opts)).then_some(id);
        }
    }
    // A boolean group is hit where its result is (without one: where an operand is). The leaf is
    // the operand under the point, so a plain click still selects the group (see `select_target`)
    // while a deep click, a double click or a selected sibling operand reaches the operand itself.
    let in_result = if matches!(n.kind, NodeKind::BooleanOp { .. }) { hits_result(doc, id, n, pt, tol, result, outline, image) } else { None };
    if in_result == Some(false) {
        return None;
    }
    // A repeated group's copies are hit as its layers, the topmost copy first.
    let copies = n.repeat_shown().map(|_| doc.repeat_points(n, pt));
    for &p in copies.as_deref().unwrap_or(std::slice::from_ref(&pt)) {
        for c in n.paint_order().rev() {
            if let Some(h) = hit_rec(doc, c, p, tol, depth + 1, result, also, opts, image).filter(|_| !masked_out_by(doc, n, c, p, result)) {
                return Some(h);
            }
        }
    }
    if in_result == Some(true)
        || hits_self(doc, id, n, pt, tol, outline, opts, image)
        || also.is_some_and(|a| a.bounds) && on_box_edge(doc, id, n, pt, tol)
    {
        return Some(id);
    }
    None
}

/// Every visible, unlocked layer under `pt`: [`layers_at_opts`] with the default options.
pub fn layers_at(doc: &Document, page: NodeId, pt: Point, tol: f64, result: BoolResult) -> Vec<(NodeId, usize)> {
    layers_at_opts(doc, page, pt, tol, result, HitOpts::default(), None)
}

/// Every visible layer under `pt` (page coordinates) with its depth below the page, in
/// layer-tree order (each layer before what it contains, the front-most first): what
/// "Select layer" in the context menu lists. Locked layers are left out unless `opts.locked`.
/// Clip content is honoured; boolean groups (hit where their `result` is) and sections with
/// hidden contents count as one layer.
pub fn layers_at_opts(
    doc: &Document,
    page: NodeId,
    pt: Point,
    tol: f64,
    result: BoolResult,
    opts: HitOpts,
    image: ImageCoverage,
) -> Vec<(NodeId, usize)> {
    fn rec(
        doc: &Document,
        id: NodeId,
        pt: Point,
        tol: f64,
        depth: usize,
        result: BoolResult,
        opts: HitOpts,
        image: ImageCoverage,
        out: &mut Vec<(NodeId, usize)>,
    ) {
        let Some(n) = doc.node(id) else { return };
        if !n.visible || n.locked && !opts.locked || depth > 512 {
            return;
        }
        let clips = n.clip && n.kind.is_frame_like();
        // As in `hit_rec`: past the shape of a clipping frame there is only its border.
        if clips {
            let lp = doc.world_transform(id).inverse() * pt;
            if !in_clip_shape(n, lp) {
                if in_frame_shape(n, lp, 0.0) || hits_outer_border(n, lp, tol) {
                    out.push((id, depth));
                }
                return;
            }
        }
        let at = out.len();
        let whole = matches!(n.kind, NodeKind::BooleanOp { .. } | NodeKind::Section { contents_hidden: true });
        if whole {
            if hit_rec(doc, id, pt, tol, depth, result, None, opts, image).is_some() {
                out.push((id, depth));
            }
            return;
        }
        // A repeated group's copies are hit as its layers, top copy first: each layer listed once,
        // in the topmost copy that hits it.
        let copies = n.repeat_shown().map(|_| doc.repeat_points(n, pt));
        // Only copies can list a layer again: those already listed by an earlier copy.
        let mut listed = std::collections::HashSet::new();
        for &p in copies.as_deref().unwrap_or(std::slice::from_ref(&pt)) {
            for c in n.paint_order().rev() {
                let before = out.len();
                rec(doc, c, p, tol, depth + 1, result, opts, image, out);
                if out.len() > before && masked_out_by(doc, n, c, p, result) {
                    out.truncate(before);
                }
                if copies.is_some() && out.len() > before {
                    let hits = out.split_off(before);
                    out.extend(hits.into_iter().filter(|(i, _)| listed.insert(*i)));
                }
            }
        }
        if out.len() > at || hits_node_itself(doc, id, n, pt, tol, false, image) {
            out.insert(at, (id, depth));
        }
    }
    let mut out = Vec::new();
    if let Some(p) = doc.node(page) {
        for c in p.children.iter().rev() {
            let before = out.len();
            rec(doc, *c, pt, tol, 0, result, opts, image, &mut out);
            if out.len() > before && masked_out_by(doc, p, *c, pt, result) {
                out.truncate(before);
            }
        }
    }
    out
}

/// Resolve a clicked leaf to what a plain click selects.
///
/// Figma's rules: top-level frames behave like artboards, so a click selects their direct child;
/// groups select as a whole; when something is already selected, its siblings (and their
/// contents) resolve relative to that context, which is how double-click "enters" groups.
/// `deep` (Cmd-click) selects the leaf itself.
pub fn select_target(doc: &Document, leaf: NodeId, context: &[NodeId], deep: bool) -> NodeId {
    if deep {
        return leaf;
    }
    let target = level_target(doc, leaf, context);
    // A board object is picked whole (a sticky, not its text), unless a layer inside it is selected.
    let mut chain = doc.ancestors(target);
    chain.reverse();
    chain.push(target);
    chain
        .into_iter()
        .find(|c| doc.node(*c).is_some_and(Node::is_board_atom) && !context.iter().any(|s| s != c && doc.is_ancestor(*c, *s)))
        .unwrap_or(target)
}

fn level_target(doc: &Document, leaf: NodeId, context: &[NodeId]) -> NodeId {
    // Chain from the page's child down to the leaf.
    let mut chain: Vec<NodeId> = doc.ancestors(leaf);
    chain.reverse();
    chain.push(leaf);
    // chain[0] is the page.
    let chain: Vec<NodeId> = chain.into_iter().skip(1).collect();
    let Some(top) = chain.first().copied() else { return leaf };
    // Context: if a selected node's parent is in the chain, select that parent's child in the chain.
    let mut best: Option<usize> = None;
    for s in context {
        let Some(parent) = doc.node(*s).and_then(|n| n.parent) else { continue };
        if let Some(pos) = chain.iter().position(|c| *c == parent)
            && pos + 1 < chain.len()
        {
            best = Some(best.map_or(pos + 1, |b: usize| b.max(pos + 1)));
        }
    }
    if let Some(i) = best
        && let Some(id) = chain.get(i)
    {
        return *id;
    }
    let top_is_board = doc.node(top).is_some_and(|n| n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. }));
    if top_is_board && chain.len() > 1 {
        // Sections contain frames: the frame inside a section is the board.
        let is_section = |i: usize| chain.get(i).and_then(|c| doc.node(*c)).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. }));
        let is_board =
            |i: usize| chain.get(i).and_then(|c| doc.node(*c)).is_some_and(|n| n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. }));
        let mut i = 1;
        while is_section(i - 1) && is_board(i) && i + 1 < chain.len() {
            i += 1;
        }
        return chain.get(i).copied().unwrap_or(leaf);
    }
    top
}

/// What a double click on `leaf` selects: one level deeper than the selection, i.e. the layer
/// holding `leaf` just inside the deepest selected layer that holds it (entering groups, frames
/// and boolean groups), or the plain click target when no selected layer holds it.
pub fn enter_target(doc: &Document, leaf: NodeId, selection: &[NodeId]) -> NodeId {
    let mut chain: Vec<NodeId> = doc.ancestors(leaf);
    chain.reverse();
    chain.push(leaf);
    let inner = chain.iter().rposition(|c| selection.contains(c)).and_then(|i| chain.get(i + 1)).copied();
    inner.unwrap_or_else(|| select_target(doc, leaf, selection, false))
}

/// Nodes a marquee over `rect` touches, one level only: the children of `within` (a focus view's
/// frame), or the top-level layers of `page`. Frames are not opened or enclosed here; see
/// [`marquee_select`] for a plain marquee.
pub fn marquee(doc: &Document, page: NodeId, rect: Rect, within: Option<NodeId>) -> Vec<NodeId> {
    let parent = within.unwrap_or(page);
    doc.node(parent).map(|p| marquee_children(doc, p, rect)).unwrap_or_default()
}

/// Nodes under `root` (a page, or a focus view's frame) a Cmd/Ctrl marquee selects: the layers
/// wholly inside the marquee, each at the highest level it can be. A frame, group or instance the
/// marquee only partly covers is looked into; a layer it only partly covers is left out; boolean
/// groups count as one shape.
pub fn marquee_deep(doc: &Document, root: NodeId, rect: Rect) -> Vec<NodeId> {
    fn walk(doc: &Document, parent: NodeId, rect: Rect, depth: usize, out: &mut Vec<NodeId>) {
        let Some(p) = doc.node(parent) else { return };
        for c in marquee_children(doc, p, rect) {
            if marquee_encloses(doc, c, rect) {
                out.push(c);
                continue;
            }
            let opens = doc.node(c).is_some_and(|n| !n.children.is_empty() && !matches!(n.kind, NodeKind::BooleanOp { .. }));
            if opens && depth < 256 {
                walk(doc, c, rect, depth + 1, out);
            } else if opens {
                // Past the depth limit the container stands for the layers it holds.
                out.push(c);
            }
        }
    }
    let mut out = Vec::new();
    walk(doc, root, rect, 0, &mut out);
    out
}

/// Whether layer `id`'s box lies wholly inside the marquee `rect` (edges included).
fn marquee_encloses(doc: &Document, id: NodeId, rect: Rect) -> bool {
    doc.world_bounds(id).is_some_and(|b| rect.contains_rect(b))
}

/// The visible, unlocked children of `p` the marquee touches (see [`marquee_touches`]).
fn marquee_children(doc: &Document, p: &Node, rect: Rect) -> Vec<NodeId> {
    p.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|n| n.visible && !n.locked && marquee_touches(doc, *c, n, rect))).collect()
}

/// The outline a rotated shape is touched by. One line: return the turned box instead
/// (`figcraft_geom::rounded_rect(n.width, n.height, [0.0; 4], 0.0)`) if Figma proves to test that.
fn marquee_outline(n: &Node) -> Option<BezPath> {
    shape_path(n)
}

/// Whether the marquee touches layer `id`: its world box overlaps `rect` (inclusive, so lines and
/// zero-size marquees count) and, for a rotated shape, its outline in page space does too.
fn marquee_touches(doc: &Document, id: NodeId, n: &Node, rect: Rect) -> bool {
    let box_hit = doc.world_bounds(id).is_some_and(|b| b.x0 <= rect.x1 && b.x1 >= rect.x0 && b.y0 <= rect.y1 && b.y1 >= rect.y0);
    if !box_hit
        || !matches!(
            n.kind,
            NodeKind::Rectangle
                | NodeKind::Ellipse { .. }
                | NodeKind::Polygon { .. }
                | NodeKind::Star { .. }
                | NodeKind::Line
                | NodeKind::Vector { .. }
        )
    {
        return box_hit;
    }
    let xf = doc.world_transform(id);
    let [a, b, c, d, e, f] = xf.as_coeffs();
    const EPS: f64 = 1e-9;
    let rotated = !((b.abs() < EPS && c.abs() < EPS) || (a.abs() < EPS && d.abs() < EPS));
    if !rotated {
        return true;
    }
    let det = a * d - b * c;
    if ![a, b, c, d, e, f, det].iter().all(|v| v.is_finite()) || det.abs() < EPS {
        return true;
    }
    marquee_outline(n).is_none_or(|path| path_touches_rect(n, &path, xf, rect))
}

/// Whether the marquee and the shape drawn as local `path` under `xf` share a point: a path end
/// inside the marquee, a path segment crossing a marquee edge, or the marquee inside the filled shape.
fn path_touches_rect(n: &Node, path: &BezPath, xf: figcraft_geom::Affine, rect: Rect) -> bool {
    use figcraft_geom::kurbo::{Line, ParamCurve, PathSeg};
    let inside = |p: Point| p.x >= rect.x0 && p.x <= rect.x1 && p.y >= rect.y0 && p.y <= rect.y1;
    let mut world = path.clone();
    world.apply_affine(xf);
    if world.segments().any(|s| inside(s.start()) || inside(s.end())) {
        return true;
    }
    let (tl, tr, br, bl) = (Point::new(rect.x0, rect.y0), Point::new(rect.x1, rect.y0), Point::new(rect.x1, rect.y1), Point::new(rect.x0, rect.y1));
    let edges = [(tl, tr), (tr, br), (br, bl), (bl, tl)];
    for (p, q) in edges {
        if (q - p).hypot() < 1e-9 {
            continue;
        }
        let line = Line::new(p, q);
        if world.segments().any(|s: PathSeg| s.intersect_line(line).iter().any(|h| (0.0..=1.0).contains(&h.line_t))) {
            return true;
        }
    }
    is_closed(n) && fills_point(n, path, xf.inverse() * tl)
}

/// Whether a marquee takes a touched top-level layer whole, opens it for the layers in it, or skips it.
enum Touch {
    Whole,
    /// The frame the drag started in: the layers in it the marquee touches, or the frame itself
    /// (whole) once the marquee is at the top level.
    Open,
    /// A partly covered frame or section: the layers in it, or the frame itself once the marquee is at the top level.
    Partial,
    Skip,
}

/// Figma's marquee rule (measured in the web app, 2026-11-11): each top-level layer the marquee
/// touches is selected whole, except a frame with children or a section with its contents shown:
/// enclosed by the marquee it is selected itself, otherwise the marquee takes the layers in it that
/// it touches. The frame the drag started in (`start_inside`) is selected only when the marquee also
/// takes another top-level frame (then whole); otherwise only the layers in it the marquee touches.
/// Selecting a frame or section whole keeps the marquee at the top level: no frame opens then, and a
/// partly covered one is selected whole. Components, instances, board items and sections with hidden
/// contents are selected only when enclosed.
pub fn marquee_select(doc: &Document, page: NodeId, rect: Rect, start_inside: Option<NodeId>) -> Vec<NodeId> {
    let Some(page_node) = doc.node(page) else { return Vec::new() };
    let touched = marquee_children(doc, page_node, rect);
    let classified: Vec<(NodeId, Touch, bool)> = touched
        .iter()
        .filter_map(|t| {
            let n = doc.node(*t)?;
            let enclosed = doc.world_bounds(*t).is_some_and(|b| rect.contains(b.origin()) && rect.contains(Point::new(b.x1, b.y1)));
            let container = n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. });
            let opens = match &n.kind {
                NodeKind::Frame | NodeKind::Section { .. } => !n.is_board_atom() && !n.hides_contents() && !n.children.is_empty(),
                _ => false,
            };
            let plain_empty_frame = matches!(n.kind, NodeKind::Frame) && n.children.is_empty() && !n.is_board_atom();
            let act = if start_inside == Some(*t) {
                Touch::Open
            } else if opens {
                if enclosed { Touch::Whole } else { Touch::Partial }
            } else if plain_empty_frame || !(container || n.is_board_atom()) || enclosed {
                Touch::Whole
            } else {
                Touch::Skip
            };
            let whole_container = container && matches!(act, Touch::Whole);
            Some((*t, act, whole_container))
        })
        .collect();
    let top_level_mode = classified.iter().any(|(_, _, whole_container)| *whole_container);
    let mut out = Vec::new();
    for (t, act, _) in &classified {
        match act {
            Touch::Whole => out.push(*t),
            Touch::Open | Touch::Partial if top_level_mode => out.push(*t),
            Touch::Open | Touch::Partial => {
                if let Some(n) = doc.node(*t) {
                    out.extend(marquee_children(doc, n, rect));
                }
            }
            Touch::Skip => {}
        }
    }
    out
}

/// Bounds of a node's outline in page coordinates for snapping (the box corners and centre).
pub fn snap_points(doc: &Document, id: NodeId) -> Vec<Point> {
    let Some(b) = doc.world_bounds(id) else { return vec![] };
    vec![
        Point::new(b.x0, b.y0),
        Point::new(b.x1, b.y0),
        Point::new(b.x1, b.y1),
        Point::new(b.x0, b.y1),
        b.center(),
        Point::new(b.center().x, b.y0),
        Point::new(b.center().x, b.y1),
        Point::new(b.x0, b.center().y),
        Point::new(b.x1, b.center().y),
    ]
}
