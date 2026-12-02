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
//! - angular and diamond gradients: an image of the paint clipped to the shape;
//! - drop and inner shadows: images of just the shadow (the renderer's, spread offsetting the
//!   outline), under/over the vector content;
//! - background blur and glass: the renderer draws them from a render of everything under the node
//!   on the page (its ancestors' fills included), placed under the node's content;
//! - layer blur, noise and texture: the whole node is rendered by `figcraft_render` and placed as
//!   one image.
//!
//! Pages are sized in points, one point per pixel of the document. For print ([`PdfOptions::print`],
//! see [`print`]): a bleed around each page, crop and bleed marks, MediaBox / BleedBox / TrimBox,
//! and CMYK colour.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod draw;
pub mod print;
mod raster;
mod text;

use figcraft_doc::{Document, NodeId, PrintSettings};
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
    /// Bleed, printer's marks and CMYK colour.
    pub print: PrintSettings,
    /// A one-page export's page area (page coordinates) instead of its layers' bounds.
    pub area: Option<Rect>,
    /// Lay each page out on a paper sheet instead of sizing it to its layers (Print). Ignored
    /// together with bleed and marks, which size the page themselves.
    pub fit: Option<Fit>,
    /// Grayscale output: every colour and raster is converted to gray (Rec. 709 weights), so a printer
    /// that ignores a monochrome request still prints gray. Ignored with CMYK, which has its own model.
    pub grayscale: bool,
    /// Write hyperlinked text as clickable link annotations (the default). Off for a print job: the
    /// spooler refuses a PDF with page annotations when it fits it to the paper (shrink-to-fit), and
    /// a printed page has nothing to click. The link styling is page content and stays.
    pub annotations: bool,
}

/// Which way up the sheet is for a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FitOrientation {
    /// Landscape for a page wider than tall, else portrait.
    #[default]
    Auto,
    Portrait,
    Landscape,
}

/// How a page is scaled onto the sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FitScale {
    /// Shrink a page larger than the printable area; a smaller one keeps its size.
    #[default]
    Shrink,
    /// Scale up or down until the page fills the printable area.
    Fill,
}

/// A paper sheet each page is centred on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The sheet's short and long side, in points.
    pub paper: (f64, f64),
    pub orientation: FitOrientation,
    pub scale: FitScale,
    /// Unprinted margin on every side, in points.
    pub margin: f64,
}

/// Where a page lands on its sheet (see [`Fit::place`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The sheet's width and height in points.
    pub sheet: (f64, f64),
    /// Points on the sheet per point of the page.
    pub scale: f64,
    /// The page's top-left on the sheet, in points.
    pub offset: (f64, f64),
}

impl Fit {
    /// The sheet for a `w` × `h` page and where the page lands on it. `None` for a paper or page
    /// that isn't a finite positive size.
    pub fn place(&self, w: f64, h: f64) -> Option<Placement> {
        let ok = |v: f64| v.is_finite() && v > 0.0;
        let (short, long) = (self.paper.0.min(self.paper.1), self.paper.0.max(self.paper.1));
        if !(ok(self.paper.0) && ok(self.paper.1) && ok(short) && ok(long) && ok(w) && ok(h)) || long > MAX_PAGE_SIDE {
            return None;
        }
        let landscape = match self.orientation {
            FitOrientation::Auto => w > h,
            FitOrientation::Portrait => false,
            FitOrientation::Landscape => true,
        };
        let sheet = if landscape { (long, short) } else { (short, long) };
        let margin = if self.margin.is_finite() { self.margin.clamp(0.0, short / 4.0) } else { 0.0 };
        let k = ((sheet.0 - 2.0 * margin) / w).min((sheet.1 - 2.0 * margin) / h);
        let k = match self.scale {
            FitScale::Shrink => k.min(1.0),
            FitScale::Fill => k,
        };
        ok(k).then(|| Placement { sheet, scale: k, offset: ((sheet.0 - w * k) / 2.0, (sheet.1 - h * k) / 2.0) })
    }
}

impl Default for PdfOptions {
    fn default() -> Self {
        Self {
            outline_text: false,
            raster_scale: 2.0,
            title: None,
            print: PrintSettings::default(),
            area: None,
            fit: None,
            grayscale: false,
            annotations: true,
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
/// shadows and outside strokes go into the bleed).
pub fn export_groups(doc: &Document, groups: &[Vec<NodeId>], opts: &PdfOptions) -> Result<Vec<u8>, PdfError> {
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
    match write(doc, &pages, opts) {
        Err(e) if !opts.outline_text => {
            log::warn!("PDF export with embedded fonts failed ({e}); retrying with outlined text");
            write(doc, &pages, &PdfOptions { outline_text: true, ..opts.clone() })
        }
        r => r,
    }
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

fn write(doc: &Document, pages: &[(Vec<NodeId>, Rect)], opts: &PdfOptions) -> Result<Vec<u8>, PdfError> {
    craft_pdf::write::guard(|| write_inner(doc, pages, opts))
}

fn write_inner(doc: &Document, pages: &[(Vec<NodeId>, Rect)], opts: &PdfOptions) -> Result<Vec<u8>, PdfError> {
    let mut pdf = krilla::Document::new();
    let mut meta = krilla::metadata::Metadata::new().creator("FigCraft".into()).producer("FigCraft".into());
    if let Some(t) = opts.title.as_ref().filter(|t| !t.trim().is_empty()) {
        meta = meta.title(t.clone());
    }
    pdf.set_metadata(meta);
    // Pages enlarged onto the sheet rasterise their effects that much finer.
    let boost = match opts.fit.filter(|_| !opts.print.extends_page()) {
        Some(f) => pages.iter().filter_map(|(_, b)| f.place(b.width().max(1.0), b.height().max(1.0))).map(|p| p.scale).fold(1.0, f64::max),
        None => 1.0,
    };
    let boosted = PdfOptions { raster_scale: opts.raster_scale * boost, ..opts.clone() };
    let opts = &boosted;
    let mut ex = draw::Exporter::new(doc, opts);
    let print = &opts.print;
    for (ids, b) in pages {
        // Zero-area nodes (a line, an empty group) still get a (tiny) page.
        let (w, h) = (b.width().max(1.0), b.height().max(1.0));
        // The page's trim on a sheet grown by the bleed and the marks.
        let mut sheet = print::Sheet::new(w, h, print);
        // Print: the page, scaled, centred on a paper sheet.
        let placed = opts.fit.filter(|_| !print.extends_page()).and_then(|f| f.place(w, h));
        if let Some(p) = placed {
            sheet.width = p.sheet.0;
            sheet.height = p.sheet.1;
        }
        let size = krilla::geom::Size::from_wh(sheet.width as f32, sheet.height as f32).ok_or(PdfError::TooLarge(sheet.width, sheet.height))?;
        let mut settings = krilla::page::PageSettings::new(size);
        if print.extends_page() {
            let k = |r: Rect| krilla::geom::Rect::from_ltrb(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32);
            settings = settings.with_bleed_box(k(sheet.bleed_box())).with_trim_box(k(sheet.trim));
        }
        let mut page = pdf.start_page_with(settings);
        let mut s = page.surface();
        ex.page_origin = match placed {
            Some(p) => Affine::translate(p.offset) * Affine::scale(p.scale) * Affine::translate((-b.x0, -b.y0)),
            None => Affine::translate((sheet.margin - b.x0, sheet.margin - b.y0)),
        };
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
        let links = std::mem::take(&mut ex.links);
        if opts.annotations {
            for (r, url) in links {
                if let Some(a) = link_annotation(r, url, sheet.width, sheet.height) {
                    page.add_annotation(a);
                }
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
mod print_tests;
#[cfg(test)]
mod tests;
