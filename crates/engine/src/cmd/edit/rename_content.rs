//! Rename layers from their content (`object.renameFromContent`): the model connected in the
//! Agent tab names the selected layers and their descendants after what they hold.
//!
//! The rule: only a default name is replaced, the name the app gives a new layer ("Frame 12",
//! "Rectangle 3", "Text"). A text layer named after its own words, an instance named after its
//! component and any name a person typed stay as they are. An instance is never renamed and its
//! contents are not sent: they belong to its component.

use std::collections::BTreeSet;

use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::agent::AgentModel;
use crate::params::{boolean, get, id_of, req_targets};
use crate::{BatchStep, EngineError, Result, Session, bad};

const CMD: &str = "object.renameFromContent";

/// The words the app names a new layer with. A name that is one of them, alone or followed by a
/// number, is a default name.
const DEFAULT_BASES: &[&str] = &[
    "Frame",
    "Group",
    "Section",
    "Slice",
    "Rectangle",
    "Ellipse",
    "Polygon",
    "Star",
    "Line",
    "Arrow",
    "Vector",
    "Text",
    "Image",
    "Component",
    "Component set",
    "Instance",
    "Union",
    "Subtract",
    "Intersect",
    "Exclude",
];

/// Most layers one request describes (the selection's first ones, in layer order).
pub const MAX_LAYERS: usize = 300;
/// A layer's text is cut to this many characters in the request.
const MAX_TEXT: usize = 160;
/// A name the model gives is cut to this many characters.
pub const MAX_NAME: usize = 120;

/// Is `name` a name the app gave the layer (`Frame 12`, `Rectangle`), not one a person typed?
pub fn is_default_name(name: &str) -> bool {
    let name = name.trim();
    let base = match name.rsplit_once(' ') {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    };
    DEFAULT_BASES.contains(&base)
}

/// Inside an instance (its contents follow its component).
fn in_instance(doc: &Document, id: NodeId) -> bool {
    doc.ancestors(id).iter().any(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. })))
}

/// May the layer get a new name from its content?
fn renameable(doc: &Document, id: NodeId) -> bool {
    doc.node(id)
        .is_some_and(|n| !matches!(n.kind, NodeKind::Page { .. } | NodeKind::Instance { .. }) && is_default_name(&n.name) && !in_instance(doc, id))
}

/// The layers `roots` and their descendants, in layer order without repeats (an instance without
/// its contents), as the model reads them; `true` when there were more than [`MAX_LAYERS`].
fn describe(doc: &Document, roots: &[NodeId]) -> (Vec<Value>, bool) {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = roots.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        if matches!(n.kind, NodeKind::Page { .. }) || !seen.insert(id) {
            continue;
        }
        if out.len() == MAX_LAYERS {
            return (out, true);
        }
        let mut layer = json!({
            "id": id.0,
            "kind": n.kind.type_name(),
            "name": n.name,
            "rename": renameable(doc, id),
        });
        if let Some(parent) = n.parent.filter(|p| seen.contains(p)) {
            layer["parent"] = json!(parent.0);
        }
        let mut open = true;
        match &n.kind {
            NodeKind::Text(t) => {
                let text: String = t.characters.chars().take(MAX_TEXT).collect();
                layer["text"] = json!(text);
            }
            NodeKind::Instance { component, .. } => {
                if let Some(c) = doc.node(*component) {
                    layer["component"] = json!(c.name);
                }
                open = false;
            }
            _ => {}
        }
        out.push(layer);
        if open {
            stack.extend(n.children.iter().rev().copied());
        }
    }
    (out, false)
}

pub(crate) fn rename_from_content(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(names) = get(p, "names") {
        return apply(s, names);
    }
    let roots = req_targets(CMD, s, p)?;
    let (layers, truncated) = describe(s.doc()?, &roots);
    let count = layers.iter().filter(|l| l["rename"] == json!(true)).count();
    if boolean(p, "list") == Some(true) {
        return Ok(json!({"layers": layers, "truncated": truncated, "renameable": count}));
    }
    if count == 0 {
        return Err(EngineError::Disabled(
            CMD.into(),
            "no layer in the selection has a default name such as \"Frame 12\" (names given by hand are kept)".into(),
        ));
    }
    match s.agent_model {
        AgentModel::None => Err(EngineError::Disabled(
            CMD.into(),
            "no AI model is connected: connect one in the Agent tab to rename layers from their content".into(),
        )),
        AgentModel::Busy => Err(EngineError::Disabled(CMD.into(), "the agent is working on another request: try again when it finishes".into())),
        AgentModel::Ready => {
            let ids: Vec<u64> = roots.iter().map(|i| i.0).collect();
            s.request_ui("agent.renameLayers", json!({"ids": ids, "layers": layers, "truncated": truncated}));
            Ok(json!({"sent": count, "truncated": truncated}))
        }
    }
}

/// Apply the names (`{id: name}` or `[{id, name}]`) as one undo step through `object.rename`;
/// names for layers the rule keeps are skipped.
fn apply(s: &mut Session, names: &Value) -> Result<Value> {
    let pairs: Vec<(Option<NodeId>, Option<&str>)> = match names {
        Value::Object(m) => m.iter().map(|(k, v)| (k.trim().parse().ok().map(NodeId), v.as_str())).collect(),
        Value::Array(a) => a.iter().map(|e| (e.get("id").and_then(id_of), e.get("name").and_then(Value::as_str))).collect(),
        _ => return Err(bad(CMD, "`names` must be an object {id: name} or an array [{id, name}]")),
    };
    let doc = s.doc()?;
    let mut steps = Vec::new();
    let mut renamed = Vec::new();
    let mut skipped = Vec::new();
    for (id, name) in pairs {
        let (Some(id), Some(name)) = (id, name) else {
            return Err(bad(CMD, "each entry of `names` needs a layer id and a name (a string)"));
        };
        let name: String = name.trim().chars().take(MAX_NAME).collect();
        if name.is_empty() || !renameable(doc, id) || renamed.contains(&id.0) {
            skipped.push(id.0);
            continue;
        }
        renamed.push(id.0);
        steps.push(BatchStep::new("object.rename", json!({"ids": [id.0], "name": name})));
    }
    if steps.is_empty() {
        return Err(EngineError::Disabled(
            CMD.into(),
            "none of the names is for a layer with a default name such as \"Frame 12\" (names given by hand are kept)".into(),
        ));
    }
    s.batch("Rename layers", &steps)?;
    Ok(json!({"renamed": renamed, "skipped": skipped}))
}
