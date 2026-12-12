//! A PDF's pages as pictures, for placing a PDF on a board: each page is drawn over white at up
//! to [`SCALE`] pixels per point (its longer side at most [`MAX_SIDE_PX`] pixels) and encoded as a
//! PNG, with the page's size in points.

use craft_pdf::raster::{Options, RenderCache, render};

/// Pixels per point a page is drawn at, so it stays sharp when zoomed in to 200%.
pub const SCALE: f32 = 2.0;
/// The longest side of a page's picture, in pixels: a larger page is drawn at a lower scale.
pub const MAX_SIDE_PX: f32 = 4096.0;

/// One page: its picture (PNG) and its size in points.
#[derive(Debug)]
pub struct PagePicture {
    pub png: Vec<u8>,
    pub width: f64,
    pub height: f64,
}

/// The first pages of a PDF, and how many it has in all.
#[derive(Debug)]
pub struct PdfPages {
    pub pages: Vec<PagePicture>,
    pub total: usize,
}

/// Why a PDF's pages can't be placed.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PagesError {
    #[error("this PDF is password-protected; remove its password and place it again")]
    Encrypted,
    #[error("this PDF is damaged or isn't a PDF")]
    Damaged,
    #[error("this PDF has no pages")]
    NoPages,
    #[error("page {0} of this PDF can't be drawn")]
    Page(usize),
}

/// Whether `bytes` start as a PDF does (`%PDF-`, perhaps after a few bytes of junk, as readers allow).
pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.get(..1024).unwrap_or(bytes).windows(5).any(|w| w == b"%PDF-")
}

/// The first `max_pages` pages of PDF `bytes` as pictures, in order.
pub fn page_pictures(bytes: &[u8], max_pages: usize) -> Result<PdfPages, PagesError> {
    let file = craft_pdf::open_slice(bytes, None).map_err(|_| {
        // shortcut: a trailer naming an /Encrypt dictionary marks a file needing a password; craft-pdf
        // keeps its decryption error type private, so the bytes are asked instead.
        if bytes.windows(8).any(|w| w == b"/Encrypt") { PagesError::Encrypted } else { PagesError::Damaged }
    })?;
    let pages = file.pages();
    if pages.is_empty() {
        return Err(PagesError::NoPages);
    }
    let cache = RenderCache::new();
    let mut out = Vec::with_capacity(pages.len().min(max_pages));
    for (i, page) in pages.iter().take(max_pages).enumerate() {
        let (w, h) = page.render_dimensions();
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(PagesError::Page(i + 1));
        }
        let scale = SCALE.min(MAX_SIDE_PX / w.max(h));
        let options = Options { scale: [scale, scale], background: [255; 4], ..Default::default() };
        let r = render(page, &cache, &Default::default(), &options).map_err(|_| PagesError::Page(i + 1))?;
        let png = tiny_skia::IntSize::from_wh(r.width, r.height)
            .and_then(|size| tiny_skia::Pixmap::from_vec(r.bytes().to_vec(), size))
            .and_then(|p| figcraft_render::encode_png(&p).ok())
            .ok_or(PagesError::Page(i + 1))?;
        out.push(PagePicture { png, width: f64::from(w), height: f64::from(h) });
    }
    Ok(PdfPages { pages: out, total: pages.len() })
}
