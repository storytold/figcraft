//! A design paste carries editable layers on the visible canvas and can supply genuine main
//! components separately. Keep the definitions their instances use, including nested dependencies.
use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, FIGMA_MAIN_KEY, NodeId, NodeKind, node_images};
use figcraft_geom::Affine;

use super::{asset_root, closure, component_refs, copy_images, relink_by_identity};
use crate::Result;

const COMPONENTS_PAGE: &str = "figcraft.pastedComponents";

/// An explicit paste of a main previously supplied with an instance promotes that editable main
/// onto the requested page. Its node id, local edits, instance links and override sources survive.
pub(crate) fn retained_main(doc: &Document, source: &figcraft_doc::Node) -> Option<NodeId> {
    if !super::is_asset(source) {
        return None;
    }
    let identity = source.plugin_data.get("fig.file").zip(source.plugin_data.get("fig.guid"))?;
    let page = doc.pages.iter().filter_map(|p| doc.node(*p)).find(|p| p.plugin_data.contains_key(COMPONENTS_PAGE))?;
    page.children
        .iter()
        .filter_map(|id| doc.node(*id))
        .find(|n| {
            std::mem::discriminant(&n.kind) == std::mem::discriminant(&source.kind)
                && n.plugin_data.get("fig.file").zip(n.plugin_data.get("fig.guid")) == Some(identity)
        })
        .map(|n| n.id)
}

/// Earlier FigCraft versions retained the scoped identities but missed native componentKey.
/// A later copy of the same source definition can safely teach its published identity.
fn remember_published_keys(doc: &mut Document, src: &Document) {
    let keys: BTreeMap<_, _> = src
        .nodes()
        .filter(|n| super::is_asset(n))
        .filter_map(|n| Some(((n.plugin_data.get("fig.file")?, n.plugin_data.get("fig.guid")?), n.plugin_data.get("fig.key")?)))
        .collect();
    if keys.is_empty() {
        return;
    }
    let learned: Vec<_> = doc
        .nodes()
        .filter(|n| super::is_asset(n) && !n.plugin_data.contains_key("fig.key") && !doc.is_remote(n.id))
        .filter_map(|n| Some((n.id, (*keys.get(&(n.plugin_data.get("fig.file")?, n.plugin_data.get("fig.guid")?))?).clone())))
        .collect();
    for (id, key) in learned {
        if let Some(n) = doc.node_mut(id) {
            n.plugin_data.insert("fig.key".into(), key);
        }
    }
}

fn recover_nested_mains(
    src: &Document,
    mut needed: BTreeSet<NodeId>,
    assets: &BTreeSet<NodeId>,
    pasted: &BTreeMap<NodeId, NodeId>,
    matched: &BTreeMap<NodeId, NodeId>,
    trees: &mut Vec<(NodeId, Option<NodeId>, Vec<NodeId>)>,
) {
    // An installed outer main can predate a nested main referenced by the visible paste.
    // Recover only dependencies that the selected layers or copied definitions actually use.
    let mut included: BTreeSet<_> = trees.iter().flat_map(|(_, _, ids)| ids.iter().copied()).collect();
    for id in &included {
        if let Some(n) = src.node(*id) {
            component_refs(src, n, &mut needed);
        }
    }
    while let Some(main) = needed.pop_first() {
        if included.contains(&main) || matched.contains_key(&main) || pasted.contains_key(&main) || !assets.contains(&main) || !src.is_remote(main) {
            continue;
        }
        let mut ids = Vec::new();
        let mut pending = vec![main];
        while let Some(id) = pending.pop() {
            if matched.contains_key(&id) || pasted.contains_key(&id) || !included.insert(id) {
                continue;
            }
            if let Some(node) = src.node(id) {
                ids.push(id);
                component_refs(src, node, &mut needed);
                pending.extend(node.children.iter().rev());
            }
        }
        trees.push((main, None, ids));
    }
}

/// Source definitions exist only in this paste's temporary document. Install their trees on an
/// editable page and extend the same remap as the visible layers. Library copies from another
/// native FigCraft file follow their own library import rules.
pub(crate) fn retain_design_mains(doc: &mut Document, src: &Document, pasted: &mut BTreeMap<NodeId, NodeId>) -> Result<()> {
    remember_published_keys(doc, src);
    let mut needed = BTreeSet::new();
    for n in pasted.keys().filter_map(|id| src.node(*id)) {
        component_refs(src, n, &mut needed);
    }
    if needed.is_empty() {
        return Ok(());
    }
    let roots: BTreeSet<_> = needed.iter().filter_map(|m| asset_root(src, *m)).collect();
    let roots = closure(src, &roots.into_iter().collect::<Vec<_>>());
    // Match roots (including variant sets) and individual referenced variants, by proven identity.
    let mut assets = needed.clone();
    for root in &roots {
        assets.insert(*root);
        assets.extend(src.subtree(*root).into_iter().filter(|id| src.node(*id).is_some_and(super::is_asset)));
    }
    let mut matched = BTreeMap::new();
    relink_by_identity(doc, src, &assets, pasted, &mut matched);
    let mut trees = Vec::new();
    for root in roots.into_iter().filter(|r| src.is_remote(*r) && !pasted.contains_key(r)) {
        let Some(n) = src.node(root) else { continue };
        if matches!(n.kind, NodeKind::ComponentSet { .. }) {
            // Separate copies can carry different subsets of a set. Keep its installed variants
            // and add any genuinely new variants from this copy to that same set.
            if let Some(set) = matched.get(&root) {
                for child in n.children.iter().filter(|c| !matched.contains_key(c)) {
                    trees.push((*child, Some(*set), src.subtree(*child)));
                }
            } else {
                let remaining: Vec<_> = n.children.iter().filter(|c| !matched.contains_key(c)).flat_map(|c| src.subtree(*c)).collect();
                if !remaining.is_empty() {
                    trees.push((root, None, std::iter::once(root).chain(remaining).collect()));
                }
            }
        } else if !matched.contains_key(&root) {
            trees.push((root, None, src.subtree(root)));
        }
    }
    // Subtrees are in parent-before-child order. Stop at a definition already present
    // locally, even if it is itself a component set nested in an unmatched definition.
    for (root, _, ids) in &mut trees {
        let mut included = BTreeSet::new();
        ids.retain(|id| {
            let keep = !matched.contains_key(id) && (*id == *root || src.node(*id).and_then(|n| n.parent).is_some_and(|p| included.contains(&p)));
            if keep {
                included.insert(*id);
            }
            keep
        });
    }
    recover_nested_mains(src, needed, &assets, pasted, &matched, &mut trees);
    let mut changed_sets = BTreeSet::new();
    let page = trees.iter().any(|(_, parent, _)| parent.is_none()).then(|| components_page(doc));
    for (_, _, ids) in &trees {
        for id in ids {
            pasted.entry(*id).or_insert_with(|| doc.alloc_id());
        }
    }
    let mut remap = matched;
    remap.extend(pasted.iter().map(|(a, b)| (*a, *b)));
    let mut hashes = BTreeSet::new();
    let mut x = 0.;
    let mut y = page.and_then(|p| doc.page_content_bounds(p)).map_or(0., |b| b.y1 + 64.);
    let mut height: f64 = 0.;
    for (root, parent, ids) in trees {
        let Some(destination) = parent.or(page) else { continue };
        let members: BTreeSet<_> = ids.iter().copied().collect();
        let mut nodes: Vec<_> = ids.into_iter().filter_map(|id| src.node(id).cloned()).collect();
        // A variant already placed independently remains there and is not also a child here.
        for n in &mut nodes {
            n.children.retain(|c| members.contains(c));
        }
        changed_sets.extend(parent);
        for n in &nodes {
            node_images(n, &mut hashes);
        }
        let id = doc.paste_nodes(&nodes, &remap, root, destination, None)?;
        if parent.is_none()
            && let Some(bounds) = doc.world_bounds(id)
        {
            if x > 0. && x + bounds.width() > 1600. {
                x = 0.;
                y += height + 64.;
                height = 0.;
            }
            let n = doc.get_mut(id)?;
            n.transform = Affine::translate((x - bounds.x0, y - bounds.y0)) * n.transform;
            x += bounds.width() + 64.;
            height = height.max(bounds.height());
        }
    }
    for set in changed_sets {
        crate::cmd::component::fit_set(doc, set);
    }
    copy_images(doc, src, &hashes);
    // The ordinary paste remaps instance values. Definition defaults and preferred swaps also
    // carry source-document NodeIds, which must resolve through the complete dependency map.
    for (from, to) in pasted.iter() {
        let Some(NodeKind::Component { props, .. }) = src.node(*from).map(|n| &n.kind) else { continue };
        if props.is_empty() {
            continue;
        }
        let NodeKind::Component { props, .. } = &mut doc.get_mut(*to)?.kind else { continue };
        super::remap_definition_props(props, &remap);
    }
    Ok(())
}

/// Promote an explicitly supplied set without overwriting previously installed variants.
pub(crate) fn complete_retained_set(
    doc: &mut Document,
    src: &Document,
    root: NodeId,
    set: NodeId,
    pasted: &mut BTreeMap<NodeId, NodeId>,
) -> Result<()> {
    let variants = &src.get(root)?.children;
    let mut matched = BTreeMap::new();
    relink_by_identity(doc, src, &variants.iter().copied().collect(), pasted, &mut matched);
    let missing: Vec<_> = variants.iter().copied().filter(|variant| !matched.contains_key(variant)).collect();
    for variant in &missing {
        for id in src.subtree(*variant) {
            pasted.entry(id).or_insert_with(|| doc.alloc_id());
        }
    }
    let mut remap = matched;
    remap.extend(pasted.iter().map(|(from, to)| (*from, *to)));
    remap.insert(root, set);
    for variant in missing {
        let nodes: Vec<_> = src.subtree(variant).into_iter().filter_map(|id| src.node(id).cloned()).collect();
        doc.paste_nodes(&nodes, &remap, variant, set, None)?;
    }
    crate::cmd::component::fit_set(doc, set);
    Ok(())
}

fn components_page(doc: &mut Document) -> NodeId {
    if let Some(page) = doc.pages.iter().copied().find(|p| doc.node(*p).is_some_and(|n| n.plugin_data.contains_key(COMPONENTS_PAGE))) {
        return page;
    }
    let current = doc.current_page;
    let page = doc.add_page("Components");
    doc.current_page = current;
    if let Some(n) = doc.node_mut(page) {
        n.plugin_data.insert(COMPONENTS_PAGE.into(), "true".into());
    }
    page
}

/// Old documents can contain an instance pointing to an absent local id. A copy missing its main
/// entirely can be an editable frame. Resolve both only with a file-scoped guid or library key.
pub(crate) fn link_waiting_design_instances(doc: &mut Document) {
    let mut guids = BTreeMap::new();
    let mut keys = BTreeMap::new();
    for n in doc.nodes().filter(|n| matches!(n.kind, NodeKind::Component { .. }) && !doc.is_remote(n.id)) {
        if let (Some(file), Some(guid)) = (n.plugin_data.get("fig.file"), n.plugin_data.get("fig.guid")) {
            guids.entry((file, guid)).or_insert(n.id);
        }
        if let Some(key) = n.plugin_data.get("fig.key") {
            keys.entry(key).or_insert(n.id);
        }
    }
    let mut waiting = Vec::new();
    let mut missing_ids = BTreeMap::new();
    let mut unscoped = Vec::new();
    let mut learned = Vec::new();
    for n in doc.nodes() {
        if let NodeKind::Instance { component, .. } = &n.kind
            && n.plugin_data.contains_key("fig.main")
            && !n.plugin_data.contains_key(FIGMA_MAIN_KEY)
            && !doc.is_remote(n.id)
            && let Some(key) = doc.node(*component).and_then(|m| m.plugin_data.get("fig.key"))
        {
            learned.push((n.id, key.clone()));
        }
        let unresolved = match &n.kind {
            NodeKind::Frame => n.plugin_data.contains_key("fig.main") || n.plugin_data.contains_key(FIGMA_MAIN_KEY),
            NodeKind::Instance { component, .. } => !doc.contains(*component),
            _ => false,
        };
        // Mirrored children follow their authored counterparts during normalization.
        // User-owned content in an instance slot is outside that mirror scope.
        if !unresolved || doc.is_remote(n.id) || crate::components::inside_instance(doc, n.id) {
            continue;
        }
        let main_file = n.plugin_data.get("fig.mainFile").or_else(|| n.plugin_data.get("fig.file"));
        let scoped = main_file.zip(n.plugin_data.get("fig.main")).and_then(|pair| guids.get(&pair));
        if let Some(main) = scoped.or_else(|| n.plugin_data.get(FIGMA_MAIN_KEY).and_then(|key| keys.get(key))) {
            waiting.push((n.id, *main));
            if let NodeKind::Instance { component, .. } = &n.kind {
                // Copies within one native document keep the same missing-main NodeId even
                // when they have dropped the original layer's pasted identity.
                let known = missing_ids.entry(*component).or_insert(Some(*main));
                if *known != Some(*main) {
                    *known = None;
                }
            }
        } else if !n.plugin_data.contains_key("fig.file")
            && let NodeKind::Instance { component, .. } = &n.kind
        {
            unscoped.push((n.id, *component));
        }
    }
    for (id, key) in learned {
        if let Some(n) = doc.node_mut(id) {
            n.plugin_data.insert(FIGMA_MAIN_KEY.into(), key);
        }
    }
    waiting.extend(unscoped.into_iter().filter_map(|(id, missing)| Some((id, (*missing_ids.get(&missing)?)?))));
    if !waiting.is_empty() {
        crate::library_relink::link_local(doc, waiting, false);
    }
}
