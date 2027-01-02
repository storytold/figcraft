//! Uno code as a folder (`inspect.exportUno`): the C# Markup file `inspect.code {language: uno}`
//! writes for a layer, with every PNG asset it refers to at the path the code uses
//! (`ms-appx:///Assets/<name>.png` is `Assets/<name>.png` in the folder). An image fill's picture
//! is the file's own PNG, or the picture re-encoded as PNG when the file holds another format; a
//! layer drawn as an image (what a path can't draw) is rendered by itself at 2x in its own
//! coordinates (none of the frames around it), visible, and without its own opacity and rotation,
//! all of which the code applies.

use base64::Engine as _;
use figcraft_doc::{Document, ExportFormat, ExportSetting, NodeId};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::cmd::file::export_file;
use crate::codegen::{CodeLang, UnoAsset, UnoAssetSource, code_for, cs_ident, with_assets};
use crate::file_access;
use crate::params::{boolean, get, targets};
use crate::{EngineError, Result, Session, bad, spec};

/// The folder the code's assets go in, as `ms-appx:///Assets` names it.
const ASSETS_DIR: &str = "Assets";
/// The scale a layer drawn as an image is rendered at: the code gives it its size in pixels.
const RENDER_SCALE: f64 = 2.0;
/// Most bytes the files of one zip add up to: they, the archive and its base64 copy are all in
/// memory at once (in the browser too).
const MAX_ZIP_BYTES: usize = 256 << 20;

/// A file of the export: its path in the folder (`/`-separated), its bytes, what it is and the
/// layer it comes from.
pub struct ExportedFile {
    pub path: String,
    pub bytes: Vec<u8>,
    /// `code`, `original` (an image fill's PNG as the file holds it), `converted` (an image fill
    /// re-encoded as PNG) or `rendered` (a layer drawn as an image).
    pub source: &'static str,
    pub layer: Option<NodeId>,
}

/// A referenced asset that couldn't be made, and why.
pub struct Skipped {
    pub path: String,
    pub layer: NodeId,
    pub why: String,
}

/// The Uno code for layer `id` and the files of its folder: the `.cs` file first, then each PNG
/// it refers to (in the order the code names them), and the assets that couldn't be made.
pub fn uno_files(doc: &Document, id: NodeId) -> (Vec<ExportedFile>, Vec<Skipped>) {
    files_for(doc, id, false)
}

fn files_for(doc: &Document, id: NodeId, include_notes: bool) -> (Vec<ExportedFile>, Vec<Skipped>) {
    let (code, assets) = with_assets(|| code_for(doc, id, CodeLang::Uno));
    let path = format!("{}.cs", file_class(doc, id, &code));
    let code = if include_notes { crate::codegen::CodeComments::new(doc, id, CodeLang::Uno).insert(code) } else { code };
    let mut files = vec![ExportedFile { path, bytes: code.into_bytes(), source: "code", layer: Some(id) }];
    let mut skipped = Vec::new();
    // Layers drawn as images are rendered from one copy without their opacity and rotation.
    let plain = assets.iter().any(|a| a.source == UnoAssetSource::Layer).then(|| without_own_transform(doc, &assets));
    for a in &assets {
        let path = format!("{ASSETS_DIR}/{}.png", a.name);
        let made = match &a.source {
            UnoAssetSource::Image(key) => image_png(doc, key),
            UnoAssetSource::Layer => layer_png(plain.as_ref().unwrap_or(doc), a.id).map(|b| (b, "rendered")),
        };
        match made {
            Ok((bytes, source)) => files.push(ExportedFile { path, bytes, source, layer: Some(a.id) }),
            Err(why) => skipped.push(Skipped { path, layer: a.id, why }),
        }
    }
    (files, skipped)
}

/// The name of the `.cs` file: the class the code declares, else the layer's name as one.
/// Windows device names (`Con.cs`) get a leading `_`.
fn file_class(doc: &Document, id: NodeId, code: &str) -> String {
    let declared =
        code.split("partial class ").nth(1).map(|rest| rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>());
    let class = match declared {
        Some(c) if !c.is_empty() => c,
        _ => cs_ident(doc.node(id).map_or("", |n| n.name.as_str()), true, "Layer"),
    };
    file_access::escape_device_names(&class)
}

/// A copy of `doc` in which each layer drawn as an image stands by itself in its own coordinates:
/// moved onto its page, so no frame or group around it turns, scales or clips the picture (the
/// code places it inside those already), visible (a hidden layer a component property shows is
/// still in the code), and without the opacity and rotation of its own the code sets on the
/// `Image`. Its children keep their own visibility.
fn without_own_transform(doc: &Document, assets: &[UnoAsset]) -> Document {
    let mut tmp = doc.clone();
    for a in assets.iter().filter(|a| a.source == UnoAssetSource::Layer) {
        let Some(own) = tmp.node(a.id).map(|n| n.transform) else { continue };
        if let Some(page) = tmp.page_of(a.id)
            && tmp.node(a.id).and_then(|n| n.parent) != Some(page)
        {
            let _ = tmp.reparent(a.id, page, None);
        }
        let Some(n) = tmp.node_mut(a.id) else { continue };
        n.visible = true;
        n.opacity = 1.0;
        let rot = figcraft_geom::rotation_degrees(own);
        n.transform = if rot.abs() > 0.01 && rot.is_finite() {
            figcraft_geom::Affine::IDENTITY
        } else {
            // A flip stays: the code doesn't write one.
            let [a, b, c, d, _, _] = own.as_coeffs();
            figcraft_geom::Affine::new([a, b, c, d, 0.0, 0.0])
        };
    }
    tmp
}

/// An image fill's picture as PNG bytes: the file's own when it is a PNG, else re-encoded.
fn image_png(doc: &Document, key: &str) -> std::result::Result<(Vec<u8>, &'static str), String> {
    let handed = crate::asset_handoff::image_file(doc, key).map_err(str::to_string)?;
    if handed.ext == "png" {
        return Ok((handed.bytes.as_ref().clone(), "original"));
    }
    let pixels = figcraft_render::images::decode(&handed.bytes).ok_or_else(|| "the image can't be decoded".to_string())?;
    figcraft_render::encode_png(&pixels).map(|b| (b, "converted"))
}

/// Layer `id` drawn by itself as a PNG at [`RENDER_SCALE`].
fn layer_png(doc: &Document, id: NodeId) -> std::result::Result<Vec<u8>, String> {
    let setting = ExportSetting { format: ExportFormat::Png, ..Default::default() };
    export_file(doc, &[id], &setting, RENDER_SCALE).map(|(bytes, _)| bytes).map_err(|e| e.to_string())
}

fn export_uno(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.exportUno";
    let dir = match get(p, "dir") {
        None | Some(Value::Null) => None,
        Some(Value::String(d)) if !d.trim().is_empty() => Some(d.clone()),
        Some(_) => return Err(bad(cmd, "dir: a folder")),
    };
    let zip = dir.is_none() && boolean(p, "zip").unwrap_or(false);
    let id = targets(s, p).first().copied().ok_or_else(|| bad(cmd, "select a layer"))?;
    let doc = s.doc()?;
    if !doc.contains(id) {
        return Err(bad(cmd, "no such layer"));
    }
    let (files, skipped) = files_for(doc, id, boolean(p, "includeAnnotations").unwrap_or(false));
    if zip && files.iter().map(|f| f.bytes.len()).sum::<usize>() > MAX_ZIP_BYTES {
        return Err(bad(cmd, format!("the files would pass {} MB as one zip: export to a folder", MAX_ZIP_BYTES >> 20)));
    }
    let mut listed = Vec::with_capacity(files.len());
    for f in &files {
        let mut entry = json!({"path": f.path, "bytes": f.bytes.len(), "source": f.source, "id": f.layer});
        match &dir {
            Some(d) => {
                let path = std::path::Path::new(d).join(&f.path);
                if let Some(parent) = path.parent() {
                    file_access::create_dir_all(parent)?;
                }
                file_access::write(&path, &f.bytes)?;
                entry["file"] = json!(path.to_string_lossy());
            }
            None if zip => {}
            None => entry["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&f.bytes)),
        }
        listed.push(entry);
    }
    let skipped: Vec<Value> = skipped.iter().map(|k| json!({"path": k.path, "id": k.layer, "why": k.why})).collect();
    let mut out = json!({"files": listed, "skipped": skipped});
    if let Some(d) = &dir {
        out["dir"] = json!(d);
    }
    if zip {
        let archive =
            figcraft_format::zip_files(files.iter().map(|f| (f.path.as_str(), f.bytes.as_slice()))).map_err(|e| EngineError::Other(e.to_string()))?;
        out["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&archive));
    }
    Ok(out)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "inspect.exportUno",
        "Export Uno code to folder",
        "{id? (default the selection), dir? (folder to write into), includeAnnotations? (layer notes as comments, default false), zip? (no dir: the files come back as one base64 zip `data`; neither: each file comes back as base64 `data`)}  the layer's Uno C# Markup as `<Class>.cs` and every PNG the code refers to at the path it uses, `Assets/<name>.png` (lowercase, unique, safe on every file system): image fills as the file's PNG (other formats re-encoded), layers a path can't draw rendered at 2x without their own opacity and rotation. Files already there are replaced  → {files: [{path, bytes, source: code|original|converted|rendered, id, file? | data?}], skipped: [{path, id, why}], dir?, data? (zip)}",
        false,
        export_uno
    )]
}
