use super::cycles::expansion_layers;
use super::diff::{diff_groups, rebound_groups};
use super::instances::{Carry, apply_prop, carry_overrides, carry_prop_bindings, copy_group, field_group, follow_variant_resizing, path_map};
use super::{
    Affine, BTreeMap, BTreeSet, DocError, Document, MAX_DEPTH, Node, NodeGuid, NodeId, NodeKind, SLOT, Sizing, Value, default_instance_name,
    default_props, holds_content, inside_instance, is_slot, owning_component, variant_set,
};

/// `spare`: layers the outer rebuild didn't reuse that were below `inst` (a swapped nested
/// instance): its layers the outer main doesn't have, matched here so they keep ids and overrides.
pub(super) fn sync_instance_depth(
    doc: &mut Document,
    inst: NodeId,
    depth: usize,
    spare: BTreeMap<NodeId, std::sync::Arc<Node>>,
    before: Option<&Document>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let Some(mut root) = doc.node(inst).cloned() else { return };
    let NodeKind::Instance { component, props: root_props } = &root.kind else { return };
    let component = *component;
    let Some(comp) = doc.node(component).cloned() else { return };
    if !matches!(comp.kind, NodeKind::Component { .. }) || doc.is_ancestor(inst, component) || doc.is_ancestor(component, inst) {
        // A missing main, or an instance inside its own main (would recurse forever).
        return;
    }
    let eff_props = effective_props(&comp, root_props);
    if (root.plugin_data.contains_key("fig.file")
        || root.plugin_data.contains_key("fig.main")
        || root.plugin_data.contains_key(figcraft_doc::FIGMA_MAIN_KEY))
        && before.and_then(|d| d.node(inst)).is_some_and(|n| matches!(n.kind, NodeKind::Instance { component: old,.. } if old != component))
    {
        // Swaps and variant changes replace the target identity. fig.file scopes this layer's
        // own guid, including a nested instance authored inside another main, so keep it intact.
        super::forget_pasted_main(&mut root);
        if let (Some(file), Some(guid)) = (comp.plugin_data.get("fig.file"), comp.plugin_data.get("fig.guid")) {
            root.plugin_data.insert("fig.mainFile".into(), file.clone());
            root.plugin_data.insert("fig.main".into(), guid.clone());
        }
        if let Some(key) = comp.plugin_data.get("fig.key") {
            root.plugin_data.insert(figcraft_doc::FIGMA_MAIN_KEY.into(), key.clone());
        }
    }
    // Old layers (kept alive for their overrides), by (parent, source), by source alone (when only
    // one layer mirrors it) and, only when those don't match, by name path.
    let (mut old, by_source, by_src) = index_old_layers(doc, inst, spare);
    // Never a copy of itself inside it (components containing each other).
    let Some(src) = expansion_layers(doc, inst, component) else { return };
    let Matched { mut map, used, edited, fresh } = match_layers(doc, inst, component, &src, &mut old, &by_source, &by_src);
    for c in root.children.clone() {
        let _ = doc.remove(c);
    }
    for s in fresh {
        let nid = doc.alloc_id();
        map.insert(s, nid);
    }
    let Copies { nodes: new_nodes, nested, mut remeasure } = copy_layers(doc, inst, component, &src, &map, &old, &edited, eff_props);
    for n in new_nodes {
        let (id, parent) = (n.id, n.parent);
        if insert_linked(doc, n).is_err()
            && let Some(p) = parent.and_then(|p| doc.node_mut(p))
        {
            p.children.retain(|c| *c != id);
        }
    }
    let fresh = fresh_root(doc, &mut root, &comp, inst, component, &map, before);
    if let Some(r) = doc.node_mut(inst) {
        *r = fresh;
    }
    // A resized instance: children follow their constraints (auto layout re-flows later).
    let (iw, ih) = doc.node(inst).map(|n| (n.width, n.height)).unwrap_or((comp.width, comp.height));
    if (iw - comp.width).abs() > 1e-9 || (ih - comp.height).abs() > 1e-9 {
        figcraft_layout::apply_constraints(doc, inst, comp.width, comp.height);
        remeasure = map.values().copied().collect();
    }
    follow_geometry_overrides(doc, &src, &map, &old, &mut remeasure);
    remeasure_text(doc, remeasure);
    rebuild_nested(doc, nested, &old, &used, depth, before);
}

/// Which instance layer each main layer a rebuild copies becomes.
struct Matched {
    /// Main layer → its copy's id (the matching old layer's, so a layer the main moved to another
    /// parent keeps its id and overrides); the main itself → the instance.
    map: BTreeMap<NodeId, NodeId>,
    /// The old layers reused.
    used: BTreeSet<NodeId>,
    /// Slots holding the instance's own content (their main layers' default content isn't copied).
    edited: BTreeSet<NodeId>,
    /// Main layers no old layer matches: their copies get new ids.
    fresh: Vec<NodeId>,
}

/// Match the main layers `src` of instance `inst`'s main `component` to its old layers: by
/// (parent, source), by source alone (when only one layer mirrors it) and, only when those don't
/// match, by name path. Old layers matched across variants drop what the two variants differ in.
fn match_layers(
    doc: &Document,
    inst: NodeId,
    component: NodeId,
    src: &[NodeId],
    old: &mut BTreeMap<NodeId, std::sync::Arc<Node>>,
    by_source: &BTreeMap<(NodeId, NodeId), NodeId>,
    by_src: &BTreeMap<NodeId, Option<NodeId>>,
) -> Matched {
    let mut by_path: Option<BTreeMap<String, NodeId>> = None;
    let mut main_paths: Option<BTreeMap<NodeId, String>> = None;
    let mut m = Matched { map: BTreeMap::from([(component, inst)]), used: BTreeSet::new(), edited: BTreeSet::new(), fresh: Vec::new() };
    let mut skipped: BTreeSet<NodeId> = BTreeSet::new();
    for s in src {
        let Some(sn) = doc.node(*s) else { continue };
        if sn.parent.is_some_and(|p| skipped.contains(&p) || m.map.get(&p).is_some_and(|pn| m.edited.contains(pn))) {
            skipped.insert(*s);
            continue;
        }
        let parent_new = sn.parent.and_then(|p| m.map.get(&p).copied());
        let mut found = parent_new.and_then(|pn| by_source.get(&(pn, *s)).copied()).or_else(|| by_src.get(s).copied().flatten());
        if found.is_none() {
            let paths = by_path.get_or_insert_with(|| path_map(doc, inst, true).into_iter().map(|(k, v)| (v, k)).collect());
            let mains = main_paths.get_or_insert_with(|| path_map(doc, component, false));
            found = mains.get(s).and_then(|p| paths.get(p)).copied();
        }
        let nid = match found {
            Some(o) if m.used.insert(o) => o,
            _ => {
                m.fresh.push(*s);
                continue;
            }
        };
        if let Some(kept) = old.get(&nid).and_then(|o| variant_kept(doc, o, *s)) {
            old.insert(nid, std::sync::Arc::new(kept));
        }
        if old.get(&nid).is_some_and(|o| holds_content(o)) && is_slot(doc, *s) {
            m.edited.insert(nid);
        }
        m.map.insert(*s, nid);
    }
    match_text_by_name(doc, inst, component, src, old, &mut m);
    m
}

/// Main text layers nothing matched take the unmatched old text layer of the same name, when
/// exactly one of each has it: text typed into an instance stays when it switches to a variant that
/// nests the same text layer in other frames (its name path differs). Only layers outside nested
/// instances, which rebuild from their own mains. Names are counted over all those text layers,
/// matched ones too, so a name two layers share on either side never pairs by elimination.
fn match_text_by_name(
    doc: &Document,
    inst: NodeId,
    component: NodeId,
    src: &[NodeId],
    old: &BTreeMap<NodeId, std::sync::Arc<Node>>,
    m: &mut Matched,
) {
    fn unique<K: Ord>(pairs: impl Iterator<Item = (K, NodeId)>) -> BTreeMap<K, NodeId> {
        let mut seen: BTreeMap<K, Option<NodeId>> = BTreeMap::new();
        for (k, id) in pairs {
            seen.entry(k).and_modify(|e| *e = None).or_insert(Some(id));
        }
        seen.into_iter().filter_map(|(k, id)| Some((k, id?))).collect()
    }
    let text = |n: &Node| matches!(n.kind, NodeKind::Text(_));
    let mut mains =
        unique(src.iter().filter_map(|s| doc.node(*s)).filter(|s| text(s) && outside_nested(doc, s.id, component)).map(|s| (s.name.clone(), s.id)));
    mains.retain(|_, s| m.fresh.contains(s));
    if mains.is_empty() {
        return;
    }
    let olds = unique(
        old.iter()
            .filter(|(id, o)| text(o) && outside_nested(doc, **id, inst))
            .map(|(id, o)| (o.source.and_then(|s| doc.node(s)).map_or(&o.name, |s| &s.name).clone(), *id)),
    );
    for (name, s) in mains {
        if let Some(o) = olds.get(&name).filter(|o| !m.used.contains(*o)) {
            m.used.insert(*o);
            m.map.insert(s, *o);
            m.fresh.retain(|f| *f != s);
        }
    }
}

/// Whether layer `id` is below `root` with no instance between them.
fn outside_nested(doc: &Document, id: NodeId, root: NodeId) -> bool {
    let mut cur = doc.node(id).and_then(|n| n.parent);
    for _ in 0..=1_000_000 {
        match cur.and_then(|c| doc.node(c)) {
            Some(n) if n.id == root => return true,
            Some(n) if matches!(n.kind, NodeKind::Instance { .. }) => return false,
            Some(n) => cur = n.parent,
            None => return false,
        }
    }
    false
}

/// A rebuild's copies of the main's layers, pre-order (parents first).
struct Copies {
    nodes: Vec<Node>,
    /// Nested instances showing another main than their main layer (swapped): rebuilt from it.
    nested: Vec<NodeId>,
    /// Text layers showing other text or style than their main layer (to re-measure).
    remeasure: Vec<NodeId>,
}

/// Copy main layers `src` into instance `inst` as `map` names them, with the overrides of the
/// `old` layers they replace and the component property values (`props`: the instance's).
fn copy_layers(
    doc: &Document,
    inst: NodeId,
    component: NodeId,
    src: &[NodeId],
    map: &BTreeMap<NodeId, NodeId>,
    old: &BTreeMap<NodeId, std::sync::Arc<Node>>,
    edited: &BTreeSet<NodeId>,
    props: BTreeMap<String, Value>,
) -> Copies {
    let mut enclosing: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::from([(inst, vec![inst])]);
    let mut inst_props: BTreeMap<NodeId, (NodeId, BTreeMap<String, Value>)> = BTreeMap::from([(inst, (component, props))]);
    let mut out = Copies { nodes: Vec::new(), nested: Vec::new(), remeasure: Vec::new() };
    for s in src {
        let Some(orig) = doc.node(*s) else { continue };
        let Some(&nid) = map.get(s) else { continue };
        let Some(parent) = orig.parent.and_then(|p| map.get(&p).copied()) else { continue };
        let mut n = orig.clone();
        n.id = nid;
        n.parent = Some(parent);
        n.children = orig.children.iter().filter_map(|c| map.get(c).copied()).collect();
        n.source = Some(*s);
        // The main's Figma identity stays on the main.
        n.drop_figma_identity();
        n.overrides.clear();
        n.prop_refs.clear();
        let prev = old.get(&nid);
        // A copy made for the first time gets a token of its own; one rebuilt by a later sync
        // keeps the token of the copy it replaces (see `NodeGuid`).
        n.guid = prev.map_or_else(NodeGuid::fresh, |o| o.guid);
        // Annotations belong to the layer they were added to, not to its copies.
        n.annotations = prev.map(|o| o.annotations.clone()).unwrap_or_default();
        n.measurements = prev.map(|o| o.measurements.clone()).unwrap_or_default();
        if let Some(o) = prev {
            carry_overrides(o, &mut n, Carry::Values);
            keep_laid_out(doc, orig, o, &mut n);
        }
        if !edited.contains(&nid) {
            // No longer a slot in the main: it mirrors the main again.
            n.overrides.remove(SLOT);
        }
        // Bindings use the enclosing instance of their defining component, even when slot
        // content has fewer source hops than enclosing instances.
        let enc = enclosing.get(&parent).cloned().unwrap_or_default();
        apply_enclosing_props(doc, &mut n, orig, &enc, &inst_props);
        if let NodeKind::Instance { component: c, props } = &n.kind {
            inst_props.insert(nid, (*c, props.clone()));
            let mut e = enc;
            e.push(nid);
            enclosing.insert(nid, e);
            if !matches!(orig.kind, NodeKind::Instance { component: oc, .. } if oc == *c) {
                out.nested.push(nid);
            }
        } else {
            enclosing.insert(nid, enc);
        }
        if let (NodeKind::Text(a), NodeKind::Text(b)) = (&orig.kind, &n.kind)
            && a != b
        {
            out.remeasure.push(nid);
        }
        out.nodes.push(n);
    }
    out
}

/// Geometry overrides of children win over constraints.
fn follow_geometry_overrides(
    doc: &mut Document,
    src: &[NodeId],
    map: &BTreeMap<NodeId, NodeId>,
    old: &BTreeMap<NodeId, std::sync::Arc<Node>>,
    remeasure: &mut Vec<NodeId>,
) {
    for s in src {
        let Some(nid) = map.get(s).copied() else { continue };
        let Some(o) = old.get(&nid) else { continue };
        // A frame that kept the size its own resizing or its auto layout parent gave it: its layers
        // (copied at their main layers' places) follow their constraints from its main layer's size.
        let flows = |n: &Node| !n.child_layout.absolute && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some());
        if !o.overrides.contains("size")
            && doc.node(nid).is_some_and(|n| n.kind.is_frame_like() && n.layout.is_none() && (o.overrides.contains("resizing") || flows(n)))
            && let Some((mw, mh)) = doc.node(*s).map(|m| (m.width, m.height))
        {
            figcraft_layout::apply_constraints(doc, nid, mw, mh);
        }
        if !o.overrides.contains("size") && !o.overrides.contains("position") {
            continue;
        }
        remeasure.push(nid);
        let Some((ow, oh)) = doc.node(nid).map(|n| (n.width, n.height)) else { continue };
        if o.overrides.contains("size") {
            // Through set_size so vector networks scale with the box.
            figcraft_layout::set_size(doc, nid, o.width, o.height);
            if doc.node(nid).is_some_and(|n| n.kind.is_frame_like() && n.layout.is_none()) {
                figcraft_layout::apply_constraints(doc, nid, ow, oh);
            }
        }
        if let Some(n) = doc.node_mut(nid) {
            carry_overrides(o, n, Carry::Geometry);
        }
    }
}

/// Nested instances showing another main than the main's copy (swapped): rebuild from it,
/// with the old layers below them this rebuild didn't reuse.
fn rebuild_nested(
    doc: &mut Document,
    nested: Vec<NodeId>,
    old: &BTreeMap<NodeId, std::sync::Arc<Node>>,
    used: &BTreeSet<NodeId>,
    depth: usize,
    before: Option<&Document>,
) {
    let unused: BTreeMap<NodeId, std::sync::Arc<Node>> =
        old.iter().filter(|(i, _)| !used.contains(*i) && !doc.contains(**i)).map(|(i, x)| (*i, x.clone())).collect();
    for n in nested {
        let mut below: BTreeMap<NodeId, std::sync::Arc<Node>> = unused
            .iter()
            .filter(|(_, x)| {
                let mut cur = x.parent;
                for _ in 0..=MAX_DEPTH * 4 {
                    match cur {
                        Some(p) if p == n => return true,
                        Some(p) => cur = unused.get(&p).and_then(|a| a.parent),
                        None => return false,
                    }
                }
                false
            })
            .map(|(i, x)| (*i, x.clone()))
            .collect();
        take_placing_overrides(doc, n, old, &mut below, before);
        sync_instance_depth(doc, n, depth + 1, below, before);
    }
}

/// Apply bindings from their defining components, preserving explicit overrides and letting
/// nearer source layers take precedence. Slot content need not have one source hop per instance.
fn apply_enclosing_props(
    doc: &Document,
    n: &mut Node,
    orig: &Node,
    enc: &[NodeId],
    inst_props: &BTreeMap<NodeId, (NodeId, BTreeMap<String, Value>)>,
) {
    let mut chain: Vec<&Node> = vec![orig];
    while chain.len() < enc.len() {
        let Some(next) = chain.last().and_then(|c| c.source).and_then(|x| doc.node(x)) else { break };
        chain.push(next);
    }
    for (j, level) in chain.iter().enumerate().rev() {
        if level.prop_refs.is_empty() {
            continue;
        }
        let Some(owner) = owning_component(doc, level.id) else { continue };
        // Instance-owned slot content skips a source hop through the slot's component. Match
        // the binding's defining component, not the position in the enclosing instance chain.
        let Some((_, props)) = enc.iter().rev().filter_map(|e| inst_props.get(e)).find(|(component, _)| *component == owner) else { continue };
        for (field, prop) in &level.prop_refs {
            let g = field_group(field);
            if n.overrides.contains(g) || (j > 0 && orig.overrides.contains(g)) {
                continue;
            }
            if let Some(val) = props.get(prop) {
                apply_prop(doc, n, field, val);
            }
        }
    }
}

/// Text whose characters or style differ from the main re-measures.
fn remeasure_text(doc: &mut Document, remeasure: Vec<NodeId>) {
    for nid in remeasure {
        if let Some(n) = doc.node(nid)
            && let Some((w, h)) = figcraft_text::auto_size(n)
            && ((w - n.width).abs() > 1e-6 || (h - n.height).abs() > 1e-6)
        {
            figcraft_layout::set_size(doc, nid, w, h);
        }
    }
}

/// The component's property defaults with the instance's values, also for a property the
/// component doesn't list that a layer inside reads: an imported kit's text can read a property
/// the variant set lists under another id, which the instance sets (the reference tool goes by
/// the property a layer reads, not by the list).
fn effective_props(comp: &Node, root_props: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    let mut eff_props = default_props(comp);
    for (k, v) in root_props {
        eff_props.insert(k.clone(), v.clone());
    }
    eff_props
}

type OldIndex = (BTreeMap<NodeId, std::sync::Arc<Node>>, BTreeMap<(NodeId, NodeId), NodeId>, BTreeMap<NodeId, Option<NodeId>>);

/// The old layers of `inst` (and `spare`) by id, by (parent, source) and by source alone (`None`
/// when several layers mirror it).
fn index_old_layers(doc: &Document, inst: NodeId, spare: BTreeMap<NodeId, std::sync::Arc<Node>>) -> OldIndex {
    let mut old_ids = old_layers(doc, inst);
    old_ids.extend(spare.keys().copied());
    old_ids.sort();
    old_ids.dedup();
    let mut old = spare;
    let mut by_source: BTreeMap<(NodeId, NodeId), NodeId> = BTreeMap::new();
    let mut by_src: BTreeMap<NodeId, Option<NodeId>> = BTreeMap::new();
    for i in &old_ids {
        let Some(n) = doc.node_arc(*i).or_else(|| old.get(i)).cloned() else { continue };
        if let Some(s) = n.source {
            if let Some(p) = n.parent {
                by_source.entry((p, s)).or_insert(*i);
            }
            by_src.entry(s).and_modify(|e| *e = None).or_insert(Some(*i));
        }
        old.insert(*i, n);
    }
    (old, by_source, by_src)
}

/// The `ChildLayout` of an instance's rebuilt root. Its placement is its own (absolute position,
/// grid cell, min and max). `sizing_h` / `sizing_v` serve two roles: how a frame sizes its own
/// content (Hug, Fixed), which follows the main unless the instance overrides its size (measured in
/// Figma: a plain instance turns Fixed when its main does and back to Hug with it; a typed width
/// stays), and Fill in an auto layout parent, which is the instance's own and is kept.
fn instance_child_layout(doc: &Document, root: &Node, comp: &Node) -> figcraft_doc::ChildLayout {
    let mut cl = root.child_layout.clone();
    // One "size" override covers both axes, as in Figma ("Reset size"): it keeps both.
    if root.overrides.contains("size") || root.overrides.contains("resizing") {
        return cl;
    }
    let in_flow = root.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some());
    let take = |own: &mut figcraft_doc::Sizing, main: figcraft_doc::Sizing| {
        if !(in_flow && *own == figcraft_doc::Sizing::Fill) && main != figcraft_doc::Sizing::Fill {
            *own = main;
        }
    };
    take(&mut cl.sizing_h, comp.child_layout.sizing_h);
    take(&mut cl.sizing_v, comp.child_layout.sizing_v);
    cl
}

/// The rebuilt root of instance `inst` of `comp`.
fn fresh_root(
    doc: &Document,
    root: &mut Node,
    comp: &Node,
    inst: NodeId,
    component: NodeId,
    map: &BTreeMap<NodeId, NodeId>,
    before: Option<&Document>,
) -> Node {
    // Root: follows the main except its own placement, name, size and overrides.
    let order: Vec<NodeId> = comp.children.iter().filter_map(|c| map.get(c).copied()).filter(|c| doc.contains(*c)).collect();
    let mut fresh = comp.clone();
    fresh.id = inst;
    // The instance root is the layer being synced, not the main: it keeps its own token.
    fresh.guid = root.guid;
    fresh.parent = root.parent;
    fresh.children = order;
    fresh.transform = root.transform;
    fresh.kind = root.kind.clone();
    carry_prop_bindings(root, &mut fresh);
    // A nested instance keeps mirroring its layer of the outer main.
    let nested_copy = inside_instance(doc, inst);
    fresh.source = if nested_copy { root.source } else { Some(component) };
    fresh.constraints = root.constraints;
    fresh.child_layout = instance_child_layout(doc, root, comp);
    fresh.interactions = root.interactions.clone();
    fresh.exports = root.exports.clone();
    fresh.prop_refs = root.prop_refs.clone();
    fresh.plugin_data = root.plugin_data.clone();
    fresh.annotations = root.annotations.clone();
    // Code links belong to the main component; instances read them from it.
    fresh.code_links.clear();
    fresh.docs_url = None;
    // An instance's own dev resources (its main's are listed with them, not copied).
    fresh.dev_resources = root.dev_resources.clone();
    fresh.measurements = root.measurements.clone();
    fresh.locked = root.locked;
    fresh.visible = root.visible;
    fresh.var_modes = root.var_modes.clone();
    // The scale an instance was given (a nested copy's own factor comes from its main layer).
    fresh.scale_factor = root.scale_factor;
    fresh.is_mask = root.is_mask;
    fresh.show_mask = root.show_mask;
    fresh.exposed = root.exposed;
    fresh.guides = root.guides.clone();
    fresh.dev_status = root.dev_status;
    fresh.dev_changed = root.dev_changed;
    fresh.dev_note = root.dev_note.clone();
    fresh.constrain_proportions = root.constrain_proportions;
    // How the instance combines in a boolean group it sits in is its own.
    fresh.bool_op = root.bool_op;
    // A board's library sticker is an instance: who placed it and what it sticks to are its own.
    if matches!(root.board, Some(figcraft_doc::BoardItem::Sticker { .. })) {
        fresh.board = root.board.clone();
    }
    // A swapped nested instance keeps the name its layer was given in the outer main.
    let renamed = nested_copy
        && root.source.and_then(|s| doc.node(s)).is_some_and(|s| match &s.kind {
            NodeKind::Instance { component: c, .. } => s.name != default_instance_name(doc, *c),
            _ => false,
        });
    fresh.name = if renamed { root.name.clone() } else { default_instance_name(doc, component) };
    // Switched to another variant: its own overrides stay where both variants agreed.
    if let Some(prev) = root.source.and_then(|p| doc.node(p)).filter(|p| sibling_variants(doc, p.id, component)) {
        let differs = variant_diff_groups(prev, comp);
        root.overrides.retain(|g| g == "name" || !differs.contains(&g.as_str()));
        follow_variant_resizing(&mut fresh.child_layout, &prev.child_layout, &comp.child_layout);
    }
    // A size the enclosing component gave this instance (the glass behind a tab bar is a small
    // variant stretched over the bar) is not the variant's own size. Switching theme keeps it;
    // a size that was only the previous variant's follows the new one.
    carry_overrides(root, &mut fresh, Carry::Root);
    keep_placed_size(doc, root, &mut fresh, component, before);
    fresh
}

/// Before swapped nested instance `n` is rebuilt from its new main: each of its old layers (the
/// copies just made of the outer main's, and `below`) takes the overrides held along the source
/// chain it had before this rebuild (`before`), through layers inside instances in the mains that
/// place `n`. Matched by name, they carry onto the new main's layers as the instance's own, so a
/// swap takes what the outer main set once: later rebuilds find layers mirroring the new main.
/// When an enclosing instance switched between sibling variants, layers inside `n` drop non-text
/// overrides in groups where the two variants differ (as [`variant_kept`] does) and take placing
/// overrides from the new variant instead. Geometry and slot content follow the new main; groups
/// the layer overrides itself keep its value.
fn take_placing_overrides(
    doc: &mut Document,
    n: NodeId,
    before: &BTreeMap<NodeId, std::sync::Arc<Node>>,
    below: &mut BTreeMap<NodeId, std::sync::Arc<Node>>,
    before_doc: Option<&Document>,
) {
    let placing = placing_mains(doc, n);
    let old_outer = before.get(&n).and_then(|o| o.source);
    // Prefer the pre-edit document's source so a nested variant switch inside an enclosing
    // component compares against the variant `n` was displaying, not the enclosing main's
    // default layer that the outer rebuild restored onto `n`.
    let prev_src = before_doc.and_then(|d| d.node(n)).and_then(|o| o.source).or(old_outer);
    let cur_nest = doc.node(n).and_then(|x| x.source);
    let switched = prev_src.zip(cur_nest).and_then(|(old_src, new_src)| switched_variant_pair(doc, old_src, new_src));
    if let (Some((old_nest, new_nest)), Some(cur_nest)) = (switched, cur_nest) {
        let switched_set = owning_component(doc, old_nest).and_then(|c| variant_set(doc, c));
        let old_placing = placing_mains_from(doc, Some(old_nest));
        let old_by_path: BTreeMap<String, NodeId> = path_map(doc, old_nest, false).into_iter().map(|(id, p)| (p, id)).collect();
        let old_outer_by_path: Option<BTreeMap<String, NodeId>> =
            old_outer.filter(|&o| o != old_nest).map(|o| path_map(doc, o, false).into_iter().map(|(id, p)| (p, id)).collect());
        let prev_outer_by_path: Option<BTreeMap<String, NodeId>> =
            prev_src.filter(|&o| o != old_nest && Some(o) != old_outer).map(|o| path_map(doc, o, false).into_iter().map(|(id, p)| (p, id)).collect());
        let cur_paths = path_map(doc, cur_nest, false);
        let new_by_path: Option<BTreeMap<String, NodeId>> =
            (new_nest != cur_nest).then(|| path_map(doc, new_nest, false).into_iter().map(|(id, p)| (p, id)).collect());
        for id in doc.subtree(n).into_iter().filter(|i| *i != n) {
            let cur_src = doc.node(id).and_then(|l| l.source);
            let path = cur_src.and_then(|s| cur_paths.get(&s));
            let old_src = path.and_then(|p| old_by_path.get(p)).copied();
            let new_src = match &new_by_path {
                Some(by_path) => path.and_then(|p| by_path.get(p)).copied(),
                None => cur_src,
            };
            if let (Some(from_id), Some(to_id)) = (old_src, new_src)
                && let (Some(from), Some(to), Some(layer_ref)) = (doc.node(from_id), doc.node(to_id), doc.node(id))
            {
                let differs = variant_diff_groups(from, to);
                let mut enclosing = BTreeSet::new();
                if let Some(set) = switched_set {
                    for by_path in [old_outer_by_path.as_ref(), prev_outer_by_path.as_ref()].into_iter().flatten() {
                        if let Some(outer_src) = path.and_then(|p| by_path.get(p)).copied() {
                            enclosing.extend(overrides_above_set(doc, outer_src, set));
                        }
                    }
                    if new_nest != cur_nest
                        && let Some(c_src) = cur_src
                    {
                        enclosing.extend(overrides_above_set(doc, c_src, set));
                    }
                }
                // Text layers keep user edits (characters and explicit style overrides): only drop
                // a text group when the previous variant actually supplied it as a placing override
                // and the layer still matches that variant's value/style/binding.
                let drop_groups: Vec<&'static str> = if matches!(layer_ref.kind, NodeKind::Text(_)) {
                    let from_supplied = supplied_along(doc, from_id, &old_placing);
                    let own_diff = variant_diff_groups(layer_ref, from);
                    differs
                        .into_iter()
                        .filter(|g| *g != "characters" && !enclosing.contains(*g) && from_supplied.contains(*g) && !own_diff.contains(g))
                        .collect()
                } else {
                    differs.into_iter().filter(|g| !enclosing.contains(*g)).collect()
                };
                if !drop_groups.is_empty()
                    && let Some(layer) = doc.node_mut(id)
                {
                    layer.overrides.retain(|g| !drop_groups.contains(&g.as_str()));
                }
            }
            let held = doc.node(id).map(|l| held_along(doc, l, &placing)).unwrap_or_default();
            if let Some(layer) = doc.node_mut(id) {
                take(layer, &held);
            }
        }
    } else {
        for id in doc.subtree(n).into_iter().filter(|i| *i != n) {
            let held = before.get(&id).map(|b| held_along(doc, b, &placing)).unwrap_or_default();
            if let Some(layer) = doc.node_mut(id) {
                take(layer, &held);
            }
        }
    }
    for layer in below.values_mut() {
        let held = held_along(doc, layer, &placing);
        if !held.is_empty() {
            take(std::sync::Arc::make_mut(layer), &held);
        }
    }
}

/// Non-geometry/non-slot override groups authored by enclosing mains strictly above any variant in
/// `switched_set` along `start`'s `source` chain. Returns empty if the chain does not reach
/// `switched_set`.
fn overrides_above_set(doc: &Document, start: NodeId, switched_set: NodeId) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut cur = Some(start);
    let mut reached = false;
    for _ in 0..=MAX_DEPTH {
        let Some(id) = cur else { break };
        if owning_component(doc, id).and_then(|c| variant_set(doc, c)) == Some(switched_set) {
            reached = true;
            break;
        }
        let Some(s) = doc.node(id) else { break };
        if !inside_instance(doc, s.id) {
            break;
        }
        for g in s.overrides.iter().filter(|g| !matches!(g.as_str(), "size" | "position" | SLOT)) {
            out.insert(g.clone());
        }
        cur = s.source;
    }
    if reached { out } else { BTreeSet::new() }
}

/// Non-geometry/non-slot override groups held on `start` or along its `source` chain while it runs
/// through layers inside instances in `placing` mains.
fn supplied_along(doc: &Document, start: NodeId, placing: &BTreeSet<NodeId>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut cur = Some(start);
    for _ in 0..=MAX_DEPTH {
        let Some(s) = cur.and_then(|c| doc.node(c)) else { break };
        if !inside_instance(doc, s.id) || !owning_component(doc, s.id).is_some_and(|m| placing.contains(&m)) {
            break;
        }
        for g in s.overrides.iter().filter(|g| !matches!(g.as_str(), "size" | "position" | SLOT)) {
            out.insert(g.clone());
        }
        cur = s.source;
    }
    out
}

/// When nested instance source `old_src` and `new_src` belong to two sibling variants (directly or
/// along their non-component `source` chains), return that `(old_variant_layer, new_variant_layer)`
/// pair.
fn switched_variant_pair(doc: &Document, old_src: NodeId, new_src: NodeId) -> Option<(NodeId, NodeId)> {
    if old_src == new_src {
        return None;
    }
    let chain = |start: NodeId| {
        let mut out = Vec::new();
        let mut cur = Some(start);
        for _ in 0..=MAX_DEPTH {
            let Some(s) = cur.and_then(|id| doc.node(id)).filter(|s| !matches!(s.kind, NodeKind::Component { .. })) else { break };
            if let Some(owner) = owning_component(doc, s.id) {
                out.push((s.id, owner));
            }
            cur = s.source;
        }
        out
    };
    let old_chain = chain(old_src);
    let new_chain = chain(new_src);
    for &(a, oa) in &old_chain {
        for &(b, ob) in &new_chain {
            if sibling_variants(doc, oa, ob) {
                return Some((a, b));
            }
        }
    }
    None
}

/// The mains placing nested instance `n`: those of the layers it mirrors, outward.
fn placing_mains(doc: &Document, n: NodeId) -> BTreeSet<NodeId> {
    placing_mains_from(doc, doc.node(n).and_then(|x| x.source))
}

/// The mains owning `start` and the non-component layers along its `source` chain, outward.
fn placing_mains_from(doc: &Document, start: Option<NodeId>) -> BTreeSet<NodeId> {
    let mut out = BTreeSet::new();
    let mut cur = start;
    for _ in 0..=MAX_DEPTH {
        let Some(s) = cur.and_then(|c| doc.node(c)).filter(|s| !matches!(s.kind, NodeKind::Component { .. })) else { break };
        out.extend(owning_component(doc, s.id));
        cur = s.source;
    }
    out
}

/// The overrides but geometry and slot content held along `layer`'s source chain while it runs
/// through layers inside instances in `placing` mains, each with the nearest layer holding it.
fn held_along(doc: &Document, layer: &Node, placing: &BTreeSet<NodeId>) -> BTreeMap<String, std::sync::Arc<Node>> {
    let mut out = BTreeMap::new();
    let mut cur = layer.source;
    for _ in 0..=MAX_DEPTH {
        let Some(s) = cur.and_then(|c| doc.node_arc(c)) else { break };
        if !inside_instance(doc, s.id) || !owning_component(doc, s.id).is_some_and(|m| placing.contains(&m)) {
            break;
        }
        for g in s.overrides.iter().filter(|g| !matches!(g.as_str(), "size" | "position" | SLOT)) {
            out.entry(g.clone()).or_insert_with(|| s.clone());
        }
        cur = s.source;
    }
    out
}

/// Give `layer` the `held` groups it has no override of its own for.
fn take(layer: &mut Node, held: &BTreeMap<String, std::sync::Arc<Node>>) {
    for (g, from) in held {
        if layer.overrides.insert(g.clone()) {
            copy_group(from, layer, g);
        }
    }
}

/// The component `root` was showing before this rebuild, when that component and `new_component`
/// are two variants of one set.
fn previous_variant(doc: &Document, root: &Node, new_component: NodeId) -> Option<NodeId> {
    let source = root.source.and_then(|id| doc.node(id))?;
    let old = match &source.kind {
        NodeKind::Component { .. } => source.id,
        NodeKind::Instance { component, .. } => *component,
        _ => return None,
    };
    sibling_variants(doc, old, new_component).then_some(old)
}

/// Whether `root` is a layer of a component, rather than of an instance or the page. A component
/// that stretches a nested instance past that instance's own main authored that size.
fn authored_in_component(doc: &Document, root: &Node) -> bool {
    let mut cur = root.parent;
    while let Some(id) = cur {
        let Some(n) = doc.node(id) else { return false };
        match &n.kind {
            NodeKind::Instance { .. } => return false,
            NodeKind::Component { .. } | NodeKind::ComponentSet { .. } => return true,
            _ => cur = n.parent,
        }
    }
    false
}

/// Keep `root`'s size in `fresh` on each fixed or absolute axis the enclosing component set: one
/// that differs from the main it was laid out from (the previous variant when the instance switched
/// variant, else its main before this edit, else its main). Loading a file as a library rebuilds
/// every instance of a component that just arrived, which used to snap a glass pane a bar had
/// stretched (491×44 of a 48 variant) back to the variant. An axis equal to that main's follows
/// the new main. A `size` override is carried whole. On a layer of a component, a kept size becomes
/// that override, as a resize there makes one, so a main that later passes through the size can't
/// take it back; a copy inside an instance gets the size from that layer on every rebuild. A
/// top-level instance keeps only its override. Fill and hug axes stay with the layout.
fn keep_placed_size(doc: &Document, root: &Node, fresh: &mut Node, new_component: NodeId, before: Option<&Document>) {
    let Some(comp) = doc.node(new_component) else { return };
    if root.overrides.contains("size") {
        return;
    }
    let previous = previous_variant(doc, root, new_component).and_then(|id| doc.node(id));
    let authored = authored_in_component(doc, root);
    if previous.is_none() && !authored {
        return;
    }
    let laid_out_from = previous.or_else(|| before.and_then(|b| b.node(new_component))).unwrap_or(comp);
    let placed = |size: f64, main: f64, sizing: Sizing| (root.child_layout.absolute || sizing == Sizing::Fixed) && (size - main).abs() > 1e-6;
    let width = placed(root.width, laid_out_from.width, root.child_layout.sizing_h);
    let height = placed(root.height, laid_out_from.height, root.child_layout.sizing_v);
    // Fixed on a placed axis, so a main that hugs does not replace the kept size.
    if width {
        fresh.width = root.width;
        fresh.child_layout.sizing_h = Sizing::Fixed;
    }
    if height {
        fresh.height = root.height;
        fresh.child_layout.sizing_v = Sizing::Fixed;
    }
    if authored && (width || height) {
        fresh.overrides.insert("size".into());
    }
}

/// Whether main components `a` and `b` are two variants of one set.
fn sibling_variants(doc: &Document, a: NodeId, b: NodeId) -> bool {
    a != b && variant_set(doc, a).is_some_and(|s| variant_set(doc, b) == Some(s))
}

/// Property groups in which two sibling variants' counterpart layers differ, by value, style
/// reference, or variable binding.
fn variant_diff_groups(from: &Node, to: &Node) -> Vec<&'static str> {
    let mut differs = diff_groups(from, to);
    for g in rebound_groups(from, to) {
        if !differs.contains(&g) {
            differs.push(g);
        }
    }
    differs
}

/// Old copy `o` matched by name to main layer `s` of another variant (the instance switched
/// variants): `o` without the overrides of properties the two variants' layers differ in (`None`
/// when it keeps them all). Text layers keep every override.
fn variant_kept(doc: &Document, o: &Node, s: NodeId) -> Option<Node> {
    let from = o.source.filter(|f| *f != s).and_then(|f| doc.node(f))?;
    if o.overrides.is_empty() || matches!(o.kind, NodeKind::Text(_)) {
        return None;
    }
    if !sibling_variants(doc, owning_component(doc, from.id)?, owning_component(doc, s)?) {
        return None;
    }
    let differs = variant_diff_groups(from, doc.node(s)?);
    let mut m = o.clone();
    m.overrides.retain(|g| !differs.contains(&g.as_str()));
    (m.overrides.len() != o.overrides.len()).then_some(m)
}

/// Drop the overrides of instance `inst` but its text layers' (and its own size and the content of
/// its slots): what swapping it from the Assets panel keeps.
pub fn keep_text_overrides(doc: &mut Document, inst: NodeId) {
    for d in old_layers(doc, inst).into_iter().chain([inst]) {
        let Some(n) = doc.node(d) else { continue };
        let text = matches!(n.kind, NodeKind::Text(_));
        let keep = |g: &String| text || g == SLOT || (d == inst && g == "size");
        if !n.overrides.iter().all(keep)
            && let Some(m) = doc.node_mut(d)
        {
            m.overrides.retain(keep);
        }
    }
}

/// Where auto layout places and sizes a rebuilt copy `n` of main layer `orig`, keep the old
/// copy's `o` values (an instance's auto layout re-flows from its own content, so they usually
/// differ from the main's): unchanged layers then stay unchanged, and auto layout re-flows wherever
/// something that sizes or places layers did change. Only when `o` mirrored `orig` itself: a layer
/// matched to another variant's layer (or a new one) takes its geometry from it, so the re-flow
/// starts from the new main's consistent state instead of re-applying the resize to children that
/// already hold new-main sizes (which stretched them twice).
fn keep_laid_out(doc: &Document, orig: &Node, o: &Node, n: &mut Node) {
    if o.source != Some(orig.id) {
        return;
    }
    if o.parent != n.parent || o.overrides.contains("size") || o.overrides.contains("position") {
        return;
    }
    let flows = !n.child_layout.absolute && orig.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some());
    if flows {
        // The main's rotation and skew, the old place.
        let [a, b, c, d, _, _] = n.transform.as_coeffs();
        let [.., e, f] = o.transform.as_coeffs();
        n.transform = Affine::new([a, b, c, d, e, f]);
    }
    // Only layers whose shape is their box (a vector's points scale with it).
    let boxed = n.kind.is_frame_like() || matches!(n.kind, NodeKind::Text(_) | NodeKind::Rectangle | NodeKind::Ellipse { .. });
    let derived = |s: Sizing| boxed && ((s == Sizing::Hug && n.layout.is_some()) || (s == Sizing::Fill && flows));
    if derived(n.child_layout.sizing_h) {
        n.width = o.width;
    }
    if derived(n.child_layout.sizing_v) {
        n.height = o.height;
    }
}

/// The layers of instance `inst` a rebuild matches against (every layer below it but the content
/// of slots holding its own), ascending.
fn old_layers(doc: &Document, inst: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![inst];
    while let Some(id) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        for c in &n.children {
            out.push(*c);
            if out.len() > 1_000_000 {
                break;
            }
            if doc.node(*c).is_some_and(|cn| !holds_content(cn)) {
                stack.push(*c);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Insert a node whose parent/children links are already set (used when rebuilding instances).
pub(super) fn insert_linked(doc: &mut Document, n: Node) -> Result<(), DocError> {
    let parent = n.parent.ok_or_else(|| DocError::Invalid("no parent".into()))?;
    let id = n.id;
    let mut n = n;
    let kids = std::mem::take(&mut n.children);
    doc.insert(n, parent, None)?;
    if let Some(m) = doc.node_mut(id) {
        m.children = kids;
    }
    // The parent may already list us (its children were copied with ids): keep the first.
    if let Some(p) = doc.node_mut(parent) {
        let mut seen = BTreeSet::new();
        p.children.retain(|c| seen.insert(*c));
    }
    Ok(())
}
