//! Arrange: align, distribute, tidy, z-order, flips, rotations and numeric transforms.

use std::collections::{BTreeSet, HashMap};

use figcraft_color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{
    Document, EffectKind, LetterSpacing, LineHeight, Node, NodeId, NodeKind, RegionPaintSpace, Sizing, TextAutoResize, TextData, TextStyle,
    VectorNetwork,
};
use figcraft_geom::{Affine, Point, Rect};
use serde_json::{Value, json};

use super::edit::{roots, z_sorted};
use super::{CommandSpec, ok};
use crate::params::{boolean, get, id_of, num, num_or, req_id, req_num, req_targets, string};
use crate::{Result, Session, bad, spec};

const ALIGN_PARAMS: &str = "{ids?, perParent? (each layer to its own parent frame, as Shift with the align buttons)} (in vector edit mode without ids: the selected points, and nothing moves with none selected)";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("align.left", "Align left", ALIGN_PARAMS, true, |s, p| align(s, p, Al::Left)),
        spec!("align.hcenter", "Align horizontal centers", ALIGN_PARAMS, true, |s, p| align(s, p, Al::HCenter)),
        spec!("align.right", "Align right", ALIGN_PARAMS, true, |s, p| align(s, p, Al::Right)),
        spec!("align.top", "Align top", ALIGN_PARAMS, true, |s, p| align(s, p, Al::Top)),
        spec!("align.vcenter", "Align vertical centers", ALIGN_PARAMS, true, |s, p| align(s, p, Al::VCenter)),
        spec!("align.bottom", "Align bottom", ALIGN_PARAMS, true, |s, p| align(s, p, Al::Bottom)),
        spec!(
            "distribute.horizontal",
            "Distribute horizontal spacing",
            "{ids?, spacing?} (in vector edit mode without ids: the selected points, and nothing moves with none selected)",
            true,
            |s, p| distribute(s, p, true)
        ),
        spec!(
            "distribute.vertical",
            "Distribute vertical spacing",
            "{ids?, spacing?} (in vector edit mode without ids: the selected points, and nothing moves with none selected)",
            true,
            |s, p| distribute(s, p, false)
        ),
        spec!(
            "arrange.spacing",
            "Spacing",
            "{ids?, horizontal?, vertical?, between?, fromGesture?} (page units; between [before, after] sets the gap between two neighbouring layers only, keeping the others; fromGesture uses the interaction snapshot)",
            true,
            spacing
        ),
        spec!("arrange.tidy", "Tidy up", "{ids?, spacing?}", true, tidy),
        spec!(
            "arrange.reorder",
            "Reorder selection",
            "{ids?, source, target, marked?, swap?, fromGesture?} (insert at target's visual slot; marked: other layers moved with source as one block; no hierarchy changes)",
            true,
            reorder
        ),
        spec!("arrange.packH", "Pack horizontal", "{ids?}", true, |s, p| pack(s, p, true)),
        spec!("arrange.packV", "Pack vertical", "{ids?}", true, |s, p| pack(s, p, false)),
        spec!("arrange.roundToPixels", "Round to pixels", "{ids?}", true, round_px),
        spec!("arrange.front", "Bring to front", "{ids?}", true, |s, p| zorder(s, p, Z::Front)),
        spec!("arrange.forward", "Bring forward", "{ids?}", true, |s, p| zorder(s, p, Z::Forward)),
        spec!("arrange.backward", "Send backward", "{ids?}", true, |s, p| zorder(s, p, Z::Backward)),
        spec!("arrange.back", "Send to back", "{ids?}", true, |s, p| zorder(s, p, Z::Back)),
        spec!("object.flipH", "Flip horizontal", "{ids?} (in vector edit mode without ids: the selected points)", true, |s, p| flip(s, p, true)),
        spec!("object.flipV", "Flip vertical", "{ids?} (in vector edit mode without ids: the selected points)", true, |s, p| flip(s, p, false)),
        spec!("object.rotate180", "Rotate 180°", "{ids?} (in vector edit mode without ids: the selected points)", true, |s, p| rotate_by(
            s, p, 180.0
        )),
        spec!("object.rotateLeft", "Rotate 90° left", "{ids?} (in vector edit mode without ids: the selected points)", true, |s, p| rotate_by(
            s, p, 90.0
        )),
        spec!("object.rotateRight", "Rotate 90° right", "{ids?} (in vector edit mode without ids: the selected points)", true, |s, p| {
            rotate_by(s, p, -90.0)
        }),
        spec!("transform.move", "Move", "{ids?, dx, dy}  (page units)", true, |s, p| {
            let (dx, dy) = (num_or(p, "dx", 0.0), num_or(p, "dy", 0.0));
            let ids = req_targets("transform.move", s, p)?;
            let doc = s.doc_mut()?;
            let ids = roots(doc, &ids);
            for &i in &ids {
                move_world(doc, i, dx, dy)?;
            }
            if (dx, dy) != (0.0, 0.0) {
                crate::board::stack_drops(doc, &ids, &ids);
            }
            ok()
        }),
        spec!("transform.moveTo", "Move to", "{ids?, x, y} (page coordinates of the selection's top-left)", true, |s, p| {
            let ids = req_targets("transform.moveTo", s, p)?;
            let doc = s.doc_mut()?;
            let ids = roots(doc, &ids);
            let b = doc.bounds_of(&ids).ok_or_else(|| bad("transform.moveTo", "nothing to move"))?;
            let (dx, dy) = (num_or(p, "x", b.x0) - b.x0, num_or(p, "y", b.y0) - b.y0);
            for i in ids {
                move_world(doc, i, dx, dy)?;
            }
            ok()
        }),
        spec!(
            "transform.rotate",
            "Rotate",
            "{ids?, degrees, cx?, cy? (pivot, page coords; default the selection's rotation origin, else its centre)}",
            true,
            |s, p| {
                let deg = req_num("transform.rotate", p, "degrees")?;
                let ids = req_targets("transform.rotate", s, p)?;
                let c = turn_pivot(s, &ids)?.unwrap_or_default();
                let pivot = Point::new(num_or(p, "cx", c.x), num_or(p, "cy", c.y));
                let doc = s.doc_mut()?;
                for i in roots(doc, &ids) {
                    rotate_world(doc, i, pivot, deg)?;
                }
                ok()
            }
        ),
        spec!(
            "transform.rotationOrigin",
            "Move rotation origin",
            "{on? (default: toggles)} — shows the selection's rotation origin to drag (Escape hides it); not saved",
            false,
            |s, p| {
                let on = s.edit_rotation_origin(boolean(p, "on"))?;
                Ok(origin_json(s, on))
            }
        ),
        spec!(
            "transform.setRotationOrigin",
            "Set rotation origin",
            "{x, y (page coords) | reset: true} — the point the selection turns about (default its centre); kept while the selection lasts, not saved",
            false,
            |s, p| {
                let at = num(p, "x").zip(num(p, "y")).map(|(x, y)| Point::new(x, y)).filter(|_| boolean(p, "reset") != Some(true));
                if at.is_none() && boolean(p, "reset") != Some(true) {
                    return Err(bad("transform.setRotationOrigin", "give `x` and `y`, or `reset: true`"));
                }
                s.set_rotation_origin(at)?;
                let on = s.ds()?.origin_handle().is_some();
                Ok(origin_json(s, on))
            }
        ),
        spec!(
            "transform.scale",
            "Scale",
            "{ids?, factor, cx?, cy? (pivot; default top-left)} — scales size, strokes, effects, text (the K tool)",
            true,
            scale_cmd
        ),
        spec!("transform.resize", "Resize", "{ids?, width?, height?, anchor? (tl|t|tr|l|c|r|bl|b|br)}", true, resize_cmd),
    ]
}

#[derive(Clone, Copy)]
enum Al {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

/// The selection's rotation origin as `{editing, moved, x, y}` (the centre when not moved).
fn origin_json(s: &Session, editing: bool) -> Value {
    let Ok(ds) = s.ds() else { return json!({}) };
    let at = ds.origin_point().unwrap_or_default();
    json!({"editing": editing, "moved": ds.moved_origin().is_some(), "x": at.x, "y": at.y})
}

/// Move a node by `(dx, dy)` in page units.
pub fn move_world(doc: &mut Document, id: NodeId, dx: f64, dy: f64) -> Result<()> {
    let n = doc.get(id)?;
    let pw = n.parent.map(|p| doc.world_transform(p)).unwrap_or(Affine::IDENTITY);
    let d = pw.inverse() * Affine::translate((dx, dy)) * pw;
    let n = doc.get_mut(id)?;
    n.transform = d * n.transform;
    Ok(())
}

pub fn rotate_world(doc: &mut Document, id: NodeId, pivot: Point, deg: f64) -> Result<()> {
    let world = doc.world_transform(id);
    let nw = figcraft_geom::rotate_about(world, pivot, deg);
    doc.set_world_transform(id, nw)?;
    Ok(())
}

/// Whether aligning `ids` would move anything: a layer alone on the page has nothing to align to.
pub fn can_align(doc: &Document, ids: &[NodeId]) -> bool {
    align_target(doc, &roots(doc, ids)).is_some()
}

/// Whether `ids` is one layer that its auto layout frame places: Figma greys out Align for it,
/// since the frame decides where it goes (measured in Figma's web app, 2026-11-12).
pub fn align_blocked_by_auto_layout(doc: &Document, ids: &[NodeId]) -> bool {
    matches!(roots(doc, ids).as_slice(), [id] if in_auto_layout_flow(doc, *id))
}

/// Whether the layer sits in an auto layout frame and takes part in its flow (not absolutely positioned).
fn in_auto_layout_flow(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.node(id) else { return false };
    !n.child_layout.absolute && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some())
}

/// What `roots` align to: one layer to its parent frame, several to their combined bounds.
fn align_target(doc: &Document, roots: &[NodeId]) -> Option<Rect> {
    match roots {
        [] => None,
        [id] => parent_target(doc, *id),
        _ => Some(doc.bounds_of(roots).unwrap_or_default()),
    }
}

/// The frame `id` aligns to on its own: its parent, unless that is the page or places it by auto layout.
fn parent_target(doc: &Document, id: NodeId) -> Option<Rect> {
    let parent = doc.node(id)?.parent.filter(|pp| !doc.node(*pp).is_some_and(Node::is_page))?;
    if in_auto_layout_flow(doc, id) {
        return None;
    }
    Some(doc.world_bounds(parent).unwrap_or_default())
}

fn align(s: &mut Session, p: &Value, a: Al) -> Result<Value> {
    use crate::vectoredit::transform::PointAlign;
    let how = match a {
        Al::Left => PointAlign::Left,
        Al::HCenter => PointAlign::HCenter,
        Al::Right => PointAlign::Right,
        Al::Top => PointAlign::Top,
        Al::VCenter => PointAlign::VCenter,
        Al::Bottom => PointAlign::Bottom,
    };
    if let Some(r) = crate::vectoredit::transform::align_points_in_edit_mode(s, p, how) {
        return r;
    }
    let ids = req_targets("align", s, p)?;
    let doc = s.doc_mut()?;
    let ids = roots(doc, &ids);
    // Targets are taken before anything moves: moving a layer resizes a group around it.
    let targets: Vec<(NodeId, Rect)> = if boolean(p, "perParent") == Some(true) {
        ids.iter().filter_map(|&i| Some((i, parent_target(doc, i)?))).collect()
    } else {
        let Some(target) = align_target(doc, &ids) else { return ok() };
        ids.iter().map(|&i| (i, target)).collect()
    };
    for (i, target) in targets {
        let Some(b) = doc.world_bounds(i) else { continue };
        let (dx, dy) = match a {
            Al::Left => (target.x0 - b.x0, 0.0),
            Al::HCenter => (target.center().x - b.center().x, 0.0),
            Al::Right => (target.x1 - b.x1, 0.0),
            Al::Top => (0.0, target.y0 - b.y0),
            Al::VCenter => (0.0, target.center().y - b.center().y),
            Al::Bottom => (0.0, target.y1 - b.y1),
        };
        move_world(doc, i, dx, dy)?;
    }
    ok()
}

fn distribute(s: &mut Session, p: &Value, horizontal: bool) -> Result<Value> {
    if let Some(r) = crate::vectoredit::transform::distribute_points_in_edit_mode(s, p, horizontal) {
        return r;
    }
    let ids = req_targets("distribute", s, p)?;
    let doc = s.doc_mut()?;
    let ids = roots(doc, &ids);
    if ids.len() < 3 && num(p, "spacing").is_none() {
        return ok();
    }
    let mut items: Vec<(NodeId, Rect)> = ids.iter().filter_map(|i| doc.world_bounds(*i).map(|b| (*i, b))).collect();
    items.sort_by(|a, b| if horizontal { a.1.x0.total_cmp(&b.1.x0) } else { a.1.y0.total_cmp(&b.1.y0) });
    let total: f64 = items.iter().map(|(_, b)| if horizontal { b.width() } else { b.height() }).sum();
    let Some(first) = items.first() else { return ok() };
    let end = items.iter().map(|(_, b)| if horizontal { b.x1 } else { b.y1 }).fold(f64::MIN, f64::max);
    let span = if horizontal { end - first.1.x0 } else { end - first.1.y0 };
    let gap = num(p, "spacing").unwrap_or((span - total) / (items.len().saturating_sub(1).max(1)) as f64);
    let mut pos = if horizontal { first.1.x0 } else { first.1.y0 };
    for (i, b) in items.clone() {
        if horizontal {
            move_world(doc, i, pos - b.x0, 0.0)?;
            pos += b.width() + gap;
        } else {
            move_world(doc, i, 0.0, pos - b.y0)?;
            pos += b.height() + gap;
        }
    }
    ok()
}

/// Tidy up: even the gaps of a row, a column or a grid, keeping the order and sizes (see
/// `selection::tidy`). Nothing moves, and no undo step is added, when it is unavailable.
fn tidy(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets("arrange.tidy", s, p)?;
    let spacing = num(p, "spacing");
    if spacing.is_some_and(|v| !v.is_finite() || v.abs() > 1_000_000.0) {
        return Err(bad("arrange.tidy", "spacing out of range"));
    }
    let snap = s.ds()?.view.snap_pixel;
    let moves = crate::tidy::tidy_moves(s.doc()?, &ids, spacing, snap);
    if moves.is_empty() {
        return ok();
    }
    if moves.iter().any(|(_, dx, dy)| !dx.is_finite() || !dy.is_finite()) {
        return Err(bad("arrange.tidy", "non-finite result"));
    }
    let doc = s.doc_mut()?;
    for (id, dx, dy) in moves {
        move_world(doc, id, dx, dy)?;
    }
    ok()
}

fn pack(s: &mut Session, p: &Value, horizontal: bool) -> Result<Value> {
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        o.insert("spacing".into(), json!(0.0));
    }
    distribute(s, &q, horizontal)
}

fn round_px(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets("arrange.roundToPixels", s, p)?;
    let doc = s.doc_mut()?;
    for i in ids {
        let n = doc.get_mut(i)?;
        let c = n.transform.as_coeffs();
        n.transform = Affine::new([c[0], c[1], c[2], c[3], c[4].round(), c[5].round()]);
        n.width = n.width.round().max(if n.width > 0.0 { 1.0 } else { 0.0 });
        n.height = n.height.round().max(if n.height > 0.0 { 1.0 } else { 0.0 });
    }
    ok()
}

#[derive(Clone, Copy)]
enum Z {
    Front,
    Forward,
    Backward,
    Back,
}

fn zorder(s: &mut Session, p: &Value, z: Z) -> Result<Value> {
    let ids = req_targets("arrange", s, p)?;
    let doc = s.doc_mut()?;
    let ids = z_sorted(doc, &roots(doc, &ids));
    let order: Vec<NodeId> = match z {
        Z::Front | Z::Forward => ids.iter().rev().copied().collect(),
        _ => ids.clone(),
    };
    for i in order {
        let Some(parent) = doc.get(i)?.parent else { continue };
        let len = doc.get(parent)?.children.len();
        let cur = doc.index_in_parent(i).unwrap_or(0);
        let siblings_selected = |k: usize, doc: &Document| doc.node(parent).and_then(|pn| pn.children.get(k)).is_some_and(|c| ids.contains(c));
        let target = match z {
            Z::Front => len.saturating_sub(1),
            Z::Back => 0,
            Z::Forward => {
                if cur + 1 < len && !siblings_selected(cur + 1, doc) {
                    cur + 1
                } else {
                    cur
                }
            }
            Z::Backward => {
                if cur > 0 && !siblings_selected(cur - 1, doc) {
                    cur - 1
                } else {
                    cur
                }
            }
        };
        doc.reorder(i, target)?;
    }
    // Front/Back of several keep their relative order.
    if matches!(z, Z::Front) {
        for i in &ids {
            let parent = doc.get(*i)?.parent;
            if let Some(pp) = parent {
                let len = doc.get(pp)?.children.len();
                doc.reorder(*i, len)?;
            }
        }
    }
    if matches!(z, Z::Back) {
        let mut next: std::collections::HashMap<NodeId, usize> = std::collections::HashMap::new();
        for i in &ids {
            let Some(pp) = doc.get(*i)?.parent else { continue };
            let k = next.entry(pp).or_insert(0);
            doc.reorder(*i, *k)?;
            *k += 1;
        }
    }
    ok()
}

fn flip(s: &mut Session, p: &Value, horizontal: bool) -> Result<Value> {
    // Editing a vector with points selected: flip them in their box.
    let points = crate::vectoredit::transform::transform_in_edit_mode(s, p, |b| {
        if horizontal { b.onto(b.width, 0.0, 0.0, b.height) } else { b.onto(0.0, b.height, b.width, 0.0) }
    });
    if let Some(r) = points {
        return r;
    }
    let ids = req_targets("flip", s, p)?;
    let doc = s.doc_mut()?;
    let ids = roots(doc, &ids);
    let Some(b) = doc.bounds_of(&ids) else { return ok() };
    let c = b.center();
    let m = if horizontal { Affine::new([-1.0, 0.0, 0.0, 1.0, 2.0 * c.x, 0.0]) } else { Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * c.y]) };
    for i in ids {
        let w = doc.world_transform(i);
        doc.set_world_transform(i, m * w)?;
    }
    ok()
}

fn rotate_by(s: &mut Session, p: &Value, deg: f64) -> Result<Value> {
    if let Some(r) = crate::vectoredit::transform::transform_in_edit_mode(s, p, |b| figcraft_geom::rotate_about(Affine::IDENTITY, b.center(), deg)) {
        return r;
    }
    let ids = req_targets("rotate", s, p)?;
    let Some(pivot) = turn_pivot(s, &ids)? else { return ok() };
    let doc = s.doc_mut()?;
    for i in roots(doc, &ids) {
        rotate_world(doc, i, pivot, deg)?;
    }
    ok()
}

/// Where `ids` turn: the selection's moved rotation origin when they are the selection, else the
/// centre of their bounds.
fn turn_pivot(s: &Session, ids: &[NodeId]) -> Result<Option<Point>> {
    let ds = s.ds()?;
    Ok(ds.moved_origin().filter(|_| ds.selection == ids).or_else(|| ds.doc.bounds_of(&roots(&ds.doc, ids)).map(|b| b.center())))
}

/// The range an instance's scale factor stays in (the same range `.fig` files allow).
pub(crate) const MIN_SCALE_FACTOR: f64 = 1e-3;
pub(crate) const MAX_SCALE_FACTOR: f64 = 1e3;

/// For each layer of `sub` (the subtree of `id`), whether an instance sits above it, up to `id`
/// (never `id` itself): `scale_of`'s product already carries the outer factor to it (#2090).
fn covered_by_instance(doc: &Document, sub: &[NodeId], id: NodeId) -> Vec<bool> {
    sub.iter()
        .map(|i| {
            if *i == id {
                return false;
            }
            for a in doc.ancestors(*i) {
                if doc.node(a).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. })) {
                    return true;
                }
                if a == id {
                    break;
                }
            }
            false
        })
        .collect()
}

/// Whether [`scale_node`] by `k` keeps every instance it multiplies inside the scale factor's
/// range. Every other length takes the full `k`, so a factor that had to be clamped would leave
/// bound lengths (drawn at the variable's value times the factor) off from unbound ones.
pub(crate) fn scale_fits(doc: &Document, id: NodeId, k: f64) -> bool {
    if !(k.is_finite() && k > 0.0) {
        return true;
    }
    let sub = doc.subtree(id);
    let covered = covered_by_instance(doc, &sub, id);
    sub.iter().enumerate().all(|(depth, i)| {
        let Some(n) = doc.node(*i) else { return true };
        if !matches!(n.kind, NodeKind::Instance { .. }) || covered.get(depth).copied().unwrap_or(false) {
            return true;
        }
        // A hair of slack, so 10 x 100 and 0.1 x 0.01 land on the bounds despite rounding.
        let f = n.scale_factor * k;
        (MIN_SCALE_FACTOR * (1.0 - 1e-9)..=MAX_SCALE_FACTOR * (1.0 + 1e-9)).contains(&f)
    })
}

/// Scale a node and everything in it uniformly (the Scale tool): sizes and positions (whatever
/// the children's constraints), strokes, effects, radii, auto layout spacing, min/max sizes,
/// layout grids, ruler guides, tiled images and text sizes.
///
/// Variable-bound lengths follow the incumbent (#2090): an instance multiplies its scale factor and
/// keeps its bindings, which draw at the variable's value times the factor; any other layer not
/// inside an instance keeps the scaled value and drops the binding of each length it scaled.
pub fn scale_node(doc: &mut Document, id: NodeId, k: f64) -> Result<()> {
    scale_node_among(doc, id, &Scaling::new(doc, &[id], k))
}

/// A scaling of layers by `k`, and how many times its size each side of the layers it reaches gets, once instances follow
/// it and auto layout has its say.
#[derive(Clone, Debug)]
pub struct Scaling {
    k: f64,
    /// The layers whose tiles get `k` times their size, even if their sides end on whole pixels: what is scaled, except a
    /// layer that fills its frame and what is in it.
    by_k: BTreeSet<NodeId>,
    sides: HashMap<NodeId, [Option<f64>; 2]>,
}

impl Scaling {
    fn new(doc: &Document, ids: &[NodeId], k: f64) -> Self {
        let fills = |id: &NodeId| doc.node(*id).is_some_and(|n| [n.child_layout.sizing_h, n.child_layout.sizing_v].contains(&Sizing::Fill));
        let by_k = ids.iter().filter(|id| !fills(id)).flat_map(|id| doc.subtree(*id)).collect();
        Self { k, by_k, sides: ids.iter().flat_map(|id| doc.subtree(*id)).map(|i| (i, [Some(k); 2])).collect() }
    }

    /// Read off how the layers `ids` grew from `before` to `after`.
    fn measure(&mut self, before: &Document, after: &Document, ids: impl Iterator<Item = NodeId>) {
        for id in ids {
            let (Some(old), Some(new)) = (before.node(id), after.node(id)) else { continue };
            let sides = [grown_side(old.width, new.width), grown_side(old.height, new.height)];
            // Exactly `k`, so that a pattern its source scales for keeps its value, and the style it comes from.
            let exactly = |side: f64| if (side / self.k - 1.0).abs() < 1e-9 { self.k } else { side };
            self.sides.insert(id, sides.map(|side| side.map(exactly)));
        }
    }

    /// How many times its size `id` gets: `k`, held to what its sides do. A pattern has one scale for both, and a limit on
    /// one side holds it as it holds the source.
    fn growth(&self, id: NodeId) -> f64 {
        let sides = self.sides.get(&id).into_iter().flatten().flatten();
        let range = sides.fold(None, |range: Option<(f64, f64)>, side| {
            let (low, high) = range.unwrap_or((*side, *side));
            Some((low.min(*side), high.max(*side)))
        });
        range.map_or(1.0, |(low, high)| self.k.clamp(low, high))
    }

    /// How many times their size the tiles of `n`, as it was before, get: a frame that hugs a text ends on whole pixels, which
    /// its tiles don't follow.
    fn tiles_growth(&self, n: &Node) -> f64 {
        if self.by_k.contains(&n.id) {
            return self.k;
        }
        let hugs = n.child_layout.sizing_h == Sizing::Hug || n.child_layout.sizing_v == Sizing::Hug;
        let is_rounded = |(side, length): (&Option<f64>, f64)| side.is_none_or(|side| (side - self.k).abs() * length <= 1.0);
        let is_near = self.sides.get(&n.id).is_some_and(|sides| sides.iter().zip([n.width, n.height]).all(is_rounded));
        let growth = self.growth(n.id);
        if hugs && is_near && growth != 1.0 { self.k } else { growth }
    }
}

/// How many times its length a side gets; `None` for one that has no length.
fn grown_side(old: f64, new: f64) -> Option<f64> {
    (old > 1e-9 && new > 1e-9).then_some(new / old)
}

/// Scale the layers `ids` by `k` with `edit`, and the other variants with them (edited together as `variants` says). Tiles
/// need to know how their layers and the sources of their patterns, wherever those are, grow: that is read off a first go
/// on a copy.
pub(crate) fn scale_with_patterns(
    doc: &mut Document,
    ids: &[NodeId],
    k: f64,
    variants: Option<crate::components::VariantEdit>,
    edit: impl Fn(&mut Document, &Scaling) -> Result<()>,
) -> Result<()> {
    let before = doc.clone();
    let scale = |doc: &mut Document, scaling: &Scaling| {
        edit(doc, scaling)?;
        if let Some(variants) = variants {
            crate::components::mirror_variant_edits(doc, &before, crate::components::VariantEdit { scaled: Some(scaling), ..variants });
        }
        Ok(())
    };
    let mut scaling = Scaling::new(doc, ids, k);
    let scaled = scaling.sides.keys().copied();
    let reached = match variants {
        Some(_) => crate::components::with_their_variants(doc, scaled),
        None => scaled.collect(),
    };
    let nodes = || reached.iter().filter_map(|i| before.node(*i));
    if nodes().any(|n| has_tiles(n) || (variants.is_some() && has_side_lengths(n))) {
        let source = |paint: &Paint| match &paint.kind {
            PaintKind::Pattern(pattern) => Some(NodeId(pattern.source)),
            _ => None,
        };
        let sources = nodes().flat_map(|n| n.paints().filter_map(source));
        let mut settled = doc.clone();
        scale(&mut settled, &scaling)?;
        crate::derived::normalize(&mut settled, &before);
        scaling.measure(&before, &settled, reached.iter().copied().chain(sources));
    }
    scale(doc, &scaling)
}

/// How scaling layers reaches the other variants, when they are edited together.
pub(crate) fn scaled_variants(ds: &crate::DocState) -> Option<crate::components::VariantEdit<'static>> {
    ds.view.variant_multi_edit.then(|| crate::components::VariantEdit { paths: ds.vector_edit.is_some(), ..Default::default() })
}

/// [`scale_node`] for one of the layers scaled together in `scaling`. What the source of a pattern doesn't grow, the
/// pattern does.
pub(crate) fn scale_node_among(doc: &mut Document, id: NodeId, scaling: &Scaling) -> Result<()> {
    let k = if scaling.k.is_finite() && scaling.k > 0.0 { scaling.k } else { return Ok(()) };
    if !scale_fits(doc, id, k) {
        return Err(scale_range_error());
    }
    // A scale by one changes no length, so it keeps every binding: a Scale tool drag back to where it
    // started scales by exactly one, and must not unbind the lengths it never changed.
    if (k - 1.0).abs() <= f64::EPSILON {
        return Ok(());
    }
    let sub = doc.subtree(id);
    // The layers below `id` scale whatever their constraints, so where they are layers of an
    // instance their new size and place are overrides. The edit's own diff takes geometry that
    // changed with an ancestor's size for what constraints give, so the next rebuild of the
    // instance would put them back at their main's size (#922).
    let in_instance: Vec<bool> = sub.iter().enumerate().map(|(depth, i)| depth > 0 && crate::components::inside_instance(doc, *i)).collect();
    let nested: Vec<bool> = sub.iter().map(|i| crate::components::inside_instance(doc, *i)).collect();
    // An instance inside another instance of the subtree is covered by the outer factor through
    // `scale_of`'s product (#2090); only an instance with no instance above it, up to `id`, takes k.
    let covered = covered_by_instance(doc, &sub, id);
    for (depth, i) in sub.iter().enumerate() {
        let n = doc.get_mut(*i)?;
        let (w0, h0, t0) = (n.width, n.height, n.transform);
        if matches!(n.kind, NodeKind::Instance { .. }) {
            if !covered.get(depth).copied().unwrap_or(false) {
                n.scale_factor = (n.scale_factor * k).clamp(MIN_SCALE_FACTOR, MAX_SCALE_FACTOR);
            }
        } else if !nested.get(depth).copied().unwrap_or(false) && !n.bound.is_empty() {
            n.bound.retain(|field, _| !super::styles::LENGTH_FIELDS.contains(&field.as_str()));
        }
        let spaces = paint_spaces(n);
        let tiles_growth = if n.kind.text().is_some() { k } else { scaling.tiles_growth(n) };
        if let NodeKind::Vector { network } = &mut n.kind {
            // Resizing the box alone uses `network.scale` and keeps radii and explicit edge weights.
            network.scale(k, k);
            network.vertices.iter_mut().for_each(|v| v.radius *= k);
            scale_edge_weights(network, k);
        }
        scale_tiles(n, &spaces, [k; 2], tiles_growth, scaling);
        let cl = &mut n.child_layout;
        for v in [&mut cl.min_w, &mut cl.max_w, &mut cl.min_h, &mut cl.max_h].into_iter().flatten() {
            *v *= k;
        }
        for g in &mut n.grids {
            g.size *= k;
            g.gutter *= k;
            g.offset *= k;
        }
        for g in &mut n.guides {
            g.offset *= k;
        }
        n.stroke.weight *= k;
        if let Some(sides) = n.stroke.sides.as_mut() {
            for v in sides.iter_mut() {
                *v *= k;
            }
        }
        for d in &mut n.stroke.dashes {
            *d *= k;
        }
        n.corners.radii = n.corners.radii.map(|r| r * k);
        for e in &mut n.effects {
            match &mut e.kind {
                EffectKind::DropShadow(sh) | EffectKind::InnerShadow(sh) => {
                    sh.radius *= k;
                    sh.spread *= k;
                    sh.offset = (sh.offset.0 * k, sh.offset.1 * k);
                }
                EffectKind::LayerBlur(b) | EffectKind::BackgroundBlur(b) => *b = b.scaled(k),
                EffectKind::Noise(nz) => {
                    nz.size *= k;
                    nz.size_y = nz.size_y.map(|v| v * k);
                }
                EffectKind::Texture(t) => {
                    t.size *= k;
                    t.size_y = t.size_y.map(|v| v * k);
                    t.radius *= k;
                }
                EffectKind::Glass(g) => {
                    g.depth *= k;
                    // From the frost it draws with (an older file's past 100 draws at 100).
                    g.frost = (g.sanitized().frost * k).min(figcraft_doc::Glass::MAX_FROST);
                }
                EffectKind::Shader(s) => {
                    // From the period it draws with (a stored one past the range draws at its end).
                    let (lo, hi) = figcraft_doc::Shader::SCALE_RANGE;
                    s.scale = (s.sanitized().scale * k).clamp(lo, hi);
                }
            }
        }
        if let Some(l) = n.layout.as_mut() {
            l.gap *= k;
            l.cross_gap *= k;
            l.padding = l.padding.map(|x| x * k);
            for t in l.column_tracks.iter_mut().chain(l.row_tracks.iter_mut()).filter(|t| t.sizing == Sizing::Fixed) {
                t.value *= k;
            }
        }
        if let NodeKind::Text(t) = &mut n.kind {
            let scale = |st: &mut TextStyle| {
                st.font_size *= k;
                own_fills(st).into_iter().flatten().for_each(|fills| scale_paints(fills, k, scaling, false));
                if let LineHeight::Pixels(v) = &mut st.line_height {
                    *v *= k;
                }
                if let LetterSpacing::Pixels(v) = &mut st.letter_spacing {
                    *v *= k;
                }
                st.set_look(|l| {
                    for m in [&mut l.thickness, &mut l.offset] {
                        if let LineHeight::Pixels(v) = m {
                            *v *= k;
                        }
                    }
                });
            };
            scale(&mut t.style);
            for r in &mut t.runs {
                scale(&mut r.style);
            }
            t.paragraph_spacing *= k;
            t.paragraph_indent *= k;
            t.list_spacing *= k;
            if let Some(tp) = &mut t.path {
                tp.scale(k, k);
            }
        }
        n.width *= k;
        n.height *= k;
        if depth > 0 {
            let c = n.transform.as_coeffs();
            n.transform = Affine::new([c[0], c[1], c[2], c[3], c[4] * k, c[5] * k]);
        }
        if in_instance.get(depth).copied().unwrap_or(false) {
            if n.width != w0 || n.height != h0 {
                n.overrides.insert("size".into());
            }
            if n.transform != t0 {
                n.overrides.insert("position".into());
            }
        }
    }
    Ok(())
}

/// The paint spaces of a vector's regions.
fn paint_spaces(n: &Node) -> Vec<Option<RegionPaintSpace>> {
    let NodeKind::Vector { network } = &n.kind else { return Vec::new() };
    network.regions.iter().map(|r| r.paint_space).collect()
}

/// Scale the tiles of layer `n`, whose sides have grown by `now` so far, by `k`. A region's paint space grows with the
/// outline and what is painted in it too, so one that draws tiles with units of their own ends up with the units it `had`.
fn scale_tiles(n: &mut Node, had: &[Option<RegionPaintSpace>], now: [f64; 2], k: f64, scaling: &Scaling) {
    let sides = scaling.sides.get(&n.id).copied().unwrap_or_default();
    let settled = [sides[0].unwrap_or(now[0]), sides[1].unwrap_or(now[1])];
    let is_stretched = (settled[0] / settled[1] - 1.0).abs() > 1e-9;
    // Tiles in document units: a tiled image's, and a pattern's when its source grows too or its layer changes proportions.
    let has_own_units = |paint: &Paint| match &paint.kind {
        PaintKind::Image(img) => img.scale_mode == ImageScaleMode::Tile,
        PaintKind::Pattern(pattern) => is_stretched || (scaling.growth(NodeId(pattern.source)) - 1.0).abs() > 1e-9,
        _ => false,
    };
    let layer_has_own_units = n.fills.iter().any(has_own_units);
    let mut layer_in_fixed_space = false;
    if let NodeKind::Vector { network } = &mut n.kind {
        for (region, had) in network.regions.iter_mut().zip(had) {
            let own_units = region.fills.as_ref().map_or(layer_has_own_units, |fills| fills.iter().any(has_own_units));
            let fixed = region.paint_space.as_mut().zip(had.as_ref()).filter(|_| own_units);
            match &mut region.fills {
                Some(fills) => scale_paints(fills, k, scaling, fixed.is_some()),
                None => layer_in_fixed_space |= fixed.is_some(),
            }
            if let Some((space, had)) = fixed {
                keep_units(space, had, now, settled);
            }
        }
    }
    scale_paints(&mut n.fills, k, scaling, layer_in_fixed_space);
    scale_paints(&mut n.strokes, k, scaling, false);
}

/// Whether a layer draws tiles.
fn has_tiles(n: &Node) -> bool {
    n.paints().any(|paint| match &paint.kind {
        PaintKind::Image(img) => img.scale_mode == ImageScaleMode::Tile,
        kind => matches!(kind, PaintKind::Pattern(_)),
    })
}

/// Whether a layer has corners, points, sides or edges with a radius or weight of their own.
fn has_side_lengths(n: &Node) -> bool {
    let has_radii = n.corners.radii.iter().any(|radius| *radius != 0.0);
    let NodeKind::Vector { network } = &n.kind else { return has_radii || n.stroke.sides.is_some() };
    has_radii || network.vertices.iter().any(|v| v.radius != 0.0) || network.segments.iter().any(|edge| edge.stroke.is_some())
}

/// The fills that characters, and a mention among them, have of their own.
fn own_fills(style: &mut TextStyle) -> [Option<&mut Vec<Paint>>; 2] {
    [style.fills.as_mut(), style.mention.as_mut().and_then(|m| m.fills.as_mut())]
}

/// Scale the tiles that `id`, the counterpart in another variant of the `scaled` layer, had `before` as much as it grows,
/// and each radius and weight that its corners, points, sides and edges had.
pub(crate) fn scale_counterpart_details(doc: &mut Document, before: &Document, id: NodeId, scaled: NodeId, scaling: &Scaling) {
    let (Some(was), Some(n)) = (before.node(id), doc.node_mut(id)) else { return };
    // A text's tiles go by its font size, which its box is rounded from.
    let grown = match (was.kind.text(), n.kind.text()) {
        (Some(old), Some(new)) => font_growth(&old.style, &new.style),
        _ => scaling.tiles_growth(was),
    };
    // The scaled layer's own radii and weights get `k` times their size, even where its frame holds its size.
    let lengths_grown = if scaling.by_k.contains(&scaled) { grown } else { scaling.k };
    // From the paints it had, as several scaled layers can have the same counterpart.
    (n.fills, n.strokes) = (was.fills.clone(), was.strokes.clone());
    n.corners.radii = was.corners.radii.map(|radius| radius * lengths_grown);
    n.stroke.sides = was.stroke.sides.map(|sides| sides.map(|weight| weight * lengths_grown));
    match (&mut n.kind, &was.kind) {
        (NodeKind::Vector { network }, NodeKind::Vector { network: old }) => {
            network.regions.iter_mut().zip(&old.regions).for_each(|(region, old)| region.fills.clone_from(&old.fills));
            network.vertices.iter_mut().zip(&old.vertices).for_each(|(v, old)| v.radius = old.radius * lengths_grown);
            network.segments.iter_mut().zip(&old.segments).for_each(|(edge, old)| edge.stroke = old.stroke);
            scale_edge_weights(network, lengths_grown);
        }
        (NodeKind::Text(text), NodeKind::Text(old)) => scale_character_tiles(text, old, scaling),
        _ => {}
    }
    let now = [grown_side(was.width, n.width), grown_side(was.height, n.height)].map(|side| side.unwrap_or(1.0));
    scale_tiles(n, &paint_spaces(was), now, grown, scaling);
}

/// How many times its font size in `old` a text style has in `new`.
fn font_growth(old: &TextStyle, new: &TextStyle) -> f64 {
    if old.font_size > 0.0 { new.font_size / old.font_size } else { 1.0 }
}

/// Scale the tiles that the characters of `text` had in `old` with their font size, unless its styles now lie over other
/// characters.
fn scale_character_tiles(text: &mut TextData, old: &TextData, scaling: &Scaling) {
    let ranges = |t: &TextData| t.runs.iter().map(|run| (run.start, run.end)).collect::<Vec<_>>();
    if ranges(text) != ranges(old) {
        return;
    }
    let styles = std::iter::once(&mut text.style).chain(text.runs.iter_mut().map(|run| &mut run.style));
    let old_styles = std::iter::once(&old.style).chain(old.runs.iter().map(|run| &run.style));
    for (style, old) in styles.zip(old_styles) {
        style.fills.clone_from(&old.fills);
        if let (Some(mention), Some(old)) = (&mut style.mention, &old.mention) {
            mention.fills.clone_from(&old.fills);
        }
        let grown = font_growth(old, style);
        own_fills(style).into_iter().flatten().for_each(|fills| scale_paints(fills, grown, scaling, false));
    }
}

/// Give the paint space `space`, in a layer whose sides have grown by `now`, the units that it `had` once they have by
/// `settled`, in a box that grew as much.
fn keep_units(space: &mut RegionPaintSpace, had: &RegionPaintSpace, now: [f64; 2], settled: [f64; 2]) {
    let [x, y] = settled;
    let ([a, b, c, d, ..], [.., dx, dy]) = (had.transform.as_coeffs(), space.transform.as_coeffs());
    let grown = |a: f64, b: f64| if a.hypot(b) > 1e-12 { (a * x).hypot(b * y) / a.hypot(b) } else { 1.0 };
    let transform = Affine::scale_non_uniform(now[0] / x, now[1] / y) * Affine::new([a, b, c, d, 0.0, 0.0]);
    *space =
        RegionPaintSpace { width: had.width * grown(a, b), height: had.height * grown(c, d), transform: Affine::translate((dx, dy)) * transform };
}

/// [`scale_tile`] for each of `paints`.
fn scale_paints(paints: &mut [Paint], k: f64, scaling: &Scaling, fixed_space: bool) {
    paints.iter_mut().for_each(|p| scale_tile(&mut p.kind, k, scaling, fixed_space));
}

/// Scale the tiles of a paint by `k`: a pattern's by what its source leaves in a `fixed_space`.
/// Elsewhere they only follow their source, and the space between them with it.
fn scale_tile(paint: &mut PaintKind, k: f64, scaling: &Scaling, fixed_space: bool) {
    match paint {
        PaintKind::Image(img) if img.scale_mode == ImageScaleMode::Tile => {
            img.scale *= k;
            // The grid's start scales too; its axes turn as they did.
            img.tile_transform[4] *= k;
            img.tile_transform[5] *= k;
        }
        PaintKind::Pattern(pattern) => {
            let by_source = scaling.growth(NodeId(pattern.source));
            let by = if fixed_space { k } else { by_source };
            pattern.spacing = (pattern.spacing.0 * by, pattern.spacing.1 * by);
            pattern.scale *= by / by_source;
        }
        _ => {}
    }
}

/// Scale the weights that edges of a vector have of their own.
fn scale_edge_weights(network: &mut VectorNetwork, k: f64) {
    let weights = network.segments.iter_mut().filter_map(|edge| edge.stroke.as_mut()?.weight.as_mut());
    weights.for_each(|weight| *weight *= k);
}

fn scale_range_error() -> crate::EngineError {
    bad("transform.scale", "the scale would take an instance past the supported scale range of 0.001 to 1000")
}

fn scale_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let k = req_num("transform.scale", p, "factor")?;
    if k <= 0.0 {
        return Err(bad("transform.scale", "`factor` must be positive"));
    }
    let ids = req_targets("transform.scale", s, p)?;
    let variants = scaled_variants(s.ds()?);
    let doc = s.doc_mut()?;
    let ids = roots(doc, &ids);
    let b = doc.bounds_of(&ids).unwrap_or_default();
    let pivot = Point::new(num_or(p, "cx", b.x0), num_or(p, "cy", b.y0));
    // Refuse before anything changes, so a selection where only a later root fails stays whole.
    if !ids.iter().all(|i| scale_fits(doc, *i, k)) {
        return Err(scale_range_error());
    }
    scale_with_patterns(doc, &ids, k, variants, |doc, scaling| {
        for i in &ids {
            let Some(nb) = doc.world_bounds(*i) else { continue };
            scale_node_among(doc, *i, scaling)?;
            // Keep relative position to the pivot.
            let target = Point::new(pivot.x + (nb.x0 - pivot.x) * k, pivot.y + (nb.y0 - pivot.y) * k);
            if let Some(after) = doc.world_bounds(*i) {
                move_world(doc, *i, target.x - after.x0, target.y - after.y0)?;
            }
        }
        Ok(())
    })?;
    ok()
}

pub(crate) fn resize_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets("transform.resize", s, p)?;
    let (col, row) = string(p, "anchor").and_then(|a| crate::tools::anchor_of(&a)).unwrap_or((0, 0));
    let (ax, ay) = (f64::from(col) / 2.0, f64::from(row) / 2.0);
    let doc = s.doc_mut()?;
    let before = super::styles::bound_before(doc, &ids);
    for i in ids {
        let n = doc.get(i)?;
        let (ow, oh) = (n.width, n.height);
        let (w, h) = (num(p, "width").unwrap_or(ow).max(0.0), num(p, "height").unwrap_or(oh).max(0.0));
        let fixed_local = Point::new(ow * ax, oh * ay);
        let before = n.transform * fixed_local;
        // A section's contents stay where they are on the page, wherever its anchor puts it.
        let kept = if matches!(n.kind, NodeKind::Section { .. }) { super::props::children_worlds(doc, i) } else { Vec::new() };
        super::props::resize_node(doc, i, w, h)?;
        let n = doc.get_mut(i)?;
        let after = n.transform * Point::new(w * ax, h * ay);
        n.transform = Affine::translate(before - after) * n.transform;
        if let NodeKind::Text(t) = &mut n.kind {
            if num(p, "height").is_some() {
                t.fix_size(num(p, "width").is_some(), true);
            } else if t.auto_resize != TextAutoResize::Truncate {
                t.auto_resize = TextAutoResize::Height;
            }
        }
        // A side given is fixed, or fills its auto layout parent when it is the full space there.
        if num(p, "width").is_some() {
            super::props::fix_axis(doc, i, true)?;
        }
        if num(p, "height").is_some() {
            super::props::fix_axis(doc, i, false)?;
        }
        super::props::restore_worlds(doc, &kept)?;
    }
    super::styles::detach_edited(doc, &before);
    ok()
}

/// Reorder visual slots without rebuilding or reparenting layers.
fn reorder(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "arrange.reorder";
    let ids = req_targets(cmd, s, p)?;
    let source = req_id(cmd, p, "source")?;
    let target = req_id(cmd, p, "target")?;
    let marked = match get(p, "marked") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| crate::params::id_of(v).ok_or_else(|| bad(cmd, "`marked`: every entry must be a node id")))
            .collect::<Result<Vec<_>>>()?,
        Some(_) => return Err(bad(cmd, "`marked` must be an array of node ids")),
    };
    let swap = boolean(p, "swap") == Some(true);
    if swap && marked.iter().any(|m| *m != source) {
        return Err(bad(cmd, "swapping moves one layer; leave out `marked`"));
    }
    let ds = s.ds()?;
    let base = ds.interaction.as_ref().filter(|_| boolean(p, "fromGesture") == Some(true)).map(|i| i.doc.clone()).unwrap_or_else(|| ds.doc.clone());
    let layout = crate::selection_reorder::ReorderLayout::new(&base, &ids).ok_or_else(|| bad(cmd, "select a row, column or grid with even gaps"))?;
    let positions = layout
        .block_positions(source, &marked, target, swap)
        .ok_or_else(|| bad(cmd, "source, target and marked layers must belong to the selection"))?;
    // Validate every delta before editing; absolute targets always come from the gesture's
    // snapshot so crossing several slots and returning to the start does not accumulate edits.
    let doc = s.doc()?;
    let mut moves = Vec::new();
    for (id, at) in positions {
        let now = doc.world_bounds(id).ok_or_else(|| bad(cmd, "layer is no longer available"))?;
        let (dx, dy) = (at.x - now.x0, at.y - now.y0);
        if !dx.is_finite() || !dy.is_finite() {
            return Err(bad(cmd, "non-finite reorder result"));
        }
        if dx.abs() > 1e-9 || dy.abs() > 1e-9 {
            let node = doc.get(id)?;
            let parent = node.parent.map(|p| doc.world_transform(p)).unwrap_or(Affine::IDENTITY);
            let transform = parent.inverse() * Affine::translate((dx, dy)) * parent * node.transform;
            if !transform.as_coeffs().iter().all(|v| v.is_finite()) {
                return Err(bad(cmd, "non-finite local transform"));
            }
            moves.push((id, dx, dy));
        }
    }
    if !moves.is_empty() {
        let doc = s.doc_mut()?;
        for (id, dx, dy) in moves {
            move_world(doc, id, dx, dy)?;
        }
    }
    ok()
}

/// Set the distances between smart-selection tracks without rebuilding/reparenting the layers.
fn spacing(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets("arrange.spacing", s, p)?;
    // A scrub is absolute from the interaction snapshot, even if tracks overlap or cross.
    let ds = s.ds()?;
    let base = ds.interaction.as_ref().filter(|_| boolean(p, "fromGesture") == Some(true)).map(|i| i.doc.clone()).unwrap_or_else(|| ds.doc.clone());
    let layout = crate::selection_spacing::selection_spacing(&base, &ids);
    // One gap between two neighbouring layers, the others kept, instead of every gap made one.
    let between = match get(p, "between") {
        None => None,
        Some(v) => {
            // Exactly two entries, each a layer id: a malformed entry is refused, not skipped.
            match v.as_array().map(Vec::as_slice) {
                Some([before, after]) => match (id_of(before), id_of(after)) {
                    (Some(before), Some(after)) => Some((before, after)),
                    _ => return Err(bad("arrange.spacing", "`between` takes two layer ids")),
                },
                _ => return Err(bad("arrange.spacing", "`between` takes two layer ids")),
            }
        }
    };
    if between.is_some() && get(p, "horizontal").is_some() == get(p, "vertical").is_some() {
        return Err(bad("arrange.spacing", "`between` takes one of horizontal or vertical"));
    }
    let mut offsets = std::collections::BTreeMap::<NodeId, (Option<f64>, Option<f64>)>::new();
    let mut any = false;
    for (key, axis, vertical) in [("horizontal", &layout.horizontal, false), ("vertical", &layout.vertical, true)] {
        if get(p, key).is_none() {
            continue;
        }
        let value = req_num("arrange.spacing", p, key)?;
        if value.abs() > 1_000_000.0 {
            return Err(bad("arrange.spacing", "spacing out of range"));
        }
        let moves = match &between {
            Some((before, after)) => {
                crate::selection_spacing::gap_offsets(&base, &ids, vertical, *before, *after, value).map_err(|e| bad("arrange.spacing", e))?
            }
            None => axis.as_ref().ok_or_else(|| bad("arrange.spacing", "selection has no spacing on this axis"))?.offsets(value),
        };
        any = true;
        for (id, delta) in moves {
            if !delta.is_finite() {
                return Err(bad("arrange.spacing", "non-finite spacing result"));
            }
            let pair = offsets.entry(id).or_default();
            if vertical {
                pair.1 = Some(delta);
            } else {
                pair.0 = Some(delta);
            }
        }
    }
    if !any {
        return Err(bad("arrange.spacing", "pass horizontal or vertical spacing"));
    }
    let doc = s.doc_mut()?;
    let mut moves = Vec::new();
    for (id, (dx, dy)) in offsets {
        let (Some(before), Some(now)) = (base.world_bounds(id), doc.world_bounds(id)) else { continue };
        let (dx, dy) = (dx.map_or(0.0, |d| before.x0 + d - now.x0), dy.map_or(0.0, |d| before.y0 + d - now.y0));
        if !dx.is_finite() || !dy.is_finite() {
            return Err(bad("arrange.spacing", "non-finite spacing result"));
        }
        moves.push((id, dx, dy));
    }
    for (id, dx, dy) in moves {
        move_world(doc, id, dx, dy)?;
    }
    ok()
}
