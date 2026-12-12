//! A PDF placed on a board comes in as its pages, the way boards exported from other whiteboard
//! tools come in: each page is drawn to a picture ([`figcraft_pdf::pages`]) and placed as an image
//! layer at the page's size, in a row from left to right in page order, in one undo step. At most
//! [`MAX_PAGES`] pages, and no more than [`MAX_PICTURE_BYTES`] of their pictures, come in; past
//! that the result says how many were left out. Damaged, encrypted and partly undrawable files are
//! refused with the reason, and a file over the reader's limit before it is read. `board.placePdf`
//! places one, and so do `file.import` and dropping or placing a `.pdf` on a board.

use figcraft_color::{ImageScaleMode, Paint};
use figcraft_doc::{Node, NodeKind};
use figcraft_geom::Affine;
use serde_json::{Value, json};

use crate::board::require;
use crate::cmd::CommandSpec;
use crate::cmd::create::add_readable_image;
use crate::params::{num, string};
use crate::{EngineError, Result, Session, bad, spec};

/// The most pages a PDF places.
pub const MAX_PAGES: usize = 50;
/// The most bytes of page pictures one placement adds. A live session sends an edit's new images
/// in one message, at most 64 MiB by default (`figcraft_collab::Limits`); half of that leaves room
/// for their encoding and the layers.
pub const MAX_PICTURE_BYTES: usize = 32 << 20;
/// Space between two pages in the row.
const GAP: f64 = 40.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "board.placePdf",
        "Place PDF",
        "{path | data (base64), name? (names the layers; default the path's file name), x?, y? (the first page's top-left; default the row centred in the view)} → {ids, total, warnings?}  one image layer per page, in order, in a row and selected; at most 50 pages and 32 MB of their pictures, `total` counts them all and `warnings` says how many were left out",
        true,
        place_cmd
    )]
}

fn place_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.placePdf";
    // Refused before the file is read.
    require(s, cmd)?;
    let bytes = pdf_bytes(cmd, p)?;
    let name = string(p, "name")
        .or_else(|| string(p, "path"))
        .and_then(|n| std::path::Path::new(&n).file_stem().and_then(|s| s.to_str()).map(str::to_string));
    place(s, cmd, &bytes, name.as_deref().unwrap_or("PDF"), num(p, "x"), num(p, "y"), MAX_PICTURE_BYTES)
}

/// How many bytes base64 `b64` decodes to, its final padding left out (for a malformed length,
/// about as many: the decoder refuses it anyway).
pub(crate) fn decoded_len(b64: &str) -> usize {
    let padding = b64.bytes().rev().take(2).take_while(|b| *b == b'=').count();
    (b64.len() / 4 * 3 + (b64.len() % 4) * 3 / 4).saturating_sub(padding)
}

/// The PDF `cmd` was given as `data` (base64) or a `path`: one larger than the reader takes is
/// refused before it is decoded or read.
pub(crate) fn pdf_bytes(cmd: &str, p: &Value) -> Result<Vec<u8>> {
    const MAX: usize = figcraft_pdf::pages::MAX_INPUT_BYTES;
    if let Some(path) = string(p, "path") {
        crate::file_access::read_capped(&path, MAX as u64)
    } else if let Some(b64) = string(p, "data") {
        use base64::Engine as _;
        let b64 = b64.split_once(',').map_or(b64.as_str(), |(_, d)| d).trim();
        if decoded_len(b64) > MAX {
            return Err(bad(cmd, format!("this PDF is larger than the {} MB a PDF may be", MAX >> 20)));
        }
        base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| bad(cmd, format!("`data`: {e}")))
    } else {
        Err(bad(cmd, "pass `data` (base64) or `path`"))
    }
}

/// Place the pages of PDF `bytes` for `cmd`, the first page's top-left at `x`, `y` (default: the
/// row centred in the view); their layers are named after `name`, their pictures within `budget`
/// bytes together.
pub(crate) fn place(s: &mut Session, cmd: &str, bytes: &[u8], name: &str, x: Option<f64>, y: Option<f64>, budget: usize) -> Result<Value> {
    require(s, cmd)?;
    let got = figcraft_pdf::pages::page_pictures(bytes, MAX_PAGES, budget).map_err(|e| match e {
        // Files placed with it took part of the budget: say so, not that the page is too large.
        figcraft_pdf::pages::PagesError::PageTooLarge(_) if budget < MAX_PICTURE_BYTES => bad(
            cmd,
            format!(
                "the files placed with this PDF leave too little of the {} MB placed at once for its pages: place fewer at a time",
                MAX_PICTURE_BYTES >> 20
            ),
        ),
        e => bad(cmd, e.to_string()),
    })?;
    let row_w = got.pages.iter().map(|p| p.width + GAP).sum::<f64>() - GAP;
    let row_h = got.pages.iter().map(|p| p.height).fold(0.0, f64::max);
    let view = &s.ds()?.view;
    let (mut x, y) = (x.unwrap_or(view.cx - row_w / 2.0).round(), y.unwrap_or(view.cy - row_h / 2.0).round());
    if !(x.is_finite() && y.is_finite()) {
        return Err(bad(cmd, "`x` and `y` are finite numbers"));
    }
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let mut ids = Vec::with_capacity(got.pages.len());
    for (i, picture) in got.pages.into_iter().enumerate() {
        let (hash, _, _) = add_readable_image(doc, picture.png).map_err(EngineError::Other)?;
        let id = doc.alloc_id();
        let mut node = Node::new(id, NodeKind::Rectangle, format!("{name} – page {}", i + 1), picture.width, picture.height);
        node.transform = Affine::translate((x, y));
        node.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
        doc.insert(node, page, None)?;
        ids.push(id);
        x += picture.width + GAP;
    }
    s.set_selection(ids.clone());
    let mut out = json!({"ids": ids, "total": got.total});
    if got.total > ids.len() {
        let why = if ids.len() == MAX_PAGES {
            format!("a PDF places at most {MAX_PAGES}")
        } else {
            format!("the pictures of more would pass the {} MB placed at once", MAX_PICTURE_BYTES >> 20)
        };
        let note = format!("placed the first {} of {} pages: {why}", ids.len(), got.total);
        s.message = Some(format!("{name}: {note}"));
        out["warnings"] = json!([note]);
    }
    Ok(out)
}
