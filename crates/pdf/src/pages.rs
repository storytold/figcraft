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
/// The most bytes of drawing instructions, decoded, read to check a PDF's pages: a file whose
/// compressed content unpacks past it is refused rather than held.
pub const MAX_CONTENT_BYTES: usize = 256 << 20;
/// How many forms deep, each drawn inside the one before, the check follows: a file nesting them
/// deeper is refused.
pub(crate) const MAX_FORM_DEPTH: usize = 16;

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
    #[error("this PDF's pages hold more drawing instructions than can be read: at most {} MB", MAX_CONTENT_BYTES >> 20)]
    TooMuchContent,
    #[error("this PDF draws drawings inside drawings more than {MAX_FORM_DEPTH} deep, past what can be checked")]
    FormsTooDeep,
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

/// Checks that every picture or form the pages draw is there: the renderer leaves out one it can't
/// find, so a scanned page would come in blank. Each content stream is decoded, read and dropped
/// in turn, within `left` bytes for the whole file.
struct Drawn {
    /// Bytes of decoded drawing instructions still to read.
    left: usize,
    /// Forms with resources of their own already read (each once), with how many forms deep they
    /// reach, themselves included.
    forms: std::collections::HashMap<craft_pdf::syntax::object::ObjectIdentifier, usize>,
}

impl Drawn {
    /// Whether all that `page` draws, forms within forms included, is there.
    fn page(&mut self, page: &craft_pdf::syntax::page::Page) -> Result<bool, PagesError> {
        use craft_pdf::syntax::object::{Array, Stream};
        let mut scopes = Vec::new();
        let mut resources = Some(page.resources());
        while let Some(r) = resources {
            scopes.push(r.x_objects.clone());
            resources = r.parent();
        }
        let raw = page.raw();
        let streams: Vec<Stream> = match raw.get::<Stream>(b"Contents") {
            Some(s) => vec![s],
            None => raw.get::<Array>(b"Contents").map(|a| a.iter::<Stream>().collect()).unwrap_or_default(),
        };
        // The streams are one content, which may break between them.
        let mut content = Vec::new();
        for s in &streams {
            let Some(bytes) = self.decode(s)? else { return Ok(false) };
            content.extend_from_slice(&bytes);
            content.push(b'\n');
        }
        Ok(self.content(&content, &scopes, 0)?.is_some())
    }

    /// `stream` decoded, counted against what is left (`None` when it can't be decoded).
    fn decode<'a>(&mut self, stream: &'a craft_pdf::syntax::object::Stream) -> Result<Option<std::borrow::Cow<'a, [u8]>>, PagesError> {
        let Ok(bytes) = stream.decoded() else { return Ok(None) };
        self.left = self.left.checked_sub(bytes.len()).ok_or(PagesError::TooMuchContent)?;
        Ok(Some(bytes))
    }

    /// Whether every object `content` draws is found in `scopes` (nearest first) and is one the
    /// renderer draws, and all that the forms among them draw too: how many forms deep they go
    /// (`None` when something is missing). A form with resources of its own draws from those
    /// alone, as the renderer does; one without draws from the scopes it is drawn in, so it is read
    /// again in each. Forms more than [`MAX_FORM_DEPTH`] deep are refused, not left unread.
    fn content(&mut self, content: &[u8], scopes: &[craft_pdf::syntax::object::Dict], depth: usize) -> Result<Option<usize>, PagesError> {
        use craft_pdf::syntax::content::{TypedIter, ops::TypedInstruction};
        use craft_pdf::syntax::object::{Dict, Name, Rect, Stream};
        let mut ops = TypedIter::new(content);
        let mut height = 0;
        while let Some(op) = ops.next() {
            let TypedInstruction::XObject(x) = op else { continue };
            let Some(object) = scopes.iter().find_map(|d| d.get::<Stream>(x.0.as_ref())) else { return Ok(None) };
            let dict = object.dict();
            // Neither a picture nor a form, or a form with no box: the renderer draws nothing.
            match dict.get::<Name>(b"Subtype").as_deref() {
                Some(b"Image") => continue,
                Some(b"Form") if dict.get::<Rect>(b"BBox").is_some() => {}
                _ => return Ok(None),
            }
            // Resources it names but that can't be read leave the renderer none at all.
            let own = dict.get::<Dict>(b"Resources");
            if own.is_none() && dict.contains_key(b"Resources") {
                return Ok(None);
            }
            // A form with its own resources reads the same wherever it is drawn: once is enough,
            // as long as it isn't drawn deeper than it reaches.
            let form_height = match own.as_ref().and_then(|_| self.forms.get(&object.obj_id())) {
                Some(&h) => h,
                None => {
                    if depth >= MAX_FORM_DEPTH {
                        return Err(PagesError::FormsTooDeep);
                    }
                    let Some(bytes) = self.decode(&object)? else { return Ok(None) };
                    let inner: Vec<Dict> = match &own {
                        Some(r) => r.get::<Dict>(b"XObject").into_iter().collect(),
                        None => scopes.to_vec(),
                    };
                    let Some(below) = self.content(&bytes, &inner, depth + 1)? else { return Ok(None) };
                    if own.is_some() {
                        self.forms.insert(object.obj_id(), below + 1);
                    }
                    below + 1
                }
            };
            if depth + form_height > MAX_FORM_DEPTH {
                return Err(PagesError::FormsTooDeep);
            }
            height = height.max(form_height);
        }
        Ok(Some(height))
    }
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
    pictures_within(bytes, max_pages, max_bytes, MAX_CONTENT_BYTES)
}

/// [`page_pictures`], reading at most `max_content` bytes of drawing instructions to check them.
pub(crate) fn pictures_within(bytes: &[u8], max_pages: usize, max_bytes: usize, max_content: usize) -> Result<PdfPages, PagesError> {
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
    let mut drawn = Drawn { left: max_content, forms: std::collections::HashMap::new() };
    let (mut out, mut used) = (Vec::with_capacity(pages.len().min(max_pages)), 0usize);
    for (i, page) in pages.iter().take(max_pages).enumerate() {
        let n = i + 1;
        let (w, h) = page.render_dimensions();
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(PagesError::Page(n));
        }
        if !contents_found(page.raw()) || !drawn.page(page)? {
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
