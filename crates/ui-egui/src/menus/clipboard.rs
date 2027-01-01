use figcraft_engine::cmd::edit::{design_clipboard_buffer, design_clipboard_fingerprint, design_clipboard_metadata};
use serde_json::Value;

use super::{FigApp, dev_mode_refuses, json};
use crate::i18n::trf;

/// Run a menu item: some open dialogs or use platform services, the rest go to the engine.
/// Paste: the system clipboard wins when it holds something newer than our own copy (layers copied
/// from another design app, an image, SVG or text from another app); otherwise our copied layers.
/// `event_text` is the text the platform handed over with the paste event (the browser has no
/// other way to read it; the desktop's clipboard bridge has already read it). `at`: the page
/// point to paste at (Paste here); `None` pastes in the middle of the view.
/// In Dev Mode only a comment's link pastes (it opens the thread); everything else would edit.
pub fn paste(app: &mut FigApp, event_text: Option<&str>, at: Option<(f64, f64)>) {
    paste_event(app, event_text, at, true);
}

/// Read a menu paste without holding the window thread. A style belongs to the originating
/// file. Canvas content also needs the page where the paste was requested. When the clipboard
/// can't be read (the browser may refuse), our copied layers still paste while they are the last
/// thing copied here; after a Copy style they don't, as the style is what the user meant.
pub(crate) fn paste_from_menu(app: &mut FigApp, at: Option<(f64, f64)>) {
    if app.control_synthetic {
        return paste(app, None, at);
    }
    let page = app.session.page().ok();
    read_for_paste(app, crate::i18n::tr("Couldn't read the clipboard, so nothing was pasted."), move |app, read| {
        let text = match read {
            Ok(text) => text,
            Err(why) => match app.ui.last_copy.clone().filter(|_| app.ui.last_copy_generation == app.session.clipboard.layers_generation) {
                Some(ours) => ours,
                None => {
                    // The text read failed (some platforms refuse it). With nothing of our own
                    // left in the engine clipboard (no remembered copy, no copied layers),
                    // readable design HTML still carries layers copied from another app or a
                    // previous session. With copied layers still held, an unreadable clipboard
                    // after a Copy style must not paste them or other formats.
                    if !app.session.clipboard.nodes.is_empty() {
                        return app.toast(why);
                    }
                    let Some((html, bytes)) = app.services.clipboard_get_html().and_then(|h| design_clipboard_buffer(&h).map(|b| (h, b))) else {
                        return app.toast(why);
                    };
                    if app.session.page().ok() == page && !dev_mode_refuses(app, "edit.paste") {
                        crate::design_paste::paste(app, bytes, design_clipboard_metadata(&html), None, at);
                    }
                    return;
                }
            },
        };
        if app.session.page().ok() == page || text.starts_with(crate::widgets::style_picker::STYLE_CLIP) {
            paste(app, Some(&text), at);
        }
    });
}

pub(crate) fn paste_event(app: &mut FigApp, event_text: Option<&str>, at: Option<(f64, f64)>, allow_css: bool) {
    // A gesture injected through the control channel pastes only our own copied layers: it must not
    // read (and so expose) the user's system clipboard.
    if app.control_synthetic {
        // Synthetic input is user-like: Dev Mode refuses the paste here too, and only the engine's
        // own copied layers are pasted (the system clipboard is never read).
        if !(at.is_none() && crate::property_rows::paste(app)) && !dev_mode_refuses(app, "edit.paste") {
            app.run("edit.paste", at.map_or(json!({}), |(x, y)| json!({"x": x, "y": y})));
        }
        return;
    }
    // The text the platform handed over with the paste event is the system clipboard's text: the
    // browser delivers it, and the desktop's async clipboard bridge read it while the window
    // thread was free to serve the transfer. Never re-read the clipboard synchronously for it —
    // on the desktop that read blocks the window thread for the read timeout, and when this app
    // itself owns the clipboard (a self-paste) its own source can only be served by that very
    // thread, so the read waits the full timeout and the window freezes for seconds (#2021).
    // A paste the platform didn't hand text over (a chord, an image, the menu) reads it, as before.
    let sys_text = match event_text {
        Some(t) => (!t.is_empty()).then_some(std::borrow::Cow::Borrowed(t)),
        None => app.services.clipboard_get_text().filter(|t| !t.is_empty()).map(std::borrow::Cow::Owned),
    };
    // A style copied from a Local styles list (this file's or another's) joins this file's styles.
    if sys_text.as_deref().is_some_and(|t| crate::widgets::style_picker::paste_style(app, t)) {
        return;
    }
    let html = app.services.clipboard_get_html();
    // Matching text is not enough to identify a native copy: two designs can have the same text.
    let own_design = app.ui.last_copy.is_some()
        && app.ui.last_copy_generation == app.session.clipboard.layers_generation
        && app.ui.last_design_copy.is_some_and(|last| html.as_deref().and_then(design_clipboard_fingerprint) == Some(last));
    if own_design {
        if !dev_mode_refuses(app, "edit.paste") {
            app.run("edit.paste", at.map_or(json!({}), |(x, y)| json!({"x": x, "y": y})));
        }
        return;
    }
    let ours = sys_text.as_deref().is_some_and(|t| our_copy(app, t));
    if let Some((html, bytes)) = html.as_deref().and_then(|h| design_clipboard_buffer(h).map(|bytes| (h, bytes))) {
        if dev_mode_refuses(app, "edit.paste") {
            return;
        }
        crate::design_paste::paste(app, bytes, design_clipboard_metadata(html), sys_text.map(|text| text.into_owned()), at);
        return;
    }
    let (cx, cy) = at.or_else(|| app.session.ds().ok().map(|d| (d.view.cx, d.view.cy))).unwrap_or((0.0, 0.0));
    let file = app.services.clipboard_image_file();
    if file.is_some() || !ours {
        // Finder also offers a filename and a TIFF icon. A copied image file supplies its own
        // pixels; a read error must not turn it into a successful paste of the icon.
        let image = if let Some(path) = file {
            let read = figcraft_engine::file_access::read_capped(&path, figcraft_doc::ImageData::MAX_BYTES)
                .map_err(|e| e.to_string())
                .and_then(|bytes| with_pixel_size(bytes).ok_or_else(|| crate::unreadable(&path.to_string_lossy())));
            match read {
                Ok(image) => Some(image),
                Err(why) => {
                    app.toast(why);
                    return;
                }
            }
        } else {
            let text = sys_text.as_deref();
            // A successful vector paste has no need to decode a potentially large bitmap preview.
            let svg_error = if ours {
                None
            } else {
                match paste_svg_flavors(app, text, html.as_deref(), (cx, cy), at.is_none()) {
                    Ok(true) => return,
                    Ok(false) => None,
                    Err(e) => Some(e),
                }
            };
            let pixels = clipboard_pixels(app);
            if pixels.is_none()
                && let Some(e) = svg_error
            {
                // A board can still interpret the rows in damaged markup as spreadsheet cells.
                if !(app.session.doc().is_ok_and(figcraft_engine::board::is_board)
                    && text.is_some_and(|s| paste_on_board(app, s, (cx, cy), at.is_none())))
                {
                    app.failed("file.import", &e);
                }
                return;
            }
            pixels
        };
        if let Some((bytes, (w, h))) = image {
            if dev_mode_refuses(app, "edit.paste") {
                return;
            }
            use base64::Engine as _;
            let density = figcraft_format::pixel_density(&bytes);
            let (w, h) = figcraft_format::placed_size(w, h, density, figcraft_engine::cmd::create::PLACED_IMAGE_MAX_SIDE);
            let scale = app.session.import_scale();
            let (w, h) = (w * scale, h * scale);
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            // A mind map node selected or being typed in shows the image above its text.
            if at.is_none()
                && let Some(node) = mind_image_target(app)
            {
                app.run("board.mindMapImage", json!({"data": b64, "id": node}));
                return;
            }
            // One selected layer that can have fills takes the image as its top fill.
            if let [target] = app.session.selection()[..]
                && at.is_none()
                && app.session.doc().ok().and_then(|d| d.node(target)).is_some_and(|n| figcraft_engine::cmd::create::accepts_image_fill(&n.kind))
            {
                app.run("image.place", json!({"data": b64, "target": target}));
                return;
            }
            // Centred in the view; Paste here puts its top-left at the point, as it does layers.
            let (x, y) = if at.is_some() { (cx, cy) } else { figcraft_engine::cmd::file::centred_import((cx, cy), (w, h), scale) };
            app.run("file.import", json!({"data": b64, "name": "Pasted image.png", "x": x, "y": y}));
            return;
        }
        // Not ours: any other text is newer (another app's text, SVG, a comment link) and wins.
        // Our own marker for copied layers without a text/SVG mirror is never a text paste; when
        // the engine copy moved on it falls through to `edit.paste` (the only layers we still have).
        if let Some(text) = sys_text.filter(|t| !is_clipboard_marker(t)) {
            return paste_text(app, &text, (cx, cy), at.is_none(), allow_css);
        }
    }
    // Nothing newer from another app: a fill, stroke or effect copied from its row, when that was
    // the last copy, else our copied layers.
    if at.is_none() && crate::property_rows::paste(app) {
        return;
    }
    if !dev_mode_refuses(app, "edit.paste") {
        app.run("edit.paste", at.map_or(json!({}), |(x, y)| json!({"x": x, "y": y})));
    }
}

/// The mind map node a pasted image goes on: the one being typed in, else the one selected layer
/// when it is a node (with several layers selected, none).
fn mind_image_target(app: &FigApp) -> Option<figcraft_doc::NodeId> {
    let editing = app.session.ds().is_ok_and(|d| d.text_edit.is_some());
    figcraft_engine::board::mind_node_target(&app.session).filter(|_| editing || app.session.selection().len() == 1)
}

/// While typing in a mind map node, an image on the system clipboard (a copied image file, else its
/// pixels) goes above the node's text. False when nothing was pasted: no such node, or no image.
pub(crate) fn paste_mind_image(app: &mut FigApp) -> bool {
    if app.control_synthetic {
        return false;
    }
    let Some(node) = mind_image_target(app) else { return false };
    let bytes = match app.services.clipboard_image_file() {
        Some(path) => match figcraft_engine::file_access::read_capped(&path, figcraft_doc::ImageData::MAX_BYTES) {
            Ok(bytes) => bytes,
            Err(e) => {
                app.toast(e.to_string());
                return true;
            }
        },
        None => {
            let Some((bytes, _)) = clipboard_pixels(app) else { return false };
            bytes
        }
    };
    if !dev_mode_refuses(app, "edit.paste") {
        use base64::Engine as _;
        app.run("board.mindMapImage", json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes), "id": node}));
    }
    true
}

/// Whether `text` is what we mirrored to the system clipboard for the engine's current copy.
fn our_copy(app: &FigApp, text: &str) -> bool {
    if app.ui.last_copy_generation != app.session.clipboard.layers_generation {
        return false;
    }
    let Some(last) = app.ui.last_copy.as_deref() else { return false };
    // Some clipboard bridges return only the beginning of a large copied SVG. That prefix still
    // belongs to the copy whose layers are intact in the engine clipboard; importing it as SVG
    // fails with an unexpected end of stream. Require enough content to distinguish a truncated
    // SVG from a generic clipboard value that happens to share a short prefix.
    text == last || (text.len() >= 256 && last.starts_with(text) && figcraft_engine::looks_like_svg(text))
}

/// Paste to replace: SVG another app put on the system clipboard replaces the selection (#2967);
/// otherwise our copied layers do. The control channel never reads the system clipboard. No paste
/// event brings the text, so it's read without holding up the window ([`Services::clipboard_read_text`])
/// and the replace runs once it's there, in the file it was asked in, on the layers selected when
/// it was asked. A read that fails replaces nothing: our copy may be older than what the user
/// meant to paste.
///
/// [`Services::clipboard_read_text`]: crate::Services::clipboard_read_text
pub fn paste_replace(app: &mut FigApp) {
    if app.control_synthetic {
        app.run("edit.pasteReplace", json!({}));
        return;
    }
    let ids = app.session.selection().to_vec();
    read_for_paste(app, crate::i18n::tr("Couldn't read the clipboard, so nothing was replaced."), move |app, read| {
        let text = match read {
            Ok(text) => text,
            Err(why) => return app.toast(why),
        };
        if text.starts_with(crate::widgets::style_picker::STYLE_CLIP) {
            return;
        }
        let svg = (!our_copy(app, &text) && figcraft_engine::looks_like_svg(&text)).then_some(text);
        let mut params = json!({"ids": ids});
        if let Some(svg) = svg {
            params["svg"] = json!(svg);
        }
        app.run_user("edit.pasteReplace", params);
    });
}

/// Read the system clipboard's text without holding the window, then `done` with it or, when the
/// read fails, with `error`.
fn read_for_paste(app: &mut FigApp, error: &str, done: impl FnOnce(&mut FigApp, Result<String, String>) + 'static) {
    use crate::services::Picked;
    app.start_pick(
        |services| -> crate::services::PickFuture {
            let read = services.clipboard_read_text();
            let error = error.to_owned();
            Box::pin(async move {
                Some(match read.await {
                    Ok(text) => Picked::Contents(String::new(), text.unwrap_or_default().into_bytes()),
                    Err(()) => Picked::Unreadable(error),
                })
            })
        },
        true,
        move |app, picked| match picked {
            Picked::Contents(_, text) => done(app, Ok(String::from_utf8(text).unwrap_or_default())),
            Picked::Unreadable(why) => done(app, Err(why)),
            _ => {}
        },
    );
}

/// The marker FigCraft puts on the system clipboard for copied layers with no text/SVG mirror.
fn is_clipboard_marker(text: &str) -> bool {
    text.starts_with("figcraft://clipboard/")
}

/// Paste text from another app at `(cx, cy)` (`center`: centred there): a comment's link opens its
/// thread, a prototype's link presents it,
/// spreadsheet cells on a board make a table, a web address on a board makes a link card,
/// anything else becomes a text layer.
fn paste_text(app: &mut FigApp, text: &str, (cx, cy): (f64, f64), center: bool, allow_css: bool) {
    let board = app.session.doc().is_ok_and(figcraft_engine::board::is_board);
    if text.trim().starts_with("figcraft://comment/") {
        app.run("comment.open", json!({"link": text.trim()}));
    } else if text.trim().starts_with(figcraft_engine::cmd::proto::PRESENT_LINK) {
        app.run("proto.present", json!({"link": text.trim()}));
    } else if dev_mode_refuses(app, "edit.paste") {
        // Dev Mode: the note says why nothing was pasted.
    } else if allow_css && !board && figcraft_engine::cmd::edit::looks_like_design_css(text) {
        app.run_user("edit.pasteCss", json!({"css": text, "x": cx, "y": cy, "center": center}));
    } else if board && center && paste_mind_topics(app, text) {
        // A list with a mind map node selected: its lines became topics (ahead of the table, which
        // tab-indented lines would otherwise read as).
    } else if !(board && paste_on_board(app, text, (cx, cy), center)) {
        app.run("text.create", json!({"text": text, "x": cx, "y": cy}));
    }
}

/// With a mind map node selected or being typed in, a pasted list of two or more lines adds a
/// topic per line (`board.mindMapPaste`). False when nothing was pasted: no such node, or a single
/// line, which pastes as text.
pub(crate) fn paste_mind_topics(app: &mut FigApp, text: &str) -> bool {
    figcraft_engine::board::mind_node_target(&app.session).is_some() && paste_mind_list(app, text, json!({}))
}

/// `board.mindMapPaste` of `text` with `params` (a node, a relation) when `text` is a list of two
/// or more topics, saying when some were left out. False when it isn't such a list.
pub(crate) fn paste_mind_list(app: &mut FigApp, text: &str, mut params: Value) -> bool {
    if figcraft_engine::board::pasted_topics(text).is_none() {
        return false;
    }
    params["text"] = json!(text);
    if app.run("board.mindMapPaste", params).is_some_and(|r| r["more"] == json!(true)) {
        let most = figcraft_engine::board::MIND_MAX_PASTED;
        app.toast(trf("A paste adds at most {count} topics: the rest wasn't pasted", &[("count", &most.to_string())]));
    }
    true
}

/// Try the event first. Only a failed SVG paste or a paste without text needs another flavor.
/// A different app may already own the clipboard by the time it is read: only complete the
/// source that arrived with this event. A malformed candidate never suppresses the bitmap.
fn paste_svg_flavors(app: &mut FigApp, text: Option<&str>, html: Option<&str>, point: (f64, f64), center: bool) -> figcraft_engine::Result<bool> {
    if text.is_some_and(|s| !figcraft_engine::looks_like_svg(s)) {
        return Ok(false);
    }
    let mut error = None;
    let try_svg = |app: &mut FigApp, svg: &str| {
        if dev_mode_refuses(app, "edit.paste") { Ok(()) } else { import_svg_text(app, svg, point, center).map(drop) }
    };
    if let Some(svg) = text {
        match try_svg(app, svg) {
            Ok(()) => return Ok(true),
            Err(e) => error = Some(e),
        }
    }
    if let Some(svg) = app.services.clipboard_get_svg(text) {
        match try_svg(app, &svg) {
            Ok(()) => return Ok(true),
            Err(e) => error = Some(e),
        }
    }
    let normalize = |s: &str| s.contains("\r\n").then(|| s.replace("\r\n", "\n"));
    let normalized_html = html.and_then(normalize);
    let normalized_text = text.and_then(normalize);
    if let Some(svg) = normalized_html.as_deref().or(html).and_then(|h| svg_fragment(h, normalized_text.as_deref().or(text))) {
        try_svg(app, svg)?;
        return Ok(true);
    }
    error.map_or(Ok(false), Err)
}

/// An SVG clipboard fragment. With a text preview, recover only the same source inside its HTML
/// wrapper. Without a preview, accept only standalone markup or the explicitly selected fragment.
fn svg_fragment<'a>(html: &'a str, prefix: Option<&str>) -> Option<&'a str> {
    let fragment = html
        .split_once("<!--StartFragment-->")
        .and_then(|(_, rest)| rest.split_once("<!--EndFragment-->").map(|(part, _)| part))
        .unwrap_or(html)
        .trim();
    if let Some(prefix) = prefix {
        let prefix = prefix.trim_start();
        let source = &fragment[fragment.find(prefix)?..];
        let end = source.rfind("</svg>")? + "</svg>".len();
        (end > prefix.len()).then(|| &source[..end])
    } else {
        figcraft_engine::looks_like_svg(fragment).then_some(fragment)
    }
}

/// Import SVG markup at `(cx, cy)` (`center`: centred there). An error leaves nothing added and
/// isn't shown, for the caller to fall back on what else the clipboard holds.
fn import_svg_text(app: &mut FigApp, svg: &str, (cx, cy): (f64, f64), center: bool) -> figcraft_engine::Result<Value> {
    use base64::Engine as _;
    let limit = figcraft_engine::svg_input_byte_limit();
    if svg.len() > limit {
        return Err(figcraft_engine::EngineError::Other(trf("SVG exceeds the {bytes}-byte import limit", &[("bytes", &limit.to_string())])));
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(svg.as_bytes());
    app.try_run_user("file.import", json!({"data": b64, "name": "Pasted SVG.svg", "x": cx, "y": cy, "center": center}))
}

/// On a board, spreadsheet cells make a table and a web address makes a link card. False when
/// `text` is neither (nothing was pasted).
fn paste_on_board(app: &mut FigApp, text: &str, (cx, cy): (f64, f64), center: bool) -> bool {
    if let Some((cells, more)) = figcraft_engine::board_table::spreadsheet_cells(text) {
        // Centred in the view, or (Paste here) its top-left at the point.
        let mut params = json!({"cells": cells});
        if !center {
            (params["x"], params["y"]) = (json!(cx), json!(cy));
        }
        if app.run("board.table", params).is_some() && more {
            let (rows, columns) = (figcraft_engine::board_table::MAX_ROWS, figcraft_engine::board_table::MAX_COLUMNS);
            app.toast(trf(
                "A table takes at most {rows} rows and {columns} columns: the rest wasn't pasted",
                &[("rows", &rows.to_string()), ("columns", &columns.to_string())],
            ));
        }
    } else if let Some(url) = figcraft_engine::board::web_address(text) {
        // A card at once (centred in the view, or its top-left at the point), its preview when the
        // page answers: offline it stays a card naming the address and site.
        let mut params = json!({"url": url});
        if !center {
            (params["x"], params["y"]) = (json!(cx), json!(cy));
        }
        if let Some(card) = app.run("board.link", params) {
            // Alongside any other card's preview still being read.
            let started = app.session.start_background_each("board.linkPreview", json!({"id": card["id"]}));
            if let Err(e) = started {
                app.failed("board.linkPreview", &e);
            }
        }
    } else {
        return false;
    }
    true
}

/// The clipboard's encoded image and its pixel dimensions.
fn clipboard_pixels(app: &mut FigApp) -> Option<(Vec<u8>, (u32, u32))> {
    app.services.clipboard_get_png().and_then(with_pixel_size).or_else(|| with_pixel_size(encoded_clipboard_image(app)?))
}

const MAX_PASTED_IMAGE_PIXELS: u64 = 100_000_000;

fn check_pasted_dimensions((w, h): (u32, u32)) -> image::ImageResult<()> {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PASTED_IMAGE_PIXELS {
        return Err(image::ImageError::Limits(image::error::LimitErrorKind::DimensionError.into()));
    }
    Ok(())
}

fn with_pixel_size(png: Vec<u8>) -> Option<(Vec<u8>, (u32, u32))> {
    use image::GenericImageView as _;
    let dimensions = decode_pasted_image(&png).ok()?.dimensions();
    Some((png, dimensions))
}

pub(crate) fn decode_pasted_image(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    use image::ImageDecoder as _;
    use image::error::LimitErrorKind;
    if bytes.len() > crate::MAX_CLIPBOARD_PNG_BYTES {
        return Err(image::ImageError::Limits(LimitErrorKind::InsufficientMemory.into()));
    }
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    check_pasted_dimensions(decoder.dimensions())?;
    // Account for the output buffer just as ImageReader::decode does.
    let mut limits = image::Limits::default();
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    image::DynamicImage::from_decoder(decoder)
}

fn encoded_clipboard_image(app: &mut FigApp) -> Option<Vec<u8>> {
    let (w, h, rgba) = app.services.clipboard_get_image()?;
    let img = image::RgbaImage::from_raw(w, h, rgba)?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The text of a selection made only of text layers, one layer per line (None for any other
/// selection, or when there is no text).
pub(super) fn text_layers_text(doc: &figcraft_doc::Document, ids: &[figcraft_doc::NodeId]) -> Option<String> {
    let texts: Option<Vec<&str>> = ids.iter().map(|i| doc.node(*i).and_then(|n| n.kind.text()).map(|t| t.characters.as_str())).collect();
    texts.map(|t| t.join("\n")).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_limits_use_the_full_declared_pixel_count() {
        assert!(check_pasted_dimensions((10_000, 10_000)).is_ok());
        assert!(check_pasted_dimensions((10_000, 10_001)).is_err());
        assert!(check_pasted_dimensions((65_536, 65_536)).is_err());
        assert!(check_pasted_dimensions((0, 10)).is_err());
    }
}
