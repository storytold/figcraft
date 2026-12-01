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
pub struct FileSnapshot {
    uid: u64,
    path: Option<String>,
    revision: u64,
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
            doc: ds.doc.clone(),
            saved: ds.saved_doc.clone(),
            page: ds.page,
            versions: ds.versions.clone(),
            branches: ds.branches.clone(),
        }
    }

    /// The file's bytes: content, thumbnail and version history.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.encode_at(self.path.as_deref())
    }

    /// [`encode`](Self::encode) for the file at `path`: library links also say where their
    /// files are from its folder.
    fn encode_at(&self, path: Option<&str>) -> Result<Vec<u8>> {
        let (doc, thumb) = self.prepared(path);
        figcraft_format::save_bytes_with_history(&doc, thumb.as_deref(), &self.versions, &self.branches)
            .map_err(|e| EngineError::Other(e.to_string()))
    }

    /// The document as written to the file at `path` (it opens on its opening page, library links
    /// relative to its folder) and its thumbnail.
    fn prepared(&self, path: Option<&str>) -> (Document, Option<Vec<u8>>) {
        let mut doc = (*self.doc).clone();
        let opening = doc.pages.iter().copied().find(|&p| matches!(doc.get(p).map(|n| &n.kind), Ok(NodeKind::Page { opening: true, .. })));
        doc.current_page = Some(opening.unwrap_or(self.page));
        if let Some(path) = path {
            crate::library::relate_links(&mut doc, path);
        }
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
        refuse_overwriting_changes(ds, path)?;
        write(path, bytes)?;
        ds.note_on_disk();
        Ok(self.saved_as_of(s))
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
        s.docs.iter_mut().find(|d| d.uid == self.uid && d.path == self.path && Arc::ptr_eq(&d.saved_doc, &self.saved))
    }

    /// Mark the tab (and its branch tabs) saved as of this snapshot; false when [`tab`](Self::tab)
    /// finds none.
    fn saved_as_of(self, s: &mut Session) -> bool {
        let Some(ds) = self.tab(s) else { return false };
        // The history or branches may have changed since: then they still count as unsaved.
        if ds.revision == self.revision {
            ds.versions_changed = false;
        }
        ds.saved_doc = self.doc;
        ds.revision += 1;
        branch_tabs_saved(s, self.uid);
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

/// Saving over the tab's own file would lose what another app wrote to it since (#1330).
fn refuse_overwriting_changes(ds: &DocState, path: &str) -> Result<()> {
    match (&ds.on_disk, crate::library::stat(path)) {
        (Some(was), Ok(now)) if now != *was => Err(EngineError::Other(format!(
            "{} wasn't saved: the file changed on disk since it was opened or saved here (another app or figcraft-cli wrote to it), and saving would replace those changes. Revert to saved to load them, or Save as to keep this version as well.",
            file_stem(path)
        ))),
        _ => Ok(()),
    }
}

/// The branch tabs of the file in tab `uid` were saved with it.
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
    if let Some(path) = &path
        && s.docs.iter().enumerate().any(|(j, d)| j != i && d.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, path)))
    {
        return Err(EngineError::Other(format!("{} is already open in another tab: switch to it, or save under another name", file_stem(path))));
    }
    let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
    // A download (no path) writes over no file.
    if let Some(path) = path.as_deref() {
        refuse_dropping_images(ds, path)?;
        if !overwrite && ds.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, path)) {
            refuse_overwriting_changes(ds, path)?;
        }
    }
    let mut snapshot = FileSnapshot::of(ds);
    if let Some(path) = path.as_deref()
        && ds.path.as_deref() != Some(path)
    {
        Arc::make_mut(&mut snapshot.doc).name = file_stem(path);
    }
    let Some(path) = path else {
        let bytes = snapshot.encode_at(snapshot.path.as_deref())?;
        // The download can still be refused: the caller marks the file saved once it was delivered.
        let name = format!("{}.figcraft", ds.doc.name);
        return Ok(json!({"name": name, "bytes": bytes.len(), "data": base64::engine::general_purpose::STANDARD.encode(&bytes)}));
    };
    #[cfg(not(target_arch = "wasm32"))]
    let bytes_len = {
        let (doc_to_save, thumb) = snapshot.prepared(Some(&path));
        let live = figcraft_format::collect_live_images(&doc_to_save, &snapshot.versions, &snapshot.branches);
        let extra_stores = ds.pin_lazy_images_before_replace(&path, &live)?;
        let written =
            crate::file_access::save_native_file(&path, &doc_to_save, thumb.as_deref(), &snapshot.versions, &snapshot.branches, &extra_stores)?;
        usize::try_from(written).unwrap_or(usize::MAX)
    };
    #[cfg(target_arch = "wasm32")]
    let bytes_len = {
        let bytes = snapshot.encode_at(Some(&path))?;
        write(&path, &bytes)?;
        bytes.len()
    };
    ds.doc = snapshot.doc;
    ds.path = Some(path.clone());
    ds.note_on_disk();
    mark_saved(s, &json!({}))?;
    remember(s, &path);
    Ok(json!({"path": path, "bytes": bytes_len}))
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

/// Snapshot and pinned backing stores prepared on the UI thread so the heavy thumbnail render,
/// JSON serialization, Deflate compression, and atomic staging write can run on a worker thread
/// without blocking the event loop.
#[cfg(not(target_arch = "wasm32"))]
pub struct PreparedNativeSave {
    snapshot: FileSnapshot,
    path: String,
    rename_doc: bool,
    extra_stores: Vec<Arc<dyn figcraft_doc::ImageLoader>>,
}

/// Result of a completed background native save, ready to commit on the UI thread.
#[cfg(not(target_arch = "wasm32"))]
pub struct CompletedNativeSave {
    snapshot: FileSnapshot,
    path: String,
    rename_doc: bool,
    bytes: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl PreparedNativeSave {
    /// Validate and snapshot a native `.figcraft` `file.save` on the UI thread. Returns `Ok(None)`
    /// for cases that should fall through to synchronous handling (`.fig` exports, untitled files,
    /// or version previews).
    pub fn prepare(s: &mut Session, p: &Value) -> Result<Option<Self>> {
        let i = crate::branches::file_tab(s);
        let overwrite = p.get("overwrite").and_then(Value::as_bool) == Some(true);
        let path = {
            let ds = s.docs.get(i).ok_or(EngineError::NoDocument)?;
            if ds.preview.is_some() {
                return Ok(None);
            }
            match string(p, "path") {
                Some(path) if ext(&path) == "fig" => return Ok(None),
                Some(path) => path,
                None => match ds.path.clone() {
                    Some(path) if ext(&path) == "fig" => return Ok(None),
                    Some(path) => path,
                    None => return Ok(None),
                },
            }
        };
        if s.docs.iter().enumerate().any(|(j, d)| j != i && d.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, &path))) {
            return Err(EngineError::Other(format!("{} is already open in another tab: switch to it, or save under another name", file_stem(&path))));
        }
        let ds = s.docs.get_mut(i).ok_or(EngineError::NoDocument)?;
        refuse_dropping_images(ds, &path)?;
        if !overwrite && ds.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, &path)) {
            refuse_overwriting_changes(ds, &path)?;
        }
        let mut snapshot = FileSnapshot::of(ds);
        let rename_doc = ds.path.as_deref() != Some(path.as_str());
        if rename_doc {
            Arc::make_mut(&mut snapshot.doc).name = file_stem(&path);
        }
        let live = figcraft_format::collect_live_images(&snapshot.doc, &snapshot.versions, &snapshot.branches);
        let extra_stores = ds.pin_lazy_images_before_replace(&path, &live)?;
        Ok(Some(Self { snapshot, path, rename_doc, extra_stores }))
    }

    /// Render the thumbnail and stream the `.figcraft` archive atomically to disk (safe on a
    /// background worker thread).
    pub fn write(self) -> Result<CompletedNativeSave> {
        let (doc_to_save, thumb) = self.snapshot.prepared(Some(&self.path));
        let written = crate::file_access::save_native_file(
            &self.path,
            &doc_to_save,
            thumb.as_deref(),
            &self.snapshot.versions,
            &self.snapshot.branches,
            &self.extra_stores,
        )?;
        let bytes = usize::try_from(written).unwrap_or(usize::MAX);
        Ok(CompletedNativeSave { snapshot: self.snapshot, path: self.path, rename_doc: self.rename_doc, bytes })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl CompletedNativeSave {
    /// Update the tab's saved state on the UI thread without clobbering edits made while the
    /// background write was in flight.
    pub fn commit(mut self, s: &mut Session) -> Value {
        if let Some(ds) = self.snapshot.tab(s) {
            if self.rename_doc {
                Arc::make_mut(&mut ds.doc).name = file_stem(&self.path);
                ds.path = Some(self.path.clone());
                self.snapshot.path = Some(self.path.clone());
            }
            ds.note_on_disk();
        }
        let _ = self.snapshot.saved_as_of(s);
        remember(s, &self.path);
        json!({"path": self.path, "bytes": self.bytes})
    }

    pub fn path(&self) -> &str {
        &self.path
    }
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
