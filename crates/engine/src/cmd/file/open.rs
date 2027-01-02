use super::import_ids::Renames;
use super::load::{
    ext, file_stem, import_summary, load_path, load_path_with_budget, load_with, read, rest_images, sibling_variables, variables_param,
};
use super::*;
use crate::doc_state::DiskChange;
use figcraft_color::{Paint, PaintKind};

/// How many files File ▸ Open recent keeps.
pub const MAX_RECENT: usize = 20;

/// How many closed tabs File ▸ Reopen closed tab can bring back.
pub(crate) const MAX_CLOSED_TABS: usize = 25;

/// Note that the tab of `path` was closed, the last on the list.
pub(super) fn remember_closed(s: &mut Session, path: String) {
    let closed = &mut s.closed_tabs;
    closed.retain(|c| *c != path);
    closed.push(path);
    let over = closed.len().saturating_sub(MAX_CLOSED_TABS);
    closed.drain(..over);
}

/// `file.reopenClosed`: the file of the last closed tab that isn't open again, on the page and at
/// the view it was left at (`file.open` restores them). Confined to automation roots, files outside
/// them are neither opened nor named, and stay on the list.
pub(super) fn reopen_closed(s: &mut Session, _: &Value) -> Result<Value> {
    use crate::file_access::{Access, allowed, is_gone, same_file};
    const CMD: &str = "file.reopenClosed";
    let mut outside = Vec::new();
    let mut next = None;
    while let Some(path) = s.closed_tabs.pop() {
        if !allowed(&path, Access::Read) {
            outside.push(path);
        } else if !s.docs.iter().any(|d| d.path.as_deref().is_some_and(|p| same_file(p, &path))) {
            next = Some(path);
            break;
        }
        // Open again since it was closed: reopening it would only switch tabs, so it is dropped.
    }
    s.closed_tabs.extend(outside.into_iter().rev());
    let path = next.ok_or_else(|| EngineError::Disabled(CMD.into(), "no closed tab to reopen".into()))?;
    if is_gone(&path) {
        return Err(bad(CMD, format!("{path} no longer exists")));
    }
    // A file that can't be reached or read now (no permission, locked, damaged, too large) stays on
    // the list, to try again.
    let opened = open(s, &json!({"path": path}));
    if opened.is_err() {
        s.closed_tabs.push(path);
    }
    opened
}

/// Put `path` at the top of the recent files. A design file joins the project library too, where
/// it stays when it drops off the recent files.
pub(super) fn remember(s: &mut Session, path: &str) {
    let r = &mut s.prefs.recent_files;
    r.retain(|p| p != path);
    r.insert(0, path.to_string());
    r.truncate(MAX_RECENT);
    if crate::cmd::projects::is_project_file(std::path::Path::new(path)) {
        s.projects.touch(path, None, crate::cmd::comment::now_secs());
    }
}

/// Take the recent files `drop` picks off the list, noting them as forgotten.
fn forget(s: &mut Session, drop: impl Fn(&String) -> bool) {
    let (gone, kept): (Vec<_>, _) = std::mem::take(&mut s.prefs.recent_files).into_iter().partition(|r| drop(r));
    s.prefs.recent_files = kept;
    s.prefs.forgotten_recents.extend(gone);
}

pub(super) fn open_recent(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::file_access::{Access, allow, allowed};
    const CMD: &str = "file.openRecent";
    // Confined to automation roots, the recent files outside them are never listed, opened, removed
    // or named: `index` counts the files listed.
    let listed = |r: &String| allowed(r, Access::Read);
    if p.get("clear").and_then(Value::as_bool) == Some(true) {
        forget(s, listed);
    }
    if let Some(gone) = string(p, "remove") {
        forget(s, |r| *r == gone && listed(r));
    }
    let path = match (string(p, "path"), num(p, "index")) {
        (Some(path), _) => {
            allow(&path, Access::Read)?;
            Some(path)
        }
        (None, Some(_)) => {
            let i = req_index(CMD, p, "index")?;
            Some(s.prefs.recent_files.iter().filter(|r| listed(r)).nth(i).cloned().ok_or_else(|| bad(CMD, "no such recent file"))?)
        }
        _ => None,
    };
    if let Some(path) = path {
        if !crate::file_access::exists(&path) {
            forget(s, |r| *r == path);
            return Err(bad(CMD, format!("{path} no longer exists")));
        }
        return open(s, &json!({"path": path, "higherFigLimits": boolean(p, "higherFigLimits").unwrap_or(false)}));
    }
    let files: Vec<Value> = s
        .prefs
        .recent_files
        .iter()
        .filter(|r| listed(r))
        .map(|r| {
            let name = std::path::Path::new(r).file_name().map_or_else(|| r.clone(), |f| f.to_string_lossy().into_owned());
            json!({"path": r, "name": name, "exists": crate::file_access::exists(r)})
        })
        .collect();
    Ok(json!({"files": files}))
}

pub(crate) fn open(s: &mut Session, p: &Value) -> Result<Value> {
    let variables = variables_param("file.open", p, false)?;
    if string(p, "path").is_none()
        && let Some(d) = string(p, "data")
    {
        return open_data(s, &d, p, variables.as_ref());
    }
    if whole(p) {
        return Err(bad("file.open", "`whole` goes with `data`"));
    }
    let path = req_string("file.open", p, "path")?;
    crate::file_access::allow(&path, crate::file_access::Access::Read)?;
    // Already open (also through a path alias): switch to it, and say when the file changed on
    // disk since this tab read or saved it (`stale`), or read it again (`reload`).
    if let Some(i) = s.docs.iter().position(|d| d.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, &path))) {
        s.active = i;
        remember(s, &path);
        let stale = s.ds()?.on_disk.as_ref().is_some_and(|read| crate::library::stat(&path).ok().as_ref() != Some(read));
        if !boolean(p, "reload").unwrap_or(false) {
            return Ok(if stale { json!({"index": i, "stale": true}) } else { json!({"index": i}) });
        }
        if s.ds()?.is_dirty() {
            return Err(EngineError::Disabled(
                "file.open".into(),
                "the open copy has unsaved changes: save them, or Revert to saved to drop them".into(),
            ));
        }
        if s.live().doc_uid.is_some() {
            return Err(EngineError::Disabled("file.open".into(), "leave the live session before reading the file again".into()));
        }
        revert(s)?;
        return Ok(json!({"index": i, "reloaded": true}));
    }
    // Stamped before reading: a change made during the read makes the next save refuse.
    let on_disk = crate::library::stat(&path).ok();
    let (mut loaded, rest, retryable) = load_path_with_budget(&path, variables.as_ref(), boolean(p, "higherFigLimits").unwrap_or(false))?;
    theme_pages(s, &mut loaded);
    remember(s, &path);
    let native = !rest && matches!(ext(&path).as_str(), "figcraft" | "json");
    let warnings = rest || matches!(ext(&path).as_str(), "svg" | "penpot");
    // A native file that lost something (a damaged image, say): the app says so, not only the result.
    if (native || warnings) && !loaded.issues.is_empty() {
        s.message = Some(match loaded.issues.as_slice() {
            [one] => format!("{}: {one}", file_stem(&path)),
            more => format!("{}: {} problems were repaired or left out while opening it, e.g. {}", file_stem(&path), more.len(), more[0]),
        });
    }
    let summary = import_summary(&loaded.doc);
    let awaits_theme = loaded.uncoloured_pages && s.ui_dark.is_none();
    let images_left_out = if native { loaded.images_past_budget } else { 0 };
    let mut ds = DocState::new(loaded.doc, native.then(|| path.clone()))
        .with_versions(loaded.versions)
        .with_branches(loaded.branches)
        .with_images_left_in_file(&path, images_left_out);
    ds.on_disk = on_disk.filter(|_| native);
    ds.awaits_theme = awaits_theme;
    s.docs.push(ds);
    s.active = s.docs.len() - 1;
    s.restore_view();
    let mut out = json!({"index": s.active, "summary": summary});
    out[if warnings { "warnings" } else { "repairs" }] = json!(loaded.issues);
    if retryable {
        out["retryWithHigherFigLimits"] = json!(true);
    }
    Ok(out)
}

/// An external replacement that could not be loaded. A new stamp or a successful refresh clears
/// it; the desktop schedules `retry_at` even when the file's stamp stays unchanged.
#[derive(Clone, Debug)]
pub struct RefreshFailure {
    /// The failed destination; a changed Save as path starts a separate failure.
    pub path: String,
    /// The replacement that failed, distinct from the document's saved baseline; none when the
    /// file itself couldn't be read (missing, moved or access denied).
    pub stamp: Option<crate::file_access::Stamp>,
    /// What to report once for this file and replacement, while logging each failed attempt.
    pub message: String,
    /// Monotonic deadline for the next automatic attempt; explicit refresh bypasses it.
    pub retry_at: web_time::Instant,
}

/// External saves are a new saved baseline, never an edit or the end of a preview. Prepare all
/// replacements before touching tabs, preserve local work, and bound automatic failure retries.
pub(super) fn refresh(s: &mut Session, p: &Value) -> Result<Value> {
    let automatic = p.get("automatic").and_then(Value::as_bool) == Some(true);
    let now = web_time::Instant::now();
    let retry_at = now.checked_add(std::time::Duration::from_secs(30)).unwrap_or(now);
    let mut refreshed = Vec::new();
    let mut errors = Vec::new();
    let mut replacements = Vec::new();
    let mut failures = Vec::new();
    let mut changes = Vec::new();
    let mut conflict_messages = Vec::new();
    let mut new_conflicts = Vec::new();
    for i in 0..s.docs.len() {
        let Some(ds) = s.docs.get(i) else { continue };
        let Some(path) = &ds.path else {
            failures.push((i, None));
            continue;
        };
        // A recovery copy without a stamp still owns its missing path. If the original
        // reappears, keep both versions until the user chooses what to do with them.
        if ds.on_disk.is_none() {
            if !crate::branches::needs_copy(s, ds) {
                failures.push((i, None));
                continue;
            }
            if crate::file_access::is_gone(path) {
                // An original seen on a previous refresh may have moved. Stop showing the
                // conflict, but an overwrite still needs that exact file, even if it returns.
                let change = match &ds.disk_change {
                    Some(DiskChange::Conflict(stamp) | DiskChange::Deferred(stamp)) => DiskChange::Deferred(stamp.clone()),
                    _ => DiskChange::Missing,
                };
                changes.push((i, Some(change)));
                failures.push((i, None));
                continue;
            }
        }
        let stamp = match crate::library::stat(path) {
            Ok(stamp) => stamp,
            Err(e) => {
                // Keep a retryable failure: the user hears of it once, and recovery is noticed.
                let previous = ds.refresh_failure.as_ref().filter(|f| f.path == *path && f.stamp.is_none());
                if automatic && previous.is_some_and(|f| f.retry_at > now) {
                    continue;
                }
                let message = format!("{} couldn't be refreshed: {e}", file_stem(path));
                errors.push(message.clone());
                failures.push((i, Some(RefreshFailure { path: path.clone(), stamp: None, message, retry_at })));
                continue;
            }
        };
        if ds.on_disk.as_ref() == Some(&stamp) {
            failures.push((i, None));
            changes.push((i, None));
            continue;
        }
        let previous = ds.refresh_failure.as_ref().filter(|f| f.path == *path && f.stamp.as_ref() == Some(&stamp));
        // The preview can match the saved file while the document behind it still has edits.
        // Undo and normalisation can copy the saved document without changing its contents.
        // Refresh deliberately skips branch synchronisation so it cannot end an edit.
        let mut branches = crate::branches::tabs(s, ds.uid).peekable();
        let has_branch_tabs = branches.peek().is_some();
        let edited = branches.any(DocState::is_dirty)
            || (ds.is_dirty() && (ds.on_disk.is_none() || ds.versions_changed || ds.document_itself() != &ds.saved_doc));
        let change = if edited {
            // Both versions stand: say so, rather than letting a later save be the first notice.
            let message = format!(
                "{} changed on disk (another app or figcraft-cli saved it) while it has unsaved changes here, so it wasn't reloaded. Revert to saved to load that version, or Save as to keep this one as well.",
                file_stem(path)
            );
            // The app tells the user once per external save, not on every refresh.
            if ds.disk_conflict(s) != Some(&stamp) {
                new_conflicts.push(message.clone());
            }
            conflict_messages.push(message);
            DiskChange::Conflict(stamp.clone())
        } else {
            // Even a clean tab may keep the old document (open branches, an edit in
            // progress or a failed read). Only a successful reload replaces this state.
            DiskChange::Deferred(stamp.clone())
        };
        changes.push((i, Some(change)));
        if edited
            || ds.branch_of.is_some()
            || ds.interaction.is_some()
            || ds.text_edit.is_some()
            || ds.text_preview.is_some()
            || ds.preview.is_some()
            || s.live_of(ds.uid).doc_uid.is_some()
            || has_branch_tabs
        {
            // Keep the warning's identity while busy, but never leave an expired deadline that
            // would make the desktop spin. Finishing the edit also triggers another check.
            let held = previous.cloned().map(|mut failure| {
                if failure.retry_at <= now {
                    failure.retry_at = retry_at;
                }
                failure
            });
            failures.push((i, held));
            continue;
        }
        if automatic && previous.is_some_and(|f| f.retry_at > now) {
            continue;
        }
        let loaded = match load_path(path, None).and_then(|(loaded, rest)| {
            if !rest && loaded.issues.is_empty() && loaded.images_past_budget == 0 {
                Ok(loaded)
            } else {
                // An incomplete or damaged replacement must never become the saved baseline.
                Err(EngineError::Other(format!("{} couldn't be refreshed: the replacement file is incomplete or damaged", file_stem(path))))
            }
        }) {
            Ok(loaded) => loaded,
            Err(e) => {
                let message = e.to_string();
                errors.push(message.clone());
                failures.push((i, Some(RefreshFailure { path: path.clone(), stamp: Some(stamp), message, retry_at })));
                continue;
            }
        };
        // A writer still replacing this file: retry on the next notification.
        if crate::library::stat(path).ok().as_ref() != Some(&stamp) {
            failures.push((i, None));
            continue;
        }
        let mut replacement = DocState::new(loaded.doc, Some(path.clone())).with_versions(loaded.versions).with_branches(loaded.branches);
        replacement.uid = ds.uid;
        replacement.revision = ds.revision.wrapping_add(1);
        replacement.view = ds.view.clone();
        replacement.view_from_prefs = ds.view_from_prefs;
        replacement.page_views = ds.page_views.clone();
        replacement.fit_when_sized = ds.fit_when_sized;
        if replacement.doc.pages.contains(&ds.page) {
            replacement.page = ds.page;
        }
        replacement.selection = ds.selection.clone();
        replacement.clean_selection();
        replacement.on_disk = Some(stamp);
        refreshed.push(ds.uid);
        replacements.push((i, replacement));
    }
    // Parsing and settlement of every replacement happen before changing any tab, so the panic
    // guard can leave the session untouched even when a later file fails unexpectedly.
    for (i, failure) in failures {
        if let Some(slot) = s.docs.get_mut(i) {
            slot.refresh_failure = failure;
        }
    }
    for (i, change) in changes {
        if let Some(slot) = s.docs.get_mut(i) {
            slot.disk_change = change;
        }
    }
    if !new_conflicts.is_empty() {
        s.message = Some(new_conflicts.join("\n"));
    }
    for (i, replacement) in replacements {
        if let Some(slot) = s.docs.get_mut(i) {
            *slot = replacement;
        }
    }
    Ok(json!({"refreshed": refreshed, "errors": errors, "conflicts": conflict_messages}))
}

/// Replace the active tab's document with its file as saved (`file.revert`, `file.open {reload}`).
pub(super) fn revert(s: &mut Session) -> Result<()> {
    let path = s.ds()?.path.clone().ok_or_else(|| EngineError::Disabled("file.revert".into(), "the file was never saved".into()))?;
    super::cancel_saves(s, s.ds()?.uid);
    // Stamped before reading: a change made during the read makes the next save refuse.
    let on_disk = crate::library::stat(&path).ok();
    let (loaded, _) = load_path(&path, None)?;
    let i = s.active;
    let uid = s.ds()?.uid;
    if let Some(slot) = s.docs.get_mut(i) {
        *slot = DocState::new(loaded.doc, Some(path.clone()))
            .with_versions(loaded.versions)
            .with_branches(loaded.branches)
            .with_images_left_in_file(&path, loaded.images_past_budget);
        slot.on_disk = on_disk;
    }
    // The file stays in its tab's group.
    if let Some(new) = s.docs.get(i).map(|d| d.uid) {
        s.tab_groups.replace(uid, new);
    }
    // Edits on its branch tabs are reverted too.
    crate::branches::close_tabs(s, uid, None);
    Ok(())
}

/// [`open`] for a file given as base64 `data` (a file dropped without a path on disk): `name` tells
/// the format. It opens as a new document with no path, so the first save asks where to put it.
/// With `whole`, a file that wouldn't open in full opens nothing ([`refuse_incomplete`]).
fn open_data(s: &mut Session, data: &str, p: &Value, variables: Option<&Value>) -> Result<Value> {
    let name = req_string("file.open", p, "name")?;
    let data = data.split_once(',').map_or(data, |(_, b)| b);
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).map_err(|e| bad("file.open", e.to_string()))?;
    let (mut loaded, rest, retryable) =
        load_with(&bytes, &name, variables, &figcraft_format::rest::no_images, boolean(p, "higherFigLimits").unwrap_or(false))?;
    if whole(p) {
        refuse_incomplete(&loaded)?;
    }
    theme_pages(s, &mut loaded);
    let warnings = rest || matches!(ext(&name).as_str(), "svg" | "penpot");
    let summary = import_summary(&loaded.doc);
    let awaits_theme = loaded.uncoloured_pages && s.ui_dark.is_none();
    let mut ds = DocState::new(loaded.doc, None).with_versions(loaded.versions).with_branches(loaded.branches);
    ds.awaits_theme = awaits_theme;
    s.docs.push(ds);
    s.active = s.docs.len() - 1;
    let mut out = json!({"index": s.active, "summary": summary});
    out[if warnings { "warnings" } else { "repairs" }] = json!(loaded.issues);
    if retryable {
        out["retryWithHigherFigLimits"] = json!(true);
    }
    Ok(out)
}

/// Give the pages of a file whose reader found no page colours (`.sketch`, `.xd`) the colour a new
/// file's pages get. The reader says so, not the file's name: a `.fig` named `.sketch` keeps its
/// colours. Drawings and pictures stay on the light page, where dark artwork shows.
fn theme_pages(s: &Session, loaded: &mut figcraft_format::Loaded) {
    if !loaded.uncoloured_pages {
        return;
    }
    for page in loaded.doc.pages.clone() {
        if let Some(NodeKind::Page { background, .. }) = loaded.doc.node_mut(page).map(|n| &mut n.kind) {
            *background = s.new_page_background();
        }
    }
}

/// `file.open {whole: true}`.
fn whole(p: &Value) -> bool {
    boolean(p, "whole") == Some(true)
}

/// Refuse a file read without some of its content: saving it again would lose that content. One that
/// was only repaired, with nothing removed, is whole.
fn refuse_incomplete(loaded: &figcraft_format::Loaded) -> Result<()> {
    let figcraft_format::LeftOut { layers, images, versions, branches, library } = loaded.left_out;
    if layers + images + versions + branches + library == 0 {
        return Ok(());
    }
    Err(EngineError::Incomplete(format!(
        "the file doesn't open in full (left out: layers {layers}, images {images}, versions {versions}, branches {branches}, published library {library})"
    )))
}

/// Whether `file.import` places the file `name` as an image layer (pictures, camera raw files and
/// videos), not as an SVG frame or a design file's pages.
fn places_as_image(name: &str) -> bool {
    !matches!(ext(name).as_str(), "csv" | "svg" | "figcraft" | "json" | "fig" | "jam" | "sketch" | "penpot" | "xd")
}

/// Space between the files `file.import {files}` places side by side.
const PLACE_ALL_GAP: f64 = 20.0;

/// `file.import {files}`: each file imported in turn, side by side from `x`, `y`, or as a row centred
/// there or in the view, all in the one command (one undo step). Returns the placed layers' `ids`, and the
/// `warnings` of all of them.
fn import_all(s: &mut Session, p: &Value, files: &Value) -> Result<Value> {
    const CMD: &str = "file.import";
    let files = files.as_array().filter(|f| !f.is_empty()).ok_or_else(|| bad(CMD, "`files` must be a non-empty array"))?;
    if ["path", "data", "target", "width", "drag"].iter().any(|k| p.get(*k).is_some()) {
        return Err(bad(CMD, "pass `files`, or `path` or `data` for one file"));
    }
    // Every entry is checked before any is imported: a refused list changes nothing.
    for f in files {
        let entry = f.as_object().ok_or_else(|| bad(CMD, "each of `files` is {path} or {data, name}"))?;
        if let Some(k) = entry.keys().find(|k| !matches!(k.as_str(), "path" | "data" | "name")) {
            return Err(bad(CMD, format!("`files` entries take path, data and name, not `{k}`")));
        }
        let name = string(f, "path").or_else(|| string(f, "name")).unwrap_or_else(|| "import.png".into());
        if !places_as_image(&name) {
            return Err(bad(CMD, format!("`files` takes images only, not {}", file_stem(&name))));
        }
    }
    let (at, centred) = import_point(s, p);
    let room = room_param(s, p)?;
    let (mut x, y) = at;
    let gap = PLACE_ALL_GAP * s.screen_scale(s.zoom());
    let (mut ids, mut warnings) = (Vec::new(), Vec::new());
    for f in files {
        let mut one = f.clone();
        one["x"] = json!(x);
        one["y"] = json!(y);
        let out = import_one(s, &one, room)?;
        warnings.extend(out.get("warnings").and_then(Value::as_array).into_iter().flatten().cloned());
        if let Some(id) = out.get("id").and_then(crate::params::id_of) {
            ids.push(id);
            x = s.doc()?.world_bounds(id).map_or(x, |b| b.x1 + gap);
        }
    }
    if centred {
        centre_row(s, &ids, at)?;
    }
    s.set_selection(ids.clone());
    let mut out = json!({"ids": ids});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The most of the view's width or height an import scaled to the zoom takes.
const IMPORT_VIEW_SHARE: f64 = 2.0 / 3.0;

/// The share of the view a large import can always take, however near the view's edge it lands.
const IMPORT_LEAST_SHARE: f64 = 0.1;

/// The size of a screen point on the canvas at `zoom`.
fn screen_point(zoom: f64) -> f64 {
    if zoom.is_finite() && zoom > 0.0 { zoom.recip() } else { 1.0 }
}

impl crate::ViewState {
    /// The size of the view on the canvas, if it has one.
    fn size_on_canvas(&self) -> Option<(f64, f64)> {
        let point = screen_point(self.zoom);
        (self.vw > 0.0 && self.vh > 0.0).then_some((self.vw * point, self.vh * point))
    }

    /// The most of the canvas an import scaled to the zoom takes anywhere in the view.
    fn import_cap(&self) -> Option<(f64, f64)> {
        self.size_on_canvas().map(|(w, h)| (w * IMPORT_VIEW_SHARE, h * IMPORT_VIEW_SHARE))
    }

    /// The room an import put at `at`, its middle or its top-left, has before the view's edges and the
    /// bottom toolbar, at least [`IMPORT_LEAST_SHARE`] of the view. A point out of view has the whole view.
    pub fn import_room(&self, at: (f64, f64), centred: bool) -> Option<(f64, f64)> {
        let (w, h) = self.size_on_canvas()?;
        let (left, top) = (at.0 - self.cx + w / 2.0, at.1 - self.cy + h / 2.0);
        if !(0.0..=w).contains(&left) || !(0.0..=h).contains(&top) {
            return Some((w, h));
        }
        let (right, bottom) = (w - left, h - top - self.bottom_inset * screen_point(self.zoom));
        let room = |before: f64, after: f64| if centred { 2.0 * before.min(after) } else { after };
        Some((room(left, right).max(w * IMPORT_LEAST_SHARE), room(top, bottom).max(h * IMPORT_LEAST_SHARE)))
    }
}

impl Session {
    fn zoom(&self) -> f64 {
        self.ds().map_or(1.0, |d| d.view.zoom)
    }

    /// How many times its own size something is on the canvas to have that size on the screen at `zoom`,
    /// with `pref.importAssetsAtZoom` on; 1 with it off.
    pub fn screen_scale(&self, zoom: f64) -> f64 {
        if self.prefs.import_assets_at_zoom { screen_point(zoom) } else { 1.0 }
    }

    /// What an imported image or SVG of this size is scaled by: with `pref.importAssetsAtZoom` on, to its
    /// own size on the screen. One larger than [`IMPORT_VIEW_SHARE`] of the view fits that and `room`.
    pub(crate) fn import_scale(&self, size: (f64, f64), room: Option<(f64, f64)>) -> f64 {
        let own = self.screen_scale(self.zoom());
        let in_view = fitting(size, self.ds().ok().and_then(|d| d.view.import_cap()));
        let large = self.prefs.import_assets_at_zoom && own > in_view;
        if large { in_view.min(fitting(size, room)) } else { own }
    }
}

/// The largest scale at which `size` fits in `room`; a side without a length fits at any.
fn fitting(size: (f64, f64), room: Option<(f64, f64)>) -> f64 {
    let Some(room) = room else { return f64::INFINITY };
    [room.0 / size.0, room.1 / size.1].into_iter().filter(|k| k.is_finite()).fold(f64::INFINITY, f64::min)
}

/// The room a large import also has to fit: the command's `room`, else what the view has around its point.
fn room_param(s: &Session, p: &Value) -> Result<Option<(f64, f64)>> {
    let Some(room) = p.get("room").filter(|r| !r.is_null()) else {
        let (at, centred) = import_point(s, p);
        return Ok(s.ds()?.view.import_room(at, centred));
    };
    let sides = room.as_array().map(|a| a.iter().filter_map(Value::as_f64).filter(|v| *v > 0.0).collect::<Vec<_>>());
    match sides.as_deref() {
        Some([w, h]) if room.as_array().is_some_and(|a| a.len() == 2) => Ok(Some((*w, *h))),
        _ => Err(bad("file.import", "`room` is [width, height], two numbers above 0")),
    }
}

/// Where `file.import` puts what it adds, and whether that is its middle (`center`, or no `x` and `y`:
/// in the middle of the view) or its top-left.
fn import_point(s: &Session, p: &Value) -> ((f64, f64), bool) {
    let view = s.ds().map_or((0.0, 0.0), |d| (d.view.cx, d.view.cy));
    let (x, y) = (num(p, "x"), num(p, "y"));
    ((x.unwrap_or(view.0), y.unwrap_or(view.1)), boolean(p, "center").unwrap_or(x.is_none() && y.is_none()))
}

/// Make the imported SVG `frame` a group fitted to its layers, if it has any and `as_group` asks for one.
/// Returns the size it comes in with.
pub(crate) fn group_import(doc: &mut Document, frame: NodeId, as_group: bool) -> Result<(f64, f64)> {
    if as_group && !doc.get(frame)?.children.is_empty() {
        crate::cmd::structure::frame_to_group(doc, frame)?;
    }
    let n = doc.get(frame)?;
    Ok((n.width, n.height))
}

/// Scale an imported SVG by `k`. A text's box ends on a whole unit, many screen points where the import is
/// small, so its gradients are fitted to the box it gets.
pub(crate) fn scale_import(doc: &mut Document, id: NodeId, k: f64) -> Result<()> {
    if k == 1.0 {
        return Ok(());
    }
    let texts: Vec<NodeId> = doc.subtree(id).into_iter().filter(|i| doc.node(*i).is_some_and(|n| n.kind.text().is_some())).collect();
    for i in &texts {
        keep_line_height(doc.get_mut(*i)?);
    }
    crate::cmd::arrange::scale_node(doc, id, k)?;
    for i in texts {
        let n = doc.get_mut(i)?;
        let Some(size) = figcraft_text::auto_size(n) else { continue };
        let share = (n.width / size.0, n.height / size.1);
        (n.width, n.height) = size;
        let mut keep = |paints: &mut Vec<Paint>| {
            for paint in paints {
                if let PaintKind::Gradient(g) = &mut paint.kind {
                    for end in [&mut g.from, &mut g.to, &mut g.width] {
                        *end = (end.0 * share.0, end.1 * share.1);
                    }
                }
            }
        };
        keep(&mut n.strokes);
        n.fill_lists_mut(&mut keep);
    }
    fit_groups(doc, id)
}

/// Fit the groups in `id`, and `id` itself, to their layers, the innermost first.
fn fit_groups(doc: &mut Document, id: NodeId) -> Result<()> {
    for i in doc.subtree(id).into_iter().rev() {
        if doc.get(i)?.kind.bounds_follow_children() {
            doc.fit_to_children(i)?;
        }
    }
    Ok(())
}

/// Give text the height its first line has: one worked out from the font is a whole number of units, so
/// scaled text would sit higher or lower.
fn keep_line_height(n: &mut Node) {
    let Some(height) = figcraft_text::layout_node(n).and_then(|(text, _)| Some(text.lines.first()?.height)) else { return };
    if let NodeKind::Text(text) = &mut n.kind {
        let keep = |style: &mut TextStyle| {
            if !matches!(style.line_height, LineHeight::Pixels(_)) {
                style.line_height = LineHeight::Pixels(height);
            }
        };
        keep(&mut text.style);
        text.runs.iter_mut().for_each(|run| keep(&mut run.style));
    }
}

/// The top-left of an import of `size` centred on `at`: on a whole unit, or a whole screen point where a
/// unit is larger than one.
fn centred_corner(s: &Session, at: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    let step = screen_point(s.zoom()).min(1.0);
    let corner = |middle: f64, length: f64| ((middle - length / 2.0) / step).round() * step;
    (corner(at.0, size.0), corner(at.1, size.1))
}

/// Put the imported layer `id` at `at`, its middle or its top-left.
fn place_import(s: &mut Session, id: NodeId, at: (f64, f64), centred: bool) -> Result<()> {
    let n = s.doc()?.get(id)?;
    let corner = if centred { centred_corner(s, at, (n.width, n.height)) } else { at };
    s.doc_mut()?.get_mut(id)?.transform = figcraft_geom::Affine::translate(corner);
    Ok(())
}

/// Centre the row of imported layers `ids` on `at`.
fn centre_row(s: &mut Session, ids: &[NodeId], at: (f64, f64)) -> Result<()> {
    let doc = s.doc()?;
    let Some(row) = ids.iter().filter_map(|id| doc.world_bounds(*id)).reduce(|a, b| a.union(b)) else { return Ok(()) };
    let (x, y) = centred_corner(s, at, (row.width(), row.height()));
    let by = figcraft_geom::Affine::translate((x - row.x0, y - row.y0));
    let doc = s.doc_mut()?;
    for id in ids {
        let n = doc.get_mut(*id)?;
        n.transform = by * n.transform;
    }
    Ok(())
}

pub(super) fn import(s: &mut Session, p: &Value) -> Result<Value> {
    if let Some(files) = p.get("files") {
        return import_all(s, p, files);
    }
    let room = room_param(s, p)?;
    import_one(s, p, room)
}

/// [`import`] of one file; a large image or SVG also fits `room`, on the canvas.
fn import_one(s: &mut Session, p: &Value, room: Option<(f64, f64)>) -> Result<Value> {
    let path = string(p, "path");
    let variables = variables_param("file.import", p, false)?;
    let (bytes, name) = if let Some(path) = &path {
        let bytes = if ext(path) == "csv" { super::load::read_capped(path, crate::board_table::MAX_CSV_BYTES)? } else { read(path)? };
        (bytes, path.clone())
    } else if let Some(d) = string(p, "data") {
        let d = d.split_once(',').map(|(_, b)| b.to_string()).unwrap_or(d);
        let name = string(p, "name").unwrap_or_else(|| "import.png".into());
        // Every 4 base64 characters decode to 3 bytes, less the final padding: a CSV too large isn't decoded.
        let t = d.trim();
        let padding = t.bytes().rev().take(2).filter(|&b| b == b'=').count() as u64;
        if ext(&name) == "csv" && (t.len() as u64 / 4 * 3).saturating_sub(padding) > crate::board_table::MAX_CSV_BYTES {
            return Err(crate::board_table::csv_too_large());
        }
        (base64::engine::general_purpose::STANDARD.decode(d.trim()).map_err(|e| bad("file.import", e.to_string()))?, name)
    } else {
        return Err(bad("file.import", "pass `path` or `data`"));
    };
    let page = s.page()?;
    let (at, centred) = import_point(s, p);
    if !places_as_image(&name) && ["target", "width", "drag"].iter().any(|k| p.get(*k).is_some()) {
        return Err(bad("file.import", "`target`, `width` and `drag` are for images"));
    }
    match ext(&name).as_str() {
        "csv" => crate::board_table::import_csv(s, &bytes, p),
        "svg" => {
            let as_group = s.prefs.import_assets_as_groups;
            let imported = figcraft_svg::import_svg_with_notes(s.doc_mut()?, &bytes, page, at.0, at.1, &file_stem(&name))
                .map_err(|e| EngineError::Other(e.to_string()))?;
            let id = imported.frame;
            let size = group_import(s.doc_mut()?, id, as_group)?;
            let scale = s.import_scale(size, room);
            scale_import(s.doc_mut()?, id, scale)?;
            place_import(s, id, at, centred)?;
            s.set_selection(vec![id]);
            let mut out = json!({"id": id});
            if !imported.notes.is_empty() {
                out["warnings"] = json!(imported.notes);
            }
            Ok(out)
        }
        "figcraft" | "json" | "fig" | "jam" | "sketch" | "penpot" | "xd" => {
            let resolver = path.as_deref().map(rest_images);
            let images: figcraft_format::rest::ImageResolver = match &resolver {
                Some(r) => r,
                None => &figcraft_format::rest::no_images,
            };
            let sibling = if variables.is_none() { path.as_deref().and_then(sibling_variables) } else { None };
            let higher = boolean(p, "higherFigLimits").unwrap_or(false);
            let (mut other, rest, retryable) = load_with(&bytes, &name, variables.as_ref().or(sibling.as_ref()), images, higher)?;
            theme_pages(s, &mut other);
            let summary = import_summary(&other.doc);
            let pages = append_pages(s.doc_mut()?, &other.doc)?;
            if !other.issues.is_empty() {
                s.message = Some(match other.issues.as_slice() {
                    [one] => format!("{}: {one}", file_stem(&name)),
                    more => format!("{}: {} import warnings; first: {}", file_stem(&name), more.len(), more[0]),
                });
            }
            let mut out = json!({"pages": pages, "summary": summary});
            if rest || !other.issues.is_empty() {
                out["warnings"] = json!(other.issues);
            }
            if retryable {
                out["retryWithHigherFigLimits"] = json!(true);
            }
            Ok(out)
        }
        _ => {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let mut place = json!({"data": b64, "x": at.0, "y": at.1, "name": file_stem(&name)});
            for key in ["target", "width", "drag"] {
                if let Some(v) = p.get(key) {
                    place[key] = v.clone();
                }
            }
            let out = crate::cmd::create::place_image_scaled(s, &place, |s, size| s.import_scale(size, room))?;
            let new_layer = ["target", "drag"].iter().all(|k| p.get(*k).is_none_or(Value::is_null));
            if centred
                && new_layer
                && let Some(id) = out.get("id").and_then(crate::params::id_of)
            {
                place_import(s, id, at, true)?;
            }
            Ok(out)
        }
    }
}

/// Append `other`'s pages (with their settings and flows, its images, styles and variables) to
/// `doc`. Ids are remapped across all pages at once, so instances keep their main, instance layers
/// their source and interactions and flows their targets wherever those are. Styles, variables and
/// collections the document already has (the same under the same id, as when a file comes in
/// again) and library copies are shared; others whose id the document uses for something else get
/// new ids, and what comes in names them by those ([`Renames`]).
pub(super) fn append_pages(doc: &mut Document, other: &Document) -> Result<Vec<NodeId>> {
    let renames = Renames::new(doc, other);
    let renamed;
    let other = if renames.is_empty() {
        other
    } else {
        renamed = renames.applied(other);
        &renamed
    };
    for (k, v) in &other.images {
        doc.images.entry(k.clone()).or_insert_with(|| v.clone());
    }
    for st in &other.styles {
        if !doc.styles.iter().any(|s| s.id == st.id) {
            doc.styles.push(st.clone());
        }
    }
    let have: std::collections::BTreeSet<String> = doc.variables.collections.iter().map(|c| c.id.clone()).collect();
    doc.variables.collections.extend(other.variables.collections.iter().filter(|c| !have.contains(&c.id)).cloned());
    let have: std::collections::BTreeSet<String> = doc.variables.variables.iter().map(|v| v.id.clone()).collect();
    doc.variables.variables.extend(other.variables.variables.iter().filter(|v| !have.contains(&v.id)).cloned());
    let mut map = std::collections::BTreeMap::new();
    for pg in &other.pages {
        for id in other.subtree(*pg).into_iter().skip(1) {
            map.insert(id, doc.alloc_id());
        }
    }
    // Library copies a .fig import keeps (cached definitions) have no library record to follow:
    // the layers of its store come along into the store of `doc`. Recorded copies are left to
    // `merge_store`, which shares them with copies `doc` already has.
    let cached: Vec<NodeId> = other
        .library_store()
        .and_then(|s| other.node(s))
        .map(|s| s.children.iter().copied().filter(|root| other.libraries.import_of(*root).is_none()).collect())
        .unwrap_or_default();
    for root in &cached {
        for id in other.subtree(*root) {
            map.insert(id, doc.alloc_id());
        }
    }
    let mut new_pages = Vec::new();
    for pg in &other.pages {
        let Some(pn) = other.node(*pg) else { continue };
        let np = doc.add_page(&pn.name);
        let mut kind = pn.kind.clone();
        if let NodeKind::Page { flows, .. } = &mut kind {
            flows.retain_mut(|f| map.get(&f.start).map(|n| f.start = *n).is_some());
        }
        if let Some(n) = doc.node_mut(np) {
            n.kind = kind;
        }
        for c in &pn.children {
            let nodes: Vec<Node> = other.subtree(*c).into_iter().filter_map(|i| other.node(i).cloned()).collect();
            doc.paste_nodes(&nodes, &map, *c, np, None)?;
        }
        new_pages.push(np);
    }
    if !cached.is_empty() {
        let store = doc.ensure_library_store();
        for root in &cached {
            let nodes: Vec<Node> = other.subtree(*root).into_iter().filter_map(|i| other.node(i).cloned()).collect();
            doc.paste_nodes(&nodes, &map, *root, store, None)?;
        }
    }
    for new in map.values() {
        let src = doc.node(*new).and_then(|n| n.source).and_then(|s| map.get(&s).copied());
        if let (Some(src), Some(n)) = (src, doc.node_mut(*new)) {
            n.source = Some(src);
        }
    }
    crate::library::merge_store(doc, other, &map)?;
    Ok(new_pages)
}
