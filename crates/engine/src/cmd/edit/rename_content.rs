//! Rename layers from their content (`object.renameFromContent`): the model connected in the
//! Agent tab names the selected layers and their descendants after what they hold.
//!
//! The rule: only a default name is replaced, the name the app gives a new layer ("Frame 12",
//! "Rectangle 3", "Text"). These stay as they are:
//! - a name given by hand: `object.rename`, `object.batchRename` and `node.set {name}` mark the
//!   layer ([`mark_named`]), so even a typed "Frame 12" is kept. Files from before the mark have
//!   none, and there the name's look alone decides;
//! - a text layer named after its own words, as `text.create` and the text editor name it
//!   (`cmd::props::text_layer_name`);
//! - an instance, named after its component, and its contents, which follow the component. They
//!   are sent as context only: their text (overrides included) says what the instance is for;
//! - a library's copy (read-only here).
//!
//! Without `names` the command hands the layers to the window, which asks the model and comes back
//! with `names`, checked against the same rule and the same selection and applied as one undo step.

use std::collections::BTreeSet;

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::agent::AgentModel;
use crate::params::{boolean, get, id_of, req_targets};
use crate::{EngineError, Result, Session, bad};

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

/// The `plugin_data` key marking a name given by hand.
pub use figcraft_doc::NAMED_BY_HAND_KEY as NAMED_KEY;
/// Most layers a selection may hold for one rename (all of them are read).
pub const MAX_LAYERS: usize = 5_000;
/// Most layers one rename changes.
pub const MAX_RENAMED: usize = 1_000;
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

/// Is `name` the name the app gives a new Markdown document ("Document 3")? Only a document's:
/// another layer called that was named so by hand.
fn is_document_name(name: &str) -> bool {
    name.trim().strip_prefix("Document ").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Is the layer's name one the app gave it, by the look of it?
fn has_default_name(n: &Node) -> bool {
    is_default_name(&n.name) || (n.markdown.is_some() && is_document_name(&n.name))
}

/// Mark the layer's name as given by hand, so Rename layers keeps it.
pub fn mark_named(n: &mut Node) {
    n.plugin_data.insert(NAMED_KEY.into(), "1".into());
}

/// Give the layers `ids` the name `name` as a rename does (`object.rename`): the name, marked as
/// given by hand. Only these layers change: the matching layers of other variants are left to the
/// command that runs this.
pub(crate) fn rename(doc: &mut Document, ids: &[NodeId], name: &str) -> Result<()> {
    for id in ids {
        let n = doc.get_mut(*id)?;
        n.name = name.to_string();
        mark_named(n);
    }
    Ok(())
}

/// Inside an instance (its contents follow its component).
fn in_instance(doc: &Document, id: NodeId) -> bool {
    doc.ancestors(id).iter().any(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. })))
}

/// May the layer get a new name from its content?
fn renameable(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.node(id) else { return false };
    let named_after_text =
        matches!(&n.kind, NodeKind::Text(t) if crate::cmd::props::text_layer_name(&t.characters).as_deref() == Some(n.name.as_str()));
    !matches!(n.kind, NodeKind::Page { .. } | NodeKind::Instance { .. })
        && !n.plugin_data.contains_key(NAMED_KEY)
        && !named_after_text
        && has_default_name(n)
        && !in_instance(doc, id)
        // A library's copy is read-only: it changes in the library file.
        && !doc.is_remote(id)
}

fn too_many(why: String) -> EngineError {
    EngineError::Disabled(CMD.into(), why)
}

/// The layers `roots` and all their descendants, in layer order without repeats (an instance's
/// contents as context, never renamed), as the model reads them. Refused, before anything changes, when the
/// selection holds more than [`MAX_LAYERS`] layers or more than [`MAX_RENAMED`] to rename.
fn describe(doc: &Document, roots: &[NodeId]) -> Result<Vec<Value>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut renamed = 0;
    let mut stack: Vec<NodeId> = roots.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        if matches!(n.kind, NodeKind::Page { .. }) || !seen.insert(id) {
            continue;
        }
        if out.len() == MAX_LAYERS {
            return Err(too_many(format!("the selection holds more than {MAX_LAYERS} layers: select fewer to rename them")));
        }
        let rename = renameable(doc, id);
        renamed += usize::from(rename);
        if renamed > MAX_RENAMED {
            return Err(too_many(format!("more than {MAX_RENAMED} layers in the selection have default names: select fewer to rename them")));
        }
        let mut layer = json!({"id": id.0, "kind": n.kind.type_name(), "name": n.name, "rename": rename});
        match &n.kind {
            NodeKind::Text(t) => {
                let text: String = t.characters.chars().take(MAX_TEXT).collect();
                layer["text"] = json!(text);
            }
            NodeKind::Instance { component, .. } => {
                if let Some(c) = doc.node(*component) {
                    layer["component"] = json!(c.name);
                }
            }
            _ => {}
        }
        out.push(layer);
        // An instance's contents too, as context only: their text (overrides included) says what
        // the instance is used for.
        stack.extend(n.children.iter().rev().copied());
    }
    // Each layer's parent, when it is listed too: a child selected ahead of its parent is listed
    // first, so this comes once every layer is known.
    for layer in &mut out {
        let parent = layer["id"].as_u64().and_then(|id| doc.node(NodeId(id))?.parent).filter(|p| seen.contains(p)).and_then(|p| doc.node(p));
        if let Some(parent) = parent {
            layer["parent"] = json!(parent.id.0);
            layer["parentName"] = json!(parent.name);
        }
    }
    Ok(out)
}

/// The layers of `roots` the rule lets the command rename.
fn renameable_in(doc: &Document, roots: &[NodeId]) -> Result<BTreeSet<u64>> {
    Ok(describe(doc, roots)?.iter().filter(|l| l["rename"] == json!(true)).filter_map(|l| l["id"].as_u64()).collect())
}

pub(crate) fn rename_from_content(s: &mut Session, p: &Value) -> Result<Value> {
    let roots = req_targets(CMD, s, p)?;
    if let Some(names) = get(p, "names") {
        return apply(s, &roots, names);
    }
    if boolean(p, "list") == Some(true) {
        let layers = describe(s.doc()?, &roots)?;
        let count = layers.iter().filter(|l| l["rename"] == json!(true)).count();
        return Ok(json!({"layers": layers, "renameable": count}));
    }
    match s.agent_model {
        AgentModel::None => {
            return Err(EngineError::Disabled(
                CMD.into(),
                "no AI model is connected: connect one in the Agent tab to rename layers from their content".into(),
            ));
        }
        AgentModel::Busy => return Err(EngineError::Disabled(CMD.into(), "layers are already being renamed: try again when that finishes".into())),
        AgentModel::ToolsOnly => {
            return Err(EngineError::Disabled(
                CMD.into(),
                "the AI model in the Agent tab is connected through a command-line agent, which runs with the tools of its own setup: connect a model with an API key to rename layers from their content".into(),
            ));
        }
        AgentModel::Ready => {}
    }
    // The window applies the model's names to the file in front when they come back: one behind it
    // would have its request answered and the names thrown away.
    if s.behind_front {
        return Err(EngineError::Disabled(
            CMD.into(),
            "the model renames layers in the file in front: bring this file to the front first, or apply names of your own with `names`".into(),
        ));
    }
    // A file that can't be edited now isn't sent: the names couldn't be applied. (They are
    // checked again when they come back, in case that changed meanwhile.)
    let ds = s.ds()?;
    if ds.preview.is_some() {
        return Err(EngineError::Disabled(CMD.into(), crate::PREVIEW_READ_ONLY.into()));
    }
    if let Some(why) = s.live_read_only(ds.uid) {
        return Err(EngineError::Disabled(CMD.into(), why.into()));
    }
    let layers = describe(s.doc()?, &roots)?;
    let count = layers.iter().filter(|l| l["rename"] == json!(true)).count();
    if count == 0 {
        return Err(EngineError::Disabled(
            CMD.into(),
            "no layer in the selection has a default name such as \"Frame 12\" (names given by hand are kept)".into(),
        ));
    }
    let ids: Vec<u64> = roots.iter().map(|i| i.0).collect();
    // Each layer to rename by its lasting token too: an id can be given again to a new layer
    // (undo a layer's creation, draw another) while the model answers.
    let document = s.doc()?;
    let guids: serde_json::Map<String, Value> = layers
        .iter()
        .filter(|l| l["rename"] == json!(true))
        .filter_map(|l| l["id"].as_u64())
        .filter_map(|id| Some((id.to_string(), json!(document.node(NodeId(id))?.guid.to_string()))))
        .collect();
    let doc = s.ds()?.uid;
    s.request_ui("agent.renameLayers", json!({"doc": doc, "ids": ids, "layers": layers, "guids": guids}));
    Ok(json!({"sent": count}))
}

/// Apply the names (`{id: name}` or `[{id, name}]`) to the layers of `roots` the rule lets change,
/// as one undo step, each as `object.rename` names it but only that layer, never the matching
/// layers of other variants. A name for any other layer, in the selection or not, is skipped, and
/// so is a name the layer has already: it stays a default name, unmarked, for a later rename.
fn apply(s: &mut Session, roots: &[NodeId], names: &Value) -> Result<Value> {
    for v in names.as_array().into_iter().flatten().filter_map(|e| e.get("id")) {
        crate::params::refuse_guessed_ref(CMD, "id", v)?;
    }
    // A reference can't be an object's key, so a map is told to use the array form.
    if let Some(key) = names.as_object().and_then(|m| m.keys().find(|k| k.trim().starts_with('$'))) {
        let hint = crate::params::REF_HINT;
        let form = r#"[{"id": {"$ref": "name"}, "name": "Title"}]"#;
        return Err(bad(CMD, format!("`names`: every key must be a node id (got {key:?}){hint} the array form: {form}")));
    }
    let pairs: Vec<(Option<NodeId>, Option<&str>)> = match names {
        Value::Object(m) => m.iter().map(|(k, v)| (k.trim().parse().ok().map(NodeId), v.as_str())).collect(),
        Value::Array(a) => a.iter().map(|e| (e.get("id").and_then(id_of), e.get("name").and_then(Value::as_str))).collect(),
        _ => return Err(bad(CMD, "`names` must be an object {id: name} or an array [{id, name}]")),
    };
    let doc = s.doc()?;
    let allowed = renameable_in(doc, roots)?;
    let mut plan: Vec<(NodeId, String)> = Vec::new();
    let mut renamed = Vec::new();
    let mut skipped = Vec::new();
    for (id, name) in pairs {
        let (Some(id), Some(name)) = (id, name) else {
            return Err(bad(CMD, "each entry of `names` needs a layer id and a name (a string)"));
        };
        let name: String = name.trim().chars().take(MAX_NAME).collect();
        let unchanged = doc.node(id).is_some_and(|n| n.name.trim() == name);
        if name.is_empty() || unchanged || !allowed.contains(&id.0) || renamed.contains(&id.0) {
            skipped.push(id.0);
            continue;
        }
        renamed.push(id.0);
        plan.push((id, name));
    }
    if plan.is_empty() {
        return Err(EngineError::Disabled(
            CMD.into(),
            "none of the names is a new name for a layer of the selection with a default name such as \"Frame 12\" (names given by hand are kept)"
                .into(),
        ));
    }
    // Directly, in one undo step: each name is for one layer only, so the matching layers of
    // other variants keep theirs even when variants are edited together. The checks every edit
    // goes through (a version shown read-only, a live session's access, library copies) run inside
    // the group, before normalising (which settles the layers the edit touched, as a command's
    // own checks see them first), so a refused rename leaves the undo and redo history as they
    // were.
    s.grouped("Rename layers", |s| {
        let before = s.ds()?.doc.clone();
        let doc = s.doc_mut()?;
        plan.iter().try_for_each(|(id, name)| rename(doc, &[*id], name))?;
        s.check_grouped_edit(CMD, before.clone())?;
        // Instances follow a renamed component now, inside the group, so the step records the
        // pages they are on (Undo from one of those pages takes the rename back).
        crate::normalize(s.doc_mut()?, &before);
        Ok(())
    })?;
    Ok(json!({"renamed": renamed, "skipped": skipped}))
}
