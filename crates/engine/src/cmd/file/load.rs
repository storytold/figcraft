use std::collections::{BTreeMap, BTreeSet};

use super::{DocState, Document, EngineError, LineHeight, NodeId, NodeKind, Result, StyleKind, TextStyle, Value, bad, get, json};

/// The recovery copy at `path` as a document with unsaved changes and no path, and how many of
/// its images weren't loaded (past what is read from one file).
pub(crate) fn recovered(path: &str) -> Result<(DocState, usize)> {
    recovered_from(&read(path)?)
}

/// A recovery copy's bytes as a document with unsaved changes and no path (the browser keeps its
/// copies in the page's storage, not in files), and how many of its images weren't loaded.
pub(crate) fn recovered_from(bytes: &[u8]) -> Result<(DocState, usize)> {
    let loaded = figcraft_format::load_bytes_with_versions(bytes).map_err(|e| EngineError::Other(e.to_string()))?;
    let left_out = loaded.images_past_budget;
    Ok((DocState::new(loaded.doc, None).with_versions(loaded.versions).with_branches(loaded.branches).unsaved(), left_out))
}

/// The largest file opened or imported as a document. A `.figcraft` file keeps its images as
/// they are, so a real one can be far larger than it unpacks to (#1313's took 7.4 GB); twice that
/// opens, while a device, a pipe or an absurd file is refused before it is read (#1114).
pub const MAX_DOCUMENT_FILE: u64 = 16 << 30;

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read(path: &str) -> Result<Vec<u8>> {
    crate::file_access::read_capped(path, MAX_DOCUMENT_FILE)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn read(path: &str) -> Result<Vec<u8>> {
    Err(EngineError::Other(format!("{path}: no file system in the browser")))
}

/// The bytes of file `path`, refused when it's larger than `max`.
pub(crate) fn read_capped(path: &str, max: u64) -> Result<Vec<u8>> {
    crate::file_access::read_capped(path, max)
}

/// Write `bytes` to `path` through a uniquely named, exclusively created staging file and one
/// atomic rename (see [`figcraft_format::write_file_atomic`]): a failed or interrupted write never
/// truncates `path`, and no file or symlink at a staging name is ever written through.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write(path: &str, bytes: &[u8]) -> Result<()> {
    crate::file_access::write(path, bytes)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn write(path: &str, _bytes: &[u8]) -> Result<()> {
    Err(EngineError::Other(format!("{path}: no file system in the browser")))
}

pub(super) fn ext(path: &str) -> String {
    std::path::Path::new(path).extension().and_then(std::ffi::OsStr::to_str).unwrap_or("").to_ascii_lowercase()
}

pub(super) fn file_stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().and_then(std::ffi::OsStr::to_str).unwrap_or("Untitled").to_string()
}

/// The counts the import report shows for a freshly loaded document.
pub(super) fn import_summary(doc: &Document) -> Value {
    json!({"name": doc.name, "pages": doc.pages.len(), "layers": doc.nodes().filter(|n| !n.is_page()).count(), "images": doc.images.len()})
}

/// Load a document from any supported file (REST API file JSON images come from an `images`
/// folder next to the file).
pub fn load(path: &str) -> Result<(Document, Vec<String>)> {
    load_path(path, None).map(|(l, _)| (l.doc, l.issues))
}

pub fn load_bytes(bytes: &[u8], name_hint: &str) -> Result<(Document, Vec<String>)> {
    load_with(bytes, name_hint, None, &figcraft_format::rest::no_images, false).map(|(l, _, _)| (l.doc, l.issues))
}

/// [`load`] with the version history, also telling whether the file was REST API file JSON. A REST
/// import reads its variables from `variables`, else from a variables JSON next to the file.
pub fn load_path(path: &str, variables: Option<&Value>) -> Result<(figcraft_format::Loaded, bool)> {
    load_path_with_budget(path, variables, false).map(|(loaded, rest, _)| (loaded, rest))
}

pub(super) fn load_path_with_budget(path: &str, variables: Option<&Value>, higher: bool) -> Result<(figcraft_format::Loaded, bool, bool)> {
    #[cfg(not(target_arch = "wasm32"))]
    if ext(path) == "figcraft"
        && let Some(mut loaded) = crate::file_access::load_native_file(path, MAX_DOCUMENT_FILE)?
    {
        if loaded.doc.name.is_empty() || loaded.doc.name == "Untitled" {
            loaded.doc.name = file_stem(path);
        }
        let notes = crate::components::break_component_cycles(&mut loaded.doc);
        loaded.issues.extend(notes);
        crate::library::resolve_links(&mut loaded.doc, path);
        return Ok((loaded, false, false));
    }
    let bytes = read(path)?;
    let sibling = if variables.is_none() { sibling_variables(path) } else { None };
    let (mut loaded, rest, retryable) = load_with(&bytes, path, variables.or(sibling.as_ref()), &rest_images(path), higher)?;
    crate::library::resolve_links(&mut loaded.doc, path);
    Ok((loaded, rest, retryable))
}

/// Load from bytes. Returns the document with its notes (repairs of a native file, or import
/// warnings) and version history, and whether it was imported from REST API file JSON or a `.fig`
/// file (such a file is never saved over). `variables`: the local variables JSON for a REST API file JSON.
/// Components containing each other's instances are broken apart, with a note.
pub(super) fn load_with(
    bytes: &[u8],
    name_hint: &str,
    variables: Option<&Value>,
    images: figcraft_format::rest::ImageResolver,
    higher: bool,
) -> Result<(figcraft_format::Loaded, bool, bool)> {
    let (mut loaded, rest, retryable) = load_any(bytes, name_hint, variables, images, higher)?;
    let notes = crate::components::break_component_cycles(&mut loaded.doc);
    loaded.issues.extend(notes);
    Ok((loaded, rest, retryable))
}

fn load_any(
    bytes: &[u8],
    name_hint: &str,
    variables: Option<&Value>,
    images: figcraft_format::rest::ImageResolver,
    higher: bool,
) -> Result<(figcraft_format::Loaded, bool, bool)> {
    match ext(name_hint).as_str() {
        "svg" => {
            let mut doc = Document::new(file_stem(name_hint));
            let page = doc.first_page().ok_or(EngineError::NoDocument)?;
            let notes = figcraft_svg::import_svg_with_notes(&mut doc, bytes, page, 0.0, 0.0, &file_stem(name_hint))
                .map_err(|e| EngineError::Other(e.to_string()))?
                .notes;
            Ok((figcraft_format::Loaded { issues: notes, ..doc.into() }, false, false))
        }
        "penpot" => {
            let (mut doc, mut notes) = figcraft_format::penpot::import(bytes).map_err(|e| EngineError::Other(e.to_string()))?;
            expand_penpot_raw_svgs(&mut doc, &mut notes);
            // Penpot imports stay offline: referenced fonts must be installed locally.
            // The format reader stays platform-agnostic. Font availability is checked here,
            // where FigCraft's system/embedded font registry is accessible. Never replace
            // the original family in the document: it can resolve after installation.
            figcraft_text::scan_system_fonts();
            let families = figcraft_text::family_names();
            let mut font_notes = missing_penpot_font_warnings(&doc, &families);
            font_notes.append(&mut notes); // Show missing-font details first in the UI toast.
            Ok((figcraft_format::Loaded { issues: font_notes, ..doc.into() }, true, false))
        }
        "xd" => {
            let (mut doc, notes) = figcraft_format::xd::import(bytes, &file_stem(name_hint)).map_err(|e| EngineError::Other(e.to_string()))?;
            // Measuring the text needs the installed fonts known first.
            figcraft_text::fontdb::scan_system_fonts();
            match_font_families(&mut doc);
            xd_point_text(&mut doc);
            Ok((figcraft_format::Loaded { issues: notes, ..doc.into() }, true, false))
        }
        e if matches!(e, "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "avif")
            || figcraft_format::raw::is_extension(e) =>
        {
            let mut doc = Document::new(file_stem(name_hint));
            let page = doc.first_page().ok_or(EngineError::NoDocument)?;
            let (hash, w, h) = crate::cmd::create::add_readable_image(&mut doc, bytes.to_vec()).map_err(EngineError::Other)?;
            let id = doc.create(page, NodeKind::Rectangle, &file_stem(name_hint), 0.0, 0.0, f64::from(w), f64::from(h))?;
            doc.get_mut(id)?.fills = vec![figcraft_color::Paint::image(hash, figcraft_color::ImageScaleMode::Fill)];
            Ok((doc.into(), false, false))
        }
        _ => {
            if let Some(r) = load_fig_with_budget(bytes, &file_stem(name_hint), higher) {
                let (loaded, retryable) = r?;
                return Ok((loaded, true, retryable));
            }
            if let Some(r) = load_sketch(bytes, &file_stem(name_hint)) {
                return Ok((r?, true, false));
            }
            if let Some(r) = figcraft_format::rest::try_import_with(bytes, variables, images) {
                let (mut doc, warnings) = r.map_err(|e| EngineError::Other(e.to_string()))?;
                link_instances(&mut doc, false);
                installed_fonts_first();
                optical_size_follows_text_size(&mut doc);
                return Ok((figcraft_format::Loaded { issues: warnings, ..doc.into() }, true, false));
            }
            let mut loaded = figcraft_format::load_bytes_with_versions(bytes).map_err(|e| EngineError::Other(e.to_string()))?;
            // Older files saved an untouched default title even after the user chose a filename.
            if loaded.doc.name.is_empty() || loaded.doc.name == "Untitled" {
                loaded.doc.name = file_stem(name_hint);
            }
            Ok((loaded, false, false))
        }
    }
}

/// Gives `None` when `bytes` are not a `.sketch` file. Then other readers can try.
fn load_sketch(bytes: &[u8], name: &str) -> Option<Result<figcraft_format::Loaded>> {
    if !figcraft_format::sketch::is_sketch(bytes) {
        return None;
    }
    // The import and what follows read the installed fonts: the system's must be known first (the
    // desktop app scans them in the background; this waits for that scan).
    figcraft_text::fontdb::scan_system_fonts();
    let fonts: figcraft_format::sketch::FontLookup = Box::new(figcraft_text::fontdb::postscript_face);
    let r = figcraft_format::sketch::try_import_with_fonts(bytes, name, Some(fonts))?;
    Some(r.map_err(|e| EngineError::Other(e.to_string())).map(|(mut doc, warnings)| {
        match_font_families(&mut doc);
        platform_tracking(&mut doc);
        sketch_line_heights(&mut doc);
        system_text(&mut doc);
        link_instances(&mut doc, false);
        reflow_overridden_text(&mut doc);
        figcraft_format::Loaded { issues: warnings, ..doc.into() }
    }))
}

/// Instances of a stack sized apart from their main are laid out at their size, and texts in
/// instances whose string an override changed are measured again with the auto layout around them
/// re-flowing (Sketch saves layouts measured with the master's string). The rest keeps the layout
/// Sketch saved.
fn reflow_overridden_text(doc: &mut Document) {
    // (An instance inside a main can already say otherwise than its own main, whose layout was saved.)
    let mains = |n| std::iter::successors(Some(n), |n: &&figcraft_doc::Node| n.source.and_then(|s| doc.node(s))).skip(1).take(64);
    let changed: Vec<NodeId> = doc
        .nodes()
        .filter(|n| match &n.kind {
            NodeKind::Text(t) => mains(n).any(|m| matches!(&m.kind, NodeKind::Text(main) if main.characters != t.characters)),
            _ => false,
        })
        .map(|n| n.id)
        .collect();
    // Items shown or hidden, or of another component than their main's: the stacks around them again.
    let swapped: Vec<NodeId> = doc
        .nodes()
        .filter(|n| {
            let component = |n: &figcraft_doc::Node| match &n.kind {
                NodeKind::Instance { component, .. } => Some(*component),
                _ => None,
            };
            mains(n).any(|m| m.visible != n.visible || component(m).is_some_and(|m| Some(m) != component(n)))
        })
        .map(|n| n.id)
        .collect();
    let mut swapped: Vec<(usize, NodeId)> = swapped.into_iter().map(|id| (doc.ancestors(id).len(), id)).collect();
    swapped.sort_by_key(|r| std::cmp::Reverse(r.0));
    let m = crate::measure::TextMeasure;
    // A text as wide as its letters that fills its stack's height: the layout keeps the height.
    let filling: Vec<NodeId> = doc.nodes().filter(|n| fills_height(doc, n)).map(|n| n.id).collect();
    let grows = |doc: &mut Document, id: NodeId, mode| {
        if let Some(NodeKind::Text(t)) = doc.node_mut(id).map(|n| &mut n.kind) {
            t.auto_resize = mode;
        }
    };
    // Stacks at another size than their main's (instances, and those inside that these stretched):
    // laid out at their size, innermost first.
    let mut resized: Vec<(usize, NodeId)> = doc
        .nodes()
        .filter(|n| n.layout.is_some())
        .filter(|n| {
            let component = match &n.kind {
                NodeKind::Instance { component, .. } => doc.node(*component),
                _ => None,
            };
            mains(n).chain(component).any(|m| (m.width - n.width).abs() > 1e-6 || (m.height - n.height).abs() > 1e-6)
        })
        .map(|n| (doc.ancestors(n.id).len(), n.id))
        .collect();
    resized.sort_by_key(|r| std::cmp::Reverse(r.0));
    for id in &filling {
        grows(doc, *id, figcraft_doc::TextAutoResize::None);
    }
    for (_, id) in resized {
        figcraft_layout::layout_frame(doc, id, &m);
    }
    for (_, id) in swapped {
        if other_component(doc, id) {
            layout_inside(doc, id, &m);
        }
        layout_instance(doc, id, &m);
    }
    // The texts a layout took for as large as their letters, and where those are in their boxes.
    let mut shapes = Vec::new();
    for id in changed {
        let fills = filling.contains(&id);
        if fills {
            grows(doc, id, figcraft_doc::TextAutoResize::WidthAndHeight);
        }
        // The instance the text is in keeps the size its file saved for it; one inside another has none.
        let instances = doc.ancestors(id).iter().filter(|i| doc.node(**i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. }))).count();
        if instances > 1
            && let Some((n, b)) = doc.node(id).and_then(|n| Some((n, letters_box(n)?)))
        {
            shapes.push((id, b, figcraft_text::auto_size(n).unwrap_or((n.width, n.height))));
            if let Some(n) = doc.node_mut(id)
                && let NodeKind::Text(t) = &mut n.kind
            {
                t.auto_resize = figcraft_doc::TextAutoResize::None;
                (n.width, n.height) = (b.width(), b.height());
            }
        } else if let Some((w, h)) = doc.node(id).and_then(figcraft_text::auto_size) {
            let shift = doc.node(id).map_or(0.0, |n| aligned_edge_shift(n, w));
            figcraft_layout::set_size(doc, id, w, h);
            if shift.is_finite()
                && shift != 0.0
                && let Some(n) = doc.node_mut(id)
            {
                n.transform *= figcraft_doc::geom::Affine::translate((shift, 0.0));
            }
        }
        if fills {
            grows(doc, id, figcraft_doc::TextAutoResize::None);
        }
        layout_instance(doc, id, &m);
    }
    for id in filling {
        grows(doc, id, figcraft_doc::TextAutoResize::WidthAndHeight);
    }
    for (id, b, (w, h)) in shapes {
        if let Some(n) = doc.node_mut(id)
            && let NodeKind::Text(t) = &mut n.kind
        {
            t.auto_resize = figcraft_doc::TextAutoResize::WidthAndHeight;
            (n.width, n.height) = (w, h);
            n.transform *= figcraft_doc::geom::Affine::translate((-b.x0, -b.y0));
        }
    }
}

/// The box of the letters of `n` in its own, when it is an auto-width text that is all of a combined
/// shape: Sketch fits that shape to its path when the text in it changes.
fn letters_box(n: &figcraft_doc::Node) -> Option<figcraft_doc::geom::Rect> {
    use figcraft_doc::geom::Shape;
    match &n.kind {
        NodeKind::Text(t) if t.outlined == figcraft_doc::TextOutlined::Shape && t.auto_resize == figcraft_doc::TextAutoResize::WidthAndHeight => {
            let mut n = n.clone();
            (n.width, n.height) = figcraft_text::auto_size(&n)?;
            let (l, dy) = figcraft_text::layout_node(&n)?;
            Some(l.to_path().bounding_box() + figcraft_doc::geom::Vec2::new(0.0, dy)).filter(|b| b.is_finite() && b.width() > 0.0 && b.height() > 0.0)
        }
        _ => None,
    }
}

/// Whether `n` is an auto-width text that takes the height of the stack it is in.
fn fills_height(doc: &Document, n: &figcraft_doc::Node) -> bool {
    use figcraft_doc::Sizing;
    let fills = matches!(&n.kind, NodeKind::Text(t) if t.auto_resize == figcraft_doc::TextAutoResize::WidthAndHeight)
        && n.child_layout.sizing_v == Sizing::Fill
        && n.child_layout.sizing_h != Sizing::Fill;
    fills && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some() && p.child_layout.sizing_v != Sizing::Hug)
}

/// Whether `id` is an instance of another component than one it was made from.
fn other_component(doc: &Document, id: NodeId) -> bool {
    let component = |n: &figcraft_doc::Node| match &n.kind {
        NodeKind::Instance { component, .. } => Some(*component),
        _ => None,
    };
    let Some(n) = doc.node(id) else { return false };
    std::iter::successors(Some(n), |n| n.source.and_then(|s| doc.node(s)))
        .skip(1)
        .take(64)
        .any(|m| component(m).is_some_and(|c| Some(c) != component(n)))
}

/// Lay out the stacks in `id`, innermost first. A stack that hugs its items along its flow and has
/// none left to show is a pixel long there.
fn layout_inside(doc: &mut Document, id: NodeId, m: &dyn figcraft_layout::Measure) {
    use figcraft_doc::{LayoutMode, Sizing};
    let mut inside = vec![id];
    let mut at = 0;
    while let Some(n) = inside.get(at).and_then(|id| doc.node(*id)) {
        inside.extend(n.children.iter().copied());
        at += 1;
    }
    for id in inside.into_iter().rev() {
        let Some(n) = doc.node(id) else { continue };
        let Some(mode) = n.layout.as_ref().map(|l| l.mode) else { continue };
        let flows = n.children.iter().filter_map(|c| doc.node(*c)).any(|c| c.visible && !c.child_layout.absolute);
        let (hugs_w, hugs_h) = (n.child_layout.sizing_h == Sizing::Hug, n.child_layout.sizing_v == Sizing::Hug);
        if flows {
            figcraft_layout::layout_frame(doc, id, m);
        } else if let Some(n) = doc.node_mut(id) {
            match mode {
                LayoutMode::Horizontal if hugs_w => n.width = 1.0,
                LayoutMode::Vertical if hugs_h => n.height = 1.0,
                _ => {}
            }
        }
    }
}

/// Lay out the stacks around `id` up to the outermost instance it is in, innermost first. What lies
/// around that one was saved laid out for it.
fn layout_instance(doc: &mut Document, id: NodeId, m: &dyn figcraft_layout::Measure) {
    let chain: Vec<NodeId> = std::iter::once(id).chain(doc.ancestors(id)).collect();
    let inside = |n: &figcraft_doc::Node| n.source.is_some() || matches!(n.kind, NodeKind::Instance { .. });
    let outermost = chain.iter().rposition(|i| doc.node(*i).is_some_and(inside));
    for id in chain.into_iter().take(outermost.map_or(0, |i| i + 1)) {
        if doc.node(id).is_some_and(|n| n.layout.is_some()) {
            figcraft_layout::layout_frame(doc, id, m);
        }
    }
}

/// How far auto-width text `n` moves right when it takes width `w`, growing from its aligned edge
/// as Sketch and XD grow it: a centred one stays centred, a right-aligned one keeps its right edge.
fn aligned_edge_shift(n: &figcraft_doc::Node, w: f64) -> f64 {
    match &n.kind {
        NodeKind::Text(t) if t.auto_resize == figcraft_doc::TextAutoResize::WidthAndHeight => match t.align_h {
            figcraft_doc::TextAlignH::Center => (n.width - w) / 2.0,
            figcraft_doc::TextAlignH::Right => n.width - w,
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// XD anchors point text at its first baseline and aligned edge, and the import guessed the
/// width and ascent: each auto-width text takes its measured size, growing from its aligned edge,
/// and moves so its first baseline sits where XD put it.
fn xd_point_text(doc: &mut Document) {
    let ids: Vec<NodeId> = doc
        .nodes()
        .filter(|n| matches!(&n.kind, NodeKind::Text(t) if t.auto_resize == figcraft_doc::TextAutoResize::WidthAndHeight))
        .map(|n| n.id)
        .collect();
    for id in ids {
        let Some(n) = doc.node(id) else { continue };
        let (Some((w, h)), NodeKind::Text(t)) = (figcraft_text::auto_size(n), &n.kind) else { continue };
        let baseline = figcraft_text::layout_cached(t, None, None).lines.first().map(|l| l.baseline);
        let down = baseline.map_or(0.0, |b| figcraft_format::xd::POINT_ASCENT * t.style.font_size - b);
        let shift = aligned_edge_shift(n, w);
        figcraft_layout::set_size(doc, id, w, h);
        if let Some(n) = doc.node_mut(id)
            && shift.is_finite()
            && down.is_finite()
        {
            n.transform *= figcraft_doc::geom::Affine::translate((shift, down));
        }
        // The groups around it were fitted to the guess.
        doc.fit_ancestors(id);
    }
}

/// Font families a `.sketch` import guessed from PostScript names ("Ping Fang SC" from
/// "PingFangSC-Semibold") take the installed family's name when they differ only in spaces and
/// case.
fn match_font_families(doc: &mut Document) {
    let installed = figcraft_text::fontdb::family_names();
    let mut cache: std::collections::BTreeMap<String, Option<String>> = std::collections::BTreeMap::new();
    let mut fix = |style: &mut figcraft_doc::TextStyle| {
        let found = cache.entry(style.font_family.clone()).or_insert_with(|| installed_family(&style.font_family, &installed));
        if let Some(f) = found {
            style.font_family = f.clone();
        }
    };
    let ids: Vec<NodeId> = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Text(_))).map(|n| n.id).collect();
    for id in ids {
        if let Some(NodeKind::Text(td)) = doc.node_mut(id).map(|n| &mut n.kind) {
            fix(&mut td.style);
            for r in &mut td.runs {
                fix(&mut r.style);
            }
        }
    }
    // Shared text styles too, so they stay like the layers linked to them.
    for st in &mut doc.styles {
        if let StyleKind::Text { style, .. } = &mut st.kind {
            fix(style);
        }
    }
}

/// Sketch draws text with the tracking a font's `trak` table gives at its size (Apple's text engine
/// adds it; FigCraft's, like Figma's, doesn't): the imported text keeps it as letter spacing, so
/// lines measure and break as they did there. A named style's optical size follows the text size
/// there too ([`optical_size_follows_text_size`]).
fn platform_tracking(doc: &mut Document) {
    let mut face = face_cache();
    each_text_style(doc, &mut |style| {
        let Some(f) = face(style) else { return };
        let t = f.tracking(style.font_size);
        if t != 0.0 && t.is_finite() {
            let px = style.letter_spacing.resolve(style.font_size);
            style.letter_spacing = figcraft_doc::LetterSpacing::Pixels(px + t);
        }
    });
    optical_size_follows_text_size(doc);
}

/// Figma and Sketch set a variable font's optical size to the text size (within the axis), also
/// for a named style; FigCraft keeps the named instance's (so existing documents render as
/// before). The imported text carries its size as an `opsz` value instead, unless it sets one.
/// Seen in the glyph advances `.fig` files save with their text: SF Pro Regular at 12–17 px is the
/// 17 cut, at 18, 20, 22 and 24 px that size's, at 30 px the 28 cut (the axis's top).
fn optical_size_follows_text_size(doc: &mut Document) {
    let mut face = face_cache();
    each_text_style(doc, &mut |style| {
        let Some(f) = face(style) else { return };
        if f.axis("opsz").is_some() && f.instance(&style.font_style).is_some() && style.font_size.is_finite() {
            style.variations.entry("opsz".into()).or_insert(style.font_size);
        }
    });
}

/// Sketch measures lines as the system's own text layout does ([`TextData::system_text`]).
///
/// [`TextData::system_text`]: figcraft_doc::TextData::system_text
fn system_text(doc: &mut Document) {
    let ids: Vec<NodeId> = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Text(_))).map(|n| n.id).collect();
    for id in ids {
        if let Some(NodeKind::Text(t)) = doc.node_mut(id).map(|n| &mut n.kind) {
            t.system_text = true;
        }
    }
}

/// A lookup of the installed face for a text style, cached per family and style.
fn face_cache() -> impl FnMut(&figcraft_doc::TextStyle) -> Option<std::sync::Arc<figcraft_text::fontdb::Face>> {
    let mut cache: std::collections::BTreeMap<(String, String), Option<std::sync::Arc<figcraft_text::fontdb::Face>>> =
        std::collections::BTreeMap::new();
    move |style: &figcraft_doc::TextStyle| {
        cache
            .entry((style.font_family.clone(), style.font_style.clone()))
            .or_insert_with(|| {
                figcraft_text::fontdb::has_family(&style.font_family)
                    .then(|| figcraft_text::fontdb::find_face(&style.font_family, &style.font_style))
                    .flatten()
            })
            .clone()
    }
}

/// Calls `f` on every text style of the document: each text layer's, its runs' and the shared
/// text styles'.
fn each_text_style(doc: &mut Document, f: &mut dyn FnMut(&mut figcraft_doc::TextStyle)) {
    let ids: Vec<NodeId> = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Text(_))).map(|n| n.id).collect();
    for id in ids {
        if let Some(NodeKind::Text(td)) = doc.node_mut(id).map(|n| &mut n.kind) {
            f(&mut td.style);
            for r in &mut td.runs {
                f(&mut r.style);
            }
        }
    }
    for st in &mut doc.styles {
        if let StyleKind::Text { style, .. } = &mut st.kind {
            f(style);
        }
    }
}

/// Families Sketch (Apple's text system) gives a fifth more than their ascent and descent as their
/// natural line: classic Mac fonts, found on `sketchtool` renders. Other fonts show none of this.
const TALL_LINE_FAMILIES: [&str; 11] =
    ["Academy Engraved LET", "Courier", "Helvetica", "Hoefler Text", "Palatino", "Sathu", "Silom", "Skia", "Times", "Webdings", "Zapf Dingbats"];

/// The height in px of Sketch's natural line for a font of `ascent` and `descent` in `upem` units
/// at `size` px. Sketch rounds the ascent and descent to whole pixels each and leaves the font's
/// line gap out (a fifth more for [`TALL_LINE_FAMILIES`]). 0 without metrics.
pub(crate) fn sketch_line(ascent: f64, descent: f64, upem: f64, family: &str, size: f64) -> f64 {
    let k = size / upem;
    let (a, d) = (ascent * k, descent * k);
    if !(a.is_finite() && d.is_finite()) || a + d <= 0.0 {
        return 0.0;
    }
    let natural = a.round() + d.round();
    if TALL_LINE_FAMILIES.iter().any(|f| f.eq_ignore_ascii_case(family)) { (natural * 1.2).round() } else { natural }
}

/// Text without a fixed line height takes the line Sketch drew it with (FigCraft's natural line,
/// like Figma's, counts the font's line gap and centres the font in it; Sketch's doesn't), as a
/// share of its size so it still follows the size; [`system_text`] then has Sketch's baseline.
/// Shared text styles take the line too.
fn sketch_line_heights(doc: &mut Document) {
    // Per family and style: the face's ascent, descent and units per em.
    type Metrics = Option<(f64, f64, f64)>;
    let mut cache: std::collections::BTreeMap<(String, String), Metrics> = std::collections::BTreeMap::new();
    let mut set = |style: &mut TextStyle| {
        if style.line_height != LineHeight::Auto || !style.font_size.is_finite() || style.font_size <= 0.0 {
            return;
        }
        let m = *cache.entry((style.font_family.clone(), style.font_style.clone())).or_insert_with(|| {
            figcraft_text::fontdb::has_family(&style.font_family)
                .then(|| figcraft_text::fontdb::find_face(&style.font_family, &style.font_style))
                .flatten()
                .map(|f| (f.ascent, f.descent, f.upem))
        });
        let line = m.map_or(0.0, |(a, d, upem)| sketch_line(a, d, upem, &style.font_family, style.font_size));
        if line > 0.0 {
            style.line_height = LineHeight::Percent(line / style.font_size * 100.0);
        }
    };
    let ids: Vec<NodeId> = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Text(_))).map(|n| n.id).collect();
    for id in ids {
        if let Some(NodeKind::Text(td)) = doc.node_mut(id).map(|n| &mut n.kind) {
            set(&mut td.style);
            td.runs.iter_mut().for_each(|r| set(&mut r.style));
        }
    }
    for st in &mut doc.styles {
        if let StyleKind::Text { style, .. } = &mut st.kind {
            set(style);
        }
    }
}

/// The installed family `family` means when it isn't installed under that exact name: the one
/// whose name is the same without spaces, ignoring case.
pub(crate) fn installed_family(family: &str, installed: &[String]) -> Option<String> {
    let key = |s: &str| s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
    if installed.iter().any(|f| f.eq_ignore_ascii_case(family)) {
        return None;
    }
    let want = key(family);
    installed.iter().find(|f| key(f) == want).cloned()
}

/// An imported file names its fonts by family: the installed ones must be known before its text is
/// laid out, or it is measured (and reported missing) in a fallback font while the desktop's
/// background scan is still running (#1292).
fn installed_fonts_first() {
    figcraft_text::scan_system_fonts();
}

/// Gives `None` when `bytes` are not a `.fig` file. Then other readers can try.
#[cfg(test)]
pub(crate) fn load_fig(bytes: &[u8], name: &str) -> Option<Result<figcraft_format::Loaded>> {
    load_fig_with_budget(bytes, name, false).map(|r| r.map(|(loaded, _)| loaded))
}

/// A `.fig` read (`None` when `bytes` are not one) for layers pasted from the clipboard, whose mains keep their Figma identity so
/// instances pasted later can link to them.
pub(crate) fn load_fig_pasted(
    bytes: &[u8],
    name: &str,
    image: &dyn Fn(&str) -> Option<Vec<u8>>,
    renditions: &figcraft_format::rest::SourceRenditions,
) -> Option<Result<figcraft_format::Loaded>> {
    let r = figcraft_format::fig::try_import_pasted_with_renditions(bytes, name, image, renditions)?;
    Some(r.map_err(|e| EngineError::Other(e.to_string())).map(|(mut doc, warnings)| {
        link_instances(&mut doc, true);
        installed_fonts_first();
        optical_size_follows_text_size(&mut doc);
        figcraft_format::Loaded { issues: warnings, ..doc.into() }
    }))
}

fn load_fig_with_budget(bytes: &[u8], name: &str, higher: bool) -> Option<Result<(figcraft_format::Loaded, bool)>> {
    if !figcraft_format::fig::is_fig(bytes) {
        return None;
    }
    let r = figcraft_format::fig::import_with_budget(bytes, name, higher);
    Some(r.map_err(|e| if e.retryable { EngineError::FigImportBudget(e.error.to_string()) } else { EngineError::Other(e.error.to_string()) }).map(
        |mut imported| {
            link_instances(&mut imported.doc, true);
            crate::board::settle_imported(&mut imported.doc);
            installed_fonts_first();
            optical_size_follows_text_size(&mut imported.doc);
            (figcraft_format::Loaded { issues: imported.warnings, ..imported.doc.into() }, imported.retryable)
        },
    ))
}

/// The most layers all of a Penpot file's raw SVG placeholders may expand to together.
const MAX_PENPOT_SVG_LAYERS: usize = 100_000;

/// Turn Penpot raw SVG placeholders into editable FigCraft SVG content, using the
/// normal SVG importer. The parser (figcraft-format) only stores bounded XML so it
/// does not need to depend on the SVG crate; the engine does this second pass.
/// Any failure leaves the original placeholder and XML data intact for later use.
fn expand_penpot_raw_svgs(doc: &mut Document, notes: &mut Vec<String>) {
    expand_penpot_raw_svgs_within(doc, notes, MAX_PENPOT_SVG_LAYERS);
}

/// [`expand_penpot_raw_svgs`] with at most `room` layers made in all.
fn expand_penpot_raw_svgs_within(doc: &mut Document, notes: &mut Vec<String>, mut room: usize) {
    let layers = doc
        .nodes()
        .filter_map(|node| {
            let xml = node.plugin_data.get("penpot.svgRawXml")?;
            (node.plugin_data.get("penpot.svgRawStatus").map(String::as_str) == Some("pending"))
                .then(|| (node.id, node.name.clone(), node.width, node.height, xml.clone(), node.children.is_empty()))
        })
        .collect::<Vec<_>>();
    let mut ok_count = 0usize;
    // The SVG importer caps its own layers per file; `room` is the cap over all of a file's placeholders.
    for (id, name, width, height, xml, empty) in layers {
        if room == 0 {
            if let Some(n) = doc.node_mut(id) {
                n.plugin_data.insert("penpot.svgRawStatus".into(), "not-expanded".into());
            }
            if notes.len() < 100 {
                notes.push(format!("Penpot SVG '{name}': not converted, the file's SVG layers are over the limit; the original markup is preserved"));
            }
            continue;
        }
        if !empty {
            notes.push(format!("Penpot SVG '{name}': has separate child layers; the original tree was preserved to prevent duplicate rendering"));
            continue;
        }
        let before = doc.node_count();
        let imported = figcraft_svg::import_svg_with_notes(doc, xml.as_bytes(), id, 0.0, 0.0, &name);
        match imported {
            Ok(imported) => {
                // An SVG can be syntactically valid yet contain no supported drawable
                // elements. Do not claim success or leave an empty extra frame.
                if doc.node(imported.frame).is_none_or(|n| n.children.is_empty()) {
                    let _ = doc.remove(imported.frame);
                    if let Some(n) = doc.node_mut(id) {
                        n.plugin_data.insert("penpot.svgRawStatus".into(), "not-expanded".into());
                    }
                    if notes.len() < 100 {
                        notes.push(format!("Penpot SVG '{name}' has no supported drawable elements; the original markup is preserved"));
                    }
                    continue;
                }
                // Charged once the empty ones are gone; one that doesn't fit is taken out again.
                let added = doc.node_count().saturating_sub(before);
                if added > room {
                    let _ = doc.remove(imported.frame);
                    if let Some(n) = doc.node_mut(id) {
                        n.plugin_data.insert("penpot.svgRawStatus".into(), "not-expanded".into());
                    }
                    if notes.len() < 100 {
                        notes.push(format!(
                            "Penpot SVG '{name}': not converted, the file's SVG layers are over the limit; the original markup is preserved"
                        ));
                    }
                    continue;
                }
                room -= added;
                let size = doc.node(imported.frame).map(|n| (n.width, n.height));
                if let Some((svg_w, svg_h)) = size
                    && svg_w.is_finite()
                    && svg_h.is_finite()
                    && svg_w > 0.0
                    && svg_h > 0.0
                {
                    let sx = (width / svg_w).clamp(0.0001, 10_000.0);
                    let sy = (height / svg_h).clamp(0.0001, 10_000.0);
                    if let Some(n) = doc.node_mut(imported.frame) {
                        n.transform = figcraft_geom::Affine::scale_non_uniform(sx, sy);
                    }
                }
                if let Some(n) = doc.node_mut(id) {
                    n.plugin_data.insert("penpot.svgRawStatus".into(), "expanded".into());
                }
                for issue in imported.notes {
                    if notes.len() < 100 {
                        notes.push(format!("Penpot SVG '{name}': {issue}"));
                    }
                }
                ok_count += 1;
            }
            Err(err) => {
                if let Some(n) = doc.node_mut(id) {
                    n.plugin_data.insert("penpot.svgRawStatus".into(), "not-expanded".into());
                }
                if notes.len() < 100 {
                    notes.push(format!("Penpot SVG '{name}' could not be imported: {err}; its original markup is preserved"));
                }
            }
        }
    }
    if ok_count > 0 && notes.len() < 100 {
        notes.push(format!("Penpot: {ok_count} raw SVG layer(s) converted to editable SVG content"));
    }
}

/// Whether some of the first `len` characters are in none of `runs`. Where runs start and stop
/// covering is summed once, so runs overlapping any number of times cost no more than their count.
fn has_uncovered(len: usize, runs: &[figcraft_doc::StyleRun]) -> bool {
    let mut change = vec![0i64; len + 1];
    for run in runs {
        let (start, end) = (run.start.min(len), run.end.min(len));
        if start < end {
            if let Some(c) = change.get_mut(start) {
                *c += 1;
            }
            if let Some(c) = change.get_mut(end) {
                *c -= 1;
            }
        }
    }
    let mut open = 0i64;
    change.iter().take(len).any(|c| {
        open += c;
        open <= 0
    })
}

/// Non-destructive font diagnostic for the action palette, CLI and control API.
/// Includes styled runs, not just the default typeface of each text layer.
pub(super) fn font_report(doc: &Document) -> Value {
    figcraft_text::scan_system_fonts();
    font_report_with_families(doc, &figcraft_text::family_names())
}

fn font_report_with_families(doc: &Document, installed: &[String]) -> Value {
    let known: BTreeSet<String> = installed.iter().map(|s| s.trim().to_lowercase()).collect();
    let mut families: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for node in doc.nodes() {
        let NodeKind::Text(text) = &node.kind else { continue };
        if text.characters.is_empty() {
            continue;
        }
        let len = text.characters.chars().count().min(100_000);
        let mut used = BTreeSet::new();
        for run in &text.runs {
            if run.start.min(len) < run.end.min(len) && !run.style.font_family.trim().is_empty() {
                used.insert(run.style.font_family.clone());
            }
        }
        let uncovered = has_uncovered(len, &text.runs);
        if uncovered {
            used.insert(text.style.font_family.clone());
        }
        for family in used {
            let family = family.trim();
            if family.is_empty() {
                continue;
            }
            if families.len() >= 256 && !families.contains_key(family) {
                continue;
            }
            let layer_name = node.name.chars().filter(|c| !c.is_control()).take(120).collect::<String>();
            let layers = families.entry(family.chars().filter(|c| !c.is_control()).take(160).collect()).or_default();
            if layers.len() < 25 {
                layers.insert(layer_name);
            }
        }
    }
    // Explain WHERE a Penpot family comes from. `custom-*` references are
    // stored in Penpot's font service, not necessarily in its design archive.
    // Keep the id for diagnostics; never treat it as a download URL.
    let mut external: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for node in doc.nodes() {
        for key in ["penpot.googleFontRefs", "penpot.customFontRefs", "penpot.customLibraryFontRefs"] {
            let Some(raw) = node.plugin_data.get(key) else {
                continue;
            };
            let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
                continue;
            };
            for item in items.iter().take(128) {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(family) = item.get("family").and_then(Value::as_str) else {
                    continue;
                };
                if id.len() > 128 || family.len() > 128 || external.len() >= 256 {
                    continue;
                }
                let key = (id.to_owned(), family.to_owned());
                external.entry(key).or_default().insert(node.name.chars().take(80).collect());
            }
        }
    }
    let external_fonts: Vec<Value> = external
        .into_iter()
        .map(|((id, family), layers)| {
            json!({
                "source": if id.starts_with("custom-") { "penpot-custom" } else { "google-fonts" },
                "referenceKind": if id.starts_with("custom-") { "custom-original-unverified" } else { "google-fonts-reference" },
                "originNote": if id.starts_with("custom-") {
                    "Penpot-managed font: a matching installed/downloaded family is not proof of the original font file"
                } else {
                    "Google Fonts provider reference; availability is reported separately"
                },
                "id": id, "family": family, "layers": layers.into_iter().collect::<Vec<_>>()
            })
        })
        .collect();
    let entries = families
        .into_iter()
        .map(|(family, layers)| {
            let lower = family.to_lowercase();
            let generic = matches!(lower.as_str(), "sans-serif" | "serif" | "monospace" | "system-ui");
            // No registered families can mean an uninitialised/no-font runtime; it is
            // not evidence that all names are absent from the user's computer.
            let available = if generic {
                Some(true)
            } else if known.is_empty() {
                None
            } else {
                // Also under the other name its fonts give the family ("Economia Medium").
                Some(known.contains(&lower) || figcraft_text::has_family(&family))
            };
            json!({"family":family,"available":available,"layers":layers.into_iter().collect::<Vec<_>>()})
        })
        .collect::<Vec<_>>();
    let missing = entries.iter().filter(|v| v.get("available") == Some(&Value::Bool(false))).count();
    let fallbacks = crate::fonts::fallback_chars(doc);
    let fallback_chars: Vec<Value> = fallbacks.found.iter().map(crate::fonts::Fallback::to_json).collect();
    json!({"total": entries.len(), "missing": missing, "embeddedFontFiles": 0,
        "fontLicenseNotices": 0, "fonts": entries, "fallbackChars": fallback_chars, "fallbackCharsComplete": fallbacks.complete,
        "externalPenpotFontRefs": external_fonts})
}

/// Describe fonts unavailable on this machine, while keeping their original family names
/// editable in the document. The detected families are provided separately for testability
/// and to avoid a dependency from the format parser to the font renderer.
fn missing_penpot_font_warnings(doc: &Document, families: &[String]) -> Vec<String> {
    // An uninitialised font registry cannot prove a family is unavailable.
    if families.is_empty() {
        return Vec::new();
    }
    let available: BTreeSet<String> = families.iter().map(|s| s.trim().to_lowercase()).collect();
    let mut missing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for node in doc.nodes() {
        let NodeKind::Text(text) = &node.kind else { continue };
        let text_len = text.characters.chars().count();
        if text_len == 0 {
            continue;
        }
        let len = text_len.min(100_000);
        let mut used = BTreeSet::new();
        for run in &text.runs {
            if run.start.min(len) < run.end.min(len) {
                used.insert(run.style.font_family.clone());
            }
        }
        if has_uncovered(len, &text.runs) {
            used.insert(text.style.font_family.clone());
        }
        for family in used {
            let family = family.trim();
            let lower = family.to_lowercase();
            if family.is_empty() || matches!(lower.as_str(), "sans-serif" | "serif" | "monospace" | "system-ui") || available.contains(&lower) {
                continue;
            }
            let display_family: String = family.chars().filter(|c| !c.is_control()).take(160).collect();
            let display_layer: String = node.name.chars().filter(|c| !c.is_control()).take(80).collect();
            missing.entry(display_family).or_default().insert(display_layer);
        }
    }
    // A single warning remains readable even for documents with hundreds of
    // type layers and does not push out more urgent Penpot import diagnostics.
    if missing.is_empty() {
        return Vec::new();
    }
    let count = missing.len();
    let names = missing
        .into_iter()
        .take(8)
        .map(|(family, layers)| format!("'{family}' (e.g. '{}')", layers.iter().next().map(String::as_str).unwrap_or("text")))
        .collect::<Vec<_>>()
        .join(", ");
    let extra = if count > 8 { format!(" and {} more", count - 8) } else { String::new() };
    vec![format!(
        "Penpot: {count} font family/families are not installed or embedded: {names}{extra}. FigCraft uses fallback fonts for display, but preserves the original family names; install the licensed fonts and reopen the file to restore text metrics."
    )]
}

/// Link imported instances to their mains (layer sources, overrides found by comparing values),
/// innermost first so outer instances settle last. `fig`: the document is a `.fig` file's, whose
/// instance layers carry their mains' property bindings unless the file removed them (see
/// [`keep_unbound_edits`]).
fn link_instances(doc: &mut Document, fig: bool) {
    crate::cmd::styles::unfold_imported_bound_alpha(doc);
    crate::style_vars::after_load(doc);
    crate::cmd::styles::apply_paint_bindings_on_load(doc);
    let mut insts: Vec<(usize, NodeId)> =
        doc.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. })).map(|n| (doc.ancestors(n.id).len(), n.id)).collect();
    insts.sort_by_key(|a| std::cmp::Reverse(a.0));
    // Rebasing leaves the mains alone, so each main's layer paths are worked out once.
    let mut mains = crate::components::MainPaths::new();
    for &(_, i) in &insts {
        crate::components::rebase_instance_with(doc, i, &mut mains);
    }
    if fig {
        keep_unbound_edits(doc, insts.iter().map(|(_, i)| *i));
    }
    crate::cmd::styles::apply_prop_bindings_on_load(doc);
}

/// A `.fig` instance's layer the file doesn't bind to the property its main layer's text or
/// visibility follows shows a value of its own (an edit kept over the property's, #2045): that
/// field is an override, so the property doesn't replace it when the instance is rebuilt. Only a
/// `.fig` file says so by leaving the binding out: its instance layers inherit their mains'
/// bindings unless an override removes them, while other formats may simply not list them.
fn keep_unbound_edits(doc: &mut Document, insts: impl Iterator<Item = NodeId>) {
    let layers: BTreeSet<NodeId> = insts.flat_map(|i| doc.subtree(i).into_iter().skip(1)).collect();
    for id in layers {
        let Some(n) = doc.node(id) else { continue };
        let Some(m) = n.source.and_then(|s| doc.node(s)) else { continue };
        let unbound: Vec<String> =
            m.prop_refs.keys().filter(|f| matches!(f.as_str(), "characters" | "visible") && !n.prop_refs.contains_key(*f)).cloned().collect();
        if let Some(n) = doc.node_mut(id).filter(|_| !unbound.is_empty()) {
            n.overrides.extend(unbound);
        }
    }
}

/// Largest image file read for a REST API file JSON import.
#[cfg(not(target_arch = "wasm32"))]
const MAX_IMAGE_FILE: u64 = figcraft_doc::ImageData::MAX_BYTES;

/// Image bytes for a REST API file JSON's `imageRef`: `images/<imageRef>[.png|.jpg|…]` next to
/// the file.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn rest_images(path: &str) -> impl Fn(&str) -> Option<Vec<u8>> {
    let dir = std::path::Path::new(path).parent().map(|d| d.join("images"));
    move |r: &str| {
        // Image refs are content hashes; anything else never becomes a path.
        if r.is_empty() || r.len() > 128 || !r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return None;
        }
        let dir = dir.as_ref()?;
        ["", ".png", ".jpg", ".jpeg", ".gif", ".webp"]
            .iter()
            .find_map(|e| crate::file_access::read_capped(dir.join(format!("{r}{e}")), MAX_IMAGE_FILE).ok())
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn rest_images(_path: &str) -> impl Fn(&str) -> Option<Vec<u8>> {
    figcraft_format::rest::no_images
}

/// Largest variables JSON read from disk.
#[cfg(not(target_arch = "wasm32"))]
const MAX_VARIABLES_FILE: u64 = 256 * 1024 * 1024;

/// A local variables JSON next to a REST API file JSON: `<name>.variables.json`, else
/// `variables.json`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn sibling_variables(path: &str) -> Option<Value> {
    if ext(path) != "json" {
        return None;
    }
    let file = std::path::Path::new(path);
    let dir = file.parent()?;
    [format!("{}.variables.json", file_stem(path)), "variables.json".to_string()].iter().map(|n| dir.join(n)).filter(|c| c != file).find_map(|c| {
        let v: Value = serde_json::from_slice(&crate::file_access::read_capped(c, MAX_VARIABLES_FILE).ok()?).ok()?;
        figcraft_format::rest::is_variables_json(&v).then_some(v)
    })
}

#[cfg(target_arch = "wasm32")]
pub(super) fn sibling_variables(_path: &str) -> Option<Value> {
    None
}

/// The local variables JSON a command passes as `variables`: an object, JSON text or a file path;
/// with `tokens`, DTCG design tokens too (`variable.import`).
pub(crate) fn variables_param(cmd: &str, p: &Value, tokens: bool) -> Result<Option<Value>> {
    let parse = |text: &[u8]| serde_json::from_slice::<Value>(text).map_err(|e| bad(cmd, format!("variables: {e}")));
    let v = match get(p, "variables") {
        None | Some(Value::Null) => return Ok(None),
        Some(v @ Value::Object(_)) => v.clone(),
        Some(Value::String(s)) if s.trim_start().starts_with('{') => parse(s.as_bytes())?,
        // Capped like the sibling file; the browser has no file system, which `read` says.
        #[cfg(not(target_arch = "wasm32"))]
        Some(Value::String(path)) => parse(&read_capped(path, MAX_VARIABLES_FILE)?)?,
        #[cfg(target_arch = "wasm32")]
        Some(Value::String(path)) => parse(&read(path)?)?,
        Some(_) => return Err(bad(cmd, "variables: the local variables JSON (an object, JSON text or a path)")),
    };
    if !(figcraft_format::rest::is_variables_json(&v) || (tokens && figcraft_format::dtcg::is_tokens(&v))) {
        let or = if tokens { ", or design tokens with a `$value`" } else { "" };
        return Err(bad(cmd, format!("variables: expected the local variables JSON (`meta.variableCollections` and `meta.variables`){or}")));
    }
    Ok(Some(v))
}

#[cfg(test)]
mod penpot_font_warning_tests {
    use super::*;
    use figcraft_doc::{StyleRun, TextData};

    #[test]
    fn font_report_explains_custom_and_google_provenance() {
        let mut doc = Document::new("External font refs");
        let page = doc.first_page().unwrap();
        let text = TextData::new("Playball");
        let id = doc.create(page, NodeKind::Text(text.into()), "Custom caption", 0., 0., 120., 30.).unwrap();
        doc.node_mut(id).unwrap().plugin_data.insert(
            "penpot.customFontRefs".into(),
            r#"[{"id":"custom-123abc","family":"Playball","variants":[{"weight":400,"italic":false}]}]"#.into(),
        );
        let report = font_report_with_families(&doc, &[]);
        assert_eq!(report["externalPenpotFontRefs"][0]["source"], "penpot-custom");
        assert_eq!(report["externalPenpotFontRefs"][0]["family"], "Playball");
        assert_eq!(report["externalPenpotFontRefs"][0]["referenceKind"], "custom-original-unverified");
        assert!(report["externalPenpotFontRefs"][0]["originNote"].as_str().unwrap().contains("not proof"));
    }

    #[test]
    fn reports_only_missing_families_without_modifying_original_text() {
        let mut doc = Document::new("Penpot fonts");
        let page = doc.first_page().unwrap();
        let mut text = TextData::new("hello world");
        text.style.font_family = "Rare Licensed Family".into();
        doc.create(page, NodeKind::Text(text.into()), "Headline", 0.0, 0.0, 200.0, 30.0).unwrap();
        let warnings = missing_penpot_font_warnings(&doc, &["Inter".into(), "Source Sans Pro".into()]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("Rare Licensed Family"));
        assert!(warnings[0].contains("Headline"));
        assert_eq!(
            doc.nodes().find(|n| n.name == "Headline").and_then(|n| match &n.kind {
                NodeKind::Text(t) => Some(t.style.font_family.as_str()),
                _ => None,
            }),
            Some("Rare Licensed Family")
        );
        assert!(missing_penpot_font_warnings(&doc, &["RARE LICENSED FAMILY".into()]).is_empty());
        assert!(missing_penpot_font_warnings(&doc, &[]).is_empty());
    }

    #[test]
    fn completely_styled_text_does_not_report_an_unused_base_font() {
        let mut doc = Document::new("Run fonts");
        let page = doc.first_page().unwrap();
        let mut t = TextData::new("AB");
        t.style.font_family = "Unused Base".into();
        let mut run = t.style.clone();
        run.font_family = "Available Font".into();
        t.runs.push(StyleRun { start: 0, end: 2, style: run });
        doc.create(page, NodeKind::Text(t.into()), "Full run", 0.0, 0.0, 100.0, 30.0).unwrap();
        assert!(missing_penpot_font_warnings(&doc, &["Available Font".into()]).is_empty());
    }
}

#[cfg(test)]
mod penpot_svg_v10_tests {
    use super::*;
    use figcraft_doc::TextData;

    #[test]
    fn placeholders_share_one_layer_allowance() {
        let mut doc = Document::new("Two SVGs");
        let page = doc.first_page().unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5" fill="red"/><rect x="5" width="5" height="5" fill="blue"/></svg>"#;
        let ids: Vec<NodeId> = (0..2)
            .map(|i| {
                let id = doc.create(page, NodeKind::Frame, &format!("S{i}"), 0.0, 0.0, 10.0, 10.0).unwrap();
                let layer = doc.node_mut(id).unwrap();
                layer.plugin_data.insert("penpot.svgRawXml".into(), svg.into());
                layer.plugin_data.insert("penpot.svgRawStatus".into(), "pending".into());
                id
            })
            .collect();
        let mut warnings = Vec::new();
        let nodes = doc.node_count();
        expand_penpot_raw_svgs_within(&mut doc, &mut warnings, 4);
        assert!(doc.node_count() - nodes <= 4, "never more layers than the allowance");
        let status = |i: usize| doc.node(ids[i]).unwrap().plugin_data.get("penpot.svgRawStatus").cloned();
        assert_eq!(status(0).as_deref(), Some("expanded"), "the first uses the allowance");
        assert_eq!(status(1).as_deref(), Some("not-expanded"));
        assert!(doc.node(ids[1]).unwrap().children.is_empty());
        assert!(warnings.iter().any(|w| w.contains("over the limit")), "{warnings:?}");
    }

    #[test]
    fn many_overlapping_style_runs_are_summed_once() {
        use figcraft_doc::StyleRun;
        let mut doc = Document::new("Runs");
        let page = doc.first_page().unwrap();
        let mut t = TextData::new("x".repeat(100_000));
        t.style.font_family = "Unused Base".into();
        let mut run = t.style.clone();
        run.font_family = "Run Font".into();
        t.runs = (0..50_000).map(|_| StyleRun { start: 0, end: 100_000, style: run.clone() }).collect();
        doc.create(page, NodeKind::Text(t.into()), "Long", 0.0, 0.0, 100.0, 30.0).unwrap();
        let report = font_report_with_families(&doc, &[]);
        assert_eq!(report["fonts"].as_array().map(Vec::len), Some(1), "{report}");
        assert_eq!(report["fonts"][0]["family"], "Run Font");
    }

    #[test]
    fn expands_inline_svg_into_editable_shapes_without_discarding_source() {
        let mut doc = Document::new("SVG fixture");
        let page = doc.first_page().unwrap();
        let id = doc.create(page, NodeKind::Frame, "SVG ornament", 10.0, 20.0, 100.0, 50.0).unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect x="10" y="10" width="20" height="20" fill="red"/></svg>"#;
        let layer = doc.node_mut(id).unwrap();
        layer.plugin_data.insert("penpot.svgRawXml".into(), svg.into());
        layer.plugin_data.insert("penpot.svgRawStatus".into(), "pending".into());
        let mut warnings = Vec::new();
        expand_penpot_raw_svgs(&mut doc, &mut warnings);
        let layer = doc.node(id).unwrap();
        assert_eq!(layer.plugin_data.get("penpot.svgRawStatus").map(String::as_str), Some("expanded"));
        assert!(!layer.children.is_empty());
        assert!(doc.nodes().any(|node| matches!(&node.kind, NodeKind::Rectangle | NodeKind::Vector { .. })));
        assert_eq!(layer.plugin_data.get("penpot.svgRawXml").map(String::as_str), Some(svg));
    }

    #[test]
    fn invalid_raw_svg_keeps_placeholder_and_markup() {
        let mut doc = Document::new("Invalid SVG fixture");
        let page = doc.first_page().unwrap();
        let id = doc.create(page, NodeKind::Frame, "Broken", 0.0, 0.0, 80.0, 30.0).unwrap();
        let layer = doc.node_mut(id).unwrap();
        layer.plugin_data.insert("penpot.svgRawXml".into(), "<svg><broken".into());
        layer.plugin_data.insert("penpot.svgRawStatus".into(), "pending".into());
        let mut warnings = Vec::new();
        expand_penpot_raw_svgs(&mut doc, &mut warnings);
        let layer = doc.node(id).unwrap();
        assert!(layer.children.is_empty());
        assert_eq!(layer.plugin_data.get("penpot.svgRawStatus").map(String::as_str), Some("not-expanded"));
        assert!(!warnings.is_empty());
    }

    #[test]
    fn font_inventory_reports_missing_families_without_rewriting_text() {
        let mut doc = Document::new("Font inventory");
        let page = doc.first_page().unwrap();
        let mut text = TextData::new("Example");
        text.style.font_family = "Definitely Never Installed V10 Font Q7".into();
        doc.create(page, NodeKind::Text(text.into()), "Caption", 0.0, 0.0, 100.0, 24.0).unwrap();
        let report = font_report_with_families(&doc, &["Inter".into()]);
        assert_eq!(report["missing"], 1);
        assert_eq!(report["fonts"][0]["family"], "Definitely Never Installed V10 Font Q7");
        assert_eq!(report["fonts"][0]["layers"][0], "Caption");
    }
}
