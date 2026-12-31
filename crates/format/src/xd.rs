//! Import of Adobe XD (`.xd`) files (best effort).
//!
//! Adobe publishes no specification of the file. This reader is written from what XD files
//! published under open licences show (the MIT-licensed design files in public repositories,
//! unpacked and read as data) and from the public XD plug-in API reference
//! (developer.adobe.com/xd/uxp/develop/reference: Text, Rectangle, ImageFill, Shadow, Blur,
//! Color, Group, Matrix) for what the values mean. No other implementation was read.
//!
//! An `.xd` file is a ZIP archive. `mimetype` names the project type, `manifest` (JSON) lists the
//! artboards under `artwork` with their bounds (`uxdesign#bounds`) and the folder each one's
//! layers are in (`artwork/<folder>/graphics/graphicContent.agc`, JSON); `pasteboard` holds the
//! layers outside artboards. `resources/graphics/graphicContent.agc` holds what layers refer to
//! by id (gradients, clip paths) and `resources/<uid>` the image files. Layers are `shape` (a
//! `rect`, `circle`, `line` or SVG `path`), `text` and `group`, each with a 2D affine
//! `transform` into its parent's space; an artboard's layers are in document coordinates.
//!
//! Prototype links are in `interactions/interactions.json`: under `interactions`, each layer's
//! (or artboard's) `id` lists its links, each a trigger (`triggerEvent`: `tap`, `drag`, `time`,
//! ...), an action (`action`: `artboard-transition`, `auto-animate`, `previous-artboard`, `overlay`, ...) and
//! its `properties` (the `destination` artboard's id, the `transition` with its `duration` and a
//! time link's `delay` in seconds, and `easing`). The fields may sit directly on a link or under
//! `data` (or `data.interaction`), and the trigger, action and transition may be objects with a
//! `type`, as the plug-in API's `interactions` module shows them (its trigger's `delay` is in ms);
//! all of those are read. `homeArtboard` names where the
//! prototype starts; without one, as in XD, the first artboard is home. Tap, drag and time links
//! that go to an artboard become On click, On drag and After delay → Navigate to, Previous
//! artboard becomes Back; anything else is reported and skipped.
//!
//! The asset panel is `resources.meta.ux.documentLibrary.elements` in the resources member: each
//! element has an `id`, an optional `name`, a `type` (`application/vnd.adobe.element.color+dcx`,
//! `…characterstyle+dcx`, …) and its value under `content.data`. Older files list colours alone
//! under `resources.meta.ux.colorSwatches`. Colours become colour styles and character styles
//! text styles. XD keeps no reference from a text layer to a character style: a text uses the
//! style whose font, size, character spacing and line spacing it has, as XD's own panel shows
//! it, so such texts are linked to the style, unless several styles share those values.
//!
//! The layers map onto the REST API file JSON shape and the REST importer builds the document,
//! as for `.sketch` files, so the import shares its budgets and import report. All artboards land
//! on one page, as frames. Anything not understood is skipped with a warning; malformed input
//! never panics.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::Document;
use figcraft_doc::geom::kurbo::PathEl;
use figcraft_doc::geom::{Affine, BezPath, Point, Shape};
use serde_json::{Map, Value, json};

use crate::FormatError;

#[cfg(test)]
mod tests;

/// What `mimetype` starts with in an XD file.
const MIME: &[u8] = b"application/vnd.adobe.sparkler.project";
const MAX_ENTRIES: u64 = 100_000;
/// Most bytes all members read may expand to together, and most one JSON member may.
const MAX_TOTAL: u64 = 1 << 30;
const MAX_JSON: u64 = 256 << 20;
/// Most JSON values (containers and members) all parsed members may hold together.
const MAX_JSON_VALUES: usize = 4_000_000;
/// The note on an import that left a part of the file out because of [`MAX_JSON_VALUES`], so a
/// caller can refuse to write the partial document over the file.
pub const OVER_BUDGET_NOTE: &str = "parts of the file were left out: its JSON structure exceeds the import value budget";
const MAX_NOTES: usize = 100;
/// Longest SVG path data read for one shape.
const MAX_PATH: usize = 4 << 20;
/// Most prototype links read from one layer.
const MAX_LINKS: usize = 64;
/// Longest transition or delay kept (ms).
const MAX_MS: f64 = 60_000.0;
/// Most colours and character styles imported. The styles reach the REST importer as its
/// `styleDefinitions` list, and its list reader (`rest::props::list`, `MAX_LIST`) takes at most
/// 256 entries of any list, below its own `MAX_STYLES`; stopping here instead lets the import
/// say that styles were left out.
const MAX_ASSETS: usize = 256;
const COLOR_ASSET: &str = "application/vnd.adobe.element.color+dcx";
const TEXT_ASSET: &str = "application/vnd.adobe.element.characterstyle+dcx";
/// Point and auto-height text is anchored at its first baseline; the import places its top this share of the font
/// size above it. The editor measures the real ascent when fonts are at hand and moves the text by
/// the difference (`figcraft_engine`'s XD load).
pub const POINT_ASCENT: f64 = 0.8;

/// Read the `.xd` file `bytes` into a document named `name`, with notes on what was left out.
pub fn import(bytes: &[u8], name: &str) -> Result<(Document, Vec<String>), FormatError> {
    let limits = craft_zip::Limits { max_entries: MAX_ENTRIES, max_total_bytes: MAX_TOTAL };
    let mut zip = craft_zip::Archive::open(bytes, limits).map_err(|e| corrupt(format!("not an XD file ({e})")))?;
    if !zip.read("mimetype", 256).ok().flatten().is_some_and(|m| m.starts_with(MIME)) {
        return Err(corrupt("not an XD file (no XD project type in `mimetype`)"));
    }
    let mut json_values = JsonBudget { left: MAX_JSON_VALUES, exceeded: false };
    let manifest = read_json(&mut zip, "manifest", &mut json_values)?.ok_or_else(|| corrupt("the file has no `manifest`"))?;
    let mut warnings = Vec::new();
    let resources = match read_json(&mut zip, "resources/graphics/graphicContent.agc", &mut json_values) {
        Ok(found) => found.unwrap_or(Value::Null),
        Err(e) => {
            warnings.push(format!("the shared colors, gradients, clip paths and text styles were skipped ({e})"));
            Value::Null
        }
    };
    let interactions = read_json(&mut zip, "interactions/interactions.json", &mut json_values);
    let unread_links = interactions.as_ref().err().map(ToString::to_string);
    // A links file that isn't JSON, isn't an object (even `null`), or whose `interactions` isn't one, is damaged.
    let mut damaged_links = !matches!(interactions, Ok(None | Some(Value::Object(_))));
    let interactions = interactions.ok().flatten().unwrap_or(Value::Null);
    damaged_links |= !interactions.get("interactions").is_none_or(Value::is_object);
    let no_links = Map::new();
    let max_nodes = crate::fig::layer_budget(bytes.len());
    let mut cx = Cx {
        resources: &resources,
        warnings,
        seen: BTreeSet::new(),
        ids: 0,
        nodes: 0,
        max_nodes,
        links: interactions.get("interactions").and_then(Value::as_object).unwrap_or(&no_links),
        sources: Vec::new(),
        boards: BTreeMap::new(),
        board_order: Vec::new(),
        text_styles: BTreeMap::new(),
    };
    if let Some(e) = unread_links {
        cx.warn(format!("prototype links were not imported: their file could not be read ({e})"));
    } else if damaged_links {
        cx.warn("prototype links were not imported: their file is damaged");
    }
    let definitions = cx.assets();
    let artwork = list(&manifest, "children").iter().find(|c| str_of(c, "path") == Some("artwork"));
    let mut layers = Vec::new();
    for entry in artwork.map_or(&[][..], |a| list(a, "children")) {
        let Some(folder) = str_of(entry, "path").filter(|p| is_safe_name(p)) else {
            cx.warn("artboards with an unreadable folder name were skipped");
            continue;
        };
        let agc = match read_json(&mut zip, &format!("artwork/{folder}/graphics/graphicContent.agc"), &mut json_values) {
            Ok(Some(agc)) => agc,
            _ => {
                cx.warn("artboards whose layers are missing or damaged were skipped");
                continue;
            }
        };
        if folder == "pasteboard" {
            layers.extend(list(&agc, "children").iter().filter_map(|c| cx.node(c, Affine::IDENTITY)));
        } else {
            layers.extend(cx.artboard(entry, &agc));
        }
    }
    let starts = cx.prototype(&interactions, &mut layers);
    let page = json!({"id": "0:1", "name": "Page 1", "type": "CANVAS", "children": layers, "flowStartingPoints": starts});
    let json = json!({"name": name, "document": {"id": "0:0", "type": "DOCUMENT", "children": [page]}, "styleDefinitions": definitions});
    let zip = RefCell::new(zip);
    let image_max = figcraft_doc::ImageData::MAX_BYTES;
    let images = |uid: &str| is_safe_name(uid).then(|| zip.borrow_mut().read(&format!("resources/{uid}"), image_max).ok().flatten()).flatten();
    let (doc, more) = crate::rest::import_with_networks_plain(&json, &images, Vec::new(), max_nodes)?;
    let mut warnings = cx.warnings;
    warnings.extend(more);
    // Past `MAX_NOTES` too: this one decides whether the file may be written over.
    if json_values.exceeded {
        warnings.push(OVER_BUDGET_NOTE.to_string());
    }
    Ok((doc, warnings))
}

/// The mapping's state while walking the file.
struct Cx<'a> {
    /// `resources/graphics/graphicContent.agc`: gradients and clip paths by id.
    resources: &'a Value,
    warnings: Vec<String>,
    seen: BTreeSet<String>,
    /// REST ids handed out, and layers mapped so far against the most the file may give.
    ids: u64,
    nodes: usize,
    max_nodes: usize,
    /// `interactions/interactions.json`'s links by the id of the layer they start from.
    links: &'a Map<String, Value>,
    /// The REST id and XD id of each layer mapped so far that has links.
    sources: Vec<(String, String)>,
    /// Artboards by their XD ids (the manifest's, the folder's and the layers file's): REST id
    /// and name; and their REST ids in the file's order.
    boards: BTreeMap<String, (String, String)>,
    board_order: Vec<String>,
    /// The character styles' ids by their typography; `None` where several styles share it, as
    /// which of them a text uses can't be told.
    text_styles: BTreeMap<Typography, Option<String>>,
}

/// What a character style sets and a text layer is matched on: family, style, size, character
/// spacing (thousandths of the size) and line spacing (pixels, 0 the font's own), the numbers in
/// thousandths so equal values compare equal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Typography {
    family: String,
    style: String,
    size: i64,
    spacing: i64,
    line: i64,
}

impl Typography {
    fn new(family: &str, style: Option<&str>, size: f64, spacing: Option<f64>, line: Option<f64>) -> Self {
        let milli = |v: f64| (v * 1000.0).round().clamp(-1e15, 1e15) as i64;
        Typography {
            family: clip(family),
            style: clip(style.unwrap_or("Regular")),
            size: milli(size),
            spacing: milli(spacing.unwrap_or(0.0)),
            line: milli(line.filter(|l| *l > 0.0).unwrap_or(0.0)),
        }
    }
}

impl Cx<'_> {
    fn warn(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.seen.len() <= MAX_NOTES && self.seen.insert(msg.clone()) {
            self.warnings.push(if self.seen.len() > MAX_NOTES { "more notes were left out".into() } else { msg });
        }
    }

    fn id(&mut self) -> String {
        self.ids += 1;
        format!("1:{}", self.ids)
    }

    /// The REST `styleDefinitions` of the asset panel's colours and character styles, in its
    /// order, noting each character style's typography for the text layers that use it.
    fn assets(&mut self) -> Vec<Value> {
        let ux = self.resources.get("resources").and_then(|r| r.get("meta")).and_then(|m| m.get("ux")).unwrap_or(&Value::Null);
        let library = ux.get("documentLibrary").map_or(&[][..], |l| list(l, "elements"));
        let mut out = Vec::new();
        let mut skipped = BTreeSet::new();
        let too_many = format!("the asset panel has more than {MAX_ASSETS} colours and character styles; the rest were skipped");
        for (i, e) in library.iter().enumerate() {
            let kind = str_of(e, "type");
            let data = e.get("content").map(|c| c.get("data").unwrap_or(c)).unwrap_or(&Value::Null);
            if matches!(kind, Some(COLOR_ASSET | TEXT_ASSET)) && out.len() == MAX_ASSETS {
                self.warn(too_many.as_str());
                // A skipped character style still makes an imported one with its typography
                // ambiguous: a text with that typography may use either.
                let typo = (kind == Some(TEXT_ASSET)).then(|| text_typography(data)).flatten();
                if let Some(id) = typo.and_then(|(t, _)| self.text_styles.get_mut(&t)) {
                    *id = None;
                }
                continue;
            }
            let name = str_of(e, "name").map(str::trim).filter(|n| !n.is_empty()).map(clip);
            let def = match kind {
                Some(COLOR_ASSET) => color_asset(&format!("xd-color-{i}"), name, data),
                Some(TEXT_ASSET) => self.text_asset(&format!("xd-text-{i}"), name, data),
                Some(other) => {
                    let kind = other.trim_start_matches("application/vnd.adobe.element.").trim_end_matches("+dcx");
                    skipped.insert(clip(kind));
                    continue;
                }
                None => None,
            };
            match def {
                Some(d) => out.push(d),
                None => self.warn("asset panel entries without a readable value were skipped"),
            }
        }
        // Files from before the document library list their colours alone.
        let swatches = if library.is_empty() { list(ux, "colorSwatches") } else { &[] };
        for (i, c) in swatches.iter().enumerate() {
            if out.len() == MAX_ASSETS {
                self.warn(too_many.as_str());
                break;
            }
            let c = c.get("color").unwrap_or(c);
            match color_asset(&format!("xd-swatch-{i}"), None, c) {
                Some(d) => out.push(d),
                None => self.warn("asset panel entries without a readable value were skipped"),
            }
        }
        for kind in skipped {
            self.warn(format!("{kind} assets are not supported and were skipped"));
        }
        out
    }

    /// A character style asset as a text style definition (its colour, if any, is left to the
    /// layers, as text styles hold none).
    fn text_asset(&mut self, id: &str, name: Option<String>, data: &Value) -> Option<Value> {
        let (typo, d) = text_typography(data)?;
        let family = str_of(d, "fontFamily")?;
        let size = num(d, "fontSize")?;
        let style = str_of(d, "fontStyle");
        let (spacing, line) = (num(d, "charSpacing"), num(d, "lineSpacing"));
        let mut s = Map::new();
        s.insert("fontFamily".into(), clip(family).into());
        if let Some(v) = style {
            s.insert("fontStyle".into(), clip(v).into());
        }
        if let Some(v) = str_of(d, "postscriptName").or_else(|| str_of(d, "postScriptName")) {
            s.insert("fontPostScriptName".into(), clip(v).into());
        }
        s.insert("fontSize".into(), size.into());
        spacing_style(&mut s, size, spacing, line);
        let name = name.unwrap_or_else(|| format!("{} {} {}", typo.family, typo.style, size));
        self.text_styles.entry(typo).and_modify(|e| *e = None).or_insert_with(|| Some(id.to_string()));
        Some(json!({"id": id, "name": name, "styleType": "TEXT", "node": {"type": "TEXT", "characters": "", "style": s}}))
    }

    /// The frame of an artboard: its bounds from the manifest entry, its layers from `agc`.
    fn artboard(&mut self, entry: &Value, agc: &Value) -> Option<Value> {
        let board = list(agc, "children").iter().find(|c| str_of(c, "type") == Some("artboard"))?;
        let bounds = entry.get("uxdesign#bounds").or_else(|| {
            let id = board.get("artboard").and_then(|a| str_of(a, "ref"))?;
            self.resources.get("artboards")?.get(id)
        });
        let Some((x, y, w, h)) = bounds.and_then(|b| Some((num(b, "x")?, num(b, "y")?, num(b, "width")?, num(b, "height")?))) else {
            self.warn("artboards without bounds were skipped");
            return None;
        };
        // An artboard's layers are in document coordinates; the frame's children are in its own.
        let inside = Affine::translate((-x, -y));
        let kids = board.get("artboard").map_or(&[][..], |a| list(a, "children"));
        let children: Vec<Value> = kids.iter().filter_map(|c| self.node(c, inside)).collect();
        let style = board.get("style");
        let id = self.id();
        let name = clip(str_of(entry, "name").unwrap_or("Artboard"));
        // Links name an artboard by its id; which of these a file uses isn't certain, so all count.
        let folder = str_of(entry, "path").map(|p| p.strip_prefix("artboard-").unwrap_or(p));
        for xd in [str_of(entry, "id"), folder, str_of(board, "id")].into_iter().flatten() {
            self.boards.entry(xd.to_string()).or_insert_with(|| (id.clone(), name.clone()));
            if self.links.contains_key(xd) && !self.sources.iter().any(|(r, _)| *r == id) {
                self.sources.push((id.clone(), xd.to_string()));
            }
        }
        self.board_order.push(id.clone());
        Some(json!({
            "id": id,
            "name": name,
            "type": "FRAME",
            "relativeTransform": rows(Affine::translate((x, y))),
            "size": {"x": w, "y": h},
            "fills": style.and_then(|s| s.get("fill")).and_then(|f| self.paint(f, (w, h))).into_iter().collect::<Vec<_>>(),
            "clipsContent": true,
            "children": children,
        }))
    }

    /// One layer, with `parent` taking its parent's space to the enclosing frame's. (Nesting is
    /// bounded by the JSON reader's own depth limit: clip paths add only shapes.)
    fn node(&mut self, j: &Value, parent: Affine) -> Option<Value> {
        if self.nodes >= self.max_nodes {
            self.warn("the file has more layers than the import handles; the rest were skipped");
            return None;
        }
        self.nodes += 1;
        let m = parent * transform(j.get("transform"));
        let mut out = match str_of(j, "type")? {
            "shape" => self.shape(j, m)?,
            "text" => self.text(j, m)?,
            "group" => self.group(j, m)?,
            other => {
                self.warn(format!("{} layers are not supported and were skipped", clip(other)));
                return None;
            }
        };
        let style = j.get("style");
        let id = self.id();
        if let Some(xd) = str_of(j, "id").filter(|x| self.links.contains_key(*x)) {
            self.sources.push((id.clone(), xd.to_string()));
        }
        out.insert("id".into(), id.into());
        if let Some(n) = str_of(j, "name") {
            out.insert("name".into(), clip(n).into());
        }
        if let Some(o) = style.and_then(|s| num(s, "opacity")) {
            out.insert("opacity".into(), o.clamp(0.0, 1.0).into());
        }
        if j.get("visible").and_then(Value::as_bool) == Some(false) {
            out.insert("visible".into(), false.into());
        }
        self.effects(style, &mut out);
        Some(Value::Object(out))
    }

    fn shape(&mut self, j: &Value, m: Affine) -> Option<Map<String, Value>> {
        let s = j.get("shape")?;
        let mut out = match str_of(s, "type")? {
            "rect" => {
                let (x, y) = (num(s, "x").unwrap_or(0.0), num(s, "y").unwrap_or(0.0));
                let mut o = placed("RECTANGLE", m * Affine::translate((x, y)), num(s, "width")?, num(s, "height")?);
                // The radii are top left, top right, bottom right, bottom left, as REST lists them.
                match s.get("r") {
                    Some(Value::Array(r)) if r.len() == 4 => {
                        o.insert("rectangleCornerRadii".into(), r.iter().map(|v| v.as_f64().unwrap_or(0.0).max(0.0)).collect::<Vec<_>>().into());
                    }
                    Some(r) if r.is_number() => {
                        o.insert("cornerRadius".into(), r.clone());
                    }
                    _ => {}
                }
                o
            }
            "circle" => {
                let r = num(s, "r")?.max(0.0);
                let (cx, cy) = (num(s, "cx").unwrap_or(r), num(s, "cy").unwrap_or(r));
                placed("ELLIPSE", m * Affine::translate((cx - r, cy - r)), 2.0 * r, 2.0 * r)
            }
            "line" => {
                let p = |k: &str| num(s, k).unwrap_or(0.0);
                self.vector(&format!("M{} {}L{} {}", p("x1"), p("y1"), p("x2"), p("y2")), m, None)?
            }
            "path" => self.vector(str_of(s, "path")?, m, j.get("style"))?,
            other => {
                self.warn(format!("{} shapes are not supported and were skipped", clip(other)));
                return None;
            }
        };
        self.paints(j.get("style"), &mut out);
        Some(out)
    }

    /// A vector layer from SVG path data in the layer's space, its box fitted to the path. Open
    /// outlines close when its `style` gives it a fill: XD fills them, and here only closed ones fill.
    fn vector(&mut self, d: &str, m: Affine, style: Option<&Value>) -> Option<Map<String, Value>> {
        let path = (d.len() <= MAX_PATH).then(|| figcraft_doc::geom::svg_path(d).ok()).flatten();
        let Some(mut path) = path.filter(|p| !p.elements().is_empty()) else {
            self.warn("shapes with invalid or oversized path data were skipped");
            return None;
        };
        let b = path.bounding_box();
        if ![b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()) {
            self.warn("shapes with invalid or oversized path data were skipped");
            return None;
        }
        // By the paint the import gives it: a skipped fill leaves the outline open.
        let mut shows = |k: &str| style.and_then(|s| s.get(k)).and_then(|p| self.paint(p, (b.width(), b.height()))).is_some();
        let (filled, stroked) = (shows("fill"), shows("stroke"));
        if filled {
            let (closed, new_edge) = close_outlines(&path);
            path = closed;
            if new_edge && stroked {
                self.warn("open paths with both a fill and a border were closed; the border runs along the closing edge too");
            }
        }
        path.apply_affine(Affine::translate((-b.x0, -b.y0)));
        let mut o = placed("VECTOR", m * Affine::translate((b.x0, b.y0)), b.width(), b.height());
        o.insert("fillGeometry".into(), json!([{"path": path.to_svg(), "windingRule": "NONZERO"}]));
        Some(o)
    }

    fn group(&mut self, j: &Value, m: Affine) -> Option<Map<String, Value>> {
        let kids = j.get("group").map_or(&[][..], |g| list(g, "children"));
        let mut children: Vec<Value> = kids.iter().filter_map(|c| self.node(c, m)).collect();
        // A clip path masks the group: the mask goes first, under the layers it shows.
        let clip_ref = j.get("style").and_then(|s| s.get("clipPath")).and_then(|c| str_of(c, "ref"));
        if let Some(r) = clip_ref {
            let resources = self.resources;
            let shapes = resources.get("resources").and_then(|r| r.get("clipPaths")).and_then(|c| c.get(r)).map_or(&[][..], |c| list(c, "children"));
            // Only plain shapes clip, so a clip path naming itself (or another one) can't recurse.
            if shapes.iter().any(|s| str_of(s, "type") != Some("shape")) {
                self.warn("clip paths made of anything but shapes were skipped");
            }
            let masks: Vec<Value> = shapes
                .iter()
                .filter(|s| str_of(s, "type") == Some("shape"))
                .filter_map(|s| self.node(s, m))
                .map(|mut s| {
                    // Only the outline clips: opaque, whatever the clip shape's own fill.
                    s["isMask"] = true.into();
                    s["name"] = "Clip".into();
                    s["fills"] = json!([{"type": "SOLID", "color": {"r": 0, "g": 0, "b": 0, "a": 1}}]);
                    s
                })
                .collect();
            if masks.is_empty() {
                self.warn("clipped groups whose clip shape is missing show unclipped");
            }
            children.splice(0..0, masks);
        }
        if children.is_empty() {
            return None;
        }
        let mut o = placed("GROUP", m, 0.0, 0.0);
        o.insert("children".into(), children.into());
        Some(o)
    }

    fn text(&mut self, j: &Value, m: Affine) -> Option<Map<String, Value>> {
        let t = j.get("text")?;
        let raw = str_of(t, "rawText").unwrap_or("");
        // The last paragraph ends with a `\n` the text doesn't show. Line breaks may be `\r`;
        // replaced one for one, so the ranges' lengths still fit.
        let characters = &raw.strip_suffix('\n').unwrap_or(raw).replace('\r', "\n");
        let style = j.get("style");
        let font = style.and_then(|s| s.get("font"));
        let attrs = style.and_then(|s| s.get("textAttributes"));
        let size = font.and_then(|f| num(f, "size")).filter(|s| *s > 0.0).unwrap_or(12.0);
        let align = match attrs.and_then(|a| str_of(a, "paragraphAlign")) {
            Some("center") => "CENTER",
            Some("right") => "RIGHT",
            _ => "LEFT",
        };
        let frame = t.get("frame");
        let area = frame.and_then(|f| Some((num(f, "width")?, num(f, "height"))));
        let lines: Vec<&Value> = list(t, "paragraphs").iter().flat_map(|p| list(p, "lines")).collect();
        let baseline = lines.first().and_then(|l| l.get(0)).and_then(|s| num(s, "y"));
        let lines_height = lines.len().max(1) as f64 * size * 1.2;
        let (at, w, h, resize) = match area {
            Some((w, Some(h))) => (m, w, h, "NONE"),
            // An auto-height box (`autoHeight`) has only its width; the editor measures its height
            // and puts its first baseline where XD drew it, as for point text.
            Some((w, None)) => (m * Affine::translate((0.0, baseline.map_or(0.0, |y| y - POINT_ASCENT * size))), w, lines_height, "HEIGHT"),
            None => {
                // Point text: the origin is the first baseline at the aligned edge. Its width is
                // what centred and right-aligned lines start left of that edge.
                let start = lines.iter().filter_map(|l| l.get(0)).filter_map(|s| num(s, "x")).fold(0.0_f64, f64::min);
                let guess = characters.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f64 * size * 0.55;
                let w = match align {
                    "CENTER" if start < 0.0 => -2.0 * start,
                    "RIGHT" if start < 0.0 => -start,
                    _ => guess,
                }
                .max(1.0);
                let left = match align {
                    "CENTER" => -w / 2.0,
                    "RIGHT" => -w,
                    _ => 0.0,
                };
                (m * Affine::translate((left, baseline.unwrap_or(0.0) - POINT_ASCENT * size)), w, lines_height, "WIDTH_AND_HEIGHT")
            }
        };
        let mut s = Map::new();
        if let Some(f) = font {
            for (from, to) in [("family", "fontFamily"), ("postscriptName", "fontPostScriptName"), ("style", "fontStyle")] {
                if let Some(v) = str_of(f, from) {
                    s.insert(to.into(), clip(v).into());
                }
            }
        }
        s.insert("fontSize".into(), size.into());
        s.insert("textAlignHorizontal".into(), align.into());
        s.insert("textAutoResize".into(), resize.into());
        let (spacing, line) = (attrs.and_then(|a| num(a, "letterSpacing")), attrs.and_then(|a| num(a, "lineHeight")));
        spacing_style(&mut s, size, spacing, line);
        let mut o = placed("TEXT", at, w, h);
        o.insert("characters".into(), characters.as_str().into());
        o.insert("style".into(), Value::Object(s));
        let ranges = j.get("meta").and_then(|m| m.get("ux")).map_or(&[][..], |u| list(u, "rangedStyles"));
        if !ranges.is_empty() {
            self.ranges(ranges, characters, size, &mut o);
        }
        // The character style with this text's typography, unless ranges set another.
        let family = font.and_then(|f| str_of(f, "family"));
        if let Some(family) = family.filter(|_| !self.text_styles.is_empty()) {
            let style = font.and_then(|f| str_of(f, "style"));
            let typo = Typography::new(family, style, size, spacing, line);
            let same = |r: &Value| {
                let size = num(r, "fontSize").filter(|s| *s > 0.0).unwrap_or(size);
                let spacing = num(r, "charSpacing").or(spacing);
                Typography::new(str_of(r, "fontFamily").unwrap_or(family), str_of(r, "fontStyle").or(style), size, spacing, line) == typo
            };
            if let Some(id) = self.text_styles.get(&typo).and_then(Option::as_ref).filter(|_| ranges.iter().all(same)) {
                o.insert("styles".into(), json!({"text": id}));
            }
        }
        self.paints(style, &mut o);
        Some(o)
    }

    /// Styled ranges of a text, as per-character style overrides (ranges count UTF-16 units).
    fn ranges(&mut self, ranges: &[Value], characters: &str, base_size: f64, o: &mut Map<String, Value>) {
        let units = characters.encode_utf16().count();
        let mut per_unit: Vec<u64> = Vec::with_capacity(units);
        let mut table = Map::new();
        for (i, r) in ranges.iter().enumerate() {
            let len = r.get("length").and_then(Value::as_u64).and_then(|l| usize::try_from(l).ok()).unwrap_or(0);
            let take = len.min(units - per_unit.len());
            let key = i as u64 + 1;
            per_unit.extend(std::iter::repeat_n(key, take));
            let mut s = Map::new();
            for (from, to) in [("fontFamily", "fontFamily"), ("fontStyle", "fontStyle"), ("postscriptName", "fontPostScriptName")] {
                if let Some(v) = str_of(r, from) {
                    s.insert(to.into(), clip(v).into());
                }
            }
            let size = num(r, "fontSize").filter(|s| *s > 0.0);
            if let Some(size) = size {
                s.insert("fontSize".into(), size.into());
            }
            if let Some(cs) = num(r, "charSpacing") {
                s.insert("letterSpacing".into(), (cs * size.unwrap_or(base_size) / 1000.0).into());
            }
            if let Some(argb) = r.get("fill").and_then(|f| f.get("value")).and_then(Value::as_u64) {
                s.insert("fills".into(), json!([{"type": "SOLID", "color": argb_color(argb)}]));
            }
            if r.get("underline").and_then(Value::as_bool) == Some(true) {
                s.insert("textDecoration".into(), "UNDERLINE".into());
            } else if r.get("strikethrough").and_then(Value::as_bool) == Some(true) {
                s.insert("textDecoration".into(), "STRIKETHROUGH".into());
            }
            match str_of(r, "textScript") {
                Some("superscript") => s.insert("opentypeFlags".into(), json!({"SUPS": 1})),
                Some("subscript") => s.insert("opentypeFlags".into(), json!({"SUBS": 1})),
                _ => None,
            };
            table.insert(key.to_string(), Value::Object(s));
            if per_unit.len() == units {
                break;
            }
        }
        o.insert("characterStyleOverrides".into(), per_unit.into());
        o.insert("styleOverrideTable".into(), Value::Object(table));
    }

    /// The layer's fill and stroke.
    fn paints(&mut self, style: Option<&Value>, o: &mut Map<String, Value>) {
        let size = o.get("size").and_then(|s| Some((num(s, "x")?, num(s, "y")?))).unwrap_or_default();
        let fill = style.and_then(|s| s.get("fill")).and_then(|f| self.paint(f, size));
        o.insert("fills".into(), fill.into_iter().collect::<Vec<_>>().into());
        let stroke = style.and_then(|s| s.get("stroke"));
        if let Some(p) = stroke.and_then(|s| self.paint(s, size)) {
            let s = stroke.unwrap_or(&Value::Null);
            o.insert("strokes".into(), json!([p]));
            o.insert("strokeWeight".into(), num(s, "width").unwrap_or(1.0).max(0.0).into());
            let align = match str_of(s, "align") {
                Some("inside") => "INSIDE",
                Some("outside") => "OUTSIDE",
                _ => "CENTER",
            };
            o.insert("strokeAlign".into(), align.into());
        }
    }

    /// An XD fill as a REST paint, on a layer of `size`.
    fn paint(&mut self, p: &Value, size: (f64, f64)) -> Option<Value> {
        match str_of(p, "type")? {
            "none" => None,
            "solid" => Some(json!({"type": "SOLID", "color": color(p.get("color")?)})),
            "gradient" => {
                let g = p.get("gradient")?;
                // The stops are in the shared resources, or in the layer itself.
                let shared = str_of(g, "ref").and_then(|r| self.resources.get("resources")?.get("gradients")?.get(r));
                let def = shared.or_else(|| g.get("meta")?.get("ux")?.get("gradientResources"));
                if def.and_then(|d| str_of(d, "type")) != Some("linear") {
                    self.warn("gradients other than linear ones were skipped");
                    return None;
                }
                let stops: Vec<Value> = def
                    .map_or(&[][..], |d| list(d, "stops"))
                    .iter()
                    .filter_map(|s| Some(json!({"position": num(s, "offset")?.clamp(0.0, 1.0), "color": color(s.get("color")?)})))
                    .collect();
                // The ends are shares of the layer's box, as REST handles are.
                let at = |x: &str, y: &str| json!({"x": num(g, x).unwrap_or(0.0), "y": num(g, y).unwrap_or(0.0)});
                Some(json!({"type": "GRADIENT_LINEAR", "gradientHandlePositions": [at("x1", "y1"), at("x2", "y2")], "gradientStops": stops}))
            }
            "pattern" => {
                let pattern = p.get("pattern").unwrap_or(&Value::Null);
                let ux = pattern.get("meta").and_then(|m| m.get("ux")).unwrap_or(&Value::Null);
                let Some(uid) = str_of(ux, "uid").filter(|u| is_safe_name(u)) else {
                    self.warn("image fills without an image in the file were skipped");
                    return None;
                };
                Some(match crop(pattern, ux, size) {
                    Some(t) => json!({"type": "IMAGE", "imageRef": uid, "scaleMode": "STRETCH", "imageTransform": rows(t)}),
                    None => json!({"type": "IMAGE", "imageRef": uid, "scaleMode": "FILL"}),
                })
            }
            other => {
                self.warn(format!("{} fills are not supported and were skipped", clip(other)));
                None
            }
        }
    }

    /// The layer's shadows and blurs (a background blur's fill opacity scales the fills).
    fn effects(&mut self, style: Option<&Value>, o: &mut Map<String, Value>) {
        let mut out = Vec::new();
        for f in style.map_or(&[][..], |s| list(s, "filters")) {
            let params = f.get("params").unwrap_or(&Value::Null);
            match str_of(f, "type") {
                Some("dropShadow") => out.extend(list(params, "dropShadows").iter().map(|d| {
                    json!({
                        "type": "DROP_SHADOW",
                        "offset": {"x": num(d, "dx").unwrap_or(0.0), "y": num(d, "dy").unwrap_or(0.0)},
                        "radius": num(d, "r").unwrap_or(0.0).max(0.0),
                        "color": d.get("color").map_or_else(|| json!({"r": 0, "g": 0, "b": 0, "a": 0.25}), color),
                    })
                })),
                Some("uxdesign#blur") => {
                    let background = params.get("backgroundEffect").and_then(Value::as_bool) == Some(true);
                    if background {
                        if num(params, "brightnessAmount").unwrap_or(0.0) != 0.0 {
                            self.warn("background blur brightness was not imported");
                        }
                        let opacity = num(params, "fillOpacity").unwrap_or(1.0).clamp(0.0, 1.0);
                        for fill in o.get_mut("fills").and_then(Value::as_array_mut).into_iter().flatten() {
                            fill["opacity"] = opacity.into();
                        }
                    }
                    let kind = if background { "BACKGROUND_BLUR" } else { "LAYER_BLUR" };
                    out.push(json!({"type": kind, "radius": num(params, "blurAmount").unwrap_or(0.0).max(0.0)}));
                }
                Some(other) => self.warn(format!("{} effects are not supported and were skipped", clip(other))),
                None => {}
            }
        }
        if !out.is_empty() {
            o.insert("effects".into(), out.into());
        }
    }

    /// Put the prototype links on the mapped `layers` and return the page's flow starting points:
    /// the home artboard, when the file names one or has links.
    fn prototype(&mut self, interactions: &Value, layers: &mut [Value]) -> Vec<Value> {
        let mut by_layer: BTreeMap<String, Value> = BTreeMap::new();
        let mut read: BTreeSet<String> = BTreeSet::new();
        for (rest, xd) in std::mem::take(&mut self.sources) {
            let entry = self.links.get(&xd);
            if entry.is_some_and(|e| !e.is_array()) {
                self.warn("prototype links that aren't a list were skipped");
            }
            read.insert(xd);
            let links = entry.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            if links.len() > MAX_LINKS {
                self.warn("layers with more prototype links than the import reads kept the first ones");
            }
            let mapped: Vec<Value> = links.iter().take(MAX_LINKS).filter_map(|l| self.link(l)).collect();
            if !mapped.is_empty() {
                by_layer.insert(rest, mapped.into());
            }
        }
        // Links whose layer isn't in the file, or wasn't imported, go nowhere: say so.
        let lost = self.links.iter().filter(|(xd, v)| !read.contains(*xd) && v.as_array().is_none_or(|l| !l.is_empty())).count();
        if lost > 0 {
            self.warn(format!("prototype links on {lost} layer(s) that weren't imported were skipped"));
        }
        let linked = !by_layer.is_empty();
        if linked {
            // On a work list: layers nest as deep as the JSON reader allows.
            let mut stack: Vec<&mut Value> = layers.iter_mut().collect();
            while let Some(v) = stack.pop() {
                if let Some(links) = str_of(v, "id").and_then(|id| by_layer.remove(id)) {
                    v["interactions"] = links;
                }
                if let Some(Value::Array(kids)) = v.get_mut("children") {
                    stack.extend(kids.iter_mut());
                }
            }
        }
        // `homeArtboard` names one artboard by its id (or an object with its `id`).
        let named = interactions.get("homeArtboard").and_then(|h| h.as_str().or_else(|| str_of(h, "id")));
        let home = named.and_then(|h| self.boards.get(h)).map(|(id, name)| (id.clone(), name.clone()));
        if named.is_some() && home.is_none() {
            self.warn("the prototype's home artboard isn't in the file; the first artboard is home");
        }
        let home = home.or_else(|| {
            let first = self.board_order.first().filter(|_| linked || named.is_some())?;
            self.boards.values().find(|(id, _)| id == first).cloned()
        });
        home.map(|(id, name)| json!({"nodeId": id, "name": name})).into_iter().collect()
    }

    /// One XD link as a REST interaction, or `None` (with a note) when FigCraft has no equivalent.
    fn link(&mut self, l: &Value) -> Option<Value> {
        if l.get("enabled").and_then(Value::as_bool) == Some(false) || l.get("valid").and_then(Value::as_bool) == Some(false) {
            return None;
        }
        let data = l.get("data").filter(|d| d.is_object());
        let rec = data.and_then(|d| d.get("interaction")).filter(|d| d.is_object()).or(data).unwrap_or(l);
        // Plain names, or objects with a `type` (as the plug-in API shows them).
        let kind = |k: &str| rec.get(k).and_then(|v| v.as_str().or_else(|| str_of(v, "type")));
        let props = rec.get("properties").or_else(|| rec.get("action")).filter(|p| p.is_object()).unwrap_or(&Value::Null);
        let trigger = match kind("triggerEvent").or_else(|| kind("trigger")) {
            Some("tap" | "click") => json!({"type": "ON_CLICK"}),
            Some("drag") => json!({"type": "ON_DRAG"}),
            Some("time") => {
                // The archive keeps the delay in seconds on the link, the plug-in API in ms on its trigger.
                let ms = num(props, "delay").map(|s| s * 1000.0).or_else(|| rec.get("trigger").and_then(|t| num(t, "delay"))).unwrap_or(0.0);
                json!({"type": "AFTER_TIMEOUT", "timeout": ms.clamp(0.0, MAX_MS).round()})
            }
            Some(other) => {
                self.warn(format!("prototype links with {} triggers were skipped", clip(other)));
                return None;
            }
            None => {
                self.warn("prototype links without a trigger were skipped");
                return None;
            }
        };
        let action = match kind("action") {
            Some(a @ ("artboard-transition" | "auto-animate" | "transition" | "goToArtboard" | "autoAnimate")) => {
                let dest = props.get("destination").and_then(|d| d.as_str().or_else(|| str_of(d, "id")));
                let Some((dest, _)) = dest.and_then(|d| self.boards.get(d)) else {
                    self.warn("prototype links to artboards that aren't in the file were skipped");
                    return None;
                };
                let dest = dest.clone();
                let transition = self.transition(props, matches!(a, "autoAnimate" | "auto-animate"));
                let preserve = props.get("preserveScrollPosition").and_then(Value::as_bool).unwrap_or(false);
                json!({"type": "NODE", "destinationId": dest, "navigation": "NAVIGATE", "transition": transition, "preserveScrollPosition": preserve})
            }
            Some("goBack" | "goback" | "previousArtboard" | "previous-artboard" | "back") => json!({"type": "BACK"}),
            Some(other) => {
                self.warn(format!("prototype links with {} actions were skipped", clip(other)));
                return None;
            }
            None => {
                self.warn("prototype links without an action were skipped");
                return None;
            }
        };
        Some(json!({"trigger": trigger, "actions": [action]}))
    }

    /// A link's transition as a REST transition (`null` plays instantly). Its type is a name that
    /// may carry the direction (`slideLeft`), or an object with a `type` and the side the new
    /// artboard comes from (`fromSide`); its duration is in seconds.
    fn transition(&mut self, props: &Value, auto_animate: bool) -> Value {
        let t = props.get("transition");
        let field = |k: &str| t.filter(|t| t.is_object()).and_then(|t| t.get(k)).or_else(|| props.get(k));
        // Names in either spelling: `autoAnimate`, `auto-animate`, `slide-left`.
        let name = t.and_then(|t| t.as_str().or_else(|| str_of(t, "type"))).unwrap_or("").to_ascii_lowercase().replace('-', "");
        let side = field("fromSide").and_then(Value::as_str);
        let direction = match (side, name.as_str()) {
            (Some("L"), _) => "RIGHT",
            (Some("T"), _) => "BOTTOM",
            (Some("B"), _) => "TOP",
            (Some("R"), _) => "LEFT",
            (_, n) if n.ends_with("right") => "RIGHT",
            (_, n) if n.ends_with("up") || n.ends_with("top") => "TOP",
            (_, n) if n.ends_with("down") || n.ends_with("bottom") => "BOTTOM",
            _ => "LEFT",
        };
        let ty = if auto_animate || name.starts_with("autoanimate") {
            "SMART_ANIMATE"
        } else if name.starts_with("dissolve") {
            "DISSOLVE"
        } else if name.starts_with("slide") {
            "SLIDE_IN"
        } else if name.starts_with("push") {
            "PUSH"
        } else {
            if !name.is_empty() && name != "none" {
                self.warn("prototype transitions FigCraft doesn't have play instantly");
            }
            return Value::Null;
        };
        let seconds = field("duration").and_then(Value::as_f64).filter(|d| d.is_finite()).unwrap_or(0.3);
        // The closest of FigCraft's curves to each of XD's.
        let easing = match field("easing").and_then(Value::as_str) {
            Some("linear") => "LINEAR",
            Some("ease-in") => "EASE_IN",
            Some("ease-in-out") => "EASE_IN_AND_OUT",
            Some("wind-up") => "EASE_IN_BACK",
            Some("bounce") => "BOUNCY",
            Some("snap") => "QUICK",
            _ => "EASE_OUT",
        };
        json!({"type": ty, "direction": direction, "duration": (seconds * 1000.0).clamp(0.0, MAX_MS).round(), "easing": {"type": easing}})
    }
}

/// `path` with its open outlines closed, and whether that added an edge to any (one that ends where
/// it starts gains none).
fn close_outlines(path: &BezPath) -> (BezPath, bool) {
    let mut out = BezPath::new();
    let (mut start, mut new_edge) = (None, false);
    let mut close = |out: &mut BezPath, start: Option<Point>| {
        if let Some(end) = out.elements().last().and_then(PathEl::end_point) {
            new_edge |= Some(end) != start;
            out.close_path();
        }
    };
    for e in path.elements() {
        if let PathEl::MoveTo(p) = e {
            close(&mut out, start);
            start = Some(*p);
        }
        out.push(*e);
    }
    close(&mut out, start);
    (out, new_edge)
}

/// Where the box of a zoomed, moved or flipped image fill sits in its image (unit box to unit
/// image), or `None` when the image just covers the box. XD scales the image to cover the `w` × `h`
/// box, zooms it by `scale` around the box's centre and moves it by the offsets, which are shares of
/// the image's size before the zoom; `flipX` then mirrors the image where it stands (measured in XD,
/// #4280).
fn crop(pattern: &Value, ux: &Value, (w, h): (f64, f64)) -> Option<Affine> {
    let (scale, dx, dy) = (num(ux, "scale").unwrap_or(1.0), num(ux, "offsetX").unwrap_or(0.0), num(ux, "offsetY").unwrap_or(0.0));
    let flip = ux.get("flipX").and_then(Value::as_bool) == Some(true);
    if str_of(ux, "scaleBehavior") != Some("cover") || ((scale, dx, dy) == (1.0, 0.0, 0.0) && !flip) {
        return None;
    }
    let (iw, ih) = (num(pattern, "width")?, num(pattern, "height")?);
    if ![w, h, iw, ih, scale].iter().all(|v| *v > 0.0) {
        return None;
    }
    let cover = (w / iw).max(h / ih);
    let (cw, ch) = (iw * cover, ih * cover);
    let (zw, zh) = (cw * scale, ch * scale);
    let (x, y) = ((w - zw) / 2.0 + dx * cw, (h - zh) / 2.0 + dy * ch);
    let mut t = [w / zw, 0.0, 0.0, h / zh, -x / zw, -y / zh];
    if flip {
        (t[0], t[4]) = (-t[0], 1.0 - t[4]);
    }
    t.iter().all(|v| v.is_finite()).then(|| Affine::new(t))
}

/// Character spacing `spacing` (in thousandths of the font size) and line spacing `line` (the
/// distance between baselines in pixels; 0 is the font's own) into the REST type style `s`.
fn spacing_style(s: &mut Map<String, Value>, size: f64, spacing: Option<f64>, line: Option<f64>) {
    if let Some(ls) = spacing {
        s.insert("letterSpacing".into(), (ls * size / 1000.0).into());
    }
    if let Some(lh) = line.filter(|l| *l > 0.0) {
        s.insert("lineHeightPx".into(), lh.into());
        s.insert("lineHeightUnit".into(), "PIXELS".into());
    }
}

/// A REST layer of type `ty` at `at` (into the enclosing frame) with size `w` × `h`.
fn placed(ty: &str, at: Affine, w: f64, h: f64) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("type".into(), ty.into());
    o.insert("relativeTransform".into(), rows(at));
    o.insert("size".into(), json!({"x": w.max(0.0), "y": h.max(0.0)}));
    o
}

/// REST's `[[a, c, e], [b, d, f]]`.
fn rows(t: Affine) -> Value {
    let [a, b, c, d, e, f] = t.as_coeffs();
    json!([[a, c, e], [b, d, f]])
}

/// An XD `{a, b, c, d, tx, ty}` matrix; anything missing or not finite reads as no transform.
fn transform(t: Option<&Value>) -> Affine {
    let Some(t) = t else { return Affine::IDENTITY };
    let k = |key: &str, default: f64| t.get(key).map_or(Some(default), |v| v.as_f64().filter(|x| x.is_finite()));
    match (k("a", 1.0), k("b", 0.0), k("c", 0.0), k("d", 1.0), k("tx", 0.0), k("ty", 0.0)) {
        (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) => Affine::new([a, b, c, d, e, f]),
        _ => Affine::IDENTITY,
    }
}

/// An XD colour (`{mode, value: {r, g, b}, alpha?}`, channels 0–255) as a REST colour.
fn color(c: &Value) -> Value {
    let v = c.get("value").unwrap_or(&Value::Null);
    let ch = |k: &str| (num(v, k).unwrap_or(0.0) / 255.0).clamp(0.0, 1.0);
    json!({"r": ch("r"), "g": ch("g"), "b": ch("b"), "a": num(c, "alpha").unwrap_or(1.0).clamp(0.0, 1.0)})
}

/// A character style asset's typography and the object holding its values, if it names a family
/// and a positive size.
fn text_typography(data: &Value) -> Option<(Typography, &Value)> {
    let d = data.get("characterStyle").unwrap_or(data);
    let family = str_of(d, "fontFamily").filter(|f| !f.is_empty())?;
    let size = num(d, "fontSize").filter(|s| *s > 0.0)?;
    Some((Typography::new(family, str_of(d, "fontStyle"), size, num(d, "charSpacing"), num(d, "lineSpacing")), d))
}

/// A colour asset (an XD colour) as a colour style definition, named by its hex value when the
/// file gives it no name. Only RGB colours with all three channels are read.
fn color_asset(id: &str, name: Option<String>, c: &Value) -> Option<Value> {
    if c.get("mode").is_some_and(|m| m.as_str() != Some("RGB")) {
        return None;
    }
    let v = c.get("value")?;
    if !["r", "g", "b"].iter().all(|k| num(v, k).is_some()) || c.get("alpha").is_some_and(|a| a.as_f64().is_none()) {
        return None;
    }
    let rest = color(c);
    let name = name.unwrap_or_else(|| {
        let ch = |k: &str| (rest[k].as_f64().unwrap_or(0.0) * 255.0).round() as u8;
        format!("#{:02X}{:02X}{:02X}", ch("r"), ch("g"), ch("b"))
    });
    Some(json!({"id": id, "name": name, "styleType": "FILL", "node": {"fills": [{"type": "SOLID", "color": rest}]}}))
}

/// A colour packed as an ARGB integer (alpha in the high byte).
fn argb_color(v: u64) -> Value {
    let ch = |shift: u32| ((v >> shift) & 0xff) as f64 / 255.0;
    json!({"r": ch(16), "g": ch(8), "b": ch(0), "a": ch(24)})
}

/// The JSON values the members still to parse may hold, and whether one was refused for holding more.
struct JsonBudget {
    left: usize,
    exceeded: bool,
}

/// Read a JSON member, refusing it before serde builds its tree when it would take `budget` (the
/// import-wide one) below zero. Outside strings each container, comma and colon covers at least
/// one value or key, and the root counts one, so this overestimates; serde still checks the syntax.
fn read_json(zip: &mut craft_zip::Archive<'_>, name: &str, budget: &mut JsonBudget) -> Result<Option<Value>, FormatError> {
    let Some(bytes) = zip.read(name, MAX_JSON).map_err(|e| corrupt(e.to_string()))? else { return Ok(None) };
    let (mut count, mut quoted, mut escaped) = (1_usize, false, false);
    for &byte in &bytes {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else if byte == b'"' {
            quoted = true;
        } else if matches!(byte, b'[' | b'{' | b',' | b':') {
            count += 1;
        }
    }
    if count > budget.left {
        budget.exceeded = true;
        return Err(corrupt(format!("{name}: JSON structure exceeds import value budget")));
    }
    budget.left -= count;
    serde_json::from_slice(&bytes).map(Some).map_err(|e| corrupt(format!("{name}: {e}")))
}

/// A member or folder name made only of letters, digits, `-` and `_` (no path of its own).
fn is_safe_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn corrupt(msg: impl Into<String>) -> FormatError {
    FormatError::Corrupt(msg.into())
}

fn list<'v>(v: &'v Value, key: &str) -> &'v [Value] {
    v.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn str_of<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// Names and kinds from the file, cut to a length a note or layer name can hold.
fn clip(s: &str) -> String {
    s.chars().take(200).collect()
}
