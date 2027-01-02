//! Import of the public REST API file JSON: the response of `GET /v1/files/:key` (a `document`
//! with `CANVAS` pages, plus `components`, `componentSets` and `styles` metadata) and of
//! `GET /v1/files/:key/nodes` (a `nodes` map of such entries).
//!
//! The mapping follows the published REST API reference only. Pages, the layer tree, geometry
//! (`relativeTransform`, else `absoluteBoundingBox` + `rotation`), paints, strokes, effects,
//! corners, constraints, auto layout, layout grids, export settings, text with styled runs,
//! vectors from `fillGeometry` / `strokeGeometry`, components, component sets, instances and
//! component properties (slots included) are imported. Image fills keep their `imageRef` as the
//! image key and show a missing-image placeholder unless an [`ImageResolver`] supplies the bytes (nothing is fetched).
//! Prototyping comes along: interactions (triggers, actions, transitions, easing), flows,
//! scrolling and the prototype device. Variables come from the local variables response
//! (`GET /v1/files/:key/variables/local`), embedded next to the file JSON or passed separately
//! ([`import_with`]); layers' `boundVariables` and `explicitVariableModes` link to them.
//! Anything unknown is skipped and reported in the warning list; malformed input never panics.
//!
//! Instances come out with their own layers as the file lists them. Linking those layers to the
//! main component's (`source`) and deriving overrides is left to the caller (the engine does it
//! after loading), since that needs the component model. The private .fig entry point additionally
//! preserves explicit GUID/expansion provenance before the engine derives overrides.

#[cfg(test)]
mod blur_tests;
#[cfg(test)]
mod conditional_tests;
pub(crate) mod connector_path;
#[cfg(test)]
mod effects_tests;
mod fig_sources;
#[cfg(test)]
mod gamepad_tests;
#[cfg(test)]
mod grid_track_tests;
#[cfg(test)]
mod import_regression_tests;
#[cfg(test)]
mod library_key_tests;
#[cfg(test)]
mod pattern_tests;
pub(crate) mod props;
mod renditions;
pub use renditions::SourceRenditions;
pub(crate) mod proto;
#[cfg(test)]
mod proto_variable_tests;
#[cfg(test)]
pub(crate) mod slot_tests;
#[cfg(test)]
mod tests;
mod text;
#[cfg(test)]
mod text_position_tests;
mod variables;
#[cfg(test)]
mod video_tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use figcraft_doc::color::{ImageFilterModel, Paint, PaintKind};
use figcraft_doc::geom::{Affine, BezPath, Rect, Shape};
use figcraft_doc::proto::Flow;
use figcraft_doc::{
    BoolOp, Document, ImageData, LayoutMode, Node, NodeId, NodeKind, PropDef, Style, StyleKind, VariableType, VectorNetwork, WindingRule,
};
use serde_json::Value;

use crate::FormatError;
use props::{MAX_COORD, MAX_SIZE, clip_str, flag, list, num, text};
pub use variables::export as export_variables;

/// Most layers imported from one file. The `.fig` import sets its own, from the file's size.
pub const MAX_NODES: usize = 200_000;
/// Deepest layer nesting followed.
const MAX_DEPTH: usize = 256;
/// The `.fig` mapping's private handoffs, read only by the `.fig` import ([`import_with_networks`]).
pub(crate) use craft_fig::rest::{FIG_CAPPED_MAINS_FIELD, FIG_LIBRARY_CONTEXTS_FIELD, FIG_SOURCE_FIELD};
/// The `.fig` mapping's handoff naming the shared paint style a vector region's fills come from
/// (an id of `styleDefinitions`), next to the region's `_figRegionFills`.
pub(crate) const FIG_REGION_FILL_STYLE: &str = "_figRegionFillStyle";
/// Longest SVG path string read from one geometry entry.
const MAX_PATH_BYTES: usize = 4 << 20;
/// Most path elements in one vector.
const MAX_PATH_ELEMENTS: usize = 200_000;
#[cfg(test)]
pub(crate) use craft_figma_rest::MAX_WARNINGS;
/// Distinct warnings in first-seen order, with repeat counts (at most 200). The
/// import report reads the `(×n)` suffix off before it looks the note up in the catalogue, so a
/// counted note is still translated (`ui-egui`'s `note_text`).
pub(crate) use craft_figma_rest::Warnings;
/// Longest component key kept.
const MAX_KEY: usize = 128;
/// Most shared style definitions read.
const MAX_STYLES: usize = 10_000;
/// Most layer boxes the stamps of one file look through, in all, for what each sits on.
pub(crate) const MAX_STAMP_LOOKUPS: usize = 1 << 22;
/// Image key used for image fills without an `imageRef`.
const MISSING_IMAGE: &str = "rest-image-missing";

/// Image bytes for an `imageRef` (the REST API serves image fills separately).
pub type ImageResolver<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// An [`ImageResolver`] for when no image files are at hand.
pub fn no_images(_: &str) -> Option<Vec<u8>> {
    None
}

/// Whether `v` is a REST API file response or a nodes response.
pub fn is_rest_json(v: &Value) -> bool {
    is_document(v) || nodes_entries(v).next().is_some()
}

fn is_document(entry: &Value) -> bool {
    entry.get("document").and_then(|d| text(d, "type")) == Some("DOCUMENT")
}

/// Entries of a nodes response (`{"nodes": {"1:2": {"document": …, "components": …}}}`).
fn nodes_entries(v: &Value) -> impl Iterator<Item = &Value> {
    v.get("nodes")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|m| m.values())
        .filter(|e| e.get("document").and_then(|d| text(d, "type")).is_some())
}

/// Whether `v` is a local variables response (or its `meta`).
pub fn is_variables_json(v: &Value) -> bool {
    variables::source(v).is_some()
}

/// The collections and variables of a local variables response (or its `meta`), checked like a
/// file's, with the warnings about what was skipped (and when it holds no variables at all, or
/// fewer than its collections list); None when `v` isn't one.
pub fn read_variables(v: &Value) -> Option<(figcraft_doc::Variables, Vec<String>)> {
    variables::source(v)?;
    let mut cx = Ctx::new(Document::new("Variables"), &no_images);
    cx.variables(v);
    let vars = std::mem::take(&mut cx.doc.variables);
    let mut warnings = cx.warnings.finish();
    if vars.variables.is_empty() {
        warnings.push("no variables found: expected `meta.variables` (an object of variables by id, next to `meta.variableCollections`)".into());
    } else {
        let listed = variables::listed_ids(v);
        let read: BTreeSet<&str> = vars.variables.iter().map(|x| x.id.as_str()).collect();
        let missing = listed.difference(&read).count();
        if missing > 0 {
            warnings.push(format!("{missing} of the {} variables the collections list in `variableIds` weren't imported", listed.len()));
        }
    }
    Some((vars, warnings))
}

/// Import `bytes` when they are REST API file JSON; `None` when they are something else (the
/// caller then tries its other formats).
pub fn try_import(bytes: &[u8], images: ImageResolver) -> Option<Result<(Document, Vec<String>), FormatError>> {
    try_import_with(bytes, None, images)
}

/// [`try_import`] with the local variables response (or its `meta`) for the file, when the file
/// JSON doesn't embed it.
pub fn try_import_with(bytes: &[u8], variables: Option<&Value>, images: ImageResolver) -> Option<Result<(Document, Vec<String>), FormatError>> {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace())?;
    if bytes.get(start) != Some(&b'{') {
        return None;
    }
    let src = std::str::from_utf8(bytes).ok()?;
    if !src.contains("\"document\"") {
        return None;
    }
    match serde_json::from_str::<Value>(src) {
        Ok(v) => is_rest_json(&v).then(|| import_with(&v, variables, images)),
        // Broken JSON that names a DOCUMENT root: report it as such.
        Err(e) => src.contains("\"DOCUMENT\"").then(|| Err(FormatError::Corrupt(format!("REST API file JSON: {e}")))),
    }
}

/// Build a document from a parsed REST API file (or nodes) response. Returns it with the
/// warnings about what was skipped or approximated.
pub fn import(v: &Value, images: ImageResolver) -> Result<(Document, Vec<String>), FormatError> {
    import_with(v, None, images)
}

/// [`import`] with the local variables response (or its `meta`) for the file. Variables embedded
/// in the file JSON (a `meta` with `variableCollections`, or `variableCollections` and
/// `variables` at the top level) are read too; the first definition of an id wins.
pub fn import_with(v: &Value, variables: Option<&Value>, images: ImageResolver) -> Result<(Document, Vec<String>), FormatError> {
    import_parts(v, variables, images, Vec::new(), MAX_NODES, ImageFilterModel::DesignApi, None)
}

/// Internal .fig JSON path: GUID provenance is not part of the public REST import contract.
/// The `.fig` import itself goes through [`import_with_networks`].
#[cfg(test)]
pub(crate) fn import_fig(v: &Value, images: ImageResolver) -> Result<(Document, Vec<String>), FormatError> {
    import_with_networks(v, images, Vec::new(), MAX_NODES)
}

/// [`import_fig`] for the `.fig` import's JSON, whose vectors name their networks by
/// `vectorNetworkRef`, an index in `networks` (built once each, and far smaller than as JSON).
/// `max_nodes`: the layer cap, set by the `.fig` import in place of [`MAX_NODES`].
pub(crate) fn import_with_networks(
    v: &Value,
    images: ImageResolver,
    networks: Vec<Option<VectorNetwork>>,
    max_nodes: usize,
) -> Result<(Document, Vec<String>), FormatError> {
    import_parts(v, None, images, networks, max_nodes, ImageFilterModel::DesignArchive, None)
}

/// [`import_with_networks`] that also records each main's Figma identity in its plugin data
/// (`fig.guid`, `fig.key`, `fig.main`; see `Ctx::record_identity`). Only a clipboard paste asks
/// for it: a file that is opened carries no identity.
pub(crate) fn import_with_identity(
    v: &Value,
    renditions: &SourceRenditions,
    images: ImageResolver,
    networks: Vec<Option<VectorNetwork>>,
    max_nodes: usize,
) -> Result<(Document, Vec<String>), FormatError> {
    import_parts(v, None, images, networks, max_nodes, ImageFilterModel::DesignArchive, Some(renditions))
}

/// [`import_with_networks`] for imports other than `.fig` (no `.fig` source identities): the
/// `.sketch` import.
pub(crate) fn import_with_networks_plain(
    v: &Value,
    images: ImageResolver,
    networks: Vec<Option<VectorNetwork>>,
    max_nodes: usize,
) -> Result<(Document, Vec<String>), FormatError> {
    import_parts(v, None, images, networks, max_nodes, ImageFilterModel::Native, None)
}

fn import_parts(
    v: &Value,
    variables: Option<&Value>,
    images: ImageResolver,
    networks: Vec<Option<VectorNetwork>>,
    max_nodes: usize,
    filter_model: ImageFilterModel,
    pasted: Option<&SourceRenditions>,
) -> Result<(Document, Vec<String>), FormatError> {
    let entries: Vec<&Value> = if is_document(v) { vec![v] } else { nodes_entries(v).collect() };
    if entries.is_empty() {
        return Err(FormatError::Corrupt("not a REST API file JSON (no `document`)".into()));
    }
    let name = text(v, "name").filter(|n| !n.trim().is_empty()).map_or("Imported file", clip_str);
    let mut cx = Ctx::new(Document::new(name), images);
    let fig_sources = filter_model == ImageFilterModel::DesignArchive;
    cx.filter_model = filter_model;
    cx.fig_sources = fig_sources.then(|| fig_sources::Sources::new(max_nodes));
    cx.keep_identity = pasted.is_some();
    cx.renditions = pasted;
    let blank = cx.doc.first_page();
    let mut loose: Option<NodeId> = None;
    for e in &entries {
        cx.collect_meta(e);
    }
    // Variables first: layers link to them as they are built.
    for src in [Some(v), variables].into_iter().flatten() {
        cx.variables(src);
    }
    if variables.is_some_and(|x| variables::source(x).is_none()) {
        cx.warn("the variables JSON has no `variableCollections` (expected the local variables response) and was ignored");
    }
    cx.style_definitions(v);
    cx.networks = networks;
    cx.max_nodes = max_nodes;
    // The `.fig` mapper already kept the layers, library copies included, within the cap; each
    // library copy's wrapper frame is the one layer here it doesn't count (#981).
    let contexts = if fig_sources { v.get(FIG_LIBRARY_CONTEXTS_FIELD).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() } else { &[] };
    if fig_sources {
        cx.capped_mains =
            v.get(FIG_CAPPED_MAINS_FIELD).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        cx.max_nodes = max_nodes.saturating_add(contexts.len());
    }
    for e in entries {
        let Some(root) = e.get("document") else { continue };
        match text(root, "type") {
            Some("DOCUMENT") => {
                for c in children(root) {
                    if text(c, "type") == Some("CANVAS") {
                        cx.page(c);
                    } else {
                        cx.warn("document children other than pages were skipped");
                    }
                }
            }
            Some("CANVAS") => cx.page(root),
            // A nodes response for layers: they share one page, placed where they are.
            Some(_) => {
                let page = *loose.get_or_insert_with(|| cx.doc.add_page("Imported layers"));
                cx.build(root, page, Space::default(), None, 0, true);
            }
            None => cx.warn("entries without a node type were skipped"),
        }
    }
    for context in contexts {
        let store = cx.doc.ensure_library_store();
        cx.build(context, store, Space::default(), None, 0, false);
    }
    // Drop the empty page the new document started with once real pages exist.
    if let Some(p) = blank
        && cx.doc.pages.len() > 1
    {
        let _ = cx.doc.remove(p);
    }
    cx.doc.current_page = cx.doc.first_page();
    cx.styles_take_bindings();
    // All source images now have their slots. Apply hue before `finish` copies any instances.
    #[cfg(not(target_arch = "wasm32"))]
    crate::sketch::apply_bitmap_hues(&mut cx.doc, &cx.sketch_hues, &mut cx.warnings, crate::IMAGE_BUDGET.images);
    cx.finish();
    let warnings = cx.warnings.finish();
    Ok((cx.doc, warnings))
}

/// The key a style keeps a layer's binding `key` under, when the layer's `slot` link (fill,
/// stroke, effect, grid, text) to the style covers that field: a paint style's paints are its
/// `fills`, whichever list of the layer shows them.
fn style_binding(slot: &str, key: &str) -> Option<String> {
    let paints = |rest: &str| format!("fills/{rest}");
    match (slot, key) {
        ("fill", "fill" | "fills" | "fills/0") | ("stroke", "stroke") => Some("fills/0/color".into()),
        ("fill", k) => k.strip_prefix("fills/").map(paints),
        ("stroke", k) => k.strip_prefix("strokes/").map(paints),
        ("effect", k) if k.starts_with("effects/") => Some(k.into()),
        ("grid", k) if k.starts_with("layoutGrids/") => Some(k.into()),
        ("text", "fontSize" | "lineHeight" | "letterSpacing" | "fontFamily" | "fontStyle") => Some(key.into()),
        _ => None,
    }
}

/// Put back the shape a layer was before the `.fig` export wrote it as the outline of its stroke
/// (`outlinedStroke`: `{kind, fills, strokes, stroke}` as the document holds them). Anything that
/// isn't such a shape is ignored.
fn restore_stroke(n: &mut Node, original: &Value) -> bool {
    #[derive(serde::Deserialize)]
    struct Original {
        kind: NodeKind,
        fills: Vec<figcraft_doc::color::Paint>,
        strokes: Vec<figcraft_doc::color::Paint>,
        stroke: figcraft_doc::StrokeProps,
    }
    let Ok(mut o) = serde_json::from_value::<Original>(original.clone()) else { return false };
    match &mut o.kind {
        NodeKind::Vector { network } => {
            if network.vertices.len() + network.segments.len() > MAX_PATH_ELEMENTS {
                return false;
            }
            network.sanitize();
        }
        NodeKind::Line | NodeKind::Ellipse { .. } | NodeKind::Polygon { .. } | NodeKind::Star { .. } | NodeKind::Rectangle => {}
        _ => return false,
    }
    let sp = &mut o.stroke;
    sp.weight = sp.weight.clamp(0.0, props::MAX_SIZE);
    sp.width_profile = sp.width_profile.take().map(|p| p.sanitized());
    sp.brush = sp.brush.take().map(|b| b.sanitized());
    sp.dynamic = sp.dynamic.take().map(|d| Box::new(d.sanitized()));
    sp.dashes.truncate(64);
    o.fills.truncate(64);
    o.strokes.truncate(64);
    (n.kind, n.fills, n.strokes, n.stroke) = (o.kind, o.fills, o.strokes, o.stroke);
    true
}

/// A stroke-only vector imported as the outline of its stroke: the stroke paints fill the
/// outline, and the stroke's shared style and colour variables move with them. The hidden fills
/// it replaces go, with their style and bindings.
fn outline_stroke(n: &mut Node) {
    n.fills = std::mem::take(&mut n.strokes);
    n.styles.fill = n.styles.stroke.take();
    let bound = std::mem::take(&mut n.bound);
    for (key, var) in bound {
        let moved = match key.as_str() {
            "fill" => continue,
            k if k.starts_with("fills/") => continue,
            "stroke" => "fill".to_string(),
            k => match k.strip_prefix("strokes/") {
                Some(rest) => format!("fills/{rest}"),
                None => key,
            },
        };
        n.bound.insert(moved, var);
    }
}

fn children(v: &Value) -> &[Value] {
    v.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// The coordinate spaces a child is placed in: its parent's (`world`) and that of the nearest
/// ancestor that is not a group or boolean (`frame`), both relative to the page.
#[derive(Clone, Copy)]
struct Space {
    world: Affine,
    frame: Affine,
}

impl Default for Space {
    fn default() -> Self {
        Self { world: Affine::IDENTITY, frame: Affine::IDENTITY }
    }
}

/// An expanded REST id names its owner and the corresponding layer of the main. Keep only
/// that last numeric pair, and only under the keyed component or instance that owns the layer.
#[derive(Clone, Copy)]
enum LibraryScope<'a> {
    Main,
    Instance(&'a str),
}

impl LibraryScope<'_> {
    fn layer(self, id: &str) -> Option<&str> {
        let local = match self {
            Self::Main => id,
            Self::Instance(owner) => {
                let (prefix, local) = id.rsplit_once(';')?;
                if prefix.strip_prefix('I')? != owner.strip_prefix('I').unwrap_or(owner) {
                    return None;
                }
                local
            }
        };
        fig_sources::guid(local).then_some(local)
    }
}

/// A layer [`Ctx::build`] has yet to import, with where it goes.
struct Layer<'a> {
    j: &'a Value,
    scope: Option<LibraryScope<'a>>,
    parent: NodeId,
    space: Space,
    parent_mode: Option<LayoutMode>,
    depth: usize,
    root_abs: bool,
}

/// [`Ctx::build`]'s work list: layers to import, and groups to fit once their children are in.
enum Build<'a> {
    Layer(Layer<'a>),
    Fit(NodeId),
}

pub(crate) struct Ctx<'a> {
    doc: Document,
    images: ImageResolver<'a>,
    /// `imageRef` → key in `doc.images`.
    image_keys: BTreeMap<String, String>,
    #[cfg(not(target_arch = "wasm32"))]
    sketch_hues: Vec<(NodeId, f32)>,
    renditions: Option<&'a SourceRenditions>,
    verified_rendition_sources: BTreeSet<String>,
    missing_images: usize,
    warnings: Warnings,
    count: usize,
    /// REST node id → imported node.
    ids: BTreeMap<String, NodeId>,
    fig_sources: Option<fig_sources::Sources<'a>>,
    filter_model: ImageFilterModel,
    component_meta: BTreeMap<&'a str, &'a Value>,
    set_meta: BTreeMap<&'a str, &'a Value>,
    style_meta: BTreeMap<&'a str, &'a Value>,
    /// The ids of the styles imported so far (`doc.styles` is a Vec: a lookup per reference
    /// would be quadratic in a document with many distinct references).
    style_ids: BTreeSet<String>,
    /// Indices in `doc.styles` of the file's own definitions, also used to resolve text runs.
    /// These definitions never take bindings from the layers that use them.
    defined_styles: BTreeMap<String, usize>,
    /// Instances (imported as frames until their main is resolved) with their JSON.
    instances: Vec<(NodeId, &'a Value)>,
    /// `SLOT` layers (imported as frames until their slot property is resolved) with their JSON.
    slots: Vec<(NodeId, &'a Value)>,
    /// Slot property defaults (the main's slot content id): (component or set, property) → value.
    slot_defaults: BTreeMap<(NodeId, String), &'a Value>,
    /// Instance-swap property defaults: (component or set, property, REST id of the default).
    swap_defaults: Vec<(NodeId, String, String)>,
    /// Property definitions of component sets, shared by their variants.
    set_defs: BTreeMap<NodeId, BTreeMap<String, PropDef>>,
    /// Prototype starting points: (page, name, REST node id).
    flows: Vec<(NodeId, String, String)>,
    /// Board connectors and labels, resolved once every layer is imported (their ends name layers).
    pending_boards: Vec<(NodeId, &'a Value)>,
    /// Folded mind map nodes whose `keptHidden` names layers, resolved with the board items.
    pending_kept: Vec<(NodeId, &'a Value)>,
    /// Layers with prototype interactions, resolved once every layer is imported.
    protos: Vec<(NodeId, &'a Value)>,
    /// Layers that carry overlay settings (position, background, outside clicks), by REST id.
    overlay_meta: BTreeMap<&'a str, &'a Value>,
    /// Imported variables by id, and the mode ids of imported collections (default first).
    var_kinds: BTreeMap<String, VariableType>,
    var_modes: BTreeMap<String, Vec<String>>,
    /// Vector networks built by the `.fig` import, named by layers' `vectorNetworkRef`.
    networks: Vec<Option<VectorNetwork>>,
    /// Most layers imported: [`MAX_NODES`], or the `.fig` import's own cap.
    max_nodes: usize,
    /// Mains the `.fig` file has but its layer cap kept out ([`FIG_CAPPED_MAINS_FIELD`]).
    capped_mains: BTreeSet<String>,
    /// Whether mains keep their Figma identity in plugin data (a clipboard paste).
    keep_identity: bool,
    /// The REST ids of the layers pattern paints tile, by the number each paint holds until
    /// [`Self::link_patterns`].
    pattern_sources: Vec<String>,
}

impl<'a> Ctx<'a> {
    fn new(doc: Document, images: ImageResolver<'a>) -> Self {
        Self {
            doc,
            images,
            image_keys: BTreeMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            sketch_hues: Vec::new(),
            renditions: None,
            verified_rendition_sources: BTreeSet::new(),
            missing_images: 0,
            warnings: Warnings::default(),
            count: 0,
            ids: BTreeMap::new(),
            fig_sources: None,
            filter_model: ImageFilterModel::Native,
            component_meta: BTreeMap::new(),
            set_meta: BTreeMap::new(),
            style_meta: BTreeMap::new(),
            style_ids: BTreeSet::new(),
            defined_styles: BTreeMap::new(),
            instances: Vec::new(),
            slots: Vec::new(),
            slot_defaults: BTreeMap::new(),
            swap_defaults: Vec::new(),
            set_defs: BTreeMap::new(),
            flows: Vec::new(),
            pending_boards: Vec::new(),
            pending_kept: Vec::new(),
            protos: Vec::new(),
            overlay_meta: BTreeMap::new(),
            var_kinds: BTreeMap::new(),
            var_modes: BTreeMap::new(),
            networks: Vec::new(),
            max_nodes: MAX_NODES,
            capped_mains: BTreeSet::new(),
            keep_identity: false,
            pattern_sources: Vec::new(),
        }
    }

    pub(crate) fn warn(&mut self, msg: impl Into<String>) {
        self.warnings.add(msg.into());
    }

    fn collect_meta(&mut self, e: &'a Value) {
        for (key, into) in [("components", &mut self.component_meta), ("componentSets", &mut self.set_meta), ("styles", &mut self.style_meta)] {
            for (k, v) in e.get(key).and_then(Value::as_object).into_iter().flatten() {
                into.entry(k.as_str()).or_insert(v);
            }
        }
    }

    /// A CANVAS → a page.
    fn page(&mut self, c: &'a Value) {
        let page = self.doc.add_page(text(c, "name").map_or("Page", clip_str));
        let modes = self.modes(c);
        if let Some(n) = self.doc.node_mut(page).filter(|_| !modes.is_empty()) {
            n.var_modes = modes;
        }
        // The ruler guides only the `.fig` mapping hands over.
        if self.fig_sources.is_some()
            && let Some(n) = self.doc.node_mut(page)
        {
            n.guides = crate::fig::layer_guides(c);
        }
        if let Some(bg) = c.get("backgroundColor").and_then(props::color)
            && let Some(NodeKind::Page { background, .. }) = self.doc.node_mut(page).map(|n| &mut n.kind)
        {
            *background = bg;
        }
        if let Some(s) = proto::page_settings(c)
            && let Some(NodeKind::Page { prototype, .. }) = self.doc.node_mut(page).map(|n| &mut n.kind)
        {
            *prototype = s;
        }
        for f in list(c, "flowStartingPoints") {
            if let Some(start) = text(f, "nodeId") {
                self.flows.push((page, clip_str(text(f, "name").unwrap_or("Flow")).to_string(), start.to_string()));
            }
        }
        // The deprecated single starting frame, for files without flows.
        if list(c, "flowStartingPoints").is_empty()
            && let Some(start) = text(c, "prototypeStartNodeID").filter(|s| !s.is_empty())
        {
            self.flows.push((page, "Flow 1".into(), start.to_string()));
        }
        for ch in children(c) {
            self.build(ch, page, Space::default(), None, 0, false);
        }
    }

    /// Import layer `j` (and its subtree) under `parent`. `root_abs`: place it by its absolute
    /// bounds (roots of a nodes response, whose parent isn't in the file). Depth first in the
    /// file's order, on a work list rather than the call stack (#1101): a level took about 4 KB of
    /// stack, so the deepest files filled the browser's 1 MB.
    fn build(&mut self, j: &'a Value, parent: NodeId, space: Space, parent_mode: Option<LayoutMode>, depth: usize, root_abs: bool) {
        let mut work = vec![Build::Layer(Layer { j, parent, space, parent_mode, depth, root_abs, scope: None })];
        while let Some(step) = work.pop() {
            match step {
                Build::Layer(layer) => self.build_layer(layer, &mut work),
                // A group or boolean fits its children once all of them are in.
                Build::Fit(id) => {
                    let _ = self.doc.fit_to_children(id);
                }
            }
        }
    }

    /// One layer of [`Self::build`]: its node, then its children pushed on `work` (and, when its
    /// bounds follow them, the fit after them).
    fn build_layer(&mut self, layer: Layer<'a>, work: &mut Vec<Build<'a>>) {
        let Layer { j, parent, space, parent_mode, depth, root_abs, scope } = layer;
        if depth > MAX_DEPTH {
            self.warn(format!("layers nested deeper than {MAX_DEPTH} levels were skipped"));
            return;
        }
        if self.count >= self.max_nodes {
            let max = self.max_nodes;
            self.warn(format!("the file has more than {max} layers; the rest were skipped"));
            return;
        }
        let Some(ty) = text(j, "type") else {
            self.warn("layers without a type were skipped");
            return;
        };
        let Some(kind) = self.kind(ty, j) else {
            self.warn(format!("{} layers are not supported and were skipped", clip_str(ty)));
            return;
        };
        let (world, w, h) = self.placement(j, space, root_abs);
        let id = self.doc.alloc_id();
        let label = kind.label();
        let mut n = Node::new(id, kind, text(j, "name").map_or(label, clip_str), w, h);
        // Overrides the .fig names explicitly (the rest are found by comparing with the main).
        for (flag, group) in [("slotOverride", "slot"), ("sizeOverride", "size")] {
            if self.fig_sources.is_some() && j.get(FIG_SOURCE_FIELD).and_then(|source| source.get(flag)).and_then(Value::as_bool) == Some(true) {
                n.overrides.insert(group.into());
            }
        }
        n.transform = local(space.world, world);
        self.common(&mut n, j, parent_mode);
        if self.fig_sources.is_some() {
            n.guides = crate::fig::layer_guides(j);
        }
        let (container, follows, mode) = (n.kind.is_container(), n.kind.bounds_follow_children(), n.layout.as_ref().map(|l| l.mode));
        if self.doc.insert(n, parent, None).is_err() {
            return;
        }
        self.count += 1;
        #[cfg(not(target_arch = "wasm32"))]
        if self.filter_model.is_native()
            && let Some(paint) = j.get("fills").and_then(|f| f.get(0))
            && let Some(degrees) = num(paint, "sketchHue")
        {
            self.sketch_hues.push((id, degrees as f32));
        }
        if let Some(rid) = text(j, "id") {
            let primary = *self.ids.entry(rid.to_string()).or_insert(id) == id;
            if let Some(sources) = &mut self.fig_sources {
                sources.record(id, j, primary);
            }
            if primary
                && let Some(local) = scope.and_then(|scope| scope.layer(rid))
                && let Some(n) = self.doc.node_mut(id)
            {
                n.plugin_data.insert(figcraft_doc::FIGMA_LIBRARY_LAYER.into(), local.into());
            }
            if primary && self.keep_identity {
                self.record_identity(id, rid, ty, j);
            }
            if primary && self.fig_sources.is_none() && matches!(ty, "COMPONENT" | "COMPONENT_SET") {
                self.record_key(id, rid, ty);
            }
        }
        match ty {
            "INSTANCE" => self.instances.push((id, j)),
            "SLOT" => self.slots.push((id, j)),
            _ => {}
        }
        let kids = children(j);
        if kids.is_empty() {
            return;
        }
        if !container {
            self.warn(format!("children of {} layers were skipped", clip_str(ty)));
            return;
        }
        let inner = Space { world, frame: if follows { space.frame } else { world } };
        if follows {
            work.push(Build::Fit(id));
        }
        let scope = match ty {
            "COMPONENT" if self.filter_model == ImageFilterModel::DesignApi => {
                text(j, "id").and_then(|r| library_key(&self.component_meta, r)).map(|_| LibraryScope::Main)
            }
            "INSTANCE" if self.filter_model == ImageFilterModel::DesignApi => text(j, "componentId")
                .and_then(|r| library_key(&self.component_meta, r))
                .and_then(|_| text(j, "id"))
                .filter(|id| id.strip_prefix('I').map_or_else(|| fig_sources::guid(id), |path| path.split(';').all(fig_sources::guid)))
                .map(LibraryScope::Instance),
            _ => scope,
        };
        // Reversed, so the first child comes off the list first.
        work.extend(
            kids.iter()
                .rev()
                .map(|c| Build::Layer(Layer { j: c, parent: id, space: inner, parent_mode: mode, depth: depth + 1, root_abs: false, scope })),
        );
    }

    fn kind(&mut self, ty: &str, j: &'a Value) -> Option<NodeKind> {
        let point_count = || num(j, "pointCount").filter(|c| *c >= 3.0).map(|c| c.min(1000.0) as u32);
        let has_geometry = !list(j, "fillGeometry").is_empty() || !list(j, "strokeGeometry").is_empty();
        Some(match ty {
            // Instances and slots start as frames; `finish` links them to their main and property.
            "FRAME" | "INSTANCE" | "SLOT" => NodeKind::Frame,
            "GROUP" => NodeKind::Group,
            "SECTION" => NodeKind::Section { contents_hidden: flag(j, "sectionContentsHidden").unwrap_or(false) },
            "RECTANGLE" => NodeKind::Rectangle,
            "LINE" => NodeKind::Line,
            "ELLIPSE" => {
                let a = j.get("arcData");
                let arc = |k: &str| a.and_then(|a| num(a, k));
                let tau = std::f64::consts::TAU;
                // Capped only so the difference stays finite: the sweep is the difference of the
                // angles as written, wherever they lie.
                let start = arc("startingAngle").unwrap_or(0.0).clamp(-1e15, 1e15);
                // No end goes all the way round, however far out the start is.
                let end = arc("endingAngle").map(|e| e.clamp(-1e15, 1e15));
                // The angles are 32-bit floats: a whole turn from anywhere but zero comes out a
                // hair short of 2π as often as not. Within their precision of a turn, it is one.
                // Far enough out (thousands of radians) that precision is too coarse to tell a
                // whole turn from a nearly whole arc, the sweep is kept as written.
                let sweep = end.map_or(tau, |end| {
                    let precision = (start.abs() + end.abs() + tau) * f64::from(f32::EPSILON);
                    let sweep = end - start;
                    let whole = precision <= WHOLE_TURN_SLACK && sweep.abs() >= tau - precision;
                    if whole { tau.copysign(sweep) } else { sweep }
                });
                NodeKind::Ellipse {
                    start: start_within_a_turn(start),
                    sweep: sweep.clamp(-tau, tau),
                    inner: arc("innerRadius").unwrap_or(0.0).clamp(0.0, 1.0),
                }
            }
            // Point counts aren't part of the documented JSON: the outline is exact when present.
            "REGULAR_POLYGON" | "STAR" if point_count().is_none() && has_geometry => NodeKind::Vector { network: VectorNetwork::default().into() },
            "REGULAR_POLYGON" => NodeKind::Polygon { count: point_count().unwrap_or_else(|| self.default_count(3)) },
            "STAR" => NodeKind::Star {
                count: point_count().unwrap_or_else(|| self.default_count(5)),
                inner_ratio: num(j, "innerRadius").map_or(0.382, |r| r.clamp(0.01, 1.0)),
            },
            "VECTOR" => NodeKind::Vector { network: VectorNetwork::default().into() },
            "BOOLEAN_OPERATION" => NodeKind::BooleanOp {
                op: match text(j, "booleanOperation") {
                    Some("SUBTRACT") => BoolOp::Subtract,
                    Some("INTERSECT") => BoolOp::Intersect,
                    Some("EXCLUDE") => BoolOp::Exclude,
                    _ => BoolOp::Union,
                },
            },
            "TEXT" => NodeKind::Text(text::text_data(self, j).into()),
            "COMPONENT" => NodeKind::Component { description: description(&self.component_meta, j), props: BTreeMap::new(), prop_order: Vec::new() },
            "COMPONENT_SET" => NodeKind::ComponentSet { description: description(&self.set_meta, j) },
            "SLICE" => NodeKind::Slice,
            _ => return None,
        })
    }

    fn default_count(&mut self, count: u32) -> u32 {
        self.warn("stars and polygons without point counts or geometry use the default point count");
        count
    }

    /// The layer's transform relative to the page and its size.
    fn placement(&mut self, j: &Value, space: Space, root_abs: bool) -> (Affine, f64, f64) {
        let bbox = j.get("absoluteBoundingBox").and_then(rect);
        let rot = num(j, "rotation").unwrap_or(0.0).clamp(-1e3, 1e3);
        let (w, h) = j
            .get("size")
            .and_then(props::vec2)
            .map(|(x, y)| (x.clamp(0.0, MAX_SIZE), y.clamp(0.0, MAX_SIZE)))
            .or_else(|| bbox.map(|b| unrotated_size(b, rot)))
            .unwrap_or((0.0, 0.0));
        let box_rect = Rect::new(0.0, 0.0, w, h);
        // Rotation is counter-clockwise on screen (y down), about the box centre.
        let from_bbox = |b: Rect| Affine::translate(b.center().to_vec2()) * Affine::rotate(-rot) * Affine::translate((-w / 2.0, -h / 2.0));
        let world = match (j.get("relativeTransform").and_then(props::transform), bbox) {
            (Some(_), Some(b)) if root_abs => from_bbox(b),
            (Some(rel), Some(b)) => {
                // Children of groups and booleans are placed in the enclosing frame's space; the
                // absolute bounds settle which space the file used.
                let err = |xf: Affine| {
                    let r = figcraft_doc::geom::transform_rect_bbox(xf, box_rect);
                    (r.x0 - b.x0).abs() + (r.y0 - b.y0).abs() + (r.x1 - b.x1).abs() + (r.y1 - b.y1).abs()
                };
                let (a, c) = (space.frame * rel, space.world * rel);
                if err(c) < err(a) { c } else { a }
            }
            (Some(rel), None) => space.frame * rel,
            (None, Some(b)) => from_bbox(b),
            (None, None) => {
                self.warn("layers without a position were placed at their parent's origin");
                space.world
            }
        };
        (world, w, h)
    }

    /// Properties shared by every layer type.
    fn common(&mut self, n: &mut Node, j: &'a Value, parent_mode: Option<LayoutMode>) {
        n.visible = flag(j, "visible").unwrap_or(true);
        n.locked = flag(j, "locked").unwrap_or(false);
        n.opacity = num(j, "opacity").map_or(1.0, |o| o.clamp(0.0, 1.0) as f32);
        if let Some(b) = text(j, "blendMode").and_then(props::blend_mode) {
            n.blend = b;
        }
        n.is_mask = flag(j, "isMask").unwrap_or(false);
        n.mask_type = match text(j, "maskType") {
            Some("VECTOR") => figcraft_doc::MaskType::Vector,
            Some("LUMINANCE") => figcraft_doc::MaskType::Luminance,
            _ => figcraft_doc::MaskType::Alpha,
        };
        // The JSON lists every paint; a missing list means none (text keeps its default black).
        match props::paints(self, j, "fills") {
            Some(f) if !matches!(n.kind, NodeKind::Group) => n.fills = f,
            None if !matches!(n.kind, NodeKind::Text(_)) => n.fills.clear(),
            _ => {}
        }
        n.strokes = props::paints(self, j, "strokes").unwrap_or_default();
        props::stroke_props(j, &mut n.stroke);
        n.effects = props::effects(self, j);
        if n.kind.has_corner_radius() {
            props::corners(j, &mut n.corners);
            if !n.kind.has_independent_corners() {
                n.corners.style = Default::default();
            }
        }
        if let Some(c) = props::constraints(j) {
            n.constraints = c;
        }
        if n.kind.is_frame_like() {
            if let Some(c) = flag(j, "clipsContent") {
                n.clip = c;
            }
            n.layout = props::auto_layout(j, self.fig_sources.is_some());
            n.grids = props::layout_grids(j);
        }
        n.child_layout = props::child_layout(j, n.layout.as_ref().map(|l| l.mode), parent_mode);
        n.exports = props::export_settings(j);
        for (field, prop) in j.get("componentPropertyReferences").and_then(Value::as_object).into_iter().flatten() {
            let supported = matches!(field.as_str(), "visible" | "characters" | "mainComponent") || (field == "slot" && self.fig_sources.is_some());
            if let (Some(p), true) = (prop.as_str(), supported) {
                n.prop_refs.insert(field.clone(), p.to_string());
            }
        }
        let outlined = matches!(n.kind, NodeKind::Vector { .. }) && self.vector(n, j);
        if matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }) {
            let defs = self.prop_defs(n.id, j);
            match &mut n.kind {
                NodeKind::Component { props, .. } => *props = defs,
                _ => {
                    self.set_defs.insert(n.id, defs);
                }
            }
        }
        self.link_styles(n, j);
        proto::scrolling(n, j);
        if !list(j, "interactions").is_empty() || j.get("transitionNodeID").is_some_and(Value::is_string) {
            self.protos.push((n.id, j));
        }
        if let Some(rid) = text(j, "id")
            && ["overlayPositionType", "overlayBackground", "overlayBackgroundInteraction"].iter().any(|k| j.get(k).is_some())
        {
            self.overlay_meta.entry(rid).or_insert(j);
        }
        self.bindings(n, j);
        if let Some(b) = j.get("board") {
            self.board_item(n, b);
        }
        let restored = j.get("outlinedStroke").is_some_and(|original| restore_stroke(n, original));
        // Styles and bindings were read against the stroke: they follow its paints to the fill.
        if outlined && !restored {
            outline_stroke(n);
        }
    }

    /// The `board` field (a FigCraft extension): what the object is on a board. A sticky, shape,
    /// code block (`language`), table or mind map node is set at once; a connector (a vector), a connector's label
    /// (a frame) or a stamp (a frame, `stamp` its kind) once every layer is in and what it names or
    /// sits on can be found; anything else, or junk, is ignored with a warning.
    fn board_item(&mut self, n: &mut Node, b: &'a Value) {
        // A sticky or shape is a frame holding its layers: on anything else it is ignored.
        let frame = n.kind.is_frame_like();
        let pending = match text(b, "type") {
            Some("connector") => matches!(n.kind, NodeKind::Vector { .. }),
            Some("label") => frame,
            Some("stamp") => frame && text(b, "stamp").and_then(figcraft_doc::Stamp::from_id).is_some(),
            _ => false,
        };
        if pending {
            self.pending_boards.push((n.id, b));
            return;
        }
        let item = match text(b, "type") {
            Some("sticky") if frame => {
                let author = text(b, "author").unwrap_or("").trim();
                Some(figcraft_doc::BoardItem::Sticky { author: author.chars().filter(|c| !c.is_control()).take(64).collect() })
            }
            Some("shape") if frame => text(b, "shape")
                .and_then(figcraft_doc::BoardShape::from_id)
                .map(|shape| figcraft_doc::BoardItem::Shape { shape, fit: Default::default() }),
            Some("codeBlock") if frame => {
                text(b, "language").and_then(figcraft_doc::CodeLanguage::from_id).map(|language| figcraft_doc::BoardItem::CodeBlock { language })
            }
            Some("table") if frame => Some(figcraft_doc::BoardItem::Table),
            Some("mindNode") if frame => {
                let folded = b.get("folded").and_then(Value::as_bool) == Some(true);
                if folded && !list(b, "keptHidden").is_empty() {
                    self.pending_kept.push((n.id, b));
                }
                Some(figcraft_doc::BoardItem::MindNode { folded, kept_hidden: Default::default() })
            }
            _ => None,
        };
        match item {
            Some(item) => n.board = Some(item),
            None => self.warn(format!("unknown board item on {} was ignored", n.name)),
        }
    }

    /// Board items that name other layers (connector ends, a label's connector), once every
    /// layer is imported and `ids` can resolve them.
    /// A connector's `from` and `to` are each `{node: <REST id>, side?, at?: [x, y]}` (`at`: where
    /// on the layer, as fractions of its box) or a page point `{x, y}`; `routing` is straight,
    /// elbow or curved; `branch: true` makes one joining two layers a mind map's branch, from the
    /// parent to the child. One whose ends don't resolve is ignored with a warning (it stays a vector).
    /// `controlPoints` keep a path reshaped by hand ([`connector_path`]); `reversedCaps`
    /// (`[start, end]`) turns a triangle cap into a reversed one.
    /// A label's `connector` is the REST id of a connector beside it; labels resolve after every
    /// connector, and one whose connector isn't one is ignored with a warning. A stamp sits on the
    /// sticky or shape it is in, or else on the topmost layer beside it under its middle, as one
    /// moved here does.
    fn resolve_boards(&mut self) {
        let (stamps, pending): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.pending_boards).into_iter().partition(|(_, b)| text(b, "type") == Some("stamp"));
        let (labels, connectors): (Vec<_>, Vec<_>) = pending.into_iter().partition(|(_, b)| text(b, "type") == Some("label"));
        let mut redrawn = BTreeSet::new();
        for (id, b) in connectors {
            let end = |e: &Value| -> Option<figcraft_doc::End> {
                let Some(rest_id) = text(e, "node") else {
                    let (x, y) = (num(e, "x")?, num(e, "y")?);
                    let c = |v: f64| v.clamp(-MAX_COORD, MAX_COORD);
                    return (x.is_finite() && y.is_finite()).then(|| figcraft_doc::End::Point { x: c(x), y: c(y) });
                };
                let node = *self.ids.get(rest_id).filter(|node| **node != id)?;
                let side = text(e, "side").and_then(figcraft_doc::Side::from_id).unwrap_or_default();
                let at = list(e, "at").iter().map(Value::as_f64).collect::<Option<Vec<f64>>>().and_then(|v| match v.as_slice() {
                    [x, y] if x.is_finite() && y.is_finite() => Some([x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)]),
                    _ => None,
                });
                Some(figcraft_doc::End::Node { node, side, at })
            };
            let ends = b.get("from").and_then(end).zip(b.get("to").and_then(end));
            let routing = text(b, "routing").and_then(figcraft_doc::Routing::from_id).unwrap_or_default();
            // A mind map's branch joins two layers; one with a free end is a plain connector.
            let branch = flag(b, "branch") == Some(true) && ends.is_some_and(|(f, t)| f.node().is_some() && t.node().is_some());
            let item = ends.map(|(from, to)| figcraft_doc::BoardItem::Connector(figcraft_doc::Connector { from, to, routing, path: None, branch }));
            let attached = item.is_some();
            self.set_board(id, item);
            // A triangle cap the file keeps as reversed (written as a triangle, the format's nearest).
            if attached
                && let [Some(start), Some(end)] = [0, 1].map(|i| b.get("reversedCaps").and_then(|r| r.get(i)).and_then(Value::as_bool))
                && let Some(n) = self.doc.node_mut(id)
            {
                for (reversed, cap) in [(start, &mut n.stroke.cap_start), (end, &mut n.stroke.cap_end)] {
                    if reversed && *cap == figcraft_doc::StrokeCap::TriangleArrow {
                        *cap = figcraft_doc::StrokeCap::ReversedTriangle;
                    }
                }
            }
            if attached
                && let Some(points) = connector_path::controls(b)
                && connector_path::apply(&mut self.doc, id, &points)
            {
                redrawn.insert(id);
            }
        }
        for (id, b) in labels {
            let connector = text(b, "connector").and_then(|c| self.ids.get(c)).copied().filter(|c| {
                let (c, label) = (self.doc.node(*c), self.doc.node(id));
                c.is_some_and(|c| matches!(c.board, Some(figcraft_doc::BoardItem::Connector(_))) && c.parent == label.and_then(|l| l.parent))
            });
            self.set_board(id, connector.map(|connector| figcraft_doc::BoardItem::Label { connector }));
            if let Some(c) = connector.filter(|c| redrawn.contains(c)) {
                connector_path::centre_label(&mut self.doc, id, c);
            }
        }
        // Every stamp first, so one stamp never takes another for what it sits on.
        let stamps: Vec<_> = stamps.into_iter().filter_map(|(id, b)| Some((id, text(b, "stamp").and_then(figcraft_doc::Stamp::from_id)?))).collect();
        for &(id, stamp) in &stamps {
            if let Some(n) = self.doc.node_mut(id) {
                n.board = Some(figcraft_doc::BoardItem::Stamp { stamp, author: String::new(), on: None });
            }
        }
        // As `figcraft_doc::stamp_target_of` decides for a stamp moved here: one in a sticky or
        // shape sits on it, any other on the topmost layer beside it under its middle. What lies
        // beside the stamps is filed by place once per parent, and the boxes looked at are bounded
        // in all: past that, a stamp sits on nothing, with a note.
        let mut beside: std::collections::HashMap<NodeId, figcraft_doc::StampTargets> = std::collections::HashMap::new();
        let (mut budget, mut unresolved) = (MAX_STAMP_LOOKUPS, 0usize);
        for (id, _) in stamps {
            let doc = &self.doc;
            let Some(parent) = doc.node(id).and_then(|n| n.parent) else { continue };
            let on = if figcraft_doc::stamp_holder(doc, parent) {
                Some(parent)
            } else {
                let root = figcraft_doc::stamp_search_root(doc, parent);
                let targets = beside.entry(root).or_insert_with(|| figcraft_doc::StampTargets::new(doc, root));
                match doc.world_bounds(id).map(|b| b.center()) {
                    Some(middle) => targets.find_for(doc, id, middle, &mut budget).unwrap_or_else(|| {
                        unresolved += 1;
                        None
                    }),
                    None => None,
                }
            };
            if let Some(figcraft_doc::BoardItem::Stamp { on: slot, .. }) = self.doc.node_mut(id).and_then(|n| n.board.as_mut()) {
                *slot = on;
            }
        }
        if unresolved > 0 {
            self.warn(format!("{unresolved} stamps weren't stuck to the object under them: the board has too many layers to look through"));
        }
        // A folded mind map node's record of the layers under it hidden by hand (`keptHidden`, REST
        // ids): those it names that came in.
        for (id, b) in std::mem::take(&mut self.pending_kept) {
            let kept: BTreeSet<NodeId> = list(b, "keptHidden").iter().filter_map(Value::as_str).filter_map(|r| self.ids.get(r).copied()).collect();
            if let Some(figcraft_doc::BoardItem::MindNode { kept_hidden, .. }) = self.doc.node_mut(id).and_then(|n| n.board.as_mut()) {
                *kept_hidden = kept;
            }
        }
    }

    /// Make layer `id` board item `item`; `None` (it didn't resolve) leaves it a plain layer, with a warning.
    fn set_board(&mut self, id: NodeId, item: Option<figcraft_doc::BoardItem>) {
        match (item, self.doc.node_mut(id)) {
            (Some(item), Some(n)) => n.board = Some(item),
            (_, n) => {
                let name = n.map(|n| n.name.clone()).unwrap_or_default();
                self.warn(format!("unknown board item on {name} was ignored"));
            }
        }
    }

    /// A vector's network: the editable one when the JSON carries it (`vectorNetwork`, or
    /// `vectorNetworkRef` naming one built by the `.fig` import: our extensions), else from its
    /// geometry. A stroke-only vector uses the stroke outline, painted with the stroke paints
    /// (exact look, editable as a shape): returns whether it does, and the caller moves the paints
    /// with [`outline_stroke`] once the styles and variables of the stroke are read.
    fn vector(&mut self, n: &mut Node, j: &Value) -> bool {
        let net = match j.get("vectorNetwork") {
            Some(net) => Some(network(net).map(|mut network| {
                // Private `.fig` mapper handoff only. Public REST `vectorNetwork` remains
                // native network JSON; it never consumes the private mapper paint fields.
                if self.fig_sources.is_some()
                    && let Some(regions) = net.get("regions").and_then(Value::as_array)
                {
                    for (region, source) in network.regions.iter_mut().zip(regions) {
                        let Some(fills) = source.get("_figRegionFills") else { continue };
                        let Some(list) = fills.as_array() else {
                            self.warn("invalid vector region paints were skipped");
                            continue;
                        };
                        let before = list.len();
                        let wrapper = serde_json::json!({"fills": fills});
                        region.fills = props::paints(self, &wrapper, "fills");
                        if region.fills.as_ref().is_some_and(|parsed| parsed.len() < before) {
                            self.warn("invalid vector region paints were skipped");
                        }
                        // A shared paint style the region shows stays linked; its own paints are
                        // what it shows when the style isn't there. Variables bound to the style's
                        // paints are the style's, so only an unlinked region keeps its own.
                        region.fill_style = source.get(FIG_REGION_FILL_STYLE).and_then(Value::as_str).map(clip_str).and_then(|sid| {
                            let shows = |st: &Style| matches!(&st.kind, StyleKind::Paint { paints } if Some(paints) == region.fills.as_ref());
                            self.doc.style(sid).filter(|st| shows(st)).map(|st| st.id.clone())
                        });
                        if region.fill_style.is_none() {
                            self.region_bindings(region, list);
                        }
                    }
                }
                network
            })),
            None => j.get("vectorNetworkRef").map(|r| r.as_u64().and_then(|i| self.networks.get(usize::try_from(i).ok()?).cloned().flatten())),
        };
        if let Some(net) = net {
            match net {
                Some(mut network) => {
                    if self.fig_sources.is_some()
                        && n.is_mask
                        && network.regions.is_empty()
                        && (n.mask_type == figcraft_doc::MaskType::Vector || n.fills.iter().any(|p| p.visible))
                        && let Some(contour) = closed_mask_contour(&network)
                    {
                        network.regions.push(figcraft_doc::Region { loops: vec![contour], ..Default::default() });
                    }
                    n.kind = NodeKind::Vector { network: network.into() };
                    return false;
                }
                None => self.warn("invalid or oversized vector networks import as outlines"),
            }
        }
        let fills_shown = n.fills.iter().any(|p| p.visible);
        let strokes_shown = n.strokes.iter().any(|p| p.visible) && n.stroke.weight > 0.0;
        let fill = self.geometry(j, "fillGeometry");
        let stroke = self.geometry(j, "strokeGeometry");
        let ((path, winding), outline) = match (fill, stroke) {
            (_, Some(s)) if strokes_shown && !fills_shown => (s, true),
            (Some(f), _) => (f, false),
            (None, Some(s)) => (s, true),
            (None, None) => {
                self.warn("vectors without geometry are empty (export the file JSON with geometry=paths)");
                return false;
            }
        };
        let mut network = VectorNetwork::from_path(&path);
        for r in &mut network.regions {
            r.winding = winding;
        }
        n.kind = NodeKind::Vector { network: network.into() };
        outline
    }

    /// The paths of a `fillGeometry` / `strokeGeometry` list (node-local SVG path data).
    fn geometry(&mut self, j: &Value, key: &str) -> Option<(BezPath, WindingRule)> {
        let mut out = BezPath::new();
        let mut winding = None;
        for p in list(j, key) {
            let Some(d) = text(p, "path") else { continue };
            if d.len() > MAX_PATH_BYTES {
                self.warn("very long vector paths were skipped");
                continue;
            }
            match figcraft_doc::geom::svg_path(d) {
                Ok(bp) if sane(&bp) && out.elements().len() + bp.elements().len() <= MAX_PATH_ELEMENTS => {
                    winding.get_or_insert(if text(p, "windingRule") == Some("EVENODD") { WindingRule::EvenOdd } else { WindingRule::NonZero });
                    out.extend(bp);
                }
                _ => self.warn("invalid or oversized vector path data was skipped"),
            }
        }
        (!out.elements().is_empty()).then(|| (out, winding.unwrap_or_default()))
    }

    /// Component property definitions (variant ones are implied by the variant names).
    fn prop_defs(&mut self, owner: NodeId, j: &'a Value) -> BTreeMap<String, PropDef> {
        let mut out = BTreeMap::new();
        for (name, d) in j.get("componentPropertyDefinitions").and_then(Value::as_object).into_iter().flatten().take(256) {
            let default = d.get("defaultValue");
            let def = match text(d, "type") {
                Some("BOOLEAN") => PropDef::Boolean { default: default.and_then(bool_of).unwrap_or(true) },
                Some("TEXT") => PropDef::Text { default: default.and_then(Value::as_str).unwrap_or("").to_string() },
                Some("INSTANCE_SWAP") => {
                    if let Some(r) = default.and_then(Value::as_str) {
                        self.swap_defaults.push((owner, name.clone(), r.to_string()));
                    }
                    continue;
                }
                Some("VARIANT") => continue,
                Some("SLOT") => {
                    if let Some(d) = default {
                        self.slot_defaults.insert((owner, name.clone()), d);
                    }
                    self.slot_notes(d);
                    PropDef::Slot { preferred: Vec::new(), settings: Default::default() }
                }
                _ => {
                    self.warn("unknown component property types were skipped");
                    continue;
                }
            };
            out.insert(name.clone(), def);
        }
        out
    }

    /// Notes on what a slot property sets that the editor doesn't keep: preferred components (keys
    /// of library components, not layers of the file) and limits on its content.
    fn slot_notes(&mut self, d: &Value) {
        if !list(d, "preferredValues").is_empty() {
            self.warn("preferred slot component keys cannot be resolved to file nodes and were skipped");
        }
        // Insertion and empty-slot display only change editing aids, not what the file shows.
        let s = d.get("slotSettings");
        let limit = |k: &str| s.and_then(|s| num(s, k)).is_some_and(|n| n != 0.0);
        if limit("minChildren") || limit("maxChildren") || s.and_then(|s| flag(s, "allowPreferredValuesOnly")) == Some(true) {
            self.warn("non-default slot settings are not represented and were skipped");
        }
    }

    fn defined_style(&self, id: &str) -> Option<&Style> {
        self.defined_styles.get(id).and_then(|&i| self.doc.styles.get(i))
    }

    /// Shared styles with their values (`styleDefinitions`, written by the `.fig` import: a list of
    /// `{id, name, description, styleType, node}`, the node being a layer that shows the style), in
    /// the file's order. Layers then link to them; styles that no layer uses come across too.
    fn style_definitions(&mut self, v: &'a Value) {
        for d in list(v, "styleDefinitions").iter().take(MAX_STYLES) {
            let (Some(id), Some(node)) = (text(d, "id").filter(|i| !i.is_empty()).map(clip_str), d.get("node")) else { continue };
            if self.style_ids.contains(id) {
                continue;
            }
            let kind = match text(d, "styleType") {
                Some("FILL") => StyleKind::Paint { paints: props::paints(self, node, "fills").unwrap_or_default() },
                Some("EFFECT") => StyleKind::Effect { effects: props::effects(self, node) },
                Some("GRID") => StyleKind::Grid { grids: props::layout_grids(node) },
                Some("TEXT") => {
                    // The sample layer carries the paragraph-level values too (#1829).
                    let td = text::text_data(self, node);
                    StyleKind::Text { style: td.style.as_text_style(), paragraph: Box::new(td.paragraph_style()) }
                }
                _ => continue,
            };
            let name = text(d, "name").filter(|s| !s.is_empty()).map_or_else(|| format!("Style {id}"), |s| clip_str(s).to_string());
            let description = text(d, "description").map(|s| clip_str(s).to_string()).unwrap_or_default();
            // The sample layer's variable bindings on what the style holds are the style's.
            let mut sample = Node::new(NodeId(0), NodeKind::Rectangle, "", 0.0, 0.0);
            let slot = match &kind {
                StyleKind::Paint { paints } => {
                    sample.fills.clone_from(paints);
                    "fill"
                }
                StyleKind::Effect { effects } => {
                    sample.effects.clone_from(effects);
                    "effect"
                }
                StyleKind::Grid { grids } => {
                    sample.kind = NodeKind::Frame;
                    sample.grids.clone_from(grids);
                    "grid"
                }
                StyleKind::Text { .. } => {
                    sample.kind = NodeKind::Text(text::text_data(self, node).into());
                    "text"
                }
                StyleKind::Animation { .. } => continue,
            };
            self.bindings(&mut sample, node);
            let bound = sample.bound.iter().filter_map(|(k, v)| Some((style_binding(slot, k)?, v.clone()))).collect();
            self.style_ids.insert(id.to_string());
            self.defined_styles.insert(id.to_string(), self.doc.styles.len());
            self.doc.styles.push(Style { id: id.to_string(), name, description, kind, bound });
        }
    }

    /// Shared styles the layer uses: the metadata names them, the layer supplies the values.
    fn link_styles(&mut self, n: &mut Node, j: &Value) {
        for (slot, sid) in j.get("styles").and_then(Value::as_object).into_iter().flatten() {
            let Some(sid) = sid.as_str().map(clip_str) else { continue };
            let (kind, target) = match slot.as_str() {
                "fill" | "fills" => (StyleKind::Paint { paints: n.fills.clone() }, &mut n.styles.fill),
                "stroke" | "strokes" => (StyleKind::Paint { paints: n.strokes.clone() }, &mut n.styles.stroke),
                "effect" | "effects" => (StyleKind::Effect { effects: n.effects.clone() }, &mut n.styles.effect),
                "grid" | "grids" => (StyleKind::Grid { grids: n.grids.clone() }, &mut n.styles.grid),
                "text" => match &n.kind {
                    NodeKind::Text(t) => {
                        (StyleKind::Text { style: t.style.as_text_style(), paragraph: Box::new(t.paragraph_style()) }, &mut n.styles.text)
                    }
                    _ => continue,
                },
                _ => continue,
            };
            *target = Some(sid.to_string());
            if self.style_ids.contains(sid) {
                continue;
            }
            let meta = self.style_meta.get(sid);
            let name =
                meta.and_then(|m| text(m, "name")).filter(|s| !s.is_empty()).map_or_else(|| format!("Style {sid}"), |s| clip_str(s).to_string());
            let description = meta.and_then(|m| text(m, "description")).map(|s| clip_str(s).to_string()).unwrap_or_default();
            self.style_ids.insert(sid.to_string());
            self.doc.styles.push(Style { id: sid.to_string(), name, description, kind, bound: BTreeMap::new() });
        }
        if self.fig_sources.is_some()
            && let Some(t) = n.kind.text()
            && !t.runs.is_empty()
        {
            n.styles.text = t.text_style_link().flatten().map(str::to_owned);
        }
    }

    /// Variables bound to what a layer takes from a shared style belong to the style: a style
    /// without bindings of its own takes them from the first layer that has some, and the layers
    /// keep none on those fields (the style gives them their values, each in its own modes). A
    /// style the file's own style node built (`styleDefinitions`) is authoritative: it never takes
    /// a layer's bindings, and the layer keeps them.
    fn styles_take_bindings(&mut self) {
        let ids: Vec<NodeId> = self.doc.nodes().filter(|n| !n.styles.is_empty() && !n.bound.is_empty()).map(|n| n.id).collect();
        for id in ids {
            let Some((refs, bound)) = self.doc.node(id).map(|n| (n.styles.clone(), n.bound.clone())) else { continue };
            let mut moved: Vec<String> = Vec::new();
            for (slot, sid) in [("fill", refs.fill), ("stroke", refs.stroke), ("effect", refs.effect), ("grid", refs.grid), ("text", refs.text)] {
                let Some(sid) = sid else { continue };
                let found: Vec<(String, String, String)> =
                    bound.iter().filter_map(|(k, v)| Some((k.clone(), style_binding(slot, k)?, v.clone()))).collect();
                if found.is_empty() {
                    continue;
                }
                // A style the file's own style node built never takes a layer's binding. A style
                // that has bindings already keeps them: only what agrees leaves the layer.
                let Some(st) = self.doc.styles.iter_mut().find(|s| s.id == sid) else { continue };
                let takes = st.bound.is_empty() && !self.defined_styles.contains_key(sid.as_str());
                for (key, style_key, var) in found {
                    if takes {
                        st.bound.insert(style_key, var);
                    } else if st.bound.get(&style_key) != Some(&var) {
                        continue;
                    }
                    moved.push(key);
                }
            }
            if !moved.is_empty()
                && let Ok(n) = self.doc.get_mut(id)
            {
                n.bound.retain(|k, _| !moved.contains(k));
            }
        }
    }

    /// The document image key for an `imageRef`: its bytes when the resolver has them, else a
    /// missing-image placeholder stored under the `imageRef` itself when that name can legitimately be an
    /// archive member (`is_valid_key`) and claims no content hash (`claims_content_hash`: the
    /// placeholder's bytes don't hash to it); any other name shares the `rest-image-missing`
    /// placeholder.
    pub(crate) fn image_key(&mut self, image_ref: &str) -> String {
        if let Some(k) = self.image_keys.get(image_ref) {
            return k.clone();
        }
        let resolved = if image_ref.is_empty() { None } else { (self.images)(image_ref) };
        if self.renditions.is_some_and(|rs| rs.contains_source(image_ref))
            && resolved.as_deref().is_some_and(|b| crate::fig::image_reference(b) == image_ref && ImageData::is_still_png_or_jpeg(b))
        {
            self.verified_rendition_sources.insert(image_ref.to_owned());
        }
        let key = match resolved.and_then(|b| crate::add_image(&mut self.doc, b).ok()) {
            Some((hash, _, _)) => hash,
            None => {
                self.missing_images += 1;
                // A design file's (or a paste's) image fill names its image by hash: one note per
                // fill, counted, read the same in every language.
                if self.fig_sources.is_some() {
                    self.warn("image fills whose image isn't in the file show a missing-image placeholder and keep its name");
                }
                // An `imageRef` arrives from an untrusted file, and keys become archive member
                // names on save: a name that can't legitimately be one must not reach the map,
                // nor one claiming a content hash the placeholder's bytes don't have.
                let candidate = if image_ref.is_empty() { MISSING_IMAGE } else { clip_str(image_ref) };
                let named = ImageData::is_valid_key(candidate) && !ImageData::claims_content_hash(candidate);
                let key = if named { candidate } else { MISSING_IMAGE };
                let key = key.to_string();
                if !self.doc.images.contains_key(&key)
                    && let Some(png) = missing_image_placeholder()
                {
                    self.doc.images.insert(key.clone(), ImageData::new(Arc::new(png.to_vec()), PLACEHOLDER_SIDE, PLACEHOLDER_SIDE));
                }
                key
            }
        };
        self.image_keys.insert(image_ref.to_string(), key.clone());
        key
    }

    fn is_component(&self, id: NodeId) -> bool {
        self.doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))
    }

    /// The component a REST id names, if it is in the file.
    fn component(&self, rest_id: &str) -> Option<NodeId> {
        self.ids.get(rest_id).copied().filter(|c| self.is_component(*c))
    }

    /// Cross-references that need every layer imported first.
    fn finish(&mut self) {
        // First: instances resolved below copy layers, and a copy re-points the patterns it
        // carries by node id, which these aren't yet.
        self.link_patterns();
        // A `.fig` import (its sources are taken below) noted each missing image already.
        let fig = self.fig_sources.is_some();
        self.resolve_swap_defaults();
        // Variants share their set's property definitions.
        for (set, defs) in std::mem::take(&mut self.set_defs) {
            for v in self.doc.node(set).map(|s| s.children.clone()).unwrap_or_default() {
                if let Some(NodeKind::Component { props, .. }) = self.doc.node_mut(v).map(|n| &mut n.kind) {
                    for (k, d) in &defs {
                        props.entry(k.clone()).or_insert_with(|| d.clone());
                    }
                }
            }
        }
        self.resolve_instances();
        self.resolve_boards();
        if let Some(sources) = self.fig_sources.take() {
            let missing = sources.apply(&mut self.doc, &self.ids);
            if missing > 0 {
                self.warn(format!("{missing} .fig instance source link(s) could not be resolved and were left unlinked"));
            }
        }
        self.rename_props();
        for (id, j) in std::mem::take(&mut self.protos) {
            let list = self.interactions(id, j);
            if let Some(n) = self.doc.node_mut(id) {
                n.interactions = list;
            }
        }
        for (page, name, start) in std::mem::take(&mut self.flows) {
            let Some(&id) = self.ids.get(&start) else { continue };
            if self.doc.page_of(id) == Some(page)
                && let Some(NodeKind::Page { flows, .. }) = self.doc.node_mut(page).map(|n| &mut n.kind)
            {
                flows.push(Flow { name, start: id, description: String::new(), formatted: false });
            }
        }
        if self.missing_images > 0 && !fig {
            let n = self.missing_images;
            let (s, verb) = if n == 1 { ("", "shows") } else { ("s", "show") };
            self.warn(format!(
                "{n} image{s} without image data {verb} a missing-image placeholder, named by its imageRef when that can legitimately name a file and by the shared name otherwise (put the downloaded images, named by imageRef, in an `images` folder next to the JSON)"
            ));
        }
        let unused = self.style_meta.keys().filter(|k| !self.doc.styles.iter().any(|s| s.id == **k)).count();
        if unused > 0 {
            let (s, verb) = if unused == 1 { ("", "was") } else { ("s", "were") };
            self.warn(format!("{unused} style{s} that no layer uses {verb} skipped (the file JSON carries style values only on layers)"));
        }
    }

    /// Keep the file's own identity of a main (and of every layer in it) in the layer's plugin data,
    /// so instances pasted later can find mains pasted earlier: `fig.guid` (unique within one
    /// file), `fig.key` (a library component's key, unique everywhere). Instances keep their
    /// main's guid as `fig.main`. Only layers the file really holds (not the copies an instance
    /// expands) are recorded.
    fn record_identity(&mut self, id: NodeId, rest_id: &str, ty: &str, j: &Value) {
        let meta = j.get(FIG_SOURCE_FIELD);
        if meta.and_then(|m| m.get("expanded")).and_then(Value::as_bool) != Some(false) || rest_id.starts_with('I') || rest_id.len() > 41 {
            return;
        }
        let is_main = matches!(ty, "COMPONENT" | "COMPONENT_SET");
        let in_main = is_main
            || self
                .doc
                .ancestors(id)
                .into_iter()
                .any(|a| self.doc.node(a).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. })));
        let main = (ty == "INSTANCE").then(|| text(j, "componentId")).flatten().filter(|m| m.len() <= 41);
        if !in_main && main.is_none() {
            return;
        }
        let key = meta.and_then(|m| m.get("key")).and_then(Value::as_str).filter(|k| is_main && !k.is_empty());
        let Some(n) = self.doc.node_mut(id) else { return };
        if in_main {
            n.plugin_data.insert("fig.guid".into(), rest_id.into());
        }
        if let Some(k) = key {
            n.plugin_data.insert("fig.key".into(), k.into());
        }
        if let Some(m) = main {
            n.plugin_data.insert("fig.main".into(), m.into());
        }
    }

    /// Keep main `id`'s library key (its entry in the response's `components` or `componentSets`)
    /// as `fig.key`, so a library published from this file can link the frames other files'
    /// imports leave for its instances (#2442).
    fn record_key(&mut self, id: NodeId, rest_id: &str, ty: &str) {
        let meta = if ty == "COMPONENT" { &self.component_meta } else { &self.set_meta };
        if let Some(k) = library_key(meta, rest_id).map(str::to_string)
            && let Some(n) = self.doc.node_mut(id)
        {
            n.plugin_data.insert("fig.key".into(), k);
        }
    }

    /// An instance imported as `frame` because its main (`main`, a REST id) isn't in the file
    /// keeps that main's library key ([`figcraft_doc::FIGMA_MAIN_KEY`]) and its property values
    /// ([`figcraft_doc::FIGMA_MAIN_PROPS`]), so `library.relink` can make it an instance again.
    /// Whether the response gave the main a key.
    fn keep_main_key(&mut self, frame: NodeId, main: Option<&str>, j: &Value) -> bool {
        if self.fig_sources.is_some() && !self.keep_identity {
            return false;
        }
        let key = main.and_then(|m| library_key(&self.component_meta, m)).map(str::to_string);
        let pasted_main = main.filter(|m| self.keep_identity && !m.is_empty() && m.len() <= 41);
        if key.is_none() && pasted_main.is_none() {
            return false;
        }
        // Text and boolean values only: an instance swap value names a layer by its id in this
        // document, which a copy of the frame into another file would carry along unchanged.
        let props: serde_json::Map<String, Value> =
            self.instance_props(j).into_iter().filter(|(_, v)| matches!(v, Value::String(_) | Value::Bool(_))).collect();
        let Some(n) = self.doc.node_mut(frame) else { return false };
        if let Some(m) = pasted_main {
            n.plugin_data.insert("fig.main".into(), m.into());
        }
        if let Some(key) = &key {
            n.plugin_data.insert(figcraft_doc::FIGMA_MAIN_KEY.into(), key.clone());
        }
        if !props.is_empty() {
            n.plugin_data.insert(figcraft_doc::FIGMA_MAIN_PROPS.into(), Value::Object(props).to_string());
        }
        key.is_some()
    }

    /// Point each pattern paint at the layer it tiles ([`props::pattern`]); one whose layer
    /// wasn't imported is dropped.
    fn link_patterns(&mut self) {
        if self.pattern_sources.is_empty() {
            return;
        }
        let sources: Vec<Option<u64>> = std::mem::take(&mut self.pattern_sources).iter().map(|id| self.ids.get(id).map(|n| n.0)).collect();
        let mut missing = 0usize;
        let mut link = |paints: &mut Vec<Paint>| {
            paints.retain_mut(|p| match &mut p.kind {
                PaintKind::Pattern(pt) => match usize::try_from(pt.source).ok().and_then(|i| sources.get(i).copied().flatten()) {
                    Some(id) => {
                        pt.source = id;
                        true
                    }
                    None => {
                        missing += 1;
                        false
                    }
                },
                _ => true,
            });
        };
        let is_pattern = |p: &Paint| matches!(p.kind, PaintKind::Pattern(_));
        let with: Vec<NodeId> = self
            .doc
            .nodes()
            .filter(|n| {
                n.fills.iter().chain(&n.strokes).any(is_pattern)
                    || matches!(&n.kind, NodeKind::Vector { network } if network.regions.iter().filter_map(|r| r.fills.as_ref()).flatten().any(is_pattern))
            })
            .map(|n| n.id)
            .collect();
        for id in with {
            let Some(n) = self.doc.node_mut(id) else { continue };
            link(&mut n.fills);
            link(&mut n.strokes);
            if let NodeKind::Vector { network } = &mut n.kind {
                for fills in network.regions.iter_mut().filter_map(|r| r.fills.as_mut()) {
                    link(fills);
                }
            }
        }
        for style in &mut self.doc.styles {
            if let StyleKind::Paint { paints } = &mut style.kind {
                link(paints);
            }
        }
        if missing > 0 {
            self.warn(format!("{missing} pattern paint(s) tile a layer that wasn't imported and were skipped"));
        }
    }

    fn resolve_swap_defaults(&mut self) {
        for (owner, name, rest_id) in std::mem::take(&mut self.swap_defaults) {
            let Some(c) = self.component(&rest_id) else {
                if self.capped_mains.contains(&rest_id) {
                    self.warn("instance swap properties whose default component was past the layer limit were skipped");
                } else {
                    self.warn("instance swap properties whose default component isn't in the file were skipped");
                }
                continue;
            };
            let def = PropDef::InstanceSwap { default: c, preferred: Vec::new() };
            if let Some(defs) = self.set_defs.get_mut(&owner) {
                defs.insert(name, def);
            } else if let Some(NodeKind::Component { props, .. }) = self.doc.node_mut(owner).map(|n| &mut n.kind) {
                props.insert(name, def);
            }
        }
    }

    /// Turn the instance frames whose main component is in the file into instances. Instances of
    /// outside components, and instances that would nest a component inside itself (directly or
    /// through other components), stay frames.
    fn resolve_instances(&mut self) {
        let frames: BTreeSet<NodeId> = self.instances.iter().map(|(i, _)| *i).collect();
        let mut links: Vec<(NodeId, NodeId, &'a Value)> = Vec::new();
        for (inst, j) in std::mem::take(&mut self.instances) {
            let main = text(j, "componentId");
            match main.and_then(|r| self.component(r)) {
                None if main.is_some_and(|r| self.capped_mains.contains(r)) => {
                    self.warn("instances whose component was past the layer limit were imported as frames");
                }
                None => {
                    self.warn("instances of components that aren't in the file were imported as frames");
                    if self.keep_main_key(inst, main, j) {
                        self.warn(
                            "instances of library components imported as frames keep their component's key, so Link instances to library links them once the library is added",
                        );
                    }
                }
                Some(c) if self.doc.is_ancestor(c, inst) => self.warn("instances inside their own main component were imported as frames"),
                Some(c) => links.push((inst, c, j)),
            }
        }
        let owner = |doc: &Document, id: NodeId| {
            doc.ancestors(id).into_iter().find(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. })))
        };
        let mut uses: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for (inst, c, _) in &links {
            if let Some(o) = owner(&self.doc, *inst) {
                uses.entry(o).or_default().push(*c);
            }
        }
        let groups = cycle_groups(&uses);
        let mut linked = Vec::new();
        for (inst, c, j) in links {
            if owner(&self.doc, inst).is_some_and(|o| groups.get(&o).is_some_and(|g| groups.get(&c) == Some(g))) {
                self.warn("instances that would nest a component inside itself were imported as frames");
                continue;
            }
            let props = self.instance_props(j);
            let main_key = self.keep_identity.then(|| self.doc.node(c)?.plugin_data.get("fig.key").cloned()).flatten();
            if let Some(n) = self.doc.node_mut(inst) {
                if let Some(k) = main_key {
                    n.plugin_data.insert(figcraft_doc::FIGMA_MAIN_KEY.into(), k);
                }
                n.kind = NodeKind::Instance { component: c, props };
                linked.push((inst, j));
            }
        }
        self.resolve_slots(&frames, &linked);
        // Overridden fields the file lists, on the instance and its layers.
        for (inst, j) in linked {
            for o in list(j, "overrides") {
                let Some(&id) = text(o, "id").and_then(|r| self.ids.get(r)) else { continue };
                if !(id == inst || self.doc.is_ancestor(inst, id)) {
                    continue;
                }
                let groups: Vec<&'static str> = list(o, "overriddenFields").iter().filter_map(Value::as_str).filter_map(override_group).collect();
                if let Some(n) = self.doc.node_mut(id) {
                    n.overrides.extend(groups.into_iter().map(str::to_string));
                }
            }
        }
    }

    /// `SLOT` layers. In a main component a slot is bound to its slot property: the one the layer
    /// references, else the one named like it, else the main's only slot property left. In an
    /// instance it follows its main's slot, and holds the instance's own content (kept across syncs)
    /// unless the instance's value of the property is the main's default content (without the
    /// values to compare, a slot holding layers keeps them as its own). A slot without a property
    /// stays a frame. `frames`: every instance
    /// layer of the file, `linked`: those that became instances.
    fn resolve_slots(&mut self, frames: &BTreeSet<NodeId>, linked: &[(NodeId, &'a Value)]) {
        let linked: BTreeMap<NodeId, &Value> = linked.iter().copied().collect();
        let mut bound: BTreeSet<(NodeId, String)> = BTreeSet::new();
        for (id, j) in std::mem::take(&mut self.slots) {
            // The nearest main component or instance above the slot owns it; in an instance whose
            // main isn't in the file (a frame), the slot stays a frame too.
            let owner = self.doc.ancestors(id).into_iter().find_map(|a| match self.doc.node(a).map(|n| &n.kind) {
                Some(NodeKind::Instance { component, .. }) => Some(linked.get(&a).map(|j| (*component, Some(*j)))),
                Some(NodeKind::Component { .. }) => Some(Some((a, None))),
                _ => frames.contains(&a).then_some(None),
            });
            let Some(owner) = owner else {
                self.warn("slot layers without a matching slot property were imported as frames");
                continue;
            };
            let Some((main, inst)) = owner else { continue };
            let Some(NodeKind::Component { props, .. }) = self.doc.node(main).map(|n| &n.kind) else { continue };
            let defs: Vec<&String> = props.iter().filter(|(_, d)| matches!(d, PropDef::Slot { .. })).map(|(k, _)| k).collect();
            let layer = text(j, "name").unwrap_or_default();
            let refs: Vec<&str> =
                j.get("componentPropertyReferences").and_then(Value::as_object).into_iter().flatten().filter_map(|(_, v)| v.as_str()).collect();
            // An instance's slot is matched against all of its main's slot properties.
            let free: Vec<&&String> = defs.iter().filter(|d| inst.is_some() || !bound.contains(&(main, (**d).clone()))).collect();
            let name = defs
                .iter()
                .find(|d| refs.contains(&d.as_str()))
                .or_else(|| defs.iter().find(|d| short_prop_name(d) == layer))
                .or_else(|| if free.len() == 1 { free.first().copied() } else { None })
                .map(|d| (*d).clone());
            let Some(n) = self.doc.node(id) else { continue };
            let has_content = !n.children.is_empty();
            let Some(inst) = inst else {
                match name.filter(|p| bound.insert((main, p.clone()))) {
                    Some(p) => {
                        if let Some(n) = self.doc.node_mut(id) {
                            n.prop_refs.insert("slot".into(), p);
                        }
                    }
                    None => self.warn("slot layers without a matching slot property were imported as frames"),
                }
                continue;
            };
            let set = self.doc.node(main).and_then(|n| n.parent);
            let default =
                name.as_ref().and_then(|p| [Some(main), set].into_iter().flatten().find_map(|o| self.slot_defaults.get(&(o, p.clone())).copied()));
            let value = name.as_ref().and_then(|p| inst.get("componentProperties")?.get(p)?.get("value"));
            let own = name.is_some()
                && match (value, default) {
                    (Some(v), Some(d)) => v != d,
                    _ => has_content,
                };
            if own && let Some(n) = self.doc.node_mut(id) {
                n.overrides.insert("slot".into());
            }
        }
    }

    /// An instance's property values (variant values are implied by the main it shows).
    fn instance_props(&self, j: &Value) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        for (name, p) in j.get("componentProperties").and_then(Value::as_object).into_iter().flatten().take(256) {
            let value = p.get("value");
            let v = match text(p, "type") {
                Some("BOOLEAN") => value.and_then(bool_of).map(Value::Bool),
                Some("TEXT") => value.and_then(Value::as_str).map(|s| Value::String(s.to_string())),
                Some("INSTANCE_SWAP") => value.and_then(Value::as_str).and_then(|r| self.component(r)).map(|c| Value::from(c.0)),
                _ => None,
            };
            if let Some(v) = v {
                out.insert(name.clone(), v);
            }
        }
        out
    }

    /// Component property names drop their `#id` suffix ("Label#12:3" → "Label") unless that
    /// would merge two different properties.
    fn rename_props(&mut self) {
        let mut by_short: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let ids: Vec<NodeId> = self.doc.ids().collect();
        for n in ids.iter().filter_map(|i| self.doc.node(*i)) {
            let keys: Vec<&String> = match &n.kind {
                NodeKind::Component { props, .. } => props.keys().collect(),
                NodeKind::Instance { props, .. } => props.keys().collect(),
                _ => Vec::new(),
            };
            for k in keys.into_iter().chain(n.prop_refs.values()) {
                by_short.entry(short_prop_name(k).to_string()).or_default().insert(k.clone());
            }
        }
        let rename: BTreeMap<String, String> = by_short
            .into_iter()
            .filter(|(_, raws)| raws.len() == 1)
            .filter_map(|(short, raws)| raws.into_iter().next().filter(|r| *r != short).map(|r| (r, short)))
            .collect();
        if rename.is_empty() {
            return;
        }
        let re = |k: &String| rename.get(k).cloned().unwrap_or_else(|| k.clone());
        for id in ids {
            let Some(n) = self.doc.node(id) else { continue };
            let bound_prop = |k: &String| k.strip_prefix(variables::PROP_BINDING).is_some_and(|p| rename.contains_key(p));
            let touches = n.prop_refs.values().any(|v| rename.contains_key(v))
                || n.bound.keys().any(bound_prop)
                || match &n.kind {
                    NodeKind::Component { props, .. } => props.keys().any(|k| rename.contains_key(k)),
                    NodeKind::Instance { props, .. } => props.keys().any(|k| rename.contains_key(k)),
                    _ => false,
                };
            if !touches {
                continue;
            }
            let Some(n) = self.doc.node_mut(id) else { continue };
            for v in n.prop_refs.values_mut() {
                *v = re(v);
            }
            // Component property bindings follow their property's name.
            n.bound = std::mem::take(&mut n.bound)
                .into_iter()
                .map(|(k, v)| match k.strip_prefix(variables::PROP_BINDING) {
                    Some(p) => (format!("{}{}", variables::PROP_BINDING, re(&p.to_string())), v),
                    None => (k, v),
                })
                .collect();
            match &mut n.kind {
                NodeKind::Component { props, .. } => *props = std::mem::take(props).into_iter().map(|(k, d)| (re(&k), d)).collect(),
                NodeKind::Instance { props, .. } => *props = std::mem::take(props).into_iter().map(|(k, d)| (re(&k), d)).collect(),
                _ => {}
            }
        }
    }
}

/// "Label#12:3" → "Label".
pub fn short_prop_name(raw: &str) -> &str {
    match raw.rsplit_once('#') {
        Some((name, id)) if !name.is_empty() && !id.is_empty() && id.chars().all(|c| c.is_ascii_digit() || c == ':') => name,
        _ => raw,
    }
}

/// The strongly connected component of every component that takes part in `uses`, found once in
/// linear time with hash lookups, so each link check is a constant-time lookup. A link from `o` to `c`
/// lies on a cycle exactly when both share a component.
fn cycle_groups(uses: &HashMap<NodeId, Vec<NodeId>>) -> HashMap<NodeId, usize> {
    struct Walk<'g> {
        uses: &'g HashMap<NodeId, Vec<NodeId>>,
        index: HashMap<NodeId, usize>,
        low: HashMap<NodeId, usize>,
        on_stack: HashSet<NodeId>,
        stack: Vec<NodeId>,
        work: Vec<(NodeId, std::vec::IntoIter<NodeId>)>,
        group: HashMap<NodeId, usize>,
        groups: usize,
    }
    impl Walk<'_> {
        fn enter(&mut self, n: NodeId) {
            let at = self.index.len();
            self.index.insert(n, at);
            self.low.insert(n, at);
            self.stack.push(n);
            self.on_stack.insert(n);
            let children: Vec<NodeId> = self.uses.get(&n).into_iter().flatten().copied().collect();
            self.work.push((n, children.into_iter()));
        }
        fn run(&mut self, start: NodeId) {
            self.enter(start);
            while let Some((n, children)) = self.work.last_mut() {
                let n = *n;
                if let Some(m) = children.next() {
                    if !self.index.contains_key(&m) {
                        self.enter(m);
                    } else if self.on_stack.contains(&m) {
                        let m_index = self.index.get(&m).copied().unwrap_or(0);
                        let low = self.low.get(&n).copied().unwrap_or(0);
                        self.low.insert(n, low.min(m_index));
                    }
                    continue;
                }
                self.work.pop();
                let low = self.low.get(&n).copied().unwrap_or(0);
                if self.index.get(&n).copied() == Some(low) {
                    while let Some(top) = self.stack.pop() {
                        self.on_stack.remove(&top);
                        self.group.insert(top, self.groups);
                        if top == n {
                            break;
                        }
                    }
                    self.groups += 1;
                }
                if let Some((parent, _)) = self.work.last() {
                    let parent_low = self.low.get(parent).copied().unwrap_or(0);
                    self.low.insert(*parent, parent_low.min(low));
                }
            }
        }
    }
    let mut walk = Walk {
        uses,
        index: HashMap::new(),
        low: HashMap::new(),
        on_stack: HashSet::new(),
        stack: Vec::new(),
        work: Vec::new(),
        group: HashMap::new(),
        groups: 0,
    };
    for n in uses.keys().chain(uses.values().flatten()).copied() {
        if !walk.index.contains_key(&n) {
            walk.run(n);
        }
    }
    walk.group
}

/// The override group of an overridden field name.
fn override_group(field: &str) -> Option<&'static str> {
    Some(match field {
        "fills" | "fillStyleId" => "fills",
        "strokes"
        | "strokeStyleId"
        | "strokeWeight"
        | "strokeAlign"
        | "strokeCap"
        | "strokeJoin"
        | "strokeDashes"
        | "individualStrokeWeights"
        | "strokeTopWeight"
        | "strokeRightWeight"
        | "strokeBottomWeight"
        | "strokeLeftWeight" => "strokes",
        "effects" | "effectStyleId" => "effects",
        "opacity" => "opacity",
        "visible" => "visible",
        "name" => "name",
        "cornerRadius"
        | "rectangleCornerRadii"
        | "topLeftRadius"
        | "topRightRadius"
        | "bottomLeftRadius"
        | "bottomRightRadius"
        | "cornerSmoothing"
        | "cornerStyle" => "corners",
        "characters" => "characters",
        "fontName"
        | "fontFamily"
        | "fontStyle"
        | "fontWeight"
        | "fontSize"
        | "letterSpacing"
        | "lineHeight"
        | "textCase"
        | "textDecoration"
        | "textStyleId"
        | "textAlignHorizontal"
        | "textAlignVertical"
        | "textAutoResize"
        | "paragraphSpacing"
        | "paragraphIndent"
        | "listSpacing"
        | "hangingPunctuation"
        | "hangingList"
        | "textDecorationStyle"
        | "textDecorationThickness"
        | "textDecorationOffset"
        | "textDecorationSkipInk"
        | "textDecorationColor" => "textStyle",
        "width" | "height" | "size" => "size",
        "layoutSizingHorizontal"
        | "layoutSizingVertical"
        | "layoutGrow"
        | "layoutAlign"
        | "primaryAxisSizingMode"
        | "counterAxisSizingMode"
        | "minWidth"
        | "maxWidth"
        | "minHeight"
        | "maxHeight" => "resizing",
        "paddingLeft" | "paddingRight" | "paddingTop" | "paddingBottom" | "horizontalPadding" | "verticalPadding" => "padding",
        "itemSpacing" | "counterAxisSpacing" => "gap",
        "primaryAxisAlignItems" | "counterAxisAlignItems" => "alignment",
        "layoutGrids" | "gridStyleId" => "grids",
        "exportSettings" => "exports",
        "interactions" | "reactions" => "interactions",
        _ => return None,
    })
}

fn bool_of(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| match v.as_str() {
        Some("true") => Some(true),
        Some("false") => Some(false),
        _ => None,
    })
}

/// The library key the response's `components` or `componentSets` entry `meta` gives REST id `id`.
fn library_key<'a>(meta: &BTreeMap<&str, &'a Value>, id: &str) -> Option<&'a str> {
    meta.get(id).and_then(|m| text(m, "key")).filter(|k| !k.is_empty() && k.len() <= MAX_KEY)
}

fn description(meta: &BTreeMap<&str, &Value>, j: &Value) -> String {
    text(j, "id").and_then(|id| meta.get(id)).and_then(|m| text(m, "description")).map(|d| clip_str(d).to_string()).unwrap_or_default()
}

/// `{x, y, width, height}`.
fn rect(v: &Value) -> Option<Rect> {
    let (x, y) = (num(v, "x")?.clamp(-MAX_COORD, MAX_COORD), num(v, "y")?.clamp(-MAX_COORD, MAX_COORD));
    let (w, h) = (num(v, "width")?.clamp(0.0, MAX_SIZE), num(v, "height")?.clamp(0.0, MAX_SIZE));
    Some(Rect::new(x, y, x + w, y + h))
}

/// The box size whose bounds, rotated by `rot` radians, are `b`.
fn unrotated_size(b: Rect, rot: f64) -> (f64, f64) {
    let (bw, bh) = (b.width(), b.height());
    let (c, s) = (rot.cos().abs(), rot.sin().abs());
    if s < 1e-9 {
        return (bw, bh);
    }
    let det = c * c - s * s;
    if det.abs() > 0.05 {
        let (w, h) = ((bw * c - bh * s) / det, (bh * c - bw * s) / det);
        if w >= 0.0 && h >= 0.0 {
            return (w, h);
        }
    }
    // Near 45° the size is ambiguous: a box with the same proportions.
    (bw / (c + s), bh / (c + s))
}

/// `world` expressed in the space whose page transform is `parent`.
fn local(parent: Affine, world: Affine) -> Affine {
    let l = if parent.determinant().abs() > 1e-12 { parent.inverse() * world } else { Affine::translate(world.translation() - parent.translation()) };
    if l.as_coeffs().iter().all(|c| c.is_finite()) { l } else { Affine::IDENTITY }
}

/// A native design mask can carry a single closed outline without declaring its interior as
/// a region. Walk the original segment indices so curves and editable anchors survive. Open
/// paths, branches and disconnected contours provide no unambiguous single region.
fn closed_mask_contour(network: &VectorNetwork) -> Option<Vec<usize>> {
    let first = network.segments.first()?;
    let mut incident = vec![[None; 2]; network.vertices.len()];
    for (i, edge) in network.segments.iter().enumerate() {
        for vertex in [edge.a, edge.b] {
            *incident.get_mut(vertex)?.iter_mut().find(|slot| slot.is_none())? = Some(i);
        }
    }
    let mut contour = vec![0];
    let (mut vertex, mut last) = (first.b, 0);
    while vertex != first.a {
        let [Some(a), Some(b)] = *incident.get(vertex)? else { return None };
        last = if a == last { b } else { a };
        let edge = network.segments.get(last)?;
        vertex = if edge.a == vertex { edge.b } else { edge.a };
        contour.push(last);
    }
    (contour.len() == network.segments.len()).then_some(contour)
}

/// Finite path data within the coordinate cap.
/// A vector network in our own JSON shape, when it's within bounds and refers only to what it has.
pub(crate) fn network(v: &Value) -> Option<VectorNetwork> {
    use serde::Deserialize;
    let mut net = VectorNetwork::deserialize(v).ok()?;
    let entries: usize = net.regions.iter().flat_map(|r| &r.loops).map(Vec::len).sum();
    let coord = |x: f64| x.is_finite() && x.abs() <= MAX_COORD;
    let fits = net.vertices.len() + net.segments.len() + entries <= MAX_PATH_ELEMENTS
        && net.vertices.iter().all(|p| coord(p.x) && coord(p.y) && coord(p.radius))
        && net.segments.iter().all(|s| {
            [s.ta.0, s.ta.1, s.tb.0, s.tb.1].into_iter().all(coord)
                && s.stroke.and_then(|stroke| stroke.weight).is_none_or(|weight| (0.0..=MAX_SIZE).contains(&weight))
        });
    if !fits {
        return None;
    }
    // Region paints come only from the validated `.fig` mapper handoff, never from public JSON.
    for r in &mut net.regions {
        r.fills = None;
        r.paint_space = None;
        r.unlink();
    }
    for p in &mut net.vertices {
        p.radius = p.radius.clamp(0.0, MAX_SIZE);
    }
    net.sanitize();
    (!net.segments.is_empty()).then_some(net)
}

fn sane(p: &BezPath) -> bool {
    let b = p.bounding_box();
    [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD)
}

/// Side of the placeholder image (large enough that scaling it up stays flat).
const PLACEHOLDER_SIDE: u32 = 256;

/// The PNG standing in for image fills whose bytes aren't available (#1646): light grey crossed
/// by darker diagonal stripes, so it reads as an image that is missing, not as a grey the design
/// chose. Made once; [`is_missing_image`] recognises it.
pub fn missing_image_placeholder() -> Option<&'static [u8]> {
    static PNG: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    PNG.get_or_init(|| {
        // Stripes 6 px wide every 18 px across the diagonal, their edges anti-aliased, so they
        // stay clean when a fill scales the picture up.
        let (period, width) = (18.0f32, 6.0f32);
        let (ground, stripe) = ([0xE6u8, 0xE6, 0xE6], [0xB4u8, 0xB4, 0xB4]);
        let img = image::RgbaImage::from_fn(PLACEHOLDER_SIDE, PLACEHOLDER_SIDE, |x, y| {
            let t = ((x + y) as f32 + 1.0) / std::f32::consts::SQRT_2 % period;
            let inside = if t < width { t.min(width - t) + 0.5 } else { 0.5 - (t - width).min(period - t) };
            let k = inside.clamp(0.0, 1.0);
            let mix = |i: usize| (f32::from(ground[i]) + (f32::from(stripe[i]) - f32::from(ground[i])) * k).round() as u8;
            image::Rgba([mix(0), mix(1), mix(2), 0xFF])
        });
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    })
    .as_deref()
}

/// `data` is the placeholder an import stored for an image it didn't have.
pub fn is_missing_image(data: &ImageData) -> bool {
    missing_image_placeholder().is_some_and(|png| data.byte_len() == png.len() as u64 && data.bytes().is_some_and(|b| b.as_slice() == png))
}

/// The most a sweep may fall short of a turn and still be read as a whole one (radians, about
/// 0.06°): far more than 32-bit angles round by within a few hundred turns of zero, and far less
/// than any arc anyone draws.
const WHOLE_TURN_SLACK: f64 = 1e-3;

/// An ellipse's start brought within a turn, drawn the same: a start already within one is kept
/// as it is, one past a turn comes to [0, 2π). It is reduced the way the renderer's sine and
/// cosine see it, exactly, rather than by dividing by a rounded 2π, which drifts a little with
/// every turn.
pub(crate) fn start_within_a_turn(start: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    if !start.is_finite() || start.abs() < tau {
        return start;
    }
    // `rem_euclid` rounds a hair below zero up to 2π itself.
    let within = start.sin().atan2(start.cos()).rem_euclid(tau);
    if within < tau { within } else { 0.0 }
}
