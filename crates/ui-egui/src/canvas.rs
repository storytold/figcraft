//! The canvas: the rendered page plus selection, hover, guides, labels and text-editing overlays.

use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::Preedit;
use figcraft_engine::tools::{PointerEvent, PointerKind, ToolId, selection_box, selection_frame};
use figcraft_geom::Point;
use serde_json::json;

use crate::FigApp;
use crate::i18n::{tr, trf, trn};
use crate::render_worker::{Done, Job, Worker};
use crate::theme::{COMPONENT, Tokens, doc_c32, regular, semibold};

/// A canvas texture registered with egui: its generation, egui's id, its size and the filter it
/// was registered with.
#[cfg(not(target_arch = "wasm32"))]
type GpuTexture = (u64, egui::TextureId, (u32, u32), wgpu::FilterMode);

/// A cached eyedropper hover sample: (file uid, page, sub-pixel x, sub-pixel y, dark, doc revision,
/// zoom bits) and its colour.
#[cfg(not(target_arch = "wasm32"))]
type HoverSample = ((u64, NodeId, i64, i64, bool, u64, u64), Color32);

mod autopan;
mod background;
mod builder;
mod drag_sprite;
mod grid_clip;
pub(crate) mod input;
pub(crate) use input::release_fields_for_press;
mod outline;
pub(crate) mod overlays;
pub(crate) mod reflow;
mod render;
mod rulers;

#[cfg(test)]
use builder::clean_poly;
use input::input;
pub use input::open_context_menu;
pub(crate) use outline::{TextOnScreen, node_quad};
use overlays::{accent, overlays};
use render::{JobKey, request_render, shows};
pub(crate) use rulers::RULER;
pub use rulers::fmt;
pub(crate) use rulers::{status_badge, status_label};
pub mod board_bar;
pub mod board_connect;
pub mod board_facilitate;
pub mod board_fit;
pub mod board_mention;
pub mod comments;
pub(crate) mod crop_bar;
pub mod cursors;
pub mod frame_add;
pub mod frame_labels;
pub mod frame_stats;
pub mod guides;
pub mod handles;
pub(crate) mod ink_bar;
pub mod live_text;
pub mod measure_overlay;
pub mod mind_handles;
pub mod place_queue;
pub mod proto_canvas;
pub mod render_worker;
pub(crate) mod selection_spacing;
pub mod stamp_wheel;
pub mod variant_add;
pub mod widget_bar;

pub struct CanvasState {
    pub rect: Rect,
    /// The window's content rect at the last pass: a canvas that changes inside the same window
    /// changed with the panels around it.
    window: Rect,
    /// The file ([`figcraft_engine::DocState::uid`]) and page drawn at the last pass.
    shown: Option<(u64, NodeId)>,
    texture: Option<egui::TextureHandle>,
    tex_pixels: Option<Arc<egui::ColorImage>>,
    /// The window's wgpu state, for showing the GPU canvas's texture (desktop).
    #[cfg(not(target_arch = "wasm32"))]
    pub render_state: Option<egui_wgpu::RenderState>,
    /// The texture the GPU canvas drew the last frame into; shown instead of `texture` when set.
    #[cfg(not(target_arch = "wasm32"))]
    gpu_tex: Option<egui::TextureId>,
    /// The part of that texture the frame fills (`[0, 0, 1, 1]` for a full frame; an interaction
    /// preview fills the canvas's top-left part).
    #[cfg(not(target_arch = "wasm32"))]
    gpu_uv: [f32; 4],
    /// Whether this canvas put the process-wide displayed slot on a GPU texture it shows
    /// ([`figcraft_gpu::canvas::note_displayed`]). Only the window that noted it may clear it: the
    /// slot is shared by every window, and a detached window (whose own canvas shows nothing on the
    /// GPU) must not clear the main window's, or the main worker would overwrite pixels still on
    /// screen.
    #[cfg(not(target_arch = "wasm32"))]
    gpu_displayed: bool,
    /// The last eyedropper hover sample on a GPU page, by (file, page, sub-pixel x, sub-pixel y,
    /// dark) and the colour it found: the one-pixel CPU render is cached so a still pointer doesn't
    /// re-render the page every frame.
    #[cfg(not(target_arch = "wasm32"))]
    hover_sample: Option<HoverSample>,
    /// The textures registered with egui, by canvas buffer.
    #[cfg(not(target_arch = "wasm32"))]
    gpu_ids: [Option<GpuTexture>; 2],
    tex_view: Option<figcraft_render::View>,
    /// The file ([`figcraft_engine::DocState::uid`]) and page the texture shows: it is drawn only
    /// on them.
    tex_of: Option<(u64, NodeId)>,
    /// The texture is a coarse preview (see [`crate::render_worker`]).
    pub tex_coarse: bool,
    /// The texture leaves out layers ([`crate::render_worker::Done::skipped`]): it is not kept as the page's image.
    tex_skipped: bool,
    /// The request the texture answers ([`crate::render_worker::Done::seq`]).
    tex_seq: u64,
    /// The drawn highlighter is separate from the stable texture and the page cache.
    highlighter: Option<HighlighterTexture>,
    /// Which of the worker's images the texture holds ([`render_worker::Done::frame`]), when it
    /// is one of them: what the next render may hand over patches of.
    tex_frame: Option<u64>,
    /// The refined image shown before a coarse preview replaced it: drawn over the preview where
    /// it is sharper (after a zoom out it covers the middle of the view at a finer scale), until
    /// the refined image of the new view comes.
    sharp: Option<(egui::TextureHandle, figcraft_render::View)>,
    /// Refined images of the files and pages shown before, newest first: switching back to one
    /// shows its image at once while it renders again, instead of a blank canvas (and, where
    /// renders are slow, a coarse preview).
    kept: Vec<Kept>,
    /// The coarse image of the area around the view ([`render_worker::Surround`]), shown where
    /// the texture doesn't reach, and the file and page it is of.
    surround: Option<(egui::TextureHandle, figcraft_render::View, (u64, NodeId))>,
    submitted: Option<JobKey>,
    /// When the last render was asked for (a preview is sharpened only once nothing has been
    /// asked for for [`crate::render_worker::GPU_REFINE_AFTER_MS`]).
    last_submitted: Option<web_time::Instant>,
    /// The key a sharp frame was asked for over a preview (so it is asked for once).
    refined: Option<JobKey>,
    /// The dragged layers drawn from a texture of their own while the base render stays put
    /// ([`drag_sprite`]), and the gesture (its start document, held weakly) that can't have one.
    sprite: Option<drag_sprite::Sprite>,
    sprite_declined: Option<std::sync::Weak<figcraft_doc::Document>>,
    /// Children of an auto layout frame a drag rearranges, drawn gliding to their new places ([`reflow`]).
    pub(crate) reflow: reflow::Reflow,
    /// The view of the last render asked for.
    want_view: Option<figcraft_render::View>,
    /// What the last canvas render had to do (shown by `ui.inspect`).
    pub render_work: Option<figcraft_render::Work>,
    /// From asking for a render to its preview, and its refined image, handed to egui as the
    /// canvas texture (ms; the texture is uploaded when that frame is painted).
    pub preview_latency_ms: Option<f64>,
    pub refine_latency_ms: Option<f64>,
    /// The share of the canvas no render covered last frame: the page background showed there.
    pub uncovered: f32,
    dragging: bool,
    /// A press on the layer's resize handles while its image fill's crop handles show is held: the
    /// tool resizes the layer with Cmd/Ctrl, cropping it, and the colour picker stays open (#3347).
    crop_resize: bool,
    space_pan: bool,
    /// Space held while layers are being moved: they keep their parent (it doesn't pan).
    space_keep: bool,
    middle_pan: Option<(Pos2, f64, f64)>,
    /// The zoom tool (Z held): zooming out (Alt) or in, and where its drag started.
    zoom_tool: Option<bool>,
    zoom_drag: Option<Pos2>,
    /// The stamp wheel, while it is open (Y held on a board).
    pub wheel: Option<stamp_wheel::Wheel>,
    /// An emote clicked on the wheel, streaming from the pointer while its button stays down.
    pub emote_stream: Option<stamp_wheel::Stream>,
    /// Images picked to place one at a time, while some wait ([`place_queue`]).
    pub placing: Option<place_queue::Queue>,
    pub last_pointer: Option<Point>,
    /// The real pointer was over the canvas last frame (leaving it clears what it hovered).
    hovering: bool,
    /// The hover last sent to the tools and the state it was found in ([`input::HoverKey`]): the
    /// frames egui draws after a pointer move carry no new input, and would find the same again.
    last_hover: Option<input::HoverKey>,
    /// What the pointer shows over the canvas (`ui.inspect`); none while it is elsewhere or
    /// something on the canvas with a cursor of its own has it (a ruler guide, a gradient handle).
    pub cursor: Option<crate::cursors::Shown>,
    preedit: Option<PreeditView>,
    /// An empty widget field being edited, drawn with its placeholder: the document and text it
    /// was built from, and what it shows.
    placeholder: Option<(Arc<Document>, NodeId, Arc<Document>)>,
    /// The pen pressure last reported during the current press (pen and stylus touches; the
    /// winit backends and browsers that report it).
    pressure: Option<f32>,
    /// The pen pressure the shell read from this frame's pointer events, which egui's events don't
    /// carry (a browser's `PointerEvent.pressure`, [`CanvasState::set_pen_pressure`]).
    pen_force: Option<f32>,
    /// The latest scroll came from a mouse wheel rather than a trackpad (Scroll wheel zoom).
    wheel_is_mouse: bool,
    /// Since when (egui time) a vector edit click that added a point waits to be known as a click
    /// ([`figcraft_engine::Session::click_pending`]).
    click_pending_since: Option<f64>,
}

#[cfg(test)]
impl CanvasState {
    /// Stand in for a finished render of request `seq` going on screen.
    pub(crate) fn set_tex_seq(&mut self, seq: u64) {
        self.tex_seq = seq;
    }

    /// The layers the last submitted canvas job leaves out.
    pub(crate) fn submitted_skip(&self) -> Option<&[NodeId]> {
        self.submitted.as_ref().map(|k| k.skip.as_slice())
    }

    /// The address of the document the last submitted canvas job renders.
    pub(crate) fn submitted_doc(&self) -> Option<usize> {
        self.submitted.as_ref().map(|k| k.doc)
    }

    /// Whether the canvas shows a finished render that leaves no layer out.
    pub(crate) fn shows_whole_render(&self) -> bool {
        self.texture.is_some() && !self.tex_skipped
    }

    /// The file and page the texture shows.
    pub(crate) fn tex_of(&self) -> Option<(u64, NodeId)> {
        self.tex_of
    }

    /// A page or tab switch to `shown`, as the canvas does on a frame.
    pub(crate) fn switch_to(&mut self, shown: (u64, NodeId)) {
        self.switch_texture(Some(shown), |_| true);
    }

    /// Whether an image of `of` is kept for a switch back to it.
    pub(crate) fn keeps(&self, of: (u64, NodeId)) -> bool {
        self.kept.iter().any(|k| k.of == of)
    }

    /// Whether the canvas holds a texture.
    pub(crate) fn has_texture(&self) -> bool {
        self.texture.is_some()
    }

    /// Where the drag sprite shows on screen (at one pixel per point), if there is one.
    pub(crate) fn sprite_rect(&self, app: &FigApp) -> Option<Rect> {
        drag_sprite::screen_rect(app, 1.0)
    }

    /// The shift the drag sprite's texture shows its layers at, when it is rendered again as it moves.
    pub(crate) fn sprite_shown_shift(&self, app: &FigApp) -> Option<(f64, f64)> {
        drag_sprite::shown_shift(app)
    }
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            rect: Rect::NOTHING,
            window: Rect::NOTHING,
            shown: None,
            texture: None,
            tex_pixels: None,
            #[cfg(not(target_arch = "wasm32"))]
            render_state: None,
            #[cfg(not(target_arch = "wasm32"))]
            gpu_tex: None,
            #[cfg(not(target_arch = "wasm32"))]
            gpu_uv: [0.0, 0.0, 1.0, 1.0],
            #[cfg(not(target_arch = "wasm32"))]
            gpu_displayed: false,
            #[cfg(not(target_arch = "wasm32"))]
            hover_sample: None,
            #[cfg(not(target_arch = "wasm32"))]
            gpu_ids: [None, None],
            tex_view: None,
            tex_of: None,
            tex_coarse: false,
            tex_skipped: false,
            tex_seq: 0,
            highlighter: None,
            tex_frame: None,
            sharp: None,
            kept: Vec::new(),
            surround: None,
            submitted: None,
            last_submitted: None,
            refined: None,
            sprite: None,
            sprite_declined: None,
            reflow: reflow::Reflow::default(),
            want_view: None,
            render_work: None,
            preview_latency_ms: None,
            refine_latency_ms: None,
            uncovered: 0.0,
            dragging: false,
            crop_resize: false,
            space_pan: false,
            space_keep: false,
            middle_pan: None,
            cursor: None,
            zoom_tool: None,
            wheel: None,
            emote_stream: None,
            placing: None,
            zoom_drag: None,
            last_pointer: None,
            hovering: false,
            last_hover: None,
            preedit: None,
            placeholder: None,
            pressure: None,
            pen_force: None,
            wheel_is_mouse: false,
            click_pending_since: None,
        }
    }
}

/// At most this many images of files and pages not shown are kept (each is a canvas-sized texture).
const KEPT: usize = 4;

/// A refined canvas image of a file and page not shown now ([`CanvasState::kept`]).
struct Kept {
    texture: egui::TextureHandle,
    view: figcraft_render::View,
    of: (u64, NodeId),
    seq: u64,
}

struct HighlighterTexture {
    texture: egui::TextureHandle,
    view: figcraft_render::View,
    of: (u64, NodeId),
    generation: u64,
    coarse: bool,
    seq: u64,
}

/// `part` put on `image` at (x, y) `at`, as [`egui::TextureHandle::set_partial`] puts it on the
/// texture; rows that don't lie in the image are left out.
fn put_patch(image: &mut egui::ColorImage, at: [usize; 2], part: &egui::ColorImage) {
    let (w, [x, y]) = (image.size[0], at);
    for (r, row) in part.pixels.chunks(part.size[0].max(1)).enumerate() {
        let start = (y + r) * w + x;
        if x + row.len() <= w
            && let Some(into) = image.pixels.get_mut(start..start + row.len())
        {
            into.copy_from_slice(row);
        }
    }
}

impl CanvasState {
    /// The pressure (0–1) of a pen in the pointer events of the frame about to draw, for a shell
    /// that reads it where egui's events don't carry it (the browser's pointer events); `None` when
    /// no pen pressed this frame. Set it every frame: it counts for that frame only. A touch force
    /// in the same frame wins, so a stylus sending both is counted once. Zero is a pen pressed as
    /// lightly as it senses (the stroke tapers to a hairline); a negative value, or one that is not
    /// a number, reports none.
    pub fn set_pen_pressure(&mut self, force: Option<f32>) {
        self.pen_force = force.filter(|f| f.is_finite() && *f >= 0.0).map(|f| f.min(1.0));
    }

    /// The render request the texture answers: it changes each time a newer image goes on screen.
    pub(crate) fn tex_seq(&self) -> u64 {
        self.tex_seq
    }

    fn requested_highlighter(&self) -> Option<u64> {
        self.submitted.as_ref().and_then(|job| job.highlighter_generation)
    }

    fn shown_highlighter(&self) -> Option<&HighlighterTexture> {
        self.highlighter.as_ref().filter(|preview| Some(preview.generation) == self.requested_highlighter())
    }

    fn shown_texture(&self, shown: Option<(u64, NodeId)>) -> Option<(&egui::TextureHandle, &figcraft_render::View)> {
        let shown = shown?;
        if let Some(preview) = self.shown_highlighter().filter(|preview| preview.of == shown) {
            return Some((&preview.texture, &preview.view));
        }
        (self.tex_of == Some(shown)).then(|| self.texture.as_ref().zip(self.tex_view.as_ref())).flatten()
    }

    pub(crate) fn shown_coarse(&self) -> bool {
        self.shown_highlighter().map_or(self.tex_coarse, |preview| preview.coarse)
    }

    /// When the file or page shown is no longer the one the texture is of, set the texture aside
    /// (if refined) and bring back the image kept for `shown`, if any. Images of files that are no
    /// longer open (`open` says which are) are dropped every frame, not only on a switch: a
    /// background tab can close while the file shown stays the same.
    fn switch_texture(&mut self, shown: Option<(u64, NodeId)>, open: impl Fn(u64) -> bool) {
        if self.highlighter.as_ref().is_some_and(|preview| Some(preview.generation) != self.requested_highlighter() || Some(preview.of) != shown) {
            self.highlighter = None;
        }
        if shown.is_some() && self.tex_of != shown {
            let back = self.kept.iter().position(|k| Some(k.of) == shown).map(|i| self.kept.remove(i));
            self.tex_pixels = None;
            let (texture, view, of) = (self.texture.take(), self.tex_view.take(), self.tex_of.take());
            // An image without the dragged layers isn't the page's complete one: not kept.
            if let (Some(texture), Some(view), Some(of), false, false) = (texture, view, of, self.tex_coarse, self.tex_skipped) {
                self.kept.insert(0, Kept { texture, view, of, seq: self.tex_seq });
            }
            self.tex_coarse = false;
            self.sharp = None;
            // The worker's image is of the other file or page: this texture is none of its. The GPU
            // canvas's texture is of the other page too — the painter prefers it over the CPU image
            // whenever `tex_of` matches, so clear it or the previous page's GPU pixels would show.
            self.tex_frame = None;
            self.tex_skipped = false;
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.gpu_tex = None;
                self.gpu_uv = [0.0, 0.0, 1.0, 1.0];
                if self.gpu_displayed {
                    figcraft_gpu::canvas::clear_displayed();
                    self.gpu_displayed = false;
                }
            }
            if let Some(k) = back {
                (self.texture, self.tex_view, self.tex_of, self.tex_seq) = (Some(k.texture), Some(k.view), Some(k.of), k.seq);
            }
        }
        self.drop_closed(open);
        self.kept.truncate(KEPT);
    }

    /// Drop the kept images of files that are no longer open (`open` says which are). Home calls
    /// this too: the canvas isn't shown there, and closing the last file leads to it.
    pub(crate) fn drop_closed(&mut self, open: impl Fn(u64) -> bool) {
        self.kept.retain(|k| open(k.of.0));
    }

    /// Show a finished render. A coarse preview over a refined image sets that image aside
    /// ([`Self::sharp`]) on a texture of its own; a refined image drops it.
    fn take_render(&mut self, ctx: &egui::Context, done: render_worker::Done, filter: egui::TextureOptions) {
        if !done.coarse {
            self.sharp = None;
        } else if !self.tex_coarse
            && let (Some(texture), Some(view)) = (self.texture.take(), self.tex_view.clone())
        {
            self.sharp = Some((texture, view));
        }
        // A CPU frame is the texture now: the GPU canvas's is stale.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.gpu_tex = None;
            self.gpu_uv = [0.0, 0.0, 1.0, 1.0];
            // The GPU buffers are not on screen any more: free them to be drawn into again — but
            // only if this window put the shared slot on a GPU texture (another window may still).
            if self.gpu_displayed {
                figcraft_gpu::canvas::clear_displayed();
                self.gpu_displayed = false;
            }
        }
        self.take_pixels(ctx, done.image, filter);
        self.tex_frame = (done.frame != 0 && !done.coarse).then_some(done.frame);
        self.tex_view = Some(done.view);
        self.tex_of = Some((done.uid, done.page));
        self.tex_coarse = done.coarse;
        self.tex_skipped = done.skipped;
        self.tex_seq = done.seq;
    }

    /// The refined image to draw over the coarse preview shown, when it is sharper than that.
    fn sharper(&self) -> Option<&(egui::TextureHandle, figcraft_render::View)> {
        let preview = self.tex_view.as_ref().filter(|_| self.tex_coarse)?;
        self.sharp.as_ref().filter(|(_, v)| v.scale > preview.scale)
    }

    /// Drop the CPU image the canvas kept (`tex_pixels`), so a GPU frame on screen is not read as
    /// the old CPU image's pixels: the eyedropper's hover swatch, and `pixel_under`, would otherwise
    /// give the previous frame's colours through the new view. The GPU texture stays the shown one.
    fn clear_cpu_texture(&mut self) {
        self.texture = None;
        self.tex_pixels = None;
        self.tex_skipped = false;
        self.tex_frame = None;
    }

    /// Put a finished render's pixels on the texture, and on the copy kept of it
    /// ([`Self::pixel_under`] reads that, so the colour it gives is the one shown).
    fn take_pixels(&mut self, ctx: &egui::Context, pixels: render_worker::Pixels, filter: egui::TextureOptions) {
        match pixels {
            render_worker::Pixels::Whole(image) => {
                let image = Arc::new(image);
                match &mut self.texture {
                    Some(t) => t.set(Arc::clone(&image), filter),
                    None => self.texture = Some(ctx.load_texture("figcraft-canvas", Arc::clone(&image), filter)),
                }
                self.tex_pixels = Some(image);
            }
            // Patches of the image the texture holds (the worker was told which).
            render_worker::Pixels::Patches(parts) => {
                let Some(t) = &mut self.texture else { return };
                for (at, part) in parts {
                    if let Some(kept) = &mut self.tex_pixels {
                        put_patch(Arc::make_mut(kept), at, &part);
                    }
                    t.set_partial(at, part, filter);
                }
            }
        }
    }

    pub(crate) fn pixel_under(&self, p: Point, of: Option<(u64, NodeId)>, page: Color32) -> Option<Color32> {
        let (image, v) = (self.tex_pixels.as_ref()?, self.tex_view.as_ref()?);
        if of.is_none() || self.tex_of != of {
            return None;
        }
        let x = ((p.x - v.origin.0) * v.scale).floor();
        let y = ((p.y - v.origin.1) * v.scale).floor();
        let [w, h] = image.size;
        if !(x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64) {
            return None;
        }
        let c = *image.pixels.get(y as usize * w + x as usize)?;
        let under = 255 - u16::from(c.a());
        let over = |a: u8, b: u8| (u16::from(a) + (u16::from(b) * under + 127) / 255).min(255) as u8;
        Some(Color32::from_rgb(over(c.r(), page.r()), over(c.g(), page.g()), over(c.b(), page.b())))
    }
}

/// What the canvas shows while an IME composition is in progress: the document with the
/// composition inserted at the caret (the real document only gets it on commit).
pub struct PreeditView {
    /// The document, composition and caret it was built from.
    key: (Arc<Document>, Preedit, usize),
    pub doc: Arc<Document>,
    /// The composition's char range, and the IME cursor, in `doc`'s edited text.
    pub range: (usize, usize),
    pub cursor: usize,
}

impl FigApp {
    fn preedit_key(&self) -> Option<(Arc<Document>, Preedit, usize)> {
        let ds = self.session.ds().ok()?;
        let te = ds.text_edit.as_ref()?;
        Some((ds.doc.clone(), te.preedit.clone()?, te.caret))
    }

    /// Rebuild the composition view when the document or composition changed.
    pub fn sync_preedit(&mut self) {
        if self.preedit_view().is_some() {
            return;
        }
        self.canvas.preedit = self.preedit_key().and_then(|key| {
            let (doc, range, cursor) = figcraft_engine::textedit::preedit_doc(&self.session)?;
            Some(PreeditView { key, doc: Arc::new(doc), range, cursor })
        });
    }

    /// The composition view, when it matches the current state.
    pub fn preedit_view(&self) -> Option<&PreeditView> {
        let p = self.canvas.preedit.as_ref()?;
        let (doc, pe, caret) = self.preedit_key()?;
        (Arc::ptr_eq(&p.key.0, &doc) && p.key.1 == pe && p.key.2 == caret).then_some(p)
    }

    /// Rebuild the view of an empty widget field being edited, with its placeholder drawn, when
    /// the document or the edited text changed.
    pub fn sync_placeholder(&mut self) {
        if self.placeholder_view().is_some() {
            return;
        }
        let key = self.session.ds().ok().and_then(|ds| Some((ds.doc.clone(), ds.text_edit.as_ref()?.id)));
        self.canvas.placeholder = key.and_then(|(doc, id)| Some((doc, id, Arc::new(figcraft_engine::textedit::placeholder_doc(&self.session)?))));
    }

    /// The view of the empty widget field being edited, when it matches the current state.
    fn placeholder_view(&self) -> Option<Arc<Document>> {
        let (doc, id, shown) = self.canvas.placeholder.as_ref()?;
        let ds = self.session.ds().ok()?;
        let te = ds.text_edit.as_ref()?;
        (Arc::ptr_eq(doc, &ds.doc) && *id == te.id && te.preedit.is_none()).then(|| shown.clone())
    }

    pub(crate) fn canvas_document(&self, ds: &figcraft_engine::DocState) -> (Arc<Document>, Option<u64>) {
        if let Some(preedit) = self.preedit_view() {
            (preedit.doc.clone(), None)
        } else if let Some(doc) = self.placeholder_view() {
            // An empty widget field being edited still shows its placeholder.
            (doc, None)
        } else if let Some((doc, generation)) = self.session.highlighter_preview_doc() {
            (doc, Some(generation))
        } else if let Some(doc) = crate::widgets::video_fill::canvas_doc(self, &ds.doc) {
            // The fill picker previews a video on a copy of the document.
            (doc, None)
        } else {
            (ds.doc.clone(), None)
        }
    }

    /// Motion's page at the playhead, which the renderer draws instead of
    /// [`Self::canvas_document`], with the fill picker's video preview shown on it too.
    pub(crate) fn render_preview(&mut self) -> Option<Arc<Document>> {
        let motion = self.preview_document()?;
        Some(crate::widgets::video_fill::over_motion(self, motion))
    }
}

impl FigApp {
    /// The colour under `p` for the eyedropper's hover swatch. On a page the GPU canvas drew there
    /// is no CPU image kept ([`CanvasState::clear_cpu_texture`] dropped it), so sample the colour
    /// the same way the eyedropper *picks* it — one screen pixel rendered on the CPU (see
    /// `CanvasTool::eyedrop`) — instead of showing no swatch at all on GPU pages.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn pixel_under_live(&mut self, p: Point, page_color: Color32, dark_sections: bool) -> Option<Color32> {
        let ds = self.session.ds().ok()?;
        let of = Some((ds.uid, ds.page));
        if let Some(c) = self.canvas.pixel_under(p, of, page_color) {
            return Some(c);
        }
        // The one-pixel CPU render scans the document (and can run effects) on every paint, and the
        // hover swatch is asked for each frame: cache it so a still pointer costs one lookup. The
        // key carries the document revision and zoom too — an edit under a still pointer, or a zoom
        // anchored there, moves the sampled pixel — so the swatch never shows a colour the next
        // click wouldn't.
        let sub = ((p.x * 64.0) as i64, (p.y * 64.0) as i64);
        let key = (ds.uid, ds.page, sub.0, sub.1, dark_sections, ds.revision, ds.view.zoom.to_bits());
        if self.canvas.hover_sample.as_ref().is_some_and(|(k, _)| *k == key) {
            return self.canvas.hover_sample.as_ref().map(|(_, c)| *c);
        }
        let zoom = ds.view.zoom.max(0.01);
        let view = figcraft_render::View { origin: (p.x - 0.5 / zoom, p.y - 0.5 / zoom), scale: zoom, width: 1, height: 1 };
        // As the canvas draws a section (the theme its tones follow) and magnified images their
        // pixels, so the swatch shows the colour actually on screen, not one drawn under another
        // theme.
        let opts = figcraft_render::Options { magnified_image_pixels: true, dark_sections, ..Default::default() };
        let pix = figcraft_render::render_view(&ds.doc, ds.page, &view, &opts)?;
        let rgba = figcraft_render::to_rgba8(&pix);
        let c = Color32::from_rgb(*rgba.first()?, *rgba.get(1)?, *rgba.get(2)?);
        self.canvas.hover_sample = Some((key, c));
        Some(c)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn pixel_under_live(&self, p: Point, page_color: Color32, _dark_sections: bool) -> Option<Color32> {
        self.canvas.pixel_under(p, self.session.ds().ok().map(|ds| (ds.uid, ds.page)), page_color)
    }

    /// Page → screen (logical points).
    pub fn to_screen(&self, x: f64, y: f64) -> Pos2 {
        let Ok(ds) = self.session.ds() else { return Pos2::ZERO };
        let (sx, sy) = ds.view.page_to_screen(x, y);
        pos2(self.canvas.rect.min.x + sx as f32, self.canvas.rect.min.y + sy as f32)
    }
    pub fn to_page(&self, p: Pos2) -> Point {
        let Ok(ds) = self.session.ds() else { return Point::ZERO };
        let (x, y) = ds.view.screen_to_page(f64::from(p.x - self.canvas.rect.min.x), f64::from(p.y - self.canvas.rect.min.y));
        Point::new(x, y)
    }
}

fn pointer_event(app: &FigApp, kind: PointerKind, pos: Pos2, m: &egui::Modifiers) -> PointerEvent {
    let p = app.to_page(pos);
    let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0);
    PointerEvent {
        kind,
        x: p.x,
        y: p.y,
        sx: f64::from(pos.x),
        sy: f64::from(pos.y),
        // Resizing the layer in crop mode keeps the aspect ratio chosen in its bar.
        shift: m.shift || (app.canvas.crop_resize && app.ui.crop.is_some() && app.ui.crop_ratio.is_some()),
        alt: m.alt,
        // Crop mode, or a resize of the layer under a Crop image fill open in the colour picker
        // (#3347): resizing the layer crops it, as Cmd/Ctrl-resizing does (not while its points
        // are being edited, where Cmd/Ctrl bends a segment). Other presses with the picker open
        // keep the modifiers held.
        cmd: m.command || ((app.ui.crop.is_some() || app.canvas.crop_resize) && app.session.ds().is_ok_and(|d| d.vector_edit.is_none())),
        ctrl: m.ctrl,
        space: app.canvas.space_keep,
        zoom,
        pressure: app.canvas.pressure,
    }
}

/// Run one canvas pass: update the viewport size and first-fit zoom; handle pointer/key input
/// and accessibility; draw the drop overlay, guides, live pointer and preedit; request/poll
/// renders and upload the texture; draw the page background and last texture; then draw overlays,
/// labels, handles, comments, versions/branch/dev/live UI and the cursor.
pub fn show(app: &mut FigApp, ui: &mut Ui, worker: &mut Worker) {
    let rect = ui.max_rect();
    let old_rect = std::mem::replace(&mut app.canvas.rect, rect);
    let ctx = ui.ctx().clone();
    let same_window = std::mem::replace(&mut app.canvas.window, ctx.content_rect()) == ctx.content_rect();
    let ppp = ctx.pixels_per_point();
    let resp = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
    // Tab is the focused canvas's (next layer, pick select) only while FigCraft's regions run; over
    // a dialog, the palette or the presenter it moves the focus.
    crate::framework::host_canvas(&ctx, resp.id, !crate::a11y::blocked(app));
    // A press on the canvas takes the keyboard from panel fields; Tab is then its own. Real presses
    // only: egui makes clicks of Enter and Space on a focused widget.
    if resp.hovered() && ctx.input(|i| i.pointer.primary_pressed() || i.pointer.secondary_pressed()) {
        resp.request_focus();
    }
    let key_box = app.ui.key_box;
    crate::a11y::canvas(&mut app.ui.nav, &resp, || key_box.map_or_else(|| describe(&app.session), describe_box));
    let shown_before = app.canvas.shown.take();
    let mut kept_in_place = None;
    if let Ok(ds) = app.session.ds_mut() {
        // The same file and page as on the last pass: the old canvas showed this view.
        let same_view = shown_before == Some((ds.uid, ds.page));
        app.canvas.shown = Some((ds.uid, ds.page));
        let resized = (ds.view.vw - f64::from(rect.width())).abs() > 0.5 || (ds.view.vh - f64::from(rect.height())).abs() > 0.5;
        // This view was sized to the old canvas (not to a `view.set` size).
        let laid_out =
            same_view && (ds.view.vw - f64::from(old_rect.width())).abs() <= 0.5 && (ds.view.vh - f64::from(old_rect.height())).abs() <= 0.5;
        // The first sizing after opening re-fits, once: the file keeps that it was sized, in
        // whichever window it is drawn next.
        let first = std::mem::take(&mut ds.fit_when_sized) && ds.view.vw == 1200.0 && ds.view.vh == 800.0;
        // When a sidebar, the rail or another panel opens or closes in the same window, the page
        // stays where it is on screen and the canvas only shows more or less of it. So does it
        // while a button is held that went down on the canvas (a click that selects shows the
        // right panel, minimized, and a click that deselects hides it; the left panel and rail
        // can appear too) even as the window changes: the gesture's own pointer events would
        // otherwise map to another page point and the move handling would take that for a drag.
        // `to_page` is `origin + (p - rect.min) / z` with `origin = c - vw / 2 / z`, so the
        // centre moves by half the size change plus the rect's own move, over the zoom. Another
        // file or page (a tab or page switched to) keeps its own view.
        let in_place = same_view && ((same_window && laid_out) || resp.is_pointer_button_down_on()) && !first && old_rect.is_finite();
        let z = ds.view.zoom.max(1e-9);
        let (dw, dh) = if resized { (f64::from(rect.width()) - ds.view.vw, f64::from(rect.height()) - ds.view.vh) } else { (0.0, 0.0) };
        if resized {
            // A resized window keeps the centre.
            ds.view.vw = f64::from(rect.width());
            ds.view.vh = f64::from(rect.height());
            // A join link's layer (`&node=`) was selected before the canvas had a size: fit that.
            if first && !(std::mem::take(&mut ds.fit_selection_when_sized) && ds.zoom_to_selection()) {
                ds.zoom_to_fit();
            }
        }
        if in_place {
            let (dx, dy) = ((dw / 2.0 + f64::from(rect.min.x - old_rect.min.x)) / z, (dh / 2.0 + f64::from(rect.min.y - old_rect.min.y)) / z);
            ds.view.cx += dx;
            ds.view.cy += dy;
            kept_in_place = Some((ds.uid, dx, dy));
        }
    }
    // Not a move of the user's: following a person or an agent goes on.
    if let Some((uid, dx, dy)) = kept_in_place {
        app.session.view_kept_in_place(uid, dx, dy);
    }
    // A board is never presented: its images are read by their alt text on the canvas itself, and
    // its objects in reading order, at the view as just sized and corrected.
    if crate::a11y::active(&ctx)
        && let Ok(ds) = app.session.ds()
        && figcraft_engine::board::is_board(&ds.doc)
    {
        let at = |x, y| {
            let (sx, sy) = ds.view.page_to_screen(x, y);
            pos2(rect.min.x + sx as f32, rect.min.y + sy as f32)
        };
        let place = |b: figcraft_geom::Rect| Rect::from_min_max(at(b.x0, b.y0), at(b.x1, b.y1));
        crate::a11y::image_alts(ui, &ds.doc, ds.page, rect, place);
        crate::a11y::board_objects(ui, &ds.doc, ds.page, &ds.selection, place);
    }
    // A label rename the press took the keyboard from commits first, not into a move it begins.
    crate::frame_labels::commit_released_rename(app, &ctx);
    // An embed's canvas ([`crate::view_only`]) is only looked around in.
    let own_cursor = if app.ui.view_only.is_some() {
        input::navigate(app, ui, &resp);
        false
    } else {
        input(app, ui, &resp)
    };
    // A browser names no dragged file until the drop, so documents there still say "import", or
    // in Dev Mode show the Dev Mode note, though they open when dropped.
    let documents = ctx.input(|i| i.raw.hovered_files.iter().all(|f| f.path.as_deref().is_some_and(crate::is_document)));
    let label = if documents {
        tr("Drop to open")
    } else if app.ui.right_tab == crate::RightTab::Inspect {
        tr("Developer Mode only inspects: switch to Design (Shift+D) to edit")
    } else {
        tr("Drop to import")
    };
    if let Some(rect) = crate::motion::timeline::audio_drop_target(app, &ctx) {
        crate::drop_overlay(&ctx, rect, tr("Drop to add audio"));
    } else {
        match crate::colorpicker::image_drop_target(app, &ctx).filter(|_| !documents && app.ui.right_tab != crate::RightTab::Inspect) {
            Some((rect, _)) => crate::drop_overlay(&ctx, rect, tr("Drop to use this image")),
            None => crate::drop_overlay(&ctx, ctx.content_rect(), label),
        }
    }
    crate::guides::end_released(app, &ctx);
    crate::live::track_pointer(app, &ctx);
    app.sync_preedit();
    app.sync_placeholder();
    // Retained rendering snaps the view outward and adds one pixel on each axis.
    let max_texture_side = (ctx.input(|i| i.max_texture_side).min(16_384) as u32).saturating_sub(1).max(1);
    let t = Tokens::get(&ctx);
    // Page background (also behind a stale/partial texture).
    let bg = app
        .session
        .ds()
        .ok()
        .and_then(|ds| match ds.doc.node(ds.page).map(|n| &n.kind) {
            Some(NodeKind::Page { background, .. }) => Some(doc_c32(&ctx, *background)),
            _ => None,
        })
        .unwrap_or(t.canvas);
    let dots = crate::board_bar::dots(app, bg, &t);
    // Motion previews the page at the playhead for the renderer alone: what the canvas hit-tests,
    // edits and records in undo is the real document.
    let preview = app.render_preview();
    reflow::step(app, &ctx, web_time::Instant::now());
    // A pointer held down is an interaction in progress: its previews are not sharpened between
    // its steps (a full frame would cost the drag its next preview).
    let holding = ctx.input(|i| i.pointer.any_down());
    if let Some(wait) = request_render(app, worker, &ctx, ppp, max_texture_side, dots, preview, holding) {
        ctx.request_repaint_after(wait);
    }
    drag_sprite::drop_orphan(&mut app.canvas);
    // Every finished render is shown, even when a newer one is already on its way: renders finish
    // in order, and an edit every frame (a drag) would otherwise never show until it stopped.
    let shown = app.session.ds().map(|ds| (ds.uid, ds.page)).ok();
    let docs = &app.session.docs;
    app.canvas.switch_texture(shown, |uid| docs.iter().any(|d| d.uid == uid));
    // The browser's worker hands over only what changed of the image the texture holds.
    #[cfg(target_arch = "wasm32")]
    worker.texture_holds(app.canvas.tex_frame.filter(|_| app.canvas.texture.is_some() && app.canvas.tex_of == shown && !app.canvas.tex_coarse));
    if let Some(done) = worker.poll() {
        accept_render(app, &ctx, done, shown);
    }
    // The image around the view always comes whole (nothing tells its worker what is held).
    if let Some(around) = worker.surround()
        && around.highlighter_generation.is_none()
        && shown == Some((around.uid, around.page))
        && let render_worker::Pixels::Whole(image) = around.image
    {
        let of = (around.uid, around.page);
        match &mut app.canvas.surround {
            Some((t, view, at)) => {
                t.set(image, egui::TextureOptions::LINEAR);
                (*view, *at) = (around.view, of);
            }
            None => {
                let t = ctx.load_texture("figcraft-canvas-surround", image, egui::TextureOptions::LINEAR);
                app.canvas.surround = Some((t, around.view, of));
            }
        }
    }
    let painter = ui.painter_at(rect);
    crate::theme::set_canvas_page(&ctx, bg);
    // The GPU canvas's texture, when one drew the frame shown (desktop): its preview fills the
    // canvas texture's top-left part, so sample just that.
    #[cfg(not(target_arch = "wasm32"))]
    let gpu = app.canvas.gpu_tex.filter(|_| app.canvas.tex_of == shown && app.canvas.tex_view.is_some());
    #[cfg(target_arch = "wasm32")]
    let gpu: Option<egui::TextureId> = None;
    let image = if let Some(gpu_id) = gpu {
        // The GPU canvas's own texture, reprojected onto the current view.
        let v = app.canvas.tex_view.clone();
        v.map(|v| {
            let tl = app.to_screen(v.origin.0, v.origin.1);
            let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0);
            let pixel_preview = app.session.ds().ok().and_then(|ds| ds.view.pixel_preview_scale()) == Some(v.scale);
            (gpu_id, presented_image_rect(tl, &v, zoom, ppp, pixel_preview))
        })
    } else if let Some((tex, v)) = app.canvas.shown_texture(shown) {
        // Re-project the last render onto the current view.
        let tl = app.to_screen(v.origin.0, v.origin.1);
        let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0);
        let pixel_preview = app.session.ds().ok().and_then(|ds| ds.view.pixel_preview_scale()) == Some(v.scale);
        let image_rect = presented_image_rect(tl, v, zoom, ppp, pixel_preview);
        Some((tex.id(), image_rect))
    } else {
        None
    };
    // Not in pixel preview: its pixels are the point, and it keeps no image around the view.
    let pixel_preview = app.session.ds().ok().and_then(|ds| ds.view.pixel_preview_scale()).is_some();
    let surround = match (&app.canvas.surround, pixel_preview) {
        (Some((tex, v, of)), false) if shown == Some(*of) => {
            let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0);
            Some((tex.id(), presented_image_rect(app.to_screen(v.origin.0, v.origin.1), v, zoom, ppp, false)))
        }
        _ => None,
    };
    app.canvas.uncovered = background::paint(&painter, rect, bg, image.map(|(_, r)| r), surround);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if let Some((texture, image_rect)) = image {
        // A GPU preview fills the canvas texture's top-left part: sample just that.
        #[cfg(not(target_arch = "wasm32"))]
        let uv = if gpu == Some(texture) {
            let g = app.canvas.gpu_uv;
            Rect::from_min_max(pos2(g[0], g[1]), pos2(g[2], g[3]))
        } else {
            uv
        };
        painter.image(texture, image_rect, uv, Color32::WHITE);
        if let Some((sharp, v)) = app.canvas.sharper() {
            let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0);
            painter.image(sharp.id(), presented_image_rect(app.to_screen(v.origin.0, v.origin.1), v, zoom, ppp, false), uv, Color32::WHITE);
        }
    }
    drag_sprite::draw(app, &painter, ppp);
    crate::dev_mode::refresh_measurements(app);
    app.session.tool.labels = overlays(app, &painter, &t);
    crate::frame_labels::rename_field(app, ui);
    // The zoom tool's area.
    if let (Some(start), Some(p)) = (app.canvas.zoom_drag, ctx.input(|i| i.pointer.hover_pos())) {
        let area = Rect::from_two_pos(start, p);
        if area.width() > 4.0 || area.height() > 4.0 {
            painter.rect_filled(area, CornerRadius::ZERO, accent(&painter).gamma_multiply(0.1));
            painter.rect_stroke(area, CornerRadius::ZERO, Stroke::new(1.0, accent(&painter)), StrokeKind::Inside);
        }
    }
    crate::dev_mode::draw(app, &painter);
    crate::handles::draw(app, &painter);
    crate::board_facilitate::badges(app, &painter);
    crate::board_bar::stamp_author(app, &painter, ctx.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p)));
    crate::stamp_wheel::emotes(app, &painter, &ctx);
    crate::place_queue::draw(app, &painter);
    crate::board_bar::show(app, &ctx);
    crop_bar::show(app, &ctx);
    crate::board_connect::show(app, &ctx);
    crate::board_fit::show(app, &ctx);
    crate::mind_handles::show(app, &ctx);
    crate::mind_handles::show_folds(app, &ctx);
    crate::stamp_wheel::show(app, &ctx);
    crate::board_facilitate::show(app, &ctx, rect);
    crate::widget_bar::show(app, &ctx);
    crate::variant_add::show(app, &ctx);
    crate::frame_add::show(app, &ctx);
    crate::selection_spacing::draw(app, &painter);
    crate::comments::draw(app, &painter);
    crate::live_text::draw(app, &painter);
    crate::live::draw(app, &painter, &ctx);
    crate::live::agent::draw(app, &painter, &ctx);
    crate::live::chat_box(app, &ctx);
    // The other banners float below the strip that says the session is disconnected.
    let banners = rect.with_min_y(rect.min.y + crate::live::connection_banner(app, &ctx, rect));
    crate::live::spotlight_banner(app, &ctx, banners);
    crate::comments::popovers(app, &ctx);
    crate::board_mention::show(app, &ctx);
    crate::versions::preview_banner(app, &ctx, banners);
    crate::place_queue::banner(app, &ctx, banners);
    crate::branch_ui::banner(app, &ctx, banners);
    crate::dev_mode::focus_bar(app, &ctx, banners);
    // The cursor: the tool's, unless something on the canvas with its own has the pointer.
    app.canvas.cursor = None;
    if let (true, Some(at)) = (own_cursor && resp.hovered(), ctx.input(|i| i.pointer.hover_pos())) {
        let panning = app.canvas.space_pan || app.canvas.middle_pan.is_some();
        let mut shown =
            crate::cursors::on_canvas(panning, ctx.input(|i| i.pointer.any_down()), app.canvas.zoom_tool, app.session.tool.overlay.cursor);
        if let crate::cursors::Shown::Drawn(crate::cursors::Glyph::Dot { .. }) = shown
            && let Some(tip) = app.session.ds().ok().and_then(|ds| app.session.ink_tip(app.to_page(at), ds.view.zoom))
        {
            shown = crate::cursors::ink(tip);
        }
        shown.show(&ctx, at, app.services.can_hide_pointer());
        if shown == crate::cursors::Shown::Drawn(crate::cursors::Glyph::Eyedropper)
            && let Some(c) = app.pixel_under_live(app.to_page(at), bg, Tokens::get(&ctx).dark)
        {
            crate::cursors::sampled_swatch(&ctx, at, c);
        }
        app.canvas.cursor = Some(shown);
    }
}

fn accept_render(app: &mut FigApp, ctx: &egui::Context, done: Done, shown: Option<(u64, NodeId)>) {
    if !shows(&app.canvas, &done, shown) {
        return;
    }
    if !done.coarse {
        app.canvas.render_work = Some(done.work);
        app.ui.render_ms = done.ms;
    }
    // A pixel preview render is magnified with hard pixel edges.
    let pixel_preview = app.session.ds().ok().and_then(|d| d.view.pixel_preview_scale()) == Some(done.view.scale);
    // The GPU canvas hands over its texture instead of an image: register it (once per size) and
    // show it; otherwise the image goes up as egui's own texture.
    #[cfg(target_arch = "wasm32")]
    let drawn_on_gpu = false;
    #[cfg(not(target_arch = "wasm32"))]
    let drawn_on_gpu = match done.gpu.as_ref() {
        Some(frame) => {
            let filter = if pixel_preview { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear };
            app.canvas.gpu_tex = register_gpu_texture(app, frame, filter);
            app.canvas.gpu_uv = frame.uv;
            app.canvas.gpu_tex.is_some()
        }
        None => {
            app.canvas.gpu_tex = None;
            app.canvas.gpu_uv = [0.0, 0.0, 1.0, 1.0];
            false
        }
    };
    let filter = if pixel_preview { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
    let latency = Some(done.at.elapsed().as_secs_f64() * 1000.0);
    if done.coarse {
        app.canvas.preview_latency_ms = latency;
    } else {
        app.canvas.refine_latency_ms = latency;
    }
    if let Some(generation) = done.highlighter_generation {
        // The worker hands a highlighter preview over whole (it has a texture of its own).
        let crate::render_worker::Pixels::Whole(image) = done.image else { return };
        let texture = match app.canvas.highlighter.take() {
            Some(p) if p.generation == generation => {
                let mut texture = p.texture;
                texture.set(image, filter);
                texture
            }
            _ => ctx.load_texture("figcraft-highlighter-preview", image, filter),
        };
        app.canvas.highlighter =
            Some(HighlighterTexture { texture, view: done.view, of: (done.uid, done.page), generation, coarse: done.coarse, seq: done.seq });
        return;
    }
    let (done_at, coarse) = (done.at, done.coarse);
    if drawn_on_gpu {
        // The GPU canvas is the texture now: bookkeeping only (no CPU image to take). Its view and
        // request let `shows` and the reprojection treat it like any other image.
        app.canvas.tex_view = Some(done.view);
        app.canvas.tex_of = Some((done.uid, done.page));
        app.canvas.tex_coarse = done.coarse;
        app.canvas.tex_seq = done.seq;
        app.canvas.tex_frame = None;
        app.canvas.sharp = None;
        // Drop the stale CPU image so the eyedropper's hover swatch (which reads `tex_pixels`) can't
        // sample the old frame's pixels through the new view.
        app.canvas.clear_cpu_texture();
        // egui now samples this GPU buffer: the render thread must not draw into it until a newer
        // frame replaces it (see `CanvasGpu::write_slot`). Record that this window owns the shared
        // displayed slot, so only it clears it.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(frame) = done.gpu.as_ref() {
            figcraft_gpu::canvas::note_displayed(frame.slot);
            app.canvas.gpu_displayed = true;
        }
    } else {
        app.canvas.take_render(ctx, done, filter);
    }
    drag_sprite::arrived(&mut app.canvas, done_at, coarse);
}

/// Register the GPU canvas's buffer with egui (once per buffer and generation), freeing the
/// texture it replaces (which the canvas has already reallocated).
#[cfg(not(target_arch = "wasm32"))]
fn register_gpu_texture(app: &mut FigApp, frame: &figcraft_gpu::canvas::Frame, filter: wgpu::FilterMode) -> Option<egui::TextureId> {
    let state = app.canvas.render_state.clone()?;
    let slot = usize::from(frame.slot).min(app.canvas.gpu_ids.len().saturating_sub(1));
    // The texture's own size, not the frame's: a preview fills part of the same canvas texture
    // (and says which part in `frame.uv`), so registering it once per generation is enough.
    let size = frame.texture_size;
    if let Some((generation, id, cached, cached_filter)) = app.canvas.gpu_ids.get(slot).copied().flatten()
        && generation == frame.generation
        && cached == size
        && cached_filter == filter
    {
        return Some(id);
    }
    let mut renderer = state.renderer.write();
    if let Some((_, old, _, _)) = app.canvas.gpu_ids.get(slot).copied().flatten() {
        renderer.free_texture(&old);
    }
    let id = renderer.register_native_texture(&state.device, &frame.texture, filter);
    if let Some(slot) = app.canvas.gpu_ids.get_mut(slot) {
        *slot = Some((frame.generation, id, size, filter));
    }
    Some(id)
}

/// The image's screen rect; align native-density renders to device pixels to avoid linear filtering
/// blending neighbouring texels. Stale and pixel-preview renders retain their original projection.
pub(super) fn presented_image_rect(tl: Pos2, view: &figcraft_render::View, zoom: f64, ppp: f32, pixel_preview: bool) -> Rect {
    let w = (f64::from(view.width) / view.scale * zoom) as f32;
    let h = (f64::from(view.height) / view.scale * zoom) as f32;
    let native_density = !pixel_preview
        && ppp.is_finite()
        && ppp > 0.0
        && zoom.is_finite()
        && view.scale.is_finite()
        && view.scale > 0.0
        && (view.scale - zoom * f64::from(ppp)).abs() <= view.scale.abs().max(1.0) * 1e-9;
    let min = if native_density { pos2((tl.x * ppp).round() / ppp, (tl.y * ppp).round() / ppp) } else { tl };
    Rect::from_min_size(min, vec2(w, h))
}

/// What the canvas says to screen readers: the selected layer ("Rectangle 1, Rectangle, 120 by 80,
/// selected"), how many are selected, or the page with nothing selected.
pub fn describe(s: &figcraft_engine::Session) -> String {
    let Ok(ds) = s.ds() else { return String::new() };
    match ds.selection.as_slice() {
        [] => trf("{page}, nothing selected", &[("page", &ds.doc.node(ds.page).map(|p| p.name.as_str()).unwrap_or(tr("Page")))]),
        [id] => match ds.doc.node(*id) {
            Some(n) => {
                let kind = tr(n.kind.label());
                let name = if n.name.is_empty() { kind } else { n.name.as_str() };
                let (w, h) = (crate::widgets::fmt_num(n.width), crate::widgets::fmt_num(n.height));
                trf("{name}, {kind}, {w} by {h}, selected", &[("name", &name), ("kind", &kind), ("w", &w), ("h", &h)])
            }
            None => String::new(),
        },
        many => trn("{n} layers selected", many.len(), &[]),
    }
}

/// What the canvas says while a keyboard selection box shows: its size and place, and the keys.
fn describe_box([x0, y0, x1, y1]: [f64; 4]) -> String {
    let n = crate::widgets::fmt_num;
    let (w, h, x, y) = (n((x1 - x0).abs()), n((y1 - y0).abs()), n(x0.min(x1)), n(y0.min(y1)));
    let cmd = crate::toolbar::pretty_shortcut("Cmd");
    trf(
        "Selection box, {w} by {h} at {x}, {y}: arrows move it, Shift+arrows or {cmd}+arrows size it, Enter selects, Escape cancels",
        &[("w", &w), ("h", &h), ("x", &x), ("y", &y), ("cmd", &cmd)],
    )
}

#[cfg(test)]
mod builder_poly_tests;

#[cfg(test)]
mod grid_overlay_tests;

#[cfg(test)]
mod outline_tests;

#[cfg(test)]
mod pen_pressure_tests;

#[cfg(test)]
mod panel_nodes_tests;

#[cfg(test)]
mod selection_cache_tests;

#[cfg(test)]
mod wheel_zoom_tests;

#[cfg(test)]
mod zoom_preview_tests;

#[cfg(test)]
mod surround_tests;

#[cfg(test)]
mod sharp_preview_tests;

#[cfg(test)]
mod region_multi_tests;

#[cfg(test)]
mod tab_switch_tests;
