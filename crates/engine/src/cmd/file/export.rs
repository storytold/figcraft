use super::load::{ext, write};
use super::save::thumbnail;
use super::*;
use crate::params::{f64_of, req_targets};

/// Encode `ids` (or the page) in `format` at `scale`.
pub fn export_bytes(doc: &Document, ids: &[NodeId], format: ExportFormat, scale: f64) -> Result<Vec<u8>> {
    export_bytes_with(doc, ids, &ExportSetting { format, ..Default::default() }, scale)
}

/// `ids` (or the page) in `format` at `scale` as the canvas draws them, fills hidden from exports
/// included: for what shows the design rather than exporting it (screenshots, previews).
pub fn design_bytes(doc: &Document, ids: &[NodeId], format: ExportFormat, scale: f64) -> Result<Vec<u8>> {
    super::encode_file(doc, ids, &ExportSetting { format, ..Default::default() }, scale).map(|(bytes, _)| bytes)
}

/// The page area exporting `ids` with `setting` covers: what they paint (a clipping frame's own
/// area), or their boxes with "include bounding box" and for slices. Hidden layers paint nothing,
/// so they take no room next to visible ones (a hidden-only export keeps its own area).
pub fn export_area(doc: &Document, ids: &[NodeId], setting: &ExportSetting) -> Option<figcraft_geom::Rect> {
    let any_visible = ids.iter().any(|i| doc.node(*i).is_some_and(|n| n.visible));
    ids.iter()
        .filter_map(|i| {
            let node = doc.node(*i);
            let slice = node.is_some_and(|n| matches!(n.kind, NodeKind::Slice));
            if setting.include_bounding_box || slice {
                doc.world_bounds(*i)
            } else if any_visible && node.is_some_and(|n| !n.visible) {
                None
            } else {
                figcraft_render::export_bounds(doc, *i)
            }
        })
        .reduce(|a, b| a.union(b))
}

/// What an export of `ids` draws, bottom to top: the layers themselves, or (contents only off)
/// every top-level layer of their page, so whatever shows in the area is in. A slice paints nothing
/// itself: with contents only on, a slice inside a frame or group draws that frame or group, and a
/// slice anywhere else draws every top-level layer of its page.
pub fn drawn_layers(doc: &Document, ids: &[NodeId], setting: &ExportSetting) -> Vec<NodeId> {
    let Some(page) = ids.first().and_then(|i| doc.page_of(*i)).and_then(|p| doc.node(p)) else {
        return crate::cmd::edit::z_sorted(doc, ids);
    };
    if !setting.contents_only {
        return page.children.clone();
    }
    let mut own = Vec::with_capacity(ids.len());
    for &i in ids {
        if !doc.node(i).is_some_and(|n| matches!(n.kind, NodeKind::Slice)) {
            own.push(i);
            continue;
        }
        match slice_container(doc, i) {
            Some(c) => own.push(c),
            None => return page.children.clone(),
        }
    }
    own.sort_unstable();
    own.dedup();
    crate::cmd::edit::z_sorted(doc, &crate::cmd::edit::roots(doc, &own))
}

/// The top-level layers of the page of `ids`, bottom to top: what a background blur or glass in an
/// export of `ids` reads from (empty when `ids` are on no page).
pub fn backdrop_layers(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    ids.first().and_then(|i| doc.page_of(*i)).and_then(|p| doc.node(p)).map(|p| p.children.clone()).unwrap_or_default()
}

/// The frame or group a slice sits in: None on the page or in a section.
fn slice_container(doc: &Document, slice: NodeId) -> Option<NodeId> {
    let parent = doc.node(slice)?.parent?;
    doc.node(parent).is_some_and(|p| p.kind.is_frame_like() || matches!(p.kind, NodeKind::Group)).then_some(parent)
}

/// [`export_bytes`] with an export setting's format and options (its size is `scale`: see
/// [`export_scale`]): contents only, include bounding box, the SVG, PDF and Vector Drawable options.
pub fn export_bytes_with(doc: &Document, ids: &[NodeId], setting: &ExportSetting, scale: f64) -> Result<Vec<u8>> {
    export_file(doc, ids, setting, scale).map(|(bytes, _)| bytes)
}

/// Name for the clipboard's outer SVG viewport and its suggested filename.
pub fn clipboard_selection_name<'a>(doc: &'a Document, ids: &[NodeId]) -> &'a str {
    match ids {
        [id] => doc.node(*id).map_or("Selection", |n| n.name.as_str()),
        _ => "Selection",
    }
}

/// The selected layers as clipboard SVG, with their exact names and hidden state.
pub fn copy_svg(doc: &Document, ids: &[NodeId]) -> Option<String> {
    let setting = ExportSetting::default();
    let area = export_area(doc, ids, &setting)?;
    let name = clipboard_selection_name(doc, ids);
    let opts = figcraft_svg::SvgOptions { bounds: Some(area), clipboard_name: Some(name.to_owned()), ..Default::default() };
    figcraft_svg::export_svg(&doc.in_srgb(), &drawn_layers(doc, ids, &setting), &opts)
}

/// What Copy as PNG puts on the clipboard: the layers together, at 2x (in the document's colour
/// profile; the clipboard wants sRGB).
pub fn copy_png(doc: &Document, ids: &[NodeId]) -> Option<figcraft_render::Pixmap> {
    let doc = &*doc.for_export();
    let area = export_area(doc, ids, &ExportSetting::default())?;
    figcraft_render::render_area(doc, &crate::cmd::edit::z_sorted(doc, ids), area, 2.0)
}

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export";
    let whole_file = match string(p, "format") {
        Some(f) => f.to_ascii_lowercase(),
        None => string(p, "path").map(|pp| ext(&pp)).unwrap_or_default(),
    };
    match whole_file.as_str() {
        "fig" => return export_fig(s, p),
        "jam" => return export_jam(s, p),
        "penpot" => return export_penpot(s, p),
        "csv" => return export_csv(s, p),
        _ => {}
    }
    let doc = s.doc()?;
    let ids = export_ids(s, p)?;
    let mut setting = export_setting(cmd, ExportSetting::default(), p)?;
    if string(p, "format").is_none()
        && let Some(f) = string(p, "path").and_then(|pp| ExportFormat::from_ext(&ext(&pp)))
    {
        setting.format = f;
    }
    let scale = match size_param(cmd, p)? {
        Some(_) => export_scale(doc, &ids, &setting),
        None => num_or(p, "scale", 1.0).clamp(0.01, ExportSize::MAX_SCALE),
    };
    let format = setting.format;
    let (bytes, warnings) = export_file(doc, &ids, &setting, scale)?;
    let mut out = match string(p, "path") {
        Some(path) => {
            write(&path, &bytes)?;
            json!({"path": path, "bytes": bytes.len(), "format": format.ext()})
        }
        None => json!({"format": format.ext(), "data": base64::engine::general_purpose::STANDARD.encode(&bytes)}),
    };
    // Android Vector Drawables say what they changed or left out (an empty list when nothing).
    if format == ExportFormat::VectorDrawable {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The whole document as a `.fig` file (experimental: only round trips through our own importer
/// are verified), with the warnings about what was left out.
pub(super) fn export_fig(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let (bytes, warnings) = fig_bytes(doc)?;
    match string(p, "path") {
        Some(path) => {
            write(&path, &bytes)?;
            Ok(json!({"path": path, "bytes": bytes.len(), "format": "fig", "warnings": warnings}))
        }
        None => Ok(json!({"format": "fig", "data": base64::engine::general_purpose::STANDARD.encode(&bytes), "warnings": warnings})),
    }
}

/// A board as a FigJam `.jam` file (experimental, as `.fig`), with the warnings about what was
/// left out or written as plain layers. A design file is refused.
fn export_jam(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    if !crate::board::is_board(doc) {
        return Err(EngineError::Disabled("file.export".into(), "only a board exports as .jam: export a design file as .fig".into()));
    }
    let (bytes, warnings) = jam_bytes(doc)?;
    match string(p, "path") {
        Some(path) => {
            write(&path, &bytes)?;
            Ok(json!({"path": path, "bytes": bytes.len(), "format": "jam", "warnings": warnings}))
        }
        None => Ok(json!({"format": "jam", "data": base64::engine::general_purpose::STANDARD.encode(&bytes), "warnings": warnings})),
    }
}

/// Board `doc` as a `.jam` file (with a thumbnail) and the warnings about what was left out or
/// written as plain layers; a design file is refused.
pub fn jam_bytes(doc: &Document) -> Result<(Vec<u8>, Vec<String>)> {
    figcraft_format::fig::export_jam(doc, thumbnail(doc).as_deref()).map_err(|e| EngineError::Other(e.to_string()))
}

/// The selected stickies, or the selected board table's cells, as a CSV file (RFC 4180) that
/// `file.import` reads back as a table: see [`crate::board_table::csv_rows`]. `warnings` lists
/// the CSV import's limits the file passes; the file itself keeps everything.
fn export_csv(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export";
    crate::board::require(s, cmd)?;
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc()?;
    let rows = crate::board_table::csv_rows(doc, &ids).map_err(|why| EngineError::Disabled(cmd.into(), why.into()))?;
    let bytes = crate::board_table::csv_text(&rows).into_bytes();
    let mut out = match string(p, "path") {
        Some(path) => {
            write(&path, &bytes)?;
            json!({"path": path, "bytes": bytes.len(), "format": "csv"})
        }
        None => json!({"format": "csv", "data": base64::engine::general_purpose::STANDARD.encode(&bytes)}),
    };
    out["rows"] = json!(rows.len());
    out["warnings"] = json!(crate::board_table::csv_import_limits(&rows, bytes.len()));
    Ok(out)
}

fn export_penpot(s: &mut Session, p: &Value) -> Result<Value> {
    let (bytes, warnings) = penpot_bytes(s.doc()?)?;
    match string(p, "path") {
        Some(path) => {
            write(&path, &bytes)?;
            Ok(json!({"path": path, "bytes": bytes.len(), "format": "penpot", "warnings": warnings}))
        }
        None => Ok(json!({"format": "penpot", "data": base64::engine::general_purpose::STANDARD.encode(&bytes), "warnings": warnings})),
    }
}

pub fn penpot_bytes(doc: &Document) -> Result<(Vec<u8>, Vec<String>)> {
    figcraft_format::penpot::export(doc).map_err(|e| EngineError::Other(e.to_string()))
}

/// `doc` as a `.fig` file (with a thumbnail) and the warnings about what was left out.
pub fn fig_bytes(doc: &Document) -> Result<(Vec<u8>, Vec<String>)> {
    figcraft_format::fig::export(doc, thumbnail(doc).as_deref()).map_err(|e| EngineError::Other(e.to_string()))
}

/// The scale that gives `ids` (their export area together) `setting`'s export size.
pub fn export_scale(doc: &Document, ids: &[NodeId], setting: &ExportSetting) -> f64 {
    // Measured as [`export_file`] draws it, fills hidden from exports left out.
    let doc = &*doc.for_export();
    // Size-based exports ask for bounds before encoding. Let encoding report the depth error
    // without entering a recursive bounds walk here; SVG/PDF do not use this raster scale.
    if setting.format.is_vector() && figcraft_render::check_export_depth(doc, ids).is_err() {
        return 1.0;
    }
    export_area(doc, ids, setting).map_or(1.0, |b| setting.size.scale_for(b.width(), b.height()))
}

/// `e` with the `size` ("2x", "512w", "512h" or `{by, value}`), `suffix`, `format` and the
/// format options (`quality`, `vdCompat`, `pdfQuality`, PDF print options, the SVG flags) that `p`
/// sets.
pub(in crate::cmd) fn export_setting(cmd: &str, mut e: ExportSetting, p: &Value) -> Result<ExportSetting> {
    if let Some(size) = size_param(cmd, p)? {
        e.size = size;
    }
    if let Some(s) = string(p, "suffix") {
        e.suffix = s.chars().filter(|c| !c.is_control()).take(200).collect();
    }
    if let Some(f) = string(p, "format") {
        e.format = ExportFormat::from_ext(&f).ok_or_else(|| bad(cmd, "format: png|jpg|svg|pdf|webp|xml"))?;
    }
    if let Some(c) = vd_compat_param(cmd, p)? {
        e.vd_compat = c;
    }
    if let Some(c) = color_profile_param(cmd, p)? {
        e.color_profile = c;
    }
    if let Some(q) = quality_param(cmd, p)? {
        e.quality = q;
    }
    if let Some(q) = pdf_quality_param(cmd, p)? {
        e.pdf_quality = q;
    }
    e.print = print_param(cmd, p, e.print)?;
    for (key, slot) in [
        ("contentsOnly", &mut e.contents_only),
        ("includeBoundingBox", &mut e.include_bounding_box),
        ("svgOutlineText", &mut e.svg_outline_text),
        ("svgIdAttribute", &mut e.svg_id_attribute),
        ("svgSimplifyStroke", &mut e.svg_simplify_stroke),
    ] {
        match get(p, key) {
            None | Some(Value::Null) => {}
            Some(v) => *slot = bool_of(v).ok_or_else(|| bad(cmd, format!("{key}: true or false")))?,
        }
    }
    Ok(e)
}

/// The `quality` `p` passes (a JPG's, or a video's): a whole number from 1 to 100 (anything else
/// is an error).
pub(crate) fn quality_param(cmd: &str, p: &Value) -> Result<Option<u8>> {
    let Some(v) = get(p, "quality") else { return Ok(None) };
    let q = if v.is_boolean() { None } else { f64_of(v) };
    match q.filter(|q| q.fract() == 0.0 && (1.0..=100.0).contains(q)) {
        Some(q) => Ok(Some(q as u8)),
        None => Err(bad(cmd, "quality: a whole number from 1 to 100 (JPG, MP4, WebM)")),
    }
}

/// Whether `p` sets any PDF print option.
fn has_print_param(p: &Value) -> bool {
    ["bleed", "cropMarks", "bleedMarks", "cmyk", "outputIntent"].iter().any(|k| get(p, k).is_some_and(|v| !v.is_null()))
}

/// `base` with the PDF print options `p` sets: `bleed` (points, or a length like "3mm" or
/// "0.125in"), `cropMarks`, `bleedMarks`, `cmyk`, `outputIntent` (CMYK with its profile as the
/// output intent: turns `cmyk` on; `cmyk: false` turns it off, and the two together are refused).
pub(in crate::cmd) fn print_param(cmd: &str, p: &Value, mut base: PrintSettings) -> Result<PrintSettings> {
    match get(p, "bleed") {
        None | Some(Value::Null) => {}
        Some(v) => {
            let pt = match v {
                Value::String(s) => PrintSettings::parse_length(s),
                v => v.as_f64().filter(|n| n.is_finite() && *n >= 0.0),
            };
            base.bleed = pt
                .filter(|b| *b <= PrintSettings::MAX_BLEED)
                .ok_or_else(|| bad(cmd, "bleed: points, or a length like \"3mm\" or \"0.125in\" (up to 144 pt, 2 in)"))?;
        }
    }
    let flag = |key: &str| match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => bool_of(v).map(Some).ok_or_else(|| bad(cmd, format!("{key}: true or false"))),
    };
    for (key, slot) in [("cropMarks", &mut base.crop_marks), ("bleedMarks", &mut base.bleed_marks)] {
        if let Some(on) = flag(key)? {
            *slot = on;
        }
    }
    match (flag("cmyk")?, flag("outputIntent")?) {
        (Some(false), Some(true)) => return Err(bad(cmd, "outputIntent: needs cmyk (CMYK colour)")),
        (cmyk, Some(intent)) => (base.cmyk, base.output_intent) = (cmyk.unwrap_or(base.cmyk) || intent, intent),
        (Some(cmyk), None) => (base.cmyk, base.output_intent) = (cmyk, cmyk && base.output_intent),
        (None, None) => {}
    }
    Ok(base)
}

/// An export size passed as `size`: "2x", "512w", "512h", a number (scale) or `{by, value}`.
fn size_param(cmd: &str, p: &Value) -> Result<Option<ExportSize>> {
    let size = match get(p, "size") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => ExportSize::parse(s),
        Some(Value::Number(n)) => n.as_f64().and_then(|value| ExportSize::Scale { value }.checked()),
        Some(v) => serde_json::from_value::<ExportSize>(v.clone()).ok().and_then(ExportSize::checked),
    };
    size.map(Some).ok_or_else(|| bad(cmd, "size: 2x, 512w or 512h (or {by: scale|width|height, value})"))
}

/// Most files one `file.exportLayers` writes.
pub(super) const MAX_EXPORT_FILES: usize = 1000;

/// Most bytes the files of one zip export add up to: the files, the archive and its base64 copy
/// are all in memory at once (in the browser too).
const MAX_ZIP_BYTES: usize = 256 << 20;

/// Keep `bytes` as zip member `name`, unless the members would pass `limit` bytes together.
pub(super) fn add_member<'a>(members: &mut Vec<(&'a str, Vec<u8>)>, name: &'a str, bytes: Vec<u8>, limit: usize) -> Result<()> {
    let total = members.iter().map(|(_, b)| b.len()).sum::<usize>().saturating_add(bytes.len());
    if total > limit {
        let mb = limit >> 20;
        return Err(bad("file.exportLayers", format!("the files would pass {mb} MB as one zip: export fewer layers at a time, or to a folder")));
    }
    members.push((name, bytes));
    Ok(())
}

/// One file of a layer export: the layer, its setting and the file name.
pub struct ExportJob {
    pub id: NodeId,
    pub setting: ExportSetting,
    pub file: String,
}

/// The files exporting `ids` with their export settings makes, with unique names (repeats get
/// " 2", " 3"…). Layers without settings make none.
pub fn export_jobs(doc: &Document, ids: &[NodeId]) -> Vec<ExportJob> {
    jobs_for(ids.iter().filter_map(|i| Some((*i, doc.node(*i)?.exports.clone()))), doc)
}

/// The files exporting each layer with the settings beside it makes (see [`export_jobs`]).
pub fn jobs_for(items: impl IntoIterator<Item = (NodeId, Vec<ExportSetting>)>, doc: &Document) -> Vec<ExportJob> {
    let mut used = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for (id, settings) in items {
        let Some(n) = doc.node(id) else { continue };
        let base = export_path(&n.name);
        for e in settings {
            if out.len() >= MAX_EXPORT_FILES {
                return out;
            }
            let stem = crate::file_access::escape_device_names(&format!("{base}{}", safe_file_name(&e.file_suffix())));
            let ext = e.format.ext();
            let file =
                (1..).map(|k| if k == 1 { format!("{stem}.{ext}") } else { format!("{stem} {k}.{ext}") }).find(|f| used.insert(f.to_lowercase()));
            if let Some(file) = file {
                out.push(ExportJob { id, setting: e, file });
            }
        }
    }
    out
}

/// The file path a layer name exports to, without extension: each `/` makes a folder; `.` and
/// `..` segments are dropped, so it stays inside the export folder.
fn export_path(name: &str) -> String {
    let parts: Vec<String> =
        name.split('/').map(|seg| safe_file_name(seg).trim().trim_end_matches('.').to_string()).filter(|seg| !seg.is_empty()).take(32).collect();
    if parts.is_empty() { "Untitled".into() } else { parts.join("/") }
}

/// Characters no file name may contain (path separators and ones file systems reject).
pub(crate) const FORBIDDEN_FILE_NAME_CHARS: &str = "/\\:*?\"<>|";

/// `name` without path separators and characters file systems reject (`/ \ : * ? " < > |` and
/// control characters become `_`); everything else is kept, up to the first 200 characters.
/// `figcraft-cli export` names its files by this rule too (and keeps at most 100 characters before
/// the number and extension it adds).
pub fn safe_file_name(name: &str) -> String {
    name.chars().take(200).map(|c| if c.is_control() || FORBIDDEN_FILE_NAME_CHARS.contains(c) { '_' } else { c }).collect()
}

/// Layers on `page` that have export settings (document order).
pub fn exportable_layers(doc: &Document, page: NodeId) -> Vec<NodeId> {
    doc.subtree(page).into_iter().skip(1).filter(|i| doc.node(*i).is_some_and(|n| !n.exports.is_empty())).collect()
}

/// Named layers (`ids` / `id`), checked like other commands; empty when none are named, so the
/// caller can fall back to its default instead of silently dropping a bad id.
/// The layers an export of `p` draws: its `ids`, else the selection, else the page's top-level
/// layers (`file.export`, and the window's `ui.render`).
pub fn export_ids(s: &Session, p: &Value) -> Result<Vec<NodeId>> {
    let ids = export_targets("file.export", s, p)?;
    if !ids.is_empty() {
        return Ok(ids);
    }
    Ok(s.doc()?.get(s.page()?)?.children.clone())
}

fn export_targets(cmd: &str, s: &Session, p: &Value) -> Result<Vec<NodeId>> {
    let named = match get(p, "ids") {
        Some(Value::Array(a)) if !a.is_empty() => true,
        Some(Value::Array(_) | Value::Null) | None => get(p, "id").is_some_and(|v| !v.is_null()),
        Some(_) => true,
    };
    if named { req_targets(cmd, s, p) } else { Ok(targets(s, p)) }
}

/// Write `bytes` as `name` into `dir`, keep it for the zip, or put it in `f` as base64 `data`.
fn deliver<'a>(dir: Option<&str>, zip: bool, members: &mut Vec<(&'a str, Vec<u8>)>, name: &'a str, bytes: Vec<u8>, f: &mut Value) -> Result<()> {
    match dir {
        Some(d) => {
            let path = std::path::Path::new(d).join(name);
            // A layer name with slashes (or a layout) exports into folders.
            if let Some(parent) = path.parent() {
                let _ = crate::file_access::create_dir_all(parent);
            }
            let path = path.to_string_lossy().to_string();
            write(&path, &bytes)?;
            f["path"] = json!(path);
        }
        None if zip => add_member(members, name, bytes, MAX_ZIP_BYTES)?,
        None => f["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&bytes)),
    }
    Ok(())
}

pub(super) fn export_layers(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.exportLayers";
    let doc = s.doc()?;
    let assets = boolean(p, "assets").unwrap_or(false);
    let mut ids = export_targets(cmd, s, p)?;
    if ids.is_empty() {
        ids = if assets { vec![s.page()?] } else { exportable_layers(doc, s.page()?) };
    }
    let layout = super::app_layout::layout_param(cmd, p)?;
    if assets && layout.is_some() {
        return Err(bad(cmd, "assets and layout don't go together: pick the layers to export with ids"));
    }
    let vector_drawables = super::app_layout::vector_drawables_param(cmd, p, layout)?;
    let replace = super::app_layout::replace_param(cmd, p, layout)?;
    let super::app_layout::ExportPlan { jobs, extra, skipped } = match layout {
        Some(l) => super::app_layout::layout_jobs(doc, &ids, l, vector_drawables, MAX_EXPORT_FILES),
        None => {
            let jobs = if assets { crate::devinspect::asset_jobs(doc, &ids) } else { export_jobs(doc, &ids) };
            let with_settings: std::collections::BTreeSet<NodeId> = jobs.iter().map(|j| j.id).collect();
            super::app_layout::ExportPlan { jobs, extra: Vec::new(), skipped: ids.len().saturating_sub(with_settings.len()) }
        }
    };
    if jobs.is_empty() {
        return Err(EngineError::Disabled(cmd.into(), "no export settings (add one with export.add)".into()));
    }
    let dir = string(p, "dir");
    // The browser saves one download at a time: several files go as one zip (#969).
    let zip = dir.is_none() && boolean(p, "zip").unwrap_or(false);
    let mut members = Vec::new();
    // Print options passed here stand in for every PDF setting's own.
    let print = has_print_param(p).then(|| print_param(cmd, p, PrintSettings::default())).transpose()?;
    // And a compatibility mode for every Android Vector Drawable.
    let compat = vd_compat_param(cmd, p)?;
    // And a color profile for every PNG, JPG and WebP.
    let profile = color_profile_param(cmd, p)?;
    let setting_of = |job: &ExportJob| ExportSetting {
        print: print.unwrap_or(job.setting.print),
        vd_compat: compat.unwrap_or(job.setting.vd_compat),
        color_profile: profile.unwrap_or(job.setting.color_profile),
        ..job.setting.clone()
    };
    // `strict`: nothing is written when an Android Vector Drawable would leave out or change something.
    // A value that isn't a boolean is refused: read as false, it would turn the check off.
    let strict = match get(p, "strict") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "strict: true or false"))?,
    };
    if strict {
        if layout.is_some() && skipped > 0 {
            return Err(bad(cmd, format!("nothing was written (strict): the layout exceeds the {MAX_EXPORT_FILES} file limit")));
        }
        let mut lost = Vec::new();
        for job in jobs.iter().filter(|j| j.setting.format == ExportFormat::VectorDrawable) {
            let setting = setting_of(job);
            // `ignore` drops what it can't draw without warnings, so there is nothing to check.
            if setting.vd_compat == VdCompat::Ignore {
                return Err(bad(cmd, format!("strict can't check {}: its vdCompat ignore drops content without saying so", job.file)));
            }
            let (_, warnings) = export_file(doc, &[job.id], &setting, export_scale(doc, &[job.id], &setting))?;
            lost.extend(warnings.into_iter().map(|w| format!("{}: {w}", job.file)));
        }
        if !lost.is_empty() {
            return Err(bad(cmd, format!("nothing was written (strict): the export would leave out or change: {}", lost.join("; "))));
        }
    }
    // An Android resource switching between a Vector Drawable and density PNGs leaves the old form
    // in the folder, where Android can keep picking it: refused, or with `replace`, removed after
    // the new files are written. Only those exact files are looked at.
    let found = match (dir.as_deref(), layout) {
        (Some(d), Some(super::app_layout::AppLayout::Android)) => super::app_layout::other_forms_in(&jobs, d)?,
        _ => Default::default(),
    };
    if let Some(approved) = get(p, "replaceStamps")
        && approved != &json!(found)
    {
        return Err(bad(cmd, "the resources changed since replacement was approved"));
    }
    let stale: Vec<String> = found.keys().cloned().collect();
    let unapproved: Vec<&str> = stale.iter().map(String::as_str).filter(|f| !replace.allows(f)).collect();
    if !unapproved.is_empty() {
        return Err(bad(
            cmd,
            format!(
                "nothing was written: {} in the folder hold the other form of a resource this export writes, and Android could keep using them; pass replace: true, or a list naming them, to remove them",
                unapproved.join(", ")
            ),
        ));
    }
    let mut files = Vec::with_capacity(jobs.len());
    for job in &jobs {
        let setting = setting_of(job);
        let scale = export_scale(doc, &[job.id], &setting);
        let (bytes, warnings) = export_file(doc, &[job.id], &setting, scale)?;
        let mut f = json!({"name": job.file, "id": job.id, "bytes": bytes.len()});
        if setting.format == ExportFormat::VectorDrawable {
            f["warnings"] = json!(warnings);
        }
        deliver(dir.as_deref(), zip, &mut members, &job.file, bytes, &mut f)?;
        files.push(f);
    }
    // Files a layout adds beside the images (an iOS image set's Contents.json).
    for (name, bytes) in &extra {
        let mut f = json!({"name": name, "bytes": bytes.len()});
        deliver(dir.as_deref(), zip, &mut members, name, bytes.clone(), &mut f)?;
        files.push(f);
    }
    // Removed only once the new form of every resource is in place.
    if let Some(d) = dir.as_deref() {
        for (f, stamp) in &found {
            if super::app_layout::resource_stamp(d, f)?.as_ref() != Some(stamp) {
                return Err(bad(cmd, format!("{f} changed during export and was kept")));
            }
            crate::file_access::remove_file(std::path::Path::new(d).join(f))?;
        }
    }
    let mut r = json!({"files": files, "skipped": skipped});
    if !stale.is_empty() {
        r["removed"] = json!(stale);
    }
    if zip {
        let archive = figcraft_format::zip_files(members.iter().map(|(n, b)| (*n, b.as_slice()))).map_err(|e| EngineError::Other(e.to_string()))?;
        r["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&archive));
    }
    Ok(r)
}

/// A PDF with one page per group of layers (an sRGB document), titled after the file; `area`
/// sizes a single page to that page area instead of the layers' bounds.
pub(super) fn pdf_bytes(
    doc: &Document,
    groups: &[Vec<NodeId>],
    print: &PrintSettings,
    image_quality: PdfImageQuality,
    area: Option<figcraft_geom::Rect>,
) -> Result<Vec<u8>> {
    let opts = figcraft_pdf::PdfOptions { title: Some(doc.name.clone()), print: *print, area, image_quality, ..Default::default() };
    figcraft_pdf::export_groups(doc, groups, &opts).map_err(|e| EngineError::Other(e.to_string()))
}

/// Every top-level frame of `page` (reading order) as one PDF page each, its images at high
/// quality, and the page count.
pub fn frames_pdf(doc: &Document, page: NodeId, print: &PrintSettings) -> Result<(Vec<u8>, usize)> {
    let mut frames = doc.top_frames(page);
    frames.retain(|f| doc.node(*f).is_some_and(|n| n.visible));
    if frames.is_empty() {
        return Err(EngineError::Disabled("file.exportFramesPdf".into(), "the page has no visible frames".into()));
    }
    let groups: Vec<Vec<NodeId>> = frames.iter().map(|f| vec![*f]).collect();
    Ok((pdf_bytes(&doc.for_export().in_srgb(), &groups, print, PdfImageQuality::High, None)?, frames.len()))
}

/// Every top-level frame of a page (reading order), one PDF page each.
pub(super) fn export_frames_pdf(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let page = match id(p, "page") {
        Some(pg) if doc.node(pg).is_some_and(Node::is_page) => pg,
        Some(_) => return Err(bad("file.exportFramesPdf", "`page` is not a page")),
        None => s.page()?,
    };
    let print = print_param("file.exportFramesPdf", p, PrintSettings::default())?;
    let (bytes, pages) = frames_pdf(doc, page, &print)?;
    match string(p, "path") {
        Some(path) => {
            write(&path, &bytes)?;
            Ok(json!({"path": path, "bytes": bytes.len(), "pages": pages}))
        }
        None => Ok(json!({"format": "pdf", "pages": pages, "data": base64::engine::general_purpose::STANDARD.encode(&bytes)})),
    }
}

/// `file.exportMarkdown`: a document's source as written, as a `.md` file.
pub(super) fn export_markdown(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.exportMarkdown";
    let doc = s.doc()?;
    let from = match crate::params::opt_id(cmd, p, "id")? {
        Some(i) => i,
        None => match s.selection()[..] {
            [i] => i,
            _ => return Err(EngineError::Disabled(cmd.into(), "select a document".into())),
        },
    };
    doc.get(from)?;
    let d = crate::markdown_doc::document_of(doc, from).ok_or_else(|| bad(cmd, format!("{from} is not a document or in one")))?;
    let source = doc.get(d)?.markdown.clone().unwrap_or_default();
    match string(p, "path") {
        Some(path) => {
            write(&path, source.as_bytes())?;
            Ok(json!({"id": d, "path": path, "bytes": source.len()}))
        }
        None => Ok(json!({"id": d, "format": "md", "data": base64::engine::general_purpose::STANDARD.encode(source.as_bytes())})),
    }
}

#[cfg(test)]
mod filename_tests {
    use super::*;

    #[test]
    fn export_jobs_escape_device_names_after_suffixes_and_before_numbering() {
        let mut doc = Document::new("Export names");
        let page = doc.first_page().unwrap();
        let cases = [
            ("C", "ON", "_CON.png"),
            ("_con", "", "_con 2.png"),
            ("CON/icon", "", "_CON/icon.png"),
            ("Home", "CON", "HomeCON.png"),
            ("COM", "1", "_COM1.png"),
            ("COM1", "@2x", "COM1@2x.png"),
        ];
        let items: Vec<_> = cases
            .iter()
            .map(|(name, suffix, _)| {
                let id = doc.create(page, NodeKind::Frame, name, 0.0, 0.0, 10.0, 10.0).unwrap();
                (id, vec![ExportSetting { suffix: (*suffix).into(), ..Default::default() }])
            })
            .collect();
        let files: Vec<_> = jobs_for(items, &doc).into_iter().map(|job| job.file).collect();
        assert_eq!(files, cases.map(|(_, _, expected)| expected));
    }
}
