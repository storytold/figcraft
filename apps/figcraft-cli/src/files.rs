//! The file subcommands: info, export, convert, render and run.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::Path;

use figcraft_doc::{Document, ExportFormat, ExportSetting, NodeId, NodeKind, PdfImageQuality, PrintSettings, VdCompat};
use figcraft_engine::{BatchScope, BatchStep, Session};
use serde_json::{Value, json};

use crate::{CliError, CliResult, Io};

/// A document's or plugin's text as a terminal should show it: control characters escaped, and
/// everything else (quotes, backslashes in paths) left as it is.
pub(crate) fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

pub fn load(path: &str, io: &mut Io) -> CliResult<Document> {
    let (doc, notes) = load_noted(path)?;
    if ext(path) == "penpot" {
        for note in notes {
            errln!(io, "note: {note}");
        }
    }
    Ok(doc)
}

/// The document with the loader's notes (repairs of a damaged file, or import warnings).
pub(crate) fn load_noted(path: &str) -> CliResult<(Document, Vec<String>)> {
    figcraft_engine::cmd::file::load(path).map_err(|e| CliError::Failed(format!("can't open {path}: {e}")))
}

fn ext(path: &str) -> String {
    Path::new(path).extension().and_then(OsStr::to_str).unwrap_or("").to_ascii_lowercase()
}

fn image_format(e: &str) -> Option<ExportFormat> {
    match e {
        "png" | "jpg" | "jpeg" | "svg" | "webp" | "pdf" | "xml" => ExportFormat::from_ext(e),
        _ => None,
    }
}

/// Writes through [`figcraft_engine::file_access`] when automation roots are in force, so a
/// confined run can only write inside a write root (#833).
///
/// Unconfined it writes with `std::fs::write`, as it always did. `file_access::write` stages the
/// bytes and renames them into place, which **replaces** a symbolic link at `path` instead of
/// writing through it to its target -- a change of behaviour for anyone whose output path is a
/// link, and nothing to do with confinement. Inside a root the staged write is the right one:
/// `Roots::check` has already refused a link that leads out of the root.
fn write(path: &str, bytes: &[u8]) -> CliResult<()> {
    if let Some(dir) = Path::new(path).parent().filter(|d| !d.as_os_str().is_empty()) {
        figcraft_engine::file_access::create_dir_all(dir).map_err(|e| CliError::Failed(e.to_string()))?;
    }
    if figcraft_engine::file_access::current().is_some() {
        return figcraft_engine::file_access::write(path, bytes).map_err(|e| CliError::Failed(e.to_string()));
    }
    std::fs::write(path, bytes).map_err(|e| CliError::Failed(format!("{path}: {e}")))
}

fn page_named(doc: &Document, name: Option<&str>) -> CliResult<NodeId> {
    match name {
        None => doc.first_open_page().or_else(|| doc.first_page()).ok_or_else(|| CliError::Failed("the document has no pages".into())),
        Some(n) => doc
            .pages
            .iter()
            .copied()
            .find(|p| doc.node(*p).is_some_and(|pn| pn.name == n))
            .or_else(|| doc.pages.iter().copied().find(|p| doc.node(*p).is_some_and(|pn| pn.name.eq_ignore_ascii_case(n))))
            .ok_or_else(|| {
                let names: Vec<String> = doc.pages.iter().filter_map(|p| doc.node(*p).map(|n| n.name.clone())).collect();
                CliError::Failed(format!("no page named `{n}` (pages: {})", names.join(", ")))
            }),
    }
}

fn find_node(doc: &Document, page: NodeId, q: &str) -> CliResult<NodeId> {
    if let Ok(id) = q.parse::<NodeId>()
        && doc.contains(id)
    {
        return Ok(id);
    }
    doc.find_by_name(q, Some(page))
        .into_iter()
        .find(|i| doc.node(*i).is_some_and(|n| n.name == q))
        .or_else(|| doc.find_by_name(q, None).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.name == q)))
        .or_else(|| doc.find_by_name(q, Some(page)).into_iter().next())
        .ok_or_else(|| CliError::Failed(format!("no layer with id or name `{q}`")))
}

fn children(doc: &Document, page: NodeId) -> Vec<NodeId> {
    doc.node(page).map(|p| p.children.clone()).unwrap_or_default()
}

/// Render a page's content (with the page background) at `scale`, shrinking to fit 16384 px.
pub fn render_page(doc: &Document, page: NodeId, scale: f64) -> CliResult<figcraft_render::Pixmap> {
    let b = doc.page_content_bounds(page).ok_or_else(|| CliError::Failed("the page is empty: nothing to render".into()))?;
    let side = b.width().max(b.height()).max(1e-6);
    let scale = scale.min(16_384.0 / side);
    let view = figcraft_render::View {
        origin: (b.x0, b.y0),
        scale,
        width: (b.width() * scale).ceil().max(1.0) as u32,
        height: (b.height() * scale).ceil().max(1.0) as u32,
    };
    figcraft_render::render_view(doc, page, &view, &Default::default()).ok_or_else(|| CliError::Failed("render failed".into()))
}

/// Encode a render as the format extension `e` names, tagged with `doc`'s colour profile.
fn encode(doc: &Document, pix: &figcraft_render::Pixmap, e: &str) -> CliResult<Vec<u8>> {
    let format = ExportFormat::from_ext(e).unwrap_or_default();
    figcraft_render::encode_export(pix, format, doc.color_profile).map_err(CliError::Failed)
}

/// Whether `export` to `out` (in `format`, else by its extension) reports what it leaves out, so
/// `--strict` has something to hold it to.
pub(crate) fn export_reports_losses(format: Option<&str>, out: &str) -> bool {
    let format = format.map_or_else(|| ext(out), str::to_ascii_lowercase);
    matches!(format.as_str(), "fig" | "jam" | "penpot" | "xml" | "mp4" | "webm")
}

/// Whether `export` to `out` (in `format`, else by its extension) writes Android Vector Drawables.
pub(crate) fn export_writes_xml(format: Option<&str>, out: &str) -> bool {
    format.map_or_else(|| ext(out), str::to_ascii_lowercase) == "xml"
}

/// Whether writing a document to `out` reports what it leaves out (.fig, .jam, .penpot) or keeps
/// everything (.figcraft), so `--strict` has something to hold it to.
pub(crate) fn save_reports_losses(out: &str) -> bool {
    matches!(ext(out).as_str(), "figcraft" | "fig" | "jam" | "penpot")
}

/// What writing `out` left out or changed: a note each on stderr or, when `strict`, the failure that
/// keeps `out` from being written.
fn notes(out: &str, warnings: Vec<String>, strict: bool, io: &mut Io) -> CliResult<()> {
    if strict && !warnings.is_empty() {
        return Err(CliError::Failed(format!("{out} wasn't written (--strict): the export would leave out or change: {}", warnings.join("; "))));
    }
    for w in warnings {
        errln!(io, "note: {w}");
    }
    Ok(())
}

/// Write `doc` to `out`, choosing the format by extension. `strict`: fail, writing nothing, when
/// the format would leave something out.
pub fn write_doc(doc: &Document, page: NodeId, out: &str, strict: bool, io: &mut Io) -> CliResult<()> {
    let e = ext(out);
    if e == "figcraft" {
        if let Some(dir) = Path::new(out).parent().filter(|d| !d.as_os_str().is_empty()) {
            figcraft_engine::file_access::create_dir_all(dir).map_err(|e| CliError::Failed(e.to_string()))?;
        }
        let thumb = figcraft_engine::cmd::file::thumbnail(doc);
        figcraft_engine::file_access::save_native_file(out, doc, thumb.as_deref(), &[], &[], &[], || Ok(()))
            .map_err(|e| CliError::Failed(e.to_string()))?;
        return Ok(());
    }
    let bytes = match e.as_str() {
        "json" => {
            let v = figcraft_format::to_json(doc).map_err(|e| CliError::Failed(e.to_string()))?;
            serde_json::to_vec_pretty(&v).map_err(|e| CliError::Failed(e.to_string()))?
        }
        "svg" => figcraft_svg::try_export_svg(&doc.for_export().in_srgb(), &children(doc, page), &Default::default())
            .map_err(|e| CliError::Failed(e.to_string()))?
            .into_bytes(),
        "png" | "jpg" | "jpeg" | "webp" => encode(doc, &render_page(&doc.for_export(), page, 1.0)?, &e)?,
        "pdf" => page_pdf(doc, page, &PrintSettings::default())?,
        "fig" => fig_bytes(doc, out, strict, io)?,
        "jam" => jam_bytes(doc, out, strict, io)?,
        "penpot" => penpot_bytes(doc, out, strict, io)?,
        other => {
            return Err(CliError::Usage(format!("unknown output format `.{other}` (figcraft, json, svg, png, jpg, webp, pdf, fig, jam, penpot)")));
        }
    };
    write(out, &bytes)
}

/// Board `doc` as a FigJam `.jam` file (experimental) for `out`, with [`notes`] on what was left
/// out or written as plain layers. A design file is refused.
fn jam_bytes(doc: &Document, out: &str, strict: bool, io: &mut Io) -> CliResult<Vec<u8>> {
    if doc.kind != figcraft_doc::FileKind::Board {
        return Err(CliError::Failed(format!("{out} wasn't written: only a board exports as .jam; export a design file as .fig")));
    }
    let (bytes, warnings) = figcraft_engine::cmd::file::jam_bytes(doc).map_err(|e| CliError::Failed(e.to_string()))?;
    notes(out, warnings, strict, io)?;
    Ok(bytes)
}

/// `doc` as a `.fig` file (experimental) for `out`, with [`notes`] on what was left out.
fn fig_bytes(doc: &Document, out: &str, strict: bool, io: &mut Io) -> CliResult<Vec<u8>> {
    let (bytes, warnings) = figcraft_engine::cmd::file::fig_bytes(doc).map_err(|e| CliError::Failed(e.to_string()))?;
    notes(out, warnings, strict, io)?;
    Ok(bytes)
}

/// `doc` as a Penpot archive for `out`, with [`notes`] on what was left out.
fn penpot_bytes(doc: &Document, out: &str, strict: bool, io: &mut Io) -> CliResult<Vec<u8>> {
    let (bytes, warnings) = figcraft_engine::cmd::file::penpot_bytes(doc).map_err(|e| CliError::Failed(e.to_string()))?;
    notes(out, warnings, strict, io)?;
    Ok(bytes)
}

/// A page as PDF: its top-level frames one page each, or (without frames) everything on one page;
/// images at high quality.
fn page_pdf(doc: &Document, page: NodeId, print: &PrintSettings) -> CliResult<Vec<u8>> {
    let r = if doc.top_frames(page).iter().any(|f| doc.node(*f).is_some_and(|n| n.visible)) {
        figcraft_engine::cmd::file::frames_pdf(doc, page, print).map(|(bytes, _)| bytes)
    } else {
        figcraft_engine::cmd::file::export_bytes_with(
            doc,
            &children(doc, page),
            &ExportSetting { format: ExportFormat::Pdf, print: *print, pdf_quality: PdfImageQuality::High, ..Default::default() },
            1.0,
        )
    };
    r.map_err(|e| CliError::Failed(e.to_string()))
}

/// The fonts a document uses that aren't installed, as `info --json` and `run --summary` list them.
fn missing_fonts(missing: &[figcraft_engine::fonts::Missing]) -> Vec<Value> {
    missing.iter().map(|m| json!({"family": m.family, "layers": m.layers, "shownIn": m.shown_in})).collect()
}

pub fn info(path: &str, as_json: bool, io: &mut Io) -> CliResult<i32> {
    let (doc, notes) = load_noted(path)?;
    let pages: Vec<Value> = doc
        .pages
        .iter()
        .filter_map(|p| {
            let pn = doc.node(*p)?;
            let nodes = doc.subtree(*p).len().saturating_sub(1);
            let frames: Vec<Value> = pn
                .children
                .iter()
                .filter_map(|c| doc.node(*c))
                .filter(|n| n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. }))
                .map(|n| json!({"id": n.id, "name": n.name, "type": n.kind.type_name(), "width": n.width, "height": n.height}))
                .collect();
            Some(json!({"id": p, "name": pn.name, "nodes": nodes, "topLevel": pn.children.len(), "frames": frames}))
        })
        .collect();
    let missing = figcraft_engine::fonts::missing(&doc);
    let fallbacks = figcraft_engine::fonts::fallback_chars(&doc);
    let v = json!({
        "file": path,
        "name": doc.name,
        "nodes": doc.node_count(),
        "pages": pages,
        "styles": doc.styles.len(),
        "variables": doc.variables.variables.len(),
        "images": doc.images.len(),
        "notes": notes,
        "missingFonts": missing_fonts(&missing),
        "fallbackChars": fallbacks.found.iter().map(figcraft_engine::fonts::Fallback::to_json).collect::<Vec<_>>(),
        "fallbackCharsComplete": fallbacks.complete,
    });
    if as_json {
        outln!(io, "{}", serde_json::to_string_pretty(&v).unwrap_or_default());
        return Ok(0);
    }
    for n in &notes {
        errln!(io, "note: {}", plain(&n.to_string()));
    }
    for line in fallbacks.messages() {
        errln!(io, "note: {}", plain(&line));
    }
    outln!(
        io,
        "{} — {} ({} nodes, {} styles, {} variables, {} images)",
        plain(path),
        plain(&doc.name),
        doc.node_count(),
        doc.styles.len(),
        doc.variables.variables.len(),
        doc.images.len()
    );
    for p in &pages {
        outln!(io, "page {} \"{}\": {} nodes, {} top-level", p["id"], plain(p["name"].as_str().unwrap_or("")), p["nodes"], p["topLevel"]);
        for f in p["frames"].as_array().into_iter().flatten() {
            outln!(
                io,
                "  {} {} \"{}\" {}×{}",
                f["id"],
                f["type"].as_str().unwrap_or(""),
                plain(f["name"].as_str().unwrap_or("")),
                f["width"],
                f["height"]
            );
        }
    }
    for m in &missing {
        let layers = if m.layers == 1 { "text layer" } else { "text layers" };
        let shown_in = if m.shown_in.is_empty() { "a fallback font".to_string() } else { plain(&m.shown_in.join(", ")) };
        outln!(io, "missing font \"{}\": {} {layers} (shown in {shown_in})", plain(&m.family), m.layers);
    }
    Ok(0)
}

/// The file name a layer exports to: the app's rule ([`figcraft_engine::cmd::file::safe_file_name`],
/// so `/` becomes `_` too), without leading or trailing spaces and dots, at most 100 characters
/// and 200 bytes (file systems allow 255, and a number and the extension still fit).
fn sanitize(name: &str) -> String {
    let s = figcraft_engine::cmd::file::safe_file_name(name);
    let s = s.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let cap = |s: &str| s.char_indices().take(100).take_while(|(i, c)| i + c.len_utf8() <= 200).map(|(_, c)| c).collect::<String>();
    // Truncation can expose a device name; its escape must still fit the limits.
    let s = figcraft_engine::file_access::escape_device_names(&cap(s));
    if s.is_empty() { "layer".into() } else { cap(&s) }
}

/// What `export` exports and how.
pub struct Target {
    pub format: Option<String>,
    pub scale: f64,
    pub page: Option<String>,
    pub node: Option<String>,
    /// PDF only.
    pub print: PrintSettings,
    /// Android Vector Drawable (XML) only.
    pub vd_compat: VdCompat,
    /// Fail, writing nothing, when the export would leave something out (`.fig`, `.jam`, `.penpot` and XML).
    pub strict: bool,
    /// An app project's folder layout (`file.exportLayers`): flat, flutter, ios or android.
    pub layout: Option<String>,
}

/// What a folder export writes: `target`, else the page's top-level frames, else its top-level layers.
fn folder_ids(doc: &Document, page: NodeId, target: Option<NodeId>) -> Vec<NodeId> {
    if let Some(t) = target {
        return vec![t];
    }
    let kids = children(doc, page);
    let frames: Vec<NodeId> = kids.iter().copied().filter(|i| doc.node(*i).is_some_and(|n| n.kind.is_frame_like())).collect();
    if frames.is_empty() { kids } else { frames }
}

pub fn export(file: &str, out: &str, t: &Target, io: &mut Io) -> CliResult<i32> {
    let layout = t.layout.as_deref().filter(|l| *l != "flat");
    // `.mp4` and `.webm`: the page's Motion timeline (or the layer's part of it) as a video.
    let video = ["mp4", "webm"].into_iter().find(|v| t.format.as_deref().map_or(ext(out) == *v, |f| f.eq_ignore_ascii_case(v)));
    if let (Some(layout), Some(video)) = (layout, video) {
        return Err(CliError::Usage(format!("--layout {layout} writes a folder of images, not {video} video")));
    }
    // A layout writes a folder: an image, `.fig`, `.jam` or `.penpot` file name would write something else.
    if let Some(layout) = layout
        && (image_format(&ext(out)).is_some() || matches!(ext(out).as_str(), "fig" | "jam" | "penpot"))
    {
        return Err(CliError::Usage(format!("--layout {layout} writes a folder: give --out a folder, not {out}")));
    }
    let doc = load(file, io)?;
    // `.fig`: the whole file.
    if t.format.as_deref().map_or(ext(out) == "fig", |f| f.eq_ignore_ascii_case("fig")) {
        write(out, &fig_bytes(&doc, out, t.strict, io)?)?;
        outln!(io, "{out}");
        return Ok(0);
    }
    // `.jam`: the whole board.
    if t.format.as_deref().map_or(ext(out) == "jam", |f| f.eq_ignore_ascii_case("jam")) {
        write(out, &jam_bytes(&doc, out, t.strict, io)?)?;
        outln!(io, "{out}");
        return Ok(0);
    }
    if t.format.as_deref().map_or(ext(out) == "penpot", |f| f.eq_ignore_ascii_case("penpot")) {
        write(out, &penpot_bytes(&doc, out, t.strict, io)?)?;
        outln!(io, "{out}");
        return Ok(0);
    }
    let page = page_named(&doc, t.page.as_deref())?;
    if let Some(video) = video {
        // A layer plays its own page's timeline; `--page` with it must be that page.
        let (page, ids) = match t.node.as_deref() {
            Some(q) => {
                let n = find_node(&doc, page, q)?;
                let on = doc.page_of(n).ok_or_else(|| CliError::Failed(format!("layer `{q}` is on no page")))?;
                if t.page.is_some() && on != page {
                    return Err(CliError::Failed(format!("layer `{q}` is not on page `{}`", t.page.as_deref().unwrap_or_default())));
                }
                (on, vec![n])
            }
            None => (page, children(&doc, page)),
        };
        use figcraft_engine::cmd::animation::video as encode;
        use figcraft_format::video::DEFAULT_QUALITY;
        let made = encode::Frames::new(&doc, page, &ids, ExportSetting::default(), Some(t.scale), None, None).and_then(|frames| {
            if video == "mp4" { encode::mp4(frames, DEFAULT_QUALITY, &|_, _| {}) } else { encode::webm(frames, DEFAULT_QUALITY, &|_, _| {}) }
        });
        let made = made.map_err(|e| CliError::Failed(e.to_string()))?;
        notes(out, made.warnings, t.strict, io)?;
        write(out, &made.bytes)?;
        outln!(io, "{out}");
        return Ok(0);
    }
    let (scale, node, print) = (t.scale, t.node.as_deref(), &t.print);
    let target = node.map(|q| find_node(&doc, page, q)).transpose()?;
    let fmt = match t.format.as_deref() {
        Some(f) => image_format(&f.to_ascii_lowercase())
            .ok_or_else(|| CliError::Usage(format!("unknown --format `{f}` (png|jpg|svg|webp|pdf|xml|fig|jam|penpot|mp4|webm)")))?,
        None => image_format(&ext(out)).unwrap_or(ExportFormat::Png),
    };
    let single = image_format(&ext(out)).is_some();
    if let Some(layout) = layout {
        let ids = folder_ids(&doc, page, target);
        if ids.is_empty() {
            return Err(CliError::Failed("the page is empty: nothing to export".into()));
        }
        let mut s = Session::with_document(doc);
        let r = s.execute("file.exportLayers", &json!({"ids": ids, "layout": layout, "dir": out})).map_err(|e| CliError::Failed(e.to_string()))?;
        for f in r["files"].as_array().into_iter().flatten() {
            outln!(io, "{}", f["path"].as_str().unwrap_or_default());
        }
        // The engine stops at its file limit; the layers past it were not written.
        let skipped = r["skipped"].as_u64().unwrap_or(0);
        if skipped > 0 {
            return Err(CliError::Failed(format!(
                "{skipped} of {} layers weren't written: too many files for one export (pick fewer with --node)",
                ids.len()
            )));
        }
        return Ok(0);
    }
    // The bytes and what an Android Vector Drawable changed or left out, like the .fig notes.
    let bytes_of = |ids: &[NodeId]| {
        // The CLI has no image quality option: PDFs keep their images as they are.
        let setting = ExportSetting { format: fmt, print: *print, vd_compat: t.vd_compat, pdf_quality: PdfImageQuality::High, ..Default::default() };
        figcraft_engine::cmd::file::export_file(&doc, ids, &setting, scale).map_err(|e| CliError::Failed(e.to_string()))
    };
    if single {
        let (bytes, warnings) = match target {
            Some(t) => bytes_of(&[t])?,
            None if fmt == ExportFormat::Pdf => (page_pdf(&doc, page, print)?, Vec::new()),
            None => bytes_of(&children(&doc, page))?,
        };
        notes(out, warnings, t.strict, io)?;
        write(out, &bytes)?;
        outln!(io, "{out}");
        return Ok(0);
    }
    // `--strict` writes the folder only once every file in it is known to leave nothing out.
    if !t.strict {
        figcraft_engine::file_access::create_dir_all(out).map_err(|e| CliError::Failed(e.to_string()))?;
    }
    let ids = folder_ids(&doc, page, target);
    if ids.is_empty() {
        return Err(CliError::Failed("the page is empty: nothing to export".into()));
    }
    let (mut pending, mut left_out) = (Vec::new(), Vec::new());
    let mut used = std::collections::BTreeSet::new();
    let mut next_suffix: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for id in ids {
        let base = sanitize(doc.node(id).map(|n| n.name.as_str()).unwrap_or("layer"));
        let base_lower = base.to_lowercase();
        let next = next_suffix.entry(base_lower).or_insert(1);
        let name = loop {
            let k = *next;
            *next += 1;
            let candidate = if k == 1 { base.clone() } else { format!("{base} {k}") };
            if used.insert(candidate.to_lowercase()) {
                break candidate;
            }
        };
        let path = Path::new(out).join(format!("{name}.{}", fmt.ext())).to_string_lossy().into_owned();
        let (bytes, warnings) = bytes_of(&[id])?;
        if t.strict {
            for w in warnings {
                if !left_out.contains(&w) {
                    left_out.push(w);
                }
            }
            pending.push((path, bytes));
            continue;
        }
        notes(&path, warnings, false, io)?;
        write(&path, &bytes)?;
        outln!(io, "{path}");
    }
    if t.strict {
        notes(out, left_out, true, io)?;
        figcraft_engine::file_access::create_dir_all(out).map_err(|e| CliError::Failed(e.to_string()))?;
        for (path, bytes) in pending {
            write(&path, &bytes)?;
            outln!(io, "{path}");
        }
    }
    Ok(0)
}

fn refuse_dropping_images(input: &str, out: &str, images_left_out: usize) -> CliResult<()> {
    if images_left_out > 0 && figcraft_engine::file_access::same_file(input, out) {
        return Err(CliError::Failed(format!(
            "{out} wasn't written: {images_left_out} of its images weren't loaded (together they pass what FigCraft reads from one file), and writing over it would delete them. Write to another path; {input} keeps them."
        )));
    }
    Ok(())
}

fn refuse_dropping_images_from_script(input: Option<(&str, usize)>, active: &figcraft_engine::DocState, out: &str) -> CliResult<()> {
    if let Some((input, images_left_out)) = input {
        refuse_dropping_images(input, out, images_left_out)?;
    }
    if let Some(images_left_out) = active.images_lost_saving_to(out) {
        refuse_dropping_images(out, out, images_left_out)?;
    }
    Ok(())
}

pub fn convert(input: &str, out: &str, libraries: &[String], strict: bool, io: &mut Io) -> CliResult<i32> {
    let (loaded, _) = figcraft_engine::cmd::file::load_path(input, None).map_err(|e| CliError::Failed(format!("can't open {input}: {e}")))?;
    refuse_dropping_images(input, out, loaded.images_past_budget)?;
    if ext(input) == "penpot" {
        for note in &loaded.issues {
            errln!(io, "note: {note}");
        }
    }
    let doc = if libraries.is_empty() { loaded.doc } else { link_to_libraries(loaded.doc, libraries, out, strict, io)? };
    let page = doc
        .current_page
        .filter(|p| doc.pages.contains(p))
        .or_else(|| doc.first_page())
        .ok_or_else(|| CliError::Failed("the document has no pages".into()))?;
    write_doc(&doc, page, out, strict, io)?;
    outln!(io, "{out}");
    Ok(0)
}

/// `convert --library`: enable each library as `library.add {path}` does, then link the frames a
/// REST import left for instances of their components (`library.relink`), reporting how many were
/// linked and how many stay frames. A library that can't be read is a usage error, and with
/// `strict` a frame left unlinked fails the conversion; either way nothing is written.
fn link_to_libraries(doc: Document, libraries: &[String], out: &str, strict: bool, io: &mut Io) -> CliResult<Document> {
    let mut s = Session::with_document(doc);
    let mut ids = Vec::new();
    for path in libraries {
        // A library file, not a server link: a conversion contacts no server.
        if ext(path) != "figcraft" {
            return Err(CliError::Usage(format!("--library {path}: a library is a .figcraft file")));
        }
        let added = s.execute("library.add", &json!({"path": path})).map_err(|e| CliError::Usage(format!("--library {path}: {e}")))?;
        ids.push(added["id"].clone());
    }
    let (mut linked, mut unlinked) = (0, 0);
    for id in ids {
        let r = s.execute("library.relink", &json!({"library": id})).map_err(|e| CliError::Failed(e.to_string()))?;
        linked += r["linked"].as_u64().unwrap_or(0);
        unlinked = r["unlinked"].as_u64().unwrap_or(0);
    }
    errln!(io, "library: linked {linked} frame(s), {unlinked} unlinked");
    if strict && unlinked > 0 {
        return Err(CliError::Failed(format!(
            "{out} wasn't written (--strict): {unlinked} frame(s) standing in for library instances stayed unlinked (no --library has their component)"
        )));
    }
    Ok(s.doc().map_err(|e| CliError::Failed(e.to_string()))?.clone())
}

pub fn render(file: &str, out: &str, scale: f64, page: Option<&str>, io: &mut Io) -> CliResult<i32> {
    let doc = load(file, io)?;
    let page = page_named(&doc, page)?;
    let e = ext(out);
    if !matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return Err(CliError::Usage(format!("render writes .png, .jpg or .webp, not `{out}`")));
    }
    let pix = render_page(&doc, page, scale)?;
    write(out, &encode(&doc, &pix, &e)?)?;
    outln!(io, "{out} ({}×{})", pix.width(), pix.height());
    Ok(0)
}

/// Parse a script: a JSON array of steps, `{"commands": [...]}`, or JSON lines.
pub fn parse_script(text: &str) -> Result<Vec<BatchStep>, String> {
    let steps: Vec<Value> = match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(a)) => a,
        Ok(Value::Object(o)) if o.contains_key("commands") => {
            o.get("commands").and_then(Value::as_array).cloned().ok_or("`commands` must be an array")?
        }
        Ok(v @ Value::Object(_)) => vec![v],
        Ok(_) => return Err("a script is an array of {\"command\", \"params\"} objects".into()),
        Err(_) => text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
            .map(|(i, l)| serde_json::from_str::<Value>(l).map_err(|e| format!("line {}: {e}", i + 1)))
            .collect::<Result<_, _>>()?,
    };
    steps
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let cmd = s.get("command").and_then(Value::as_str).ok_or_else(|| format!("step {i}: `command` (a string) is required"))?;
            figcraft_engine::batch::refuse_unknown_step_keys(i, &s).map_err(|e| e.to_string())?;
            let params = match s.get("params") {
                None | Some(Value::Null) => json!({}),
                Some(p @ Value::Object(_)) => p.clone(),
                Some(_) => return Err(format!("step {i} ({cmd}): `params` must be an object")),
            };
            let name = figcraft_engine::batch::step_name(i, &s).map_err(|e| e.to_string())?;
            Ok(BatchStep { name, ..BatchStep::new(cmd, params) })
        })
        .collect()
}

/// The largest script `run` reads (one may carry images as base64): a device, a pipe or a larger
/// file is refused before it is read (#1114).
pub const MAX_SCRIPT: u64 = 1 << 30;

pub fn run_script(script: &str, input: Option<&str>, out: Option<&str>, strict: bool, summary: bool, io: &mut Io) -> CliResult<i32> {
    let bytes = figcraft_engine::file_access::read_capped(script, MAX_SCRIPT).map_err(|e| CliError::Failed(e.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|_| CliError::Failed(format!("{script}: not UTF-8")))?;
    let steps = parse_script(&text).map_err(|e| CliError::Failed(format!("{script}: {e}")))?;
    let (mut s, input_images_left_out) = match input {
        Some(path) => {
            let mut s = Session::empty();
            s.execute("file.open", &json!({"path": path})).map_err(|e| CliError::Failed(format!("can't open {path}: {e}")))?;
            let left_out = s.ds().map_err(|e| CliError::Failed(e.to_string()))?.images_lost_saving_to(path).unwrap_or(0);
            (s, left_out)
        }
        None => (Session::new(), 0),
    };
    // One undo step and all-or-nothing, the way the same commands behave through `command.batch`
    // (MCP, the control channel, plugins): `{"$step": n}` and `{"$ref": "name"}` resolve against the
    // steps before it, and a step that fails takes the whole script back instead of leaving the
    // earlier steps applied. The result lines are held back until the script is through, so none of
    // them reports work that was rolled back.
    let mut scope = BatchScope::new(&steps).map_err(|e| CliError::Failed(format!("{script}: {e}")))?;
    let mut failed_at = 0;
    // Each step's warnings from batches that failed inside an `onError: "continue"` batch.
    let mut caught = Vec::with_capacity(steps.len());
    let mut missing = Vec::new();
    let outcome = s.grouped(&format!("run {script}"), |s| {
        let ran = steps.iter().enumerate().try_for_each(|(i, step)| {
            failed_at = i;
            let ran = s.batch_step(&mut scope, &step.command, &step.params);
            caught.push(std::mem::take(&mut s.caught_warnings));
            ran?;
            s.ui_requests.clear();
            Ok(())
        });
        // Before the group ends, while the tabs the script closed can still be read; also when a
        // step failed, as the warnings reported then are those of the steps before it. A batch that
        // ran and failed has rolled its own back already, so as it left them before that (one
        // refused before it ran left none).
        let batch_failed = ran.is_err() && steps.get(failed_at).is_some_and(|step| step.command == "command.batch");
        let docs = if batch_failed && !s.aborted_docs.is_empty() { std::mem::take(&mut s.aborted_docs) } else { s.reported_docs() };
        missing = missing_fonts_in(docs.iter().map(|(path, doc)| (path.as_deref(), &**doc)));
        ran
    });
    if let Err(e) = outcome {
        let cmd = steps.get(failed_at).map_or("", |step| step.command.as_str());
        let i = failed_at;
        outln!(io, "{}", json!({"step": i, "command": cmd, "ok": false, "error": e.to_string(), "rolledBack": true}));
        // Plugin-supplied text: escape terminal controls and line breaks.
        errln!(io, "error: step {i} ({}) failed: {}", plain(cmd), plain(&e.to_string()));
        errln!(io, "the script's document changes were rolled back");
        // The steps before it ran (and warned) before the rollback, and so did a failed batch's first ones.
        let mut ran = scope.into_results();
        if cmd == "command.batch" {
            ran.push(json!({"warnings": std::mem::take(&mut s.aborted_warnings)}));
        }
        report_warnings(&grouped_warnings(&ran, &caught), &missing, io);
        return Ok(1);
    }
    // A plugin panel the script's end closed (its widget is gone) reports as closed.
    let results = s.batch_results(scope);
    for (i, (step, v)) in steps.iter().zip(&results).enumerate() {
        let shown = if !summary {
            Some(Cow::Borrowed(v))
        } else if step.command == "command.batch" {
            Some(batch_data(v, &step.params["commands"])).filter(|kept| !kept.is_empty()).map(|kept| Cow::Owned(Value::Array(kept)))
        } else {
            has_data(v, reads(&step.command)).then_some(Cow::Borrowed(v))
        };
        if let Some(v) = shown {
            outln!(io, "{}", json!({"step": i, "command": step.command, "ok": true, "result": v}));
        }
    }
    let warnings = grouped_warnings(&results, &caught);
    // A script may close its last document: then there are no pages to report.
    let doc = s.doc().ok();
    // The script's text as it draws: a character its font lacks shows in another one. A script
    // that closed the last document left no text to check.
    let fallbacks = doc.map(figcraft_engine::fonts::fallback_chars).map(|f| f.messages()).unwrap_or_default();
    if summary {
        outln!(io, "{}", json!({"summary": run_summary(&steps, &results, doc, &missing, &warnings, &fallbacks)}));
    }
    // A save that fails says so before the warnings, so they still end stderr.
    let saved = match out {
        Some(out) => (|| {
            let ds = s.ds().map_err(|e| CliError::Failed(e.to_string()))?;
            refuse_dropping_images_from_script(input.map(|input| (input, input_images_left_out)), ds, out)?;
            if ext(out) == "figcraft" {
                // Through the engine, so the version history is kept.
                write(out, &figcraft_engine::cmd::file::file_bytes_at(ds, out).map_err(|e| CliError::Failed(e.to_string()))?)?;
            } else {
                write_doc(&ds.doc, ds.page, out, strict, io)?;
            }
            errln!(io, "wrote {out}");
            Ok(())
        })(),
        None => Ok(()),
    };
    let code = saved.map_or_else(|e| crate::report_error(&e, io), |()| 0);
    report_warnings(&warnings, &missing, io);
    for line in &fallbacks {
        errln!(io, "warning: {}", plain(line));
    }
    Ok(code)
}

/// Each warning once at the end, so one that a long output scrolled away (or `tail` cut) still shows,
/// then each missing family a layer uses that no step warned about ([`unwarned_fonts`]).
fn report_warnings(warnings: &[(&str, usize, usize)], missing: &[figcraft_engine::fonts::Missing], io: &mut Io) {
    for (w, count, first) in warnings {
        let times = if *count == 1 { format!("step {first}") } else { format!("{count} times, first in step {first}") };
        // A missing font's warning names the family (a Penpot import's, several); the documents say
        // how many layers draw in what.
        let fonts: Vec<_> = missing.iter().filter(|m| names_font(w, m)).collect();
        let drawn: String = match fonts[..] {
            [m] => format!("; {}", drawn_in(m)),
            _ => fonts.iter().map(|m| format!("; {}: {}", m.family, drawn_in(m))).collect(),
        };
        // Font names come from font files: the whole line is made plain, not only the warning.
        errln!(io, "warning: {}", plain(&format!("{w} ({times}{drawn})")));
    }
    for (w, m) in unwarned_fonts(warnings, missing) {
        errln!(io, "warning: {}", plain(&format!("{w} ({})", drawn_in(m))));
    }
}

/// How many of a missing family's layers draw in which font.
fn drawn_in(m: &figcraft_engine::fonts::Missing) -> String {
    let shown_in = if m.shown_in.is_empty() { "a fallback font".to_string() } else { m.shown_in.join(", ") };
    format!("{} layers draw in {shown_in}", m.layers)
}

/// The missing families text layers use that no step's warning names (a command such as
/// `text.style` sets one without warning), each with the warning a step setting it gives.
fn unwarned_fonts<'a>(
    warnings: &[(&str, usize, usize)],
    missing: &'a [figcraft_engine::fonts::Missing],
) -> Vec<(String, &'a figcraft_engine::fonts::Missing)> {
    missing
        .iter()
        .filter(|m| m.layers > 0 && !warnings.iter().any(|(w, ..)| names_font(w, m)))
        .map(|m| {
            let w = figcraft_engine::fonts::missing_warning(&m.family, &[])
                .unwrap_or_else(|| format!("{} isn't installed: its text draws in a fallback font", m.family));
            (w, m)
        })
        .collect()
}

/// The fonts the open documents and the ones the script closed use that aren't installed, each
/// family once (in any capitalization, as a document counts them): a script may have set text in
/// one document and gone on in another, or saved and closed it. A file reopened counts once, as
/// it was last.
fn missing_fonts_in<'a>(docs: impl Iterator<Item = (Option<&'a str>, &'a figcraft_engine::doc::Document)>) -> Vec<figcraft_engine::fonts::Missing> {
    let mut all: Vec<figcraft_engine::fonts::Missing> = Vec::new();
    let mut files: Vec<&str> = Vec::new();
    // By file, not spelling: a file saved by one path and reopened by another is still one.
    let docs = docs.filter(|(path, _)| {
        let Some(p) = *path else { return true };
        let first = !files.iter().any(|f| figcraft_engine::file_access::same_file(f, p));
        if first {
            files.push(p);
        }
        first
    });
    for m in docs.flat_map(|(_, doc)| figcraft_engine::fonts::missing(doc)) {
        match all.iter_mut().find(|k| k.family.to_lowercase() == m.family.to_lowercase()) {
            Some(k) => {
                k.layers += m.layers;
                for f in m.shown_in {
                    if !k.shown_in.contains(&f) {
                        k.shown_in.push(f);
                    }
                }
            }
            None => all.push(m),
        }
    }
    all
}

/// What `--summary` prints of a `command.batch` step's result: the children that return data and
/// the failed ones (`onError: "continue"`), each with its step, and of a nested batch the same;
/// layers made or changed are left out. `commands`: the batch's `commands` param.
fn batch_data(v: &Value, commands: &Value) -> Vec<Value> {
    let mut kept = Vec::new();
    for (j, child) in v.as_array().into_iter().flatten().enumerate() {
        let (outcome, result) = child_result(child);
        // A failed child (no result) is kept whole.
        let Some(result) = result else {
            kept.push(child.clone());
            continue;
        };
        let shown = if commands[j]["command"] == "command.batch" {
            Some(batch_data(result, &commands[j]["params"]["commands"])).filter(|k| !k.is_empty()).map(Value::Array)
        } else {
            has_data(result, commands[j]["command"].as_str().is_none_or(reads)).then(|| result.clone())
        };
        if let Some(shown) = shown {
            let mut out = if outcome { child.clone() } else { json!({"step": j}) };
            out["result"] = shown;
            kept.push(out);
        }
    }
    kept
}

/// A `command.batch` child's result, and whether it came wrapped in an outcome (`onError:
/// "continue"`); a failed child has none.
fn child_result(child: &Value) -> (bool, Option<&Value>) {
    let outcome = child.get("ok").is_some() && child.get("step").is_some();
    (outcome, if outcome { child.get("result") } else { Some(child) })
}

/// A step's id (or ids), for the summary's `named`.
fn id_of(v: &Value) -> Value {
    v.get("id").or_else(|| v.get("ids")).cloned().unwrap_or(Value::Null)
}

/// The ids of a `command.batch` result's children named with `as`, by name under the batch's
/// `path`: the steps down to it (`3/0` for the batch that is child 0 of script step 3). Paths are
/// only numbers, so no name (`3/card` included) can stand for another batch's. `commands`: the
/// batch's `commands` param.
fn batch_named(path: &str, v: &Value, commands: &Value, named: &mut serde_json::Map<String, Value>) {
    let mut own = serde_json::Map::new();
    for (j, child) in v.as_array().into_iter().flatten().enumerate() {
        let Some(result) = child_result(child).1 else { continue };
        let command = &commands[j];
        if command["command"] == "command.batch" {
            batch_named(&format!("{path}/{j}"), result, &command["params"]["commands"], named);
        } else if let Some(name) = command["as"].as_str() {
            own.insert(name.to_string(), id_of(result));
        }
    }
    if !own.is_empty() {
        named.insert(path.to_string(), Value::Object(own));
    }
}

/// Whether `command` only reads (it makes no undo step), or is none the engine knows (a plug-in's).
fn reads(command: &str) -> bool {
    figcraft_engine::find_command(command).is_none_or(|c| !c.history)
}

/// A step's result that is more than the layers it made or changed and its warnings (which the
/// summary lists): what `node.find`, `design.audit` and other reading steps return. The layers
/// `node.create` made under one (`children`) are only data when one of them is. `reads`: the step
/// only reads, so the ids it returns are its data (`node.get` with `fields: []`).
fn has_data(v: &Value, reads: bool) -> bool {
    match v {
        Value::Object(o) => o.iter().any(|(k, v)| match k.as_str() {
            "id" | "ids" => reads,
            "ok" | "warnings" => false,
            "children" => v.as_array().is_none_or(|kids| kids.iter().any(|kid| has_data(kid, reads))),
            _ => true,
        }),
        Value::Null | Value::Bool(_) => false,
        _ => true,
    }
}

/// The steps' warnings, each once in the order they first came: its text, how many times it came
/// and the first script step that gave it (a `command.batch` step for its children's). `caught`:
/// each step's [`Session::caught_warnings`].
fn grouped_warnings<'a>(results: &'a [Value], caught: &'a [Vec<Vec<String>>]) -> Vec<(&'a str, usize, usize)> {
    let mut out: Vec<(&str, usize, usize)> = Vec::new();
    // A missing family's warnings are one, in any capitalization and style (the first one's text
    // names its fallback), and join a Penpot import's that listed the family before them; any
    // other warning groups by its exact text.
    let mut keys: Vec<(bool, String)> = Vec::new();
    for (i, v) in results.iter().enumerate() {
        let mut entries = caught.get(i).into_iter().flatten();
        let mut found = Vec::new();
        figcraft_engine::warnings_in(v, &mut entries, &mut found);
        // Each entry belongs to a failed batch in the results; one that none took still counts.
        found.extend(entries.flatten().map(String::as_str));
        for w in found {
            let key = missing_family(w).map_or_else(|| (false, w.to_string()), |f| (true, f));
            match keys.iter().position(|k| *k == key || (key.0 && !k.0 && penpot_lists(&k.1, &key.1))) {
                Some(g) => out[g].1 += 1,
                None => {
                    keys.push(key);
                    out.push((w, 1, i));
                }
            }
        }
    }
    out
}

/// The family, in lowercase, that a missing-font warning (`fonts::missing_warning`) names.
fn missing_family(w: &str) -> Option<String> {
    w.split_once(" isn't installed: its text draws in a fallback font").map(|(family, _)| family.to_lowercase())
}

/// Whether warning `w` is about missing family `m`: a font warning that names it, or a Penpot
/// import's, which lists the families it lacks as `'Family' (e.g. 'Layer')` (controls left out).
fn names_font(w: &str, m: &figcraft_engine::fonts::Missing) -> bool {
    let family = m.family.to_lowercase();
    missing_family(w).map_or_else(|| penpot_lists(w, &family), |f| f == family)
}

/// Whether `w` is a Penpot import's warning that lists `family` (in lowercase) among the ones it
/// lacks.
fn penpot_lists(w: &str, family: &str) -> bool {
    let listed: String = family.chars().filter(|c| !c.is_control()).take(160).collect();
    w.starts_with("Penpot: ") && w.to_lowercase().contains(&format!("'{listed}' (e.g. '"))
}

/// `run --summary`'s line: steps run, layers per page, the ids of the steps named with `as`, the
/// fonts the open documents lack and each warning once, then the characters the final document's
/// fonts lack (`fallbacks`), which no step gave. No document (the script closed it): no pages.
fn run_summary(
    steps: &[BatchStep],
    results: &[Value],
    doc: Option<&Document>,
    missing: &[figcraft_engine::fonts::Missing],
    warnings: &[(&str, usize, usize)],
    fallbacks: &[String],
) -> Value {
    let pages: Vec<Value> = doc
        .into_iter()
        .flat_map(|doc| doc.pages.iter().filter_map(|p| Some(json!({"name": doc.node(*p)?.name, "layers": doc.subtree(*p).len().saturating_sub(1)}))))
        .collect();
    let (mut named, mut in_batches) = (serde_json::Map::new(), serde_json::Map::new());
    for (i, (step, v)) in steps.iter().zip(results).enumerate() {
        if let Some(name) = &step.name {
            named.insert(name.clone(), id_of(v));
        }
        if step.command == "command.batch" {
            batch_named(&i.to_string(), v, &step.params["commands"], &mut in_batches);
        }
    }
    json!({
        "steps": steps.len(),
        "pages": pages,
        "named": named,
        "namedInBatches": in_batches,
        "missingFonts": missing_fonts(missing),
        "warnings": warnings
            .iter()
            .map(|(w, count, first)| json!({"warning": w, "count": count, "firstStep": first}))
            .chain(unwarned_fonts(warnings, missing).iter().map(|(w, m)| json!({"warning": format!("{w} ({})", drawn_in(m)), "count": 1, "firstStep": null})))
            .chain(fallbacks.iter().map(|w| json!({"warning": w, "count": 1, "firstStep": null})))
            .collect::<Vec<_>>(),
    })
}

/// Link the components of `file` (a `.figcraft`) to their code as `mappings` (a
/// `figcraft.connect.json`) says, and save it in place unless `dry_run`. Prints what was linked;
/// entries that were skipped are warnings on stderr, and linking nothing fails (exit code 1).
pub fn connect_publish(file: &str, mappings: &str, dry_run: bool, io: &mut Io) -> CliResult<i32> {
    if ext(file) != "figcraft" {
        return Err(CliError::Usage(format!("{file}: connect publish saves code links in a .figcraft file")));
    }
    let mut s = Session::empty();
    s.execute("file.open", &json!({"path": file})).map_err(|e| CliError::Failed(format!("can't open {file}: {e}")))?;
    let r = s.execute("codeConnect.import", &json!({"path": mappings})).map_err(|e| CliError::Failed(format!("{mappings}: {e}")))?;
    for w in r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        errln!(io, "warning: {w}");
    }
    let linked = r["linked"].as_u64().unwrap_or(0);
    if linked == 0 {
        errln!(io, "error: no component of {file} matches a link in {mappings}: nothing published");
        return Ok(1);
    }
    if dry_run {
        outln!(io, "{linked} component link(s) from {mappings} would be published to {file} (dry run: not saved)");
        return Ok(0);
    }
    // The engine's save: written whole or not at all, with the file's version history.
    s.execute("file.save", &json!({})).map_err(|e| CliError::Failed(format!("can't save {file}: {e}")))?;
    outln!(io, "published {linked} component link(s) from {mappings} to {file}");
    Ok(0)
}

#[cfg(test)]
mod tests {
    /// Streams that swallow what a command writes.
    macro_rules! io {
        () => {
            &mut Io { out: &mut Vec::new(), err: &mut Vec::new() }
        };
    }

    use super::*;

    /// `info` and a script's failure print what a file and its steps name, controls escaped.
    #[test]
    fn info_and_a_failed_script_print_what_they_were_given() {
        let dir = std::env::temp_dir().join(format!("figcraft-cli-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (svg, script) = (dir.join("a.svg"), dir.join("s.json"));
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#).unwrap();
        std::fs::write(&script, r#"[{"command":"no.such\u001b"}]"#).unwrap();
        assert_eq!(info(svg.to_str().unwrap(), false, io!()).unwrap(), 0);
        assert_eq!(run_script(script.to_str().unwrap(), None, None, false, false, io!()).unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The characters a script's font lacks are `warning:` lines naming the family and style they
    /// were set in, each character, its kind, the font it draws in and the layer, the same ones
    /// `info` prints as `note:` lines for the file it wrote and `file.fontReport` lists; text the
    /// font has warns of nothing, and a script that closes its last document still succeeds
    /// (#3957). The fonts are synthetic: one with ASCII only, and one with only ✓ and ⅐ loaded
    /// as Inter, the first fallback family, in a style no other text is set in, so the fallback
    /// is known on every machine.
    #[test]
    fn run_warns_and_info_notes_the_characters_drawn_in_a_fallback_font() {
        const STYLE: &str = "FigCraft Fallback Check";
        let family = "FigCraft Fallback Ascii";
        let ascii: Vec<char> = (' '..='~').collect();
        let synthetic_font = figcraft_engine::fonts::synthetic_font;
        assert_eq!(figcraft_text::load_font_bytes(synthetic_font(family, STYLE, &ascii)), [family]);
        assert_eq!(figcraft_text::load_font_bytes(synthetic_font("Inter", STYLE, &['✓', '⅐'])), ["Inter"]);
        let dir = std::env::temp_dir().join(format!("figcraft-cli-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (script, file) = (dir.join("s.json"), dir.join("out.figcraft"));
        let text_in = |text: &str| json!({"command": "text.create", "params": {"text": text, "x": 0, "y": 0, "props": {"fontFamily": family, "fontStyle": STYLE, "name": "Title"}}});
        let text = text_in("ok ✓ ⅐");
        let lines = |err: &[u8], prefix: &str| -> Vec<String> {
            String::from_utf8_lossy(err)
                .lines()
                .filter_map(|l| l.strip_prefix(prefix))
                .filter(|l| l.contains(" lacks "))
                .map(str::to_string)
                .collect()
        };
        let expected = format!("\"{family}\" {STYLE} lacks 2 characters (gaps), drawn in Inter: ✓ ⅐ (in \"Title\")");

        std::fs::write(&script, json!([text, {"command": "file.fontReport"}]).to_string()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_script(script.to_str().unwrap(), None, Some(file.to_str().unwrap()), false, false, &mut Io { out: &mut out, err: &mut err });
        assert_eq!(code.unwrap(), 0);
        let report: Value = String::from_utf8_lossy(&out).lines().last().map(|l| serde_json::from_str(l).unwrap()).unwrap();
        assert_eq!(
            report["result"]["fallbackChars"],
            json!([{"family": family, "style": STYLE, "drawsIn": "Inter", "kind": "gaps", "chars": ["✓", "⅐"], "count": 2, "layers": ["Title"], "layerCount": 1}]),
            "{report}"
        );
        assert_eq!(lines(&err, "warning: "), std::slice::from_ref(&expected));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(info(file.to_str().unwrap(), false, &mut Io { out: &mut out, err: &mut err }).unwrap(), 0);
        assert_eq!(lines(&err, "note: "), std::slice::from_ref(&expected));
        // The summary lists it with the steps' warnings, and stderr still ends with it once.
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(run_script(script.to_str().unwrap(), None, None, false, true, &mut Io { out: &mut out, err: &mut err }).unwrap(), 0);
        let summary: Value = String::from_utf8_lossy(&out).lines().last().map(|l| serde_json::from_str(l).unwrap()).unwrap();
        let listed: Vec<&Value> = summary["summary"]["warnings"].as_array().unwrap().iter().filter(|w| w["warning"] == expected.as_str()).collect();
        assert_eq!(listed.len(), 1, "{summary}");
        assert_eq!(lines(&err, "warning: "), [expected]);

        std::fs::write(&script, json!([text_in("ok")]).to_string()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(run_script(script.to_str().unwrap(), None, None, false, false, &mut Io { out: &mut out, err: &mut err }).unwrap(), 0);
        assert!(lines(&err, "warning: ").is_empty(), "text the font has: {}", String::from_utf8_lossy(&err));

        std::fs::write(&script, json!([text, {"command": "file.close", "params": {"force": true}}]).to_string()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_script(script.to_str().unwrap(), None, None, false, false, &mut Io { out: &mut out, err: &mut err });
        assert_eq!(code.unwrap(), 0, "{}", String::from_utf8_lossy(&err));
        assert!(lines(&err, "warning: ").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `export --format webm` writes into a folder that doesn't exist yet, as every other format
    /// does, and refuses a folder layout, whatever the output is named.
    #[test]
    fn a_webm_export_makes_its_folder_and_refuses_a_layout() {
        let dir = std::env::temp_dir().join(format!("figcraft-cli-webm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new();
        let id = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
        for (time, x) in [(0, 0.0), (200, 30.0)] {
            let key = json!({"ids": [id], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0.0}}});
            s.execute("motion.keyframe", &key).unwrap();
        }
        s.execute("motion.timeline", &json!({"duration": 200, "fps": 10})).unwrap();
        let file = dir.join("doc.figcraft");
        let mut doc = s.doc().unwrap().clone();
        let page = doc.first_page().unwrap();
        // A sound on the timeline whose file is missing, which the video leaves out.
        let track = figcraft_doc::anim::motion::AudioTrack::new(0, "Beat", "beat", 200);
        figcraft_doc::anim::motion::audio_of_mut(doc.node_mut(page).unwrap()).unwrap().push(track);
        write_doc(&doc, page, file.to_str().unwrap(), false, io!()).unwrap();

        let target = |format: Option<&str>, layout: Option<&str>| Target {
            format: format.map(str::to_string),
            scale: 1.0,
            page: None,
            node: None,
            print: PrintSettings::default(),
            vd_compat: VdCompat::default(),
            strict: false,
            layout: layout.map(str::to_string),
        };
        let out = dir.join("new").join("motion.webm");
        assert_eq!(export(file.to_str().unwrap(), out.to_str().unwrap(), &target(None, None), io!()).unwrap(), 0);
        assert!(std::fs::read(&out).unwrap().starts_with(&[0x1a, 0x45, 0xdf, 0xa3]), "a Matroska file in the new folder");
        // `--strict` holds the left-out sound against it.
        let strict = dir.join("strict.webm");
        let refused = export(file.to_str().unwrap(), strict.to_str().unwrap(), &Target { strict: true, ..target(None, None) }, io!());
        assert!(matches!(&refused, Err(CliError::Failed(e)) if e.contains("audio")), "{refused:?}");
        assert!(!strict.exists(), "nothing written");

        let assets = dir.join("assets");
        let refused = export(file.to_str().unwrap(), assets.to_str().unwrap(), &target(Some("webm"), Some("ios")), io!());
        assert!(matches!(refused, Err(CliError::Usage(_))), "a layout and a video don't mix");
        assert!(!assets.exists(), "nothing written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_escapes_controls_and_leaves_quotes_and_paths() {
        assert_eq!(plain("a\u{1b}[31m\nb"), r"a\u{1b}[31m\nb");
        assert_eq!(plain(r"Bob's C:\files"), r"Bob's C:\files");
    }

    #[test]
    fn script_formats() {
        assert_eq!(parse_script(r#"[{"command":"a"},{"command":"b","params":{"x":1}}]"#).unwrap().len(), 2);
        assert_eq!(parse_script(r#"{"commands":[{"command":"a"}]}"#).unwrap().len(), 1);
        assert_eq!(parse_script("{\"command\":\"a\"}\n\n// note\n{\"command\":\"b\"}\n").unwrap().len(), 2);
        assert!(parse_script("[{\"params\":{}}]").is_err());
        assert!(parse_script("[{\"command\":\"a\",\"params\":3}]").is_err());
        assert!(parse_script("not json\n").is_err());
        assert!(parse_script("42").is_err());
        // `args` for `params` would run the step without them (#1413).
        let e = parse_script(r#"[{"command":"a"},{"command":"b","args":{"x":1}}]"#).unwrap_err().to_string();
        assert!(e.contains("step 1: unknown key `args`"), "{e}");
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize("Home / Hero"), "Home _ Hero");
        assert_eq!(sanitize("../.."), "_");
        assert_eq!(sanitize(""), "layer");
        assert_eq!(sanitize("CON"), "_CON");
        assert_eq!(sanitize(" .nul.txt. "), "_nul.txt");
        assert_eq!(sanitize("COM1"), "_COM1");
        assert_eq!(sanitize("HomeCON"), "HomeCON");
        // The same characters the app's export keeps (#1154): only what file systems refuse goes.
        assert_eq!(sanitize("Homepage - desktop (live + verbeteringen)"), "Homepage - desktop (live + verbeteringen)");
        assert_eq!(sanitize("Q&A, 50% #1 [v2] {x} ~é"), "Q&A, 50% #1 [v2] {x} ~é");
        assert_eq!(sanitize("a\\b:c*d?e\"f<g>h|i\tj"), "a_b_c_d_e_f_g_h_i_j");
        assert_eq!(sanitize(" .hidden. "), "hidden");
        assert_eq!(sanitize(" . .name. . "), "name", "spaces and dots at the edges, mixed");
        assert_eq!(sanitize(&"x".repeat(300)).chars().count(), 100);
        assert_eq!(sanitize(&"\u{1F600}".repeat(100)), "\u{1F600}".repeat(50), "at most 200 bytes, whole characters");
    }

    #[test]
    fn sanitizes_names_that_become_devices_at_the_character_limit() {
        assert_eq!(sanitize(&format!("CON{}X", " ".repeat(97))), format!("_CON{}", " ".repeat(96)));
    }

    #[test]
    fn sanitizes_names_that_become_devices_at_the_byte_limit() {
        assert_eq!(sanitize(&format!("NUL{}  X", "\u{2003}".repeat(65))), format!("_NUL{} ", "\u{2003}".repeat(65)));
    }

    #[test]
    fn default_page_skips_leading_divider() {
        let mut doc = Document::new("divider");
        let page = doc.first_page().unwrap();
        doc.create(page, figcraft_doc::NodeKind::Frame, "First", 0.0, 0.0, 40.0, 30.0).unwrap();
        let divider = doc.add_page("- Divider");
        doc.pages.retain(|p| *p != divider);
        doc.pages.insert(0, divider);
        assert!(doc.is_divider(divider));
        assert_eq!(page_named(&doc, None).unwrap(), page);
        assert_eq!(page_named(&doc, Some("- Divider")).unwrap(), divider);
        let pm = render_page(&doc, page_named(&doc, None).unwrap(), 1.0).unwrap();
        assert_eq!((pm.width(), pm.height()), (40, 30));
        assert!(render_page(&doc, divider, 1.0).is_err());
    }

    #[test]
    fn export_depth_errors_preserve_conversion_destinations() {
        let mut doc = Document::new("export depth");
        let page = doc.first_page().unwrap();
        let root = doc.create(page, figcraft_doc::NodeKind::Frame, "root", 0.0, 0.0, 32.0, 32.0).unwrap();
        let mut parent = root;
        for _ in 1..257 {
            parent = doc.create(parent, figcraft_doc::NodeKind::Group, "group", 0.0, 0.0, 32.0, 32.0).unwrap();
        }
        doc.create(parent, figcraft_doc::NodeKind::Rectangle, "leaf", 0.0, 0.0, 8.0, 8.0).unwrap();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("figcraft-cli-export-depth-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for ext in ["svg", "pdf"] {
            let path = dir.join(format!("previous.{ext}"));
            std::fs::write(&path, b"previous export").unwrap();
            let CliError::Failed(error) = write_doc(&doc, page, path.to_str().unwrap(), false, io!()).unwrap_err() else {
                panic!("depth overflow must be an operation failure");
            };
            assert!(error.contains("maximum export depth of 256"), "{ext}: {error}");
            assert!(error.contains("select an inner layer"), "{ext}: {error}");
            assert_eq!(std::fs::read(&path).unwrap(), b"previous export");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("figcraft-cli-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    /// `export -o new/folder/clip.mp4` makes the folder, as the other single-file exports do.
    #[test]
    fn an_mp4_export_makes_its_folder() {
        let dir = temp_dir("mp4");
        let (script, file) = (dir.join("s.jsonl"), dir.join("a.figcraft"));
        let key = |t: u32, x: u32| {
            format!(
                r#"{{"command":"motion.keyframe","params":{{"ids":[{{"$ref":"r"}}],"property":"Position","time":{t},"value":{{"Vec2":{{"x":{x},"y":0}}}}}}}}"#
            )
        };
        let steps = [r#"{"command":"shape.rectangle","params":{"x":0,"y":0,"width":20,"height":20},"as":"r"}"#.to_string(), key(0, 0), key(1000, 80)];
        std::fs::write(&script, steps.join("\n")).unwrap();
        assert_eq!(run_script(script.to_str().unwrap(), None, Some(file.to_str().unwrap()), false, false, io!()).unwrap(), 0);
        let out = dir.join("new").join("folder").join("clip.mp4");
        let t = Target {
            format: None,
            scale: 1.0,
            page: None,
            node: None,
            print: PrintSettings::default(),
            vd_compat: VdCompat::default(),
            strict: false,
            layout: None,
        };
        assert_eq!(export(file.to_str().unwrap(), out.to_str().unwrap(), &t, io!()).unwrap(), 0);
        assert!(figcraft_format::video::size(&std::fs::read(&out).unwrap()).is_some(), "a video the reader plays");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `export --format mp4` and `--format webm` carry the page's trimmed audio track, heard from
    /// where it starts on the timeline.
    #[test]
    fn a_video_export_carries_a_trimmed_audio_track_where_it_starts() {
        let dir = temp_dir("video-sound");
        let wav = dir.join("tone.wav");
        // A second of silence, then a second of tone: a trim from 1 s plays the tone, the file's start silence.
        std::fs::write(&wav, figcraft_format::audio::test_wav_after(1000, 1000, 8000)).unwrap();
        let mut s = Session::new();
        let id = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
        for (time, x) in [(0, 0), (400, 40)] {
            s.execute("motion.keyframe", &json!({"ids": [id], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}})).unwrap();
        }
        let track = s.execute("motion.audio", &json!({"path": wav.to_string_lossy()})).unwrap()["id"].clone();
        // 100 ms of the file, from 1 s into it, from 200 ms on a 400 ms timeline.
        s.execute("motion.audioUpdate", &json!({"id": track, "start": 200, "trimIn": 1000, "trimOut": 1100})).unwrap();
        s.execute("motion.timeline", &json!({"duration": 400, "fps": 10})).unwrap();
        let file = dir.join("doc.figcraft");
        let doc = s.doc().unwrap();
        write_doc(doc, doc.first_page().unwrap(), file.to_str().unwrap(), false, io!()).unwrap();
        let loudest = |sound: &figcraft_format::audio::Sound, from: f64, to: f64| {
            let at = |ms: f64| ((ms * f64::from(sound.rate) / 1000.0) as usize).min(sound.frames.len());
            sound.frames[at(from)..at(to)].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
        };
        for format in ["mp4", "webm"] {
            let out = dir.join(format!("clip.{format}"));
            let t = Target {
                format: None,
                scale: 1.0,
                page: None,
                node: None,
                print: PrintSettings::default(),
                vd_compat: VdCompat::default(),
                strict: false,
                layout: None,
            };
            assert_eq!(export(file.to_str().unwrap(), out.to_str().unwrap(), &t, io!()).unwrap(), 0);
            let go = std::sync::atomic::AtomicBool::new(false);
            let sound = figcraft_format::audio::decode(&std::fs::read(&out).unwrap(), usize::MAX, &go).expect("the video's sound");
            let (before, during, after) = (loudest(&sound, 0.0, 180.0), loudest(&sound, 220.0, 280.0), loudest(&sound, 320.0, 400.0));
            assert!(during > 0.2, "{format}: the tone plays where the track sits: {during}");
            assert!(before < during / 10.0 && after < during / 10.0, "{format}: quiet around it: {before} {during} {after}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `export --node` exports a layer on another page than the first with its own page's timeline;
    /// with `--page` naming another page, it is refused.
    #[test]
    fn an_mp4_of_a_layer_plays_its_own_pages_timeline() {
        let dir = temp_dir("mp4-page");
        let mut doc = Document::new("pages");
        let first = doc.first_page().unwrap();
        doc.create(first, figcraft_doc::NodeKind::Rectangle, "Still", 0.0, 0.0, 20.0, 20.0).unwrap();
        let second = doc.add_page("Two");
        let mover = doc.create(second, figcraft_doc::NodeKind::Rectangle, "Mover", 0.0, 0.0, 20.0, 20.0).unwrap();
        let mut s = Session::with_document(doc);
        for (time, x) in [(0, 0), (500, 80)] {
            let key = json!({"ids": [mover.0], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}});
            s.execute("motion.keyframe", &key).unwrap();
        }
        let file = dir.join("pages.figcraft");
        write_doc(s.doc().unwrap(), first, file.to_str().unwrap(), false, io!()).unwrap();
        let out = dir.join("mover.mp4");
        let target = |page: Option<&str>| Target {
            format: None,
            scale: 1.0,
            page: page.map(str::to_owned),
            node: Some("Mover".into()),
            print: PrintSettings::default(),
            vd_compat: VdCompat::default(),
            strict: false,
            layout: None,
        };
        assert_eq!(export(file.to_str().unwrap(), out.to_str().unwrap(), &target(None), io!()).unwrap(), 0);
        assert!(figcraft_format::video::size(&std::fs::read(&out).unwrap()).is_some(), "a video the reader plays");
        let Err(CliError::Failed(e)) = export(file.to_str().unwrap(), out.to_str().unwrap(), &target(Some("Page 1")), io!()) else {
            panic!("a layer on another page than --page")
        };
        assert!(e.contains("not on page"), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A script path that is a folder or a device is refused before anything is read (#1114).
    #[test]
    fn a_script_that_isnt_a_regular_file_is_refused() {
        let dir = temp_dir("script-caps");
        let mut bad = vec![dir.to_string_lossy().into_owned()];
        if cfg!(unix) {
            bad.push("/dev/zero".into());
        }
        for path in bad {
            let Err(CliError::Failed(e)) = run_script(&path, None, None, false, false, io!()) else { panic!("{path} ran") };
            assert!(e.contains("is a folder, not a file") || e.contains("isn't a regular file"), "{path}: {e}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `connect publish` links the file's components as the mappings say and saves the file in
    /// place; a dry run saves nothing, and mappings that link nothing fail.
    #[test]
    fn connect_publish_links_components_and_saves_the_file() {
        let dir = temp_dir("connect");
        let file = dir.join("ui.figcraft");
        let file = file.to_str().unwrap();
        let mut s = Session::new();
        let frame = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Card"})).unwrap();
        s.execute("component.create", &json!({"ids": [frame["id"]]})).unwrap();
        s.execute("file.saveAs", &json!({"path": file})).unwrap();
        let mappings = dir.join("figcraft.connect.json");
        let link =
            |component: &str| json!({"component": component, "language": "react", "importPath": "@acme/ui", "name": "Card", "template": "<Card />"});
        std::fs::write(&mappings, json!({"version": 1, "links": [link("Card"), link("Nope")]}).to_string()).unwrap();
        let mappings = mappings.to_str().unwrap();
        let links = || {
            let mut s = Session::empty();
            s.execute("file.open", &json!({"path": file})).unwrap();
            let doc = s.doc().unwrap();
            doc.nodes().filter(|n| n.name == "Card").map(|n| n.code_links.len()).sum::<usize>()
        };

        assert_eq!(connect_publish(file, mappings, true, io!()).unwrap(), 0);
        assert_eq!(links(), 0, "a dry run saves nothing");
        assert_eq!(connect_publish(file, mappings, false, io!()).unwrap(), 0, "an unknown component is only a warning");
        assert_eq!(links(), 1, "Card is linked to its code in the saved file");

        let none = dir.join("none.json");
        std::fs::write(&none, json!({"version": 1, "links": [link("Nope")]}).to_string()).unwrap();
        assert_eq!(connect_publish(file, none.to_str().unwrap(), false, io!()).unwrap(), 1);
        assert!(matches!(connect_publish(dir.join("ui.svg").to_str().unwrap(), mappings, false, io!()), Err(CliError::Usage(_))));
        assert!(matches!(connect_publish(file, dir.join("missing.json").to_str().unwrap(), false, io!()), Err(CliError::Failed(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cross_page_script_links_survive_native_save_and_reopen() {
        let dir = temp_dir("run-cross-page");
        let script = dir.join("script.json");
        let file = dir.join("warehouse.figcraft");
        let steps = json!([
            {"command":"frame.create","as":"source","params":{"name":"List"}},
            {"command":"page.add","params":{"name":"Locations"}},
            {"command":"frame.create","as":"dest","params":{"name":"List"}},
            {"command":"proto.interaction.add","params":{"id":{"$ref":"source"},"dest":{"$ref":"dest"}}},
            {"command":"node.get","params":{"id":{"$ref":"source"}}}
        ]);
        std::fs::write(&script, steps.to_string()).unwrap();
        let mut stdout = Vec::new();
        let io = &mut Io { out: &mut stdout, err: &mut Vec::new() };
        assert_eq!(run_script(script.to_str().unwrap(), None, file.to_str(), false, io).unwrap(), 0);
        let lines: Vec<Value> = std::str::from_utf8(&stdout).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect();
        let source = &lines[0]["result"]["id"];
        let dest = &lines[2]["result"]["id"];
        let actions = &lines[4]["result"]["interactions"][0]["actions"];
        assert_eq!(&actions[0]["dest"], dest);

        let mut s = Session::empty();
        s.execute("file.open", &json!({"path":file})).unwrap();
        let from = s.execute("node.get", &json!({"id":source})).unwrap();
        let page = |id: &Value| s.doc().unwrap().page_of(figcraft_engine::params::id_of(id).unwrap()).unwrap();
        assert_ne!(page(source), page(dest));
        assert_eq!(&from["interactions"][0]["actions"], actions);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A script resolves `{"$step": n}` like the same commands through `command.batch`. Each step
    /// used to run on its own, so the reference reached `parent` unresolved, `node.create` read it
    /// as "no parent" and the layer landed on the page — with every step reporting success.
    #[test]
    fn a_script_puts_a_layer_in_a_layer_an_earlier_step_made() {
        let dir = temp_dir("run-step");
        let script = dir.join("script.json");
        std::fs::write(
            &script,
            r#"[
                {"command": "node.create", "params": {"type": "frame", "name": "Card", "x": 0, "y": 0, "width": 200, "height": 100}},
                {"command": "node.create", "params": {"type": "rectangle", "name": "child", "parent": {"$step": 0}, "x": 10, "y": 10, "width": 20, "height": 20}}
            ]"#,
        )
        .unwrap();
        let out = dir.join("out.figcraft");
        assert_eq!(run_script(script.to_str().unwrap(), None, Some(out.to_str().unwrap()), false, false, io!()).unwrap(), 0);

        let mut s = Session::empty();
        s.execute("file.open", &json!({"path": out.to_str().unwrap()})).unwrap();
        let doc = s.doc().unwrap();
        let page = s.page().unwrap();
        let top = doc.node(page).unwrap().children.clone();
        assert_eq!(top.len(), 1, "only the frame is top level, not the rectangle too");
        assert_eq!(doc.node(top[0]).unwrap().name, "Card");
        let inner = doc.node(top[0]).unwrap().children.clone();
        assert_eq!(inner.len(), 1, "the rectangle went inside the frame");
        assert_eq!(doc.node(inner[0]).unwrap().name, "child");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A script names its steps with `as` and reads paths into their results, like `command.batch`.
    #[test]
    fn a_script_refers_to_named_steps_and_paths() {
        let dir = temp_dir("run-ref");
        let script = dir.join("script.json");
        std::fs::write(
            &script,
            r#"[
                {"command": "node.create", "as": "card", "params": {"type": "frame", "name": "Card", "x": 0, "y": 0, "width": 200, "height": 100}},
                {"command": "edit.duplicate", "as": "copy", "params": {"ids": [{"$ref": "card"}]}},
                {"command": "node.set", "params": {"ids": [{"$ref": "copy", "field": "ids/0"}], "props": {"name": "Copy"}}}
            ]"#,
        )
        .unwrap();
        let out = dir.join("out.figcraft");
        assert_eq!(run_script(script.to_str().unwrap(), None, Some(out.to_str().unwrap()), false, false, io!()).unwrap(), 0);

        let mut s = Session::empty();
        s.execute("file.open", &json!({"path": out.to_str().unwrap()})).unwrap();
        let doc = s.doc().unwrap();
        let top = doc.node(s.page().unwrap()).unwrap().children.clone();
        let names: Vec<_> = top.iter().map(|id| doc.node(*id).unwrap().name.clone()).collect();
        assert_eq!(names, ["Card", "Copy"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `--summary` keeps a long script's output short: one line with the counts and the named ids,
    /// plus the lines of the steps that return data, where a line per step runs to tens of thousands.
    #[test]
    fn a_summary_replaces_the_line_per_step_but_keeps_data() {
        let dir = temp_dir("run-summary");
        let script = dir.join("script.jsonl");
        let mut lines =
            vec![r#"{"command": "node.create", "as": "card", "params": {"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100}}"#.to_string()];
        lines.extend((1..900).map(|i| format!(r#"{{"command": "shape.rectangle", "params": {{"x": {i}, "y": 0, "width": 10, "height": 10}}}}"#)));
        lines.push(r#"{"command": "node.find", "params": {"type": "frame"}}"#.into());
        std::fs::write(&script, lines.join("\n")).unwrap();
        let run = |summary: bool| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = run_script(script.to_str().unwrap(), None, None, false, summary, &mut Io { out: &mut out, err: &mut err }).unwrap();
            assert_eq!(code, 0);
            String::from_utf8(out).unwrap()
        };
        let (every, short) = (run(false), run(true));
        assert_eq!(every.lines().count(), 901, "a line per step stays the default");
        assert!(short.len() < 2000, "{} characters", short.len());

        let lines: Vec<Value> = short.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2, "{short}");
        assert_eq!(lines[0]["command"], "node.find", "a step that returns data keeps its line");
        let summary = &lines[1]["summary"];
        assert_eq!(summary["steps"], 901);
        assert!(summary["pages"][0]["layers"].as_u64().unwrap() >= 900, "{summary}");
        assert_eq!(summary["named"]["card"], lines[0]["result"]["ids"][0], "the named frame is the one found");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A reading step's result stays in the summary even when it is only an id (`node.get` with
    /// `fields: []`), in the script and in a batch; the editing step before it prints nothing.
    #[test]
    fn a_summary_keeps_a_reading_step_that_returns_only_an_id() {
        let dir = temp_dir("run-summary-id");
        let script = dir.join("script.json");
        let rect = json!({"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}});
        let get = json!({"command": "node.get", "params": {"id": {"$step": 0}, "fields": []}});
        std::fs::write(&script, json!([rect, get, {"command": "command.batch", "params": {"commands": [rect, get]}}]).to_string()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(run_script(script.to_str().unwrap(), None, None, false, true, &mut Io { out: &mut out, err: &mut err }).unwrap(), 0);
        let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert_eq!(lines[0]["step"], 1, "{lines:?}");
        assert!(lines[0]["result"]["id"].is_u64(), "{lines:?}");
        let kept = lines[1]["result"].as_array().unwrap();
        assert_eq!((kept.len(), &kept[0]["step"]), (1, &json!(1)), "{lines:?}");
        assert!(kept[0]["result"]["id"].is_u64(), "{lines:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    const NO_SUCH_FONT: &str = "Nonexistent Sans 3956";

    /// `run` on `lines` (a script, one step a line) in both output forms: the call's result, stdout
    /// and stderr of each.
    fn run_both(name: &str, lines: &[String], out: Option<&str>) -> [(CliResult<i32>, String, String); 2] {
        let dir = temp_dir(name);
        let script = dir.join("script.jsonl");
        std::fs::write(&script, lines.join("\n")).unwrap();
        // As the CLI's entry does, so a missing font is known to be missing.
        figcraft_text::scan_system_fonts();
        let runs = [false, true].map(|summary| {
            let (mut o, mut e) = (Vec::new(), Vec::new());
            let out = out.map(|f| dir.join(f).to_str().unwrap().to_string());
            let r = run_script(script.to_str().unwrap(), None, out.as_deref(), false, summary, &mut Io { out: &mut o, err: &mut e });
            (r, String::from_utf8(o).unwrap(), String::from_utf8(e).unwrap())
        });
        std::fs::remove_dir_all(dir).unwrap();
        runs
    }

    fn text_in(font: &str) -> String {
        format!(r#"{{"command": "text.create", "params": {{"text": "Hi", "x": 0, "y": 0, "props": {{"fontFamily": "{font}"}}}}}}"#)
    }

    /// `n` text layers made from script step `first` on, then one step that sets `font` on them all.
    fn texts_set_to(first: usize, n: usize, font: &str) -> Vec<String> {
        // In the default font, whichever this build has, so only the missing family warns.
        let mut lines: Vec<String> = (0..n).map(|_| r#"{"command": "text.create", "params": {"text": "Hi", "x": 0, "y": 0}}"#.to_string()).collect();
        let ids: Vec<String> = (first..first + n).map(|i| format!(r#"{{"$step": {i}}}"#)).collect();
        lines.push(format!(r#"{{"command": "node.set", "params": {{"ids": [{}], "props": {{"fontFamily": "{font}"}}}}}}"#, ids.join(", ")));
        lines
    }

    /// One step that sets a missing family on 40 layers ends either output with one warning that
    /// names the family, the 40 layers and the font they draw in, also when the script then goes on
    /// in another document, or sets the family on half of them in another capitalization there.
    #[test]
    fn a_missing_font_ends_the_run_with_its_layers_and_fallback() {
        let mut lines = texts_set_to(0, 40, NO_SUCH_FONT);
        let mut runs = Vec::from(run_both("run-missing-font", &lines, None));
        lines.push(r#"{"command": "file.new"}"#.into());
        runs.extend(run_both("run-missing-font-new", &lines, None));
        let mut cases = texts_set_to(0, 20, NO_SUCH_FONT);
        cases.push(r#"{"command": "file.new"}"#.into());
        cases.extend(texts_set_to(22, 20, &NO_SUCH_FONT.to_lowercase()));
        runs.extend(run_both("run-missing-font-case", &cases, None));
        // What this machine draws the family in.
        let mut s = Session::new();
        s.execute("text.create", &json!({"text": "Hi", "props": {"fontFamily": NO_SUCH_FONT}})).unwrap();
        let fallback = figcraft_engine::fonts::missing(s.doc().unwrap()).remove(0).shown_in;
        for (r, out, err) in runs {
            assert_eq!(r.unwrap(), 0);
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 1, "{err}");
            assert!(warned[0].contains(NO_SUCH_FONT) && warned[0].contains("40 layers draw in "), "{err}");
            assert!(!fallback.is_empty() && fallback.iter().all(|f| warned[0].contains(f.as_str())), "{fallback:?}: {err}");
            assert!(err.trim_end().ends_with(warned[0]), "the warning comes last: {err}");
            if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                let missing = summary["summary"]["missingFonts"].as_array().unwrap();
                assert_eq!((missing.len(), &missing[0]["layers"]), (1, &json!(40)), "{out}");
            }
        }
    }

    /// A script that saves and closes the document it set a missing family in still ends with the
    /// family's 40 layers and fallback, in either output, also when a later step (or a batch refused
    /// before it runs) fails, or a batch (or a batch in a batch) that did all that fails, even when
    /// another batch catches that and goes on; reopening the file, by its path or another spelling
    /// of it, or the caught batch moving a layer the restored tab holds too, doesn't count them
    /// twice, and layers set in another missing family in the tab the caught batch's rollback
    /// restored count as well.
    #[test]
    fn a_missing_font_in_a_closed_document_keeps_its_layers() {
        let dir = temp_dir("run-missing-font-closed-file");
        let path = dir.join("saved.figcraft").to_str().unwrap().to_string();
        let other_spelling = dir.join(".").join("saved.figcraft").to_str().unwrap().to_string();
        let mut lines = texts_set_to(0, 40, NO_SUCH_FONT);
        lines.push(json!({"command": "file.save", "params": {"path": path}}).to_string());
        let close = r#"{"command": "file.close"}"#.to_string();
        lines.push(close.clone());
        let then = |more: &[String]| [lines.as_slice(), more].concat();
        let fail = r#"{"command": "no.such.command"}"#.to_string();
        // The batch has rolled itself back before the script does.
        let batch = |steps: &[String]| format!(r#"{{"command": "command.batch", "params": {{"commands": [{}]}}}}"#, steps.join(", "));
        let in_batch = batch(&then(std::slice::from_ref(&fail)));
        let select = r#"{"command": "select.none"}"#.to_string();
        let in_nested = batch(&[select.clone(), in_batch.clone()]);
        // A batch that catches the failure goes on, but the file keeps what the failed one wrote.
        let caught = format!(r#"{{"command": "command.batch", "params": {{"onError": "continue", "commands": [{in_batch}]}}}}"#);
        let reopen = json!({"command": "file.open", "params": {"path": other_spelling}}).to_string();
        let mut runs: Vec<_> = run_both("run-missing-font-closed", &lines, None).into_iter().map(|r| (r, 0)).collect();
        for (name, script, code) in [
            ("run-missing-font-closed-batch", vec![in_batch], 1),
            ("run-missing-font-closed-nested", vec![in_nested], 1),
            ("run-missing-font-closed-caught", vec![caught.clone(), select.clone()], 0),
            ("run-missing-font-caught-reopened", vec![caught.clone(), reopen.clone()], 0),
        ] {
            runs.extend(run_both(name, &script, None).into_iter().map(|r| (r, code)));
        }
        for (name, more, code) in [
            ("run-missing-font-reopened", vec![r#"{"command": "file.reopenClosed"}"#.to_string(), close.clone()], 0),
            ("run-missing-font-respelled", vec![reopen], 0),
            ("run-missing-font-closed-failed", vec![fail.clone()], 1),
            // Refused before it runs, so it has rolled nothing back of its own.
            (
                "run-missing-font-closed-refused",
                vec![format!(r#"{{"command": "command.batch", "params": {{"onError": "bogus", "commands": [{select}]}}}}"#)],
                1,
            ),
        ] {
            runs.extend(run_both(name, &then(&more), None).into_iter().map(|r| (r, code)));
        }
        // Made before the caught batch, which moves and renames one before it saves: still 40.
        let find = r#"{"command": "node.find", "as": "found", "params": {"type": "text"}}"#.to_string();
        let moved = r#"{"command": "node.set", "params": {"ids": [{"$ref": "found", "field": "ids/0"}], "props": {"x": 50, "name": "Moved"}}}"#;
        let save = json!({"command": "file.save", "params": {"path": path}}).to_string();
        let moved = batch(&[find, moved.to_string(), save, close.clone(), fail.clone()]);
        let caught_moved = format!(r#"{{"command": "command.batch", "params": {{"onError": "continue", "commands": [{moved}]}}}}"#);
        let script = [texts_set_to(0, 40, NO_SUCH_FONT), vec![caught_moved, select.clone()]].concat();
        runs.extend(run_both("run-missing-font-caught-moved", &script, None).into_iter().map(|r| (r, 0)));
        for ((r, out, err), code) in runs {
            assert_eq!(r.unwrap(), code, "{err}");
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 1, "{err}");
            assert!(warned[0].contains(NO_SUCH_FONT) && warned[0].contains("40 layers draw in "), "{err}");
            if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                assert_eq!(summary["summary"]["missingFonts"][0]["layers"], 40, "{out}");
            }
        }
        // The tab the caught batch's rollback restored is edited further: its layers count too,
        // next to the ones its file keeps.
        const OTHER_FONT: &str = "Nonexistent Serif 3956";
        let edited = [vec![caught], texts_set_to(1, 40, OTHER_FONT)].concat();
        for (r, out, err) in run_both("run-missing-font-caught-edited", &edited, None) {
            assert_eq!(r.unwrap(), 0, "{err}");
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 2, "{err}");
            for font in [NO_SUCH_FONT, OTHER_FONT] {
                assert!(warned.iter().any(|w| w.contains(font) && w.contains("40 layers draw in ")), "{font}: {err}");
            }
            if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                let missing = summary["summary"]["missingFonts"].as_array().unwrap();
                assert!(missing.len() == 2 && missing.iter().all(|m| m["layers"] == 40), "{out}");
            }
        }
        // Each layer also sets its first letter in another family; the caught batch sets all of them
        // Bold and one layer's letter in a third family before it saves. The layer's two copies
        // share only the first family: it still counts 40 layers, the second all 40 and the third
        // the one, and the first draws in the fallbacks of both its styles. Those are two families
        // of their own here, one per style (a weight installed as a family of its own), so neither
        // copy's can stand for the other's.
        const RESTYLED_FONT: &str = "Nonexistent Restyled 3956";
        const STAND_IN: &str = "FigCraft Stand-in Fixture 3956";
        let stand_ins = [STAND_IN.to_string(), format!("{STAND_IN} Bold")];
        let base = figcraft_text::find_face(RESTYLED_FONT, "Regular").expect("a font to draw text in");
        {
            let mut db = figcraft_text::fontdb::db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
            for family in &stand_ins {
                db.add(figcraft_text::fontdb::Face::from_bytes(base.bytes.clone(), base.index, Some(family), Some("Regular")).unwrap());
            }
        }
        figcraft_text::set_stand_in(RESTYLED_FONT, &[STAND_IN.to_string()]).unwrap();
        let drawn = ["Regular", "Bold"].map(|style| figcraft_text::stand_in_family(RESTYLED_FONT, style));
        assert_eq!(drawn, stand_ins.clone().map(Some));
        const THIRD_FONT: &str = "Nonexistent Mono 3956";
        let ids: Vec<String> = (0..40).map(|i| format!(r#"{{"$step": {i}}}"#)).collect();
        let letter = |ids: &str, font: &str| {
            format!(r#"{{"command": "text.style", "params": {{"ids": [{ids}], "start": 0, "end": 1, "fontFamily": "{font}"}}}}"#)
        };
        let find = r#"{"command": "node.find", "as": "found", "params": {"type": "text"}}"#.to_string();
        let restyled = batch(&[
            find,
            r#"{"command": "node.set", "params": {"ids": {"$ref": "found", "field": "ids"}, "props": {"fontStyle": "Bold"}}}"#.to_string(),
            letter(r#"{"$ref": "found", "field": "ids/0"}"#, THIRD_FONT),
            json!({"command": "file.save", "params": {"path": path}}).to_string(),
            close,
            fail,
        ]);
        let caught_restyled = format!(r#"{{"command": "command.batch", "params": {{"onError": "continue", "commands": [{restyled}]}}}}"#);
        let script = [texts_set_to(0, 40, RESTYLED_FONT), vec![letter(&ids.join(", "), OTHER_FONT), caught_restyled, select]].concat();
        let runs = run_both("run-missing-font-caught-restyled", &script, None);
        figcraft_text::clear_stand_ins(Some(RESTYLED_FONT));
        for (r, out, err) in runs {
            assert_eq!(r.unwrap(), 0, "{err}");
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 3, "{err}");
            for (font, layers) in [(RESTYLED_FONT, 40), (OTHER_FONT, 40), (THIRD_FONT, 1)] {
                let line = warned.iter().find(|w| w.contains(font)).unwrap_or_else(|| panic!("{font}: {err}"));
                assert!(line.contains(&format!("{layers} layers draw in ")), "{font}: {err}");
                if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                    let missing = summary["summary"]["missingFonts"].as_array().unwrap();
                    let m = missing.iter().find(|m| m["family"] == font).unwrap_or_else(|| panic!("{font}: {out}"));
                    assert_eq!(m["layers"], layers, "{font}: {out}");
                    if font == RESTYLED_FONT {
                        let mut shown: Vec<&str> = m["shownIn"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
                        shown.sort_unstable();
                        assert_eq!(shown, stand_ins, "{out}");
                    }
                }
                if font == RESTYLED_FONT {
                    let [regular, bold] = &stand_ins;
                    let both = [format!("{regular}, {bold}"), format!("{bold}, {regular}")];
                    assert!(both.iter().any(|b| line.contains(&format!("40 layers draw in {b}"))), "{err}");
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A command that sets a missing family without warning (`text.style`) still ends either
    /// output with one warning naming the family, its 40 layers and what they draw in.
    #[test]
    fn a_missing_font_no_step_warned_about_still_warns() {
        let mut lines: Vec<String> = (0..40).map(|_| r#"{"command": "text.create", "params": {"text": "Hi", "x": 0, "y": 0}}"#.to_string()).collect();
        let ids: Vec<String> = (0..40).map(|i| format!(r#"{{"$step": {i}}}"#)).collect();
        lines.push(format!(r#"{{"command": "text.style", "params": {{"ids": [{}], "fontFamily": "{NO_SUCH_FONT}"}}}}"#, ids.join(", ")));
        for (r, out, err) in run_both("run-missing-font-unwarned", &lines, None) {
            assert_eq!(r.unwrap(), 0, "{err}");
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 1, "{err}");
            assert!(warned[0].contains(NO_SUCH_FONT) && warned[0].contains("(40 layers draw in "), "{err}");
            if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                let listed = summary["summary"]["warnings"].as_array().unwrap();
                assert!(listed.len() == 1 && listed[0]["warning"].as_str().unwrap().contains("40 layers draw in "), "{out}");
            }
        }
    }

    /// A Penpot file that opens with a missing family on 40 layers ends either output with the
    /// import's warning once, for its step, with the layers and what they draw in; no other line
    /// names the family again, also when a later step sets the family's layers in another style
    /// and warns about it too.
    #[test]
    fn a_penpot_files_missing_font_warns_once() {
        figcraft_text::scan_system_fonts();
        let mut s = Session::new();
        for _ in 0..40 {
            s.execute("text.create", &json!({"text": "Hi", "props": {"fontFamily": NO_SUCH_FONT}})).unwrap();
        }
        let dir = temp_dir("run-penpot-missing-font");
        let file = dir.join("in.penpot");
        std::fs::write(&file, figcraft_engine::cmd::file::penpot_bytes(s.doc().unwrap()).unwrap().0).unwrap();
        let open = json!({"command": "file.open", "params": {"path": file}}).to_string();
        let find = r#"{"command": "node.find", "as": "found", "params": {"type": "text"}}"#.to_string();
        let bold = r#"{"command": "node.set", "params": {"ids": {"$ref": "found", "field": "ids"}, "props": {"fontStyle": "Bold"}}}"#.to_string();
        for (script, times) in [(vec![open.clone()], 1), (vec![open, find, bold], 2)] {
            for (r, out, err) in run_both("run-penpot-missing-font-script", &script, None) {
                assert_eq!(r.unwrap(), 0, "{err}");
                let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:") && l.contains(NO_SUCH_FONT)).collect();
                assert_eq!(warned.len(), 1, "{err}");
                let first = if times == 1 { "(step 0".to_string() } else { format!("({times} times, first in step 0") };
                assert!(warned[0].contains("Penpot: ") && warned[0].contains(&first) && warned[0].contains("40 layers draw in "), "{err}");
                if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                    let listed: Vec<&Value> = summary["summary"]["warnings"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|w| w["warning"].as_str().unwrap().contains(NO_SUCH_FONT))
                        .collect();
                    assert!(listed.len() == 1 && listed[0]["firstStep"] == 0 && listed[0]["count"] == times, "{out}");
                    let missing = &summary["summary"]["missingFonts"][0];
                    assert_eq!(missing["layers"], 40, "{out}");
                    let shown: Vec<&str> = missing["shownIn"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
                    assert!(!shown.is_empty() && shown.iter().all(|f| warned[0].contains(f)), "{out}\n{err}");
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A fallback's name comes from a font file: a line break or a terminal control in it can't
    /// split the warning or reach the terminal.
    #[test]
    fn a_warning_stays_one_plain_line() {
        let warning = format!("{NO_SUCH_FONT} isn't installed: its text draws in a fallback font. No font source has it");
        let shown_in = vec!["Evil\nwarning: forged\x1b[2J".to_string()];
        let missing = [figcraft_engine::fonts::Missing { family: NO_SUCH_FONT.into(), layers: 40, source: None, shown_in }];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        report_warnings(&[(warning.as_str(), 1, 0)], &missing, &mut Io { out: &mut out, err: &mut err });
        let err = String::from_utf8(err).unwrap();
        assert_eq!(err.lines().count(), 1, "{err}");
        assert!(err.contains("40 layers draw in Evil") && !err.contains('\x1b'), "{err}");
    }

    /// A step that fails takes the script back, but the warnings of the steps before it still end
    /// stderr, grouped, also when they ran in a batch (or a batch in a batch) that the failure aborted.
    #[test]
    fn a_failed_script_still_reports_earlier_warnings() {
        let steps = [text_in(NO_SUCH_FONT), text_in(NO_SUCH_FONT), r#"{"command": "no.such.command"}"#.to_string()];
        let batch = format!(r#"{{"command": "command.batch", "params": {{"commands": [{}]}}}}"#, steps.join(", "));
        let nested = format!(r#"{{"command": "command.batch", "params": {{"commands": [{}, {batch}]}}}}"#, r#"{"command": "select.none"}"#);
        for (name, lines) in [("run-fail-warnings", steps.to_vec()), ("run-fail-batch", vec![batch]), ("run-fail-nested", vec![nested])] {
            for (r, out, err) in run_both(name, &lines, None) {
                assert_eq!(r.unwrap(), 1);
                assert!(out.contains(r#""rolledBack":true"#), "{out}");
                assert!(err.contains("rolled back"), "{err}");
                let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
                assert_eq!(warned.len(), 1, "{name}: {err}");
                assert!(warned[0].contains(NO_SUCH_FONT) && warned[0].contains("2 times, first in step 0"), "{name}: {err}");
            }
        }
    }

    /// A batch that aborts keeps its finished steps' warnings, in order, but not their results: an
    /// export's bytes are let go with the rollback, also when later commands are not batches.
    #[test]
    fn an_aborted_batch_keeps_only_its_warnings() {
        figcraft_text::scan_system_fonts();
        let mut s = Session::new();
        let text = json!({"command": "text.create", "params": {"text": "Hi", "props": {"fontFamily": NO_SUCH_FONT}}});
        let export = json!({"command": "file.export", "params": {"format": "png"}});
        let failing = json!({"command": "no.such.command"});
        let inner = json!({"command": "command.batch", "params": {"commands": [text, failing]}});
        let batch = json!({"commands": [text, export, inner]});
        assert!(s.execute("command.batch", &batch).is_err());
        s.execute("select.none", &json!({})).unwrap();
        assert_eq!(s.aborted_warnings.len(), 2, "{:?}", s.aborted_warnings);
        assert!(s.aborted_warnings.iter().all(|w| w.contains(NO_SUCH_FONT)), "{:?}", s.aborted_warnings);
    }

    /// `--summary` leaves out the layers a batch made, in either error mode and in a batch in a
    /// batch, but keeps what a child found and a child that failed.
    #[test]
    fn a_summary_keeps_only_a_batchs_data_and_failures() {
        let rect = r#"{"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}}"#;
        let batch = |mode: &str, extra: &str| {
            let mut children = vec![rect; 900];
            children.push(extra);
            format!(r#"{{"command": "command.batch", "params": {{"onError": "{mode}", "commands": [{}]}}}}"#, children.join(", "))
        };
        let nested = |mode: &str, extra: &str| format!(r#"{{"command": "command.batch", "params": {{"commands": [{}]}}}}"#, batch(mode, extra));
        let find = r#"{"command": "node.find", "params": {"type": "rectangle", "limit": 1}}"#;
        let fail = r#"{"command": "no.such.command"}"#;
        let lines = [batch("abort", rect), batch("continue", rect), nested("abort", rect), nested("continue", rect)];
        let [(_, every, _), (r, short, _)] = run_both("run-batch-summary", &lines, None);
        assert_eq!(r.unwrap(), 0);
        assert!(every.len() > short.len());
        assert!(short.len() < 2000, "{} characters", short.len());
        assert_eq!(short.lines().count(), 1, "only the summary: {short}");

        let lines = [batch("abort", find), batch("continue", fail), nested("abort", find), nested("continue", fail)];
        let [_, (r, short, _)] = run_both("run-batch-summary-data", &lines, None);
        assert_eq!(r.unwrap(), 0);
        let lines: Vec<Value> = short.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 5, "{short}");
        // The nested batches' lines hold their inner batch's kept children, at its step 0.
        let kept = |line: &Value, nested: bool| if nested { line["result"][0]["result"].clone() } else { line["result"].clone() };
        for (line, nested) in [(&lines[0], false), (&lines[2], true)] {
            let found = kept(line, nested);
            assert_eq!(found, json!([{"step": 900, "result": found[0]["result"]}]), "{short}");
            assert!(found[0]["result"]["ids"].is_array(), "the find's result: {short}");
        }
        for (line, nested) in [(&lines[1], false), (&lines[3], true)] {
            let failed = kept(line, nested);
            assert_eq!(failed.as_array().unwrap().len(), 1, "{short}");
            assert_eq!((&failed[0]["step"], &failed[0]["ok"]), (&json!(900), &json!(false)), "the failed child: {short}");
        }
        assert_eq!((&lines[2]["result"][0]["step"], &lines[3]["result"].as_array().unwrap().len()), (&json!(0), &1), "{short}");
    }

    /// Warnings inside a `command.batch`, either error mode, count once each, on the script step
    /// that ran the batch.
    #[test]
    fn warnings_inside_a_batch_are_grouped() {
        let batch = |mode: &str| {
            format!(r#"{{"command": "command.batch", "params": {{"onError": "{mode}", "commands": [{0}, {0}]}}}}"#, text_in(NO_SUCH_FONT))
        };
        let lines = [r#"{"command": "select.none"}"#.to_string(), batch("abort"), batch("continue")];
        for (r, out, err) in run_both("run-batch-warnings", &lines, None) {
            assert_eq!(r.unwrap(), 0);
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 1, "{err}");
            assert!(warned[0].contains("4 times, first in step 1"), "{err}");
            if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                let w = &summary["summary"]["warnings"];
                assert_eq!((w.as_array().unwrap().len(), &w[0]["count"], &w[0]["firstStep"]), (1, &json!(4), &json!(1)), "{out}");
            }
        }
    }

    /// A batch that aborted inside an `onError: "continue"` batch keeps its warnings on the outer
    /// batch's step, without changing that batch's outcome for it, and a later batch refused for
    /// its params adds none of them again. Its warnings come first, in the order they ran: the
    /// group shows the text of the first one (the family as the aborted batch spelled it), not that
    /// of a sibling that ran after it.
    #[test]
    fn a_caught_batchs_warnings_stay_on_its_step() {
        let inner = format!(
            r#"{{"command": "command.batch", "params": {{"commands": [{0}, {0}, {{"command": "no.such.command"}}]}}}}"#,
            text_in(NO_SUCH_FONT)
        );
        let later = text_in(&NO_SUCH_FONT.to_lowercase());
        let outer = format!(r#"{{"command": "command.batch", "params": {{"onError": "continue", "commands": [{inner}, {later}]}}}}"#);
        let refused = r#"{"command": "command.batch", "params": {"noSuchParam": 1, "commands": []}}"#.to_string();
        for (lines, code) in [(vec![outer.clone()], 0), (vec![outer, refused], 1)] {
            for (r, out, err) in run_both("run-caught-batch", &lines, None) {
                assert_eq!(r.unwrap(), code, "{err}");
                if code == 0 {
                    // The failed child's outcome, as a continue-mode batch gives it (both forms keep it whole).
                    let first: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
                    let failed = &first["result"][0];
                    let mut fields: Vec<&str> = failed.as_object().into_iter().flat_map(|o| o.keys().map(String::as_str)).collect();
                    fields.sort_unstable();
                    assert_eq!(fields, ["command", "error", "ok", "step"], "{first}");
                    assert!(failed["error"].as_str().is_some_and(|e| e.contains("no.such.command")), "{first}");
                }
                let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
                assert_eq!(warned.len(), 1, "{err}");
                assert!(warned[0].contains(NO_SUCH_FONT) && warned[0].contains("3 times, first in step 0"), "{err}");
            }
        }
    }

    /// The warnings of results inside a result count too: a frame made with 40 text children in a
    /// missing family ends with one line for the family, on the frame's step. `--summary` leaves
    /// out what `node.create` made, children (none, too) and their warnings included.
    #[test]
    fn warnings_of_created_children_are_reported() {
        let kid = json!({"type": "text", "text": "Hi", "props": {"fontFamily": NO_SUCH_FONT}});
        let frame = json!({"command": "node.create", "params": {"type": "frame", "children": vec![kid; 40]}});
        let empty = json!({"command": "node.create", "params": {"type": "frame", "children": []}}).to_string();
        let in_batch = json!({"command": "command.batch", "params": {"commands": [{"command": "node.create", "params": {"type": "frame", "children": [{"type": "frame"}]}}]}});
        let lines = [r#"{"command": "select.none"}"#.to_string(), frame.to_string(), empty.clone(), empty, in_batch.to_string()];
        let runs = run_both("run-children-warnings", &lines, None);
        assert_eq!(runs[0].1.lines().count(), lines.len(), "{}", runs[0].1);
        assert_eq!(runs[1].1.lines().count(), 1, "only the summary: {}", runs[1].1);
        for (r, out, err) in runs {
            assert_eq!(r.unwrap(), 0);
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 1, "{err}");
            assert!(
                warned[0].contains(NO_SUCH_FONT) && warned[0].contains("40 times, first in step 1") && warned[0].contains("40 layers draw in "),
                "{err}"
            );
            if let Some(summary) = out.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v.get("summary").is_some()) {
                let w = &summary["summary"]["warnings"];
                assert_eq!((w.as_array().unwrap().len(), &w[0]["count"], &w[0]["firstStep"]), (1, &json!(40), &json!(1)), "{out}");
            }
        }
    }

    /// `--summary` names the children of batches that have an `as`, under each batch's path, so two
    /// batches may use the same name, and a name with a slash in it stands for no other layer.
    #[test]
    fn a_summary_names_batch_children_by_their_batch() {
        let rect =
            |name: &str| format!(r#"{{"command": "shape.rectangle", "params": {{"x": 0, "y": 0, "width": 10, "height": 10}}, "as": "{name}"}}"#);
        let batch = |mode: &str, more: &str| {
            format!(
                r#"{{"command": "command.batch", "params": {{"onError": "{mode}", "commands": [{{"command": "select.none"}}, {}{more}]}}}}"#,
                rect("card")
            )
        };
        // Step 2's batch has a nested batch (child 0) that names a `card` too, and a child named `0/card`.
        let nested = format!(r#"{{"command": "command.batch", "params": {{"commands": [{}, {}]}}}}"#, batch("abort", ""), rect("0/card"));
        // Step 3 is named `1/card`, like the child `card` of the batch at step 1.
        let lines = [batch("abort", ""), batch("continue", ""), nested, rect("1/card")];
        let [_, (r, out, _)] = run_both("run-named-children", &lines, None);
        assert_eq!(r.unwrap(), 0);
        let summary: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        let (named, in_batches) = (&summary["summary"]["named"], &summary["summary"]["namedInBatches"]);
        let ids = [&in_batches["0"]["card"], &in_batches["1"]["card"], &in_batches["2/0"]["card"], &in_batches["2"]["0/card"], &named["1/card"]];
        assert!(ids.iter().all(|id| id.is_string() || id.is_number()), "{summary}");
        for (i, a) in ids.iter().enumerate() {
            assert!(ids[i + 1..].iter().all(|b| a != b), "{summary}");
        }
    }

    /// A missing family's warnings are one line whatever style each layer asked for; other
    /// warnings group only when their text is the same.
    #[test]
    fn warnings_group_by_missing_family_or_exact_text() {
        let font = |style: &str| format!("{NO_SUCH_FONT} isn't installed: its text draws in a fallback font{style}. No font source has it");
        let results = [
            json!({"warnings": [font(""), "Frame Card has no auto layout", font(", in Regular (Bold not available)")]}),
            json!({"warnings": [font("").to_lowercase(), "Frame card has no auto layout"]}),
        ];
        let grouped = grouped_warnings(&results, &[]);
        let counts: Vec<(usize, usize)> = grouped.iter().map(|(_, count, first)| (*count, *first)).collect();
        assert_eq!(counts, [(3, 0), (1, 0), (1, 1)], "{grouped:?}");

        // Through a run: 40 layers in one missing family, half of them asking for another style.
        let mut lines: Vec<String> = (0..40).map(|_| r#"{"command": "text.create", "params": {"text": "Hi", "x": 0, "y": 0}}"#.to_string()).collect();
        for (half, style) in [(0..20, "Regular"), (20..40, "Black Italic")] {
            let ids: Vec<String> = half.map(|i| format!(r#"{{"$step": {i}}}"#)).collect();
            lines.push(format!(
                r#"{{"command": "node.set", "params": {{"ids": [{}], "props": {{"fontFamily": "{NO_SUCH_FONT}", "fontStyle": "{style}"}}}}}}"#,
                ids.join(", ")
            ));
        }
        for (r, _, err) in run_both("run-font-styles", &lines, None) {
            assert_eq!(r.unwrap(), 0);
            let warned: Vec<&str> = err.lines().filter(|l| l.starts_with("warning:")).collect();
            assert_eq!(warned.len(), 1, "{err}");
            assert!(warned[0].contains("2 times, first in step 40") && warned[0].contains("40 layers draw in "), "{err}");
        }
    }

    /// A script that ran but whose file can't be saved fails, and its stderr says so and then ends
    /// with the warnings.
    #[test]
    fn warnings_show_when_saving_fails() {
        let dir = temp_dir("run-save-fails");
        let script = dir.join("script.jsonl");
        std::fs::write(&script, text_in(NO_SUCH_FONT)).unwrap();
        // A folder where the file would go.
        let out = dir.join("out.figcraft");
        std::fs::create_dir(&out).unwrap();
        let (script, out) = (script.to_str().unwrap(), out.to_str().unwrap());
        for summary in [None, Some("--summary")] {
            let args = ["run", script, "--out", out].into_iter().chain(summary);
            let (mut o, mut e) = (Vec::new(), Vec::new());
            assert_eq!(crate::run(args, &mut o, &mut e), 1);
            let err = String::from_utf8(e).unwrap();
            let lines: Vec<&str> = err.lines().collect();
            let failed = lines.iter().position(|l| l.starts_with("error:")).unwrap_or_else(|| panic!("no error: {err}"));
            assert!(lines[failed + 1..].iter().any(|l| l.starts_with("warning:")), "{err}");
            assert!(lines.last().is_some_and(|l| l.starts_with("warning:") && l.contains(NO_SUCH_FONT)), "{err}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A script that closes its document runs with a summary too: no pages left to count.
    #[test]
    fn a_summary_without_a_document() {
        let [plain, (r, out, _)] = run_both("run-closed", &[r#"{"command": "file.close"}"#.to_string()], None);
        assert_eq!(plain.0.unwrap(), 0);
        assert_eq!(r.unwrap(), 0);
        let summary: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        assert_eq!((&summary["summary"]["steps"], &summary["summary"]["pages"]), (&json!(1), &json!([])), "{out}");
    }

    /// The script `run --help` shows is one that runs, and its second step uses the first.
    #[test]
    fn the_run_help_example_runs() {
        let mut cli = <crate::args::Cli as clap::CommandFactory>::command();
        let help = cli.find_subcommand_mut("run").unwrap().render_help().to_string();
        let example = &help[help.find("\n[\n").unwrap()..=help.rfind(']').unwrap()];
        let dir = temp_dir("run-help");
        let script = dir.join("script.json");
        std::fs::write(&script, example).unwrap();
        let out = dir.join("out.figcraft");
        assert_eq!(run_script(script.to_str().unwrap(), None, Some(out.to_str().unwrap()), false, false, io!()).unwrap(), 0);

        let mut s = Session::empty();
        s.execute("file.open", &json!({"path": out.to_str().unwrap()})).unwrap();
        let doc = s.doc().unwrap();
        let top = doc.node(s.page().unwrap()).unwrap().children.clone();
        assert_eq!(top.len(), 1);
        assert_eq!(doc.node(top[0]).unwrap().children.len(), 1, "the rectangle went inside the frame");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two steps with one name fail before anything runs.
    #[test]
    fn a_script_with_a_name_twice_runs_nothing() {
        let dir = temp_dir("run-dup-name");
        let script = dir.join("script.json");
        std::fs::write(&script, r#"[{"command": "select.none", "as": "a"}, {"command": "select.none", "as": "a"}]"#).unwrap();
        let Err(CliError::Failed(e)) = run_script(script.to_str().unwrap(), None, None, false, false, io!()) else {
            panic!("a name twice must fail")
        };
        assert!(e.contains("step 1: `as` \"a\" is already step 0's name"), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A step that fails takes the whole script back: nothing is written, and the failure says so.
    #[test]
    fn a_failed_step_leaves_no_output() {
        let dir = temp_dir("run-rollback");
        let script = dir.join("script.json");
        std::fs::write(
            &script,
            r#"[
                {"command": "node.create", "params": {"type": "frame", "name": "Card", "x": 0, "y": 0, "width": 200, "height": 100}},
                {"command": "node.set", "params": {"ids": [99999], "props": {"name": "nope"}}}
            ]"#,
        )
        .unwrap();
        let out = dir.join("out.figcraft");
        // The failure is the script's, not the call's: the CLI reports it and exits non-zero.
        assert_eq!(run_script(script.to_str().unwrap(), None, Some(out.to_str().unwrap()), false, false, io!()).unwrap(), 1);
        assert!(!out.exists(), "a script that failed writes nothing");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_script_output_over_its_input_is_refused_whichever_tab_the_script_left_active() {
        let dir = temp_dir("script-images-left-out");
        let input = dir.join("big.figcraft");
        std::fs::write(&input, b"kept").unwrap();
        let link = dir.join("link.figcraft");
        std::fs::hard_link(&input, &link).unwrap();
        let (input, link, other) = (input.to_str().unwrap(), link.to_str().unwrap(), dir.join("other.figcraft"));
        let duplicate = Session::new();
        let active = duplicate.ds().unwrap();

        for out in [input, link] {
            let refused = refuse_dropping_images_from_script(Some((input, 3)), active, out);
            assert!(matches!(&refused, Err(CliError::Failed(m)) if m.contains("3 of its images")), "{out}");
        }
        assert!(refuse_dropping_images_from_script(Some((input, 3)), active, other.to_str().unwrap()).is_ok());
        assert!(refuse_dropping_images_from_script(Some((input, 0)), active, input).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
