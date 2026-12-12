//! A PDF's pages as pictures, for placing a PDF on a board: each page is drawn over white at up
//! to [`SCALE`] pixels per point (its longer side at most [`MAX_SIDE_PX`] pixels) and encoded as a
//! PNG, with the page's size in points.

use craft_pdf::raster::{Options, RenderCache, render};

/// Pixels per point a page is drawn at, so it stays sharp when zoomed in to 200%.
pub const SCALE: f32 = 2.0;
/// The longest side of a page's picture, in pixels: a larger page is drawn at a lower scale.
pub const MAX_SIDE_PX: f32 = 4096.0;
/// The largest PDF read, in bytes: the reader's own limit.
pub const MAX_INPUT_BYTES: usize = craft_pdf::MAX_INPUT_BYTES;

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
    #[error("this PDF is encrypted; save a copy without a password or encryption and place that")]
    Encrypted,
    #[error("this PDF is damaged or isn't a PDF")]
    Damaged,
    #[error("this PDF is too large to read: at most {} MB", MAX_INPUT_BYTES >> 20)]
    TooLarge,
    #[error("this PDF has no pages")]
    NoPages,
    #[error("page {0} of this PDF can't be drawn")]
    Page(usize),
    #[error("page {0} of this PDF is damaged: part of it can't be drawn")]
    Incomplete(usize),
    #[error("page {0} of this PDF makes too large a picture to place")]
    PageTooLarge(usize),
}

/// Whether every content stream page `dict` names is there: one the reader can't find would draw
/// as a blank or partial page. A page without `/Contents` is blank on purpose. Only resolves the
/// streams; drawing decodes them.
fn contents_found(dict: &craft_pdf::syntax::object::Dict) -> bool {
    use craft_pdf::syntax::object::{Array, Stream};
    const CONTENTS: &[u8] = b"Contents";
    if !dict.contains_key(CONTENTS) || dict.get::<Stream>(CONTENTS).is_some() {
        return true;
    }
    dict.get::<Array>(CONTENTS).is_some_and(|a| a.iter::<Stream>().count() == a.raw_iter().count())
}

/// The first pages of PDF `bytes` as pictures, in order: at most `max_pages` of them, and no more
/// than fit in `max_bytes` of PNG together (a first page that alone doesn't fit is refused).
pub fn page_pictures(bytes: &[u8], max_pages: usize, max_bytes: usize) -> Result<PdfPages, PagesError> {
    use craft_pdf::OpenError;
    use craft_pdf::syntax::LoadPdfError;
    let file = craft_pdf::open_slice(bytes, None).map_err(|e| match e {
        OpenError::Load(LoadPdfError::Decryption(_)) => PagesError::Encrypted,
        OpenError::InputLimit { .. } | OpenError::Allocation => PagesError::TooLarge,
        OpenError::Load(_) | OpenError::BackendPanic => PagesError::Damaged,
    })?;
    // One that opens without a password is refused too: its author restricted it.
    if file.is_encrypted() {
        return Err(PagesError::Encrypted);
    }
    let pages = file.pages();
    if pages.is_empty() {
        return Err(PagesError::NoPages);
    }
    let cache = RenderCache::new();
    let (mut out, mut used) = (Vec::with_capacity(pages.len().min(max_pages)), 0usize);
    for (i, page) in pages.iter().take(max_pages).enumerate() {
        let n = i + 1;
        let (w, h) = page.render_dimensions();
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(PagesError::Page(n));
        }
        if !contents_found(page.raw()) {
            return Err(PagesError::Incomplete(n));
        }
        let scale = SCALE.min(MAX_SIDE_PX / w.max(h));
        let options = Options { scale: [scale, scale], background: [255; 4], ..Default::default() };
        let r = render(page, &cache, &Default::default(), &options).map_err(|_| PagesError::Page(n))?;
        // A picture that failed to decode, or content left out, would place a page with holes.
        if r.diagnostics.image_decode_failed || r.diagnostics.content_truncated {
            return Err(PagesError::Incomplete(n));
        }
        let png = tiny_skia::IntSize::from_wh(r.width, r.height)
            .and_then(|size| tiny_skia::Pixmap::from_vec(r.bytes().to_vec(), size))
            .and_then(|p| figcraft_render::encode_png(&p).ok())
            .ok_or(PagesError::Page(n))?;
        used = used.saturating_add(png.len());
        if used > max_bytes {
            if out.is_empty() {
                return Err(PagesError::PageTooLarge(n));
            }
            break;
        }
        out.push(PagePicture { png, width: f64::from(w), height: f64::from(h) });
    }
    Ok(PdfPages { pages: out, total: pages.len() })
}
