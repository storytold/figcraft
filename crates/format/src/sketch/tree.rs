//! Sketch pages and layers → REST API file JSON nodes.

use figcraft_doc::VectorNetwork;
use figcraft_doc::geom::{Affine, Rect};
use serde_json::{Map as JsonMap, Value, json};

use super::Archive;

/// Most distinct notes kept.
const MAX_NOTES: usize = 200;
/// Work units symbol expansion may spend on one file (one per JSON value copied, see
/// `symbols::weight`): about three times what the largest design kit checked spends (21M, with
/// 2 GB at its peak), well below what runs out of memory; less on 32-bit targets (the web), where
/// such a kit keeps its first instances and notes the rest.
#[cfg(not(target_pointer_width = "32"))]
const MAX_WORK: u64 = 60_000_000;
#[cfg(target_pointer_width = "32")]
const MAX_WORK: u64 = 15_000_000;
/// Deepest layer nesting followed (deeper layers are skipped with a warning).
const MAX_DEPTH: usize = 200;
/// Largest size and farthest position kept (the REST importer's own bounds).
const MAX_SIZE: f64 = 1e6;
const MAX_COORD: f64 = 1e7;

/// The REST JSON of a Sketch file, with what the mapping noticed.
pub(crate) struct Map {
    pub json: Value,
    pub warnings: Vec<String>,
    /// Vector networks the JSON references by `vectorNetworkRef`.
    pub networks: Vec<Option<VectorNetwork>>,
    /// A text layer stored the pre-48 way was met: the file is refused.
    pub too_old: bool,
}

/// The mapping's state while walking the file.
pub(crate) struct Cx {
    pub symbols: super::symbols::Symbols,
    pub shared: super::shared::Shared,
    /// Ids of the styles made from the shared styles.
    pub style_defs: std::collections::BTreeSet<String>,
    /// Work spent expanding symbols, and the most the file may take (see `symbols::weight`).
    pub work: u64,
    pub max_work: u64,
    /// Notes given so far (each once).
    pub seen: std::collections::BTreeSet<String>,
    /// Inside a shape group: whether its shapes are filled (open ones then close) and whether the
    /// group has a border. Outside one: `None` / false (a shape's own style decides).
    pub operand_fill: Option<bool>,
    pub operand_border: bool,
    /// The file is older than format 110 (Sketch 52): Sketch scales a resized instance's layers
    /// instead of following their pins.
    pub legacy_resize: bool,
    /// The file is newer than format 123 (Sketch 63): a group's or instance's plain fill can be a
    /// tint (Sketch 64 added tints; older files' group fills draw nothing).
    pub tints: bool,
    /// The symbols being expanded, outermost first (a symbol inside itself stops there).
    pub chain: Vec<String>,
    pub warnings: Vec<String>,
    pub networks: Vec<Option<VectorNetwork>>,
    pub too_old: bool,
    /// Layers mapped so far, and the most the file may give.
    pub nodes: usize,
    pub max_nodes: usize,
    /// Finds installed faces by PostScript name, and what it found (or didn't) so far.
    pub fonts: Option<super::FontLookup>,
    pub font_cache: std::collections::BTreeMap<String, Option<(String, String)>>,
}

impl Cx {
    pub(crate) fn warn(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.seen.len() > MAX_NOTES || !self.seen.insert(msg.clone()) {
            return;
        }
        if self.seen.len() > MAX_NOTES {
            self.warnings.push("more notes were left out".into());
        } else {
            self.warnings.push(msg);
        }
    }

    /// Spend `n` units of the work budget; false (with a note, once) when it would run out.
    pub(crate) fn spend(&mut self, n: u64) -> bool {
        if self.work.saturating_add(n) > self.max_work {
            self.work = self.max_work;
            self.warn("the file's symbols expand to more than the import handles; the instances past that were imported as empty frames");
            return false;
        }
        self.work += n;
        true
    }

    /// Spend `n` units of the work budget on tinting; false (with a note, once) when it would run
    /// out.
    pub(crate) fn spend_on_tint(&mut self, n: u64) -> bool {
        if self.work.saturating_add(n) > self.max_work {
            self.warn("tints past what the import handles were skipped; those layers keep their own colours");
            return false;
        }
        self.work += n;
        true
    }

    pub(crate) fn work_left(&self) -> u64 {
        self.max_work.saturating_sub(self.work)
    }
}

/// Charge the copy tinting layer `l` makes against the work budget: whether it may be tinted.
pub(crate) fn spend_on_tint(cx: &mut Cx, l: &Value) -> bool {
    cx.spend_on_tint(super::symbols::weight(l, 0))
}

/// Map the pages of `archive` to a REST file JSON named `name`.
pub(crate) fn to_rest(archive: &Archive, name: &str, max_nodes: usize, fonts: Option<super::FontLookup>) -> Map {
    let symbols = super::symbols::Symbols::read(&archive.document, &archive.pages);
    let shared = super::shared::Shared::read(&archive.document);
    let mut cx = Cx {
        symbols,
        shared,
        style_defs: std::collections::BTreeSet::new(),
        work: 0,
        max_work: MAX_WORK,
        seen: std::collections::BTreeSet::new(),
        operand_fill: None,
        operand_border: false,
        legacy_resize: archive.version > 0 && archive.version < 110,
        tints: archive.version == 0 || archive.version > 123,
        chain: Vec::new(),
        warnings: Vec::new(),
        networks: Vec::new(),
        too_old: false,
        nodes: 0,
        max_nodes,
        fonts,
        font_cache: std::collections::BTreeMap::new(),
    };
    let defs = super::shared::Shared::definitions(&mut cx);
    cx.style_defs = defs.iter().filter_map(|d| d.get("id").and_then(Value::as_str).map(str::to_string)).collect();
    let mut canvases = Vec::new();
    for (id, page) in &archive.pages {
        let mut node = JsonMap::new();
        node.insert("type".into(), json!("CANVAS"));
        node.insert("id".into(), json!(id));
        node.insert("name".into(), json!(str_field(page, "name").unwrap_or("Page")));
        let kids = children(&mut cx, page, Affine::IDENTITY, (0.0, 0.0), 0, true);
        node.insert("children".into(), Value::Array(kids));
        let starts = super::proto::starting_points(page);
        if !starts.is_empty() {
            node.insert("flowStartingPoints".into(), Value::Array(starts));
        }
        canvases.push(Value::Object(node));
    }
    let foreign = std::mem::take(&mut cx.symbols.foreign);
    if !foreign.is_empty() {
        canvases.push(super::symbols::library_page(&mut cx, &foreign));
        let libraries = cx.symbols.libraries.join(", ");
        cx.warn(format!("symbols from the libraries {libraries} became local components on the page Library symbols"));
    }
    let mut json = json!({"name": name, "document": {"type": "DOCUMENT", "id": "0:0", "children": canvases}, "styleDefinitions": defs});
    if let Some((collections, variables)) = cx.shared.variables() {
        json["variableCollections"] = collections;
        json["variables"] = variables;
    }
    Map { json, warnings: cx.warnings, networks: cx.networks, too_old: cx.too_old }
}

/// One Sketch layer as a REST node (with its children), or `None` when it is skipped. `parent`:
/// the parent layer's transform to the page; `root`: the layer sits on the page itself.
pub(crate) fn layer(cx: &mut Cx, l: &Value, parent: Affine, depth: usize, root: bool) -> Option<Value> {
    if depth > MAX_DEPTH {
        cx.warn(format!("layers nested deeper than {MAX_DEPTH} levels were skipped"));
        return None;
    }
    if is_archived_text(l) {
        cx.too_old = true;
        return None;
    }
    let class = str_field(l, "_class")?;
    if class == "shapeGroup" {
        return count(cx).then(|| super::path::shape_group(cx, l, parent, depth, root)).flatten();
    }
    if class == "symbolMaster" {
        return count(cx).then(|| super::symbols::component(cx, l, parent, depth, root)).flatten();
    }
    if class == "symbolInstance" {
        return count(cx).then(|| super::symbols::instance(cx, l, parent, depth, root)).flatten();
    }
    let ty = match class {
        "artboard" | "frame" => "FRAME",
        // Sketch 2025 and newer: a group that behaves as a frame (1) or a graphic (2), or clips.
        "group" if is_frame(l) => "FRAME",
        "group" | "graphic" => "GROUP",
        // Shapes whose points were moved are paths.
        "rectangle" | "oval" if bool_field(l, "edited") == Some(true) => "VECTOR",
        "rectangle" | "bitmap" => "RECTANGLE",
        "oval" => "ELLIPSE",
        "slice" => "SLICE",
        "shapePath" | "star" | "polygon" | "triangle" => "VECTOR",
        "text" => "TEXT",
        "MSImmutableHotspotLayer" | "hotspot" => "FRAME",
        other => {
            cx.warn(format!("Sketch {} layers are not supported yet and were skipped", clip(other)));
            return None;
        }
    };
    if !count(cx) {
        return None;
    }
    let (w, h) = size(l);
    let mut world = parent * local(l, w, h);
    if ty == "TEXT" {
        world *= Affine::translate((0.0, super::text::baseline_shift(l)));
    }
    let mut node = base(l, ty, parent, world, w, h, root);
    if ty == "TEXT" {
        super::text::node(cx, l, &mut node);
    }
    if ty == "VECTOR" {
        let shape = super::path::shape(cx, l, w, h)?;
        super::path::put_shape(cx, shape, &mut node);
    }
    mask(l, &mut node);
    let mut bitmap = None;
    match class {
        "artboard" | "frame" => {
            let clips = if class == "artboard" { true } else { bool_field(l, "clipsContent").unwrap_or(true) };
            node.insert("clipsContent".into(), json!(clips));
            let background = (bool_field(l, "hasBackgroundColor") == Some(true)).then(|| l.get("backgroundColor").and_then(color)).flatten();
            if class == "artboard" || background.is_some() {
                let c = background.unwrap_or_else(|| json!({"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0}));
                node.insert("fills".into(), json!([{"type": "SOLID", "color": c}]));
            }
        }
        "group" if ty == "FRAME" => {
            // `clippingBehavior`: 0 the default (frames clip), 1 clip, 2 don't.
            node.insert("clipsContent".into(), json!(l.get("clippingBehavior").and_then(Value::as_i64) != Some(2)));
        }
        "rectangle" => corner_radii(l, &mut node),
        "bitmap" => match l.get("image").and_then(|i| str_field(i, "_ref")) {
            Some(r) => {
                let mut paint = json!({"type": "IMAGE", "scaleMode": "STRETCH", "imageRef": r, "imageTransform": [[1, 0, 0], [0, 1, 0]]});
                if let Some(f) = super::style::color_controls(cx, l.get("style")) {
                    paint["filters"] = f;
                }
                bitmap = Some(paint);
            }
            None => cx.warn("images stored inside the JSON were skipped"),
        },
        _ => {}
    }
    styles(cx, l, w, h, &mut node);
    // A bitmap's own image lies under its style's fills; its fills then aren't a shared style's.
    if let Some(paint) = bitmap {
        let mut fills = vec![paint];
        if let Some(Value::Array(f)) = node.remove("fills") {
            fills.extend(f);
        }
        node.insert("fills".into(), Value::Array(fills));
        if let Some(styles) = node.get_mut("styles").and_then(Value::as_object_mut) {
            styles.remove("fill");
        }
    }
    extras(cx, l, h, &mut node);
    style_corners(l, &mut node);
    if class == "MSImmutableHotspotLayer" || class == "hotspot" {
        node.insert("clipsContent".into(), json!(false));
        node.remove("fills");
    }
    // A group's or graphic's fill tints its layers (a frame's is its background).
    let tinted;
    let gb = l.get("groupBehavior").and_then(Value::as_i64);
    let tint = if class == "group" { super::style::tint_of(l.get("style"), gb != Some(1) && cx.tints) } else { None };
    let l = match tint.filter(|_| spend_on_tint(cx, l)) {
        Some(t) => {
            // A plain group's legacy fill is all tint; a frame keeps its background fills.
            if gb != Some(1) {
                node.remove("fills");
            }
            let mut c = l.clone();
            if let Some(kids) = c.get_mut("layers").and_then(Value::as_array_mut) {
                super::style::tint_layers(kids, &t, 0);
            }
            tinted = c;
            &tinted
        }
        _ => l,
    };
    if matches!(ty, "FRAME" | "GROUP") {
        let kids = children(cx, l, world, (w, h), depth, false);
        node.insert("children".into(), Value::Array(kids));
        super::stack::apply(l, &mut node);
    }
    // A shape group's operand is wrapped (if at all) once the group's own style replaced its own.
    let node = if cx.operand_fill.is_some() { node } else { bordered(cx, node) };
    Some(fade(cx, l, node, world, w, h))
}

/// Layer `node` with a progressive opacity (Fade: the style's `contextSettings` with
/// `isProgressive` and a gradient whose stops' opacity is the layer's) as a group in its place
/// holding an alpha mask of that gradient over it; FigCraft has no progressive opacity. Other
/// layers as they are.
fn fade(cx: &mut Cx, l: &Value, node: JsonMap<String, Value>, world: Affine, w: f64, h: f64) -> Value {
    let ctx = l.get("style").and_then(|s| s.get("contextSettings"));
    let gradient = ctx.filter(|c| c.get("isProgressive").and_then(Value::as_bool) == Some(true)).and_then(|c| c.get("gradient"));
    // A mask stays as it is: its group would stop masking the layers above it.
    let Some(gradient) = gradient.filter(|_| node.get("isMask").and_then(Value::as_bool) != Some(true)) else { return Value::Object(node) };
    let fill = json!({"_class": "fill", "isEnabled": true, "fillType": 1, "gradient": gradient});
    let fills = super::style::fills(cx, &json!({"fills": [fill]}), w, h);
    if fills.is_empty() {
        return Value::Object(node);
    }
    let id = str_field(l, "do_objectID").unwrap_or("layer");
    let identity = json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let bb = world.transform_rect_bbox(Rect::new(0.0, 0.0, w, h));
    let abs = json!({"x": bb.x0, "y": bb.y0, "width": bb.width(), "height": bb.height()});
    // The group takes the layer's id (stacks, links and overrides find it), the layer a new one.
    let mut inner = node;
    let mut group = JsonMap::new();
    for k in ["relativeTransform", "absoluteBoundingBox", "constraints", "visible", "locked"] {
        if let Some(v) = inner.get(k) {
            group.insert(k.into(), v.clone());
        }
    }
    group.insert("type".into(), json!("GROUP"));
    group.insert("id".into(), json!(id));
    group.insert("name".into(), inner.get("name").cloned().unwrap_or_else(|| json!("Fade")));
    group.insert("size".into(), json!({"x": w, "y": h}));
    group.insert("absoluteBoundingBox".into(), abs.clone());
    inner.insert("id".into(), json!(format!("{id}-faded")));
    inner.insert("relativeTransform".into(), identity.clone());
    inner.insert("absoluteBoundingBox".into(), abs.clone());
    inner.insert("visible".into(), json!(true));
    let mask = json!({"type": "RECTANGLE", "id": format!("{id}-fade-mask"), "name": "Fade", "visible": true, "size": {"x": w, "y": h},
        "relativeTransform": identity, "absoluteBoundingBox": abs, "fills": fills, "isMask": true, "maskType": "ALPHA"});
    group.insert("children".into(), json!([mask, Value::Object(inner)]));
    Value::Object(group)
}

/// A Sketch 2025+ group that is a frame: it behaves as a frame or a graphic, or clips.
pub(crate) fn is_frame(l: &Value) -> bool {
    matches!(l.get("groupBehavior").and_then(Value::as_i64), Some(1 | 2)) || l.get("clippingBehavior").and_then(Value::as_i64) == Some(1)
}

/// Corners kept in the style (Sketch 2025+: one radius for all, or one per corner from the top
/// left, clockwise) on shapes and frames that have corners; smooth corners keep their smoothing,
/// and angled, inside-square and inside-arc corners stay live as that corner style.
pub(crate) fn style_corners(l: &Value, node: &mut JsonMap<String, Value>) {
    let Some(c) = l.get("style").and_then(|s| s.get("corners")) else { return };
    if !matches!(node.get("type").and_then(Value::as_str), Some("RECTANGLE" | "FRAME" | "COMPONENT" | "INSTANCE")) {
        return;
    }
    let radii: Vec<f64> = c
        .get("radii")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_f64)
        .filter(|r| r.is_finite())
        .map(|r| r.clamp(0.0, MAX_SIZE))
        .take(4)
        .collect();
    match radii.as_slice() {
        [] => return,
        [r] => {
            node.insert("cornerRadius".into(), json!(r));
            node.remove("rectangleCornerRadii");
        }
        more => {
            // Values repeat to fill the four corners.
            let all: Vec<f64> = (0..4).map(|i| more.get(i % more.len()).copied().unwrap_or(0.0)).collect();
            node.insert("rectangleCornerRadii".into(), json!(all));
        }
    }
    match c.get("style").and_then(Value::as_i64) {
        // Smooth: its smoothing applies.
        Some(1) => {
            if let Some(sm) = c.get("smoothing").and_then(Value::as_f64).filter(|v| v.is_finite()) {
                node.insert("cornerSmoothing".into(), json!(sm.clamp(0.0, 1.0)));
            }
        }
        Some(2) => _ = node.insert("cornerStyle".into(), json!("chamfer")),
        Some(3) => _ = node.insert("cornerStyle".into(), json!("notch")),
        Some(4) => _ = node.insert("cornerStyle".into(), json!("concave")),
        _ => {}
    }
}

/// Layer `l`'s style into `node`, and its links to the styles made from its shared style.
pub(crate) fn styles(cx: &mut Cx, l: &Value, w: f64, h: f64, node: &mut JsonMap<String, Value>) {
    // An artboard shows its background colour only; Sketch doesn't draw a style it carries.
    if str_field(l, "_class") == Some("artboard") {
        return;
    }
    if let Some(st) = l.get("style") {
        super::style::apply(cx, st, w, h, node);
    }
    cx.shared.link(&cx.style_defs, l, node);
    // Borders split over copies aren't the shared style's border colours on the layer itself.
    if node.contains_key(super::style::MORE_BORDERS)
        && let Some(styles) = node.get_mut("styles").and_then(Value::as_object_mut)
    {
        styles.remove("stroke");
    }
}

/// Keys a stroked copy doesn't take from its layer: what it is (id, children, component), what it
/// paints besides its border, and what it does (masking, links, exports, grids, auto layout).
const NOT_COPIED: [&str; 35] = [
    "id",
    "children",
    "fills",
    "effects",
    "strokes",
    "strokeWeight",
    "strokeAlign",
    "individualStrokeWeights",
    "styles",
    "isMask",
    "maskType",
    "componentId",
    "interactions",
    "exportSettings",
    "layoutGrids",
    "flowStartingPoints",
    "layoutMode",
    "itemSpacing",
    "primaryAxisAlignItems",
    "counterAxisAlignItems",
    "layoutWrap",
    "counterAxisSpacing",
    "paddingLeft",
    "paddingTop",
    "paddingRight",
    "paddingBottom",
    "itemReverseZIndex",
    "strokesIncludedInLayout",
    "primaryAxisSizingMode",
    "counterAxisSizingMode",
    "layoutPositioning",
    "layoutSizingHorizontal",
    "layoutSizingVertical",
    "layoutGrow",
    "layoutAlign",
];

/// Layer `node` with borders its own strokes can't carry (see [`border_copies`]) as a frame in its
/// place (no fill, no clipping) holding the layer and the stroked copies above it, stretched to
/// it, so they move, resize and fade as one: an auto layout lays the frame out as the item and
/// its constraints resize the layer and copies together. The frame takes the layer's id (stacks,
/// links and overrides find it), place, visibility, opacity, blend mode and export settings (an
/// export draws the borders too), the layer a new id.
/// Its layer blurs and drop shadows go on the frame too, blurring the layer and its borders as one
/// and casting from both; with a spread shadow among them they go on a group of the layer and its
/// copies inside the frame instead (a frame that doesn't clip casts without the spread), unless a
/// layout resizes the layer (a text that fits its content, a stack): a group doesn't follow its
/// layers through a layout, so those stay on the frame and cast without their spread, with a note.
/// An alpha mask's frame is the mask (its pixels are the layer's and borders'), in its place.
/// A component or instance keeps its place and identity (instances link to their component by
/// it): all its borders, its own strokes the bottom run, become copies over its layers, outside
/// its auto layout (see [`bordered_in_place`]).
/// The copies and what holds them count against the file's layer and work budgets before they're
/// made (see [`afford_copies`]).
/// Other layers, and outline masks (they clip by the shape alone; see [`children`]), as they are.
pub(crate) fn bordered(cx: &mut Cx, mut node: JsonMap<String, Value>) -> JsonMap<String, Value> {
    let mask = node.get("isMask").and_then(Value::as_bool) == Some(true);
    if !node.contains_key(super::style::MORE_BORDERS) || mask && node.get("maskType").and_then(Value::as_str) != Some("ALPHA") {
        return node;
    }
    let in_place = matches!(node.get("type").and_then(Value::as_str), Some("COMPONENT" | "INSTANCE"));
    let clips = node.get("clipsContent").and_then(Value::as_bool) == Some(true);
    // A component that doesn't clip casts without the spread as it is.
    let can_spread = !in_place || clips;
    let spreads = can_spread
        && node
            .get("effects")
            .and_then(Value::as_array)
            .is_some_and(|fx| fx.iter().filter(|e| of_whole(e)).any(|e| e.get("spread").and_then(Value::as_f64).is_some_and(|s| s != 0.0)));
    // A text of a fixed size doesn't resize.
    let fixed_text = node.get("style").and_then(|s| s.get("textAutoResize")).and_then(Value::as_str) == Some("NONE");
    let reflows = (node.get("type").and_then(Value::as_str) == Some("TEXT") && !fixed_text) || node.contains_key("layoutMode");
    let grouped = spreads && !reflows;
    let holders = usize::from(!in_place || clips) + usize::from(grouped);
    if !afford_copies(cx, &mut node, in_place, holders) {
        return node;
    }
    if spreads && reflows {
        cx.warn("drop shadows of texts and stacks with borders of several widths are cast without their spread");
    }
    let size = node.get("size").cloned().unwrap_or_else(|| json!({"x": 0.0, "y": 0.0}));
    let abs = node.get("absoluteBoundingBox").cloned().unwrap_or_else(|| {
        // A layer on the page: its transform is its place on the page.
        let t = node.get("relativeTransform");
        let at = |r: usize, c: usize| {
            t.and_then(|t| t.get(r)).and_then(|r| r.get(c)).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(if r == c {
                1.0
            } else {
                0.0
            })
        };
        let n = |k: &str| size.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0);
        let world = Affine::new([at(0, 0), at(1, 0), at(0, 1), at(1, 1), at(0, 2), at(1, 2)]);
        let bb = world.transform_rect_bbox(Rect::new(0.0, 0.0, n("x"), n("y")));
        json!({"x": bb.x0, "y": bb.y0, "width": bb.width(), "height": bb.height()})
    });
    if in_place {
        bordered_in_place(&mut node, abs, grouped);
        return node;
    }
    let mut whole = take_whole(&mut node);
    let mut group = JsonMap::new();
    if !whole.is_empty() && !grouped {
        group.insert("effects".into(), Value::Array(std::mem::take(&mut whole)));
    }
    group.insert("type".into(), json!("FRAME"));
    for k in ["id", "name", "relativeTransform", "constraints", "visible", "locked", "opacity", "blendMode", "exportSettings", "isMask", "maskType"] {
        if let Some(v) = node.remove(k) {
            group.insert(k.into(), v);
        }
    }
    group.insert("size".into(), size);
    group.insert("absoluteBoundingBox".into(), abs.clone());
    group.insert("clipsContent".into(), json!(false));
    group.insert("fills".into(), json!([]));
    if let Some(id) = group.get("id").and_then(Value::as_str) {
        node.insert("id".into(), json!(format!("{id}-bordered")));
    }
    node.insert("name".into(), group.get("name").cloned().unwrap_or_else(|| json!("Layer")));
    node.insert("relativeTransform".into(), json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
    node.insert("absoluteBoundingBox".into(), abs);
    node.insert("visible".into(), json!(true));
    // The layer and its copies fill the frame, whatever resizes it.
    node.insert("constraints".into(), json!({"horizontal": "LEFT_RIGHT", "vertical": "TOP_BOTTOM"}));
    let id = group.get("id").and_then(Value::as_str).map(|id| format!("{id}-shadowed"));
    let name = node.get("name").cloned().unwrap_or_else(|| json!("Layer"));
    let copies = border_copies(&mut node);
    let mut kids: Vec<Value> = std::iter::once(Value::Object(node)).chain(copies).collect();
    if grouped {
        let (size, abs) = (group.get("size").cloned(), group.get("absoluteBoundingBox").cloned());
        kids = vec![shadow_group(id, name, size, abs, whole, kids)];
    }
    group.insert("children".into(), Value::Array(kids));
    group
}

/// Whether effect `e` is one [`bordered`] applies to a layer and its border copies as one: a layer
/// blur or a drop shadow.
fn of_whole(e: &Value) -> bool {
    matches!(e.get("type").and_then(Value::as_str), Some("LAYER_BLUR" | "DROP_SHADOW"))
}

/// Take `node`'s effects of the whole (see [`of_whole`]) off it.
fn take_whole(node: &mut JsonMap<String, Value>) -> Vec<Value> {
    let Some(Value::Array(effects)) = node.get_mut("effects") else { return Vec::new() };
    let (whole, rest) = std::mem::take(effects).into_iter().partition(of_whole);
    *effects = rest;
    whole
}

/// A group `id` named `name` of `kids` (a layer and its border copies), `size` placed at `abs` and
/// stretched to what holds it, casting `effects` from all it draws: a frame that doesn't clip casts
/// its shadows without their spread, a group spreads what it draws.
fn shadow_group(id: Option<String>, name: Value, size: Option<Value>, abs: Option<Value>, effects: Vec<Value>, kids: Vec<Value>) -> Value {
    let mut g = JsonMap::new();
    g.insert("type".into(), json!("GROUP"));
    if let Some(id) = id {
        g.insert("id".into(), json!(id));
    }
    g.insert("name".into(), name);
    g.insert("visible".into(), json!(true));
    g.insert("size".into(), size.unwrap_or_else(|| json!({"x": 0.0, "y": 0.0})));
    g.insert("relativeTransform".into(), json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
    g.insert("absoluteBoundingBox".into(), abs.unwrap_or(Value::Null));
    g.insert("constraints".into(), json!({"horizontal": "LEFT_RIGHT", "vertical": "TOP_BOTTOM"}));
    g.insert("effects".into(), Value::Array(effects));
    g.insert("children".into(), Value::Array(kids));
    Value::Object(g)
}

/// Charge the stroked copies [`border_copies`] makes of `node`'s borders (with one of its own
/// strokes first when `own`), and the `holders` layers that hold them, to the file's layer and work
/// budgets before they're made. The borders past what the budgets leave are dropped, with a note.
/// Whether any are left: when none is, `node` keeps only its own strokes.
fn afford_copies(cx: &mut Cx, node: &mut JsonMap<String, Value>, own: bool, holders: usize) -> bool {
    use super::symbols::weight;
    // A boolean operation's copy holds its operands (see `border_copies`).
    let operands = node.get("children").filter(|_| node.get("type").and_then(Value::as_str) == Some("BOOLEAN_OPERATION"));
    let layers = 1 + operands.map_or(0, |k| layers_in(k, 0));
    let base = operands.map_or(0, |k| weight(k, 0))
        + node.iter().filter(|(k, _)| !NOT_COPIED.contains(&k.as_str())).map(|(k, v)| k.len() as u64 / 8 + weight(v, 0)).sum::<u64>();
    let Some(Value::Array(runs)) = node.get_mut(super::style::MORE_BORDERS) else { return false };
    let mut kept = 0;
    for r in runs.iter() {
        // The first copy brings its holders and, for `own`, the copy of the layer's own strokes.
        let first = kept == 0;
        let copies = if first && own { 2 } else { 1 };
        let n = layers * copies + if first { holders } else { 0 };
        let work = base * copies as u64 + weight(r, 0);
        if cx.nodes.saturating_add(n) > cx.max_nodes || work > cx.work_left() {
            break;
        }
        cx.nodes += n;
        cx.work += work;
        kept += 1;
    }
    if kept < runs.len() {
        cx.warn("borders past the layers and work the import handles were left out");
        runs.truncate(kept);
    }
    if kept == 0 {
        node.remove(super::style::MORE_BORDERS);
    }
    kept > 0
}

/// How many layers the REST nodes in `v` hold, theirs too.
fn layers_in(v: &Value, depth: usize) -> usize {
    match v {
        _ if depth > 256 => 0,
        Value::Array(a) => a.iter().map(|k| layers_in(k, depth + 1)).sum(),
        Value::Object(m) => 1 + m.get("children").map_or(0, |k| layers_in(k, depth + 1)),
        _ => 0,
    }
}

/// [`bordered`] for a component or instance `node` (placed at `abs`): its own strokes and the
/// borders it can't carry as stroked copies stretched over its layers, above them, out of its auto
/// layout; it composites, fades and blurs them with its layers.
/// One that clips its layers would clip the copies too: it clips no more, and its layers go into a
/// frame of its size and corners that clips them in its place (see [`clipped_content`]), with the
/// copies above that frame, outside its clip. Its layer blurs and drop shadows then go on a group
/// of that frame and the copies when `grouped` (a spread shadow, which it would cast without
/// now that it doesn't clip; see [`shadow_group`]).
fn bordered_in_place(node: &mut JsonMap<String, Value>, abs: Value, grouped: bool) {
    let mut own = JsonMap::new();
    for k in ["strokes", "strokeWeight", "strokeAlign", "individualStrokeWeights"] {
        if let Some(v) = node.remove(k) {
            own.insert(k.into(), v);
        }
    }
    inset_by_inside_stroke(node, &own);
    if let Some(Value::Array(runs)) = node.get_mut(super::style::MORE_BORDERS) {
        runs.insert(0, Value::Object(own));
    }
    if node.get("clipsContent").and_then(Value::as_bool) == Some(true) {
        clipped_content(node, &abs);
    }
    let stacked = node.contains_key("layoutMode");
    let copies: Vec<Value> = border_copies(node)
        .into_iter()
        .map(|mut c| {
            if let Some(m) = c.as_object_mut() {
                for k in ["opacity", "blendMode", "locked"] {
                    m.remove(k);
                }
                m.insert("visible".into(), json!(true));
                m.insert("relativeTransform".into(), json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
                m.insert("absoluteBoundingBox".into(), abs.clone());
                m.insert("constraints".into(), json!({"horizontal": "LEFT_RIGHT", "vertical": "TOP_BOTTOM"}));
                if stacked {
                    m.insert("layoutPositioning".into(), json!("ABSOLUTE"));
                }
            }
            c
        })
        .collect();
    if grouped {
        // Its clipped frame and the copies above it.
        let mut kids = match node.remove("children") {
            Some(Value::Array(kids)) => kids,
            _ => Vec::new(),
        };
        kids.extend(copies);
        let whole = take_whole(node);
        let group = shadow_group(Some(inner_id(node, "shadowed")), json!("Content"), node.get("size").cloned(), Some(abs), whole, kids);
        node.insert("children".into(), json!([group]));
        return;
    }
    let first_on_top = node.get("itemReverseZIndex").and_then(Value::as_bool) == Some(true);
    let kids = node.entry("children").or_insert_with(|| json!([]));
    if let Value::Array(kids) = kids {
        if first_on_top {
            // The first layer draws on top: the copies go first, the topmost first.
            let old = std::mem::take(kids);
            kids.extend(copies.into_iter().rev());
            kids.extend(old);
        } else {
            kids.extend(copies);
        }
    }
}

/// A stack `node` that counts its own strokes in its layout (`strokesIncludedInLayout`) and gave
/// them up for copies (`own`): their inset, a visible inside stroke's weight per side, added to
/// its padding, so its layers keep their room and it still hugs them as it did.
fn inset_by_inside_stroke(node: &mut JsonMap<String, Value>, own: &JsonMap<String, Value>) {
    let shows =
        own.get("strokes").and_then(Value::as_array).is_some_and(|s| s.iter().any(|p| p.get("visible").and_then(Value::as_bool) != Some(false)));
    if node.get("strokesIncludedInLayout").and_then(Value::as_bool) != Some(true)
        || !node.contains_key("layoutMode")
        || !shows
        || own.get("strokeAlign").and_then(Value::as_str) != Some("INSIDE")
    {
        return;
    }
    let weight = own.get("strokeWeight").and_then(Value::as_f64).unwrap_or(1.0);
    let sides = own.get("individualStrokeWeights");
    for (side, key) in [("top", "paddingTop"), ("right", "paddingRight"), ("bottom", "paddingBottom"), ("left", "paddingLeft")] {
        let w = sides.and_then(|s| s.get(side)).and_then(Value::as_f64).unwrap_or(weight);
        let p = node.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        if w.is_finite() && w > 0.0 {
            node.insert(key.into(), json!(p + w));
        }
    }
}

/// Auto layout settings of a frame, which [`clipped_content`] hands to the frame inside it.
const LAYOUT: [&str; 14] = [
    "layoutMode",
    "itemSpacing",
    "primaryAxisAlignItems",
    "counterAxisAlignItems",
    "layoutWrap",
    "counterAxisSpacing",
    "paddingLeft",
    "paddingTop",
    "paddingRight",
    "paddingBottom",
    "itemReverseZIndex",
    "strokesIncludedInLayout",
    "primaryAxisSizingMode",
    "counterAxisSizingMode",
];

/// Move the layers of clipping component or instance `node` (placed at `abs`) into a frame that
/// clips them in its place: its size and corners, stretched to it, the only layer it lays out.
/// `node` clips no more, so what it draws over that frame isn't clipped. Its auto layout goes to
/// the frame, which fills it where it has a fixed size and hugs its layers where it hugs, so it
/// still hugs them. The frame's id follows the component's, so an instance's matches its
/// component's.
fn clipped_content(node: &mut JsonMap<String, Value>, abs: &Value) {
    let mut content = JsonMap::new();
    content.insert("type".into(), json!("FRAME"));
    content.insert("id".into(), json!(inner_id(node, "content")));
    content.insert("name".into(), json!("Content"));
    content.insert("visible".into(), json!(true));
    content.insert("size".into(), node.get("size").cloned().unwrap_or_else(|| json!({"x": 0.0, "y": 0.0})));
    content.insert("relativeTransform".into(), json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
    content.insert("absoluteBoundingBox".into(), abs.clone());
    content.insert("constraints".into(), json!({"horizontal": "LEFT_RIGHT", "vertical": "TOP_BOTTOM"}));
    content.insert("clipsContent".into(), json!(true));
    content.insert("fills".into(), json!([]));
    for k in ["cornerRadius", "rectangleCornerRadii", "cornerSmoothing", "cornerStyle"] {
        if let Some(v) = node.get(k) {
            content.insert(k.into(), v.clone());
        }
    }
    for k in LAYOUT {
        if let Some(v) = node.remove(k) {
            content.insert(k.into(), v);
        }
    }
    if let Some(mode) = content.get("layoutMode").cloned() {
        let row = mode.as_str() == Some("HORIZONTAL");
        let sizing = |k: &str| content.get(k).cloned().unwrap_or_else(|| json!("FIXED"));
        let (main, cross) = (sizing("primaryAxisSizingMode"), sizing("counterAxisSizingMode"));
        // `node` lays out the frame alone, hugging it where it hugged its layers.
        node.insert("layoutMode".into(), mode);
        node.insert("itemSpacing".into(), json!(0.0));
        node.insert("primaryAxisSizingMode".into(), main.clone());
        node.insert("counterAxisSizingMode".into(), cross.clone());
        let fill = |s: &Value| s.as_str() != Some("AUTO");
        let item = |s: &Value| if fill(s) { "FILL" } else { "HUG" };
        let (h, v) = if row { (item(&main), item(&cross)) } else { (item(&cross), item(&main)) };
        content.insert("layoutSizingHorizontal".into(), json!(h));
        content.insert("layoutSizingVertical".into(), json!(v));
        if fill(&main) {
            content.insert("layoutGrow".into(), json!(1));
        }
        if fill(&cross) {
            content.insert("layoutAlign".into(), json!("STRETCH"));
        }
    }
    content.insert("children".into(), node.remove("children").unwrap_or_else(|| json!([])));
    node.insert("clipsContent".into(), json!(false));
    node.insert("children".into(), json!([Value::Object(content)]));
}

/// The id of a layer made inside component or instance `node`, named by `suffix`: it follows the
/// component's, so an instance's matches its component's.
fn inner_id(node: &JsonMap<String, Value>, suffix: &str) -> String {
    match (node.get("type").and_then(Value::as_str), node.get("id").and_then(Value::as_str)) {
        (Some("INSTANCE"), Some(id)) => {
            let main = node.get("componentId").and_then(Value::as_str).unwrap_or("main");
            format!("{id};{main}-{suffix}")
        }
        (_, Some(id)) => format!("{id}-{suffix}"),
        _ => suffix.into(),
    }
}

/// The borders of `node` its own strokes can't carry (other widths or positions, see
/// `style::MORE_BORDERS`), taken out of it, as stroked copies of it to draw right above it, bottom
/// to top: same place, shape, dashes and ends, no fills and no effects.
/// Each is named after the layer with " (border)"; a frame's, component's or instance's is an
/// empty frame.
pub(crate) fn border_copies(node: &mut JsonMap<String, Value>) -> Vec<Value> {
    let Some(Value::Array(runs)) = node.remove(super::style::MORE_BORDERS) else { return Vec::new() };
    let mut base = JsonMap::new();
    for (k, v) in node.iter().filter(|(k, _)| !NOT_COPIED.contains(&k.as_str())) {
        base.insert(k.clone(), v.clone());
    }
    match base.get("type").and_then(Value::as_str) {
        Some("FRAME" | "GROUP" | "COMPONENT" | "INSTANCE") => {
            base.insert("type".into(), json!("FRAME"));
            base.insert("children".into(), json!([]));
            base.insert("clipsContent".into(), json!(false));
        }
        // A boolean operation's shape is its operands.
        Some("BOOLEAN_OPERATION") => {
            let mut kids = node.get("children").cloned().unwrap_or_else(|| json!([]));
            without_ids(&mut kids, 0);
            base.insert("children".into(), kids);
        }
        _ => {}
    }
    let name = node.get("name").and_then(Value::as_str).unwrap_or("Layer");
    base.insert("name".into(), json!(format!("{name} (border)")));
    // A text's runs paint no glyphs of their own either.
    if let Some(table) = base.get_mut("styleOverrideTable").and_then(Value::as_object_mut) {
        for s in table.values_mut().filter_map(Value::as_object_mut) {
            s.remove("fills");
        }
    }
    base.insert("fills".into(), json!([]));
    runs.into_iter()
        .filter_map(|r| match r {
            Value::Object(r) => {
                let mut copy = base.clone();
                copy.extend(r);
                Some(Value::Object(copy))
            }
            _ => None,
        })
        .collect()
}

/// `v` (REST JSON) and the layers in it without ids.
fn without_ids(v: &mut Value, depth: usize) {
    if depth > 256 {
        return;
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(|k| without_ids(k, depth + 1)),
        Value::Object(m) => {
            m.remove("id");
            if let Some(kids) = m.get_mut("children") {
                without_ids(kids, depth + 1);
            }
        }
        _ => {}
    }
}

/// Layer `l`'s prototype link, export settings, layout grids (frames) and notes.
pub(crate) fn extras(cx: &mut Cx, l: &Value, h: f64, node: &mut JsonMap<String, Value>) {
    super::proto::interactions(l, node);
    super::proto::export_settings(cx, l, node);
    if matches!(node.get("type").and_then(Value::as_str), Some("FRAME" | "COMPONENT" | "INSTANCE")) {
        super::proto::layout_grids(l, h, node);
    }
    super::proto::notes(cx, l);
}

/// A clipping mask's flag and kind (outline or alpha).
pub(crate) fn mask(l: &Value, node: &mut JsonMap<String, Value>) {
    if bool_field(l, "hasClippingMask") == Some(true) {
        node.insert("isMask".into(), json!(true));
        node.insert("maskType".into(), json!(if l.get("clippingMaskMode").and_then(Value::as_i64) == Some(1) { "ALPHA" } else { "VECTOR" }));
    }
}

/// Count one more layer; false (with a warning) once the file's budget is spent.
fn count(cx: &mut Cx) -> bool {
    if cx.nodes >= cx.max_nodes {
        cx.warn(format!("the file has more than {} layers; the rest were skipped", cx.max_nodes));
        return false;
    }
    cx.nodes += 1;
    true
}

/// The properties every REST node of layer `l` has: its type, id, name, visibility, lock, size,
/// place (`world`, relative to `parent`) and constraints.
pub(crate) fn base(l: &Value, ty: &str, parent: Affine, world: Affine, w: f64, h: f64, root: bool) -> JsonMap<String, Value> {
    let mut node = JsonMap::new();
    node.insert("type".into(), json!(ty));
    if let Some(id) = str_field(l, "do_objectID") {
        node.insert("id".into(), json!(id));
    }
    let class = str_field(l, "_class").unwrap_or("Layer");
    node.insert("name".into(), json!(str_field(l, "name").unwrap_or(class)));
    node.insert("visible".into(), json!(bool_field(l, "isVisible").unwrap_or(true)));
    node.insert("locked".into(), json!(bool_field(l, "isLocked").unwrap_or(false)));
    node.insert("size".into(), json!({"x": w, "y": h}));
    let [a, b, c, d, e, f] = (parent.inverse() * world).as_coeffs();
    node.insert("relativeTransform".into(), json!([[a, c, e], [b, d, f]]));
    // The page places top-level layers by their transform; deeper ones also say where they end up,
    // which tells the importer their transform is relative to their group.
    if !root {
        let bb = world.transform_rect_bbox(Rect::new(0.0, 0.0, w, h));
        node.insert("absoluteBoundingBox".into(), json!({"x": bb.x0, "y": bb.y0, "width": bb.width(), "height": bb.height()}));
    }
    node.insert("constraints".into(), constraints(pin_mask(l)));
    node
}

/// A layer's size from its `frame` (finite, not negative, at most [`MAX_SIZE`]).
pub(crate) fn size(l: &Value) -> (f64, f64) {
    let f = l.get("frame");
    let n = |k: &str| f.and_then(|f| f.get(k)).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(0.0, MAX_SIZE);
    (n("width"), n("height"))
}

/// A layer's transform within its parent: its frame's position, then its rotation (degrees,
/// counter-clockwise on screen) and flips about its centre. Sketch flips on screen, after rotating
/// (a quarter-turned layer flipped left to right mirrors its own up and down).
pub(crate) fn local(l: &Value, w: f64, h: f64) -> Affine {
    let f = l.get("frame");
    let n = |k: &str| f.and_then(|f| f.get(k)).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-MAX_COORD, MAX_COORD);
    let rot = l.get("rotation").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(0.0) % 360.0;
    let sx = if bool_field(l, "isFlippedHorizontal") == Some(true) { -1.0 } else { 1.0 };
    let sy = if bool_field(l, "isFlippedVertical") == Some(true) { -1.0 } else { 1.0 };
    Affine::translate((n("x") + w / 2.0, n("y") + h / 2.0))
        * Affine::scale_non_uniform(sx, sy)
        * Affine::rotate(-rot.to_radians())
        * Affine::translate((-w / 2.0, -h / 2.0))
}

/// A layer's pins as a `resizingConstraint` mask. Sketch 2025 and newer keep them in
/// `horizontalPins`/`verticalPins` (bits: 1 the start, 4 the end) and `horizontalSizing`/
/// `verticalSizing` (fixed and fit keep the size; fill and relative don't), with
/// `resizingConstraint` left at 63.
pub(crate) fn pin_mask(l: &Value) -> i64 {
    if l.get("horizontalPins").is_none() && l.get("horizontalSizing").is_none() {
        return l.get("resizingConstraint").and_then(Value::as_i64).unwrap_or(63);
    }
    let int = |k: &str| l.get(k).and_then(Value::as_i64).unwrap_or(0);
    let fixed = |k: &str| matches!(int(k), 0 | 1);
    let mut mask = 63;
    // A cleared bit pins: right 1, width 2, left 4, bottom 8, height 16, top 32.
    for (on, bit) in [
        (int("horizontalPins") & 1 != 0, 4),
        (int("horizontalPins") & 4 != 0, 1),
        (fixed("horizontalSizing"), 2),
        (int("verticalPins") & 1 != 0, 32),
        (int("verticalPins") & 4 != 0, 8),
        (fixed("verticalSizing"), 16),
    ] {
        if on {
            mask &= !bit;
        }
    }
    mask
}

/// REST constraints from Sketch's `resizingConstraint`: six bits, a cleared bit pins that side or
/// fixes that size (right 1, width 2, left 4, bottom 8, height 16, top 32). A layer pinned on
/// neither side keeps its place in proportion (scale) unless its size is fixed (centre).
fn constraints(mask: i64) -> Value {
    let pinned = |bit: i64| mask & bit == 0;
    let axis = |low: i64, size: i64, high: i64, low_name: &str, high_name: &str, both: &str| match (pinned(low), pinned(high)) {
        // Both sides and the size pinned can't all hold: Sketch scales such a layer.
        (true, true) if pinned(size) => "SCALE".into(),
        (true, true) => both.to_string(),
        (true, false) => low_name.to_string(),
        (false, true) => high_name.to_string(),
        (false, false) if pinned(size) => "CENTER".into(),
        (false, false) => "SCALE".into(),
    };
    json!({
        "horizontal": axis(4, 2, 1, "LEFT", "RIGHT", "LEFT_RIGHT"),
        "vertical": axis(32, 16, 8, "TOP", "BOTTOM", "TOP_BOTTOM"),
    })
}

/// A rectangle's corner radii: per corner from its points (top left, top right, bottom right,
/// bottom left), else its `fixedRadius`.
fn corner_radii(l: &Value, node: &mut JsonMap<String, Value>) {
    let radius = |v: Option<&Value>| v.and_then(Value::as_f64).filter(|r| r.is_finite()).map_or(0.0, |r| r.clamp(0.0, MAX_SIZE));
    let pts = l.get("points").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let each: Vec<f64> = pts.iter().map(|p| radius(p.get("cornerRadius"))).collect();
    if each.len() == 4 && each.iter().any(|r| *r > 0.0) {
        node.insert("rectangleCornerRadii".into(), json!(each));
    } else if radius(l.get("fixedRadius")) > 0.0 {
        node.insert("cornerRadius".into(), json!(radius(l.get("fixedRadius"))));
    }
}

/// A Sketch colour (`red`, `green`, `blue`, `alpha` in 0–1) as a REST colour.
pub(crate) fn color(c: &Value) -> Option<Value> {
    let n = |k: &str| c.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
    Some(json!({"r": n("red")?, "g": n("green")?, "b": n("blue")?, "a": n("alpha").unwrap_or(1.0)}))
}

pub(crate) fn bool_field(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

/// At most 64 characters of a name read from the file, for warnings.
fn clip(s: &str) -> String {
    s.chars().take(64).collect()
}

/// The child layers of `l` (placed at `world`, `size`) as REST nodes. A clipping mask clips the
/// layers after it up to one that breaks the chain (or the next mask); when that happens before
/// the end, the mask and what it clips are wrapped in a group of their own, since a FigCraft mask
/// clips everything above it.
pub(crate) fn children(cx: &mut Cx, l: &Value, world: Affine, size: (f64, f64), depth: usize, root: bool) -> Vec<Value> {
    // (ends a mask chain, is a drawn copy of the mask after it, the node, borders of that copy over what the mask clips)
    let built: Vec<(bool, bool, Value, Vec<Value>)> = layers(l)
        .iter()
        .enumerate()
        .flat_map(|(at, c)| {
            let breaks = breaks_chain(c);
            let clips = layers(l).get(at + 1).is_some_and(|next| !breaks_chain(next));
            let Some(n) = layer(cx, c, world, depth + 1, root) else { return Vec::new() };
            // Sketch also draws a mask with its own style, under what it clips; a FigCraft mask
            // only clips, so a plain copy of it goes underneath, with its border copies (see
            // `bordered`), and the mask only clips by its outline. An alpha mask masks by all it
            // draws: `bordered` wraps it with its border copies (a shape group's here, a layer's
            // already in `layer`).
            // The copy ends an earlier mask's chain as the mask itself would. Its borders go over what the mask clips.
            let copy = match drawn_mask(&n) {
                Some(Value::Object(mut m)) => {
                    let over = if clips { borders_over(cx, &mut m) } else { Vec::new() };
                    Some((Value::Object(bordered(cx, m)), over))
                }
                _ => None,
            };
            let n = match n {
                Value::Object(mut m) => {
                    if m.get("isMask").and_then(Value::as_bool) == Some(true) && m.get("maskType").and_then(Value::as_str) != Some("ALPHA") {
                        m.remove(super::style::MORE_BORDERS);
                    }
                    Value::Object(bordered(cx, m))
                }
                other => other,
            };
            match copy {
                Some((copy, over)) => vec![(breaks, true, copy, over), (breaks, false, n, Vec::new())],
                None => vec![(breaks, false, n, Vec::new())],
            }
        })
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some((_, _, n, _)) = built.get(i) {
        // An outline mask's opacity fades the mask and what it clips together, as one group (an
        // alpha mask's opacity already does, as alpha).
        let fade = (n.get("isMask").and_then(Value::as_bool) == Some(true) && n.get("maskType").and_then(Value::as_str) != Some("ALPHA"))
            .then(|| n.get("opacity").and_then(Value::as_f64))
            .flatten()
            .filter(|o| o.is_finite() && *o < 1.0);
        // The mask's borders lie over what it clips.
        let over = i.checked_sub(1).and_then(|k| built.get(k)).map_or(&[][..], |(.., over)| over);
        let end = if n.get("isMask").and_then(Value::as_bool) == Some(true) {
            built.iter().skip(i + 1).position(|(b, ..)| *b).map(|k| i + 1 + k).or_else(|| (fade.is_some() || !over.is_empty()).then_some(built.len()))
        } else {
            None
        };
        let Some(end) = end else {
            out.push(n.clone());
            i += 1;
            continue;
        };
        // A faded mask fades with all it goes with, as one group.
        let copy = i.checked_sub(1).and_then(|k| built.get(k)).filter(|(_, copy, ..)| *copy && fade.is_some()).map(|(_, _, n, _)| n);
        if copy.is_some() {
            out.pop();
        }
        // What is in that group is at full opacity in it.
        let full = |n: &Value| {
            let mut n = n.clone();
            if let Some(m) = n.as_object_mut().filter(|_| fade.is_some()) {
                m.remove("opacity");
            }
            n
        };
        let group = |children: Vec<Value>, fade: Option<f64>| {
            let mut g = JsonMap::new();
            g.insert("type".into(), json!("GROUP"));
            g.insert("name".into(), json!("Mask group"));
            g.insert("relativeTransform".into(), json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
            g.insert("size".into(), json!({"x": size.0, "y": size.1}));
            if !root {
                let bb = world.transform_rect_bbox(Rect::new(0.0, 0.0, size.0, size.1));
                g.insert("absoluteBoundingBox".into(), json!({"x": bb.x0, "y": bb.y0, "width": bb.width(), "height": bb.height()}));
            }
            if let Some(o) = fade {
                g.insert("opacity".into(), json!(o.clamp(0.0, 1.0)));
            }
            g.insert("children".into(), Value::Array(children));
            Value::Object(g)
        };
        let clipped = built.get(i..end).unwrap_or_default().iter().map(|(_, _, n, _)| n.clone());
        let own = copy.map(full).into_iter().chain(clipped).collect();
        // The borders lie past the mask's own edge too: they are out of the group it clips.
        match fade.filter(|_| !over.is_empty()) {
            None => {
                out.push(group(own, fade));
                out.extend(over.iter().cloned());
            }
            Some(o) => out.push(group([group(own, None)].into_iter().chain(over.iter().map(full)).collect(), Some(o))),
        }
        i = end;
    }
    out
}

/// Whether `l` ends the mask chain of the layers under it.
fn breaks_chain(l: &Value) -> bool {
    bool_field(l, "shouldBreakMaskChain") == Some(true) || bool_field(l, "hasClippingMask") == Some(true)
}

/// A plain copy of outline mask `n` when its style shows something (fills, borders or effects).
/// An alpha mask only masks.
fn drawn_mask(n: &Value) -> Option<Value> {
    if n.get("isMask").and_then(Value::as_bool) != Some(true) || n.get("maskType").and_then(Value::as_str) == Some("ALPHA") {
        return None;
    }
    let shows =
        |key: &str| n.get(key).and_then(Value::as_array).is_some_and(|l| l.iter().any(|p| p.get("visible").and_then(Value::as_bool) != Some(false)));
    if !(shows("fills") || shows("strokes") || shows("effects")) {
        return None;
    }
    let mut copy = n.clone();
    let m = copy.as_object_mut()?;
    m.remove("isMask");
    m.remove("maskType");
    m.remove("id");
    let name = m.get("name").and_then(Value::as_str).unwrap_or("Mask").to_string();
    m.insert("name".into(), json!(format!("{name} (drawn)")));
    Some(copy)
}

/// The borders of a mask's drawn copy `node`, taken out of it, as stroked copies to go over what the mask clips, bottom
/// to top (see [`border_copies`]): Sketch draws them last, wherever they lie. None where they stay under it: past the
/// file's budgets, and in a mask with a layer blur, which blurs them with its fills.
/// Its shadows still reach as far as the borders do. The borders stay under it as well where they cast what a wider shadow
/// wouldn't be: without a fill, or past the edge of one that isn't opaque, with other widths by side or with dashes (alone, where they
/// aren't opaque: they would show twice).
fn borders_over(cx: &mut Cx, node: &mut JsonMap<String, Value>) -> Vec<Value> {
    use super::symbols::weight;
    const OWN: [&str; 4] = ["strokes", "strokeWeight", "strokeAlign", "individualStrokeWeights"];
    let list = |m: &JsonMap<String, Value>, k: &str| m.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let shows = |v: &Value| v.get("visible").and_then(Value::as_bool) != Some(false);
    let has = |ty: &str| list(node, "effects").iter().any(|e| shows(e) && e.get("type").and_then(Value::as_str) == Some(ty));
    let mut runs = list(node, super::style::MORE_BORDERS);
    if list(node, "strokes").iter().any(shows) {
        runs.insert(0, Value::Object(OWN.iter().filter_map(|k| Some(((*k).to_string(), node.get(*k)?.clone()))).collect()));
    }
    let solid = |p: &Value| {
        let zero = |v: Option<&Value>| v.and_then(Value::as_f64) == Some(0.0);
        shows(p) && !zero(p.get("opacity")) && !zero(p.get("color").and_then(|c| c.get("a")))
    };
    let opaque = |p: &Value| {
        let whole = |v: Option<&Value>| v.and_then(Value::as_f64).is_none_or(|v| v >= 1.0);
        p.get("type").and_then(Value::as_str) == Some("SOLID") && whole(p.get("opacity")) && whole(p.get("color").and_then(|c| c.get("a")))
    };
    let past = |r: &Value| {
        let w = r.get("strokeWeight").and_then(Value::as_f64).unwrap_or(0.0);
        match r.get("strokeAlign").and_then(Value::as_str) {
            Some("INSIDE") => 0.0,
            Some("OUTSIDE") => w,
            _ => w / 2.0,
        }
    };
    let reach = runs.iter().map(past).fold(0.0, f64::max);
    // A text's other runs have fills of their own.
    let of_runs = || node.get("styleOverrideTable").and_then(Value::as_object).into_iter().flat_map(|t| t.values());
    let fills = || list(node, "fills").into_iter().chain(of_runs().filter_map(|r| r.get("fills")?.as_array()).flatten().cloned());
    let all_round = |r: &Value| {
        let sides = r.get("individualStrokeWeights").and_then(Value::as_object);
        sides.is_none_or(|s| s.values().all(|w| Some(w) == r.get("strokeWeight")))
    };
    // Past the edge a wider shadow is what the borders cast only under an opaque fill, and where they are as wide on every side.
    let even = || fills().any(|f| shows(&f) && opaque(&f)) && runs.iter().all(all_round);
    let dashed = node.get("strokeDashes").and_then(Value::as_array).is_some_and(|d| !d.is_empty());
    let bare = has("DROP_SHADOW") && (!fills().any(|f| solid(&f)) || reach > 0.0 && (dashed || !even()));
    // Drawn under it and over it, one that isn't opaque would show twice.
    let twice = || runs.iter().filter_map(|r| r.get("strokes")?.as_array()).flatten().any(|p| shows(p) && !opaque(p));
    if runs.is_empty() || has("LAYER_BLUR") || bare && twice() {
        return Vec::new();
    }
    // All of them or none: with the copy left under them, the group of what is clipped and the one that fades.
    let operands = node.get("children").filter(|_| node.get("type").and_then(Value::as_str) == Some("BOOLEAN_OPERATION"));
    let own = 1 + operands.map_or(0, |k| layers_in(k, 0));
    let fades = node.get("opacity").and_then(Value::as_f64).is_some_and(|o| o.is_finite() && o < 1.0);
    let layers = own * (1 + runs.len()) + 1 + usize::from(fades);
    let work = weight(&Value::Object(node.clone()), 0).saturating_mul(runs.len() as u64);
    // Several that stay under it as well are copies there too, which `bordered` makes and counts.
    let (under, again) = if bare && runs.len() > 1 { (own * (1 + runs.len()) + 1, work) } else { (0, 0) };
    if cx.nodes.saturating_add(layers + under) > cx.max_nodes || work.saturating_add(again) > cx.work_left() {
        cx.warn("borders of masks past the layers and work the import handles stay under what the masks clip");
        return Vec::new();
    }
    cx.nodes += layers;
    cx.work += work;
    let mut over = node.clone();
    over.insert(super::style::MORE_BORDERS.into(), Value::Array(runs));
    if !bare {
        for k in OWN.iter().copied().chain([super::style::MORE_BORDERS]) {
            node.remove(k);
        }
        for e in node.get_mut("effects").and_then(Value::as_array_mut).into_iter().flatten() {
            if reach > 0.0 && e.get("type").and_then(Value::as_str) == Some("DROP_SHADOW") {
                e["spread"] = json!(e.get("spread").and_then(Value::as_f64).unwrap_or(0.0) + reach);
            }
        }
    }
    border_copies(&mut over)
}

/// A text layer whose string is a binary property list (Sketch 43–47).
fn is_archived_text(l: &Value) -> bool {
    l.get("attributedString").is_some_and(|a| a.get("archivedAttributedString").is_some())
}

/// The child layers of a page or layer.
pub(crate) fn layers(l: &Value) -> &[Value] {
    l.get("layers").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn str_field<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}
