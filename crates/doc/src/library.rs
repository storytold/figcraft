//! Libraries: a file's published components, styles and variables, and the libraries other files
//! use.
//!
//! **Publishing** records a [`PublishedLibrary`] on the document: a [`LibraryManifest`] (id,
//! version, the components, component sets, styles, variable collections and variables it offers,
//! each stamped with the library version it last changed in) and a snapshot document holding just
//! those assets and what they depend on. The format crate stores both next to `document.json`, so files using the library
//! only ever see what was published, never later unpublished edits.
//!
//! **Using** a library: a document lists the library files it has enabled ([`LibraryLink`]).
//! Placing a library component copies it (with the components and styles it uses) into the
//! document's *library store*: a hidden page-like root that is not in [`Document::pages`]. The
//! copies are read-only "remote" main components, so their instances behave like any other
//! instance. Library styles, variables and collections are copied into the document's styles and
//! variables as linked, read-only copies. [`ImportedComponent`] / [`ImportedRecord`] records map
//! each copy to its library asset and version; updating re-imports a copy in place, keeping its
//! ids (and with them the overrides of instances and the bindings of layers).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use figcraft_color::{Paint, PaintKind};
use serde::{Deserialize, Serialize};

use crate::{CollectionId, Document, Node, NodeGuid, NodeId, NodeKind, StyleKind, VariableId};

/// Name of the library store's root (never shown; older readers list it as a page).
pub const STORE_NAME: &str = "Library components";

/// What a published library offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryManifest {
    /// Stable id of the library (kept across publishes).
    pub id: String,
    /// The library file's name when it was published.
    pub name: String,
    /// Increases by one with every publish.
    pub version: u64,
    pub description: String,
    /// When it was published (Unix seconds).
    pub time: u64,
    /// Component and component set roots in the snapshot: the published ones and those they use.
    pub components: Vec<LibraryAsset>,
    /// Styles in the snapshot: the published ones and those the components use.
    pub styles: Vec<LibraryStyle>,
    /// Variable collections in the snapshot: the published ones and those variables in it use.
    pub collections: Vec<LibraryCollection>,
    /// Variables in the snapshot: the published ones and those they alias or components bind.
    pub variables: Vec<LibraryVariable>,
}

impl LibraryManifest {
    pub fn component(&self, id: NodeId) -> Option<&LibraryAsset> {
        self.components.iter().find(|a| a.id == id)
    }

    pub fn style(&self, id: &str) -> Option<&LibraryStyle> {
        self.styles.iter().find(|s| s.id == id)
    }

    pub fn collection(&self, id: &str) -> Option<&LibraryCollection> {
        self.collections.iter().find(|c| c.id == id)
    }

    pub fn variable(&self, id: &str) -> Option<&LibraryVariable> {
        self.variables.iter().find(|v| v.id == id)
    }
}

/// A component (or component set) root in a library snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryAsset {
    /// Its node id in the snapshot (the library file's own id).
    pub id: NodeId,
    #[serde(default)]
    pub name: String,
    /// A component set (its variants come with it).
    #[serde(default)]
    pub set: bool,
    /// The library version this asset (or anything it is made of) last changed in.
    #[serde(default)]
    pub version: u64,
    /// Offered in the Assets panel; `false` for components only other assets use.
    #[serde(default)]
    pub published: bool,
}

/// A style in a library snapshot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryStyle {
    pub id: String,
    pub name: String,
    /// paint | text | effect | grid
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u64,
    pub published: bool,
}

/// A variable collection in a library snapshot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryCollection {
    pub id: CollectionId,
    pub name: String,
    /// The library version its name or modes last changed in.
    pub version: u64,
    /// Offered to files using the library; `false` for collections only other assets use.
    pub published: bool,
}

/// A variable in a library snapshot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryVariable {
    pub id: VariableId,
    pub name: String,
    /// Its collection's id in the snapshot.
    pub collection: CollectionId,
    /// color | number | string | boolean
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u64,
    /// Offered to files using the library; `false` for variables hidden from publishing that
    /// published variables alias or published components bind.
    pub published: bool,
}

/// A document's published library: the manifest and the snapshot it describes (with its images).
#[derive(Clone, Debug)]
pub struct PublishedLibrary {
    pub manifest: LibraryManifest,
    pub doc: Arc<Document>,
}

/// The snapshot follows from the manifest (every publish gets a new version), so comparing
/// manifests is enough and never walks the snapshot.
impl PartialEq for PublishedLibrary {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.doc, &other.doc) || self.manifest == other.manifest
    }
}

/// A library file this document uses.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryLink {
    /// The library's id (its manifest's).
    pub id: String,
    pub name: String,
    /// Where the library file is. Saved from the folder of the document that links it
    /// ('/'-separated) when there is such a path, so the file carries no absolute path and the
    /// link survives moving or cloning the folder that holds both; absolute while the document is
    /// open.
    pub path: String,
    /// Where the library file is from the document's folder, written by files saved from #2132 to
    /// #2794 next to an absolute `path`: followed first when such a file is opened. No longer
    /// written; empty for server links and other files.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub relative: String,
    /// The library version this document last saw (when it was added or its updates accepted).
    pub version: u64,
}

/// A library component (or set) copied into the library store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedComponent {
    /// The library's id.
    pub library: String,
    /// The asset's id in the library snapshot.
    pub key: NodeId,
    /// The local copy's root.
    pub root: NodeId,
    /// The asset version copied.
    #[serde(default)]
    pub version: u64,
    /// Library node id → local node id for every layer of the copy (kept across updates).
    #[serde(default)]
    pub ids: BTreeMap<NodeId, NodeId>,
    /// The upstream generation token of each copied layer at the last import, by library node
    /// id: an update keeps a local layer's own token only while its upstream layer kept the
    /// same token (same generation); a layer whose upstream token changed (recreated in the
    /// library) starts a new local token instead of silently inheriting the old identity.
    /// Absent on records from files saved before tokens were tracked (their first update
    /// re-mints and starts tracking).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub guids: BTreeMap<NodeId, NodeGuid>,
}

/// A library style, variable or variable collection copied into the document (a linked,
/// read-only remote copy).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportedRecord {
    pub library: String,
    /// Its id in the library.
    pub key: String,
    /// The local copy's id.
    pub local: String,
    pub version: u64,
}

/// A library style copied into the document's styles.
pub type ImportedStyle = ImportedRecord;

/// A document's library data: enabled libraries and the assets copied from them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Libraries {
    pub enabled: Vec<LibraryLink>,
    /// Root of the library store (a page-kind node not listed in `pages`).
    pub store: Option<NodeId>,
    pub components: Vec<ImportedComponent>,
    pub styles: Vec<ImportedStyle>,
    /// Library variable collections copied into the document's variables.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collections: Vec<ImportedRecord>,
    /// Library variables copied into the document's variables.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<ImportedRecord>,
    /// How many instances of each library component this document has detached (reported to
    /// the library's server with its usage); at most [`MAX_DETACH_COUNTS`] components.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub detached: Vec<DetachCount>,
    /// How many instances of each library component this document has inserted (placed, pasted
    /// or duplicated; reported like [`Self::detached`]), at most [`MAX_DETACH_COUNTS`] components.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserted: Vec<DetachCount>,
    /// How often this document has inserted and detached each library style and variable
    /// (reported like [`Self::detached`]), at most [`MAX_DETACH_COUNTS`] of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asset_counts: Vec<AssetCount>,
    /// Which of this file's components its library offers as board stickers (in a published
    /// snapshot: which of the published ones are).
    #[serde(default, skip_serializing_if = "StickerMarks::is_empty")]
    pub stickers: StickerMarks,
    /// In a published snapshot, the source folder path of each offered component.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub component_folders: BTreeMap<NodeId, Vec<String>>,
    /// In a published snapshot, the publishable (non-hidden) local assets of the source file that
    /// were left unselected when that version was published (`Some`, even when empty), so later
    /// publishes keep them out of the default selection instead of silently adding them back. `None`
    /// on ordinary documents and on older snapshots published before exclusion metadata was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish_excluded: Option<PublishExcluded>,
    /// Main components cut from a file that published them and pasted into this one: the
    /// library asset each was, so this file's publish review tells them from new components.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<MovedComponent>,
}

/// A main component (or set) moved into this file from a library file that published it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MovedComponent {
    /// The local main's (or set's) id.
    pub root: NodeId,
    /// The library it was published in: its id and its name then.
    pub library: String,
    #[serde(default)]
    pub library_name: String,
    /// Its id in that library, and its published name.
    pub key: NodeId,
    #[serde(default)]
    pub name: String,
}

/// How a library offers its components as board stickers. In a file: the whole library, or the
/// components on the pages marked for stickers. In a published snapshot, which keeps no pages:
/// the whole library, or the published components that came from such pages.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StickerMarks {
    /// Every published component is a sticker.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub library: bool,
    /// The file's pages whose components are stickers.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub pages: BTreeSet<NodeId>,
    /// In a published snapshot: the published components (or sets) that are stickers.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub components: BTreeSet<NodeId>,
}

impl StickerMarks {
    pub fn is_empty(&self) -> bool {
        !self.library && self.pages.is_empty() && self.components.is_empty()
    }

    /// Whether published component (or set) `id` of a snapshot with these marks is a sticker.
    pub fn offers(&self, id: NodeId) -> bool {
        self.library || self.components.contains(&id)
    }
}

/// Non-hidden publishable assets of the source file that were left unselected when a library
/// version was published. Stored in the snapshot's [`Libraries::publish_excluded`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PublishExcluded {
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub components: BTreeSet<NodeId>,
    /// Generation token of each excluded component at publish time, so a later component that
    /// reuses the same [`NodeId`] after `version.restore` or undo has a distinct token and is
    /// selected as new.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub component_guids: BTreeMap<NodeId, NodeGuid>,
    /// Keys from [`Self::asset_key`] (raw ids in older snapshots), also used by `style_guids`.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub styles: BTreeSet<String>,
    /// Generation token of each excluded style at publish time, so a later style that reuses the
    /// same id after deletion, undo, or `version.restore` has a distinct token and is selected.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub style_guids: BTreeMap<String, NodeGuid>,
    /// Keys from [`Self::asset_key`] (raw ids in older snapshots), also used by `collection_guids`.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub collections: BTreeSet<CollectionId>,
    /// Generation token of each excluded variable collection at publish time (same role as
    /// [`Self::style_guids`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub collection_guids: BTreeMap<CollectionId, NodeGuid>,
}

impl PublishExcluded {
    /// Imported ids can contain private set and token names. Keep only a stable digest.
    pub fn asset_key(id: &str) -> String {
        use sha2::{Digest, Sha256};
        format!("sha256:{:x}", Sha256::digest(id.as_bytes()))
    }

    /// A missing token on a recorded exclusion means the id alone matched in that version.
    fn excluded_guid(ids: &BTreeSet<String>, tokens: &BTreeMap<String, NodeGuid>, id: &str) -> Option<NodeGuid> {
        let key = ids.get(id).or_else(|| ids.get(&Self::asset_key(id)))?;
        Some(tokens.get(key).copied().unwrap_or(NodeGuid::ZERO))
    }

    pub fn style_guid(&self, id: &str) -> Option<NodeGuid> {
        Self::excluded_guid(&self.styles, &self.style_guids, id)
    }

    pub fn collection_guid(&self, id: &str) -> Option<NodeGuid> {
        Self::excluded_guid(&self.collections, &self.collection_guids, id)
    }

    pub fn is_empty(&self) -> bool {
        self.components.is_empty() && self.styles.is_empty() && self.collections.is_empty()
    }

    /// Whether component `id` with generation `guid` was excluded when this version was published.
    /// A zero `guid` means the layer arrived without tokens (e.g. from an older server) and is
    /// matched by [`NodeId`] alone; any newly created component has a non-zero [`NodeGuid`].
    pub fn excludes_component(&self, id: NodeId, guid: NodeGuid) -> bool {
        self.components.contains(&id) && (guid.is_zero() || self.component_guids.get(&id).is_none_or(|kept| *kept == guid))
    }

    /// Whether style `id` with generation `guid` was excluded when this version was published.
    /// A zero `guid` matches by id alone for backward compatibility with older files.
    pub fn excludes_style(&self, id: &str, guid: NodeGuid) -> bool {
        self.style_guid(id).is_some_and(|kept| guid.is_zero() || kept.is_zero() || kept == guid)
    }

    /// Whether variable collection `id` with generation `guid` was excluded when this version was
    /// published. A zero `guid` matches by id alone for backward compatibility with older files.
    pub fn excludes_collection(&self, id: &str, guid: NodeGuid) -> bool {
        self.collection_guid(id).is_some_and(|kept| guid.is_zero() || kept.is_zero() || kept == guid)
    }
}

/// Most library components a document counts detaches for.
pub const MAX_DETACH_COUNTS: usize = 1_000;

/// Instances of one library component a document has detached (or, in
/// [`Libraries::inserted`], inserted).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetachCount {
    /// The library's id.
    pub library: String,
    /// The component's (or set's) id in the library.
    pub key: NodeId,
    pub count: u32,
}

/// Inserts and detaches of one library style or variable in a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetCount {
    /// The library's id.
    pub library: String,
    /// Its id in the library.
    pub key: String,
    pub inserted: u32,
    pub detached: u32,
}

/// Count one more instance of component `key` of library `library` in `list` (a component not
/// counted yet is left out once [`MAX_DETACH_COUNTS`] are).
fn count(list: &mut Vec<DetachCount>, library: &str, key: NodeId) {
    if let Some(d) = list.iter_mut().find(|d| d.library == library && d.key == key) {
        d.count = d.count.saturating_add(1);
    } else if list.len() < MAX_DETACH_COUNTS {
        list.push(DetachCount { library: library.to_string(), key, count: 1 });
    }
}

impl Libraries {
    /// Count one more detached instance of component `key` of library `library` (a component not
    /// counted yet is left out once [`MAX_DETACH_COUNTS`] are).
    pub fn count_detach(&mut self, library: &str, key: NodeId) {
        count(&mut self.detached, library, key);
    }

    /// Count one more inserted instance of component `key` of library `library`, as
    /// [`Self::count_detach`] counts detaches.
    pub fn count_insert(&mut self, library: &str, key: NodeId) {
        count(&mut self.inserted, library, key);
    }

    /// Count `n` more inserts (or, with `detach`, detaches) of style or variable `key` of library
    /// `library` (one not counted yet is left out once [`MAX_DETACH_COUNTS`] are).
    pub fn count_asset(&mut self, library: &str, key: &str, detach: bool, n: u32) {
        let at = self.asset_counts.iter().position(|c| c.library == library && c.key == key);
        let at = at.or_else(|| {
            let room = self.asset_counts.len() < MAX_DETACH_COUNTS;
            room.then(|| self.asset_counts.push(AssetCount { library: library.to_string(), key: key.to_string(), inserted: 0, detached: 0 }))?;
            Some(self.asset_counts.len() - 1)
        });
        if let Some(c) = at.and_then(|at| self.asset_counts.get_mut(at)) {
            let total = if detach { &mut c.detached } else { &mut c.inserted };
            *total = total.saturating_add(n);
        }
    }

    /// Whether nothing is enabled, kept or counted.
    pub fn is_empty(&self) -> bool {
        self.enabled.is_empty()
            && self.store.is_none()
            && self.components.is_empty()
            && self.styles.is_empty()
            && self.collections.is_empty()
            && self.variables.is_empty()
            && self.detached.is_empty()
            && self.inserted.is_empty()
            && self.asset_counts.is_empty()
            && self.stickers.is_empty()
            && self.component_folders.is_empty()
            && self.publish_excluded.is_none()
            && self.moved.is_empty()
    }

    /// Serde helper: leave the field out of files that use no libraries.
    pub fn is_unused(l: &Arc<Libraries>) -> bool {
        l.is_empty()
    }

    pub fn link(&self, id: &str) -> Option<&LibraryLink> {
        self.enabled.iter().find(|l| l.id == id)
    }

    /// The import record of the copy rooted at local node `root`.
    pub fn import_of(&self, root: NodeId) -> Option<&ImportedComponent> {
        self.components.iter().find(|c| c.root == root)
    }

    /// Where local main (or set) `root` was moved from, when it was cut from a library file.
    pub fn moved_from(&self, root: NodeId) -> Option<&MovedComponent> {
        self.moved.iter().find(|m| m.root == root)
    }

    /// The import record of the local (remote) style `local`.
    pub fn style_import(&self, local: &str) -> Option<&ImportedStyle> {
        self.styles.iter().find(|s| s.local == local)
    }

    /// The import record of the local (remote) variable `local`.
    pub fn variable_import(&self, local: &str) -> Option<&ImportedRecord> {
        self.variables.iter().find(|s| s.local == local)
    }

    /// The import record of the local (remote) variable collection `local`.
    pub fn collection_import(&self, local: &str) -> Option<&ImportedRecord> {
        self.collections.iter().find(|s| s.local == local)
    }
}

impl Document {
    /// The library store's root, if the document has one.
    pub fn library_store(&self) -> Option<NodeId> {
        self.libraries.store.filter(|s| self.node(*s).is_some_and(|n| n.is_page() && n.parent.is_none()) && !self.pages.contains(s))
    }

    /// The library store's root, created when missing.
    pub fn ensure_library_store(&mut self) -> NodeId {
        if let Some(s) = self.library_store() {
            return s;
        }
        let id = self.alloc_id();
        let node = Node::new(
            id,
            NodeKind::Page {
                background: figcraft_color::Color::DEFAULT_PAGE,
                flows: Vec::new(),
                prototype: Default::default(),
                opening: false,
                audio: Default::default(),
            },
            STORE_NAME,
            0.0,
            0.0,
        );
        self.nodes.insert(id, crate::NodeArc::new(node));
        self.dirty.touch(id);
        Arc::make_mut(&mut self.libraries).store = Some(id);
        id
    }

    /// Whether `id` is a remote (library) layer kept in the library store.
    pub fn is_remote(&self, id: NodeId) -> bool {
        self.library_store().is_some_and(|s| self.page_of(id) == Some(s))
    }

    /// Effective pixels and filters for display or export. Resolution and placement remain those of the original.
    pub fn rendered_image<'a>(&self, img: &'a crate::color::ImagePaint) -> (&'a str, &'a crate::color::ImageFilters) {
        if let Some(r) = &img.rendition
            && r.original == img.image
            && r.filters == img.filters
            && let Some(original) = self.images.get(&img.image)
            && self.images.get(&r.image).is_some_and(|data| (data.width, data.height) == (original.width, original.height) && data.bytes_available())
        {
            (&r.image, &crate::color::ImageFilters::NONE)
        } else {
            (&img.image, &img.filters)
        }
    }

    /// Mutable library data (copy-on-write).
    pub fn libraries_mut(&mut self) -> &mut Libraries {
        Arc::make_mut(&mut self.libraries)
    }

    /// Keep [`alloc_id`](Self::alloc_id) above `id` (for a document that reuses another's ids).
    /// During a collaboration session only ids of this document's own client space count.
    pub fn reserve_ids(&mut self, id: NodeId) {
        self.next_id.reserve(id);
    }
}

/// Image hashes painted by `paints`.
pub fn paint_images<'a>(paints: impl IntoIterator<Item = &'a Paint>, out: &mut BTreeSet<String>) {
    for p in paints {
        if let PaintKind::Image(img) = &p.kind {
            out.extend(img.assets().map(str::to_owned));
        }
    }
}

/// Image hashes a node paints (fills, strokes, text and text run fills), and the audio files a
/// page's timeline plays, which the same store keeps.
pub fn node_images(n: &Node, out: &mut BTreeSet<String>) {
    paint_images(n.fills.iter().chain(&n.strokes), out);
    out.extend(crate::anim::motion::audio_of(n).iter().map(|a| a.source.clone()));
    if let NodeKind::Vector { network } = &n.kind {
        for r in &network.regions {
            paint_images(r.fills.iter().flatten(), out);
        }
    }
    if let NodeKind::Text(t) = &n.kind {
        paint_images(t.style.fills.iter().flatten(), out);
        for r in &t.runs {
            paint_images(r.style.fills.iter().flatten(), out);
        }
    }
}

/// Image hashes a document uses (its nodes and its paint styles).
pub fn used_images(doc: &Document) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for n in doc.nodes() {
        node_images(n, &mut out);
    }
    for s in &doc.styles {
        match &s.kind {
            StyleKind::Paint { paints } => paint_images(paints, &mut out),
            StyleKind::Text { style, .. } => paint_images(style.fills.iter().flatten(), &mut out),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_serializes_publish_excluded_even_when_only_field() {
        let mut doc = Document::new("Styles");
        assert!(doc.libraries.is_empty());

        // A snapshot with zero excluded assets still records `Some(empty)` so it does not
        // round-trip back as a legacy (`None`) snapshot without exclusion metadata.
        doc.libraries_mut().publish_excluded = Some(PublishExcluded::default());
        assert!(!doc.libraries.is_empty());
        let json = serde_json::to_string(&doc).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back.libraries.publish_excluded, Some(PublishExcluded::default()));

        // Style-only exclusion metadata also survives JSON round-trip.
        doc.libraries_mut().publish_excluded = Some(PublishExcluded { styles: BTreeSet::from(["S:2".to_string()]), ..Default::default() });
        let json = serde_json::to_string(&doc).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back.libraries.publish_excluded, doc.libraries.publish_excluded);
    }

    #[test]
    fn publish_excluded_checks_component_guid_with_backward_compat() {
        let id = NodeId(7);
        let g1 = NodeGuid::fresh();
        let g2 = NodeGuid::fresh();
        let tracked = PublishExcluded { components: BTreeSet::from([id]), component_guids: BTreeMap::from([(id, g1)]), ..Default::default() };
        assert!(tracked.excludes_component(id, g1));
        assert!(!tracked.excludes_component(id, g2), "reused NodeId with a newer generation token is not excluded");
        assert!(tracked.excludes_component(id, NodeGuid::ZERO), "layer synced without tokens matches by id");

        let bare: PublishExcluded = serde_json::from_str(r#"{"components":[7]}"#).unwrap();
        assert!(bare.excludes_component(id, g1));
        assert!(bare.excludes_component(id, g2));

        let sg1 = NodeGuid::fresh();
        let sg2 = NodeGuid::fresh();
        let cg1 = NodeGuid::fresh();
        let cg2 = NodeGuid::fresh();
        let assets = PublishExcluded {
            styles: BTreeSet::from(["S:2".to_string()]),
            style_guids: BTreeMap::from([("S:2".to_string(), sg1)]),
            collections: BTreeSet::from(["VariableCollectionId:2".to_string()]),
            collection_guids: BTreeMap::from([("VariableCollectionId:2".to_string(), cg1)]),
            ..Default::default()
        };
        assert!(assets.excludes_style("S:2", sg1));
        assert!(!assets.excludes_style("S:2", sg2), "reused style id with a fresh token is not excluded");
        assert!(assets.excludes_style("S:2", NodeGuid::ZERO), "legacy style without token matches by id");
        assert!(assets.excludes_collection("VariableCollectionId:2", cg1));
        assert!(!assets.excludes_collection("VariableCollectionId:2", cg2), "reused collection id with a fresh token is not excluded");
        assert!(assets.excludes_collection("VariableCollectionId:2", NodeGuid::ZERO), "legacy collection without token matches by id");
    }
}
