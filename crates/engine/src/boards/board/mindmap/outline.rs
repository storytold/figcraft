//! A mind map as an outline (#2642): its nodes' texts as an indented list, depth first in the map's
//! order (`board.mindMapOutline`), and moving a node with everything under it to another place in
//! that list (`board.mindMapMove`), which the map then shows.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{BoardItem, Document, MIND_MAX_NODES, NodeId};
use serde_json::{Value, json};

use super::super::{Result, Session, bad, get, id, is_board, require, text_of};
use super::{
    Branch, Grow, arriving, branches, child_side, children_of, hangs_under, lay_out_ranked, map_children, map_root, set_routing, set_side, target,
    under,
};
use crate::EngineError;
use crate::params::f64_of;

/// The ways a node's children grow, in outline order.
pub(super) const GROWS: [Grow; 3] = [Grow::Right, Grow::Left, Grow::Down];

/// One row of a map's outline: a node, how deep it is (the first node: 0) and its text.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineRow {
    pub id: NodeId,
    pub depth: usize,
    pub text: String,
}

/// The map of mind map node `node` as an outline: its first node, then every node under it depth
/// first, siblings in the map's order (the right side top to bottom, then the left side, then an
/// org chart's row left to right). Empty when `node` isn't a mind map node.
pub fn mind_outline(doc: &Document, node: NodeId) -> Vec<OutlineRow> {
    if !is_board(doc) || doc.node(node).is_none_or(|n| !matches!(n.board, Some(BoardItem::MindNode { .. }))) {
        return Vec::new();
    }
    let bs = branches(doc);
    let text = |id: NodeId| text_of(doc, id).and_then(|t| doc.node(t)).and_then(|t| t.kind.text()).map(|t| t.characters.clone()).unwrap_or_default();
    let (mut rows, mut todo, mut seen) = (Vec::new(), vec![(map_root(&bs, node), 0)], BTreeSet::new());
    while let Some((id, depth)) = todo.pop() {
        if rows.len() >= MIND_MAX_NODES || !seen.insert(id) {
            continue;
        }
        rows.push(OutlineRow { id, depth, text: text(id) });
        let kids: Vec<NodeId> = GROWS.into_iter().flat_map(|g| map_children(doc, &bs, id, g)).collect();
        todo.extend(kids.into_iter().rev().map(|k| (k, depth + 1)));
    }
    rows
}

pub(in super::super) fn mind_map_outline(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapOutline";
    require(s, cmd)?;
    let from = id(p, "id").or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    let rows = mind_outline(s.doc()?, from);
    if rows.is_empty() {
        return Err(bad(cmd, "that isn't a mind map node"));
    }
    Ok(json!({"rows": rows.iter().map(|r| json!({"id": r.id, "depth": r.depth, "text": r.text})).collect::<Vec<_>>()}))
}

/// A step a row takes in the outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineStep {
    /// Before its previous sibling.
    Up,
    /// After its next sibling.
    Down,
    /// The last child of its previous sibling.
    In,
    /// Its parent's sibling, right after the parent.
    Out,
}

/// The row of row `i`'s parent.
fn parent_row(rows: &[OutlineRow], i: usize) -> Option<usize> {
    let d = rows.get(i)?.depth.checked_sub(1)?;
    rows.get(..i)?.iter().rposition(|r| r.depth == d)
}

/// Row `i`'s place among its siblings.
fn sibling_index(rows: &[OutlineRow], i: usize) -> usize {
    let (d, from) = (rows.get(i).map_or(0, |r| r.depth), parent_row(rows, i).map_or(0, |p| p + 1));
    rows.get(from..i).map_or(0, |s| s.iter().filter(|r| r.depth == d).count())
}

/// Where row `i` goes on `step`: its new parent and its place among that parent's other children
/// (`None`: the end). `None` when it can't go that way (a first node never moves).
pub fn outline_step(rows: &[OutlineRow], i: usize, step: OutlineStep) -> Option<(NodeId, Option<usize>)> {
    let (row, parent) = (rows.get(i)?, parent_row(rows, i)?);
    let parent_id = rows.get(parent)?.id;
    // The rows after `i` down to the end of its parent's children.
    let mut after = rows.get(i + 1..)?.iter().take_while(|r| r.depth >= row.depth);
    let at = sibling_index(rows, i);
    match step {
        OutlineStep::Up => at.checked_sub(1).map(|k| (parent_id, Some(k))),
        OutlineStep::Down => after.any(|r| r.depth == row.depth).then_some((parent_id, Some(at + 1))),
        OutlineStep::In => rows.get(parent + 1..i)?.iter().rev().find(|r| r.depth == row.depth).map(|r| (r.id, None)),
        OutlineStep::Out => {
            let grand = parent_row(rows, parent)?;
            Some((rows.get(grand)?.id, Some(sibling_index(rows, parent) + 1)))
        }
    }
}

/// Where row `from` (with the rows under it) goes when dropped in the gap above row `gap` (the
/// list's length: below the last row): the sibling of the row under the gap, before it, or of the
/// last row, after it. `None` for a drop that changes nothing, on or above the first node, or
/// into its own rows.
pub fn outline_drop(rows: &[OutlineRow], from: usize, gap: usize) -> Option<(NodeId, Option<usize>)> {
    let d = rows.get(from)?.depth;
    let end = rows.get(from + 1..)?.iter().position(|r| r.depth <= d).map_or(rows.len(), |k| from + 1 + k);
    if gap == 0 || (gap > from && gap < end) || gap == from {
        return None;
    }
    // The row whose sibling it becomes, and whether it goes before it.
    let (beside, before) = if gap < rows.len() { (gap, true) } else { (rows.len() - 1, false) };
    if (from..end).contains(&beside) || (gap == end && rows.get(gap).is_none_or(|r| r.depth == d)) {
        return None;
    }
    let parent = parent_row(rows, beside)?;
    let mut at = sibling_index(rows, beside) + usize::from(!before);
    // The moved row no longer counts among the siblings before it.
    if parent_row(rows, from) == Some(parent) && from < beside {
        at -= 1;
    }
    Some((rows.get(parent)?.id, Some(at)))
}

/// Every node's place among its siblings that grow the same way, as the map orders them now.
fn ranks(doc: &Document, bs: &[Branch]) -> BTreeMap<NodeId, usize> {
    let parents: BTreeSet<NodeId> = bs.iter().map(|b| b.parent).collect();
    let mut rank = BTreeMap::new();
    for p in parents {
        for g in GROWS {
            rank.extend(map_children(doc, bs, p, g).into_iter().enumerate().map(|(i, c)| (c, i)));
        }
    }
    rank
}

/// `board.mindMapMove {id, parent?, index?}`: node `id`, with everything under it, hangs from
/// `parent` (default: its own) at `index` among that parent's other children in outline order
/// (default: the end), growing the way of the sibling it lands next to, and the map is laid out at
/// once in that order.
pub(in super::super) fn mind_map_move(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapMove";
    require(s, cmd)?;
    let node = id(p, "id").ok_or_else(|| bad(cmd, "`id` is the mind map node to move"))?;
    let doc = s.doc()?;
    if !matches!(doc.get(node)?.board, Some(BoardItem::MindNode { .. })) {
        return Err(bad(cmd, "that isn't a mind map node"));
    }
    let bs = branches(doc);
    let a = arriving(&bs, node).ok_or_else(|| bad(cmd, "a first node hangs from nothing: move it on the canvas"))?;
    let parent = id(p, "parent").unwrap_or(a.parent);
    if !matches!(doc.get(parent)?.board, Some(BoardItem::MindNode { .. })) || doc.page_of(parent) != doc.page_of(node) {
        return Err(bad(cmd, "`parent` is a mind map node on the same page"));
    }
    if parent == node || hangs_under(&bs, parent, node) {
        return Err(bad(cmd, "a node can't hang from itself or from a node under it"));
    }
    if map_root(&bs, parent) != map_root(&bs, node) {
        return Err(bad(cmd, "`parent` is a node of the same mind map"));
    }
    let sibs: Vec<(NodeId, Grow)> =
        GROWS.into_iter().flat_map(|g| map_children(doc, &bs, parent, g).into_iter().map(move |c| (c, g))).filter(|(c, _)| *c != node).collect();
    let index = match get(p, "index") {
        None => sibs.len(),
        Some(v) => match f64_of(v) {
            Some(i) if i.fract() == 0.0 && (0.0..=sibs.len() as f64).contains(&i) => i as usize,
            _ => return Err(bad(cmd, format!("`index` is a whole number from 0 to {} (the parent's other children)", sibs.len()))),
        },
    };
    let near = sibs.get(index).or_else(|| index.checked_sub(1).and_then(|k| sibs.get(k)));
    let grow = near.map_or_else(|| if parent == a.parent { a.grow } else { child_side(&bs, parent) }, |s| s.1);
    let (before, after) = sibs.split_at(index);
    let group: Vec<NodeId> =
        before.iter().filter(|s| s.1 == grow).map(|s| s.0).chain([node]).chain(after.iter().filter(|s| s.1 == grow).map(|s| s.0)).collect();
    let mut rank = ranks(doc, &bs);
    rank.extend(group.iter().enumerate().map(|(i, c)| (*c, i)));
    let (_, kids) = children_of(&bs);
    let below: Vec<NodeId> = under(doc, &kids, node, a.grow, &mut BTreeSet::from([node])).into_iter().map(|(k, _)| k.line).collect();
    let (root, turn) = (map_root(&bs, parent), (a.grow == Grow::Down) != (grow == Grow::Down));
    // A node in sight moved under a folded one opens it; one a fold hides moves among the hidden.
    let in_sight = !super::fold::folded_away(doc, &bs).contains_key(&node);
    let doc = s.doc_mut()?;
    if in_sight {
        super::fold::unfold_to(doc, &bs, parent);
    }
    for (k, line) in std::iter::once(a.line).chain(below).enumerate() {
        let Some(BoardItem::Connector(c)) = doc.node_mut(line).and_then(|n| n.board.as_mut()) else { continue };
        let (out, back) = grow.sides();
        // Its own branch leaves the new parent; the ones under it follow its way.
        if k == 0 {
            c.from = figcraft_doc::End::Node { node: parent, side: out, at: None };
        } else {
            set_side(&mut c.from, out);
        }
        set_side(&mut c.to, back);
        if turn {
            set_routing(c, grow.routing());
        }
    }
    lay_out_ranked(doc, root, &rank);
    Ok(json!({"id": node, "parent": parent, "index": index}))
}
