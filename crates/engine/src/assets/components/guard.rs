use figcraft_doc::AutoLayout;

use super::diff::geometry_derived;
use super::rebase::rebase_instance;
use super::variants::instance_issues;
use super::{
    BTreeSet, ContentAlign, CrossAlign, Document, MainAlign, Node, NodeId, NodeKind, SLOT, Sizing, enclosing_instance, inside_instance, is_instance,
    owning_instance, slot_def, slot_edited, structure_locked, variant_set,
};

/// Slot `slot` (inside an instance) takes the instance's own content: the layers it shows (the
/// main's default content until now) stop mirroring the main, and instances among them stand
/// alone, linked to their own mains.
pub(super) fn own_slot_content(doc: &mut Document, slot: NodeId) {
    if let Some(n) = doc.node_mut(slot) {
        n.overrides.insert(SLOT.into());
    }
    for nested in unlink_layers(doc, slot, None) {
        rebase_instance(doc, nested);
    }
}

/// Unlink the layers below `top` that are layers of `owner` (an instance, or `None` for the
/// content of a slot): plain layers forget the main layer they mirrored and their property
/// bindings. The instances among them are returned, to re-link to their own mains (with
/// [`rebase_instance`]) once the caller is done.
pub fn unlink_layers(doc: &mut Document, top: NodeId, owner: Option<NodeId>) -> Vec<NodeId> {
    let picked: Vec<(NodeId, bool)> =
        doc.subtree(top).into_iter().filter(|d| *d != top && enclosing_instance(doc, *d) == owner).map(|d| (d, is_instance(doc, d))).collect();
    let mut nested = Vec::new();
    for (d, instance) in picked {
        let Some(n) = doc.node_mut(d) else { continue };
        n.prop_refs.clear();
        if instance {
            nested.push(d);
        } else {
            n.source = None;
            n.overrides.clear();
        }
    }
    nested
}

/// A new layer copied from inside an instance (pasted, duplicated) to where no instance owns it
/// stops mirroring the main; a copied nested instance is re-linked to its own main (its look kept).
pub(super) fn relink_copy(doc: &mut Document, id: NodeId) {
    let Some(n) = doc.node(id) else { return };
    match &n.kind {
        NodeKind::Instance { component, .. } => {
            let main_ok = doc.node(*component).is_some_and(|m| matches!(m.kind, NodeKind::Component { .. }));
            if main_ok && !inside_instance(doc, id) && (n.source != Some(*component) || !instance_issues(doc, id).is_empty()) {
                rebase_instance(doc, id);
            }
        }
        _ => {
            if (n.source.is_some() || !n.overrides.is_empty())
                && owning_instance(doc, id).is_none()
                && let Some(m) = doc.node_mut(id)
            {
                m.source = None;
                m.overrides.clear();
            }
        }
    }
}

/// Refuse edits that add, remove or reorder layers inside an instance (only its main can), outside
/// its slots.
pub fn check_structure_edit(before: &Document, after: &Document) -> Result<(), String> {
    for &id in after.dirty() {
        let (Some(n), Some(b)) = (after.node(id), before.node(id)) else { continue };
        // Library copies change only through library updates (and are read-only otherwise).
        if n.children == b.children || after.is_remote(id) {
            continue;
        }
        if structure_locked(before, id) && structure_locked(after, id) {
            let name = owning_instance(after, id).and_then(|i| after.node(i)).map(|i| i.name.clone()).unwrap_or_default();
            return Err(format!(
                "layers can't be added, removed or reordered inside the instance \"{name}\": edit its main component, or detach the instance first"
            ));
        }
    }
    Ok(())
}

/// Refuse edits that leave an instance's slot content outside its slot's settings: a layer put in
/// that isn't an instance of a preferred component (or of a variant of a preferred set) when only
/// those are allowed (with none picked, nothing is), more layers than the maximum, or fewer than
/// the minimum. Layers swapped to another component in a slot count as put in. What follows the
/// main (an instance switching mains, copies of the main's default content) isn't checked, nor is
/// a main component's own slot.
pub fn check_slot_edit(before: &Document, after: &Document) -> Result<(), String> {
    // A swap changes only the swapped layer: its parent, the slot, is looked at too.
    let dirty = after.dirty();
    let parents = dirty.iter().filter_map(|id| after.node(*id).and_then(|n| n.parent));
    let mut seen = BTreeSet::new();
    dirty.iter().copied().chain(parents).filter(|id| seen.insert(*id)).find_map(|id| slot_refusal(before, after, id)).map_or(Ok(()), Err)
}

/// Why the edit from `before` to `after` leaves the content of layer `id`, when it is a slot of an
/// instance, outside its slot's settings ([`check_slot_edit`]); `None` when it doesn't.
pub fn slot_refusal(before: &Document, after: &Document, id: NodeId) -> Option<String> {
    if after.is_remote(id) || owning_instance(after, id).is_none() {
        return None;
    }
    let (name, preferred, settings) = slot_def(after, id)?;
    let added = put_in(before, after, id)?;
    if settings.preferred_only {
        let allowed = |c: NodeId| match after.node(c).map(|x| &x.kind) {
            Some(NodeKind::Instance { component, .. }) => {
                preferred.contains(component) || variant_set(after, *component).is_some_and(|s| preferred.contains(&s))
            }
            _ => false,
        };
        if let Some(c) = added.iter().copied().find(|c| !allowed(*c)) {
            let layer = after.node(c).map(|x| x.name.as_str()).unwrap_or_default();
            let names: Vec<&str> = preferred.iter().filter_map(|p| after.node(*p)).map(|p| p.name.as_str()).take(3).collect();
            if names.is_empty() {
                return Some(format!("\"{layer}\" can't go into the slot \"{name}\": it only takes preferred components, and none are picked"));
            }
            let more = if preferred.len() > names.len() { ", …" } else { "" };
            return Some(format!(
                "\"{layer}\" can't go into the slot \"{name}\": it only takes instances of its preferred components ({}{more})",
                names.join(", ")
            ));
        }
    }
    let (count, was) = (after.node(id)?.children.len(), before.node(id)?.children.len());
    let layers = |k: usize| if k == 1 { "1 layer".to_string() } else { format!("{k} layers") };
    match (settings.min_items.map(|m| m as usize), settings.max_items.map(|m| m as usize)) {
        (_, Some(max)) if count > max && count > was && !added.is_empty() => Some(format!("the slot \"{name}\" holds at most {}", layers(max))),
        (Some(min), _) if count < min && count < was && taken_out(before, after, id) => {
            Some(format!("the slot \"{name}\" needs at least {}", layers(min)))
        }
        _ => None,
    }
}

/// The layers an edit put into slot `id` of an instance itself: new children and children swapped
/// to another component, not the copies of the main's layers that came with a change of the main.
/// `None` when the slot mirrors another main slot now (its instance switched mains).
pub(super) fn put_in(before: &Document, after: &Document, id: NodeId) -> Option<Vec<NodeId>> {
    let (n, b) = (after.node(id)?, before.node(id)?);
    if n.source != b.source {
        return None;
    }
    let main_changed = main_slot_changed(before, after, id);
    let component = |d: &Document, c: NodeId| match d.node(c).map(|x| &x.kind) {
        Some(NodeKind::Instance { component, .. }) => Some(*component),
        _ => None,
    };
    let source = |c: NodeId| after.node(c).and_then(|x| x.source);
    Some(
        n.children
            .iter()
            .copied()
            .filter(|&c| {
                if b.children.contains(&c) {
                    // Swapped here, not following a swap of the main layer it mirrors.
                    let follows = source(c).is_some_and(|s| component(before, s) != component(after, s));
                    return component(before, c) != component(after, c) && !follows;
                }
                // A new copy of a layer of the main's slot, made as the instance follows its main
                // (a layer moved in, even from the main's slot, isn't new).
                let mirror = main_changed
                    && !before.contains(c)
                    && source(c).and_then(|s| after.node(s).or_else(|| before.node(s))).and_then(|s| s.parent) == n.source;
                !mirror
            })
            .collect(),
    )
}

/// Whether an edit took layers out of instance slot `id` itself, rather than the slot, still
/// showing its main's default content, dropping its copies of layers its main's slot lost. A layer
/// moved elsewhere (into the main's slot too) was taken out, as was a copy deleted while what it
/// mirrors stays in the main's slot with no other copy of it in the slot.
fn taken_out(before: &Document, after: &Document, id: NodeId) -> bool {
    let (Some(n), Some(b)) = (after.node(id), before.node(id)) else { return false };
    if slot_edited(before, id) {
        return true;
    }
    let main = n.source.and_then(|s| after.node(s)).map(|m| m.children.as_slice()).unwrap_or_default();
    let source = |d: &Document, c: NodeId| d.node(c).and_then(|x| x.source);
    b.children.iter().filter(|c| !n.children.contains(c)).any(|&c| {
        after.contains(c) || source(before, c).is_none_or(|s| main.contains(&s) && !n.children.iter().any(|&k| source(after, k) == Some(s)))
    })
}

/// Whether the main slot instance slot `id` mirrors gained, lost or reordered layers in an edit.
fn main_slot_changed(before: &Document, after: &Document, id: NodeId) -> bool {
    let children = |d: &Document, s: NodeId| d.node(s).map(|x| x.children.clone());
    after.node(id).and_then(|n| n.source).is_some_and(|s| children(before, s) != children(after, s))
}

/// Refuse edits an instance doesn't take as overrides ([`refused_override`]); the edit is rolled
/// back.
pub fn check_override_edit(before: &Document, after: &Document) -> Result<(), String> {
    match after.dirty().iter().find_map(|id| refused_override(before, after, *id)) {
        Some(what) => Err(format!("{what} comes from the main component in an instance: edit the main component, or detach the instance")),
        None => Ok(()),
    }
}

/// What about layer `id` an edit from `before` to `after` changed that only its main can: the
/// auto layout of an instance or a layer in one but its padding, gap and alignment, or the
/// position (rotation too), constraints or place in auto layout (absolute, grid cell) of a layer
/// inside an instance (its size and resizing are overrides). `None` when the edit is fine, also
/// when the main changed the same way in this edit (a library update). A grid's fixed tracks may
/// grow with the instance.
pub fn refused_override(before: &Document, after: &Document, id: NodeId) -> Option<&'static str> {
    let (n, b) = (after.node(id)?, before.node(id)?);
    if after.is_remote(id) || n.source != b.source || owning_instance(before, id).is_none() || owning_instance(after, id).is_none() {
        return None;
    }
    let (mb, ma) = (before.node(n.source?)?, after.node(n.source?)?);
    let mode = |x: &Node| x.layout.as_ref().map(|l| l.mode);
    // Auto layout settings other than the overridable ones.
    let settings = |x: &Node| {
        x.layout.clone().map(|mut l| {
            (l.gap, l.cross_gap, l.padding, l.main_align, l.cross_align) = (0.0, 0.0, [0.0; 4], MainAlign::Min, CrossAlign::Min);
            l.content_align = ContentAlign::Auto;
            l
        })
    };
    // Child layout settings other than the resizing ones.
    let placing = |x: &Node| {
        let mut c = x.child_layout.clone();
        (c.sizing_h, c.sizing_v, c.min_w, c.max_w, c.min_h, c.max_h) = (Sizing::Fixed, Sizing::Fixed, None, None, None, None);
        c
    };
    if mode(n) != mode(b) && mode(ma) == mode(mb) {
        return Some("The auto layout direction");
    }
    let grown = crate::cmd::styles::scale_of(after, id) / crate::cmd::styles::scale_of(before, id);
    let unscaled = settings(n).map(|l| with_tracks_before(l, b, grown));
    if unscaled != settings(b) && settings(ma) == settings(mb) {
        return Some("This auto layout setting");
    }
    if !inside_instance(after, id) || !inside_instance(before, id) {
        return None;
    }
    if n.transform != b.transform && ma.transform == mb.transform && !geometry_derived(after, before, id, "position") {
        return Some("A layer's position");
    }
    if n.constraints != b.constraints && ma.constraints == mb.constraints {
        return Some("A layer's constraints");
    }
    if placing(n) != placing(b) && placing(ma) == placing(mb) {
        return Some("A layer's place in auto layout");
    }
    None
}

/// `layout` with the fixed tracks that only grew by `grown` since layer `was` back at their size there.
fn with_tracks_before(mut layout: AutoLayout, was: &Node, grown: f64) -> AutoLayout {
    let Some(old) = was.layout.as_ref().filter(|_| grown != 1.0) else { return layout };
    let columns = layout.column_tracks.iter_mut().zip(&old.column_tracks);
    for (track, old) in columns.chain(layout.row_tracks.iter_mut().zip(&old.row_tracks)) {
        if track.sizing == Sizing::Fixed && (track.value - old.value * grown).abs() <= 1e-9 * track.value.abs() {
            track.value = old.value;
        }
    }
    layout
}
