//! The design-system map: which of the file's components use which as nested instances, and which
//! lack documentation.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, NodeId, NodeKind};

use super::{component_docs, inside_instance, owning_component, variant_set};

/// What [`MapEntry::missing`] names: no description, no documentation link.
pub const NO_DESCRIPTION: &str = "description";
pub const NO_DOCS_URL: &str = "docsUrl";

/// A component or component set of the map (a variant counts as its set).
#[derive(Clone, Debug, PartialEq)]
pub struct MapEntry {
    pub id: NodeId,
    /// The components and sets its layers place instances of, each once.
    pub uses: Vec<NodeId>,
    /// The components and sets placing instances of it.
    pub used_by: Vec<NodeId>,
    /// The documentation it lacks ([`NO_DESCRIPTION`], [`NO_DOCS_URL`]); empty for library copies,
    /// which this file can't document.
    pub missing: Vec<&'static str>,
}

/// The asset component `c` counts as: its set for a variant.
fn asset_of(doc: &Document, c: NodeId) -> NodeId {
    variant_set(doc, c).unwrap_or(c)
}

/// The file's components (not in a set) and component sets, library copies included, sorted by
/// name. An instance counts for the component it is nearest inside, unless it is a layer of
/// another instance showing the same component as the layer it mirrors (that one's main already
/// counts it): a nested instance swapped there counts; content put into a slot counts. A variant
/// nesting another variant of its set makes the set use itself.
pub fn dependency_map(doc: &Document) -> Vec<MapEntry> {
    let mut uses: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
    let mut used_by: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
    let component_of = |id: NodeId| match doc.node(id).map(|n| &n.kind) {
        Some(NodeKind::Instance { component, .. }) => Some(*component),
        _ => None,
    };
    for n in doc.nodes() {
        let NodeKind::Instance { component, .. } = n.kind else { continue };
        let inherited = || n.source.is_none_or(|s| component_of(s) == Some(component));
        if !doc.contains(component) || (inside_instance(doc, n.id) && inherited()) {
            continue;
        }
        let Some(user) = owning_component(doc, n.id).map(|c| asset_of(doc, c)) else { continue };
        let used = asset_of(doc, component);
        uses.entry(user).or_default().insert(used);
        used_by.entry(used).or_default().insert(user);
    }
    let mut out: Vec<MapEntry> = doc
        .nodes()
        .filter(|n| match n.kind {
            NodeKind::ComponentSet { .. } => true,
            NodeKind::Component { .. } => variant_set(doc, n.id).is_none(),
            _ => false,
        })
        .map(|n| {
            let mut missing = Vec::new();
            if !doc.is_remote(n.id) {
                let (description, url) = component_docs(doc, n.id);
                if description.is_empty() {
                    missing.push(NO_DESCRIPTION);
                }
                if url.is_empty() {
                    missing.push(NO_DOCS_URL);
                }
            }
            let list = |m: &BTreeMap<NodeId, BTreeSet<NodeId>>| m.get(&n.id).map(|s| s.iter().copied().collect()).unwrap_or_default();
            MapEntry { id: n.id, uses: list(&uses), used_by: list(&used_by), missing }
        })
        .collect();
    let name = |i: NodeId| doc.node(i).map(|n| n.name.to_lowercase()).unwrap_or_default();
    out.sort_by_cached_key(|e| (name(e.id), e.id));
    out
}
