//! Image paints: adjustment presets, built in and saved in the file, and Crop image.

use figcraft_color::{ImageFilters, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{Document, ImagePreset, Node, NodeId};
use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::params::{f64_of, get, req_index, req_string, req_targets, string, targets};
use crate::{EngineError, Result, Session, bad, spec};

mod vectorize;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "image.adjust",
            "Adjust image",
            "{ids?, target? (fill|stroke, default fill), index? (default every image paint), preset? (vivid|muted|warm|cool|blackAndWhite|fade|reset, or the name of a preset saved in the file), filters? ({exposure, contrast, saturation, temperature, tint, highlights, shadows}: each -1..1, applied over the preset)}  sets the adjustments of the layers' image paints; returns {changed}",
            true,
            adjust
        ),
        spec!(
            "image.replace",
            "Replace image",
            "{ids?, target? (fill|stroke, default fill), index? (default each layer's top image paint), data (base64) | path}  puts the image in the paint, keeping its fill mode, crop, position and adjustments; a paint at `index` that isn't an image becomes one, filling the layer; returns {image, width, height, changed}",
            true,
            replace
        ),
        spec!(
            "image.editInPhotoCraft",
            "Edit in PhotoCraft",
            "{ids? (one layer), index? (an image fill; default its top one), path? (where to write the image; default a folder among the system's temporary files)} → {path, image, format}: writes the fill's image as its original file and links the file to the fill, so each save of it updates the fill (`image.syncEdits`, which the desktop app runs when it notices the save). The desktop app opens the file in PhotoCraft; figcraft-cli and MCP only write and link it",
            false,
            edit_in_photocraft
        ),
        spec!(
            "image.syncEdits",
            "Update edited images",
            "{} → {updated: [{id, path}], errors, busy?}: puts each file linked by `image.editInPhotoCraft` that was saved since into its fill, in one undo step, keeping the fill's mode, crop and adjustments. A file that was moved or deleted is unlinked (an error says so); one that can't be read yet is read again at its next save. `busy`: a gesture, a text edit or an earlier version is on the canvas, so nothing was read",
            true,
            sync_edits
        ),
        spec!(
            "image.savePreset",
            "Save image preset",
            "{name, filters? (default the adjustments of the first image paint of `ids`/the selection), ids?, target?, index?}  saved in the file; a preset with the same name is replaced",
            true,
            save_preset
        ),
        spec!("image.deletePreset", "Delete image preset", "{name}", true, |s, p| {
            let name = req_string("image.deletePreset", p, "name")?;
            let doc = s.doc_mut()?;
            let before = doc.image_presets.len();
            doc.image_presets.retain(|x| x.name != name);
            if doc.image_presets.len() == before {
                return Err(bad("image.deletePreset", format!("no preset named `{name}`")));
            }
            ok()
        }),
        spec!(
            "image.crop",
            "Crop image",
            "{ids? (one layer), index? (an image fill; default its top visible one), picker? (true: open the fill in the colour picker, whose crop handles show on the canvas, instead of crop mode)} → {id, index}: the image fill switches to Crop, keeping the picture where it was, and the canvas enters crop mode on it",
            true,
            crop
        ),
        spec!(
            "image.vectorize",
            "Vectorize",
            "{ids?, colors? (1–32, default 8), detail? (0–1, default 0.5: more pixels traced, smaller specks kept, outlines closer to them), keepOriginal? (default false: the layer is replaced; true hides it under the result)} → {ids}: each layer's visible image fills, as they draw in its box, traced into a group of filled vector layers in its place, one per colour, the largest area at the bottom and each reaching under the ones above it; transparent areas get none. Layers without an image fill are refused",
            true,
            vectorize::vectorize
        ),
        spec!(
            "image.data",
            "Image data",
            "{image (the key a paint's `image` names) | ids? (one layer), target? (fill|stroke, default fill), index? (default its top image paint)} → {image, format (png|jpg|gif|webp|tiff|bmp), width, height, bytes, data (base64 of the file's original bytes)}  reads an image the document holds, never re-encoded",
            false,
            data
        ),
        spec!("image.presets", "Image presets", "{} → {builtIn: [{id, label, filters}], saved: [{name, filters}]}", false, |s, _| {
            let built_in: Vec<Value> = ImageFilters::PRESETS.iter().map(|(id, label, f)| json!({"id": id, "label": label, "filters": f})).collect();
            Ok(json!({"builtIn": built_in, "saved": s.doc()?.image_presets}))
        }),
    ]
}

/// The longest name a saved preset may have.
const MAX_NAME: usize = 100;
/// The most presets a file keeps.
const MAX_PRESETS: usize = 500;

/// Whether `p` asks for strokes (`target: stroke`) rather than fills.
fn strokes(cmd: &str, p: &Value) -> Result<bool> {
    match string(p, "target").as_deref() {
        None | Some("fill") | Some("fills") => Ok(false),
        Some("stroke") | Some("strokes") => Ok(true),
        Some(_) => Err(bad(cmd, "target: fill|stroke")),
    }
}

/// The preset `name`: one saved in the file under that exact name, else a built-in one.
pub fn find_preset(doc: &Document, name: &str) -> Option<ImageFilters> {
    doc.image_presets.iter().find(|x| x.name == name).map(|x| x.filters).or_else(|| ImageFilters::preset(name))
}

/// `base` with the adjustments `v` names (an object of -1..1 numbers) set.
fn with_values(cmd: &str, base: ImageFilters, v: &Value) -> Result<ImageFilters> {
    let Value::Object(m) = v else { return Err(bad(cmd, "filters: an object of adjustments")) };
    let mut f = base;
    for (k, val) in m {
        let x = f64_of(val).ok_or_else(|| bad(cmd, format!("filters.{k}: a number")))? as f32;
        let slot = match k.as_str() {
            "exposure" => &mut f.exposure,
            "contrast" => &mut f.contrast,
            "saturation" => &mut f.saturation,
            "temperature" => &mut f.temperature,
            "tint" => &mut f.tint,
            "highlights" => &mut f.highlights,
            "shadows" => &mut f.shadows,
            _ => return Err(bad(cmd, format!("unknown adjustment `{k}`"))),
        };
        *slot = x;
    }
    Ok(f.sanitized())
}

fn adjust(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.adjust";
    let ids = req_targets(cmd, s, p)?;
    let stroke = strokes(cmd, p)?;
    let index = match get(p, "index") {
        None | Some(Value::Null) => None,
        Some(_) => Some(req_index(cmd, p, "index")?),
    };
    let preset = match string(p, "preset") {
        Some(name) => Some(find_preset(s.doc()?, &name).ok_or_else(|| bad(cmd, format!("no preset named `{name}`")))?),
        None => None,
    };
    let values = get(p, "filters").filter(|v| !v.is_null());
    if preset.is_none() && values.is_none() {
        return Err(bad(cmd, "pass `preset` or `filters`"));
    }
    let has_target =
        |paints: &[Paint]| paints.iter().enumerate().any(|(i, paint)| index.is_none_or(|k| k == i) && matches!(paint.kind, PaintKind::Image(_)));
    let doc = s.doc_mut()?;
    let mut changed = 0;
    for id in ids {
        let n = doc.get(id)?;
        let character_fills = !stroke && crate::cmd::lists::has_character_fills(n);
        let has_image = if character_fills {
            crate::cmd::lists::character_fills(n).is_some_and(|fills| has_target(&fills))
        } else {
            has_target(if stroke { &n.strokes } else { &n.fills })
        };
        if !has_image {
            continue;
        }
        let n = doc.get_mut(id)?;
        // A text fill row edits the list all characters show.
        if character_fills {
            crate::cmd::lists::take_character_fills(n);
        }
        let list = if stroke { &mut n.strokes } else { &mut n.fills };
        let mut touched = false;
        for (i, paint) in list.iter_mut().enumerate() {
            let PaintKind::Image(img) = &mut paint.kind else { continue };
            if index.is_some_and(|k| k != i) {
                continue;
            }
            let base = preset.unwrap_or(img.filters);
            img.filters = match values {
                Some(v) => with_values(cmd, base, v)?,
                None => base,
            };
            touched = true;
            changed += 1;
        }
        if touched {
            // Like any paint edit, the layer leaves its paint style.
            if stroke {
                n.styles.stroke = None;
            } else {
                n.styles.fill = None;
            }
        }
    }
    if changed == 0 {
        return Err(bad(cmd, if index.is_some() { "no image paint at that index" } else { "the layers have no image paints" }));
    }
    Ok(json!({"changed": changed}))
}

fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.replace";
    let ids = req_targets(cmd, s, p)?;
    let stroke = strokes(cmd, p)?;
    let index = match get(p, "index") {
        None | Some(Value::Null) => None,
        Some(_) => Some(req_index(cmd, p, "index")?),
    };
    let bytes = super::create::image_bytes(cmd, p)?;
    let doc = s.doc_mut()?;
    let (image, width, height) = crate::cmd::create::add_readable_image(doc, bytes).map_err(|e| bad(cmd, e))?;
    let changed = put_image(doc, &ids, stroke, index, &image)?;
    if changed == 0 {
        return Err(bad(cmd, if index.is_some() { "no paint at that index" } else { "the layers have no image paints" }));
    }
    Ok(json!({"image": image, "width": width, "height": height, "changed": changed}))
}

/// Puts `image` in each layer's paint at `index` (default its top image paint), keeping the
/// paint's fill mode, crop, position and adjustments; returns how many paints changed.
fn put_image(doc: &mut Document, ids: &[NodeId], stroke: bool, index: Option<usize>, image: &str) -> Result<usize> {
    let mut changed = 0;
    for &id in ids {
        let n = doc.get_mut(id)?;
        let list = if stroke { &mut n.strokes } else { &mut n.fills };
        let at = index.or_else(|| list.iter().rposition(|x| matches!(x.kind, PaintKind::Image(_))));
        let Some(paint) = at.and_then(|i| list.get_mut(i)) else { continue };
        match &mut paint.kind {
            PaintKind::Image(img) => img.image = image.to_string(),
            kind => *kind = Paint::image(image.to_string(), ImageScaleMode::Fill).kind,
        }
        // Like any paint edit, the layer leaves its paint style.
        if stroke {
            n.styles.stroke = None;
        } else {
            n.styles.fill = None;
        }
        changed += 1;
    }
    Ok(changed)
}

/// An image fill whose file is being edited in another app (`image.editInPhotoCraft`; not saved):
/// each save of `path` goes into the fill of layer `id` that is still `paint`, else fill `index`.
#[derive(Clone, Debug)]
pub struct ImageEdit {
    id: NodeId,
    index: usize,
    /// The fill as last put (or written out): paints have no identity of their own, so this tells it
    /// from another fill of the same image after a reorder.
    paint: Paint,
    path: String,
    /// The file as last put in the fill (or written); `None` once it can't be read.
    stamp: Option<crate::file_access::Stamp>,
}

fn edit_in_photocraft(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.editInPhotoCraft";
    let [id] = req_targets(cmd, s, p)?[..] else { return Err(bad(cmd, "select one layer with an image fill")) };
    let doc = s.doc()?;
    let fills = &doc.get(id)?.fills;
    let index = match get(p, "index") {
        None | Some(Value::Null) => fills.iter().rposition(|x| matches!(x.kind, PaintKind::Image(_))),
        Some(_) => Some(req_index(cmd, p, "index")?),
    };
    let Some((index, fill, PaintKind::Image(paint))) = index.and_then(|i| fills.get(i).map(|f| (i, f, &f.kind))) else {
        return Err(bad(cmd, "the layer has no image fill there"));
    };
    let file = crate::asset_handoff::image_file(doc, &paint.image).map_err(|why| bad(cmd, why))?;
    let ds = s.ds()?;
    let linked = ds.image_edits.iter().find(|e| e.id == id && e.index == index);
    let path = match (string(p, "path"), linked) {
        (Some(path), _) => path,
        (None, Some(link)) => link.path.clone(),
        (None, None) => {
            let dir = std::env::temp_dir().join("FigCraft image edits");
            crate::file_access::create_dir_all(&dir)?;
            // One file per app, document, layer and fill, so two fills edited at once never share one.
            let stem = crate::asset_handoff::file_stem(&file.hash);
            let name = format!("{stem}-{}-{}-{}-{index}.{}", std::process::id(), ds.uid, id.0, file.ext);
            dir.join(name).to_string_lossy().into_owned()
        }
    };
    let (image, format) = (paint.image.clone(), file.ext);
    // Editing the same fill again reopens its file: writing over it would lose a save not taken in yet.
    let (paint_linked, stamp) = match linked.filter(|link| link.path == path && crate::file_access::exists(&path)) {
        Some(link) => (link.paint.clone(), link.stamp.clone()),
        None => {
            crate::file_access::write(&path, &file.bytes)?;
            (fill.clone(), crate::file_access::stamp(&path).ok())
        }
    };
    let edits = &mut s.ds_mut()?.image_edits;
    edits.retain(|e| e.id != id || e.index != index);
    edits.push(ImageEdit { id, index, paint: paint_linked, path: path.clone(), stamp });
    s.request_ui("open.photocraft", json!({"path": path}));
    Ok(json!({"path": path, "image": image, "format": format}))
}

/// The fill of `fills` that `edit` links: the one still as it was last put, at its place first, then
/// wherever a reorder moved it; else one showing the same image (its settings changed since); else
/// the image fill at its place (an undo put an older image there).
fn linked_fill(fills: &[Paint], edit: &ImageEdit) -> Option<usize> {
    fn key(p: &Paint) -> Option<&str> {
        match &p.kind {
            PaintKind::Image(i) => Some(i.image.as_str()),
            _ => None,
        }
    }
    let linked = key(&edit.paint);
    let at = |test: &dyn Fn(&Paint) -> bool| fills.get(edit.index).filter(|p| test(p)).map(|_| edit.index).or_else(|| fills.iter().position(test));
    at(&|p| *p == edit.paint)
        .or_else(|| at(&|p| key(p).is_some() && key(p) == linked))
        .or_else(|| fills.get(edit.index).filter(|p| key(p).is_some()).map(|_| edit.index))
}

/// The files the active document's image fills are being edited in (`image.editInPhotoCraft`).
pub fn edit_paths(s: &Session) -> Vec<String> {
    s.ds().map(|d| d.image_edits.iter().map(|e| e.path.clone()).collect()).unwrap_or_default()
}

/// Whether a file of [`edit_paths`] was saved, moved or deleted since it was last put in its fill.
pub fn edits_saved(s: &Session) -> bool {
    s.ds().is_ok_and(|d| d.image_edits.iter().any(|e| crate::file_access::stamp(&e.path).ok() != e.stamp))
}

fn sync_edits(s: &mut Session, _: &Value) -> Result<Value> {
    // A gesture, text edit or shown version owns the canvas now, or the document is read-only:
    // a call after that ends picks the save up.
    let read_only = s.live_read_only(s.ds()?.uid).is_some();
    let ds = s.ds_mut()?;
    if ds.interaction.is_some() || ds.text_edit.is_some() || ds.preview.is_some() || read_only {
        return Ok(json!({"updated": [], "errors": [], "busy": true}));
    }
    let mut edits = std::mem::take(&mut ds.image_edits);
    let before = ds.doc.clone();
    let (mut updated, mut errors) = (Vec::new(), Vec::new());
    edits.retain_mut(|edit| {
        // A deleted layer has nothing to update.
        if ds.doc.node(edit.id).is_none() {
            return false;
        }
        let stamp = crate::file_access::stamp(&edit.path).ok();
        if stamp == edit.stamp {
            return true;
        }
        if stamp.is_none() {
            errors.push(format!("{} was moved or deleted: saving it no longer updates the layer", edit.path));
            return false;
        }
        // A half-written save fails here and is read again once the editor finishes it (a new stamp).
        edit.stamp = stamp;
        let fills = ds.doc.node(edit.id).map(|n| &n.fills[..]).unwrap_or_default();
        let Some(index) = linked_fill(fills, edit) else {
            errors.push(format!("{}: the layer no longer has that image fill, so saving it no longer updates the layer", edit.path));
            return false;
        };
        edit.index = index;
        let doc = ds.doc_mut();
        let put = super::create::read_path(&edit.path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| super::create::add_readable_image(doc, bytes))
            .and_then(|(image, ..)| put_image(doc, &[edit.id], false, Some(index), &image).map_err(|e| e.to_string()));
        match put {
            Ok(_) => {
                if let Some(fill) = doc.node(edit.id).and_then(|n| n.fills.get(index)) {
                    edit.paint = fill.clone();
                }
                updated.push(json!({"id": edit.id, "path": edit.path}));
            }
            Err(e) => errors.push(format!("{}: {e}", edit.path)),
        }
        true
    });
    ds.image_edits = edits;
    // Saves that all failed leave no undo step: the document goes back to the one it was.
    if updated.is_empty() {
        ds.doc = before;
    }
    Ok(json!({"updated": updated, "errors": errors}))
}

/// The key of the image `image.data` reads for `p`, without loading it (so a caller with a reply
/// limit can refuse it first).
pub(crate) fn data_key(s: &Session, p: &Value) -> Result<String> {
    let cmd = "image.data";
    Ok(match string(p, "image") {
        Some(key) => key,
        None => {
            let [id] = req_targets(cmd, s, p)?[..] else { return Err(bad(cmd, "pass `image`, or one layer")) };
            let n = s.doc()?.get(id)?;
            // A text's fills are its characters' when they all share one list (the Fill section's rows).
            let fills;
            let list = if strokes(cmd, p)? {
                &n.strokes
            } else {
                fills = crate::cmd::lists::character_fills(n).ok_or_else(|| bad(cmd, "the characters have different fills"))?;
                &fills
            };
            let at = match get(p, "index") {
                None | Some(Value::Null) => list.iter().rposition(|x| matches!(x.kind, PaintKind::Image(_))),
                Some(_) => Some(req_index(cmd, p, "index")?),
            };
            match at.and_then(|i| list.get(i)).map(|x| &x.kind) {
                Some(PaintKind::Image(img)) => img.image.clone(),
                _ => return Err(bad(cmd, "no image paint there")),
            }
        }
    })
}

/// `image.data`'s reply for image `key` of `bytes` encoded bytes, with `data` its base64.
pub(crate) fn data_reply(key: &str, format: &str, image: &figcraft_doc::ImageData, bytes: usize, data: String) -> Value {
    json!({"image": key, "format": format, "width": image.width, "height": image.height, "bytes": bytes, "data": data})
}

fn data(s: &mut Session, p: &Value) -> Result<Value> {
    let key = data_key(s, p)?;
    let file = crate::asset_handoff::image_file(s.doc()?, &key).map_err(|why| bad("image.data", why))?;
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(file.bytes.as_slice());
    Ok(data_reply(&key, file.ext, file.data, file.bytes.len(), data))
}

/// The index of a layer's top visible image fill among the fills it shows (fills paint bottom to
/// top): a text's characters' shared list, so none while they are coloured differently.
pub fn top_image_fill(n: &Node) -> Option<usize> {
    crate::cmd::lists::character_fills(n)?.iter().rposition(|f| f.visible && matches!(f.kind, PaintKind::Image(_)))
}

fn crop(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.crop";
    let ids = req_targets(cmd, s, p)?;
    // A selection with nothing to crop is refused as unavailable, not as bad input.
    let refuse = |why: &str| EngineError::Disabled(cmd.into(), why.into());
    let [id] = ids[..] else { return Err(refuse("select one layer to crop its image")) };
    let doc = s.doc()?;
    let n = doc.get(id)?;
    // A text's fills are its characters' (the Design panel's rows): the crop edits that list, and
    // characters coloured differently have no row to crop ("Click + to replace mixed content").
    let shown =
        crate::cmd::lists::character_fills(n).ok_or_else(|| refuse("the characters have different fills, so there is no one fill to crop"))?;
    let index = match get(p, "index") {
        None | Some(Value::Null) => top_image_fill(n).ok_or_else(|| refuse("the layer has no image fill to crop"))?,
        Some(_) => req_index(cmd, p, "index")?,
    };
    let mut paint = shown.get(index).cloned().ok_or_else(|| bad(cmd, "no fill at that index"))?;
    let PaintKind::Image(img) = &mut paint.kind else { return Err(bad(cmd, "that fill is not an image")) };
    // An image already in Crop mode only enters crop mode: no edit, no undo step.
    if img.scale_mode != ImageScaleMode::Crop {
        let data = doc.images.get(&img.image).ok_or_else(|| bad(cmd, "the image's data is missing"))?;
        img.crop = Some(img.placement_crop(f64::from(data.width), f64::from(data.height), n.width, n.height));
        img.scale_mode = ImageScaleMode::Crop;
        let n = s.doc_mut()?.get_mut(id)?;
        // The characters' shared list becomes the layer's, so the crop shows on every one of them.
        crate::cmd::lists::take_character_fills(n);
        if let Some(f) = n.fills.get_mut(index) {
            *f = paint;
        }
        // Like any paint edit, the layer leaves its paint style.
        n.styles.fill = None;
    }
    if s.ds()?.vector_edit.is_some() {
        crate::vectoredit::end(s)?;
    }
    let picker = get(p, "picker").and_then(Value::as_bool).unwrap_or(false);
    s.request_ui(cmd, if picker { json!({"id": id, "index": index, "picker": true}) } else { json!({"id": id, "index": index}) });
    Ok(json!({"id": id, "index": index}))
}

fn save_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.savePreset";
    let name: String = req_string(cmd, p, "name")?.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    if name.is_empty() {
        return Err(bad(cmd, "`name` is empty"));
    }
    let filters = match get(p, "filters").filter(|v| !v.is_null()) {
        Some(v) => with_values(cmd, ImageFilters::NONE, v)?,
        None => {
            let stroke = strokes(cmd, p)?;
            let index = match get(p, "index") {
                None | Some(Value::Null) => None,
                Some(_) => Some(req_index(cmd, p, "index")?),
            };
            let doc = s.doc()?;
            targets(s, p)
                .iter()
                .filter_map(|id| doc.node(*id))
                .flat_map(|n| if stroke { n.strokes.iter() } else { n.fills.iter() }.enumerate())
                .find_map(|(i, x)| match &x.kind {
                    PaintKind::Image(img) if index.is_none_or(|k| k == i) => Some(img.filters),
                    _ => None,
                })
                .ok_or_else(|| bad(cmd, "pass `filters`, or select a layer with an image paint"))?
        }
    };
    let doc = s.doc_mut()?;
    let preset = ImagePreset { name: name.clone(), filters };
    match doc.image_presets.iter().position(|x| x.name == name) {
        Some(i) => {
            if let Some(x) = doc.image_presets.get_mut(i) {
                *x = preset;
            }
        }
        None if doc.image_presets.len() >= MAX_PRESETS => return Err(bad(cmd, format!("a file keeps at most {MAX_PRESETS} presets"))),
        None => doc.image_presets.push(preset),
    }
    Ok(json!({"name": name, "filters": filters}))
}
