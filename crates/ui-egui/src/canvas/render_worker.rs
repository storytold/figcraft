//! Canvas rendering off the UI thread (desktop) or inline (web). The latest request wins (queued
//! older ones are skipped); the UI shows each finished image, re-projected to the current view,
//! until the next one arrives.
//! The renderer keeps its last image ([`figcraft_render::Retained`]): a pan renders only the
//! uncovered strips and an edit only the areas of the layers that changed.
//! A new zoom can't reuse that image, and the old one, re-projected, covers little of the view
//! after a zoom out (an eighth of the width from 800% to 100%). When full renders are slow, the
//! whole view is first rendered coarsely ([`PREVIEW_FACTOR`] times fewer pixels each way, kept
//! apart from the full image so pans and edits still build on it), then refined unless a newer
//! request is already waiting.
//! Without a measure of the new render (the first one, another page or file, a zoom after quick
//! renders) nothing is spent up front: on the desktop a watchdog thread renders the preview once
//! the render from scratch has run past [`PREVIEW_AFTER_MS`], beside it (the full render keeps the
//! other cores), and drops it if the full image is there first.
//! The browser renders on the UI thread, so a zoom's full render blocks the page: there a preview
//! is refined only once no newer request has come for [`SETTLE_MS`] (the zoom has paused), or for
//! as long as the last full render took when that is shorter (a wait never costs more than the
//! render it may save), and the full render is then drawn a band at a time
//! ([`figcraft_render::Steps`]), at least a band a frame and more while they fit in [`STEP_MS`],
//! so input is handled while it draws (on a page whose render takes seconds, a band is a
//! fraction of that: eight at most).
//! On the desktop a third thread keeps a coarse image of the area around the view
//! ([`Surround`]): where the canvas image doesn't reach (a pan past its edge before the strips are
//! drawn, a zoom out) the canvas shows that, blurred, instead of the bare page colour.

use std::sync::Arc;

use figcraft_color::ColorProfile;
use figcraft_doc::{Document, NodeId};
use figcraft_render::{Begun, Pixmap, Retained, Steps, View, Work};
// A monotonic clock in the browser too: preview decisions rest on how long renders take there.
use web_time::Instant;

/// A preview has this many times fewer pixels each way than the view it stands in for.
pub const PREVIEW_FACTOR: f64 = 4.0;
/// Full renders quicker than this (about a frame) show without a preview.
pub const PREVIEW_AFTER_MS: f64 = 12.0;
/// The GPU canvas's interaction frames have this many times fewer pixels each way: a quarter of
/// the pixels keeps a drag smooth at any zoom (a 200 × 300 card at 600% takes 25–35 ms a frame at
/// the screen's resolution), and half resolution still shows 300% of the design's pixels — the
/// frame sharpens the moment the interaction stops.
pub const GPU_PREVIEW_FACTOR: f64 = 2.0;
/// Full GPU frames slower than this (about a frame at 75 Hz) are previewed while interacting.
pub const GPU_PREVIEW_AFTER_MS: f64 = 13.0;
/// The quiet time after the last job before the preview on screen is sharpened: a drag that
/// steps slowly must not lose frames to a full render between its steps.
pub const GPU_REFINE_AFTER_MS: f64 = 60.0;
/// A zoom's preview is refined only once no newer request came for this long (or for as long as
/// the last full render took, when shorter): in the browser a full render blocks the page, and on
/// the desktop it can't be stopped, so one between every two wheel steps of a zoom held it up.
pub const SETTLE_MS: u64 = 120;
/// The browser draws a full render a band at a time ([`figcraft_render::Steps`]): at least one
/// band a frame, and more while they fit in this long, so input is handled while it draws. A
/// band of a render that takes seconds takes a fraction of that (see [`MAX_BANDS`]).
pub const STEP_MS: f64 = 24.0;
/// Bands are at least this many rows ...
const MIN_BAND_ROWS: u32 = 64;
/// ... and a view has at most this many: a frame draws at least one band, so the longest frame of
/// a render drawn in steps is about a band's time, a part of the render rather than the whole of it
/// (0.7–1.4 s where the render took 3.7–4.0 s, measured for #1496; more bands would repeat more of
/// the overlap and of the per-band work).
const MAX_BANDS: u32 = 8;

#[derive(Clone)]
pub struct Job {
    pub doc: Arc<Document>,
    pub page: NodeId,
    pub view: View,
    pub outline: bool,
    /// Outline mode's options (hidden layers, object bounds).
    pub outline_extras: figcraft_render::Outline,
    /// Layers drawn as outlines (outlines for the selection).
    pub outlined: Vec<NodeId>,
    pub skip: Vec<NodeId>,
    /// Only this layer (the focus view).
    pub solo: Option<NodeId>,
    /// Soft-proof sRGB: stripe the colours sRGB can't show.
    pub proof: bool,
    /// A board's dot grid under the layers.
    pub dots: Option<figcraft_render::Dots>,
    /// The interface is dark: sections draw in dark tones ([`figcraft_render::Options::dark_sections`]).
    pub dark_sections: bool,
    /// The document's [`figcraft_engine::DocState::uid`]: images of other files are never shown.
    pub uid: u64,
    /// A transient render belongs to this highlighter gesture, never to the page's stable image.
    pub highlighter_generation: Option<u64>,
    /// What code shaders read (Motion's preview plays them; see [`crate::FigApp::motion_live`]).
    pub live: figcraft_render::Live,
    /// A coarse preview may come first when the zoom changes (not in pixel preview, whose pixels
    /// are the point).
    pub zoom_preview: bool,
    /// Draw at the view's own resolution even when the last frames were slow: the UI asks for one
    /// when an interaction stops, sharpening the preview it showed while moving.
    pub refine: bool,
    /// Whether the GPU canvas may draw this frame (the [`figcraft_engine::Prefs::gpu_canvas`]
    /// preference, desktop only): the CPU renderer is the reference and the fallback.
    pub gpu: bool,
    /// When the UI asked for it: how long the image took to reach the screen.
    pub at: Instant,
}

/// What a finished render hands the canvas for its texture.
pub enum Pixels {
    /// The whole image.
    Whole(egui::ColorImage),
    /// The parts that differ from the image the canvas said its texture holds
    /// ([`Inline::texture_holds`]): each goes at its position (x, y) in that texture. An edit
    /// redraws a part of the view; converting and uploading all of it again cost more than
    /// drawing the part.
    Patches(Vec<([usize; 2], egui::ColorImage)>),
}

impl Pixels {
    /// The whole image, when that is what this is.
    pub fn whole(&self) -> Option<&egui::ColorImage> {
        match self {
            Pixels::Whole(image) => Some(image),
            Pixels::Patches(_) => None,
        }
    }
}

pub struct Done {
    /// The image, ready for a texture (converted off the UI thread). Empty when
    /// [`Self::gpu`] drew the frame.
    pub image: Pixels,
    /// The GPU canvas's texture for this frame (desktop; `None` when the CPU renderer drew it).
    #[cfg(not(target_arch = "wasm32"))]
    pub gpu: Option<figcraft_gpu::canvas::Frame>,
    /// Which image of the worker's this is, numbered as they are drawn (0: a preview, or a
    /// worker that doesn't number them): what the canvas reports back as its texture's.
    pub frame: u64,
    /// The view the image shows (the requested one snapped outwards to whole device pixels).
    pub view: View,
    pub ms: f64,
    pub work: Work,
    /// What it is an image of ([`Job::uid`], [`Job::page`]).
    pub uid: u64,
    pub page: NodeId,
    pub highlighter_generation: Option<u64>,
    /// A coarse preview, refined by a later image unless a newer request replaced it.
    pub coarse: bool,
    /// The image leaves out the layers of [`Job::skip`] (a drag's base render): not the page's complete image.
    pub skipped: bool,
    /// [`Job::at`].
    pub at: Instant,
    /// The request it answers, numbered by the worker in order (0 outside a worker).
    pub seq: u64,
}

/// A render of a document in `profile` as a texture image for the screen (sRGB).
pub fn screen_image(pix: &Pixmap, profile: ColorProfile) -> egui::ColorImage {
    screen_pixels([pix.width() as usize, pix.height() as usize], pix.data(), profile)
}

/// [`screen_image`] of `size` premultiplied RGBA pixels.
fn screen_pixels(size: [usize; 2], rgba: &[u8], profile: ColorProfile) -> egui::ColorImage {
    if profile.is_srgb() {
        return egui::ColorImage::from_rgba_premultiplied(size, rgba);
    }
    let mut data = rgba.to_vec();
    profile.conversion_to(ColorProfile::Srgb).apply_pixels(&mut data);
    egui::ColorImage::from_rgba_premultiplied(size, &data)
}

/// The areas `[x, y, width, height]` of `pix` as texture images at their positions; `None` when
/// one doesn't lie in it.
fn screen_patches(pix: &Pixmap, areas: &[[u32; 4]], profile: ColorProfile) -> Option<Vec<([usize; 2], egui::ColorImage)>> {
    let row = pix.width() as usize * 4;
    areas
        .iter()
        .map(|&[x, y, w, h]| {
            let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
            if w == 0 || h == 0 || x + w > pix.width() as usize || y + h > pix.height() as usize {
                return None;
            }
            let mut rgba = Vec::with_capacity(w * h * 4);
            for r in y..y + h {
                rgba.extend_from_slice(pix.data().get(r * row + x * 4..r * row + (x + w) * 4)?);
            }
            Some(([x, y], screen_pixels([w, h], &rgba, profile)))
        })
        .collect()
}

/// Soft proof: grey diagonal stripes over the pixels whose colours sRGB can't show.
fn mark_outside_srgb(image: &mut egui::ColorImage, pix: &Pixmap, profile: ColorProfile) {
    let w = image.size[0].max(1);
    let clipped = profile.conversion_to(ColorProfile::Srgb).clipped_pixels(pix.data());
    for (i, (px, out)) in image.pixels.iter_mut().zip(clipped).enumerate() {
        if out && ((i % w) + (i / w)) % 8 < 4 {
            *px = egui::Color32::from_gray(128);
        }
    }
}

/// The canvas is a preview: what's too small to see in detail at this zoom is approximated.
fn options(job: &Job) -> figcraft_render::Options {
    figcraft_render::Options {
        outline_mode: job.outline,
        outline: job.outline_extras,
        outlined: job.outlined.clone(),
        skip: job.skip.clone(),
        solo: job.solo,
        lod: true,
        // Layers are kept between frames only as part of the GPU canvas's fallback: with the
        // preference off — and in a browser tab, which has no GPU canvas — the CPU renderer stays
        // stateless (0 keeps nothing), as it does for exports and thumbnails.
        doc_id: if job.gpu { job.uid } else { 0 },
        magnified_image_pixels: true,
        dots: job.dots,
        dark_sections: job.dark_sections,
        live: job.live,
        // The GPU preference on: this frame may be a canvas one, so its effects may use the
        // window's GPU. Exports never ask, whatever the preference says.
        accelerate: job.gpu,
        ..Default::default()
    }
}

/// Render `view` of the job (its own view, or the coarse one standing in for it).
fn run(job: &Job, view: &View, retained: &mut Retained, coarse: bool) -> Option<Done> {
    let t0 = Instant::now();
    let (view, pix, work) = retained.render(&job.doc, job.page, view, &options(job))?;
    Some(done(job, view, pix, work, t0.elapsed().as_secs_f64() * 1000.0, coarse, None))
}

/// The image `pix` of `view`, rendered for `job` in `ms`. With `patched`, only those areas of it
/// (see [`Pixels::Patches`]): the caller knows the canvas holds the rest. A soft proof stripes the
/// whole image, and a highlighter preview has a texture of its own, so both are always handed over whole.
fn done(job: &Job, view: View, pix: &Pixmap, work: Work, ms: f64, coarse: bool, patched: Option<&[[u32; 4]]>) -> Done {
    let patches =
        patched.filter(|_| !job.proof && job.highlighter_generation.is_none()).and_then(|areas| screen_patches(pix, areas, job.doc.color_profile));
    let image = match patches {
        Some(parts) => Pixels::Patches(parts),
        None => {
            let mut image = screen_image(pix, job.doc.color_profile);
            if job.proof {
                mark_outside_srgb(&mut image, pix, job.doc.color_profile);
            }
            Pixels::Whole(image)
        }
    };
    Done {
        image,
        #[cfg(not(target_arch = "wasm32"))]
        gpu: None,
        frame: 0,
        view,
        ms,
        work,
        uid: job.uid,
        page: job.page,
        highlighter_generation: job.highlighter_generation,
        coarse,
        skipped: !job.skip.is_empty(),
        at: job.at,
        seq: 0,
    }
}

/// The coarse image around the view is this many views wide and tall, centred on it.
const SURROUND_SPAN: f64 = 3.0;

/// The area [`SURROUND_SPAN`] times as wide and tall as `view`, centred on it, with
/// [`PREVIEW_FACTOR`] times fewer pixels per page unit (`view` is at most as large as a texture,
/// so this is too).
pub fn surround_view(view: &View) -> View {
    let c = coarse_view(view);
    let s = c.scale.max(1e-9);
    let (w, h) = (f64::from(c.width), f64::from(c.height));
    let pad = (SURROUND_SPAN - 1.0) / 2.0;
    let side = |n: f64| (n * SURROUND_SPAN).ceil().max(1.0) as u32;
    View { origin: (view.origin.0 - pad * w / s, view.origin.1 - pad * h / s), scale: c.scale, width: side(w), height: side(h) }
}

/// Whether `around` reaches a third of `view`'s size past each of its sides: a pan that far shows
/// no edge.
fn reaches(around: &View, view: &View) -> bool {
    let (a, v) = (around.page_rect(), view.page_rect());
    let (mx, my) = (v.width() / 3.0, v.height() / 3.0);
    a.x0 <= v.x0 - mx && a.y0 <= v.y0 - my && a.x1 >= v.x1 + mx && a.y1 >= v.y1 + my
}

/// Whether `a` and `b` are the same view, bit for bit.
fn same_view(a: &View, b: &View) -> bool {
    (a.origin.0.to_bits(), a.origin.1.to_bits(), a.scale.to_bits(), a.width, a.height)
        == (b.origin.0.to_bits(), b.origin.1.to_bits(), b.scale.to_bits(), b.width, b.height)
}

/// The coarse image of the area around the view ([`surround_view`]), kept between requests.
#[derive(Default)]
pub struct Surround {
    retained: Retained,
    /// The file, page and view of the image handed over last, and whether it was soft-proofed
    /// (marked after the render, so the kept image can't tell).
    of: Option<(u64, NodeId, View, bool)>,
}

impl Surround {
    /// The image around `job`'s view when the one handed over last no longer stands for it (of
    /// another file, page or zoom, short of a third of a view past an edge, or the document
    /// changed), drawn on the kept one: a pan shifts it and redraws the strips, an edit the areas
    /// that changed. `None` in pixel preview, whose pixels are the point.
    pub fn render(&mut self, job: &Job) -> Option<Done> {
        if !job.zoom_preview {
            return None;
        }
        let want = surround_view(&job.view);
        let view = match &self.of {
            Some((uid, page, have, _))
                if *uid == job.uid && *page == job.page && have.scale.to_bits() == want.scale.to_bits() && reaches(have, &job.view) =>
            {
                have.clone()
            }
            _ => want,
        };
        let same = self
            .of
            .as_ref()
            .is_some_and(|(uid, page, have, proof)| *uid == job.uid && *page == job.page && *proof == job.proof && same_view(have, &view));
        let t0 = Instant::now();
        let d = guarded(&mut self.retained, |r| {
            let (snapped, pix, work) = r.render(&job.doc, job.page, &view, &options(job))?;
            (!(same && work == Work::Reused)).then(|| done(job, snapped, pix, work, t0.elapsed().as_secs_f64() * 1000.0, true, None))
        });
        if d.is_some() {
            self.of = Some((job.uid, job.page, view, job.proof));
        }
        d
    }
}

/// `view` with [`PREVIEW_FACTOR`] times fewer pixels each way, showing at least the same area.
pub fn coarse_view(view: &View) -> View {
    let shrink = |n: u32| (f64::from(n) / PREVIEW_FACTOR).ceil().max(1.0) as u32;
    View { origin: view.origin, scale: view.scale / PREVIEW_FACTOR, width: shrink(view.width), height: shrink(view.height) }
}

/// `view` with [`GPU_PREVIEW_FACTOR`] times fewer pixels each way: the same page shown at fewer
/// pixels, drawn into the canvas's top-left corner (see `figcraft_gpu::canvas::present`).
pub fn gpu_preview_view(view: &View) -> View {
    let shrink = |n: u32| (f64::from(n) / GPU_PREVIEW_FACTOR).ceil().max(1.0) as u32;
    View { origin: view.origin, scale: view.scale / GPU_PREVIEW_FACTOR, width: shrink(view.width), height: shrink(view.height) }
}

/// What the render thread keeps between jobs: the canvas image, the previews standing in for it
/// while the zoom changes, and what the last full render drew and took.
pub struct Renders {
    full: Retained,
    preview: Retained,
    /// The last full render's document, page and scale.
    last: Option<(u64, NodeId, f64)>,
    /// The view of the last frame drawn at full resolution (not a coarse preview). A job whose view
    /// matches it bit for bit is an *edit* at the very place already on screen — drawn full and shown,
    /// never a coarse preview (see [`Self::gpu_wants_preview`]).
    last_view: Option<(u64, NodeId, View)>,
    last_shown: Option<(u64, NodeId, View)>,
    /// How long the last render from scratch took.
    full_ms: f64,
    /// Previews come first only when renders from scratch take at least this long.
    preview_after_ms: f64,
    /// A full render being drawn band by band (the browser): the job it was started for, the
    /// font generation then, the bands and the time they took so far.
    steps: Option<Stepping>,
    /// The number of the image `full` keeps: every image drawn there gets the next one
    /// ([`Done::frame`]), handed to the canvas or not.
    frame: u64,
    /// Whether that image was handed over with a soft proof's stripes ([`Job::proof`]).
    frame_proofed: bool,
    #[cfg(test)]
    refine_gate: Option<RefineGate>,
}

#[cfg(test)]
pub(crate) type RefineGate = Arc<dyn Fn(&Job, Option<Done>) -> Option<Done> + Send + Sync>;

/// A full render drawn in steps and what it is of: a newer job of the same file, page, zoom, size
/// and render options keeps it going (its image is then patched to the job, as a pan or an edit
/// is), any other drops it.
struct Stepping {
    job: Job,
    fonts: u64,
    steps: Box<Steps>,
    spent: f64,
}

/// Whether `a` and `b` are drawn the same way: the same file, page, zoom, size and options (the
/// view may be elsewhere and the document edited: a render of one is patched to the other).
fn same_settings(a: &Job, b: &Job) -> bool {
    a.uid == b.uid
        && a.page == b.page
        && a.highlighter_generation == b.highlighter_generation
        && a.view.scale.to_bits() == b.view.scale.to_bits()
        && (a.view.width, a.view.height) == (b.view.width, b.view.height)
        && a.outline == b.outline
        && a.outline_extras == b.outline_extras
        && a.outlined == b.outlined
        && a.skip == b.skip
        && a.solo == b.solo
        && a.proof == b.proof
        && a.dots == b.dots
}

/// Whether a render drawn for `a` (with fonts of generation `fonts`) is `b`'s image as it is:
/// the same settings, document and view, and no fonts arrived meanwhile.
fn same_request(a: &Job, fonts: u64, b: &Job) -> bool {
    same_settings(a, b)
        && Arc::ptr_eq(&a.doc, &b.doc)
        && a.view.origin.0.to_bits() == b.view.origin.0.to_bits()
        && a.view.origin.1.to_bits() == b.view.origin.1.to_bits()
        && figcraft_text::layout_generation() == fonts
}

/// What [`Renders::refine_for`] got to.
pub enum Refined {
    /// The image (`None`: nothing could be drawn).
    Done(Option<Done>),
    /// Bands remain: call again (next frame).
    More,
    /// A full render drawn for what has changed since (an edit, a pan or images that came while
    /// it was drawn), shown meanwhile; it is drawn again: call again.
    Shown(Done),
}

impl Default for Renders {
    fn default() -> Self {
        Self::with_threshold(PREVIEW_AFTER_MS)
    }
}

impl Renders {
    /// Previews when renders from scratch take at least `ms` (tests: 0, always).
    pub fn with_threshold(ms: f64) -> Self {
        Self {
            full: Retained::default(),
            preview: Retained::default(),
            last: None,
            last_view: None,
            last_shown: None,
            full_ms: 0.0,
            preview_after_ms: ms,
            steps: None,
            frame: 0,
            frame_proofed: false,
            #[cfg(test)]
            refine_gate: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_refine_gate(self, gate: RefineGate) -> Self {
        Self { refine_gate: Some(gate), ..self }
    }

    fn keep(&mut self, job: &Job, d: &Done) {
        self.last = Some((job.uid, job.page, job.view.scale));
        self.handed_over(d);
    }

    fn handed_over(&mut self, d: &Done) {
        self.late_preview_stayed(d.uid, d.page, d.view.clone());
    }

    pub fn late_preview_stayed(&mut self, uid: u64, page: NodeId, view: View) {
        self.last_shown = Some((uid, page, view));
    }

    fn kept_image_is_as_sharp_as_a_preview(&self, job: &Job) -> bool {
        let Some((uid, page, kept)) = &self.last_shown else { return false };
        let (outer, inner) = (kept.page_rect(), job.view.page_rect());
        *uid == job.uid
            && *page == job.page
            && job.view.scale >= kept.scale
            && job.view.scale <= kept.scale * PREVIEW_FACTOR
            && outer.x0 <= inner.x0
            && outer.y0 <= inner.y0
            && outer.x1 >= inner.x1
            && outer.y1 >= inner.y1
    }

    /// Whether `job` is a render from scratch: the kept image is of another zoom, page or file, or
    /// there is none.
    fn starts_over(&self, job: &Job) -> bool {
        self.last.is_none_or(|(uid, page, scale)| uid != job.uid || page != job.page || scale.to_bits() != job.view.scale.to_bits())
    }

    /// Whether `job` gets a preview first: it renders from scratch and those have been slow on a
    /// page already drawn (the first render has no measure).
    fn wants_preview(&self, job: &Job) -> bool {
        job.zoom_preview
            && self.last.is_some()
            && self.full_ms_so_far() >= self.preview_after_ms
            && self.starts_over(job)
            && !self.kept_image_is_as_sharp_as_a_preview(job)
    }

    /// How long the last render from scratch took, or what the one being drawn in steps has taken
    /// so far when that is more: a render dropped mid-way (a zoom going on) leaves a measure too.
    pub fn full_ms_so_far(&self) -> f64 {
        self.full_ms.max(self.steps.as_ref().map_or(0.0, |s| s.spent))
    }

    /// Whether `job` should get a preview should its render run long: from scratch, with none first.
    pub fn wants_late_preview(&self, job: &Job) -> bool {
        job.zoom_preview && self.starts_over(job) && !self.wants_preview(job) && !self.kept_image_is_as_sharp_as_a_preview(job)
    }

    /// The coarse preview of the whole of `job`'s view, when one should come first.
    pub fn preview(&mut self, job: &Job) -> Option<Done> {
        if !self.wants_preview(job) {
            return None;
        }
        let done = preview_with(job, &mut self.preview);
        if let Some(d) = &done {
            self.handed_over(d);
        }
        done
    }

    /// `d`, an image drawn in `full` just now for a job with soft proof `proofed`, numbered.
    fn numbered(&mut self, d: Done, proofed: bool) -> Done {
        self.frame += 1;
        self.frame_proofed = proofed;
        Done { frame: self.frame, ..d }
    }

    /// The image of `job`'s view, built on the kept one where it can be.
    pub fn refine(&mut self, job: &Job) -> Option<Done> {
        let done = guarded(&mut self.full, |r| run(job, &job.view, r, false));
        #[cfg(test)]
        let done = match &self.refine_gate {
            Some(gate) => gate(job, done),
            None => done,
        };
        let done = done.map(|d| self.numbered(d, job.proof));
        if let Some(d) = &done {
            self.keep(job, d);
            if d.work == Work::Full {
                self.full_ms = d.ms;
            }
        }
        done
    }

    /// Whether `job`'s GPU frame should be drawn at fewer pixels: a full frame of *this* view was
    /// slower than a frame's worth, so a drag would lag behind the pointer (see [`Self::gpu`]). A
    /// refine the UI asked for is never drawn small, and a new zoom is drawn full first — that is
    /// what says a zoomed-out view is quick again (a drag there is sharp, and no cheaper).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn gpu_wants_preview(&self, job: &Job) -> bool {
        // A coarse preview stands in for a *moving* view (a pan or a zoom outrunning a full frame).
        // An edit at the view already drawn full — the very same view bit for bit — is not an
        // interaction: its frame is drawn at the screen's resolution and shown at once, never a
        // coarse preview that `shows` would then drop while an older refined frame stays up (that
        // made an edit invisible until the view moved).
        let same_place_drawn_full =
            self.last_view.as_ref().is_some_and(|(uid, page, view)| *uid == job.uid && *page == job.page && same_view(view, &job.view));
        if same_place_drawn_full {
            return false;
        }
        !job.refine && job.zoom_preview && self.full_ms >= GPU_PREVIEW_AFTER_MS && self.last == Some((job.uid, job.page, job.view.scale))
    }

    /// The frame drawn by the GPU canvas, when the page is in its feature set. `None` leaves the
    /// frame to the CPU renderer (and to the previews it keeps for slow zoom changes).
    ///
    /// With `coarse`, the frame is drawn at [`GPU_PREVIEW_FACTOR`] times fewer pixels each way,
    /// into the canvas's top-left corner; the returned frame says so (`coarse`, and its `view` is
    /// the smaller one), and the screen's `uv` shows just that part. A frame at the screen's own
    /// resolution follows once the interaction stops (see [`Job::refine`]). The frame answers
    /// request `seq`, so [`better`] can tell it from older ones still queued.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn gpu(&mut self, job: &Job, seq: u64, coarse: bool) -> Option<Done> {
        let t0 = Instant::now();
        let view = if coarse { gpu_preview_view(&job.view) } else { job.view.clone() };
        let frame = gpu_frame(job, &view)?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let d = Done {
            image: Pixels::Whole(egui::ColorImage::default()),
            gpu: Some(frame),
            frame: 0,
            view,
            ms,
            work: Work::Full,
            uid: job.uid,
            page: job.page,
            highlighter_generation: job.highlighter_generation,
            coarse,
            skipped: false,
            at: job.at,
            seq,
        };
        if !coarse {
            self.last = Some((job.uid, job.page, job.view.scale));
            // The view this full-resolution frame shows: an edit at the very same view is drawn
            // full too (never previewed), see [`Self::gpu_wants_preview`].
            self.last_view = Some((job.uid, job.page, job.view.clone()));
            self.full_ms = ms;
        }
        Some(d)
    }

    /// [`Self::refine`] for about `budget_ms` at a time (the browser): a full render is drawn band by
    /// band over several calls, the kept image (re-projected) or the preview showing meanwhile.
    ///
    /// `holds` is the number of the image the canvas's texture holds ([`Done::frame`]), if it is
    /// one of these: a render that only patches that image hands over the patches.
    pub fn refine_for(&mut self, job: &Job, budget_ms: f64, holds: Option<u64>) -> Refined {
        let t0 = Instant::now();
        if let Some(s) = self.steps.as_ref()
            && !same_settings(&s.job, job)
        {
            // Dropped for a render of the new view. What its bands took is at least what a full
            // render takes: enough for the next zoom to get its preview and its wait.
            self.full_ms = self.full_ms.max(s.spent);
            self.steps = None;
        }
        if self.steps.is_none()
            && let Some(r) = self.begin(job, t0, None, holds)
        {
            return r;
        }
        let Some(s) = self.steps.as_mut() else { return Refined::Done(None) };
        let steps = &mut s.steps;
        let stepped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            loop {
                if steps.step() {
                    return true;
                }
                if t0.elapsed().as_secs_f64() * 1000.0 >= budget_ms {
                    return false;
                }
            }
        }));
        s.spent += t0.elapsed().as_secs_f64() * 1000.0;
        match stepped {
            Ok(false) => Refined::More,
            Ok(true) => {
                let Some(Stepping { job: drawn_for, fonts, steps, spent }) = self.steps.take() else { return Refined::Done(None) };
                let (view, pix) = self.full.finish(*steps);
                self.full_ms = spent;
                // The image of the job it was started for: its document's colour profile, its
                // proof setting and its request time.
                let drawn = done(&drawn_for, view, pix, Work::Full, spent, false, None);
                let drawn = self.numbered(drawn, drawn_for.proof);
                // Drawn for this very request: shown, done. Otherwise kept, then started on like
                // any render: an edit, a pan or images that came meanwhile are patched in, or it
                // is drawn again in steps (never all at once here), this one shown till then.
                if same_request(&drawn_for, fonts, job) {
                    return Refined::Done(self.finished(job, Some(drawn)));
                }
                self.begin(job, t0, Some(drawn), holds).unwrap_or(Refined::More)
            }
            Err(_) => {
                self.steps = None;
                self.full.clear();
                Refined::Done(None)
            }
        }
    }

    /// Start `job` on the kept image: done when it is reused or patched, `None` when a full render
    /// is now drawn in steps. `drawn` is the kept image just drawn in steps: what a reuse shows,
    /// else shown while it is drawn again.
    fn begin(&mut self, job: &Job, t0: Instant, mut drawn: Option<Done>, holds: Option<u64>) -> Option<Refined> {
        // The snapped view may be a row taller.
        let rows = job.view.height.saturating_add(1).div_ceil(MAX_BANDS).max(MIN_BAND_ROWS);
        // The canvas holds the image this render starts from: one that only patches it hands
        // over the patches.
        // Not when that image was handed over with a soft proof's stripes on it: the renderer's
        // image has none, so patches of it (none at all, when only the proof was turned off)
        // would leave them on the texture.
        let held = holds.is_some_and(|f| f == self.frame) && !self.frame_proofed;
        let full = &mut self.full;
        let begun = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (view, work) = match full.begin(&job.doc, job.page, &job.view, &options(job), rows) {
                Some(Begun::Done(view, _, work)) => (view, work),
                Some(Begun::Steps(steps)) => return Ok(steps),
                None => return Err(Box::new(None)),
            };
            Err(Box::new(match drawn.take() {
                Some(d) if work == Work::Reused => Some((d, false)),
                _ => full.image().map(|pix| {
                    let patched = full.patched().filter(|_| held);
                    (done(job, view, pix, work, t0.elapsed().as_secs_f64() * 1000.0, false, patched), true)
                }),
            }))
        }));
        match begun {
            Ok(Ok(steps)) => {
                // A pan or an edit at this zoom builds on this render: no preview for it.
                self.last = Some((job.uid, job.page, job.view.scale));
                self.steps = Some(Stepping { job: job.clone(), fonts: figcraft_text::layout_generation(), steps, spent: 0.0 });
                drawn.map(|d| {
                    self.handed_over(&d);
                    Refined::Shown(d)
                })
            }
            Ok(Err(d)) => {
                // An image drawn now gets its number; one drawn in steps just before has it.
                let d = d.map(|(d, new)| if new { self.numbered(d, job.proof) } else { d });
                Some(Refined::Done(self.finished(job, d)))
            }
            Err(_) => {
                self.full.clear();
                Some(Refined::Done(None))
            }
        }
    }

    /// Record a render done at once in [`Self::refine_for`].
    fn finished(&mut self, job: &Job, d: Option<Done>) -> Option<Done> {
        if let Some(d) = &d {
            self.keep(job, d);
            if d.work == Work::Full {
                self.full_ms = d.ms;
            }
        }
        d
    }

    /// Whether a full render is being drawn band by band.
    pub fn stepping(&self) -> bool {
        self.steps.is_some()
    }
}

/// Whether the GPU canvas may draw this job: the preference is on, and the editor's outline modes,
/// skipped layers, the focus view, soft proof, a board's dot or line grid and Display P3 documents
/// are the CPU renderer's.
///
/// Backdrop effects (glass, background blur) are not checked here: the canvas reads the page in
/// segments for those (see [`figcraft_gpu::canvas::segmented_frame`]) and refuses — leaving the
/// frame to the CPU — what it cannot draw exactly.
#[cfg(not(target_arch = "wasm32"))]
fn gpu_job(job: &Job) -> bool {
    job.gpu
        && !job.outline
        && job.outlined.is_empty()
        && job.skip.is_empty()
        && job.solo.is_none()
        && !job.proof
        && job.dots.is_none()
        && job.doc.color_profile.is_srgb()
        // A live highlighter preview is a CPU image on a texture of its own; the GPU path hands
        // back a texture with no CPU image, which would replace the stroke with a blank preview.
        && job.highlighter_generation.is_none()
}

/// The GPU canvas's frame for `job`, if it can draw the page and this job asks nothing of it that
/// it doesn't do yet.
#[cfg(not(target_arch = "wasm32"))]
fn gpu_frame(job: &Job, view: &View) -> Option<figcraft_gpu::canvas::Frame> {
    if !gpu_job(job) {
        return None;
    }
    // The canvas keeps the window's own size: a preview fills its top-left part (the frame says
    // which), so alternating previews and full frames reallocate nothing.
    figcraft_gpu::canvas::present(&job.doc, job.page, view, (job.view.width, job.view.height), job.dark_sections)
}

/// The coarse preview of the whole of `job`'s view, kept in `retained`.
pub fn preview_with(job: &Job, retained: &mut Retained) -> Option<Done> {
    let view = coarse_view(&job.view);
    guarded(retained, |r| run(job, &view, r, true))
}

/// `d` numbered as the answer to request `seq`.
fn answering(d: Done, seq: u64) -> Done {
    Done { seq, ..d }
}

/// Of two finished renders, the one to show: the newer request's, and of one request's the refined
/// image (the watchdog's preview can arrive after it).
pub fn better(a: Option<Done>, b: Done) -> Done {
    match a {
        Some(a) if a.seq > b.seq || (a.seq == b.seq && !a.coarse && b.coarse) => a,
        _ => b,
    }
}

/// Run `f` on `retained`; after a panic, forget the image it may have left half drawn.
fn guarded(retained: &mut Retained, f: impl FnOnce(&mut Retained) -> Option<Done>) -> Option<Done> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(retained))) {
        Ok(d) => d,
        Err(_) => {
            retained.clear();
            None
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Worker {
    tx: std::sync::mpsc::Sender<(u64, Job)>,
    rx: std::sync::mpsc::Receiver<Done>,
    /// Jobs submitted so far.
    submitted: u64,
    /// The newest job the thread is done with: rendered (or skipped for a newer one) and the UI
    /// woken for it.
    finished: Arc<std::sync::atomic::AtomicU64>,
    /// The watchdog is drawing a late preview, or has one to hand over and wake the UI for.
    previewing: Arc<std::sync::atomic::AtomicBool>,
    /// The images around the view ([`Surround`]) from their thread.
    surround_rx: std::sync::mpsc::Receiver<Done>,
    /// The newest request handed to the surround thread, and the newest it is done with (its image
    /// handed over and the UI woken, or none needed).
    surround_asked: Arc<std::sync::atomic::AtomicU64>,
    surround_done: Arc<std::sync::atomic::AtomicU64>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Worker {
    pub fn new(ctx: egui::Context) -> Self {
        Self::with_renders(ctx, Renders::default())
    }

    pub(crate) fn with_renders(ctx: egui::Context, mut renders: Renders) -> Self {
        let (tx, jobs) = std::sync::mpsc::channel::<(u64, Job)>();
        let (done_tx, rx) = std::sync::mpsc::channel::<Done>();
        let finished = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let done_with = finished.clone();
        // The window that renders with it (each window has its own worker).
        let viewport = ctx.viewport_id();
        // The request being rendered from scratch without a preview, and when it started, for the
        // watchdog; the newest request refined so far.
        let (watch, watched) = std::sync::mpsc::channel::<(u64, Job, std::time::Instant)>();
        let refined = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let refined_seen = refined.clone();
        let previewing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let busy = previewing.clone();
        let watchdog_busy = previewing.clone();
        let (late_tx, late_rx) = std::sync::mpsc::channel::<(u64, u64, NodeId, View)>();
        let (preview_tx, preview_ctx) = (done_tx.clone(), ctx.clone());
        let watchdog =
            std::thread::Builder::new().name("figcraft-render-preview".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
                let mut retained = Retained::default();
                let after = std::time::Duration::from_secs_f64(PREVIEW_AFTER_MS / 1000.0);
                while let Ok((mut seq, mut job, mut started)) = watched.recv() {
                    // Wait out the threshold; a newer arming means that render is over.
                    loop {
                        match watched.recv_timeout(after.saturating_sub(started.elapsed())) {
                            Ok(newer) => (seq, job, started) = newer,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    // Busy from before it looks at the render until its preview is handed over and the
                    // UI woken, so `in_flight` holds until then: once the full render is done (stored
                    // before the render thread's `finished`), this sees it and hands over nothing.
                    busy.store(true, std::sync::atomic::Ordering::SeqCst);
                    let still_rendering = || refined_seen.load(std::sync::atomic::Ordering::SeqCst) < seq;
                    let mut sent = true;
                    if still_rendering()
                        && let Some(d) = preview_with(&job, &mut retained)
                        && still_rendering()
                    {
                        let _ = late_tx.send((seq, d.uid, d.page, d.view.clone()));
                        sent = preview_tx.send(answering(d, seq)).is_ok();
                        preview_ctx.request_repaint_of(viewport);
                    }
                    busy.store(false, std::sync::atomic::Ordering::SeqCst);
                    if !sent {
                        break;
                    }
                }
            });
        if let Err(e) = watchdog {
            log::error!("render preview thread: {e}");
        }
        // The image around the view, on a thread of its own so it never holds up the canvas image:
        // the render thread hands it each request it has refined, the newest queued one wins.
        let (around_tx, around) = std::sync::mpsc::channel::<(u64, Job)>();
        let (surround_tx, surround_rx) = std::sync::mpsc::channel::<Done>();
        let surround_ctx = ctx.clone();
        let surround_asked = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let surround_done = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (asked, surrounded) = (surround_asked.clone(), surround_done.clone());
        let surrounding =
            std::thread::Builder::new().name("figcraft-render-surround".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
                let mut surround = Surround::default();
                while let Ok((mut seq, mut job)) = around.recv() {
                    while let Ok(newer) = around.try_recv() {
                        (seq, job) = newer;
                    }
                    if let Some(d) = surround.render(&job) {
                        if surround_tx.send(d).is_err() {
                            break;
                        }
                        surround_ctx.request_repaint_of(viewport);
                    }
                    surrounded.store(seq, std::sync::atomic::Ordering::SeqCst);
                }
            });
        if let Err(e) = surrounding {
            log::error!("render surround thread: {e}");
        }
        let spawned = std::thread::Builder::new().name("figcraft-render".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
            let mut next = None;
            loop {
                let Some((mut seq, mut job)) = next.take().or_else(|| jobs.recv().ok()) else { break };
                // Skip to the newest queued job.
                while let Ok(newer) = jobs.try_recv() {
                    (seq, job) = newer;
                }
                // A page the GPU canvas draws goes there. Past a frame's worth a full frame (a
                // drag at a high zoom), the frame is drawn at fewer pixels so it keeps up with the
                // pointer; the UI asks for the sharp one when the interaction stops, and that job
                // (`refine`) is never drawn small.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let preview = renders.gpu_wants_preview(&job);
                    let mut drawn = false;
                    if preview && let Some(d) = renders.gpu(&job, seq, true) {
                        if done_tx.send(d).is_err() {
                            break;
                        }
                        ctx.request_repaint_of(viewport);
                        drawn = true;
                    }
                    // A quick page (and the UI's refine) is drawn at the screen's resolution. A
                    // preview is left alone: the next job supersedes it while the drag goes on.
                    if !preview && let Some(d) = renders.gpu(&job, seq, false) {
                        if done_tx.send(d).is_err() {
                            break;
                        }
                        ctx.request_repaint_of(viewport);
                        done_with.store(seq, std::sync::atomic::Ordering::Release);
                        continue;
                    }
                    if drawn {
                        done_with.store(seq, std::sync::atomic::Ordering::Release);
                        continue;
                    }
                }
                if let Some(d) = renders.preview(&job) {
                    if done_tx.send(answering(d, seq)).is_err() {
                        break;
                    }
                    ctx.request_repaint_of(viewport);
                    // A newer request makes refining this one moot: it gets its own preview. Wait
                    // for one as the browser does ([`SETTLE_MS`], or the last full render's time
                    // when shorter): a full render can't be stopped, so one started between two
                    // steps of a zoom held every later step up for as long as it took.
                    let wait = std::time::Duration::try_from_secs_f64(renders.full_ms_so_far() / 1000.0)
                        .map_or(std::time::Duration::ZERO, |full| full.min(std::time::Duration::from_millis(SETTLE_MS)));
                    match jobs.recv_timeout(wait) {
                        Ok(newer) => {
                            next = Some(newer);
                            continue;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                if renders.wants_late_preview(&job) {
                    // Without the watchdog (it failed to start) there is just no preview.
                    let _ = watch.send((seq, job.clone(), std::time::Instant::now()));
                }
                let done = renders.refine(&job);
                refined.store(seq, std::sync::atomic::Ordering::SeqCst);
                if done.is_none() {
                    while watchdog_busy.load(std::sync::atomic::Ordering::SeqCst) {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                }
                for (shown_for, uid, page, view) in late_rx.try_iter() {
                    if shown_for == seq && done.is_none() {
                        renders.late_preview_stayed(uid, page, view);
                    }
                }
                let refined_job = done.is_some();
                if let Some(d) = done
                    && done_tx.send(answering(d, seq)).is_err()
                {
                    break;
                }
                if refined_job && job.highlighter_generation.is_none() {
                    // Asked before the send (and before this request counts as done), so `in_flight`
                    // holds until the surround thread is done with it. Without that thread (it failed
                    // to start) the page colour shows past the edge.
                    asked.store(seq, std::sync::atomic::Ordering::SeqCst);
                    if around_tx.send((seq, job)).is_err() {
                        asked.store(0, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                ctx.request_repaint_of(viewport);
                done_with.store(seq, std::sync::atomic::Ordering::SeqCst);
            }
        });
        if let Err(e) = spawned {
            log::error!("render thread: {e}");
        }
        Self { tx, rx, submitted: 0, finished, previewing, surround_rx, surround_asked, surround_done }
    }

    pub fn submit(&mut self, job: Job) {
        if self.tx.send((self.submitted + 1, job)).is_ok() {
            self.submitted += 1;
        }
    }

    /// Whether a submitted job is still rendering or hasn't woken the UI yet, the watchdog's late
    /// preview and the image around the view included (a finished image may still wait for
    /// [`Self::poll`] or [`Self::surround`]).
    pub fn in_flight(&self) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        self.finished.load(SeqCst) < self.submitted
            || self.previewing.load(SeqCst)
            || self.surround_done.load(SeqCst) < self.surround_asked.load(SeqCst)
    }

    /// The best of the renders finished since the last poll ([`better`]).
    pub fn poll(&mut self) -> Option<Done> {
        let mut best = None;
        while let Ok(d) = self.rx.try_recv() {
            best = Some(better(best, d));
        }
        best
    }

    /// The newest image around the view ([`Surround`]) finished since the last call.
    pub fn surround(&mut self) -> Option<Done> {
        self.surround_rx.try_iter().last()
    }
}

/// The browser's worker: renders inline, one image a frame: a preview first when one is due, the
/// refined image once no newer request came for [`SETTLE_MS`] (a zoom has paused), right away
/// when no preview came first (a pan, an edit). Built everywhere so tests run it.
pub struct Inline {
    ctx: egui::Context,
    pending: Option<Job>,
    /// Requests submitted so far.
    submitted: u64,
    previewed: bool,
    /// Whether the pending job's preview was shown (its refinement then waits to settle).
    preview_shown: bool,
    /// When that preview was handed over: the wait counts from there, not from the request, since
    /// rendering the preview itself can take longer than the wait (the page is blocked meanwhile,
    /// so no newer request could have come).
    since: Instant,
    /// How long to wait after a preview, at most: `wait` is this capped by the last full render's
    /// time, so a page whose renders are quick is not held coarse for longer than one would take.
    settle: std::time::Duration,
    /// The wait for the pending job's preview.
    wait: std::time::Duration,
    renders: Renders,
    /// See [`Self::texture_holds`].
    holds: Option<u64>,
}

#[cfg(target_arch = "wasm32")]
pub type Worker = Inline;

impl Inline {
    pub fn new(ctx: egui::Context) -> Self {
        Self::with_settle(ctx, std::time::Duration::from_millis(SETTLE_MS))
    }
    /// Refining a preview after `settle` without newer requests (tests: zero, the next frame).
    pub fn with_settle(ctx: egui::Context, settle: std::time::Duration) -> Self {
        Self {
            ctx,
            pending: None,
            submitted: 0,
            previewed: false,
            preview_shown: false,
            since: Instant::now(),
            settle,
            wait: settle,
            renders: Renders::default(),
            holds: None,
        }
    }
    /// Previewing when renders from scratch take at least `ms` (tests: 0, whatever the machine).
    #[cfg(test)]
    pub fn with_threshold(mut self, ms: f64) -> Self {
        self.renders = Renders::with_threshold(ms);
        self
    }
    pub fn submit(&mut self, job: Job) {
        self.pending = Some(job);
        self.submitted += 1;
        self.previewed = false;
        self.preview_shown = false;
    }
    /// Whether a request is still to be refined (a preview's wait counts).
    pub fn in_flight(&self) -> bool {
        self.pending.is_some()
    }
    /// shortcut: the browser renders on the page's own thread, so it keeps no image around the view
    /// (one would hold the page up); draw one there once the canvas renders on a wasm thread (#1500).
    pub fn surround(&mut self) -> Option<Done> {
        None
    }
    /// Tell the worker which of its images the canvas's texture holds ([`Done::frame`]; `None`:
    /// none of them, or not for sure). The next image comes as patches of that one when that is
    /// all that changed ([`Pixels::Patches`]); without this, every image comes whole.
    pub fn texture_holds(&mut self, frame: Option<u64>) {
        self.holds = frame;
    }
    pub fn poll(&mut self) -> Option<Done> {
        self.poll_at(Instant::now())
    }
    /// [`Self::poll`] as of `now` (tests pass the time, so a busy machine can't stretch the wait).
    pub fn poll_at(&mut self, now: Instant) -> Option<Done> {
        if !self.previewed {
            self.previewed = true;
            if let Some(d) = self.pending.as_ref().and_then(|job| self.renders.preview(job)) {
                self.preview_shown = true;
                self.since = now;
                let full = std::time::Duration::try_from_secs_f64(self.renders.full_ms_so_far() / 1000.0);
                self.wait = full.map_or(self.settle, |full| full.min(self.settle));
                self.ctx.request_repaint_after(self.wait);
                return Some(answering(d, self.submitted));
            }
        }
        if self.pending.is_some() && self.preview_shown {
            let waited = now.saturating_duration_since(self.since);
            if waited < self.wait {
                self.ctx.request_repaint_after(self.wait - waited);
                return None;
            }
        }
        let job = self.pending.as_ref()?;
        match self.renders.refine_for(job, STEP_MS, self.holds) {
            Refined::Done(d) => {
                self.pending = None;
                d.map(|d| answering(d, self.submitted))
            }
            Refined::More => {
                self.ctx.request_repaint();
                None
            }
            Refined::Shown(d) => {
                self.ctx.request_repaint();
                Some(answering(d, self.submitted))
            }
        }
    }
}

/// Render synchronously from scratch (tests, screenshots).
pub fn render_now(job: &Job) -> Option<Done> {
    run(job, &job.view, &mut Retained::default(), false)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod gpu_job_tests {
    use super::*;

    fn job(doc: Document, page: NodeId) -> Job {
        Job {
            doc: Arc::new(doc),
            page,
            view: View { origin: (0.0, 0.0), scale: 1.0, width: 400, height: 300 },
            outline: false,
            outline_extras: figcraft_render::Outline::default(),
            outlined: Vec::new(),
            skip: Vec::new(),
            solo: None,
            proof: false,
            dots: None,
            dark_sections: false,
            uid: 1,
            highlighter_generation: None,
            live: figcraft_render::Live::default(),
            zoom_preview: true,
            refine: false,
            gpu: false,
            at: Instant::now(),
        }
    }

    /// The GPU canvas draws only when the preference asks for it: off by default.
    #[test]
    fn the_gpu_canvas_runs_only_when_the_preference_is_on() {
        let d = Document::new("gpu preference");
        let p = d.first_page().unwrap();
        assert!(!gpu_job(&job(d.clone(), p)), "off by default");
        assert!(gpu_job(&Job { gpu: true, ..job(d.clone(), p) }), "the preference asks for the GPU");
        assert!(!gpu_job(&Job { gpu: true, outline: true, ..job(d, p) }), "outline mode is the CPU renderer's");
    }

    /// With the preference off the CPU canvas is the one it always was: every frame drawn from the
    /// document, its effects on the CPU. Only the GPU canvas's fallback keeps layers, and only then
    /// may its effects use the window's GPU — exports never do, whatever the preference says.
    #[test]
    fn the_cpu_canvas_keeps_layers_and_accelerates_only_for_the_gpu_preference() {
        let d = Document::new("cpu canvas");
        let p = d.first_page().unwrap();
        let off = options(&job(d.clone(), p));
        assert_eq!(off.doc_id, 0, "off: nothing is kept between frames");
        assert!(!off.accelerate, "off: the effects stay on the CPU");
        let on = options(&Job { gpu: true, ..job(d, p) });
        assert_eq!(on.doc_id, 1, "on: the fallback's layers are kept");
        assert!(on.accelerate, "on: the fallback's effects may use the window's GPU");
    }

    #[test]
    fn a_preview_comes_only_after_a_slow_full_frame_of_the_same_zoom() {
        let d = Document::new("preview");
        let p = d.first_page().unwrap();
        let j = job(d, p);
        let mut r = Renders::with_threshold(0.0);
        assert!(!r.gpu_wants_preview(&j), "no measure yet: the first frame is drawn full");
        r.full_ms = 30.0;
        assert!(!r.gpu_wants_preview(&j), "a slow frame of another zoom says nothing about this one");
        r.last = Some((j.uid, j.page, j.view.scale));
        assert!(r.gpu_wants_preview(&j), "a slow frame of this zoom is previewed while dragging");
        assert!(!r.gpu_wants_preview(&Job { refine: true, ..j.clone() }), "the sharp frame the UI asked for");
        assert!(!r.gpu_wants_preview(&Job { zoom_preview: false, ..j.clone() }), "pixel preview is sharp");
        r.full_ms = 5.0;
        assert!(!r.gpu_wants_preview(&j), "a quick frame is not previewed");
    }

    /// An edit at the view already on screen is drawn full and shown, never a coarse preview. A
    /// coarse frame at the same place is dropped by `shows` while the older refined frame stays up,
    /// so previewing an edit left it invisible until the view moved (the glass-pane bug: edit a
    /// property, nothing changes until you pan or drag).
    #[test]
    fn an_edit_at_the_drawn_view_is_never_previewed() {
        let d = Document::new("edit not preview");
        let p = d.first_page().unwrap();
        let j = job(d, p);
        let mut r = Renders::with_threshold(0.0);
        // A slow full frame was drawn at exactly this view: `last_view` records it.
        r.full_ms = 30.0;
        r.last = Some((j.uid, j.page, j.view.scale));
        r.last_view = Some((j.uid, j.page, j.view.clone()));
        // An edit (same view, same doc/page/scale) must be drawn full, not previewed.
        assert!(!r.gpu_wants_preview(&j), "an edit at the drawn view is drawn full, never a preview");
        // A pan (the same zoom and size but the origin moved) is an interaction: it may preview.
        let panned = Job { view: View { origin: (j.view.origin.0 + 40.0, j.view.origin.1), ..j.view.clone() }, ..j.clone() };
        assert!(r.gpu_wants_preview(&panned), "a pan off the drawn view is previewed while it moves");
    }

    #[test]
    fn the_gpu_canvas_takes_plain_canvas_jobs() {
        let d = Document::new("gpu job");
        let p = d.first_page().unwrap();
        let mut j = Job { gpu: true, ..job(d, p) };
        assert!(gpu_job(&j));
        j.outline = true;
        assert!(!gpu_job(&j), "outline mode is the CPU renderer's");
        j.outline = false;
        j.outlined = vec![p];
        assert!(!gpu_job(&j), "outlines for the selection are the CPU renderer's");
        j.outlined.clear();
        j.skip = vec![p];
        assert!(!gpu_job(&j), "skipped layers are the CPU renderer's");
        j.skip.clear();
        j.solo = Some(p);
        assert!(!gpu_job(&j), "the focus view is the CPU renderer's");
        j.solo = None;
        j.proof = true;
        assert!(!gpu_job(&j), "soft proof is the CPU renderer's");
        j.proof = false;
        j.dots = Some(figcraft_render::Dots {
            step: 20.0,
            size: 1.0,
            color: figcraft_color::Color::BLACK,
            faded: figcraft_color::Color::BLACK,
            lines: false,
            major: 2,
        });
        assert!(!gpu_job(&j), "a board's grid is the CPU renderer's");
        j.dots = None;
        assert!(gpu_job(&j));
    }
}
