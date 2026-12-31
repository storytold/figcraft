use super::{
    BTreeMap, BTreeSet, Document, EngineError, Node, NodeId, NodeKind, Result, Session, Value, bad, create, id_of, inside_instance, json,
    owning_instance, req_targets, roots, set_name_from, string, targets, variant_name, variant_options, variant_props, variant_set, z_sorted,
};

/// Wrap components in a new component set (named after the first) placed around them.
pub(super) fn wrap_in_set(cmd: &str, doc: &mut Document, ids: &[NodeId]) -> Result<NodeId> {
    let top = *ids.last().ok_or_else(|| bad(cmd, "nothing selected"))?;
    let parent = doc.get(top)?.parent.ok_or_else(|| bad(cmd, "page"))?;
    if inside_instance(doc, top) || owning_instance(doc, parent).is_some() {
        return Err(EngineError::Disabled(cmd.into(), INSIDE_INSTANCE.into()));
    }
    let bounds = doc.bounds_of(ids).unwrap_or_default();
    let pw = doc.world_transform(parent);
    let local = figcraft_geom::transform_rect_bbox(pw.inverse(), bounds.inflate(20.0, 20.0));
    let base = ids.first().and_then(|i| doc.node(*i)).and_then(|n| set_name_from(&n.name)).unwrap_or_else(|| doc.next_name("Component"));
    let set = doc.alloc_id();
    let mut n = Node::new(set, NodeKind::ComponentSet { description: String::new() }, base, local.width(), local.height());
    n.transform = figcraft_geom::Affine::translate((local.x0, local.y0));
    n.fills.clear();
    doc.insert(n, parent, doc.index_in_parent(top).map(|i| i + 1))?;
    for i in ids {
        doc.reparent(*i, set, None)?;
    }
    Ok(set)
}

const INSIDE_INSTANCE: &str = "components inside an instance can't become variants";

/// Why `ids` (distinct) can't become the variants of a new component set, or `None` when they
/// can: anything but main components, components that are variants already (combining them would
/// put a set in a set), library copies, components inside an instance, and a component inside
/// another one of `ids`.
fn combine_refusal(doc: &Document, ids: &[NodeId]) -> Option<&'static str> {
    if !ids.iter().all(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))) {
        Some("select components only")
    } else if ids.iter().any(|i| variant_set(doc, *i).is_some()) {
        Some("components that are variants already can't be combined again")
    } else if ids.iter().any(|i| doc.is_remote(*i)) {
        Some(crate::library::READ_ONLY)
    } else if ids.iter().any(|i| inside_instance(doc, *i)) {
        Some(INSIDE_INSTANCE)
    } else if roots(doc, ids).len() != ids.len() {
        Some("a component can't be combined with one inside it")
    } else {
        None
    }
}

/// Whether "Combine as variants" is on offer for `ids` (menus and the Design panel): two or more
/// main components that [`combine_refusal`] lets through.
pub fn can_combine_variants(doc: &Document, ids: &[NodeId]) -> bool {
    ids.len() >= 2 && combine_refusal(doc, ids).is_none() && ids.iter().collect::<BTreeSet<_>>().len() == ids.len()
}

/// Whether "Add variant" is on offer for `id`: a component set with variants, a variant, or a main
/// component not in a set yet (it becomes one); never a library copy or inside an instance.
pub fn can_add_variant(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.node(id) else { return false };
    let local = !doc.is_remote(id) && !inside_instance(doc, id);
    match n.kind {
        NodeKind::ComponentSet { .. } => {
            local && n.children.iter().any(|c| doc.node(*c).is_some_and(|c| matches!(c.kind, NodeKind::Component { .. })))
        }
        NodeKind::Component { .. } => local,
        _ => false,
    }
}

/// "Property 1", "Property 2", … without the names in `taken`.
fn free_props(taken: &BTreeSet<String>) -> impl Iterator<Item = String> + '_ {
    (1..).map(|k| format!("Property {k}")).filter(|p| !taken.contains(p))
}

/// Split two or more slash-named components ("Chip/Small/Quiet", "Chip/Large/Bold") into the set
/// name their first segment shares ("Chip", or `None` when they don't share one) and each one's
/// variant name from the segments after it ("Property 1=Small, Property 2=Quiet"), its property
/// names skipping those in `taken`. `None` unless every name has a `/` and none holds `=`, or when
/// the names have different numbers of values or a value would hold `,`.
fn slash_variants(names: &[String], taken: &BTreeSet<String>) -> Option<(Option<String>, Vec<String>)> {
    if names.len() < 2 || names.iter().any(|n| !n.contains('/') || n.contains('=')) {
        return None;
    }
    let parts: Vec<Vec<&str>> = names.iter().map(|n| n.split('/').map(str::trim).collect()).collect();
    let lead = parts.first()?.first().copied()?;
    let shared = parts.iter().all(|p| p.first() == Some(&lead));
    let values: Vec<&[&str]> = parts.iter().map(|p| if shared { p.get(1..).unwrap_or_default() } else { p.as_slice() }).collect();
    let axes = values.first()?.len();
    // Uneven segment counts would leave a variant without a value some property needs.
    if axes == 0 || values.iter().any(|v| v.len() != axes) || values.iter().flat_map(|v| v.iter()).any(|v| v.contains(',')) {
        return None;
    }
    let props: Vec<String> = free_props(taken).take(axes).collect();
    let variants = values.iter().map(|v| props.iter().zip(v.iter()).map(|(p, v)| format!("{p}={v}")).collect::<Vec<_>>().join(", ")).collect();
    Some(((shared && !lead.is_empty()).then(|| lead.to_string()), variants))
}

/// Wrap `ids` (z-sorted main components) in a new component set, each with the component
/// properties any of them has. Slash-named components become the variants of a set named after
/// their shared first segment ([`slash_variants`]); otherwise names not already in prop=value
/// form get "Default" or "VariantN" under the first free numbered property. Returns the set.
fn make_variant_set(cmd: &str, doc: &mut Document, ids: &[NodeId]) -> Result<NodeId> {
    let names: Vec<String> = ids.iter().map(|i| doc.node(*i).map(|n| n.name.clone()).unwrap_or_default()).collect();
    // Component properties the variants will share: a variant property can't take their names.
    let mut taken: BTreeSet<String> = ids
        .iter()
        .filter_map(|i| match doc.node(*i).map(|n| &n.kind) {
            Some(NodeKind::Component { props, .. }) => Some(props.keys().cloned()),
            _ => None,
        })
        .flatten()
        .collect();
    let slashed = slash_variants(&names, &taken);
    let set = wrap_in_set(cmd, doc, ids)?;
    if let Some((set_name, variants)) = slashed {
        let set_name = set_name.unwrap_or_else(|| doc.next_name("Component"));
        doc.get_mut(set)?.name = set_name;
        for (i, name) in ids.iter().zip(variants) {
            doc.get_mut(*i)?.name = name;
        }
    } else {
        taken.extend(names.iter().flat_map(|name| variant_props(name).into_keys()));
        let prop = free_props(&taken).next().unwrap_or_default();
        for (k, i) in ids.iter().enumerate() {
            let node = doc.get_mut(*i)?;
            if !node.name.contains('=') {
                node.name = format!("{prop}={}", if k == 0 { "Default".to_string() } else { format!("Variant{}", k + 1) });
            }
        }
    }
    super::props::share_props(doc, ids)?;
    Ok(set)
}

pub(super) fn combine(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.combineVariants";
    let mut seen = BTreeSet::new();
    let ids: Vec<NodeId> = req_targets(cmd, s, p)?.into_iter().filter(|i| seen.insert(*i)).collect();
    let doc = s.doc_mut()?;
    if let Some(why) = combine_refusal(doc, &ids) {
        return Err(EngineError::Disabled(cmd.into(), why.into()));
    }
    let ids = z_sorted(doc, &ids);
    let set = make_variant_set(cmd, doc, &ids)?;
    s.set_selection(vec![set]);
    Ok(json!({"id": set}))
}

/// Why `ids` (distinct) can't each become a component of a new set (`component.createSet`), or
/// `None` when they can: layers inside an instance, library copies, instances, components and
/// component sets, and a layer inside another one of `ids`.
fn create_set_refusal(doc: &Document, ids: &[NodeId]) -> Option<&'static str> {
    if ids.iter().any(|i| inside_instance(doc, *i)) {
        Some("layers inside an instance can't become components")
    } else if ids.iter().any(|i| doc.is_remote(*i)) {
        Some(crate::library::READ_ONLY)
    } else if ids.iter().any(|i| {
        doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. } | NodeKind::Component { .. } | NodeKind::ComponentSet { .. }))
    }) {
        Some("select layers that aren't components, component sets or instances")
    } else if roots(doc, ids).len() != ids.len() {
        Some("a layer can't be in a set with one inside it")
    } else {
        None
    }
}

/// Whether "Create component set" is on offer for `ids`: at least one layer that
/// [`create_set_refusal`] lets through.
pub fn can_create_set(doc: &Document, ids: &[NodeId]) -> bool {
    let distinct: Vec<NodeId> = ids.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
    !distinct.is_empty() && distinct.iter().all(|i| doc.contains(*i)) && create_set_refusal(doc, &distinct).is_none()
}

/// `component.createSet`: each target becomes a component (as `component.createMultiple` makes
/// them) and all are wrapped in place in a component set, 20 px around, named as Figma names them:
/// variants "Property 1=<layer name>" in left-to-right order (a name holding `=` is kept); layers
/// that all share a name give a set of that name with "Property 1=Default" variants; otherwise the
/// set is "Component N".
pub(super) fn create_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.createSet";
    let mut seen = BTreeSet::new();
    let ids: Vec<NodeId> = req_targets(cmd, s, p)?.into_iter().filter(|i| seen.insert(*i)).collect();
    let doc = s.doc()?;
    if let Some(why) = create_set_refusal(doc, &ids) {
        return Err(EngineError::Disabled(cmd.into(), why.into()));
    }
    let mut made = Vec::new();
    for i in roots(doc, &ids) {
        let r = create(s, &json!({"ids": [i]}))?;
        made.push(id_of(&r["id"]).ok_or_else(|| bad(cmd, "component creation failed"))?);
    }
    let doc = s.doc_mut()?;
    // Left to right by world x, ties by y: the variants' order, and the values' order.
    let mut by_x: Vec<(NodeId, f64, f64)> = made.iter().map(|i| doc.world_bounds(*i).map_or((*i, 0.0, 0.0), |b| (*i, b.x0, b.y0))).collect();
    by_x.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
    let names: Vec<String> = by_x.iter().map(|(i, ..)| doc.node(*i).map(|n| n.name.clone()).unwrap_or_default()).collect();
    let same = names.windows(2).all(|w| w.first() == w.get(1)) && names.first().is_some_and(|n| !n.is_empty() && !n.contains('='));
    let set_name = match names.first() {
        Some(n) if same => n.clone(),
        _ => doc.next_name("Component"),
    };
    for ((i, ..), name) in by_x.iter().zip(&names) {
        let node = doc.get_mut(*i)?;
        if same {
            node.name = "Property 1=Default".into();
        } else if !name.contains('=') {
            node.name = format!("Property 1={name}");
        }
    }
    let ordered = z_sorted(doc, &made);
    let set = wrap_in_set(cmd, doc, &ordered)?;
    doc.get_mut(set)?.name = set_name;
    s.set_selection(vec![set]);
    Ok(json!({"id": set}))
}

/// Grow a component set so it wraps its variants with 20 px of padding (right and bottom).
pub(crate) fn fit_set(doc: &mut Document, set: NodeId) {
    let Some(kids) = doc.node(set).map(|n| n.children.clone()) else { return };
    let (mut w, mut h) = (0.0f64, 0.0f64);
    for c in kids {
        if let Some(n) = doc.node(c) {
            let b = figcraft_geom::transform_rect_bbox(n.transform, n.local_rect());
            w = w.max(b.x1 + 20.0);
            h = h.max(b.y1 + 20.0);
        }
    }
    if let Some(n) = doc.node_mut(set) {
        n.width = n.width.max(w);
        n.height = n.height.max(h);
    }
}

/// Make variants of the layers among `ids` that have arrived in a component set (#3483): a plain
/// layer there shows as an option of the set's property, and choosing it does nothing. A frame or
/// group turns into the component itself; any other layer is put in a component of its size and
/// name. `moved` has each layer with the parent it had before (none: a new layer); only the ones
/// that now sit in another parent arrive, moving within a set changes nothing. Returns each layer
/// so wrapped with its component.
pub(crate) fn adopt_into_sets(doc: &mut Document, moved: &[(NodeId, Option<NodeId>)]) -> Result<Vec<(NodeId, NodeId)>> {
    adopt_into_sets_sized(doc, moved, &BTreeMap::new())
}

/// [`adopt_into_sets`] for layers whose sizing in the parent they came from is no longer in `doc`
/// (a drag's preview turned a layer that filled its auto layout parent into a fixed one when it
/// left): `filled` has the sizing they had, so a wrapper still makes them fill.
pub(crate) fn adopt_into_sets_sized(
    doc: &mut Document,
    moved: &[(NodeId, Option<NodeId>)],
    filled: &BTreeMap<NodeId, (figcraft_doc::Sizing, figcraft_doc::Sizing)>,
) -> Result<Vec<(NodeId, NodeId)>> {
    let mut wrapped = Vec::new();
    let mut sets = BTreeSet::new();
    for &(id, was) in moved {
        let Some(n) = doc.node(id) else { continue };
        if n.parent == was {
            continue;
        }
        let Some(set) = n.parent.filter(|p| doc.node(*p).is_some_and(|p| matches!(p.kind, NodeKind::ComponentSet { .. }))) else { continue };
        if doc.is_remote(set) || inside_instance(doc, set) {
            continue;
        }
        let variant = match n.kind {
            NodeKind::ComponentSet { .. } | NodeKind::Section { .. } => continue,
            NodeKind::Component { .. } => id,
            NodeKind::Frame | NodeKind::Group => {
                let n = doc.get_mut(id)?;
                if matches!(n.kind, NodeKind::Group) {
                    n.fills.clear();
                    n.clip = false;
                }
                n.kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
                // A new component is not the main it was made from.
                n.drop_figma_identity();
                id
            }
            _ => {
                let component = wrap_in_component(doc, id, set, filled.get(&id).copied())?;
                wrapped.push((id, component));
                component
            }
        };
        let name = new_variant_name(doc, set, variant)?;
        doc.get_mut(variant)?.name = name;
        sets.insert(set);
    }
    // A set's component properties belong to all its variants, the new ones too.
    for set in sets {
        let variants: Vec<NodeId> =
            doc.get(set)?.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|c| matches!(c.kind, NodeKind::Component { .. }))).collect();
        super::props::share_props(doc, &variants)?;
    }
    Ok(wrapped)
}

/// A component in `set` holding layer `id` alone, where it was, with its name and its place in the
/// set's layout. `sizing` is the layer's horizontal and vertical sizing in the parent it came from
/// when `doc` no longer has it.
fn wrap_in_component(doc: &mut Document, id: NodeId, set: NodeId, sizing: Option<(figcraft_doc::Sizing, figcraft_doc::Sizing)>) -> Result<NodeId> {
    // The layer's box in the set's own space, so a turned set doesn't widen the wrapper.
    let to_set = doc.world_transform(set).inverse() * doc.world_transform(id);
    let local = figcraft_geom::transform_rect_bbox(to_set, doc.get(id)?.local_rect());
    let index = doc.index_in_parent(id);
    let name = doc.get(id)?.name.clone();
    let component = doc.alloc_id();
    let kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
    let mut n = Node::new(component, kind, name, local.width().max(1.0), local.height().max(1.0));
    n.transform = figcraft_geom::Affine::translate((local.x0, local.y0));
    n.fills.clear();
    n.clip = false;
    let layout = std::mem::take(&mut doc.get_mut(id)?.child_layout);
    n.child_layout = layout.clone();
    doc.insert(n, set, index)?;
    doc.reparent(id, component, None)?;
    // A layer that filled its auto layout parent keeps filling the component the layout sizes.
    let (sizing_h, sizing_v) = sizing.unwrap_or((layout.sizing_h, layout.sizing_v));
    let inner = doc.get_mut(id)?;
    if sizing_h == figcraft_doc::Sizing::Fill {
        inner.constraints.horizontal = figcraft_doc::HConstraint::LeftRight;
    }
    if sizing_v == figcraft_doc::Sizing::Fill {
        inner.constraints.vertical = figcraft_doc::VConstraint::TopBottom;
    }
    Ok(component)
}

/// The name of variant `id`, new to `set`: its own when already `Property=value` and no variant
/// has those values, else the layer's name as the value of the set's first property, the other
/// properties as the first variant has them, told apart with a number when that variant exists.
fn new_variant_name(doc: &Document, set: NodeId, id: NodeId) -> Result<String> {
    let name = doc.get(id)?.name.clone();
    let own = variant_props(&name);
    let others: Vec<&Node> = doc.get(set)?.children.iter().filter(|c| **c != id).filter_map(|c| doc.node(*c)).collect();
    let existing: BTreeSet<BTreeMap<String, String>> =
        others.iter().filter(|n| matches!(n.kind, NodeKind::Component { .. })).map(|n| variant_props(&n.name)).collect();
    if !own.is_empty() && !existing.contains(&own) {
        return Ok(name);
    }
    let first = others.iter().find(|n| matches!(n.kind, NodeKind::Component { .. }) && !variant_props(&n.name).is_empty());
    let keys = |name: &str| -> Vec<String> { name.split(',').filter_map(|kv| kv.split_once('=').map(|(k, _)| k.trim().to_string())).collect() };
    let order: Vec<String> = if own.is_empty() { first.map(|n| keys(&n.name)).unwrap_or_default() } else { keys(&name) };
    let property = order.first().cloned().unwrap_or_else(|| "Property 1".into());
    // Its own values when they are taken: only the first property's value is told apart.
    let (mut pairs, value) = if own.is_empty() {
        let value = name.replace([',', '='], " ").trim().to_string();
        let value = if value.is_empty() { "Variant".to_string() } else { value };
        (first.map(|n| variant_props(&n.name)).unwrap_or_default(), value)
    } else {
        let value = own.get(&property).cloned().unwrap_or_default();
        (own, value)
    };
    pairs.insert(property.clone(), value.clone());
    let mut k = 2;
    while existing.contains(&pairs) && k <= 10_000 {
        pairs.insert(property.clone(), format!("{value} {k}"));
        k += 1;
    }
    Ok(variant_name(&pairs, &order))
}

pub(super) fn add_variant(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.addVariant";
    let t = targets(s, p).first().copied().ok_or_else(|| bad(cmd, "select a component set or component"))?;
    let doc = s.doc_mut()?;
    let (set, base) = match doc.get(t)?.kind {
        NodeKind::ComponentSet { .. } => {
            let last = doc.get(t)?.children.last().copied().ok_or_else(|| bad(cmd, "the component set is empty"))?;
            (t, last)
        }
        NodeKind::Component { .. } => match variant_set(doc, t) {
            Some(set) => (set, t),
            // A main component on its own becomes a set of itself, then gains the new variant.
            None => (make_variant_set(cmd, doc, &[t])?, t),
        },
        _ => return Err(bad(cmd, "select a component set or component")),
    };
    let beside = p.get("beside").and_then(Value::as_bool).unwrap_or(false);
    let options = variant_options(doc, set);
    let mut pairs = variant_props(&doc.get(base)?.name);
    let order: Vec<String> = options.iter().map(|(k, _)| k.clone()).collect();
    let existing: BTreeSet<BTreeMap<String, String>> =
        doc.get(set)?.children.iter().filter_map(|c| doc.node(*c)).map(|n| variant_props(&n.name)).collect();
    match (string(p, "property"), string(p, "value")) {
        (Some(prop), Some(value)) => {
            let (prop, value) = (prop.trim().to_string(), value.trim().to_string());
            if !options.iter().any(|(k, _)| *k == prop) {
                return Err(bad(cmd, format!("unknown variant property `{prop}`")));
            }
            if value.is_empty() || value.contains([',', '=']) {
                return Err(bad(cmd, "`value` must be non-empty without ',' or '='"));
            }
            pairs.insert(prop, value);
            if existing.contains(&pairs) {
                return Err(bad(cmd, "that variant already exists"));
            }
        }
        (Some(_), None) => return Err(bad(cmd, "`value` is required with `property`")),
        _ if beside => {
            // The variant's first value with " copy" (" copy 2"…): the copy reads as its own.
            let prop = order.first().cloned().unwrap_or_else(|| "Property 1".into());
            let stem = pairs.get(&prop).filter(|v| !v.is_empty()).map_or_else(|| "Variant".to_string(), |v| format!("{v} copy"));
            let mut k = 1;
            loop {
                pairs.insert(prop.clone(), if k == 1 { stem.clone() } else { format!("{stem} {k}") });
                if !existing.contains(&pairs) || k > 10_000 {
                    break;
                }
                k += 1;
            }
        }
        _ => {
            let prop = order.first().cloned().unwrap_or_else(|| "Property 1".into());
            let mut k = existing.len() + 1;
            loop {
                pairs.insert(prop.clone(), format!("Variant{k}"));
                if !existing.contains(&pairs) || k > 10_000 {
                    break;
                }
                k += 1;
            }
        }
    }
    let name = variant_name(&pairs, &order);
    let boxes: Vec<figcraft_geom::Rect> =
        doc.get(set)?.children.iter().filter_map(|c| doc.node(*c)).map(|n| figcraft_geom::transform_rect_bbox(n.transform, n.local_rect())).collect();
    let bottom = boxes.iter().map(|b| b.y1).fold(0.0f64, f64::max);
    // An absolutely positioned variant stays out of the flow, and so does its copy: that one is placed.
    let flows = doc.get(set)?.layout.is_some() && !doc.get(base)?.child_layout.absolute;
    // Beside the variant: next in the set's order (an auto layout set places it there), and in a
    // set without one 20 px to its right when no variant is in the way.
    let index = if beside { doc.get(set)?.children.iter().position(|c| *c == base).map(|i| i + 1) } else { None };
    let right = doc.node(base).map(|n| figcraft_geom::transform_rect_bbox(n.transform, n.local_rect())).and_then(|b| {
        let shift = b.width() + 20.0;
        let spot = figcraft_geom::Rect::new(b.x0 + shift, b.y0, b.x1 + shift, b.y1);
        let free = !boxes.iter().any(|o| o.x0 < spot.x1 && spot.x0 < o.x1 && o.y0 < spot.y1 && spot.y0 < o.y1);
        (beside && free).then_some(shift)
    });
    let dup = doc.duplicate_into(base, set, index)?;
    let n = doc.get_mut(dup)?;
    n.name = name;
    let c = n.transform.as_coeffs();
    if !flows {
        n.transform = match right {
            Some(shift) => figcraft_geom::Affine::new([c[0], c[1], c[2], c[3], c[4] + shift, c[5]]),
            None => figcraft_geom::Affine::new([c[0], c[1], c[2], c[3], c[4], bottom + 20.0]),
        };
    }
    fit_set(doc, set);
    s.set_selection(vec![dup]);
    Ok(json!({"id": dup}))
}
