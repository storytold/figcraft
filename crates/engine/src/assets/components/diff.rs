use super::instances::PROP_BINDING;
use super::{
    Document, Node, NodeId, NodeKind, PropDef, Sizing, TextAutoResize, TextData, Value, inside_instance, owning_component, prop_default_value,
    variant_set,
};

/// The property groups whose value layer `n` takes from the same variables as its main layer
/// `src` (they differ only where the two resolve in different variable modes).
pub fn variable_groups(n: &Node, src: &Node) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (k, v) in &n.bound {
        let Some(g) = binding_group(k) else { continue };
        if src.bound.get(k) == Some(v) && !out.contains(&g) {
            out.push(g);
        }
    }
    out
}

/// The override group a variable binding key feeds (`None` for component property and layout
/// grid bindings, which follow other rules).
pub(super) fn binding_group(key: &str) -> Option<&'static str> {
    use crate::cmd::lists::{BoundList, list_binding};
    if key.starts_with(PROP_BINDING) {
        return None;
    }
    match list_binding(key).map(|(l, _, _)| l) {
        Some(BoundList::Fills) => Some("fills"),
        Some(BoundList::Strokes) => Some("strokes"),
        Some(BoundList::Effects) => Some("effects"),
        Some(BoundList::Grids) => None,
        None => Some(crate::cmd::props::override_group(key)).filter(|g| *g != "other"),
    }
}

/// The variable bindings of `n` that feed group `g`.
pub(super) fn bindings_of<'a>(n: &'a Node, g: &'a str) -> impl Iterator<Item = (&'a String, &'a String)> + 'a {
    n.bound.iter().filter(move |(k, _)| binding_group(k) == Some(g))
}

/// Whether `n` binds group `g` to other variables than `src` does. Keys are compared by what they
/// bind, so `fill` and `fills/0/color` are the same binding.
pub(super) fn bound_differently(n: &Node, src: &Node, g: &str) -> bool {
    let canonical = |m: &Node| -> std::collections::BTreeSet<(String, String)> {
        bindings_of(m, g)
            .map(|(k, v)| {
                let key = crate::cmd::lists::list_binding(k).map_or_else(|| k.clone(), |(l, i, f)| format!("{}/{i}/{f}", l.prefix()));
                (key, v.clone())
            })
            .collect()
    };
    canonical(n) != canonical(src)
}

/// The property groups whose variable bindings differ between layer `n` and its main layer `src`:
/// overrides even where both resolve to the same value.
pub(super) fn rebound_groups(n: &Node, src: &Node) -> Vec<&'static str> {
    let mut compared = Vec::new();
    let mut out = Vec::new();
    for k in n.bound.keys().chain(src.bound.keys()) {
        let Some(g) = binding_group(k) else { continue };
        if compared.contains(&g) {
            continue;
        }
        compared.push(g);
        if bound_differently(n, src, g) {
            out.push(g);
        }
    }
    out
}

/// The importer identifies edges by their position and directed endpoints.
/// Moving a vertex or handle keeps those identities. Reordering edges does not.
pub(super) fn same_edges(a: &figcraft_doc::VectorNetwork, b: &figcraft_doc::VectorNetwork) -> bool {
    a.segments.len() == b.segments.len() && a.segments.iter().zip(&b.segments).all(|(x, y)| (x.a, x.b) == (y.a, y.b))
}

/// Equal edge settings that a change of scale would make different.
/// An inherited or zero width stays with the layer or stays zero.
pub(super) fn same_explicit_weights(copy: &Node, main: &Node) -> bool {
    let (NodeKind::Vector { network: x }, NodeKind::Vector { network: y }) = (&copy.kind, &main.kind) else { return false };
    x.segments.iter().any(|s| s.stroke.and_then(|p| p.weight).is_some_and(|w| w > 0.0))
        && (x.ptr_eq(y) || (same_edges(x, y) && x.segments.iter().zip(&y.segments).all(|(s, t)| s.stroke == t.stroke)))
}

/// Edge settings are independent of the layer paint and its variable bindings.
/// Scaling a copy back to its main's size can round its explicit weights.
pub(super) fn segment_strokes_differ(a: &Node, b: &Node, equal_weight: impl Fn(f64, f64) -> bool) -> bool {
    let (NodeKind::Vector { network: x }, NodeKind::Vector { network: y }) = (&a.kind, &b.kind) else { return false };
    if x.ptr_eq(y) {
        return false;
    }
    let changed = x.segments.iter().zip(&y.segments).any(|(s, t)| {
        let (Some(a), Some(b)) = (s.stroke, t.stroke) else { return s.stroke != t.stroke };
        a.color != b.color
            || match (a.weight, b.weight) {
                (Some(p), Some(q)) => !equal_weight(p, q),
                _ => a.weight != b.weight,
            }
    });
    changed && same_edges(x, y)
}

/// Property groups that differ between two versions of a node.
pub fn diff_groups(a: &Node, b: &Node) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = [
        (a.fills != b.fills || a.styles.fill != b.styles.fill, "fills"),
        (a.strokes != b.strokes || a.stroke != b.stroke || a.styles.stroke != b.styles.stroke, "strokes"),
        (segment_strokes_differ(a, b, |x, y| x == y), "segmentStrokes"),
        (a.effects != b.effects || a.styles.effect != b.styles.effect, "effects"),
        (a.opacity != b.opacity || a.blend != b.blend, "opacity"),
        (a.visible != b.visible, "visible"),
        (a.locked != b.locked, "locked"),
        (a.name != b.name, "name"),
        (a.corners != b.corners, "corners"),
        ((a.width - b.width).abs() > 1e-6 || (a.height - b.height).abs() > 1e-6, "size"),
        (resizing(a) != resizing(b), "resizing"),
        (a.transform != b.transform, "position"),
    ]
    .into_iter()
    .filter_map(|(differs, g)| differs.then_some(g))
    .collect();
    if let (NodeKind::Text(x), NodeKind::Text(y)) = (&a.kind, &b.kind) {
        if x.characters != y.characters {
            out.push("characters");
        }
        if text_style_differs(x, y) || a.styles.text != b.styles.text {
            out.push("textStyle");
        }
    }
    if let (Some(x), Some(y)) = (&a.layout, &b.layout) {
        if x.padding != y.padding {
            out.push("padding");
        }
        if x.gap != y.gap || x.cross_gap != y.cross_gap {
            out.push("gap");
        }
        if x.main_align != y.main_align || x.cross_align != y.cross_align || x.content_align != y.content_align {
            out.push("alignment");
        }
    }
    if a.grids != b.grids || a.styles.grid != b.styles.grid {
        out.push("grids");
    }
    if a.exports != b.exports {
        out.push("exports");
    }
    // Timing a variable sets follows the layer's modes: only the interactions themselves count.
    if a.interactions.len() != b.interactions.len() || a.interactions.iter().zip(&b.interactions).any(|(x, y)| !x.same_definition(y)) {
        out.push("interactions");
    }
    if a.var_modes != b.var_modes {
        out.push("modes");
    }
    if let (NodeKind::Instance { component: x, props: px }, NodeKind::Instance { component: y, props: py }) = (&a.kind, &b.kind) {
        if x != y {
            out.push("component");
        }
        if px != py {
            out.push("props");
        }
    }
    out
}

/// The `resizing` group of a layer: how it sizes on each axis, and its min and max sizes.
fn resizing(n: &Node) -> (Sizing, Sizing, [Option<f64>; 4]) {
    let c = &n.child_layout;
    (c.sizing_h, c.sizing_v, [c.min_w, c.max_w, c.min_h, c.max_h])
}

/// Whether two texts differ in anything but their characters (the `textStyle` group).
fn text_style_differs(x: &TextData, y: &TextData) -> bool {
    x.style != y.style
        || x.runs != y.runs
        || x.auto_resize != y.auto_resize
        || x.align_h != y.align_h
        || x.align_v != y.align_v
        || x.paragraph_spacing != y.paragraph_spacing
        || x.paragraph_indent != y.paragraph_indent
        || x.list != y.list
        || x.paragraphs != y.paragraphs
        || x.list_spacing != y.list_spacing
        || x.hanging_punctuation != y.hanging_punctuation
        || x.hanging_list != y.hanging_list
        || x.max_lines != y.max_lines
        || x.features != y.features
        || x.word_break != y.word_break
        || x.wrap_style != y.wrap_style
}

/// Whether a geometry change of `id` comes from layout rather than the user: an ancestor was
/// resized in the same edit (constraints), the parent is an auto layout frame, or auto-sized text.
pub(super) fn geometry_derived(doc: &Document, before: &Document, id: NodeId, group: &str) -> bool {
    for a in doc.ancestors(id) {
        let (Some(x), Some(y)) = (doc.node(a), before.node(a)) else { continue };
        if (x.width - y.width).abs() > 1e-6 || (x.height - y.height).abs() > 1e-6 {
            return true;
        }
    }
    let Some(n) = doc.node(id) else { return true };
    if group == "position" && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some()) && !n.child_layout.absolute {
        return true;
    }
    if group == "size"
        && let NodeKind::Text(t) = &n.kind
    {
        let wchanged = before.node(id).is_some_and(|b| (b.width - n.width).abs() > 1e-6);
        return match t.auto_resize {
            TextAutoResize::WidthAndHeight => true,
            TextAutoResize::Height => !wchanged,
            _ => false,
        };
    }
    false
}

/// The components sharing the properties of component `c`: the variants of its set, or `c` alone.
pub fn property_owners(doc: &Document, c: NodeId) -> Vec<NodeId> {
    match variant_set(doc, c).and_then(|s| doc.node(s)) {
        Some(set) => set.children.iter().copied().filter(|v| doc.node(*v).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))).collect(),
        None => vec![c],
    }
}

/// The layers of main component `c` itself (not those of instances nested in it, which follow
/// their mains).
pub(super) fn own_layers(doc: &Document, c: NodeId) -> Vec<NodeId> {
    doc.subtree(c).into_iter().filter(|d| *d != c && !inside_instance(doc, *d)).collect()
}

/// Make `value` the default of boolean property `name` on components `comps`, showing or hiding
/// their layers bound to it: on a main component, a boolean property's value is the visibility of
/// its layers. Returns the components and layers it changed.
pub fn set_boolean_default(doc: &mut Document, comps: &[NodeId], name: &str, value: bool) -> Vec<NodeId> {
    let mut out = Vec::new();
    for &c in comps {
        let Some(NodeKind::Component { props, .. }) = doc.node(c).map(|n| &n.kind) else { continue };
        let Some(PropDef::Boolean { default }) = props.get(name) else { continue };
        if *default != value
            && let Some(NodeKind::Component { props, .. }) = doc.node_mut(c).map(|n| &mut n.kind)
        {
            props.insert(name.to_string(), PropDef::Boolean { default: value });
            out.push(c);
        }
        let layers: Vec<NodeId> = own_layers(doc, c)
            .into_iter()
            .filter(|d| doc.node(*d).is_some_and(|n| n.visible != value && n.prop_refs.get("visible").map(String::as_str) == Some(name)))
            .collect();
        for d in layers {
            if let Some(n) = doc.node_mut(d) {
                n.visible = value;
                out.push(d);
            }
        }
    }
    out
}

/// A main component's layer bound to a boolean property was shown or hidden: that is the
/// property's new default, which its other bound layers (in every variant) take too. Returns the
/// components and layers that changed as a result.
pub(super) fn follow_boolean_defaults(doc: &mut Document, before: &Document, changed: &[NodeId]) -> Vec<NodeId> {
    let mut out = Vec::new();
    for &id in changed {
        let (Some(n), Some(b)) = (doc.node(id), before.node(id)) else { continue };
        if n.visible == b.visible || inside_instance(doc, id) {
            continue;
        }
        let Some(name) = n.prop_refs.get("visible").cloned() else { continue };
        let visible = n.visible;
        let Some(c) = owning_component(doc, id).filter(|c| *c != id) else { continue };
        out.extend(set_boolean_default(doc, &property_owners(doc, c), &name, visible));
    }
    out
}

/// The fields a text or instance swap property binds.
pub(super) const VALUE_FIELDS: [&str; 2] = ["characters", "mainComponent"];

/// The value main layer `n` shows for its `field` bound to a text or instance swap property: its
/// text (none when a variable sets it: the variable, not the layer, says what it shows), or the
/// main component its nested instance shows.
pub(super) fn shown_value(doc: &Document, n: &Node, field: &str) -> Option<Value> {
    match (field, &n.kind) {
        ("characters", NodeKind::Text(t)) if !n.bound.contains_key("characters") => Some(Value::String(t.characters.clone())),
        ("mainComponent", NodeKind::Instance { component, .. })
            if doc.node(*component).is_some_and(|m| matches!(m.kind, NodeKind::Component { .. })) =>
        {
            Some(Value::from(component.0))
        }
        _ => None,
    }
}

/// Make `value` the default of text or instance swap property `name` on component `c`. Returns
/// whether it changed.
fn set_value_def(doc: &mut Document, c: NodeId, name: &str, value: &Value) -> bool {
    let Some(NodeKind::Component { props, .. }) = doc.node(c).map(|n| &n.kind) else { return false };
    let def = match (props.get(name), value) {
        (Some(PropDef::Text { default }), Value::String(v)) if default != v => PropDef::Text { default: v.clone() },
        (Some(PropDef::InstanceSwap { default, preferred }), v) => match crate::params::id_of(v) {
            Some(id) if id != *default => PropDef::InstanceSwap { default: id, preferred: preferred.clone() },
            _ => return false,
        },
        _ => return false,
    };
    let Some(NodeKind::Component { props, .. }) = doc.node_mut(c).map(|n| &mut n.kind) else { return false };
    props.insert(name.to_string(), def);
    true
}

/// Make `value` the default of text or instance swap property `name` on components `comps`, and
/// show it in their own layers bound to it, as [`set_boolean_default`] does: on a main component,
/// the property's value is what those layers show. In a set, a variant's layer showing its own
/// value instead of the old default keeps it: the variants share the default, but each can show
/// its own text or icon. Fails when a bound instance can't show `value` (it would contain itself).
pub fn set_value_default(doc: &mut Document, comps: &[NodeId], name: &str, value: &Value) -> Result<(), String> {
    // Text is stored as the layers hold it, so a default with CRLF still matches them later.
    let value = &match value {
        Value::String(text) => Value::String(crate::cmd::props::normalize_line_endings(text)),
        v => v.clone(),
    };
    for &c in comps {
        let Some(NodeKind::Component { props, .. }) = doc.node(c).map(|n| &n.kind) else { continue };
        let Some(was) = props.get(name).map(prop_default_value) else { continue };
        set_value_def(doc, c, name, value);
        for d in own_layers(doc, c) {
            let Some(n) = doc.node(d) else { continue };
            let Some(field) = VALUE_FIELDS.into_iter().find(|f| n.prop_refs.get(*f).map(String::as_str) == Some(name)) else { continue };
            let Some(shown) = shown_value(doc, n, field) else { continue };
            if shown == *value || (comps.len() > 1 && shown != was) {
                continue;
            }
            match (field, value) {
                ("mainComponent", v) => {
                    let main = crate::params::id_of(v).ok_or_else(|| format!("`{name}` takes a component id"))?;
                    crate::cmd::component::swap_instance(doc, d, main)?;
                    // Its layers become the new component's (a swap made here isn't seen by the
                    // pass that rebuilds edited instances).
                    super::sync_instance(doc, d);
                }
                (_, Value::String(text)) => {
                    if let Some(NodeKind::Text(t)) = doc.node_mut(d).map(|n| &mut n.kind) {
                        let len = t.char_count();
                        t.replace_range(0, len, text);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// A lone main component's layer bound to a text or instance swap property changed its text, or
/// the component its nested instance shows: that is the property's new default, so new instances
/// look like the main. Not in a set: its variants share the default while each variant's layer
/// can show its own value (new instances of a variant start from it), so one variant's edit is not
/// the others' default. Returns the components that changed.
pub(super) fn follow_value_defaults(doc: &mut Document, before: &Document, changed: &[NodeId]) -> Vec<NodeId> {
    let mut out = Vec::new();
    for &id in changed {
        let (Some(n), Some(b)) = (doc.node(id), before.node(id)) else { continue };
        if inside_instance(doc, id) {
            continue;
        }
        let Some(c) = owning_component(doc, id).filter(|c| *c != id) else { continue };
        if property_owners(doc, c) != [c] {
            continue;
        }
        let followed = VALUE_FIELDS.into_iter().find_map(|f| {
            let name = n.prop_refs.get(f)?;
            shown_value(doc, n, f).filter(|v| shown_value(before, b, f).as_ref() != Some(v)).map(|v| (name.clone(), v))
        });
        let Some((name, value)) = followed else { continue };
        let default = |doc: &Document| match doc.node(c).map(|n| &n.kind) {
            Some(NodeKind::Component { props, .. }) => props.get(&name).map(prop_default_value),
            _ => None,
        };
        let was = default(doc);
        // The main's other layers bound to it show the new value too, as a boolean's do: a new
        // instance takes its value from the main's first bound layer.
        if set_value_default(doc, &[c], &name, &value).is_ok() && default(doc) != was && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Before instance `inst` switches from main `old` to another variant: the overrides its layers
/// inherit from the mains around it (a destructive button's main binding its background
/// instance's tint to red) become the layers' own, so the rebuild carries them onto the new
/// variant by name, as the reference tool applies an enclosing main's overrides over whichever
/// variant a nested instance shows. The layers already hold those values.
pub(crate) fn keep_inherited_overrides(doc: &mut Document, inst: NodeId, old: NodeId) {
    const MAX_HOPS: usize = 64;
    let mut found: Vec<(NodeId, Vec<String>)> = Vec::new();
    for d in doc.subtree(inst).into_iter().skip(1) {
        let Some(n) = doc.node(d) else { continue };
        let mut inherited: Vec<String> = Vec::new();
        let mut src = n.source;
        for _ in 0..MAX_HOPS {
            let Some(s) = src.and_then(|s| doc.node(s)) else { break };
            // The main being left: its own values are what the new variant replaces.
            if s.id == old || doc.ancestors(s.id).contains(&old) {
                break;
            }
            for g in &s.overrides {
                if !n.overrides.contains(g) && !inherited.contains(g) {
                    inherited.push(g.clone());
                }
            }
            src = s.source;
        }
        if !inherited.is_empty() {
            found.push((d, inherited));
        }
    }
    for (d, groups) in found {
        if let Some(n) = doc.node_mut(d) {
            n.overrides.extend(groups);
        }
    }
}
