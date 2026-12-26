//! What `node.create` makes beside plain layers: images, SVG files and component instances, at the
//! top or among `children`, and the names (`as`) later steps call the layers of its tree by.

use std::collections::HashSet;

use figcraft_color::{Color, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::Affine;
use serde_json::{Map, Value, json};

use crate::params::{get, num, num_or, opt_index, req_id, string};
use crate::{Result, Session, bad};

const CMD: &str = "node.create";

/// The parameters only some types take, with those types: on another they would do nothing.
const ONLY_FOR: &[(&str, &[&str])] = &[
    ("data", &["image", "svg"]),
    ("mode", &["image"]),
    ("color", &["svg"]),
    ("component", &["instance"]),
    ("properties", &["instance"]),
    ("overrides", &["instance"]),
];

/// Refuse a parameter type `t` doesn't take, and children in a layer made whole from its source.
pub(super) fn check_params(p: &Value, t: &str) -> Result<()> {
    let given = |k: &str| get(p, k).is_some_and(|v| !v.is_null());
    if let Some((k, types)) = ONLY_FOR.iter().find(|(k, types)| given(k) && !types.contains(&t)) {
        return Err(bad(CMD, format!("`{k}` is for type {}, not `{t}`", types.join(" or "))));
    }
    if matches!(t, "image" | "svg" | "instance") && given("children") {
        let instead = if t == "instance" { ": change its layers with `overrides`" } else { "" };
        return Err(bad(CMD, format!("type `{t}` takes no `children`{instead}")));
    }
    Ok(())
}

/// Whether `v` is a batch reference (`{"$step": n}` or `{"$ref": name}`) not yet replaced.
fn is_ref(v: &Value) -> bool {
    v.get("$step").is_some() || v.get("$ref").is_some()
}

/// The names (`as`) the layers of a `node.create` tree carry, each with its layer's place in the
/// result (`children/1/children/0`; empty for the layer itself). A name used twice is refused, and so
/// is a batch reference in place of a layer or of `children`: the names in it would only be known
/// once the steps before it ran, too late to check them against the others.
pub(crate) fn names(p: &Value) -> Result<Vec<(String, String)>> {
    fn walk<'a>(p: &'a Value, path: String, at: String, seen: &mut HashSet<&'a str>, out: &mut Vec<(String, String)>) -> Result<()> {
        let refuse = |why: String| bad(CMD, if at.is_empty() { why } else { format!("{at}: {why}") });
        if is_ref(p) {
            return Err(refuse("a reference can't stand for a whole layer: write out its params, with references among them".into()));
        }
        if p.get("children").is_some_and(is_ref) {
            return Err(refuse("a reference can't stand for `children`: list the layers, with references among their params".into()));
        }
        match p.get("as") {
            None | Some(Value::Null) => {}
            Some(Value::String(name)) if !name.is_empty() => {
                if !seen.insert(name) {
                    return Err(refuse(format!("`as` \"{name}\" names two layers")));
                }
                out.push((name.clone(), path.clone()));
            }
            Some(_) => return Err(refuse("`as` must be a name (a non-empty string)".into())),
        }
        for (i, kid) in p.get("children").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let (slash, dot) = if path.is_empty() { ("", "") } else { ("/", ".") };
            walk(kid, format!("{path}{slash}children/{i}"), format!("{at}{dot}children[{i}]"), seen, out)?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(p, String::new(), String::new(), &mut HashSet::new(), &mut out)?;
    Ok(out)
}

/// Whether a `node.create` tree reads a file: an image or SVG layer, or an image put into an
/// instance, given as a `path` (a vector's `path` is its outline). Callers that may not read files,
/// or ask first, check it before running the command.
pub fn reads_file(p: &Value) -> bool {
    any_source(p, &|source| source.is_string() || get(source, "path").is_some_and(|v| !v.is_null()))
}

/// Whether a `node.create` tree holds the bytes of an image or SVG as `data`.
pub(crate) fn carries_data(p: &Value) -> bool {
    any_source(p, &|source| get(source, "data").is_some())
}

/// Whether `test` holds for one of the objects in a `node.create` tree that name an image or SVG:
/// a layer of that type, or an instance override's `image` (a string there is a path). In a batch
/// step not yet run, a reference to an earlier step may stand for any of them, so it counts as one.
fn any_source(p: &Value, test: &dyn Fn(&Value) -> bool) -> bool {
    let of_type = get(p, "type").is_some_and(|t| is_ref(t) || t.as_str().is_some_and(|t| ["image", "svg"].iter().any(|x| t.eq_ignore_ascii_case(x))));
    let in_override = |o: &Value| is_ref(o) || get(o, "image").is_some_and(|i| is_ref(i) || test(i));
    is_ref(p)
        || (of_type && test(p))
        || get(p, "overrides").is_some_and(|all| is_ref(all) || all.as_object().is_some_and(|all| all.values().any(in_override)))
        || get(p, "children").is_some_and(|kids| is_ref(kids) || kids.as_array().is_some_and(|kids| kids.iter().any(|kid| any_source(kid, test))))
}

pub(super) fn scale_mode(p: &Value) -> Result<ImageScaleMode> {
    match get(p, "mode") {
        None | Some(Value::Null) => Ok(ImageScaleMode::Fill),
        Some(v) => match v.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("fill") => Ok(ImageScaleMode::Fill),
            Some("fit") => Ok(ImageScaleMode::Fit),
            Some("crop") => Ok(ImageScaleMode::Crop),
            Some("tile") => Ok(ImageScaleMode::Tile),
            _ => Err(bad(CMD, "mode: fill|fit|crop|tile")),
        },
    }
}

/// An image layer's paint and size: `width` and `height` as given, one of them keeping the image's
/// proportions, none its own size as `image.place` takes it.
pub(super) fn image(s: &mut Session, p: &Value) -> Result<(Paint, f64, f64)> {
    let mode = scale_mode(p)?;
    let bytes = super::image_bytes(CMD, p)?;
    let density = figcraft_format::pixel_density(&bytes);
    let (hash, iw, ih) = super::add_readable_image(s.doc_mut()?, bytes).map_err(|e| bad(CMD, e))?;
    let own = figcraft_format::placed_size(iw, ih, density, super::PLACED_IMAGE_MAX_SIDE);
    let (sx, sy) = super::vector_scale(num(p, "width"), num(p, "height"), own.0, own.1, "an image").map_err(|e| bad(CMD, e))?;
    Ok((Paint::image(hash, mode), own.0 * sx, own.1 * sy))
}

/// The file name of `path` without its extension: what a layer made from it is called.
fn stem(path: &str) -> Option<String> {
    std::path::Path::new(path).file_stem().and_then(std::ffi::OsStr::to_str).map(str::to_string)
}

/// An SVG file as a frame of editable layers, as `file.import` makes one, in its parent.
pub(super) fn svg(s: &mut Session, p: &Value) -> Result<Value> {
    let (parent, space) = super::parent_of(s, p, false)?;
    let index = opt_index(CMD, p, "index")?;
    let color = match get(p, "color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::params::color_of(v).ok_or_else(|| bad(CMD, "`color` must be a colour"))?),
    };
    let bytes = match string(p, "data") {
        // The SVG's own text needs no base64.
        Some(text) if text.trim_start().starts_with('<') => text.into_bytes(),
        _ => super::image_bytes(CMD, p)?,
    };
    let name = string(p, "name").or_else(|| string(p, "path").as_deref().and_then(stem)).unwrap_or_else(|| "SVG".into());
    let doc = s.doc_mut()?;
    let made = figcraft_svg::import_svg_with_notes(doc, &bytes, parent, 0.0, 0.0, &name).map_err(|e| bad(CMD, e.to_string()))?;
    let id = made.frame;
    let (w, h) = doc.get(id).map(|n| (n.width, n.height))?;
    let (sx, sy) = super::vector_scale(num(p, "width"), num(p, "height"), w, h, "an SVG").map_err(|e| bad(CMD, e))?;
    crate::cmd::arrange::scale_node(doc, id, sx)?;
    if (sx - sy).abs() > 1e-9 {
        crate::cmd::props::resize_node(doc, id, w * sx, h * sy)?;
    }
    if let Some(color) = color {
        recolour(doc, id, color)?;
    }
    place(doc, id, space, p, index)?;
    finish(s, id, p, Map::new(), made.notes)
}

/// Give every fill and stroke in `root` that shows one `color`, each keeping its own opacity.
/// Images stay, and so do masks, whose colours say what they hide.
fn recolour(doc: &mut Document, root: NodeId, color: Color) -> Result<()> {
    let mut masks = std::collections::BTreeSet::new();
    let solid = Paint::solid(color);
    for id in doc.subtree(root) {
        let n = doc.get_mut(id)?;
        // `subtree` lists a layer before what is in it.
        if n.is_mask || n.parent.is_some_and(|q| masks.contains(&q)) {
            masks.insert(id);
            continue;
        }
        let runs = match &mut n.kind {
            NodeKind::Text(t) => t.runs.iter_mut().filter_map(|r| r.style.fills.as_mut()).flatten().collect(),
            _ => Vec::new(),
        };
        for paint in n.fills.iter_mut().chain(&mut n.strokes).chain(runs).filter(|x| !matches!(x.kind, PaintKind::Image(_))) {
            paint.kind = solid.kind.clone();
            paint.opacity *= solid.opacity;
            paint.color_alpha = solid.color_alpha;
        }
    }
    Ok(())
}

/// An instance of a component with its `properties` and `overrides` set.
pub(super) fn instance(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::cmd::component;
    let (parent, space) = super::parent_of(s, p, false)?;
    let index = opt_index(CMD, p, "index")?;
    let main = req_id(CMD, p, "component")?;
    let main = component::main_of(s.doc()?, main).ok_or_else(|| bad(CMD, "`component` must be a component or component set"))?;
    let doc = s.doc_mut()?;
    let id = crate::components::create_instance(doc, main, parent, 0.0, 0.0)?;
    crate::library::count_inserted(doc, &[id]);
    if let Some(name) = string(p, "name") {
        let n = doc.get_mut(id)?;
        n.name = name;
        // The instance's own, so a rebuild (a variant switch, an edit to the main) keeps it.
        n.overrides.insert("name".into());
    }
    if let Some(v) = get(p, "properties").filter(|v| !v.is_null()) {
        component::set_props(s, &json!({"ids": [id], "properties": v}))?;
        // A variant switched to brings its own layers, which `overrides` may name.
        crate::components::sync_instance(s.doc_mut()?, id);
    }
    let mut warnings = Vec::new();
    match get(p, "overrides") {
        None | Some(Value::Null) => {}
        Some(Value::Object(all)) => {
            for (layer, changes) in all {
                let in_layer = |e: crate::EngineError| bad(CMD, format!("`overrides` \"{layer}\": {}", super::message(e)));
                let target = layer_named(s.doc()?, id, layer).map_err(in_layer)?;
                warnings.extend(override_layer(s, target, changes).map_err(in_layer)?);
            }
        }
        Some(_) => return Err(bad(CMD, "`overrides` must be an object: {layer name: {text?, fill?, image?, …}}")),
    }
    place(s.doc_mut()?, id, space, p, index)?;
    // Through the properties, so the size is the instance's own and a sync keeps it.
    let size: Map<String, Value> = ["width", "height"].iter().filter_map(|k| Some((k.to_string(), json!(num(p, k)?)))).collect();
    finish(s, id, p, size, warnings)
}

/// The one layer in instance `root` called `name`, or at the end of the path of names it is
/// (`Header/Title`).
fn layer_named(doc: &Document, root: NodeId, name: &str) -> Result<NodeId> {
    let called = |id: NodeId, n: &str| doc.node(id).is_some_and(|x| x.name == n);
    let inside: Vec<NodeId> = doc.subtree(root).into_iter().filter(|i| *i != root).collect();
    let mut found: Vec<NodeId> = inside.iter().copied().filter(|i| called(*i, name)).collect();
    if found.is_empty() && name.contains('/') {
        let at_path = |id: NodeId| {
            let mut cur = Some(id);
            name.rsplit('/').all(|part| {
                let here = cur.filter(|c| *c != root && called(*c, part));
                cur = here.and_then(|c| doc.node(c)).and_then(|n| n.parent);
                here.is_some()
            })
        };
        found = inside.iter().copied().filter(|i| at_path(*i)).collect();
    }
    match found[..] {
        [one] => Ok(one),
        [] => {
            let mut names: Vec<&str> = Vec::new();
            for n in inside.iter().filter_map(|i| doc.node(*i)) {
                if names.len() < 12 && !names.contains(&n.name.as_str()) {
                    names.push(&n.name);
                }
            }
            Err(bad(CMD, format!("the instance has no such layer (it has {})", names.join(", "))))
        }
        _ => Err(bad(CMD, format!("{} layers have this name: put the name of the layer around it first (`Group/{name}`)", found.len()))),
    }
}

/// Change one layer of an instance: `text`, `fill` and the other `node.set` keys, and `image`, which
/// becomes its fill. Returns the font warnings.
fn override_layer(s: &mut Session, id: NodeId, changes: &Value) -> Result<Vec<String>> {
    let Value::Object(changes) = changes else { return Err(bad(CMD, "takes an object: {text?, fill?, image?, …}")) };
    let mut props = changes.clone();
    if let Some(image) = props.remove("image") {
        if props.contains_key("fill") || props.contains_key("fills") {
            return Err(bad(CMD, "takes `image` or a fill, not both"));
        }
        if !s.doc()?.node(id).is_some_and(|n| super::accepts_image_fill(&n.kind)) {
            return Err(bad(CMD, "`image` needs a layer that can have a fill"));
        }
        let image = if image.is_string() { json!({"path": image}) } else { image };
        if let Some(k) = image.as_object().and_then(|o| o.keys().find(|k| !matches!(k.as_str(), "path" | "data" | "mode"))) {
            return Err(bad(CMD, format!("`image` takes path, data and mode, not `{k}`")));
        }
        let mode = scale_mode(&image)?;
        let bytes = super::image_bytes(CMD, &image)?;
        let (hash, _, _) = super::add_readable_image(s.doc_mut()?, bytes).map_err(|e| bad(CMD, e))?;
        props.insert("fills".into(), json!([Paint::image(hash, mode)]));
    }
    let doc = s.doc_mut()?;
    apply_own(doc, id, &props)?;
    let text = doc.node(id).is_some_and(|n| n.kind.text().is_some());
    Ok(if text { crate::cmd::edit::font_warnings(doc, &[id], &props) } else { Vec::new() })
}

/// Set `props` on a layer that may come with variables bound (an instance's, from its main): a
/// value given here takes the place of its variable, as with `node.set`.
fn apply_own(doc: &mut Document, id: NodeId, props: &Map<String, Value>) -> Result<()> {
    let before = crate::cmd::styles::bound_before(doc, &[id]);
    crate::cmd::props::apply(CMD, doc, id, props)?;
    crate::cmd::styles::detach_edited(doc, &before);
    Ok(())
}

/// Put the new layer `id` at `x`, `y` in the parent frame's space, and at child `index`.
fn place(doc: &mut Document, id: NodeId, space: Affine, p: &Value, index: Option<usize>) -> Result<()> {
    doc.get_mut(id)?.transform = space.inverse() * Affine::translate((num_or(p, "x", 0.0), num_or(p, "y", 0.0)));
    if let Some(index) = index {
        doc.reorder(id, index)?;
    }
    Ok(())
}

/// Apply `props` over `own`, select the layer when asked, and give the command's result.
fn finish(s: &mut Session, id: NodeId, p: &Value, own: Map<String, Value>, warnings: Vec<String>) -> Result<Value> {
    let mut props = own;
    if let Some(Value::Object(given)) = get(p, "props") {
        props.extend(given.clone());
    }
    let ds = s.ds_mut()?;
    apply_own(ds.doc_mut(), id, &props)?;
    if crate::params::boolean(p, "select").unwrap_or(true) {
        ds.selection = vec![id];
    }
    Ok(if warnings.is_empty() { json!({"id": id}) } else { json!({"id": id, "warnings": warnings}) })
}
