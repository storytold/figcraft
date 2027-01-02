use super::view_state::ViewState;
use super::{
    Arc, BTreeMap, BTreeSet, Deserialize, Document, NodeId, Serialize, cmd, components, file_access, guides, library, rotation_origin, vectoredit,
    widgets,
};

/// One undo step.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub label: String,
    pub doc: Arc<Document>,
    pub selection: Vec<NodeId>,
    pub page: NodeId,
    /// What the step changed, so that undo and redo of one page can take it back (or again) on
    /// its own (#3421).
    pub footprint: Arc<Footprint>,
}

/// What one undo step changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    /// The nodes it added, removed or changed, ascending.
    pub nodes: Vec<NodeId>,
    /// The pages those nodes are on (before or after the step), ascending.
    pub pages: Vec<NodeId>,
    /// It changed the order or the list of pages.
    pub order: bool,
    /// It changed the file beyond its nodes and images: styles, variables, comments, settings…
    pub file: bool,
    /// Every node it changed is a page itself (no layer): with `file` and the page list as it
    /// was, a setting of the file kept on its pages, as the page it opens on.
    pub only_pages: bool,
    /// It changed the image store (placing an image adds to it).
    pub images: bool,
    /// The pages whose own settings (motion timeline) it changed, ascending: those settings are
    /// the page's, not the file's.
    pub timelines: Vec<NodeId>,
    /// The main components the instances among its nodes use, on either side, ascending: a step
    /// that changed one of them can't be taken back without this one.
    pub mains: Vec<NodeId>,
    /// The page shown when it was made: the step's page when none of the pages it changed is
    /// left (deleting a page from the pages list).
    pub made_on: NodeId,
    /// The page shown right after it: the step's page when the one it was made on is gone too
    /// (deleting the page shown moves to a neighbour).
    pub landed_on: NodeId,
}

impl Footprint {
    /// What turned `before` into `after`, made with `made_on` shown and leaving `landed_on`
    /// shown.
    pub fn of(before: &Document, after: &Document, made_on: NodeId, landed_on: NodeId) -> Footprint {
        let nodes = after.changed_ids(before, usize::MAX).unwrap_or_default();
        let timelines: BTreeSet<NodeId> =
            before.timelines.keys().chain(after.timelines.keys()).filter(|p| before.timelines.get(*p) != after.timelines.get(*p)).copied().collect();
        let mut pages: BTreeSet<NodeId> = nodes.iter().filter_map(|id| after.page_of(*id).or_else(|| before.page_of(*id))).collect();
        pages.extend(&timelines);
        let is_page = |id: &NodeId| after.node(*id).or_else(|| before.node(*id)).is_some_and(|n| n.is_page());
        let mains: BTreeSet<NodeId> = nodes
            .iter()
            .flat_map(|id| [before.node(*id), after.node(*id)])
            .flatten()
            .filter_map(|n| match n.kind {
                figcraft_doc::NodeKind::Instance { component, .. } => Some(component),
                _ => None,
            })
            .collect();
        Footprint {
            mains: mains.into_iter().collect(),
            only_pages: nodes.iter().all(is_page),
            nodes,
            pages: pages.into_iter().collect(),
            timelines: timelines.into_iter().collect(),
            order: before.pages != after.pages,
            file: !before.same_file_data(after),
            // Images are stored by content hash: the keys say what is there.
            images: !before.images.keys().eq(after.images.keys()),
            made_on,
            landed_on,
        }
    }

    /// The pages in `doc` the step belongs to: those it changed layers on that open there (what
    /// it changed in the file besides is part of that edit, as an image placed on a page);
    /// with none of those left, the page it was made on, else the page shown right after it.
    /// `None`, every page: it only changed the file (a style, a variable, a setting, the page it
    /// opens on), or none of those pages is left.
    pub fn owners(&self, doc: &Document) -> Option<Vec<NodeId>> {
        // Adding or deleting a page (the opening one too, which moves the opening page) isn't
        // such a setting: the page list changed.
        if self.file && self.only_pages && !self.order {
            return None;
        }
        let open = |p: &NodeId| doc.pages.contains(p) && !doc.is_divider(*p);
        let on: Vec<NodeId> = self.pages.iter().copied().filter(open).collect();
        if !on.is_empty() {
            return Some(on);
        }
        let page_edit = !self.nodes.is_empty() || self.order || self.images || !self.timelines.is_empty();
        let fallback = [self.made_on, self.landed_on].into_iter().find(open);
        fallback.filter(|_| page_edit).map(|p| vec![p])
    }

    /// Whether the step belongs to `page` in `doc` (see [`owners`](Self::owners)).
    pub fn belongs_to(&self, page: NodeId, doc: &Document) -> bool {
        self.owners(doc).is_none_or(|o| o.contains(&page))
    }

    /// Whether this step can be taken back (or again) without `other`, one the history takes
    /// before it (a later step for undo, an earlier one for redo): they changed no layer and no
    /// page's setting in common, not both the page list, neither changed a main component the
    /// other's instances use, and neither changed anything in the file beyond layers, images and
    /// pages' settings (a layer may use a style or variable the other step made).
    pub fn independent_of(&self, other: &Footprint) -> bool {
        let uses = |a: &Footprint, b: &Footprint| a.mains.iter().any(|m| b.nodes.binary_search(m).is_ok());
        if self.file || other.file || self.timelines.iter().any(|p| other.timelines.contains(p)) || uses(self, other) || uses(other, self) {
            return false;
        }
        let (mut a, mut b) = (self.nodes.iter().peekable(), other.nodes.iter().peekable());
        while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
            match x.cmp(y) {
                std::cmp::Ordering::Less => _ = a.next(),
                std::cmp::Ordering::Greater => _ = b.next(),
                std::cmp::Ordering::Equal => return false,
            }
        }
        !(self.order && other.order)
    }

    /// Make in `doc` what the step changed as it is in `from` (the other side of the step). Every
    /// image a layer in the result uses is in its store, from either side (a step that placed an
    /// image already in the file didn't change the store, but its layer needs that image); when
    /// the step changed the store, the images nothing uses any more go.
    pub fn take_from(&self, doc: &mut Document, from: &Document) {
        doc.take_nodes_from(from, &self.nodes);
        if self.order {
            doc.pages.clone_from(&from.pages);
        }
        if self.file {
            doc.take_file_data_from(from);
        }
        for page in &self.timelines {
            match from.timelines.get(page) {
                Some(t) => doc.timelines.insert(*page, *t),
                None => doc.timelines.remove(page),
            };
        }
        let used = figcraft_doc::used_images(doc);
        let mut images = if self.images { from.images.clone() } else { doc.images.clone() };
        for key in &used {
            if !images.contains_key(key)
                && let Some(image) = doc.images.get(key).or_else(|| from.images.get(key))
            {
                images.insert(key.clone(), image.clone());
            }
        }
        doc.images = images;
    }
}

#[derive(Clone, Debug, Default)]
pub struct History {
    pub undo: Vec<HistoryEntry>,
    pub redo: Vec<HistoryEntry>,
    pub limit: usize,
    /// Inside a group, the undo depth just after the step the group pushed: the group's later
    /// edits add to that step instead of keeping a snapshot each (#1099).
    pub(crate) group_step: Option<usize>,
}

/// A control's tentative edit, which a second click can discard.
#[derive(Clone, Debug)]
pub struct ControlClick {
    pub id: u64,
    pub released: bool,
    pub(crate) previous_command: Option<(String, serde_json::Value)>,
}

/// An in-progress gesture: the document before it started, so previews re-apply from scratch.
#[derive(Clone, Debug)]
pub struct Interaction {
    /// The control awaiting the second click of a double-click. Another edit or Undo commits the first.
    pub control_click: Option<ControlClick>,
    pub label: String,
    pub doc: Arc<Document>,
    pub selection: Vec<NodeId>,
    /// The gesture so far only moved the selected layers by this much (page units) from `doc`:
    /// their outlines, box and everything else that doesn't depend on where they are can follow
    /// by shifting what was worked out from `doc` (#1571). `None` for any other change.
    pub moved_by: Option<(f64, f64)>,
    /// Another command that edits while the gesture is open is made on `doc`, as an undo step of
    /// its own, and the gesture starts again after it: the gesture's edits so far are dropped for
    /// it to make again ([`Session::begin_settling_interaction`](crate::Session::begin_settling_interaction)).
    pub settles: bool,
    /// The text editing session the gesture holds, as it began, whatever the gesture was begun as
    /// (a text put on a path): it ends, as ending the edit does, as soon as that text is no longer
    /// edited.
    pub edits_text: Option<TextEdit>,
}

/// The text being edited on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextEdit {
    pub id: NodeId,
    /// Caret position and selection anchor (char indices).
    pub caret: usize,
    pub anchor: usize,
    /// The node was created by this edit (deleted if left empty), and no undo step holds it yet:
    /// left empty, it goes without one.
    pub created: bool,
    /// The path layer this new text took the place of (Text on a path), with the file that holds
    /// it: left empty, the text gives it back where the text is. Kept with the editing session, as
    /// the gesture may be dropped (entering Dev Mode) or begun again (an agent's edit of the text).
    #[serde(skip)]
    pub replaced: Option<(NodeId, Arc<Document>)>,
    /// Identity of this editing session (`textedit::begin` assigns a fresh one).
    ///
    /// The IME owner is `(document uid, node)`, which stays the same through ordinary edits
    /// and caret moves; this token changes only when editing is started again, so an IME
    /// context is never silently inherited by a replaced target that reuses the same node.
    ///
    /// It is deliberately not serialized: current consumers only inspect a live session. A
    /// serialized `TextEdit` restored from data would get zero here, so it must not be restored
    /// into a live editor without minting (or otherwise invalidating) a new session.
    #[serde(default, skip_serializing)]
    pub editing_session: u64,
    /// An IME composition in progress, shown inline at the caret; the document gets it on commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preedit: Option<Preedit>,
}

/// IME composition text (not yet in the document) and the IME's cursor inside it (chars).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preedit {
    pub text: String,
    pub cursor: usize,
}

struct DirtyEntry {
    doc: std::sync::Weak<Document>,
    saved: std::sync::Weak<Document>,
    different: bool,
}

/// Cached result of comparing a document against `saved_doc` (ignoring comment read receipts),
/// keyed by their `Arc` allocations (`Weak::as_ptr`) so `is_dirty()` stays O(1) per frame without
/// holding strong references that would retain old documents or force `Arc::make_mut` clones.
#[derive(Default)]
struct DirtyCache(std::sync::Mutex<Option<DirtyEntry>>);

impl Clone for DirtyCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for DirtyCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirtyCache").finish_non_exhaustive()
    }
}

impl DirtyCache {
    fn is_different(&self, doc: &Arc<Document>, saved: &Arc<Document>) -> bool {
        if Arc::ptr_eq(doc, saved) {
            return false;
        }
        {
            let guard = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = guard.as_ref()
                && entry.doc.as_ptr() == Arc::as_ptr(doc)
                && entry.saved.as_ptr() == Arc::as_ptr(saved)
            {
                return entry.different;
            }
        }
        let different = !doc.same_saved_content(saved);
        let mut guard = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(DirtyEntry { doc: Arc::downgrade(doc), saved: Arc::downgrade(saved), different });
        different
    }

    fn clear(&self) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

/// Per-document editing state.
#[derive(Clone, Debug)]
pub struct DocState {
    pub doc: Arc<Document>,
    pub selection: Vec<NodeId>,
    pub page: NodeId,
    pub history: History,
    pub(crate) saved_doc: Arc<Document>,
    /// Whether `saved_doc` is a real saved baseline rather than a placeholder from
    /// [`Self::unsaved`] (a recovered document stays dirty until saved even if its contents match
    /// `saved_doc`).
    pub(crate) has_saved_baseline: bool,
    dirty_cache: DirtyCache,
    pub path: Option<String>,
    pub revision: u64,
    // A source-specific generation: read-only commands and checkpoints also advance revision,
    // but must not invalidate an immutable captured export.
    source_revision: u64,
    layer_selection_revision: u64,
    pub view: ViewState,
    pub interaction: Option<Interaction>,
    pub text_edit: Option<TextEdit>,
    /// Hovered node (canvas hover outline).
    pub hover: Option<NodeId>,
    /// Vector edit mode: the vector being edited, its selected points and the edit tool.
    pub vector_edit: Option<vectoredit::VectorEdit>,
    pub uid: u64,
    /// The file's version history, oldest first (saved in the `.figcraft` file; not undoable).
    pub versions: Vec<figcraft_format::Version>,
    /// The file's branches (saved in the `.figcraft` file; not undoable).
    pub branches: Vec<figcraft_format::Branch>,
    /// This tab shows a branch: the `uid` of its main file's tab and the branch id. Its edits go
    /// into the main file's branch (and are saved with the main file).
    pub branch_of: Option<(u64, String)>,
    /// The page the browser build runs in keeps this document and names it: its tab can't be closed
    /// ([`HOSTED_CLOSE`]) nor the file renamed ([`HOSTED_NAME`]).
    pub hosted: bool,
    /// The version history or the branches changed since the last save.
    pub(crate) versions_changed: bool,
    /// A version shown in place of the document (read-only).
    pub preview: Option<VersionPreview>,
    /// The document under a live text preview (a hovered font family or style, text style or
    /// font instance, a dragged axis slider): `doc` shows the preview until [`textpreview::end`] puts this back.
    pub text_preview: Option<Arc<Document>>,
    /// The document as of the last version saved or restored (none yet): autosaves, restores and
    /// merges only add a checkpoint for changes since. With the id of the version that holds it.
    checkpoint: Option<(String, Arc<Document>)>,
    /// Dev Mode focus view: the frame or section shown alone on the canvas (see [`Self::focused`]).
    pub focus: Option<NodeId>,
    /// Canvas position before entering focus view, kept across steps.
    pub(crate) focus_entry: Option<crate::PageView>,
    /// The ruler guide clicked last: its page or frame and index (see [`Self::selected_guide`]).
    pub guide: Option<(NodeId, usize)>,
    /// The selection's rotation origin, when moved or shown (see [`rotation_origin`]; not saved).
    pub(crate) rotation_origin: Option<rotation_origin::RotationOrigin>,
    /// The View toggles the preferences keep were applied ([`Session::apply_view_prefs`]).
    pub(crate) view_from_prefs: bool,
    /// Opened from a file without page colours before the interface told its theme (a file the app
    /// was started with): its pages take the theme's colour then ([`Session::set_ui_dark`]).
    pub(crate) awaits_theme: bool,
    /// The last duplicate while its copies are the selection: Duplicate repeats its offset (see
    /// [`cmd::edit::Duplicated`]; not saved).
    pub(crate) last_duplicate: Option<cmd::edit::Duplicated>,
    images_left_in_file: Option<(String, usize)>,
    /// The file on disk as this tab last read or wrote it: a save refuses to replace what another
    /// app (figcraft-cli, say) wrote to it since (#1330).
    pub(crate) on_disk: Option<library::Stamp>,
    /// A failed external refresh and its next automatic retry (transient, never saved).
    pub refresh_failure: Option<cmd::file::RefreshFailure>,
    /// Another app's save of the file that this tab's unsaved edits kept from loading, once the
    /// user was told (transient, never saved).
    pub(crate) disk_conflict: Option<library::Stamp>,
    /// Image fills being edited in another app (`image.editInPhotoCraft`; not saved).
    pub(crate) image_edits: Vec<cmd::image::ImageEdit>,
    /// The stamp each edited image file had when FigCraft last wrote it (not saved).
    pub(crate) image_writes: BTreeMap<String, file_access::Stamp>,
    /// Where each page's view was left in this session (its centre and zoom; see
    /// [`Self::open_page`]; not saved).
    pub(crate) page_views: BTreeMap<NodeId, (f64, f64, f64)>,
    /// The canvas fits the page's content when it first gets its size. Off when the view was
    /// restored from where the file was left ([`Session::restore_view`]), and once a canvas has
    /// sized it (in any window: it goes with the file).
    pub fit_when_sized: bool,
    /// When it does, the canvas fits the selection rather than the page: a join link named a layer
    /// to open on (`&node=`), selected before the canvas had its size.
    pub fit_selection_when_sized: bool,
    /// Emotes showing on the board or file, yours and others' in its live session (not saved).
    pub emotes: Vec<crate::board::EmoteBurst>,
}

/// A version shown on the canvas in place of the document: read-only until it's restored or the
/// preview ends, which puts the document back as it was.
#[derive(Clone, Debug)]
pub struct VersionPreview {
    pub id: String,
    pub name: String,
    /// When the version was saved (Unix seconds).
    pub time: u64,
    pub(crate) doc: Arc<Document>,
    pub(crate) selection: Vec<NodeId>,
    pub(crate) page: NodeId,
    /// The live canvas centre and zoom, put back with a focus view the preview suspended.
    pub(crate) view: (f64, f64, f64),
}

/// Why edits are refused while a version is shown.
pub const PREVIEW_READ_ONLY: &str = "you're viewing an earlier version: restore it or go back to the current version to edit";

/// Why `file.close` is refused for a document its page keeps ([`DocState::hosted`]).
pub const HOSTED_CLOSE: &str = "this page is for this document: its tab stays open";
/// Why `file.rename` is refused for a document its page keeps ([`DocState::hosted`]).
pub const HOSTED_NAME: &str = "the page this document belongs to names it";

/// Commands that first end a version preview: they act on the document itself. Saving does so
/// only with a native destination; export copies and pending format choices keep the preview.
pub(crate) const ENDS_PREVIEW: &[&str] =
    &["file.save", "file.saveAs", "file.markSaved", "file.close", "file.revert", "file.saveVersion", "file.duplicate", "version.restore"];

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl DocState {
    /// Whether a control has a released click waiting for its double-click.
    pub(crate) fn has_pending_click(&self) -> bool {
        self.interaction.as_ref().and_then(|edit| edit.control_click.as_ref()).is_some_and(|click| click.released)
    }

    pub fn new(mut doc: Document, path: Option<String>) -> Self {
        if doc.pages.is_empty() {
            doc.repair();
        }
        cmd::variables::sync_extensions(&mut doc);
        doc.link_layer_text_styles();
        cmd::styles::apply_paint_bindings_on_load(&mut doc);
        components::mark_layer_modes(&mut doc);
        // Initial import settlement belongs to the saved baseline, not the user's first edit.
        let page = doc.current_page.filter(|p| doc.pages.contains(p)).or_else(|| doc.first_page()).unwrap_or(NodeId(0));
        let doc = Arc::new(doc);
        let mut st = Self {
            checkpoint: None,
            saved_doc: doc.clone(),
            has_saved_baseline: true,
            dirty_cache: DirtyCache::default(),
            doc,
            selection: Vec::new(),
            page,
            history: History { limit: 1000, ..Default::default() },
            path,
            revision: 1,
            source_revision: 0,
            layer_selection_revision: 0,
            view: ViewState::default(),
            interaction: None,
            text_edit: None,
            hover: None,
            vector_edit: None,
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            versions: Vec::new(),
            branches: Vec::new(),
            branch_of: None,
            hosted: false,
            versions_changed: false,
            preview: None,
            text_preview: None,
            focus: None,
            focus_entry: None,
            guide: None,
            rotation_origin: None,
            view_from_prefs: false,
            awaits_theme: false,
            last_duplicate: None,
            images_left_in_file: None,
            on_disk: None,
            refresh_failure: None,
            disk_conflict: None,
            image_edits: Vec::new(),
            image_writes: BTreeMap::new(),
            page_views: BTreeMap::new(),
            fit_when_sized: true,
            fit_selection_when_sized: false,
            emotes: Vec::new(),
        };
        st.zoom_to_fit();
        st
    }

    pub fn with_images_left_in_file(mut self, path: &str, count: usize) -> Self {
        self.images_left_in_file = (count > 0).then(|| (path.to_string(), count));
        self
    }

    /// The tab's file now holds what this tab read or wrote; any failed refresh or conflict with
    /// another app's save is obsolete.
    pub(crate) fn note_on_disk(&mut self) {
        self.on_disk = self.path.as_deref().and_then(|p| library::stat(p).ok());
        self.refresh_failure = None;
        self.disk_conflict = None;
    }

    pub fn images_lost_saving_to(&self, path: &str) -> Option<usize> {
        self.images_left_in_file.as_ref().filter(|(file, _)| file_access::same_file(file, path)).map(|(_, count)| *count)
    }

    /// Before replacing `path` on disk with a newly streamed archive holding `live`, pin
    /// (materialize into memory) any lazy image held in undo/redo/saved/preview snapshots whose
    /// backing store points to `path` and that the new file won't hold the same bytes for under
    /// its key (absent from `live`, or replaced there), and return all matching
    /// backing stores so their open file handles can be released across the atomic rename (#1313).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn pin_lazy_images_before_replace(
        &mut self,
        path: &str,
        live: &BTreeMap<String, figcraft_doc::ImageData>,
    ) -> crate::Result<Vec<Arc<dyn figcraft_doc::ImageLoader>>> {
        let mut seen = BTreeSet::new();
        let mut stores = Vec::new();
        let mut pinned_cache: BTreeMap<(u64, String), figcraft_doc::ImageData> = BTreeMap::new();
        let mut pin_doc = |doc_arc: &mut Arc<Document>| -> crate::Result<()> {
            let mut to_pin: Vec<(String, figcraft_doc::ImageData)> = Vec::new();
            for (k, img) in &doc_arc.images {
                if let Some(loader) = img.loader()
                    && let Some(src) = loader.source_path()
                    && file_access::same_file(src, path)
                {
                    if seen.insert(loader.store_id()) {
                        stores.push(Arc::clone(loader));
                    }
                    if live.get(k) != Some(img) {
                        let pinned = if let Some(cached) = pinned_cache.get(&(loader.store_id(), k.clone())) {
                            cached.clone()
                        } else {
                            let materialized = img.materialize().ok_or_else(|| {
                                crate::EngineError::Other(format!("failed to read image '{k}' from '{path}' to preserve undo history before saving"))
                            })?;
                            pinned_cache.insert((loader.store_id(), k.clone()), materialized.clone());
                            materialized
                        };
                        to_pin.push((k.clone(), pinned));
                    }
                }
            }
            if !to_pin.is_empty() {
                let doc_mut = Arc::make_mut(doc_arc);
                for (k, pinned) in to_pin {
                    doc_mut.images.insert(k, pinned);
                }
            }
            Ok(())
        };
        pin_doc(&mut self.saved_doc)?;
        if let Some((_, c)) = self.checkpoint.as_mut() {
            pin_doc(c)?;
        }
        for e in &mut self.history.undo {
            pin_doc(&mut e.doc)?;
        }
        for e in &mut self.history.redo {
            pin_doc(&mut e.doc)?;
        }
        if let Some(i) = self.interaction.as_mut() {
            pin_doc(&mut i.doc)?;
        }
        if let Some(p) = self.preview.as_mut() {
            pin_doc(&mut p.doc)?;
        }
        if let Some(t) = self.text_preview.as_mut() {
            pin_doc(t)?;
        }
        Ok(stores)
    }

    /// The selected ruler guide (its owner and index): it counts while no layer is selected, it is
    /// still there on this page and the interface shows (hidden with the rulers, it can't be seen to
    /// be deleted or nudged; it counts again once the interface is back).
    pub fn selected_guide(&self) -> Option<(NodeId, usize)> {
        let (owner, i) = self.guide.filter(|_| self.selection.is_empty() && !self.view.ui_hidden)?;
        let on_page = owner == self.page || self.doc.top_level_frame(owner).is_some_and(|f| self.doc.ancestors(f).contains(&self.page));
        (on_page && guides::keeps_guides(&self.doc, owner) && self.doc.node(owner).is_some_and(|n| i < n.guides().len())).then_some((owner, i))
    }

    /// With the version history read from its file.
    pub fn with_versions(mut self, versions: Vec<figcraft_format::Version>) -> Self {
        self.versions = versions;
        self
    }

    /// With the branches read from its file.
    pub fn with_branches(mut self, branches: Vec<figcraft_format::Branch>) -> Self {
        self.branches = branches;
        self
    }

    /// The branches, for editing (the file then has unsaved changes).
    pub fn branches_mut(&mut self) -> &mut Vec<figcraft_format::Branch> {
        self.versions_changed = true;
        &mut self.branches
    }

    /// The document itself, not a version or live text preview shown in its place.
    pub fn document_itself(&self) -> &Arc<Document> {
        self.preview.as_ref().map(|p| &p.doc).or(self.text_preview.as_ref()).unwrap_or(&self.doc)
    }

    /// The version history, for editing (the file then has unsaved changes).
    pub fn versions_mut(&mut self) -> &mut Vec<figcraft_format::Version> {
        self.versions_changed = true;
        &mut self.versions
    }

    /// The document changed since the last version was saved or restored (always, before one).
    pub fn changed_since_checkpoint(&self) -> bool {
        let doc = self.preview.as_ref().map_or(&self.doc, |p| &p.doc);
        // Normalising after a command can copy a document without changing it, and comment read
        // receipts are not versionable edits: compare saved contents then.
        self.checkpoint.as_ref().is_none_or(|(_, c)| !Arc::ptr_eq(doc, c) && !doc.same_saved_content(c))
    }

    /// The document as it is now is held by a version still in the history (not deleted since).
    pub(crate) fn current_version(&self) -> Option<&figcraft_format::Version> {
        let (id, _) = self.checkpoint.as_ref()?;
        if self.changed_since_checkpoint() {
            return None;
        }
        self.versions.iter().find(|v| v.id == *id)
    }

    /// Note that version `id` of the current document was just saved (or restored).
    pub(crate) fn mark_checkpoint(&mut self, id: String) {
        self.checkpoint = Some((id, self.doc.clone()));
    }

    /// Push a snapshot undo step: the document was `before` (shown with `selection` on `page`).
    pub(crate) fn push_undo(&mut self, label: &str, before: Arc<Document>, selection: Vec<NodeId>, page: NodeId) {
        let footprint = Arc::new(Footprint::of(&before, &self.doc, page, self.page));
        self.history.undo.push(HistoryEntry { label: label.to_string(), doc: before, selection, page, footprint });
        if self.history.undo.len() > self.history.limit.max(1) {
            self.history.undo.remove(0);
        }
        self.history.redo.clear();
    }

    pub fn is_dirty(&self) -> bool {
        !self.has_saved_baseline || self.versions_changed || self.dirty_cache.is_different(self.document_itself(), &self.saved_doc)
    }

    /// The document isn't one to keep yet: it is in the middle of a gesture or of a live text
    /// preview. An open text edit is kept as it is typed, though it is one gesture from its start to
    /// its end; not a widget's field, whose typing goes to its plugin. A version shown in the
    /// document's place changes nothing: [`document_itself`](Self::document_itself) is kept.
    pub fn unsettled(&self) -> bool {
        let typing = self.text_edit.as_ref().is_some_and(|t| widgets::field_of(&self.doc, t.id).is_none());
        self.text_preview.is_some() || (self.interaction.is_some() && !typing)
    }

    /// Show `version` in place of the document (or switch to it from another preview).
    pub fn start_preview(&mut self, id: &str, name: &str, time: u64, doc: Arc<Document>) {
        self.note_source_change();
        let previous_doc = std::mem::replace(&mut self.doc, doc);
        let previous_selection = std::mem::take(&mut self.selection);
        // A switch replaces the displayed snapshot while the original live state stays suspended.
        let (doc, selection, page, view) = match self.preview.take() {
            Some(live) => (live.doc, live.selection, live.page, live.view),
            None => (previous_doc, previous_selection, self.page, (self.view.cx, self.view.cy, self.view.zoom)),
        };
        self.preview = Some(VersionPreview { id: id.to_string(), name: name.to_string(), time, doc, selection, page, view });
        self.page = Some(self.page)
            .filter(|pg| self.doc.pages.contains(pg))
            .or_else(|| self.doc.current_page.filter(|pg| self.doc.pages.contains(pg)))
            .or_else(|| self.doc.first_page())
            .unwrap_or(self.page);
        self.text_edit = None;
        self.vector_edit = None;
        self.interaction = None;
        self.revision += 1;
    }

    /// End a version preview, putting the document, selection and page back, and the view too when
    /// a focus view comes back with them. False when none.
    pub fn end_preview(&mut self) -> bool {
        let Some(p) = self.preview.take() else { return false };
        self.note_source_change();
        self.doc = p.doc;
        self.selection = p.selection;
        self.page = p.page;
        self.text_edit = None;
        self.vector_edit = None;
        self.interaction = None;
        self.clean_selection();
        if self.focused().is_some() {
            (self.view.cx, self.view.cy, self.view.zoom) = p.view;
        }
        self.revision += 1;
        true
    }

    /// Shown as having unsaved changes until it is saved (a document recovered after a crash).
    pub fn unsaved(mut self) -> Self {
        self.saved_doc = Arc::new(Document::new(self.doc.name.clone()));
        self.has_saved_baseline = false;
        self.dirty_cache.clear();
        self
    }

    /// Record `doc` as this tab's saved baseline, clearing any recovered-unsaved state and cached
    /// dirty comparison.
    pub(crate) fn set_saved_baseline(&mut self, doc: Arc<Document>) {
        self.saved_doc = doc;
        self.has_saved_baseline = true;
        self.dirty_cache.clear();
    }

    pub fn mark_saved(&mut self) {
        let doc = self.doc.clone();
        self.set_saved_baseline(doc);
        self.versions_changed = false;
    }

    /// Identity alone is insufficient: undo may restore the exact captured Arc.
    /// Unlike revision this generation excludes successful reads and metadata-only checkpoints.
    pub fn source_revision(&self) -> u64 {
        self.source_revision
    }

    /// For work tied to selected layers, even if the same layers are reselected between polls.
    /// Compare only for equality: a command can also go through the selection setter.
    pub fn source_and_selection_revision(&self) -> (u64, u64) {
        (self.source_revision(), self.layer_selection_revision)
    }

    pub(crate) fn note_layer_selection_change(&mut self) {
        self.layer_selection_revision = self.layer_selection_revision.wrapping_add(1);
    }

    pub(crate) fn note_source_change(&mut self) {
        self.source_revision = self.source_revision.wrapping_add(1);
    }

    pub fn doc_mut(&mut self) -> &mut Document {
        self.note_source_change();
        Arc::make_mut(&mut self.doc)
    }

    /// Fit the current page's content (or centre on the origin when empty).
    /// Show `page` at the view it was left at in this session, or one that fits its content the
    /// first time; the page shown till now keeps its view for when it comes back. The page shown
    /// already keeps its view. Leaving the page ends focus view and forgets where it began.
    pub fn open_page(&mut self, page: NodeId) {
        if page == self.page {
            return;
        }
        self.note_source_change();
        self.page_views.insert(self.page, (self.view.cx, self.view.cy, self.view.zoom));
        self.page = page;
        self.end_stale_focus();
        match self.page_views.get(&page) {
            Some(&(cx, cy, zoom)) => (self.view.cx, self.view.cy, self.view.zoom) = (cx, cy, zoom),
            None => self.zoom_to_fit(),
        }
    }

    /// Each page's view as left: the one shown now at its current view, the others shown in this
    /// session at theirs.
    pub(crate) fn page_views(&self) -> impl Iterator<Item = (NodeId, (f64, f64, f64))> + '_ {
        let shown = (self.page, (self.view.cx, self.view.cy, self.view.zoom));
        self.page_views.iter().filter(|(p, _)| **p != self.page).map(|(p, v)| (*p, *v)).chain(std::iter::once(shown))
    }

    /// Take `views` as where their pages were left, and show `page` (or the page shown now) at
    /// its view. With one, the canvas keeps it instead of fitting the page when it gets its size.
    pub(crate) fn show_views(&mut self, page: Option<NodeId>, views: impl IntoIterator<Item = (NodeId, (f64, f64, f64))>) {
        self.page_views.extend(views);
        if let Some(page) = page {
            self.page = page;
        }
        match self.page_views.get(&self.page) {
            Some(&(cx, cy, zoom)) => {
                (self.view.cx, self.view.cy, self.view.zoom) = (cx, cy, zoom);
                self.fit_when_sized = false;
            }
            None => self.zoom_to_fit(),
        }
    }

    /// Zoom to selection: fit the selected layers (at most 25 600%). Whether anything was selected
    /// to fit; nothing selected leaves the view as it is.
    pub fn zoom_to_selection(&mut self) -> bool {
        let Some(b) = self.doc.bounds_of(&self.selection) else { return false };
        self.view.fit_selection(b, 256.0);
        true
    }

    pub fn zoom_to_fit(&mut self) {
        match self.doc.page_content_bounds(self.page) {
            Some(b) => self.view.fit(b, 1.0),
            None => {
                self.view.zoom = 1.0;
                self.view.cx = self.view.vw / 2.0 - 100.0;
                self.view.cy = self.view.vh / 2.0 - 100.0;
            }
        }
    }

    /// The layer the focus view shows, while it exists on the current page. A version preview
    /// suspends it: the session belongs to the live document and comes back with it.
    pub fn focused(&self) -> Option<NodeId> {
        self.focus.filter(|f| self.preview.is_none() && self.doc.page_of(*f) == Some(self.page))
    }

    /// Focus view ends, and forgets where it began, once its frame is gone or another page shows.
    /// A version preview is checked against the live document and page it puts back, so browsing
    /// the preview keeps the session.
    pub(crate) fn end_stale_focus(&mut self) {
        let (live, shown) = self.preview.as_ref().map_or((&self.doc, self.page), |p| (&p.doc, p.page));
        if self.focus.is_some_and(|f| live.page_of(f) != Some(shown)) {
            (self.focus, self.focus_entry) = (None, None);
        }
    }

    /// Drop selected ids that no longer exist or aren't on the current page.
    pub fn clean_selection(&mut self) {
        let doc = self.doc.clone();
        let page = self.page;
        self.selection.retain(|id| doc.contains(*id) && doc.page_of(*id) == Some(page) && *id != page);
        let mut seen = BTreeSet::new();
        self.selection.retain(|id| seen.insert(*id));
        // Text editing ends once its text is gone or another page shows.
        if let Some(te) = &self.text_edit
            && doc.page_of(te.id) != Some(page)
        {
            self.text_edit = None;
        }
        // Vector edit mode ends when its layer is gone (or no longer a vector, e.g. undone).
        if self.vector_edit.as_mut().is_some_and(|ve| doc.page_of(ve.id) != Some(page) || !ve.clamp_doc(&doc)) {
            self.vector_edit = None;
        }
        self.end_stale_focus();
        // A moved rotation origin lasts as long as its selection.
        if self.rotation_origin.as_ref().is_some_and(|o| o.ids != self.selection) {
            self.rotation_origin = None;
        }
        // So does the last duplicate (undo reuses ids: a new layer could take a copy's).
        if self.last_duplicate.as_ref().is_some_and(|d| !d.is_selection(&self.selection)) {
            self.last_duplicate = None;
        }
    }
}
