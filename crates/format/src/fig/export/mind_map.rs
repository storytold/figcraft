//! A whiteboard's mind maps in a `.jam` (#246), as the `.jam` import reads them
//! ([`super::super::map`]): each node is written as its frame holding its text, and every node but
//! the first names its parent and its place among its siblings (`diagramParentIndex`). The tree is
//! kept on the nodes, so a branch isn't written as a layer of its own: the reader draws one from
//! each parent to its child. A labelled branch is written as its connector carrying its label,
//! marked for FigCraft as the branch ([`CONNECTOR_STASH`](crate::fig::map::CONNECTOR_STASH)), so
//! the reader takes it for the branch. Each node is marked as one for FigCraft
//! ([`MIND_NODE_STASH`]): a first node with nothing under it reopens as a mind map node, a fold is
//! kept with the layers under it hidden by hand, and an org chart's first node says so. A branch
//! hidden by hand is written as its connector too, so it keeps its visibility. A map the reader couldn't rebuild (a node holding
//! a picture or drawing a box, a turned node, nodes in different frames, a node past the reader's
//! coordinate range) is written as its frames joined by its branches as connectors, shown where
//! only a fold hid them, with a note.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{BoardItem, Connector, End, MIND_MAX_DEPTH, MIND_MAX_NODES, Node, NodeId, NodeKind, Side};

use super::board::named;
use super::{Exporter, Fields, Kv, LAYERS, arr, guid, o, position, s};
use crate::fig::map::MIND_NODE_STASH;

/// The tree of a board's mind maps as the export writes it.
#[derive(Default)]
pub(super) struct MindTree {
    /// Node → its parent and its place among its siblings, for the maps written as trees.
    parents: BTreeMap<NodeId, (NodeId, usize)>,
    /// The branches the nodes' parent links stand for: not written as layers.
    pub(super) lines: BTreeSet<NodeId>,
    /// The branches of the maps written as trees that are written as connectors (labelled, or
    /// hidden by hand): only these are marked for FigCraft as their node's branch.
    pub(super) branches: BTreeSet<NodeId>,
    /// Every node of the maps written as trees: each is marked as a FigCraft mind map node.
    marked: BTreeSet<NodeId>,
    /// The first nodes of the maps written as trees that grow down as org charts.
    down: BTreeSet<NodeId>,
    /// The side (`left`, `right`) of its first node each first node's child grows on.
    sides: BTreeMap<NodeId, &'static str>,
    /// The layers of maps written as plain layers that only a fold hid: they are written shown.
    pub(super) unfolded: BTreeSet<NodeId>,
    /// The layers of every map that only a fold hides (its nodes, branches and their labels): a
    /// label's own visibility counts them as shown.
    pub(super) fold_hidden: BTreeSet<NodeId>,
}

/// Why the reader couldn't rebuild a map from node `n`'s layer, if it can't.
fn unreadable(doc: &figcraft_doc::Document, n: &Node) -> Option<&'static str> {
    let [a, b, c, d, x, y] = n.transform.as_coeffs();
    if (a, b, c, d) != (1.0, 0.0, 0.0, 1.0) {
        return Some("is turned");
    }
    // The reader takes a layer's place only within its coordinate range.
    let max = crate::rest::props::MAX_SIZE;
    if !(x.abs() <= max && y.abs() <= max) {
        return Some("lies too far from its page's or frame's origin");
    }
    if n.fills.iter().chain(&n.strokes).any(|p| p.visible) || n.effects.iter().any(|e| e.visible) {
        return Some("draws a box of its own");
    }
    match n.children.as_slice() {
        [only] if doc.node(*only).is_some_and(|t| matches!(t.kind, NodeKind::Text(_)) && t.children.is_empty()) => None,
        _ => Some("holds more than its text (a picture)"),
    }
}

/// The layers of map `map` (its nodes) that only a fold hides: the nodes under a folded node, the
/// branches reaching them and those branches' labels (`siblings`: each node's children;
/// `arriving`: each child's branch; `labels`: each labelled connector's label), hidden now, but not
/// those a folded node records as hidden by hand.
fn fold_hidden(
    doc: &figcraft_doc::Document,
    map: &[NodeId],
    siblings: &BTreeMap<NodeId, Vec<(f64, NodeId)>>,
    arriving: &BTreeMap<NodeId, (NodeId, NodeId, Side)>,
    labels: &BTreeMap<NodeId, NodeId>,
) -> BTreeSet<NodeId> {
    let (mut away, mut kept) = (BTreeSet::new(), BTreeSet::new());
    for &top in map {
        let Some(BoardItem::MindNode { folded: true, kept_hidden }) = doc.node(top).and_then(|n| n.board.as_ref()) else { continue };
        kept.extend(kept_hidden.iter().copied());
        let mut todo = vec![top];
        while let Some(at) = todo.pop() {
            for &(_, kid) in siblings.get(&at).into_iter().flatten() {
                if away.insert(kid) {
                    todo.push(kid);
                    if let Some(&(line, _, _)) = arriving.get(&kid) {
                        away.insert(line);
                        away.extend(labels.get(&line).copied());
                    }
                }
            }
        }
    }
    away.into_iter().filter(|id| !kept.contains(id) && doc.node(*id).is_some_and(|n| !n.visible)).collect()
}

impl<'d> Exporter<'d> {
    /// Read the tree of every mind map on the board from its branches: the branch arriving at a
    /// node with the lowest id is its parent's, as the editor reads it. A branch joining layers that
    /// aren't written nodes stays a connector, with a note when it is written. A map whose nodes the reader couldn't
    /// rebuild it from is written as plain frames and connectors, with a note.
    pub(super) fn read_mind_tree(&mut self) {
        let doc = self.doc;
        // The mind map nodes written.
        let mind_nodes: BTreeSet<NodeId> =
            doc.nodes().filter(|n| self.ids.contains_key(&n.id) && matches!(n.board, Some(BoardItem::MindNode { .. }))).map(|n| n.id).collect();
        let is_node = |id: NodeId| mind_nodes.contains(&id);
        // Each labelled connector's label.
        let labels: BTreeMap<NodeId, NodeId> = doc
            .nodes()
            .filter_map(|n| match n.board {
                Some(BoardItem::Label { connector }) => Some((connector, n.id)),
                _ => None,
            })
            .collect();
        // Child → (branch, parent, the side the branch leaves its parent by).
        let mut arriving: BTreeMap<NodeId, (NodeId, NodeId, Side)> = BTreeMap::new();
        // Every branch joining two nodes: one that isn't the branch arriving at its node is reported.
        let mut joining = Vec::new();
        // Written branches with an end off the written nodes (moved onto a shape, or a free end).
        let mut astray = Vec::new();
        for n in doc.nodes() {
            let Some(BoardItem::Connector(Connector { from, to, branch: true, .. })) = n.board else { continue };
            if !self.ids.contains_key(&n.id) {
                continue;
            }
            let (End::Node { node: a, side, .. }, End::Node { node: b, .. }) = (from, to) else {
                astray.push(n);
                continue;
            };
            if a == b || !is_node(a) || !is_node(b) {
                astray.push(n);
                continue;
            }
            joining.push(n);
            let entry = arriving.entry(b).or_insert((n.id, a, side));
            if n.id < entry.0 {
                *entry = (n.id, a, side);
            }
        }
        let taken: BTreeSet<NodeId> = arriving.values().map(|a| a.0).collect();
        for n in joining.into_iter().filter(|n| !taken.contains(&n.id)) {
            self.warn(&format!(
                "{} reaches a node that has another branch, so it was written as a connector of its own",
                named("mind map branch", n)
            ));
        }
        for n in astray {
            self.warn(&format!("{} doesn't join two mind map nodes, so it was written as a connector of its own", named("mind map branch", n)));
        }
        // Siblings in the editor's order: left to right in an org chart, top to bottom on a side.
        let mut siblings: BTreeMap<NodeId, Vec<(f64, NodeId)>> = BTreeMap::new();
        for (&child, &(_, parent, side)) in &arriving {
            let Some(r) = doc.world_bounds(child) else { continue };
            siblings.entry(parent).or_default().push((if side == Side::Bottom { r.x0 } else { r.center().y }, child));
        }
        let mut parents = BTreeMap::new();
        for (&parent, kids) in &mut siblings {
            kids.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            parents.extend(kids.iter().enumerate().map(|(i, &(_, child))| (child, (parent, i))));
        }
        // Each map from its first node (one with no parent link), breadth first: it is written as a
        // tree only when the reader can rebuild it, else its parent links are left out.
        let mut tree = MindTree::default();
        let mut seen = BTreeSet::new();
        let roots: Vec<NodeId> = doc.nodes().filter(|n| is_node(n.id) && !parents.contains_key(&n.id)).map(|n| n.id).collect();
        for root in roots {
            let (mut map, mut depths) = (vec![root], vec![0_usize]);
            let mut at = 0;
            while let Some(&node) = map.get(at) {
                for &(_, kid) in siblings.get(&node).into_iter().flatten() {
                    if parents.contains_key(&kid) && seen.insert(kid) {
                        map.push(kid);
                        depths.push(depths[at] + 1);
                    }
                }
                at += 1;
            }
            let nodes: Vec<&Node> = map.iter().filter_map(|id| doc.node(*id)).collect();
            let big = map.len() > MIND_MAX_NODES || depths.iter().any(|d| *d > MIND_MAX_DEPTH);
            let why = nodes
                .iter()
                .find_map(|n| unreadable(doc, n).map(|why| (*n, why)))
                .or_else(|| {
                    let first = nodes.first()?.parent;
                    nodes.iter().find(|n| n.parent != first).map(|n| (*n, "sits in another frame or section than its map's first node"))
                })
                .or_else(|| nodes.first().filter(|_| big).map(|n| (*n, "starts a map too large or too deep to rebuild")));
            let hidden = fold_hidden(doc, &map, &siblings, &arriving, &labels);
            if let Some((n, why)) = why {
                // Plain layers keep no fold: what only a fold hid is written shown.
                let more = if hidden.is_empty() { "" } else { ", unfolded (layers hidden by hand stay hidden)" };
                self.warn(&format!("{} {why}, so its map was written as frames joined by connectors{more}", named("mind map node", n)));
                tree.unfolded.extend(hidden.iter().copied());
                tree.fold_hidden.extend(hidden);
                continue;
            }
            tree.marked.extend(map.iter().copied());
            // An org chart: every branch leaves its first node from the bottom.
            let firsts: Vec<NodeId> = siblings.get(&root).into_iter().flatten().map(|k| k.1).collect();
            if !firsts.is_empty() && firsts.iter().all(|k| arriving.get(k).is_some_and(|a| a.2 == Side::Bottom)) {
                tree.down.insert(root);
            }
            // Each of the first node's children keeps the side it grows on: where it lies may be
            // stale (a fold leaves it behind when the first node moves).
            // As the editor reads a branch's start: from the left it grows left, from the bottom
            // down (an org chart, above), from any other side (the top, or `Auto`) right.
            for k in &firsts {
                match arriving.get(k).map(|a| a.2) {
                    Some(Side::Left) => _ = tree.sides.insert(*k, "left"),
                    Some(Side::Bottom) | None => {}
                    Some(_) => _ = tree.sides.insert(*k, "right"),
                }
            }
            for kid in &map[1..] {
                if let Some(&place) = parents.get(kid) {
                    tree.parents.insert(*kid, place);
                    // A labelled branch is written as its connector, which carries the label, and so
                    // is one hidden by hand, which keeps its visibility; the reader draws the others.
                    let by_hand = |line: NodeId| !hidden.contains(&line) && doc.node(line).is_some_and(|l| !l.visible);
                    if let Some(&(line, _, _)) = arriving.get(kid) {
                        if labels.contains_key(&line) || by_hand(line) {
                            tree.branches.insert(line);
                        } else {
                            tree.lines.insert(line);
                        }
                    }
                }
            }
            tree.fold_hidden.extend(hidden);
        }
        // Nodes in a loop of branches reach no first node: they keep their frames and connectors.
        for n in doc.nodes().filter(|n| is_node(n.id) && parents.contains_key(&n.id) && !seen.contains(&n.id)) {
            self.warn(&format!(
                "{} hangs from a loop of branches with no first node, so it was written as a frame joined by connectors",
                named("mind map node", n)
            ));
        }
        if !tree.marked.is_empty() {
            self.warn("mind map branches were written as their nodes' parent links: their colour, ends, dashes and weight, and the nodes' text sizes, line heights, letter spacing and variable font axis values, reopen as FigCraft's own");
        }
        self.mind = tree;
    }

    /// Mind map node `n`'s link to its parent, and its mark as a FigCraft mind map node (with its
    /// fold and the layers under it hidden by hand, `kept_hidden`), in `f`. It is written as its
    /// frame holding its text.
    pub(super) fn mind_node_record(&mut self, n: &Node, folded: bool, kept_hidden: &BTreeSet<NodeId>, f: &mut Fields) {
        if let Some(&(parent, i)) = self.mind.parents.get(&n.id)
            && let Some(&local) = self.ids.get(&parent)
        {
            f.push(("diagramParentIndex", o(vec![("guid", guid(LAYERS, local)), ("position", s(&position(i)))])));
        }
        if !self.mind.marked.contains(&n.id) {
            return;
        }
        let mut kept = serde_json::Map::new();
        if folded {
            kept.insert("folded".into(), serde_json::Value::Bool(true));
            // Each layer by its record: a node or a connector, or a label by its connector's.
            let doc = self.doc;
            let record = |id: NodeId| self.ids.get(&id).filter(|_| !self.mind.lines.contains(&id)).map(|local| format!("{LAYERS}:{local}"));
            let layers: Vec<serde_json::Value> = kept_hidden
                .iter()
                .filter_map(|&id| match doc.node(id)?.board {
                    Some(BoardItem::Label { connector }) => Some(serde_json::json!({"labelOf": record(connector)?})),
                    _ => Some(serde_json::json!({"layer": record(id)?})),
                })
                .collect();
            if !layers.is_empty() {
                kept.insert("keptHidden".into(), serde_json::Value::Array(layers));
            }
        }
        if self.mind.down.contains(&n.id) {
            kept.insert("layout".into(), serde_json::Value::String("down".into()));
        }
        if let Some(side) = self.mind.sides.get(&n.id) {
            kept.insert("side".into(), serde_json::Value::String((*side).into()));
        }
        let kept = serde_json::Value::Object(kept).to_string();
        let entry = o(vec![("pluginID", s(MIND_NODE_STASH.0)), ("value", s(&kept)), ("key", s(MIND_NODE_STASH.1))]);
        match f.iter_mut().find(|(k, _)| *k == "pluginData") {
            Some((_, Kv::Array(list))) => list.push(entry),
            _ => f.push(("pluginData", arr(vec![entry]))),
        }
    }
}
