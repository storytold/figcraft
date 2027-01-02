//! Live boolean editing: a boolean group's operands stay layers of their own.
//!
//! - **Selecting operands.** A click selects the boolean group; a double click (or Cmd/Ctrl-click,
//!   or a click while a sibling operand is selected) selects the operand under the pointer, and a
//!   double click on a selected shape operand enters vector edit mode on it. Enter selects every
//!   operand. Clicks hit a boolean group where its result is (a click in a subtracted hole goes
//!   through to what's behind), except while it or a layer in it is selected: then its operands
//!   are hit, so each can be picked ([`result_outline`]).
//! - **Live results.** Moving, resizing or editing the points of an operand changes the document
//!   on every pointer move, so the group's result is redrawn during the drag (one undo step per
//!   gesture); a dragged operand stays in its group. The renderer caches every prefix of the group's fold, so only the operands from the
//!   edited one up are recombined ([`figcraft_render::boolean`]). While an operand is selected or
//!   edited, the canvas outlines every operand of its group ([`outlined_operands`]).
//! - **Per-operand operations.** Each operand above the bottom one combines with the result of the
//!   operands below it by its own operation (`Node::bool_op`), or by the group's. Choosing an
//!   operation with operands selected sets theirs; with one boolean group selected it sets the
//!   group's (and every operand follows it again); otherwise the selection is wrapped in a new
//!   boolean group ([`apply`]).
//! - **One layer cutting many.** Subtract or Intersect each with the top layer gives every other
//!   selected layer (each layer of a plain group) a boolean group of its own with the topmost one
//!   (a copy of it for all but one), in that layer's place and painted like it ([`apply_each`]).

use figcraft_doc::{BoolOp, Constraints, Document, HConstraint, Node, NodeId, NodeKind, VConstraint};
use figcraft_geom::{Affine, BezPath};
use serde_json::{Value, json};

use crate::cmd::edit::{roots, z_sorted};
use crate::cmd::structure::{keep_images_in_place, take_look, wrap_boolean};
use crate::params::{id_of, req_targets};
use crate::{Result, Session, bad};

/// Whether `id` is a boolean group.
pub fn is_group(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::BooleanOp { .. }))
}

/// The boolean group `id` is an operand of.
pub fn group_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let parent = doc.node(id)?.parent?;
    is_group(doc, parent).then_some(parent)
}

/// How operand `id` combines with the operands below it: its own operation or its group's
/// (`None` outside boolean groups).
pub fn operand_op(doc: &Document, id: NodeId) -> Option<BoolOp> {
    let g = group_of(doc, id)?;
    let NodeKind::BooleanOp { op } = doc.node(g)?.kind else { return None };
    Some(doc.node(id)?.bool_op.unwrap_or(op))
}

/// An operand above the bottom one whose operation differs from its group's (what the layers
/// panel marks with the operation's icon).
pub fn distinct_op(doc: &Document, id: NodeId) -> Option<BoolOp> {
    let g = doc.node(group_of(doc, id)?)?;
    let NodeKind::BooleanOp { op } = g.kind else { return None };
    let own = doc.node(id)?.bool_op.filter(|o| *o != op)?;
    (g.children.first() != Some(&id)).then_some(own)
}

/// The operation the boolean controls show for `ids`: the group's for a lone boolean group, the
/// operands' when they share one (`None` otherwise).
pub fn shown_op(doc: &Document, ids: &[NodeId]) -> Option<BoolOp> {
    if let [one] = ids
        && let Some(NodeKind::BooleanOp { op }) = doc.node(*one).map(|n| &n.kind)
    {
        return Some(*op);
    }
    let mut ops = ids.iter().map(|i| operand_op(doc, *i));
    let first = ops.next()??;
    ops.all(|o| o == Some(first)).then_some(first)
}

/// Boolean group results for hit testing ([`figcraft_doc::geometry::BoolResult`]): none for a
/// group that is selected or holds a selected layer, whose operands are hit instead. Also hands
/// hit testing the renderer's vector mask outlines ([`mask_outline`]), so a click goes through a
/// mask where the canvas shows what it masks.
pub fn result_outline<'a>(doc: &'a Document, selection: &'a [NodeId]) -> impl Fn(NodeId, &Node) -> Option<BezPath> + 'a {
    register_mask_outline();
    move |id, n| {
        if selection.iter().any(|s| doc.is_ancestor(id, *s)) {
            return None;
        }
        figcraft_render::node_outline(doc, n).map(|(p, _)| p)
    }
}

/// Hand hit testing the renderer's vector mask outlines ([`mask_outline`]). A session does as it
/// starts, so every pick, hover and tool tests a mask as the canvas draws it from the first.
pub(crate) fn register_mask_outline() {
    figcraft_doc::geometry::set_mask_outline(mask_outline);
}

/// The outline vector mask `n` masks with as the renderer draws it (its repeats' copies, glyphs and
/// shapes that cancel included), and whether it fills even-odd.
fn mask_outline(doc: &Document, n: &Node) -> Option<(BezPath, bool)> {
    let (path, rule) = figcraft_render::subtree_outline(doc, n, 0)?;
    Some((path, matches!(rule, figcraft_render::FillRule::EvenOdd)))
}

/// The operands to outline on the canvas while layers inside a boolean group are selected or
/// edited (`editing`: the layer in vector edit mode): every operand of the nearest boolean group
/// holding each of them, in layer order, without repeats.
pub fn outlined_operands(doc: &Document, selection: &[NodeId], editing: Option<NodeId>) -> Vec<NodeId> {
    let mut out = Vec::new();
    for id in selection.iter().copied().chain(editing) {
        let Some(g) = doc.ancestors(id).into_iter().find(|a| is_group(doc, *a)) else { continue };
        for c in doc.node(g).map(|n| n.children.clone()).unwrap_or_default() {
            if doc.node(c).is_some_and(|n| n.visible) && !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

/// `bool.union` / `bool.subtract` / `bool.intersect` / `bool.exclude`: see the module docs.
pub(crate) fn apply(s: &mut Session, cmd: &str, p: &Value, op: BoolOp) -> Result<Value> {
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc()?;
    let lone_group = match ids.as_slice() {
        [one] if is_group(doc, *one) => Some(*one),
        _ => None,
    };
    if let Some(g) = lone_group {
        let doc = s.doc_mut()?;
        if let NodeKind::BooleanOp { op: o } = &mut doc.get_mut(g)?.kind {
            *o = op;
        }
        doc.get_mut(g)?.name = renamed(&doc.get(g)?.name, op);
        for c in doc.get(g)?.children.clone() {
            if doc.get(c)?.bool_op.is_some() {
                doc.get_mut(c)?.bool_op = None;
            }
        }
        return Ok(json!({"id": g, "operation": op}));
    }
    if ids.iter().all(|i| group_of(doc, *i).is_some()) {
        let doc = s.doc_mut()?;
        for i in &ids {
            let group_op = match group_of(doc, *i).and_then(|g| doc.node(g)).map(|g| &g.kind) {
                Some(NodeKind::BooleanOp { op }) => *op,
                _ => continue,
            };
            doc.get_mut(*i)?.bool_op = (op != group_op).then_some(op);
        }
        return Ok(json!({"ids": ids, "operation": op}));
    }
    let out = wrap_boolean(s, p, cmd, op)?;
    // Operands of a new group follow its operation.
    if let Some(g) = crate::params::id_of(&out["id"]) {
        let doc = s.doc_mut()?;
        for c in doc.get(g)?.children.clone() {
            if doc.get(c)?.bool_op.is_some() {
                doc.get_mut(c)?.bool_op = None;
            }
        }
    }
    Ok(out)
}

/// `bool.subtractEach` / `bool.intersectEach`: the topmost of the layers cuts each of the others
/// in a new boolean group of its own, which takes that layer's place (its parent and stacking
/// order, its mask role and its auto layout sizing and constraints) and paints like it (fills,
/// strokes, effects, opacity and blend). A plain group is cut layer by layer, so its layers keep
/// their own colours. The layer right beneath the cutter is cut by the cutter itself, every other
/// one by a copy. In an auto layout frame the group is the layer's size ([`frame_cutter`]). The new
/// groups end up selected.
pub(crate) fn apply_each(s: &mut Session, cmd: &str, p: &Value, op: BoolOp) -> Result<Value> {
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc()?;
    let mut roots = z_sorted(doc, &roots(doc, &ids));
    let Some(cutter) = roots.pop().filter(|_| !roots.is_empty()) else {
        return Err(bad(cmd, "select the layers to cut and, on top of them, the layer that cuts them"));
    };
    let mut items = Vec::new();
    for r in roots {
        layers_to_cut(doc, r, &mut items);
    }
    // A cut inside a repeated group would be repeated with its cutter.
    let repeated = items.iter().chain([&cutter]).flat_map(|i| doc.ancestors(*i)).find_map(|a| doc.node(a).filter(|n| doc.shown_repeat(n).is_some()));
    if let Some(n) = repeated {
        return Err(bad(cmd, format!("\"{}\" has a repeat: apply it or take it off first", n.name)));
    }
    let last = items.len().saturating_sub(1);
    let mut groups = Vec::with_capacity(items.len());
    for (k, item) in items.into_iter().enumerate() {
        let doc = s.doc_mut()?;
        let tool = if k == last {
            cutter
        } else {
            let parent = doc.get(cutter)?.parent.ok_or_else(|| bad(cmd, "a page can't cut layers"))?;
            let under = doc.index_in_parent(cutter);
            doc.duplicate_into(cutter, parent, under)?
        };
        // The cutter goes right above its layer, so the group takes that layer's place in its own
        // frame or group and keeps it above any unselected layers in between.
        let parent = doc.get(item)?.parent.ok_or_else(|| bad(cmd, "a page can't be cut"))?;
        let laid_out = doc.get(parent)?.layout.is_some();
        let above = doc.index_in_parent(item).map(|i| i + 1);
        doc.reparent(tool, parent, above)?;
        let made = wrap_boolean(s, &json!({"ids": [item, tool]}), cmd, op)?;
        let g = id_of(&made["id"]).ok_or_else(|| bad(cmd, "no boolean group was made"))?;
        let doc = s.doc_mut()?;
        let look = doc.get(item)?.clone();
        let n = doc.get_mut(g)?;
        take_look(n, &look);
        // The result is drawn from the group, never its operands: it takes the layer's opacity. In
        // an outer boolean group it also combines the way the layer did.
        (n.opacity, n.blend, n.bool_op) = (look.opacity, look.blend, look.bool_op);
        // It also stands in for the layer among its siblings: as their mask and in the layout.
        (n.is_mask, n.mask_type, n.constraints, n.child_layout) = (look.is_mask, look.mask_type, look.constraints, look.child_layout.clone());
        for c in [item, tool] {
            let c = doc.get_mut(c)?;
            (c.bool_op, c.is_mask) = (None, false);
        }
        if laid_out {
            frame_cutter(doc, g, item, tool)?;
        }
        // The box is final only now that no operand masks the others, and images are cropped to it.
        doc.fit_to_children(g)?;
        keep_images_in_place(doc, g, item)?;
        groups.push(g);
    }
    if groups.is_empty() {
        return Err(bad(cmd, "the selected groups below the top layer hold no layers to cut"));
    }
    s.set_selection(groups.clone());
    Ok(json!({"ids": groups, "operation": op}))
}

/// The layers `id` stands for when it is cut, bottom first: a plain group's own visible layers (it
/// has no look of its own to give a boolean group; a hidden one stays hidden), anything else itself.
fn layers_to_cut(doc: &Document, id: NodeId, out: &mut Vec<NodeId>) {
    match doc.node(id) {
        Some(n) if matches!(n.kind, NodeKind::Group) => {
            n.children.iter().filter(|c| doc.node(**c).is_some_and(|c| c.visible)).for_each(|c| layers_to_cut(doc, *c, out))
        }
        Some(_) => out.push(id),
        None => {}
    }
}

/// A boolean group's box covers its operands ([`Node::fit_box`]), and an auto layout frame
/// places, sizes and pins the group by that box: in the flow, with fill sizing, or absolutely by
/// its constraints.
/// So that the group is the size `item` was, whatever the size of the cutter `tool`, a cutter that
/// reaches past `item` goes, as it is, into a frame of `item`'s box with nothing painted of its
/// own. A frame's box is its own, not its layers', while as an operand it cuts with all of its
/// layers: the result is the same, and the cutter stays the layer it was, to move or resize in the
/// group. It scales with the frame, as it would in a group, so a resize of the group by the layout
/// scales the cut with the layer. A cutter inside the layer's box needs the frame too when the
/// layer's own fit is tighter than that box (a turned ellipse).
fn frame_cutter(doc: &mut Document, g: NodeId, item: NodeId, tool: NodeId) -> Result<()> {
    // The layer's slot in the layout, and what the group would fit to without the frame.
    let (Some(layer), Some(cutter)) = (doc.node(item), doc.node(tool)) else { return Ok(()) };
    let item_box = figcraft_geom::transform_rect_bbox(layer.transform, layer.local_rect());
    let fit = layer.fit_box(layer.transform).union(cutter.fit_box(cutter.transform));
    // An ellipse's box is worked out from its centre, so it can miss the rect's by rounding.
    if [fit.x0 - item_box.x0, fit.y0 - item_box.y0, fit.x1 - item_box.x1, fit.y1 - item_box.y1].iter().all(|d| d.abs() < 1e-6) {
        return Ok(());
    }
    let index = doc.index_in_parent(tool);
    let fid = doc.alloc_id();
    let mut frame = Node::new(fid, NodeKind::Frame, CUT_AREA, item_box.width(), item_box.height());
    frame.transform = Affine::translate((item_box.x0, item_box.y0));
    (frame.fills, frame.strokes, frame.clip) = (Vec::new(), Vec::new(), false);
    doc.insert(frame, g, index)?;
    doc.reparent(tool, fid, None)?;
    doc.get_mut(tool)?.constraints = Constraints { horizontal: HConstraint::Scale, vertical: VConstraint::Scale };
    Ok(())
}

/// The name of the frame that holds a cutter to its layer's box ([`frame_cutter`]).
const CUT_AREA: &str = "Cut area";

/// A boolean group's default name follows its operation; other names stay.
fn renamed(name: &str, op: BoolOp) -> String {
    let default = [BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect, BoolOp::Exclude].iter().any(|o| o.label() == name);
    if default { op.label().to_string() } else { name.to_string() }
}
