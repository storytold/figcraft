//! Image paints: adjustment presets, built in and saved in the file, and Crop image.

use figcraft_color::{ImageFilters, ImagePaint, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{Document, ImagePreset, Node, NodeId, NodeKind, Sizing};
use figcraft_geom::Affine;
use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::params::{f64_of, get, req_index, req_string, req_targets, string, targets};
use crate::{EngineError, Result, Session, bad, spec};

mod background;
mod vectorize;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "image.adjust",
            "Adjust image",
            "{ids?, target? (fill|stroke, default fill), index? (default every image paint), preset? (vivid|muted|warm|cool|blackAndWhite|fade|reset, or the name of a preset saved in the file), filters? ({exposure, contrast, saturation, temperature, tint, highlights, shadows}: each -1..1, applied over the preset; optional model uses the stored contrast units of a returned preset)}  sets the adjustments of the layers' image paints; returns {changed}",
            true,
            adjust
        ),
        spec!(
            "image.replace",
            "Replace image",
            "{ids?, target? (fill|stroke, default fill), index? (default each layer's top image paint) | style (a colour style: id or name), index? (default its top image paint) | slots ([{id, fills, index, range: [start,end] | null}], paint slots as selection.colors names them, text ranges included), data (base64) | path}  puts the image in the paint, keeping its fill mode, crop, position and adjustments; a paint at `index` that isn't an image becomes one, filling the layer; returns {image, width, height, changed}",
            true,
            replace
        ),
        spec!(
            "image.editInPhotoCraft",
            "Edit in PhotoCraft",
            "{ids? (one layer), index? (an image fill; default its top one), path? (where to write the image; default a new file in a folder only this user can reach)} → {path, image, format}: writes the fill's image as its original file and links the file to the fill, so each save of it updates the fill (`image.syncEdits`, which the desktop app runs when it notices the save). The desktop app opens the file in PhotoCraft; figcraft-cli and MCP only write and link it",
            false,
            edit_in_photocraft
        ),
        spec!(
            "image.syncEdits",
            "Update edited images",
            "{} → {updated: [{id, path}], errors, busy?}: puts each file linked by `image.editInPhotoCraft` that was saved since into its fill, in one undo step, keeping the fill's mode, crop and adjustments. A missing file keeps its link until it is saved again; a removed fill unlinks it; when another fill shows the image and the layer's fills changed since, so the linked one can't be told apart, the save waits until that fill is linked again (an error says each). One that can't be read yet is read again at its next save. `busy`: a gesture, a text edit or an earlier version is on the canvas, so nothing was read",
            true,
            sync_edits
        ),
        spec!(
            "image.savePreset",
            "Save image preset",
            "{name, filters? (accepts a filters object returned by image.presets, including its model; default the adjustments of the first image paint of `ids`/the selection), ids?, target?, index?}  saved in the file; a preset with the same name is replaced",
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
            "image.cropRatio",
            "Crop to aspect ratio",
            "{ids? (one layer), index? (an image fill; default its top visible one), ratio (original: the image's own | \"w:h\", such as \"16:9\" | a number, width over height)} → {width, height}: the layer's box, the crop, takes the ratio at about its area, centred where it was and kept on the image, which stays where it is on the page",
            true,
            crop_ratio
        ),
        spec!(
            "image.cropZoom",
            "Zoom image in crop",
            "{ids? (one layer), index? (an image fill; default its top visible one), zoom (1–5: 1 is the image just covering the layer's box)} → {zoom}: scales the image about the middle of the layer's box, moved only as far as it takes to keep covering the box",
            true,
            crop_zoom
        ),
        spec!(
            "image.resizeToFit",
            "Resize to fit image",
            "{ids? (one layer), index? (an image fill; default its top visible one)} → {width, height}: the layer's box takes the image's whole rectangle as it is scaled and placed in the crop, so nothing of it is cropped away and the picture stays where it is on the page",
            true,
            resize_to_fit
        ),
        spec!(
            "image.removeSolidBackground",
            "Remove solid background",
            "{ids? (one layer)} → {id, index, removed}: makes the opaque uniform background connected to the edges of the top visible still PNG fill transparent. Up to 8 million pixels and 8192 per side. Returns the number of pixels removed",
            true,
            background::remove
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
            "{image (the key a paint's `image` names) | ids? (one layer), target? (fill|stroke, default fill), index? (default its top image paint)} → {image, format (source file extension), width, height, bytes, data (base64 of the file's original bytes)}  reads an image the document holds, never re-encoded",
            false,
            data
        ),
        spec!(
            "image.altText",
            "Image alt text",
            "{ids?, index? (an image fill; default every image fill), alt? (what the image shows, read by screen readers as its name in a presented prototype; \"\": none, the image is decoration)}  sets the alt text of the layers' image fills (each layer needs one; GIFs and videos are image fills too), or without `alt` reads the first one's → {alt}",
            true,
            alt_text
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

/// The most characters an alt text keeps.
const MAX_ALT: usize = 1000;

fn alt_text(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.altText";
    let ids = req_targets(cmd, s, p)?;
    let index = match get(p, "index") {
        None | Some(Value::Null) => None,
        Some(_) => Some(req_index(cmd, p, "index")?),
    };
    let alt = match get(p, "alt") {
        None | Some(Value::Null) => None,
        Some(Value::String(a)) => Some(a.trim().chars().take(MAX_ALT).collect::<String>()),
        Some(_) => return Err(bad(cmd, "alt: text")),
    };
    // Where each layer's image fills the edit goes to are (all of them, or the one at `index`).
    let images = |fills: &[Paint]| -> Vec<usize> {
        fills.iter().enumerate().filter(|(i, f)| index.is_none_or(|k| k == *i) && matches!(f.kind, PaintKind::Image(_))).map(|(i, _)| i).collect()
    };
    let doc = s.doc()?;
    let mut targets = Vec::with_capacity(ids.len());
    for id in ids {
        // A text's fills are what its characters show, as the Fill section lists them.
        let fills = crate::cmd::lists::character_fills(doc.get(id)?)
            .ok_or_else(|| bad(cmd, format!("the characters of layer {id} have different fills: give them one fill first")))?;
        let at = images(&fills);
        let Some(&first) = at.first() else {
            return Err(bad(
                cmd,
                match index {
                    Some(k) if k < fills.len() => format!("fill {k} of layer {id} isn't an image fill"),
                    Some(k) => format!("layer {id} has no fill {k}"),
                    None => format!("layer {id} has no image fill"),
                },
            ));
        };
        // Without `alt` it only reads: the document stays as it is (no undo step).
        let Some(alt) = &alt else {
            let read = fills.get(first).and_then(|f| match &f.kind {
                PaintKind::Image(img) => Some(img.alt.as_str()),
                _ => None,
            });
            return Ok(json!({"alt": read.unwrap_or_default()}));
        };
        targets.push((id, at, alt.clone()));
    }
    let doc = s.doc_mut()?;
    for (id, at, alt) in targets {
        let n = doc.get_mut(id)?;
        // The list the characters shared becomes the layer's, in the same order (as `image.adjust`).
        crate::cmd::lists::take_character_fills(n);
        let fills = &mut n.fills;
        for k in at {
            if let Some(PaintKind::Image(img)) = fills.get_mut(k).map(|f| &mut f.kind) {
                img.alt.clone_from(&alt);
            }
        }
    }
    Ok(json!({"alt": alt.unwrap_or_default()}))
}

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
    let model =
        m.get("model").map(|v| serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "filters.model: unknown adjustment model"))).transpose()?;
    let mut f = model.map_or(base, |model| base.in_model(model));
    for (k, val) in m {
        if k == "model" {
            continue;
        }
        let x = f64_of(val).ok_or_else(|| bad(cmd, format!("filters.{k}: a number")))? as f32;
        let x = if k == "contrast" && model.is_none() { f.model.from_panel_contrast(x.clamp(-1., 1.)) } else { x };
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
            let base = preset.map(|v| v.in_model(img.filters.model)).unwrap_or(img.filters);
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

/// The paints `image.replace` puts its image in.
enum ReplaceInto {
    /// Each layer's fill or stroke at `index` (default its top image paint).
    Layers { ids: Vec<NodeId>, stroke: bool, index: Option<usize> },
    /// Paint `index` of a colour style (default its top image paint).
    Style { id: String, index: Option<usize> },
    /// Paint slots as `selection.colors` names them, text ranges included.
    Slots(Vec<crate::selection_colors::PaintTarget>),
}

impl ReplaceInto {
    fn of(cmd: &str, s: &Session, p: &Value) -> Result<Self> {
        let index = match get(p, "index") {
            None | Some(Value::Null) => None,
            Some(_) => Some(req_index(cmd, p, "index")?),
        };
        let given = |key| get(p, key).is_some_and(|v| !v.is_null());
        if [given("ids") || given("id"), given("style"), given("slots")].into_iter().filter(|x| *x).count() > 1 {
            return Err(bad(cmd, "pass one of `ids`, `style` or `slots`"));
        }
        if given("style") {
            let key = req_string(cmd, p, "style")?;
            let doc = s.doc()?;
            let st = doc.style(&key).ok_or_else(|| bad(cmd, "no such style"))?;
            if !matches!(st.kind, figcraft_doc::StyleKind::Paint { .. }) {
                return Err(bad(cmd, "a color style is required"));
            }
            if crate::library::is_remote_style(doc, &st.id) {
                return Err(EngineError::Disabled(cmd.into(), crate::library::READ_ONLY.into()));
            }
            return Ok(Self::Style { id: st.id.clone(), index });
        }
        if given("slots") {
            let slots: Vec<crate::selection_colors::PaintTarget> = crate::params::parse(cmd, p, "slots")?.unwrap_or_default();
            if slots.is_empty() {
                return Err(bad(cmd, "`slots` must not be empty"));
            }
            let doc = s.doc()?;
            if slots.iter().any(|t| t.paint(doc).is_none()) {
                return Err(bad(cmd, "a paint slot no longer exists"));
            }
            return Ok(Self::Slots(slots));
        }
        Ok(Self::Layers { ids: req_targets(cmd, s, p)?, stroke: strokes(cmd, p)?, index })
    }
}

fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.replace";
    let into = ReplaceInto::of(cmd, s, p)?;
    let bytes = super::create::image_bytes(cmd, p)?;
    let doc = s.doc_mut()?;
    let (image, width, height) = crate::cmd::create::add_readable_image(doc, bytes).map_err(|e| bad(cmd, e))?;
    let (changed, at) = match &into {
        ReplaceInto::Layers { ids, stroke, index } => (put_image(doc, ids, *stroke, *index, &image)?, *index),
        ReplaceInto::Style { id, index } => (put_style_image(doc, id, *index, &image), *index),
        ReplaceInto::Slots(slots) => {
            for slot in slots {
                // A text range span by span: characters with differing paints keep theirs.
                crate::selection_colors::edit_spans(doc, slot, cmd, |paint| set_image(paint, &image))?;
            }
            (slots.len(), None)
        }
    };
    if changed == 0 {
        return Err(bad(
            cmd,
            match (&into, at) {
                (_, Some(_)) => "no paint at that index",
                (ReplaceInto::Style { .. }, None) => "the style has no image paint",
                _ => "the layers have no image paints",
            },
        ));
    }
    Ok(json!({"image": image, "width": width, "height": height, "changed": changed}))
}

/// Puts `image` in `paint`, keeping its fill mode, crop, position and adjustments; a paint that
/// isn't an image becomes one, filling its layer.
fn set_image(paint: &mut Paint, image: &str) {
    match &mut paint.kind {
        PaintKind::Image(img) => {
            if img.image != image {
                img.image = image.to_string();
                img.rendition = None;
            }
        }
        kind => *kind = Paint::image(image.to_string(), ImageScaleMode::Fill).kind,
    }
}

/// Puts `image` in colour style `id`'s paint at `index` (default its top image paint), updating the
/// layers that use the style; returns how many paints changed.
fn put_style_image(doc: &mut Document, id: &str, index: Option<usize>, image: &str) -> usize {
    let Some(style) = doc.styles.iter_mut().find(|x| x.id == id) else { return 0 };
    let old = style.clone();
    let figcraft_doc::StyleKind::Paint { paints } = &mut style.kind else { return 0 };
    let at = index.or_else(|| paints.iter().rposition(|x| matches!(x.kind, PaintKind::Image(_))));
    let Some(paint) = at.and_then(|i| paints.get_mut(i)) else { return 0 };
    set_image(paint, image);
    crate::style_vars::prune(style);
    crate::cmd::styles::propagate_style(doc, id, Some(&old));
    1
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
        set_image(paint, image);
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
/// each save of `path` goes into that fill of layer `id`. Paints have no identity of their own, so
/// the fill is told apart by what this link knows of it ([`linked_fill`]).
#[derive(Clone, Debug)]
pub struct ImageEdit {
    id: NodeId,
    /// Where the fill was when last put or linked.
    index: usize,
    /// The layer's fills when last put or linked.
    fills: Vec<Paint>,
    /// Every image this link put in the fill, or found there: an undo can bring back any of them.
    images: Vec<String>,
    /// Another fill of the layer showed one of `images` when last put or linked.
    shared: bool,
    /// A save waits, as the fill couldn't be told apart: it goes in once the fill can be (linking
    /// it again, or an undo that brings its fills back).
    held: bool,
    path: String,
    /// The file as last put in the fill (or written); `None` while it's missing.
    stamp: Option<crate::file_access::Stamp>,
}

impl ImageEdit {
    /// Mark fill `index` of `fills` as this link's fill, as it is now.
    fn relink(&mut self, fills: &[Paint], index: usize) {
        let Some(key) = fills.get(index).and_then(image_key) else { return };
        if !self.images.iter().any(|k| k == key) {
            self.images.push(key.to_string());
        }
        self.shared = fills.iter().enumerate().any(|(i, p)| i != index && image_key(p).is_some_and(|k| self.images.iter().any(|i| i == k)));
        (self.index, self.fills) = (index, fills.to_vec());
    }
}

fn image_key(p: &Paint) -> Option<&str> {
    match &p.kind {
        PaintKind::Image(i) => Some(&i.image),
        _ => None,
    }
}

/// Where a link's fill is now ([`linked_fill`]).
#[derive(Debug, PartialEq)]
enum Found {
    At(usize),
    /// No fill shows an image of the link: the fill was removed or replaced.
    Gone,
    /// Several fills could be it.
    Unclear,
}

/// The fill of `fills` that `edit` links. Paints carry no identity, so only two cases are sure: the
/// only fill showing one of its images, when no other fill showed one; or its place, while the
/// layer's fills are all as they were when it was linked (two fills alike in every way can then
/// swap places unseen, but they also look the same). Anything else is unclear, and no fill is
/// guessed.
fn linked_fill(fills: &[Paint], edit: &ImageEdit) -> Found {
    let ours: Vec<usize> = (0..fills.len()).filter(|&i| image_key(&fills[i]).is_some_and(|k| edit.images.iter().any(|i| i == k))).collect();
    match &ours[..] {
        [] => Found::Gone,
        [only] if !edit.shared => Found::At(*only),
        _ if fills == edit.fills.as_slice() => Found::At(edit.index),
        _ => Found::Unclear,
    }
}

/// The folder Edit in PhotoCraft writes images to, which only this user can reach: on Linux and
/// the BSDs, where the temporary folder is shared by every user, the user's runtime or cache folder.
/// `None` when there is none (no runtime folder or home).
fn edits_dir() -> Option<std::path::PathBuf> {
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .filter(|d| d.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")).filter(|d| d.is_absolute()))?;
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let base = std::env::temp_dir();
    Some(base.join("FigCraft image edits"))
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
    let Some((index, Some(image))) = index.and_then(|i| fills.get(i).map(|f| (i, image_key(f)))) else {
        return Err(bad(cmd, "the layer has no image fill there"));
    };
    let file = crate::asset_handoff::image_file(doc, image).map_err(|why| bad(cmd, why))?;
    let ds = s.ds()?;
    // This fill's link; or the only one of this image that lost track of its fill, which the user
    // now points at. With several such links none is guessed: the fill gets a new file.
    let lost: Vec<usize> = (0..ds.image_edits.len())
        .filter(|&i| {
            let e = &ds.image_edits[i];
            e.id == id && linked_fill(fills, e) == Found::Unclear && e.images.iter().any(|k| k == image)
        })
        .collect();
    let linked = ds.image_edits.iter().position(|e| e.id == id && linked_fill(fills, e) == Found::At(index)).or(match lost[..] {
        [only] => Some(only),
        _ => None,
    });
    let path = match (string(p, "path"), linked) {
        (Some(path), _) => path,
        (None, Some(i)) => ds.image_edits[i].path.clone(),
        (None, None) => {
            let dir = edits_dir().ok_or_else(|| bad(cmd, "there's no folder of your own to write the image to: pass `path`"))?;
            crate::file_access::create_dir_all(&dir)?;
            // Only this user may read or replace the images in it.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| bad(cmd, e.to_string()))?;
            }
            // A file of its own: the process keeps two running apps apart, and a name left by an
            // earlier run (an editor may still have it open) is skipped.
            let stem = format!("{}-{}-{}-{}-{index}", crate::asset_handoff::file_stem(&file.hash), std::process::id(), ds.uid, id.0);
            let taken = |p: &str| crate::file_access::exists(p) || ds.image_edits.iter().any(|e| e.path == p);
            (0..)
                .map(|n| {
                    dir.join(if n == 0 { format!("{stem}.{}", file.ext) } else { format!("{stem}-{n}.{}", file.ext) }).to_string_lossy().into_owned()
                })
                .find(|p| !taken(p))
                .unwrap_or_default()
        }
    };
    let (image, format) = (image.to_string(), file.ext);
    let fills = fills.clone();
    // Editing the same fill again reopens its file: writing over it would lose a save not taken in
    // yet, and one held back goes in now. Otherwise the file is written before any link changes,
    // so a refused write leaves every link as it was.
    let reopen = linked.filter(|&i| ds.image_edits[i].path == path && crate::file_access::exists(&path));
    let written = match reopen {
        Some(_) => None,
        None => {
            let now = crate::file_access::stamp(&path).ok();
            // Another spelling of the same file (relative, `..`, a link) counts as that file.
            let held = |e: &ImageEdit| crate::file_access::same_file(&e.path, &path) && (e.held || now != e.stamp);
            if now.is_some() && ds.image_edits.iter().any(held) {
                return Err(bad(cmd, format!("{path} has a save that isn't in its fill yet: choose another file")));
            }
            crate::file_access::write(&path, &file.bytes)?;
            Some(crate::file_access::stamp(&path).ok())
        }
    };
    let ds = s.ds_mut()?;
    if let Some(Some(stamp)) = &written {
        ds.image_writes.insert(path.clone(), stamp.clone());
    }
    let edits = &mut ds.image_edits;
    let mut edit = match (reopen, written) {
        (Some(i), _) => {
            let mut link = edits.remove(i);
            if link.held {
                (link.stamp, link.held) = (None, false);
            }
            link
        }
        (None, stamp) => {
            if let Some(i) = linked {
                edits.remove(i);
            }
            ImageEdit { id, index, fills: Vec::new(), images: Vec::new(), shared: false, held: false, path: path.clone(), stamp: stamp.flatten() }
        }
    };
    edit.relink(&fills, index);
    edits.retain(|e| e.path != path);
    edits.push(edit);
    s.request_ui("open.photocraft", json!({"path": path}));
    Ok(json!({"path": path, "image": image, "format": format}))
}

/// The files the active document's image fills are being edited in (`image.editInPhotoCraft`).
pub fn edit_paths(s: &Session) -> Vec<String> {
    s.ds().map(|d| d.image_edits.iter().map(|e| e.path.clone()).collect()).unwrap_or_default()
}

/// Whether a file of [`edit_paths`] was saved, removed or brought back since it was last put in its
/// fill, or a waiting save's fill can be told apart again.
pub fn edits_saved(s: &Session) -> bool {
    s.ds().is_ok_and(|d| {
        d.image_edits.iter().any(|e| {
            let stamp = crate::file_access::stamp(&e.path).ok();
            stamp != e.stamp || e.held && stamp.is_some() && d.doc.node(e.id).is_some_and(|n| matches!(linked_fill(&n.fills, e), Found::At(_)))
        })
    })
}

/// After a batch rolled back: a file the batch wrote holds no save of the user's, so its link takes
/// it as already in. A save made before, or one the batch took in, still goes in at the next sync.
pub(crate) fn forget_own_writes(ds: &mut crate::doc_state::DocState) {
    for edit in &mut ds.image_edits {
        let wrote = ds.image_writes.get(&edit.path);
        if wrote.is_some() && wrote != edit.stamp.as_ref() && crate::file_access::stamp(&edit.path).ok().as_ref() == wrote {
            // Nothing waits in the file now either: the batch wrote over it.
            (edit.stamp, edit.held) = (wrote.cloned(), false);
        }
    }
}

fn sync_edits(s: &mut Session, _: &Value) -> Result<Value> {
    // A gesture, text edit or shown version owns the canvas now, or the document is read-only:
    // a call after that ends picks the save up.
    let read_only = s.live_read_only(s.ds()?.uid).is_some();
    let ds = s.ds_mut()?;
    if ds.interaction.is_some() || ds.text_edit.is_some() || ds.preview.is_some() || read_only {
        return Ok(json!({"updated": [], "errors": [], "busy": true}));
    }
    let edits = std::mem::take(&mut ds.image_edits);
    let before = ds.doc.clone();
    let (mut updated, mut errors) = (Vec::new(), Vec::new());
    // Each link's fill is found before any save changes the fills; a deleted layer unlinks.
    let mut kept: Vec<(ImageEdit, Found)> = edits
        .into_iter()
        .filter_map(|e| {
            let found = ds.doc.node(e.id).map(|n| linked_fill(&n.fills, &e))?;
            Some((e, found))
        })
        .collect();
    kept.retain_mut(|(edit, found)| {
        let stamp = crate::file_access::stamp(&edit.path).ok();
        if stamp == edit.stamp && !(edit.held && stamp.is_some() && matches!(found, Found::At(_))) {
            return true;
        }
        // A save may remove the file before writing the new one: the link waits for it to come back.
        if stamp.is_none() {
            edit.stamp = None;
            errors.push(format!("{} is missing: the layer updates when the image is saved there again", edit.path));
            return true;
        }
        // A half-written save fails here and is read again once the editor finishes it (a new stamp).
        edit.stamp = stamp;
        let index = match found {
            Found::At(index) => *index,
            Found::Gone => {
                errors.push(format!("{}: the layer no longer has that image fill, so saving it no longer updates the layer", edit.path));
                return false;
            }
            Found::Unclear => {
                edit.held = true;
                errors.push(format!(
                    "{}: the layer shows this image in more than one fill and they changed, so the save waits: choose Edit in PhotoCraft on the fill again to put it there",
                    edit.path
                ));
                return true;
            }
        };
        // The save goes in now (a damaged one waits for the next save, as any other).
        edit.held = false;
        let doc = ds.doc_mut();
        let put = super::create::read_path(&edit.path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| super::create::add_readable_image(doc, bytes))
            .and_then(|(image, ..)| put_image(doc, &[edit.id], false, Some(index), &image).map_err(|e| e.to_string()));
        match put {
            Ok(_) => updated.push(json!({"id": edit.id, "path": edit.path})),
            Err(e) => errors.push(format!("{}: {e}", edit.path)),
        }
        true
    });
    // Saves that all failed leave no undo step: the document goes back to the one it was.
    if updated.is_empty() {
        ds.doc = before;
    }
    // A link sure of its fill stays sure after these saves changed the layer's fills.
    for (edit, found) in &mut kept {
        if let (Found::At(index), Some(n)) = (&*found, ds.doc.node(edit.id)) {
            edit.relink(&n.fills, *index);
        }
    }
    ds.image_edits = kept.into_iter().map(|(e, _)| e).collect();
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
    crate::cmd::lists::displayed_fills(n)?.iter().rposition(|f| f.visible && matches!(f.kind, PaintKind::Image(_)))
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
    // The crop handles move the sides of an upright image; one turned at an angle or mirrored in its
    // layer (a boolean group of a layer turned or flipped against it) would lose that on an edit.
    if img.scale_mode == ImageScaleMode::Crop
        && let Some(data) = doc.images.get(&img.image)
        && !ImagePaint::is_upright(img.effective_crop(f64::from(data.width), f64::from(data.height), n.width, n.height))
    {
        return Err(refuse("the image is turned at an angle or mirrored in its layer, and crop mode only edits an upright image"));
    }
    // An image already in Crop mode only enters crop mode: no edit, no undo step.
    if img.scale_mode != ImageScaleMode::Crop {
        let data = doc.images.get(&img.image).ok_or_else(|| bad(cmd, "the image's data is missing"))?;
        img.crop = Some(img.placement_crop(f64::from(data.width), f64::from(data.height), n.width, n.height));
        img.scale_mode = ImageScaleMode::Crop;
        put_fill(s.doc_mut()?, id, index, paint)?;
    }
    if s.ds()?.vector_edit.is_some() {
        crate::vectoredit::end(s)?;
    }
    let picker = get(p, "picker").and_then(Value::as_bool).unwrap_or(false);
    s.request_ui(cmd, if picker { json!({"id": id, "index": index, "picker": true}) } else { json!({"id": id, "index": index}) });
    Ok(json!({"id": id, "index": index}))
}

/// Puts `paint` at fill `index` of layer `id`. The characters' shared list becomes the layer's, so
/// the crop shows on every one of them.
fn put_fill(doc: &mut Document, id: NodeId, index: usize, paint: Paint) -> Result<()> {
    let n = doc.get_mut(id)?;
    crate::cmd::lists::take_character_fills(n);
    if let Some(f) = n.fills.get_mut(index) {
        *f = paint;
    }
    // Like any paint edit, the layer leaves its paint style.
    n.styles.fill = None;
    Ok(())
}

/// The most crop mode's zoom (`image.cropZoom`) scales an image, against it just covering its layer.
pub const CROP_ZOOM_MAX: f64 = 5.0;

/// How far crop mode zooms an image whose rectangle in its layer's unit box is `r`: 1 when it just
/// covers the box, less when it leaves part of the box uncovered.
pub fn crop_zoom_of(r: (f64, f64, f64, f64)) -> f64 {
    (r.2 - r.0).abs().min((r.3 - r.1).abs())
}

/// The image fill crop mode's controls edit.
struct CropFill {
    id: NodeId,
    index: usize,
    paint: Paint,
    /// The image's rectangle in the layer's unit box `(x0, y0, x1, y1)`.
    rect: (f64, f64, f64, f64),
    /// The image's own size, turned as the fill turns it.
    image: (f64, f64),
}

/// The one layer `p` names and its image fill at `index` (default its top visible one), as
/// `image.crop` finds it; refused as it refuses a turned or mirrored image, and a tiled one.
fn crop_fill(cmd: &str, s: &Session, p: &Value) -> Result<CropFill> {
    let refuse = |why: &str| EngineError::Disabled(cmd.into(), why.into());
    let [id] = req_targets(cmd, s, p)?[..] else { return Err(refuse("select one layer with an image fill")) };
    let doc = s.doc()?;
    let n = doc.get(id)?;
    let shown =
        crate::cmd::lists::character_fills(n).ok_or_else(|| refuse("the characters have different fills, so there is no one fill to crop"))?;
    let index = match get(p, "index") {
        None | Some(Value::Null) => top_image_fill(n).ok_or_else(|| refuse("the layer has no image fill to crop"))?,
        Some(_) => req_index(cmd, p, "index")?,
    };
    let paint = shown.get(index).cloned().ok_or_else(|| bad(cmd, "no fill at that index"))?;
    let PaintKind::Image(img) = &paint.kind else { return Err(bad(cmd, "that fill is not an image")) };
    if img.scale_mode == ImageScaleMode::Tile {
        return Err(refuse("the image repeats as tiles, so it has no crop"));
    }
    let data = doc.images.get(&img.image).ok_or_else(|| bad(cmd, "the image's data is missing"))?;
    let (iw, ih) = (f64::from(data.width), f64::from(data.height));
    let crop = img.placement_crop(iw, ih, n.width, n.height);
    if !ImagePaint::is_upright(crop) {
        return Err(refuse("the image is turned at an angle or mirrored in its layer, and crop mode only edits an upright image"));
    }
    let image = img.rotated_size(iw, ih);
    Ok(CropFill { id, index, paint, rect: ImagePaint::crop_rect(crop), image })
}

/// [`crop_fill`] for a command that changes the layer's box, with the box's size: a text's box
/// follows its text, so a text is refused.
fn crop_box(cmd: &str, s: &Session, p: &Value) -> Result<(CropFill, f64, f64)> {
    let f = crop_fill(cmd, s, p)?;
    let n = s.doc()?.get(f.id)?;
    if matches!(n.kind, NodeKind::Text(_)) {
        return Err(EngineError::Disabled(cmd.into(), "a text's box follows its text, so cropping doesn't resize it".into()));
    }
    let (w, h) = (n.width, n.height);
    Ok((f, w, h))
}

/// The thinnest side crop mode's box edits make, as a resize does.
const MIN_SIDE: f64 = 0.01;

/// Layer `id`'s box moved to `(x, y)` in its own axes and sized `w` × `h`, its image fills left
/// where they are on the page and what's in it where it is: crop mode's box edits. Its size becomes
/// fixed and lets go of a variable it was bound to, as a resize does. A box that can't be drawn,
/// or that the layer's auto layout won't let it take (a minimum or maximum size), is refused and
/// nothing changes; otherwise the size it took.
fn reframe(cmd: &str, doc: &mut Document, id: NodeId, (x, y, w, h): (f64, f64, f64, f64)) -> Result<Value> {
    if ![x, y, w, h].iter().all(|v| v.is_finite()) || w < MIN_SIDE || h < MIN_SIDE {
        return Err(bad(cmd, "the box would be too thin or too large to draw"));
    }
    let before = doc.clone();
    let bound = crate::cmd::styles::bound_before(doc, &[id]);
    let world = doc.world_transform(id);
    let t = world * Affine::translate((x, y));
    let n = doc.get(id)?;
    let fills = crate::tools::cropped_image_fills(doc, n, world, t, (w, h));
    let keep = n.kind.is_frame_like();
    doc.get_mut(id)?.fills = fills;
    crate::tools::place_box(doc, id, t, (w, h), keep)?;
    let n = doc.get_mut(id)?;
    n.child_layout.sizing_h = Sizing::Fixed;
    n.child_layout.sizing_v = Sizing::Fixed;
    n.styles.fill = None;
    crate::cmd::styles::detach_edited(doc, &bound);
    // Laid out on a copy: the document keeps the layers it changed marked for the checks every
    // command's edit goes through (instances, library copies), and for its own layout pass.
    let mut laid_out = doc.clone();
    crate::normalize(&mut laid_out, &before);
    let n = laid_out.get(id)?;
    let (fw, fh) = (n.width, n.height);
    if (fw - w).abs() > 1e-6 || (fh - h).abs() > 1e-6 {
        *doc = before;
        return Err(EngineError::Disabled(cmd.into(), "the layer's auto layout keeps it from taking that size".into()));
    }
    Ok(json!({"width": fw, "height": fh}))
}

fn crop_ratio(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.cropRatio";
    let (f, w, h) = crop_box(cmd, s, p)?;
    let ratio = match get(p, "ratio") {
        Some(Value::String(r)) if r == "original" => f.image.0 / f.image.1,
        Some(Value::String(r)) => {
            let side = |v: &str| v.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
            r.split_once(':').and_then(|(a, b)| Some(side(a)? / side(b)?)).unwrap_or(f64::NAN)
        }
        v => v.and_then(f64_of).unwrap_or(f64::NAN),
    };
    if !(ratio.is_finite() && ratio > 0.0) {
        return Err(bad(cmd, "ratio: original, \"w:h\" or a number above 0"));
    }
    // About the box's area, no larger than the image, centred where the box was and kept on the image.
    // Square roots taken apart, so a far-out ratio can't overflow the area.
    let (x0, y0, x1, y1) = f.rect;
    let (side, k) = ((w * h).sqrt(), ratio.sqrt());
    let (nw, nh) = (side * k, side / k);
    let fit = (((x1 - x0) * w) / nw).min(((y1 - y0) * h) / nh).min(1.0);
    let (nw, nh) = (nw * fit, nh * fit);
    let at = |mid: f64, len: f64, lo: f64, hi: f64| (mid - len / 2.0).min(hi - len).max(lo);
    reframe(cmd, s.doc_mut()?, f.id, (at(w / 2.0, nw, x0 * w, x1 * w), at(h / 2.0, nh, y0 * h, y1 * h), nw, nh))
}

fn crop_zoom(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.cropZoom";
    let zoom = get(p, "zoom").and_then(f64_of).filter(|z| z.is_finite()).ok_or_else(|| bad(cmd, "zoom: a number"))?.clamp(1.0, CROP_ZOOM_MAX);
    let CropFill { id, index, mut paint, rect, .. } = crop_fill(cmd, s, p)?;
    let k = zoom / crop_zoom_of(rect).max(1e-9);
    // Scaled about the middle of the box, then slid back over a side it left uncovered.
    let axis = |a: f64, b: f64| {
        let (a, b) = (0.5 + (a - 0.5) * k, 0.5 + (b - 0.5) * k);
        let slide = if a > 0.0 { -a } else { (1.0 - b).max(0.0) };
        (a + slide, b + slide)
    };
    let ((x0, x1), (y0, y1)) = (axis(rect.0, rect.2), axis(rect.1, rect.3));
    if let PaintKind::Image(img) = &mut paint.kind {
        img.crop = Some(ImagePaint::crop_from_rect(x0, y0, x1, y1));
        img.scale_mode = ImageScaleMode::Crop;
    }
    put_fill(s.doc_mut()?, id, index, paint)?;
    Ok(json!({"zoom": zoom}))
}

fn resize_to_fit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.resizeToFit";
    let (f, w, h) = crop_box(cmd, s, p)?;
    let (x0, y0, x1, y1) = f.rect;
    reframe(cmd, s.doc_mut()?, f.id, (x0 * w, y0 * h, (x1 - x0) * w, (y1 - y0) * h))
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
