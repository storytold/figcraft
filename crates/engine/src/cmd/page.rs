//! Pages.

use figcraft_doc::proto::Flow;
use figcraft_doc::{Document, Guide, NodeId, NodeKind};
use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::params::{boolean, color, id, req_id, req_index, req_num, req_string, string};
use crate::{Session, bad, spec};

/// The page chosen to open the file on (`page.setOpening`), when one is: the page flagged
/// `opening`, and when two people chose at once and both pages kept the flag, the one that is also
/// the synced `current_page` (the choice the session took last). A divider never is.
pub(crate) fn opening_choice(doc: &Document) -> Option<NodeId> {
    let chosen = |p: &NodeId| {
        doc.pages.contains(p) && !doc.is_divider(*p) && matches!(doc.node(*p).map(|n| &n.kind), Some(NodeKind::Page { opening: true, .. }))
    };
    doc.current_page.filter(chosen).or_else(|| doc.pages.iter().copied().find(chosen))
}

/// After a page edit: the file keeps a page that isn't a divider, and the canvas shows one when its
/// page was deleted or became a divider: the first at or after index `near` (where that page was),
/// else the last before it, so the pages list stays where it was (#3022).
fn settle(s: &mut Session, cmd: &str, near: usize) -> crate::Result<()> {
    let doc = s.doc()?;
    let page = s.page()?;
    // With no page left that isn't a divider, the canvas's page is always one of these.
    if !doc.pages.contains(&page) || doc.is_divider(page) {
        let (before, after) = doc.pages.split_at(near.min(doc.pages.len()));
        let mut open = after.iter().chain(before.iter().rev()).copied().filter(|p| !doc.is_divider(*p));
        let Some(open) = open.next() else { return Err(bad(cmd, "a file needs a page that isn't a divider")) };
        let ds = s.ds_mut()?;
        ds.page = open;
        ds.selection.clear();
        ds.text_edit = None;
        ds.zoom_to_fit();
    }
    Ok(())
}

/// `page.setBackground`: a colour, or a colour variable the page's background follows in the
/// page's variable mode (#2343). Setting a colour detaches the variable.
fn set_background(s: &mut Session, p: &Value) -> crate::Result<Value> {
    let cmd = "page.setBackground";
    let var = match p.get("color") {
        Some(Value::Object(o)) => match (o.len(), o.get("$var").and_then(Value::as_str)) {
            (1, Some(name)) if !name.is_empty() => Some(name),
            _ => return Err(bad(cmd, "`color`: a `$var` wrapper takes only `$var`, a variable id or name")),
        },
        _ => None,
    };
    let c = if var.is_some() { None } else { Some(color(p, "color").ok_or_else(|| bad(cmd, "`color`: a colour or {$var: variable}"))?) };
    let id = page_target(s, cmd, p)?;
    let doc = s.doc_mut()?;
    match (var, c) {
        (Some(name), _) => {
            let vid = super::variables::resolve_strict(cmd, doc, name)?;
            super::styles::bind_variable(cmd, doc, &[id], "background", Some(&vid))?;
            super::styles::apply_bindings_to(doc, Some(&std::iter::once(id).collect()));
        }
        (None, Some(c)) => {
            super::styles::bind_variable(cmd, doc, &[id], "background", None)?;
            if let NodeKind::Page { background, .. } = &mut doc.get_mut(id)?.kind {
                *background = c;
            }
        }
        (None, None) => {}
    }
    ok()
}

/// The page a command targets: the explicit `id` (which must be a page) or the open page.
fn page_target(s: &Session, cmd: &str, p: &Value) -> crate::Result<NodeId> {
    let target = match p.get("id") {
        None | Some(Value::Null) => s.page()?,
        Some(_) => req_id(cmd, p, "id")?,
    };
    if !s.doc()?.pages.contains(&target) {
        return Err(bad(cmd, format!("{target} is not a page")));
    }
    Ok(target)
}

/// The page and ruler guide commands.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("page.add", "Add page", "{name?} (a name starting with a hyphen adds a divider)", true, |s, p| {
            // An added page takes the current page's colour; the theme only decides new files.
            let current = s.page().ok().and_then(|p| match s.doc().ok()?.node(p)?.kind {
                NodeKind::Page { background, .. } => Some(background),
                _ => None,
            });
            let background = current.unwrap_or_else(|| s.new_page_background());
            let doc = s.doc_mut()?;
            let name = string(p, "name").unwrap_or_else(|| format!("Page {}", doc.pages.len() + 1));
            let id = doc.add_page(&name);
            if let NodeKind::Page { background: b, .. } = &mut doc.get_mut(id)?.kind {
                *b = background;
            }
            if doc.is_divider(id) {
                return Ok(json!({"id": id, "divider": true}));
            }
            let ds = s.ds_mut()?;
            ds.open_page(id);
            ds.selection.clear();
            Ok(json!({"id": id}))
        }),
        spec!("page.select", "Go to page", "{id | index}", false, |s, p| {
            let doc = s.doc()?;
            let id = match id(p, "id") {
                Some(i) => i,
                None => {
                    let k = req_index("page.select", p, "index")?;
                    *doc.pages.get(k).ok_or_else(|| bad("page.select", "no such page"))?
                }
            };
            if !doc.pages.contains(&id) {
                return Err(bad("page.select", format!("{id} is not a page")));
            }
            if doc.is_divider(id) {
                return Err(bad("page.select", "a divider isn't a page to open"));
            }
            let ds = s.ds_mut()?;
            ds.open_page(id);
            ds.selection.clear();
            ds.text_edit = None;
            ok()
        }),
        spec!("page.rename", "Rename page", "{id?, name} (an empty page named with a leading hyphen becomes a divider)", true, |s, p| {
            let name = req_string("page.rename", p, "name")?;
            let id = page_target(s, "page.rename", p)?;
            let doc = s.doc_mut()?;
            doc.get_mut(id)?.name = name;
            let at = doc.pages.iter().position(|p| *p == id).unwrap_or(0);
            settle(s, "page.rename", at)?;
            ok()
        }),
        spec!("page.delete", "Delete page", "{id?}", true, |s, p| {
            let id = page_target(s, "page.delete", p)?;
            let doc = s.doc_mut()?;
            let at = doc.pages.iter().position(|p| *p == id).unwrap_or(0);
            doc.remove(id)?;
            settle(s, "page.delete", at)?;
            ok()
        }),
        spec!("page.duplicate", "Duplicate page", "{id?}", true, |s, p| {
            let src = page_target(s, "page.duplicate", p)?;
            let doc = s.doc_mut()?;
            let name = format!("Copy of {}", doc.get(src)?.name);
            let np = doc.add_page(&name);
            // The copy plays like the page it came from: its timeline settings come along with the
            // layers and their motion.
            if let Some(settings) = doc.timelines.get(&src).copied() {
                doc.timelines.insert(np, settings);
            }
            // One copy with one id map, so navigation between the copied frames points at the copies;
            // then each layer and its copy (also those in sections), so flows can follow their start frames.
            let children = doc.get(src)?.children.clone();
            let copied = doc.duplicate_all_into(&children, np)?;
            let mut copies = Vec::new();
            for (c, copy) in children.iter().zip(&copied) {
                copies.extend(doc.subtree(*c).into_iter().zip(doc.subtree(*copy)));
            }
            // The copy keeps the page's colour, flows (pointing at the copied frames), prototype settings and guides.
            let guides = doc.get(src)?.guides.clone();
            doc.get_mut(np)?.guides = guides;
            if let NodeKind::Page { background, flows, prototype, .. } = doc.get(src)?.kind.clone()
                && let NodeKind::Page { background: b, flows: f, prototype: pr, .. } = &mut doc.get_mut(np)?.kind
            {
                *b = background;
                *f = flows
                    .into_iter()
                    .filter_map(|fl| copies.iter().find(|(old, _)| *old == fl.start).map(|(_, new)| Flow { start: *new, ..fl }))
                    .collect();
                *pr = prototype;
            }
            // Keep the new page right after the source.
            if let Some(si) = doc.pages.iter().position(|x| *x == src) {
                doc.pages.retain(|x| *x != np);
                doc.pages.insert(si + 1, np);
            }
            s.ds_mut()?.page = np;
            Ok(json!({"id": np}))
        }),
        spec!("page.move", "Move page", "{id?, index}", true, |s, p| {
            let k = req_index("page.move", p, "index")?;
            let id = page_target(s, "page.move", p)?;
            let doc = s.doc_mut()?;
            doc.pages.retain(|x| *x != id);
            let k = k.min(doc.pages.len());
            doc.pages.insert(k, id);
            ok()
        }),
        spec!(
            "page.setBackground",
            "Page background",
            "{id?, color (a colour, or {$var: colour variable id or name} to bind it; a colour detaches a bound one)}",
            true,
            set_background
        ),
        spec!(
            "page.setOpening",
            "Set as opening page",
            "{id?} (the page the file opens on, for everyone who opens or joins it; the current page when none is named)",
            true,
            |s, p| {
                // A document property (#1817), so it syncs in a live session and undoes; nobody's
                // own page moves (`page.select` is each viewer's).
                let id = page_target(s, "page.setOpening", p)?;
                if s.doc()?.is_divider(id) {
                    return Err(bad("page.setOpening", "a divider isn't a page to open on"));
                }
                let is_opening = |doc: &Document, p: NodeId| matches!(doc.get(p).map(|n| &n.kind), Ok(NodeKind::Page { opening: true, .. }));
                if s.doc()?.current_page == Some(id) && is_opening(s.doc()?, id) {
                    // Already the opening page: nothing changes, so no undo step.
                    return ok();
                }
                let uid = s.ds()?.uid;
                if s.live_doc(uid) && s.doc()?.current_page == Some(id) {
                    // Only a change syncs, and the page already is the current one (as published,
                    // or someone's choice): it goes out cleared first, on its own and not undoable,
                    // so the choice below reaches the server as a change and, arriving last, wins
                    // over one made at the same time.
                    s.doc_mut()?.current_page = None;
                    s.live_edit(uid, None);
                }
                let doc = s.doc_mut()?;
                doc.current_page = Some(id);
                // The flag lives on the page node (so it syncs with the node's kind): one page has it.
                for page in doc.pages.clone() {
                    let want = page == id;
                    if is_opening(doc, page) != want
                        && let NodeKind::Page { opening, .. } = &mut doc.get_mut(page)?.kind
                    {
                        *opening = want;
                    }
                }
                settle(s, "page.setOpening", 0)?;
                ok()
            }
        ),
        spec!("page.list", "List pages", "{}", false, |s, _| {
            let doc = s.doc()?;
            let cur = s.page()?;
            Ok(Value::Array(
                doc.pages
                    .iter()
                    .filter_map(|p| doc.node(*p))
                    .map(|n| json!({"id": n.id, "name": n.name, "current": n.id == cur, "children": n.children.len(), "divider": doc.is_divider(n.id)}))
                    .collect(),
            ))
        }),
        spec!("guide.add", "Add guide", "{vertical (bool), offset, frame? | page?} → {index}", true, |s, p| {
            let owner = guide_owner(s, "guide.add", p)?;
            let offset = req_num("guide.add", p, "offset")?.clamp(-1e7, 1e7);
            let g = Guide { vertical: boolean(p, "vertical").unwrap_or(true), offset };
            let guides = s.doc_mut()?.get_mut(owner)?.guides_mut();
            if guides.len() >= 10_000 {
                return Err(bad("guide.add", "too many guides"));
            }
            guides.push(g);
            Ok(json!({"index": guides.len() - 1}))
        }),
        spec!("guide.move", "Move guide", "{index, offset, frame? | page?}", true, |s, p| {
            let owner = guide_owner(s, "guide.move", p)?;
            let k = guide_index("guide.move", p)?;
            let offset = req_num("guide.move", p, "offset")?.clamp(-1e7, 1e7);
            s.doc_mut()?.get_mut(owner)?.guides_mut().get_mut(k).ok_or_else(|| bad("guide.move", "no such guide"))?.offset = offset;
            ok()
        }),
        spec!("guide.remove", "Remove guide", "{index?, frame? | page?} (no index: the selected guide)", true, |s, p| {
            let (owner, k) = match p.get("index") {
                None | Some(Value::Null) => s.ds()?.selected_guide().ok_or_else(|| bad("guide.remove", "no guide is selected (pass `index`)"))?,
                Some(_) => (guide_owner(s, "guide.remove", p)?, guide_index("guide.remove", p)?),
            };
            let guides = s.doc_mut()?.get_mut(owner)?.guides_mut();
            if k >= guides.len() {
                return Err(bad("guide.remove", "no such guide"));
            }
            guides.remove(k);
            let ds = s.ds_mut()?;
            match ds.guide {
                Some((o, i)) if o == owner && i == k => ds.guide = None,
                // A later guide of the same owner moves up one place; keep the selection on it.
                Some((o, i)) if o == owner && i > k => ds.guide = Some((o, i - 1)),
                _ => {}
            }
            ok()
        }),
        spec!(
            "guide.select",
            "Select guide",
            "{index?, frame? | page?}  a ruler guide to delete or nudge (deselects layers; no index: none)",
            false,
            |s, p| {
                let picked = match p.get("index") {
                    None | Some(Value::Null) => None,
                    Some(_) => {
                        let owner = guide_owner(s, "guide.select", p)?;
                        let k = guide_index("guide.select", p)?;
                        if k >= s.doc()?.node(owner).map_or(0, |n| n.guides().len()) {
                            return Err(bad("guide.select", "no such guide"));
                        }
                        Some((owner, k))
                    }
                };
                if picked.is_some() {
                    s.set_selection(vec![]);
                }
                let ds = s.ds_mut()?;
                ds.guide = picked;
                ds.revision += 1;
                Ok(match picked {
                    Some((owner, index)) => json!({"owner": owner, "index": index}),
                    None => Value::Null,
                })
            }
        ),
        spec!("guide.clear", "Remove all guides", "{frame? | page?}", true, |s, p| {
            let owner = guide_owner(s, "guide.clear", p)?;
            s.doc_mut()?.get_mut(owner)?.guides_mut().clear();
            ok()
        }),
    ]
}

/// Whose guides a command edits: `frame` (in its own coordinates), else `page`, else the current
/// page.
fn guide_owner(s: &Session, cmd: &str, p: &Value) -> crate::Result<NodeId> {
    let owner = match id(p, "frame") {
        Some(f) => f,
        None => id(p, "page").unwrap_or(s.page()?),
    };
    let doc = s.doc()?;
    match doc.node(owner) {
        Some(_) if crate::guides::keeps_guides(doc, owner) => Ok(owner),
        Some(_) => Err(bad(cmd, "guides go on a page or a top-level frame")),
        None => Err(bad(cmd, "no such page or frame")),
    }
}

/// A guide index from params (never negative).
fn guide_index(cmd: &str, p: &Value) -> crate::Result<usize> {
    req_index(cmd, p, "index")
}
