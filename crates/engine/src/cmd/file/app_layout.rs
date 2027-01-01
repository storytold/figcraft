//! `file.exportLayers {layout}` (#1689): layers exported as PNGs in the folders an app project
//! reads images from, so they drop into a Flutter, iOS or Android project as they are.
//!
//! - Flutter: resolution-aware assets, the 1x file at `name.png` and the others in `2.0x/` and
//!   `3.0x/` folders beside it (Flutter docs, "Adding assets and images").
//! - iOS: an asset catalog image set, `name.imageset/` with `name.png`, `name@2x.png`,
//!   `name@3x.png` and the `Contents.json` that lists them (Apple's Asset Catalog Format Reference).
//! - Android: one `drawable-<density>/name.png` per density, mdpi (1x), hdpi (1.5x), xhdpi (2x),
//!   xxhdpi (3x) and xxxhdpi (4x) (Android docs, "Support different pixel densities"). A layer
//!   drawn only by vector shapes in its own paints (no vector region painted apart) is instead one
//!   `drawable/name.xml` Vector Drawable, which scales to every density (Android docs, "Vector
//!   images overview" and "Drawable resources"), unless `vectorDrawables` is false.
//!
//! Names are lower snake case (`Home Icon` → `home_icon`): Android resource names allow only
//! `a-z`, `0-9` and `_` and start with a letter, and Flutter's style asks for the same.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use figcraft_doc::{Document, ExportFormat, ExportSetting, ExportSize, NodeId};
use serde_json::{Value, json};

use super::export::ExportJob;
use crate::params::{bool_of, get, string};
use crate::{Result, bad};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum AppLayout {
    Flutter,
    Ios,
    Android,
}

/// `layout`: `flat` (or none) for the layers' own export settings, else an app layout.
pub(super) fn layout_param(cmd: &str, p: &Value) -> Result<Option<AppLayout>> {
    match string(p, "layout").as_deref() {
        None | Some("flat") => Ok(None),
        Some("flutter") => Ok(Some(AppLayout::Flutter)),
        Some("ios") => Ok(Some(AppLayout::Ios)),
        Some("android") => Ok(Some(AppLayout::Android)),
        Some(o) => Err(bad(cmd, format!("layout: flat, flutter, ios or android, not {o:?}"))),
    }
}

/// `vectorDrawables` (android only, default true): vector-only layers as `drawable/name.xml`.
pub(super) fn vector_drawables_param(cmd: &str, p: &Value, layout: Option<AppLayout>) -> Result<bool> {
    match get(p, "vectorDrawables") {
        None | Some(Value::Null) => Ok(true),
        Some(_) if layout != Some(AppLayout::Android) => Err(bad(cmd, "vectorDrawables goes only with layout android")),
        Some(v) => bool_of(v).ok_or_else(|| bad(cmd, "vectorDrawables: true or false")),
    }
}

/// Which files of the other form of a resource written (see [`android_other_forms`]) an export
/// may remove.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Replace {
    /// None: finding any refuses the export.
    No,
    /// `replace: true`: whatever is found.
    All,
    /// `replace: [paths]`: only these files, relative to `dir`, as a person approved them; finding
    /// any other refuses the export, so a folder that changed since can't lose a file nobody saw.
    Only(BTreeSet<String>),
}

impl Replace {
    pub(super) fn allows(&self, file: &str) -> bool {
        match self {
            Self::No => false,
            Self::All => true,
            Self::Only(files) => files.contains(file),
        }
    }
}

/// `replace` (android only, default false): true, or the list of files that may be removed.
pub(super) fn replace_param(cmd: &str, p: &Value, layout: Option<AppLayout>) -> Result<Replace> {
    match get(p, "replace") {
        None | Some(Value::Null) => Ok(Replace::No),
        Some(_) if layout != Some(AppLayout::Android) => Err(bad(cmd, "replace goes only with layout android")),
        Some(Value::Array(files)) => files
            .iter()
            .map(|f| f.as_str().map(String::from))
            .collect::<Option<BTreeSet<String>>>()
            .map(Replace::Only)
            .ok_or_else(|| bad(cmd, "replace: true, false or a list of file paths")),
        Some(Value::Bool(true)) => Ok(Replace::All),
        Some(Value::Bool(false)) => Ok(Replace::No),
        Some(_) => Err(bad(cmd, "replace: true, false or a list of file paths")),
    }
}

impl AppLayout {
    /// Each scale with the file it writes, for asset `name` (folders kept for Flutter only).
    fn files(self, name: &str) -> Vec<(f64, String)> {
        match self {
            Self::Flutter => {
                let (dir, file) = name.rsplit_once('/').map_or((String::new(), name), |(d, f)| (format!("{d}/"), f));
                [1.0, 2.0, 3.0].map(|k| (k, if k == 1.0 { format!("{name}.png") } else { format!("{dir}{k:.1}x/{file}.png") })).to_vec()
            }
            Self::Ios => [(1.0, ""), (2.0, "@2x"), (3.0, "@3x")].map(|(k, at)| (k, format!("{name}.imageset/{name}{at}.png"))).to_vec(),
            Self::Android => [("mdpi", 1.0), ("hdpi", 1.5), ("xhdpi", 2.0), ("xxhdpi", 3.0), ("xxxhdpi", 4.0)]
                .map(|(d, k)| (k, format!("drawable-{d}/{name}.png")))
                .to_vec(),
        }
    }
}

/// A layer name as an asset name: lower snake case ASCII, words split at spaces, punctuation and
/// lower-to-upper case changes; with `folders`, each `/` keeps its folder, else joins with `_`.
/// Never empty, and it starts with a letter. A part that is a Windows device name (`con`, `aux`,
/// `com1`…), which can't be a file or folder there, gets a trailing `_` (`con_`): the `_` prefix
/// the flat export uses would break the starting letter Android resource names need.
pub(super) fn asset_name(layer: &str, folders: bool) -> String {
    let word = |seg: &str| {
        let mut out = String::new();
        let mut prev_lower = false;
        for c in seg.chars() {
            if c.is_ascii_alphanumeric() {
                if c.is_ascii_uppercase() && prev_lower {
                    out.push('_');
                }
                out.push(c.to_ascii_lowercase());
                prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            } else {
                if !out.is_empty() && !out.ends_with('_') {
                    out.push('_');
                }
                prev_lower = false;
            }
        }
        out.trim_end_matches('_').to_string()
    };
    let parts: Vec<String> = layer.split('/').map(word).filter(|s| !s.is_empty()).take(32).collect();
    let name = parts.join(if folders { "/" } else { "_" });
    let name = if name.starts_with(|c: char| c.is_ascii_lowercase()) { name } else { format!("image_{name}").trim_end_matches('_').to_string() };
    name.split('/')
        .map(|part| if crate::file_access::device_name(part) { format!("{part}_") } else { part.to_string() })
        .collect::<Vec<_>>()
        .join("/")
}

/// Android resource names become fields in R.drawable and must be valid Java identifiers.
fn java_reserved(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "abstract",
        "assert",
        "boolean",
        "break",
        "byte",
        "case",
        "catch",
        "char",
        "class",
        "const",
        "continue",
        "default",
        "do",
        "double",
        "else",
        "enum",
        "extends",
        "false",
        "final",
        "finally",
        "float",
        "for",
        "goto",
        "if",
        "implements",
        "import",
        "instanceof",
        "int",
        "interface",
        "long",
        "native",
        "new",
        "null",
        "package",
        "private",
        "protected",
        "public",
        "return",
        "short",
        "static",
        "strictfp",
        "super",
        "switch",
        "synchronized",
        "this",
        "throw",
        "throws",
        "transient",
        "true",
        "try",
        "void",
        "volatile",
        "while",
    ];
    RESERVED.contains(&name)
}

/// The Android files that hold the other form of a resource `jobs` write: a resource's density
/// PNGs when it is written as `drawable/name.xml`, and `drawable/name.xml` when it is written as
/// PNGs. Left in a project beside the new form, they are stale, and Android can keep picking
/// them (a density folder wins over `drawable/` on a screen of that density).
pub(super) fn android_other_forms(jobs: &[ExportJob]) -> Vec<String> {
    let mut other = BTreeSet::new();
    for job in jobs {
        if let Some(name) = job.file.strip_prefix("drawable/").and_then(|f| f.strip_suffix(".xml")) {
            other.extend(AppLayout::Android.files(name).into_iter().map(|(_, f)| f));
        } else if let Some((_, file)) = job.file.split_once('/')
            && let Some(name) = file.strip_suffix(".png")
        {
            other.insert(format!("drawable/{name}.xml"));
        }
    }
    other.into_iter().collect()
}

/// Inspect both the resource directory and its entry without following a redirect.
fn resource_exists(dir: &str, file: &str) -> Result<bool> {
    fn redirected(meta: &std::fs::Metadata) -> bool {
        #[cfg(windows)]
        {
            std::os::windows::fs::MetadataExt::file_attributes(meta) & 0x400 != 0
        }
        #[cfg(not(windows))]
        {
            meta.is_symlink()
        }
    }
    let path = Path::new(dir).join(file);
    let folder = path.parent().ok_or_else(|| bad("file.exportLayers", "missing resource folder"))?;
    let Some(meta) = crate::file_access::optional_link_metadata(folder)? else { return Ok(false) };
    if redirected(&meta) || !meta.is_dir() {
        return Err(bad("file.exportLayers", format!("{} is not a regular resource directory", folder.display())));
    }
    let Some(meta) = crate::file_access::optional_link_metadata(&path)? else { return Ok(false) };
    if redirected(&meta) || !meta.is_file() {
        return Err(bad("file.exportLayers", format!("{file} is not a regular resource file")));
    }
    Ok(true)
}

pub(super) fn resource_stamp(dir: &str, file: &str) -> Result<Option<String>> {
    if resource_exists(dir, file)? { Ok(Some(crate::file_access::stamp(Path::new(dir).join(file))?.to_text())) } else { Ok(None) }
}

pub(super) fn other_forms_in(jobs: &[ExportJob], dir: &str) -> Result<BTreeMap<String, String>> {
    for job in jobs {
        resource_exists(dir, &job.file)?;
    }
    let mut found = BTreeMap::new();
    for file in android_other_forms(jobs) {
        if let Some(stamp) = resource_stamp(dir, &file)? {
            found.insert(file, stamp);
        }
    }
    Ok(found)
}

/// Current generations of the files the Android export would replace, keyed by relative name.
pub fn android_conflicts(doc: &Document, ids: &[NodeId], vector_drawables: bool, dir: &str) -> Result<BTreeMap<String, String>> {
    let plan = layout_jobs(doc, ids, AppLayout::Android, vector_drawables, super::export::MAX_EXPORT_FILES);
    other_forms_in(&plan.jobs, dir)
}

/// The files `file.exportLayers {ids, layout: "android", vectorDrawables}` writes, relative to its
/// folder: the export's plan, which an app compares before acting on an answer given for it.
pub fn android_files(doc: &Document, ids: &[NodeId], vector_drawables: bool) -> Vec<String> {
    let plan = layout_jobs(doc, ids, AppLayout::Android, vector_drawables, super::export::MAX_EXPORT_FILES);
    plan.jobs.into_iter().map(|j| j.file).collect()
}

pub(super) struct ExportPlan {
    pub jobs: Vec<ExportJob>,
    pub extra: Vec<(String, Vec<u8>)>,
    pub skipped: usize,
}

/// The PNGs exporting `ids` in `layout` makes (one per scale, at most `limit` files with the extra), and the extra
/// files it needs: each iOS image set's `Contents.json`. Repeated names get `_2`, `_3`…. With
/// `vector_drawables`, an Android layer drawn only by vector shapes is one Vector Drawable instead.
/// The final count includes each layer occurrence skipped, even a repeated ID.
pub(super) fn layout_jobs(doc: &Document, ids: &[NodeId], layout: AppLayout, vector_drawables: bool, limit: usize) -> ExportPlan {
    let mut skipped = ids.len();
    let mut used = BTreeSet::new();
    let (mut jobs, mut extra) = (Vec::new(), Vec::new());
    for &id in ids {
        let Some(n) = doc.node(id) else { continue };
        let mut base = asset_name(&n.name, layout == AppLayout::Flutter);
        if layout == AppLayout::Android && java_reserved(&base) {
            base = format!("image_{base}");
        }
        let Some(name) = (1..).map(|k| if k == 1 { base.clone() } else { format!("{base}_{k}") }).find(|f| used.insert(f.clone())) else { continue };
        let vector = layout == AppLayout::Android && vector_drawables && crate::devinspect::vector_shapes_only(doc, id);
        let (format, files) = if vector {
            (ExportFormat::VectorDrawable, vec![(1.0, format!("drawable/{name}.xml"))])
        } else {
            (ExportFormat::Png, layout.files(&name))
        };
        // An iOS image set's Contents.json counts toward the limit too.
        let written = jobs.len() + extra.len() + files.len() + usize::from(layout == AppLayout::Ios);
        if written > limit {
            break;
        }
        if layout == AppLayout::Ios {
            let images: Vec<Value> =
                files.iter().map(|(k, f)| json!({"filename": f.rsplit('/').next(), "idiom": "universal", "scale": format!("{k}x")})).collect();
            let contents = json!({"images": images, "info": {"author": "figcraft", "version": 1}});
            extra.push((format!("{name}.imageset/Contents.json"), serde_json::to_vec_pretty(&contents).unwrap_or_default()));
        }
        skipped -= 1;
        for (k, file) in files {
            let setting = ExportSetting { size: ExportSize::Scale { value: k }, format, ..Default::default() };
            jobs.push(ExportJob { id, setting, file });
        }
    }
    ExportPlan { jobs, extra, skipped }
}
