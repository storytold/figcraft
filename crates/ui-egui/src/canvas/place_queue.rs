//! Several images picked with Place image wait in a placement queue: each click on the canvas
//! places the next one there, a drag places it in the box the drag spans at the image's
//! proportions, and a click on a shape makes it that shape's fill. The pointer carries the next
//! image's thumbnail and how many are left; Escape drops the rest, and Place all places them all
//! side by side in one step (`file.import {files}`). An image leaves the queue only once it is
//! placed: one that can't be keeps its place, and the user is told why.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::task::{Context as TaskContext, Poll, Waker};

use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Stroke, StrokeKind, vec2};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_geom::Point;
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, trf};
use crate::theme::{Tokens, semibold};

/// How far the pointer moves before a press is a drag (screen points).
const DRAG_PX: f32 = 4.0;
/// The thumbnail's longer side by the pointer (screen points).
const THUMB_PX: f32 = 64.0;

/// The images still to place, for the file in front when they were picked.
pub struct Queue {
    doc: u64,
    /// This queue's own number, which keeps its thumbnails apart from every other's.
    serial: u64,
    /// Each image as `file.import` takes it: a path, or a name and contents.
    files: VecDeque<Value>,
    /// Where the press that places the next image began (screen), while it is held.
    press: Option<Pos2>,
    /// The next image's thumbnail, and how many were placed when it was started: it is the next
    /// image's while that count holds.
    thumb: Option<(usize, Thumb)>,
    placed: usize,
}

/// A queued image's thumbnail: made away from the drawing of frames, so a large file doesn't hold
/// up the canvas, then kept.
enum Thumb {
    /// Made on a thread of its own.
    Making(mpsc::Receiver<Option<Preview>>),
    /// Decoded by the platform's image decoder ([`crate::Services::picture_thumbnail`]), its
    /// pixel size (`size`) already read; `file` and `key` make it as [`Thumb::Making`] does if it
    /// can't.
    Decoding { picture: crate::ThumbnailFuture, size: [u32; 2], file: Value, key: String },
    /// `texture`: `None` when the picture can't be shown; `aspect` (width over height): `None`
    /// when its size can't be read.
    Made { texture: Option<egui::TextureHandle>, aspect: Option<f32> },
}

/// What a thumbnail is made from: the picture at thumbnail size, and the image's proportions.
pub(crate) struct Preview {
    image: Option<egui::ColorImage>,
    aspect: f32,
}

/// Place the picked `files`: one at once, as an import does; several wait in the queue.
pub(crate) fn start(app: &mut FigApp, mut files: Vec<Value>) {
    if files.len() < 2 {
        if let Some(file) = files.pop() {
            app.run_user("file.import", file);
        }
        return;
    }
    let Ok(doc) = app.session.ds().map(|d| d.uid) else { return };
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    app.canvas.placing = Some(Queue { doc, serial, files: files.into(), press: None, thumb: None, placed: 0 });
    app.toast(tr("Click or drag to place each image, or click a shape to fill it. Escape cancels."));
}

/// How many images wait to be placed.
pub(crate) fn waiting(app: &FigApp) -> usize {
    app.canvas.placing.as_ref().map_or(0, |q| q.files.len())
}

/// Drop the images still waiting; whether there were any.
pub(crate) fn cancel(app: &mut FigApp) -> bool {
    app.canvas.placing.take().is_some()
}

/// The queue, unless the file it was picked for is no longer in front (or Dev Mode is): then it
/// is dropped.
fn queue(app: &mut FigApp) -> Option<&mut Queue> {
    let front = app.session.ds().ok().map(|d| d.uid).filter(|_| app.ui.right_tab != crate::RightTab::Inspect);
    if app.canvas.placing.as_ref().is_some_and(|q| Some(q.doc) != front) {
        app.canvas.placing = None;
    }
    app.canvas.placing.as_mut()
}

/// The pointer on the canvas while images wait: a press and its release place the next one. True
/// while the queue has the pointer (the tools get none of it).
pub(super) fn input(app: &mut FigApp, ctx: &egui::Context, resp: &egui::Response, pos: Pos2) -> bool {
    let hovered = resp.hovered();
    let Some(q) = queue(app) else { return false };
    let (pressed, released, down, origin) =
        ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down(), i.pointer.press_origin()));
    if pressed && hovered {
        q.press = Some(origin.unwrap_or(pos));
    } else if !down && !released {
        // A press let go off the canvas places nothing.
        q.press = None;
    }
    if released && let Some(from) = q.press.take() {
        place_next(app, from, pos);
    }
    true
}

/// The box on the screen a drag from `from` to `to` places an image of proportions `aspect`
/// (width over height) in: the engine's [`figcraft_engine::cmd::create::drag_box`], which places
/// it. Without the proportions, the dragged area itself.
pub(crate) fn drag_box(from: Pos2, to: Pos2, aspect: Option<f32>) -> Rect {
    let p = |p: Pos2| Point::new(f64::from(p.x), f64::from(p.y));
    let b = figcraft_engine::cmd::create::drag_box(p(from), p(to), aspect.map_or(0.0, f64::from));
    Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32))
}

/// Place the next image for a press at `from` let go at `to` (screen points). A drag hands both
/// ends to the import, which sizes the image by its own proportions, so a drag made before the
/// thumbnail is ready places it the same. It leaves the queue only once it is placed.
fn place_next(app: &mut FigApp, from: Pos2, to: Pos2) {
    let target = shape_at(app, from);
    let Some(mut file) = app.canvas.placing.as_ref().and_then(|q| q.files.front().cloned()) else { return };
    if is_pdf(&file) {
        // A PDF places its pages at their own size, their row starting where the press began.
        let at = app.to_page(from);
        file["x"] = json!(at.x);
        file["y"] = json!(at.y);
    } else if from.distance(to) > DRAG_PX {
        let (at, end) = (app.to_page(from), app.to_page(to));
        file["x"] = json!(at.x);
        file["y"] = json!(at.y);
        file["drag"] = json!([end.x, end.y]);
    } else if let Some(shape) = target {
        file["target"] = json!(shape);
    } else {
        let at = app.to_page(from);
        file["x"] = json!(at.x);
        file["y"] = json!(at.y);
    }
    if app.run_user("file.import", file).is_none() {
        return;
    }
    if let Some(q) = app.canvas.placing.as_mut() {
        q.files.pop_front();
        q.placed += 1;
        if q.files.is_empty() {
            app.canvas.placing = None;
        }
    }
}

/// Whether queued `file` is a PDF, which places as a row of pages: no shape takes it as a fill and
/// a drag doesn't size it.
fn is_pdf(file: &Value) -> bool {
    let name = file["path"].as_str().or(file["name"].as_str());
    name.and_then(|n| std::path::Path::new(n).extension()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// The layer under `at` (screen) that a click fills with the next image: one that takes an image
/// fill ([`figcraft_engine::cmd::create::accepts_image_fill`]), except a frame (the image goes
/// over it), text and a line. A shape inside a boolean draws only as part of it: the outermost
/// boolean around it takes the image.
fn shape_at(app: &FigApp, at: Pos2) -> Option<NodeId> {
    let ds = app.session.ds().ok()?;
    let hit = app.session.hit_pick(&ds.doc, ds.page, app.to_page(at), 2.0 / ds.view.zoom.max(1e-6), true)?;
    let boolean = |a: &&NodeId| ds.doc.node(**a).is_some_and(|n| matches!(n.kind, NodeKind::BooleanOp { .. }));
    let id = ds.doc.ancestors(hit).iter().rev().find(boolean).copied().unwrap_or(hit);
    let kind = &ds.doc.node(id)?.kind;
    let fills =
        figcraft_engine::cmd::create::accepts_image_fill(kind) && !kind.is_frame_like() && !matches!(kind, NodeKind::Text(_) | NodeKind::Line);
    fills.then_some(id)
}

/// Place every image still waiting, side by side in the middle of the view, in one step. Nothing
/// leaves the queue unless all of them are placed.
pub(crate) fn place_all(app: &mut FigApp) {
    let Some(files) = app.canvas.placing.as_ref().map(|q| q.files.iter().cloned().collect::<Vec<_>>()) else { return };
    if app.run_user("file.import", json!({"files": files})).is_some() {
        app.canvas.placing = None;
    }
}

/// The bar over the canvas while images wait: how many, Place all and Cancel.
pub fn banner(app: &mut FigApp, ctx: &egui::Context, canvas: Rect) {
    if queue(app).is_none() {
        return;
    }
    let n = waiting(app);
    let t = Tokens::get(ctx);
    let action = crate::widgets::canvas_banner(ctx, Id::unique("place_queue_banner"), canvas, |ui| {
        ui.label(egui::RichText::new(trf("Images to place: {n}", &[("n", &n)])).font(semibold(11.0)).color(t.text));
        ui.add_space(4.0);
        let cancel = crate::widgets::button(ui, tr("Cancel"), false, true).clicked();
        let all = crate::widgets::button(ui, tr("Place all"), true, true).clicked();
        (cancel, all)
    });
    match action {
        (true, _) => {
            cancel(app);
        }
        (_, true) => place_all(app),
        _ => {}
    }
}

/// By the pointer: the next image's thumbnail and how many are left; the shape a click would fill
/// outlined, and while a drag is under way the box the image will take.
pub fn draw(app: &mut FigApp, painter: &egui::Painter) {
    let ctx = painter.ctx().clone();
    let Some(at) = ctx.input(|i| i.pointer.hover_pos()).filter(|p| app.canvas.rect.contains(*p)) else { return };
    let (thumb, aspect) = thumb(app, &ctx);
    let Some(q) = app.canvas.placing.as_ref() else { return };
    let (n, press, pdf) = (q.files.len(), q.press, q.files.front().is_some_and(is_pdf));
    let accent = crate::theme::canvas_accent(&ctx);
    match press.filter(|p| p.distance(at) > DRAG_PX) {
        // A PDF neither fills a shape nor takes a dragged size.
        _ if pdf => {}
        Some(from) => {
            painter.rect_stroke(drag_box(from, at, aspect), CornerRadius::ZERO, Stroke::new(1.0, accent), StrokeKind::Inside);
        }
        None => {
            if let Some(b) = shape_at(app, at).and_then(|id| app.session.doc().ok()?.world_bounds(id)) {
                let r = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
                painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.5, accent), StrokeKind::Outside);
            }
        }
    }
    let t = Tokens::get(&ctx);
    let corner = at + vec2(14.0, 14.0);
    let size = thumb.as_ref().map_or(vec2(THUMB_PX, THUMB_PX * 0.75), |tex| {
        let s = tex.size_vec2();
        s * (THUMB_PX / s.x.max(s.y).max(1.0))
    });
    let r = Rect::from_min_size(corner, size);
    match &thumb {
        Some(tex) => {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            painter.image(tex.id(), r, uv, Color32::WHITE);
        }
        None => {
            painter.rect_filled(r, CornerRadius::same(2), t.panel);
        }
    }
    painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, t.border_strong), StrokeKind::Outside);
    let badge = r.right_top();
    painter.circle_filled(badge, 9.0, accent);
    painter.text(badge, Align2::CENTER_CENTER, n.to_string(), semibold(10.0), t.accent_on);
}

/// The next image's proportions (width over height), once its thumbnail has read them.
#[cfg(test)]
pub(crate) fn next_aspect(app: &FigApp) -> Option<f32> {
    let q = app.canvas.placing.as_ref()?;
    match &q.thumb {
        Some((placed, Thumb::Made { aspect, .. })) if *placed == q.placed => *aspect,
        Some((placed, Thumb::Decoding { size, .. })) if *placed == q.placed => Some(aspect_of(*size)),
        _ => None,
    }
}

/// Keep the next image's thumbnail being made, its proportions unread, until the sender is dropped.
#[cfg(test)]
pub(crate) fn hold_thumbnail(app: &mut FigApp) -> mpsc::Sender<Option<Preview>> {
    let (tx, rx) = mpsc::channel();
    if let Some(q) = app.canvas.placing.as_mut() {
        q.thumb = Some((q.placed, Thumb::Making(rx)));
    }
    tx
}

/// The size of the next image's thumbnail picture, once made.
#[cfg(test)]
pub(crate) fn thumbnail_picture_size(app: &FigApp) -> Option<[usize; 2]> {
    let q = app.canvas.placing.as_ref()?;
    match &q.thumb {
        Some((placed, Thumb::Made { texture: Some(t), .. })) if *placed == q.placed => Some(t.size()),
        _ => None,
    }
}

/// The next image's thumbnail and proportions: started for it once, then `None` until made.
fn thumb(app: &mut FigApp, ctx: &egui::Context) -> (Option<egui::TextureHandle>, Option<f32>) {
    let Some(q) = app.canvas.placing.as_mut() else { return (None, None) };
    if q.thumb.as_ref().is_none_or(|(placed, _)| *placed != q.placed) {
        let Some(file) = q.files.front().cloned() else { return (None, None) };
        // A PDF has no picture to read: it shows the placeholder, its file left for the placing.
        let thumb = if is_pdf(&file) {
            Thumb::Made { texture: None, aspect: None }
        } else {
            // Its own cache key: a queued file isn't one of the document's images.
            let key = format!("place-queue/{}/{}", q.serial, q.placed);
            start_thumb(app.services.as_mut(), ctx, file, key)
        };
        q.thumb = Some((q.placed, thumb));
    }
    let Some((_, t)) = q.thumb.as_mut() else { return (None, None) };
    if let Thumb::Decoding { picture, size, file, key } = t {
        let waker = Waker::from(Arc::new(crate::RepaintWaker(ctx.clone())));
        let aspect = aspect_of(*size);
        *t = match picture.as_mut().poll(&mut TaskContext::from_waker(&waker)) {
            Poll::Pending => return (None, Some(aspect)),
            Poll::Ready(picture) => match picture.and_then(|(drawn, rgba)| decoded(drawn, &rgba, *size)) {
                Some(image) => Thumb::Made { texture: Some(texture(ctx, image)), aspect: Some(aspect) },
                None => make(ctx, std::mem::take(file), std::mem::take(key)),
            },
        };
    }
    if let Thumb::Making(rx) = t {
        *t = match rx.try_recv() {
            Ok(preview) => made(ctx, preview),
            Err(mpsc::TryRecvError::Empty) => return (None, None),
            Err(mpsc::TryRecvError::Disconnected) => made(ctx, None),
        };
    }
    match t {
        Thumb::Made { texture, aspect } => (texture.clone(), *aspect),
        Thumb::Making(_) | Thumb::Decoding { .. } => (None, None),
    }
}

/// Start the thumbnail of queued `file`: a file whose contents are at hand (the browser's) goes to
/// the platform's image decoder where there is one, without its EXIF segments, so the decoder
/// draws it as stored, as the document does; otherwise it is made as [`make`] makes it.
fn start_thumb(services: &mut dyn crate::Services, ctx: &egui::Context, file: Value, key: String) -> Thumb {
    if file["data"].is_string()
        && let Some(data) = file_bytes(&file).and_then(|b| figcraft_engine::cmd::create::image_to_place(b).ok())
        && data.width > 0
        && data.height > 0
        && let Some(bytes) = data.bytes()
        && let Some(picture) = services.picture_thumbnail(as_stored(&bytes), (THUMB_PX * ctx.pixels_per_point()).ceil() as u32)
    {
        return Thumb::Decoding { picture, size: [data.width, data.height], file, key };
    }
    make(ctx, file, key)
}

/// The size a picture `width` × `height` pixels is drawn at, at most `side` pixels on its longer
/// side: scaled to fit, each side rounded to whole pixels. A platform decoder draws a thumbnail
/// at this size ([`crate::Services::picture_thumbnail`]).
pub fn thumbnail_size(width: f64, height: f64, side: u32) -> [u32; 2] {
    let scale = (f64::from(side.max(1)) / width.max(height).max(1.0)).min(1.0);
    [(width * scale).round().max(1.0) as u32, (height * scale).round().max(1.0) as u32]
}

/// The proportions (width over height) of a picture [width, height] pixels large.
fn aspect_of([w, h]: [u32; 2]) -> f32 {
    w as f32 / h.max(1) as f32
}

/// A picture the platform decoded, as a texture's image: unless its pixels don't fill its size, or
/// it isn't the image `image` ([width, height]) at that size ([`thumbnail_size`]): drawn turned.
pub(crate) fn decoded(size: [usize; 2], rgba: &[u8], image: [u32; 2]) -> Option<egui::ColorImage> {
    let [w, h] = size;
    let fits = w > 0 && h > 0 && w.checked_mul(h).and_then(|n| n.checked_mul(4)) == Some(rgba.len());
    let long = u32::try_from(w.max(h)).ok()?;
    let shaped = thumbnail_size(f64::from(image[0]), f64::from(image[1]), long).map(|s| s as usize) == size;
    (fits && shaped).then(|| egui::ColorImage::from_rgba_unmultiplied(size, rgba))
}

/// JPEG `bytes` without their EXIF segments: the orientation in them is one FigCraft doesn't
/// apply ([`figcraft_format::keeps_stored_orientation`]), but another decoder may. Any other
/// image as it is.
pub(crate) fn as_stored(bytes: &[u8]) -> Vec<u8> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return bytes.to_vec();
    }
    let mut out = bytes[..2].to_vec();
    let mut at = 2;
    // The segments before the picture: a marker, then a length that counts itself.
    while let Some(&[0xFF, marker, hi, lo]) = bytes.get(at..at + 4)
        && !matches!(marker, 0xDA | 0xD9 | 0xFF)
    {
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        let Some(segment) = bytes.get(at..at + 2 + len).filter(|_| len >= 2) else { break };
        if !(marker == 0xE1 && segment[4..].starts_with(b"Exif\0")) {
            out.extend_from_slice(segment);
        }
        at += 2 + len;
    }
    out.extend_from_slice(&bytes[at..]);
    out
}

fn texture(ctx: &egui::Context, image: egui::ColorImage) -> egui::TextureHandle {
    ctx.load_texture("place-queue-thumb", image, egui::TextureOptions::LINEAR)
}

/// Start the thumbnail of queued `file` on a thread of its own; the window is woken once it's made.
#[cfg(not(target_arch = "wasm32"))]
fn make(ctx: &egui::Context, file: Value, key: String) -> Thumb {
    let (tx, rx) = mpsc::channel();
    let (wake, side) = (ctx.clone(), f64::from(THUMB_PX * ctx.pixels_per_point()));
    let work = move || {
        let _ = tx.send(preview(&file, &key, side, u64::MAX));
        wake.request_repaint();
    };
    match std::thread::Builder::new().name("figcraft-place-thumb".into()).stack_size(figcraft_render::RENDER_STACK).spawn(work) {
        Ok(_) => Thumb::Making(rx),
        Err(_) => made(ctx, None),
    }
}

/// The browser has no threads to spare: what its own decoder couldn't draw ([`start_thumb`]) is
/// made here from contents already read, and only for a picture small enough to decode in a
/// frame; a larger one shows its proportions without a picture.
#[cfg(target_arch = "wasm32")]
fn make(ctx: &egui::Context, file: Value, key: String) -> Thumb {
    /// The most pixels a browser thumbnail decodes (about two megapixels).
    const BROWSER_THUMB_PIXELS: u64 = 2_000_000;
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(preview(&file, &key, f64::from(THUMB_PX * ctx.pixels_per_point()), BROWSER_THUMB_PIXELS));
    Thumb::Making(rx)
}

fn made(ctx: &egui::Context, preview: Option<Preview>) -> Thumb {
    let aspect = preview.as_ref().map(|p| p.aspect);
    let texture = preview.and_then(|p| p.image).map(|img| texture(ctx, img));
    Thumb::Made { texture, aspect }
}

/// Queued `file`'s picture at most `side` pixels across, decoded only when it has no more than
/// `max_pixels`, and its proportions. Both come from the image as the import keeps it
/// ([`figcraft_engine::cmd::create::image_to_place`]), so a preview has the placed image's shape.
fn preview(file: &Value, key: &str, side: f64, max_pixels: u64) -> Option<Preview> {
    let data = figcraft_engine::cmd::create::image_to_place(file_bytes(file)?).ok().filter(|d| d.width > 0 && d.height > 0)?;
    let aspect = aspect_of([data.width, data.height]);
    let image = (u64::from(data.width) * u64::from(data.height) <= max_pixels)
        .then(|| {
            let profile = figcraft_color::ColorProfile::Srgb;
            figcraft_render::images::shown(key, Some(&data), &figcraft_color::ImageFilters::default(), profile, side)
                .map(|pix| crate::render_worker::screen_image(&pix, profile))
        })
        .flatten();
    Some(Preview { image, aspect })
}

/// A queued file's contents: its `data`, or the file at its `path`, read as an import reads an
/// image (no larger than a document takes one, and only a regular file).
fn file_bytes(file: &Value) -> Option<Vec<u8>> {
    use base64::Engine as _;
    match (file["data"].as_str(), file["path"].as_str()) {
        (Some(data), _) => base64::engine::general_purpose::STANDARD.decode(data.split_once(',').map_or(data, |(_, b)| b).trim()).ok(),
        (None, Some(path)) => figcraft_engine::file_access::read_capped(path, figcraft_doc::ImageData::MAX_BYTES).ok(),
        _ => None,
    }
}
