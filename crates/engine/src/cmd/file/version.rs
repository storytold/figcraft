use super::{Arc, DocState, Document, EngineError, Result, Session, Value, Version, bad, boolean, get, json, ok, req_index, string};

pub(super) fn version_json(index: usize, v: &Version) -> Value {
    let mut j = json!({"id": v.id, "index": index, "name": v.name, "description": v.description, "time": v.time});
    if v.auto {
        j["auto"] = json!(true);
    }
    j
}

/// Autosaves kept per file; older ones make room for new ones.
pub const MAX_AUTOSAVES: usize = 20;

/// `version.autosave`: a checkpoint of a document with unsaved changes since the last version.
pub(super) fn autosave(s: &mut Session, _: &Value) -> Result<Value> {
    let auto_save = s.prefs.auto_save;
    // A vector edit click that may still be a double-click's first shows a point that may not
    // stay: the checkpoint waits for it (`deferred`), and the app asks again.
    if s.click_pending_in(s.ds()?.uid) {
        return Ok(json!({"saved": false, "deferred": true}));
    }
    let ds = s.ds_mut()?;
    // A file that saves itself is rarely unsaved: edits since it was opened count then.
    let edited = ds.is_dirty() || (auto_save && !ds.history.undo.is_empty());
    if ds.preview.is_some() || !edited || !ds.changed_since_checkpoint() {
        return Ok(json!({"saved": false}));
    }
    Ok(match add_version(ds, AUTOSAVE, "", true) {
        Some(v) => json!({"saved": true, "version": v}),
        None => json!({"saved": false}),
    })
}

/// What checkpoints are called.
const AUTOSAVE: &str = "Autosave";

/// Add a version of `ds`'s document as it is now (`auto`: a checkpoint) and return it. The oldest
/// autosave makes room when the autosaves or the history are full; versions the user named are
/// never dropped, so a history full of them takes nothing (None).
pub(crate) fn add_version(ds: &mut DocState, name: &str, description: &str, auto: bool) -> Option<Value> {
    let autos = ds.versions.iter().filter(|v| v.auto).count();
    if ((auto && autos >= MAX_AUTOSAVES) || ds.versions.len() >= figcraft_format::MAX_VERSIONS)
        && let Some(oldest) = ds.versions.iter().position(|v| v.auto)
    {
        ds.versions_mut().remove(oldest);
    }
    if ds.versions.len() >= figcraft_format::MAX_VERSIONS {
        return None;
    }
    let mut v = snapshot_version(ds, name, description);
    v.auto = auto;
    let out = version_json(ds.versions.len(), &v);
    let id = v.id.clone();
    ds.versions_mut().push(v);
    ds.mark_checkpoint(id);
    Some(out)
}

/// Before the document is replaced (a restore, a merge): keep it in the history as it is, unless
/// it is what the last version saved or restored holds and that version is still there.
pub(crate) fn keep_in_history(ds: &mut DocState) {
    if ds.branch_of.is_none() && ds.current_version().is_none() {
        add_version(ds, AUTOSAVE, "", true);
    }
}

/// The oldest autosaves a merge can drop to fit both designs, excluding main's checkpoint.
pub(crate) fn merge_evictions(ds: &DocState) -> Result<Vec<usize>> {
    let checkpoint = ds.current_version();
    let needed = (ds.versions.len() + 1 + usize::from(checkpoint.is_none())).saturating_sub(figcraft_format::MAX_VERSIONS);
    let evict: Vec<_> =
        ds.versions.iter().enumerate().filter(|(_, v)| v.auto && checkpoint.is_none_or(|c| c.id != v.id)).take(needed).map(|(i, _)| i).collect();
    if evict.len() < needed {
        return Err(EngineError::Disabled(
            "branch.merge".into(),
            format!("the version history is full ({} versions): delete old versions first", figcraft_format::MAX_VERSIONS),
        ));
    }
    Ok(evict)
}

/// A version of `ds`'s document as it is now, opening on the page shown.
fn snapshot_version(ds: &DocState, name: &str, description: &str) -> Version {
    let mut snap = ds.doc.clone();
    if snap.current_page != Some(ds.page) {
        Arc::make_mut(&mut snap).current_page = Some(ds.page);
    }
    // On a branch tab the id ends in the tab's client id: people saving versions of a shared branch
    // in a live session at the same moment never make the same id.
    let suffix = ds.branch_of.as_ref().map_or_else(String::new, |_| format!("-{:x}", ds.doc.client_id()));
    let id = unique_id(|id| ds.versions.iter().any(|v| v.id.strip_suffix(suffix.as_str()) == Some(id)));
    Version::new(format!("{id}{suffix}"), name, description, crate::cmd::comment::now_secs(), snap)
}

pub(super) fn version_list(ds: &DocState, indices: impl Iterator<Item = usize>) -> Value {
    let previewing = ds.preview.as_ref().map(|p| p.id.as_str());
    Value::Array(
        indices
            .map(|i| {
                let v = &ds.versions[i];
                let mut j = version_json(i, v);
                if previewing == Some(v.id.as_str()) {
                    j["previewing"] = json!(true);
                }
                j
            })
            .collect(),
    )
}

/// The version named by `id`, else by `index` (validated: never negative, never past the end).
pub(super) fn version_index(cmd: &str, ds: &DocState, p: &Value) -> Result<usize> {
    if let Some(id) = string(p, "id") {
        return ds.versions.iter().position(|v| v.id == id).ok_or_else(|| bad(cmd, format!("no version `{id}`")));
    }
    if get(p, "index").is_none() {
        return Err(bad(cmd, "pass the version's `id` or `index`"));
    }
    let i = req_index(cmd, p, "index")?;
    if i < ds.versions.len() { Ok(i) } else { Err(bad(cmd, format!("no version at index {i}"))) }
}

pub(crate) fn read_version(v: &Version) -> Result<Arc<Document>> {
    v.document().map_err(|e| EngineError::Other(format!("version “{}” can't be read: {e}", v.name)))
}

/// A new version or branch id: the time in milliseconds (hex), not `taken`.
pub(crate) fn unique_id(taken: impl Fn(&str) -> bool) -> String {
    let mut n = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    loop {
        let id = format!("{n:x}");
        if !taken(&id) {
            return id;
        }
        n = n.wrapping_add(1);
    }
}

/// Whether the active tab is a branch shared in a live session. A version removed from its history
/// is deleted for everyone by id, even when someone named that autosave in a change not yet received
/// here, so autosaves are not removed in bulk or to make room in that history.
fn shared_branch_tab(s: &Session) -> Result<bool> {
    Ok(s.ds()?.branch_of.as_ref().is_some_and(|(main, id)| s.live_branch_history_shared(*main, id)))
}

/// `file.saveVersion`; on a branch tab the version goes into the branch's own history. A full
/// history makes room by dropping its oldest autosave (except on a shared branch,
/// [`shared_branch_tab`]); only one full of named versions refuses.
pub(super) fn save_version(s: &mut Session, p: &Value) -> Result<Value> {
    let shared = shared_branch_tab(s)?;
    let ds = s.ds_mut()?;
    let full = || {
        EngineError::Disabled(
            "file.saveVersion".into(),
            format!("the version history is full ({} versions): delete old versions first", figcraft_format::MAX_VERSIONS),
        )
    };
    if shared && ds.versions.len() >= figcraft_format::MAX_VERSIONS {
        return Err(full());
    }
    let name =
        string(p, "name").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Version {}", ds.versions.len() + 1));
    let description = string(p, "description").unwrap_or_default();
    // The version opens on the page shown when it was saved.
    add_version(ds, &name, description.trim(), false).ok_or_else(full)
}

/// `version.delete`: the version `id` or `index` names (→ `{ok}`), or with `auto: true` every
/// autosave, only those saved at least `olderThan` days ago when given (→ `{deleted}`). Every
/// parameter is checked before anything is deleted. A shared branch refuses `auto: true`
/// ([`shared_branch_tab`]).
pub(super) fn delete_version(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "version.delete";
    let shared = shared_branch_tab(s)?;
    let ds = s.ds_mut()?;
    // Every command takes `ids` (layers); versions are named by `id` or `index` only.
    if get(p, "ids").is_some() {
        return Err(bad(CMD, "pass the version's `id` or `index`, or `auto: true`, not `ids`"));
    }
    // A JSON boolean only: lenient parsing would read `-1` as true and delete every autosave.
    let auto = match get(p, "auto") {
        None => false,
        Some(a) => a.as_bool().ok_or_else(|| bad(CMD, "`auto` must be true or false"))?,
    };
    if !auto {
        if p.get("olderThan").is_some() {
            return Err(bad(CMD, "`olderThan` only goes with `auto: true`"));
        }
        let i = version_index(CMD, ds, p)?;
        let v = ds.versions_mut().remove(i);
        if ds.preview.as_ref().is_some_and(|pv| pv.id == v.id) {
            ds.end_preview();
        }
        return ok();
    }
    if get(p, "id").is_some() || get(p, "index").is_some() {
        return Err(bad(CMD, "pass the version's `id` or `index`, or `auto: true`, not both"));
    }
    let days = match p.get("olderThan") {
        None => 0.0,
        // A JSON number only: lenient parsing would read `false` as 0 and delete every autosave.
        Some(d) => d.as_f64().filter(|d| *d >= 0.0).ok_or_else(|| bad(CMD, "`olderThan` must be a number of days, 0 or more"))?,
    };
    if shared {
        return Err(EngineError::Disabled(
            CMD.into(),
            "a branch shared in a live session deletes its autosaves one at a time: pass the version's `id` or `index`".into(),
        ));
    }
    let now = crate::cmd::comment::now_secs();
    let gone = |v: &Version| v.auto && now.saturating_sub(v.time) as f64 >= days * 86_400.0;
    let deleted = ds.versions.iter().filter(|v| gone(v)).count();
    if deleted > 0 {
        if ds.preview.as_ref().is_some_and(|pv| ds.versions.iter().any(|v| v.id == pv.id && gone(v))) {
            ds.end_preview();
        }
        ds.versions_mut().retain(|v| !gone(v));
    }
    Ok(json!({"deleted": deleted}))
}

/// One side of `version.compare`: the version `p[key]` names (an id or an index), or the current
/// file (`None`) when it is left out, null or `"current"`.
fn compare_side(cmd: &str, ds: &DocState, p: &Value, key: &str) -> Result<Option<usize>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s == "current" => Ok(None),
        Some(Value::String(id)) => ds.versions.iter().position(|v| v.id == *id).map(Some).ok_or_else(|| bad(cmd, format!("no version `{id}`"))),
        Some(Value::Number(_)) => {
            let i = req_index(cmd, p, key)?;
            if i < ds.versions.len() { Ok(Some(i)) } else { Err(bad(cmd, format!("{key}: no version at index {i}"))) }
        }
        Some(_) => Err(bad(cmd, format!("{key}: a version id or index (version.list), or \"current\""))),
    }
}

/// `version.compare`: every layer that changed between two saved versions, or between a version
/// and the file as it is now (the document itself, also while another version is shown). Reads only.
pub(super) fn compare_versions(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "version.compare";
    let ds = s.ds()?;
    if get(p, "from").is_none() {
        return Err(bad(CMD, "pass `from`: the version id or index to compare from (version.list)"));
    }
    let (from, to) = (compare_side(CMD, ds, p, "from")?, compare_side(CMD, ds, p, "to")?);
    let side = |i: Option<usize>| -> Result<(Arc<Document>, Value)> {
        match i.and_then(|i| ds.versions.get(i).map(|v| (i, v))) {
            Some((i, v)) => Ok((read_version(v)?, version_json(i, v))),
            None => Ok((ds.document_itself().clone(), Value::Null)),
        }
    };
    let ((before, from_json), (after, to_json)) = (side(from)?, side(to)?);
    let cmp = crate::devcompare::compare_docs(&before, &after);
    let mut out = serde_json::to_value(cmp).unwrap_or(Value::Null);
    if let Some(o) = out.as_object_mut() {
        // Whole documents: no compared layer, and both sides are always known.
        o.remove("id");
        o.remove("snapshot");
    }
    out["from"] = from_json;
    out["to"] = to_json;
    if boolean(p, "show") == Some(true) {
        let id = |i: Option<usize>| i.and_then(|i| ds.versions.get(i)).map_or(Value::Null, |v| json!(v.id));
        let data = json!({"from": id(from), "to": id(to)});
        s.request_ui("view.versionCompare", data);
    }
    Ok(out)
}

pub(super) fn restore_version(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "version.restore";
    // Refused before anything goes into the history.
    if let Some(why) = s.live_read_only(s.ds()?.uid) {
        return Err(EngineError::Disabled(CMD.into(), why.into()));
    }
    let ds = s.ds_mut()?;
    let i = version_index(CMD, ds, p)?;
    let v = ds.versions.get(i).ok_or_else(|| bad(CMD, "no such version"))?;
    let (id, mut doc) = (v.id.clone(), read_version(v)?);
    let history = crate::branches::MOVED_ASSETS;
    if ds.doc.plugin_data.contains_key(history)
        && !doc.plugin_data.contains_key(history)
        && doc.plugin_data.len() >= figcraft_doc::plugin_store::MAX_PLUGIN_STORES
    {
        return Err(EngineError::Other("restoring this version would exceed the document plugin data limit".into()));
    }
    // Restoring never loses work: the document as it is goes into the history first.
    keep_in_history(ds);
    let out = ds.versions.iter().enumerate().find(|(_, v)| v.id == id).map_or(Value::Null, |(i, v)| version_json(i, v));
    let d = Arc::make_mut(&mut doc);
    d.name = ds.doc.name.clone();
    // What the file published belongs to the file, not to the version.
    d.published = ds.doc.published.clone();
    // File-level identity records and allocated numbers survive restoration
    // just as the publication and today's comment anchors do.
    if let Some(records) = ds.doc.plugin_data.get(history) {
        d.plugin_data.insert(history.into(), records.clone());
    }
    d.reserve_ids(figcraft_doc::NodeId(ds.doc.next_id().0.saturating_sub(1)));
    // Comments are a conversation about the file, kept apart from its design history: they stay,
    // and those on layers the version doesn't have stay where they were.
    d.comments = ds.doc.comments.clone();
    crate::cmd::comment::follow_anchors(d, &ds.doc);
    // The snapshot is already consistent: nothing to re-normalise.
    d.take_dirty();
    // Stay on the current page when the version has it.
    ds.page = Some(ds.page)
        .filter(|pg| d.pages.contains(pg))
        .or_else(|| d.current_page.filter(|pg| d.pages.contains(pg)))
        .or_else(|| d.first_page())
        .unwrap_or(ds.page);
    ds.doc = doc;
    ds.selection.clear();
    ds.text_edit = None;
    ds.vector_edit = None;
    // The restored design is in the history already: restoring it again keeps nothing new.
    ds.mark_checkpoint(id);
    Ok(out)
}
