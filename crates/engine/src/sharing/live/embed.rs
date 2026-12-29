//! Embed codes (`collab.embedCode`): an `<iframe>` that shows a file shared on a server, one of
//! its frames or its prototype, read-only and live, inside another page. It points at the
//! server's browser build (its `web_url`, asked with [`Admin::Web`]) under `embed`, where the
//! server's site allows framing, with the file's view link in the address's fragment, which the
//! browser never sends to the web host. The browser build opened there joins with the link,
//! refuses any link but a view link, and shows no editing UI.

use figcraft_doc::NodeId;

use super::host::hosting_request;
use super::types::Via;
use super::{Admin, AdminReply, EngineError, Result, Session, Value, bad, get, json, string};
use crate::dev::codegen::html::attr_escape;
use crate::params::id_of;
use crate::team::{escaped, valid_web};

const CMD: &str = "collab.embedCode";

/// What an embed shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    /// The file, on the page it opens on.
    File,
    /// One layer of it (usually a frame), zoomed to.
    Frame(NodeId),
    /// Its prototype, played from a frame or from where Present starts.
    Prototype(Option<NodeId>),
}

/// The page the browser build at `web` shows `target` of the file behind the view link `view` on.
fn embed_url(web: &str, view: &str, target: Target) -> String {
    let page = format!("{}{}embed", web, if web.ends_with('/') { "" } else { "/" });
    match target {
        Target::File => format!("{page}#join={}", escaped(view)),
        Target::Frame(id) => format!("{page}#join={}", escaped(&format!("{view}&node={id}"))),
        Target::Prototype(start) => {
            let start = start.map(|id| format!("={id}")).unwrap_or_default();
            format!("{page}#play{start}&join={}", escaped(view))
        }
    }
}

/// The `<iframe>` showing `url`, titled `title` (the file's name) for screen readers.
fn iframe(url: &str, title: &str) -> String {
    format!(
        "<iframe title=\"{}\" src=\"{}\" width=\"800\" height=\"450\" style=\"border: 1px solid rgba(0, 0, 0, 0.1)\" allowfullscreen></iframe>",
        attr_escape(title),
        attr_escape(url)
    )
}

pub(super) fn embed_code(s: &mut Session, p: &Value) -> Result<Value> {
    let id = |key: &str| get(p, key).map(|v| id_of(v).ok_or_else(|| bad(CMD, format!("`{key}` must be a layer id")))).transpose();
    let target = match string(p, "target").as_deref().map(str::trim).unwrap_or("file") {
        "file" => Target::File,
        "frame" => {
            let only = match s.selection().as_slice() {
                [one] => Some(*one),
                _ => None,
            };
            Target::Frame(id("id")?.or(only).ok_or_else(|| bad(CMD, "give the layer's `id`, or select one layer"))?)
        }
        "prototype" => Target::Prototype(id("id")?),
        other => return Err(bad(CMD, format!("`target` is file, frame or prototype, not {other:?}"))),
    };
    let doc = s.doc()?;
    if let Target::Frame(n) | Target::Prototype(Some(n)) = target
        && doc.node(n).is_none()
    {
        return Err(bad(CMD, format!("there is no layer {n} in this file")));
    }
    let title = doc.name.clone();
    let live = s.live();
    // The view link others get: the online share's, else the file's first one from publishing.
    let shared = live.share.as_ref().filter(|sh| sh.via == Via::Online).and_then(|sh| sh.links.as_ref()).and_then(|l| l.view.as_ref());
    let view = shared.map(|l| l.link.clone()).or_else(|| live.published.as_ref().map(|p| p.view.clone())).filter(|v| !v.is_empty());
    let (Some(view), false) = (view, live.server.is_empty()) else {
        return Err(bad(CMD, "the open file has no view link on a server: share it online first (`collab.share`)"));
    };
    let server = live.server.clone();
    let web = match hosting_request(s, CMD, &server, "", "", Some(Admin::Web)) {
        Ok((_, Some(AdminReply::Web { web }))) => web,
        Ok(_) => return Err(EngineError::Other(format!("{CMD}: the server answered something else"))),
        // A server older than embed codes can't read the question.
        Err(e) if e.to_string().contains("couldn't be read") => return Err(bad(CMD, "this server is older than embed codes")),
        Err(e) => return Err(e),
    };
    let web = web.trim();
    if web.is_empty() {
        return Err(bad(CMD, "the server doesn't say where its browser build is: its operator sets `web_url`"));
    }
    if !valid_web(web) || web.contains('?') {
        return Err(bad(CMD, "the server's browser address isn't a web address"));
    }
    let url = embed_url(web, &view, target);
    Ok(json!({"code": iframe(&url, &title), "url": url}))
}

#[cfg(test)]
#[path = "embed_tests.rs"]
mod tests;
