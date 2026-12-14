//! SVG import: usvg's normalised tree (CSS, `<use>`, units, inheritance and the like resolved) →
//! an editable frame.
//!
//! - Groups keep their `id` as their name and stay groups; the wrappers SVG needs for a transform,
//!   opacity or filter on a single element merge into that element.
//! - Transforms are baked into the layers (groups follow their children, like everywhere else):
//!   rectangles (with a uniform corner radius), ellipses and lines stay those shapes, rotated or
//!   flipped as needed; anything else, or anything skewed, becomes a vector.
//! - Gradients stay gradients (`gradientTransform`, `reflect`/`repeat`, `href` chains) and patterns
//!   become image fills ([`paint`]); clip paths
//!   become vector masks and masks luminance or alpha masks; filters become drop shadows, inner
//!   shadows and layer blurs ([`fx`]); `mix-blend-mode` and opacity carry over.
//! - Text becomes text layers ([`text`]); images become rectangles with an image fill, and an SVG
//!   image is imported in place.
//!
//! What can't be represented (filters other than shadows and blurs, rotated repeating patterns,
//! nested clip paths) is left out and reported in the import notes. Linked files are never read: only data URIs.

use craft_svg::tree::{self, usvg};

mod css_color;
mod fx;
mod images;
mod paint;
mod shape;
mod text;

#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod css_color_tests;
#[cfg(test)]
mod fx_tests;
#[cfg(test)]
mod hostile_tests;
#[cfg(test)]
mod images_tests;
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod structure_tests;
#[cfg(test)]
mod tile_tests;

use std::collections::{BTreeSet, HashMap, HashSet};

use figcraft_color::{BlendMode, ImageScaleMode, Paint};
use figcraft_doc::{
    Constraints, Document, Effect, HConstraint, MaskType, Node, NodeId, NodeKind, StrokeAlign, StrokeCap, StrokeJoin, VConstraint, VectorNetwork,
    WindingRule,
};
use figcraft_geom::{Affine, BezPath, Point, Rect, Shape};

use paint::Target;
use shape::{Prim, length_scale, place};

#[derive(Debug)]
pub struct ImportError(pub String);

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SVG import failed: {}", self.0)
    }
}

/// An SVG import: the frame holding it and notes on what couldn't be represented.
#[derive(Debug)]
pub struct Imported {
    pub frame: NodeId,
    pub notes: Vec<String>,
}

pub(crate) fn xf(t: usvg::Transform) -> Affine {
    Affine::new([f64::from(t.sx), f64::from(t.ky), f64::from(t.kx), f64::from(t.sy), f64::from(t.tx), f64::from(t.ty)])
}

pub(crate) fn to_bez(p: &usvg::tiny_skia_path::Path) -> BezPath {
    use usvg::tiny_skia_path::PathSegment::*;
    let pt = |p: usvg::tiny_skia_path::Point| (f64::from(p.x), f64::from(p.y));
    let mut b = BezPath::new();
    for s in p.segments() {
        match s {
            MoveTo(a) => b.move_to(pt(a)),
            LineTo(a) => b.line_to(pt(a)),
            QuadTo(c, a) => b.quad_to(pt(c), pt(a)),
            CubicTo(c1, c2, a) => b.curve_to(pt(c1), pt(c2), pt(a)),
            Close => b.close_path(),
        }
    }
    b
}

pub(crate) fn finite(a: Affine) -> bool {
    a.as_coeffs().iter().all(|v| v.is_finite())
}

const MAX_NODES: usize = 100_000;
const MAX_DEPTH: usize = 128;

pub(crate) struct Ctx<'a> {
    pub doc: &'a mut Document,
    count: usize,
    /// Groups made for SVG structure rather than a named `<g>`: merged into their only child.
    anonymous: HashSet<NodeId>,
    notes: BTreeSet<String>,
    fonts: Option<text::Fonts>,
    /// Patterns being drawn into tile images (inside one another).
    pattern_depth: usize,
    /// Tiles drawn so far, by pattern and scale (see [`paint`]'s `render_tile`).
    tiles: HashMap<(*const usvg::Pattern, u64), Option<paint::Tile>>,
    /// The document image key of each embedded image's bytes already added, so an image a
    /// pattern paints on many shapes is hashed once, not once per shape.
    image_keys: HashMap<*const Vec<u8>, String>,
}

impl<'a> Ctx<'a> {
    pub(crate) fn new(doc: &'a mut Document) -> Self {
        Ctx {
            doc,
            count: 0,
            anonymous: HashSet::new(),
            notes: BTreeSet::new(),
            fonts: None,
            pattern_depth: 0,
            tiles: HashMap::new(),
            image_keys: HashMap::new(),
        }
    }

    /// [`add_image`] for `bytes`, once per distinct buffer.
    pub(crate) fn image(&mut self, bytes: std::sync::Arc<Vec<u8>>, w: f64, h: f64) -> String {
        if let Some(k) = self.image_keys.get(&std::sync::Arc::as_ptr(&bytes)) {
            return k.clone();
        }
        let ptr = std::sync::Arc::as_ptr(&bytes);
        let key = add_image(self.doc, bytes, w, h);
        self.image_keys.insert(ptr, key.clone());
        key
    }

    pub(crate) fn full(&self) -> bool {
        self.count >= MAX_NODES
    }

    pub(crate) fn note(&mut self, s: impl Into<String>) {
        self.notes.insert(s.into());
    }

    /// Insert `n` on top of `parent`'s children.
    pub(crate) fn add(&mut self, n: Node, parent: NodeId) -> Option<NodeId> {
        if self.full() {
            return None;
        }
        let id = self.doc.insert(n, parent, None).ok()?;
        self.count += 1;
        Some(id)
    }

    pub(crate) fn group(&mut self, parent: NodeId, name: &str, anonymous: bool) -> Option<NodeId> {
        let n = Node::new(self.doc.alloc_id(), NodeKind::Group, name, 0.0, 0.0);
        let id = self.add(n, parent)?;
        if anonymous {
            self.anonymous.insert(id);
        }
        Some(id)
    }
}

/// A layer name from an SVG `id`: `_xHH_` escapes (written for spaces and punctuation) decoded.
pub(crate) fn layer_name(id: &str, fallback: &str) -> String {
    if id.is_empty() {
        return fallback.to_string();
    }
    let mut out = String::new();
    let mut rest = id;
    while let Some(i) = rest.find("_x") {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let hex = tail.get(2..4).filter(|_| tail.get(4..5) == Some("_"));
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()).map(char::from) {
            Some(c) if !c.is_control() => {
                out.push(c);
                rest = tail.get(5..).unwrap_or("");
            }
            _ => {
                out.push_str("_x");
                rest = tail.get(2..).unwrap_or("");
            }
        }
    }
    out.push_str(rest);
    out
}

fn blend(b: usvg::BlendMode) -> Option<BlendMode> {
    use usvg::BlendMode as B;
    Some(match b {
        B::Normal => return None,
        B::Multiply => BlendMode::Multiply,
        B::Screen => BlendMode::Screen,
        B::Overlay => BlendMode::Overlay,
        B::Darken => BlendMode::Darken,
        B::Lighten => BlendMode::Lighten,
        B::ColorDodge => BlendMode::ColorDodge,
        B::ColorBurn => BlendMode::ColorBurn,
        B::HardLight => BlendMode::HardLight,
        B::SoftLight => BlendMode::SoftLight,
        B::Difference => BlendMode::Difference,
        B::Exclusion => BlendMode::Exclusion,
        B::Hue => BlendMode::Hue,
        B::Saturation => BlendMode::Saturation,
        B::Color => BlendMode::Color,
        B::Luminosity => BlendMode::Luminosity,
    })
}

/// Convert `g`'s children into `parent`; `base` maps `g`'s tree into the frame.
pub(crate) fn children(cx: &mut Ctx, g: &usvg::Group, parent: NodeId, base: Affine, depth: usize) {
    if depth > MAX_DEPTH {
        cx.note(format!("layers nested more than {MAX_DEPTH} deep were left out"));
        return;
    }
    for child in g.children() {
        if cx.full() {
            cx.note(format!("more than {MAX_NODES} layers: the rest was left out"));
            return;
        }
        match child {
            usvg::Node::Group(sub) => group(cx, sub, parent, base, depth + 1),
            usvg::Node::Path(p) => path(cx, p, parent, base),
            usvg::Node::Image(img) => image(cx, img, img.id(), parent, base, depth + 1),
            usvg::Node::Text(t) => text::text(cx, t, parent, base, depth + 1),
        }
    }
}

fn group(cx: &mut Ctx, g: &usvg::Group, parent: NodeId, base: Affine, depth: usize) {
    let world = base * xf(g.abs_transform());
    if depth > MAX_DEPTH || !finite(world) {
        return;
    }
    if g.mask().is_some_and(|m| !m.root().has_children()) {
        // An empty mask hides everything.
        return;
    }
    // `<image id>` arrives as a group (placing it) named by the id around an unnamed image.
    if let [usvg::Node::Image(img)] = g.children()
        && img.id().is_empty()
        && g.clip_path().is_none()
        && g.mask().is_none()
        && g.filters().is_empty()
        && g.opacity().get() >= 1.0
        && g.blend_mode() == usvg::BlendMode::Normal
    {
        image(cx, img, g.id(), parent, base, depth + 1);
        return;
    }
    let effects: Vec<Effect> = if g.filters().is_empty() {
        Vec::new()
    } else {
        fx::effects(g.filters(), world).unwrap_or_else(|| {
            let ids: Vec<&str> = g.filters().iter().map(|f| f.id()).collect();
            cx.note(format!("filter {} isn't a shadow or blur: the layer is drawn without it", ids.join(", ")));
            Vec::new()
        })
    };
    let clip = g.clip_path().filter(|c| !g.filters().is_empty() || !clip_is_noop(c, g, base));
    let mask = g.mask();
    let masked = clip.is_some() || mask.is_some();
    let name = layer_name(g.id(), if masked { "Mask group" } else { "Group" });
    let Some(outer) = cx.group(parent, &name, g.id().is_empty()) else { return };
    if let Some(n) = cx.doc.node_mut(outer) {
        n.opacity = g.opacity().get();
        n.blend = if let Some(b) = blend(g.blend_mode()) {
            b
        } else if g.isolate() {
            BlendMode::Normal
        } else {
            BlendMode::PassThrough
        };
    }
    let mut inner = outer;
    if let Some(c) = clip {
        mask_layer(cx, c.root(), inner, world * xf(c.transform()), MaskType::Vector, depth);
        if c.clip_path().is_some() {
            cx.note("a clip path clipped by another clips by the first only");
        }
        if mask.is_some()
            && let Some(id) = cx.group(inner, "Mask group", true)
        {
            inner = id;
        }
    }
    if let Some(m) = mask {
        let kind = if m.kind() == usvg::MaskType::Alpha { MaskType::Alpha } else { MaskType::Luminance };
        mask_layer(cx, m.root(), inner, world, kind, depth);
        if m.mask().is_some() {
            cx.note("a mask masked by another masks by the first only");
        }
    }
    // Filters apply before clipping and masking: on the content.
    let content = if masked && !effects.is_empty() { cx.group(inner, "Group", true).unwrap_or(inner) } else { inner };
    if let Some(n) = cx.doc.node_mut(content) {
        n.effects = effects;
    }
    children(cx, g, content, base, depth);
    finish(cx, content);
    if inner != content {
        finish(cx, inner);
    }
    if outer != inner {
        finish(cx, outer);
    }
}

/// A clip path or mask's content as the mask layer at the bottom of `parent`.
fn mask_layer(cx: &mut Ctx, root: &usvg::Group, parent: NodeId, base: Affine, kind: MaskType, depth: usize) {
    let Some(id) = cx.group(parent, if kind == MaskType::Vector { "Clip path" } else { "Mask" }, true) else { return };
    if let Some(n) = cx.doc.node_mut(id) {
        n.is_mask = true;
        n.mask_type = kind;
    }
    children(cx, root, id, base, depth + 1);
    finish(cx, id);
}

/// Whether clip path `c` on `g` clips nothing: one rectangle, upright, around all of `g`'s content.
fn clip_is_noop(c: &usvg::ClipPath, g: &usvg::Group, base: Affine) -> bool {
    let [usvg::Node::Path(p)] = c.root().children() else { return false };
    if c.clip_path().is_some() {
        return false;
    }
    let Some(Prim::Rect { rect, radius }) = shape::recognize(&to_bez(p.data()), true) else { return false };
    let cw = base * xf(g.abs_transform()) * xf(c.transform()) * xf(p.abs_transform());
    let [_, b, cc, ..] = cw.as_coeffs();
    if radius > 0.0 || b.abs() > 1e-9 || cc.abs() > 1e-9 {
        return false;
    }
    let clip = figcraft_geom::transform_rect_bbox(cw, rect).inflate(0.01, 0.01);
    let r = g.abs_stroke_bounding_box();
    let content =
        figcraft_geom::transform_rect_bbox(base, Rect::new(f64::from(r.left()), f64::from(r.top()), f64::from(r.right()), f64::from(r.bottom())));
    clip.contains(Point::new(content.x0, content.y0)) && clip.contains(Point::new(content.x1, content.y1))
}

/// Done filling group `id`: drop it when it holds nothing, merge an anonymous one into its only
/// child, else fit it to its children.
pub(crate) fn finish(cx: &mut Ctx, id: NodeId) {
    let Some(n) = cx.doc.node(id) else { return };
    if !matches!(n.kind, NodeKind::Group) {
        return;
    }
    if !n.children.iter().any(|c| cx.doc.node(*c).is_some_and(|k| !k.is_mask)) {
        let _ = cx.doc.remove(id);
        return;
    }
    if let &[child] = n.children.as_slice()
        && cx.anonymous.contains(&id)
        && merge_into_child(cx, id, child)
    {
        return;
    }
    let _ = cx.doc.fit_to_children(id);
}

/// Move anonymous group `id`'s opacity, blend, effects and mask role onto its only `child` and put
/// the child in its place. `false` (nothing changed) when they don't combine.
fn merge_into_child(cx: &mut Ctx, id: NodeId, child: NodeId) -> bool {
    let (Some(g), Some(c)) = (cx.doc.node(id), cx.doc.node(child)) else { return false };
    let plain = |b: BlendMode| matches!(b, BlendMode::Normal | BlendMode::PassThrough);
    if c.is_mask || (!g.effects.is_empty() && !c.effects.is_empty()) || (!plain(g.blend) && !plain(c.blend)) {
        return false;
    }
    let (opacity, blend, effects, is_mask, mask_type) = (g.opacity, g.blend, g.effects.clone(), g.is_mask, g.mask_type);
    let (Some(parent), Some(at)) = (g.parent, cx.doc.index_in_parent(id)) else { return false };
    if cx.doc.reparent(child, parent, Some(at)).is_err() {
        return false;
    }
    let _ = cx.doc.remove(id);
    cx.anonymous.remove(&id);
    if let Some(c) = cx.doc.node_mut(child) {
        c.opacity *= opacity;
        if !plain(blend) {
            c.blend = blend;
        }
        if !effects.is_empty() {
            c.effects = effects;
        }
        if is_mask {
            c.is_mask = true;
            c.mask_type = mask_type;
        }
    }
    true
}

/// Whether a layer of `kind` placed at `transform`, `w` × `h` with corner `radius`, strokes its
/// outline from where path `local` (placed by `world`) starts, and the same way round.
fn starts_alike(kind: &NodeKind, transform: Affine, w: f64, h: f64, radius: f64, local: &BezPath, world: Affine) -> bool {
    let mut n = Node::new(NodeId(0), kind.clone(), "", w, h);
    n.corners.radii = [radius; 4];
    let Some(mut ours) = figcraft_doc::geometry::stroke_geometry(&n) else { return false };
    ours.apply_affine(transform);
    let mut theirs = local.clone();
    theirs.apply_affine(world);
    // Where each starts, and the way its first segment sets off.
    let start = |p: &BezPath| {
        use figcraft_geom::kurbo::ParamCurve as _;
        let seg = p.segments().find(|s| s.start().distance(s.end()) > 1e-9)?;
        let (a, b) = (seg.eval(0.0), seg.eval(1e-3));
        let d = b - a;
        (d.hypot() > 0.0).then(|| (a, d / d.hypot()))
    };
    let tol = 1e-3 * w.max(h).max(1e-9);
    match (start(&ours), start(&theirs)) {
        (Some((a, da)), Some((b, db))) => a.distance(b) <= tol && da.dot(db) > 0.99,
        _ => false,
    }
}

fn path(cx: &mut Ctx, p: &usvg::Path, parent: NodeId, base: Affine) {
    let world = base * xf(p.abs_transform());
    if !p.is_visible() || !finite(world) {
        return;
    }
    let local = to_bez(p.data());
    // A dashed stroke whose every line falls in a gap paints nothing in the file: none here
    // either (a pattern fitted to its lines would show dashes).
    let (fill, stroke) = (p.fill(), p.stroke().filter(|s| paints_any(&local, s)));
    if fill.is_none() && stroke.is_none() && p.stroke().is_some() {
        return;
    }
    let dashed = stroke.is_some_and(|s| s.dasharray().is_some_and(|d| !d.is_empty()));
    // A lone cap where a dash ends right at each line's start has no place in a fitted pattern:
    // that stroke is outlined as the file draws it.
    let cut = stroke.is_some_and(starts_on_a_cut_dash);
    // A dashed stroke's pattern runs from where its path starts: a primitive that starts elsewhere
    // (or runs the other way) would move the dashes, so that path stays a vector.
    let shaped = shape::recognize(&local, stroke.is_none())
        .filter(|_| !cut)
        .and_then(|prim| primitive(prim, world))
        .filter(|(kind, transform, w, h, radius)| !dashed || starts_alike(kind, *transform, *w, *h, *radius, &local, world));
    let (kind, transform, w, h, radius, lines) = match shaped {
        Some((kind, transform, w, h, radius)) => {
            // Rectangles and ellipses close; a line is open.
            let lines = if matches!(kind, NodeKind::Line) { vec![(w, false)] } else { Vec::new() };
            (kind, transform, w, h, radius, lines)
        }
        None => {
            let mut path = local;
            path.apply_affine(world);
            let bb = path.bounding_box();
            if ![bb.x0, bb.y0, bb.x1, bb.y1].iter().all(|v| v.is_finite()) {
                return;
            }
            path.apply_affine(Affine::translate((-bb.x0, -bb.y0)));
            let rule = if fill.is_some_and(|f| f.rule() == usvg::FillRule::EvenOdd) { WindingRule::EvenOdd } else { WindingRule::NonZero };
            let vector = |path: &BezPath, filled: bool| {
                let mut network = VectorNetwork::from_path(path);
                for r in &mut network.regions {
                    r.winding = rule;
                }
                if !filled {
                    network.regions.clear();
                }
                NodeKind::Vector { network: network.into() }
            };
            let at = Affine::translate((bb.x0, bb.y0));
            // Fill closes every subpath; a stroke only those that close themselves. A filled
            // and stroked path with a really open subpath becomes a fill layer and a stroke layer.
            let tol = CLOSE_TOLERANCE * bb.width().max(bb.height());
            let (snapped, closed) = (closed_for_fill(&path, tol, false), closed_for_fill(&path, tol, true));
            let split_fill = fill.is_some() && stroke.is_some() && snapped != closed;
            let stroked = if split_fill {
                &snapped
            } else if fill.is_some() {
                &closed
            } else {
                &path
            };
            // A stroke whose subpaths need different dash offsets can't be one layer's stroke: it
            // becomes its outline, dashed as the file dashes it and painted once as a fill, so
            // where parts overlap is painted once too.
            let outline_it = cut || offsets_differ(stroked, stroke, length_scale(world));
            let outlined = stroke.filter(|_| outline_it).and_then(|s| outlined_stroke(cx, p, s, stroked, at, world));
            if split_fill || outlined.is_some() {
                let mut layers = Vec::with_capacity(2);
                if fill.is_some() {
                    let name = format!("{} fill", layer_name(p.id(), "Vector"));
                    let fill_only = Node::new(cx.doc.alloc_id(), vector(&closed, true), name, bb.width(), bb.height());
                    layers.push(paint_path(cx, p, fill_only, at, world, Paints { fill: true, stroke: false, lines: &[] }));
                }
                match outlined {
                    Some(Some(n)) => layers.push(n),
                    // The stroke falls wholly in gaps: nothing of it to paint.
                    Some(None) => {}
                    None => {
                        let stroke_only = Node::new(cx.doc.alloc_id(), vector(stroked, false), layer_name(p.id(), "Vector"), bb.width(), bb.height());
                        let lines = stroked_lines(stroked);
                        layers.push(paint_path(cx, p, stroke_only, at, world, Paints { fill: false, stroke: true, lines: &lines }));
                    }
                }
                if p.paint_order() == usvg::PaintOrder::StrokeAndFill {
                    layers.reverse();
                }
                for n in layers {
                    cx.add(n, parent);
                }
                return;
            }
            let outline = if fill.is_some() { &closed } else { &path };
            (vector(outline, fill.is_some()), at, bb.width(), bb.height(), 0.0, stroked_lines(outline))
        }
    };
    let fallback = match kind {
        NodeKind::Rectangle => "Rectangle",
        NodeKind::Ellipse { .. } => "Ellipse",
        NodeKind::Line => "Line",
        _ => "Vector",
    };
    let mut n = Node::new(cx.doc.alloc_id(), kind, layer_name(p.id(), fallback), w, h);
    n.corners.radii = [radius; 4];
    let n = paint_path(cx, p, n, transform, world, Paints { fill: true, stroke: stroke.is_some(), lines: &lines });
    cx.add(n, parent);
}

/// Most dashes an outlined stroke is cut into; past that the stroke stays a stroke.
const MAX_OUTLINED_DASHES: f64 = 50_000.0;

/// The stroke `s` of path `p` (`path`, its subpaths in layer coordinates at `at`) as a filled
/// outline layer, dashed as the file dashes it: the file's own dash lengths and phase, the pattern
/// starting again on each subpath, with no fitting to the lines. The pieces are joined into one
/// shape painted with the stroke's paint, so a translucent stroke's overlaps show once, as in the
/// file. Zero-length dashes with round or square caps draw as dots, as in the file. `Some(None)`
/// when every subpath falls in a gap, so there is nothing to paint; `None` when it can't be
/// outlined (a transform that flattens it, or too many dashes) and stays a stroke.
fn outlined_stroke(cx: &mut Ctx, p: &usvg::Path, s: &usvg::Stroke, path: &BezPath, at: Affine, world: Affine) -> Option<Option<Node>> {
    use figcraft_geom::kurbo;
    // Dashed and widened in the file's own coordinates, as the file draws it, then placed: a
    // stretch along one axis stretches the dashes along it too.
    let to_layer = at.inverse() * world;
    if !(to_layer.determinant().abs() > 1e-12 && finite(to_layer)) {
        return None;
    }
    let mut stroked = as_stroked(path);
    stroked.apply_affine(to_layer.inverse());
    let props = stroke_props(s, 1.0, &[]);
    let pattern = file_pattern(s)?;
    let total: f64 = pattern.iter().sum();
    let len = stroked.perimeter(0.05);
    if !len.is_finite() || len / total * pattern.len() as f64 > MAX_OUTLINED_DASHES {
        return None;
    }
    let cap = match props.cap_start {
        StrokeCap::Round => kurbo::Cap::Round,
        StrokeCap::Square => kurbo::Cap::Square,
        _ => kurbo::Cap::Butt,
    };
    let join = match props.join {
        StrokeJoin::Round => kurbo::Join::Round,
        StrokeJoin::Bevel => kurbo::Join::Bevel,
        _ => kurbo::Join::Miter,
    };
    let style = kurbo::Stroke::new(props.weight)
        .with_caps(cap)
        .with_join(join)
        .with_miter_limit(props.miter_limit)
        .with_dashes(f64::from(s.dashoffset()), pattern.clone());
    let mut outlines: Vec<BezPath> = Vec::new();
    // Dashes laid out over all subpaths: each restarts the pattern, so many short ones can add up
    // past what the length alone allows.
    let mut budget = MAX_OUTLINED_DASHES;
    for sub in figcraft_geom::split_subpaths(&stroked) {
        let spans = dash_spans(&pattern, f64::from(s.dashoffset()), sub.perimeter(0.05), &mut budget)?;
        outlines.push(kurbo::stroke(sub.iter(), &style, &kurbo::StrokeOpts::default(), 0.01));
        // A dash with no length on the line draws only its caps, a dot the outliner leaves out:
        // drawn here where the file's own pattern puts it.
        if matches!(props.cap_start, StrokeCap::Round | StrokeCap::Square) {
            outlines.extend(cap_dots(&sub, spans.filter(|d| d.dot).map(|d| d.from), props.weight, props.cap_start));
        }
    }
    for o in &mut outlines {
        o.apply_affine(to_layer);
    }
    let (mut outline, rule) = match figcraft_pathops::boolean(&outlines, figcraft_doc::BoolOp::Union) {
        Ok(u) => (u, WindingRule::EvenOdd),
        Err(_) => (outlines.iter().flat_map(|o| o.elements().iter().copied()).collect(), WindingRule::NonZero),
    };
    // Every subpath in a gap: the file paints no stroke, and nor does the import.
    if outline.elements().is_empty() {
        return Some(None);
    }
    let ob = outline.bounding_box();
    if ![ob.x0, ob.y0, ob.x1, ob.y1].iter().all(|v| v.is_finite()) {
        return None;
    }
    outline.apply_affine(Affine::translate((-ob.x0, -ob.y0)));
    let mut network = VectorNetwork::from_path(&outline);
    for r in &mut network.regions {
        r.winding = rule;
    }
    let mut n = Node::new(cx.doc.alloc_id(), NodeKind::Vector { network: network.into() }, layer_name(p.id(), "Vector"), ob.width(), ob.height());
    n.transform = at * Affine::translate((ob.x0, ob.y0));
    n.strokes.clear();
    let target = Target { to_node: n.transform.inverse() * world, size: (n.width, n.height) };
    n.fills = paint::paint(cx, s.paint(), s.opacity().get(), target).into_iter().collect();
    Some(Some(n))
}

/// The dash pattern of stroke `s` as the file gives it, an odd list written out twice (as it
/// repeats). `None` for no pattern or one that can't be drawn.
fn file_pattern(s: &usvg::Stroke) -> Option<Vec<f64>> {
    let listed: Vec<f64> = s.dasharray()?.iter().map(|v| f64::from(*v)).collect();
    let pattern = if listed.len() % 2 == 1 { [&listed[..], &listed[..]].concat() } else { listed };
    let total: f64 = pattern.iter().sum();
    (total > 0.0 && total.is_finite() && pattern.iter().all(|d| d.is_finite() && *d >= 0.0)).then_some(pattern)
}

/// One dash of a pattern along a line, in arc length (cut to the line); `dot` for one with no
/// length left on the line (a zero-length dash, or one the offset ends right at the line's start),
/// which draws only its caps.
struct DashSpan {
    from: f64,
    to: f64,
    dot: bool,
}

/// The dashes `pattern` started `offset` into it puts along a line `len` long, as SVG lays them
/// out, in order: from the line's start, with no fitting. The interval the start falls in (or
/// that ends right at it) is placed cut to the line; after it, none from the line's end on. Each
/// call spends its share of `budget` (the intervals it can lay out); `None`, spending nothing,
/// when that is more than is left or the line can't be measured.
fn dash_spans<'a>(pattern: &'a [f64], offset: f64, len: f64, budget: &mut f64) -> Option<impl Iterator<Item = DashSpan> + 'a> {
    let total: f64 = pattern.iter().sum();
    if !(total > 0.0 && len.is_finite() && len >= 0.0) {
        return None;
    }
    let cost = (len / total + 1.0) * pattern.len() as f64;
    if cost > *budget {
        return None;
    }
    *budget -= cost;
    let mut pos = -(if offset.is_finite() { offset.rem_euclid(total) } else { 0.0 });
    let mut i = 0;
    Some(std::iter::from_fn(move || {
        while pos < len || pos <= 0.0 {
            let (start, d, dash) = (pos, pattern.get(i % pattern.len()).copied().unwrap_or(0.0), i % 2 == 0);
            pos += d;
            i += 1;
            if dash && start + d >= -DASH_EPSILON {
                let (from, to) = (start.max(0.0), (start + d).min(len));
                return Some(DashSpan { from, to: to.max(from), dot: to - from <= DASH_EPSILON });
            }
        }
        None
    }))
}

/// How near (in the file's units) a dash's end may come to a line's start and still meet it.
const DASH_EPSILON: f64 = 1e-9;

/// Whether stroke `s` starts each line right at the end of a dash with some length, which the file
/// draws as a lone cap (round or square) that a stroke fitted to its lines leaves out.
fn starts_on_a_cut_dash(s: &usvg::Stroke) -> bool {
    let Some(pattern) = file_pattern(s).filter(|_| matches!(s.linecap(), usvg::LineCap::Round | usvg::LineCap::Square)) else {
        return false;
    };
    let offset = f64::from(s.dashoffset());
    let phase = if offset.is_finite() { offset.rem_euclid(pattern.iter().sum()) } else { 0.0 };
    // Where each dash ends, from the pattern's start ([`dash_spans`] cuts a dash ending at the
    // phase to a dot).
    let mut end = 0.0;
    pattern.iter().enumerate().any(|(i, d)| {
        end += d;
        i % 2 == 0 && *d > 0.0 && (end - phase).abs() <= DASH_EPSILON
    })
}

/// Whether stroke `s` paints anything along `path` (in the file's own coordinates) by its own dash
/// pattern: a dash with some length on a line, or a dot where its caps draw one. A stroke without
/// a pattern always does; so does one too finely dashed to lay out.
fn paints_any(path: &BezPath, s: &usvg::Stroke) -> bool {
    let Some(pattern) = file_pattern(s) else { return true };
    let dots = matches!(s.linecap(), usvg::LineCap::Round | usvg::LineCap::Square);
    // One budget for every line: past it the rest isn't laid out, and the stroke counts as painted.
    let mut budget = MAX_OUTLINED_DASHES;
    figcraft_geom::split_subpaths(&as_stroked(path)).iter().any(|sub| {
        match dash_spans(&pattern, f64::from(s.dashoffset()), sub.perimeter(0.05), &mut budget) {
            Some(mut spans) => spans.any(|d| if d.dot { dots } else { d.to - d.from > DASH_EPSILON }),
            None => true,
        }
    })
}

/// The caps zero-length dashes draw at arc lengths `ats` (in order) along `sub`, for a stroke
/// `width` wide: a disc for round caps, a square along the line for square ones. One walk along
/// the path, each segment measured once.
fn cap_dots(sub: &BezPath, ats: impl IntoIterator<Item = f64>, width: f64, cap: StrokeCap) -> Vec<BezPath> {
    use figcraft_geom::kurbo::{Circle, ParamCurve as _, ParamCurveArclen as _};
    let r = width / 2.0;
    let mut segs = sub.segments().map(|seg| (seg, seg.arclen(1e-3)));
    let Some(mut cur) = segs.next() else { return Vec::new() };
    let mut acc = 0.0;
    let mut out = Vec::new();
    for at in ats {
        // On to the segment `at` falls in (the last one keeps what runs past its end).
        while at > acc + cur.1 {
            let Some(next) = segs.next() else { break };
            acc += cur.1;
            cur = next;
        }
        let (seg, l) = cur;
        let t = if l > 0.0 { seg.inv_arclen((at - acc).clamp(0.0, l), 1e-3) } else { 0.0 };
        let p = seg.eval(t);
        if cap == StrokeCap::Round {
            out.push(Circle::new(p, r).to_path(0.01));
            continue;
        }
        let d = seg.eval((t + 1e-4).min(1.0)) - seg.eval((t - 1e-4).max(0.0));
        let u = if d.hypot() > 0.0 { d / d.hypot() } else { figcraft_geom::Vec2::new(1.0, 0.0) };
        let (a, n) = (u * r, u.turn_90() * r);
        let mut sq = BezPath::new();
        sq.move_to(p - a - n);
        sq.line_to(p + a - n);
        sq.line_to(p + a + n);
        sq.line_to(p - a + n);
        sq.close_path();
        out.push(sq);
    }
    out
}

/// Which of a path's paints a layer takes, and the lines its stroke follows (see
/// [`stroke_props`]).
#[derive(Clone, Copy)]
struct Paints<'a> {
    fill: bool,
    stroke: bool,
    lines: &'a [(f64, bool)],
}

/// Layer `n` of path `p` placed at `transform`, with the path's fill and / or stroke.
fn paint_path(cx: &mut Ctx, p: &usvg::Path, mut n: Node, transform: Affine, world: Affine, paints: Paints) -> Node {
    n.transform = transform;
    let target = Target { to_node: transform.inverse() * world, size: (n.width, n.height) };
    n.fills = p.fill().filter(|_| paints.fill).and_then(|f| paint::paint(cx, f.paint(), f.opacity().get(), target)).into_iter().collect();
    n.strokes.clear();
    if let Some(s) = p.stroke().filter(|_| paints.stroke) {
        n.strokes = paint::paint(cx, s.paint(), s.opacity().get(), target).into_iter().collect();
        n.stroke = stroke_props(s, length_scale(world), paints.lines);
        // A stroke painted under the fill shows only its outer half.
        if p.paint_order() == usvg::PaintOrder::StrokeAndFill && !n.fills.is_empty() && figcraft_doc::geometry::is_closed(&n) {
            n.stroke.align = StrokeAlign::Outside;
            n.stroke.weight /= 2.0;
        }
    }
    n
}

/// How far (as a share of the path's larger side) a subpath may end from its start and still be
/// closed onto it: exporters that round coordinates leave closed outlines this far apart.
const CLOSE_TOLERANCE: f64 = 1e-3;

/// `path` with the subpaths that end within `tol` of their start closed onto it and, with `all`
/// (SVG fills every subpath as if closed), every other subpath that can enclose an area (two or
/// more segments, or one curve) closed with a straight segment.
fn closed_for_fill(path: &BezPath, tol: f64, all: bool) -> BezPath {
    use figcraft_geom::kurbo::PathEl;
    let mut out = BezPath::new();
    let mut sub: Vec<PathEl> = Vec::new();
    let flush = |sub: &mut Vec<PathEl>, out: &mut BezPath| {
        let start = match sub.first() {
            Some(PathEl::MoveTo(p)) => *p,
            _ => {
                sub.clear();
                return;
            }
        };
        let open = !matches!(sub.last(), Some(PathEl::ClosePath));
        let segments = sub.len() - 1;
        let curve = matches!(sub.last(), Some(PathEl::QuadTo(..) | PathEl::CurveTo(..)));
        if open && (segments >= 2 || curve) {
            let near = sub.last().and_then(|e| e.end_point()).is_some_and(|end| (end - start).hypot() <= tol);
            if near && let Some(last) = sub.last_mut() {
                match last {
                    PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => *p = start,
                    PathEl::MoveTo(_) | PathEl::ClosePath => {}
                }
            }
            if near || all {
                sub.push(PathEl::ClosePath);
            }
        }
        for e in sub.drain(..) {
            out.push(e);
        }
    };
    for e in path.elements() {
        if matches!(e, PathEl::MoveTo(_)) {
            flush(&mut sub, &mut out);
        }
        sub.push(*e);
    }
    flush(&mut sub, &mut out);
    out
}

/// A recognised primitive placed by `world`: its kind, transform, size and corner radius. `None`
/// when `world` would skew it (or stretch its rounded corners).
fn primitive(prim: Prim, world: Affine) -> Option<(NodeKind, Affine, f64, f64, f64)> {
    match prim {
        Prim::Rect { rect, radius } => {
            let (t, w, h) = place(world, rect.origin(), rect.width(), rect.height())?;
            let (fx, fy) = (w / rect.width(), h / rect.height());
            if radius > 0.0 && (fx - fy).abs() > 1e-6 * fx.max(fy) {
                return None;
            }
            Some((NodeKind::Rectangle, t, w, h, radius * fx))
        }
        Prim::Ellipse(rect) => {
            let (t, w, h) = place(world, rect.origin(), rect.width(), rect.height())?;
            Some((NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, t, w, h, 0.0))
        }
        Prim::Line(a, b) => {
            let (a, b) = (world * a, world * b);
            let d = b - a;
            let len = d.hypot();
            (len > 1e-9 && len.is_finite()).then(|| (NodeKind::Line, Affine::translate(a.to_vec2()) * Affine::rotate(d.atan2()), len, 0.0, 0.0))
        }
    }
}

/// The stroke of `s` on a layer whose lengths `world` scales by `k`, stroking `lines` (each
/// subpath's length on the layer and whether it closes; none for outlines that all close). A dash
/// offset is converted for each line's own fit of the pattern ([`dash_offset`]); should the lines
/// need different ones, the longest line's is taken (see [`offsets_differ`]: such paths are
/// outlined first).
pub(crate) fn stroke_props(s: &usvg::Stroke, k: f64, lines: &[(f64, bool)]) -> figcraft_doc::StrokeProps {
    let cap = match s.linecap() {
        usvg::LineCap::Round => StrokeCap::Round,
        usvg::LineCap::Square => StrokeCap::Square,
        usvg::LineCap::Butt => StrokeCap::None,
    };
    let dashes: Vec<f64> = s.dasharray().unwrap_or(&[]).iter().map(|v| f64::from(*v) * k).collect();
    let phase = f64::from(s.dashoffset()) * k;
    let longest = lines.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, true));
    let offset = dash_offset(&dashes, phase, longest.0, longest.1);
    figcraft_doc::StrokeProps {
        weight: f64::from(s.width().get()) * k,
        align: StrokeAlign::Center,
        cap_start: cap,
        cap_end: cap,
        join: match s.linejoin() {
            usvg::LineJoin::Round => StrokeJoin::Round,
            usvg::LineJoin::Bevel => StrokeJoin::Bevel,
            _ => StrokeJoin::Miter,
        },
        miter_limit: f64::from(s.miterlimit().get()),
        // Square-capped dashes are the dash cap that draws a zero-length dash as a square dot.
        dash_cap: (cap == StrokeCap::Square && !dashes.is_empty()).then_some(StrokeCap::Square),
        dashes,
        dash_offset: offset,
        ..Default::default()
    }
}

/// The dash offset of a stroke along a line `len` long (`closed` when it closes on itself) whose
/// `stroke-dashoffset` is `offset` into `dashes`. A closed outline runs the pattern as it is from
/// its start, so that is the offset itself. An open line fits the pattern to its length, scaled,
/// and starts half its first dash in by itself ([`figcraft_pathops::width::line_dashes`]), so the
/// offset is the same share of the fitted pattern, less that half dash (no offset at all leaves it
/// to that fit, as a line without one always drew). Within one fitted pattern, and 0 for a solid
/// stroke or an offset that is no number.
pub(crate) fn dash_offset(dashes: &[f64], offset: f64, len: f64, closed: bool) -> f64 {
    OffsetFit::new(dashes, offset).map_or(0.0, |fit| fit.on(len, closed))
}

/// What [`dash_offset`] needs of a dash pattern and offset, read from the pattern once so that
/// each line's offset then takes no more than its length.
struct OffsetFit {
    /// One pattern's length (odd patterns draw repeated: one pattern is the list twice over).
    total: f64,
    /// The first dash.
    first: f64,
    offset: f64,
}

impl OffsetFit {
    /// `None` for a solid stroke, a pattern that can't be drawn or an offset that is no number
    /// or none, whose lines all take offset 0.
    fn new(dashes: &[f64], offset: f64) -> Option<Self> {
        let listed: f64 = dashes.iter().sum();
        let total = if dashes.len() % 2 == 1 { listed * 2.0 } else { listed };
        let drawable = total > 0.0 && total.is_finite() && dashes.iter().all(|d| d.is_finite() && *d >= 0.0);
        (drawable && offset.is_finite() && offset != 0.0).then(|| Self { total, first: dashes.first().copied().unwrap_or(0.0), offset })
    }

    /// The offset on a line `len` long, `closed` when it closes on itself.
    fn on(&self, len: f64, closed: bool) -> f64 {
        let scale = figcraft_pathops::width::line_scale(len, closed, self.total);
        let fitted_total = self.total * scale;
        if !(fitted_total > 0.0 && fitted_total.is_finite()) {
            return 0.0;
        }
        // An open line starts half its first dash in by itself ([`line_dashes`]); a closed one
        // (or one with no length) at its start.
        //
        // [`line_dashes`]: figcraft_pathops::width::line_dashes
        let own = if !closed && len > 1e-9 { self.first * scale / 2.0 } else { 0.0 };
        let o = (self.offset * fitted_total / self.total - own).rem_euclid(fitted_total);
        // A hair either side of a whole pattern (rounding in the file) is none.
        if o < 1e-3 || fitted_total - o < 1e-3 { 0.0 } else { o }
    }
}

/// Each subpath of `path` with its length and whether it closes, as [`stroke_props`] takes them.
fn stroked_lines(path: &BezPath) -> Vec<(f64, bool)> {
    use figcraft_geom::kurbo::Shape as _;
    figcraft_geom::split_subpaths(path).iter().map(|sub| (sub.perimeter(0.05), closes(sub))).collect()
}

/// Whether subpath `sub` is stroked as a closed loop once it is a layer: it ends in a close, or
/// (as `VectorNetwork::from_path` reads it) two or more segments bring it back to its start.
fn closes(sub: &BezPath) -> bool {
    use figcraft_geom::kurbo::PathEl;
    let els = sub.elements();
    if matches!(els.last(), Some(PathEl::ClosePath)) {
        return true;
    }
    let start = match els.first() {
        Some(PathEl::MoveTo(p)) => *p,
        _ => return false,
    };
    let segments = els.iter().filter(|e| !matches!(e, PathEl::MoveTo(_))).count();
    segments >= 2 && els.last().and_then(|e| e.end_point()).is_some_and(|end| (end - start).hypot() <= 1e-6)
}

/// `path` with each subpath that [`closes`] without a close given one, as its layer strokes it.
fn as_stroked(path: &BezPath) -> BezPath {
    use figcraft_geom::kurbo::PathEl;
    let mut out = BezPath::new();
    for sub in figcraft_geom::split_subpaths(path) {
        let add = closes(&sub) && !matches!(sub.elements().last(), Some(PathEl::ClosePath));
        out.extend(sub.elements().iter().copied());
        if add {
            out.close_path();
        }
    }
    out
}

/// Whether the subpaths of `path` need different dash offsets for stroke `s` (on a layer whose
/// lengths are scaled by `k`; see [`dash_offset`]): a closed outline and an open line, or open
/// lines that fit the pattern differently, mostly do, and a layer has one. Stops at the first
/// that differs.
fn offsets_differ(path: &BezPath, s: Option<&usvg::Stroke>, k: f64) -> bool {
    let Some(s) = s.filter(|s| s.dasharray().is_some_and(|d| !d.is_empty()) && s.dashoffset() != 0.0) else {
        return false;
    };
    let dashes: Vec<f64> = s.dasharray().unwrap_or(&[]).iter().map(|v| f64::from(*v) * k).collect();
    // The pattern is read once; each subpath then takes only its own length.
    let Some(fit) = OffsetFit::new(&dashes, f64::from(s.dashoffset()) * k) else { return false };
    let mut first = None;
    figcraft_geom::split_subpaths(path).iter().any(|sub| {
        let Some(&(len, closed)) = stroked_lines(sub).first() else { return false };
        let o = fit.on(len, closed);
        (*first.get_or_insert(o) - o).abs() >= 1e-3
    })
}

fn image(cx: &mut Ctx, img: &usvg::Image, id: &str, parent: NodeId, base: Affine, depth: usize) {
    let world = base * xf(img.abs_transform());
    if !img.is_visible() || !finite(world) {
        return;
    }
    let bytes = match img.kind() {
        usvg::ImageKind::PNG(b) | usvg::ImageKind::JPEG(b) | usvg::ImageKind::GIF(b) | usvg::ImageKind::WEBP(b) => b.clone(),
        usvg::ImageKind::SVG(tree) => {
            // A nested SVG document: imported in place.
            if let Some(g) = cx.group(parent, &layer_name(id, "Image"), id.is_empty()) {
                children(cx, tree.root(), g, world, depth + 1);
                finish(cx, g);
            }
            return;
        }
    };
    let size = img.size();
    let (iw, ih) = (f64::from(size.width()), f64::from(size.height()));
    let (transform, w, h) = place(world, Point::ZERO, iw, ih).unwrap_or((world, iw, ih));
    let hash = cx.image(bytes, iw, ih);
    let mut n = Node::new(cx.doc.alloc_id(), NodeKind::Rectangle, layer_name(id, "Image"), w, h);
    n.transform = transform;
    let mut fill = Paint::image(hash, ImageScaleMode::Fill);
    // usvg sizes the box to the picture (`meet` and `slice` are in the transform), so a box of
    // another shape is `preserveAspectRatio="none"`: the picture stretched edge to edge. A Fill
    // would keep its shape and crop it; a crop of the whole picture stretches it.
    if (w * ih - h * iw).abs() > 1e-6 * (w * ih).max(h * iw)
        && let figcraft_color::PaintKind::Image(ip) = &mut fill.kind
    {
        ip.scale_mode = ImageScaleMode::Crop;
        ip.crop = Some(Affine::IDENTITY.as_coeffs());
    }
    n.fills = vec![fill];
    cx.add(n, parent);
}

/// Store image `bytes` (`w × h` pixels) in `doc`; returns its key.
pub(crate) fn add_image(doc: &mut Document, bytes: std::sync::Arc<Vec<u8>>, w: f64, h: f64) -> String {
    let hash = simple_hash(&bytes);
    doc.images.insert(hash.clone(), figcraft_doc::ImageData::new(bytes, w.round().max(1.0) as u32, h.round().max(1.0) as u32));
    hash
}

fn simple_hash(b: &[u8]) -> String {
    // FNV-1a 128 (two lanes); the format crate re-keys by sha256 on save if needed.
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for (i, x) in b.iter().enumerate() {
        h1 ^= u64::from(*x);
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h2 ^= u64::from(*x).wrapping_add(i as u64);
        h2 = h2.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h1:016x}{h2:016x}")
}

fn options(data: &[u8], images: &images::Embedded) -> usvg::Options<'static> {
    // Only data URIs, within budgets: an opened or pasted SVG never pulls other files off the disk
    // and never expands without limit.
    let mut o = usvg::Options { image_href_resolver: images.resolver(), ..Default::default() };
    if data.windows(4).any(|w| w == b"text") {
        text::prepare(&mut o);
    }
    o
}

/// Length of the `<!...>` declaration at the start of `s`, skipping `>` inside quotes and an
/// internal subset (`[ ... ]`).
fn doctype_end(s: &str) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0u32;
    let mut skip_to = 0;
    for (i, c) in s.char_indices() {
        if i < skip_to {
            continue;
        }
        if quote.is_none() && depth > 0 {
            // Comments and processing instructions in the subset may hold quotes and brackets.
            let rest = &s[i..];
            let close = if rest.starts_with("<!--") {
                Some("-->")
            } else if rest.starts_with("<?") {
                Some("?>")
            } else {
                None
            };
            if let Some(close) = close {
                let len = rest.find(close)? + close.len();
                skip_to = i + len;
                continue;
            }
        }
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[') => depth += 1,
            (None, ']') => depth = depth.saturating_sub(1),
            (None, '>') if depth == 0 => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// Whether `text` (from the clipboard, say) is an SVG document: `<svg` after an optional byte
/// order mark, XML declaration, comments, doctype and whitespace.
pub fn looks_like_svg(text: &str) -> bool {
    let mut s = text.trim_start_matches('\u{feff}').trim_start();
    for _ in 0..64 {
        if s.starts_with("<svg") {
            return true;
        }
        let end = if s.starts_with("<?") {
            s.find("?>").map(|i| i + 2)
        } else if s.starts_with("<!--") {
            s.find("-->").map(|i| i + 3)
        } else if s.starts_with("<!") {
            doctype_end(s)
        } else {
            None
        };
        match end.and_then(|e| s.get(e..)) {
            Some(rest) => s = rest.trim_start(),
            None => return false,
        }
    }
    false
}

/// The input byte budget shared by SVG file imports and clipboard documents.
pub fn svg_input_byte_limit() -> usize {
    tree::Limits::default().bytes
}

/// Import SVG bytes as a new frame under `parent` at `(x, y)`. Returns the frame id.
pub fn import_svg(doc: &mut Document, data: &[u8], parent: NodeId, x: f64, y: f64, name: &str) -> Result<NodeId, ImportError> {
    import_svg_with_notes(doc, data, parent, x, y, name).map(|i| i.frame)
}

/// [`import_svg`], with notes on what couldn't be represented.
pub fn import_svg_with_notes(doc: &mut Document, data: &[u8], parent: NodeId, x: f64, y: f64, name: &str) -> Result<Imported, ImportError> {
    // A design can reference many different sprite sheets. Their decodes are sequential and
    // the document retains the encoded originals. Each individual decode still has its own cap.
    let limits = tree::Limits { embedded_raster_pixels: 64_000_000, ..tree::Limits::default() };
    import_within(doc, data, parent, x, y, name, limits)
}

fn import_within(doc: &mut Document, data: &[u8], parent: NodeId, x: f64, y: f64, name: &str, limits: tree::Limits) -> Result<Imported, ImportError> {
    // SVGZ is unpacked here, within a budget, so every check below sees the real document.
    let text = craft_svg::svgz::text(data, limits.bytes).map_err(|e| ImportError(e.to_string()))?;
    // usvg reads neither `color()` nor `color-mix()`: they are resolved first.
    let (data, color_notes) = match css_color::resolve(text.as_bytes(), doc.color_profile) {
        Some((resolved, notes)) => (resolved, notes),
        None => (text.into_owned().into_bytes(), Vec::new()),
    };
    let images = images::Embedded::new(limits);
    let tree = tree::parse(&data, &limits, &options(&data, &images)).map_err(|e| ImportError(e.to_string()))?;
    let size = tree.size();
    let frame =
        doc.create(parent, NodeKind::Frame, name, x, y, f64::from(size.width()), f64::from(size.height())).map_err(|e| ImportError(e.to_string()))?;
    if let Some(f) = doc.node_mut(frame) {
        f.fills.clear();
    }
    let mut cx = Ctx::new(doc);
    color_notes.into_iter().for_each(|n| cx.note(n));
    images.report(&mut cx);
    children(&mut cx, tree.root(), frame, Affine::IDENTITY, 0);
    // The drawing stretches with its frame, as the SVG does with its viewport.
    let scale = Constraints { horizontal: HConstraint::Scale, vertical: VConstraint::Scale };
    for c in cx.doc.node(frame).map(|f| f.children.clone()).unwrap_or_default() {
        if let Some(n) = cx.doc.node_mut(c) {
            n.constraints = scale;
        }
    }
    Ok(Imported { frame, notes: cx.notes.into_iter().collect() })
}
