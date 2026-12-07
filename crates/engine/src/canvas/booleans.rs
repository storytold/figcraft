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

use figcraft_color::{Color, Paint};
use figcraft_doc::{BoolOp, Document, Node, NodeId, NodeKind, VectorNetwork, WindingRule};
use figcraft_geom::{Affine, BezPath, Rect, Shape};
use serde_json::{Value, json};

use crate::cmd::edit::{roots, z_sorted};
use crate::cmd::structure::{take_look, wrap_boolean};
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
/// group that is selected or holds a selected layer, whose operands are hit instead.
pub fn result_outline<'a>(doc: &'a Document, selection: &'a [NodeId]) -> impl Fn(NodeId, &Node) -> Option<BezPath> + 'a {
    move |id, n| {
        if selection.iter().any(|s| doc.is_ancestor(id, *s)) {
            return None;
        }
        figcraft_render::node_outline(doc, n).map(|(p, _)| p)
    }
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
/// one by a copy. In an auto layout frame the group is the layer's size ([`trim_cutter`]). The new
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
        let tool = if laid_out { trim_cutter(doc, g, item, tool)? } else { tool };
        let look = doc.get(item)?.clone();
        let n = doc.get_mut(g)?;
        take_look(n, &look);
        // The result is drawn from the group, never its operands: it takes the layer's opacity. In
        // an outer boolean group it also combines the way the layer did.
        (n.opacity, n.blend, n.bool_op) = (look.opacity, look.blend, look.bool_op);
        // It also stands in for the layer among its siblings: as their mask and in the layout.
        (n.is_mask, n.mask_type, n.constraints, n.child_layout) = (look.is_mask, look.mask_type, look.constraints, look.child_layout);
        for c in [item, tool] {
            let c = doc.get_mut(c)?;
            (c.bool_op, c.is_mask) = (None, false);
        }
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

/// A boolean group's box covers all of its operands, and an auto layout frame places, sizes and
/// pins the group by that box: in the flow, with fill sizing, or absolutely by its constraints. So
/// that the group is the size `item` was, whatever the size of the cutter `tool`, a cutter that
/// reaches past `item` gives way to a vector of only the part of it over `item` (the area it fills
/// as an operand, clipped to `item`'s box and what `item` adds to the result). Subtract and
/// Intersect take nothing from beyond `item`, so the result is the same, and a later resize scales
/// the cut with the layer. The cutter's id after: `tool`, or the vector's. A cutter whose area
/// can't be worked out (past the path operations' caps, or empty) stays as it is: a larger group
/// beats a different result.
fn trim_cutter(doc: &mut Document, g: NodeId, item: NodeId, tool: NodeId) -> Result<NodeId> {
    // An operand's outline as the group reads it, in the group's space; `None` when the path
    // operations refuse it.
    let outline = |doc: &Document, id: NodeId| {
        let mut lone = Node::new(g, NodeKind::BooleanOp { op: BoolOp::Union }, "", 0.0, 0.0);
        lone.children = vec![id];
        figcraft_render::node_outline(doc, &lone).map(|(p, _)| p)
    };
    let box_of = |doc: &Document, id: NodeId| doc.node(id).map(|n| figcraft_geom::transform_rect_bbox(n.transform, n.local_rect()));
    let (Some(item_box), Some(tool_box)) = (box_of(doc, item), box_of(doc, tool)) else { return Ok(tool) };
    // A group the renderer refuses keeps its refusal.
    if figcraft_render::node_outline(doc, doc.get(g)?).is_none() {
        return Ok(tool);
    }
    let Some(item_area) = outline(doc, item) else { return Ok(tool) };
    let clip = if item_area.elements().is_empty() { item_box } else { item_box.union(item_area.bounding_box()) };
    if clip.union(tool_box) == clip {
        return Ok(tool);
    }
    let Some(area) = outline(doc, tool).filter(|p| !p.elements().is_empty()) else { return Ok(tool) };
    let Ok(cut) = figcraft_pathops::boolean_step(&area, &clip.to_path(0.1), BoolOp::Intersect) else { return Ok(tool) };
    let bb = if cut.elements().is_empty() { Rect::from_origin_size(clip.origin(), (0.0, 0.0)) } else { cut.bounding_box() };
    let mut local = cut;
    local.apply_affine(Affine::translate((-bb.x0, -bb.y0)));
    let mut network = VectorNetwork::from_path(&local);
    for r in &mut network.regions {
        r.winding = WindingRule::EvenOdd;
    }
    let index = doc.index_in_parent(tool);
    let name = doc.get(tool)?.name.clone();
    let vid = doc.alloc_id();
    let mut v = Node::new(vid, NodeKind::Vector { network: network.into() }, name, bb.width(), bb.height());
    v.transform = Affine::translate((bb.x0, bb.y0));
    v.fills = vec![Paint::solid(Color::DEFAULT_SHAPE)];
    doc.remove(tool)?;
    doc.insert(v, g, index)?;
    doc.fit_to_children(g)?;
    Ok(vid)
}

/// A boolean group's default name follows its operation; other names stay.
fn renamed(name: &str, op: BoolOp) -> String {
    let default = [BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect, BoolOp::Exclude].iter().any(|o| o.label() == name);
    if default { op.label().to_string() } else { name.to_string() }
}
