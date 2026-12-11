//! Several images picked with Place image wait in a placement queue: each click on the canvas
//! places the next one there, a drag places it as wide as the drag, and a click on a shape makes it
//! that shape's fill. The pointer carries the next image's thumbnail and how many are left; Escape
//! drops the rest, and Place all places them all side by side in one step (`file.import {files}`).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Stroke, StrokeKind, vec2};
use figcraft_doc::NodeId;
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
    /// The next image's thumbnail (`None`: it can't be shown), and how many were placed when it
    /// was made: it is the next image's while that count holds.
    thumb: Option<(usize, Option<egui::TextureHandle>)>,
    placed: usize,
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

/// Place the next image for a press at `from` let go at `to` (screen points).
fn place_next(app: &mut FigApp, from: Pos2, to: Pos2) {
    let (a, b) = (app.to_page(from), app.to_page(to));
    let target = shape_at(app, from);
    let Some(q) = app.canvas.placing.as_mut() else { return };
    let Some(mut file) = q.files.pop_front() else { return };
    q.placed += 1;
    if from.distance(to) > DRAG_PX {
        file["x"] = json!(a.x.min(b.x));
        file["y"] = json!(a.y.min(b.y));
        file["width"] = json!((b.x - a.x).abs().max(1.0));
    } else if let Some(shape) = target {
        file["target"] = json!(shape);
    } else {
        file["x"] = json!(a.x);
        file["y"] = json!(a.y);
    }
    if q.files.is_empty() {
        app.canvas.placing = None;
    }
    app.run_user("file.import", file);
}

/// The shape under `at` (screen) that a click fills with the next image.
fn shape_at(app: &FigApp, at: Pos2) -> Option<NodeId> {
    let ds = app.session.ds().ok()?;
    let id = app.session.hit_pick(&ds.doc, ds.page, app.to_page(at), 2.0 / ds.view.zoom.max(1e-6), true)?;
    let kind = &ds.doc.node(id)?.kind;
    (kind.is_shape() && !matches!(kind, figcraft_doc::NodeKind::Line)).then_some(id)
}

/// Place every image still waiting, side by side in the middle of the view, in one step.
pub(crate) fn place_all(app: &mut FigApp) {
    let Some(q) = app.canvas.placing.take() else { return };
    app.run_user("file.import", json!({"files": Vec::from(q.files)}));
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
/// outlined, and a drag's area while one is under way.
pub fn draw(app: &mut FigApp, painter: &egui::Painter) {
    let ctx = painter.ctx().clone();
    let Some(at) = ctx.input(|i| i.pointer.hover_pos()).filter(|p| app.canvas.rect.contains(*p)) else { return };
    let thumb = thumb(app, &ctx);
    let Some(q) = app.canvas.placing.as_ref() else { return };
    let (n, press) = (q.files.len(), q.press);
    let accent = crate::theme::canvas_accent(&ctx);
    match press.filter(|p| p.distance(at) > DRAG_PX) {
        Some(from) => {
            painter.rect_stroke(Rect::from_two_pos(from, at), CornerRadius::ZERO, Stroke::new(1.0, accent), StrokeKind::Inside);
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

/// The next image's thumbnail, made once for it.
fn thumb(app: &mut FigApp, ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let q = app.canvas.placing.as_mut()?;
    if let Some((placed, tex)) = &q.thumb
        && *placed == q.placed
    {
        return tex.clone();
    }
    let side = f64::from(THUMB_PX * ctx.pixels_per_point());
    let tex = q.files.front().and_then(file_bytes).and_then(|bytes| {
        let (w, h) = figcraft_render::images::dimensions(&bytes)?;
        let data = figcraft_doc::ImageData::new(Arc::new(bytes), w, h);
        // Its own cache key: a queued file isn't one of the document's images.
        let key = format!("place-queue/{}/{}", q.serial, q.placed);
        let profile = figcraft_color::ColorProfile::Srgb;
        let pix = figcraft_render::images::shown(&key, Some(&data), &figcraft_color::ImageFilters::default(), profile, side)?;
        Some(ctx.load_texture("place-queue-thumb", crate::render_worker::screen_image(&pix, profile), egui::TextureOptions::LINEAR))
    });
    q.thumb = Some((q.placed, tex.clone()));
    tex
}

/// A queued file's contents: its `data`, or the file at its `path`.
fn file_bytes(file: &Value) -> Option<Vec<u8>> {
    use base64::Engine as _;
    match (file["data"].as_str(), file["path"].as_str()) {
        (Some(data), _) => base64::engine::general_purpose::STANDARD.decode(data).ok(),
        (None, Some(path)) => std::fs::read(path).ok(),
        _ => None,
    }
}
