use super::export::export_fig;
use super::load::{ext, file_stem, write};
use super::open::remember;
use super::*;

/// Thumbnail PNG of the chosen frame, or the first page's content (file browsers / home screen).
pub fn thumbnail(doc: &Document) -> Option<Vec<u8>> {
    let render = |page, b: figcraft_geom::Rect, solo| {
        let scale = (400.0 / b.width().max(b.height()).max(1.0)).min(2.0);
        let view = figcraft_render::View {
            origin: (b.x0, b.y0),
            scale,
            width: (b.width() * scale).ceil().max(1.0) as u32,
            height: (b.height() * scale).ceil().max(1.0) as u32,
        };
        let opts = figcraft_render::Options { solo, ..Default::default() };
        let pix = figcraft_render::render_view(doc, page, &view, &opts)?;
        figcraft_render::encode_png(&pix).ok()
    };
    doc.ids()
        .find_map(|id| {
            let n = doc.node(id)?;
            if !n.kind.is_frame_like() || n.plugin_data.get("figcraft.thumbnail").map(String::as_str) != Some("true") {
                return None;
            }
            // Hidden library-store pages are not document pages.
            let page = doc.page_of(id).filter(|p| doc.pages.contains(p))?;
            let b = figcraft_render::export_bounds(doc, id)?;
            if ![b.x0, b.y0, b.x1, b.y1, b.width(), b.height()].into_iter().all(f64::is_finite) || b.width() <= 0.0 || b.height() <= 0.0 {
                return None;
            }
            render(page, b, Some(id))
        })
        .or_else(|| {
            let page = doc.first_page()?;
            render(page, doc.page_content_bounds(page)?, None)
        })
}

/// The `.figcraft` file for a document: content, thumbnail and version history.
pub fn file_bytes(ds: &DocState) -> Result<Vec<u8>> {
    FileSnapshot::of(ds).encode()
}

/// [`file_bytes`] for the file at `path` (library links are stored relative to its folder too).
pub fn file_bytes_at(ds: &DocState, path: &str) -> Result<Vec<u8>> {
    FileSnapshot::of(ds).encode_at(Some(path))
}

/// A document's file as it is at one moment, so the slow part of saving it (the thumbnail and the
/// encoding) can run on another thread while editing goes on: [`encode`](Self::encode) there, then
/// [`save`](Self::save) the bytes back on the session's thread.
#[derive(Clone, Debug)]
pub struct FileSnapshot {
    uid: u64,
    path: Option<String>,
    doc: Arc<Document>,
    /// The document as last saved when the snapshot was taken: another save since makes it stale.
    saved: Arc<Document>,
    /// The tab's [`DocState::saves`] then: a save since, even one that changed only its branches,
    /// makes the snapshot stale.
    saves: u64,
    page: NodeId,
    versions: Vec<Version>,
    branches: Vec<figcraft_format::Branch>,
    /// Why the file can't be written now ([`DocState::saved_design`]): encoding it fails.
    refused: Option<String>,
}

impl FileSnapshot {
    pub fn of(ds: &DocState) -> Self {
        let (doc, refused) = match ds.saved_design() {
            Ok(doc) => (doc, None),
            Err(why) => (ds.doc.clone(), Some(why)),
        };
        Self {
            uid: ds.uid,
            path: ds.path.clone(),
            doc,
            saved: ds.saved_doc.clone(),
            saves: ds.saves,
            page: ds.page,
            versions: ds.versions.clone(),
            branches: ds.branches.clone(),
            refused,
        }
    }

    /// The uid of the tab the snapshot was taken of.
    pub fn uid(&self) -> u64 {
        self.uid
    }

    /// The file's bytes: content, thumbnail and version history.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.encode_at(self.path.as_deref())
    }

    /// [`encode`](Self::encode) for the file at `path`: library links also say where their
    /// files are from its folder.
    fn encode_at(&self, path: Option<&str>) -> Result<Vec<u8>> {
        let (doc, thumb) = self.prepared(path)?;
        figcraft_format::save_bytes_with_history(&doc, thumb.as_deref(), &self.versions, &self.branches)
            .map_err(|e| EngineError::Other(e.to_string()))
    }

    /// The document as written to the file at `path` (it opens on its opening page, library links
    /// relative to its folder, the faces its text is set in recorded) and its thumbnail.
    fn prepared(&self, path: Option<&str>) -> Result<(Document, Option<Vec<u8>>)> {
        if let Some(why) = &self.refused {
            return Err(EngineError::Other(format!("{} wasn't saved: {why}", self.doc.name)));
        }
        let mut doc = (*self.doc).clone();
        // The same choice a join makes, also when two people chose at once.
        doc.current_page = Some(crate::cmd::page::opening_choice(&doc).unwrap_or(self.page));
        if let Some(path) = path {
            crate::library::relate_links(&mut doc, path);
        }
        crate::fonts::record(&mut doc);
        let thumb = thumbnail(&doc);
        Ok((doc, thumb))
    }

    /// Write `bytes` (this snapshot's [`encode`](Self::encode)) to the document's file: it is saved
    /// as of the snapshot, and edits since stay unsaved. False (nothing written) when the document
    /// was closed, saved, reverted or given another path since: the bytes are out of date.
    pub fn save(self, s: &mut Session, bytes: &[u8]) -> Result<bool> {
        let Some(ds) = self.tab(s) else {
            return Ok(false);
        };
        let path = self.path.as_deref().ok_or(EngineError::NoDocument)?;
        refuse_dropping_images(ds, path)?;
        refuse_overwriting_changes(ds.on_disk.as_ref(), path)?;
        write(path, bytes)?;
        ds.note_on_disk();
        Ok(self.saved_as_of(s))
    }

    /// `out`, the result of saving this snapshot, with a warning when the file couldn't record
    /// every font its text uses ([`crate::fonts::records_every_font`]).
    pub fn with_font_warning(&self, out: Value) -> Value {
        with_font_warning(&self.doc, out)
    }

    /// The bytes of this snapshot reached their destination some time after it was taken (a page
    /// hosting the browser build confirmed it stored them): the file is saved as of the snapshot,
    /// and edits made since stay unsaved, as [`save`](Self::save) leaves them. False (nothing
    /// changes) when the tab was closed, saved, reverted or given another path since.
    pub fn delivered(self, s: &mut Session) -> bool {
        self.saved_as_of(s)
    }

    /// The tab this snapshot was taken of, unless it was closed, saved, reverted or given another
    /// path since.
    fn tab<'a>(&self, s: &'a mut Session) -> Option<&'a mut DocState> {
        s.docs.iter_mut().find(|d| self.is_of(d))
    }

    /// Another download of the same tab was delivered: taken of the tab as saved `before` (its
    /// [`saves`](DocState::saves) and saved document) that, this one is still of the tab's own file,
    /// now saved as `now`. Any other save leaves it stale.
    fn saved_since(&mut self, before: (u64, &Arc<Document>), now: (u64, &Arc<Document>)) {
        if self.saves == before.0 && Arc::ptr_eq(&self.saved, before.1) {
            self.saves = now.0;
            self.saved = now.1.clone();
        }
    }

    /// Taken of tab `d` as it still is: not closed, saved, reverted or given another path since.
    fn is_of(&self, d: &DocState) -> bool {
        d.uid == self.uid && d.path == self.path && d.saves == self.saves && Arc::ptr_eq(&d.saved_doc, &self.saved)
    }

    /// Mark the tab (and its branch tabs) saved as of this snapshot; false when [`tab`](Self::tab)
    /// finds none.
    ///
    /// A branch tab can be edited while the file is written, so each is saved only as of its branch
    /// in the snapshot: [`branch_tabs_saved`] would lose those edits. Its `versions_changed` stays,
    /// as [`crate::branches::sync`] clears it once its versions are in the branch.
    fn saved_as_of(self, s: &mut Session) -> bool {
        // The history or branches (a branch tab's too) may have changed since: then they still
        // count as unsaved. Compared as they are, not by revision: commands that change neither
        // advance it, and a branch tab's review or edit changes the main file's without it.
        let branches = crate::branches::current(s, self.uid);
        let Some(ds) = self.tab(s) else { return false };
        if same_versions(&ds.versions, &self.versions) && same_branches(&branches, &self.branches) {
            ds.versions_changed = false;
        }
        ds.saved_doc = self.doc;
        ds.saves += 1;
        ds.revision += 1;
        for tab in &mut s.docs {
            let Some((_, id)) = tab.branch_of.as_ref().filter(|(main, _)| *main == self.uid) else { continue };
            if let Some(branch) = self.branches.iter().find(|b| b.id == *id) {
                tab.saved_doc = branch.head.clone();
            }
        }
        true
    }
}

/// The two histories hold the same versions, named and described the same.
fn same_versions(a: &[Version], b: &[Version]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| a.id == b.id && a.name == b.name && a.description == b.description && a.time == b.time && a.auto == b.auto)
}

/// The two lists hold the same branches, with the same documents, reviews and histories.
fn same_branches(a: &[figcraft_format::Branch], b: &[figcraft_format::Branch]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.id == b.id
                && a.name == b.name
                && a.time == b.time
                && a.client == b.client
                && a.state == b.state
                && a.reviewers == b.reviewers
                && Arc::ptr_eq(&a.base, &b.base)
                && Arc::ptr_eq(&a.head, &b.head)
                && same_versions(&a.versions, &b.versions)
        })
}

/// The downloads a tab keeps waiting for `file.markSaved`: older ones are dropped (and stay unsaved).
const DOWNLOADS_KEPT: usize = 4;

/// The id the next download (`file.saveAs {data: true}`) gets.
static NEXT_DOWNLOAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn refuse_dropping_images(ds: &DocState, path: &str) -> Result<()> {
    match ds.images_lost_saving_to(path) {
        Some(count) => Err(EngineError::Other(format!(
            "{} wasn't saved: {count} of its images weren't loaded (together they pass what FigCraft reads from one file), and saving over it would delete them. Save it under another name; this file keeps them.",
            file_stem(path)
        ))),
        None => Ok(()),
    }
}

/// Saving over the tab's own file would lose what another app wrote to it since (#1330).
fn refuse_overwriting_changes(on_disk: Option<&crate::library::Stamp>, path: &str) -> Result<()> {
    match (on_disk, crate::library::stat(path)) {
        (Some(was), Ok(now)) if now != *was => Err(EngineError::Other(format!(
            "{} wasn't saved: the file changed on disk since it was opened or saved here (another app or figcraft-cli wrote to it), and saving would replace those changes. Revert to saved to load them, or Save as to keep this version as well.",
            file_stem(path)
        ))),
        _ => Ok(()),
    }
}

/// The branch tabs of the file in tab `uid` were saved with it, as they are now (a save finishing
/// later is [`FileSnapshot::saved_as_of`]).
fn branch_tabs_saved(s: &mut Session, uid: u64) {
    for tab in s.docs.iter_mut().filter(|d| d.branch_of.as_ref().is_some_and(|(m, _)| *m == uid)) {
        tab.mark_saved();
    }
}

pub(super) fn color_profile(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.colorProfile";
    let Some(name) = string(p, "profile") else {
        s.request_ui("dialog.colorProfile", json!({}));
        return Ok(json!({"profile": s.doc()?.color_profile.id(), "changed": false}));
    };
    let profile = figcraft_color::ColorProfile::parse(&name).ok_or_else(|| bad(cmd, "profile: srgb or displayP3"))?;
    let convert = boolean(p, "convert").unwrap_or(true);
    let changed = s.doc()?.color_profile != profile && s.doc_mut()?.set_color_profile(profile, convert);
    Ok(json!({"profile": profile.id(), "changed": changed}))
}

/// Native saves act on the current document; a `.fig` copy exports the version shown, and a
/// pending Save As choice must leave it shown until its destination is known.
pub(crate) fn save_ends_preview(s: &Session, cmd: &str, p: &Value) -> bool {
    let path =
        string(p, "path").or_else(|| if cmd == "file.save" { s.docs.get(crate::branches::file_tab(s)).and_then(|ds| ds.path.clone()) } else { None });
    path.is_some_and(|path| ext(&path) != "fig") || (cmd == "file.saveAs" && wants_data(p))
}

/// `file.saveAs` asked for the file's bytes instead of a path to write (the browser's download).
fn wants_data(p: &Value) -> bool {
    p.get("data").and_then(Value::as_bool) == Some(true)
}

/// Save the file of the active tab (the main file for a branch tab, with its branches), or export
/// the active document as an experimental `.fig` copy without changing its native save state.
/// Without a path the file comes back as base64 `data` for the caller to deliver (#969). Saved
/// to another file, the document takes that file's name, as its tab does.
fn save_to(s: &mut Session, path: Option<String>, overwrite: bool) -> Result<Value> {
    if let Some(path) = path.as_deref().filter(|p| ext(p) == "fig") {
        return export_fig(s, &json!({"path": path}));
    }
    let i = crate::branches::file_tab(s);
    let Some(path) = path else {
        // A download writes over no file.
        let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
        let snapshot = FileSnapshot::of(ds);
        let bytes = snapshot.encode()?;
        // The download can still be refused: the caller marks the file saved once it was delivered,
        // as it was then, not as the tab is by that time (`file.markSaved` with its id). Each
        // download keeps its own snapshot, so acknowledging one never marks a later one's edits.
        // Unique in the session: an acknowledgement finds its tab, whichever is active.
        let id = NEXT_DOWNLOAD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut downloads = std::mem::take(&mut ds.downloads);
        downloads.retain(|(_, d)| d.is_of(ds));
        if downloads.len() >= DOWNLOADS_KEPT {
            downloads.drain(..=downloads.len() - DOWNLOADS_KEPT);
        }
        downloads.push((id, snapshot));
        ds.downloads = downloads;
        let name = format!("{}.figcraft", ds.doc.name);
        let out = json!({"name": name, "bytes": bytes.len(), "download": id, "data": base64::engine::general_purpose::STANDARD.encode(&bytes)});
        return Ok(with_font_warning(&ds.doc, out));
    };
    check_destination(s, i, &path, overwrite)?;
    save_native(s, i, path, overwrite)
}

/// Write tab `i`'s file to `path` (its checks passed) and mark it saved.
#[cfg(not(target_arch = "wasm32"))]
fn save_native(s: &mut Session, i: usize, path: String, overwrite: bool) -> Result<Value> {
    let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
    Ok(PreparedNativeSave::of(ds, path, overwrite)?.write()?.commit(s))
}

/// Write tab `i`'s file to `path` (its checks passed) and mark it saved.
#[cfg(target_arch = "wasm32")]
fn save_native(s: &mut Session, i: usize, path: String, _overwrite: bool) -> Result<Value> {
    let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
    let snapshot = named_snapshot(ds, &path);
    let bytes = snapshot.encode_at(Some(&path))?;
    write(&path, &bytes)?;
    let snapshot_doc = snapshot.doc.clone();
    if ds.pending_merge.is_some() {
        // The tab keeps showing the undecided merge, which stays unsaved.
        Arc::make_mut(&mut ds.doc).name.clone_from(&snapshot_doc.name);
    } else {
        ds.doc = snapshot.doc;
    }
    ds.path = Some(path.clone());
    ds.note_on_disk();
    mark_tab_saved(s, i)?;
    remember(s, &path);
    Ok(with_font_warning(&snapshot_doc, json!({"path": path, "bytes": bytes.len()})))
}

/// `out`, a save's result, with a warning when the file couldn't record every font `doc` uses
/// ([`crate::fonts::records_every_font`]).
fn with_font_warning(doc: &Document, mut out: Value) -> Value {
    if !crate::fonts::records_every_font(doc) {
        out["warnings"] =
            json!(["the file's font record may be incomplete: text is bound to font variables in more mode combinations than are checked"]);
    }
    out
}

/// A download's file (`download`) was delivered, or the active tab's file as it is now
/// (`current`) was written some other way: it is saved, with its branch tabs, as of then.
pub(super) fn mark_saved(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.markSaved";
    let id = match p.get("download") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(cmd, "download: the id `file.saveAs {data: true}` returned"))?),
    };
    let id = match (id, boolean(p, "current") == Some(true)) {
        (Some(id), false) => id,
        (None, true) => {
            let i = crate::branches::file_tab(s);
            return Ok(json!({"saved": mark_tab_saved(s, i)?}));
        }
        (Some(_), true) => return Err(bad(cmd, "download or current, not both")),
        // Named neither, as before downloads had ids: the active file's download, when it has just
        // one still of the file as it is saved. With more, which one arrived is unclear.
        (None, false) => {
            let i = crate::branches::file_tab(s);
            let eligible: Vec<u64> =
                s.docs.get(i).map(|ds| ds.downloads.iter().filter(|(_, d)| d.is_of(ds)).map(|(id, _)| *id).collect()).unwrap_or_default();
            match eligible.as_slice() {
                [only] => *only,
                _ => {
                    return Err(bad(
                        cmd,
                        "download: the id `file.saveAs {data: true}` returned (or current: true for the file as it is now, written another way)",
                    ));
                }
            }
        }
    };
    // The tab the download was taken of, whichever is active now. Unknown: acknowledged already,
    // or dropped for later ones; nothing is marked.
    let Some(ds) = s.docs.iter_mut().find(|d| d.downloads.iter().any(|(d, _)| *d == id)) else {
        return Ok(json!({"saved": false}));
    };
    let at = ds.downloads.iter().position(|(d, _)| *d == id).unwrap_or_default();
    // A download is saved as it was taken: edits, server decisions and checkpoints since stay
    // unsaved; nothing is when the tab was saved, reverted or given another path meanwhile. Older
    // downloads go with it; later ones stay to be acknowledged.
    let Some((_, download)) = ds.downloads.drain(..=at).next_back() else { return Ok(json!({"saved": false})) };
    let (uid, was) = (ds.uid, (ds.saves, ds.saved_doc.clone()));
    let saved = download.delivered(s);
    if saved {
        // Later downloads were taken of the file as saved before this one; it is still the tab's
        // own file, so they stay good to acknowledge.
        if let Some(ds) = s.docs.iter_mut().find(|d| d.uid == uid) {
            let now = (ds.saves, ds.saved_doc.clone());
            for (_, later) in &mut ds.downloads {
                later.saved_since((was.0, &was.1), (now.0, &now.1));
            }
        }
    }
    Ok(json!({"saved": saved}))
}

/// Tab `i`'s file as it is now was written. While a merge waits for the server that is only the
/// design without it ([`DocState::saved_design`]); none (false) while an edit needs the merge.
fn mark_tab_saved(s: &mut Session, i: usize) -> Result<bool> {
    let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
    let Ok(saved) = ds.saved_design() else { return Ok(false) };
    ds.mark_saved();
    ds.saved_doc = saved;
    ds.revision += 1;
    let uid = ds.uid;
    branch_tabs_saved(s, uid);
    Ok(true)
}

/// A native save's checks and snapshot, taken on the session's thread so the slow part (the
/// thumbnail, the encoding and the write) can run on another: [`write`](Self::write) there, then
/// [`commit`](CompletedNativeSave::commit) back here. `file.save` runs the three in a row.
#[cfg(not(target_arch = "wasm32"))]
pub struct PreparedNativeSave {
    snapshot: FileSnapshot,
    path: String,
    /// The tab's document when the snapshot was taken, before it took the new file's name.
    before: Arc<Document>,
    extra_stores: Vec<Arc<dyn figcraft_doc::ImageLoader>>,
    /// The tab's own file as it was on disk, rechecked right before it is replaced: another app
    /// can change it while the file is written. `None` with `overwrite` or for another file.
    on_disk: Option<crate::library::Stamp>,
    /// Open until the tab is reverted or closed ([`cancel_saves`]); held while the file is replaced.
    gate: Arc<std::sync::Mutex<bool>>,
}

/// A native save written to disk, to [`commit`](Self::commit) on the session's thread.
#[cfg(not(target_arch = "wasm32"))]
pub struct CompletedNativeSave {
    prepared: PreparedNativeSave,
    bytes: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl PreparedNativeSave {
    /// `file.save` with `p`, prepared as [`Session::execute`] would start it, for writing on
    /// another thread. `None` when the command must run itself: a `.fig` copy, a file with no path
    /// yet, or a version shown in place of the document.
    pub fn prepare(s: &mut Session, p: &Value) -> Result<Option<Self>> {
        crate::cmd::refuse_unknown_params("file.save", p)?;
        crate::branches::sync(s);
        let i = crate::branches::file_tab(s);
        let ds = s.docs.get(i).ok_or(EngineError::NoDocument)?;
        let Some(path) = string(p, "path").or_else(|| ds.path.clone()).filter(|path| ds.preview.is_none() && ext(path) != "fig") else {
            return Ok(None);
        };
        let overwrite = p.get("overwrite").and_then(Value::as_bool) == Some(true);
        check_destination(s, i, &path, overwrite)?;
        let prepared = Self::of(s.docs.get_mut(i).ok_or(EngineError::NoDocument)?, path, overwrite)?;
        s.save_gates.retain(|(_, gate)| gate.strong_count() > 0);
        s.save_gates.push((prepared.snapshot.uid, Arc::downgrade(&prepared.gate)));
        Ok(Some(prepared))
    }

    /// The snapshot of `ds` saved to `path` (whose checks passed), with the images it needs from
    /// the file it replaces pinned.
    fn of(ds: &mut DocState, path: String, overwrite: bool) -> Result<Self> {
        let snapshot = named_snapshot(ds, &path);
        // Not the tab's own document while a merge is undecided: the tab keeps showing it.
        let before = if ds.pending_merge.is_none() { ds.doc.clone() } else { snapshot.doc.clone() };
        let live = figcraft_format::collect_live_images(&snapshot.doc, &snapshot.versions, &snapshot.branches);
        let extra_stores = ds.pin_lazy_images_before_replace(&path, &live)?;
        let own_file = ds.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, &path));
        let on_disk = ds.on_disk.clone().filter(|_| !overwrite && own_file);
        Ok(Self { snapshot, path, before, extra_stores, on_disk, gate: Arc::new(std::sync::Mutex::new(true)) })
    }

    /// Render the thumbnail and write the file atomically (any thread).
    pub fn write(self) -> Result<CompletedNativeSave> {
        let (doc_to_save, thumb) = self.snapshot.prepared(Some(&self.path))?;
        let written = crate::file_access::save_native_file(
            &self.path,
            &doc_to_save,
            thumb.as_deref(),
            &self.snapshot.versions,
            &self.snapshot.branches,
            &self.extra_stores,
            || {
                // Held through the rename: a revert or close waits for it, or shuts the gate first.
                let open = self.gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if !*open {
                    return Err(EngineError::Other(format!(
                        "{} wasn't saved: it was reverted or closed while it was being written",
                        file_stem(&self.path)
                    )));
                }
                refuse_overwriting_changes(self.on_disk.as_ref(), &self.path)?;
                Ok(open)
            },
        )?;
        Ok(CompletedNativeSave { prepared: self, bytes: usize::try_from(written).unwrap_or(usize::MAX) })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl CompletedNativeSave {
    /// The tab is saved as of the snapshot; edits made while the file was written stay unsaved.
    /// Nothing changes when the tab was closed, saved, reverted or given another path since.
    pub fn commit(self, s: &mut Session) -> Value {
        let Self { prepared: PreparedNativeSave { mut snapshot, path, before, .. }, bytes } = self;
        if let Some(ds) = snapshot.tab(s) {
            if snapshot.path.as_deref() != Some(path.as_str()) {
                if Arc::ptr_eq(&ds.doc, &before) {
                    // No edit since: the tab shows the saved document itself, so it reads as saved.
                    ds.doc = snapshot.doc.clone();
                } else {
                    Arc::make_mut(&mut ds.doc).name = file_stem(&path);
                }
                ds.path = Some(path.clone());
                snapshot.path = Some(path.clone());
            }
            ds.note_on_disk();
        }
        let out = with_font_warning(&snapshot.doc, json!({"path": path, "bytes": bytes}));
        snapshot.saved_as_of(s);
        remember(s, &path);
        out
    }
}

/// Tab `uid` was reverted or closed: its background saves still to replace the file don't, so the
/// file keeps what the tab went back to. One replacing it right now finishes first.
pub(crate) fn cancel_saves(s: &mut Session, uid: u64) {
    s.save_gates.retain(|(u, gate)| match gate.upgrade() {
        Some(gate) if *u == uid => {
            *gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
            false
        }
        Some(_) => true,
        None => false,
    });
}

/// The snapshot of `ds` written to `path`: saved to another file, the document takes its name.
fn named_snapshot(ds: &DocState, path: &str) -> FileSnapshot {
    let mut snapshot = FileSnapshot::of(ds);
    if ds.path.as_deref() != Some(path) {
        Arc::make_mut(&mut snapshot.doc).name = file_stem(path);
    }
    snapshot
}

/// Refuse writing tab `i`'s file to `path` when another tab has that file open, when it would drop
/// images that weren't loaded, or (without `overwrite`) when its own file changed on disk.
fn check_destination(s: &Session, i: usize, path: &str, overwrite: bool) -> Result<()> {
    if s.docs.iter().enumerate().any(|(j, d)| j != i && d.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, path))) {
        return Err(EngineError::Other(format!("{} is already open in another tab: switch to it, or save under another name", file_stem(path))));
    }
    let ds = s.docs.get(i).ok_or(EngineError::NoDocument)?;
    refuse_dropping_images(ds, path)?;
    if !overwrite && ds.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, path)) {
        refuse_overwriting_changes(ds.on_disk.as_ref(), path)?;
    }
    Ok(())
}

/// Save to an explicit or current native path, retaining the explicit overwrite opt-in and
/// requesting Save as when no usable native path exists.
pub(super) fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let overwrite = p.get("overwrite").and_then(Value::as_bool) == Some(true);
    if let Some(path) = string(p, "path") {
        return save_to(s, Some(path), overwrite);
    }
    let ds = s.docs.get(crate::branches::file_tab(s)).ok_or(EngineError::NoDocument)?;
    match ds.path.clone() {
        // Earlier builds wrote native data under a .fig name: never overwrite that file with an export.
        Some(path) if ext(&path) == "fig" => {
            s.request_ui("dialog.saveAs", json!({}));
            Err(EngineError::Disabled("file.save".into(), "the saved path ends in .fig: choose Save as or pass `path`".into()))
        }
        Some(path) => save_to(s, Some(path), overwrite),
        None => {
            s.request_ui("dialog.saveAs", json!({}));
            Err(EngineError::Disabled("file.save".into(), "the file has no path yet: pass `path`".into()))
        }
    }
}

pub(super) fn save_as(s: &mut Session, p: &Value) -> Result<Value> {
    match string(p, "path") {
        Some(mut path) => {
            if ext(&path).is_empty() {
                path.push_str(".figcraft");
            }
            save_to(s, Some(path), false)
        }
        None if wants_data(p) => save_to(s, None, false),
        None => {
            s.request_ui("dialog.saveAs", json!({}));
            Err(EngineError::Disabled("file.saveAs".into(), "pass `path`".into()))
        }
    }
}
