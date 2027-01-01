//! Library commands: publish this file as a library (to its file, or to a server for the team);
//! enable, use and update other libraries (their components, styles and variables), swap one for
//! another, and see how files use a team library.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use figcraft_doc::{Document, ImportedComponent, ImportedRecord, LibraryLink, LibraryManifest, NodeId, PublishedLibrary, VariableId};
use serde_json::{Value, json};

use figcraft_collab::message::{AssetUsage, FileDetached, LibraryReply, LibraryReq, WeekActions};

use super::CommandSpec;
use crate::library::{
    Pending, Selection, absolute_path, accept_updates, asset_root, default_selection, ensure_asset_guids, find_link, guideline_documents, import,
    import_styles, import_variables, is_remote_variable, listed_links, pending, prune, publish, publishable, published_collections,
    published_variables,
};
use crate::library_builtin::is_builtin_link;
use crate::library_relink::{matches, relink_with, unlinked};
use crate::library_server::{archive, is_mode_key, is_server_link, mode_key, read_archive, shown_path};
use crate::library_swap::{missing_libraries, retained_origins};
use crate::live::{NetReply, NetRequest, PublishOptions};
use crate::params::{boolean, get, id_of, num, req_string, string};
use crate::{EngineError, Result, Session, bad, spec};

/// Longest library description kept (chars).
const MAX_DESCRIPTION: usize = 2000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("libraries.publish", "Publish library…", "{}  (opens the publish form in the Assets panel)", false, |s, _| {
            s.request_ui("panel.libraries", json!({"publish": true}));
            Ok(json!({"ok": true}))
        }),
        spec!(
            "library.publish",
            "Publish library",
            "{description?, include? [component/set ids, style ids, variable collection ids or names: exactly these; refused when it leaves out one the last version offered that `exclude` doesn't name], exclude? [same; also what stops being offered]}  publishes this file's components, component sets, styles and variable collections (by default all but names starting with . or _, or what the last publish offered; variables hidden from publishing stay out unless something published uses them) as a new library version, with the file's Markdown documents as its guidelines (but those whose name starts with . or _); save the file so other files see it",
            true,
            publish_cmd
        ),
        spec!(
            "library.setStickers",
            "Offer as board stickers",
            "{library? (true: every component this file's library publishes is a board sticker), pages? [page ids], stickers? (whether the components on `pages` are board stickers; default true)} → {library, pages}  marks what this file's library offers as stickers in boards' Stamp flyout (board.stickers); publish the library for files using it to see the change. With no params, says what is marked",
            true,
            set_stickers
        ),
        spec!(
            "library.list",
            "List libraries",
            "{assets? (also list each library's components, styles, variable collections and variables, and what this file can publish: a component cut from a library file and pasted here names that library and its component there in `movedFrom` {library, libraryName, component, name}),documents? (also each library's guideline documents, the Markdown document layers it was published with: [{name, markdown}]; from the version this file already has when its server can't be asked)}  → enabled libraries (version, updates, errors), then the built-in ones (`builtin`: shipped with FigCraft, usable in every file without adding them; the first use enables one), `missing`: [{id, assets: [names of the copies this file keeps]}] for each removed library with retained copies, including unused copies pending cleanup (library.swap `from` takes its id), and this file's published library",
            false,
            list
        ),
        spec!(
            "library.publishToServer",
            "Publish library to server",
            "{server? (an edit link of this file on a figcraft-server; omit while this file is in a live session on a server, or give the server's address with its key to keep the file there first), key?, description?, include?, exclude? (as library.publish)}  publishes the library as the next version of the one kept on the server under this file (per-asset versions as library.publish); files that enabled it with a link of the file see the update → {id, version, components, styles, collections, variables, file?, edit?, view? (links when the file was kept there now)}",
            false,
            publish_to_server
        ),
        spec!(
            "library.add",
            "Add library",
            "{path (.figcraft file published as a library, or a share link of a file on a server: a view link is enough; or the file's team-list link, figcraft://join?…&team=1, which keeps no token in the document; or a built-in library's `builtin:` path from library.list)}",
            true,
            add
        ),
        spec!(
            "library.usage",
            "Library usage",
            "{library? (an enabled team library: id, name or link; omit for this file's library on its server), days? (the period insertions and detachments are counted over: 1–365, default 30)}  → what files report: {id, name, instances, detached, detachesKnown (false: the server keeps no detaches), days, insertions, detachments, actionsKnown (false: the server keeps no weekly counts), weeks: [{week (its Monday, seconds since 1970 UTC), insertions, detachments}], periodWeeks: [the Monday of every week the period overlaps, ascending], files: [{name, updated, instances, detached}], components: [{id, name, instances, files, detached, insertions, detachments, weeks}], assetsKnown, assetActionsKnown, styles: [{id, name, type, layers, files, insertions, detachments, weeks}], variables: [{id, name, collection, layers, files, insertions, detachments, weeks}], modes: [{id, name, collection, layers, files, insertions}]}; `detached` is every instance a file has detached, `insertions` and `detachments` those of the weeks in the period, `weeks` one row's week by week (placing, pasting or duplicating an instance credits its component with an insertion. A swap credits the replacement component, and a slot addition credits only the component added to the slot. Applying a style or variable, setting a variable mode on a layer, or pasting or duplicating content using it counts as an insertion for that asset); a mode's `layers` are those that set it; every published component, style and variable is listed, one nobody uses with zeros (a style's or variable's `layers` and `files` are null, unknown, when `assetsKnown` is false)",
            false,
            usage_cmd
        ),
        spec!(
            "library.swap",
            "Swap library",
            "{from (an enabled library: id, name or path; or the id of a removed library with copies retained in this file, from library.list `missing`), to (another enabled library)}  re-points every component instance, style and variable copied from `from` to the published one of the same name in `to` (instances keep their overrides) → {components, styles, variables, unmatched: [names still from `from`], dropped: [names of `from`'s copies nothing used (a component imported but not placed, a variable imported but not bound): removed, not moved], removed (nothing of `from` is used any more: it was removed)}",
            true,
            swap_cmd
        ),
        spec!(
            "library.remove",
            "Remove library",
            "{id (library id, name or path)}  (copies still in use stay; unused ones are dropped)",
            true,
            remove
        ),
        spec!(
            "library.updates",
            "Library updates",
            "{}  → per library with updates, its name, version, release token and the publisher's description of the release, and the components, styles, variable collections and variables with a newer published version, and variables new to a library collection this file extends (listed without an `id`: no copy yet)",
            false,
            updates
        ),
        spec!(
            "library.check",
            "Check team libraries for updates",
            "{library? (an enabled team library: id, name or link; all of this file's when omitted)}  asks their servers for the latest version in the background, and from then on checks them by themselves: opening a file doesn't contact the server of a team library you haven't added or checked → {checking}",
            false,
            check
        ),
        spec!(
            "library.acceptUpdates",
            "Accept library updates",
            "{ids? (library ids, or a map of library id to release token or version; all when omitted)}  a mismatch leaves every update pending; otherwise pulls updated components, styles, variable collections and variables in (instances keep their overrides; bound layers follow)",
            true,
            accept
        ),
        spec!(
            "library.relink",
            "Link instances to library",
            "{library? (an enabled library: id, name or path; all enabled ones when omitted)}  makes each frame an import left for an instance of a library component (it keeps that component's key) an instance of the library's component with that key, copied in (overrides found by comparing values) → {linked, unlinked (frames still waiting: no enabled library has their component), skipped: [{id, name, error}] (enabled libraries that couldn't be read)}",
            true,
            relink_cmd
        ),
        spec!(
            "library.place",
            "Place library component",
            "{library (id, name or path), component (id or name of a published component, set or variant), x?, y? (page point; default the view's centre), version? (place only from this library version), snapshot? (place only from the exact library content this tag names, `cmd::library::snapshot_tag`): either refused, placing nothing, when the library was published again}",
            true,
            place
        ),
        spec!(
            "library.swapAt",
            "Swap instance to library component",
            "{library, component (id or name of a published component, set or variant), x, y (page point), nested?}  copies the component in and swaps the instance there to it (as instance.swapAt)",
            true,
            |s, p| {
                let (_, lib, key) = component_arg(s, "library.swapAt", p)?;
                let map = import(s.doc_mut()?, &lib, &[key], false)?;
                let local = map.get(&key).copied().ok_or_else(|| EngineError::Other("the component didn't import".into()))?;
                super::component::swap_at(s, &with(p, &["x", "y", "nested"], json!({"component": local})))
            }
        ),
        spec!(
            "library.import",
            "Import library component",
            "{library, component}  → {component (local, read-only main to instantiate with instance.create)}",
            true,
            |s, p| {
                let (_, lib, key) = component_arg(s, "library.import", p)?;
                let map = import(s.doc_mut()?, &lib, &[key], false)?;
                let local = map.get(&key).copied().ok_or_else(|| EngineError::Other("the component didn't import".into()))?;
                Ok(json!({"component": local}))
            }
        ),
        spec!(
            "library.applyStyle",
            "Apply library style",
            "{library, style (id or name of a published style), ids?, target? (fill|stroke), clip? (animation styles: this clip id; default every clip of the layers)}  copies the style in (linked, read-only) and applies it",
            true,
            apply_style
        ),
        spec!(
            "library.importVariable",
            "Import library variable",
            "{library, variable (id or name of a published variable)}  → {variable (local, read-only linked copy to use with variable.bind, or as an alias in variable.set)}",
            true,
            |s, p| {
                let (lib, key) = variable_arg(s, "library.importVariable", p, "variable")?;
                Ok(json!({"variable": import_variable(s, &lib, &key)?}))
            }
        ),
        spec!(
            "library.bindVariable",
            "Bind library variable",
            "{library, variable (id or name of a published variable), field (as variable.bind), ids?}  copies the variable in (linked, read-only) and binds it",
            true,
            |s, p| {
                let (lib, key) = variable_arg(s, "library.bindVariable", p, "variable")?;
                let local = import_variable(s, &lib, &key)?;
                super::styles::bind(s, &with(p, &["ids", "id", "field"], json!({"variable": local})))?;
                Ok(json!({"variable": local}))
            }
        ),
        spec!(
            "library.aliasVariable",
            "Alias library variable",
            "{library, alias (id or name of a published variable of the same type), variable (a local variable), mode? (default first)}  copies the library variable in (linked, read-only) and makes the local variable's value an alias of it",
            true,
            alias
        ),
        spec!(
            "library.setVariableMode",
            "Set library variable mode",
            "{library, collection (id or name of a published collection), mode (id or name), ids? (frames; the page when omitted)}  copies the collection in (linked, read-only) and sets its mode on the frames",
            true,
            set_mode
        ),
        spec!(
            "library.extendCollection",
            "Extend library collection",
            "{library, collection (id or name of a published collection), name? (default \"<name> (extended)\")}  → {id}: a collection of this file with the library collection's modes and variables (they follow its updates); override their values per mode with variable.set (variable.resetOverride goes back to the inherited value) and add variables of its own",
            true,
            extend
        ),
    ]
}

/// `base` with `p`'s values of `keys` (those it has).
fn with(p: &Value, keys: &[&str], mut base: Value) -> Value {
    for k in keys {
        if let Some(v) = get(p, k) {
            base[*k] = v.clone();
        }
    }
    base
}

/// An enabled (or built-in) library of the active document (`library` param), read from its file.
pub(crate) fn library(s: &mut Session, cmd: &str, p: &Value) -> Result<(LibraryLink, Arc<PublishedLibrary>)> {
    let key = req_string(cmd, p, "library")?;
    let link = find_link(s.doc()?, &key)
        .cloned()
        .ok_or_else(|| bad(cmd, format!("no enabled library `{key}` (library.list shows them; library.add enables one)")))?;
    let lib = s.load_library(&link.path)?;
    if lib.manifest.id != link.id {
        return Err(EngineError::Other(format!(
            "{} now holds another library (\"{}\"): remove \"{}\" and add the file again",
            shown_path(&link.path),
            lib.manifest.name,
            link.name
        )));
    }
    Ok((link, lib))
}

/// The `library` and published `component` params: (link, library, the component's snapshot id).
fn component_arg(s: &mut Session, cmd: &str, p: &Value) -> Result<(LibraryLink, Arc<PublishedLibrary>, NodeId)> {
    let (link, lib) = library(s, cmd, p)?;
    let v = get(p, "component").ok_or_else(|| bad(cmd, "`component` (id or name) required"))?;
    let m = &lib.manifest;
    let offered = |id: NodeId| asset_root(&lib.doc, id).and_then(|r| m.component(r)).is_some_and(|a| a.published);
    let by_name = || v.as_str().and_then(|t| m.components.iter().find(|a| a.published && a.name == t)).map(|a| a.id);
    let key = id_of(v).filter(|i| offered(*i)).or_else(by_name).ok_or_else(|| bad(cmd, format!("\"{}\" publishes no component {v}", link.name)))?;
    Ok((link, lib, key))
}

/// The `library` and a published variable named by `param` (id, else name): (library, the
/// variable's id in the library).
pub(crate) fn variable_arg(s: &mut Session, cmd: &str, p: &Value, param: &str) -> Result<(Arc<PublishedLibrary>, VariableId)> {
    let (link, lib) = library(s, cmd, p)?;
    let key = req_string(cmd, p, param)?;
    let id = published_variables(&lib).find(|v| v.id == key).or_else(|| published_variables(&lib).find(|v| v.name == key)).map(|v| v.id.clone());
    let id = id.ok_or_else(|| bad(cmd, format!("\"{}\" publishes no variable `{key}`", link.name)))?;
    Ok((lib, id))
}

/// Copy library variable `key` in (with what it aliases); its local id.
pub(crate) fn import_variable(s: &mut Session, lib: &PublishedLibrary, key: &str) -> Result<VariableId> {
    let map = import_variables(s.doc_mut()?, lib, &BTreeSet::from([key.to_string()]), &BTreeSet::new(), false);
    map.variables.get(key).cloned().ok_or_else(|| EngineError::Other("the variable didn't import".into()))
}

fn alias(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.aliasVariable";
    let own = req_string(cmd, p, "variable")?;
    let doc = s.doc()?;
    let kind = doc.variables.get(&own).filter(|v| !is_remote_variable(doc, &v.id)).map(|v| v.kind);
    let kind = kind.ok_or_else(|| bad(cmd, format!("no local variable `{own}`")))?;
    let (lib, key) = variable_arg(s, cmd, p, "alias")?;
    if lib.doc.variables.get_by_id(&key).is_some_and(|v| v.kind != kind) {
        return Err(bad(cmd, "the library variable has another type"));
    }
    let local = import_variable(s, &lib, &key)?;
    super::styles::var_set(s, &with(p, &["variable", "mode"], json!({"value": {"alias": local}})))?;
    Ok(json!({"variable": local}))
}

fn set_mode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.setVariableMode";
    let (link, lib) = library(s, cmd, p)?;
    let key = req_string(cmd, p, "collection")?;
    let coll = published_collections(&lib)
        .find(|c| c.id == key)
        .or_else(|| published_collections(&lib).find(|c| c.name == key))
        .ok_or_else(|| bad(cmd, format!("\"{}\" publishes no variable collection `{key}`", link.name)))?;
    let m = req_string(cmd, p, "mode")?;
    let mode = coll.find_mode(&m).map(|x| x.id.clone()).ok_or_else(|| bad(cmd, "no such mode"))?;
    let key = coll.id.clone();
    let map = import_variables(s.doc_mut()?, &lib, &BTreeSet::new(), &BTreeSet::from([key.clone()]), false);
    let local = map.collections.get(&key).cloned().ok_or_else(|| EngineError::Other("the collection didn't import".into()))?;
    super::styles::set_mode(s, &with(p, &["ids", "id"], json!({"collection": local, "mode": mode})))?;
    Ok(json!({"collection": local}))
}

fn extend(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.extendCollection";
    let (link, lib) = library(s, cmd, p)?;
    let key = req_string(cmd, p, "collection")?;
    let coll = published_collections(&lib)
        .find(|c| c.id == key)
        .or_else(|| published_collections(&lib).find(|c| c.name == key))
        .cloned()
        .ok_or_else(|| bad(cmd, format!("\"{}\" publishes no variable collection `{key}`", link.name)))?;
    let vars: BTreeSet<VariableId> = published_variables(&lib).filter(|v| v.collection == coll.id).map(|v| v.id.clone()).collect();
    let doc = s.doc_mut()?;
    let map = import_variables(doc, &lib, &vars, &BTreeSet::from([coll.id.clone()]), false);
    let parent = map.collections.get(&coll.id).cloned().ok_or_else(|| EngineError::Other("the collection didn't import".into()))?;
    Ok(json!({"id": super::variables::add_extension(doc, parent, &coll.name, p)}))
}

/// What `p` asks `cmd` to publish of `doc` (`include`, else the default after `prev`; less
/// `exclude`) and its description.
fn publish_args(cmd: &str, doc: &Document, p: &Value, prev: Option<&PublishedLibrary>) -> Result<(Selection, Option<String>)> {
    let all = publishable(doc);
    let coll_named = |c: &String, t: &str| doc.variables.collections.iter().any(|x| x.id == *c && x.name == t);
    let count = |s: &Selection| s.components.len() + s.styles.len() + s.collections.len();
    let pick = |key: &str| -> Result<Selection> {
        let mut sel = Selection::default();
        let Some(v) = get(p, key) else { return Ok(sel) };
        let Value::Array(items) = v else {
            return Err(bad(cmd, format!("`{key}` must be an array of component ids and style or variable collection ids or names")));
        };
        for item in items {
            let text = item.as_str().map(str::trim);
            let before = count(&sel);
            if let Some(t) = text.filter(|t| all.styles.iter().any(|x| x == t)) {
                sel.styles.push(t.to_string());
            } else if let Some(t) = text.filter(|t| all.collections.iter().any(|x| x == t)) {
                sel.collections.push(t.to_string());
            } else if let Some(i) = id_of(item).filter(|i| all.components.contains(i)) {
                sel.components.push(i);
            } else if let Some(t) = text {
                sel.components.extend(all.components.iter().filter(|i| doc.node(**i).is_some_and(|n| n.name == t)));
                sel.styles.extend(all.styles.iter().filter(|x| doc.style(x).is_some_and(|y| y.name == t)).cloned());
                sel.collections.extend(all.collections.iter().filter(|c| coll_named(c, t)).cloned());
            }
            if count(&sel) == before {
                return Err(bad(cmd, format!("{item} is not a local component, component set, style or variable collection of this file")));
            }
        }
        Ok(sel)
    };
    let mut sel = if get(p, "include").is_some() { pick("include")? } else { default_selection(doc, prev) };
    let x = pick("exclude")?;
    // An asset the last version offered stops being offered only when `exclude` names it: an
    // `include` that lists one changed component would otherwise take every other component,
    // style and collection out of the library.
    if get(p, "include").is_some()
        && let Some(prev) = prev
    {
        let left_out = withdrawn(doc, &prev.manifest, &all, &sel, &x);
        if !left_out.is_empty() {
            return Err(bad(
                cmd,
                format!(
                    "the last version offered {} that `include` leaves out: add their ids (in brackets) to `include` to keep offering them, or to `exclude` to stop",
                    left_out.join(", ")
                ),
            ));
        }
    }
    sel.components.retain(|c| !x.components.contains(c));
    sel.styles.retain(|s| !x.styles.contains(s));
    sel.collections.retain(|c| !x.collections.contains(c));
    let description = string(p, "description").map(|d| d.trim().chars().take(MAX_DESCRIPTION).collect());
    Ok((sel, description))
}

/// The assets `prev` offered that are still publishable (`all`) and not hidden, but neither `sel`
/// nor `exclude` lists: each `"name" (id)`, its name as `doc` has it now and its id as `include` and
/// `exclude` take it. The id, since a name can be shared or read as a style or collection id.
fn withdrawn(doc: &Document, prev: &LibraryManifest, all: &Selection, sel: &Selection, exclude: &Selection) -> Vec<String> {
    let shown = |name: Option<&str>, id: Value| name.filter(|n| !crate::library::hidden_name(n)).map(|n| format!("\"{n}\" ({id})"));
    let components = prev
        .components
        .iter()
        .filter(|a| a.published && all.components.contains(&a.id) && !sel.components.contains(&a.id) && !exclude.components.contains(&a.id))
        .filter_map(|a| shown(doc.node(a.id).map(|n| n.name.as_str()), json!(a.id.0)));
    let styles = prev
        .styles
        .iter()
        .filter(|st| st.published && all.styles.contains(&st.id) && !sel.styles.contains(&st.id) && !exclude.styles.contains(&st.id))
        .filter_map(|st| shown(doc.style(&st.id).map(|x| x.name.as_str()), json!(st.id)));
    let collections = prev
        .collections
        .iter()
        .filter(|c| c.published && all.collections.contains(&c.id) && !sel.collections.contains(&c.id) && !exclude.collections.contains(&c.id))
        .filter_map(|c| shown(doc.variables.collection_by_id(&c.id).map(|x| x.name.as_str()), json!(c.id)));
    components.chain(styles).chain(collections).collect()
}

/// What a publish answers.
fn published_json(sel: &Selection, lib: &PublishedLibrary) -> Value {
    let m = &lib.manifest;
    json!({
        "id": m.id,
        "version": m.version,
        "components": sel.components.len(),
        "styles": sel.styles.len(),
        "collections": sel.collections.len(),
        "variables": m.variables.iter().filter(|v| v.published).count(),
    })
}

/// `library.setStickers`: mark the whole library, or pages, as offering board stickers.
fn set_stickers(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.setStickers";
    let flag = |key: &str| match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(cmd, format!("`{key}` is true or false"))),
    };
    let (library, on) = (flag("library")?, flag("stickers")?);
    let doc = s.doc()?;
    let pages: Vec<NodeId> = match get(p, "pages") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| id_of(v).filter(|id| doc.pages.contains(id)).ok_or_else(|| bad(cmd, format!("{v} is not a page of this file"))))
            .collect::<Result<_>>()?,
        Some(_) => return Err(bad(cmd, "`pages` is a list of page ids")),
    };
    if on.is_some() && pages.is_empty() {
        return Err(bad(cmd, "`stickers` says what `pages` become: name the pages"));
    }
    let on = on.unwrap_or(true);
    let marks = &doc.libraries.stickers;
    let changed = library.is_some_and(|l| l != marks.library) || pages.iter().any(|pg| marks.pages.contains(pg) != on);
    if changed {
        let marks = &mut s.doc_mut()?.libraries_mut().stickers;
        if let Some(l) = library {
            marks.library = l;
        }
        for pg in pages {
            if on {
                marks.pages.insert(pg);
            } else {
                marks.pages.remove(&pg);
            }
        }
    }
    let doc = s.doc()?;
    let marks = &doc.libraries.stickers;
    // Pages deleted since they were marked are left out.
    let pages: Vec<NodeId> = doc.pages.iter().filter(|pg| marks.pages.contains(pg)).copied().collect();
    Ok(json!({"library": marks.library, "pages": pages}))
}

/// A library publishes from its main file: a branch's edits reach consumers once merged.
fn main_file_only(s: &Session, cmd: &str) -> Result<()> {
    if s.ds()?.branch_of.is_some() {
        return Err(EngineError::Disabled(cmd.into(), "this tab is a branch: merge it into the main file, then publish from there".into()));
    }
    Ok(())
}

fn publish_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    main_file_only(s, "library.publish")?;
    let mut doc = s.doc()?.clone();
    let stamped = ensure_asset_guids(&mut doc);
    let prev = doc.published.clone();
    let (sel, description) = publish_args("library.publish", &doc, p, prev.as_deref())?;
    let lib = publish(&doc, prev.as_deref(), &sel, description, s.ds()?.uid)?;
    let out = published_json(&sel, &lib);
    let d = s.doc_mut()?;
    if stamped {
        for st in &mut d.styles {
            if st.guid.is_zero()
                && let Some(src) = doc.style(&st.id)
            {
                st.guid = src.guid;
            }
        }
        for c in &mut d.variables.collections {
            if c.guid.is_zero()
                && let Some(src) = doc.variables.collection_by_id(&c.id)
            {
                c.guid = src.guid;
            }
        }
    }
    d.published = Some(Arc::new(lib));
    Ok(out)
}

/// A library request's answer that isn't the one expected.
fn unexpected(r: &LibraryReply) -> EngineError {
    EngineError::Other(format!("the server answered {r:?}"))
}

fn publish_to_server(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.publishToServer";
    main_file_only(s, cmd)?;
    let key = string(p, "key").map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    let server = string(p, "server").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let (doc, uid) = s.ds().map(|ds| (ds.doc.clone(), ds.uid))?;
    let mut kept = None;
    let link = match server {
        // The server's address with its key: the file is kept there first.
        Some(server) if key.is_some() || (server.contains("key=") && !server.contains("token=")) => {
            let opts = PublishOptions { server, key, name: doc.name.clone(), me: String::new(), doc: doc.clone(), share: false, expires: None };
            let file = match s.net(NetRequest::Upload(opts))?.0 {
                NetReply::Upload(r) => r.map_err(|e| bad(cmd, e))?,
                _ => return Err(EngineError::Other("the server answered something else".into())),
            };
            let edit = file.edit.clone();
            kept = Some(file);
            edit
        }
        Some(link) => link,
        None => s.server_link().ok_or_else(|| {
            bad(cmd, "give `server` (an edit link of this file on a server, or the server's address with its key), or publish this file to a server first (Share ▸ Publish to server…)")
        })?,
    };
    // The server's version is the one to follow (others may have published since).
    let current = match s.library_request(&link, LibraryReq::Fetch { have: None, usage: None })? {
        LibraryReply::Library { archive, .. } => Some(read_archive(&archive).map_err(EngineError::Other)?),
        LibraryReply::Empty => None,
        other => return Err(unexpected(&other)),
    };
    let mut doc = (*doc).clone();
    let _ = ensure_asset_guids(&mut doc);
    let prev = current.as_ref().or(doc.published.as_deref());
    let (sel, description) = publish_args(cmd, &doc, p, prev)?;
    let lib = match (publish(&doc, prev, &sel, description, uid), &doc.published) {
        (Ok(lib), _) => lib,
        // This file's library as last published here, not on the server yet: as it is.
        (Err(_), Some(own)) if current.is_none() && !sel.is_empty() => (**own).clone(),
        (Err(e), _) => return Err(e),
    };
    let lib = match s.library_exchange(&link, LibraryReq::Publish { archive: archive(&lib)? })? {
        // Run again in the background: what the server keeps is what went out then (a new copy
        // differs at least in its time). Stamp tokens from this uploaded snapshot, never from
        // the replayed pass's freshly minted ones.
        (LibraryReply::Published { .. }, Some(LibraryReq::Publish { archive })) => read_archive(&archive).map_err(EngineError::Other)?,
        (LibraryReply::Published { .. }, _) => lib,
        (other, _) => return Err(unexpected(&other)),
    };
    let mut out = published_json(&sel, &lib);
    let editable = s.live_read_only(uid).is_none();
    if editable && let Some(ds) = s.docs.iter_mut().find(|d| d.uid == uid) {
        let excluded = lib.doc.libraries.publish_excluded.as_ref();
        let need_styles: Vec<(String, figcraft_doc::NodeGuid)> = lib
            .doc
            .styles
            .iter()
            .filter(|st| !st.guid.is_zero())
            .map(|st| (st.id.clone(), st.guid))
            .chain(excluded.into_iter().flat_map(|e| e.style_guids.iter().map(|(id, g)| (id.clone(), *g))))
            .filter(|(id, _)| ds.doc.style(id).is_some_and(|st| st.guid.is_zero()))
            .collect();
        let need_colls: Vec<(String, figcraft_doc::NodeGuid)> = lib
            .doc
            .variables
            .collections
            .iter()
            .filter(|c| !c.guid.is_zero())
            .map(|c| (c.id.clone(), c.guid))
            .chain(excluded.into_iter().flat_map(|e| e.collection_guids.iter().map(|(id, g)| (id.clone(), *g))))
            .filter(|(id, _)| ds.doc.variables.collection_by_id(id).is_some_and(|c| c.guid.is_zero()))
            .collect();
        if !need_styles.is_empty() || !need_colls.is_empty() {
            let d = Arc::make_mut(&mut ds.doc);
            for (id, guid) in need_styles {
                if let Some(st) = d.styles.iter_mut().find(|st| st.id == id && st.guid.is_zero()) {
                    st.guid = guid;
                }
            }
            for (id, guid) in need_colls {
                if let Some(c) = d.variables.collections.iter_mut().find(|c| c.id == id && c.guid.is_zero()) {
                    c.guid = guid;
                }
            }
        }
    }
    s.invalidate_library_in_flight(&link);
    s.live.library_fetching.remove(&link);
    s.live.library_notices.retain(|(l, _)| l != &link);
    s.libraries.insert(&link, Ok(Arc::new(lib)));
    if let Some(f) = kept {
        out["file"] = json!(f.file);
        out["edit"] = json!(f.edit);
        out["view"] = json!(f.view);
    }
    Ok(out)
}

fn usage_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.usage";
    let link = match string(p, "library") {
        Some(key) => {
            let l = find_link(s.doc()?, &key).ok_or_else(|| bad(cmd, format!("no enabled library `{key}`")))?;
            if !is_server_link(&l.path) {
                return Err(bad(cmd, format!("\"{}\" is a library file, not a team library: only a server knows which files use it", l.name)));
            }
            l.path.clone()
        }
        None => s.server_link().ok_or_else(|| bad(cmd, "name an enabled team library, or open this file from its server"))?,
    };
    let files = match s.library_request(&link, LibraryReq::Usage)? {
        LibraryReply::Usage(f) => f,
        other => return Err(unexpected(&other)),
    };
    let detached = detach_reports(s.library_request(&link, LibraryReq::Detached))?;
    let assets = asset_reports(s.library_request(&link, LibraryReq::Assets))?;
    let days = num(p, "days").filter(|d| d.is_finite()).map_or(30, |d| d.round().clamp(1.0, 365.0) as u64);
    // Weeks overlapping the period; a server from before weekly counts refuses the request.
    let since = crate::cmd::comment::now_secs().saturating_sub(days * 86_400);
    let weeks = match s.library_request(&link, LibraryReq::Actions) {
        Ok(LibraryReply::Actions(w)) => Some(w.into_iter().filter(|w| w.week.saturating_add(7 * 86_400) > since).collect::<Vec<_>>()),
        Err(EngineError::Waiting) => return Err(EngineError::Waiting),
        _ => None,
    };
    let asset_weeks = asset_week_rows(s, &link, since)?;
    let asset_actions = asset_period(asset_weeks.as_deref().unwrap_or_default());
    let asset_by_week = weeks_by_row(asset_weeks.iter().flatten().map(|w| (w.component.as_str(), w.week, w.insertions, w.detachments)));
    // The server's current inventory (others may have published since), asked without a usage
    // report: checking usage is read-only, including from the publisher's own file.
    let have = s.libraries.cached(&link).and_then(|r| r.ok()).map(|lib| lib.manifest.version);
    let reply = match s.library_request(&link, LibraryReq::Fetch { have, usage: None }) {
        Err(EngineError::Waiting) => return Err(EngineError::Waiting),
        // A refused fetch keeps the last library fetched in use (`take_library`).
        reply => reply.map_err(|e| e.to_string()),
    };
    let lib = s.take_library(&link, reply).map_err(EngineError::Other)?;
    let m = &lib.manifest;
    let component_names: HashMap<_, _> = m.components.iter().map(|a| (a.id, &a.name)).collect();
    let styles: HashMap<_, _> = m.styles.iter().map(|s| (s.id.as_str(), s)).collect();
    let variables: HashMap<_, _> = m.variables.iter().map(|v| (v.id.as_str(), v)).collect();
    let collection_names: HashMap<_, _> = m.collections.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect();
    let modes = snapshot_modes(&lib, &collection_names);
    // The variables' reports, or (`modes`) their variable modes'.
    let reported = |modes: bool| assets.iter().flatten().flat_map(|a| &a.variables).filter(move |(id, _)| is_mode_key(id) == modes);
    // Component → (instances, files using it, instances detached).
    let mut per: std::collections::BTreeMap<NodeId, (u64, u64, u64)> = std::collections::BTreeMap::new();
    let mut rows = Vec::new();
    for f in &files {
        let mut n = 0u64;
        for (c, k) in &f.usage.components {
            let e = per.entry(*c).or_default();
            e.0 += u64::from(*k);
            e.1 += 1;
            n += u64::from(*k);
        }
        let gone = detached.iter().flatten().filter(|d| d.detached.file == f.usage.file).flat_map(|d| &d.detached.components);
        rows.push(json!({"name": f.usage.file, "updated": f.updated, "instances": n, "detached": gone.map(|(_, k)| u64::from(*k)).sum::<u64>()}));
    }
    for (c, k) in detached.iter().flatten().flat_map(|d| &d.detached.components) {
        per.entry(*c).or_default().2 += u64::from(*k);
    }
    let actions = period_actions(weeks.as_deref().unwrap_or_default());
    let by_week = weeks_by_row(weeks.iter().flatten().map(|w| (w.component, w.week, w.insertions, w.detachments)));
    // Every published component, the ones nobody uses with zero.
    for c in actions.per.keys().copied().chain(m.components.iter().filter(|a| a.published).map(|a| a.id)) {
        per.entry(c).or_default();
    }
    let mut comps: Vec<(NodeId, (u64, u64, u64))> = per.into_iter().collect();
    comps.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(b.1.2.cmp(&a.1.2)).then(a.0.cmp(&b.0)));
    let components: Vec<Value> = comps
        .iter()
        .map(|(c, (n, f, d))| {
            let (ins, det) = actions.per.get(c).copied().unwrap_or_default();
            let w = by_week.get(c).cloned().unwrap_or_default();
            json!({"id": c, "name": component_names.get(c), "instances": n, "files": f, "detached": d, "insertions": ins, "detachments": det, "weeks": w})
        })
        .collect();
    Ok(json!({
        "id": m.id,
        "name": m.name,
        "instances": comps.iter().map(|c| c.1.0).sum::<u64>(),
        "detached": comps.iter().map(|c| c.1.2).sum::<u64>(),
        "detachesKnown": detached.is_some(),
        "days": days,
        "insertions": actions.insertions,
        "detachments": actions.detachments,
        "actionsKnown": weeks.is_some(),
        "weeks": actions.weeks,
        "periodWeeks": period_weeks(since, crate::cmd::comment::now_secs()),
        "files": rows,
        "components": components,
        "assetsKnown": assets.is_some(),
        "assetActionsKnown": asset_weeks.is_some(),
        "styles": unreported(assets.is_some(), asset_rows(
            assets.iter().flatten().flat_map(|a| &a.styles),
            m.styles.iter().filter(|x| x.published).map(|x| x.id.as_str()),
            (&asset_actions, &asset_by_week),
            |id| styles.get(id).map(|x| json!({"name": x.name, "type": x.kind})),
        )),
        "variables": unreported(assets.is_some(), asset_rows(
            reported(false),
            m.variables.iter().filter(|x| x.published).map(|x| x.id.as_str()),
            (&asset_actions, &asset_by_week),
            |id| {
                let v = variables.get(id)?;
                Some(json!({"name": v.name, "collection": collection_names.get(v.collection.as_str())}))
            },
        )),
        "modes": mode_rows(asset_rows(reported(true), std::iter::empty(), (&asset_actions, &asset_by_week), |id| modes.get(id).cloned())),
    }))
}

/// The styles' and variables' weeks overlapping a period from `since`; `None` from a server from
/// before them.
fn asset_week_rows(s: &mut Session, link: &str, since: u64) -> Result<Option<Vec<WeekActions<String>>>> {
    match s.library_request(link, LibraryReq::AssetActions) {
        Ok(LibraryReply::AssetActions(w)) => Ok(Some(w.into_iter().filter(|w| w.week.saturating_add(7 * 86_400) > since).collect())),
        Err(EngineError::Waiting) => Err(EngineError::Waiting),
        _ => Ok(None),
    }
}

/// Each style's or variable's insertions and detachments in `weeks`.
fn asset_period(weeks: &[WeekActions<String>]) -> std::collections::BTreeMap<&str, (u64, u64)> {
    let mut per = std::collections::BTreeMap::<&str, (u64, u64)>::new();
    for w in weeks {
        let e = per.entry(&w.component).or_default();
        e.0 += u64::from(w.insertions);
        e.1 += u64::from(w.detachments);
    }
    per
}

/// Each component's, style's or variable's insertions and detachments week by week (ascending),
/// from `(key, week, insertions, detachments)` rows; only the weeks with any.
fn weeks_by_row<K: Ord>(rows: impl Iterator<Item = (K, u64, u32, u32)>) -> std::collections::BTreeMap<K, Vec<Value>> {
    let mut per = std::collections::BTreeMap::<K, std::collections::BTreeMap<u64, (u64, u64)>>::new();
    for (key, week, ins, det) in rows {
        let e = per.entry(key).or_default().entry(week).or_default();
        e.0 += u64::from(ins);
        e.1 += u64::from(det);
    }
    let weeks = |w: std::collections::BTreeMap<u64, (u64, u64)>| -> Vec<Value> {
        w.into_iter().map(|(week, (i, d))| json!({"week": week, "insertions": i, "detachments": d})).collect()
    };
    per.into_iter().map(|(k, w)| (k, weeks(w))).collect()
}

/// The start of the week `t` falls in (seconds since 1970 UTC, a Monday at 00:00), as the server
/// keeps weeks.
fn week_of(t: u64) -> u64 {
    let Some(at) = i64::try_from(t).ok().and_then(|t| chrono::DateTime::from_timestamp(t, 0)) else {
        return t;
    };
    let monday = at.date_naive().week(chrono::Weekday::Mon).first_day();
    monday.and_time(chrono::NaiveTime::MIN).and_utc().timestamp().try_into().unwrap_or(0)
}

/// The Mondays of the weeks a period from `since` to `now` overlaps, ascending: the weeks a chart
/// of it shows, those without counts too.
fn period_weeks(since: u64, now: u64) -> Vec<u64> {
    let (first, last) = (week_of(since), week_of(now));
    (0..=54u64).map(|i| first + i * 7 * 86_400).take_while(|w| *w <= last).collect()
}

/// Each style's, variable's or variable mode's period totals and its weeks ([`asset_period`],
/// [`weeks_by_row`]).
type AssetActions<'a, 'b> = (&'b std::collections::BTreeMap<&'a str, (u64, u64)>, &'b std::collections::BTreeMap<&'a str, Vec<Value>>);

/// The variable modes of library `lib`'s collections by their reported keys
/// ([`mode_key`]), each with its name and its collection's.
fn snapshot_modes(lib: &PublishedLibrary, names: &HashMap<&str, &str>) -> HashMap<String, Value> {
    let collections = lib.doc.variables.collections.iter().filter_map(|c| Some((c, names.get(c.id.as_str())?)));
    collections.flat_map(|(c, named)| c.modes.iter().map(move |x| (mode_key(&c.id, &x.id), json!({"name": x.name, "collection": named})))).collect()
}

/// Style or variable rows of [`asset_rows`] from a server that keeps no reports of them
/// (`known` false): their `layers` and `files` are unknown (`null`), not zero.
fn unreported(known: bool, mut rows: Vec<Value>) -> Vec<Value> {
    if !known {
        for r in &mut rows {
            (r["layers"], r["files"]) = (Value::Null, Value::Null);
        }
    }
    rows
}

/// Variable mode rows of [`asset_rows`]: a mode is set, never detached, so they have no
/// detachments (nor the weeks charted for styles and variables).
fn mode_rows(mut rows: Vec<Value>) -> Vec<Value> {
    for r in rows.iter_mut().filter_map(Value::as_object_mut) {
        r.remove("detachments");
        r.remove("weeks");
    }
    rows
}

/// The style, variable or variable mode reports' totals (each file's count of one), the most used
/// first: each one's `id`, `layers`, `files`, `insertions` and `detachments` in the period and
/// their `weeks`, with what `describe` says of it (nothing for one no longer published). One only
/// inserted or detached is listed too, when it's of this kind, and every `published` one, nothing
/// reported of it a zero.
fn asset_rows<'a>(
    reports: impl Iterator<Item = &'a (String, u32)>,
    published: impl Iterator<Item = &'a str>,
    (actions, weeks): AssetActions<'_, '_>,
    describe: impl Fn(&str) -> Option<Value>,
) -> Vec<Value> {
    let mut per = std::collections::BTreeMap::<&str, (u64, u64)>::new();
    for id in published {
        per.entry(id).or_default();
    }
    for (id, n) in reports {
        let e = per.entry(id).or_default();
        e.0 += u64::from(*n);
        e.1 += 1;
    }
    for id in actions.keys().filter(|id| describe(id).is_some()) {
        per.entry(id).or_default();
    }
    let mut rows: Vec<_> = per.into_iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1.0));
    let row = |(id, (layers, files)): (&str, (u64, u64))| {
        let mut r = describe(id).unwrap_or_else(|| json!({}));
        let (insertions, detachments) = actions.get(id).copied().unwrap_or_default();
        (r["id"], r["layers"], r["files"]) = (json!(id), json!(layers), json!(files));
        (r["insertions"], r["detachments"]) = (json!(insertions), json!(detachments));
        r["weeks"] = json!(weeks.get(id).cloned().unwrap_or_default());
        r
    };
    rows.into_iter().map(row).collect()
}

/// The style and variable reports, `None` from a server from before them.
fn asset_reports(reply: Result<LibraryReply>) -> Result<Option<Vec<AssetUsage>>> {
    match reply {
        Ok(LibraryReply::Assets(a)) => Ok(Some(a)),
        Err(EngineError::Waiting) => Err(EngineError::Waiting),
        _ => Ok(None),
    }
}

/// A period's insertions and detachments: per component, in all, and week by week (ascending).
struct PeriodActions {
    per: std::collections::BTreeMap<NodeId, (u64, u64)>,
    insertions: u64,
    detachments: u64,
    weeks: Vec<Value>,
}

fn period_actions(rows: &[WeekActions]) -> PeriodActions {
    let mut per: std::collections::BTreeMap<NodeId, (u64, u64)> = std::collections::BTreeMap::new();
    let mut weeks: std::collections::BTreeMap<u64, (u64, u64)> = std::collections::BTreeMap::new();
    for r in rows {
        let (ins, det) = (u64::from(r.insertions), u64::from(r.detachments));
        for e in [per.entry(r.component).or_default(), weeks.entry(r.week).or_default()] {
            e.0 += ins;
            e.1 += det;
        }
    }
    PeriodActions {
        insertions: per.values().map(|v| v.0).sum(),
        detachments: per.values().map(|v| v.1).sum(),
        weeks: weeks.into_iter().map(|(week, (i, d))| json!({"week": week, "insertions": i, "detachments": d})).collect(),
        per,
    }
}

/// The detach reports a server keeps; `None` from a server from before they were kept (it refuses
/// the request). Waiting for the answer is still waiting.
fn detach_reports(reply: Result<LibraryReply>) -> Result<Option<Vec<FileDetached>>> {
    match reply {
        Ok(LibraryReply::Detached(d)) => Ok(Some(d)),
        Err(EngineError::Waiting) => Err(EngineError::Waiting),
        _ => Ok(None),
    }
}

fn swap_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.swap";
    let key = req_string(cmd, p, "from")?;
    let doc = s.doc()?;
    let from = if retained_origins(doc).any(|id| id == key) {
        key
    } else {
        find_link(doc, &key).ok_or_else(|| bad(cmd, format!("no enabled or retained library `{key}` (library.list `missing`)")))?.id.clone()
    };
    let to = req_string(cmd, p, "to")?;
    let (link, lib) = library(s, cmd, &json!({"library": to}))?;
    if link.id == from {
        return Err(bad(cmd, "`from` and `to` are the same library"));
    }
    let r = crate::library_swap::swap_library(s.doc_mut()?, &from, &lib)?;
    Ok(
        json!({"components": r.components, "styles": r.styles, "variables": r.variables, "unmatched": r.unmatched, "dropped": r.dropped, "removed": r.removed}),
    )
}

fn assets_json(lib: &PublishedLibrary) -> Value {
    let m = &lib.manifest;
    let modes =
        |c: &str| lib.doc.variables.collection_by_id(c).map(|c| c.modes.iter().map(|x| json!({"id": x.id, "name": x.name})).collect::<Vec<_>>());
    json!({
        "components": m.components.iter().filter(|a| a.published).map(|a| json!({"id": a.id, "name": a.name, "set": a.set, "version": a.version})).collect::<Vec<_>>(),
        "styles": m.styles.iter().filter(|x| x.published).map(|x| json!({"id": x.id, "name": x.name, "type": x.kind, "version": x.version})).collect::<Vec<_>>(),
        "collections": m.collections.iter().filter(|x| x.published).map(|x| json!({"id": x.id, "name": x.name, "modes": modes(&x.id), "version": x.version})).collect::<Vec<_>>(),
        "variables": m.variables.iter().filter(|x| x.published).map(|x| json!({"id": x.id, "name": x.name, "type": x.kind, "collection": x.collection, "version": x.version})).collect::<Vec<_>>(),
    })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let with_assets = boolean(p, "assets").unwrap_or(false);
    let with_documents = boolean(p, "documents").unwrap_or(false);
    let links: Vec<LibraryLink> = listed_links(s.doc()?).cloned().collect();
    let mut out = Vec::new();
    for l in links {
        let mut e = json!({"id": l.id, "name": l.name, "path": l.path, "server": is_server_link(&l.path), "builtin": is_builtin_link(&l.path), "seenVersion": l.version});
        match s.fetch_library(&l.path, true) {
            Ok(lib) if lib.manifest.id == l.id => {
                e["version"] = json!(lib.manifest.version);
                e["description"] = json!(lib.manifest.description);
                e["updates"] = json!(pending(s.doc()?, &lib).count());
                if with_assets && let (Value::Object(e), Value::Object(a)) = (&mut e, assets_json(&lib)) {
                    e.extend(a);
                }
            }
            Ok(lib) => e["error"] = json!(format!("the file now holds another library (\"{}\")", lib.manifest.name)),
            Err(err) => e["error"] = json!(err.to_string()),
        }
        // From the version this file already has when its server can't be asked for a newer one
        // (confined to automation roots, offline).
        if with_documents
            && let Ok(lib) = s.load_library(&l.path)
            && lib.manifest.id == l.id
        {
            e["documents"] = guideline_documents(&lib.doc).map(|(n, md)| json!({"name": n.name, "markdown": md})).collect();
        }
        out.push(e);
    }
    let doc = s.doc()?;
    let published = doc.published.as_ref().map(|lib| {
        let m = &lib.manifest;
        let mut v = json!({"id": m.id, "name": m.name, "version": m.version, "description": m.description, "time": m.time,
            "components": m.components.iter().filter(|a| a.published).count(), "styles": m.styles.iter().filter(|x| x.published).count(),
            "collections": m.collections.iter().filter(|x| x.published).count(), "variables": m.variables.iter().filter(|x| x.published).count()});
        if with_assets {
            v["assets"] = assets_json(lib);
        }
        v
    });
    let missing: Vec<Value> =
        missing_libraries(doc).map(|(id, assets)| json!({"id": id, "assets": assets.iter().map(ToString::to_string).collect::<Vec<_>>()})).collect();
    let mut res = json!({"libraries": out, "missing": missing, "published": published});
    if with_assets {
        let (def, all) = (default_selection(doc, doc.published.as_deref()), publishable(doc));
        let component = |c: &NodeId, name: &str| {
            let mut v = json!({"id": c, "name": name, "selected": def.components.contains(c)});
            if let Some(m) = doc.libraries.moved_from(*c) {
                v["movedFrom"] = json!({"library": m.library, "libraryName": m.library_name, "component": m.key, "name": m.name});
            }
            v
        };
        res["publishable"] = json!({
            "components": all.components.iter().filter_map(|c| doc.node(*c).map(|n| component(c, &n.name))).collect::<Vec<_>>(),
            "styles": all.styles.iter().filter_map(|x| doc.style(x).map(|st| json!({"id": st.id, "name": st.name, "selected": def.styles.contains(x)}))).collect::<Vec<_>>(),
            "collections": all.collections.iter().filter_map(|x| doc.variables.collection_by_id(x).map(|c| json!({"id": c.id, "name": c.name, "selected": def.collections.contains(x)}))).collect::<Vec<_>>(),
        });
    }
    Ok(res)
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.add";
    let raw = req_string(cmd, p, "path")?;
    let path = if is_server_link(&raw) || is_builtin_link(raw.trim()) { raw.trim().to_string() } else { absolute_path(raw.trim()) };
    let lib = s.load_library(&path)?;
    if is_server_link(&path) {
        // Added by you: its server may be checked for updates from now on (#1097).
        s.allow_library(&path);
    }
    let m = &lib.manifest;
    let doc = s.doc()?;
    if doc.published.as_ref().is_some_and(|me| me.manifest.id == m.id) {
        return Err(EngineError::Disabled(cmd.into(), format!("this file is the library \"{}\"", m.name)));
    }
    let unchanged = doc.libraries.link(&m.id).is_some_and(|l| l.path == path && l.name == m.name);
    if !unchanged {
        let libs = s.doc_mut()?.libraries_mut();
        match libs.enabled.iter_mut().find(|l| l.id == m.id) {
            // The same library from another place (the file moved): follow it.
            Some(l) => {
                l.path = path.clone();
                l.name = m.name.clone();
            }
            None => libs.enabled.push(LibraryLink {
                id: m.id.clone(),
                name: m.name.clone(),
                path: path.clone(),
                version: m.version,
                relative: String::new(),
            }),
        }
    }
    let mut out = assets_json(&lib);
    out["id"] = json!(m.id);
    out["name"] = json!(m.name);
    out["version"] = json!(m.version);
    out["path"] = json!(path);
    Ok(out)
}

/// `library.check`: the user lets this file's team libraries (or one) be checked; they are asked now.
fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let links = check_targets(s.doc()?, p)?;
    check_links(s, &links, false)
}

/// The share links `library.check {library?}` checks in `doc`: that enabled team library, or all of them.
pub(crate) fn check_targets(doc: &Document, p: &Value) -> Result<Vec<String>> {
    let cmd = "library.check";
    Ok(match string(p, "library") {
        Some(key) => {
            let l = find_link(doc, &key).ok_or_else(|| bad(cmd, format!("no enabled library `{key}` (library.list shows them)")))?;
            if !is_server_link(&l.path) {
                return Err(bad(cmd, format!("`{key}` is a library file, not a team library on a server")));
            }
            vec![l.path.clone()]
        }
        None => doc.libraries.enabled.iter().filter(|l| is_server_link(&l.path)).map(|l| l.path.clone()).collect(),
    })
}

/// Lets team libraries `links` be checked from now on and asks their servers now (with `only`,
/// those alone; else every library checked before too) → `{checking}`.
pub(crate) fn check_links(s: &mut Session, links: &[String], only: bool) -> Result<Value> {
    let cmd = "library.check";
    // Confined to automation roots, nothing is checked (#1095): say so, and don't remember the
    // libraries as yours either.
    if let (false, Some(why)) = (links.is_empty(), crate::file_access::network_refused()) {
        return Err(EngineError::Disabled(cmd.to_string(), why));
    }
    for l in links {
        s.allow_library(l);
    }
    s.refresh_libraries(only.then_some(links));
    Ok(json!({"checking": links.len()}))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.remove";
    let key = req_string(cmd, p, "id")?;
    let id = find_link(s.doc()?, &key).map(|l| l.id.clone()).ok_or_else(|| bad(cmd, format!("no enabled library `{key}`")))?;
    let doc = s.doc_mut()?;
    doc.libraries_mut().enabled.retain(|l| l.id != id);
    prune(doc, &id)?;
    Ok(json!({"removed": id}))
}

fn updates(s: &mut Session, _p: &Value) -> Result<Value> {
    let links = s.doc()?.libraries.enabled.clone();
    let (mut out, mut errors, mut count) = (Vec::new(), Vec::new(), 0);
    for l in links {
        let lib = match s.fetch_library(&l.path, true) {
            Ok(lib) if lib.manifest.id == l.id => lib,
            Ok(_) => {
                errors.push(json!({"id": l.id, "name": l.name, "error": "the file now holds another library"}));
                continue;
            }
            Err(e) => {
                errors.push(json!({"id": l.id, "name": l.name, "error": e.to_string()}));
                continue;
            }
        };
        let p = pending(s.doc()?, &lib);
        if p.is_empty() {
            continue;
        }
        count += p.count();
        let m = &lib.manifest;
        let name = |r: &ImportedComponent| m.component(r.key).map(|a| a.name.clone()).unwrap_or_default();
        let rows = |list: &[ImportedRecord], name: &dyn Fn(&str) -> Option<String>| {
            // A variable new to an extended collection has no copy yet: no `id`.
            list.iter().map(|r| json!({"id": (!r.local.is_empty()).then_some(&r.local), "key": r.key, "name": name(&r.key)})).collect::<Vec<_>>()
        };
        out.push(json!({
            "id": l.id,
            "name": m.name,
            "version": m.version,
            "release": crate::library::release_token(&lib)?,
            "description": m.description,
            "components": p.components.iter().map(|r| json!({"id": r.root, "key": r.key, "name": name(r)})).collect::<Vec<_>>(),
            "styles": rows(&p.styles, &|k| m.style(k).map(|x| x.name.clone())),
            "collections": rows(&p.collections, &|k| m.collection(k).map(|x| x.name.clone())),
            "variables": rows(&p.variables, &|k| m.variable(k).map(|x| x.name.clone())),
        }));
    }
    Ok(json!({"count": count, "libraries": out, "errors": errors}))
}

fn accept(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.acceptUpdates";
    let ids = get(p, "ids");
    let named: Option<Vec<String>> = match ids {
        Some(Value::Object(versions)) => Some(versions.keys().cloned().collect()),
        Some(Value::Array(a)) => Some(a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()),
        Some(Value::String(one)) => Some(vec![one.clone()]),
        Some(_) => return Err(bad(cmd, "`ids` must contain library ids or map ids to release tokens or versions")),
        None => None,
    };
    let links: Vec<LibraryLink> = match &named {
        Some(keys) => keys
            .iter()
            .map(|k| {
                find_link(s.doc()?, k)
                    .filter(|l| !matches!(ids, Some(Value::Object(_))) || l.id == *k)
                    .cloned()
                    .ok_or_else(|| bad(cmd, format!("no enabled library `{k}`")))
            })
            .collect::<Result<_>>()?,
        None => s.doc()?.libraries.enabled.clone(),
    };
    let (mut done, mut skipped) = (Pending::default(), Vec::new());
    let mut apply = |doc: &mut Document, lib: &PublishedLibrary| -> Result<()> {
        let p = accept_updates(doc, lib)?;
        done.components.extend(p.components);
        done.styles.extend(p.styles);
        done.collections.extend(p.collections);
        done.variables.extend(p.variables);
        Ok(())
    };
    let mut snapshots = Vec::new();
    for l in links {
        let lib = match library(s, cmd, &json!({"library": l.id})) {
            Ok((_, lib)) => lib,
            Err(e) if named.is_none() => {
                skipped.push(json!({"id": l.id, "name": l.name, "error": e.to_string()}));
                continue;
            }
            Err(e) => return Err(e),
        };
        if let Some(Value::Object(versions)) = ids {
            let reviewed = &versions[&l.id];
            let matches = match reviewed {
                Value::String(token) => crate::library::release_token(&lib)? == *token,
                Value::Number(n) => n.as_u64() == Some(lib.manifest.version),
                _ => return Err(bad(cmd, "expected a library id mapped to a release token or version")),
            };
            if !matches {
                return Err(bad(cmd, format!("{} changed. Review the latest release before updating.", lib.manifest.name)));
            }
            snapshots.push(lib);
        } else {
            apply(s.doc_mut()?, &lib)?;
        }
    }
    for lib in snapshots {
        apply(s.doc_mut()?, &lib)?;
    }
    Ok(json!({
        "components": done.components.len(),
        "styles": done.styles.len(),
        "collections": done.collections.len(),
        "variables": done.variables.len(),
        "skipped": skipped,
    }))
}

fn relink_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.relink";
    let named = string(p, "library");
    let links: Vec<LibraryLink> = match &named {
        Some(k) => vec![find_link(s.doc()?, k).cloned().ok_or_else(|| bad(cmd, format!("no enabled library `{k}` (library.add enables one)")))?],
        None if s.doc()?.libraries.enabled.is_empty() => {
            return Err(EngineError::Disabled(cmd.into(), "no library is enabled: add the library file first (library.add)".into()));
        }
        None => s.doc()?.libraries.enabled.clone(),
    };
    let (mut linked, mut skipped) = (0, Vec::new());
    for l in links {
        if unlinked(s.doc()?) == 0 {
            break;
        }
        let lib = match library(s, cmd, &json!({"library": l.id})) {
            Ok((_, lib)) => lib,
            Err(e) if named.is_none() => {
                skipped.push(json!({"id": l.id, "name": l.name, "error": e.to_string()}));
                continue;
            }
            Err(e) => return Err(e),
        };
        // Untouched unless something links, so a run that links nothing is no undo step.
        let found = matches(s.doc()?, &lib);
        if !found.is_empty() {
            linked += relink_with(s.doc_mut()?, &lib, found, false)?;
        }
    }
    Ok(json!({"linked": linked, "unlinked": unlinked(s.doc()?), "skipped": skipped}))
}

/// What exactly library snapshot `doc` holds, as `library.place {snapshot}` takes it: a version
/// number alone can be published twice (publish, undo, edit, publish again).
pub fn snapshot_tag(doc: &Document) -> String {
    let mut bytes = serde_json::to_vec(doc).unwrap_or_default();
    // Images are kept apart from the document's JSON, and a library file's image keys aren't
    // checked against their bytes when read: the bytes themselves count.
    for (key, image) in &doc.images {
        let digest = image.bytes().map_or_else(|| "missing".to_string(), |b| figcraft_format::image_hash(&b));
        bytes.extend_from_slice(format!("|{key}:{}x{}:{digest}", image.width, image.height).as_bytes());
    }
    figcraft_format::image_hash(&bytes)
}

fn place(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.place";
    // A check that is present but null or malformed is refused, never skipped.
    let version = p.get("version").map(|v| v.as_u64().ok_or_else(|| bad(cmd, "`version` must be a whole number of 0 or more"))).transpose()?;
    let snapshot = p.get("snapshot").map(|v| v.as_str().ok_or_else(|| bad(cmd, "`snapshot` must be a string"))).transpose()?;
    let (link, lib, key) = component_arg(s, cmd, p)?;
    // Checked against the snapshot that is placed from, so nothing published since can slip in.
    if version.is_some_and(|v| v != lib.manifest.version) || snapshot.is_some_and(|t| t != snapshot_tag(&lib.doc)) {
        return Err(EngineError::Other(format!(
            "\"{}\" was published again (now version {}): look at it again before placing",
            link.name, lib.manifest.version
        )));
    }
    let (cx, cy) = s.ds().map(|d| (d.view.cx, d.view.cy))?;
    let (x, y) = (num(p, "x").unwrap_or(cx), num(p, "y").unwrap_or(cy));
    place_from(s, &lib, key, x, y)
}

/// Import and place from a resolved publication in the caller's edit. A preview uses its cached
/// publication and normalizes the scratch document against its state before this edit.
pub fn place_from(s: &mut Session, lib: &PublishedLibrary, key: NodeId, x: f64, y: f64) -> Result<Value> {
    let map = import(s.doc_mut()?, lib, &[key], false)?;
    let local = map.get(&key).copied().ok_or_else(|| EngineError::Other("the component didn't import".into()))?;
    let mut out = super::component::place(s, &json!({"component": local, "x": x, "y": y}))?;
    out["component"] = json!(local);
    Ok(out)
}

fn apply_style(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.applyStyle";
    let (link, lib) = library(s, cmd, p)?;
    let key = req_string(cmd, p, "style")?;
    let m = &lib.manifest;
    let style = m
        .styles
        .iter()
        .filter(|x| x.published)
        .find(|x| x.id == key)
        .or_else(|| m.styles.iter().filter(|x| x.published).find(|x| x.name == key))
        .map(|x| x.id.clone())
        .ok_or_else(|| bad(cmd, format!("\"{}\" publishes no style `{key}`", link.name)))?;
    let local = import_styles(s.doc_mut()?, &lib, &[style].into_iter().collect(), false)
        .into_values()
        .next()
        .ok_or_else(|| EngineError::Other("the style didn't import".into()))?;
    super::styles::apply(s, &with(p, &["ids", "id", "target", "clip"], json!({"style": local})))?;
    Ok(json!({"style": local}))
}

#[cfg(test)]
mod detach_report_tests {
    use super::*;
    use figcraft_collab::message::Detached;

    /// A server that keeps detaches answers with them; one from before them refuses the request,
    /// which leaves the analytics without detaches instead of failing; waiting stays waiting.
    #[test]
    fn detaches_are_unknown_on_an_older_server() {
        let d = vec![FileDetached { detached: Detached { file: "Checkout".into(), components: vec![(NodeId(7), 2)] }, updated: 1 }];
        assert_eq!(detach_reports(Ok(LibraryReply::Detached(d.clone()))).unwrap(), Some(d));
        let old = Err(EngineError::Other("the server's message couldn't be read".into()));
        assert_eq!(detach_reports(old).unwrap(), None);
        assert!(matches!(detach_reports(Err(EngineError::Waiting)), Err(EngineError::Waiting)));
    }
}
