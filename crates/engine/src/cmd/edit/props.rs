use super::{
    BTreeMap, Effect, EngineError, Map, Node, NodeId, NodeKind, Result, Session, Value, bad, blend, boolean, color, fraction_of, get, json, num, ok,
    opt_index, paint_of, parse, req_id, req_index, req_string, req_targets, roots, string, targets, z_sorted,
};

pub(super) fn batch_rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "object.batchRename";
    let ids = req_targets(cmd, s, p)?;
    let find = string(p, "find");
    let replace = string(p, "replace").unwrap_or_default();
    let pattern = string(p, "name");
    let rename =
        crate::rename::BatchRename::new(find.as_deref(), boolean(p, "regex").unwrap_or(false), &replace, pattern.as_deref(), num(p, "start"))
            .map_err(|e| bad(cmd, e))?;
    let doc = s.doc_mut()?;
    let names = rename.plan(doc, &ids);
    for (i, name) in &names {
        let n = doc.get_mut(*i)?;
        n.name = name.clone();
        super::rename_content::mark_named(n);
    }
    Ok(json!({"names": names.iter().map(|(i, n)| json!({"id": i, "name": n})).collect::<Vec<_>>()}))
}

/// Char index of the first case-insensitive occurrence of `needle` in `hay` at or after `from`.
/// Works on char indices (what `replace_range` takes), so lowercasing never shifts offsets.
fn find_ci(hay: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    (from..hay.len())
        .find(|&i| hay.get(i..i + needle.len()).is_some_and(|w| w.iter().zip(needle).all(|(a, b)| a == b || a.to_lowercase().eq(b.to_lowercase()))))
}

/// The layer types `edit.findReplace {type}` filters by.
const FIND_TYPES: &[&str] = &["text", "frame", "group", "section", "component", "instance", "image", "shape", "vector"];

/// Whether `n` is a layer of the find type `t`: components include component sets, an image is any
/// layer with an image fill, shapes are rectangles, ellipses, polygons, stars and lines, and vectors
/// include boolean groups.
fn is_find_type(n: &Node, t: &str) -> bool {
    match t {
        "text" => matches!(n.kind, NodeKind::Text(_)),
        "frame" => matches!(n.kind, NodeKind::Frame),
        "group" => matches!(n.kind, NodeKind::Group),
        "section" => matches!(n.kind, NodeKind::Section { .. }),
        "component" => matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }),
        "instance" => matches!(n.kind, NodeKind::Instance { .. }),
        "image" => n.fills.iter().any(|f| matches!(f.kind, figcraft_color::PaintKind::Image(_))),
        "shape" => {
            matches!(n.kind, NodeKind::Rectangle | NodeKind::Ellipse { .. } | NodeKind::Polygon { .. } | NodeKind::Star { .. } | NodeKind::Line)
        }
        "vector" => matches!(n.kind, NodeKind::Vector { .. } | NodeKind::BooleanOp { .. }),
        _ => false,
    }
}

/// The first match in `hay` with a little context on each side, on one line, for a results list,
/// and the char index where the match starts in it.
fn match_excerpt(hay: &[char], at: usize, len: usize) -> (String, usize) {
    let start = at.saturating_sub(16);
    let end = (at + len + 32).min(hay.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(hay.get(start..end).unwrap_or_default().iter().map(|c| if c.is_whitespace() { ' ' } else { *c }));
    if end < hay.len() {
        out.push('…');
    }
    (out, at - start + usize::from(start > 0))
}

pub(super) fn find_replace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.findReplace";
    let find = req_string(cmd, p, "find")?;
    if find.is_empty() {
        return Err(bad(cmd, "`find` is empty"));
    }
    // Line breaks stored as the editor stores them (CRLF, CR, U+2028 and U+2029 become LF).
    let replace = string(p, "replace").map(|r| crate::cmd::props::normalize_line_endings(&r));
    let names = boolean(p, "layerNames").unwrap_or(false);
    // `parse` refuses a `type` or `scope` that is not a string, so a malformed filter never widens the search.
    let kind = parse::<String>(cmd, p, "type")?.filter(|t| !t.is_empty() && t != "all");
    if let Some(t) = &kind
        && !FIND_TYPES.contains(&t.as_str())
    {
        return Err(bad(cmd, format!("unknown `type` {t:?}: one of {}", FIND_TYPES.join(", "))));
    }
    let pages = match parse::<String>(cmd, p, "scope")?.as_deref() {
        None | Some("page") => vec![s.page()?],
        Some("all") => s.doc()?.pages.clone(),
        Some(o) => return Err(bad(cmd, format!("unknown `scope` {o:?}: page or all"))),
    };
    let doc = s.doc()?;
    let needle: Vec<char> = find.chars().collect();
    let r_chars: Vec<char> = replace.as_deref().map(|r| r.chars().collect()).unwrap_or_default();
    // Every match first (layer, its text when it is a text layer, whether its name matched), so a
    // bad `picked` id refuses the command before anything changes.
    let mut found = Vec::new();
    let mut results = Vec::new();
    for (page, i) in pages.into_iter().flat_map(|page| doc.subtree(page).into_iter().map(move |i| (page, i))) {
        let page_name = doc.node(page).map(|n| n.name.as_str()).unwrap_or_default();
        let Some(n) = doc.node(i) else { continue };
        if kind.as_deref().is_some_and(|t| !is_find_type(n, t)) {
            continue;
        }
        let text: Option<Vec<char>> = match &n.kind {
            NodeKind::Text(t) => Some(t.characters.chars().collect()),
            _ => None,
        };
        let name: Vec<char> = n.name.chars().collect();
        let text_at = text.as_deref().and_then(|c| find_ci(c, &needle, 0));
        let name_at = if names { find_ci(&name, &needle, 0) } else { None };
        if (text_at.is_none() && name_at.is_none()) || n.is_page() {
            continue;
        }
        let (field, (excerpt, at)) = match (text_at, &text) {
            (Some(at), Some(c)) => ("text", match_excerpt(c, at, needle.len())),
            _ => ("name", match_excerpt(&name, name_at.unwrap_or_default(), needle.len())),
        };
        results.push(json!({"id": i, "name": n.name, "page": page, "pageName": page_name, "field": field, "text": excerpt, "at": at}));
        found.push((i, text, name_at.is_some()));
    }
    let hits: Vec<NodeId> = found.iter().map(|(i, ..)| *i).collect();
    let picked: Option<Vec<NodeId>> = match get(p, "picked") {
        None | Some(Value::Null) => None,
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "`picked` is a list of result ids"))?),
    };
    if let Some(unknown) = picked.iter().flatten().find(|i| !hits.contains(i)) {
        return Err(bad(cmd, format!("{unknown} is not a result of this search")));
    }
    found.retain(|(i, ..)| picked.as_ref().is_none_or(|ids| ids.contains(i)));
    // Only a replacement takes the document for writing: a search alone is no undo step.
    if let Some(r) = replace.as_ref().filter(|_| !found.is_empty()) {
        let doc = s.doc_mut()?;
        for (i, text, name_hit) in found {
            let n = doc.get_mut(i)?;
            if name_hit {
                let chars: Vec<char> = n.name.chars().collect();
                let mut out = String::new();
                let mut at = 0;
                while let Some(pos) = find_ci(&chars, &needle, at) {
                    out.extend(chars.get(at..pos).unwrap_or_default());
                    out.push_str(r);
                    at = pos + needle.len();
                }
                out.extend(chars.get(at..).unwrap_or_default());
                n.name = out;
            }
            if let (NodeKind::Text(t), Some(mut chars)) = (&mut n.kind, text) {
                // Replace occurrence by occurrence so styles shift correctly. The search resumes
                // after each inserted replacement, so a replacement that matches `find` (in any
                // case) neither loops forever nor stops the other occurrences.
                let mut cursor = 0;
                for _ in 0..10_000 {
                    let Some(start) = find_ci(&chars, &needle, cursor) else { break };
                    t.replace_range(start, start + needle.len(), r);
                    chars.splice(start..start + needle.len(), r_chars.iter().copied());
                    cursor = start + r_chars.len();
                }
            }
        }
    }
    if boolean(p, "select").unwrap_or(true) {
        s.set_selection(picked.clone().unwrap_or_else(|| hits.clone()));
    }
    Ok(json!({"matches": hits, "results": results}))
}

/// Keys only some layer types take, the test for those layers, and why the others skip them.
type TypedKeys<'a> = (&'a [&'a str], &'a dyn Fn(&Node) -> bool, &'a str);

pub(super) fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets("node.set", s, p)?;
    let props = match get(p, "props") {
        Some(Value::Object(m)) => m.clone(),
        _ => {
            // Allow flat params: {"id": 3, "fill": "#f00"}.
            let mut m = p.as_object().cloned().unwrap_or_default();
            m.remove("id");
            m.remove("ids");
            m
        }
    };
    if props.is_empty() {
        return Err(bad("node.set", "no properties given"));
    }
    for (k, v) in &props {
        crate::cmd::props::variable_prop("node.set", k, v)?;
    }
    // A new rotation for the selection turns it about its moved rotation origin: each layer's
    // point under the origin stays put.
    let ds = s.ds()?;
    let pivot = ds.moved_origin().filter(|_| {
        (props.contains_key("rotation") || props.contains_key("absoluteRotation"))
            && !props.contains_key("x")
            && !props.contains_key("y")
            && ds.selection == ids
    });
    let pinned: Vec<(NodeId, figcraft_geom::Point)> = match pivot {
        Some(o) => roots(&ds.doc, &ids)
            .into_iter()
            .map(|i| (i, ds.doc.world_transform(i)))
            .filter(|(_, w)| w.determinant().abs() > 1e-12)
            .map(|(i, w)| (i, w.inverse() * o))
            .collect(),
        None => Vec::new(),
    };
    let mut warnings = Vec::new();
    // Type-specific keys go to the layers that take them and are skipped, with a warning, on the
    // others: auto layout keys to frame-like layers, `path` to vectors. With none among the targets
    // that take them, the first refuses them (`props::layout_mut`, `props::apply`).
    let doc = &s.ds()?.doc;
    let layout_keys: Vec<&str> = props.keys().map(String::as_str).filter(|k| crate::cmd::props::LAYOUT_KEYS.contains(k)).collect();
    let path_keys: Vec<&str> = props.keys().map(String::as_str).filter(|k| *k == "path").collect();
    let frame_like = |n: &Node| n.kind.is_frame_like();
    let vector = |n: &Node| matches!(n.kind, NodeKind::Vector { .. });
    let typed: [TypedKeys; 2] = [
        (&layout_keys, &frame_like, "only frames, components and instances have auto layout"),
        (&path_keys, &vector, "only vector layers have a path"),
    ];
    let mut skipped: BTreeMap<NodeId, Map<String, Value>> = BTreeMap::new();
    for (keys, takes, why) in typed {
        let takes = |i: &NodeId| doc.node(*i).is_some_and(takes);
        if keys.is_empty() || !ids.iter().any(takes) {
            continue;
        }
        let others: Vec<NodeId> = ids.iter().copied().filter(|i| !takes(i)).collect();
        if others.is_empty() {
            continue;
        }
        for i in &others {
            skipped.entry(*i).or_insert_with(|| props.clone()).retain(|k, _| !keys.contains(&k.as_str()));
        }
        let names: Vec<String> =
            others.iter().take(10).filter_map(|i| doc.node(*i)).map(|n| format!("{} “{}” ({})", n.id, n.name, n.kind.type_name())).collect();
        let more = if others.len() > names.len() { format!(" and {} more", others.len() - names.len()) } else { String::new() };
        warnings.push(format!(
            "{} skipped on {}{more}: {why}",
            keys.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", "),
            names.join(", ")
        ));
    }
    let hugging = crate::cmd::props::hugging_parents(&s.ds()?.doc, &ids, &props);
    let filling = crate::cmd::props::filling_children(&s.ds()?.doc, &ids, &props);
    let targets = ids.clone();
    let doc = s.doc_mut()?;
    let before = crate::cmd::styles::bound_before(doc, &ids);
    let mut ids = ids;
    // When the edit gives every frame its own size, its parent still places it, but only
    // its own resize should scale its descendants.
    let size_frames = ids.len() > 1
        && props.len() == 2
        && (props.contains_key("width") || props.contains_key("w"))
        && (props.contains_key("height") || props.contains_key("h"))
        && ids.iter().all(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Frame)));
    let mut explicit = if size_frames { ids.iter().map(|&id| (id, None)).collect() } else { Default::default() };
    if size_frames || props.contains_key("absoluteRotation") {
        // Constraint positions and page angles depend on the parents.
        ids.sort_by_cached_key(|i| doc.ancestors(*i).len());
    }
    for i in ids {
        crate::cmd::props::apply_except("node.set", doc, i, skipped.get(&i).unwrap_or(&props), &mut explicit)?;
        if let Some(Some(position)) = explicit.remove(&i) {
            position.apply(doc, i);
        }
    }
    crate::cmd::styles::detach_edited(doc, &before);
    if let Some(o) = pivot {
        for (i, q) in pinned {
            let d = o - doc.world_transform(i) * q;
            if d.hypot().is_finite() {
                crate::cmd::arrange::move_world(doc, i, d.x, d.y)?;
            }
        }
    }
    // A child that filled a hugging parent along its flow turned the parent Fixed: say so.
    // A frame set to Hug turns the children that filled it along its flow Fixed. That is the
    // coherence pass `normalize` runs once the command returns; run it here for those frames
    // (idempotent) so the notice sees the demotion.
    if !filling.is_empty() {
        let doc = s.doc_mut()?;
        for f in &targets {
            figcraft_layout::coherent_sizing(doc, *f);
        }
    }
    // The canvas shows the notice; a script reads the same side effects in `warnings` (#2178).
    let doc = &s.ds()?.doc;
    // The fonts the layers are now set in, first (a `fontWeight` names a style, #3447).
    warnings.splice(0..0, font_warnings(doc, &targets, &props));
    let parents = crate::cmd::props::turned_fixed(doc, &hugging);
    let children = crate::cmd::props::turned_fixed(doc, &filling);
    for ((n, horizontal), (was, why)) in parents
        .iter()
        .map(|f| (f, ("Hug", "a layer in it now fills it")))
        .chain(children.iter().map(|f| (f, ("Fill", "the frame it is in now hugs it"))))
    {
        let key = if *horizontal { "sizingH" } else { "sizingV" };
        warnings.push(format!("{} “{}” ({}): `{key}` {was} → Fixed, because {why}", n.id, n.name, n.kind.type_name()));
    }
    warnings.extend(clipped_variants(doc, &targets));
    if props.contains_key("effects") {
        // Shader code that can't be drawn is kept, as `effect.set` keeps it: say why it draws nothing.
        warnings.extend(targets.iter().filter_map(|i| doc.node(*i)).flat_map(Node::shader_problems));
    }
    let notice = crate::cmd::props::fixed_notice(&[parents, children].concat());
    if let Some(notice) = notice {
        s.message = Some(notice);
    }
    if warnings.is_empty() { ok() } else { Ok(json!({"ok": true, "warnings": warnings})) }
}

/// Variants among `ids` that reach past their component set while it clips them and has no auto
/// layout to grow with them: the set keeps its size, as it does on the canvas, so the cut-off part
/// is hidden (#2182).
fn clipped_variants(doc: &figcraft_doc::Document, ids: &[NodeId]) -> Vec<String> {
    ids.iter()
        .filter_map(|i| {
            let n = doc.node(*i)?;
            let set = doc.node(n.parent?).filter(|p| matches!(p.kind, NodeKind::ComponentSet { .. }) && p.clip && p.layout.is_none())?;
            // The variant's box in the set's space, as `fit_set` measures it.
            let b = figcraft_geom::transform_rect_bbox(n.transform, n.local_rect());
            let outside = b.x0 < -0.01 || b.y0 < -0.01 || b.x1 > set.width + 0.01 || b.y1 > set.height + 0.01;
            outside.then(|| {
                format!(
                    "{} “{}” reaches past its component set {} “{}”, which clips it: the part outside is hidden (`layout.add` on the set makes it grow with its variants)",
                    n.id, n.name, set.id, set.name
                )
            })
        })
        .collect()
}

/// Once `props` are applied to `ids`: a family that isn't installed draws in a fallback font, so
/// when the call set `fontFamily`, `fontStyle` or `fontWeight`, say so once per missing family the
/// layers' text is now set in, where to get it, and which of its styles the fallback can't keep
/// ([`crate::fonts::missing_warning`]). Then the `fontStyle` warnings.
pub(crate) fn font_warnings(doc: &figcraft_doc::Document, ids: &[NodeId], props: &serde_json::Map<String, Value>) -> Vec<String> {
    let mut families: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if ["fontFamily", "fontStyle", "fontWeight"].iter().any(|k| props.contains_key(*k)) {
        for t in ids.iter().filter_map(|i| doc.node(*i)).filter_map(|n| n.kind.text()) {
            for (_, _, st) in t.spans() {
                let styles = families.entry(st.font_family.trim().to_string()).or_default();
                if !styles.contains(&st.font_style) {
                    styles.push(st.font_style.clone());
                }
            }
        }
    }
    let missing = families.iter().filter_map(|(family, styles)| crate::fonts::missing_warning(family, styles));
    missing.chain(font_style_warnings(doc, ids, props)).collect()
}

/// A `fontStyle` draws in the family's face nearest to it, as a text layer resolves it. When that
/// face has another weight or slant than the name asks for ("Black" on a family whose heaviest is
/// Bold), say which face it is. Families that aren't installed, and names that match a style or a
/// named instance (spelled any way: "SemiBold", "Semi Bold"), say nothing.
fn font_style_warnings(doc: &figcraft_doc::Document, ids: &[NodeId], props: &serde_json::Map<String, Value>) -> Vec<String> {
    let Some(style) = props.get("fontStyle").and_then(Value::as_str) else { return Vec::new() };
    let mut families: Vec<String> = match props.get("fontFamily").and_then(Value::as_str) {
        Some(f) => vec![f.to_string()],
        None => ids
            .iter()
            .filter_map(|i| doc.node(*i))
            .filter_map(|n| n.kind.text())
            .flat_map(|t| t.spans().into_iter().map(|(_, _, st)| st.font_family.clone()).collect::<Vec<_>>())
            .collect(),
    };
    families.sort();
    families.dedup();
    let norm = |s: &str| s.to_lowercase().replace([' ', '-', '_'], "");
    families
        .into_iter()
        .filter_map(|family| {
            let styles = figcraft_text::family_styles(&family);
            if styles.is_empty() || styles.iter().any(|x| norm(x) == norm(style)) {
                return None;
            }
            let face = figcraft_text::find_face(&family, style).filter(|f| f.family.eq_ignore_ascii_case(&family))?;
            if face.draws_style(style) {
                return None;
            }
            Some(format!("{family} has no `{style}` style: it draws in {}, the nearest (it has: {})", face.style, styles.join(", ")))
        })
        .collect()
}

/// `stroke.widthProfile`: a preset or points (through `node.set`'s `widthProfile`, so instances
/// record the override).
pub(super) fn width_profile(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "stroke.widthProfile";
    let v = get(p, "preset").or_else(|| get(p, "points")).cloned().unwrap_or(Value::Null);
    let ids = req_targets(cmd, s, p)?;
    let props = serde_json::Map::from_iter([("widthProfile".to_string(), v)]);
    let doc = s.doc_mut()?;
    for i in ids {
        crate::cmd::props::apply(cmd, doc, i, &props)?;
    }
    ok()
}

pub(super) fn stroke_brush(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "stroke.brush";
    let v = if get(p, "preset").is_none_or(Value::is_null) { Value::Null } else { p.clone() };
    let brush = crate::cmd::props::brush_of(&v).ok_or_else(|| bad(cmd, crate::cmd::props::BRUSH_HELP))?;
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc_mut()?;
    for i in ids {
        let n = doc.get_mut(i)?;
        if brush.is_some() && n.strokes.is_empty() {
            n.strokes.push(figcraft_color::Paint::solid(figcraft_color::Color::BLACK));
        }
        n.stroke.brush = brush.clone();
    }
    ok()
}

pub(super) fn reparent(s: &mut Session, p: &Value, cmd: &str, keep_order: bool) -> Result<Value> {
    let ids = req_targets(cmd, s, p)?;
    let parent = req_id(cmd, p, "parent")?;
    let index = opt_index(cmd, p, "index")?;
    let before = s.ds()?.doc.clone();
    let doc = s.doc_mut()?;
    if doc.node(parent).is_some_and(|n| n.markdown.is_some()) {
        return Err(bad(cmd, crate::markdown_doc::NO_LAYERS_IN));
    }
    let roots = roots(doc, &ids);
    let ids = if keep_order { roots } else { z_sorted(doc, &roots) };
    // `index` is where the first moved layer ends up among the parent's children (bottom first),
    // counted after the move, the way `node.reorder` counts it. The layers land together, keeping
    // their order, under the sibling that stays put and ends up just after them (none: on top).
    let above = index.and_then(|at| doc.get(parent).ok()?.children.iter().filter(|c| !ids.contains(c)).nth(at).copied());
    let was: Vec<(NodeId, Option<NodeId>)> = ids.iter().map(|i| (*i, doc.node(*i).and_then(|n| n.parent))).collect();
    for i in &ids {
        // Counted with the layer still in place, as `reparent` expects.
        let at = above.and_then(|a| doc.node(parent)?.children.iter().position(|c| *c == a));
        doc.reparent(*i, parent, at)?;
    }
    crate::library::count_slot_entries(doc, &before, &ids);
    // Into a component set: the layers become variants of it.
    let wrapped = crate::cmd::component::adopt_into_sets(doc, &was)?;
    if wrapped.is_empty() {
        return ok();
    }
    s.select_instead(&wrapped);
    Ok(
        json!({"ok": true, "variants": wrapped.iter().map(|(layer, component)| json!({"layer": layer.0, "component": component.0})).collect::<Vec<_>>()}),
    )
}

/// The regions of a vector whose own fill stacks a fill command edits instead of the layer's: the
/// `regions` named (with one target, a vector; indices into its network's regions), else the
/// regions selected in vector edit mode in each target that has some, when every target is an
/// edited layer (several layers edited at once each have their own, #1875). None: the layers'.
pub(crate) fn fill_regions(s: &Session, cmd: &str, p: &Value, ids: &[NodeId]) -> Result<Option<crate::vectoredit::RegionSets>> {
    let doc = s.doc()?;
    let region_count = |id: NodeId| match doc.node(id).map(|n| &n.kind) {
        Some(NodeKind::Vector { network }) => Some(network.regions.len()),
        _ => None,
    };
    if let Some(list) = get(p, "regions") {
        let [id] = ids else { return Err(bad(cmd, "`regions` goes with one vector layer")) };
        let Some(count) = region_count(*id) else { return Err(bad(cmd, "`regions` goes with a vector layer")) };
        let mut regions = list
            .as_array()
            .ok_or_else(|| bad(cmd, "regions: [index, ...]"))?
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .filter(|i| *i < count)
                    .ok_or_else(|| bad(cmd, format!("regions: indices below {count}")))
            })
            .collect::<Result<Vec<usize>>>()?;
        // A region named twice is edited once.
        regions.sort_unstable();
        regions.dedup();
        if regions.is_empty() {
            return Err(bad(cmd, "regions: at least one"));
        }
        return Ok(Some(vec![(*id, regions)]));
    }
    Ok(crate::vectoredit::selected_regions(s, ids))
}

/// Runs `f` on the own fill stack of each of `regions` of vector `id` (a region without one
/// starts from the layer's fills, which stay as they are). A region that inherits the layer's
/// fills keeps inheriting when `f` leaves the stack as it was, so later edits of the layer's
/// fills still reach it; a region's own stack is only replaced once `f` succeeds. A stack `f`
/// changes leaves its shared style and its variables.
pub(crate) fn edit_region_fills(
    doc: &mut figcraft_doc::Document,
    id: NodeId,
    regions: &[usize],
    mut f: impl FnMut(&mut Vec<figcraft_color::Paint>) -> Result<()>,
) -> Result<()> {
    let inherited = doc.get(id)?.fills.clone();
    let NodeKind::Vector { network } = &mut doc.get_mut(id)?.kind else { return Err(bad("fill", "not a vector layer")) };
    for &r in regions {
        let Some(region) = network.regions.get_mut(r) else { continue };
        let mut list = region.fills.clone().unwrap_or_else(|| inherited.clone());
        f(&mut list)?;
        if region.fills.is_some() || list != inherited {
            // Paints edited by hand follow their style and variables no more, as a layer's don't.
            if region.fills.as_ref() != Some(&list) {
                region.fills = Some(list);
                crate::cmd::styles::unbind_region(region, |_| true);
                region.fill_style = None;
            } else {
                region.fills = Some(list);
            }
        }
    }
    Ok(())
}

pub(super) fn paint_list(s: &mut Session, p: &Value, fills: bool, add: bool) -> Result<Value> {
    let cmd = if fills { "fill" } else { "stroke" };
    let ids = req_targets(cmd, s, p)?;
    let index = if add || get(p, "index").is_none() { None } else { Some(req_index(cmd, p, "index")?) };
    // `replace`: the new paint takes the place of every paint (a mixed selection's + in the panel).
    let replace = add && boolean(p, "replace").unwrap_or(false);
    if let Some(sets) = fill_regions(s, cmd, p, &ids)?.filter(|_| fills) {
        let paint = match get(p, "paint").or_else(|| get(p, "color")) {
            Some(v) => Some(paint_of(v).ok_or_else(|| bad(cmd, "invalid paint"))?),
            None => None,
        };
        for (id, regions) in sets {
            edit_region_fills(s.doc_mut()?, id, &regions, |list| {
                if add {
                    if replace {
                        list.clear();
                    }
                    list.push(paint.clone().unwrap_or_else(|| figcraft_color::Paint::solid(figcraft_color::Color::DEFAULT_SHAPE)));
                } else {
                    let idx = index.unwrap_or(list.len().saturating_sub(1));
                    if idx < list.len() {
                        let _ = list.remove(idx);
                    }
                }
                Ok(())
            })?;
        }
        return ok();
    }
    let doc = s.doc_mut()?;
    // A replacing default is the first layer's, so every layer shares the one paint.
    let first_frame = ids.first().and_then(|i| doc.node(*i)).is_some_and(|n| n.kind.is_frame_like());
    for i in ids {
        let n = doc.get_mut(i)?;
        // A removal that names no paint among the rows shown changes nothing, the characters' own
        // fills included; characters coloured differently show no rows at all ("Click + to
        // replace mixed content").
        if !add {
            let shown = if fills { crate::cmd::lists::character_fills(n).map_or(0, |f| f.len()) } else { n.strokes.len() };
            if index.unwrap_or(shown.saturating_sub(1)) >= shown {
                continue;
            }
        }
        if fills {
            crate::cmd::lists::take_character_fills(n);
        }
        let kind = if fills { crate::cmd::lists::BoundList::Fills } else { crate::cmd::lists::BoundList::Strokes };
        if replace {
            // The replaced paints' bindings go with them.
            crate::cmd::lists::remap_list_bindings(n, kind, |_| None);
        }
        let frameish = if replace { first_frame } else { n.kind.is_frame_like() };
        let list = if fills { &mut n.fills } else { &mut n.strokes };
        if add {
            let paint = match get(p, "paint").or_else(|| get(p, "color")) {
                Some(v) => paint_of(v).ok_or_else(|| bad(cmd, "invalid paint"))?,
                None if fills && frameish => figcraft_color::Paint::solid(figcraft_color::Color::WHITE),
                None if fills => figcraft_color::Paint::solid(figcraft_color::Color::DEFAULT_SHAPE),
                None => figcraft_color::Paint::solid(figcraft_color::Color::BLACK),
            };
            if replace {
                list.clear();
            }
            list.push(paint);
        } else {
            let idx = index.unwrap_or(list.len().saturating_sub(1));
            // The paint's colour binding goes with it; later paints' move down one.
            crate::cmd::lists::remove_item(n, kind, idx);
        }
    }
    ok()
}

pub(super) fn paint_set(s: &mut Session, p: &Value, fills: bool) -> Result<Value> {
    paint_set_in(s, p, fills, true)
}

/// A shared gradient starts in the selection's unit square. Each layer stores ordinary
/// local handles, so moving a layer later takes its part of the gradient with it.
fn gradient_span(doc: &figcraft_doc::Document, ids: &[NodeId]) -> Result<figcraft_geom::Affine> {
    use figcraft_geom::Affine;
    let invalid = || bad("fill.set", "spanGradient needs at least two layers on one page with non-empty combined bounds");
    let Some(&first) = ids.first() else { return Err(invalid()) };
    let page = doc.page_of(first).ok_or_else(invalid)?;
    if ids.iter().all(|id| *id == first) || ids.iter().any(|id| *id == page || doc.page_of(*id) != Some(page)) {
        return Err(invalid());
    }
    let bounds = doc.bounds_of(ids).filter(|r| r.is_finite() && r.width() > 0.0 && r.height() > 0.0).ok_or_else(invalid)?;
    Ok(Affine::translate(bounds.origin().to_vec2()) * Affine::scale_non_uniform(bounds.width(), bounds.height()))
}

/// [`paint_set`]; `to_regions`: whether the regions selected (or named) on a vector take the
/// edit in their own fills (#1875), as for `fill.set`; `fill.pattern` always sets the layer's.
fn paint_set_in(s: &mut Session, p: &Value, fills: bool, to_regions: bool) -> Result<Value> {
    let cmd = if fills { "fill.set" } else { "stroke.set" };
    let ids = req_targets(cmd, s, p)?;
    let idx = opt_index(cmd, p, "index")?;
    let new_paint = match get(p, "paint") {
        Some(v) => Some(paint_of(v).ok_or_else(|| bad(cmd, "invalid paint"))?),
        None => None,
    };
    let col = color(p, "color");
    let span = if parse::<bool>(cmd, p, "spanGradient")?.unwrap_or(false) {
        if col.is_some() || !matches!(new_paint.as_ref().map(|p| &p.kind), Some(figcraft_color::PaintKind::Gradient(_))) {
            return Err(bad(cmd, "spanGradient needs a gradient paint without a color override"));
        }
        Some(gradient_span(s.doc()?, &ids)?)
    } else {
        None
    };
    // The edit of one paint slot, the same for a layer's list and a region's.
    let edit_slot = |slot: &mut figcraft_color::Paint| {
        if let Some(np) = &new_paint {
            *slot = np.clone();
        }
        if let Some(c) = col {
            slot.kind = figcraft_color::PaintKind::Solid { color: c.with_alpha(1.0) };
            if c.a < 1.0 {
                slot.opacity = c.a;
                slot.color_alpha = c.a;
            }
        }
        if let Some(o) = get(p, "opacity").and_then(fraction_of) {
            slot.opacity = o.clamp(0.0, 1.0) as f32;
            slot.color_alpha = 1.0;
        }
        if let Some(v) = boolean(p, "visible") {
            slot.visible = v;
        }
        if let Some(v) = boolean(p, "showInExport") {
            slot.show_in_export = v;
        }
        if let Some(b) = blend(p, "blend") {
            slot.blend = b;
        }
    };
    if let Some(sets) = fill_regions(s, cmd, p, &ids)?.filter(|_| fills && to_regions) {
        if span.is_some() {
            return Err(bad(cmd, "spanGradient applies to whole layers, not vector regions"));
        }
        let image_dims = s.doc().ok().and_then(|d| match &new_paint {
            Some(figcraft_color::Paint { kind: figcraft_color::PaintKind::Image(img), .. })
                if img.scale_mode == figcraft_color::ImageScaleMode::Crop =>
            {
                d.images.get(&img.image).map(|data| (f64::from(data.width), f64::from(data.height)))
            }
            _ => None,
        });
        // Several regions (in one layer or several) each keep their own crop of the same image.
        let many = sets.iter().map(|(_, regions)| regions.len()).sum::<usize>() > 1;
        for (id, regions) in sets {
            let (nw, nh) = s.doc().ok().and_then(|d| d.node(id)).map_or((100.0, 100.0), |n| (n.width, n.height));
            edit_region_fills(s.doc_mut()?, id, &regions, |list| {
                if list.is_empty() {
                    list.push(figcraft_color::Paint::solid(figcraft_color::Color::DEFAULT_SHAPE));
                }
                let at = idx.unwrap_or(list.len().saturating_sub(1));
                let Some(slot) = list.get_mut(at) else { return Err(bad(cmd, format!("no paint at index {at}"))) };
                let old = slot.clone();
                edit_slot(slot);
                if let Some((iw, ih)) = image_dims
                    && let figcraft_color::PaintKind::Image(img) = &mut slot.kind
                    && img.scale_mode == figcraft_color::ImageScaleMode::Crop
                {
                    match &old.kind {
                        figcraft_color::PaintKind::Image(old_img) if old_img.image == img.image => {
                            if old_img.rotation != img.rotation {
                                img.crop = None;
                                img.crop = Some(img.placement_crop(iw, ih, nw, nh));
                            } else if img.crop.is_none() {
                                img.crop = Some(old_img.placement_crop(iw, ih, nw, nh));
                            } else if many && old_img.scale_mode == figcraft_color::ImageScaleMode::Crop {
                                img.crop = old_img.crop;
                            }
                        }
                        _ => {
                            if img.crop.is_none() {
                                img.crop = Some(img.placement_crop(iw, ih, nw, nh));
                            }
                        }
                    }
                }
                Ok(())
            })?;
        }
        return ok();
    }
    let image_dims = s.doc().ok().and_then(|d| match &new_paint {
        Some(figcraft_color::Paint { kind: figcraft_color::PaintKind::Image(img), .. }) if img.scale_mode == figcraft_color::ImageScaleMode::Crop => {
            d.images.get(&img.image).map(|data| (f64::from(data.width), f64::from(data.height)))
        }
        _ => None,
    });
    let doc = s.doc_mut()?;
    for i in &ids {
        let local = span.map(|frame| doc.world_transform(*i).inverse() * frame);
        let n = doc.get_mut(*i)?;
        if fills {
            crate::cmd::lists::take_character_fills(n);
        }
        let list = if fills { &mut n.fills } else { &mut n.strokes };
        let at = idx.unwrap_or(list.len().saturating_sub(1));
        if list.is_empty() {
            list.push(figcraft_color::Paint::solid(if fills { figcraft_color::Color::DEFAULT_SHAPE } else { figcraft_color::Color::BLACK }));
        }
        let Some(slot) = list.get_mut(at) else { return Err(bad(cmd, format!("no paint at index {at}"))) };
        let old = slot.clone();
        edit_slot(slot);
        if let (Some(local), figcraft_color::PaintKind::Gradient(g)) = (local, &mut slot.kind) {
            use figcraft_render::paint::paint_side;
            for handle in [&mut g.from, &mut g.to, &mut g.width] {
                let p = local * figcraft_geom::Point::from(*handle);
                *handle = (p.x / paint_side(n.width), p.y / paint_side(n.height));
                if !handle.0.is_finite() || !handle.1.is_finite() {
                    return Err(bad(cmd, "cannot span a gradient across a singular layer transform"));
                }
            }
        }
        if let Some((iw, ih)) = image_dims
            && let figcraft_color::PaintKind::Image(img) = &mut slot.kind
            && img.scale_mode == figcraft_color::ImageScaleMode::Crop
        {
            match &old.kind {
                figcraft_color::PaintKind::Image(old_img) if old_img.image == img.image => {
                    if old_img.rotation != img.rotation {
                        img.crop = None;
                        img.crop = Some(img.placement_crop(iw, ih, n.width, n.height));
                    } else if img.crop.is_none() {
                        img.crop = Some(old_img.placement_crop(iw, ih, n.width, n.height));
                    } else if ids.len() > 1 && old_img.scale_mode == figcraft_color::ImageScaleMode::Crop {
                        img.crop = old_img.crop;
                    }
                }
                _ => {
                    if img.crop.is_none() {
                        img.crop = Some(img.placement_crop(iw, ih, n.width, n.height));
                    }
                }
            }
        }
        crate::cmd::lists::rebind_edited_paint(n, fills, at, &old);
        if fills {
            n.styles.fill = None;
        } else {
            n.styles.stroke = None;
        }
    }
    ok()
}

/// Copy paint `index` (the top one by default) of the first target into the clipboard. A stroke
/// takes its node-wide settings (weight, alignment, sides, caps, joins, dashes) along.
pub(super) fn paint_copy(s: &mut Session, p: &Value, fills: bool) -> Result<Value> {
    let cmd = if fills { "fill.copy" } else { "stroke.copy" };
    let ids = targets(s, p);
    let id = ids.first().copied().ok_or_else(|| bad(cmd, "select a layer"))?;
    let at = opt_index(cmd, p, "index")?;
    let (mut paint, stroke) = {
        let doc = s.doc()?;
        let n = doc.get(id)?;
        // Regions selected in vector edit mode (in any of the edited layers): their own fills, as
        // the Fill section lists them (#1875); a text's fills are what its characters show (#1856).
        let regions = if fills { crate::vectoredit::selected_regions_fills(s, &ids) } else { None };
        let list: Vec<figcraft_color::Paint> = match regions {
            Some(Some(list)) => list,
            Some(None) => return Err(bad(cmd, "the selected regions' fills differ")),
            None if fills => crate::cmd::lists::character_fills(n).unwrap_or_default(),
            None => n.strokes.clone(),
        };
        let at = at.unwrap_or(list.len().saturating_sub(1));
        let paint = list.get(at).cloned().ok_or_else(|| bad(cmd, format!("no {} at index {at}", if fills { "fill" } else { "stroke" })))?;
        (paint, (!fills).then(|| n.stroke.clone()))
    };
    // An image paint names its data by key: take the data along, so a paste into another file has
    // it too. A pattern names a layer in this file, so the file is recorded with the copy.
    let mut images = std::collections::BTreeMap::new();
    if let figcraft_color::PaintKind::Image(img) = &mut paint.kind {
        let doc = s.doc()?;
        if let Some(data) = doc.images.get(&img.image) {
            images.insert(img.image.clone(), data.materialize().ok_or_else(|| bad(cmd, "copied image data is unavailable"))?);
        }
        if let Some(r) = &img.rendition {
            if let Some(data) = doc.images.get(&r.image).and_then(|d| d.materialize()) {
                images.insert(r.image.clone(), data);
            } else {
                img.rendition = None;
            }
        }
    }
    s.clipboard.paint_images = images;
    s.clipboard.paint_source_doc = s.ds()?.uid;
    s.clipboard.paint = Some((fills, paint.clone()));
    s.clipboard.stroke = stroke;
    serde_json::to_value(&paint).map_err(|e| bad(cmd, e.to_string()))
}

/// Paste the copied paint onto the targets: replacing paint `index` there, or adding one. A
/// stroke's copied settings go onto each target too.
pub(super) fn paint_paste(s: &mut Session, p: &Value, fills: bool) -> Result<Value> {
    let cmd = if fills { "fill.paste" } else { "stroke.paste" };
    let Some((copied_fills, mut paint)) = s.clipboard.paint.clone() else {
        return Err(EngineError::Disabled(cmd.into(), "no copied fill or stroke".into()));
    };
    if copied_fills != fills {
        let what = if fills { "stroke" } else { "fill" };
        return Err(EngineError::Disabled(cmd.into(), format!("the copied paint is a {what}")));
    }
    let ids = req_targets(cmd, s, p)?;
    // A copied pattern pointing at a target or a layer inside it would make the layer pattern
    // itself; `fill.pattern` refuses the same, and the renderer would drop the pattern. Its node id
    // only names something in the file it was copied from, where it may be an unrelated layer.
    if let figcraft_color::PaintKind::Pattern(pt) = &paint.kind {
        if s.ds()?.uid != s.clipboard.paint_source_doc {
            return Err(bad(cmd, "a pattern can't be pasted into another file"));
        }
        let doc = s.doc()?;
        if ids.iter().any(|t| doc.is_ancestor(*t, NodeId(pt.source))) {
            return Err(bad(cmd, "a layer can't be filled with itself or a layer inside it"));
        }
    }
    // An image paint names its data by key; a copy from another file brings the data with it.
    if let figcraft_color::PaintKind::Image(img) = &mut paint.kind {
        let mut place = |copied: String| -> Result<String> {
            if let Some(d) = s.clipboard.paint_images.get(&copied).cloned() {
                let Some(raw) = d.bytes() else {
                    return Err(bad(cmd, "copied image data is unavailable"));
                };
                let d = figcraft_doc::ImageData::new(raw.clone(), d.width, d.height);
                let doc = s.doc_mut()?;
                // The destination may already use that key for different data (other layers keep
                // that image): the pasted paint takes the copied data's content hash instead. That key
                // can be taken too — images are usually keyed by their hash, so the copied key often
                // is that hash — and then a numbered variant of it. Image keys become archive member
                // names, which keep only letters and digits, so the number is appended plainly.
                let base = if doc.images.get(&copied).is_some_and(|existing| existing != &d) { figcraft_format::image_hash(&raw) } else { copied };
                let mut key = base.clone();
                let mut n = 0u32;
                while doc.images.get(&key).is_some_and(|existing| existing != &d) {
                    n = n.saturating_add(1);
                    if n > 999 {
                        return Err(bad(cmd, "no free image key for the copied image"));
                    }
                    key = format!("{base}{n}");
                }
                doc.images.entry(key.clone()).or_insert(d);
                return Ok(key);
            }
            Ok(copied)
        };
        let previous = img.image.clone();
        img.image = place(previous.clone())?;
        if let Some(r) = &mut img.rendition {
            if r.original == previous {
                r.original = img.image.clone();
            }
            r.image = place(r.image.clone())?;
        }
    }
    let mut q = json!({"ids": ids, "paint": serde_json::to_value(paint).map_err(|e| bad(cmd, e.to_string()))?});
    if let Some(regions) = get(p, "regions") {
        q["regions"] = regions.clone();
    }
    let out = match opt_index(cmd, p, "index")? {
        Some(at) => {
            q["index"] = json!(at);
            paint_set(s, &q, fills)?
        }
        None => paint_list(s, &q, fills, true)?,
    };
    if let Some(stroke) = s.clipboard.stroke.clone().filter(|_| !fills) {
        for id in ids {
            s.doc_mut()?.get_mut(id)?.stroke = stroke.clone();
        }
    }
    Ok(out)
}

pub(super) fn pattern_fill(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "fill.pattern";
    let src = req_id(CMD, p, "source")?;
    let doc = s.doc()?;
    if doc.node(src).is_none_or(|n| n.is_page()) {
        return Err(bad(CMD, "`source` must be a layer"));
    }
    if req_targets(CMD, s, p)?.iter().any(|t| doc.is_ancestor(*t, src)) {
        return Err(bad(CMD, "a layer can't be filled with itself or a layer inside it"));
    }
    let mut pt = figcraft_color::PatternPaint::new(src.0);
    pt.tile = parse(CMD, p, "tile")?.unwrap_or_default();
    pt.align = parse(CMD, p, "align")?.unwrap_or_default();
    pt.spacing = parse(CMD, p, "spacing")?.unwrap_or_default();
    let (lo, hi) = figcraft_color::PatternPaint::SCALE_RANGE;
    pt.scale = num(p, "scale").filter(|v| v.is_finite()).unwrap_or(1.0).clamp(lo, hi);
    let mut q = if p.is_object() { p.clone() } else { json!({}) };
    q["paint"] =
        serde_json::to_value(figcraft_color::Paint { kind: figcraft_color::PaintKind::Pattern(pt), ..figcraft_color::Paint::pattern(src.0) })
            .map_err(|e| bad(CMD, e.to_string()))?;
    paint_set_in(s, &q, true, false)
}

pub(super) fn effect_add(s: &mut Session, p: &Value) -> Result<Value> {
    let e: Effect = match crate::cmd::props::effect_from("effect.add", p, "effect")? {
        Some(e) => e,
        None => {
            let ty = string(p, "type").unwrap_or_else(|| "dropShadow".into());
            Effect::of_type(&ty).ok_or_else(|| bad("effect.add", format!("unknown effect type `{ty}`")))?
        }
    };
    for i in req_targets("effect.add", s, p)? {
        s.doc_mut()?.get_mut(i)?.effects.push(e.clone());
    }
    effect_result(&e)
}

/// The reply to placing effect `e`: `ok`, with a warning when it is a code shader whose code
/// can't be drawn (it is kept, and draws nothing), saying what is wrong and where.
pub(super) fn effect_result(e: &Effect) -> Result<Value> {
    match e.code_problem() {
        Some(warning) => Ok(json!({"ok": true, "warnings": [warning]})),
        None => ok(),
    }
}

/// Copy effect `index` (the top one by default) of the first target into the clipboard.
pub(super) fn effect_copy(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "effect.copy";
    let id = targets(s, p).first().copied().ok_or_else(|| bad(CMD, "select a layer"))?;
    let at = opt_index(CMD, p, "index")?;
    let e = {
        let doc = s.doc()?;
        let list = &doc.get(id)?.effects;
        let at = at.unwrap_or(list.len().saturating_sub(1));
        list.get(at).cloned().ok_or_else(|| bad(CMD, format!("no effect at index {at}")))?
    };
    s.clipboard.effect = Some(e.clone());
    serde_json::to_value(&e).map_err(|err| bad(CMD, err.to_string()))
}

/// Paste the copied effect onto the targets: replacing effect `index` there, or adding one.
pub(super) fn effect_paste(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "effect.paste";
    let Some(e) = s.clipboard.effect.clone() else {
        return Err(EngineError::Disabled(CMD.into(), "no copied effect".into()));
    };
    let at = opt_index(CMD, p, "index")?;
    for id in req_targets(CMD, s, p)? {
        let n = s.doc_mut()?.get_mut(id)?;
        match at {
            Some(i) => {
                if let Some(slot) = n.effects.get_mut(i) {
                    *slot = e.clone();
                }
            }
            None => n.effects.push(e.clone()),
        }
    }
    ok()
}
