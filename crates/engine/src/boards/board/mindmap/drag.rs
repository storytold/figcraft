//! Dragging a mind map node on the canvas (#2226): the node leaves its branch and follows the
//! pointer with everything under it, while the rest of its map closes up. The node of the same map
//! under the pointer is outlined, and a gap between two siblings shows a line. Let go on a node, the
//! dragged one becomes that node's last child; let go in a gap, it goes there (`board.mindMapMove`,
//! one undo step); let go clear of the map's bounds, it leaves the map with everything under it
//! as a map of its own (one undo step); anywhere else (its own nodes included), it goes back.

use std::collections::BTreeSet;

use figcraft_doc::{BoardItem, Document, MIND_MAX_NODES, NodeId};
use figcraft_geom::{Point, Rect, Vec2};
use serde_json::json;

use super::super::{Result, Session, is_board};
use super::outline::GROWS;
use super::{Branch, Grow, arriving, branches, children_of, map_children, map_root};
use crate::cmd::arrange::move_world;
use crate::tools::Gesture;

/// Where a dragged node lands: hanging from `parent` at `index` among its other children in
/// outline order (`None`: the end), and the line that marks a gap between two siblings.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Landing {
    parent: NodeId,
    index: Option<usize>,
    line: Option<[f64; 4]>,
}

/// Where the pointer at `p` lands the node taken off its branch in `doc` (the drag's preview), in
/// the map of first node `root`: on a node of that map, or in a gap between two of its siblings.
/// The dragged node and everything under it are no longer in that map, so a drop on them lands
/// nowhere.
fn landing(doc: &Document, root: NodeId, p: Point) -> Option<Landing> {
    let bs = branches(doc);
    let mut nodes = map_nodes(&bs, root);
    // What a fold hides is not there to land on, nor are the gaps between its nodes.
    nodes.retain(|t| doc.node(*t).is_some_and(|n| n.visible));
    let on_node = |t: &NodeId| doc.node(*t).is_some_and(|n| matches!(n.board, Some(BoardItem::MindNode { .. })));
    if let Some(t) = nodes.iter().copied().filter(on_node).find(|t| doc.world_bounds(*t).is_some_and(|r| r.contains(p))) {
        return Some(Landing { parent: t, index: None, line: None });
    }
    for &parent in nodes.iter().filter(|n| !super::fold::is_folded(doc, **n)) {
        // The siblings that grow the ways before this one come first in outline order.
        let mut before = 0;
        for g in GROWS {
            let sibs = map_children(doc, &bs, parent, g);
            let rects: Vec<Rect> = sibs.iter().filter_map(|s| doc.world_bounds(*s)).collect();
            if rects.len() == sibs.len() {
                for (i, w) in rects.windows(2).enumerate() {
                    if let Some(line) = gap(w[0], w[1], g, p) {
                        return Some(Landing { parent, index: Some(before + i + 1), line: Some(line) });
                    }
                }
            }
            before += sibs.len();
        }
    }
    None
}

/// The line between siblings `a` and `b` (next to each other, growing `g`) when `p` is between
/// their middles and across their column (an org chart: their row): halfway between them, as long
/// as they are wide (tall).
fn gap(a: Rect, b: Rect, g: Grow, p: Point) -> Option<[f64; 4]> {
    let span = a.union(b);
    if g == Grow::Down {
        let x = (a.x1 + b.x0) / 2.0;
        (p.x > a.center().x && p.x < b.center().x && p.y >= span.y0 && p.y <= span.y1).then_some([x, span.y0, x, span.y1])
    } else {
        let y = (a.y1 + b.y0) / 2.0;
        (p.y > a.center().y && p.y < b.center().y && p.x >= span.x0 && p.x <= span.x1).then_some([span.x0, y, span.x1, y])
    }
}

impl Session {
    /// The mind map node a Move drag of `ids` takes off its branch, and its map's first node: one
    /// node of a board that hangs from another as the drag began (a first node carries its map).
    pub(crate) fn mind_dragged(&self, ids: &[NodeId]) -> Option<(NodeId, NodeId)> {
        let [node] = ids else { return None };
        let doc = &self.ds().ok()?.interaction.as_ref()?.doc;
        if !is_board(doc) || !matches!(doc.node(*node)?.board, Some(BoardItem::MindNode { .. })) {
            return None;
        }
        let bs = branches(doc);
        arriving(&bs, *node)?;
        Some((*node, map_root(&bs, *node)))
    }

    /// One step of the drag, `d` from where it started with the pointer at `p`: the node off its
    /// branch, moved by `d` with everything under it, and where it would land shown.
    pub(crate) fn mind_drag(&mut self, node: NodeId, root: NodeId, d: Vec2, p: Point) -> Result<()> {
        self.preview(|doc, _| {
            if let Some(a) = arriving(&branches(doc), node) {
                // The normalize pass then lays the node's own part out from it, as a first node's.
                let _ = doc.remove(a.line);
            }
            move_world(doc, node, d.x, d.y)
        })?;
        let to = landing(self.doc()?, root, p);
        if let Some(it) = self.ds_mut()?.interaction.as_mut() {
            it.moved_by = None;
        }
        let ov = &mut self.tool.overlay;
        ov.drop_target = to.filter(|l| l.line.is_none()).map(|l| l.parent);
        ov.insert_line = to.and_then(|l| l.line);
        ov.guides.clear();
        Ok(())
    }

    /// Gesture `g` let go with the pointer at `p`. A mind map node's drag: the preview goes, the
    /// node moves where it lands in one undo step (or stays where it was), and nothing is left to
    /// release. Let go clear of its map, it stays off its branch where it was dropped, the first
    /// node of a map of its own laid out from it, as the preview shows it (one undo step). Any
    /// other gesture comes back as it was.
    pub(crate) fn mind_release(&mut self, g: Gesture, p: Point) -> Result<Gesture> {
        let Gesture::Move { ids, moved: true, duplicate: false, .. } = &g else { return Ok(g) };
        let Some((node, root)) = self.mind_dragged(ids) else { return Ok(g) };
        let to = landing(self.doc()?, root, p);
        if to.is_none() && self.mind_clear(node, root) {
            self.commit_interaction()?;
            return Ok(Gesture::None);
        }
        self.cancel_interaction()?;
        if let Some(l) = to {
            self.execute("board.mindMapMove", &json!({"id": node, "parent": l.parent, "index": l.index}))?;
        }
        Ok(Gesture::None)
    }

    /// Whether dragged node `node`, where the drag shows it, is clear of the bounds its map of
    /// first node `root` had as the drag began (the dragged node and everything under it included).
    fn mind_clear(&self, node: NodeId, root: NodeId) -> bool {
        let Ok(ds) = self.ds() else { return false };
        let (Some(it), Some(at)) = (ds.interaction.as_ref(), ds.doc.world_bounds(node)) else { return false };
        map_bounds(&it.doc, root).is_some_and(|b| !overlaps(at, b))
    }
}

/// The bounds of every node of the map of first node `root` in `doc` that a fold doesn't hide:
/// `None` when one has no place.
fn map_bounds(doc: &Document, root: NodeId) -> Option<Rect> {
    let bs = branches(doc);
    let away = super::fold::folded_away(doc, &bs);
    let nodes = map_nodes(&bs, root);
    nodes.iter().filter(|n| !away.contains_key(n)).try_fold(doc.world_bounds(root)?, |b, n| Some(b.union(doc.world_bounds(*n)?)))
}

/// The map of first node `root` on branches `bs`, breadth first from it, at most
/// [`MIND_MAX_NODES`] nodes.
fn map_nodes(bs: &[Branch], root: NodeId) -> Vec<NodeId> {
    let (_, kids) = children_of(bs);
    let (mut nodes, mut seen) = (vec![root], BTreeSet::from([root]));
    let mut at = 0;
    while let Some(n) = nodes.get(at).copied() {
        for k in kids.get(&n).into_iter().flatten() {
            if nodes.len() < MIND_MAX_NODES && seen.insert(k.child) {
                nodes.push(k.child);
            }
        }
        at += 1;
    }
    nodes
}

/// Whether `a` and `b` share some area (touching edges don't).
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}
