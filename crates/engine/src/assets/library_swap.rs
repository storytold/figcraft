//! Swapping a library: every copy of library A's components, styles and variables that a document
//! uses is re-pointed to the asset of the same name in library B (a design system moved to another
//! library, or a theme library swapped for another). Instances keep their overrides (by layer and
//! property names, as when swapping an instance), styled and bound layers follow, and what B has
//! no match for stays on A and is reported.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::anim::motion::{ClipStyle, NodeMotion};
use figcraft_doc::{Document, ImportedRecord, LibraryManifest, NodeId, NodeKind, PublishedLibrary, StyleKind, VariableValue};
use serde_json::Value;

use crate::cmd::component::{main_of, swap_instance};
use crate::components::inside_instance;
use crate::library::{asset_root, import, import_styles, import_variables, prune, style_links, swap_props};
use crate::params::id_of;
use crate::{EngineError, Result};

/// What a swap did: how many copies moved to the other library, and the names of those it has no
/// match for (still from the old library).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Swapped {
    pub components: usize,
    pub styles: usize,
    pub variables: usize,
    pub unmatched: Vec<String>,
    /// The old library's copies the swap removed because nothing in the document used them before
    /// it (an imported component no instance shows, a variable nothing binds), named as in
    /// `unmatched`. Copies that went because what used them moved to the other library aren't
    /// listed.
    pub dropped: Vec<String>,
    /// Nothing of the old library is used any more: it was removed from the document.
    pub removed: bool,
}

/// The main component a layer of A's copy `a_main` maps to in B's copy rooted at `b_root`: the
/// variant of the same name in a set, else the component itself (a set's default variant when B
/// has a set for a plain component).
fn b_main(doc: &Document, a_main: NodeId, a_root: NodeId, b_root: NodeId) -> Option<NodeId> {
    match (&doc.node(b_root)?.kind, a_main == a_root) {
        (NodeKind::ComponentSet { .. }, false) => variant_named(doc, b_root, &doc.node(a_main)?.name),
        _ => main_of(doc, b_root),
    }
}

/// The variant called `name` in the component set `set` of `doc`.
fn variant_named(doc: &Document, set: NodeId, name: &str) -> Option<NodeId> {
    let children = &doc.node(set)?.children;
    children.iter().copied().find(|c| doc.node(*c).is_some_and(|n| n.name == name && matches!(n.kind, NodeKind::Component { .. })))
}

/// The mains the document's own instances show (not those in the library store or nested in
/// other instances).
pub(crate) fn placed_mains(doc: &Document) -> BTreeSet<NodeId> {
    let store = doc.library_store();
    doc.nodes()
        .filter(|n| store.is_none_or(|s| doc.page_of(n.id) != Some(s)) && !inside_instance(doc, n.id))
        .filter_map(|n| match &n.kind {
            NodeKind::Instance { component, .. } => Some(*component),
            _ => None,
        })
        .collect()
}

/// The variants of A's set `a_root` that `placed` instances show and B's set `target` has none of
/// the same name for: the swap leaves those instances on A. B's set is the copy already in `doc`
/// when there is one, as the swap reuses it, else the one in `to`'s snapshot.
pub(crate) fn missing_variants(doc: &Document, placed: &BTreeSet<NodeId>, a_root: NodeId, to: &PublishedLibrary, target: NodeId) -> Vec<String> {
    let copy = doc.libraries.components.iter().find(|r| r.library == to.manifest.id && r.key == target && doc.contains(r.root));
    let (b_doc, b_root) = copy.map_or((to.doc.as_ref(), target), |r| (doc, r.root));
    let (Some(a), Some(b)) = (doc.node(a_root), b_doc.node(b_root)) else { return Vec::new() };
    if !matches!(a.kind, NodeKind::ComponentSet { .. }) || !matches!(b.kind, NodeKind::ComponentSet { .. }) {
        return Vec::new();
    }
    a.children
        .iter()
        .filter(|c| placed.contains(c))
        .filter_map(|c| doc.node(*c))
        .filter(|n| variant_named(b_doc, b_root, &n.name).is_none())
        .map(|n| n.name.clone())
        .collect()
}

/// Local style id → the library's style id, matched by name and type (the rest go to `out.unmatched`).
fn match_styles(doc: &Document, recs: &[ImportedRecord], m: &LibraryManifest, out: &mut Swapped) -> BTreeMap<String, String> {
    let mut keys = BTreeMap::new();
    for r in recs {
        let Some(st) = doc.style(&r.local) else { continue };
        let kind = st.kind.type_name();
        match m.styles.iter().find(|x| x.published && x.name == st.name && x.kind == kind) {
            Some(x) => {
                keys.insert(r.local.clone(), x.id.clone());
            }
            None => out.unmatched.push(format!("style {}", st.name)),
        }
    }
    keys
}

/// (local component root, the library's component id) by name; the rest go to `unmatched`.
pub(crate) fn match_components(doc: &Document, from: &str, m: &LibraryManifest, unmatched: &mut Vec<String>) -> Vec<(NodeId, NodeId)> {
    // Components: A's copies the document's own instances show (those only other copies use go
    // with them), matched by name to B's published components.
    let shown: BTreeSet<NodeId> = placed_mains(doc).into_iter().filter_map(|c| asset_root(doc, c)).collect();
    let mut pairs = Vec::new();
    for r in doc.libraries.components.iter().filter(|r| r.library == from && shown.contains(&r.root)) {
        let name = doc.node(r.root).map(|n| n.name.clone()).unwrap_or_default();
        match m.components.iter().find(|a| a.published && a.name == name) {
            Some(a) => pairs.push((r.root, a.id)),
            None => unmatched.push(format!("component {name}")),
        }
    }
    pairs
}

/// `from`'s copies in `doc`, each by its local id with its name as [`Swapped::dropped`] gives it.
fn copies_of(doc: &Document, from: &str) -> Vec<(String, String)> {
    let libs = &doc.libraries;
    let coll_name = |id: &str| doc.variables.collection_by_id(id).map(|c| c.name.clone()).unwrap_or_default();
    let components = libs
        .components
        .iter()
        .filter(|r| r.library == from)
        .map(|r| (format!("node {}", r.root.0), format!("component {}", doc.node(r.root).map(|n| n.name.as_str()).unwrap_or_default())));
    let styles = libs
        .styles
        .iter()
        .filter(|r| r.library == from)
        .map(|r| (format!("style {}", r.local), format!("style {}", doc.style(&r.local).map(|st| st.name.as_str()).unwrap_or_default())));
    let variables = libs.variables.iter().filter(|r| r.library == from).map(|r| {
        let name = doc.variables.get_by_id(&r.local).map(|v| format!("{}/{}", coll_name(&v.collection), v.name)).unwrap_or_default();
        (format!("variable {}", r.local), format!("variable {name}"))
    });
    let collections = libs
        .collections
        .iter()
        .filter(|r| r.library == from)
        .map(|r| (format!("collection {}", r.local), format!("collection {}", coll_name(&r.local))));
    components.chain(styles).chain(variables).chain(collections).collect()
}

/// A layer's explicit modes after a swap: a mode of A's collection becomes B's mode of the same
/// name (`colls`: A's collection → B's, and A's mode ids → B's), and stays as well while that
/// collection still has a variable on A (`still_a`). A mode the layer already chose of B's
/// collection wins over one moved from A's.
fn move_modes(
    old: BTreeMap<String, String>,
    colls: &BTreeMap<String, (String, BTreeMap<String, String>)>,
    still_a: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut moved = Vec::new();
    for (c, mode) in old {
        match colls.get(&c).and_then(|(b, modes)| modes.get(&mode).map(|bm| (b.clone(), bm.clone()))) {
            Some(to) => {
                moved.push(to);
                if still_a.contains(&c) {
                    out.insert(c, mode);
                }
            }
            None => {
                out.insert(c, mode);
            }
        }
    }
    for (c, mode) in moved {
        out.entry(c).or_insert(mode);
    }
    out
}

/// Swap the copies of library `from` in `doc` to library `to` by names (see the module docs).
pub fn swap_library(doc: &mut Document, from: &str, to: &PublishedLibrary) -> Result<Swapped> {
    swap(doc, from, to, None)
}

/// With reviewed pairs, move only those components and leave independent style and variable links alone.
pub(crate) fn swap(doc: &mut Document, from: &str, to: &PublishedLibrary, selected: Option<Vec<(NodeId, NodeId)>>) -> Result<Swapped> {
    let components_only = selected.is_some();
    let m = &to.manifest;
    if m.id == from {
        return Err(EngineError::Other("that is the same library".into()));
    }
    // Only what the document uses counts: copies nothing uses any more go first, and are listed
    // (#2569). Those the final prune takes were in use, by what moved to B.
    let before = copies_of(doc, from);
    prune(doc, from)?;
    let mut out = Swapped::default();
    let kept: BTreeSet<String> = copies_of(doc, from).into_iter().map(|(id, _)| id).collect();
    out.dropped = before.into_iter().filter(|(id, _)| !kept.contains(id)).map(|(_, name)| name).collect();
    let store = doc.library_store();
    let outside = |d: &Document, id: NodeId| store.is_none_or(|s| d.page_of(id) != Some(s));

    let pairs = match selected {
        Some(pairs) => pairs,
        None => match_components(doc, from, m, &mut out.unmatched),
    };
    let keys: Vec<NodeId> = pairs.iter().map(|(_, k)| *k).collect();
    let map = if keys.is_empty() { BTreeMap::new() } else { import(doc, to, &keys, false)? };
    // A's mains (each variant) and roots → B's.
    let mut mains: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    let mut roots: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    for (a_root, key) in &pairs {
        let Some(b_root) = map.get(key).copied() else { continue };
        roots.insert(*a_root, b_root);
        let a_mains: Vec<NodeId> = match doc.node(*a_root).map(|n| &n.kind) {
            Some(NodeKind::ComponentSet { .. }) => doc.node(*a_root).map(|n| n.children.clone()).unwrap_or_default(),
            _ => vec![*a_root],
        };
        for a in a_mains {
            match b_main(doc, a, *a_root, b_root) {
                Some(b) => {
                    mains.insert(a, b);
                }
                None => out.unmatched.push(format!("variant {}", doc.node(a).map(|n| n.name.as_str()).unwrap_or_default())),
            }
        }
    }
    // Counted by the instances that move: a set whose placed variants all stay isn't swapped.
    let mut moved: BTreeSet<NodeId> = BTreeSet::new();
    let instances: Vec<(NodeId, NodeId)> = doc
        .nodes()
        .filter(|n| outside(doc, n.id) && !inside_instance(doc, n.id))
        .filter_map(|n| match &n.kind {
            NodeKind::Instance { component, .. } => mains.get(component).map(|b| {
                moved.extend(asset_root(doc, *component));
                (n.id, *b)
            }),
            _ => None,
        })
        .collect();
    out.components = moved.len();
    for (inst, b) in instances {
        swap_instance(doc, inst, b).map_err(EngineError::Other)?;
        // Instance swap values naming A's components name B's.
        let swaps = swap_props(doc, b);
        if let Ok(NodeKind::Instance { props, .. }) = doc.get_mut(inst).map(|n| &mut n.kind) {
            for k in swaps {
                if let Some(to) = props.get(&k).and_then(id_of).and_then(|c| mains.get(&c).or_else(|| roots.get(&c))) {
                    props.insert(k, Value::from(to.0));
                }
            }
        }
    }

    if components_only {
        return finish_swap(doc, from, out);
    }

    // Styles the document's own layers link to: by name and type.
    let linked: BTreeSet<String> = doc.nodes().filter(|n| outside(doc, n.id)).flat_map(|n| style_links(n).cloned()).collect();
    let style_recs: Vec<ImportedRecord> = doc.libraries.styles.iter().filter(|r| r.library == from && linked.contains(&r.local)).cloned().collect();
    let style_keys = match_styles(doc, &style_recs, m, &mut out);
    let imported = import_styles(doc, to, &style_keys.values().cloned().collect(), false);
    let styles: BTreeMap<String, String> = style_keys.iter().filter_map(|(a, k)| imported.get(k).map(|b| (a.clone(), b.clone()))).collect();
    out.styles = styles.len();

    // Variables: by collection and variable name and type; collections and modes by name.
    let coll_name = |d: &Document, id: &str| d.variables.collection_by_id(id).map(|c| c.name.clone()).unwrap_or_default();
    // Variables the document's own layers bind or its own variables alias or calculate from.
    let remote: BTreeSet<String> = doc.libraries.variables.iter().map(|r| r.local.clone()).collect();
    let aliases = doc
        .variables
        .variables
        .iter()
        .filter(|v| !remote.contains(&v.id))
        .flat_map(|v| v.values.values())
        .flat_map(|x| x.references().into_iter().cloned());
    let used: BTreeSet<String> = doc.nodes().filter(|n| outside(doc, n.id)).flat_map(|n| n.bound_variables().cloned()).chain(aliases).collect();
    let var_recs: Vec<ImportedRecord> = doc.libraries.variables.iter().filter(|r| r.library == from && used.contains(&r.local)).cloned().collect();
    let lib_coll = |name: &str| to.doc.variables.collections.iter().find(|c| c.name == name && m.collection(&c.id).is_some_and(|x| x.published));
    let mut var_keys: BTreeMap<String, String> = BTreeMap::new();
    for r in &var_recs {
        let Some(v) = doc.variables.get_by_id(&r.local) else { continue };
        let cname = coll_name(doc, &v.collection);
        let found = lib_coll(&cname).and_then(|c| {
            to.doc
                .variables
                .variables
                .iter()
                .find(|x| x.collection == c.id && x.name == v.name && x.kind == v.kind && m.variable(&x.id).is_some_and(|y| y.published))
        });
        match found {
            Some(x) => {
                var_keys.insert(r.local.clone(), x.id.clone());
            }
            None => out.unmatched.push(format!("variable {cname}/{}", v.name)),
        }
    }
    let coll_keys: BTreeMap<String, String> = doc
        .libraries
        .collections
        .iter()
        .filter(|r| r.library == from)
        .filter_map(|r| lib_coll(&coll_name(doc, &r.local)).map(|c| (r.local.clone(), c.id.clone())))
        .collect();
    let vmap = import_variables(doc, to, &var_keys.values().cloned().collect(), &coll_keys.values().cloned().collect(), false);
    let vars: BTreeMap<String, String> = var_keys.iter().filter_map(|(a, k)| vmap.variables.get(k).map(|b| (a.clone(), b.clone()))).collect();
    // A's collection → (B's, A's mode id → B's mode of the same name).
    let mut colls: BTreeMap<String, (String, BTreeMap<String, String>)> = BTreeMap::new();
    for (a, k) in &coll_keys {
        let (Some(b), Some(ac)) = (vmap.collections.get(k), doc.variables.collection_by_id(a)) else { continue };
        let modes = doc
            .variables
            .collection_by_id(b)
            .map(|bc| {
                ac.modes.iter().filter_map(|am| bc.modes.iter().find(|bm| bm.name == am.name).map(|bm| (am.id.clone(), bm.id.clone()))).collect()
            })
            .unwrap_or_default();
        colls.insert(a.clone(), (b.clone(), modes));
    }
    out.variables = vars.len();
    // shortcut: this file's collections extending one of A's stay on A (listed); move them with their
    // overrides (mode ids differ between libraries) when swapping themes needs it.
    let a_colls: BTreeSet<&str> = doc.libraries.collections.iter().filter(|r| r.library == from).map(|r| r.local.as_str()).collect();
    for c in doc.variables.collections.iter().filter(|c| c.extends.as_deref().is_some_and(|e| a_colls.contains(e))) {
        out.unmatched.push(format!("extended collection {}", c.name));
    }

    // Re-point the layers, and local variables aliasing A's. The library copies' own layers too:
    // a copy B has no match for stays (A's, or another library's), and instances placed from it
    // later must link what the ones re-pointed here link (#2568).
    // A's collections that keep a variable on A (one B has no match for): a layer choosing a mode
    // of one keeps that choice next to B's, so what still reads the A variable keeps its mode.
    let still_a: BTreeSet<String> = doc
        .libraries
        .variables
        .iter()
        .filter(|r| r.library == from && !vars.contains_key(&r.local))
        .filter_map(|r| doc.variables.get_by_id(&r.local).map(|v| v.collection.clone()))
        .collect();
    let anims = animation_styles(doc, &styles);
    let ids: Vec<NodeId> = doc.nodes().map(|n| n.id).collect();
    for id in ids {
        let Ok(n) = doc.get_mut(id) else { continue };
        for r in [&mut n.styles.fill, &mut n.styles.stroke, &mut n.styles.effect, &mut n.styles.grid, &mut n.styles.text] {
            if let Some(b) = r.as_ref().and_then(|s| styles.get(s)) {
                *r = Some(b.clone());
            }
        }
        if let NodeKind::Text(t) = &mut n.kind {
            t.map_text_styles(|s| Some(styles.get(s).cloned().unwrap_or_else(|| s.to_string())));
        }
        move_clips(&mut n.motion, &styles, &anims);
        for v in n.bound.values_mut() {
            if let Some(b) = vars.get(v) {
                *v = b.clone();
            }
        }
        n.map_interaction_variables(|v| Some(vars.get(v).cloned().unwrap_or_else(|| v.to_string())));
        n.map_region_links(
            |s| Some(styles.get(s).cloned().unwrap_or_else(|| s.to_string())),
            |v| Some(vars.get(v).cloned().unwrap_or_else(|| v.to_string())),
        );
        n.var_modes = move_modes(std::mem::take(&mut n.var_modes), &colls, &still_a);
    }
    for v in doc.variables.variables.iter_mut().filter(|v| !remote.contains(&v.id)) {
        for r in v.values.values_mut().flat_map(VariableValue::references_mut) {
            if let Some(b) = vars.get(r.as_str()) {
                *r = b.clone();
            }
        }
    }

    finish_swap(doc, from, out)
}

fn finish_swap(doc: &mut Document, from: &str, mut out: Swapped) -> Result<Swapped> {
    // A's copies nothing uses any more go; A goes too once nothing of it is left.
    prune(doc, from)?;
    let libs = &doc.libraries;
    let left = libs.components.iter().any(|r| r.library == from)
        || libs.styles.iter().any(|r| r.library == from)
        || libs.variables.iter().any(|r| r.library == from)
        || libs.collections.iter().any(|r| r.library == from);
    if !left {
        doc.libraries_mut().enabled.retain(|l| l.id != from);
        out.removed = true;
    }
    Ok(out)
}

/// What B's animation styles among `styles` (A's style id → B's) set. A copy imported earlier is
/// kept as it is, so the clips moving to it take its values in [`move_clips`]: no style changed
/// for normalising to carry them.
fn animation_styles(doc: &Document, styles: &BTreeMap<String, String>) -> BTreeMap<String, ClipStyle> {
    doc.styles
        .iter()
        .filter(|st| styles.values().any(|b| *b == st.id))
        .filter_map(|st| match &st.kind {
            StyleKind::Animation { animation } => Some((st.id.clone(), *animation)),
            _ => None,
        })
        .collect()
}

/// Clips linked to one of A's styles link B's, and take its values when it is an animation style.
fn move_clips(m: &mut NodeMotion, styles: &BTreeMap<String, String>, anims: &BTreeMap<String, ClipStyle>) {
    for c in &mut m.clips {
        let Some(b) = c.style.as_ref().and_then(|s| styles.get(s)) else { continue };
        if let Some(values) = anims.get(b) {
            c.take_style(values);
        }
        c.style = Some(b.clone());
    }
}

#[cfg(test)]
mod tests;
