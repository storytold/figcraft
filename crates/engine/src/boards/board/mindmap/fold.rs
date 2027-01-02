//! Folding a mind map's branches: a folded node hides the branches leaving it (with their labels)
//! and every node under them, shows how many nodes it holds, and its map is laid out without them; unfolding brings them
//! back (`board.mindMapFold`). The flag is the node's own (`BoardItem::MindNode { folded }`), so it
//! is saved, undone and synced with it; the normalize pass hides and shows the layers it covers
//! ([`sync_folds`]), which the outline still lists.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{BoardItem, Document, NodeId};
use serde_json::{Value, json};

use super::super::{Result, Session, bad, boolean, get, is_board, opt_id, owner_of_text, require, textedit};
use super::{Branch, Children, MindSides, arriving, branches, children_of, map_side, map_sides, target};
use crate::EngineError;

/// Whether `node` is a folded mind map node.
pub(super) fn is_folded(doc: &Document, node: NodeId) -> bool {
    doc.node(node).is_some_and(|n| matches!(n.board, Some(BoardItem::MindNode { folded: true, .. })))
}

/// The nodes under `top` (not `top` itself) and the branches joining them to it, depth first; a
/// node met twice (a loop of branches) is taken once.
pub(super) fn below(kids: &Children, top: NodeId) -> (Vec<NodeId>, Vec<NodeId>) {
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

/// The labels in `doc` of the connectors `of` gives a value for, each with that value.
fn labels_with<T>(doc: &Document, of: impl Fn(NodeId) -> Option<T>) -> Vec<(NodeId, T)> {
    doc.nodes()
        .filter_map(|n| match n.board {
            Some(BoardItem::Label { connector }) => Some((n.id, of(connector)?)),
            _ => None,
        })
        .collect()
}

/// The labels in `doc` of branches `lines`.
fn labels_of(doc: &Document, lines: &[NodeId]) -> Vec<NodeId> {
    let lines: BTreeSet<NodeId> = lines.iter().copied().collect();
    labels_with(doc, |line| lines.contains(&line).then_some(())).into_iter().map(|(label, ())| label).collect()
}

/// Every layer a fold hides in `doc` (the branches leaving a folded node and every node and branch
/// under them), with a folded node that hides it: the outermost one.
pub(super) fn folded_away(doc: &Document, bs: &[Branch]) -> BTreeMap<NodeId, NodeId> {
    let (_, kids) = children_of(bs);
    let mut away = BTreeMap::new();
    for top in kids.keys().copied().filter(|n| is_folded(doc, *n)) {
        let (nodes, lines) = below(&kids, top);
        for id in nodes.into_iter().chain(lines) {
            away.entry(id).or_insert(top);
        }
    }
    // A branch's label goes with its branch.
    if !away.is_empty() {
        let labels: Vec<(NodeId, NodeId)> = labels_with(doc, |line| away.get(&line).copied());
        for (label, top) in labels {
            away.entry(label).or_insert(top);
        }
    }
    // A fold that is itself folded away: what it hides belongs to the fold above it.
    let tops: Vec<(NodeId, NodeId)> = away.iter().map(|(k, v)| (*k, *v)).collect();
    for (id, mut top) in tops {
        for _ in 0..=bs.len() {
            match away.get(&top) {
                Some(up) if *up != top => top = *up,
                _ => break,
            }
        }
        away.insert(id, top);
    }
    away
}

/// The layers recorded as hidden by hand under a fold (`kept_hidden`) on the mind map nodes of
/// `doc` that `with` picks.
fn kept_hidden(doc: &Document, with: impl Fn(NodeId) -> bool) -> BTreeSet<NodeId> {
    doc.nodes()
        .filter(|n| with(n.id))
        .filter_map(|n| match &n.board {
            Some(BoardItem::MindNode { kept_hidden, .. }) => Some(kept_hidden.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The folded node that hides layer `id` (a mind map node or branch), if a fold hides it.
fn folding(doc: &Document, id: NodeId) -> Option<NodeId> {
    let n = doc.node(id)?;
    let branch = |id: NodeId| matches!(doc.node(id).and_then(|c| c.board.as_ref()), Some(BoardItem::Connector(c)) if c.branch);
    let part = matches!(n.board, Some(BoardItem::MindNode { .. }))
        || branch(id)
        || matches!(n.board, Some(BoardItem::Label { connector }) if branch(connector));
    // A layer a fold hides is always hidden, so a shown one needs no look at the map.
    if !part || n.visible || !is_board(doc) {
        return None;
    }
    folded_away(doc, &branches(doc)).get(&id).copied()
}

/// Layer `id` shown or hidden by hand (Show/Hide, Hide others, its `visible` property). A layer a
/// fold hides stays hidden while it does: the fold records the wish (`kept_hidden`), so it shows
/// or stays hidden when the fold opens. Any other layer takes `visible` as it is.
pub(crate) fn set_visible(doc: &mut Document, id: NodeId, visible: bool) {
    if let Some(top) = folding(doc, id) {
        if let Some(BoardItem::MindNode { kept_hidden, .. }) = doc.node_mut(top).and_then(|n| n.board.as_mut()) {
            if visible {
                kept_hidden.remove(&id);
            } else {
                kept_hidden.insert(id);
            }
        }
        return;
    }
    if let Some(n) = doc.node_mut(id) {
        n.visible = visible;
    }
}

/// Whether any mind map node of `doc` is folded or keeps a record of layers hidden by hand.
fn any_fold(doc: &Document) -> bool {
    doc.nodes().any(|n| matches!(&n.board, Some(BoardItem::MindNode { folded, kept_hidden }) if *folded || !kept_hidden.is_empty()))
}

/// The layers of `doc` hidden only by a fold: they show once it opens. A copy of one is a layer of
/// its own, shown (a fold copied with it hides it again).
pub(crate) fn hidden_by_fold(doc: &Document) -> BTreeSet<NodeId> {
    if !is_board(doc) || !any_fold(doc) {
        return BTreeSet::new();
    }
    let kept = kept_hidden(doc, |_| true);
    folded_away(doc, &branches(doc)).into_keys().filter(|id| !kept.contains(id)).collect()
}

/// After an edit, every layer a fold hides is hidden, and one it no longer hides shows again unless
/// it was hidden by hand. A layer hidden by hand before a fold reached it is recorded on the folded
/// node (`kept_hidden`) and stays hidden when it unfolds; one shown by hand while folded away stays
/// hidden until the fold opens, then shows. A folded node left with nothing under it is unfolded.
/// The layers whose visibility changed come back.
pub(super) fn sync_folds(doc: &mut Document, before: &Document, bs: &[Branch]) -> BTreeSet<NodeId> {
    if !any_fold(doc) && !any_fold(before) {
        return BTreeSet::new();
    }
    let now = folded_away(doc, bs);
    let was = folded_away(before, &branches(before));
    // A folded node deleted by this edit takes no record with it: what it kept hidden stays hidden.
    let mut kept = kept_hidden(doc, |_| true);
    kept.extend(kept_hidden(before, |id| !doc.contains(id)));
    let mut changed = BTreeSet::new();
    // Only a layer that changes is touched: taking one to write marks it changed.
    let mut set = |doc: &mut Document, id: NodeId, show: bool| {
        if doc.node(id).is_some_and(|n| n.visible != show)
            && let Some(n) = doc.node_mut(id)
        {
            n.visible = show;
            changed.insert(id);
        }
    };
    for &id in now.keys() {
        let Some(n) = doc.node(id) else { continue };
        if !was.contains_key(&id) {
            // Reached by a fold just now: hidden already means hidden by hand. A layer made by this
            // edit (a copy, a paste) is hidden by the fold it came with, whose own record (copied
            // with it) says what was hidden by hand.
            if !n.visible && before.contains(id) {
                kept.insert(id);
            }
        } else if n.visible && before.node(id).is_some_and(|b| !b.visible) {
            // Shown by hand while folded away: it shows once the fold opens.
            kept.remove(&id);
        }
        set(doc, id, false);
    }
    for &id in was.keys().filter(|i| !now.contains_key(i)) {
        if !kept.remove(&id) {
            set(doc, id, true);
        }
    }
    // The record, on the folded node that hides each layer; nothing on the others.
    let parents: BTreeSet<NodeId> = bs.iter().map(|b| b.parent).collect();
    let mut by_top: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
    for id in kept {
        if let Some(top) = now.get(&id) {
            by_top.entry(*top).or_default().insert(id);
        }
    }
    // A node whose fold and record are already right is left alone.
    let stale: Vec<(NodeId, BTreeSet<NodeId>)> = doc
        .nodes()
        .filter_map(|n| match &n.board {
            Some(BoardItem::MindNode { folded, kept_hidden }) => {
                let want = by_top.remove(&n.id).unwrap_or_default();
                (*kept_hidden != want || (*folded && !parents.contains(&n.id))).then_some((n.id, want))
            }
            _ => None,
        })
        .collect();
    for (id, want) in stale {
        if let Some(BoardItem::MindNode { folded, kept_hidden }) = doc.node_mut(id).and_then(|n| n.board.as_mut()) {
            *kept_hidden = want;
            if *folded && !parents.contains(&id) {
                *folded = false;
            }
        }
    }
    changed
}

/// `node` and every folded node above it are unfolded, so whatever hangs from it is in sight.
pub(super) fn unfold_to(doc: &mut Document, bs: &[Branch], node: NodeId) {
    let mut at = node;
    for _ in 0..=bs.len() {
        if is_folded(doc, at)
            && let Some(BoardItem::MindNode { folded, .. }) = doc.node_mut(at).and_then(|n| n.board.as_mut())
        {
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
        doc.nodes().filter(|n| n.visible && matches!(n.board, Some(BoardItem::MindNode { folded: true, .. }))).map(|n| n.id).collect();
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
    let given = opt_id(cmd, p, "id")?;
    let doc = s.doc()?;
    let node = given.or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    let Some(BoardItem::MindNode { folded: was, .. }) = doc.get(node)?.board else {
        return Err(bad(cmd, "that isn't a mind map node"));
    };
    let bs = branches(doc);
    let (_, kids) = children_of(&bs);
    let (nodes, lines) = below(&kids, node);
    if nodes.is_empty() {
        return Err(bad(cmd, "that node has no branches to fold"));
    }
    let folded = boolean(p, "folded").unwrap_or(!was);
    if folded {
        // The nodes and the branches the fold hides, with the branches' labels.
        let mut hidden: BTreeSet<NodeId> = nodes.iter().chain(&lines).copied().collect();
        hidden.extend(labels_of(doc, &lines));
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
    if let Some(BoardItem::MindNode { folded: f, .. }) = s.doc_mut()?.node_mut(node).and_then(|n| n.board.as_mut()) {
        *f = folded;
    }
    Ok(json!({"id": node, "folded": folded, "count": nodes.len()}))
}
