//! MCP resources: the document, one layer, one command, the open comments and the file's
//! design-language documents.

use serde_json::{Value, json};

use crate::backend::Backend;

pub const DOC_URI: &str = "figcraft://document";
pub const COMMANDS_URI: &str = "figcraft://commands";
pub const COMMENTS_URI: &str = "figcraft://comments";
pub const NODE_TEMPLATE: &str = "figcraft://node/{id}";
pub const COMMAND_TEMPLATE: &str = "figcraft://command/{id}";
pub const MARKDOWN_TEMPLATE: &str = "figcraft://markdown/{id}";
const MARKDOWN_PREFIX: &str = "figcraft://markdown/";

pub enum ReadError {
    NotFound(String),
    Backend(String),
}

/// A design-language document: one Markdown document layer of the file, with its source whole.
#[derive(Clone, Debug, PartialEq)]
pub struct DesignDocument {
    pub id: u64,
    pub name: String,
    pub page: String,
    pub markdown: String,
}

impl DesignDocument {
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "page": self.page, "markdown": self.markdown})
    }
}

/// The fields a walk for documents reads.
pub(crate) const DOCUMENT_FIELDS: [&str; 2] = ["name", "markdown"];
/// Levels one call of the walk reads. Each level nests two JSON values, and an attached app's
/// reply is parsed with serde_json's nesting limit of 128, so a batch stays well under it.
const WALK_DEPTH: u64 = 32;

/// Every Markdown document layer on every page, in page and layer order, however deep.
pub fn design_documents(b: &mut (impl Backend + ?Sized)) -> Result<Vec<DesignDocument>, String> {
    let tree = b.call("document.inspect", json!({"allPages": true, "depth": WALK_DEPTH, "fields": DOCUMENT_FIELDS}))?;
    fn children(n: &Value) -> impl Iterator<Item = Value> + '_ {
        n.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().rev().cloned()
    }
    let mut out = Vec::new();
    for page in tree.get("pages").and_then(Value::as_array).into_iter().flatten() {
        let page_name = page.get("name").and_then(Value::as_str).unwrap_or_default();
        let mut stack: Vec<Value> = children(page).collect();
        while let Some(n) = stack.pop() {
            let id = n.get("id").and_then(figcraft_engine::params::id_of);
            match (id, n.get("markdown").and_then(Value::as_str)) {
                // A document holds only the layers made from its source: nothing further down.
                (Some(id), Some(md)) => out.push(DesignDocument {
                    id: id.0,
                    name: n.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                    page: page_name.to_string(),
                    markdown: md.to_string(),
                }),
                // A batch stops at WALK_DEPTH levels and only counts the children there: go on below.
                (Some(id), None) if n.get("childCount").is_some() => {
                    let deeper = b.call("node.get", json!({"id": id.0, "depth": WALK_DEPTH, "fields": DOCUMENT_FIELDS}))?;
                    stack.extend(children(&deeper));
                }
                _ => stack.extend(children(&n)),
            }
        }
    }
    Ok(out)
}

/// The fixed resources, then one per design-language document. A backend that cannot answer
/// (no file open) lists the fixed ones only.
pub fn list(b: &mut dyn Backend) -> Value {
    let mut resources = vec![
        json!({"uri": DOC_URI, "name": "document", "title": "Active document", "description": "The active document as JSON (current page's layer tree, pages, styles, selection, history), like inspect_document.", "mimeType": "application/json"}),
        json!({"uri": COMMANDS_URI, "name": "commands", "title": "Command catalog", "description": "Every FigCraft command with label, menu, shortcut and parameter docs.", "mimeType": "application/json"}),
        json!({"uri": COMMENTS_URI, "name": "comments", "title": "Open comments", "description": "Every open comment thread on every page, as JSON (the same objects as comment.list).", "mimeType": "application/json"}),
    ];
    match b.list_design_documents() {
        Ok(docs) => resources.extend(docs.iter().map(|d| {
            json!({"uri": format!("{MARKDOWN_PREFIX}{}", d.id), "name": d.name, "title": d.name, "description": format!("Design-language document on the page \"{}\": the team's rules for this design, as Markdown.", d.page), "mimeType": "text/markdown"})
        })),
        Err(e) => log::debug!("resources/list without the design-language documents: {e}"),
    }
    json!({"resources": resources})
}

pub fn templates() -> Value {
    json!({"resourceTemplates": [
        {"uriTemplate": NODE_TEMPLATE, "name": "node", "title": "Layer", "description": "One layer and its children (depth 2) as JSON.", "mimeType": "application/json"},
        {"uriTemplate": COMMAND_TEMPLATE, "name": "command", "title": "Command", "description": "One command's label, menu path, shortcut and parameter docs, e.g. figcraft://command/layout.add.", "mimeType": "application/json"},
        {"uriTemplate": MARKDOWN_TEMPLATE, "name": "markdown", "title": "Design-language document", "description": "One Markdown document layer's source, whole, as text/markdown.", "mimeType": "text/markdown"},
    ]})
}

/// One layer by the id at the end of `uri`, through `node.get` with `extra` parameters.
fn layer(b: &mut dyn Backend, uri: &str, id: &str, extra: Value) -> Result<Value, ReadError> {
    let Some(id) = figcraft_engine::params::id_of(&Value::String(id.to_string())) else { return Err(ReadError::NotFound(uri.into())) };
    let mut params = extra;
    params["id"] = json!(id.0);
    match b.call("node.get", params) {
        Ok(Value::Null) => Err(ReadError::NotFound(uri.into())),
        Ok(v) => Ok(v),
        Err(e) if e.contains("no such node") => Err(ReadError::NotFound(uri.into())),
        Err(e) => Err(ReadError::Backend(e)),
    }
}

/// A resource's MIME type and text.
pub fn read(b: &mut dyn Backend, uri: &str) -> Result<(&'static str, String), ReadError> {
    if let Some(id) = uri.strip_prefix(MARKDOWN_PREFIX) {
        let v = layer(b, uri, id, json!({"depth": 0, "fields": ["markdown"]}))?;
        return v.get("markdown").and_then(Value::as_str).map(|md| ("text/markdown", md.to_string())).ok_or_else(|| ReadError::NotFound(uri.into()));
    }
    read_json(b, uri).map(|v| ("application/json", serde_json::to_string(&v).unwrap_or_default()))
}

fn read_json(b: &mut dyn Backend, uri: &str) -> Result<Value, ReadError> {
    if uri == DOC_URI {
        return b.call("document.inspect", json!({"depth": 8})).map_err(ReadError::Backend);
    }
    if uri == COMMANDS_URI {
        return b.call("engine.commands", json!({})).map_err(ReadError::Backend);
    }
    if uri == COMMENTS_URI {
        return b.call("engine.execute", json!({"command": "comment.list", "params": {"page": "all", "filter": "open"}})).map_err(ReadError::Backend);
    }
    if let Some(id) = uri.strip_prefix(figcraft_doc::NodeId::LINK_PREFIX) {
        return layer(b, uri, id, json!({"depth": 2}));
    }
    if let Some(id) = uri.strip_prefix("figcraft://command/") {
        let all = b.call("engine.commands", json!({})).map_err(ReadError::Backend)?;
        return all
            .as_array()
            .and_then(|a| a.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(id)).cloned())
            .ok_or_else(|| ReadError::NotFound(uri.into()));
    }
    Err(ReadError::NotFound(uri.into()))
}
