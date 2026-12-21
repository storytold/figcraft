use super::{
    Affine, BTreeMap, BTreeSet, Document, EngineError, Node, NodeId, Result, Session, Value, bad, boolean, json, num, num_or, ok, req_num,
    req_string, req_targets, roots,
};

pub(super) fn layers_at(s: &mut Session, p: &Value) -> Result<Value> {
    let (x, y) = (req_num("select.layersAt", p, "x")?, req_num("select.layersAt", p, "y")?);
    let doc = s.doc()?;
    let zoom = s.ds()?.view.zoom.max(1e-6);
    let sel = s.selection();
    let result = crate::booleans::result_outline(doc, &sel);
    let image = |paint: &figcraft_color::ImagePaint, n: &Node, lp: figcraft_geom::Point| crate::canvas::image_hit::coverage(doc, paint, n, lp);
    let opts = figcraft_doc::geometry::HitOpts { locked: true, ..Default::default() };
    let layers: Vec<Value> =
        figcraft_doc::geometry::layers_at_opts(doc, s.page()?, figcraft_geom::Point::new(x, y), 2.0 / zoom, Some(&result), opts, Some(&image))
            .into_iter()
            .filter_map(|(id, depth)| {
                doc.node(id).map(
                    |n| json!({"id": id, "name": n.name, "type": n.kind.type_name(), "depth": depth, "locked": crate::tools::locked_in(doc, id)}),
                )
            })
            .collect();
    Ok(json!({"layers": layers}))
}

pub(super) fn select_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let sel = s.selection();
    // Select all siblings of the current selection, else the page's top level.
    let parent = sel.first().and_then(|i| doc.node(*i)).and_then(|n| n.parent).unwrap_or(s.page()?);
    let ids: Vec<NodeId> = doc.get(parent)?.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|n| n.visible && !n.locked)).collect();
    s.set_selection(ids.clone());
    Ok(json!({"selection": ids}))
}

/// What Select all would select, less the selection (hidden and locked layers neither).
pub(super) fn select_inverse(s: &mut Session, _p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let sel = s.selection();
    let parent = sel.first().and_then(|i| doc.node(*i)).and_then(|n| n.parent).unwrap_or(s.page()?);
    let ids: Vec<NodeId> =
        doc.get(parent)?.children.iter().copied().filter(|c| !sel.contains(c) && doc.node(*c).is_some_and(|n| n.visible && !n.locked)).collect();
    s.set_selection(ids.clone());
    Ok(json!({"selection": ids}))
}

/// `select.area`: what a marquee from (x, y) over the box selects; no box asks the app for one.
pub(super) fn select_area(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "select.area";
    let keys = ["x", "y", "width", "height"];
    if keys.iter().all(|k| p.get(*k).is_none()) {
        s.request_ui("selectArea", json!({}));
        return ok();
    }
    let [x, y, w, h] = keys.map(|k| num(p, k));
    let (Some(x), Some(y), Some(w), Some(h)) = (x, y, w, h) else { return Err(bad(cmd, "pass x, y, width and height (numbers)")) };
    if ![x, y, w, h].iter().all(|v| v.is_finite() && v.abs() < 1e9) {
        return Err(bad(cmd, "the box is out of range"));
    }
    let start = figcraft_geom::Point::new(x, y);
    let r = figcraft_geom::Rect::from_points(start, figcraft_geom::Point::new(x + w, y + h));
    let add = boolean(p, "add") == Some(true);
    let base = if add { s.selection() } else { Vec::new() };
    let within = s.marquee_within(start)?;
    let sel = s.marquee_selection(r, within, boolean(p, "deep") == Some(true), &base, add)?;
    s.set_selection(sel.clone());
    Ok(json!({"selection": sel}))
}

pub(super) fn select_children(s: &mut Session, _p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let mut ids = Vec::new();
    for i in s.selection() {
        if let Some(n) = doc.node(i) {
            ids.extend(n.children.iter().copied());
        }
    }
    if ids.is_empty() {
        return Ok(json!({"selection": s.selection()}));
    }
    s.set_selection(ids.clone());
    Ok(json!({"selection": ids}))
}

pub(super) fn select_parent(s: &mut Session, _p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let mut ids: Vec<NodeId> = Vec::new();
    for i in s.selection() {
        if let Some(p) = doc.node(i).and_then(|n| n.parent)
            && !doc.node(p).is_some_and(Node::is_page)
            && !ids.contains(&p)
        {
            ids.push(p);
        }
    }
    if ids.is_empty() {
        return Ok(json!({"selection": s.selection()}));
    }
    s.set_selection(ids.clone());
    Ok(json!({"selection": ids}))
}

pub(super) fn select_sibling(s: &mut Session, dir: i64) -> Result<Value> {
    let doc = s.doc()?;
    let sel = s.selection();
    let Some(cur) = sel.last().copied() else {
        let first = doc.get(s.page()?)?.children.last().copied();
        s.set_selection(first.into_iter().collect());
        return Ok(json!({"selection": s.selection()}));
    };
    // A mind map node's siblings, in the map's order (#2226); every other layer keeps the layer order.
    if let Some(next) = crate::board::mind_sibling(doc, cur, dir) {
        s.set_selection(vec![next]);
        return Ok(json!({"selection": [next]}));
    }
    let parent = doc.get(cur)?.parent.ok_or_else(|| bad("select.next", "no parent"))?;
    let kids = &doc.get(parent)?.children;
    let idx = kids.iter().position(|c| *c == cur).unwrap_or(0) as i64;
    let n = kids.len() as i64;
    // Layers panel order is reversed (top of the list = last child): Tab goes down the list.
    let next = (idx - dir).rem_euclid(n.max(1)) as usize;
    let id = kids.get(next).copied().unwrap_or(cur);
    s.set_selection(vec![id]);
    Ok(json!({"selection": [id]}))
}

/// What `select.matching` selects: the layer at the place of the first of `sel` in every top-level
/// layer beside its own (in its section, its variant set, or loose on `page`). That is the layer of
/// the same name and type under ancestors of the same names, as deep down; top-level names may
/// differ, and among same-named siblings it is the one at the same place in the layer order. A
/// top-level layer matches the top-level layers of its name and type beside it. The canvas
/// previews the same set before the command runs.
pub fn matching_layers(doc: &Document, page: NodeId, sel: &[NodeId]) -> Vec<NodeId> {
    let Some(&first) = sel.first() else { return Vec::new() };
    let is_scope = |n: &Node| n.id == page || matches!(n.kind, figcraft_doc::NodeKind::Section { .. } | figcraft_doc::NodeKind::ComponentSet { .. });
    // The chain from the top-level layer down to `first`, and what holds that top-level layer.
    let mut path = vec![first];
    let scope = loop {
        let Some(p) = path.last().and_then(|i| doc.node(*i)).and_then(|n| n.parent).and_then(|p| doc.node(p)) else { return Vec::new() };
        if is_scope(p) {
            break p;
        }
        path.push(p.id);
    };
    path.reverse();
    let leaf = path.len() - 1;
    let alike = |a: &Node, b: &Node, k: usize| a.name == b.name && if k < leaf { !is_scope(a) } else { a.kind.type_name() == b.kind.type_name() };
    // Rank duplicates in Layers panel order: vertical flows run forward, other parents back to front.
    let alike_in = |parent: NodeId, n: &Node, k: usize| -> Vec<NodeId> {
        let Some(p) = doc.node(parent) else { return Vec::new() };
        let children = p.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|c| alike(c, n, k)));
        if k == 0 || p.layout.as_ref().is_some_and(|layout| layout.mode == figcraft_doc::LayoutMode::Vertical) {
            children.collect()
        } else {
            children.rev().collect()
        }
    };
    let Some(top) = doc.node(path[0]) else { return Vec::new() };
    if leaf == 0 {
        return alike_in(scope.id, top, 0);
    }
    // Each level's rank among its alike siblings; a top-level layer without the place adds nothing.
    let mut steps = Vec::new();
    for (k, w) in path.windows(2).enumerate() {
        let Some(n) = doc.node(w[1]) else { return Vec::new() };
        let Some(rank) = alike_in(w[0], n, k + 1).iter().position(|c| *c == w[1]) else { return Vec::new() };
        steps.push((n, k + 1, rank));
    }
    scope
        .children
        .iter()
        .copied()
        .filter(|t| doc.node(*t).is_some_and(|n| !is_scope(n)))
        .filter_map(|t| steps.iter().try_fold(t, |at, (n, k, rank)| alike_in(at, n, *k).get(*rank).copied()))
        .collect()
}

pub(super) fn select_matching(s: &mut Session, _p: &Value) -> Result<Value> {
    let (sel, page) = (s.selection(), s.page()?);
    let ids = matching_layers(s.doc()?, page, &sel);
    if ids.is_empty() {
        return Ok(json!({"selection": []}));
    }
    s.set_selection(ids.clone());
    Ok(json!({"selection": ids}))
}

/// What `select.matchingVariants` selects: each layer of `sel` inside a variant and its matches in
/// the set's other variants ([`crate::components::variant_counterparts`]).
pub fn variant_matching_layers(doc: &Document, sel: &[NodeId]) -> Vec<NodeId> {
    let mut ids: Vec<NodeId> = Vec::new();
    for i in sel.iter().copied().filter(|i| crate::components::in_variant(doc, *i)) {
        for m in std::iter::once(i).chain(crate::components::variant_counterparts(doc, i)) {
            if !ids.contains(&m) {
                ids.push(m);
            }
        }
    }
    ids
}

/// `select.matchingVariants` (Q in a design file): the selected layers inside variants and their
/// matches in the set's other variants; refused unless the first selected layer is inside a variant.
pub(super) fn select_matching_variants(s: &mut Session, _p: &Value) -> Result<Value> {
    let sel = s.selection();
    let doc = s.doc()?;
    if !sel.first().is_some_and(|i| crate::components::in_variant(doc, *i)) {
        return Err(EngineError::Disabled("select.matchingVariants".into(), "select a layer inside a variant".into()));
    }
    let ids = variant_matching_layers(doc, &sel);
    s.set_selection(ids.clone());
    Ok(json!({"selection": ids}))
}

pub(super) fn select_same(s: &mut Session, same: impl Fn(&Node, &Node) -> bool) -> Result<Value> {
    let doc = s.doc()?;
    let sel = s.selection();
    let Some(first) = sel.first().and_then(|i| doc.node(*i)).cloned() else { return Ok(json!({"selection": []})) };
    let page = s.page()?;
    let ids: Vec<NodeId> = doc.subtree(page).into_iter().filter(|i| *i != page && doc.node(*i).is_some_and(|n| same(&first, n))).collect();
    s.set_selection(ids.clone());
    Ok(json!({"selection": ids}))
}

/// The opacity number keys give: one digit is tens of percent (0 is 100%), two digits typed in
/// quick succession the exact percentage.
pub fn opacity_from_digits(digits: &str) -> Option<f32> {
    let mut n = 0u32;
    let mut count = 0;
    for c in digits.chars() {
        // Input-derived: a number that outgrows `u32` stops the scan (None); it never wraps.
        n = n.checked_mul(10)?.checked_add(c.to_digit(10)?)?;
        count += 1;
    }
    match count {
        1 if n == 0 => Some(1.0),
        1 => Some(n as f32 / 10.0),
        2 => Some(n as f32 / 100.0),
        _ => None,
    }
}

pub(super) fn opacity_keys(s: &mut Session, p: &Value) -> Result<Value> {
    let digits = req_string("object.opacityKeys", p, "digits")?;
    let o = opacity_from_digits(&digits).ok_or_else(|| bad("object.opacityKeys", "`digits` must be one or two digits"))?;
    let ids = req_targets("object.opacityKeys", s, p)?;
    let doc = s.doc_mut()?;
    let before = crate::cmd::styles::bound_before(doc, &ids);
    for i in ids {
        doc.get_mut(i)?.opacity = o;
    }
    crate::cmd::styles::detach_edited(doc, &before);
    Ok(json!({"opacity": o}))
}

pub(super) fn nudge(s: &mut Session, p: &Value) -> Result<Value> {
    let big = boolean(p, "big").unwrap_or(false);
    let k = if big { s.prefs.nudge_big } else { s.prefs.nudge_small };
    let (ux, uy) = (num_or(p, "dx", 0.0), num_or(p, "dy", 0.0));
    let (dx, dy) = (ux * k, uy * k);
    let ids = req_targets("transform.nudge", s, p)?;
    // Edit a copy and keep it only if something moved, so an arrow that can't move anything adds
    // no undo step.
    let mut work = s.doc()?.clone();
    let doc = &mut work;
    // A locked layer (or one in a locked layer) ignores the arrow keys.
    let ids: Vec<NodeId> = roots(doc, &ids).into_iter().filter(|i| !crate::tools::locked_in(doc, *i)).collect();
    let mut changed = false;
    // Only freely moved layers can land on a sticky; a reordered flow child is not a drop.
    let mut moved = Vec::new();
    // Children in an auto layout flow move one place instead (see `al_keys`).
    for i in &ids {
        if crate::al_keys::flowing_parent(doc, *i).is_none() && (dx, dy) != (0.0, 0.0) {
            // The step is along the canvas axes; the layer's transform is in its parent's space.
            let (lx, ly) = match doc.node(*i).and_then(|n| n.parent) {
                Some(par) => {
                    let inv = doc.world_transform(par).inverse();
                    let o = inv * figcraft_geom::Point::new(0.0, 0.0);
                    let q = inv * figcraft_geom::Point::new(dx, dy);
                    let (lx, ly) = (q.x - o.x, q.y - o.y);
                    if lx.is_finite() && ly.is_finite() { (lx, ly) } else { (dx, dy) }
                }
                None => (dx, dy),
            };
            let n = doc.get_mut(*i)?;
            n.transform = Affine::translate((lx, ly)) * n.transform;
            moved.push(*i);
            changed = true;
        }
    }
    for dir in crate::al_keys::Dir::from_units(ux, uy) {
        // Grouped per arrow: a move into a neighbouring frame changes the parent.
        let mut groups: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for i in &ids {
            if let Some(parent) = crate::al_keys::flowing_parent(doc, *i) {
                groups.entry(parent).or_default().push(*i);
            }
        }
        for (parent, block) in groups {
            changed |= crate::al_keys::arrow_move(doc, parent, &block, dir)?;
        }
    }
    if changed {
        // A sticky the arrow stacked stands for its stack, so the next arrow moves the stack, as
        // after a drag.
        let stacked = if crate::board::stack_drops(&mut work, &moved, &ids) {
            Some(crate::board::select_stacks(s.doc()?, &work, &s.selection())).filter(|sel| *sel != s.selection())
        } else {
            None
        };
        s.ds_mut()?.doc = std::sync::Arc::new(work);
        if let Some(sel) = stacked {
            s.set_selection(sel);
        }
    }
    ok()
}

pub(super) fn nudge_size(s: &mut Session, p: &Value) -> Result<Value> {
    let big = boolean(p, "big").unwrap_or(false);
    let k = if big { s.prefs.nudge_big } else { s.prefs.nudge_small };
    let (dw, dh) = (num_or(p, "dw", 0.0) * k, num_or(p, "dh", 0.0) * k);
    let ids = req_targets("transform.nudgeSize", s, p)?;
    let ids = roots(s.doc()?, &ids);
    for i in ids {
        if crate::tools::locked_in(s.doc()?, i) {
            continue;
        }
        let Some((w, h)) = s.doc()?.node(i).map(|n| (n.width, n.height)) else { continue };
        let mut q = serde_json::Map::new();
        q.insert("ids".into(), json!([i]));
        // Only the axis that changes becomes fixed.
        if dw != 0.0 {
            q.insert("width".into(), json!((w + dw).max(0.0)));
        }
        if dh != 0.0 {
            q.insert("height".into(), json!((h + dh).max(0.0)));
        }
        crate::cmd::arrange::resize_cmd(s, &Value::Object(q))?;
    }
    ok()
}

pub(super) fn toggle(s: &mut Session, p: &Value, what: &str) -> Result<Value> {
    let ids = req_targets("object.toggle", s, p)?;
    let doc = s.doc_mut()?;
    let explicit = boolean(p, what);
    // Figma: if any is visible, hide all (and vice versa).
    let value = explicit.unwrap_or_else(|| match what {
        "visible" => !ids.iter().all(|i| doc.node(*i).is_some_and(|n| n.visible)),
        // A child of a locked layer counts as locked: its own flag can't be toggled while the
        // parent is locked.
        _ => !ids.iter().all(|i| crate::tools::locked_in(doc, *i)),
    });
    // Lock/Unlock leaves a child of a locked layer alone, as its padlock does: its own flag must
    // still hold once the parent is unlocked. An explicit `locked` (scripts) sets it anyway.
    let under_lock = |i: NodeId| doc.ancestors(i).into_iter().any(|a| doc.node(a).is_some_and(|n| n.locked));
    let skip: Vec<NodeId> =
        if what == "locked" && explicit.is_none() { ids.iter().copied().filter(|i| under_lock(*i)).collect() } else { Vec::new() };
    for i in ids.iter().filter(|i| !skip.contains(i)) {
        if what == "visible" {
            doc.get(*i)?;
            // A mind map layer a fold hides keeps the wish for when the fold opens.
            crate::board::set_visible(doc, *i, value);
        } else {
            doc.get_mut(*i)?.locked = value;
        }
    }
    Ok(json!({what: value}))
}

/// `object.unlockAll`: unlock every locked layer on the current page, nested ones too.
pub(super) fn unlock_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let locked: Vec<NodeId> = doc.subtree(page).into_iter().filter(|i| doc.node(*i).is_some_and(|n| n.locked)).collect();
    if locked.is_empty() {
        return Err(EngineError::Disabled("object.unlockAll".into(), "no layer on this page is locked".into()));
    }
    for i in &locked {
        doc.get_mut(*i)?.locked = false;
    }
    Ok(json!({"unlocked": locked}))
}

pub(super) fn hide_others(s: &mut Session, _p: &Value) -> Result<Value> {
    let sel = s.selection();
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let keep: BTreeSet<NodeId> = sel
        .iter()
        .flat_map(|i| {
            let mut v = doc.ancestors(*i);
            v.push(*i);
            v
        })
        .collect();
    let tops: Vec<NodeId> = doc.get(page)?.children.clone();
    for t in tops {
        if !keep.contains(&t) {
            doc.get(t)?;
            crate::board::set_visible(doc, t, false);
        }
    }
    ok()
}
