//! Folding a mind map's branches: a folded node hides the branches leaving it and every node under
//! them, shows how many nodes it holds, and its map is laid out without them; unfolding brings them
//! back (`board.mindMapFold`). The flag is the node's own (`BoardItem::MindNode { folded }`), so it
//! is saved, undone and synced with it; the normalize pass hides and shows the layers it covers
//! ([`sync_folds`]), which the outline still lists.

use std::collections::BTreeSet;

use figcraft_doc::{BoardItem, Document, NodeId};
use serde_json::{Value, json};

use super::super::{Result, Session, bad, boolean, get, id, is_board, owner_of_text, require, textedit};
use super::{Branch, Children, MindSides, arriving, branches, children_of, map_side, map_sides, target};
use crate::EngineError;

/// Whether `node` is a folded mind map node.
pub(super) fn is_folded(doc: &Document, node: NodeId) -> bool {
    doc.node(node).is_some_and(|n| matches!(n.board, Some(BoardItem::MindNode { folded: true })))
}

/// The nodes under `top` (not `top` itself) and the branches joining them to it, depth first; a
/// node met twice (a loop of branches) is taken once.
fn below(kids: &Children, top: NodeId) -> (Vec<NodeId>, Vec<NodeId>) {
    let (mut nodes, mut lines, mut seen, mut todo) = (Vec::new(), Vec::new(), BTreeSet::from([top]), vec![top]);
    while let Some(n) = todo.pop() {
        for k in kids.get(&n).into_iter().flatten() {
            if seen.insert(k.child) {
                nodes.push(k.child);
                lines.push(k.line);
                todo.push(k.child);
            }
        }
    }
    (nodes, lines)
}

/// Every layer a fold hides in `doc`: the branches leaving a folded node and every node and branch
/// under them.
pub(super) fn folded_away(doc: &Document, bs: &[Branch]) -> BTreeSet<NodeId> {
    let (_, kids) = children_of(bs);
    let mut away = BTreeSet::new();
    for top in kids.keys().copied().filter(|n| is_folded(doc, *n)) {
        if away.contains(&top) {
            continue;
        }
        let (nodes, lines) = below(&kids, top);
        away.extend(nodes);
        away.extend(lines);
    }
    away
}

/// After an edit: a layer a fold now hides that it didn't before is hidden, and one it no longer
/// hides is shown again (a layer hidden or shown by hand otherwise keeps its state). The layers
/// whose visibility changed come back.
pub(super) fn sync_folds(doc: &mut Document, before: &Document, bs: &[Branch]) -> BTreeSet<NodeId> {
    let any = |d: &Document| d.nodes().any(|n| matches!(n.board, Some(BoardItem::MindNode { folded: true })));
    let now = if any(doc) { folded_away(doc, bs) } else { BTreeSet::new() };
    let was = if any(before) { folded_away(before, &branches(before)) } else { BTreeSet::new() };
    let mut changed = BTreeSet::new();
    for (ids, show) in [(now.difference(&was), false), (was.difference(&now), true)] {
        for &id in ids {
            if let Some(n) = doc.node_mut(id)
                && n.visible != show
            {
                n.visible = show;
                changed.insert(id);
            }
        }
    }
    changed
}

/// `node` and every folded node above it are unfolded, so whatever hangs from it is in sight.
pub(super) fn unfold_to(doc: &mut Document, bs: &[Branch], node: NodeId) {
    let mut at = node;
    for _ in 0..=bs.len() {
        if let Some(BoardItem::MindNode { folded }) = doc.node_mut(at).and_then(|n| n.board.as_mut()) {
            *folded = false;
        }
        let Some(b) = arriving(bs, at) else { break };
        at = b.parent;
    }
}

/// A mind map node's fold, as its toggle shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MindFold {
    /// Whether its branches are folded away.
    pub folded: bool,
    /// How many nodes hang under it, at any depth (the badge's count when folded).
    pub count: usize,
    /// The side of the node its branches leave from: `right`, `left` or `down` (a first node on
    /// both sides: `right`).
    pub side: &'static str,
}

/// The fold of mind map node `node`: `None` for anything else, or a node with nothing under it.
pub fn mind_fold(doc: &Document, node: NodeId) -> Option<MindFold> {
    if !is_board(doc) || !matches!(doc.node(node)?.board, Some(BoardItem::MindNode { .. })) {
        return None;
    }
    let bs = branches(doc);
    let (_, kids) = children_of(&bs);
    let (nodes, _) = below(&kids, node);
    if nodes.is_empty() {
        return None;
    }
    let side = if arriving(&bs, node).is_some() {
        map_side(&bs, node).id()
    } else {
        match map_sides(doc, &bs, node) {
            MindSides::Left => "left",
            MindSides::Down => "down",
            MindSides::Right | MindSides::Both => "right",
        }
    };
    Some(MindFold { folded: is_folded(doc, node), count: nodes.len(), side })
}

/// The folded mind map nodes of page `page` that are in sight and have something under them: each
/// shows its count.
pub fn mind_folded_nodes(doc: &Document, page: NodeId) -> Vec<NodeId> {
    if !is_board(doc) {
        return Vec::new();
    }
    let folded: Vec<NodeId> =
        doc.nodes().filter(|n| n.visible && matches!(n.board, Some(BoardItem::MindNode { folded: true }))).map(|n| n.id).collect();
    if folded.is_empty() {
        return folded;
    }
    let bs = branches(doc);
    let parents: BTreeSet<NodeId> = bs.iter().map(|b| b.parent).collect();
    folded.into_iter().filter(|n| parents.contains(n) && doc.page_of(*n) == Some(page)).collect()
}

/// `board.mindMapFold {id?, folded?}`: the node's branches and everything under them are hidden
/// (or shown again), and the map lays itself out without them. A selection or text edit inside
/// what folds away moves to the node.
pub(in super::super) fn mind_map_fold(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapFold";
    require(s, cmd)?;
    if get(p, "folded").is_some_and(|v| !v.is_boolean()) {
        return Err(bad(cmd, "`folded` is true or false"));
    }
    let doc = s.doc()?;
    let node = id(p, "id").or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    let Some(BoardItem::MindNode { folded: was }) = doc.get(node)?.board else {
        return Err(bad(cmd, "that isn't a mind map node"));
    };
    let bs = branches(doc);
    let (_, kids) = children_of(&bs);
    let (nodes, _) = below(&kids, node);
    if nodes.is_empty() {
        return Err(bad(cmd, "that node has no branches to fold"));
    }
    let folded = boolean(p, "folded").unwrap_or(!was);
    if folded {
        let hidden: BTreeSet<NodeId> = nodes.iter().copied().collect();
        let inside = |i: &NodeId| hidden.contains(&owner_of_text(doc, *i).unwrap_or(*i));
        let editing = s.ds()?.text_edit.as_ref().map(|t| t.id);
        let (typing, picked) = (editing.is_some_and(|t| inside(&t)), s.selection().iter().any(inside));
        if typing {
            textedit::end(s)?;
        }
        if typing || picked {
            s.set_selection(vec![node]);
        }
    }
    if let Some(BoardItem::MindNode { folded: f }) = s.doc_mut()?.node_mut(node).and_then(|n| n.board.as_mut()) {
        *f = folded;
    }
    Ok(json!({"id": node, "folded": folded, "count": nodes.len()}))
}
