//! An old editor's undo recreates a vector without its per-edge ink. Remember
//! just those overrides while the deleted layer's identity is still known.
//! The rows stored here have a fixed layout for binary session snapshots.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use figcraft_doc::{Node, NodeGuid, NodeId, NodeKind, SegmentStroke, VectorNetwork, color::Color};
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::change::{Change, Json, Prop};
use crate::server::MAX_DELETED;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Edge {
    index: usize,
    a: usize,
    b: usize,
    rgba: Option<[f32; 4]>,
    weight: Option<f64>,
}

fn stroke_edges(network: &VectorNetwork) -> impl Iterator<Item = Edge> + '_ {
    network.segments.iter().enumerate().filter_map(|(index, s)| {
        let stroke = s.stroke?;
        Some(Edge { index, a: s.a, b: s.b, rgba: stroke.color.map(|c| [c.r, c.g, c.b, c.a]), weight: stroke.weight })
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Saved {
    guid: NodeGuid,
    segments: usize,
    // Empty only when the size limit kept us from saving the edges.
    edges: Vec<Edge>,
}

/// Sparse stroke settings of deleted vectors. Cloning a branch shares its saved edges.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeletedStrokes(BTreeMap<NodeId, Arc<Saved>>);

impl DeletedStrokes {
    /// Zero means unknown. Only two different known tokens identify
    /// independent generations of a reused id.
    pub(crate) fn distinct_generations(a: NodeGuid, b: NodeGuid) -> bool {
        !a.is_zero() && !b.is_zero() && a != b
    }

    pub(super) fn capture(&mut self, n: &Node, remaining: &mut usize) {
        // A subtree delete can remove many styled vectors at once. Bound
        // the transient capture and its journal record as well as storage.
        if let Some(old) = self.0.remove(&n.id) {
            *remaining += old.edges.len();
        }
        let NodeKind::Vector { network } = &n.kind else { return };
        if !network.has_segment_strokes() {
            return;
        }
        let mut edges = Vec::new();
        for edge in stroke_edges(network) {
            if edges.len() == *remaining {
                edges = Vec::new();
                break;
            }
            edges.push(edge);
        }
        *remaining -= edges.len();
        self.0.insert(n.id, Arc::new(Saved { guid: n.guid, segments: network.segments.len(), edges }));
    }

    /// Compare a delayed checkpoint against the last deletion, including an
    /// explicit clear. A truncated record cannot prove the strokes survived.
    pub(crate) fn matches(&self, id: NodeId, network: &VectorNetwork) -> bool {
        let Some(saved) = self.0.get(&id) else { return !network.has_segment_strokes() };
        !saved.edges.is_empty() && network.segments.len() == saved.segments && stroke_edges(network).eq(saved.edges.iter().cloned())
    }

    /// Both sides deleted the same generation. Neither truncated record
    /// can establish that a transfer preserved the edge settings.
    pub(crate) fn matches_capture(&self, id: NodeId, other: &Self) -> bool {
        match (self.0.get(&id), other.0.get(&id)) {
            (None, None) => true,
            (Some(a), Some(b)) => !a.edges.is_empty() && a.segments == b.segments && a.edges == b.edges,
            _ => false,
        }
    }

    /// An editor can restore a layer, clear its strokes and delete it again
    /// without changing its id or generation. The last deletion wins.
    pub(crate) fn forget(&mut self, deleted: &BTreeMap<NodeId, NodeGuid>) {
        if !self.0.is_empty() {
            for id in deleted.keys() {
                self.0.remove(id);
            }
        }
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    /// True when the snapshot needs no extra storage for deleted edge settings.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn contains(&self, id: NodeId) -> bool {
        self.0.contains_key(&id)
    }

    /// Bound both the number of deleted layers and the total number of saved
    /// overrides. An old peer cannot restore a partial set as if it were complete.
    pub(crate) fn prune(&mut self, guids: &BTreeMap<NodeId, NodeGuid>) {
        self.0.retain(|id, row| guids.get(id) == Some(&row.guid));
        let mut remaining = MAX_DELETED;
        for row in self.0.values_mut().rev() {
            if row.edges.len() > remaining {
                *row = Arc::new(Saved { guid: row.guid, segments: row.segments, edges: Vec::new() });
            }
            remaining -= row.edges.len();
        }
    }

    /// Restore before applying and broadcasting the creation. Another generation
    /// can reuse an id. A changed topology cannot reliably take the old paints.
    pub(crate) fn restore(&self, changes: &mut [Change]) -> Result<(), Error> {
        let incompatible = || Error::Invalid("Update FigCraft to restore this vector with per-segment strokes.".into());
        let mut restored = BTreeSet::new();
        for change in changes {
            // A new generation can follow a local undo in the same batch.
            // A duplicate Create alone may be skipped, so wait for deletion.
            if let Change::Delete { id } = change {
                restored.remove(id);
                continue;
            }
            if let Change::Set { id, prop: Prop::Kind, .. } = change
                && restored.contains(id)
            {
                return Err(incompatible());
            }
            let Change::Create { id, kind, props, .. } = change else { continue };
            let Some(saved) = self.0.get(id) else { continue };
            if let Some((_, guid)) = props.iter().rfind(|(p, _)| *p == Prop::Guid)
                && Self::distinct_generations(guid.read::<NodeGuid>("guid")?, saved.guid)
            {
                continue;
            }
            let NodeKind::Vector { mut network } = kind.read("kind")? else { return Err(incompatible()) };
            if network.segments.len() != saved.segments || saved.edges.is_empty() {
                return Err(incompatible());
            }
            for edge in &saved.edges {
                let s = network.segments.get_mut(edge.index).ok_or_else(incompatible)?;
                if (s.a, s.b) != (edge.a, edge.b) {
                    return Err(incompatible());
                }
                s.stroke = Some(SegmentStroke { color: edge.rgba.map(|[r, g, b, a]| Color { r, g, b, a }), weight: edge.weight });
            }
            *kind = Json::of(&NodeKind::Vector { network })?;
            restored.insert(*id);
        }
        Ok(())
    }
}
