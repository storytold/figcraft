//! The file subcommands: info, export, convert, render and run.

use std::collections::HashMap;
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
        "missingFonts": missing.iter().map(|m| json!({"family": m.family, "layers": m.layers, "shownIn": m.shown_in})).collect::<Vec<_>>(),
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

/// A script's steps as written: a JSON array, `{"commands": [...]}`, or JSON lines, where a line
/// that isn't JSON is a step that says so.
fn script_values(text: &str) -> Result<Vec<Result<Value, String>>, String> {
    Ok(match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(a)) => a.into_iter().map(Ok).collect(),
        Ok(Value::Object(o)) if o.contains_key("commands") => {
            o.get("commands").and_then(Value::as_array).ok_or("`commands` must be an array")?.iter().cloned().map(Ok).collect()
        }
        Ok(v @ Value::Object(_)) => vec![Ok(v)],
        Ok(_) => return Err("a script is an array of {\"command\", \"params\"} objects".into()),
        Err(_) => text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
            .map(|(i, l)| serde_json::from_str::<Value>(l).map_err(|e| format!("line {}: {e}", i + 1)))
            .collect(),
    })
}

/// What the steps `values` hold, or what is wrong with each.
fn script_steps(values: &[Result<Value, String>]) -> Vec<Result<BatchStep, String>> {
    values.iter().enumerate().map(|(i, v)| v.as_ref().map_err(Clone::clone).and_then(|v| script_step(i, v))).collect()
}

/// Step `i` of a script, `s` as written.
fn script_step(i: usize, s: &Value) -> Result<BatchStep, String> {
    let cmd = s.get("command").and_then(Value::as_str).ok_or_else(|| format!("step {i}: `command` (a string) is required"))?;
    figcraft_engine::batch::refuse_unknown_step_keys(i, s).map_err(|e| e.to_string())?;
    let params = match s.get("params") {
        None | Some(Value::Null) => json!({}),
        Some(p @ Value::Object(_)) => p.clone(),
        Some(_) => return Err(format!("step {i} ({cmd}): `params` must be an object")),
    };
    let name = figcraft_engine::batch::step_name(i, s).map_err(|e| e.to_string())?;
    Ok(BatchStep { name, ..BatchStep::new(cmd, params) })
}

/// The largest script `run` reads (one may carry images as base64): a device, a pipe or a larger
/// file is refused before it is read (#1114).
pub const MAX_SCRIPT: u64 = 1 << 30;

/// The script's bytes: the file `script`, or standard input for `-`, at most [`MAX_SCRIPT`] of them.
fn read_script(script: &str) -> CliResult<Vec<u8>> {
    use std::io::Read as _;
    if script != "-" {
        return figcraft_engine::file_access::read_capped(script, MAX_SCRIPT).map_err(|e| CliError::Failed(e.to_string()));
    }
    let mut bytes = Vec::new();
    std::io::stdin().lock().take(MAX_SCRIPT + 1).read_to_end(&mut bytes).map_err(|e| CliError::Failed(format!("standard input: {e}")))?;
    if bytes.len() as u64 > MAX_SCRIPT {
        return Err(CliError::Failed("standard input: a script is at most 1 GB".into()));
    }
    Ok(bytes)
}

/// `run`: `script` is a file, or `-` for standard input. With `check`, see [`check_script`].
pub fn run_script(script: &str, input: Option<&str>, out: Option<&str>, strict: bool, check: bool, io: &mut Io) -> CliResult<i32> {
    let bytes = read_script(script)?;
    let script = if script == "-" { "standard input" } else { script };
    let text = String::from_utf8(bytes).map_err(|_| CliError::Failed(format!("{script}: not UTF-8")))?;
    let values = script_values(&text).map_err(|e| CliError::Failed(format!("{script}: {e}")))?;
    let steps = script_steps(&values);
    // A check lists a malformed step with the rest; a run stops at it before anything opens.
    if let (false, Some(Err(e))) = (check, steps.iter().find(|step| step.is_err())) {
        return Err(CliError::Failed(format!("{script}: {e}")));
    }
    let (mut s, input_images_left_out) = match input {
        Some(path) => {
            let mut s = Session::empty();
            s.execute("file.open", &json!({"path": path})).map_err(|e| CliError::Failed(format!("can't open {path}: {e}")))?;
            let left_out = s.ds().map_err(|e| CliError::Failed(e.to_string()))?.images_lost_saving_to(path).unwrap_or(0);
            (s, left_out)
        }
        None => (Session::new(), 0),
    };
    if check {
        return figcraft_engine::file_access::writes_held(|| check_script(&mut s, script, &values, io));
    }
    let steps: Vec<BatchStep> = steps.into_iter().flatten().collect();
    // One undo step and all-or-nothing, the way the same commands behave through `command.batch`
    // (MCP, the control channel, plugins): `{"$step": n}` and `{"$ref": "name"}` resolve against the
    // steps before it, and a step that fails takes the whole script back instead of leaving the
    // earlier steps applied. The result lines are held back until the script is through, so none of
    // them reports work that was rolled back.
    let mut scope = BatchScope::new(&steps).map_err(|e| CliError::Failed(format!("{script}: {e}")))?;
    let mut failed_at = 0;
    let outcome = s.grouped(&format!("run {script}"), |s| {
        for (i, step) in steps.iter().enumerate() {
            failed_at = i;
            s.batch_step(&mut scope, &step.command, &step.params)?;
            s.ui_requests.clear();
        }
        Ok(())
    });
    if let Err(e) = outcome {
        let cmd = steps.get(failed_at).map_or("", |step| step.command.as_str());
        let i = failed_at;
        outln!(io, "{}", json!({"step": i, "command": cmd, "ok": false, "error": e.to_string(), "rolledBack": true}));
        // Plugin-supplied text: escape terminal controls and line breaks.
        errln!(io, "error: step {i} ({}) failed: {}", plain(cmd), plain(&e.to_string()));
        errln!(io, "the script's document changes were rolled back");
        return Ok(1);
    }
    // A plugin panel the script's end closed (its widget is gone) reports as closed.
    for (i, (step, v)) in steps.iter().zip(s.batch_results(scope)).enumerate() {
        outln!(io, "{}", json!({"step": i, "command": step.command, "ok": true, "result": v}));
    }
    // The script's text as it draws: a character its font lacks shows in another one. A script
    // that closed the last document left no text to check.
    let fallbacks = s.doc().map(figcraft_engine::fonts::fallback_chars).map(|f| f.messages()).unwrap_or_default();
    for line in fallbacks {
        errln!(io, "warning: {}", plain(&line));
    }
    if let Some(out) = out {
        let ds = s.ds().map_err(|e| CliError::Failed(e.to_string()))?;
        refuse_dropping_images_from_script(input.map(|input| (input, input_images_left_out)), ds, out)?;
        if ext(out) == "figcraft" {
            // Through the engine, so the version history is kept.
            write(out, &figcraft_engine::cmd::file::file_bytes_at(ds, out).map_err(|e| CliError::Failed(e.to_string()))?)?;
        } else {
            write_doc(&ds.doc, ds.page, out, strict, io)?;
        }
        errln!(io, "wrote {out}");
    }
    Ok(0)
}

/// A failure `run --check` lists: where (`4`, or `4.1` for step 1 of the batch that is step 4), the
/// command and why.
type Failure = (String, String, String);

/// `run --check`, called with writes held: every step runs as in `command.batch` with
/// `"onError": "continue"` (a failed step alone is taken back), one result line each; `values` are
/// the steps as written. Each failure, also of a nested batch's steps, is listed on stderr, equal
/// ones together; a step that failed only because it refers to a step that failed says so instead.
/// Exit 1 when a step failed.
fn check_script(s: &mut Session, script: &str, values: &[Result<Value, String>], io: &mut Io) -> CliResult<i32> {
    let mut found: Vec<Failure> = Vec::new();
    let outcomes = s
        .grouped(&format!("run {script}"), |s| check_steps(s, "", values, script_steps(values), false, &mut found))
        .map_err(|e| CliError::Failed(format!("{script}: {e}")))?;
    for outcome in outcomes {
        outln!(io, "{outcome}");
    }
    // (command, why) and where it failed so, in the order first seen.
    let mut groups: Vec<((String, String), Vec<String>)> = Vec::new();
    let mut group_of: HashMap<(String, String), usize> = HashMap::new();
    for (at, cmd, why) in &found {
        let key = (cmd.clone(), why.clone());
        let g = *group_of.entry(key.clone()).or_insert_with(|| {
            groups.push((key, Vec::new()));
            groups.len() - 1
        });
        groups[g].1.push(at.clone());
    }
    // Plugin-supplied text: escape terminal controls and line breaks.
    for ((cmd, why), at) in &groups {
        errln!(io, "error: {} ({}): {}", step_list(at), plain(cmd), plain(why));
    }
    let mut failed: Vec<&str> = found.iter().map(|(at, ..)| at.as_str()).collect();
    failed.dedup();
    errln!(io, "check: {} step(s) failed; no file was written", failed.len());
    Ok(i32::from(!failed.is_empty()))
}

/// Check `values`, the steps of one batch (`prefix` says where it is: `""`, or `"4."` inside step
/// 4) as written and `steps` as read, in a scope of their own: their outcomes, each failure added to
/// `found`. A malformed step, or
/// one whose `as` an earlier step has, fails without running, so a reference to it is one to a
/// failed step; a nested batch's steps are checked the same way. `aborts`: the batch stops at its
/// first failed step when it runs.
fn check_steps(
    s: &mut Session,
    prefix: &str,
    values: &[Result<Value, String>],
    steps: Vec<Result<BatchStep, String>>,
    aborts: bool,
    found: &mut Vec<Failure>,
) -> figcraft_engine::Result<Vec<Value>> {
    // What is wrong with each step before it runs.
    let mut early: Vec<Option<String>> = steps.iter().map(|step| step.as_ref().err().cloned()).collect();
    let mut named: HashMap<String, usize> = HashMap::new();
    let mut stand_ins = Vec::with_capacity(steps.len());
    for (i, (step, raw)) in steps.iter().zip(values).enumerate() {
        let name = match step {
            Ok(step) => step.name.clone(),
            Err(_) => raw.as_ref().ok().and_then(|v| figcraft_engine::batch::step_name(i, v).ok().flatten()),
        };
        let name = name.filter(|n| match named.get(n) {
            Some(first) => {
                early[i].get_or_insert_with(|| format!("step {i}: `as` \"{n}\" is already step {first}'s name"));
                false
            }
            None => {
                named.insert(n.clone(), i);
                true
            }
        });
        stand_ins.push(BatchStep { name, ..BatchStep::new("", json!({})) });
    }
    let mut scope = BatchScope::new(&stand_ins)?;
    let mut check = |i: usize| -> figcraft_engine::Result<Value> {
        let step = &steps[i];
        Ok(match (&early[i], step) {
            (None, Ok(step)) if step.command == "command.batch" => check_batch(s, &mut scope, prefix, &step.params, found)?,
            (None, Ok(step)) => {
                let outcome = s.batch_step_outcome(&mut scope, &step.command, &step.params)?;
                failure(prefix, i, &outcome, found);
                outcome
            }
            (early, _) => {
                let command = values[i].as_ref().ok().and_then(|v| v.get("command")).and_then(Value::as_str).unwrap_or_default();
                let error = early.clone().or_else(|| step.as_ref().err().cloned()).unwrap_or_default();
                scope.push_failed();
                let outcome = json!({"step": i, "command": command, "ok": false, "error": error});
                failure(prefix, i, &outcome, found);
                outcome
            }
        })
    };
    let mut outcomes = Vec::with_capacity(steps.len());
    for i in 0..steps.len() {
        outcomes.push(check(i)?);
        // An aborting batch runs no step after its first failure: what those steps would write is
        // there for the rest of the batch's checks, but not after it.
        if aborts && outcomes[i]["ok"] == false {
            figcraft_engine::file_access::held_writes_discarded(|| (i + 1..steps.len()).try_for_each(|j| check(j).map(|o| outcomes.push(o))))?;
            break;
        }
    }
    Ok(outcomes)
}

/// The next step of `scope`, a nested `command.batch` with `params`, checked: each of its steps is
/// checked as a step of the script, read as the batch reads it, and, as when it runs, it fails and
/// is taken back when one of them failed, unless its `onError` is `"continue"`. A step it can't
/// read, or a name two steps take, fails it before anything runs, so nothing its steps write is
/// kept. Its outcome; the failures are added to `found`.
fn check_batch(s: &mut Session, scope: &mut BatchScope, prefix: &str, params: &Value, found: &mut Vec<Failure>) -> figcraft_engine::Result<Value> {
    let i = scope.next_step();
    let (continues, commands) = match batch_params(params) {
        Ok(checked) => checked,
        Err(error) => {
            scope.push_failed();
            let outcome = json!({"step": i, "command": "command.batch", "ok": false, "error": error});
            failure(prefix, i, &outcome, found);
            return Ok(outcome);
        }
    };
    let values: Vec<Result<Value, String>> = commands.iter().cloned().map(Ok).collect();
    let steps: Vec<_> = commands.iter().enumerate().map(|(j, c)| figcraft_engine::batch::parse_step(j, c).map_err(|e| e.to_string())).collect();
    // Why the batch would run none of its steps; that mistake is also listed as a failed step inside.
    let unread = match steps.iter().find_map(|step| step.as_ref().err()) {
        Some(e) => Some(e.clone()),
        None => BatchScope::new(&steps.iter().flatten().cloned().collect::<Vec<_>>()).err().map(|e| e.to_string()),
    };
    let label = params.get("label").and_then(Value::as_str).unwrap_or("Batch");
    let (mut inner, mut failed_inside) = (Vec::new(), false);
    let checked = s.grouped(label, |s| {
        let prefix = format!("{prefix}{i}.");
        if let Some(e) = unread {
            inner = figcraft_engine::file_access::held_writes_discarded(|| check_steps(s, &prefix, &values, steps, !continues, found))?;
            failed_inside = true;
            return Err(figcraft_engine::EngineError::Other(e));
        }
        inner = check_steps(s, &prefix, &values, steps, !continues, found)?;
        // With "abort", the first failed step fails the batch and takes it back.
        match inner.iter().find(|o| o["ok"] == false) {
            Some(first) if !continues => {
                failed_inside = true;
                Err(figcraft_engine::EngineError::Other(first["error"].as_str().unwrap_or_default().to_string()))
            }
            _ => Ok(()),
        }
    });
    Ok(match checked {
        Ok(()) => {
            let result = if continues { Value::Array(inner) } else { inner.into_iter().map(|o| o["result"].clone()).collect() };
            scope.push(result.clone());
            json!({"step": i, "command": "command.batch", "ok": true, "result": result})
        }
        Err(figcraft_engine::EngineError::Waiting) => return Err(figcraft_engine::EngineError::Waiting),
        Err(e) => {
            scope.push_failed();
            let outcome = json!({"step": i, "command": "command.batch", "ok": false, "error": e.to_string()});
            // A failed step inside is listed already.
            if !failed_inside {
                failure(prefix, i, &outcome, found);
            }
            outcome
        }
    })
}

/// A nested `command.batch`'s params as it reads them: whether its `onError` is `"continue"`, and
/// its steps.
fn batch_params(params: &Value) -> Result<(bool, &[Value]), String> {
    figcraft_engine::cmd::refuse_unknown_params("command.batch", params).map_err(|e| e.to_string())?;
    let continues = figcraft_engine::batch::continues_on_error(params).map_err(|e| e.to_string())?;
    let commands = params.get("commands").and_then(Value::as_array).ok_or("`commands` must be an array")?;
    Ok((continues, commands))
}

/// `outcome`'s failure, if it is one, added to `found`: step `i` of a batch (`prefix` says where it
/// is) that failed for a reason of its own, or only because it refers to a step that failed.
fn failure(prefix: &str, i: usize, outcome: &Value, found: &mut Vec<Failure>) {
    if outcome["ok"] != false {
        return;
    }
    let command = outcome["command"].as_str().unwrap_or_default();
    let why = match outcome["blockedBy"].as_u64() {
        Some(n) => format!("failed only because step {prefix}{n} failed"),
        None => without_step(i, command, outcome["error"].as_str().unwrap_or_default()),
    };
    found.push((format!("{prefix}{i}"), command.to_string(), why));
}

/// `error` without the "step i: " (or "step i (command): ") in it, so equal errors of different
/// steps read equal: the step is listed beside it.
fn without_step(i: usize, command: &str, error: &str) -> String {
    error.replacen(&format!("step {i}: "), "", 1).replacen(&format!("step {i} ({command}): "), "", 1)
}

/// "step 4", "steps 4, 9" or "steps 4, 9, 12 and 40 more".
fn step_list(steps: &[String]) -> String {
    const SHOWN: usize = 3;
    let shown: Vec<&str> = steps.iter().take(SHOWN).map(String::as_str).collect();
    let word = if steps.len() == 1 { "step" } else { "steps" };
    match steps.len().saturating_sub(SHOWN) {
        0 => format!("{word} {}", shown.join(", ")),
        more => format!("{word} {} and {more} more", shown.join(", ")),
    }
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
        let code = run_script(script.to_str().unwrap(), None, Some(file.to_str().unwrap()), false, &mut Io { out: &mut out, err: &mut err });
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
        assert_eq!(lines(&err, "note: "), [expected]);

        std::fs::write(&script, json!([text_in("ok")]).to_string()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(run_script(script.to_str().unwrap(), None, None, false, &mut Io { out: &mut out, err: &mut err }).unwrap(), 0);
        assert!(lines(&err, "warning: ").is_empty(), "text the font has: {}", String::from_utf8_lossy(&err));

        std::fs::write(&script, json!([text, {"command": "file.close", "params": {"force": true}}]).to_string()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_script(script.to_str().unwrap(), None, None, false, &mut Io { out: &mut out, err: &mut err });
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

    /// A script's steps, or the first thing wrong with them, as `run` without `--check` reads it.
    fn parse_script(text: &str) -> Result<Vec<BatchStep>, String> {
        script_steps(&script_values(text)?).into_iter().collect()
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
    fn a_long_list_of_steps_is_cut_short() {
        let steps: Vec<String> = (0..43).map(|i| i.to_string()).collect();
        assert!(step_list(&steps).ends_with("and 40 more"), "{}", step_list(&steps));
        assert!(!step_list(&steps[..3]).contains("more"));
    }

    /// `run --check` starts no download, which would write on a thread of its own: with downloading
    /// turned on, nothing lands in the icon or font folders, and the steps after them are checked.
    #[test]
    fn a_check_starts_no_download() {
        fn listing(dir: &Path) -> Vec<std::path::PathBuf> {
            let mut all = Vec::new();
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                all.extend(listing(&entry.path()));
                all.push(entry.path());
            }
            all.sort();
            all
        }
        let dir = temp_dir("check-downloads");
        let (icons, fonts) = (dir.join("icons"), dir.join("fonts"));
        figcraft_engine::icons::use_dir(icons.clone());
        figcraft_engine::fonts::download::use_store_dir(fonts.clone());
        figcraft_engine::icons::allow_downloads().unwrap();
        figcraft_engine::fonts::download::allow_downloads().unwrap();
        let before = (listing(&icons), listing(&fonts));
        let family = ["Bungee Shade", "Merriweather", "Lato"].into_iter().find(|f| !figcraft_text::has_family(f)).unwrap_or("Lato");
        let script = dir.join("s.jsonl");
        let steps = [
            json!({"command": "icons.download", "params": {"library": "phosphor"}}),
            json!({"command": "font.download", "params": {"family": family}}),
            json!({"command": "no.such"}),
        ];
        std::fs::write(&script, steps.map(|s| s.to_string()).join("\n")).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_script(script.to_str().unwrap(), None, None, false, true, &mut Io { out: &mut out, err: &mut err }).unwrap();
        let (out, err) = (String::from_utf8_lossy(&out), String::from_utf8_lossy(&err));
        assert_eq!(code, 1, "{err}");
        assert!(out.lines().take(2).all(|l| l.contains(r#""ok":true"#)), "{out}");
        assert!(err.contains("step 2 (no.such)") && err.contains("check: 1 step(s) failed"), "{err}");
        let mut s = Session::new();
        let libraries = s.execute("icons.libraries", &json!({})).unwrap();
        assert!(libraries["libraries"].as_array().unwrap().iter().all(|l| l.get("state").is_none()), "no download started: {libraries}");
        assert_eq!(s.execute("font.downloads", &json!({})).unwrap()["downloads"], json!([]), "no download started");
        assert_eq!((listing(&icons), listing(&fonts)), before, "nothing was written");
        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(run_script(script.to_str().unwrap(), None, Some(out.to_str().unwrap()), false, io!()).unwrap(), 0);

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
