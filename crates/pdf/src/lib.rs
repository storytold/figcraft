//! PDF export (vector, via krilla).
//!
//! The walk mirrors the SVG exporter and the tiny-skia renderer: every node is drawn in page space
//! (the PDF page's origin is the top-left of the exported bounds).
//!
//! What stays vector:
//! - shapes, booleans, vector networks and frames: their outlines (`figcraft_render::node_outline`);
//! - solid fills and linear/radial gradients (with per-stop opacity), paint opacity and blend modes;
//! - strokes, as filled outlines (`figcraft_render::draw::stroke_area`), so Inside/Outside
//!   alignment, per-side weights, dashes and arrow caps are exact;
//! - clip content (a clip path), masks (alpha and luminance masks are soft masks drawn from the mask
//!   layer, so vector, gradient and image masks all work; vector masks clip to the mask's outline),
//!   node opacity and blend modes (isolated groups);
//! - text: real text in its embedded (subset) font, selectable and searchable, positioned glyph by
//!   glyph from `figcraft_text`'s layout. Fonts that can't be embedded, glyphs without a source
//!   character (list markers, ellipses), non-solid/gradient text fills and text strokes fall back
//!   to glyph outlines. If the PDF writer rejects a font, the whole export is retried with
//!   outlined text. Hyperlinked text becomes clickable link annotations (one per line and link).
//!
//! What is rasterised (at [`PdfOptions::raster_scale`], 2× by default):
//! - image fills are embedded as images (the original PNG/JPEG/GIF/WebP bytes when no image
//!   adjustments apply, else decoded pixels), placed with `figcraft_render::paint::image_transform`;
//!   below high [`PdfOptions::image_quality`], an opaque RGB image becomes a JPEG (full size, else
//!   with fewer pixels) only when that takes fewer bytes in the file than the image at high
//!   quality, and CMYK or transparent ones keep fewer pixels at the same size;
//! - angular and diamond gradients: an image of the paint clipped to the shape;
//! - drop and inner shadows: images of just the shadow (the renderer's, spread offsetting the
//!   outline), under/over the vector content;
//! - background blur and glass: the renderer draws them from a render of everything under the node
//!   on the page (its ancestors' fills included), placed under the node's content;
//! - layer blur, noise and texture: the whole node is rendered by `figcraft_render` and placed as
//!   one image;
//! - plus darker (a layer's, a paint's or a shadow's blend; PDF has no such mode): the renderer
//!   draws the layer over what lies under it within its bounds, and an image of what that changes
//!   goes over the PDF's own drawing there, so it matches the PNG export (patterns whose source
//!   has it are drawn by the renderer). Other blend modes stay PDF blend modes.
//!
//! Pages are sized in points, one point per pixel of the document. For print ([`PdfOptions::print`],
//! see [`print`]): a bleed around each page, crop and bleed marks, MediaBox / BleedBox / TrimBox,
//! and CMYK colour.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod draw;
mod plus_darker;
pub mod print;
mod raster;
mod text;

use figcraft_doc::{Document, NodeId, PdfImageQuality, PrintSettings};
use figcraft_geom::{Affine, Rect};

/// Export settings.
#[derive(Clone, Debug)]
pub struct PdfOptions {
    /// Draw text as glyph outlines instead of embedding fonts.
    pub outline_text: bool,
    /// Pixels per point for rasterised parts (effects, angular/diamond gradients).
    pub raster_scale: f64,
    /// Document title (metadata).
    pub title: Option<String>,
    /// Bleed, printer's marks, CMYK colour and its output intent.
    pub print: PrintSettings,
    /// A one-page export's page area (page coordinates) instead of its layers' bounds.
    pub area: Option<Rect>,
    /// How much image fills are compressed.
    pub image_quality: PdfImageQuality,
}

impl Default for PdfOptions {
    fn default() -> Self {
        Self {
            outline_text: false,
            raster_scale: 2.0,
            title: None,
            print: PrintSettings::default(),
            area: None,
            image_quality: PdfImageQuality::default(),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PdfError {
    #[error("nothing to export")]
    Empty,
    #[error(transparent)]
    Depth(#[from] figcraft_render::ExportDepthError),
    #[error("no such node {0}")]
    NoNode(NodeId),
    #[error("node {0} has no exportable area")]
    NoBounds(NodeId),
    #[error("a {0} × {1} page is too large for PDF")]
    TooLarge(f64, f64),
    #[error("PDF writer: {0}")]
    Write(String),
    /// The file's repeats would make too many layers to write.
    #[error("{0}")]
    Repeats(String),
}

impl From<craft_pdf::write::WriteError> for PdfError {
    fn from(e: craft_pdf::write::WriteError) -> Self {
        Self::Write(e.to_string())
    }
}

/// Largest page side, in points (PDF 1.7 has no hard limit; viewers cope with this).
pub const MAX_PAGE_SIDE: f64 = 200_000.0;

/// One page per id, each sized to the node's export bounds (a clipping frame's box).
pub fn export_pdf(doc: &Document, pages: &[NodeId], opts: &PdfOptions) -> Result<Vec<u8>, PdfError> {
    let groups: Vec<Vec<NodeId>> = pages.iter().map(|p| vec![*p]).collect();
    export_groups(doc, &groups, opts)
}

/// All `ids` (in the given z-order) on one page sized to the union of their export bounds.
pub fn export_nodes_pdf(doc: &Document, ids: &[NodeId]) -> Result<Vec<u8>, PdfError> {
    export_groups(doc, &[ids.to_vec()], &PdfOptions::default())
}

/// One page per group of ids. For print, a page of one frame is trimmed to the frame's box (its
/// shadows and outside strokes go into the bleed). Past a work limit of the export the file is
/// still written with a cruder drawing; [`export_groups_noted`] says so.
pub fn export_groups(doc: &Document, groups: &[Vec<NodeId>], opts: &PdfOptions) -> Result<Vec<u8>, PdfError> {
    export_groups_noted(doc, groups, opts).map(|(bytes, _)| bytes)
}

/// [`export_groups`] and a note for each kind of content the export left out or drew more simply
/// because it spent a work limit (empty when it drew everything as the canvas does).
pub fn export_groups_noted(doc: &Document, groups: &[Vec<NodeId>], opts: &PdfOptions) -> Result<(Vec<u8>, Vec<String>), PdfError> {
    // Repeats are written as the layers Apply repeat makes, so every copy draws as on the canvas.
    let applied = doc.with_repeats_applied(&groups.concat()).map_err(|e| PdfError::Repeats(e.to_string()))?;
    let doc = &*applied;
    // All pages are checked before bounds, raster fallbacks or PDF writing start.
    for group in groups {
        figcraft_render::check_export_depth(doc, group)?;
    }
    let mut pages: Vec<(Vec<NodeId>, Rect)> = Vec::new();
    for g in groups.iter().filter(|g| !g.is_empty()) {
        let mut bounds: Option<Rect> = None;
        for id in g {
            if !doc.contains(*id) {
                return Err(PdfError::NoNode(*id));
            }
            if let Some(b) = figcraft_render::export_bounds(doc, *id).filter(|b| rect_finite(*b)) {
                bounds = Some(bounds.map_or(b, |a| a.union(b)));
            }
        }
        let first = g.first().copied().unwrap_or(NodeId(0));
        let frame = match g.as_slice() {
            [one] if opts.print.extends_page() && doc.node(*one).is_some_and(|n| n.kind.is_frame_like()) => {
                doc.world_bounds(*one).filter(|b| rect_finite(*b) && b.width() > 0.0 && b.height() > 0.0)
            }
            _ => None,
        };
        let area = opts.area.filter(|a| groups.len() == 1 && rect_finite(*a) && a.width() > 0.0 && a.height() > 0.0);
        let b = area.or(frame).or(bounds).ok_or(PdfError::NoBounds(first))?;
        let grow = 2.0 * print::Sheet::new(b.width(), b.height(), &opts.print).margin;
        if b.width() + grow > MAX_PAGE_SIDE || b.height() + grow > MAX_PAGE_SIDE {
            return Err(PdfError::TooLarge(b.width().round(), b.height().round()));
        }
        pages.push((g.clone(), b));
    }
    if pages.is_empty() {
        return Err(PdfError::Empty);
    }
    // Both writer attempts spend the same allowances, even if a backend failure interrupts the
    // first one. Past an allowance the export goes on with a cruder drawing, never fails for it.
    let work = ExportWork::default();
    let (out, tiles_left_out) = figcraft_render::pattern::with_raster_budget(draw::MAX_PATTERN_LAYERS, || {
        let write = |options: &PdfOptions| craft_pdf::write::guard(|| write_inner(doc, &pages, options, &work));
        match write(opts) {
            Err(e) if !opts.outline_text => {
                log::warn!("PDF export with embedded fonts failed ({e}); retrying with outlined text");
                write(&PdfOptions { outline_text: true, ..opts.clone() })
            }
            r => r,
        }
    });
    let notes = work.notes(tiles_left_out);
    for note in &notes {
        log::warn!("PDF export: {note}");
    }
    out.map(|bytes| (bytes, notes))
}

/// Longest hyperlink kept (bytes).
const MAX_URL: usize = 8192;

/// A clickable area opening `url`, cut to the w×h page (`None` when nothing of it is on the page).
fn link_annotation(r: Rect, url: String, w: f64, h: f64) -> Option<krilla::annotation::Annotation> {
    use krilla::action::LinkAction;
    use krilla::annotation::{LinkAnnotation, Target};
    if !rect_finite(r) {
        return None;
    }
    let r = r.intersect(Rect::new(0.0, 0.0, w, h));
    let url = url.trim();
    if !(r.width() > 0.0 && r.height() > 0.0) || url.is_empty() || url.len() > MAX_URL || !craft_pdf::safe_url(url) {
        return None;
    }
    let rect = krilla::geom::Rect::from_ltrb(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32)?;
    let target = Target::Action(LinkAction::new(url.to_string()).into());
    Some(LinkAnnotation::new(rect, target).into())
}

fn rect_finite(r: Rect) -> bool {
    r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()
}

#[derive(Default)]
struct ExportWork {
    backdrop: std::rc::Rc<std::cell::Cell<u64>>,
    backdrop_layers: std::rc::Rc<std::cell::Cell<u64>>,
    patterns: std::rc::Rc<std::cell::Cell<u64>>,
    backdrop_left_out: std::rc::Rc<std::cell::Cell<bool>>,
    patterns_left_out: std::rc::Rc<std::cell::Cell<bool>>,
}

impl ExportWork {
    /// A note for each kind of content an allowance that ran out left out or drew more simply;
    /// `tiles_left_out`: the renderer's pattern tiles did.
    fn notes(&self, tiles_left_out: bool) -> Vec<String> {
        let mut notes = Vec::new();
        if self.backdrop_left_out.get() {
            notes.push(
                "Background blur, glass or Plus darker on some layers went past the export's render limit: the blur or glass was left out, and Plus darker drawn as a plain layer"
                    .to_string(),
            );
        }
        if self.patterns_left_out.get() || tiles_left_out {
            notes.push("Some pattern fills went past the export's pattern limit and were left out or drawn coarser".to_string());
        }
        notes
    }
}

fn write_inner(doc: &Document, pages: &[(Vec<NodeId>, Rect)], opts: &PdfOptions, work: &ExportWork) -> Result<Vec<u8>, PdfError> {
    let print = &opts.print;
    let mut pdf = if print.writes_output_intent() {
        let output_intent = Some(print::output_intent().ok_or_else(|| PdfError::Write("the CMYK output intent profile".into()))?);
        krilla::Document::new_with(krilla::SerializeSettings { output_intent, ..Default::default() })
    } else {
        krilla::Document::new()
    };
    let mut meta = krilla::metadata::Metadata::new().creator("FigCraft".into()).producer("FigCraft".into());
    if let Some(t) = opts.title.as_ref().filter(|t| !t.trim().is_empty()) {
        meta = meta.title(t.clone());
    }
    pdf.set_metadata(meta);
    let mut ex = draw::Exporter::new(doc, opts);
    ex.backdrop_px = work.backdrop.clone();
    ex.backdrop_layers = work.backdrop_layers.clone();
    ex.pattern_layers = work.patterns.clone();
    ex.backdrop_left_out = work.backdrop_left_out.clone();
    ex.patterns_left_out = work.patterns_left_out.clone();
    for (ids, b) in pages {
        // Zero-area nodes (a line, an empty group) still get a (tiny) page.
        let (w, h) = (b.width().max(1.0), b.height().max(1.0));
        // The page's trim on a sheet grown by the bleed and the marks.
        let sheet = print::Sheet::new(w, h, print);
        let size = krilla::geom::Size::from_wh(sheet.width as f32, sheet.height as f32).ok_or(PdfError::TooLarge(sheet.width, sheet.height))?;
        let mut settings = krilla::page::PageSettings::new(size);
        if print.extends_page() {
            let k = |r: Rect| krilla::geom::Rect::from_ltrb(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32);
            settings = settings.with_bleed_box(k(sheet.bleed_box())).with_trim_box(k(sheet.trim));
        }
        let mut page = pdf.start_page_with(settings);
        let mut s = page.surface();
        ex.page_origin = Affine::translate((sheet.margin - b.x0, sheet.margin - b.y0));
        ex.page_rect = b.inflate(sheet.bleed, sheet.bleed);
        ex.page_ids = ids.clone();
        ex.bleed_root = match ids.as_slice() {
            [one] if sheet.bleed > 0.0 => Some((*one, sheet.bleed)),
            _ => None,
        };
        // Nothing is drawn past the bleed (the marks live there).
        let clipped = print.extends_page() && sheet.push_bleed_clip(&mut s);
        for id in ids {
            let parent_xf = doc.node(*id).and_then(|n| n.parent).map(|p| doc.world_transform(p)).unwrap_or(Affine::IDENTITY);
            ex.node(&mut s, *id, ex.page_origin * parent_xf, 0, false);
        }
        if clipped {
            s.pop();
        }
        sheet.draw_marks(&mut s, ex.ink());
        s.finish();
        for (r, url) in std::mem::take(&mut ex.links) {
            if let Some(a) = link_annotation(r, url, sheet.width, sheet.height) {
                page.add_annotation(a);
            }
        }
        page.finish();
    }
    pdf.finish().map_err(|e| PdfError::Write(format!("{e:?}")))
}

#[cfg(test)]
mod backdrop_tests;
#[cfg(test)]
mod depth_tests;
#[cfg(test)]
mod effect_order_tests;
#[cfg(test)]
mod export_tests;
#[cfg(test)]
mod group_effects_tests;
#[cfg(test)]
mod pattern_depth_tests;
#[cfg(test)]
mod plus_darker_tests;
#[cfg(test)]
mod print_tests;
#[cfg(test)]
mod repeat_tests;
#[cfg(test)]
mod tests;
