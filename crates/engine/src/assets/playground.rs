//! The component playground: a component tried with other property values without placing it or
//! touching the document. [`build`] makes a copy of the document holding one extra instance with
//! the values; what shows it (the Inspect panel, `component.playground`) renders that instance and
//! generates its code (for a component connected to code, its template's snippet filled with the
//! values, as [`crate::code_connect`] fills an instance's).

use std::collections::BTreeSet;

use figcraft_doc::{Document, ExportFormat, NodeId, NodeKind};
use serde_json::{Map, Value, json};

use crate::cmd::CommandSpec;
use crate::codegen::CodeLang;
use crate::components::{SLOT, prop_list, slots_of, takes_value, variant_options, variant_set};
use crate::params::{get, id_of, num, string, targets};
use crate::{EngineError, Result, Session, bad, spec};

/// The component a playground for `target` shows: an instance's component, a component or a
/// component set itself. None for other layers.
pub fn component_of(doc: &Document, target: NodeId) -> Option<NodeId> {
    match &doc.node(target)?.kind {
        NodeKind::Instance { component, .. } => Some(*component),
        NodeKind::Component { .. } | NodeKind::ComponentSet { .. } => Some(target),
        _ => None,
    }
}

/// A copy of `doc` with a new instance of `target`'s component (an instance starts from its own
/// property values) set to `values` (property name → value, as `instance.setProperties` takes
/// them), and that instance's id. `doc` itself is untouched.
///
/// A slot's value is what it holds: a component or component set id fills it with one instance of
/// that component (a set's default variant), `null` or `""` leaves it empty; a slot without a value
/// shows the main's default content, and one the instance's variant doesn't have ignores its value.
pub fn build(doc: &Document, target: NodeId, values: &Map<String, Value>) -> Result<(Document, NodeId)> {
    let cmd = "component.playground";
    let comp = component_of(doc, target).ok_or_else(|| bad(cmd, "select an instance, a component or a component set"))?;
    let mut s = Session::with_document(doc.clone());
    // Off to the side of everything (the copy is never shown as a page).
    let made = s.execute("instance.create", &json!({"component": comp, "x": 1e6, "y": 1e6}))?;
    let inst = id_of(&made["id"]).ok_or_else(|| EngineError::Other("the playground instance wasn't made".into()))?;
    let mut all = match &doc.node(target).map(|n| &n.kind) {
        Some(NodeKind::Instance { props, .. }) => props.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => Map::new(),
    };
    all.extend(values.clone());
    // The variant first: which names are its slots depends on it (variants combined from separate
    // components can use one name for a slot in one and for another property in the other).
    let set = variant_set(doc, comp).unwrap_or(comp);
    // Only a set has variants: a standalone component's child names aren't variant definitions.
    let is_set = matches!(doc.node(set).map(|n| &n.kind), Some(NodeKind::ComponentSet { .. }));
    let variant_names: BTreeSet<String> = if is_set { variant_options(doc, set).into_iter().map(|(k, _)| k).collect() } else { BTreeSet::new() };
    let (variants, mut rest): (Map<String, Value>, Map<String, Value>) = all.into_iter().partition(|(k, _)| variant_names.contains(k));
    set_properties(&mut s, inst, variants)?;
    let variant = match s.doc()?.node(inst).map(|n| &n.kind) {
        Some(NodeKind::Instance { component, .. }) => *component,
        _ => comp,
    };
    let props: BTreeSet<String> = prop_list(doc, variant).into_iter().filter(|(_, d)| takes_value(d)).map(|(k, _)| k).collect();
    let own: BTreeSet<String> = slots_of(s.doc()?, inst).into_iter().map(|(_, n)| n).collect();
    // Slots hold content rather than a value: they are filled once the other properties are set.
    // Only with what is tried: what an instance holds under a slot's name is another variant's value.
    let mut slots = Vec::new();
    for name in slots_of(doc, set).into_iter().map(|(_, n)| n).filter(|n| !props.contains(n)).collect::<BTreeSet<_>>() {
        if let Some(v) = rest.remove(&name).filter(|_| values.contains_key(&name)) {
            let content = slot_content(doc, &name, &v)?;
            if own.contains(&name) {
                slots.push((name, content));
            }
        }
    }
    set_properties(&mut s, inst, rest)?;
    for (name, content) in slots {
        fill_slot(&mut s, inst, &name, content)?;
    }
    Ok((s.doc()?.clone(), inst))
}

/// Set the playground's instance `inst` to `values` (none: nothing to do).
fn set_properties(s: &mut Session, inst: NodeId, values: Map<String, Value>) -> Result<()> {
    if !values.is_empty() {
        s.execute("instance.setProperties", &json!({"ids": [inst], "properties": values})).map_err(|e| bad("component.playground", e.to_string()))?;
    }
    Ok(())
}

/// Fill slot `name` of the playground's instance `inst` with one instance of component `content`,
/// or leave it empty (`None`). A slot the instance's variant doesn't have is left alone.
fn fill_slot(s: &mut Session, inst: NodeId, name: &str, content: Option<NodeId>) -> Result<()> {
    let Some(slot) = slots_of(s.doc()?, inst).into_iter().find(|(_, n)| n == name).map(|(l, _)| l) else { return Ok(()) };
    let Some(c) = content else { return empty_slot(s, slot) };
    let p = json!({"id": slot, "component": c, "replace": true});
    s.execute("instance.slotInsert", &p).map_err(|e| bad("component.playground", format!("`{name}`: {e}")))?;
    Ok(())
}

/// Empty slot `slot` of the playground's copy, as holding the instance's own (no) content.
fn empty_slot(s: &mut Session, slot: NodeId) -> Result<()> {
    let before = s.doc()?.clone();
    let copy = s.doc_mut()?;
    for k in copy.get(slot)?.children.clone() {
        copy.remove(k)?;
    }
    copy.get_mut(slot)?.overrides.insert(SLOT.into());
    // As after a command: a hugging slot shrinks and the auto layout around it re-flows.
    crate::normalize(copy, &before);
    Ok(())
}

/// What slot `name` is tried with: `Some` component or component set of `doc` to fill it with, or
/// `None` to leave it empty (`null` or `""`).
fn slot_content(doc: &Document, name: &str, v: &Value) -> Result<Option<NodeId>> {
    if v.is_null() || v.as_str() == Some("") {
        return Ok(None);
    }
    let refused = || bad("component.playground", format!("`{name}`: a component or component set id, or null to leave the slot empty"));
    let c = id_of(v).ok_or_else(refused)?;
    match doc.node(c).map(|n| &n.kind) {
        Some(NodeKind::Component { .. } | NodeKind::ComponentSet { .. }) => Ok(Some(c)),
        _ => Err(refused()),
    }
}

/// The properties of the playground's instance `inst` in `copy` (as `component.properties` lists
/// an instance's): `{component, set, properties: [{name, type, options?, value}]}`.
pub fn properties(copy: &Document, inst: NodeId) -> Value {
    crate::cmd::component::describe_props(copy, inst)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "component.playground",
        "Component playground",
        "{id? (an instance, a component or a component set; default the selection), properties? {name: value} (variant, boolean, text and instance-swap properties, as instance.setProperties takes them; a slot takes a component or component set id to fill it with, or null to leave it empty), language? css|html|react|leptos|vue|swiftui|compose|arkui|flutter|uno (default react), path? (write the preview there as a PNG), scale? (the PNG's, default 2)} → {component, properties: [{name, type, options?, value}], language, code, connected, width, height, path?}  the component with those property values, tried on a copy: its code and its look. A component connected to code in that language (codeConnect.set) gives its import and its template's snippet filled with the values, as inspect.code does for an instance (connected: true). Nothing in the document changes",
        false,
        |s, p| {
            let cmd = "component.playground";
            let target = targets(s, p).first().copied().ok_or_else(|| bad(cmd, "select an instance, a component or a component set"))?;
            let values = match get(p, "properties") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(m)) => m.clone(),
                Some(_) => return Err(bad(cmd, "properties: {name: value}")),
            };
            let lang = match string(p, "language") {
                Some(l) => CodeLang::from_id(&l).ok_or_else(|| bad(cmd, "language: css|html|react|leptos|vue|swiftui|compose|arkui|flutter|uno"))?,
                None => CodeLang::React,
            };
            let (copy, inst) = build(s.doc()?, target, &values)?;
            let n = copy.get(inst)?;
            let mut out = properties(&copy, inst);
            out["language"] = json!(lang.id());
            // A component connected to code shows its template's snippet filled with the values.
            out["code"] = json!(crate::codegen::code_for(&copy, inst, lang));
            out["connected"] = json!(crate::code_connect::link(&copy, inst, lang).is_some());
            (out["width"], out["height"]) = (json!(n.width), json!(n.height));
            if let Some(path) = string(p, "path") {
                let scale = num(p, "scale").filter(|k| k.is_finite()).map_or(2.0, |k| k.clamp(0.01, 16.0));
                let png = crate::cmd::file::design_bytes(&copy, &[inst], ExportFormat::Png, scale)?;
                crate::file_access::write(&path, &png)?;
                out["path"] = json!(path);
            }
            Ok(out)
        }
    )]
}
