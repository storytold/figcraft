use super::view_state::ViewState;
use super::{
    Arc, BTreeMap, BTreeSet, Deserialize, Document, NodeId, Serialize, cmd, components, file_access, guides, library, rotation_origin, vectoredit,
};

/// A shared branch merge shown in its main file while the server decides it.
#[derive(Clone, Debug)]
pub(crate) struct PendingMerge {
    pub(crate) branch: String,
    /// The main file just before the merge.
    pub(crate) before: Arc<Document>,
    /// The main file as the merge showed it.
    pub(crate) merged: Arc<Document>,
}

impl PendingMerge {
    /// `doc`, a design over this merge, without it: what changed since the merge, made to the
    /// main file as it was before it. An error when such a change is to what the merge changed.
    pub(crate) fn taken_out_of(&self, doc: &Arc<Document>) -> std::result::Result<Arc<Document>, String> {
        const WAIT: &str = "an edit changes what the merge waiting for the server changes: save once the server decides the merge";
        self.without(doc, false).map(|(doc, _)| doc).map_err(|_| WAIT.to_owned())
    }

    /// `doc` without this merge, but with every change made since, also to what the merge
    /// changed: such a change keeps its value, and a layer of the merge's it needs comes back with
    /// it. With whether it does carry some of the merge so (a change to what the merge changed).
    /// An error when the result isn't a valid document.
    pub(crate) fn edits_kept_of(&self, doc: &Arc<Document>) -> std::result::Result<(Arc<Document>, bool), String> {
        self.without(doc, true)
    }

    /// `doc`'s changes since the merge made to the file as it was before it (`keep`: a change to
    /// what the merge changed too; else that is an error), and whether there was such a change.
    /// The file keeps `doc`'s name (merges leave names alone), and what layout works out is worked
    /// out again.
    fn without(&self, doc: &Arc<Document>, keep: bool) -> std::result::Result<(Arc<Document>, bool), String> {
        use figcraft_collab::merge::{self, Side};
        let plan = merge::plan(&self.merged, doc, &self.before).map_err(|e| e.to_string())?;
        let mut carries = !plan.conflicts.is_empty();
        if !keep && carries {
            return Err("an edit changes what the merge changed".to_owned());
        }
        let pick = |_: &merge::Key| keep.then_some(Side::Branch);
        let (mut out, touched) = plan.merge(&self.before, Side::Branch, &pick).map_err(|e| e.to_string())?;
        // A layer kept may link to a style only the merge brought (one of its paint styles applied
        // to a layer of the file): that needs the merge too, and the style comes with it.
        let needed: BTreeSet<String> = out
            .nodes()
            .flat_map(|n| crate::assets::library::style_links(n).cloned())
            .filter(|id| !out.styles.iter().any(|st| st.id == *id) && doc.styles.iter().any(|st| st.id == *id))
            .collect();
        if !needed.is_empty() {
            if !keep {
                return Err("an edit uses a style the merge brings".to_owned());
            }
            out.styles.extend(doc.styles.iter().filter(|st| needed.contains(&st.id)).cloned());
            carries = true;
        }
        // A layer made since may show an image only the merge brought (a copy of one of its
        // layers): the image stays with it.
        for hash in figcraft_doc::used_images(&out) {
            if !out.images.contains_key(&hash)
                && let Some(image) = doc.images.get(&hash)
            {
                out.images.insert(hash, image.clone());
            }
        }
        out.name.clone_from(&doc.name);
        out.mark_dirty(touched);
        crate::normalize(&mut out, &self.before);
        Ok((Arc::new(out), carries))
    }
}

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

/// An in-progress gesture: the document before it started, so previews re-apply from scratch.
#[derive(Clone, Debug)]
pub struct Interaction {
    pub label: String,
    pub doc: Arc<Document>,
    pub selection: Vec<NodeId>,
    /// The gesture so far only moved the selected layers by this much (page units) from `doc`:
    /// their outlines, box and everything else that doesn't depend on where they are can follow
    /// by shifting what was worked out from `doc` (#1571). `None` for any other change.
    pub moved_by: Option<(f64, f64)>,
}

/// The text being edited on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextEdit {
    pub id: NodeId,
    /// Caret position and selection anchor (char indices).
    pub caret: usize,
    pub anchor: usize,
    /// The node was created by this edit (deleted if left empty).
    pub created: bool,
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

/// Per-document editing state.
#[derive(Clone, Debug)]
pub struct DocState {
    pub doc: Arc<Document>,
    pub selection: Vec<NodeId>,
    pub page: NodeId,
    pub history: History,
    pub(crate) saved_doc: Arc<Document>,
    pub path: Option<String>,
    pub revision: u64,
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
    /// The version history or the branches changed since the last save.
    pub(crate) versions_changed: bool,
    /// A shared branch merge shown here that the session's server hasn't decided yet.
    pub(crate) pending_merge: Option<PendingMerge>,
    /// The files of the latest downloads (`file.saveAs {data: true}`), oldest first, by the id
    /// each returned: what `file.markSaved {download}` marks once the caller delivered it.
    pub(crate) downloads: Vec<(u64, cmd::file::FileSnapshot)>,
    /// How many times the file was marked saved: a download taken before another save is stale,
    /// even when that save changed only branch data and left `saved_doc` as it was.
    pub(crate) saves: u64,
    /// A version shown in place of the document (read-only).
    pub preview: Option<VersionPreview>,
    /// The document under a live text preview (a hovered font family or style, text style or
    /// font instance, a dragged axis slider): `doc` shows the preview until [`textpreview::end`] puts this back.
    pub text_preview: Option<Arc<Document>>,
    /// The document as of the last version saved or restored (none yet): autosaves, restores and
    /// merges only add a checkpoint for changes since.
    checkpoint: Option<Arc<Document>>,
    /// Dev Mode focus view: the frame or section shown alone on the canvas (see [`Self::focused`]).
    pub focus: Option<NodeId>,
    /// The ruler guide clicked last: its page or frame and index (see [`Self::selected_guide`]).
    pub guide: Option<(NodeId, usize)>,
    /// The selection's rotation origin, when moved or shown (see [`rotation_origin`]; not saved).
    pub(crate) rotation_origin: Option<rotation_origin::RotationOrigin>,
    /// The View toggles the preferences keep were applied ([`Session::apply_view_prefs`]).
    pub(crate) view_from_prefs: bool,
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
    /// restored from where the file was left ([`Session::restore_view`]).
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
}

/// Why edits are refused while a version is shown.
pub const PREVIEW_READ_ONLY: &str = "you're viewing an earlier version: restore it or go back to the current version to edit";

/// Commands that first end a version preview: they act on the document itself. Saving does so
/// only with a native destination; export copies and pending format choices keep the preview.
pub(crate) const ENDS_PREVIEW: &[&str] =
    &["file.save", "file.saveAs", "file.markSaved", "file.close", "file.revert", "file.saveVersion", "file.duplicate", "version.restore"];

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl DocState {
    pub fn new(mut doc: Document, path: Option<String>) -> Self {
        if doc.pages.is_empty() {
            doc.repair();
        }
        doc.link_layer_text_styles();
        cmd::styles::apply_paint_bindings_on_load(&mut doc);
        components::mark_layer_modes(&mut doc);
        // Initial import settlement belongs to the saved baseline, not the user's first edit.
        let page = doc.current_page.filter(|p| doc.pages.contains(p)).or_else(|| doc.first_page()).unwrap_or(NodeId(0));
        let doc = Arc::new(doc);
        let mut st = Self {
            checkpoint: None,
            saved_doc: doc.clone(),
            doc,
            selection: Vec::new(),
            page,
            history: History { limit: 1000, ..Default::default() },
            path,
            revision: 1,
            view: ViewState::default(),
            interaction: None,
            text_edit: None,
            hover: None,
            vector_edit: None,
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            versions: Vec::new(),
            branches: Vec::new(),
            branch_of: None,
            versions_changed: false,
            pending_merge: None,
            downloads: Vec::new(),
            saves: 0,
            preview: None,
            text_preview: None,
            focus: None,
            guide: None,
            rotation_origin: None,
            view_from_prefs: false,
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
        if let Some(c) = self.checkpoint.as_mut() {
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
        // Normalising after a command can copy a document without changing it: compare contents then.
        self.checkpoint.as_ref().is_none_or(|c| !Arc::ptr_eq(doc, c) && **doc != **c)
    }

    /// Note that a version of the current document was just saved (or restored).
    pub(crate) fn mark_checkpoint(&mut self) {
        self.mark_checkpoint_of(self.doc.clone());
    }

    pub(crate) fn mark_checkpoint_of(&mut self, doc: Arc<Document>) {
        self.checkpoint = Some(doc);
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
        !Arc::ptr_eq(self.document_itself(), &self.saved_doc) || self.versions_changed
    }

    /// Show `version` in place of the document (or switch to it from another preview).
    pub fn start_preview(&mut self, id: &str, name: &str, time: u64, doc: Arc<Document>) {
        self.end_preview();
        self.preview = Some(VersionPreview {
            id: id.to_string(),
            name: name.to_string(),
            time,
            doc: std::mem::replace(&mut self.doc, doc),
            selection: std::mem::take(&mut self.selection),
            page: self.page,
        });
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

    /// End a version preview, putting the document, selection and page back. False when none.
    pub fn end_preview(&mut self) -> bool {
        let Some(p) = self.preview.take() else { return false };
        self.doc = p.doc;
        self.selection = p.selection;
        self.page = p.page;
        self.text_edit = None;
        self.vector_edit = None;
        self.interaction = None;
        self.clean_selection();
        self.revision += 1;
        true
    }

    /// Shown as having unsaved changes until it is saved (a document recovered after a crash).
    pub fn unsaved(mut self) -> Self {
        self.saved_doc = Arc::new(Document::new(self.doc.name.clone()));
        self
    }

    /// The design a save writes: while a shared merge waits for the server, the file as it was
    /// before it with only the edits made since on top (the merge isn't the file's until accepted).
    /// An edit made since to what the merge changed has no design without the merge: refused.
    pub(crate) fn saved_design(&self) -> std::result::Result<Arc<Document>, String> {
        let Some(p) = &self.pending_merge else { return Ok(self.doc.clone()) };
        p.taken_out_of(self.document_itself())
    }

    pub fn mark_saved(&mut self) {
        self.saved_doc = self.doc.clone();
        self.saves += 1;
        self.versions_changed = false;
    }

    pub fn doc_mut(&mut self) -> &mut Document {
        Arc::make_mut(&mut self.doc)
    }

    /// Fit the current page's content (or centre on the origin when empty).
    /// Show `page` at the view it was left at in this session, or one that fits its content the
    /// first time; the page shown till now keeps its view for when it comes back. The page shown
    /// already keeps its view.
    pub fn open_page(&mut self, page: NodeId) {
        if page == self.page {
            return;
        }
        self.page_views.insert(self.page, (self.view.cx, self.view.cy, self.view.zoom));
        self.page = page;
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

    /// The layer the focus view shows, while it exists on the current page.
    pub fn focused(&self) -> Option<NodeId> {
        self.focus.filter(|f| self.doc.page_of(*f) == Some(self.page))
    }

    /// Drop selected ids that no longer exist or aren't on the current page.
    pub fn clean_selection(&mut self) {
        let doc = self.doc.clone();
        let page = self.page;
        self.selection.retain(|id| doc.contains(*id) && doc.page_of(*id) == Some(page) && *id != page);
        let mut seen = BTreeSet::new();
        self.selection.retain(|id| seen.insert(*id));
        if let Some(te) = &self.text_edit
            && !doc.contains(te.id)
        {
            self.text_edit = None;
        }
        // Vector edit mode ends when its layer is gone (or no longer a vector, e.g. undone).
        if self.vector_edit.as_mut().is_some_and(|ve| doc.page_of(ve.id) != Some(page) || !ve.clamp_doc(&doc)) {
            self.vector_edit = None;
        }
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
