use super::{Arc, BTreeSet, Document, Node, NodeId, board, cmd, components, measure, style_vars};

/// Nodes added or modified since `before`, using `Document::changed_ids` so shared B-tree
/// subtrees are skipped in O(changed) instead of scanning every node in the document.
pub fn changed_nodes(doc: &Document, before: &Document) -> Vec<NodeId> {
    doc.changed_ids(before, usize::MAX).unwrap_or_default().into_iter().filter(|id| doc.contains(*id)).collect()
}

#[cfg(test)]
thread_local! {
    /// Tests: normalising panics, standing for a bug in it (a command's edit is rolled back).
    pub(crate) static PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: panic when [`PANIC`] is set, as a bug in normalising would.
#[cfg(test)]
fn test_panic() {
    if PANIC.with(std::cell::Cell::get) {
        panic!("normalize: test panic");
    }
}

/// Shipped builds: nothing (the test hook compiles away).
#[cfg(not(test))]
fn test_panic() {}

/// Keep derived state consistent after edits: text boxes resize to their content, groups wrap
/// their children, instances follow their main components, auto layout re-flows.
pub fn normalize(doc: &mut Document, before: &Document) {
    test_panic();
    // Only what was touched since the last normalisation (edited, added or removed).
    let mut touched: BTreeSet<NodeId> = doc.take_dirty();
    // A variable or style edit changes no layer directly, but bound and linked layers must follow it.
    if touched.is_empty() && doc.variables == before.variables && doc.styles == before.styles {
        return;
    }
    let revalued = doc.variables != before.variables;
    // Extended collections follow edits of the collections they extend in this file.
    if revalued {
        cmd::variables::sync_extensions(doc);
    }
    let m = measure::TextMeasure;
    let restyled = revalued || doc.styles != before.styles;
    // Layers that only moved join from step 3 on: what sits around them may follow, they don't.
    let moved = if restyled { BTreeSet::new() } else { only_moved_layers(doc, before, &touched) };
    touched.retain(|id| !moved.contains(id));
    // 0. Variable bindings and style links feed node values.
    let scope = binding_scope(doc, before, &touched);
    if restyled {
        style_vars::settle(doc);
    }
    cmd::styles::apply_bindings_to(doc, scope.as_ref());
    style_vars::refresh(doc, Some(before), scope.as_ref());
    if doc.styles != before.styles {
        let changed_styles: Vec<String> = doc.styles.iter().filter(|s| !before.styles.contains(s)).map(|s| s.id.clone()).collect();
        for sid in changed_styles {
            cmd::styles::propagate_style(doc, &sid, before.style(&sid));
        }
    }
    touched.extend(doc.take_dirty());
    // Lists and text chars edited away from their style unlink from it.
    let live_now: Vec<NodeId> = touched.iter().copied().filter(|i| doc.contains(*i)).collect();
    cmd::styles::sync_list_styles(doc, before, &live_now);
    cmd::styles::sync_text_styles(doc, &live_now);
    touched.extend(doc.take_dirty());
    let live = |doc: &Document, t: &BTreeSet<NodeId>| -> Vec<NodeId> { t.iter().copied().filter(|i| doc.contains(*i)).collect() };
    // 0b. Fill and hug only where they can apply (a layer moved out of auto layout, a parent that
    // started to hug or lost auto layout): the rest becomes fixed at its current size.
    for id in live(doc, &touched) {
        figcraft_layout::coherent_sizing(doc, id);
    }
    touched.extend(doc.take_dirty());
    // 1. Text auto-size (a document's layers first follow its source, and a sticky's note takes the
    // size its length calls for).
    crate::markdown_doc::settle(doc, before, &touched);
    touched.extend(doc.take_dirty());
    board::settle_text(doc, before, &touched);
    touched.extend(doc.take_dirty());
    for id in live(doc, &touched) {
        let Some(n) = doc.node(id) else { continue };
        if let Some((w, h)) = figcraft_text::auto_size(n)
            && ((w - n.width).abs() > 1e-6 || (h - n.height).abs() > 1e-6)
        {
            let was = (n.width, n.height);
            figcraft_layout::set_size(doc, id, w, h);
            keep_resize_anchor(doc, before, id, was);
        }
    }
    touched.extend(doc.take_dirty());
    // 2. Instances follow edited main components (and record overrides inside instances).
    let changed = live(doc, &touched);
    components::sync_after_edit(doc, before, &changed, &touched);
    // Rebuilt copies took their mains' values: their bindings resolve in their own modes.
    let synced = doc.take_dirty();
    if !synced.is_empty() {
        cmd::styles::apply_bindings_to(doc, Some(&synced));
        style_vars::refresh(doc, Some(before), Some(&synced));
        touched.extend(synced);
    }
    touched.extend(doc.take_dirty());
    touched.extend(moved);
    // Parents of removed nodes (as they were before) count as touched.
    let removed_parents: Vec<NodeId> =
        touched.iter().filter(|i| !doc.contains(**i)).filter_map(|i| before.node(*i).and_then(|n| n.parent)).filter(|p| doc.contains(*p)).collect();
    // 3. Groups / booleans wrap their children.
    let mut fit: BTreeSet<NodeId> = BTreeSet::new();
    for id in live(doc, &touched).into_iter().chain(removed_parents.iter().copied()) {
        if doc.node(id).is_some_and(|n| n.kind.bounds_follow_children()) {
            fit.insert(id);
        }
        for a in doc.ancestors(id) {
            if doc.node(a).is_some_and(|n| n.kind.bounds_follow_children()) {
                fit.insert(a);
            } else {
                break;
            }
        }
    }
    let mut fit: Vec<NodeId> = fit.into_iter().collect();
    fit.sort_by_key(|id| std::cmp::Reverse(doc.ancestors(*id).len()));
    for id in fit {
        if doc.node(id).is_some_and(|n| n.children.is_empty()) {
            // Empty groups disappear, like the incumbent.
            let _ = doc.remove(id);
        } else {
            let _ = doc.fit_to_children(id);
        }
    }
    touched.extend(doc.take_dirty());
    // Layers stop coming and going here: documents' links to them show whether they still lead.
    crate::markdown_doc::refresh_links(doc, before, &touched, revalued);
    touched.extend(doc.take_dirty());
    // 4. Auto layout for frames where something that sizes or places layers changed.
    let mut frames: BTreeSet<NodeId> = BTreeSet::new();
    let moved = live(doc, &touched).into_iter().filter(|id| affects_layout(before, doc, *id));
    for id in moved.chain(removed_parents) {
        if !doc.contains(id) {
            continue;
        }
        // A frame that only moved (or turned) keeps its contents where they are: its own layout
        // runs again only for a change that can move or resize them. Its parent's still runs.
        let own = (!moved_only(before, doc, id)).then_some(id);
        for c in own.into_iter().chain(doc.ancestors(id)) {
            if doc.node(c).is_some_and(|n| n.layout.is_some()) {
                frames.insert(c);
            }
        }
    }
    let mut frames: Vec<NodeId> = frames.into_iter().collect();
    frames.sort_by_key(|id| std::cmp::Reverse(doc.ancestors(*id).len()));
    // Board shapes fit their text again where the layout changes their width.
    let shape_widths = if frames.is_empty() { Vec::new() } else { board::shape_widths(doc) };
    for f in frames {
        // Layers the layout leaves where they were stay untouched.
        let kept: Vec<(Arc<Node>, bool)> = doc
            .node(f)
            .map(|n| std::iter::once(f).chain(n.children.iter().copied()).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| doc.node_arc(i).map(|a| (a.clone(), doc.dirty().contains(&i))))
            .collect();
        figcraft_layout::layout_frame(doc, f, &m);
        if let Some((frame, _)) = kept.first().filter(|(n, _)| n.id == f) {
            // Sync may have temporarily given a copy its main's size. Measure its
            // actual growth from the last settled instance, including overrides.
            let was = before.node(f).filter(|old| frame.source.is_some() && old.source == frame.source).unwrap_or(frame);
            keep_resize_anchor(doc, before, f, (was.width, was.height));
        }
        for (a, was_dirty) in kept {
            doc.keep_if_unchanged(a, was_dirty);
        }
    }
    board::refit_after_layout(doc, &shape_widths, &m);
    touched.extend(doc.take_dirty());
    // 4b. Table cells are as tall as their rows. Mind maps re-flow from their first nodes; then
    // board connectors follow the layers they join and their labels sit at their middles.
    crate::board_table::settle_cells(doc, &touched, &m);
    board::settle_mind_maps(doc, before, &touched);
    touched.extend(doc.take_dirty());
    // Stickies dropped on one another stack up, and stacks keep their stickies in place.
    board::settle_stacks(doc, before, &touched);
    touched.extend(doc.take_dirty());
    board::settle_routes(doc, before, &touched);
    board::settle_stamps(doc, before, &touched);
    touched.extend(doc.take_dirty());
    // 5. Ready-for-dev layers whose contents changed show "Changed".
    mark_dev_changes(doc, before, &touched);
    doc.take_dirty();
    // 5. Comment pins follow their layers to other pages and stay put when the layers are deleted.
    cmd::comment::follow_anchors(doc, before);
}

#[cfg(test)]
thread_local! {
    /// Tests: every touched layer goes through every step, to compare with the shortcut.
    pub(crate) static NO_MOVE_SHORTCUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The layers of `touched` whose transform is all that changed since `before`, in no component or
/// instance (whose copies and overrides follow moves). With variables and styles unchanged, their
/// bindings (never a position), style links, sizing and text have nothing to follow (`before` is
/// settled), so steps 0 to 2 skip them: a drag moving hundreds of layers re-runs only what sits
/// around them (#1571).
pub(crate) fn only_moved_layers(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) -> BTreeSet<NodeId> {
    #[cfg(test)]
    if NO_MOVE_SHORTCUT.with(std::cell::Cell::get) {
        return BTreeSet::new();
    }
    let mut out = BTreeSet::new();
    for &id in touched {
        let (Some(b), Some(n)) = (before.node_arc(id), doc.node_arc(id)) else { continue };
        if Arc::ptr_eq(b, n) || b.transform == n.transform {
            continue;
        }
        let copied = |n: &Node| matches!(n.kind, figcraft_doc::NodeKind::Component { .. } | figcraft_doc::NodeKind::Instance { .. });
        if std::iter::successors(Some(&**n), |n| n.parent.and_then(|p| doc.node(p))).any(copied) {
            continue;
        }
        // Compared with the old transform put back in place (no copy of the layer).
        let Some(n) = doc.node_mut(id) else { continue };
        let moved = std::mem::replace(&mut n.transform, b.transform);
        let same = *n == **b;
        n.transform = moved;
        if same {
            out.insert(id);
        }
    }
    // `node_mut` marked them touched again: they are in `touched` already.
    doc.take_dirty();
    out
}

/// The point that stays put on each automatically sized axis, as a fraction of its length.
fn resize_anchor(n: &Node) -> (f64, f64) {
    use figcraft_doc::{CrossAlign, LayoutMode, MainAlign, Sizing, TextAlignH, TextAlignV, TextAutoResize};
    if let Some(t) = n.kind.text() {
        let x = match (t.auto_resize, t.align_h) {
            (TextAutoResize::WidthAndHeight, TextAlignH::Right) => 1.0,
            (TextAutoResize::WidthAndHeight, TextAlignH::Center) => 0.5,
            _ => 0.0,
        };
        let y = match (t.auto_resize, t.align_v) {
            (TextAutoResize::WidthAndHeight | TextAutoResize::Height, TextAlignV::Bottom) => 1.0,
            (TextAutoResize::WidthAndHeight | TextAutoResize::Height, TextAlignV::Middle) => 0.5,
            _ => 0.0,
        };
        return (x, y);
    }
    let Some(layout) = n.layout.as_ref() else { return (0.0, 0.0) };
    let main = match layout.main_align {
        MainAlign::Max => 1.0,
        MainAlign::Center => 0.5,
        _ => 0.0,
    };
    let cross = match layout.cross_align {
        CrossAlign::Max => 1.0,
        CrossAlign::Center => 0.5,
        _ => 0.0,
    };
    let (x, y) = if layout.mode == LayoutMode::Vertical { (cross, main) } else { (main, cross) };
    let cl = &n.child_layout;
    (if cl.sizing_h == Sizing::Hug { x } else { 0.0 }, if cl.sizing_v == Sizing::Hug { y } else { 0.0 })
}

/// Apply only the size change due to measuring content. A parent layout places its own
/// children, and a new layer or newly chosen alignment has no previous anchor to preserve.
fn keep_resize_anchor(doc: &mut Document, before: &Document, id: NodeId, (w, h): (f64, f64)) {
    let (Some(n), Some(old)) = (doc.node(id), before.node(id)) else { return };
    if (w, h) == (n.width, n.height)
        || old.parent != n.parent
        || (!n.child_layout.absolute && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some() && p.kind.is_frame_like()))
    {
        return;
    }
    let (x, y) = resize_anchor(n);
    let (old_x, old_y) = resize_anchor(old);
    let dx = if x == old_x { (w - n.width) * x } else { 0.0 };
    let dy = if y == old_y { (h - n.height) * y } else { 0.0 };
    if (dx, dy) != (0.0, 0.0)
        && let Some(n) = doc.node_mut(id)
    {
        // Translate in the layer's axes so a turned caption keeps the same point on the page.
        n.transform *= figcraft_geom::kurbo::Affine::translate((dx, dy));
    }
}

/// Whether layer `id` changed (since `before`) in a way that can move or resize layers in an auto
/// layout frame around it: new, resized, moved, shown or hidden, restructured, other text or
/// layout settings.
fn affects_layout(before: &Document, doc: &Document, id: NodeId) -> bool {
    let (Some(a), Some(b)) = (before.node(id), doc.node(id)) else { return true };
    a.transform != b.transform || reshaped(a, b)
}

/// Whether layer `id` only moved (or turned) since `before`: its transform is all that changed of
/// what [`affects_layout`] looks at, so the layers inside it stay where they are.
fn moved_only(before: &Document, doc: &Document, id: NodeId) -> bool {
    before.node(id).zip(doc.node(id)).is_some_and(|(a, b)| !reshaped(a, b))
}

/// What [`affects_layout`] looks at, but where the layer sits in its parent.
fn reshaped(a: &Node, b: &Node) -> bool {
    a.width != b.width
        || a.height != b.height
        || a.visible != b.visible
        || a.parent != b.parent
        || a.children != b.children
        || a.layout != b.layout
        || a.child_layout != b.child_layout
        || a.stroke != b.stroke
        || a.strokes.len() != b.strokes.len()
        || a.kind != b.kind
}

/// The layers whose variable bindings an edit may have changed: every bound layer when a
/// collection changed; the layers bound to a variable that may read differently (themselves or
/// through a style); and the touched layers and everything below those that moved, are new, chose
/// another variable mode or became an instance of another main (modes are inherited, an
/// instance's from its main too), and the instances of a main that chose another mode.
pub(crate) fn binding_scope(doc: &Document, before: &Document, touched: &BTreeSet<NodeId>) -> Option<BTreeSet<NodeId>> {
    let revalued = if doc.variables == before.variables { BTreeSet::new() } else { revalued_variables(&doc.variables, &before.variables)? };
    let main = |n: &Node| match n.kind {
        figcraft_doc::NodeKind::Instance { component, .. } => Some(component),
        _ => None,
    };
    let mut out = BTreeSet::new();
    for &id in touched {
        let Some(n) = doc.node(id) else { continue };
        let Some(b) = before.node(id) else {
            out.extend(doc.subtree(id));
            continue;
        };
        let modes = b.var_modes != n.var_modes;
        if modes || b.parent != n.parent || main(b) != main(n) {
            out.extend(doc.subtree(id));
        } else {
            out.insert(id);
        }
        if modes && matches!(n.kind, figcraft_doc::NodeKind::Component { .. }) {
            for i in components::instances_of(doc, id) {
                out.extend(doc.subtree(i));
            }
        }
    }
    // Only these, not every bound layer: a colour picker dragged on a variable edits it each
    // frame, and a large file's bound layers took seconds (#3027).
    if !revalued.is_empty() {
        let styles: BTreeSet<&str> = doc.styles.iter().filter(|s| s.bound.values().any(|v| revalued.contains(v))).map(|s| s.id.as_str()).collect();
        // A layer in scope applies all its bindings: a bound size resizes it, and the layers inside
        // it by their constraints, whose own bindings then resolve again.
        const SIZES: &[&str] = &["width", "height", "w", "h", "minWidth", "maxWidth", "minHeight", "maxHeight"];
        let mut resized = BTreeSet::new();
        for n in doc.nodes() {
            if !n.bound_variables().any(|v| revalued.contains(v)) && !style_vars::uses_any(n, &styles) {
                continue;
            }
            out.insert(n.id);
            if n.bound.keys().any(|f| SIZES.contains(&f.as_str())) {
                resized.insert(n.id);
            }
        }
        // Each subtree once: one inside another resized layer is already in it.
        let inside = |id: NodeId| {
            std::iter::successors(doc.node(id).and_then(|n| n.parent), |p| doc.node(*p).and_then(|n| n.parent))
                .take(10_000)
                .any(|a| resized.contains(&a))
        };
        for &id in resized.iter().filter(|i| !inside(**i)) {
            out.extend(
                doc.subtree(id).into_iter().filter(|i| doc.node(*i).is_some_and(|n| !n.bound.is_empty() || n.linked_regions().next().is_some())),
            );
        }
    }
    Some(out)
}

/// The variables that may read differently in `now` than in `was`: those added, removed or
/// changed, and those aliasing, calculating from or extending them. None when a collection
/// changed: its modes decide every value read from it.
pub(crate) fn revalued_variables(now: &figcraft_doc::Variables, was: &figcraft_doc::Variables) -> Option<BTreeSet<String>> {
    if now.collections != was.collections {
        return None;
    }
    // The first of equal ids, as `get_by_id` finds it.
    fn index(vars: &figcraft_doc::Variables) -> std::collections::HashMap<&str, &figcraft_doc::Variable> {
        let mut by_id = std::collections::HashMap::new();
        for v in &vars.variables {
            by_id.entry(v.id.as_str()).or_insert(v);
        }
        by_id
    }
    let (by_now, by_was) = (index(now), index(was));
    let mut out: BTreeSet<String> = by_now.iter().filter(|(id, v)| by_was.get(*id) != Some(*v)).map(|(id, _)| id.to_string()).collect();
    out.extend(by_was.keys().filter(|id| !by_now.contains_key(*id)).map(|id| id.to_string()));
    loop {
        let reads = |v: &figcraft_doc::Variable| {
            v.extends.as_ref().is_some_and(|e| out.contains(e)) || v.values.values().any(|x| x.references().into_iter().any(|r| out.contains(r)))
        };
        let more: Vec<String> = now.variables.iter().filter(|v| !out.contains(&v.id) && reads(v)).map(|v| v.id.clone()).collect();
        if more.is_empty() {
            return Some(out);
        }
        out.extend(more);
    }
}

/// Flag the frames and sections marked ready for dev or completed (before this edit) that contain a
/// layer whose design `touched` changed (added, removed or edited; the handoff status itself and
/// hiding a section's contents don't count). A layer whose status this edit changed starts over
/// from its contents after the edit.
fn mark_dev_changes(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    let status = |d: &Document, id: NodeId| d.node(id).map(|n| n.dev_status).filter(|s| !s.is_none());
    let mut changed: BTreeSet<NodeId> = BTreeSet::new();
    for &id in touched {
        // Marked frames around it first (the cheap test).
        let mut chain = vec![id];
        chain.extend(if doc.contains(id) { doc.ancestors(id) } else { before.ancestors(id) });
        chain.retain(|m| status(before, *m).is_some_and(|s| status(doc, *m) == Some(s)));
        if chain.is_empty() {
            continue;
        }
        let differs = match (before.node(id), doc.node(id)) {
            (Some(a), Some(b)) => !a.same_design(b),
            (None, None) => false,
            _ => true,
        };
        if differs {
            changed.extend(chain);
        }
    }
    for m in changed {
        if doc.node(m).is_some_and(|n| !n.dev_changed) {
            // Its first change since it was marked: keep what it looked like (for Compare changes).
            if let Some(snap) = before.snapshot_subtree(m) {
                doc.dev_snapshots.insert(m, Arc::new(snap));
            }
            if let Some(n) = doc.node_mut(m) {
                n.dev_changed = true;
            }
        }
    }
    // Snapshots last until the change is resolved, the layer is marked again or it's deleted.
    if !doc.dev_snapshots.is_empty() {
        let keep = |d: &Document, id: NodeId| d.node(id).is_some_and(|n| n.has_dev_change());
        let stale: Vec<NodeId> = doc.dev_snapshots.keys().copied().filter(|id| !keep(doc, *id)).collect();
        for id in stale {
            doc.dev_snapshots.remove(&id);
        }
    }
}
