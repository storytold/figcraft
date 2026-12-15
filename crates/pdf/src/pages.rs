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

/// Whether every picture (or other object) the content of `page` draws is there: the renderer
/// leaves out one it can't find, so a scanned page would come in blank.
// shortcut: objects drawn inside a drawn object aren't followed; walk them if such files turn up.
fn drawn_objects_found(page: &craft_pdf::syntax::page::Page) -> bool {
    use craft_pdf::syntax::content::ops::TypedInstruction;
    let mut ops = page.typed_operations();
    while let Some(op) = ops.next() {
        if let TypedInstruction::XObject(x) = op
            && page.resources().get_x_object(x.0).is_none()
        {
            return false;
        }
    }
    true
}

/// Whether every `/Kids` entry of the page tree `xref` holds is there, and the tree has no loop:
/// the reader leaves out an entry it can't find, and skips one leading back to a node above it, so
/// the file would place fewer pages than it has with no word of it. Walks the tree from the
/// catalog as the reader does, depth first, each branch once (a branch named twice elsewhere is
/// the reader's to skip). A catalog that leads to no tree fails too: the reader would gather pages
/// by scanning the file, in an order and number nothing vouches for.
fn kids_found(xref: &craft_pdf::syntax::xref::XRef) -> bool {
    use craft_pdf::syntax::object::{Array, Dict, MaybeRef, Name};
    enum Step<'a, Id> {
        Enter(Option<Id>, Dict<'a>),
        Leave(Id),
    }
    let Some(root) = xref.get::<Dict>(xref.root_id()).and_then(|c| c.get::<Dict>(b"Pages")) else { return false };
    // The branches entered: `true` while their pages are still being walked (above the one at
    // hand), `false` once done.
    let mut open = std::collections::HashMap::new();
    let mut stack = vec![Step::Enter(root.obj_id(), root)];
    while let Some(step) = stack.pop() {
        let node = match step {
            Step::Leave(id) => {
                open.insert(id, false);
                continue;
            }
            Step::Enter(id, node) => {
                if let Some(id) = id {
                    match open.insert(id, true) {
                        Some(true) => return false,
                        Some(false) => {
                            open.insert(id, false);
                            continue;
                        }
                        None => stack.push(Step::Leave(id)),
                    }
                }
                node
            }
        };
        // A page-tree node whose list of pages is missing or unreadable loses that branch.
        let Some(kids) = node.get::<Array>(b"Kids") else { return false };
        for kid in kids.raw_iter() {
            let (id, dict) = match kid {
                MaybeRef::Ref(r) => (Some(r.into()), xref.get::<Dict>(r.into())),
                MaybeRef::NotRef(o) => (None, o.into_dict()),
            };
            let Some(dict) = dict else { return false };
            if dict.get::<Name>(b"Type").as_deref() == Some(b"Pages".as_slice()) {
                stack.push(Step::Enter(id, dict));
            }
        }
    }
    true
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
    // A page the tree names but the reader can't find would go missing without a reason.
    if !kids_found(pages[0].xref()) {
        return Err(PagesError::Damaged);
    }
    let cache = RenderCache::new();
    let (mut out, mut used) = (Vec::with_capacity(pages.len().min(max_pages)), 0usize);
    for (i, page) in pages.iter().take(max_pages).enumerate() {
        let n = i + 1;
        let (w, h) = page.render_dimensions();
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(PagesError::Page(n));
        }
        if !contents_found(page.raw()) || !drawn_objects_found(page) {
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
