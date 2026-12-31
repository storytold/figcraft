use super::export::export_fig;
#[cfg(target_arch = "wasm32")]
use super::load::write;
use super::load::{ext, file_stem};
use super::open::remember;
use super::*;
use crate::doc_state::DiskChange;

/// Whether `id` can be the file's cover: a frame, or a section on a board.
pub fn can_be_cover(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| n.kind.is_frame_like() || (doc.kind == FileKind::Board && matches!(n.kind, NodeKind::Section { .. })))
}

/// Whether this layer carries a custom cover marker belonging to it.
pub fn is_chosen_cover(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.node(id) else { return false };
    let Some(marker) = n.plugin_data.get("figcraft.thumbnail") else { return false };
    // Copies have a different generation token. Older files marked frames with plain "true".
    can_be_cover(doc, id) && (u128::from_str_radix(marker, 16) == Ok(n.guid.0) || (marker == "true" && n.kind.is_frame_like()))
}

/// Thumbnail PNG of the chosen cover ([`can_be_cover`]), or the first page's content (file browsers / home screen).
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
            if !is_chosen_cover(doc, id) {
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
#[derive(Clone)]
pub struct FileSnapshot {
    uid: u64,
    path: Option<String>,
    revision: u64,
    history_revision: u64,
    doc: Arc<Document>,
    /// The document as last saved when the snapshot was taken: another save since makes it stale.
    saved: Arc<Document>,
    page: NodeId,
    versions: Vec<Version>,
    branches: Vec<figcraft_format::Branch>,
}

impl FileSnapshot {
    pub fn of(ds: &DocState) -> Self {
        Self {
            uid: ds.uid,
            path: ds.path.clone(),
            revision: ds.revision,
            history_revision: ds.history_revision(),
            doc: ds.doc.clone(),
            saved: ds.saved_doc.clone(),
            page: ds.page,
            versions: ds.versions.clone(),
            branches: ds.branches.clone(),
        }
    }

    /// [`of`](Self::of) the document itself while a version shows in its place.
    pub fn of_document_itself(ds: &DocState) -> Self {
        Self { doc: ds.document_itself().clone(), page: ds.preview.as_ref().map_or(ds.page, |p| p.page), ..Self::of(ds) }
    }

    /// The snapshot with `branches` in place of the file's own: a branch tab's latest edits reach
    /// the file only with the next command ([`crate::branches::current`]).
    pub fn with_branches(self, branches: Vec<figcraft_format::Branch>) -> Self {
        Self { branches, ..self }
    }

    /// The uid of the tab the snapshot was taken of.
    pub fn uid(&self) -> u64 {
        self.uid
    }

    /// The file's bytes: content, thumbnail and version history.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.encode_at(self.path.as_deref())
    }

    /// [`encode`](Self::encode) for a program that is stopping on an error: nothing is drawn or
    /// measured, as that may be what failed, so the file has no thumbnail and its font record stays
    /// as it was.
    pub fn encode_without_thumbnail(&self) -> Result<Vec<u8>> {
        let mut doc = (*self.doc).clone();
        doc.current_page = Some(crate::cmd::page::opening_choice(&doc).unwrap_or(self.page));
        figcraft_format::save_bytes_with_history(&doc, None, &self.versions, &self.branches).map_err(|e| EngineError::Other(e.to_string()))
    }

    /// The bytes of the file known before it is made ([`figcraft_format::known_size`]).
    pub fn known_size(&self) -> u64 {
        figcraft_format::known_size(&self.doc, &self.versions, &self.branches)
    }

    /// [`encode`](Self::encode) for the file at `path`: library links also say where their
    /// files are from its folder.
    fn encode_at(&self, path: Option<&str>) -> Result<Vec<u8>> {
        let (doc, thumb) = self.prepared(path);
        figcraft_format::save_bytes_with_history(&doc, thumb.as_deref(), &self.versions, &self.branches)
            .map_err(|e| EngineError::Other(e.to_string()))
    }

    /// The document as written to the file at `path` (it opens on its opening page, library links
    /// relative to its folder, the faces its text is set in recorded) and its thumbnail.
    fn prepared(&self, path: Option<&str>) -> (Document, Option<Vec<u8>>) {
        let mut doc = (*self.doc).clone();
        // The same choice a join makes, also when two people chose at once.
        doc.current_page = Some(crate::cmd::page::opening_choice(&doc).unwrap_or(self.page));
        if let Some(path) = path {
            crate::library::relate_links(&mut doc, path);
        }
        crate::fonts::record(&mut doc);
        let thumb = thumbnail(&doc);
        (doc, thumb)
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
        let check = SaveCheck::own_file(ds);
        check.verify(path)?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let stamp = crate::file_access::write_snapshot(path, bytes, || check.verify(path))?;
            ds.note_saved_stamp(Some(stamp));
        }
        #[cfg(target_arch = "wasm32")]
        {
            write(path, bytes)?;
            ds.note_on_disk();
        }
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

    /// [`delivered`](Self::delivered), with `newer`, a later snapshot of the same tab, still to be
    /// stored: `newer` counts from this save on, so storing it marks the file saved too.
    pub fn delivered_before(self, s: &mut Session, newer: &mut Self) -> bool {
        let saved = self.doc.clone();
        let newest = self.tab(s).is_some_and(|d| d.uid == newer.uid && d.revision == newer.revision);
        if !self.saved_as_of(s) {
            return false;
        }
        newer.saved = saved;
        // Saving counted the tab's revision up: nothing in it changed since `newer`.
        newer.revision += u64::from(newest);
        true
    }

    /// The tab this snapshot was taken of, unless it was closed, saved, reverted or given another
    /// path since.
    fn tab<'a>(&self, s: &'a mut Session) -> Option<&'a mut DocState> {
        s.docs.iter_mut().find(|d| d.uid == self.uid && d.path == self.path && Arc::ptr_eq(&d.saved_doc, &self.saved))
    }

    /// Mark the tab (and its branch tabs) saved as of this snapshot; false when [`tab`](Self::tab)
    /// finds none.
    ///
    /// A branch tab can be edited while the file is written, so each is saved only as of its branch
    /// in the snapshot: [`branch_tabs_saved`] would lose those edits. Its `versions_changed` stays,
    /// as [`crate::branches::sync`] clears it once its versions are in the branch.
    fn saved_as_of(self, s: &mut Session) -> bool {
        let Some(ds) = self.tab(s) else { return false };
        // Syncing a branch tab's versions changes the main tab's history without advancing its revision.
        if ds.revision == self.revision && ds.history_revision() == self.history_revision {
            ds.versions_changed = false;
        }
        ds.saved_doc = self.doc;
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

fn refuse_dropping_images(ds: &DocState, path: &str) -> Result<()> {
    match ds.images_lost_saving_to(path) {
        Some(count) => Err(EngineError::Other(format!(
            "{} wasn't saved: {count} of its images weren't loaded (together they pass what FigCraft reads from one file), and saving over it would delete them. Save it under another name; this file keeps them.",
            file_stem(path)
        ))),
        None => Ok(()),
    }
}

/// A recovered document can have a path without a saved stamp. It can recreate a
/// missing file, but cannot silently replace an original that has since returned.
enum SaveCheck {
    Unchecked,
    MustBeMissing,
    OwnFile(crate::library::Stamp),
    Overwrite(crate::library::Stamp),
}

impl SaveCheck {
    fn own_file(ds: &DocState) -> Self {
        ds.on_disk.clone().map_or(Self::MustBeMissing, Self::OwnFile)
    }

    fn verify(&self, path: &str) -> Result<()> {
        let changed = match self {
            Self::Unchecked => false,
            Self::MustBeMissing => !crate::file_access::is_gone(path),
            Self::OwnFile(was) | Self::Overwrite(was) => match crate::library::stat(path) {
                Ok(now) => now != *was,
                // Ordinary Save can recreate a moved file. Overwrite requires the exact file reviewed.
                Err(_) if matches!(self, Self::OwnFile(_)) && crate::file_access::is_gone(path) => false,
                Err(reason) => return Err(EngineError::Other(reason)),
            },
        };
        if changed {
            return Err(EngineError::Other(format!(
                "{} wasn't saved: the file changed on disk since it was opened or saved here (another app or figcraft-cli wrote to it), and saving would replace those changes. Revert to saved to load them, or Save as to keep this version as well.",
                file_stem(path)
            )));
        }
        Ok(())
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
        let ds = s.docs.get(i).ok_or(EngineError::NoDocument)?;
        let bytes = FileSnapshot::of(ds).encode()?;
        // The download can still be refused: the caller marks the file saved once it was delivered.
        let name = format!("{}.figcraft", ds.doc.name);
        let out = json!({"name": name, "bytes": bytes.len(), "data": base64::engine::general_purpose::STANDARD.encode(&bytes)});
        return Ok(with_font_warning(&ds.doc, out));
    };
    let check = check_destination(s, i, &path, overwrite)?;
    save_native(s, i, path, check)
}

/// Write tab `i`'s file to `path` (its checks passed) and mark it saved.
#[cfg(not(target_arch = "wasm32"))]
fn save_native(s: &mut Session, i: usize, path: String, check: SaveCheck) -> Result<Value> {
    let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
    Ok(PreparedNativeSave::of(ds, path, check)?.write()?.commit(s))
}

/// Write tab `i`'s file to `path` (its checks passed) and mark it saved.
#[cfg(target_arch = "wasm32")]
fn save_native(s: &mut Session, i: usize, path: String, _check: SaveCheck) -> Result<Value> {
    let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
    let snapshot = named_snapshot(ds, &path);
    let bytes = snapshot.encode_at(Some(&path))?;
    write(&path, &bytes)?;
    let snapshot_doc = snapshot.doc.clone();
    ds.doc = snapshot.doc;
    ds.path = Some(path.clone());
    ds.note_on_disk();
    mark_saved(s, &json!({}))?;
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

/// The file of the active tab (with its branch tabs) now matches what was written or delivered.
pub(super) fn mark_saved(s: &mut Session, _: &Value) -> Result<Value> {
    let i = crate::branches::file_tab(s);
    let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
    ds.mark_saved();
    ds.revision += 1;
    let uid = ds.uid;
    branch_tabs_saved(s, uid);
    Ok(json!({"saved": true}))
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
    /// can change it while the file is written. An overwrite of a known conflict
    /// accepts that external save only, even when encoding takes a long time.
    check: SaveCheck,
    /// Open until the tab is reverted or closed ([`cancel_saves`]); held while the file is replaced.
    gate: Arc<std::sync::Mutex<bool>>,
}

/// A native save written to disk, to [`commit`](Self::commit) on the session's thread.
#[cfg(not(target_arch = "wasm32"))]
pub struct CompletedNativeSave {
    prepared: PreparedNativeSave,
    bytes: usize,
    stamp: crate::library::Stamp,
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
        let check = check_destination(s, i, &path, overwrite)?;
        let prepared = Self::of(s.docs.get_mut(i).ok_or(EngineError::NoDocument)?, path, check)?;
        s.save_gates.retain(|(_, gate)| gate.strong_count() > 0);
        s.save_gates.push((prepared.snapshot.uid, Arc::downgrade(&prepared.gate)));
        Ok(Some(prepared))
    }

    /// The snapshot of `ds` saved to `path` (whose checks passed), with the images it needs from
    /// the file it replaces pinned.
    fn of(ds: &mut DocState, path: String, check: SaveCheck) -> Result<Self> {
        let before = ds.doc.clone();
        let snapshot = named_snapshot(ds, &path);
        let live = figcraft_format::collect_live_images(&snapshot.doc, &snapshot.versions, &snapshot.branches);
        let extra_stores = ds.pin_lazy_images_before_replace(&path, &live)?;
        Ok(Self { snapshot, path, before, extra_stores, check, gate: Arc::new(std::sync::Mutex::new(true)) })
    }

    /// Render the thumbnail and write the file atomically (any thread).
    pub fn write(self) -> Result<CompletedNativeSave> {
        let (doc_to_save, thumb) = self.snapshot.prepared(Some(&self.path));
        let (written, stamp) = crate::file_access::save_native_file_checked(
            &self.path,
            &doc_to_save,
            thumb.as_deref(),
            &self.snapshot.versions,
            &self.snapshot.branches,
            &self.extra_stores,
            |staging| {
                // The worker can finish long before the tab learns of the save. Track this
                // archive even when another writer replaces it before commit.
                let stamp = crate::file_access::stamp(staging)?;
                // Held through the rename: a revert or close waits for it, or shuts the gate first.
                let open = self.gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if !*open {
                    return Err(EngineError::Other(format!(
                        "{} wasn't saved: it was reverted or closed while it was being written",
                        file_stem(&self.path)
                    )));
                }
                self.check.verify(&self.path)?;
                Ok((open, stamp))
            },
        )?;
        Ok(CompletedNativeSave { prepared: self, bytes: usize::try_from(written).unwrap_or(usize::MAX), stamp })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl CompletedNativeSave {
    /// The tab is saved as of the snapshot; edits made while the file was written stay unsaved.
    /// Nothing changes when the tab was closed, saved, reverted or given another path since.
    pub fn commit(self, s: &mut Session) -> Value {
        let Self { prepared: PreparedNativeSave { mut snapshot, path, before, .. }, bytes, stamp } = self;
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
            ds.note_saved_stamp(Some(stamp));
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

/// Check the destination now and carry the same expectation through the pending save.
/// No overwrite can replace another tab's file or drop images that weren't loaded.
fn check_destination(s: &Session, i: usize, path: &str, overwrite: bool) -> Result<SaveCheck> {
    if s.docs.iter().enumerate().any(|(j, d)| j != i && d.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, path))) {
        return Err(EngineError::Other(format!("{} is already open in another tab: switch to it, or save under another name", file_stem(path))));
    }
    let ds = s.docs.get(i).ok_or(EngineError::NoDocument)?;
    refuse_dropping_images(ds, path)?;
    let own_file = ds.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, path));
    let check = if !own_file {
        SaveCheck::Unchecked
    } else if overwrite {
        match &ds.disk_change {
            Some(DiskChange::Conflict(stamp) | DiskChange::Deferred(stamp)) => SaveCheck::Overwrite(stamp.clone()),
            Some(DiskChange::Missing) => SaveCheck::MustBeMissing,
            None => {
                // A failed refresh has no stamp to verify. The CLI can still overwrite without a refresh.
                if let Some(failure) = ds.refresh_failure.as_ref().filter(|f| f.stamp.is_none() && ds.path.as_ref() == Some(&f.path)) {
                    return Err(EngineError::Other(failure.message.clone()));
                }
                SaveCheck::Unchecked
            }
        }
    } else {
        SaveCheck::own_file(ds)
    };
    check.verify(path)?;
    Ok(check)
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
