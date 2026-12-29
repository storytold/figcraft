//! Asset handoff: the files a design's images and vectors become in a code project
//! (`file.exportAssets`, the MCP tool `export_assets`). An image is written as the bytes the file
//! holds, never re-encoded; a vector goes through the SVG export and a layer with export settings
//! through those settings. Names come from the content, so the same asset always has the same file
//! and a second export writes nothing. A result says of every file what it is (`source`), so an
//! agent never takes a render for an original.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use figcraft_color::{Paint, PaintKind};
use figcraft_doc::{Document, ExportFormat, ExportSetting, ExportSize, ImageData, NodeId};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::cmd::file::{export_file, export_scale};
use crate::devinspect::{AssetKind, MAX_ASSETS, asset_kind, assets};
use crate::file_access;
use crate::params::{get, req_targets};
use crate::{Result, Session, bad, spec};

/// How much of the content hash names a file: 64 bits, far past a project's assets.
const NAME_HEX: usize = 16;
/// The largest file a repeated export reads back to compare, beyond the images a document holds.
const MAX_COMPARE: u64 = 1 << 31;

/// A file to hand over.
struct File {
    /// `<content hash>.<extension>`.
    name: String,
    hash: String,
    bytes: Arc<Vec<u8>>,
    /// `original`: the file's own bytes. `vector`: written from its shapes. `rendered`: pixels.
    source: &'static str,
    format: String,
    size: Option<(u32, u32)>,
    /// The layers that use it.
    layers: Vec<Value>,
    /// What a layer does to the image that isn't in its bytes.
    adjustments: Vec<Value>,
}

/// What paint `p` of a layer changes about its image, beyond the original's bytes.
fn adjustments(p: &Paint) -> Option<Value> {
    let PaintKind::Image(i) = &p.kind else { return None };
    let mut changed = serde_json::Map::new();
    if i.filters != figcraft_color::ImageFilters::default() {
        changed.insert("filters".into(), serde_json::to_value(i.filters).unwrap_or(Value::Null));
    }
    if let Some(crop) = i.crop {
        changed.insert("crop".into(), json!(crop));
    }
    // The renderer draws whole quarter turns, `rem_euclid(4)` of them (the stored value is unbounded).
    let quarter_turns = i.rotation.rem_euclid(4);
    if quarter_turns != 0 {
        changed.insert("rotation".into(), json!(quarter_turns * 90));
    }
    if p.opacity < 1.0 {
        changed.insert("opacity".into(), json!(p.opacity));
    }
    (!changed.is_empty()).then_some(Value::Object(changed))
}

/// Adds a file, or the layer to the file it is already.
fn add(files: &mut BTreeMap<String, File>, mut file: File) {
    match files.get_mut(&file.name) {
        Some(known) => {
            known.layers.append(&mut file.layers);
            known.adjustments.append(&mut file.adjustments);
        }
        None => {
            files.insert(file.name.clone(), file);
        }
    }
}

/// An image ready for dev handoff: its metadata, encoded bytes, content hash, and file extension.
pub(crate) struct HandedImage<'a> {
    pub(crate) data: &'a ImageData,
    pub(crate) bytes: Arc<Vec<u8>>,
    pub(crate) hash: String,
    pub(crate) ext: &'static str,
}

/// The image `key` of `doc` as a file to hand over: its data, bytes, content hash and extension,
/// or why it can't be handed over.
pub(crate) fn image_file<'a>(doc: &'a Document, key: &str) -> std::result::Result<HandedImage<'a>, &'static str> {
    let data = doc.images.get(key).ok_or("the file doesn't hold this image")?;
    let bytes = data.bytes().filter(|b| !b.is_empty()).ok_or("the file doesn't hold this image")?;
    let ext = figcraft_format::image_extension(&bytes).ok_or("not an image format a project can use as it is")?;
    let hash = figcraft_format::image_hash(&bytes);
    Ok(HandedImage { data, bytes, hash, ext })
}

/// The extension of the original file behind fill `index` of layer `id` (its fills as shown: a
/// text's characters'), when that fill is an image the file holds in a format a project can use.
pub fn original_ext(doc: &Document, id: NodeId, index: usize) -> Option<&'static str> {
    let fills = crate::cmd::lists::displayed_fills(doc.node(id)?)?;
    let PaintKind::Image(paint) = &fills.get(index)?.kind else { return None };
    figcraft_format::image_extension(&doc.images.get(&paint.image)?.bytes()?)
}

/// The name a handed-over file goes by, before its extension: the start of its content `hash`.
pub(crate) fn file_stem(hash: &str) -> &str {
    hash.get(..NAME_HEX).unwrap_or(hash)
}

/// The image paints of layer `id`: their original bytes, or why one can't be handed over.
fn image_files(doc: &Document, id: NodeId, files: &mut BTreeMap<String, File>, skipped: &mut Vec<Value>) {
    let Some(n) = doc.node(id) else { return };
    let mut seen = Vec::new();
    for p in crate::cmd::lists::effective_fill_lists(n).flatten().chain(&n.strokes).filter(|p| p.visible) {
        let PaintKind::Image(paint) = &p.kind else { continue };
        if seen.contains(&p) {
            continue;
        }
        seen.push(p);
        let handed = match image_file(doc, &paint.image) {
            Ok(file) => file,
            Err(why) => {
                skipped.push(json!({"id": id, "name": n.name, "image": paint.image, "why": why}));
                continue;
            }
        };
        let name = format!("{}.{}", file_stem(&handed.hash), handed.ext);
        let adjusted = adjustments(p).map(|changes| json!({"id": id, "changes": changes}));
        let file = File {
            name,
            hash: handed.hash,
            bytes: handed.bytes,
            source: "original",
            format: handed.ext.to_string(),
            size: Some((handed.data.width, handed.data.height)),
            layers: vec![json!({"id": id, "name": n.name})],
            adjustments: adjusted.into_iter().collect(),
        };
        add(files, file);
    }
}

/// Adds layer `id` drawn by export `setting`, or why it can't be.
fn render(doc: &Document, id: NodeId, setting: &ExportSetting, files: &mut BTreeMap<String, File>, skipped: &mut Vec<Value>) {
    let name = doc.node(id).map(|n| n.name.clone()).unwrap_or_default();
    let scale = export_scale(doc, &[id], setting);
    let (bytes, warnings) = match export_file(doc, &[id], setting, scale) {
        Ok(output) => output,
        Err(e) => {
            skipped.push(json!({"id": id, "name": name, "why": e.to_string()}));
            return;
        }
    };
    let hash = figcraft_format::image_hash(&bytes);
    let mut layer = json!({"id": id, "name": name});
    if !warnings.is_empty() {
        layer["warnings"] = json!(warnings);
    }
    let vector = matches!(setting.format, ExportFormat::Svg);
    let file = File {
        name: format!("{}.{}", file_stem(&hash), setting.format.ext()),
        hash,
        bytes: Arc::new(bytes),
        source: if vector { "vector" } else { "rendered" },
        format: setting.format.ext().to_string(),
        size: None,
        layers: vec![layer],
        adjustments: vec![],
    };
    add(files, file);
}

/// The `fallback` export setting: how requested layers without export settings render, if asked.
fn fallback_setting(cmd: &str, p: &Value) -> Result<Option<ExportSetting>> {
    let f = match get(p, "fallback") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(f)) => f,
        Some(_) => return Err(bad(cmd, "fallback: {format?, scale?}")),
    };
    let format = match f.get("format") {
        None | Some(Value::Null) => ExportFormat::Png,
        Some(Value::String(s)) => ExportFormat::from_ext(s).ok_or_else(|| bad(cmd, "fallback.format: png|jpg|svg|pdf|webp|xml"))?,
        Some(_) => return Err(bad(cmd, "fallback.format: png|jpg|svg|pdf|webp|xml")),
    };
    let size = match f.get("scale") {
        None | Some(Value::Null) => ExportSize::default(),
        Some(v) => v
            .as_f64()
            .and_then(|value| ExportSize::Scale { value }.checked())
            .ok_or_else(|| bad(cmd, format!("fallback.scale: a number above 0, up to {}", ExportSize::MAX_SCALE)))?,
    };
    Ok(Some(ExportSetting { format, size, ..Default::default() }))
}

/// Whether `path` already holds exactly `file`.
fn already_there(path: &std::path::Path, file: &File) -> bool {
    file_access::metadata(path).is_ok_and(|m| m.len() == file.bytes.len() as u64)
        && file_access::read_capped(path, MAX_COMPARE).is_ok_and(|bytes| bytes == *file.bytes)
}

fn export_assets(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.exportAssets";
    let dir = match get(p, "dir") {
        None | Some(Value::Null) => None,
        Some(Value::String(d)) if !d.trim().is_empty() => Some(d.clone()),
        Some(_) => return Err(bad(cmd, "dir: a folder")),
    };
    let fallback = fallback_setting(cmd, p)?;
    let doc = s.doc()?;
    // Nothing named and nothing selected: the whole page. Anything named must be layers.
    let named = ["ids", "id"].iter().any(|key| get(p, key).is_some_and(|v| !v.is_null()));
    let mut ids = if !named && s.selection().is_empty() { vec![s.page()?] } else { req_targets(cmd, s, p)? };
    let mut files = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut roots = HashSet::new();
    let mut truncated = false;
    // Reserve the shared layer budget for named roots before collecting their parts.
    if named && let Some(setting) = &fallback {
        let mut seen = HashSet::new();
        ids.retain(|id| seen.insert(*id));
        for &id in &ids {
            let Some(n) = doc.node(id).filter(|n| n.visible && !n.is_page()) else { continue };
            if roots.len() == MAX_ASSETS {
                truncated = true;
                break;
            }
            roots.insert(id);
            image_files(doc, id, &mut files, &mut skipped);
            if n.exports.is_empty() {
                // Keep the icon's usual SVG unless the fallback already produces it.
                if setting.format != ExportFormat::Svg && asset_kind(doc, n) == Some(AssetKind::Icon) {
                    render(doc, id, &ExportSetting { format: ExportFormat::Svg, ..Default::default() }, &mut files, &mut skipped);
                }
                render(doc, id, setting, &mut files, &mut skipped);
            } else {
                for export in &n.exports {
                    render(doc, id, export, &mut files, &mut skipped);
                }
            }
        }
    }
    let found = assets(doc, &ids);
    truncated |= found.len() == MAX_ASSETS;
    let mut remaining = MAX_ASSETS - roots.len();
    for asset in found {
        if roots.contains(&asset.id) {
            continue;
        }
        if remaining == 0 {
            truncated = true;
            break;
        }
        remaining -= 1;
        image_files(doc, asset.id, &mut files, &mut skipped);
        if asset.kind != AssetKind::Image {
            for setting in &asset.settings {
                render(doc, asset.id, setting, &mut files, &mut skipped);
            }
        }
    }
    let mut listed = Vec::with_capacity(files.len());
    let (mut written, mut reused) = (0usize, 0usize);
    for file in files.values() {
        let mut entry = json!({
            "file": file.name,
            "hash": file.hash,
            "source": file.source,
            "format": file.format,
            "bytes": file.bytes.len(),
            "layers": file.layers,
        });
        if let Some((w, h)) = file.size {
            entry["width"] = json!(w);
            entry["height"] = json!(h);
        }
        if !file.adjustments.is_empty() {
            entry["adjustments"] = json!(file.adjustments);
        }
        if let Some(d) = &dir {
            let path = std::path::Path::new(d).join(&file.name);
            if already_there(&path, file) {
                reused += 1;
            } else {
                file_access::create_dir_all(d)?;
                file_access::write(&path, &file.bytes)?;
                written += 1;
            }
            entry["path"] = json!(path.to_string_lossy());
        }
        listed.push(entry);
    }
    let mut out = json!({"assets": listed, "skipped": skipped});
    if truncated {
        out["truncated"] = json!({"maxAssets": MAX_ASSETS, "hint": "call again with the ids of the parts you need"});
    }
    if let Some(d) = &dir {
        out["dir"] = json!(d);
        out["written"] = json!(written);
        out["reused"] = json!(reused);
    }
    Ok(out)
}

/// One image paint's original file written to `path`, as `image.data` reads it.
fn export_image(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.exportImage";
    let path = match get(p, "path") {
        Some(Value::String(path)) if !path.trim().is_empty() => path.clone(),
        _ => return Err(bad(cmd, "path: the file to write")),
    };
    let key = crate::cmd::image::data_key(s, p)?;
    let file = image_file(s.doc()?, &key).map_err(|why| bad(cmd, why))?;
    file_access::write(&path, &file.bytes)?;
    let mut out = crate::cmd::image::data_reply(&key, file.ext, file.data, file.bytes.len(), String::new());
    if let Some(o) = out.as_object_mut() {
        o.remove("data");
    }
    out["path"] = json!(path);
    Ok(out)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "file.exportAssets",
            "Export assets",
            "{ids? (default the selection, else the page), dir? (write them there; without it they are only listed), fallback? {format? (png), scale? (1)} (also render each requested layer that has no export settings, whole)}  the images and vectors in and under the layers as files named by their content: images as the file's original bytes, vectors as SVG, layers with export settings by those settings. A file already there isn't written again  → {assets: [{file, hash, source: original|vector|rendered, format, bytes, width?, height?, layers: [{id, name, warnings?}], adjustments?, path?}], skipped: [{id, name, why}], dir?, written?, reused?, truncated?}",
            false,
            export_assets
        ),
        spec!(
            "file.exportImage",
            "Export original image",
            "{path, image (the key a paint's `image` names) | ids? (one layer), target? (fill|stroke, default fill), index? (default its top image paint)}  writes the image as the file it was imported from, byte for byte, never re-encoded or cropped (`file.export` renders the layer; `image.data` returns the bytes)  → {image, format (source file extension), width, height, bytes, path}",
            false,
            export_image
        ),
    ]
}
