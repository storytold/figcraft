//! The Assets tab: components as thumbnail tiles filed in folders (their page, the frames holding
//! them, then the slashes in their names; a folder folds away with its subfolders; local components
//! hidden from publishing share a single Hidden folder across pages), searched by name or description,
//! clicked to place (for sets, preview a variant and confirm) or dragged onto the canvas to drop
//! an instance into the frame or auto layout slot under the pointer
//! (with Alt held, onto an instance to swap it), and styles (click to apply to the selection), for
//! this file, for every enabled library and for the built-in ones (under a heading of their own),
//! or for the one of them chosen under the search field, with a "Library updates available"
//! banner. The
//! libraries view publishes this file as a library (to the file, or to its server for the team,
//! with how other files use it), enables library files and team libraries (by a share link), and
//! swaps one library for another. The design-system map view ([`super::design_map`]) shows which
//! components use which, and which lack documentation.
//!
//! Thousands of assets stay smooth: only the tiles in view are laid out, and thumbnails render
//! when their tile first shows (a few per frame), are cached, and re-render only when their
//! component's layers change (compared by the document's shared layer snapshots).

use crate::controls::EditorUi as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use egui::{Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use figcraft_doc::{Document, NodeId, NodeKind, Style, StyleKind};
use figcraft_engine::library;
use figcraft_engine::library_builtin::is_builtin_link;
use figcraft_engine::library_server::{ServerPublication, is_server_link, shown_path};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y::Tip;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{COMPONENT, Tokens, regular, semibold};
use crate::widgets::{flip_rect, flip_x, rtl, start_align};

const TILE_LABEL: f32 = 22.0;
const TILE_GAP: f32 = 8.0;
/// How far a subfolder's heading sits in from its folder's.
const FOLDER_INDENT: f32 = 12.0;
/// Re-check thumbnails at most this often (seconds) while the document changes.
const THUMB_REFRESH: f64 = 0.4;
/// Thumbnails kept (those out of view go first beyond this).
const MAX_THUMBS: usize = 600;
/// Thumbnails rendered per frame (the rest follow on the next frames).
const THUMBS_PER_FRAME: usize = 8;
/// Layers compared per component when checking whether its thumbnail is stale.
const MAX_COMPARED: usize = 20_000;
/// Look for changed library files this often (seconds).
const LIBRARY_REFRESH: f64 = 2.0;
/// Ask team libraries' servers for newer versions this often (seconds).
// shortcut: polled (a few bytes when nothing changed); a server push needs a connection per
// library, worth it once libraries are used beyond the Assets panel.
const SERVER_REFRESH: f64 = 30.0;
/// Components listed in a team library's usage.
const USAGE_ROWS: usize = 8;
pub(super) const PAD: f32 = 16.0;
/// The team library commands the panel runs without waiting for the server.
const TO_SERVER: &str = "library.publishToServer";
/// The key of the folder holding this file's components hidden from publishing.
const HIDDEN_FOLDER: &str = "local-hidden";
const USAGE: &str = "library.usage";
/// The periods Show usage counts insertions and detachments over: days, the choice's label and
/// the summary's.
const USAGE_PERIODS: [(u64, &str, &str); 3] = [
    (30, tr_noop("30 days"), tr_noop("Past 30 days")),
    (90, tr_noop("90 days"), tr_noop("Past 90 days")),
    (365, tr_noop("1 year"), tr_noop("Past year")),
];
const ADD: &str = "library.add";
const CHECK: &str = "library.check";

/// Where an asset comes from: this file or an enabled library (its id).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Source {
    Local,
    Library(String),
}

#[derive(Clone)]
struct Tile {
    id: NodeId,
    /// The full name (the tooltip's).
    name: String,
    /// The name on the tile: its last slash part.
    label: String,
    set: bool,
    /// Kept out of the library this file publishes (its name starts with `.` or `_`).
    hidden: bool,
    /// Its description and documentation link (empty when none).
    description: String,
    docs_url: String,
}

impl Tile {
    /// Asset `id` of `doc` with its folders (outermost first), when search `q` finds it in its
    /// name or its description.
    fn found(doc: &Document, id: NodeId, name: &str, set: bool, q: &str) -> Option<(Vec<String>, Self)> {
        let (description, docs_url) = figcraft_engine::components::component_docs(doc, id);
        if !matches(name, q) && !matches(&description, q) {
            return None;
        }
        let (folders, label) = library::asset_folder(doc, id);
        let label = if label.is_empty() { name.to_string() } else { label };
        Some((folders, Self { id, name: name.to_string(), label, set, hidden: library::hidden_name(name), description, docs_url }))
    }
}

/// The tiles filed directly in one folder (an empty path: at the top, under no heading).
#[derive(Clone)]
struct Folder {
    /// The folder and the folders holding it, outermost first.
    path: Vec<String>,
    /// Per level of `path`, the key that remembers whether that folder is folded away.
    keys: Vec<Id>,
    tiles: Vec<Tile>,
}

/// `tiles` (with their folders) sorted and gathered by folder, for the source keyed `src`; a
/// folder's subfolders follow it.
fn foldered(src: &Source, mut tiles: Vec<(Vec<String>, Tile)>) -> Vec<Folder> {
    tiles.sort_by(|(fa, a), (fb, b)| {
        let folders = fa.iter().zip(fb).find(|(x, y)| x != y);
        folders
            .map_or_else(|| fa.len().cmp(&fb.len()), |(x, y)| x.to_lowercase().cmp(&y.to_lowercase()).then_with(|| x.cmp(y)))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut out: Vec<Folder> = Vec::new();
    for (path, t) in tiles {
        match out.last_mut() {
            Some(f) if f.path == path => f.tiles.push(t),
            _ => {
                let mut key = Id::unique(src);
                let keys = path
                    .iter()
                    .map(|name| {
                        key = key.with(name);
                        key
                    })
                    .collect();
                out.push(Folder { path, keys, tiles: vec![t] });
            }
        }
    }
    out
}

/// A row of the folder tree as drawn.
enum Row<'a> {
    /// A folder's heading, `depth` folders deep.
    Heading {
        key: Id,
        name: &'a str,
        depth: usize,
        open: bool,
    },
    Tiles(&'a [Tile]),
}

/// The rows `list` shows as a tree, one level at a time: each folder's heading once, and what
/// is inside a folder only while it and every folder holding it are `open`.
fn tree_rows(list: &[Folder], open: impl Fn(Id) -> bool) -> Vec<Row<'_>> {
    let mut out = Vec::new();
    let mut prev: &[Id] = &[];
    for f in list {
        // The levels the previous folder shares already have their headings.
        let shared = prev.iter().zip(&f.keys).take_while(|(a, b)| a == b).count();
        prev = &f.keys;
        let mut shown = true;
        for (depth, (name, &key)) in f.path.iter().zip(&f.keys).enumerate() {
            let o = open(key);
            if shown && depth >= shared {
                out.push(Row::Heading { key, name, depth, open: o });
            }
            shown &= o;
        }
        if shown {
            out.push(Row::Tiles(&f.tiles));
        }
    }
    out
}

#[derive(Clone)]
struct StyleRow {
    id: String,
    name: String,
    kind: StyleKind,
}

impl StyleRow {
    fn of(s: &Style) -> Self {
        Self { id: s.id.clone(), name: s.name.clone(), kind: s.kind.clone() }
    }
}

/// An enabled or built-in library as listed: its snapshot (when it could be read) and matching assets.
#[derive(Clone)]
struct Section {
    id: String,
    name: String,
    builtin: bool,
    doc: Option<Arc<Document>>,
    error: Option<String>,
    tiles: Vec<Folder>,
    styles: Vec<StyleRow>,
}

/// What a listing was built from: the tab's uid, its revision, the search, the one source shown
/// (None: all) and the libraries' fingerprint.
type ListingKey = (u64, u64, String, Option<Source>, u64);

/// What the panel lists; rebuilt only when the file in front, its document, the search, the
/// source filter or a library changes.
struct Listing {
    key: ListingKey,
    local: Vec<Folder>,
    local_styles: Vec<StyleRow>,
    libraries: Vec<Section>,
    /// Library components and styles in this file with a newer published version.
    updates: usize,
    pending: Vec<(String, Arc<figcraft_doc::PublishedLibrary>)>,
    releases: std::sync::OnceLock<Result<BTreeMap<String, String>, String>>,
}

/// Rendered thumbnails keyed by source and component (None: it renders to nothing), and the
/// documents they were rendered from (this file's, each library's snapshot).
#[derive(Clone, Default)]
struct Thumbs {
    map: HashMap<(Source, NodeId), Option<egui::TextureHandle>>,
    docs: HashMap<Source, Arc<Document>>,
    checked_at: f64,
    /// The uid of the tab the local thumbnails were rendered for.
    local_uid: u64,
}

/// A component being dragged out of the panel.
#[derive(Clone)]
struct AssetDrag {
    src: Source,
    component: NodeId,
    set: bool,
}

/// What the user did in the list this frame.
enum Act {
    Preview(Source, NodeId),
    /// What the open preview showed changed under it, which closed it.
    Changed,
    Place(Source, NodeId),
    Drag(AssetDrag),
    Style(Source, String),
    Toggle(Id),
    /// Hide the local component when publishing, or show it again.
    Hide(NodeId, bool),
    /// Open a component's documentation link.
    OpenDocs(String),
}

/// Stable egui id for the assets drag payload.
fn drag_id() -> Id {
    Id::unique("asset_drag")
}

/// Whether component `id` has the same layers in two versions of a document (layers an edit
/// didn't touch stay shared between the versions, so this compares pointers, not contents).
pub(crate) fn same_layers(a: &Document, b: &Document, id: NodeId) -> bool {
    let mut stack = vec![id];
    let mut seen = 0;
    while let Some(i) = stack.pop() {
        seen += 1;
        if seen > MAX_COMPARED {
            return false;
        }
        match (a.node_arc(i), b.node_arc(i)) {
            (Some(x), Some(y)) if Arc::ptr_eq(x, y) => {}
            _ => return false,
        }
        if let Some(n) = b.node(i) {
            stack.extend(n.children.iter().copied());
        }
    }
    true
}

/// The export setting a thumbnail draws `id` with: a slice paints nothing itself, so it shows what
/// its first export setting writes; any other layer shows just itself, whatever it exports as.
fn thumbnail_setting(doc: &Document, id: NodeId) -> figcraft_doc::ExportSetting {
    doc.node(id).filter(|n| matches!(n.kind, NodeKind::Slice)).and_then(|n| n.exports.first()).cloned().unwrap_or_default()
}

pub(crate) fn thumbnail(ctx: &egui::Context, doc: &Document, id: NodeId, px: f32) -> Option<egui::TextureHandle> {
    thumbnail_for_setting(ctx, doc, id, &thumbnail_setting(doc, id), px)
}

/// Texture thumbnail for `id` rendered as `setting` exports it.
pub(crate) fn thumbnail_for_setting(
    ctx: &egui::Context,
    doc: &Document,
    id: NodeId,
    setting: &figcraft_doc::ExportSetting,
    px: f32,
) -> Option<egui::TextureHandle> {
    let pix = thumbnail_pixmap_for_setting(doc, id, setting, px)?;
    let img = crate::render_worker::screen_image(&pix, doc.color_profile);
    Some(ctx.load_texture(format!("asset-thumb-{}", id.0), img, egui::TextureOptions::LINEAR))
}

/// The pixels [`thumbnail`] shows.
#[cfg(test)]
pub(crate) fn thumbnail_pixmap(doc: &Document, id: NodeId, px: f32) -> Option<figcraft_render::Pixmap> {
    thumbnail_pixmap_for_setting(doc, id, &thumbnail_setting(doc, id), px)
}

/// The pixels a thumbnail shows as `setting` exports `id`: a slice, a layer with "Ignore
/// overlapping layers" off, or a layer with "Include bounding box" on renders the exported area.
/// A JPG has no alpha, so its pixels are flattened over white as its export is.
pub(crate) fn thumbnail_pixmap_for_setting(
    doc: &Document,
    id: NodeId,
    setting: &figcraft_doc::ExportSetting,
    px: f32,
) -> Option<figcraft_render::Pixmap> {
    let is_slice = doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Slice));
    let b = figcraft_engine::cmd::file::export_area(doc, &[id], setting)?;
    let side = b.width().max(b.height());
    if !(side.is_finite() && side > 0.0) {
        return None;
    }
    let scale = (f64::from(px) / side).min(2.0);
    let mut pix = if is_slice || !setting.contents_only || setting.include_bounding_box {
        let layers = figcraft_engine::cmd::file::drawn_layers(doc, &[id], setting);
        figcraft_render::render_area(doc, &layers, b, scale)
    } else {
        figcraft_render::render_node(doc, id, scale)
    }?;
    if setting.format == figcraft_doc::ExportFormat::Jpg {
        figcraft_render::flatten_over_white(&mut pix);
    }
    Some(pix)
}

/// Cached component thumbnail for the Actions palette (local or from an enabled library), using
/// the same cache and invalidation rules as the Assets panel while capping work to `budget` new
/// renders per frame.
pub(crate) fn palette_component_thumb(
    ctx: &egui::Context,
    app: &FigApp,
    library_id: Option<&str>,
    id: NodeId,
    budget: &mut usize,
) -> Option<egui::TextureHandle> {
    let now = ctx.input(|i| i.time);
    let ppp = ctx.pixels_per_point();
    let ds = app.session.ds().ok()?;
    let uid = ds.uid;
    let (src, doc) = match library_id {
        None => (Source::Local, ds.doc.clone()),
        Some(lid) => {
            let link = ds.doc.libraries.enabled.iter().find(|l| l.id == lid)?;
            let Some(Ok(lib)) = app.session.libraries.cached(&link.path) else { return None };
            if lib.manifest.id != lid {
                return None;
            }
            (Source::Library(lid.to_string()), lib.doc.clone())
        }
    };
    let mut repaint_later = false;
    let cached = ctx.data_mut(|d| {
        let thumbs = d.get_temp_mut_or_default::<Thumbs>(Id::unique("palette_asset_thumbs"));
        if thumbs.local_uid != uid {
            thumbs.local_uid = uid;
            thumbs.map.retain(|(s, _), _| *s != Source::Local);
            thumbs.docs.remove(&Source::Local);
        }
        match thumbs.docs.get(&src).cloned() {
            None => {
                thumbs.docs.insert(src.clone(), doc.clone());
            }
            Some(old) if Arc::ptr_eq(&old, &doc) => {}
            Some(old) => match &src {
                Source::Local if now - thumbs.checked_at < THUMB_REFRESH => {
                    repaint_later = true;
                }
                Source::Local => {
                    thumbs.checked_at = now;
                    thumbs.map.retain(|(s, cid), _| *s != Source::Local || same_layers(&old, &doc, *cid));
                    thumbs.docs.insert(src.clone(), doc.clone());
                }
                Source::Library(_) => {
                    thumbs.map.retain(|(s, _), _| s != &src);
                    thumbs.docs.insert(src.clone(), doc.clone());
                }
            },
        }
        thumbs.map.get(&(src.clone(), id)).cloned()
    });
    if repaint_later {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(THUMB_REFRESH));
    }
    if let Some(hit) = cached {
        return hit;
    }
    // Never cache a thumbnail rendered from a newer document while `thumbs.docs` still holds the
    // throttled snapshot: an undo back to that snapshot would otherwise leave the newer thumbnail
    // in place indefinitely.
    if repaint_later {
        return None;
    }
    if *budget == 0 {
        ctx.request_repaint();
        return None;
    }
    *budget -= 1;
    let shown = match doc.node(id).map(|n| &n.kind) {
        Some(NodeKind::ComponentSet { .. }) => figcraft_engine::components::default_variant(&doc, id).unwrap_or(id),
        _ => id,
    };
    let tex = thumbnail(ctx, &doc, shown, 72.0 * ppp);
    ctx.data_mut(|d| {
        let thumbs = d.get_temp_mut_or_default::<Thumbs>(Id::unique("palette_asset_thumbs"));
        thumbs.map.insert((src.clone(), id), tex.clone());
        if thumbs.map.len() > MAX_THUMBS {
            let keep = (src, id);
            let drop_keys: Vec<(Source, NodeId)> = thumbs.map.keys().filter(|k| **k != keep).take(thumbs.map.len() - MAX_THUMBS).cloned().collect();
            for k in drop_keys {
                thumbs.map.remove(&k);
            }
        }
    });
    tex
}

fn matches(name: &str, q: &str) -> bool {
    q.is_empty() || name.to_lowercase().contains(q)
}

/// A fingerprint of what the session read for the listed libraries, together with the `Arc`s whose
/// addresses were hashed so callers caching the fingerprint can keep those addresses from being
/// reused while the cache entry lives.
pub(crate) fn libraries_snapshot(app: &FigApp, doc: &Document) -> (u64, Vec<Arc<figcraft_doc::PublishedLibrary>>) {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut libs = Vec::new();
    for l in library::listed_links(doc) {
        l.id.hash(&mut h);
        match app.session.libraries.cached(&l.path) {
            Some(Ok(lib)) => {
                (Arc::as_ptr(lib) as usize).hash(&mut h);
                libs.push(Arc::clone(lib));
            }
            Some(Err(e)) => e.hash(&mut h),
            None => 0u8.hash(&mut h),
        }
    }
    (h.finish(), libs)
}

/// A fingerprint of what the session read for the listed libraries.
fn libraries_key(app: &FigApp, doc: &Document) -> u64 {
    libraries_snapshot(app, doc).0
}

#[derive(Clone, Copy, Debug, Default)]
struct Alt2Events {
    pressed: bool,
    text_before: bool,
    text_after: bool,
}

fn is_alt_2_press(e: &egui::Event) -> bool {
    matches!(
        e,
        egui::Event::Key { key, physical_key, pressed: true, modifiers, .. }
            if modifiers.alt
                && !modifiers.command
                && !modifiers.ctrl
                && !modifiers.shift
                && (*key == egui::Key::Num2 || *physical_key == Some(egui::Key::Num2))
    )
}

/// Consume `Alt+2` (`Option+2` on macOS) and only the `™`/`2` text generated immediately after it,
/// preserving all unrelated `Event::Text` events (including any preceding `™`) and returning the
/// index in the retained event stream where `Alt+2` occurred.
fn consume_alt_2_pos(i: &mut egui::InputState) -> Option<usize> {
    let mut alt_pos: Option<usize> = None;
    let mut expect_text = false;
    let mut kept = Vec::with_capacity(i.events.len());
    for e in i.events.drain(..) {
        if is_alt_2_press(&e) {
            alt_pos = Some(kept.len());
            expect_text = true;
            continue;
        }
        if expect_text
            && let egui::Event::Text(s) = &e
            && (s == "™" || s == "2")
        {
            expect_text = false;
            continue;
        }
        if !matches!(e, egui::Event::Key { pressed: false, .. }) {
            expect_text = false;
        }
        kept.push(e);
    }
    i.events = kept;
    alt_pos
}

/// Assets-search variant of [`consume_alt_2`]: also reports whether unrelated text preceded or
/// followed `Alt+2` so the search field preserves event order when `Alt+2` selects all.
fn consume_alt_2_for_search(i: &mut egui::InputState) -> Alt2Events {
    let Some(pos) = consume_alt_2_pos(i) else {
        return Alt2Events::default();
    };
    let text_before = i.events[..pos].iter().any(|e| matches!(e, egui::Event::Text(_)));
    let text_after = i.events[pos..].iter().any(|e| matches!(e, egui::Event::Text(_)));
    if text_before && text_after {
        // Alt+2 selects all text typed before it, so trailing text replaces the entire field.
        let mut idx = 0;
        i.events.retain(|e| {
            let keep = idx >= pos || !matches!(e, egui::Event::Text(_));
            idx += 1;
            keep
        });
        return Alt2Events { pressed: true, text_before: false, text_after: true };
    }
    Alt2Events { pressed: true, text_before, text_after }
}

/// Consume `Alt+2` (`Option+2` on macOS) and its own generated text (`™` or a trailing `2`) while
/// preserving all unrelated `Event::Text` events in the same frame.
pub(crate) fn consume_alt_2(i: &mut egui::InputState) -> bool {
    consume_alt_2_pos(i).is_some()
}

/// What the panel lists for search `q`, from every source or, with `only`, from that one alone
/// (the update count still covers every library).
fn build_listing(app: &FigApp, doc: &Document, q: &str, only: Option<&Source>, key: ListingKey) -> Listing {
    let shows = |s: &Source| only.is_none_or(|o| o == s);
    // Another source chosen: this file's assets aren't even walked.
    let (local, local_styles) = if shows(&Source::Local) {
        let (mut visible, mut hidden) = (Vec::new(), Vec::new());
        for id in library::local_components(doc) {
            let Some(n) = doc.node(id) else { continue };
            let Some((folder, mut tile)) = Tile::found(doc, id, &n.name, matches!(n.kind, NodeKind::ComponentSet { .. }), q) else { continue };
            if tile.hidden {
                // Keep the full name now that the heading no longer supplies the path.
                tile.label.clone_from(&tile.name);
                hidden.push(tile);
            } else {
                visible.push((folder, tile));
            }
        }
        let mut local = foldered(&Source::Local, visible);
        if !hidden.is_empty() {
            hidden.sort_by_cached_key(|tile| (tile.label.to_lowercase(), tile.id));
            // Translated when drawn: the cached listing outlives a change of interface language.
            local.push(Folder { path: vec!["Hidden".into()], keys: vec![Id::unique(HIDDEN_FOLDER)], tiles: hidden });
        }
        (local, library::local_styles(doc).filter(|s| matches(&s.name, q)).map(StyleRow::of).collect())
    } else {
        (Vec::new(), Vec::new())
    };
    let mut updates = 0;
    let mut pending = Vec::new();
    let mut libraries = Vec::new();
    for l in library::listed_links(doc) {
        let shown = shows(&Source::Library(l.id.clone()));
        let builtin = is_builtin_link(&l.path);
        let mut sec = Section { id: l.id.clone(), name: l.name.clone(), builtin, doc: None, error: None, tiles: Vec::new(), styles: Vec::new() };
        match app.session.libraries.cached(&l.path) {
            Some(Ok(lib)) if lib.manifest.id == l.id => {
                let count = library::pending(doc, lib).count();
                if count > 0 {
                    updates += count;
                    pending.push((shown_path(&l.path), lib.clone()));
                }
                if !shown {
                    continue;
                }
                let m = &lib.manifest;
                sec.name = m.name.clone();
                sec.tiles = foldered(
                    &Source::Library(l.id.clone()),
                    m.components.iter().filter(|a| a.published).filter_map(|a| Tile::found(&lib.doc, a.id, &a.name, a.set, q)).collect(),
                );
                sec.styles =
                    lib.doc.styles.iter().filter(|s| m.style(&s.id).is_some_and(|x| x.published) && matches(&s.name, q)).map(StyleRow::of).collect();
                sec.doc = Some(lib.doc.clone());
            }
            Some(Ok(lib)) => sec.error = Some(trf("The file now holds another library (\"{name}\")", &[("name", &lib.manifest.name)])),
            Some(Err(e)) => sec.error = Some(e.to_string()),
            None => {}
        }
        // While searching, libraries without a match stay out of the way, unless it is the one chosen.
        if shown && (q.is_empty() || only.is_some() || !sec.tiles.is_empty() || !sec.styles.is_empty()) {
            libraries.push(sec);
        }
    }
    Listing { key, local, local_styles, libraries, updates, pending, releases: Default::default() }
}

/// Re-read enabled library files that changed on disk (throttled), every logic tick whether or not
/// the Assets panel shows, so the style pickers list library styles too. A library this file
/// hasn't tried to read yet (just opened or added) is read at once.
pub(crate) fn refresh_libraries(app: &mut FigApp, ctx: &egui::Context) {
    let Ok(doc) = app.session.doc() else { return };
    if doc.libraries.enabled.is_empty() {
        return;
    }
    let paths: Vec<String> = doc.libraries.enabled.iter().map(|l| l.path.clone()).collect();
    let id = Id::unique("asset_libraries_checked");
    // The paths the last read tried: one that was refused (too large, not on this computer) is
    // never cached, and would otherwise be tried again every frame.
    let tried_id = Id::unique("asset_libraries_tried");
    let now = ctx.input(|i| i.time);
    let last: Option<f64> = ctx.data(|d| d.get_temp(id));
    let tried: Vec<String> = ctx.data(|d| d.get_temp(tried_id)).unwrap_or_default();
    let unread_here = paths.iter().any(|p| !is_server_link(p) && app.session.libraries.cached(p).is_none() && !tried.contains(p));
    if unread_here || last.is_none_or(|l| now - l >= LIBRARY_REFRESH) {
        for p in &paths {
            let _ = app.session.libraries.load(p);
        }
        ctx.data_mut(|d| {
            d.insert_temp(id, now);
            d.insert_temp(tried_id, paths.clone());
        });
        // Team libraries: in the background, at once for one not fetched yet.
        let sid = Id::unique("asset_server_libraries_checked");
        let fetched: Option<f64> = ctx.data(|d| d.get_temp(sid));
        // Only the ones you added or checked: a file can't make the app contact a server (#1097).
        let team: Vec<&String> = paths.iter().filter(|p| is_server_link(p) && app.session.library_allowed(p)).collect();
        let unread = team.iter().any(|p| app.session.libraries.cached(p).is_none());
        if !team.is_empty() && (unread || fetched.is_none_or(|l| now - l >= SERVER_REFRESH)) {
            app.session.refresh_server_libraries();
            ctx.data_mut(|d| d.insert_temp(sid, now));
        }
    }
}

fn publish_form_id(file: u64) -> Id {
    Id::unique(("asset_publish_form", file))
}

/// Drop the publish form's choices for components that moved between Components and Hidden,
/// every logic tick, so one hidden and restored while the form was not drawn starts again from
/// its default instead of reviving the choice made before.
pub(crate) fn forget_moved_publish_choices(app: &FigApp, ctx: &egui::Context) {
    let Ok(ds) = app.session.ds() else { return };
    let form_id = publish_form_id(ds.uid);
    let Some(mut form) = ctx.data(|d| d.get_temp::<PublishForm>(form_id)) else { return };
    let doc = &ds.doc;
    let before = form.picked.len();
    form.picked.retain(|key, _| {
        let (hidden, id) = match key.split_at_checked(1) {
            Some(("c", id)) => (false, id),
            Some(("h", id)) => (true, id),
            _ => return true,
        };
        id.parse().ok().and_then(|id| doc.node(NodeId(id))).is_none_or(|n| library::hidden_name(&n.name) == hidden)
    });
    if form.picked.len() != before {
        ctx.data_mut(|d| d.insert_temp(form_id, form));
    }
}

/// The search field with the design-system map and libraries buttons; returns the lowercase query.
fn search_row(app: &mut FigApp, ui: &mut Ui, w: f32) -> String {
    let t = Tokens::get(ui.ctx());
    let filter_id = Id::unique("asset_filter");
    let mut filter: String = ui.data(|d| d.get_temp(filter_id)).unwrap_or_default();
    let (fr, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    // Mirrored, the field starts at the row's right end and the Libraries button ends it on the left.
    let rtl = rtl(ui);
    let field = flip_rect(rtl, fr, Rect::from_min_max(pos2(fr.min.x + 12.0, fr.min.y + 8.0), pos2(fr.max.x - 72.0, fr.max.y - 4.0)));
    let field_id = Id::unique("asset_filter_field");
    let mut select_after = false;
    if ui.memory(|m| m.has_focus(field_id)) {
        let alt_2 = ui.ctx().input_mut(consume_alt_2_for_search);
        if alt_2.pressed {
            if alt_2.text_before && !alt_2.text_after {
                select_after = true;
            } else if !filter.is_empty() {
                crate::widgets::select_all_next(ui, field_id, &filter);
            }
        }
    }
    if std::mem::take(&mut app.ui.assets_search_focus) {
        if !filter.is_empty() {
            crate::widgets::select_all_next(ui, field_id, &filter);
        }
        ui.memory_mut(|m| m.request_focus(field_id));
    }
    let r = crate::widgets::search_box(ui, field, field_id, &mut filter, tr("Search assets"));
    if r.has_focus() {
        crate::framework::host_alt_2_field(ui.ctx(), field_id, false);
    }
    if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        filter.clear();
        select_after = false;
    }
    if select_after && !filter.is_empty() {
        crate::widgets::select_all_next(ui, field_id, &filter);
    }
    ui.data_mut(|d| d.insert_temp(filter_id, filter.clone()));
    let br = Rect::from_center_size(pos2(flip_x(rtl, fr, fr.max.x - 26.0), field.center().y), vec2(24.0, 24.0));
    let bresp = ui.interact(br, Id::unique("asset_libraries_btn"), Sense::click()).tip(tr("Libraries"));
    if bresp.hovered() {
        ui.painter().rect_filled(br, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), br.shrink(4.0), Icon::Library, t.icon);
    if bresp.clicked() {
        app.ui.libraries = true;
    }
    let mr = br.translate(vec2(if rtl { 28.0 } else { -28.0 }, 0.0));
    if crate::widgets::icon_button_at(ui, Id::unique("asset_map_btn"), mr, Icon::Branch, tr("Design system map")) {
        app.ui.design_map = true;
    }
    filter.trim().to_lowercase()
}

/// The last `k` parts of path or link `p`, joined by `/`.
fn ending(p: &str, k: usize) -> String {
    let parts: Vec<&str> = p.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    parts[parts.len().saturating_sub(k)..].join("/")
}

/// The shortest ending of `p` (its file name, then its folders up to the whole path) that none of
/// `others` ends with.
fn distinct_ending(p: &str, others: &[String]) -> String {
    let n = p.split(['/', '\\']).filter(|s| !s.is_empty()).count();
    (1..n).find(|&k| others.iter().all(|o| ending(o, k) != ending(p, k))).map_or_else(|| p.to_string(), |k| ending(p, k))
}

fn library_label(name: &str, path: &str, twins: &[String]) -> String {
    if twins.is_empty() { name.to_string() } else { trf("{name} ({file})", &[("name", &name), ("file", &distinct_ending(path, twins))]) }
}

/// The library choice under the search field: every source, this file or one listed library;
/// returns the one chosen (None: all). A chosen library that is no longer listed falls back to all.
/// Libraries sharing a name show their file (or team link) too, with as many of its folders as
/// tell it apart.
fn source_row(ui: &mut Ui, doc: &Document, w: f32) -> Option<Source> {
    let id = Id::unique("asset_source_filter");
    let listed: Vec<_> = library::listed_links(doc).collect();
    let links: Vec<(Source, String)> = listed
        .iter()
        .map(|l| {
            let twins: Vec<String> = listed.iter().filter(|o| o.name == l.name && o.id != l.id).map(|o| shown_path(&o.path)).collect();
            (Source::Library(l.id.clone()), library_label(&l.name, &shown_path(&l.path), &twins))
        })
        .collect();
    let mut chosen: Option<Source> = ui.data(|d| d.get_temp(id)).filter(|s: &Source| *s == Source::Local || links.iter().any(|(l, _)| l == s));
    let all = tr("All libraries");
    let options: Vec<(Option<Source>, &str)> =
        [(None, all), (Some(Source::Local), tr("This file"))].into_iter().chain(links.iter().map(|(s, n)| (Some(s.clone()), n.as_str()))).collect();
    let label = options.iter().find(|(s, _)| *s == chosen).map_or(all, |(_, n)| *n).to_string();
    start_row(ui, |ui| {
        let resp = crate::widgets::start_dropdown(ui, &label, (w - PAD * 2.0).max(40.0), Some(Icon::Library));
        crate::a11y::combo(&resp, tr("Library"), &label, crate::a11y::menu_open(&resp));
        crate::right::menu_popup(&resp).show(|ui| {
            for (s, n) in &options {
                if crate::right::menu_check(ui, *s == chosen, n, "") {
                    chosen = s.clone();
                    ui.close();
                }
            }
        });
    });
    ui.data_mut(|d| match &chosen {
        Some(s) => {
            d.insert_temp(id, s.clone());
        }
        None => {
            d.remove::<Source>(id);
        }
    });
    chosen
}

/// Toggle the review for the pending releases shown in this file.
fn updates_banner(ui: &mut Ui, w: f32, count: usize, id: Id) -> bool {
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let t = Tokens::get(ui.ctx());
    let (row, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
    let r = Rect::from_min_max(pos2(row.min.x + 12.0, row.min.y + 4.0), pos2(row.max.x - 12.0, row.max.y - 4.0));
    ui.painter().rect_filled(r, CornerRadius::same(6), t.selected_row);
    let what = trn("{n} components and styles have newer versions", count, &[]);
    ui.interact(r, Id::unique("asset_updates"), Sense::hover()).on_hover_text(what);
    let rtl = rtl(ui);
    ui.painter().text(pos2(flip_x(rtl, r, r.min.x + 10.0), r.center().y), start_align(rtl), tr("Library updates available"), semibold(11.0), t.text);
    // The review button at the banner's end: its left end when mirrored.
    let end = flip_rect(rtl, r, Rect::from_min_max(pos2(r.max.x - 70.0, r.min.y + 6.0), pos2(r.max.x - 6.0, r.max.y)));
    let mut builder = egui::UiBuilder::new().max_rect(end);
    if rtl {
        builder = builder.layout(egui::Layout::right_to_left(egui::Align::Min));
    }
    let mut child = ui.new_child(builder);
    if crate::widgets::button(&mut child, if open { tr("Close") } else { tr("Review") }, true, true).clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    open
}

fn review_id(uid: u64) -> Id {
    Id::unique("asset_update_review").with(uid)
}

pub(crate) fn open_update_review(app: &mut FigApp) {
    if let (Ok(ds), Some(ctx)) = (app.session.ds(), &app.ui_context) {
        ctx.data_mut(|d| d.insert_temp(review_id(ds.uid), true));
        app.ui.left_tab = crate::LeftTab::Assets;
        app.ui.open_left_panel();
        app.ui.libraries = false;
        app.ui.design_map = false;
    }
}

fn update_review(app: &mut FigApp, ui: &mut Ui, listing: &Listing, id: Id, releases: &BTreeMap<String, String>) {
    let Ok(doc) = app.session.doc() else { return };
    for (path, lib) in &listing.pending {
        let m = &lib.manifest;
        ui.group(|ui| {
            let twins: Vec<_> = library::listed_links(doc)
                .filter(|l| {
                    let cached = app.session.libraries.cached(&l.path).and_then(Result::ok).filter(|lib| lib.manifest.id == l.id);
                    let name = cached.map_or(&l.name, |lib| &lib.manifest.name);
                    l.id != m.id && *name == m.name
                })
                .map(|l| shown_path(&l.path))
                .collect();
            let name = library_label(&m.name, path, &twins);
            ui.caption(egui::RichText::new(trf("{name} v{version}", &[("name", &name), ("version", &m.version)])).strong());
            if !m.description.is_empty() {
                ui.add(crate::controls::Caption::new(m.description.as_str()).wrap());
            }
        });
    }
    // A refresh between pointer down and release requires a click on the new review.
    if ui.push_id(releases, |ui| crate::widgets::button(ui, tr("Update"), true, true)).inner.clicked()
        && !crate::menus::dev_mode_refuses(app, "library.acceptUpdates")
        && let Some(v) = app.run("library.acceptUpdates", json!({"ids": releases}))
    {
        let (c, s) = (v["components"].as_u64().unwrap_or(0), v["styles"].as_u64().unwrap_or(0));
        let (c, s) = (trn("{n} components", c as usize, &[]), trn("{n} styles", s as usize, &[]));
        ui.data_mut(|d| d.remove::<bool>(id));
        app.toast(trf("Updated {components} and {styles}", &[("components", &c), ("styles", &s)]));
    }
}

/// A section title row.
pub(super) fn title(ui: &mut Ui, w: f32, text: &str) {
    let t = Tokens::get(ui.ctx());
    let (hr, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let rtl = rtl(ui);
    ui.painter().text(pos2(flip_x(rtl, hr, hr.min.x + PAD), hr.center().y), start_align(rtl), text, semibold(11.0), t.text);
}

/// A row of controls `PAD` in from the panel's start edge, running from it (from right to left
/// when mirrored), as `ui.horizontal` lays them out from the left.
fn start_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let body = |ui: &mut Ui| {
        ui.add_space(PAD);
        add(ui)
    };
    if rtl(ui) {
        let size = vec2(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), body).inner
    } else {
        ui.horizontal(body).inner
    }
}

/// A library's (or, with the `depth` of a folder, that folder's) title row with its open/closed
/// chevron; returns whether it was clicked.
fn fold_title(ui: &mut Ui, w: f32, name: &str, open: bool, depth: Option<usize>) -> bool {
    let t = Tokens::get(ui.ctx());
    let folder = depth.is_some();
    let (hr, resp) = ui.allocate_exact_size(vec2(w, if folder { 26.0 } else { 32.0 }), Sense::click());
    // At the row's start (its right end when mirrored, with a closed chevron pointing left),
    // a subfolder in from the folder holding it.
    let rtl = rtl(ui);
    // Leave at least half the padded row for the disclosure control and the name.
    let indent = (depth.unwrap_or(0) as f32 * FOLDER_INDENT).min((w - 2.0 * PAD).max(0.0) / 2.0);
    let chevron = Rect::from_center_size(pos2(hr.min.x + PAD + indent + 5.0, hr.center().y), vec2(12.0, 12.0));
    let name_x = chevron.max.x + 6.0;
    let chevron = flip_rect(rtl, hr, chevron);
    icons::paint(ui.painter(), chevron, crate::widgets::disclosure_icon(open, rtl), t.icon_secondary);
    let (font, col) = if folder { (regular(11.0), t.text_secondary) } else { (semibold(11.0), t.text) };
    let at = pos2(flip_x(rtl, hr, name_x), hr.center().y);
    crate::bidi::paint_name_from(ui.painter(), at, rtl, name, font, col, hr.max.x - name_x - PAD);
    let tip = match (folder, open) {
        (false, true) => tr("Library: click to collapse"),
        (false, false) => tr("Library: click to expand"),
        (true, true) => tr("Folder: click to collapse"),
        (true, false) => tr("Folder: click to expand"),
    };
    crate::a11y::disclosure(&resp, name, open);
    resp.on_hover_text(tip).clicked()
}

/// Folders of tiles under their headings; a folded folder shows only its heading (all open while
/// searching).
fn folders(
    ui: &mut Ui,
    w: f32,
    src: &Source,
    list: &[Folder],
    searching: bool,
    collapsed: &HashSet<Id>,
    thumbs: &Thumbs,
    wanted: &mut Vec<(Source, NodeId)>,
    act: &mut Option<Act>,
) {
    let hidden = Id::unique(HIDDEN_FOLDER);
    for row in tree_rows(list, |k| searching || !collapsed.contains(&k)) {
        match row {
            Row::Heading { key, name, depth, open } => {
                let name = if key == hidden { tr("Hidden") } else { name };
                if fold_title(ui, w, name, open, Some(depth)) {
                    *act = Some(Act::Toggle(key));
                }
            }
            Row::Tiles(list) => tiles(ui, w, src, list, thumbs, wanted, act),
        }
    }
}

/// Secondary text, wrapped to the panel.
pub(super) fn hint(ui: &mut Ui, text: &str) {
    let _ = hint_resp(ui, text);
}

fn hint_resp(ui: &mut Ui, text: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    let galley = ui.painter().layout(text.to_string(), regular(11.0), t.text_secondary, (w - PAD * 2.0).max(40.0));
    let (r, resp) = ui.allocate_exact_size(vec2(w, galley.size().y + 12.0), Sense::hover());
    crate::a11y::label(&resp, text);
    // Mirrored, the text ends `PAD` in from the right edge, where its lines start.
    let x = if rtl(ui) { r.max.x - PAD - galley.size().x } else { r.min.x + PAD };
    ui.painter().galley(pos2(x, r.min.y + 2.0), galley, t.text_secondary);
    resp
}

/// Two-column thumbnail tiles; only the rows in view are laid out. The tiles in (and next to) the
/// view go to `wanted` for their thumbnails.
fn tiles(ui: &mut Ui, w: f32, src: &Source, list: &[Tile], thumbs: &Thumbs, wanted: &mut Vec<(Source, NodeId)>, act: &mut Option<Act>) {
    let t = Tokens::get(ui.ctx());
    // Mirrored, a row's first tile is on the right.
    let rtl = rtl(ui);
    let tile = ((w - PAD * 2.0 - TILE_GAP) / 2.0).max(40.0);
    let row_h = tile + TILE_LABEL + TILE_GAP;
    let rows = list.len().div_ceil(2);
    let (all, _) = ui.allocate_exact_size(vec2(w, rows as f32 * row_h), Sense::hover());
    let clip = ui.clip_rect();
    let first = (((clip.min.y - all.min.y) / row_h).floor().max(0.0) as usize).min(rows);
    let last = (((clip.max.y - all.min.y) / row_h).ceil().max(0.0) as usize).min(rows);
    // Thumbnails for one row more on each side, so scrolling finds them ready.
    let near = first.saturating_sub(1)..(last + 1).min(rows);
    wanted.extend(list.iter().skip(near.start * 2).take((near.end - near.start) * 2).map(|i| (src.clone(), i.id)));
    for row in first..last {
        let y = all.min.y + row as f32 * row_h;
        for (k, item) in list.iter().skip(row * 2).take(2).enumerate() {
            let r = flip_rect(rtl, all, Rect::from_min_size(pos2(all.min.x + PAD + k as f32 * (tile + TILE_GAP), y), vec2(tile, tile)));
            let x = r.min.x;
            let resp = ui.interact(
                r.union(Rect::from_min_size(r.left_bottom(), vec2(tile, TILE_LABEL))),
                Id::unique(("asset", src, item.id.0)),
                Sense::click_and_drag(),
            );
            ui.painter().rect_filled(r, CornerRadius::same(6), t.field);
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, COMPONENT), egui::StrokeKind::Inside);
            }
            match thumbs.map.get(&(src.clone(), item.id)).and_then(Option::as_ref) {
                Some(tex) => {
                    let size = tex.size_vec2();
                    // Fit the tile, never past 1:1 physical pixels (small components stay crisp).
                    let inner = r.shrink(14.0);
                    let fit = (inner.width() / size.x).min(inner.height() / size.y).min(1.0 / ui.ctx().pixels_per_point());
                    let img = Rect::from_center_size(r.center(), size * fit);
                    ui.painter().image(tex.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => icons::paint(
                    ui.painter(),
                    Rect::from_center_size(r.center(), vec2(20.0, 20.0)),
                    if item.set { Icon::ComponentSet } else { Icon::Component },
                    COMPONENT,
                ),
            }
            let label = Rect::from_min_size(pos2(x, r.max.y + 2.0), vec2(tile, TILE_LABEL - 4.0));
            let name_at = pos2(if rtl { r.max.x } else { x }, label.center().y);
            crate::bidi::paint_name_from(ui.painter(), name_at, rtl, &item.label, regular(11.0), t.text, tile);
            let local = *src == Source::Local;
            if local || !item.docs_url.is_empty() {
                crate::right::context_popup(&resp).show(|ui| {
                    if local && crate::right::menu_check(ui, item.hidden, tr("Hide when publishing"), "") {
                        *act = Some(Act::Hide(item.id, !item.hidden));
                        ui.close();
                    }
                    // Lined up with Hide when publishing when that shows.
                    let view = |ui: &mut Ui| {
                        let label = tr("View documentation");
                        if local { crate::right::menu_item_beside_checks(ui, label, "") } else { crate::right::menu_item(ui, label, "") }
                    };
                    if !item.docs_url.is_empty() && view(ui) {
                        *act = Some(Act::OpenDocs(item.docs_url.clone()));
                        ui.close();
                    }
                });
            }
            // The name heads the tooltip, with the description under it.
            let heading = if item.description.is_empty() { item.name.clone() } else { format!("{}\n{}", item.name, item.description) };
            if item.label == item.name {
                crate::a11y::named_button(&resp, &item.label);
            } else {
                crate::a11y::named_button(&resp, &format!("{} ({})", item.label, item.name));
            }
            let tip = if item.set {
                tr_noop("{name}\nDrag onto the canvas, or click to preview variants.\nHold Alt (Option) while dropping onto an instance to swap it.")
            } else {
                tr_noop(
                    "{name}\nDrag onto the canvas, or click to place in the middle of the view.\nHold Alt (Option) while dropping onto an instance to swap it.",
                )
            };
            let resp = resp.on_hover_text(trf(tip, &[("name", &heading)]));
            if resp.drag_started() {
                *act = Some(Act::Drag(AssetDrag { src: src.clone(), component: item.id, set: item.set }));
            }
            if resp.clicked() {
                *act = Some(if item.set { Act::Preview(src.clone(), item.id) } else { Act::Place(src.clone(), item.id) });
            }
        }
    }
}

/// Style rows (a swatch for paint styles); a click applies the style to the selection.
fn style_rows(ui: &mut Ui, w: f32, src: &Source, list: &[StyleRow], act: &mut Option<Act>) {
    let t = Tokens::get(ui.ctx());
    let rtl = rtl(ui);
    for s in list {
        let (r, resp) = ui.allocate_exact_size(vec2(w, 28.0), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(8.0, 1.0)), CornerRadius::same(5), t.hover);
        }
        let icon_rect = Rect::from_center_size(pos2(flip_x(rtl, r, r.min.x + 22.0), r.center().y), vec2(14.0, 14.0));
        let icon = match &s.kind {
            StyleKind::Paint { paints } => {
                if let Some(p) = paints.first() {
                    crate::widgets::paint_swatch(ui.painter(), icon_rect, p);
                }
                None
            }
            StyleKind::Text { .. } => Some(Icon::Text),
            StyleKind::Effect { .. } => Some(Icon::Effects),
            StyleKind::Grid { .. } => Some(Icon::Grid),
            StyleKind::Animation { .. } => Some(Icon::Play),
        };
        if let Some(i) = icon {
            icons::paint(ui.painter(), icon_rect, i, t.icon_secondary);
        }
        let at = pos2(flip_x(rtl, r, r.min.x + 40.0), r.center().y);
        crate::bidi::paint_name_from(ui.painter(), at, rtl, &s.name, regular(11.0), t.text, w - 40.0 - PAD);
        if resp.on_hover_text(trf("{name}\nClick to apply to the selection", &[("name", &s.name)])).clicked() {
            *act = Some(Act::Style(src.clone(), s.id.clone()));
        }
    }
}

/// Drop the thumbnails whose components changed since they were rendered: this file's are
/// re-checked at most every [`THUMB_REFRESH`] seconds while it changes, a library's all go when its
/// file is read again.
fn invalidate_thumbs(ui: &Ui, thumbs: &mut Thumbs, current: &[(Source, Arc<Document>)]) {
    let now = ui.input(|i| i.time);
    for (src, doc) in current {
        let Some(old) = thumbs.docs.get(src).cloned() else {
            thumbs.docs.insert(src.clone(), doc.clone());
            continue;
        };
        if Arc::ptr_eq(&old, doc) {
            continue;
        }
        match src {
            Source::Local if now - thumbs.checked_at < THUMB_REFRESH => {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(THUMB_REFRESH));
                continue;
            }
            Source::Local => {
                thumbs.checked_at = now;
                thumbs.map.retain(|(s, id), _| *s != Source::Local || same_layers(&old, doc, *id));
            }
            Source::Library(_) => thumbs.map.retain(|(s, _), _| s != src),
        }
        thumbs.docs.insert(src.clone(), doc.clone());
    }
}

/// Render the missing thumbnails of `wanted` (a few per frame; the rest follow), and keep the
/// cache bounded, dropping thumbnails out of view first.
fn render_thumbs(ui: &Ui, w: f32, thumbs: &mut Thumbs, wanted: &[(Source, NodeId)]) {
    let px = ((w - PAD * 2.0 - TILE_GAP) / 2.0).max(32.0) * ui.ctx().pixels_per_point();
    let mut rendered = 0;
    for key in wanted {
        if thumbs.map.contains_key(key) {
            continue;
        }
        if rendered >= THUMBS_PER_FRAME {
            ui.ctx().request_repaint();
            break;
        }
        let Some(doc) = thumbs.docs.get(&key.0).cloned() else { continue };
        // A component set shows its default (top-left) variant.
        let shown = match doc.node(key.1).map(|n| &n.kind) {
            Some(NodeKind::ComponentSet { .. }) => figcraft_engine::components::default_variant(&doc, key.1).unwrap_or(key.1),
            _ => key.1,
        };
        thumbs.map.insert(key.clone(), thumbnail(ui.ctx(), &doc, shown, px));
        rendered += 1;
    }
    if thumbs.map.len() > MAX_THUMBS {
        let keep: HashSet<&(Source, NodeId)> = wanted.iter().collect();
        let extra: Vec<(Source, NodeId)> = thumbs.map.keys().filter(|k| !keep.contains(k)).take(thumbs.map.len() - MAX_THUMBS).cloned().collect();
        for k in extra {
            thumbs.map.remove(&k);
        }
    }
}

/// Keep the choice and its image together, only for the snapshot the user inspected.
#[derive(Clone)]
struct Preview {
    /// The tile that opened it, which takes the focus back.
    tile: (Source, NodeId),
    /// Where `set` lives, and so what places the variant.
    src: Source,
    doc: Arc<Document>,
    set: NodeId,
    variant: NodeId,
    image: Option<egui::TextureHandle>,
    /// File revision, page and canvas centre used to place the preview instance.
    destination: (u64, u64, NodeId, f64, f64),
}

/// The file's own copy of library set `set`: `library.place` keeps placing from it until the
/// library's update is accepted, so the preview shows and places that copy.
fn imported_set(doc: &Document, src: &Source, set: NodeId) -> Option<NodeId> {
    let Source::Library(lib) = src else { return None };
    doc.libraries
        .components
        .iter()
        .filter(|r| r.library == *lib && doc.contains(r.root))
        .find_map(|r| r.ids.get(&set).copied().filter(|l| doc.contains(*l)))
}

/// Place a disposable instance at the actual insertion point so its layout and bindings settle
/// under the same parent as the eventual instance. Only the scratch session records the edit.
fn preview_instance(session: &figcraft_engine::Session, src: &Source, variant: NodeId) -> Option<(Arc<Document>, NodeId)> {
    let ds = session.ds().ok()?;
    let mut scratch = figcraft_engine::Session::new();
    let destination = scratch.ds_mut().ok()?;
    destination.doc = ds.doc.clone();
    destination.page = ds.page;
    let (x, y) = (ds.view.cx, ds.view.cy);
    let placed = match src {
        Source::Local => scratch.execute("instance.place", &json!({"component": variant, "x": x, "y": y})).ok()?,
        Source::Library(id) => {
            let link = library::find_link(&ds.doc, id)?;
            let lib = session.libraries.cached(&link.path)?.ok()?;
            let placed = figcraft_engine::cmd::library::place_from(&mut scratch, lib, variant, x, y).ok()?;
            figcraft_engine::normalize(scratch.doc_mut().ok()?, &ds.doc);
            placed
        }
    };
    Some((scratch.ds().ok()?.doc.clone(), figcraft_engine::params::id_of(&placed["id"])?))
}

/// The preview owns editor shortcuts through the frame that closes it.
pub(crate) fn previewing(ctx: &egui::Context) -> bool {
    let now = ctx.cumulative_frame_nr();
    ctx.data(|d| d.get_temp::<u64>(Id::unique("asset_preview_frame")) == Some(now))
}

/// Show the variant preview; on Insert, `act` places the chosen variant and the snapshot it was
/// chosen from is returned.
fn preview(
    ui: &Ui,
    session: &figcraft_engine::Session,
    sources: &[(Source, Arc<Document>)],
    listing: &Listing,
    act: &mut Option<Act>,
) -> Option<Arc<Document>> {
    let id = Id::unique("asset_preview");
    let opening = matches!(act, Some(Act::Preview(..)));
    let ds = session.ds().ok()?;
    let destination = (ds.uid, ds.revision, ds.page, ds.view.cx, ds.view.cy);
    let mut p = if let Some(Act::Preview(src, set)) = act {
        let tile = (src.clone(), *set);
        let (_, file) = sources.first()?;
        let (src, set) = match imported_set(file, src, *set) {
            Some(local) => (Source::Local, local),
            None => (src.clone(), *set),
        };
        let (_, doc) = sources.iter().find(|(s, _)| *s == src)?;
        let variant = figcraft_engine::components::default_variant(doc, set)?;
        Preview { tile, src, doc: doc.clone(), set, variant, image: None, destination }
    } else {
        ui.data(|d| d.get_temp::<Preview>(id))?
    };
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data_mut(|d| d.insert_temp(Id::unique("asset_preview_frame"), frame));
    if !opening {
        // An imported copy supplies the image, but its library must still offer the opening tile.
        let offered = match &p.tile.0 {
            Source::Library(lib) if p.src == Source::Local => listing
                .libraries
                .iter()
                .find(|l| l.id == *lib)
                .is_some_and(|l| l.tiles.iter().flat_map(|folder| &folder.tiles).any(|t| t.id == p.tile.1 && t.set)),
            _ => true,
        };
        match sources.iter().find(|(s, _)| *s == p.src).filter(|_| ds.uid == p.destination.0 && offered) {
            Some((_, now)) if Arc::ptr_eq(now, &p.doc) => {}
            // A file saved moments ago is read again on a refresh: the same content, kept on.
            Some((_, now)) if **now == *p.doc => p.doc = now.clone(),
            _ => {
                ui.data_mut(|d| d.remove::<Preview>(id));
                ui.memory_mut(|m| m.request_focus(Id::unique(("asset", &p.tile.0, p.tile.1.0))));
                if act.is_none() {
                    *act = Some(Act::Changed);
                }
                return None;
            }
        }
    }
    let doc = &p.doc;
    let set = doc.node(p.set)?;
    let response = egui::Modal::new(id).show(ui.ctx(), |ui| {
        let screen = ui.ctx().content_rect();
        ui.set_width((screen.width() - 32.0).clamp(0.0, 320.0));
        ui.add(crate::controls::Caption::new(egui::RichText::new(&set.name).strong()).truncate());
        let (rect, image) = ui.allocate_exact_size(vec2(ui.available_width(), (screen.height() * 0.3).min(200.0)), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same(6), Tokens::get(ui.ctx()).field);
        let previous = p.variant;
        egui::ScrollArea::vertical().max_height((screen.height() * 0.3).min(180.0)).show(ui, |ui| {
            for node in set.children.iter().filter_map(|id| doc.node(*id)).filter(|n| matches!(n.kind, NodeKind::Component { .. })) {
                let choice = ui.choose(&mut p.variant, node.id, &node.name);
                if opening && node.id == previous {
                    choice.request_focus();
                    choice.scroll_to_me(None);
                }
            }
        });
        if opening || previous != p.variant || p.destination != destination {
            p.destination = destination;
            p.image = preview_instance(session, &p.src, p.variant)
                .and_then(|(doc, instance)| thumbnail(ui.ctx(), &doc, instance, rect.height() * ui.ctx().pixels_per_point()));
        }
        if let Some(tex) = &p.image {
            let size = tex.size_vec2();
            let fit = (rect.width() / size.x).min(rect.height() / size.y);
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(rect.center(), size * fit),
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            if let Some(node) = doc.node(p.variant) {
                crate::a11y::image(&image, &node.name);
            }
        } else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr("Preview unavailable"), regular(11.0), Tokens::get(ui.ctx()).text);
        }
        ui.horizontal_wrapped(|ui| {
            let cancel = crate::widgets::button(ui, tr("Cancel"), false, true);
            let insert = crate::widgets::button(ui, tr("Insert instance"), true, true);
            (cancel.clicked(), insert.clicked())
        })
        .inner
    });
    let (cancel, insert) = response.inner;
    if cancel || insert || response.should_close() {
        ui.data_mut(|d| d.remove::<Preview>(id));
        if insert {
            // The keyboard goes on to the canvas (`show`), where Undo takes the insertion back.
            ui.memory_mut(|m| {
                if let Some(f) = m.focused() {
                    m.surrender_focus(f);
                }
            });
            *act = Some(Act::Place(p.src, p.variant));
            return Some(p.doc);
        }
        ui.memory_mut(|m| m.request_focus(Id::unique(("asset", &p.tile.0, p.tile.1.0))));
    } else {
        ui.data_mut(|d| d.insert_temp(id, p));
    }
    None
}

/// Draw the Assets panel: repaint every `LIBRARY_REFRESH` while the file has libraries (so a
/// library changed on disk shows; the app's tick reads it), switch to the libraries view when
/// asked, otherwise cache a listing keyed by tab, revision, query and library state, render local and
/// enabled-library assets with reused thumbnails, and dispatch place, style, hide, toggle
/// and drag actions.
pub fn show(app: &mut FigApp, ui: &mut Ui) {
    if app.session.doc().is_ok_and(|d| !d.libraries.enabled.is_empty()) {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(LIBRARY_REFRESH));
    }
    if app.ui.libraries {
        libraries_view(app, ui);
        return;
    }
    if app.ui.design_map {
        super::design_map::show(app, ui);
        return;
    }
    let w = ui.available_width();
    let Ok(ds) = app.session.ds() else { return };
    let doc = ds.doc.clone();
    let (uid, revision) = (ds.uid, ds.revision);
    let q = search_row(app, ui, w);
    let only = source_row(ui, &doc, w);
    let local = only.as_ref().is_none_or(|s| *s == Source::Local);
    // Two open files can share a revision, a search and libraries: the tab's uid tells them apart.
    let key = (uid, revision, q.clone(), only.clone(), libraries_key(app, &doc));
    let listing_id = Id::unique("asset_listing");
    let listing = match ui.data(|d| d.get_temp::<Arc<Listing>>(listing_id)) {
        Some(l) if l.key == key => l,
        _ => {
            let l = Arc::new(build_listing(app, &doc, &q, only.as_ref(), key));
            ui.data_mut(|d| d.insert_temp(listing_id, l.clone()));
            l
        }
    };
    let review_id = review_id(uid);
    if listing.updates > 0 && updates_banner(ui, w, listing.updates, review_id) {
        let releases = listing.releases.get_or_init(|| {
            listing
                .pending
                .iter()
                .map(|(_, lib)| library::release_token(lib).map(|r| (lib.manifest.id.clone(), r)).map_err(|e| e.to_string()))
                .collect()
        });
        match releases {
            Ok(releases) => {
                egui::ScrollArea::vertical().id_salt(review_id.with(releases)).show(ui, |ui| update_review(app, ui, &listing, review_id, releases));
            }
            Err(e) => {
                ui.caption(e);
            }
        }
        return;
    }
    let mut thumbs: Thumbs = ui.data(|d| d.get_temp(Id::unique("asset_thumbs"))).unwrap_or_default();
    if thumbs.local_uid != uid {
        // Another file came to the front: its components may reuse the last one's node ids.
        thumbs.local_uid = uid;
        thumbs.map.retain(|(s, _), _| *s != Source::Local);
        thumbs.docs.remove(&Source::Local);
    }
    let mut sources: Vec<(Source, Arc<Document>)> = vec![(Source::Local, doc.clone())];
    sources.extend(listing.libraries.iter().filter_map(|l| l.doc.clone().map(|d| (Source::Library(l.id.clone()), d))));
    invalidate_thumbs(ui, &mut thumbs, &sources);
    let mut wanted = Vec::new();
    let collapsed_id = Id::unique("asset_collapsed_libraries");
    let collapsed: HashSet<Id> = ui.data(|d| d.get_temp(collapsed_id)).unwrap_or_default();
    let mut act = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if local {
            title(ui, w, tr("Local components"));
            if listing.local.is_empty() {
                if q.is_empty() {
                    let keys = crate::toolbar::pretty_shortcut(crate::shortcuts::shortcut("component.create").unwrap_or(""));
                    hint(ui, &trf("No components yet. Select layers and press {keys}.", &[("keys", &keys)]));
                } else {
                    hint(ui, tr("No matching components"));
                }
            }
            folders(ui, w, &Source::Local, &listing.local, !q.is_empty(), &collapsed, &thumbs, &mut wanted, &mut act);
            crate::widgets::separator(ui);
            ui.add_space(4.0);
            title(ui, w, tr("Local styles"));
            if listing.local_styles.is_empty() {
                hint(ui, if q.is_empty() { tr("No styles yet.") } else { tr("No matching styles") });
            }
            style_rows(ui, w, &Source::Local, &listing.local_styles, &mut act);
        }
        let mut builtin_titled = false;
        for (i, sec) in listing.libraries.iter().enumerate() {
            if local || i > 0 {
                crate::widgets::separator(ui);
            }
            ui.add_space(4.0);
            if sec.builtin && !builtin_titled {
                builtin_titled = true;
                title(ui, w, tr("Built-in libraries"));
            }
            let src = Source::Library(sec.id.clone());
            let key = Id::unique(&src);
            let open = !q.is_empty() || !collapsed.contains(&key);
            if fold_title(ui, w, &sec.name, open, None) {
                act = Some(Act::Toggle(key));
            }
            if !open {
                continue;
            }
            if let Some(e) = &sec.error {
                hint(ui, &trf("Can't read this library: {e}", &[("e", e)]));
                continue;
            }
            if sec.doc.is_none() {
                hint(ui, tr("Reading the library…"));
                continue;
            }
            if !q.is_empty() && sec.tiles.is_empty() && sec.styles.is_empty() {
                hint(ui, tr("No matching assets"));
            }
            folders(ui, w, &src, &sec.tiles, !q.is_empty(), &collapsed, &thumbs, &mut wanted, &mut act);
            style_rows(ui, w, &src, &sec.styles, &mut act);
        }
    });
    render_thumbs(ui, w, &mut thumbs, &wanted);
    let drag = ui.data(|d| d.get_temp::<AssetDrag>(drag_id()));
    let tex = drag.as_ref().and_then(|d| thumbs.map.get(&(d.src.clone(), d.component)).cloned().flatten());
    ui.data_mut(|d| d.insert_temp(Id::unique("asset_thumbs"), thumbs));
    let shown = preview(ui, &app.session, &sources, &listing, &mut act);
    match act {
        Some(Act::Drag(d)) => ui.data_mut(|m| {
            m.insert_temp(drag_id(), d);
        }),
        Some(Act::Place(src, id)) => {
            let (cx, cy) = app.session.ds().map(|d| (d.view.cx, d.view.cy)).unwrap_or((0.0, 0.0));
            // From the preview, a library places only the content it showed.
            let snapshot = shown.as_ref().filter(|_| matches!(src, Source::Library(_))).map(|d| figcraft_engine::cmd::library::snapshot_tag(d));
            place(app, &src, id, cx, cy, snapshot);
            if shown.is_some() {
                app.ui.nav.go(crate::a11y::Region::Canvas);
            }
        }
        Some(Act::Style(src, style)) => apply_style(app, &src, &style),
        Some(Act::Hide(id, on)) => {
            if !crate::menus::dev_mode_refuses(app, "component.hideWhenPublishing") {
                app.run("component.hideWhenPublishing", json!({"ids": [id], "on": on}));
            }
        }
        Some(Act::OpenDocs(url)) => crate::component_panel::open_docs(app, &url),
        Some(Act::Toggle(id)) => {
            let mut c = collapsed;
            if !c.remove(&id) {
                c.insert(id);
            }
            ui.data_mut(|d| d.insert_temp(collapsed_id, c));
        }
        Some(Act::Changed) => app.toast(tr("The components changed while the preview was open. Open it again to see them.")),
        Some(Act::Preview(..)) | None => {}
    }
    let libs: HashMap<String, Arc<Document>> = listing.libraries.iter().filter_map(|l| l.doc.clone().map(|d| (l.id.clone(), d))).collect();
    drag_feedback(app, ui, &doc, &libs, tex);
}

/// Place component `id` of `src` centred on page point (`x`, `y`); from a library, only from the
/// content `snapshot` tags when one is given.
fn place(app: &mut FigApp, src: &Source, id: NodeId, x: f64, y: f64, snapshot: Option<String>) {
    let (cmd, mut params) = match src {
        Source::Local => ("instance.place", json!({"component": id, "x": x, "y": y})),
        Source::Library(lib) => ("library.place", json!({"library": lib, "component": id, "x": x, "y": y})),
    };
    if let Some(t) = snapshot {
        params["snapshot"] = json!(t);
    }
    if !crate::menus::dev_mode_refuses(app, cmd) {
        app.run(cmd, params);
    }
}

fn apply_style(app: &mut FigApp, src: &Source, style: &str) {
    let (cmd, params) = match src {
        Source::Local => ("style.apply", json!({"style": style})),
        Source::Library(lib) => ("library.applyStyle", json!({"library": lib, "style": style})),
    };
    if crate::menus::dev_mode_refuses(app, cmd) {
        return;
    }
    if app.session.selection().is_empty() {
        app.toast(tr("Select layers to apply the style to"));
        return;
    }
    app.run(cmd, params);
}

/// Swap the instance at page point (`x`, `y`) to component `id` of `src`.
/// `nested`: the innermost instance there, not an enclosing one of the same component set.
fn swap_at(app: &mut FigApp, src: &Source, id: NodeId, x: f64, y: f64, nested: bool) {
    let (cmd, params) = match src {
        Source::Local => ("instance.swapAt", json!({"component": id, "x": x, "y": y, "nested": nested})),
        Source::Library(lib) => ("library.swapAt", json!({"library": lib, "component": id, "x": x, "y": y, "nested": nested})),
    };
    if !crate::menus::dev_mode_refuses(app, cmd) {
        app.run(cmd, params);
    }
}

/// The component set (by name) a dragged asset belongs to, in the document it comes from: the
/// instances an Alt-drop prefers to swap. A set's tile is its own family.
fn drag_family(doc: &Document, libs: &HashMap<String, Arc<Document>>, drag: &AssetDrag) -> Option<String> {
    let d = match &drag.src {
        Source::Local => doc,
        Source::Library(lib) => libs.get(lib)?.as_ref(),
    };
    let n = d.node(drag.component)?;
    if matches!(n.kind, NodeKind::ComponentSet { .. }) {
        return Some(n.name.clone());
    }
    figcraft_engine::drop::swap_family(d, drag.component)
}

/// While a component is dragged: a ghost at the pointer and, over the canvas, the frame or auto
/// layout slot it would drop into, or with Alt held the instance it would swap (with Ctrl / Command
/// too, the innermost one). Releasing over the canvas places the instance (or swaps that one).
fn drag_feedback(app: &mut FigApp, ui: &mut Ui, doc: &Document, libs: &HashMap<String, Arc<Document>>, tex: Option<egui::TextureHandle>) {
    let Some(drag) = ui.data(|d| d.get_temp::<AssetDrag>(drag_id())) else { return };
    let (pointer, released, mods) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.any_released(), i.modifiers));
    let nested = mods.alt && mods.command;
    let over_canvas = pointer.filter(|p| app.canvas.rect.contains(*p));
    let page = app.session.ds().map(|d| d.page).ok();
    let at = over_canvas.zip(page).map(|(p, page)| (app.to_page(p), page));
    // With Alt: the instance under the pointer (never one inside the dragged component itself).
    let swap = at.filter(|_| mods.alt).and_then(|(pt, page)| {
        let own = match drag.src {
            Source::Local if drag.set => Some(figcraft_engine::components::default_variant(doc, drag.component)?),
            Source::Local => Some(drag.component),
            Source::Library(_) => None,
        };
        let family = drag_family(doc, libs, &drag).filter(|_| !nested);
        figcraft_engine::drop::swap_target(doc, page, pt, family.as_deref(), own)
    });
    let slot = at.filter(|_| swap.is_none()).map(|(pt, page)| (pt, figcraft_engine::drop::slot(doc, page, pt)));
    let ov = &mut app.session.tool.overlay;
    ov.swap_target = swap;
    ov.drop_target = slot.as_ref().and_then(|(_, s)| (Some(s.parent) != page).then_some(s.parent));
    ov.insert_line = slot.as_ref().and_then(|(_, s)| s.line);
    if let Some(p) = pointer {
        ghost(ui, p, drag.set, tex);
    }
    if released {
        ui.data_mut(|d| d.remove::<AssetDrag>(drag_id()));
        let ov = &mut app.session.tool.overlay;
        ov.drop_target = None;
        ov.insert_line = None;
        ov.swap_target = None;
        match (swap, at, slot) {
            (Some(_), Some((pt, _)), _) => swap_at(app, &drag.src, drag.component, pt.x, pt.y, nested),
            (None, _, Some((pt, _))) => place(app, &drag.src, drag.component, pt.x, pt.y, None),
            _ => {}
        }
    }
    ui.ctx().request_repaint();
}

/// Draw the 64×64 component ghost on the tooltip layer, using the thumbnail when available
/// and the component or component-set icon otherwise.
fn ghost(ui: &Ui, p: Pos2, set: bool, tex: Option<egui::TextureHandle>) {
    let t = Tokens::get(ui.ctx());
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("asset_ghost")));
    let r = Rect::from_center_size(p, vec2(64.0, 64.0));
    painter.rect_filled(r, CornerRadius::same(6), t.panel.gamma_multiply(0.9));
    painter.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, COMPONENT), egui::StrokeKind::Inside);
    match tex {
        Some(tex) => {
            let size = tex.size_vec2();
            let fit = (56.0 / size.x).min(56.0 / size.y);
            painter.image(
                tex.id(),
                Rect::from_center_size(r.center(), size * fit),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE.gamma_multiply(0.85),
            );
        }
        None => icons::paint(
            &painter,
            Rect::from_center_size(r.center(), vec2(20.0, 20.0)),
            if set { Icon::ComponentSet } else { Icon::Component },
            COMPONENT,
        ),
    }
}

/// Publish choices the user changed (`c<id>` / `h<id>` for a visible or hidden component,
/// `s<id>`, `v<id>` → offered) and the description.
#[derive(Clone, Default)]
struct PublishForm {
    picked: HashMap<String, bool>,
    description: Option<String>,
    /// The description being typed, and the frame the form was last drawn in: a form that left
    /// the screen mid-edit (another file's tab clicked) keeps the typing as its description.
    typing: Option<String>,
    seen: Option<u64>,
    /// The server link already revalidated during this continuous visit to the form.
    revalidated: Option<String>,
    /// The server version behind the checkboxes, including zero for an unpublished file.
    base_version: Option<u64>,
}

/// A view's header: Back to assets (true when clicked) and the view's `name`, then a separator.
pub(super) fn back_header(ui: &mut Ui, w: f32, id: &str, name: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let (hr, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    // Mirrored, Back is at the header's right end and points right.
    let rtl = rtl(ui);
    let back = Rect::from_center_size(pos2(flip_x(rtl, hr, hr.min.x + 24.0), hr.center().y), vec2(24.0, 24.0));
    let bresp = ui.interact(back, Id::unique(id), Sense::click()).tip(tr("Back to assets"));
    if bresp.hovered() {
        ui.painter().rect_filled(back, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(back), if rtl { Icon::ChevronRight } else { Icon::ChevronLeft }, t.icon);
    let title_x = if rtl { back.min.x - 6.0 } else { back.max.x + 6.0 };
    ui.painter().text(pos2(title_x, hr.center().y), start_align(rtl), name, semibold(12.0), t.text);
    crate::widgets::separator(ui);
    bresp.clicked()
}

/// The libraries view: publish this file, and the library files this file uses.
fn libraries_view(app: &mut FigApp, ui: &mut Ui) {
    let w = ui.available_width();
    if back_header(ui, w, "asset_libraries_back", tr("Libraries")) {
        if let Ok(ds) = app.session.ds() {
            let form_id = publish_form_id(ds.uid);
            ui.data_mut(|d| {
                if let Some(mut form) = d.get_temp::<PublishForm>(form_id) {
                    form.revalidated = None;
                    d.insert_temp(form_id, form);
                }
            });
        }
        app.ui.libraries = false;
        return;
    }
    let Ok(doc) = app.session.doc().cloned() else { return };
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        publish_form(app, ui, w, &doc);
        crate::widgets::separator(ui);
        enabled_libraries(app, ui, w, &doc);
        compare_libraries(app, ui, w, &doc, figcraft_engine::cmd::comment::now_secs());
    });
}

/// Revalidate `server`'s published library once per continuous visit to the publish form.
fn server_publication_for_form(app: &mut FigApp, form: &mut PublishForm, server: Option<&String>, can_publish: bool) -> Option<ServerPublication> {
    if !can_publish {
        return None;
    }
    let link = server?;
    let refresh = form.revalidated.as_deref() != Some(link.as_str());
    if refresh {
        form.revalidated = Some(link.clone());
    }
    let publication = app.session.server_publication(link, refresh);
    if let ServerPublication::Loaded(lib) = &publication {
        let version = lib.as_ref().map_or(0, |lib| lib.manifest.version);
        if form.base_version.replace(version).is_some_and(|old| old != version) {
            form.picked.clear();
        }
    }
    Some(publication)
}

/// Seed the publish description from the user's draft or active edit before falling back to the
/// previous manifest, so an arriving server reply cannot discard uncommitted typing.
fn publish_description(ui: &Ui, form: &PublishForm, description_id: Id, prev_manifest: Option<&figcraft_doc::LibraryManifest>) -> String {
    if let Some(d) = &form.description {
        d.clone()
    } else if let Some(typing) = &form.typing {
        ui.data(|d| d.get_temp::<String>(description_id.with("owner_text"))).unwrap_or_else(|| typing.clone())
    } else {
        prev_manifest.map(|m| m.description.clone()).unwrap_or_default()
    }
}

/// Draw the publish form: status, publishable components/styles/collections, description and
/// publish buttons. Run `library.publish` locally or publish to the server in the
/// background, reset the form on success, and report when the file is unsaved so other files
/// cannot yet use it.
fn publish_form(app: &mut FigApp, ui: &mut Ui, w: f32, doc: &Document) {
    // Each open file keeps its own choices: asset ids repeat across files.
    let file = app.session.ds().map_or(0, |d| d.uid);
    let form_id = publish_form_id(file);
    let mut form: PublishForm = ui.data(|d| d.get_temp(form_id)).unwrap_or_default();
    let now = ui.ctx().cumulative_frame_nr();
    if form.seen.is_some_and(|s| s + 1 < now) {
        form.revalidated = None;
        if let Some(t) = form.typing.take() {
            form.description = Some(t);
        }
    }
    form.seen = Some(now);
    title(ui, w, tr("This file"));
    let m = doc.published.as_ref().map(|p| &p.manifest);
    // A file on a server publishes its library there: revalidate the server's current publication
    // each time the form opens (others may have published or withdrawn assets since any cached
    // reply or local `doc.published` snapshot).
    let server = app.session.server_link();
    let all = library::publishable(doc);
    let server_pub = server_publication_for_form(app, &mut form, server.as_ref(), !all.is_empty());
    let on_server_lib = match &server_pub {
        Some(ServerPublication::Loaded(Some(lib))) => Some(lib.clone()),
        None => server.as_deref().and_then(|link| app.session.libraries.cached(link).and_then(Result::ok).cloned()),
        _ => None,
    };
    let on_server = on_server_lib.as_ref().map(|lib| lib.manifest.version);
    let status = match (&server, on_server, m) {
        (Some(_), Some(v), _) => trf("{name} · version {v} on the server", &[("name", &doc.name), ("v", &v)]),
        (Some(_), None, _) => trf("{name} · on a server", &[("name", &doc.name)]),
        (None, _, Some(m)) => trf("{name} · published version {v}", &[("name", &doc.name), ("v", &m.version)]),
        (None, _, None) => trf("{name} · not published", &[("name", &doc.name)]),
    };
    hint(ui, &status);
    if all.is_empty() {
        hint(ui, tr("Create components, styles or variables to publish them as a library."));
        return;
    }
    let server_why = match &server_pub {
        Some(ServerPublication::Loading) => Some(tr("Fetching from the server…").to_string()),
        Some(ServerPublication::Failed(err)) => Some(trf("Couldn't check the server library: {error}", &[("error", err)])),
        _ => None,
    };
    let server_ready = server_why.is_none();
    let def = match &server_pub {
        Some(ServerPublication::Loading | ServerPublication::Failed(_)) => library::Selection::default(),
        Some(ServerPublication::Loaded(Some(lib))) => library::default_selection(doc, Some(lib.as_ref())),
        Some(ServerPublication::Loaded(None)) | None => library::default_selection(doc, doc.published.as_deref()),
    };
    let mut include: Vec<Value> = Vec::new();
    // What is unchecked: withdrawn on purpose, which the publish is told, as it refuses to drop
    // an asset the last version offered that `include` merely leaves out. That version is the
    // server's for Publish to server, so every unchecked asset goes, offered or not.
    let mut exclude: Vec<Value> = Vec::new();
    let mut check = |ui: &mut Ui, key: String, default: bool, label: &str| -> bool {
        let on = if server_ready { form.picked.get(&key).copied().unwrap_or(default) } else { false };
        let mut clicked = false;
        start_row(ui, |ui| {
            ui.add_enabled_ui(server_ready, |ui| {
                clicked = crate::widgets::checkbox(ui, on, label);
            });
        });
        let on = if server_ready && clicked { !on } else { on };
        if server_ready && clicked {
            form.picked.insert(key, on);
        }
        on
    };
    let (hidden, visible): (Vec<_>, Vec<_>) = all.components.iter().filter_map(|c| doc.node(*c)).partition(|n| library::hidden_name(&n.name));
    // Keyed by section: a choice made before hiding or restoring a component must not override
    // its new default (`forget_moved_publish_choices` drops it once the component moves).
    for (heading, prefix, rows) in [(tr("Components"), "c", visible), (tr("Hidden"), "h", hidden)] {
        if rows.is_empty() {
            continue;
        }
        crate::widgets::sublabels(ui, heading, None);
        for n in rows {
            let c = n.id;
            let checked = check(ui, format!("{prefix}{}", c.0), def.components.contains(&c), &n.name);
            if let Some(m) = doc.libraries.moved_from(c) {
                hint(ui, &trf("Moved from {component} in {library}", &[("component", &m.name), ("library", &m.library_name)]));
            }
            if checked {
                include.push(json!(c.0));
            } else {
                exclude.push(json!(c.0));
            }
        }
    }
    if !all.styles.is_empty() {
        crate::widgets::sublabels(ui, tr("Styles"), None);
        for s in &all.styles {
            let name = doc.style(s).map(|x| x.name.as_str()).unwrap_or_default();
            if check(ui, format!("s{s}"), def.styles.contains(s), name) {
                include.push(json!(s));
            } else {
                exclude.push(json!(s));
            }
        }
    }
    if !all.collections.is_empty() {
        crate::widgets::sublabels(ui, tr("Variable collections"), None);
        for c in &all.collections {
            let name = doc.variables.collection_by_id(c).map(|x| x.name.as_str()).unwrap_or_default();
            if check(ui, format!("v{c}"), def.collections.contains(c), name) {
                include.push(json!(c));
            } else {
                exclude.push(json!(c));
            }
        }
    }
    let guidelines: Vec<&str> = library::guideline_documents(doc).map(|(n, _)| n.name.as_str()).collect();
    if !guidelines.is_empty() {
        crate::widgets::sublabels(ui, tr("Guidelines"), None);
        hint(
            ui,
            &trf(
                "Published with the library, for agents in files that use it: {names}. A document whose name starts with . or _ stays out.",
                &[("names", &guidelines.join(", "))],
            ),
        );
    }
    // Boards that use the library offer every component as a sticker (else only those from pages
    // marked for stickers in the Pages list).
    let sticker_library = doc.libraries.stickers.library;
    let mut toggle_stickers = false;
    start_row(ui, |ui| {
        toggle_stickers = crate::widgets::checkbox(ui, sticker_library, tr("Offer every component as a board sticker"));
    });
    ui.add_space(8.0);
    let prev_manifest = on_server_lib.as_ref().map(|p| &p.manifest).or(m);
    let description_id = Id::unique(("asset_publish_description", file));
    let description = publish_description(ui, &form, description_id, prev_manifest);
    start_row(ui, |ui| {
        if let Some(d) = crate::widgets::text_field(ui, description_id, &description, w - PAD * 2.0, tr("Description (optional)")) {
            form.description = Some(d);
        }
    });
    form.typing = ui.data(|d| d.get_temp(description_id.with("editing")));
    if toggle_stickers && !crate::menus::dev_mode_refuses(app, "library.setStickers") {
        app.run("library.setStickers", json!({"library": !sticker_library}));
    }
    ui.add_space(8.0);
    let any = !include.is_empty();
    let (mut publish, mut to_server) = (false, false);
    start_row(ui, |ui| {
        if server.is_some() && app.session.waiting_for(TO_SERVER) {
            crate::widgets::label(ui, tr("Publishing…"), Tokens::get(ui.ctx()).text_secondary);
            if crate::widgets::button(ui, tr("Cancel"), false, true).clicked() {
                app.cancel_background(TO_SERVER);
            }
        } else if server.is_some() {
            let enabled = any && server_ready;
            let mut btn = crate::widgets::button(ui, tr("Publish to server"), true, enabled);
            if !enabled {
                crate::a11y::disabled(&btn);
                if let Some(why) = &server_why {
                    crate::a11y::describe(&btn, why);
                    btn = btn.on_hover_text(why);
                }
            }
            to_server = btn.clicked();
        } else {
            let btn = crate::widgets::button(ui, if m.is_some() { tr("Publish changes") } else { tr("Publish") }, true, any);
            if !any {
                crate::a11y::disabled(&btn);
            }
            publish = btn.clicked();
        }
    });
    if let Some(why) = &server_why {
        let resp = hint_resp(ui, why);
        crate::a11y::announce(&resp, why);
    }
    if matches!(server_pub, Some(ServerPublication::Failed(_))) {
        start_row(ui, |ui| {
            if crate::widgets::button(ui, tr("Try again"), false, true).clicked()
                && let Some(link) = &server
            {
                let _ = app.session.server_publication(link, true);
                ui.ctx().request_repaint();
            }
        });
    }
    ui.add_space(12.0);
    match &server {
        Some(link) => usage(app, ui, w, link),
        None if app.session.live.can_host() => {
            hint(
                ui,
                tr(
                    "To share this library with your team, publish the file to a server (Share ▸ Publish to server…), then publish the library there.",
                ),
            );
        }
        None => {}
    }
    let params = (publish || to_server).then(|| {
        json!({"description": form.typing.clone().or_else(|| form.description.clone()).unwrap_or(description), "include": include, "exclude": exclude})
    });
    if publish
        && !crate::menus::dev_mode_refuses(app, "library.publish")
        && let Some(r) = params.clone().and_then(|p| app.run("library.publish", p))
    {
        form = PublishForm::default();
        crate::widgets::forget_field_draft(ui.ctx(), description_id);
        // Other files read the saved file.
        app.save();
        let saved = app.session.ds().is_ok_and(|d| d.path.is_some() && !d.is_dirty());
        let v = r["version"].as_u64().unwrap_or(0);
        app.toast(if saved {
            trf("Published version {v}", &[("v", &v)])
        } else {
            trf("Published version {v}: save the file so other files can use it", &[("v", &v)])
        });
    }
    let base_version = form.base_version;
    ui.data_mut(|d| d.insert_temp(form_id, form));
    // After the form is kept: a publish that finishes at once clears it.
    if to_server
        && let Some(mut params) = params
        && let Some(version) = base_version
        && let Some(link_done) = server.clone()
    {
        params["expectedBaseVersion"] = json!(version);
        let done: crate::Done = Box::new(move |app, ctx, r| {
            crate::widgets::forget_field_draft(ctx, description_id);
            let now = ctx.cumulative_frame_nr();
            ctx.data_mut(|d| {
                let prev_seen = d.get_temp::<PublishForm>(form_id).and_then(|f| f.seen);
                if prev_seen.is_some_and(|s| s + 1 >= now) {
                    d.insert_temp(form_id, PublishForm { revalidated: Some(link_done.clone()), seen: prev_seen, ..Default::default() });
                } else {
                    d.remove::<PublishForm>(form_id);
                }
            });
            app.toast(trf("Published version {v} to the server", &[("v", &r["version"].as_u64().unwrap_or(0))]));
        });
        app.run_background(&ui.ctx().clone(), TO_SERVER, params, done);
    }
}

/// The choice of period Show usage counts over, `days` chosen now; the days of another one clicked.
fn usage_period(ui: &mut Ui, w: f32, days: u64) -> Option<u64> {
    let at = USAGE_PERIODS.iter().position(|p| p.0 == days).unwrap_or(0);
    let labels: Vec<&str> = USAGE_PERIODS.iter().map(|p| tr(p.1)).collect();
    let (r, _) = ui.allocate_exact_size(vec2(w, crate::widgets::FIELD_H + 8.0), Sense::hover());
    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(PAD, 4.0))));
    crate::widgets::segmented_text(&mut row, &labels, at).filter(|i| *i != at).and_then(|i| USAGE_PERIODS.get(i)).map(|p| p.0)
}

/// How other files use this file's library on its server (asked for with a button: it is a
/// request to the server).
fn usage(app: &mut FigApp, ui: &mut Ui, w: f32, link: &str) {
    let usage_id = Id::unique(("asset_library_usage", link));
    let loading = app.session.waiting_for(USAGE);
    let (mut ask, mut stop) = (false, false);
    start_row(ui, |ui| {
        if loading {
            stop = crate::widgets::button(ui, tr("Cancel"), false, true).clicked();
        } else {
            ask = crate::widgets::button(ui, tr("Show usage"), false, true).clicked();
        }
    });
    if loading {
        hint(ui, tr("Fetching from the server…"));
    }
    if stop {
        app.cancel_background(USAGE);
    }
    let shown = ui.data(|d| d.get_temp::<Arc<Value>>(usage_id));
    // The period insertions and detachments are counted over, as the last answer had it.
    let days = shown.as_ref().and_then(|v| v["days"].as_u64()).unwrap_or(USAGE_PERIODS[0].0);
    let chooses = !loading && shown.as_ref().is_some_and(|v| v["actionsKnown"].as_bool() == Some(true));
    let period = chooses.then(|| usage_period(ui, w, days)).flatten();
    if ask || period.is_some() {
        let done: crate::Done = Box::new(move |_, ctx, v| {
            ctx.data_mut(|d| d.insert_temp(usage_id, Arc::new(v)));
        });
        app.run_background(&ui.ctx().clone(), USAGE, json!({"days": period.unwrap_or(days)}), done);
    }
    match shown {
        Some(v) => usage_answer(ui, w, usage_id, &v),
        None => ui.add_space(8.0),
    }
}

/// Show usage's answer `v`: what uses the library, the period's insertions and detachments and
/// the rows of the list chosen (the choice kept with `id`).
pub(crate) fn usage_answer(ui: &mut Ui, w: f32, id: Id, v: &Value) {
    let days = v["days"].as_u64().unwrap_or(USAGE_PERIODS[0].0);
    let files = v["files"].as_array().map_or(0, Vec::len);
    let instances = v["instances"].as_u64().unwrap_or(0);
    let known = v["detachesKnown"].as_bool().unwrap_or(false);
    let used = trf("Used in {files} · {instances}", &[("files", &files_n(files as u64)), ("instances", &instances_n(instances))]);
    hint(ui, &with_detached(known, used, v["detached"].as_u64().unwrap_or(0)));
    if !known {
        hint(ui, tr("This server doesn't count detached instances"));
    }
    let Some(kind) = usage_kind(ui, w, id, v) else {
        ui.add_space(8.0);
        return;
    };
    if let Some((i, d)) = period_totals(v, kind) {
        let label = USAGE_PERIODS.iter().find(|p| p.0 == days).map_or(USAGE_PERIODS[0].2, |p| p.2);
        // A variable mode is set, never detached: its period counts insertions alone.
        let counts = if kind == "modes" {
            inserted_n(i)
        } else {
            trf("{insertions} · {detachments}", &[("insertions", &inserted_n(i)), ("detachments", &detached_n(d))])
        };
        hint(ui, &trf("{period}: {counts}", &[("period", &tr(label)), ("counts", &counts)]));
    } else {
        hint(ui, tr("This server doesn't count insertions"));
    }
    if v["assetsKnown"].as_bool() == Some(true) && v[kind].as_array().is_none_or(Vec::is_empty) {
        hint(ui, tr("Nothing counted yet"));
    }
    let all_id = id.with(("all", kind));
    let all = ui.data(|d| d.get_temp::<bool>(all_id)).unwrap_or(false);
    let rows = if all { usize::MAX } else { USAGE_ROWS };
    if kind == "components" {
        component_rows(ui, w, id, v, known, rows);
    } else {
        asset_rows(ui, w, id, v, kind, rows);
    }
    show_all(ui, all_id, all, v[kind].as_array().map_or(0, Vec::len));
    ui.add_space(8.0);
}

/// A list of `len` rows longer than [`USAGE_ROWS`] shows its first rows until asked for the rest:
/// Show all or Show fewer, `all` the choice kept with `all_id`.
fn show_all(ui: &mut Ui, all_id: Id, all: bool, len: usize) {
    if len > USAGE_ROWS {
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.add_space(PAD);
            clicked = crate::widgets::button(ui, if all { tr("Show fewer") } else { tr("Show all") }, false, true).clicked();
        });
        if clicked {
            ui.data_mut(|d| d.insert_temp(all_id, !all));
        }
    }
}

fn files_n(n: u64) -> String {
    trn("{n} files", n as usize, &[])
}

fn instances_n(n: u64) -> String {
    trn("{n} instances", n as usize, &[])
}

fn inserted_n(n: u64) -> String {
    trn("{n} inserted", n as usize, &[])
}

fn detached_n(n: u64) -> String {
    trn("{n} detached", n as usize, &[])
}

/// `used`, with the detached instances beside it (a server from before them keeps none: `known`).
fn with_detached(known: bool, used: String, n: u64) -> String {
    if known && n > 0 { trf("{used} · {detached}", &[("used", &used), ("detached", &detached_n(n))]) } else { used }
}

/// `used`, with the insertions counted in the period after it.
fn with_inserted(used: String, n: u64) -> String {
    if n > 0 { trf("{used} · {inserted}", &[("used", &used), ("inserted", &inserted_n(n))]) } else { used }
}

/// Show usage's first `rows` rows for a style, variable or variable mode list (a mode named with
/// its collection, as two collections often share mode names), each with its weeks' chart when
/// the server counts them.
fn asset_rows(ui: &mut Ui, w: f32, id: Id, v: &Value, kind: &str, rows: usize) {
    let actions = v["assetActionsKnown"].as_bool().unwrap_or(false);
    for (i, a) in v[kind].as_array().into_iter().flatten().take(rows).enumerate() {
        let counts = match (a["layers"].as_u64(), a["files"].as_u64()) {
            (Some(n), Some(f)) => trf("{instances} in {files}", &[("instances", &trn("{n} layers", n as usize, &[])), ("files", &files_n(f))]),
            _ => tr("Usage unavailable").to_owned(),
        };
        let counts = with_detached(true, with_inserted(counts, a["insertions"].as_u64().unwrap_or(0)), a["detachments"].as_u64().unwrap_or(0));
        let name = match (a["name"].as_str(), a["collection"].as_str()) {
            (Some(mode), Some(collection)) if kind == "modes" => trf("{collection} · {mode}", &[("collection", &collection), ("mode", &mode)]),
            (name, _) => name.unwrap_or(tr("(no longer published)")).to_string(),
        };
        usage_row(ui, w, &name, &counts);
        // A variable mode is set, never detached: its list keeps its counts alone, uncharted.
        if actions && kind != "modes" {
            usage_chart(ui, w, id.with((kind, i)), &name, v, a);
        }
    }
}

/// The chart of the row `row` of the answer `v`, week by week over its period.
fn usage_chart(ui: &mut Ui, w: f32, id: Id, name: &str, v: &Value, row: &Value) {
    let weeks = super::usage_chart::series(&v["periodWeeks"], row);
    super::usage_chart::chart(ui, w, id, name, &weeks);
}

/// Show usage's first `rows` rows for the components, each with its weeks' chart when the server
/// counts them; `known`: the server counts detached instances.
fn component_rows(ui: &mut Ui, w: f32, id: Id, v: &Value, known: bool, rows: usize) {
    let actions = v["actionsKnown"].as_bool().unwrap_or(false);
    for (i, c) in v["components"].as_array().into_iter().flatten().take(rows).enumerate() {
        let name = c["name"].as_str().unwrap_or(tr("(no longer published)"));
        let (n, f) = (c["instances"].as_u64().unwrap_or(0), c["files"].as_u64().unwrap_or(0));
        let gone = c["detached"].as_u64().unwrap_or(0);
        // A component only detached (no instances left anywhere) says just that.
        let right = if n == 0 && known && gone > 0 {
            detached_n(gone)
        } else {
            with_detached(known, trf("{instances} in {files}", &[("instances", &instances_n(n)), ("files", &files_n(f))]), gone)
        };
        let added = if actions { c["insertions"].as_u64().unwrap_or(0) } else { 0 };
        usage_row(ui, w, name, &with_inserted(right, added));
        if actions {
            usage_chart(ui, w, id.with(("components", i)), name, v, c);
        }
    }
}

/// What the `kind` list of a Show usage answer adds up to in its period: insertions and
/// detachments, `None` from a server that doesn't count them for that kind.
pub(crate) fn period_totals(v: &Value, kind: &str) -> Option<(u64, u64)> {
    let known = if kind == "components" { "actionsKnown" } else { "assetActionsKnown" };
    (v[known].as_bool() == Some(true)).then(|| {
        let rows = v[kind].as_array().map_or(&[][..], Vec::as_slice);
        let sum = |key: &str| rows.iter().filter_map(|r| r[key].as_u64()).sum();
        (sum("insertions"), sum("detachments"))
    })
}

/// Which list Show usage shows: `components`, `styles`, `variables` or `modes` (a choice kept with
/// the answer's `id`). Without asset reporting, offer the kinds with an inventory.
fn usage_kind(ui: &mut Ui, w: f32, id: Id, v: &Value) -> Option<&'static str> {
    const KINDS: [(&str, &str); 4] = [("components", "Components"), ("styles", "Styles"), ("variables", "Variables"), ("modes", "Variable modes")];
    let known = v["assetsKnown"].as_bool() == Some(true);
    let available = |kind: &str| known || kind == "components" || (kind != "modes" && v[kind].as_array().is_some_and(|rows| !rows.is_empty()));
    if !known {
        hint(ui, tr("This server doesn't count styles and variables"));
        if !KINDS[1..].iter().any(|k| available(k.0)) {
            return Some(KINDS[0].0);
        }
    }
    let id = id.with("kind");
    let mut at = ui.data(|d| d.get_temp::<usize>(id)).filter(|&i| KINDS.get(i).is_some_and(|k| available(k.0))).unwrap_or(0);
    start_row(ui, |ui| {
        let chosen = KINDS.get(at).map_or("", |k| tr(k.1));
        let resp = crate::widgets::dropdown(ui, chosen, w - PAD * 2.0, None);
        crate::right::menu_popup(&resp).width(w - PAD * 2.0).show(|ui| {
            for (i, k) in KINDS.iter().enumerate().filter(|(_, k)| available(k.0)) {
                if crate::right::menu_item(ui, tr(k.1), "") {
                    at = i;
                    ui.close();
                }
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(id, at));
    Some(KINDS.get(at)?.0)
}

/// A Show usage row: two lines, as the counts don't leave a name room on one.
fn usage_row(ui: &mut Ui, w: f32, name: &str, counts: &str) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
    let rtl = rtl(ui);
    let x = flip_x(rtl, r, r.min.x + PAD);
    crate::bidi::paint_name_from(ui.painter(), pos2(x, r.min.y + 10.0), rtl, name, regular(11.0), t.text, w - PAD * 2.0);
    let counts = crate::widgets::elide_font(ui, counts, w - PAD * 2.0, regular(10.0));
    ui.painter().text(pos2(x, r.min.y + 25.0), start_align(rtl), counts, regular(10.0), t.text_secondary);
}

/// Choose an enabled replacement for a listed or missing source.
fn swap_menu(anchor: &egui::Response, doc: &Document, from: &str, swap: &mut Option<(String, String)>) {
    crate::right::menu_popup(anchor).show(|ui| {
        for other in doc.libraries.enabled.iter().filter(|o| o.id != from) {
            if crate::right::menu_item(ui, &trf("Swap to {name}", &[("name", &other.name)]), "") {
                *swap = Some((from.to_owned(), other.id.clone()));
                ui.close();
            }
        }
    });
}

/// Compare libraries: the components inserted from two of this file's team libraries week by week
/// over the same period, to follow a move from one library to its replacement. Shown with two or
/// more team libraries this file may contact; each Compare asks both servers (one request at a
/// time, as Show usage's: starting one stops the other).
pub(crate) fn compare_libraries(app: &mut FigApp, ui: &mut Ui, w: f32, doc: &Document, now: u64) {
    let team: Vec<_> = doc.libraries.enabled.iter().filter(|l| is_server_link(&l.path) && app.session.library_allowed(&l.path)).collect();
    if team.len() < 2 {
        return;
    }
    crate::widgets::separator(ui);
    title(ui, w, tr("Compare libraries"));
    hint(ui, tr("Components inserted from two team libraries, week by week"));
    let Ok(document) = app.session.ds().map(|d| d.uid) else { return };
    let id = Id::unique(("asset_library_compare", document));
    let mut names = HashSet::new();
    let number_choices = team.iter().any(|lib| !names.insert(&lib.name));
    let labels: Vec<_> = team
        .iter()
        .enumerate()
        .map(|(i, lib)| if number_choices { trf("{number}. {name}", &[("number", &(i + 1)), ("name", &lib.name)]) } else { lib.name.clone() })
        .collect();
    let kept: [String; 2] = ui.data(|d| d.get_temp(id.with("picks"))).unwrap_or_default();
    // A library no longer listed falls back to the first or the second.
    let mut picks = [0, 1].map(|i| team.iter().position(|l| l.id == kept[i]).unwrap_or(i));
    let half = (w - PAD * 2.0 - 8.0) / 2.0;
    start_row(ui, |ui| {
        for (n, at) in picks.iter_mut().enumerate() {
            if n > 0 {
                ui.add_space(8.0);
            }
            let resp = crate::widgets::dropdown(ui, &labels[*at], half, None);
            crate::right::menu_popup(&resp).width(half).show(|ui| {
                for (i, label) in labels.iter().enumerate() {
                    if crate::right::menu_item(ui, label, "") {
                        *at = i;
                        ui.close();
                    }
                }
            });
        }
    });
    let sources = picks.map(|i| (&team[i].id, &team[i].path));
    ui.data_mut(|d| d.insert_temp(id.with("picks"), sources.map(|(id, _)| id.clone())));
    let two = picks[0] != picks[1];
    let loading = app.session.waiting_for(USAGE);
    let (mut ask, mut stop) = (false, false);
    start_row(ui, |ui| {
        if loading {
            stop = crate::widgets::button(ui, tr("Cancel"), false, true).clicked();
        } else {
            ask = crate::widgets::button(ui, tr("Compare"), false, two).clicked();
        }
    });
    if !two {
        hint(ui, tr("Choose two different libraries"));
    }
    if loading {
        hint(ui, tr("Fetching from the server…"));
    }
    if stop {
        app.cancel_background(USAGE);
    }
    let result_id = id.with(sources);
    let shown = ui.data(|d| d.get_temp::<Arc<Comparison>>(result_id));
    let days = shown.as_ref().and_then(|v| v.answers[0]["days"].as_u64()).unwrap_or(USAGE_PERIODS[0].0);
    let period = (!loading && shown.is_some()).then(|| usage_period(ui, w, days)).flatten();
    if two && (ask || period.is_some()) {
        request_comparison(app, ui.ctx(), document, result_id, sources.map(|(id, path)| (id.clone(), path.clone())), period.unwrap_or(days), now);
    }
    if let Some(pair) = shown {
        // Keep the same region while this result stays on screen. Returning to a cached
        // result after its region disappeared must not announce it a second time.
        let frame = ui.ctx().cumulative_frame_nr();
        let first = *pair.first_shown.get_or_init(|| frame);
        let ready_id = result_id.with(("ready", first));
        let ready = (first == frame || ui.ctx().read_response(ready_id).is_some())
            .then(|| ui.interact(Rect::from_min_size(ui.cursor().min, egui::Vec2::ZERO), ready_id, Sense::hover()));
        let outcome = compare_answer(ui, w, result_id, &pair.answers, pair.end, picks.map(|i| labels[i].as_str()));
        if let Some(ready) = ready {
            crate::a11y::announce(&ready, &outcome);
        }
    } else {
        ui.add_space(8.0);
    }
}

struct Comparison {
    answers: [Value; 2],
    end: u64,
    first_shown: OnceLock<u64>,
}

fn request_comparison(app: &mut FigApp, ctx: &egui::Context, document: u64, result_id: Id, sources: [(String, String); 2], days: u64, end: u64) {
    let [first, second] = sources.each_ref().map(|(id, _)| id.clone());
    let source = move |app: &FigApp| {
        app.session
            .docs
            .iter()
            .position(|d| d.uid == document && sources.iter().all(|(id, path)| d.doc.libraries.link(id).is_some_and(|l| l.path == *path)))
    };
    let done: crate::Done = Box::new(move |app, ctx, a| {
        let Some(index) = source(app) else { return };
        let active = app.session.active;
        app.session.active = index;
        let both: crate::Done = Box::new(move |app, ctx, b| {
            if source(app).is_some() {
                ctx.data_mut(|d| d.insert_temp(result_id, Arc::new(Comparison { answers: [a, b], end, first_shown: OnceLock::new() })));
            }
        });
        app.run_background(ctx, USAGE, json!({"library": second, "days": days}), both);
        app.session.active = active;
    });
    app.run_background(ctx, USAGE, json!({"library": first, "days": days}), done);
}

/// Compare libraries' answer: each library's insertions in the period, then a row a week, the
/// latest first, with each library's count in its own column (the choice of all rows kept with `id`).
/// Returns the outcome to announce when the replies arrive.
pub(crate) fn compare_answer(ui: &mut Ui, w: f32, id: Id, pair: &[Value; 2], end: u64, names: [&str; 2]) -> String {
    let mut unavailable = Vec::new();
    for (v, name) in pair.iter().zip(names) {
        if v["actionsKnown"].as_bool() != Some(true) {
            let message = trf("{name}: this server doesn't count insertions", &[("name", &name)]);
            hint(ui, &message);
            unavailable.push(message);
        }
    }
    if !unavailable.is_empty() {
        ui.add_space(8.0);
        return unavailable.join("\n");
    }
    let days = pair[0]["days"].as_u64().unwrap_or(USAGE_PERIODS[0].0);
    let label = USAGE_PERIODS.iter().find(|p| p.0 == days).map_or(USAGE_PERIODS[0].2, |p| p.2);
    hint(ui, tr(label));
    // A usage command can finish in a later week than its component snapshot.
    let shared = compared_weeks(&pair[0], &pair[1]);
    let weeks = &shared[..shared.partition_point(|(week, _, _)| *week <= end)];
    if weeks.is_empty() {
        let message = tr("No shared weeks to compare");
        hint(ui, message);
        return message.to_owned();
    }
    if weeks.len() < shared.len() || pair[0]["periodWeeks"] != pair[1]["periodWeeks"] {
        hint(ui, tr("Totals include only weeks covered by both libraries"));
    }
    for (total, name) in [weeks.iter().map(|w| w.1).sum(), weeks.iter().map(|w| w.2).sum()].into_iter().zip(names) {
        hint(ui, &trf("{name}: {counts}", &[("name", &name), ("counts", &inserted_n(total))]));
    }
    let fit = |name: &str| crate::widgets::elide_font(ui, name, compare_col(w) - 6.0, semibold(10.0));
    let heads = column_names(names, fit);
    let cut = heads.iter().zip(names).any(|(head, name)| fit(head) != name);
    let mut head = compare_row(ui, w, [tr("Week of"), &heads[0], &heads[1]], true);
    if cut {
        head = head.on_hover_text(format!("{}\n{}", names[0], names[1]));
    }
    crate::a11y::label(&head, &[tr("Week of"), names[0], names[1]].join(" · "));
    let all_id = id.with("all");
    let all = ui.data(|d| d.get_temp::<bool>(all_id)).unwrap_or(false);
    for (start, a, b) in weeks.iter().rev().take(if all { usize::MAX } else { USAGE_ROWS }) {
        let day = super::usage_chart::week_day(*start);
        let resp = compare_row(ui, w, [&day, &a.to_string(), &b.to_string()], false);
        let said = |name: &str, n: u64| trf("{name}: {counts}", &[("name", &name), ("counts", &inserted_n(n))]);
        crate::a11y::label(
            &resp,
            &trf("Week of {date}: {first}, {second}", &[("date", &day), ("first", &said(names[0], *a)), ("second", &said(names[1], *b))]),
        );
    }
    show_all(ui, all_id, all, weeks.len());
    ui.add_space(8.0);
    tr("Comparison ready").to_owned()
}

/// Only compare weeks covered by both responses. Older responses establish coverage
/// for the weeks they explicitly report.
pub(crate) fn compared_weeks(a: &Value, b: &Value) -> Vec<(u64, u64, u64)> {
    let counts = |v: &Value| {
        super::usage_chart::series(&v["periodWeeks"], v).into_iter().map(|w| (w.start, w.inserted)).collect::<std::collections::BTreeMap<_, _>>()
    };
    let right = counts(b);
    counts(a).into_iter().filter_map(|(date, left)| Some((date, left, *right.get(&date)?))).collect()
}

/// The two library columns' headings: their names, unless both would show the same once cut to
/// fit (`fit`); then each from the word where they start to differ ("…v2", "…v3"), or from the
/// character when that word is too long to show it, the full names a hover away.
pub(crate) fn column_names(names: [&str; 2], fit: impl Fn(&str) -> String) -> [String; 2] {
    let distinct = |heads: &[String; 2]| fit(&heads[0]) != fit(&heads[1]);
    let whole = names.map(str::to_owned);
    if distinct(&whole) {
        return whole;
    }
    // The names agree up to here, so it is a character boundary in both.
    let differ = names[0].char_indices().zip(names[1].chars()).find(|((_, a), b)| a != b).map_or(names[0].len().min(names[1].len()), |((i, _), _)| i);
    let from = |at: usize| {
        names.map(|name| match &name[at..] {
            rest if at > 0 && !rest.is_empty() => format!("…{rest}"),
            _ => name.to_owned(),
        })
    };
    let by_word = from(names[0][..differ].trim_end_matches(|c: char| !c.is_whitespace()).len());
    if distinct(&by_word) { by_word } else { from(differ) }
}

/// The width of a Compare libraries column in a row `w` wide.
fn compare_col(w: f32) -> f32 {
    (w - PAD * 2.0) / 3.0
}

/// A Compare libraries row: three columns, the week and each library's count (`head`: their titles).
fn compare_row(ui: &mut Ui, w: f32, cells: [&str; 3], head: bool) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let rtl = rtl(ui);
    let col = compare_col(w);
    let (font, color) = if head { (semibold(10.0), t.text_secondary) } else { (regular(10.0), t.text) };
    for (i, cell) in cells.iter().enumerate() {
        let x = flip_x(rtl, r, r.min.x + PAD + col * i as f32);
        let shown = crate::widgets::elide_font(ui, cell, col - 6.0, font.clone());
        ui.painter().text(pos2(x, r.center().y), start_align(rtl), shown, font.clone(), color);
    }
    resp
}

/// Draw the libraries enabled in this file with version/count/status, remove and swap
/// actions, add-file and pasted-link controls, and background fetch/cancel handling.
fn enabled_libraries(app: &mut FigApp, ui: &mut Ui, w: f32, doc: &Document) {
    let t = Tokens::get(ui.ctx());
    title(ui, w, tr("Libraries in this file"));
    if doc.libraries.enabled.is_empty() {
        hint(ui, tr("No libraries yet. Add a .figcraft file that was published as a library, or paste a team library's link."));
    }
    let (mut remove, mut swap) = (None, None);
    let swappable = doc.libraries.enabled.len() > 1;
    let rtl = rtl(ui);
    for l in &doc.libraries.enabled {
        let (r, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
        let status = match app.session.libraries.cached(&l.path) {
            Some(Ok(lib)) if lib.manifest.id == l.id => {
                let m = &lib.manifest;
                let n = m.components.iter().filter(|a| a.published).count();
                let s = m.styles.iter().filter(|a| a.published).count();
                let v = m.variables.iter().filter(|a| a.published).count();
                (
                    trf(
                        "Version {v} · {components} · {styles} · {variables}",
                        &[
                            ("v", &m.version),
                            ("components", &trn("{n} components", n, &[])),
                            ("styles", &trn("{n} styles", s, &[])),
                            ("variables", &trn("{n} variables", v, &[])),
                        ],
                    ),
                    t.text_secondary,
                )
            }
            Some(Ok(_)) => (tr("The file now holds another library").into(), t.danger),
            Some(Err(e)) => (e.to_string(), t.danger),
            None if is_server_link(&l.path) && app.session.library_allowed(&l.path) => (tr("Fetching from the server…").into(), t.text_secondary),
            None if is_server_link(&l.path) => (tr("Not checked yet").into(), t.text_secondary),
            None => (tr("Not read yet").into(), t.text_secondary),
        };
        let text_w = w - PAD - if swappable { 72.0 } else { 44.0 };
        let name = ui.painter().layout_no_wrap(l.name.clone(), semibold(11.0), t.text);
        let line = ui.painter().layout(status.0, regular(10.0), status.1, text_w);
        // Mirrored, the name and status start at the row's right end and its buttons end it on the left.
        let clip = flip_rect(rtl, r, Rect::from_min_size(pos2(r.min.x + PAD, r.min.y), vec2(text_w, r.height())));
        let x = |g: &egui::Galley| if rtl { clip.max.x - g.size().x } else { clip.min.x };
        let (name_x, line_x) = (x(&name), x(&line));
        ui.painter().with_clip_rect(clip).galley(pos2(name_x, r.min.y + 6.0), name, t.text);
        ui.painter().with_clip_rect(clip).galley(pos2(line_x, r.min.y + 23.0), line, t.text_secondary);
        ui.interact(clip, Id::unique(("asset_lib_row", &l.id)), Sense::hover()).on_hover_text(shown_path(&l.path));
        let x = Rect::from_center_size(pos2(flip_x(rtl, r, r.max.x - 24.0), r.center().y), vec2(24.0, 24.0));
        let xr = ui.interact(x, Id::unique(("asset_lib_remove", &l.id)), Sense::click()).tip(tr("Remove library from this file"));
        if xr.hovered() {
            ui.painter().rect_filled(x, CornerRadius::same(5), t.hover);
        }
        icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(x), Icon::Close, t.icon);
        if xr.clicked() {
            remove = Some(l.id.clone());
        }
        if swappable {
            let sw = Rect::from_center_size(pos2(flip_x(rtl, r, r.max.x - 52.0), r.center().y), vec2(24.0, 24.0));
            let sr = ui
                .interact(sw, Id::unique(("asset_lib_swap", &l.id)), Sense::click())
                .tip(tr("Swap library: use another library's assets of the same names"));
            if sr.hovered() {
                ui.painter().rect_filled(sw, CornerRadius::same(5), t.hover);
            }
            icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(sw), Icon::Swap, t.icon);
            swap_menu(&sr, doc, &l.id, &mut swap);
        }
    }
    let mut missing = figcraft_engine::library_swap::missing_libraries(doc).peekable();
    if missing.peek().is_some() {
        title(ui, w, tr("Missing libraries"));
    }
    for (id, assets) in missing {
        hint(ui, id);
        let labels: Vec<_> = assets.iter().map(|a| trf("{kind} {name}", &[("kind", &tr(a.kind)), ("name", &a.name)])).collect();
        hint(ui, &labels.join(", "));
        if !doc.libraries.enabled.is_empty() {
            ui.push_id(id, |ui| {
                let anchor = start_row(ui, |ui| crate::widgets::button(ui, tr("Swap library"), false, true));
                swap_menu(&anchor, doc, id, &mut swap);
            });
        }
    }
    // A file names its team libraries' servers: they are contacted only once you say so (#1097).
    let unchecked = doc.libraries.enabled.iter().any(|l| is_server_link(&l.path) && !app.session.library_allowed(&l.path));
    if unchecked {
        hint(ui, tr("This file uses team libraries on servers you haven't used here. They aren't contacted until you check them."));
        start_row(ui, |ui| {
            if crate::widgets::button(ui, tr("Check for updates"), false, true).clicked() && !crate::menus::dev_mode_refuses(app, CHECK) {
                app.run(CHECK, json!({}));
            }
        });
    }
    ui.add_space(4.0);
    let mut add = false;
    start_row(ui, |ui| {
        add = crate::widgets::button(ui, tr("Add library file…"), false, true).clicked();
    });
    ui.add_space(4.0);
    let pasted = start_row(ui, |ui| {
        crate::widgets::text_field(ui, Id::unique("asset_add_link"), "", w - PAD * 2.0, tr("Paste a team library link (a view link)"))
    });
    if let Some(link) = pasted.map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
        && !crate::menus::dev_mode_refuses(app, ADD)
    {
        app.run_background(&ui.ctx().clone(), ADD, json!({"path": link}), Box::new(|app, _, r| added(app, &r)));
    }
    if app.session.waiting_for(ADD) {
        hint(ui, tr("Fetching from the server…"));
        start_row(ui, |ui| {
            if crate::widgets::button(ui, tr("Cancel"), false, true).clicked() {
                app.cancel_background(ADD);
            }
        });
    }
    if let Some(id) = remove
        && !crate::menus::dev_mode_refuses(app, "library.remove")
    {
        app.run("library.remove", json!({"id": id}));
    }
    if let Some((from, to)) = swap
        && !crate::menus::dev_mode_refuses(app, "library.swap")
        && let Some(r) = app.run("library.swap", json!({"from": from, "to": to}))
    {
        let moved = ["components", "styles", "variables"].iter().map(|k| r[*k].as_u64().unwrap_or(0)).sum::<u64>();
        let missed = r["unmatched"].as_array().map_or(0, Vec::len);
        app.toast(if missed == 0 {
            trn("Swapped {n} assets", moved as usize, &[])
        } else {
            trn("Swapped {n} assets; {missed} had no match and still use the old library", moved as usize, &[("missed", &missed)])
        });
    }
    if add && !crate::menus::dev_mode_refuses(app, ADD) {
        app.pick_open(tr("Add library"), &["figcraft"], |app, p| {
            if let Some(r) = app.run(ADD, json!({"path": p.to_string_lossy()})) {
                added(app, &r);
            }
        });
    }
}

/// "Added the library …" after `library.add` answered `r`.
fn added(app: &mut FigApp, r: &Value) {
    app.toast(trf("Added the library \"{name}\"", &[("name", &r["name"].as_str().unwrap_or_default())]));
}

/// Tests: the components whose thumbnails are cached (for this file's assets).
#[cfg(test)]
pub(crate) fn cached_thumbnails(ctx: &egui::Context) -> Vec<NodeId> {
    let thumbs: Thumbs = ctx.data(|d| d.get_temp(Id::unique("asset_thumbs"))).unwrap_or_default();
    let mut out: Vec<NodeId> = thumbs.map.keys().filter(|(s, _)| *s == Source::Local).map(|(_, id)| *id).collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use figcraft_engine::Session;
    use serde_json::{Value, json};

    use super::{Listing, Source, build_listing};
    use crate::component_swap_default_tests::{centre, click, tree};
    use crate::layers_drag_tests::Ui;
    use crate::live_tests::{flat, texts};

    fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
    }

    /// The Assets tab of a window on `s`, read through its accessibility tree.
    fn assets(s: Session) -> Ui {
        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        u.ctx.enable_accesskit();
        u
    }

    /// Click the button named `label`; what it does happens in the click's last frame.
    fn tap(u: &mut Ui, label: &str) {
        u.frame(vec![]);
        let nodes = tree(u);
        let button = nodes.iter().find(|n| n.role() == Role::Button && n.label() == Some(label) && n.bounds().is_some()).expect(label);
        click(u, centre(button));
    }

    /// [`tap`], then a frame to settle.
    fn press(u: &mut Ui, label: &str) {
        tap(u, label);
        u.frame(vec![]);
    }

    /// `key` pressed and let go with `modifiers`.
    fn stroke(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).to_vec()
    }

    /// The mains the instances in `u`'s file link to.
    fn links(u: &Ui) -> Vec<figcraft_doc::NodeId> {
        let doc = u.app.session.doc().unwrap();
        doc.nodes()
            .filter_map(|n| match n.kind {
                figcraft_doc::NodeKind::Instance { component, .. } => Some(component),
                _ => None,
            })
            .collect()
    }

    /// A "Size options" set of "Size=Small" and "Size=Large" in `s`; its id.
    fn size_set(s: &mut Session) -> Value {
        let a = ok(s, "frame.create", json!({"name": "Size=Small", "width": 40, "height": 40}))["id"].clone();
        let b = ok(s, "frame.create", json!({"name": "Size=Large", "x": 100, "width": 80, "height": 40}))["id"].clone();
        let set = ok(s, "component.createSet", json!({"ids": [a, b]}))["id"].clone();
        ok(s, "node.set", json!({"id": set, "props": {"name": "Size options"}}));
        set
    }

    /// A file using the library `kit` publishes, saved to `path`; the file and the library's id.
    fn using(kit: &mut Session, path: &str) -> (Session, Value) {
        ok(kit, "library.publish", json!({}));
        ok(kit, "file.saveAs", json!({"path": path}));
        let mut s = Session::new();
        let lib = ok(&mut s, "library.add", json!({"path": path}))["id"].clone();
        s.libraries.load(path).unwrap();
        (s, lib)
    }

    fn republish(kit: &mut Session) {
        ok(kit, "library.publish", json!({}));
        ok(kit, "file.save", json!({}));
    }

    #[test]
    fn preview_a_variant_then_cancel_or_insert_and_undo() {
        let mut s = Session::new();
        size_set(&mut s);
        let second = s.doc().unwrap().nodes().find(|n| n.name == "Size=Large").unwrap().id;
        ok(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
        ok(
            &mut s,
            "variable.create",
            json!({"collection": "Theme", "name": "Surface", "type": "color",
            "values": {"Light": "#FFFFFF", "Dark": "#111111"}}),
        );
        ok(&mut s, "variable.bind", json!({"ids": [second], "field": "fill", "variable": "Surface"}));
        let destination = ok(&mut s, "page.add", json!({"name": "Destination"}))["id"].clone();
        ok(&mut s, "variable.setMode", json!({"ids": [destination], "collection": "Theme", "mode": "Dark"}));
        let mut u = assets(s);
        let before = u.app.session.ds().unwrap().doc.clone();
        let showing = |u: &mut Ui, label: &str| tree(u).iter().any(|n| n.role() == Role::Image && n.label() == Some(label));
        let fill = |doc: &figcraft_doc::Document, id| {
            let pix = super::thumbnail_pixmap(doc, id, 64.0).unwrap();
            let image = crate::render_worker::screen_image(&pix, doc.color_profile);
            image[(image.width() / 2, image.height() / 2)]
        };
        for action in ["Cancel", "Insert instance"] {
            press(&mut u, "Size options");
            assert!(showing(&mut u, "Size=Small"));
            let at = centre(tree(&mut u).iter().find(|n| n.role() == Role::Button && n.label() == Some("Size=Large")).unwrap());
            u.button(at, true);
            // Keep the texture upload from the release frame to sample the image the dialog displays.
            let release = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
            u.app.before_input(&u.ctx);
            let mut out = u.ctx.run_ui(egui::RawInput { events: vec![release], ..Default::default() }, |ui| u.app.ui(ui));
            // This frame bypassed the harness, so resume its clock at egui's release time.
            u.advance_clock(u.ctx.input(|i| i.time));
            let preview = u.ctx.data(|d| d.get_temp::<super::Preview>(egui::Id::unique("asset_preview"))).unwrap();
            let texture = preview.image.unwrap().id();
            let egui::ImageData::Color(image) = &out.textures_delta.set[&texture][0].image;
            let shown = image[(image.width() / 2, image.height() / 2)];
            out.textures_delta.clear();
            assert_ne!(shown, fill(&before, second), "the destination mode changes the displayed fill");
            assert!(showing(&mut u, "Size=Large"));
            assert!(std::sync::Arc::ptr_eq(&before, &u.app.session.ds().unwrap().doc));
            tap(&mut u, action);
            if action == "Cancel" {
                u.frame(vec![]);
                assert!(std::sync::Arc::ptr_eq(&before, &u.app.session.ds().unwrap().doc));
            } else {
                assert_eq!(shown, fill(u.app.session.doc().unwrap(), u.app.session.selection()[0]));
            }
        }
        assert_eq!(links(&u), [second]);
        // In the very next frame after Insert, without a click elsewhere, Undo takes it back.
        u.frame(stroke(egui::Key::Z, egui::Modifiers::COMMAND));
        assert_eq!(u.app.session.doc().unwrap().nodes().count(), before.nodes().count());
    }

    #[test]
    fn enter_on_preview_buttons_only_acts_on_the_preview() {
        use egui::accesskit::{Action, ActionRequest, TreeId};

        let mut s = Session::new();
        size_set(&mut s);
        ok(&mut s, "tool.rectangle", json!({}));
        let mut u = assets(s);
        let before = u.app.session.ds().unwrap().doc.clone();
        let large = before.nodes().find(|n| n.name == "Size=Large").unwrap().id;
        for action in ["Cancel", "Insert instance"] {
            press(&mut u, "Size options");
            press(&mut u, "Size=Large");
            let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
            let (button, _) = nodes.into_iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some(action)).unwrap();
            u.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Focus,
                target_tree: TreeId::ROOT,
                target_node: button,
                data: None,
            })]);
            u.frame(stroke(egui::Key::Enter, egui::Modifiers::NONE));
            assert!(u.ctx.data(|d| d.get_temp::<super::Preview>(egui::Id::unique("asset_preview"))).is_none());
            if action == "Insert instance" {
                assert_eq!(links(&u), [large]);
                u.frame(stroke(egui::Key::Z, egui::Modifiers::COMMAND));
            }
            assert_eq!(u.app.session.doc().unwrap(), before.as_ref());
        }
    }

    #[test]
    fn foldered_asset_button_starts_with_the_visible_name() {
        let mut s = Session::new();
        component(&mut s, "Controls/Button", "");
        let mut u = assets(s);
        assert!(tree(&mut u).iter().any(|n| n.role() == Role::Button && n.label() == Some("Button (Controls/Button)")));
    }

    /// A nested folder's heading is a named disclosure whose expanded state follows a click.
    #[test]
    fn a_nested_folder_heading_reports_its_fold_state() {
        let mut s = Session::new();
        component(&mut s, "Icons/Small/Arrow", "");
        let mut u = assets(s);
        // The folder headings: the disclosures that expand or collapse.
        let heading = |u: &mut Ui, name: &str| tree(u).into_iter().find(|n| n.label() == Some(name) && n.is_expanded().is_some());
        let expanded = |u: &mut Ui, name: &str| heading(u, name).and_then(|n| n.is_expanded());
        assert_eq!((expanded(&mut u, "Icons"), expanded(&mut u, "Small")), (Some(true), Some(true)));
        let icons = heading(&mut u, "Icons").unwrap();
        click(&mut u, centre(&icons));
        u.frame(vec![]);
        assert_eq!(expanded(&mut u, "Icons"), Some(false));
        assert_eq!(expanded(&mut u, "Small"), None, "a folded folder's subfolders leave the tree");
    }

    /// While the preview is open, F6 can't take the keyboard to the canvas and Delete can't remove
    /// the selected layer behind it: Cancel leaves the file as it was.
    #[test]
    fn the_open_preview_keeps_editor_keys_off_the_file() {
        let mut s = Session::new();
        size_set(&mut s);
        let r = ok(&mut s, "shape.rectangle", json!({"x": 300, "y": 0, "width": 40, "height": 40}))["id"].clone();
        ok(&mut s, "select.set", json!({"ids": [r]}));
        let mut u = assets(s);
        let before = u.app.session.ds().unwrap().doc.clone();
        press(&mut u, "Size options");
        for key in [egui::Key::F6, egui::Key::Delete] {
            u.frame(stroke(key, egui::Modifiers::NONE));
        }
        u.frame(vec![]);
        assert!(std::sync::Arc::ptr_eq(&before, &u.app.session.ds().unwrap().doc), "the keys reached the file");
        press(&mut u, "Cancel");
        assert!(std::sync::Arc::ptr_eq(&before, &u.app.session.ds().unwrap().doc));
    }

    /// A library set this file already uses previews and inserts the copy `library.place` places
    /// from while the library's update waits: a variant only the update adds isn't offered.
    #[test]
    fn a_library_set_with_a_pending_update_previews_its_imported_copy() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-preview-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        let set = size_set(&mut kit);
        let (mut s, lib) = using(&mut kit, &path);
        ok(&mut s, "library.place", json!({"library": lib, "component": set, "x": 0, "y": 0}));
        let huge = ok(&mut kit, "component.addVariant", json!({"ids": [set]}))["id"].clone();
        ok(&mut kit, "node.set", json!({"id": huge, "props": {"name": "Size=Huge"}}));
        republish(&mut kit);
        let newer = s.libraries.load(&path).unwrap();
        assert!(figcraft_engine::library::pending(s.doc().unwrap(), &newer).count() > 0, "the file sees the update waiting");
        let large = s.doc().unwrap().nodes().find(|n| n.name == "Size=Large").unwrap().id;
        let mut u = assets(s);
        press(&mut u, "Size options");
        let offered = |u: &mut Ui, label: &str| tree(u).iter().any(|n| n.label() == Some(label) && n.bounds().is_some());
        assert!(offered(&mut u, "Size=Large"));
        assert!(!offered(&mut u, "Size=Huge"), "the update isn't accepted, so its new variant can't be placed yet");
        press(&mut u, "Size=Large");
        press(&mut u, "Insert instance");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(links(&u).iter().filter(|c| **c == large).count(), 1, "one instance of the file's copy of the shown variant");
    }

    #[test]
    fn first_library_preview_applies_newly_imported_text_styles() {
        let mut kit = Session::new();
        size_set(&mut kit);
        let variant = kit.doc().unwrap().nodes().find(|n| n.name == "Size=Large").unwrap().id;
        let label = ok(&mut kit, "text.create", json!({"parent": variant, "text": "Large"}))["id"].clone();
        let style = ok(&mut kit, "style.create", json!({"name": "Label", "type": "text", "value": {"fontSize": 18}}))["id"].clone();
        ok(&mut kit, "style.apply", json!({"id": label, "style": style}));
        ok(&mut kit, "node.set", json!({"id": label, "props": {"fontSize": 30}}));
        let lib = ok(&mut kit, "library.publish", json!({}))["id"].as_str().unwrap().to_owned();
        let publication = kit.doc().unwrap().published.clone().unwrap();
        let label_size = |doc: &figcraft_doc::Document, root| {
            let label = doc.node(root).unwrap().children.iter().find_map(|id| doc.node(*id)?.kind.text()).unwrap();
            label.style_at(0).font_size
        };
        assert_eq!(label_size(&publication.doc, variant), 30.0);
        let path = "figcraft://library.test/variant-preview";
        let mut s = Session::new();
        s.libraries.insert(path, Ok(publication));
        ok(&mut s, "library.add", json!({"path": path}));
        let (preview, shown) = super::preview_instance(&s, &super::Source::Library(lib.clone()), variant).unwrap();
        assert!(s.doc().unwrap().libraries.styles.is_empty());
        let placed = ok(&mut s, "library.place", json!({"library": lib, "component": variant}));
        let instance = figcraft_engine::params::id_of(&placed["id"]).unwrap();
        let doc = s.doc().unwrap();
        assert_eq!(label_size(doc, instance), 18.0);
        assert_eq!(label_size(&preview, shown), label_size(doc, instance));
        let rendered = super::thumbnail_pixmap(doc, instance, 128.0).unwrap();
        assert_eq!(super::thumbnail_pixmap(&preview, shown, 128.0).unwrap().data(), rendered.data());
    }

    #[test]
    fn switching_files_closes_a_shared_library_preview() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-preview-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        size_set(&mut kit);
        let (mut s, _) = using(&mut kit, &path);
        ok(&mut s, "file.new", json!({}));
        ok(&mut s, "library.add", json!({"path": path}));
        ok(&mut s, "doc.switch", json!({"index": 0}));
        let mut u = assets(s);
        press(&mut u, "Size options");
        press(&mut u, "Size=Large");
        ok(&mut u.app.session, "doc.switch", json!({"index": 1}));
        assert!(!tree(&mut u).iter().any(|n| n.label() == Some("Insert instance")));
        assert!(links(&u).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn withdrawing_an_imported_set_closes_its_library_preview() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-preview-withdraw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        let set = size_set(&mut kit);
        component(&mut kit, "Badge", "");
        let (mut s, lib) = using(&mut kit, &path);
        ok(&mut s, "library.place", json!({"library": lib, "component": set, "x": 0, "y": 0}));
        let mut u = assets(s);
        press(&mut u, "Size options");
        press(&mut u, "Size=Large");
        let before = u.app.session.ds().unwrap().doc.clone();
        ok(&mut kit, "component.hideWhenPublishing", json!({"ids": [set], "on": true}));
        republish(&mut kit);
        u.app.session.libraries.load(&path).unwrap();
        assert!(!tree(&mut u).iter().any(|n| n.label() == Some("Insert instance")));
        assert!(std::sync::Arc::ptr_eq(&before, &u.app.session.ds().unwrap().doc));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refresh that reads the same publication again keeps the preview and its choice.
    #[test]
    fn rereading_an_unchanged_library_keeps_the_preview_open() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-preview-reread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        size_set(&mut kit);
        let (s, _) = using(&mut kit, &path);
        let mut u = assets(s);
        press(&mut u, "Size options");
        press(&mut u, "Size=Large");
        let before = u.app.session.libraries.load(&path).unwrap();
        std::fs::write(&path, std::fs::read(&path).unwrap()).unwrap();
        let after = u.app.session.libraries.load(&path).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&before, &after), "the same file is read again");
        u.frame(vec![]);
        assert!(tree(&mut u).iter().any(|n| n.role() == Role::Image && n.label() == Some("Size=Large")), "still showing the chosen variant");
        press(&mut u, "Insert instance");
        let _ = std::fs::remove_dir_all(&dir);
        let doc = u.app.session.doc().unwrap();
        let names: Vec<&str> = links(&u).iter().filter_map(|c| doc.node(*c)).map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["Size=Large"]);
    }

    /// A refresh that reads a new publication closes the open preview with a word why, and inserts
    /// nothing.
    #[test]
    fn a_refresh_with_new_content_closes_the_preview_and_says_so() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-preview-refresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        let set = size_set(&mut kit);
        let (s, _) = using(&mut kit, &path);
        let mut u = assets(s);
        press(&mut u, "Size options");
        ok(&mut kit, "node.set", json!({"id": set, "props": {"name": "Sizes"}}));
        republish(&mut kit);
        u.app.session.libraries.load(&path).unwrap();
        u.frame(vec![]);
        let _ = std::fs::remove_dir_all(&dir);
        let toast = u.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(toast.contains("Open it again"), "{toast:?}");
        assert!(!tree(&mut u).iter().any(|n| n.label() == Some("Insert instance")), "the preview closed");
        assert!(links(&u).is_empty());
    }

    /// A library published again while its preview is open places nothing the user didn't see:
    /// Insert says so, and the preview opened again shows and places the new version.
    #[test]
    fn a_library_published_again_under_an_open_preview_places_nothing_unseen() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-preview-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        let set = size_set(&mut kit);
        let (s, _) = using(&mut kit, &path);
        let mut u = assets(s);
        press(&mut u, "Size options");
        ok(&mut kit, "node.set", json!({"id": set, "props": {"name": "Sizes"}}));
        republish(&mut kit);
        press(&mut u, "Insert instance");
        assert!(links(&u).is_empty(), "nothing is placed from a version the preview didn't show");
        assert!(u.app.ui.toast.is_some(), "the user is told why");
        press(&mut u, "Sizes");
        press(&mut u, "Insert instance");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(links(&u).len(), 1);
    }

    /// The preview takes its orientation from the destination, even when the main is in a turned frame.
    #[test]
    fn a_variant_previews_with_the_destination_orientation() {
        let mut s = Session::new();
        let a = ok(&mut s, "frame.create", json!({"name": "Size=Wide", "width": 80, "height": 10}))["id"].clone();
        let b = ok(&mut s, "frame.create", json!({"name": "Size=Narrow", "y": 50, "width": 10, "height": 10}))["id"].clone();
        let set = ok(&mut s, "component.createSet", json!({"ids": [a, b]}))["id"].clone();
        let holder = ok(&mut s, "object.frameSelection", json!({"ids": [set]}))["id"].clone();
        ok(&mut s, "node.set", json!({"id": holder, "props": {"rotation": 45}}));
        let doc = s.doc().unwrap();
        let wide = doc.nodes().find(|n| n.name == "Size=Wide").unwrap().id;
        s.ds_mut().unwrap().view.cx = 500.0;
        let shape = |d: &figcraft_doc::Document, id| {
            let p = super::thumbnail_pixmap(d, id, 64.0).unwrap();
            p.width() as f32 / p.height() as f32
        };
        assert!(shape(s.doc().unwrap(), wide) < 2.0, "turned on the page, its bounds are near square");
        let (preview, instance) = super::preview_instance(&s, &super::Source::Local, wide).unwrap();
        assert!(shape(&preview, instance) > 4.0, "upright, it is as wide as it is drawn");

        let frame = ok(&mut s, "frame.create", json!({"x": 500, "width": 200, "height": 200}))["id"].clone();
        ok(&mut s, "node.set", json!({"id": frame, "props": {"rotation": 45}}));
        let center = s.doc().unwrap().world_bounds(figcraft_engine::params::id_of(&frame).unwrap()).unwrap().center();
        let view = &mut s.ds_mut().unwrap().view;
        (view.cx, view.cy) = (center.x, center.y);
        let (preview, shown) = super::preview_instance(&s, &super::Source::Local, wide).unwrap();
        let placed = ok(&mut s, "instance.place", json!({"component": wide, "x": center.x, "y": center.y}));
        assert_eq!(placed["parent"], frame);
        let instance = figcraft_engine::params::id_of(&placed["id"]).unwrap();
        assert!(shape(&preview, shown) < 2.0);
        assert_eq!(shape(&preview, shown), shape(s.doc().unwrap(), instance));
    }

    /// A component named `name` whose description is `description`.
    fn component(s: &mut Session, name: &str, description: &str) -> Value {
        let f = ok(s, "frame.create", json!({"width": 40, "height": 40, "name": name}))["id"].clone();
        let c = ok(s, "component.create", json!({"ids": [f]}))["id"].clone();
        ok(s, "node.set", json!({"id": c, "props": {"description": description}}));
        c
    }

    /// The names of the local and library components search `q` lists.
    fn found(u: &Ui, q: &str) -> (Vec<String>, Vec<String>) {
        let doc = u.app.session.doc().unwrap();
        let l = build_listing(&u.app, doc, q, None, (0, 0, q.to_string(), None, 0));
        let names = |f: &[super::Folder]| f.iter().flat_map(|f| f.tiles.iter().map(|t| t.name.clone())).collect();
        (names(&l.local), l.libraries.iter().flat_map(|s| names(&s.tiles)).collect())
    }

    /// The listing the panel last cached.
    fn listing(u: &Ui) -> std::sync::Arc<Listing> {
        u.ctx.data(|d| d.get_temp::<std::sync::Arc<Listing>>(egui::Id::unique("asset_listing"))).expect("a cached listing")
    }

    /// The library of each component `l` lists, and how many local components it lists.
    fn sources(l: &Listing) -> (Vec<String>, usize) {
        let libs = l.libraries.iter().flat_map(|s| s.tiles.iter().flat_map(|f| f.tiles.iter().map(|_| s.id.clone()))).collect();
        (libs, l.local.iter().map(|f| f.tiles.len()).sum())
    }

    /// The texts the next frame draws.
    fn shown(u: &mut Ui) -> Vec<(String, egui::Pos2, egui::Vec2)> {
        texts(&flat(&u.frame_output(vec![]).shapes))
    }

    /// The middle of the leftmost `label` in `t` (menu rows pad their text with spaces).
    fn text_centre(t: &[(String, egui::Pos2, egui::Vec2)], label: &str) -> egui::Pos2 {
        t.iter()
            .filter(|(s, _, _)| s.trim() == label)
            .min_by(|a, b| a.1.x.total_cmp(&b.1.x))
            .map(|(_, p, size)| *p + *size / 2.0)
            .unwrap_or_else(|| panic!("{label} is not shown: {t:?}"))
    }

    /// Click the text `label` where the next frame draws it.
    fn click_text(u: &mut Ui, label: &str) {
        let t = shown(u);
        click(u, text_centre(&t, label));
    }

    #[test]
    fn same_named_files_are_told_apart_by_their_folders() {
        let others = ["C:\\work\\one\\kit.figcraft".to_string(), "/home/a/b/two/kit.figcraft".to_string()];
        assert_eq!(super::distinct_ending("/home/a/c/two/kit.figcraft", &others), "c/two/kit.figcraft");
        assert_eq!(super::distinct_ending("D:\\x\\card.figcraft", &others), "card.figcraft", "the file name alone when it differs");
    }

    /// Through the panel: two libraries with the same name and file name, in different folders,
    /// both publish Badge. Choosing the second (told apart by its folder) and searching lists and
    /// inserts its Badge alone; going back to all libraries with the search kept lists both
    /// again, and both stay enabled.
    #[test]
    fn a_chosen_library_alone_lists_and_inserts_its_search_matches() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-library-filter-{}", std::process::id()));
        let mut s = Session::new();
        component(&mut s, "Badge", "");
        let mut ids = Vec::new();
        for kit in ["one", "two"] {
            std::fs::create_dir_all(dir.join(kit)).unwrap();
            let path = dir.join(kit).join("kit.figcraft").to_string_lossy().into_owned();
            let mut k = Session::new();
            component(&mut k, "Badge", "");
            ids.push(ok(&mut k, "library.publish", json!({}))["id"].as_str().unwrap().to_string());
            ok(&mut k, "file.saveAs", json!({"path": path}));
            ok(&mut s, "library.add", json!({"path": path}));
            s.libraries.load(&path).unwrap();
        }
        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        assert_ne!(ids[0], ids[1]);
        let enabled = &u.app.session.doc().unwrap().libraries.enabled;
        assert_eq!(enabled[0].name, enabled[1].name, "the libraries share a name");
        let second_label = format!("{} (two/kit.figcraft)", enabled[1].name);

        // Where the dropdown is (its label may later be shortened to fit).
        let dropdown = text_centre(&shown(&mut u), "All libraries");
        click(&mut u, dropdown);
        click_text(&mut u, &second_label);
        click_text(&mut u, "Search assets");
        u.frame(vec![egui::Event::Text("Badge".into())]);
        let t = shown(&mut u);
        let l = listing(&u);
        assert_eq!((l.key.2.as_str(), &l.key.3), ("badge", &Some(Source::Library(ids[1].clone()))), "searching the second library");
        assert_eq!(sources(&l), (vec![ids[1].clone()], 0), "only the second library's Badge");
        // Result tiles are below the source dropdown; the search field also paints "Badge".
        let mut tiles = t.iter().filter(|(s, p, _)| s == "Badge" && p.x < 320.0 && p.y > dropdown.y);
        let (_, pos, size) = tiles.next().expect("a Badge tile below the dropdown");
        assert!(tiles.next().is_none(), "only one Badge tile shows: {t:?}");
        let before = u.app.session.ds().unwrap().doc.clone();
        click(&mut u, *pos + *size / 2.0 - egui::vec2(0.0, 30.0));
        let ds = u.app.session.ds().unwrap();
        let placed = ds.selection.first().copied().filter(|i| before.node(*i).is_none()).expect("the click inserts a new layer and selects it");
        let Some(figcraft_doc::NodeKind::Instance { component, .. }) = ds.doc.node(placed).map(|n| &n.kind) else { panic!("not an instance") };
        let from = ds.doc.libraries.components.iter().find(|c| c.root == *component).map(|c| c.library.clone());
        assert_eq!(from, Some(ids[1].clone()), "an instance of the second library's Badge");

        click(&mut u, dropdown);
        click_text(&mut u, "All libraries");
        u.frame(vec![]);
        let l = listing(&u);
        assert_eq!((l.key.2.as_str(), &l.key.3), ("badge", &None), "the search is kept");
        let (libs, local) = sources(&l);
        assert!(ids.iter().all(|i| libs.contains(i)) && local == 1, "both libraries and this file again: {libs:?} {local}");
        assert_eq!(u.app.session.doc().unwrap().libraries.enabled.len(), 2, "both stay enabled");
        // Placing reads the library file again, so it is removed only at the end.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hidden_components_share_one_section_across_pages_and_restore_individually() {
        let dir = std::env::temp_dir().join(format!("figcraft-hidden-assets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        let button = component(&mut kit, "Button", "Cross-page kit");
        ok(&mut kit, "component.hideWhenPublishing", json!({"ids": [button], "on": true}));
        let page = ok(&mut kit, "page.add", json!({"name": "Cards"}));
        ok(&mut kit, "page.select", json!({"id": page["id"]}));
        let card = component(&mut kit, ".Kit/Card", "Cross-page kit");
        ok(&mut kit, "file.saveAs", json!({"path": path}));
        let mut u = Ui::new(kit);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        let rows = |u: &mut Ui| {
            texts(&flat(&u.frame_output(vec![]).shapes)).into_iter().filter(|(_, p, _)| p.x < 240.0).map(|(t, ..)| t).collect::<Vec<_>>()
        };
        let names = rows(&mut u);
        assert!(names.windows(3).any(|w| w == ["Hidden", ".Button", ".Kit/Card"]), "{names:?}");
        assert_eq!(found(&u, "card").0, [".Kit/Card"]);

        u.ctx.enable_accesskit();
        let expanded = |u: &mut Ui| {
            crate::plugins_browse_tests::named(u, "Hidden")
                .into_iter()
                .find(|n| n.role() == egui::accesskit::Role::Button)
                .and_then(|n| n.is_expanded())
        };
        assert_eq!(expanded(&mut u), Some(true));
        click_text(&mut u, "Hidden");
        assert_eq!(expanded(&mut u), Some(false));
        let hide = |u: &mut Ui, id: &Value, on: bool| {
            ok(&mut u.app.session, "component.hideWhenPublishing", json!({"ids": [id], "on": on}));
            u.frame(vec![]);
        };
        u.app.ui.libraries = true;
        let names = rows(&mut u);
        assert_eq!(names.iter().filter(|t| *t == "Hidden").count(), 1);
        assert!(!names.iter().any(|t| t == "Components"));
        // Choices made in one section don't survive a trip to the other and back, made while
        // the form is not drawn: the card's opt-in and the button's opt-out both go.
        click_text(&mut u, ".Kit/Card");
        hide(&mut u, &button, false);
        click_text(&mut u, "Button");
        u.app.ui.libraries = false;
        for (id, there) in [(&button, true), (&card, false)] {
            hide(&mut u, id, there);
            hide(&mut u, id, !there);
        }
        u.app.ui.libraries = true;
        let names = rows(&mut u);
        assert!(names.windows(4).any(|w| w == ["Components", "Button", "Hidden", ".Kit/Card"]), "{names:?}");
        click_text(&mut u, "Publish");
        for id in [button, card] {
            ok(&mut u.app.session, "instance.place", json!({"component": id, "x": 10, "y": 20}));
        }
        let mut consumer = Session::new();
        ok(&mut consumer, "library.add", json!({"path": path}));
        consumer.libraries.load(&path).unwrap();
        let consumer = Ui::new(consumer);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found(&consumer, "cross-page kit").1, ["Button"]);
    }

    #[test]
    fn hidden_component_in_another_file_preserves_publish_choices() {
        let mut s = Session::new();
        let excluded = component(&mut s, "Card", "Tab isolation kit");
        component(&mut s, "Button", "Tab isolation kit");
        let path = std::env::temp_dir().join(format!("figcraft-hidden-other-file-{}.figcraft", std::process::id()));
        ok(&mut s, "file.saveAs", json!({"path": path}));
        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        u.app.ui.libraries = true;
        click_text(&mut u, "Card");

        ok(&mut u.app.session, "file.new", json!({"name": "Other"}));
        assert_eq!(component(&mut u.app.session, ".Private", ""), excluded);
        u.frame(vec![]);
        ok(&mut u.app.session, "doc.switch", json!({"index": 0}));
        click_text(&mut u, "Publish");

        let mut consumer = Session::new();
        ok(&mut consumer, "library.add", json!({"path": path}));
        consumer.libraries.load(path.to_str().unwrap()).unwrap();
        assert_eq!(found(&Ui::new(consumer), "tab isolation kit").1, ["Button"]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn nested_set_drop_highlights_and_swaps_the_icon_inside_another_variant() {
        use egui::{Event, Id, Modifiers, PointerButton};
        use figcraft_doc::{NodeId, NodeKind};

        let mut s = Session::new();
        let create = |s: &mut Session, cmd, params| NodeId(ok(s, cmd, params)["id"].as_u64().unwrap());
        let frame = |s: &mut Session, x| create(s, "frame.create", json!({"x": x, "y": 100, "width": 40, "height": 40}));
        let frames = [100, 200, 300].map(|x| frame(&mut s, x));
        let set = create(&mut s, "component.createSet", json!({"ids": frames}));
        let [a, b, c]: [NodeId; 3] = s.doc().unwrap().node(set).unwrap().children[..].try_into().unwrap();
        let icon_frame = frame(&mut s, 400);
        let icon_main = create(&mut s, "component.create", json!({"ids": [icon_frame]}));
        let instance = |s: &mut Session, main, parent| create(s, "instance.create", json!({"component": main, "parent": parent, "x": 0, "y": 0}));
        let source_icon = instance(&mut s, icon_main, c);
        let card = instance(&mut s, c, b);
        let doc = s.doc().unwrap();
        let icon = doc.node(card).unwrap().children.iter().copied().find(|id| doc.node(*id).unwrap().source == Some(source_icon)).unwrap();
        let center = doc.world_bounds(icon).unwrap().center();

        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        u.frame(vec![]);
        let tile = u.ctx.read_response(Id::unique(("asset", super::Source::Local, set.0))).unwrap().rect.center();
        let target = u.app.to_screen(center.x, center.y);
        u.drag_to(tile, target);
        let modifiers = Modifiers::ALT | Modifiers::COMMAND;
        u.frame_with(vec![Event::PointerMoved(target)], modifiers);
        assert_eq!(u.app.session.tool.overlay.swap_target, Some(icon));
        u.frame_with(vec![Event::PointerButton { pos: target, button: PointerButton::Primary, pressed: false, modifiers }], modifiers);

        let check = |s: &Session, expected| {
            let doc = s.doc().unwrap();
            for (id, parent, main) in [(card, b, c), (icon, card, expected), (source_icon, c, icon_main)] {
                let n = doc.node(id).unwrap();
                assert_eq!(n.parent, Some(parent));
                assert!(matches!(n.kind, NodeKind::Instance { component, .. } if component == main));
            }
        };
        check(&u.app.session, a);
        u.app.session.undo().unwrap();
        check(&u.app.session, icon_main);
    }

    #[test]
    fn publish_review_wraps_the_complete_origin_inside_the_assets_panel() {
        let library = "Product Design System for Customer Applications";
        let name = "Navigation / Primary Button with Leading Icon";
        let mut s = Session::new();
        ok(&mut s, "file.new", json!({"name": library}));
        let main = component(&mut s, name, "");
        ok(&mut s, "library.publish", json!({}));
        ok(&mut s, "edit.cut", json!({"ids": [main]}));
        ok(&mut s, "file.new", json!({"name": "Destination"}));
        ok(&mut s, "edit.paste", json!({}));
        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        u.app.ui.libraries = true;
        let shapes = flat(&u.frame_output(vec![]).shapes);
        let origin = format!("Moved from {name} in {library}");
        let label = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == origin => Some(t),
                _ => None,
            })
            .expect("the complete source component and library names");
        assert!(label.galley.rows.len() > 1 && !label.galley.elided);
        let right = u.app.canvas.rect.left();
        assert!(label.pos.x >= right - crate::PANEL_DEFAULT && label.pos.x + label.galley.size().x <= right);
    }

    #[test]
    fn missing_library_can_swap_to_the_only_enabled_library() {
        use crate::export_preview_tests::{click, labelled};

        let dir = std::env::temp_dir().join(format!("figcraft-assets-recovery-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new();
        for title in ["Original", "Replacement"] {
            let path = dir.join(format!("{title}.figcraft"));
            let mut kit = Session::new();
            ok(&mut kit, "file.rename", json!({"name": title}));
            component(&mut kit, "Button", "");
            if title == "Original" {
                component(&mut kit, "Card", "");
            }
            let id = ok(&mut kit, "library.publish", json!({}))["id"].clone();
            ok(&mut kit, "file.saveAs", json!({"path": path}));
            ok(&mut s, "library.add", json!({"path": path}));
            if title == "Original" {
                for name in ["Button", "Card"] {
                    ok(&mut s, "library.place", json!({"library": id, "component": name}));
                }
                ok(&mut s, "library.remove", json!({"id": id}));
                let design = dir.join("design.figcraft");
                ok(&mut s, "file.saveAs", json!({"path": design}));
                s = Session::empty();
                ok(&mut s, "file.open", json!({"path": design}));
            }
        }
        let before = s.doc().unwrap().libraries.clone();
        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        u.app.ui.libraries = true;
        let at = |u: &mut Ui, label: &str| labelled(u).into_iter().find(|(text, _)| text == label).unwrap_or_else(|| panic!("missing {label}")).1;
        let button = at(&mut u, "Swap library");
        click(&mut u, button);
        let target = at(&mut u, "Swap to Replacement");
        click(&mut u, target);
        at(&mut u, "Component Card");
        u.app.session.undo().unwrap();
        assert_eq!(u.app.session.doc().unwrap().libraries, before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn search_finds_components_by_a_keyword_only_in_their_description() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-description-search-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
        let mut kit = Session::new();
        component(&mut kit, "Kit button", "Use for the Zorblax checkout flow");
        component(&mut kit, "Kit card", "Holds a summary");
        ok(&mut kit, "library.publish", json!({}));
        ok(&mut kit, "file.saveAs", json!({"path": path}));
        let mut s = Session::new();
        let local = component(&mut s, "Local button", "Primary action, zorblax variant");
        component(&mut s, "Local card", "Holds a summary");
        ok(&mut s, "library.add", json!({"path": path}));
        s.libraries.load(&path).unwrap();
        let mut u = Ui::new(s);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(found(&u, "zorblax"), (vec!["Local button".to_string()], vec!["Kit button".to_string()]));
        let (all_local, all_kit) = found(&u, "");
        assert!(all_local.len() == 2 && all_kit.iter().any(|n| n == "Kit card"), "an empty search lists everything: {all_local:?} {all_kit:?}");

        ok(&mut u.app.session, "node.set", json!({"id": local, "props": {"description": "Primary action"}}));
        assert_eq!(found(&u, "zorblax"), (vec![], vec!["Kit button".to_string()]), "only the local result goes");
    }

    /// The headings (indented by depth) and tile labels `list` shows with the folders keyed by
    /// `closed` folded away.
    fn shown_rows(list: &[super::Folder], closed: &[&str]) -> Vec<String> {
        let closed: Vec<_> = closed
            .iter()
            .map(|p| {
                let path: Vec<_> = p.split('/').collect();
                let folder =
                    list.iter().find(|f| f.path.iter().map(String::as_str).take(path.len()).eq(path.iter().copied())).expect("folder exists");
                folder.keys[path.len() - 1]
            })
            .collect();
        super::tree_rows(list, |k| !closed.contains(&k))
            .into_iter()
            .flat_map(|r| match r {
                super::Row::Heading { name, depth, .. } => vec![format!("{}{name}", "  ".repeat(depth))],
                super::Row::Tiles(t) => t.iter().map(|t| t.label.clone()).collect(),
            })
            .collect()
    }

    #[test]
    fn folders_nest_and_fold_one_level_at_a_time() {
        let mut kit = Session::new();
        ok(&mut kit, "page.rename", json!({"name": "Page 1"}));
        let frame = |s: &mut Session, parent: &Value, name: &str| {
            ok(s, "frame.create", json!({"parent": parent, "width": 40, "height": 40, "name": name}))["id"].clone()
        };
        let page = json!(kit.page().unwrap());
        let icons = frame(&mut kit, &page, "Icons");
        let small = frame(&mut kit, &icons, "Small");
        let large = frame(&mut kit, &icons, "Large");
        let place = |s: &mut Session, parent: &Value, name: &str| {
            let id = frame(s, parent, name);
            ok(s, "component.create", json!({"ids": [id]}));
        };
        place(&mut kit, &icons, "Logo");
        place(&mut kit, &small, "Arrow");
        place(&mut kit, &small, "Check");
        place(&mut kit, &large, "Star");
        let page = ok(&mut kit, "page.add", json!({"name": "Page 2"}))["id"].clone();
        let controls = frame(&mut kit, &page, "Controls");
        place(&mut kit, &controls, "Button");

        let path = std::env::temp_dir().join(format!("figcraft-folders-{}.figcraft", std::process::id()));
        let id = ok(&mut kit, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
        ok(&mut kit, "file.saveAs", json!({"path": path}));
        let mut s = Session::new();
        ok(&mut s, "library.add", json!({"path": path}));
        s.libraries.load(path.to_str().unwrap()).unwrap();
        let u = Ui::new(s);
        let listing = build_listing(&u.app, u.app.session.doc().unwrap(), "", Some(&Source::Library(id)), (0, 0, String::new(), None, 0));
        std::fs::remove_file(path).unwrap();
        let list = &listing.libraries[0].tiles;
        assert_eq!(
            shown_rows(list, &[]),
            ["Page 1", "  Icons", "Logo", "    Large", "Star", "    Small", "Arrow", "Check", "Page 2", "  Controls", "Button"],
            "each folder heads its subfolders once"
        );
        assert_eq!(
            shown_rows(list, &["Page 1/Icons", "Page 1/Icons/Large"]),
            ["Page 1", "  Icons", "Page 2", "  Controls", "Button"],
            "folding Icons hides both its branches, and Controls stays"
        );
        assert_eq!(
            shown_rows(list, &["Page 1/Icons/Large"]),
            ["Page 1", "  Icons", "Logo", "    Large", "    Small", "Arrow", "Check", "Page 2", "  Controls", "Button"],
            "Small opens while Large stays folded"
        );
    }

    #[test]
    fn similarly_named_folders_fold_independently() {
        let mut s = Session::new();
        for name in ["Icons/Large/A", "icons/Middle/B", "Icons/Small/C", "Icons\0Large/D"] {
            component(&mut s, name, "");
        }
        let u = Ui::new(s);
        let doc = u.app.session.doc().unwrap();
        let page = &doc.node(doc.pages[0]).unwrap().name;
        let l = build_listing(&u.app, doc, "", Some(&Source::Local), (0, 0, String::new(), None, 0));
        assert_eq!(
            shown_rows(&l.local, &[&format!("{page}/Icons/Large")])[1..],
            ["  Icons", "    Large", "    Small", "C", "  icons", "    Middle", "B", "  Icons\0Large", "D"]
        );
    }

    #[test]
    fn deep_folder_heading_fits_the_sidebar() {
        let ctx = egui::Context::default();
        let mut row = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            super::fold_title(ui, 240.0, "Leaf", false, Some(24));
            row = ui.min_rect();
        });
        output.textures_delta.clear();
        let shapes = flat(&output.shapes);
        let (_, pos, size) = texts(&shapes).into_iter().find(|(name, _, _)| name == "Leaf").unwrap();
        assert!(pos.x + size.x <= row.left() + 240.0);
        assert!(shapes.iter().any(|shape| {
            let r = shape.visual_bounding_rect();
            !matches!(shape, egui::Shape::Text(_)) && r.is_positive() && r.width() < 16.0 && r.left() >= row.left() && r.right() < pos.x
        }));
    }

    /// The texture the panel shows for the local component `id`.
    fn local_thumb(u: &Ui, id: figcraft_doc::NodeId) -> Option<egui::TextureId> {
        let thumbs: super::Thumbs = u.ctx.data(|d| d.get_temp(egui::Id::unique("asset_thumbs"))).unwrap_or_default();
        thumbs.map.get(&(super::Source::Local, id)).cloned().flatten().map(|t| t.id())
    }

    /// The revision the panel's cached listing was built for.
    fn listed_revision(u: &Ui) -> u64 {
        u.ctx.data(|d| d.get_temp::<std::sync::Arc<super::Listing>>(egui::Id::unique("asset_listing"))).expect("a cached listing").key.1
    }

    /// Two saved files open with equal revisions, search and libraries whose components share a
    /// node id: each file in front lists, draws and places its own component in the first frame
    /// after the switch.
    #[test]
    fn switching_files_shows_and_places_the_front_files_components() {
        let dir = std::env::temp_dir().join(format!("figcraft-asset-tab-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ids = Vec::new();
        let mut s = Session::new();
        for (file, name) in [("first.figcraft", "First button"), ("second.figcraft", "Second button")] {
            let path = dir.join(file).to_string_lossy().into_owned();
            let mut f = Session::new();
            ids.push(component(&mut f, name, ""));
            ok(&mut f, "file.saveAs", json!({"path": path}));
            ok(&mut s, "file.open", json!({"path": path}));
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ids[0], ids[1], "the files reuse a node id");
        let id = figcraft_doc::NodeId(ids[0].as_u64().unwrap());
        let tab = |s: &Session, file: &str| s.docs.iter().position(|d| d.path.as_deref().is_some_and(|p| p.ends_with(file))).expect(file);
        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        u.frame(vec![]);
        let mut last_thumb = local_thumb(&u, id);
        for (file, shown, other) in [("first.figcraft", "First button", "Second button"), ("second.figcraft", "Second button", "First button")] {
            let index = tab(&u.app.session, file);
            // Opening and editing bump revisions differently: give the incoming file the revision
            // the outgoing listing was built for, so only the file tells the two apart.
            let revision = listed_revision(&u);
            ok(&mut u.app.session, "doc.switch", json!({"index": index}));
            u.app.session.docs[index].revision = revision;
            let shapes = u.frame_output(vec![]).shapes;
            assert_eq!(listed_revision(&u), revision, "the switch keeps the revision");
            let panel: Vec<_> = texts(&flat(&shapes)).into_iter().filter(|(_, p, _)| p.x < 320.0).collect();
            assert!(!panel.iter().any(|(t, _, _)| t == other), "{other} is not in front: {panel:?}");
            // The leftmost: the tile's name, not the component's label on the canvas.
            let tile =
                panel.iter().filter(|(t, _, _)| t == shown).min_by(|a, b| a.1.x.total_cmp(&b.1.x)).map(|(_, p, size)| *p + *size / 2.0).expect(shown);
            let thumb = local_thumb(&u, id);
            assert!(thumb.is_some() && thumb != last_thumb, "{shown} draws its own thumbnail");
            last_thumb = thumb;
            // The thumbnail, above the name.
            let before = u.app.session.ds().unwrap().doc.clone();
            click(&mut u, tile - egui::vec2(0.0, 30.0));
            let ds = u.app.session.ds().unwrap();
            let placed = ds.selection.first().copied().filter(|i| before.node(*i).is_none()).expect("the click inserts a new layer and selects it");
            let main = match ds.doc.node(placed).map(|n| &n.kind) {
                Some(figcraft_doc::NodeKind::Instance { component, .. }) => *component,
                kind => panic!("the click inserts an instance, not {kind:?}"),
            };
            assert_eq!(main, id);
            assert_eq!(ds.doc.node(main).map(|n| n.name.as_str()), Some(shown), "the instance is of the front file's component");
            // The listing catches up with the placement before the next switch.
            u.frame(vec![]);
        }
    }
}
