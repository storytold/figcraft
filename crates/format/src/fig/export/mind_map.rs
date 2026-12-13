//! A whiteboard's mind maps in a `.jam` (#246), as the `.jam` import reads them
//! ([`super::super::map`]): each node is written as its frame holding its text, and every node but
//! the first names its parent and its place among its siblings (`diagramParentIndex`). The tree is
//! kept on the nodes, so a branch isn't written as a layer of its own: the reader draws one from
//! each parent to its child. What the format can't carry (a fold, a branch's own look, a picture on
//! a node) is reported.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{BoardItem, Connector, End, Node, NodeId, Side};

use super::board::named;
use super::{Exporter, Fields, LAYERS, guid, o, position, s};

/// The tree of a board's mind maps as the export writes it.
#[derive(Default)]
pub(super) struct MindTree {
    /// Node → its parent and its place among its siblings.
    parents: BTreeMap<NodeId, (NodeId, usize)>,
    /// The branches the nodes' parent links stand for: not written as layers.
    pub(super) lines: BTreeSet<NodeId>,
}

impl<'d> Exporter<'d> {
    /// Read the tree of every mind map on the board from its branches: the branch arriving at a
    /// node with the lowest id is its parent's, as the editor reads it. A branch joining layers that
    /// aren't written or aren't nodes, or carrying a label, stays a connector.
    pub(super) fn read_mind_tree(&mut self) {
        let doc = self.doc;
        let is_node = |id: NodeId| self.ids.contains_key(&id) && doc.node(id).is_some_and(|n| matches!(n.board, Some(BoardItem::MindNode { .. })));
        let labelled: BTreeSet<NodeId> = doc
            .nodes()
            .filter_map(|n| match n.board {
                Some(BoardItem::Label { connector }) => Some(connector),
                _ => None,
            })
            .collect();
        // Child → (branch, parent, the side the branch leaves its parent by).
        let mut arriving: BTreeMap<NodeId, (NodeId, NodeId, Side)> = BTreeMap::new();
        for n in doc.nodes() {
            let Some(BoardItem::Connector(Connector { from: End::Node { node: a, side, .. }, to: End::Node { node: b, .. }, branch: true, .. })) =
                n.board
            else {
                continue;
            };
            if a == b || !is_node(a) || !is_node(b) || labelled.contains(&n.id) || !self.ids.contains_key(&n.id) {
                continue;
            }
            let entry = arriving.entry(b).or_insert((n.id, a, side));
            if n.id < entry.0 {
                *entry = (n.id, a, side);
            }
        }
        // Siblings in the editor's order: left to right in an org chart, top to bottom on a side.
        let mut siblings: BTreeMap<NodeId, Vec<(f64, NodeId)>> = BTreeMap::new();
        for (&child, &(_, parent, side)) in &arriving {
            let Some(r) = doc.world_bounds(child) else { continue };
            siblings.entry(parent).or_default().push((if side == Side::Bottom { r.x0 } else { r.center().y }, child));
        }
        let mut tree = MindTree::default();
        for (parent, mut kids) in siblings {
            kids.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            tree.parents.extend(kids.into_iter().enumerate().map(|(i, (_, child))| (child, (parent, i))));
        }
        // A branch to a node without a place (no bounds) stays a connector.
        tree.lines = arriving.iter().filter(|(child, _)| tree.parents.contains_key(child)).map(|(_, a)| a.0).collect();
        if !tree.lines.is_empty() {
            self.warn("mind map branches were written as their nodes' parent links: their colour, ends, dashes and weight, and the nodes' text sizes, reopen as FigCraft's own");
        }
        self.mind = tree;
    }

    /// Mind map node `n`'s link to its parent, in `f`, with a warning for what the file can't keep
    /// of it. It is written as its frame holding its text.
    pub(super) fn mind_node_record(&mut self, n: &Node, folded: bool, f: &mut Fields) {
        if let Some(&(parent, i)) = self.mind.parents.get(&n.id)
            && let Some(&local) = self.ids.get(&parent)
        {
            f.push(("diagramParentIndex", o(vec![("guid", guid(LAYERS, local)), ("position", s(&position(i)))])));
        } else if !self.mind.parents.values().any(|(p, _)| *p == n.id) {
            self.warn(&format!("{} has no branch, so it was written as a plain frame holding its text", named("mind map node", n)));
        }
        if folded {
            self.warn(&format!("{} was written unfolded, with the nodes under it hidden", named("folded mind map node", n)));
        }
        if n.children.len() > 1 {
            self.warn(&format!("{} holds more than its text, so its map reopens as plain frames holding their layers", named("mind map node", n)));
        }
    }
}
