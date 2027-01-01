use super::paste_shows::{any_shows, can_hide, is_masked};
use super::{
    Affine, BTreeMap, BTreeSet, Document, EngineError, ImageData, Node, NodeId, NodeKind, Result, Session, Value, bad, delete, get, id, json, num,
    ok, req_targets, roots, string, targets, vector_clipboard, z_sorted,
};

/// The copied form of the selection.
pub fn copy_to_clipboard(s: &mut Session, cmd: &str, ids: &[NodeId]) -> Result<()> {
    let ds = s.ds()?;
    // Pages are not layers: they can't be pasted anywhere.
    let layers: Vec<NodeId> = ids.iter().copied().filter(|i| !ds.doc.node(*i).is_some_and(Node::is_page)).collect();
    if layers.is_empty() && !ids.is_empty() {
        return Err(EngineError::Disabled(cmd.into(), "pages can't be copied; use page.duplicate".into()));
    }
    let (nodes, images, bounds) = copied(&ds.doc, &layers);
    if cmd == "edit.copy"
        && let Some(&first) = layers.first()
    {
        store_layer_props(s, first)?;
    }
    store_clipboard(s, cmd, nodes, images, bounds)
}

/// Make `nodes` (the copied layers, each root's transform in page space) the clipboard's layers.
pub(super) fn store_clipboard(
    s: &mut Session,
    cmd: &str,
    nodes: Vec<(NodeId, Vec<Node>)>,
    images: BTreeMap<String, ImageData>,
    bounds: Option<figcraft_geom::Rect>,
) -> Result<()> {
    let ds = s.ds()?;
    let (source, source_path, uid) = (ds.doc.clone(), ds.path.clone(), ds.uid);
    s.clipboard.moved_components = if cmd == "edit.cut" {
        nodes.iter().flat_map(|(_, sub)| sub).filter_map(|n| crate::library::cut_origin(&source, n.id)).collect()
    } else {
        Vec::new()
    };
    s.clipboard.undone_cut = None;
    s.clipboard.source = Some(source);
    s.clipboard.source_path = source_path;
    s.clipboard.source_doc = uid;
    s.clipboard.copied_components = nodes
        .iter()
        .filter(|(_, sub)| {
            cmd == "edit.copy" && sub.first().is_some_and(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }))
        })
        .map(|(root, _)| *root)
        .collect();
    s.clipboard.nodes = nodes;
    s.clipboard.images = images;
    s.clipboard.bounds = bounds;
    s.clipboard.layers_generation = s.clipboard.layers_generation.wrapping_add(1);
    Ok(())
}

pub(crate) type Copied = (Vec<(NodeId, Vec<Node>)>, BTreeMap<String, ImageData>, Option<figcraft_geom::Rect>);

pub(crate) fn copied(doc: &Document, ids: &[NodeId]) -> Copied {
    let ids = z_sorted(doc, &roots(doc, ids));
    let mut nodes = Vec::new();
    let mut images = BTreeMap::new();
    // A mind map layer hidden only by a fold is copied shown: a fold pasted with it hides it again.
    let away = crate::board::hidden_by_fold(doc);
    for i in &ids {
        let world = doc.world_transform(*i);
        let mut sub: Vec<Node> = doc.subtree(*i).into_iter().filter_map(|x| doc.node(x).cloned()).collect();
        sub.iter_mut().filter(|n| away.contains(&n.id)).for_each(|n| n.visible = true);
        // Store the root's transform in page space so pastes land where it was.
        if let Some(r) = sub.first_mut() {
            r.transform = world;
        }
        collect_images(doc, &sub, &mut images);
        nodes.push((*i, sub));
    }
    let bounds = doc.bounds_of(&ids);
    (nodes, images, bounds)
}

/// Every paint that can reference image bytes when a layer crosses a document boundary.
pub(super) fn layer_paints(n: &Node) -> impl Iterator<Item = &figcraft_color::Paint> {
    let regions = match &n.kind {
        NodeKind::Vector { network } => network.regions.as_slice(),
        _ => &[],
    };
    let region_paints = regions.iter().filter_map(|r| r.fills.as_deref()).flatten();
    let text_paints = n
        .kind
        .text()
        .into_iter()
        .flat_map(|t| std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)).filter_map(|s| s.fills.as_deref()).flatten());
    n.fills.iter().chain(&n.strokes).chain(region_paints).chain(text_paints)
}

/// The images the paints of `nodes` use, taken from `doc` into `images`.
pub(super) fn collect_images(doc: &Document, nodes: &[Node], images: &mut BTreeMap<String, ImageData>) {
    for n in nodes {
        for p in layer_paints(n) {
            if let figcraft_color::PaintKind::Image(img) = &p.kind {
                for hash in img.assets() {
                    if let Some(d) = doc.images.get(hash) {
                        images.entry(hash.to_owned()).or_insert_with(|| d.materialize().unwrap_or_else(|| d.clone()));
                    }
                }
            }
        }
    }
}

/// The markers around the copied layers in the clipboard's HTML, spelt as that format spells them.
pub const CLIP_OPEN: &str = "(figma)";

pub const CLIP_CLOSE: &str = "(/figma)";

/// Largest design data read from the clipboard: the `.fig` import's own canvas cap (256 MB). Its
/// base64 is checked first, so neither the text nor the decoded bytes can pass it.
const MAX_CLIP_DATA: usize = 256 * 1024 * 1024;

const MAX_CLIP_BASE64: usize = MAX_CLIP_DATA.div_ceil(3) * 4;

/// Base64 `text` (whitespace ignored, padding optional) when it fits [`MAX_CLIP_DATA`].
fn clip_base64(text: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    if text.bytes().filter(|b| !b.is_ascii_whitespace()).count() > MAX_CLIP_BASE64 {
        return None;
    }
    let b64: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(&b64).or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&b64)).ok()
}

/// Layers copied from another design app travel in the clipboard's HTML as a `.fig` canvas in
/// base64 between [`CLIP_OPEN`] and [`CLIP_CLOSE`]. This gives those bytes, or `None` when the HTML
/// holds no readable design data (it may just mention the marker).
pub fn design_clipboard_buffer(html: &str) -> Option<Vec<u8>> {
    let bytes = clip_base64(clipboard_canvas_span(html)?)?;
    figcraft_format::fig::is_fig(&bytes).then_some(bytes)
}

fn clipboard_canvas_span(html: &str) -> Option<&str> {
    Some(html.split_once(CLIP_OPEN)?.1.split_once(CLIP_CLOSE)?.0)
}

/// Match the design payload without depending on clipboard bridges' HTML wrappers.
pub fn design_clipboard_fingerprint(html: &str) -> Option<[u8; 32]> {
    use sha2::{Digest as _, Sha256};
    let canvas = clipboard_canvas_span(html)?;
    let metadata = html.split_once(META_OPEN)?.1.split_once(META_CLOSE)?.0;
    if canvas.len() > MAX_CLIP_BASE64 || metadata.len() > MAX_CLIP_METADATA {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(metadata);
    hash.update([0]);
    hash.update(canvas);
    Some(hash.finalize().into())
}

/// The markers around the copy's metadata (base64 of a JSON object) in the clipboard's HTML.
const META_OPEN: &str = "(figmeta)";

const META_CLOSE: &str = "(/figmeta)";

const MAX_CLIP_METADATA: usize = 8 * 1024 * 1024;

/// The clipboard's HTML for a FigCraft copy, as Figma's own copy writes it (#1917): the metadata
/// span (the file key the layer ids belong to) and the canvas span (a `.fig` message with the
/// copied layers and Figma's paste fields), so a paste in Figma lands as editable layers. The
/// plain text (`text`) travels alongside for apps that only read text.
///
/// `doc` is the scratch document holding only the copied layers and the components, styles and
/// variables they need; `layers` are the top-level layers it was built from. Returns `None` when
/// the canvas can't be built, in which case the copy falls back to the SVG mirror.
pub fn design_clipboard_html(doc: &Document, layers: &[NodeId], text: &str) -> Option<String> {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD;
    if layers.is_empty() {
        return None;
    }
    // ponytail: layer GUIDs are local to each export. Reuse source-file keys only with stable GUIDs.
    let file_key = format!("figcraft{}", figcraft_doc::NodeGuid::fresh());
    let paste_id = figcraft_format::fig::clipboard_paste_id();
    let (canvas, _warnings) = figcraft_format::fig::export_clipboard(doc, &file_key, paste_id).ok()?;
    let meta = serde_json::json!({
        "fileKey": file_key,
        "pasteID": paste_id,
        "dataType": "scene",
        "editorType": "design",
        "environment": "www.figma.com",
        "selectedNodeData": "",
        "imageHashes": {},
    });
    let meta = b64.encode(meta.to_string());
    let canvas = b64.encode(canvas);
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Some(format!(
        r#"<meta charset="utf-8"><span data-metadata="<!--{META_OPEN}{meta}{META_CLOSE}-->"></span><span data-buffer="<!--{CLIP_OPEN}{canvas}{CLIP_CLOSE}-->"></span><p>{}</p>"#,
        escape(text)
    ))
}

/// [`design_clipboard_html`] for the layers on the engine clipboard. `None` falls back to SVG or
/// text when the editable design would carry unselected mains or unseen variable values.
pub fn clipboard_design_html(s: &Session) -> Option<String> {
    let (scratch, top) = clipboard_design_document(s, true)?;
    let text = clipboard_plain_text(&scratch, &top);
    design_clipboard_html(&scratch, &top, &text)
}

pub(super) fn clipboard_design_document(s: &Session, system_clipboard: bool) -> Option<(Document, Vec<NodeId>)> {
    let (nodes, images) = (&s.clipboard.nodes, &s.clipboard.images);
    if nodes.is_empty() {
        return None;
    }
    let source = s.clipboard.source.as_deref().or_else(|| s.doc().ok())?;
    let mut scratch = Document::new("Clipboard");
    scratch.color_profile = source.color_profile;
    let page = scratch.current_page?;
    let helpers = clipboard_components(source, nodes)?;
    // A helper main belongs only in the local engine clipboard, not the system clipboard payload.
    if system_clipboard && !helpers.is_empty() {
        return None;
    }
    let mut clip_images = images.clone();
    for (_, sub) in &helpers {
        collect_images(source, sub, &mut clip_images);
    }
    scratch.images.extend(clip_images);
    let linked = || nodes.iter().chain(&helpers).flat_map(|(_, sub)| sub);
    // One map also covers references between selected roots and hidden component subtrees.
    let map: BTreeMap<_, _> = linked().map(|n| (n.id, scratch.alloc_id())).collect();
    let style_ids: BTreeSet<&String> = linked().flat_map(crate::library::style_links).collect();
    scratch.styles = source.styles.iter().filter(|st| style_ids.contains(&st.id)).cloned().collect();
    let bound = linked().flat_map(Node::bound_variables).chain(scratch.styles.iter().flat_map(|st| st.bound.values()));
    let action_vars = || linked().flat_map(crate::library::action_variables);
    let mut seeds: Vec<_> = bound.cloned().collect();
    if !system_clipboard {
        seeds.extend(action_vars().map(str::to_owned));
    }
    let var_ids = crate::library::alias_closure(&source.variables, seeds);
    // A variable used only by an action isn't shown by a copied layer or style.
    if system_clipboard && action_vars().any(|id| !var_ids.contains(id)) {
        return None;
    }
    scratch.variables.variables = source.variables.variables.iter().filter(|v| var_ids.contains(&v.id)).cloned().collect();
    let variable_collections: BTreeSet<_> = scratch.variables.variables.iter().map(|v| &v.collection).collect();
    let action_modes = linked().flat_map(|n| &n.interactions).flat_map(|it| figcraft_doc::proto::walk(&it.actions)).filter_map(|a| match a {
        figcraft_doc::proto::Action::SetVariableMode { collection, .. } => Some(collection),
        _ => None,
    });
    let collections: BTreeSet<_> =
        variable_collections.iter().copied().chain(linked().flat_map(|n| n.var_modes.keys())).chain(action_modes).cloned().collect();
    scratch.variables.collections = source.variables.collections.iter().filter(|c| collections.contains(&c.id)).cloned().collect();
    // ponytail: fall back for multi-mode variables until the canvas can carry just the modes in use.
    if system_clipboard && scratch.variables.collections.iter().any(|c| c.modes.len() > 1 && variable_collections.contains(&c.id)) {
        return None;
    }

    let helper = if helpers.is_empty() { page } else { scratch.add_page("Internal Only Canvas") };
    let mut top: Vec<NodeId> = Vec::new();
    for ((root, sub), parent) in nodes.iter().map(|tree| (tree, page)).chain(helpers.iter().map(|tree| (tree, helper))) {
        let mut sub = sub.clone();
        for n in &mut sub {
            if n.id == *root {
                n.var_modes = source.modes_for(*root);
                n.var_modes.retain(|collection, _| collections.contains(collection));
            }
            crate::library::localize(n, source, &map, None, None, false);
        }
        let placed = scratch.paste_nodes(&sub, &map, *root, parent, None).ok()?;
        if parent == page {
            top.push(placed);
        }
    }
    Some((scratch, top))
}

/// Mains reachable from the copy, including nested instances and component swap targets.
fn clipboard_components(source: &Document, nodes: &[(NodeId, Vec<Node>)]) -> Option<Vec<(NodeId, Vec<Node>)>> {
    let selected: BTreeSet<_> = nodes.iter().flat_map(|(_, sub)| sub.iter().map(|n| n.id)).collect();
    let selection_ancestors: BTreeSet<_> = nodes.iter().flat_map(|(root, _)| source.ancestors(*root)).collect();
    let mut seen = selected.clone();
    let mut pending = BTreeSet::new();
    for n in nodes.iter().flat_map(|(_, sub)| sub) {
        crate::library::component_refs(source, n, &mut pending);
    }
    let mut helpers = BTreeMap::new();
    while let Some(main) = pending.pop_first() {
        if seen.contains(&main) || !source.node(main).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. })) {
            continue;
        }
        let root = crate::library::asset_root(source, main).unwrap_or(main);
        let root = if selection_ancestors.contains(&root) { main } else { root };
        let ids = source.subtree(root);
        if ids.iter().any(|id| selected.contains(id)) {
            // The main is already among selected roots; reuse that single editable copy.
            if ids.iter().all(|id| selected.contains(id)) {
                continue;
            }
            // ponytail: use the clipboard fallback for partial overlap; it needs two ID maps.
            return None;
        }
        let sub: Vec<_> = ids.into_iter().filter_map(|id| source.node(id).cloned()).collect();
        for n in &sub {
            if seen.insert(n.id) {
                crate::library::component_refs(source, n, &mut pending);
            }
        }
        let nested: Vec<_> = helpers.keys().copied().filter(|id| source.is_ancestor(root, *id)).collect();
        for id in nested {
            helpers.remove(&id);
        }
        helpers.insert(root, sub);
    }
    Some(helpers.into_iter().collect())
}

/// The text mirror of a copy: the text layers' characters, else the layer names, else "figcraft".
fn clipboard_plain_text(doc: &Document, ids: &[NodeId]) -> String {
    let text: Vec<String> = ids
        .iter()
        .flat_map(|i| doc.subtree(*i))
        .filter_map(|i| doc.node(i))
        .filter_map(|n| n.kind.text().map(|t| t.characters.clone()))
        .filter(|t| !t.is_empty())
        .collect();
    if !text.is_empty() {
        return text.join("\n");
    }
    let names: Vec<&str> = ids.iter().filter_map(|i| doc.node(*i)).map(|n| n.name.as_str()).filter(|n| !n.is_empty()).collect();
    if names.is_empty() { "figcraft".into() } else { names.join("\n") }
}

/// The key of the file the layers were copied from, from the metadata span of the clipboard's
/// HTML; a copy's layer ids are only unique within that file. `None` when the HTML has none.
pub fn design_clipboard_file(html: &str) -> Option<String> {
    design_clipboard_metadata(html).map(|m| m.file)
}

/// Source-file identity and optional expiring image locations from a native design copy.
/// These URLs stay out of document data, command parameters and journals.
pub struct DesignClipboardMetadata {
    pub file: String,
    pub images: BTreeMap<String, String>,
    pub selected_nodes: Vec<String>,
}

pub fn design_clipboard_metadata(html: &str) -> Option<DesignClipboardMetadata> {
    use base64::Engine as _;
    let start = html.find(META_OPEN)? + META_OPEN.len();
    let len = html.get(start..)?.find(META_CLOSE)?;
    let span = html.get(start..start + len)?;
    // Checked before the span is copied: the HTML may be hundreds of megabytes.
    if span.len() > MAX_CLIP_METADATA {
        return None;
    }
    let b64: String = span.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes =
        base64::engine::general_purpose::STANDARD.decode(&b64).or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&b64)).ok()?;
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    let file = meta.get("fileKey")?.as_str().filter(|k| super::design_images::valid_file_key(k))?.to_owned();
    let images = meta
        .get("imageHashes")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(k, _)| super::design_images::valid_reference(k))
        .filter_map(|(k, u)| Some((k.clone(), u.as_str().filter(|url| url.len() <= 16384)?.to_owned())))
        .collect();
    let selected_nodes = meta.get("selectedNodeData").and_then(Value::as_str).and_then(selected_source_ids).unwrap_or_default();
    Some(DesignClipboardMetadata { file, images, selected_nodes })
}

fn selected_source_ids(records: &str) -> Option<Vec<String>> {
    if records.len() > 512 {
        return None;
    }
    let mut ids = Vec::new();
    for record in records.split([',', ';']) {
        let mut fields = record.split('|');
        let id = fields.next()?;
        let flags: Vec<_> = fields.collect();
        if ids.len() >= 4
            || !super::design_images::valid_node_id(id)
            || flags.len() != 3
            || !flags.iter().all(|v| !v.is_empty() && v.len() <= 10 && v.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        if !ids.iter().any(|existing| existing == id) {
            ids.push(id.to_owned());
        }
    }
    Some(ids)
}

/// Paste design layers from clipboard HTML or base64 `data`: decode and reject missing,
/// invalid or oversized data, load a temporary `.fig`, take its top-level page layers,
/// store them as a foreign-file clipboard source with a bumped layers generation, then
/// delegate to `paste` and append import warnings.
pub(super) fn paste_design_layers(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "edit.pasteDesignLayers";
    let bytes = match (string(p, "html"), string(p, "data")) {
        (Some(html), _) => design_clipboard_buffer(&html).ok_or_else(|| bad(CMD, "the HTML holds no copied design layers"))?,
        (None, Some(d)) => clip_base64(&d).ok_or_else(|| bad(CMD, "`data` is not base64 of at most 256 MB"))?,
        (None, None) => return Err(bad(CMD, "pass `html` or `data`")),
    };
    let file_key = string(p, "html")
        .as_deref()
        .and_then(design_clipboard_file)
        .or_else(|| string(p, "fileKey").filter(|k| super::design_images::valid_file_key(k)));
    let images = super::design_images::supplied(p.get("imageData")).map_err(|why| bad(CMD, why))?;
    // A corrupt or oversized optional appearance sidecar cannot prevent pasting the editable layers.
    let (renditions, rendition_warning) = match super::design_images::renditions(p.get("imageRenditions")) {
        Ok(r) => (r, None),
        Err(why) => (Default::default(), Some(format!("source-rendered image appearances were skipped: {why}"))),
    };
    let mut other = crate::cmd::file::load_fig_pasted(&bytes, "Pasted layers", &|r| images.get(r).cloned(), &renditions)
        .ok_or_else(|| bad(CMD, "the data is not copied design layers"))??;
    if let Some(key) = &file_key {
        // Layer ids are unique within one file only: mains keep the file they came from.
        let ids: Vec<NodeId> = other.doc.ids().collect();
        for id in ids {
            if let Ok(n) = other.doc.get_mut(id)
                && (n.plugin_data.contains_key("fig.guid") || n.plugin_data.contains_key("fig.main"))
            {
                n.plugin_data.insert("fig.file".into(), key.clone());
            }
        }
    }
    let doc = std::sync::Arc::new(other.doc);
    let tops: Vec<NodeId> = doc.pages.iter().filter_map(|pg| doc.node(*pg)).flat_map(|pg| pg.children.iter().copied()).collect();
    if tops.is_empty() {
        return Err(EngineError::Disabled(CMD.into(), "the copied layers came in empty".into()));
    }
    let (nodes, images, bounds) = copied(&doc, &tops);
    // A design-app paste replaces the copied layers, not the copied rows: a `fill.copy` before it
    // still pastes afterwards.
    let props = s.clipboard.props.take();
    let props_source_doc = s.clipboard.props_source_doc;
    let paint = s.clipboard.paint.take();
    let stroke = s.clipboard.stroke.take();
    let paint_images = std::mem::take(&mut s.clipboard.paint_images);
    let paint_source_doc = s.clipboard.paint_source_doc;
    let effect = s.clipboard.effect.take();
    // No open file has id 0. So paste treats this copy as a copy from a different file.
    let layers_generation = s.clipboard.layers_generation.wrapping_add(1);
    s.clipboard = crate::Clipboard {
        nodes,
        images,
        props,
        props_source_doc,
        paint,
        stroke,
        paint_images,
        paint_source_doc,
        effect,
        bounds,
        source_doc: 0,
        source: Some(doc),
        source_path: None,
        copied_components: BTreeSet::new(),
        moved_components: Vec::new(),
        undone_cut: None,
        layers_generation,
    };
    let mut out = paste(s, p)?;
    let pasted: Vec<NodeId> = out["ids"].as_array().map(|a| a.iter().filter_map(crate::params::id_of).collect()).unwrap_or_default();
    let missing = layers_missing_images(s.doc()?, &pasted);
    if !missing.is_empty() {
        out["missingImages"] = json!(missing);
    }
    let mut warnings: Vec<String> = other.issues.clone();
    warnings.extend(rendition_warning);
    {
        let d = s.doc()?;
        let unlinked = pasted.iter().flat_map(|r| d.subtree(*r)).filter_map(|i| d.node(i)).any(|n| {
            matches!(&n.kind, NodeKind::Instance { component, .. } if !d.contains(*component))
                || (matches!(n.kind, NodeKind::Frame) && n.plugin_data.contains_key("fig.main"))
        });
        if unlinked {
            warnings.push(
                "some main components were absent from the copy. Pasting those components from the same source file will link their instances".into(),
            );
        }
    }
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The most layers [`layers_missing_images`] names.
const MAX_MISSING_NAMED: usize = 20;

/// The names of the layers under `ids` with an image fill or stroke whose image the paste didn't
/// carry (#1646): it shows the importer's missing-image placeholder, or nothing at all.
fn layers_missing_images(doc: &figcraft_doc::Document, ids: &[NodeId]) -> Vec<String> {
    let missing = |p: &figcraft_color::Paint| match &p.kind {
        figcraft_color::PaintKind::Image(img) => doc.images.get(&img.image).is_none_or(figcraft_format::rest::is_missing_image),
        _ => false,
    };
    let mut names: Vec<String> = Vec::new();
    for n in ids.iter().flat_map(|i| doc.subtree(*i)).filter_map(|i| doc.node(i)) {
        if layer_paints(n).any(missing) && !names.contains(&n.name) {
            names.push(n.name.clone());
            if names.len() == MAX_MISSING_NAMED {
                break;
            }
        }
    }
    names
}

/// Whether the command names its layers (`ids` / `id`): it then acts on them even in vector edit mode.
fn names_layers(p: &Value) -> bool {
    get(p, "ids").is_some() || get(p, "id").is_some()
}

pub(super) fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    // In vector edit mode with points or segments selected, Copy takes just those (#1875).
    if !names_layers(p)
        && let Some(sel) = vector_clipboard::edit_selection(s)
        && sel.any
    {
        // Only lone points selected: nothing to copy, and not the whole layer either.
        return vector_clipboard::copy_selection(s, "edit.copy", sel);
    }
    let ids = req_targets("edit.copy", s, p)?;
    copy_to_clipboard(s, "edit.copy", &ids)?;
    Ok(json!({"copied": s.clipboard.nodes.len()}))
}

pub(super) fn cut(s: &mut Session, p: &Value) -> Result<Value> {
    // In vector edit mode with points or segments selected, Cut takes just those and stays in edit mode (#1875).
    if !names_layers(p)
        && let Some(sel) = vector_clipboard::edit_selection(s)
        && sel.any
    {
        // Lone points with nothing to copy: `cut_selection` refuses, as Copy does.
        return vector_clipboard::cut_selection(s, sel);
    }
    let ids = req_targets("edit.cut", s, p)?;
    copy_to_clipboard(s, "edit.cut", &ids)?;
    let doc = s.doc()?;
    let layers: Vec<NodeId> = ids.into_iter().filter(|i| !doc.node(*i).is_some_and(Node::is_page)).collect();
    delete(s, &json!({"ids": layers}))
}

/// Paste the clipboard under `parent` with the copied top-left moved to `at` (page coords). A
/// copied main is pasted as an instance of it; in another file, as an instance of it from the
/// library the source file publishes, and as a copy of it when that library doesn't offer it.
pub fn paste_into(s: &mut Session, parent: NodeId, at: Option<(f64, f64)>) -> Result<Vec<NodeId>> {
    paste_layers(s, parent, at, false, false)
}

/// [`paste_into`]. With `as_variants`, copied variants pasted into `parent`, their own set, are
/// deep copies (new variants, as Duplicate makes) and the set grows to hold them. Only a plain
/// paste with that set, or a layer in it, selected asks for this; every other paste of a copied
/// main, into another set too, still makes an instance. With `mains_as_instances`, mains copied
/// inside the layers also paste as instances of the originals, within the file they were copied in.
fn paste_layers(s: &mut Session, parent: NodeId, at: Option<(f64, f64)>, as_variants: bool, mains_as_instances: bool) -> Result<Vec<NodeId>> {
    let clip = s.clipboard.clone();
    if clip.nodes.is_empty() {
        return Err(EngineError::Disabled("edit.paste".into(), "the clipboard is empty".into()));
    }
    // From another file: its instances follow the mains this file can have.
    let foreign = clip.source.as_ref().filter(|_| s.ds().is_ok_and(|d| d.uid != clip.source_doc));
    let copy_local = s.ds()?.uid == clip.source_doc;
    let doc = s.doc_mut()?;
    if crate::markdown_doc::document_of(doc, parent).is_some() {
        return Err(bad("edit.paste", crate::markdown_doc::NO_LAYERS_IN));
    }
    for (k, v) in &clip.images {
        doc.images.entry(k.clone()).or_insert_with(|| v.clone());
    }
    // Sections go on the page (or in sections), never in the frame being pasted into.
    let page = doc.page_of(parent).unwrap_or(parent);
    let shift = match (at, clip.bounds) {
        (Some((x, y)), Some(b)) => Affine::translate((x - b.x0, y - b.y0)),
        _ => Affine::IDENTITY,
    };
    let into_set = as_variants && copy_local && copied_variants_set(doc, &clip.nodes) == Some(parent);
    let mut out = Vec::new();
    // Instances made of copied mains: pasted into a component set they stay instances.
    let mut linked = Vec::new();
    let mut all = BTreeMap::new();
    for (root, nodes) in &clip.nodes {
        if clip.source_doc == 0
            && let Some(original) = nodes.first()
            && let Some(main) = crate::library::retained_main(doc, original)
        {
            let destination = if parent == main || doc.is_ancestor(main, parent) { page } else { parent };
            if matches!(original.kind, NodeKind::ComponentSet { .. })
                && let Some(src) = foreign
            {
                crate::library::complete_retained_set(doc, src, *root, main, &mut all)?;
            }
            doc.reparent(main, destination, None)?;
            doc.get_mut(main)?.transform = doc.world_transform(destination).inverse() * shift * original.transform;
            out.push(main);
            continue;
        }
        let copied_main = nodes.first().filter(|n| clip.copied_components.contains(root) && matches!(n.kind, NodeKind::Component { .. }));
        let main = match (copied_main, foreign) {
            (Some(_), _) if copy_local => {
                (!into_set && doc.node(*root).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }))).then_some(*root)
            }
            (Some(_), Some(src)) => crate::library::published_main(doc, src, clip.source_path.as_deref(), *root)?,
            _ => None,
        };
        if let (Some(main), Some(n)) = (main, copied_main) {
            let instance = crate::components::create_instance(doc, main, parent, 0.0, 0.0)?;
            doc.get_mut(instance)?.transform = doc.world_transform(parent).inverse() * shift * n.transform;
            keep_a_cropped_images_proportions(doc, instance, parent);
            out.push(instance);
            linked.push(instance);
            continue;
        }
        let mut map = BTreeMap::new();
        for n in nodes {
            map.insert(n.id, doc.alloc_id());
        }
        let mut nodes = nodes.clone();
        let section = nodes.first().is_some_and(|r| matches!(r.kind, NodeKind::Section { .. }));
        let into = if section && !doc.takes_sections(parent) { page } else { parent };
        if let Some(r) = nodes.first_mut() {
            r.transform = doc.world_transform(into).inverse() * shift * r.transform;
        }
        let pasted = doc.paste_nodes(&nodes, &map, *root, into, None)?;
        // Layers from a file of this app are copies, not the mains pasted from the design app.
        if clip.source_doc != 0 {
            doc.drop_figma_identity_in(pasted);
        }
        keep_a_cropped_images_proportions(doc, pasted, into);
        out.push(pasted);
        all.extend(map);
    }
    if mains_as_instances && copy_local {
        for (copy, instance) in crate::components::mains_to_instances(doc, &all)? {
            out.iter_mut().filter(|c| **c == copy).for_each(|c| *c = instance);
            linked.push(instance);
        }
        all.retain(|_, c| doc.contains(*c));
    }
    if into_set {
        crate::cmd::component::fit_set(doc, parent);
    }
    // Board connectors pasted with what they join join the pasted copies.
    let originals: Vec<(NodeId, figcraft_doc::BoardItem)> =
        clip.nodes.iter().flat_map(|(_, nodes)| nodes).filter_map(|n| Some((*all.get(&n.id)?, n.board.clone()?))).collect();
    crate::board::rejoin(doc, &originals, &all, !copy_local);
    if let Some(src) = foreign {
        if clip.source_doc == 0 {
            crate::library::retain_design_mains(doc, src, &mut all)?;
        }
        crate::library::adopt_pasted(doc, src, clip.source_path.as_deref(), &all)?;
        if clip.source_doc == 0 {
            crate::library::link_waiting_design_instances(doc);
        }
    }
    if clip.undone_cut.is_none() {
        crate::library::record_moved(doc, &clip.moved_components, &all);
    }
    drop_dangling_bindings(doc, all.values().copied());
    crate::library::count_inserted(doc, &out);
    // Layers pasted into a component set become variants of it.
    if !into_set && doc.node(parent).is_some_and(|p| matches!(p.kind, NodeKind::ComponentSet { .. })) {
        let layers: Vec<NodeId> = out.iter().copied().filter(|o| !linked.contains(o)).collect();
        let arriving: Vec<(NodeId, Option<NodeId>)> = layers.iter().map(|l| (*l, None)).collect();
        for (layer, component) in crate::cmd::component::adopt_into_sets(doc, &arriving)? {
            out.iter_mut().filter(|o| **o == layer).for_each(|o| *o = component);
        }
        // The set grows around the variants that came in; what adoption left alone (a section, say)
        // changes nothing.
        let added = |o: &NodeId| doc.node(*o).is_some_and(|n| n.parent == Some(parent) && matches!(n.kind, NodeKind::Component { .. }));
        if out.iter().any(added) {
            crate::cmd::component::fit_set(doc, parent);
        }
    }
    Ok(out)
}

/// Pasted layers bound to variables this file doesn't have (copied from another file or app that
/// brought no variables along, or deleted since the copy) keep the values they showed, unbound: a
/// binding that names no variable here would dangle (#2524).
fn drop_dangling_bindings(doc: &mut Document, pasted: impl Iterator<Item = NodeId>) {
    for id in pasted {
        let Some(n) = doc.node(id).filter(|n| n.bound_variables().any(|v| doc.variables.get_by_id(v).is_none())) else { continue };
        let kept = n.bound.iter().filter(|(_, v)| doc.variables.get_by_id(v).is_some()).map(|(f, v)| (f.clone(), v.clone())).collect();
        let known: std::collections::BTreeSet<String> = doc.variables.variables.iter().map(|v| v.id.clone()).collect();
        if let Ok(n) = doc.get_mut(id) {
            n.bound = kept;
            // Interactions keep the timing they had.
            n.map_interaction_variables(|v| known.get(v).cloned());
            // A vector region's paints, as the layer's.
            if let figcraft_doc::NodeKind::Vector { network } = &mut n.kind
                && network.regions.iter().any(|r| r.bound.values().any(|v| !known.contains(v)))
            {
                for region in network.regions.iter_mut() {
                    crate::cmd::styles::unbind_region(region, |v| !known.contains(v));
                }
            }
        }
    }
}

/// Lock the aspect ratio of a layer pasted into an auto layout frame when it shows an image cropped
/// to it and fills one axis while fixed on the other, so layout can't squash the image.
fn keep_a_cropped_images_proportions(doc: &mut Document, pasted: NodeId, parent: NodeId) {
    use figcraft_doc::Sizing;
    if doc.node(parent).is_none_or(|p| p.layout.is_none()) {
        return;
    }
    let Ok(n) = doc.get_mut(pasted) else { return };
    let cropped = n
        .fills
        .iter()
        .any(|f| f.visible && matches!(&f.kind, figcraft_color::PaintKind::Image(i) if i.scale_mode == figcraft_color::ImageScaleMode::Crop));
    let sizing = (n.child_layout.sizing_h, n.child_layout.sizing_v);
    if cropped && matches!(sizing, (Sizing::Fill, Sizing::Fixed) | (Sizing::Fixed, Sizing::Fill)) {
        n.constrain_proportions = true;
    }
}

pub(super) fn paste(s: &mut Session, p: &Value) -> Result<Value> {
    // While editing a vector, the copied layers join its network (#1875); `parent` or `targets` asks for layers.
    if id(p, "parent").is_none() && get(p, "targets").is_none() && s.ds()?.vector_edit.is_some() {
        return vector_clipboard::paste_into_vector(s, p);
    }
    let frames = paste_targets(s, p)?;
    let ids = if frames.is_empty() { paste_once(s, p)? } else { paste_each(s, p, &frames)? };
    s.set_selection(ids.clone());
    Ok(json!({"ids": ids}))
}

/// The frames a paste puts copies in, each as a paste into that one frame: `targets`, or with no
/// `parent`, `x` or `y` a selection of two or more frames a paste goes into. Empty for one paste.
fn paste_targets(s: &Session, p: &Value) -> Result<Vec<NodeId>> {
    const CMD: &str = "edit.paste";
    let doc = s.doc()?;
    let copy_local = s.ds()?.uid == s.clipboard.source_doc;
    let placed = id(p, "parent").is_some() || num(p, "x").is_some() || num(p, "y").is_some();
    let Some(list) = get(p, "targets") else {
        let sel = s.selection();
        let many = !placed
            && sel.len() > 1
            && variants_target(s, doc, p, &sel, copy_local).is_none()
            && sel.iter().all(|i| pastes_into(s, doc, *i, copy_local));
        return Ok(if many { sel } else { Vec::new() });
    };
    if placed {
        return Err(bad(CMD, "`targets` takes no `parent`, `x` or `y`: each copy goes where a paste into its frame puts it"));
    }
    let list = list.as_array().filter(|a| !a.is_empty()).ok_or_else(|| bad(CMD, "`targets` is a non-empty list of frame ids"))?;
    list.iter()
        .map(|v| {
            let i = crate::params::id_of(v).ok_or_else(|| bad(CMD, format!("`targets` holds {v}, not a layer id")))?;
            if !doc.contains(i) {
                return Err(EngineError::NoNode(i));
            }
            if !pastes_into(s, doc, i, copy_local) {
                return Err(bad(CMD, format!("{i} is not a frame a paste can go into")));
            }
            Ok(i)
        })
        .collect()
}

/// Paste into each of `frames` in turn, as one undo step. One copied layer goes into every frame;
/// several are spread over the frames in the copied order, repeating when there are more frames,
/// and those left over when there are fewer all go into the last frame.
fn paste_each(s: &mut Session, p: &Value, frames: &[NodeId]) -> Result<Vec<NodeId>> {
    let all = s.clipboard.clone();
    let (n, m) = (all.nodes.len(), frames.len());
    if n == 0 {
        return Err(EngineError::Disabled("edit.paste".into(), "the clipboard is empty".into()));
    }
    let mut p = p.clone();
    p.as_object_mut().map(|o| o.remove("targets"));
    let mut ids = Vec::new();
    // A failed paste leaves no partial edit: the command's error restores the document and clipboard.
    for (j, f) in frames.iter().enumerate() {
        let part = match (n <= m, j + 1 < m) {
            (true, _) => j % n..j % n + 1,
            (false, true) => j..j + 1,
            (false, false) => j..n,
        };
        let nodes = all.nodes[part].to_vec();
        // Placed by the bounds of its own layers, as if they alone were copied.
        let bounds = nodes
            .iter()
            .filter_map(|(_, sub)| sub.first())
            .map(|r| figcraft_geom::transform_rect_bbox(r.transform, r.local_rect()))
            .reduce(|a, b| a.union(b))
            .or(all.bounds);
        s.clipboard.nodes = nodes;
        s.clipboard.bounds = bounds;
        p["parent"] = json!(f);
        ids.extend(paste_once(s, &p)?);
    }
    s.clipboard = all;
    Ok(ids)
}

/// Whether a paste with frame `i` selected goes into it: not an instance (its children are fixed), a
/// board atom or a layer inside a copied main.
fn pastes_into(s: &Session, doc: &Document, i: NodeId, copy_local: bool) -> bool {
    doc.node(i).is_some_and(|n| n.kind.is_frame_like() && !matches!(n.kind, NodeKind::Instance { .. }) && !n.is_board_atom())
        && (!copy_local || !s.clipboard.copied_components.iter().any(|root| doc.is_ancestor(*root, i)))
}

/// The set copied variants paste into as new variants: a plain paste with the selection inside it.
fn variants_target(s: &Session, doc: &Document, p: &Value, sel: &[NodeId], copy_local: bool) -> Option<NodeId> {
    copied_variants_set(doc, &s.clipboard.nodes)
        .filter(|set| copy_local && id(p, "parent").is_none() && !sel.is_empty() && sel.iter().all(|i| doc.is_ancestor(*set, *i)))
}

/// One paste: into `parent`, else the selected frame, else next to the one selected layer or on the page.
fn paste_once(s: &mut Session, p: &Value) -> Result<Vec<NodeId>> {
    let page = s.page()?;
    // Figma pastes into the selected frame (if one is selected), at the same position when it fits,
    // else in the frame's centre; otherwise in place on the page (or the viewport centre).
    let sel = s.selection();
    let doc = s.doc()?;
    let copy_local = s.ds()?.uid == s.clipboard.source_doc;
    let variants_set = variants_target(s, doc, p, &sel, copy_local);
    // Where the copied variants are now, not where they were copied: the set may have moved since.
    let below_the_variants = variants_set.and_then(|set| {
        let copied: Vec<NodeId> = s.clipboard.nodes.iter().map(|(root, _)| *root).collect();
        let left = doc.bounds_of(&copied)?.x0;
        let bottom = doc.node(set)?.children.iter().filter_map(|c| doc.world_bounds(*c)).map(|r| r.y1).reduce(f64::max)?;
        Some((left, bottom + 20.0))
    });
    let explicit = id(p, "parent").or(variants_set);
    let selected = sel.first().copied().filter(|i| explicit.is_none() && sel.len() == 1 && pastes_into(s, doc, *i, copy_local));
    // One layer selected that isn't a frame target: the copy joins its parent, just above it (#2355).
    let sibling_of = if explicit.or(selected).is_none() { sibling_anchor(s, &sel, copy_local) } else { None };
    let target = explicit.or(selected).or_else(|| sibling_of.and_then(|i| doc.node(i).and_then(|n| n.parent)));
    let pointer = num(p, "x").zip(num(p, "y"));
    let at = pointer.or(below_the_variants).map_or_else(|| place_in(s, doc, target, copy_local), |at| Ok(Some(at)))?;
    let mains_as_instances = super::mains_as_instances("edit.paste", p)?;
    // Where the frames or a mask around it would hide the whole copy, it goes to the page.
    let can_leave = sibling_of.is_some() || pointer.is_some() && selected.is_some();
    let clipped_away = |target: &NodeId| can_leave && pointer.is_some_and(|at| clips_away(doc, *target, at));
    let Some(target) = target.filter(|t| !clipped_away(t)) else { return paste_on_page(s, page, pointer, mains_as_instances) };
    let paste_at = |s: &mut Session, at: Option<(f64, f64)>| {
        let ids = paste_layers(s, target, at, variants_set.is_some(), mains_as_instances)?;
        if let Some(sel) = sibling_of {
            let above = s.doc()?.index_in_parent(sel).map(|ix| ix + 1);
            move_above(s, &ids, target, above)?;
        }
        Ok(ids)
    };
    let before = (can_leave && can_hide(doc, target)).then(|| doc.clone());
    let Some(before) = before else { return paste_at(s, at) };
    let as_copied = if pointer.is_none() { place_as_copied(s, doc, target, at)?.map(Some) } else { None };
    // Under a mask what shows is up to the mask, not to whether the copy fits in the frame.
    let masked = sibling_of.is_some_and(|sel| is_masked(doc, sel));
    let places = if masked { [as_copied, Some(at)] } else { [Some(at), as_copied] };
    let first = places.into_iter().flatten().next().unwrap_or(at);
    for place in places.into_iter().flatten() {
        let ids = paste_at(s, place)?;
        if any_shows(s.doc()?, &before, target, &ids) {
            return Ok(ids);
        }
        *s.doc_mut()? = before.clone();
    }
    let on_page = paste_on_page(s, page, pointer, mains_as_instances)?;
    if any_shows(s.doc()?, &before, page, &on_page) {
        return Ok(on_page);
    }
    // Nothing of it shows there either.
    *s.doc_mut()? = before;
    paste_at(s, first)
}

/// The place in `target` the copies had where they were copied, when it is another than `at` and in view, or all
/// of the frame is out of it.
fn place_as_copied(s: &Session, doc: &Document, target: NodeId, at: Option<(f64, f64)>) -> Result<Option<(f64, f64)>> {
    let Some(b) = s.clipboard.bounds else { return Ok(None) };
    let frame = placing_frame(doc, target).and_then(|frame| Some((frame, doc.world_bounds(frame)?)));
    let in_frame = frame.and_then(|(frame, box_now)| same_place(&s.clipboard, b, frame, box_now));
    let as_copied = in_frame.unwrap_or((b.x0, b.y0));
    let view = shown_area(&s.ds()?.view);
    let shows = meets(b.with_origin(as_copied), view) || frame.is_some_and(|(_, box_now)| box_now.intersect(view).is_zero_area());
    Ok((shows && at.unwrap_or((b.x0, b.y0)) != as_copied).then_some(as_copied))
}

/// Where the copies go in `frame`, now at `box_now`, to lie in it as in the frame they were copied from.
fn same_place(clip: &crate::Clipboard, b: figcraft_geom::Rect, frame: NodeId, box_now: figcraft_geom::Rect) -> Option<(f64, f64)> {
    copied_frame_origin(clip, frame).map(|(fx, fy)| (box_now.x0 + b.x0 - fx, box_now.y0 + b.y0 - fy))
}

/// The part of the page the view shows.
fn shown_area(v: &crate::view_state::ViewState) -> figcraft_geom::Rect {
    let (ox, oy) = v.origin();
    figcraft_geom::Rect::new(ox, oy, ox + v.vw / v.zoom.max(1e-9), oy + v.vh / v.zoom.max(1e-9))
}

/// Paste at `pointer`, else where a plain paste on the page goes.
fn paste_on_page(s: &mut Session, page: NodeId, pointer: Option<(f64, f64)>, mains_as_instances: bool) -> Result<Vec<NodeId>> {
    let copy_local = s.ds()?.uid == s.clipboard.source_doc;
    let at = pointer.map_or_else(|| place_in(s, s.doc()?, None, copy_local), |at| Ok(Some(at)))?;
    paste_layers(s, page, at, false, mains_as_instances)
}

/// Where a plain paste puts the copies in `target`, or on the page: at the same place when it fits and
/// shows, else in the middle of what shows. `None`: where they were copied.
fn place_in(s: &Session, doc: &Document, target: Option<NodeId>, copy_local: bool) -> Result<Option<(f64, f64)>> {
    let b = s.clipboard.bounds;
    let v = &s.ds()?.view;
    let vr = shown_area(v);
    Ok(match (target.and_then(|t| placing_frame(doc, t)), b) {
        (Some(t), Some(b)) => match doc.world_bounds(t) {
            Some(tb) => {
                let seen = tb.intersect(vr);
                // Kept only where it shows when any of the frame does: a tall frame scrolled
                // to its end hides its top (#3035).
                let in_view = |(x, y): (f64, f64)| seen.is_zero_area() || meets(b.with_origin((x, y)), vr);
                let inside = |(x, y): (f64, f64)| {
                    let by = figcraft_geom::Point::new(x, y) - b.origin();
                    tb.inflate(ROUNDING, ROUNDING).contains_rect(b + by) && inside_turned(doc, t, &s.clipboard.nodes, by)
                };
                // Copied from inside a frame: the same place in this one, when it shows there (#2967).
                let past_edge = shows_past_its_edge(doc, t, &s.clipboard, copy_local);
                let same_place = same_place(&s.clipboard, b, t, tb).filter(|at| in_view(*at) && (past_edge || inside(*at)));
                match same_place {
                    Some(at) => Some(at),
                    None if in_view((b.x0, b.y0)) && inside((b.x0, b.y0)) => None,
                    // The middle of the frame's part in view, kept inside the frame: a tall
                    // frame's centre can be far off screen (#3035). A turned frame's bounds
                    // reach past its shape, so it keeps its centre.
                    None => {
                        let turned = !figcraft_geom::is_axis_aligned(doc.world_transform(t));
                        let c = if seen.is_zero_area() || turned { tb.center() } else { seen.center() };
                        // Centred, then moved inside the frame when it fits there, else centred on the frame.
                        let place = |c: f64, len: f64, lo: f64, hi: f64| {
                            let at = c - len / 2.0;
                            if len <= hi - lo { at.clamp(lo, hi - len) } else { (lo + hi - len) / 2.0 }
                        };
                        Some((place(c.x, b.width(), tb.x0, tb.x1), place(c.y, b.height(), tb.y0, tb.y1)))
                    }
                }
            }
            None => None,
        },
        (None, Some(b)) => {
            // Off-screen originals paste at the viewport centre.
            if !meets(b, vr) { Some((v.cx - b.width() / 2.0, v.cy - b.height() / 2.0)) } else { None }
        }
        _ => None,
    })
}

/// Whether `layer` reaches into `area`. A straight line has no height or no width: it counts on the edges.
fn meets(layer: figcraft_geom::Rect, area: figcraft_geom::Rect) -> bool {
    let along = |a0: f64, a1: f64, b0: f64, b1: f64| if a1 > a0 { a0 < b1 && b0 < a1 } else { b0 <= a0 && a0 <= b1 };
    along(layer.x0, layer.x1, area.x0, area.x1) && along(layer.y0, layer.y1, area.y0, area.y1)
}

/// The page-space top-left of the frame the copied layers sat in when copied, when they all sat in
/// the same one, directly or in its groups; a section only when it is the `target` too.
fn copied_frame_origin(clip: &crate::Clipboard, target: NodeId) -> Option<(f64, f64)> {
    let src = clip.source.as_ref()?;
    let mut parents = clip.nodes.iter().map(|(root, _)| src.node(*root).and_then(|n| placing_frame(src, n.parent?)));
    let first = parents.next()??;
    let in_frame = src.node(first).is_some_and(|n| !n.is_page() && (n.kind.is_frame_like() || first == target));
    if !in_frame || !parents.all(|p| p == Some(first)) {
        return None;
    }
    src.world_bounds(first).map(|b| (b.x0, b.y0))
}

/// How far past a frame's edge a layer drawn on that edge can come out.
const ROUNDING: f64 = 1e-3;

/// Whether the copied layers, moved by `by`, lie inside the shape of `frame` itself where it is
/// turned: its page box reaches past that shape.
fn inside_turned(doc: &Document, frame: NodeId, copied: &[(NodeId, Vec<Node>)], by: figcraft_geom::Vec2) -> bool {
    let world = doc.world_transform(frame);
    let Some(node) = doc.node(frame).filter(|_| !figcraft_geom::is_axis_aligned(world)) else { return true };
    let shape = node.local_rect().inflate(ROUNDING, ROUNDING);
    let to_frame = world.inverse() * Affine::translate(by);
    copied.iter().filter_map(|(_, layers)| layers.first()).all(|root| {
        let place = figcraft_geom::transform_rect_bbox(to_frame * root.transform, root.local_rect());
        shape.contains_rect(place)
    })
}

/// Whether the copied layers came from `frame`, or from groups in it, and it doesn't clip: what
/// reaches past its shape shows, so it pastes back in place.
fn shows_past_its_edge(doc: &Document, frame: NodeId, clip: &crate::Clipboard, copy_local: bool) -> bool {
    let Some(source) = clip.source.as_ref().filter(|_| copy_local) else { return false };
    let came_from = |root: NodeId| source.node(root).and_then(|n| placing_frame(source, n.parent?));
    doc.node(frame).is_some_and(|n| !n.clip) && clip.nodes.iter().all(|(root, _)| came_from(*root) == Some(frame))
}

/// Whether `parent` or a frame around it clips the page point `at` away.
fn clips_away(doc: &Document, parent: NodeId, at: (f64, f64)) -> bool {
    std::iter::once(parent).chain(doc.ancestors(parent)).any(|frame| {
        let clipping = doc.node(frame).filter(|n| n.clip && n.kind.is_frame_like());
        clipping.is_some_and(|n| !n.local_rect().contains(doc.world_transform(frame).inverse() * figcraft_geom::Point::from(at)))
    })
}

/// The container whose box places a paste into `target`: a group's box follows its layers, so the one
/// around it counts. `None` for a group on the page, where the copies go as on the page.
fn placing_frame(doc: &Document, target: NodeId) -> Option<NodeId> {
    let follows = |i: &NodeId| doc.node(*i).is_some_and(|n| n.kind.bounds_follow_children());
    if !follows(&target) {
        return Some(target);
    }
    std::iter::successors(Some(target), |i| doc.node(*i)?.parent).find(|i| !follows(i)).filter(|i| doc.node(*i).is_some_and(|n| !n.is_page()))
}

/// The one selected layer a plain paste goes next to: not a page-level layer, not inside an instance
/// (its children are fixed), not a board atom, a component set (a variant's parent) or inside a copied
/// component. Else the page, as before.
fn sibling_anchor(s: &Session, sel: &[NodeId], copy_local: bool) -> Option<NodeId> {
    let [only] = sel else { return None };
    let doc = s.doc().ok()?;
    let parent = doc.node(*only)?.parent?;
    let pn = doc.node(parent)?;
    let ok = !pn.is_page()
        && (pn.kind.is_frame_like() || pn.kind.bounds_follow_children())
        && !pn.is_board_atom()
        && !crate::components::inside_instance(doc, *only)
        && !matches!(pn.kind, NodeKind::Instance { .. } | NodeKind::ComponentSet { .. })
        && (!copy_local || !s.clipboard.copied_components.iter().any(|root| doc.is_ancestor(*root, parent)));
    ok.then_some(*only)
}

/// Move the pasted copies that landed in `parent` to `above` and after, in the copied order.
fn move_above(s: &mut Session, ids: &[NodeId], parent: NodeId, above: Option<usize>) -> Result<()> {
    let Some(above) = above else { return Ok(()) };
    let doc = s.doc_mut()?;
    for (k, i) in ids.iter().filter(|i| doc.node(**i).is_some_and(|n| n.parent == Some(parent))).copied().collect::<Vec<_>>().into_iter().enumerate()
    {
        doc.reorder(i, above + k)?;
    }
    Ok(())
}

/// The set the copied layers are variants of: every copied root is a main component in `doc` whose
/// parent is that one component set. `None` for anything else.
fn copied_variants_set(doc: &Document, copied: &[(NodeId, Vec<Node>)]) -> Option<NodeId> {
    let mut sets = copied.iter().map(|(root, _)| {
        let n = doc.node(*root).filter(|n| matches!(n.kind, NodeKind::Component { .. }))?;
        n.parent.filter(|set| doc.node(*set).is_some_and(|p| matches!(p.kind, NodeKind::ComponentSet { .. })))
    });
    let first = sets.next()??;
    sets.all(|set| set == Some(first)).then_some(first)
}

/// Paste over selection (Shift+Cmd/Ctrl+V): the copies go into the parent of the selected layer
/// [`last_seen`] picks, just above it, at the place it gives.
pub(super) fn paste_over(s: &mut Session, _p: &Value) -> Result<Value> {
    let sel = s.selection();
    let page = s.page()?;
    let doc = s.doc()?;
    let (parent, at, above) = match last_seen(doc, &sel) {
        Some((i, at)) => {
            let parent = doc.node(i).and_then(|n| n.parent).unwrap_or(page);
            (parent, at, doc.index_in_parent(i).map(|ix| ix + 1))
        }
        None => (page, None, None),
    };
    let ids = paste_into(s, parent, at)?;
    move_above(s, &ids, parent, above)?;
    s.set_selection(ids.clone());
    Ok(json!({"ids": ids}))
}

/// The selected layer Paste over selection pastes after, and where the copies' top-left goes.
///
/// One layer: that layer, at its position. Several in one auto layout frame's flow (none absolutely
/// positioned): the last of them in the flow, which the layout follows. Several elsewhere: the lowest (then rightmost), with the copies
/// below it, as far below as it is from the selected layers above it. A selection with nothing above
/// its lowest layer is a row: the copies go right of the rightmost, as far as it is from its
/// neighbour on the left. Layers that overlap every way get the copies right under the lowest.
fn last_seen(doc: &Document, sel: &[NodeId]) -> Option<(NodeId, Option<(f64, f64)>)> {
    let first = *sel.first()?;
    let top_left = |i: NodeId| doc.world_bounds(i).map(|b| (b.x0, b.y0));
    if sel.len() == 1 {
        return Some((first, top_left(first)));
    }
    let parent = doc.node(first).and_then(|n| n.parent);
    let one_flow = parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some())
        && sel.iter().all(|i| doc.node(*i).is_some_and(|n| n.parent == parent && !n.child_layout.absolute));
    if one_flow {
        let last = sel.iter().copied().max_by_key(|i| doc.index_in_parent(*i))?;
        return Some((last, top_left(last)));
    }
    let boxes: Vec<(NodeId, figcraft_geom::Rect)> = sel.iter().filter_map(|i| Some((*i, doc.world_bounds(*i)?))).collect();
    let (lowest, low) = *boxes.iter().max_by(|(_, a), (_, b)| a.y1.total_cmp(&b.y1).then(a.x1.total_cmp(&b.x1)))?;
    if let Some(above) = boxes.iter().filter(|(_, o)| o.y1 <= low.y0).map(|(_, o)| o.y1).max_by(f64::total_cmp) {
        return Some((lowest, Some((low.x0, low.y1 + (low.y0 - above)))));
    }
    let (rightmost, right) = *boxes.iter().max_by(|(_, a), (_, b)| a.x1.total_cmp(&b.x1).then(a.y1.total_cmp(&b.y1)))?;
    match boxes.iter().filter(|(_, o)| o.x1 <= right.x0).map(|(_, o)| o.x1).max_by(f64::total_cmp) {
        Some(left) => Some((rightmost, Some((right.x1 + (right.x0 - left), right.y0)))),
        None => Some((lowest, Some((low.x0, low.y1)))),
    }
}

pub(super) fn paste_replace(s: &mut Session, p: &Value) -> Result<Value> {
    // SVG from another app replaces the selection as copied layers do, and our own copy stays (#2967).
    if let Some(svg) = string(p, "svg") {
        let mut scratch = Document::new("svg");
        let page = scratch.first_page().ok_or_else(|| bad("edit.pasteReplace", "no page"))?;
        let imported = figcraft_svg::import_svg_with_notes(&mut scratch, svg.as_bytes(), page, 0.0, 0.0, "Pasted SVG")
            .map_err(|e| bad("edit.pasteReplace", e.to_string()))?;
        let frame = imported.frame;
        crate::cmd::file::scale_import(&mut scratch, frame, s.import_scale())?;
        if s.prefs.import_assets_as_groups && !scratch.get(frame)?.children.is_empty() {
            crate::cmd::structure::frame_to_group(&mut scratch, frame)?;
        }
        let (nodes, images, bounds) = copied(&scratch, &[frame]);
        let ours = std::mem::replace(&mut s.clipboard, crate::Clipboard { nodes, images, bounds, ..Default::default() });
        let mut p = p.clone();
        p.as_object_mut().map(|o| o.remove("svg"));
        let out = paste_replace(s, &p);
        s.clipboard = ours;
        // What the import left out is reported with the replacement, as an import's notes are.
        return out.map(|mut v| {
            if !imported.notes.is_empty() {
                v["warnings"] = json!(imported.notes);
            }
            v
        });
    }
    let targets = req_targets("edit.pasteReplace", s, p)?;
    let mut out = Vec::new();
    for t in targets {
        let doc = s.doc()?;
        let Some(n) = doc.node(t) else { continue };
        let parent = n.parent.ok_or_else(|| bad("edit.pasteReplace", "can't replace a page"))?;
        let idx = doc.index_in_parent(t);
        let at = doc.world_bounds(t).map(|b| (b.x0, b.y0));
        let ids = paste_into(s, parent, at)?;
        let doc = s.doc_mut()?;
        for (k, i) in ids.iter().enumerate() {
            if let Some(ix) = idx {
                let _ = doc.reorder(*i, ix + k);
            }
        }
        doc.remove(t)?;
        out.extend(ids);
    }
    s.set_selection(out.clone());
    Ok(json!({"ids": out}))
}

pub(super) fn copy_props_of(doc: &Document, id: NodeId) -> Value {
    let Some(n) = doc.node(id) else { return Value::Null };
    let mut v = json!({
        "fills": n.fills, "strokes": n.strokes, "strokeWeight": n.stroke.weight, "strokeAlign": n.stroke.align,
        "strokeSides": n.stroke.sides, "startCap": n.stroke.cap_start, "endCap": n.stroke.cap_end,
        "strokeJoin": n.stroke.join, "miterLimit": n.stroke.miter_limit, "dashes": n.stroke.dashes,
        "dashCap": n.stroke.dash_cap,
        "widthProfile": super::super::props::width_points_json(n.stroke.width_profile.as_ref()), "brush": n.stroke.brush,
        "dynamicStroke": n.stroke.dynamic,
        "effects": n.effects, "opacity": n.opacity, "blend": n.blend,
    });
    // A vector rounds each anchor on its own (`vector.edit.cornerRadius` keeps the radii in the
    // network's vertices, its layer corners stay empty): there is no style radius to carry, and
    // pasting the empty one would flatten every anchor's radius.
    if !matches!(n.kind, NodeKind::Vector { .. }) {
        v["cornerRadius"] = json!(n.corners.radii);
        v["cornerSmoothing"] = json!(n.corners.smoothing);
    }
    // A frame's layout grids go with its look, as its fills do.
    if n.kind.is_frame_like() {
        v["grids"] = json!(n.grids);
        v["gridStyle"] = json!(n.styles.grid);
    }
    // The links behind the values: the styles and the variables they come from, so the pasted
    // layer follows them as the copied one does.
    v["fillStyle"] = json!(n.styles.fill);
    v["strokeStyle"] = json!(n.styles.stroke);
    v["effectStyle"] = json!(n.styles.effect);
    v["boundVariables"] = Value::Object(n.bound.iter().filter(|(f, _)| copied_binding(f)).map(|(f, v)| (f.clone(), json!(v))).collect());
    if n.kind.has_independent_corners() {
        v["cornerStyle"] = json!(n.corners.style);
    }
    if let NodeKind::Text(t) = &n.kind {
        v["textStyle"] = json!(n.styles.text);
        v["fontFamily"] = json!(t.style.font_family);
        v["fontStyle"] = json!(t.style.font_style);
        v["fontSize"] = json!(t.style.font_size);
        v["fontVariations"] = json!(t.style.variations);
        v["lineHeight"] = serde_json::to_value(t.style.line_height).unwrap_or(Value::Null);
        v["letterSpacing"] = serde_json::to_value(t.style.letter_spacing).unwrap_or(Value::Null);
    }
    v
}

pub(super) fn copy_props(s: &mut Session, p: &Value) -> Result<Value> {
    let id = targets(s, p).first().copied().ok_or_else(|| bad("edit.copyProperties", "select one layer"))?;
    store_layer_props(s, id).cloned()
}

fn store_layer_props(s: &mut Session, id: NodeId) -> Result<&Value> {
    let ds = s.ds()?;
    let props = copy_props_of(&ds.doc, id);
    s.clipboard.props_source_doc = ds.uid;
    Ok(s.clipboard.props.insert(props))
}

/// Whether copied property `k` links to a shared style: `fontStyle` and `cornerStyle` are values
/// (a font's style name; round, chamfer, concave).
fn is_style_link(k: &str) -> bool {
    k.ends_with("Style") && !k.starts_with("font") && k != "cornerStyle"
}

/// Copied properties `props` without their style and variable links, for a paste into another
/// file: the copied ids name the source file's styles and variables, and the same ids here can
/// name unrelated ones. The values paste unlinked, and the layer's own links on them go.
fn without_links(mut props: Value) -> Value {
    if let Some(m) = props.as_object_mut() {
        for (k, v) in m.iter_mut() {
            if is_style_link(k) {
                *v = Value::Null;
            } else if k == "boundVariables" {
                *v = json!({});
            }
        }
    }
    props
}

/// Give layer `id` the properties [`copy_props_of`] copied (`props`), those it can take: the text
/// properties only to text, the corners only to a layer with corners.
pub(crate) fn apply_copied_props(cmd: &str, doc: &mut Document, id: NodeId, props: &Value) -> Result<()> {
    let mut m = props.as_object().cloned().unwrap_or_default();
    let n = doc.get(id)?;
    let (is_text, corners, frame) = (matches!(n.kind, NodeKind::Text(_)), n.kind.has_corner_radius(), n.kind.is_frame_like());
    let takes = |k: &str| {
        let text = k.starts_with("font") || k.starts_with("paragraph") || matches!(k, "lineHeight" | "letterSpacing" | "textStyle");
        let corner = k == "cornerSmoothing" || k.ends_with("Radius");
        let grid = k == "gridStyle" || k == "grids" || k.starts_with("layoutGrids/");
        (is_text || !text) && (corners || !corner) && (frame || !grid)
    };
    m.retain(|k, _| takes(k));
    // A style or variable the file doesn't have (deleted since the copy) isn't here to link to: the
    // values it gave are pasted without a link, so the layer's own link goes too.
    let here = |v: &Value| v.as_str().is_none_or(|sid| doc.style(sid).is_some());
    for (k, v) in m.iter_mut() {
        if is_style_link(k) && !here(v) {
            *v = Value::Null;
        }
    }
    if !doc.get(id)?.kind.has_independent_corners() {
        m.remove("cornerStyle");
    }
    if let Some(Value::Object(copied)) = m.get_mut("boundVariables") {
        copied.retain(|_, v| v.as_str().is_some_and(|vid| doc.variables.get_by_id(vid).is_some()));
    }
    // The layer's own bindings on what is pasted give way to the copied layer's: kept, a binding
    // would hold the old value over the pasted one. A binding on what the copy doesn't carry (a
    // text layer's font size, pasted from a frame) stays.
    if let Some(Value::Object(copied)) = m.get("boundVariables") {
        let mut bound: serde_json::Map<String, Value> =
            n.bound.keys().filter(|f| copied_binding(f) && m.contains_key(pasted_key(f))).map(|f| (f.clone(), Value::Null)).collect();
        bound.extend(copied.iter().filter(|(f, _)| takes(f)).map(|(f, v)| (f.clone(), v.clone())));
        m.insert("boundVariables".into(), Value::Object(bound));
    }
    crate::cmd::props::apply(cmd, doc, id, &m)
}

/// The key of the properties [`copy_props_of`] copies that sets what a variable bound to `field`
/// sets: a corner's radius is `cornerRadius`, a side's stroke weight `strokeWeight`, the font
/// weight `fontStyle`, a layout grid's field `grids` and a paint's or effect's field its list.
fn pasted_key(field: &str) -> &str {
    match field {
        "topLeftRadius" | "topRightRadius" | "bottomRightRadius" | "bottomLeftRadius" => "cornerRadius",
        f if crate::cmd::props::STROKE_SIDES.contains(&f) => "strokeWeight",
        "fontWeight" => "fontStyle",
        f => match f.split_once('/') {
            Some(("layoutGrids", _)) => "grids",
            Some((list, _)) => list,
            None => f,
        },
    }
}

/// Whether a variable bound to `field` goes with the properties [`copy_props_of`] copies: not a
/// size, auto layout spacing, visibility or text content.
fn copied_binding(field: &str) -> bool {
    !matches!(
        field,
        "width"
            | "height"
            | "minWidth"
            | "maxWidth"
            | "minHeight"
            | "maxHeight"
            | "gap"
            | "columnGap"
            | "rowGap"
            | "crossGap"
            | "padding"
            | "paddingHorizontal"
            | "paddingVertical"
            | "paddingTop"
            | "paddingRight"
            | "paddingBottom"
            | "paddingLeft"
            | "visible"
            | "characters"
    )
}

pub(super) fn paste_props(s: &mut Session, p: &Value) -> Result<Value> {
    let mut props = s.clipboard.props.clone().ok_or_else(|| EngineError::Disabled("edit.pasteProperties".into(), "no copied properties".into()))?;
    if s.ds()?.uid != s.clipboard.props_source_doc {
        props = without_links(props);
    }
    let ids = req_targets("edit.pasteProperties", s, p)?;
    let doc = s.doc_mut()?;
    for i in ids {
        apply_copied_props("edit.pasteProperties", doc, i, &props)?;
    }
    ok()
}
