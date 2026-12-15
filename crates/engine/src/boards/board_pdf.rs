//! A PDF placed on a board comes in as its pages, the way boards exported from other whiteboard
//! tools come in: each page is drawn to a picture ([`figcraft_pdf::pages`]) and placed as an image
//! layer at the page's size, in a row from left to right in page order, in one undo step. At most
//! [`MAX_PAGES`] pages, and no more of their pictures than one edit may add ([`picture_budget`]),
//! come in; past that the result says how many were left out. Damaged, encrypted and partly
//! undrawable files are refused with the reason, and a file over the reader's limit before it is
//! read. `board.placePdf` places one, and so do `file.import` and dropping or placing a `.pdf` on
//! a board.

use figcraft_collab::message::HostInfo;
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
/// The most bytes of page pictures one edit adds: half the collaboration core's 64 MiB message
/// (`figcraft_collab::Limits`), as a live session sends an edit's new images in one message and
/// their encoding and the layers ride along.
pub const MAX_PICTURE_BYTES: usize = 32 << 20;
/// The largest message a FigCraft server open to the public takes with its default settings: a
/// 16 MB file and a margin (figcraft-server's `Config::open_message`). Assumed for a session
/// whose server hasn't said what it takes.
const OPEN_SERVER_MESSAGE: usize = 17 << 20;
/// Space between two pages in the row.
const GAP: f64 = 40.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "board.placePdf",
        "Place PDF",
        "{path | data (base64), name? (names the layers; default the path's file name), x?, y? (the first page's top-left; default the row centred in the view)} → {ids, total, warnings?}  one image layer per page, in order, in a row and selected; at most 50 pages, and in a live session no more of their pictures than half the largest message its server takes (32 MB at most), `total` counts them all and `warnings` says how many were left out",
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
    let budget = pictures_left(s);
    place(s, cmd, &bytes, name.as_deref().unwrap_or("PDF"), num(p, "x"), num(p, "y"), budget)
}

/// The largest message the server of `hosting` takes from a client, as figcraft-server sets it:
/// a whole file and a margin, and on a private server never less than the core's 64 MiB.
fn server_message(hosting: &HostInfo) -> usize {
    let file = usize::try_from(hosting.max_file_mb.saturating_add(1).saturating_mul(1 << 20)).unwrap_or(usize::MAX);
    if hosting.open { file } else { file.max(figcraft_collab::Limits::default().max_message_bytes) }
}

/// The file in front's tab.
fn tab(s: &Session) -> Option<u64> {
    s.ds().ok().map(|d| d.uid)
}

/// What one edit of tab `uid` may add in pictures: half the largest message the live session that
/// sends its edits carries (a shared branch's are its main file's session; the server's, as its
/// hosting says; with no word from it, what a public server takes by default), and never more
/// than [`MAX_PICTURE_BYTES`].
fn budget_of(s: &Session, uid: u64) -> usize {
    match s.live_outgoing(uid) {
        Some((live, _)) => (live.hosting.as_ref().map_or(OPEN_SERVER_MESSAGE, server_message) / 2).min(MAX_PICTURE_BYTES),
        None => MAX_PICTURE_BYTES,
    }
}

/// [`budget_of`] the file in front.
pub(crate) fn picture_budget(s: &Session) -> usize {
    tab(s).map_or(MAX_PICTURE_BYTES, |uid| budget_of(s, uid))
}

/// The pictures (hash and bytes) tab `uid` gained since its live session last sent it: they go
/// out with its next message (a `command.batch`'s edits, and a shared branch's edits until the
/// next sync, go out together).
fn waiting_in(s: &Session, uid: u64) -> Vec<(&str, usize)> {
    s.docs.iter().find(|d| d.uid == uid).map_or_else(Vec::new, |ds| waiting_of(s, ds))
}

/// [`waiting_in`] tab `ds`.
fn waiting_of<'a>(s: &Session, ds: &'a crate::DocState) -> Vec<(&'a str, usize)> {
    let Some((_, Some(synced))) = s.live_outgoing_of(ds) else { return Vec::new() };
    let images = &ds.document_itself().images;
    images.iter().filter(|(k, _)| !synced.images.contains_key(*k)).map(|(k, d)| (k.as_str(), d.bytes().map_or(0, |b| b.len()))).collect()
}

/// Room for the layers of the pages a PDF places, beside their pictures, in what the server keeps
/// of a file's shared branches.
const BRANCH_LIST_MARGIN: usize = 256 << 10;
/// Room for what the server's message of a file's shared branches carries beside their changes
/// (their names, times and states).
const BRANCH_LIST_FRAMING: usize = 64 << 10;

/// The largest message the server of tab `uid`'s live session takes ([`server_message`]).
fn message_of(s: &Session, uid: u64) -> usize {
    s.live_outgoing(uid).and_then(|(live, _)| live.hosting.as_ref().map(server_message)).unwrap_or(OPEN_SERVER_MESSAGE)
}

/// When tab `uid` is a shared branch's: the bytes of pictures its file's shared branches still
/// have room for. The server keeps the changes of all of them, which it sends in one message, and
/// refuses a branch edit that takes them past that message (pictures travel in base64, a third
/// larger).
fn branch_room(s: &Session, uid: u64) -> Option<usize> {
    let kept = s.live_branch_list_bytes(uid)?;
    Some(message_of(s, uid).saturating_sub(kept).saturating_sub(BRANCH_LIST_MARGIN) / 4 * 3)
}

/// What of [`picture_budget`] the command running may still add: the pictures waiting to go out
/// with its edit took the rest, and on a shared branch no more than its file's branches still have
/// room for ([`branch_room`]).
pub(crate) fn pictures_left(s: &Session) -> usize {
    let Some(uid) = tab(s) else { return MAX_PICTURE_BYTES };
    let left = budget_of(s, uid).saturating_sub(waiting_in(s, uid).iter().map(|(_, n)| n).sum());
    branch_room(s, uid).map_or(left, |room| left.min(room))
}

/// After command `id`: in every tab where a PDF's pages wait to go out with its live session's
/// next message, refuse (and so roll back) a command that leaves more pictures waiting than that
/// message carries, such as an image placed after the PDF before its edit was sent. A PDF's pages
/// stay marked for the session: an undo, redo or rolled-back batch that brings them back unsent
/// is checked like their placing was, whichever tab the commands are in.
pub(crate) fn check_waiting_pictures(s: &Session, id: &str) -> Result<()> {
    if !s.live_pdf_marked() {
        return Ok(());
    }
    for ds in &s.docs {
        let Some((live, Some(synced))) = s.live_outgoing_of(ds).filter(|(l, _)| !l.pdf_pictures.is_empty()) else { continue };
        // A tab with nothing unsent has no pictures waiting.
        if std::sync::Arc::ptr_eq(&synced, ds.document_itself()) {
            continue;
        }
        // Only a tab holding a marked page unsent is weighed.
        let waiting = waiting_of(s, ds);
        if !waiting.iter().any(|(k, _)| live.pdf_pictures.contains(*k)) {
            continue;
        }
        let (bytes, whole) = (waiting.iter().map(|(_, n)| n).sum::<usize>(), budget_of(s, ds.uid));
        if bytes > whole {
            return Err(bad(
                id,
                format!(
                    "with the pages of a PDF placed in the same edit, its pictures would pass the {} MB placed at once: place fewer at a time",
                    megabytes(whole)
                ),
            ));
        }
        // On a shared branch, what the server keeps of the file's branches with this edit in it.
        let message = message_of(s, ds.uid);
        if s.live_branch_list_bytes(ds.uid).is_some_and(|kept| kept.saturating_add(BRANCH_LIST_FRAMING) > message) {
            return Err(bad(
                id,
                format!(
                    "with the pages of a PDF placed on this branch, this file's shared branches would pass the {} MB its server keeps of them",
                    megabytes(message)
                ),
            ));
        }
    }
    Ok(())
}

/// `bytes` in megabytes for a person: "32", "8.5".
pub(crate) fn megabytes(bytes: usize) -> String {
    let mb = (bytes as f64 / f64::from(1u32 << 20) * 10.0).floor() / 10.0;
    format!("{mb}")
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
/// bytes together (less than the edit's [`picture_budget`] when what is placed with it in the same
/// edit took some).
pub(crate) fn place(s: &mut Session, cmd: &str, bytes: &[u8], name: &str, x: Option<f64>, y: Option<f64>, budget: usize) -> Result<Value> {
    require(s, cmd)?;
    let whole = picture_budget(s);
    // On a shared branch whose file's branches leave less room than the budget, that room is
    // what holds the pages back: say so.
    let kept = tab(s).filter(|uid| branch_room(s, *uid).is_some_and(|room| room <= budget)).map(|uid| megabytes(message_of(s, uid)));
    let got = figcraft_pdf::pages::page_pictures(bytes, MAX_PAGES, budget).map_err(|e| match e {
        figcraft_pdf::pages::PagesError::PageTooLarge(_) if kept.is_some() => bad(
            cmd,
            format!(
                "this file's shared branches already fill nearly all the {} MB its server keeps of them: there is no room for a page of this PDF",
                kept.as_deref().unwrap_or_default()
            ),
        ),
        // What is placed with it in the same edit took part of the budget: say so, not that the
        // page is too large.
        figcraft_pdf::pages::PagesError::PageTooLarge(_) if budget < whole => bad(
            cmd,
            format!(
                "what is placed with this PDF in the same edit leaves too little of the {} MB placed at once for its pages: place fewer at a time",
                megabytes(whole)
            ),
        ),
        figcraft_pdf::pages::PagesError::PageTooLarge(n) => {
            bad(cmd, format!("page {n} of this PDF makes a picture larger than the {} MB placed at once", megabytes(whole)))
        }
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
    let (mut ids, mut hashes) = (Vec::with_capacity(got.pages.len()), Vec::with_capacity(got.pages.len()));
    for (i, picture) in got.pages.into_iter().enumerate() {
        let (hash, _, _) = add_readable_image(doc, picture.png).map_err(EngineError::Other)?;
        hashes.push(hash.clone());
        let id = doc.alloc_id();
        let mut node = Node::new(id, NodeKind::Rectangle, format!("{name} – page {}", i + 1), picture.width, picture.height);
        node.transform = Affine::translate((x, y));
        node.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
        doc.insert(node, page, None)?;
        ids.push(id);
        x += picture.width + GAP;
    }
    s.set_selection(ids.clone());
    // Commands after it, until its pages go out, are checked against what is left
    // (`check_waiting_pictures`).
    if let Some(live) = tab(s).and_then(|uid| s.live_outgoing_mut(uid)) {
        std::sync::Arc::make_mut(&mut live.pdf_pictures).extend(hashes);
    }
    let mut out = json!({"ids": ids, "total": got.total});
    if got.total > ids.len() {
        let why = if ids.len() == MAX_PAGES {
            format!("a PDF places at most {MAX_PAGES}")
        } else if let Some(kept) = &kept {
            format!("the pictures of more would pass the {kept} MB the server keeps of this file's shared branches")
        } else {
            format!("the pictures of more would pass the {} MB placed at once", megabytes(whole))
        };
        let note = format!("placed the first {} of {} pages: {why}", ids.len(), got.total);
        s.message = Some(format!("{name}: {note}"));
        out["warnings"] = json!([note]);
    }
    Ok(out)
}
