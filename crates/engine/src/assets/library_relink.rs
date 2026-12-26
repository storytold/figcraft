//! Linking imported frames to library components by key (#2442). A REST import makes an instance
//! of a component the file doesn't hold a frame that keeps the component's library key
//! ([`FIGMA_MAIN_KEY`]) and its property values ([`FIGMA_MAIN_PROPS`]); the import of the library
//! file keeps that key on its mains (`fig.key`), and publishing keeps it in the snapshot. Relinking
//! copies each keyed component an enabled library publishes into the library store and makes the
//! frames its instances; overrides are found by comparing values, as when a file is opened.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, FIGMA_LIBRARY_LAYER, FIGMA_MAIN_KEY, FIGMA_MAIN_PROPS, NodeId, NodeKind, PropDef, PublishedLibrary};
use serde_json::Value;

use crate::Result;
use crate::components::{MainPaths, inside_instance, path_map, rebase_instance_with, sync_instance};
use crate::library::{asset_root, import};

/// The frames of `doc` (not inside an instance) that wait for a library component: each with the
/// key of that component.
fn waiting(doc: &Document) -> Vec<(NodeId, &str)> {
    doc.nodes()
        .filter(|n| matches!(n.kind, NodeKind::Frame) && !doc.is_remote(n.id))
        .filter_map(|n| Some((n.id, n.plugin_data.get(FIGMA_MAIN_KEY)?.as_str())))
        .filter(|(id, _)| !inside_instance(doc, *id))
        .collect()
}

/// How many frames of `doc` still wait for a library component.
pub fn unlinked(doc: &Document) -> usize {
    waiting(doc).len()
}

/// The components library `lib` offers, by their key: not those it holds only because an offered
/// one uses them.
fn keyed_components(lib: &PublishedLibrary) -> BTreeMap<&str, NodeId> {
    let offered = |id| asset_root(&lib.doc, id).and_then(|r| lib.manifest.component(r)).is_some_and(|a| a.published);
    let mut out = BTreeMap::new();
    for n in lib.doc.nodes() {
        if matches!(n.kind, NodeKind::Component { .. })
            && offered(n.id)
            && let Some(k) = n.plugin_data.get("fig.key")
        {
            out.entry(k.as_str()).or_insert(n.id);
        }
    }
    out
}

/// The layers under `root` that are its own: not those inside a nested instance or a frame waiting
/// for one, which bind their own component's properties.
fn own_layers(doc: &Document, root: NodeId) -> Vec<&figcraft_doc::Node> {
    let mut own = Vec::new();
    let mut stack: Vec<NodeId> = doc.node(root).map(|n| n.children.clone()).unwrap_or_default();
    while let Some(n) = stack.pop().and_then(|i| doc.node(i)) {
        own.push(n);
        if !matches!(n.kind, NodeKind::Instance { .. }) && !n.plugin_data.contains_key(FIGMA_MAIN_KEY) {
            stack.extend(n.children.iter().copied());
        }
    }
    own
}

/// A layer may have been renamed or moved. Pair unique REST layer ids within this component
/// only. A nested instance belongs to this main, but its children belong to its own main.
fn library_layers(doc: &Document, frame: NodeId, main: NodeId) -> BTreeMap<NodeId, NodeId> {
    if !doc.node(frame).is_some_and(|n| n.plugin_data.contains_key(FIGMA_MAIN_KEY)) {
        return BTreeMap::new();
    }
    let unique = |root| {
        let mut ids = BTreeMap::new();
        for n in own_layers(doc, root) {
            if let Some(key) = n.plugin_data.get(FIGMA_LIBRARY_LAYER) {
                ids.entry(key).and_modify(|id| *id = None).or_insert(Some(n.id));
            }
        }
        ids
    };
    let copies = unique(frame);
    if copies.is_empty() {
        return BTreeMap::new();
    }
    unique(main).into_iter().filter_map(|(key, source)| Some((source?, copies.get(key).copied().flatten()?))).collect()
}

/// The property values frame `frame` kept ([`FIGMA_MAIN_PROPS`]) that main `main` defines, named
/// as `main` names them: the same name, else the one property whose name without its `#id` suffix
/// is the same. A text or boolean value is read from the frame's layer bound to the property (else
/// the one at the place of the main's bound layer), when the frame still has it, so an edit made
/// after the import stays, also for a property the import kept no value of.
fn props_for(doc: &Document, frame: NodeId, main: NodeId, copies: &BTreeMap<NodeId, NodeId>) -> BTreeMap<String, Value> {
    let Some(NodeKind::Component { props: defs, .. }) = doc.node(main).map(|n| &n.kind) else { return BTreeMap::new() };
    let kept = doc.node(frame).and_then(|n| n.plugin_data.get(FIGMA_MAIN_PROPS)).and_then(|s| serde_json::from_str::<Value>(s).ok());
    let kept = match kept {
        Some(Value::Object(kept)) => kept,
        _ => serde_json::Map::new(),
    };
    let short = figcraft_format::rest::short_prop_name;
    let main_own: BTreeSet<NodeId> = own_layers(doc, main).iter().map(|n| n.id).collect();
    let mains: Vec<(NodeId, String)> = path_map(doc, main, false).into_iter().filter(|(m, _)| main_own.contains(m)).collect();
    let frame_at: BTreeMap<String, NodeId> = path_map(doc, frame, false).into_iter().map(|(id, p)| (p, id)).collect();
    let value = |field: &str, layer: &figcraft_doc::Node| match (field, &layer.kind) {
        ("characters", NodeKind::Text(t)) => Some(Value::String(t.characters.clone())),
        ("visible", _) => Some(Value::Bool(layer.visible)),
        _ => None,
    };
    let own = own_layers(doc, frame);
    // The frame's current value of property `prop` (as `main` names it), if a layer shows it: the
    // layer the import left bound to it (whatever it is named now), else the one at the place of
    // the main's bound layer.
    let shown = |prop: &str| {
        let names = |p: &str| p == prop || (short(p) == short(prop) && defs.keys().filter(|d| short(d) == short(prop)).count() == 1);
        own.iter().find_map(|l| l.prop_refs.iter().find(|(_, p)| names(p)).and_then(|(f, _)| value(f, l))).or_else(|| {
            mains.iter().find_map(|(m, path)| {
                let field = doc.node(*m)?.prop_refs.iter().find(|(_, p)| *p == prop)?.0.as_str();
                value(field, doc.node(*copies.get(m).or_else(|| frame_at.get(path))?)?)
            })
        })
    };
    let mut out: BTreeMap<String, Value> = kept
        .into_iter()
        .filter_map(|(name, v)| {
            let name = if defs.contains_key(&name) {
                name
            } else {
                let mut same = defs.keys().filter(|d| short(d) == short(&name));
                match (same.next(), same.next()) {
                    (Some(d), None) => d.clone(),
                    _ => return None,
                }
            };
            let v = shown(&name).filter(|now| std::mem::discriminant(now) == std::mem::discriminant(&v)).unwrap_or(v);
            Some((name, v))
        })
        .collect();
    // A property the import kept no value of: the frame's value when it is no longer the default.
    for (name, def) in defs {
        let default = match def {
            PropDef::Text { default } => Value::String(default.clone()),
            PropDef::Boolean { default } => Value::Bool(*default),
            _ => continue,
        };
        if !out.contains_key(name)
            && let Some(now) = shown(name).filter(|now| std::mem::discriminant(now) == std::mem::discriminant(&default) && *now != default)
        {
            out.insert(name.clone(), now);
        }
    }
    out
}

/// A missing main left an empty frame on direct archive import. Once the user puts
/// content in it, replacement would discard that work.
pub fn can_replace_missing(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| {
        matches!(n.kind, NodeKind::Frame)
            && n.children.is_empty()
            && n.plugin_data.contains_key(figcraft_format::rest::MISSING_COMPONENT)
            && !doc.is_remote(id)
            && !inside_instance(doc, id)
    })
}

/// Use the chosen main's appearance and populate its children. The empty frame
/// has no previous instance tree for a normal swap to update.
pub(crate) fn replace_missing(doc: &mut Document, id: NodeId, main: NodeId) -> Result<()> {
    let props = props_for(doc, id, main, &BTreeMap::new());
    let component = doc.get(main)?;
    let size = (component.width, component.height);
    let frame = doc.get_mut(id)?;
    frame.kind = NodeKind::Instance { component: main, props };
    frame.plugin_data.remove(figcraft_format::rest::MISSING_COMPONENT);
    frame.plugin_data.remove(FIGMA_MAIN_PROPS);
    frame.plugin_data.remove(FIGMA_MAIN_KEY);
    if (frame.width, frame.height) != size {
        frame.overrides.insert("size".into());
    }
    sync_instance(doc, id);
    Ok(())
}

/// The frames of `doc` waiting for a component library `lib` has (by key): each with that
/// component's id in the library.
pub fn matches(doc: &Document, lib: &PublishedLibrary) -> Vec<(NodeId, NodeId)> {
    let keys = keyed_components(lib);
    waiting(doc).into_iter().filter_map(|(f, k)| Some((f, *keys.get(k)?))).collect()
}

/// Make each frame of `found` ([`matches`]) an instance of its component of `lib`, copying those
/// components into the library store. Returns how many frames it linked.
pub fn relink(doc: &mut Document, lib: &PublishedLibrary, found: Vec<(NodeId, NodeId)>) -> Result<usize> {
    relink_with(doc, lib, found, true)
}

/// Standalone callers need the copies of local components updated here. In a session, let
/// normalization do that after the guards have checked the authored changes.
pub(crate) fn relink_with(doc: &mut Document, lib: &PublishedLibrary, found: Vec<(NodeId, NodeId)>, sync_followers: bool) -> Result<usize> {
    if found.is_empty() {
        return Ok(0);
    }
    let wanted: Vec<NodeId> = found.iter().map(|(_, c)| *c).collect::<BTreeSet<_>>().into_iter().collect();
    let map = import(doc, lib, &wanted, false)?;
    let pairs = found.into_iter().filter_map(|(frame, c)| Some((frame, *map.get(&c)?))).collect();
    Ok(link_local(doc, pairs, sync_followers))
}

/// Resolve frames and previously unlinked instances against genuine definitions in this document.
pub(super) fn link_local(doc: &mut Document, pairs: Vec<(NodeId, NodeId)>, sync_followers: bool) -> usize {
    let mut linked = BTreeSet::new();
    let mut paired = BTreeSet::new();
    let mut graph = crate::components::RelinkGraph::default();
    for (frame, main) in pairs {
        let copies = library_layers(doc, frame, main);
        let props = match doc.node(frame).map(|n| &n.kind) {
            Some(NodeKind::Instance { props, .. }) => props.clone(),
            _ => props_for(doc, frame, main, &copies),
        };
        if !graph.accept(doc, frame, main, &props) {
            continue;
        }
        let published_key = doc.node(main).filter(|_| !doc.is_remote(main)).and_then(|n| n.plugin_data.get("fig.key")).cloned();
        let Some(n) = doc.node_mut(frame) else { continue };
        n.kind = NodeKind::Instance { component: main, props };
        if let Some(key) = published_key {
            n.plugin_data.insert(FIGMA_MAIN_KEY.into(), key);
        } else {
            n.plugin_data.remove(FIGMA_MAIN_KEY);
        }
        n.plugin_data.remove(FIGMA_MAIN_PROPS);
        // Rebase validates these sources and computes overrides before synchronising the main.
        for (source, copy) in copies {
            if let Some(child) = doc.node_mut(copy) {
                child.source.get_or_insert(source);
                paired.insert(copy);
            }
        }
        linked.insert(frame);
    }
    // Innermost first, so outer instances settle last (as when a file is opened).
    let mut order: Vec<(usize, NodeId)> = linked.iter().map(|i| (doc.ancestors(*i).len(), *i)).collect();
    order.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut mains = MainPaths::new();
    for (_, i) in &order {
        rebase_instance_with(doc, *i, &mut mains);
    }
    // A layer paired by its library layer id was found although its name drifted: it takes the
    // library's name, as it did when layers were matched by name path (#4019). Its other
    // overrides (text, visibility, swaps) stay.
    for copy in &paired {
        if let Some(n) = doc.node_mut(*copy) {
            n.overrides.remove("name");
        }
    }
    // Each new instance shows its main as the library has it, and the instances of this file's
    // mains holding one follow it.
    let outer: Vec<NodeId> = linked.iter().copied().filter(|i| !doc.ancestors(*i).iter().any(|a| linked.contains(a))).collect();
    for i in &outer {
        sync_instance(doc, *i);
    }
    // Design paste and the relink command run inside a regular edit. Normalization propagates authored changes
    // into existing followers after the instance structure guard.
    if !sync_followers {
        return linked.len();
    }
    let holders: BTreeSet<NodeId> =
        outer.iter().flat_map(|i| doc.ancestors(*i)).filter(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))).collect();
    let mut followers: Vec<(usize, NodeId)> = doc
        .nodes()
        .filter(|n| matches!(n.kind, NodeKind::Instance { component, .. } if holders.contains(&component)))
        .map(|n| (doc.ancestors(n.id).len(), n.id))
        .collect();
    followers.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, i) in followers {
        sync_instance(doc, i);
    }
    linked.len()
}
