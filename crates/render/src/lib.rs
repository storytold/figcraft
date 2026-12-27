//! The FigCraft renderer.
//!
//! [`render_view`] draws a page region at any zoom into a premultiplied RGBA pixmap (the canvas);
//! [`render_node`] rasterises one node for export at a scale. Everything is CPU (tiny-skia) so it
//! runs identically on desktop, in tests and in the browser.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod backdrop;
pub mod blur;
pub mod boolean;
pub mod dots;
pub mod draw;
mod export_depth;
pub mod fx;
pub mod glass;
pub mod grain;
pub mod image_profile;
mod image_stats;
pub mod images;
mod layer_budget;
pub mod lod;
pub mod paint;
pub mod pattern;
mod resample;
pub mod retained;
pub mod shader;
pub mod shadow;

pub use dots::Dots;
pub use draw::{at_layer_depth, layer_depth, node_outline, paint_bounds, stroke_fill, subtree_outline, ts_path};
pub use export_depth::{ExportDepthError, MAX_EXPORT_DEPTH, check_export_depth, check_export_depth_with_hidden};
pub use retained::{Begun, Retained, Steps, Work};
pub use tiny_skia::{FillRule, Pixmap};

use figcraft_color::{Color, ColorProfile};
use figcraft_doc::{Document, ExportFormat, NodeId, NodeKind};
use figcraft_geom::{Affine, Rect};

/// Which part of a page to draw, and how big.
#[derive(Clone, Debug)]
pub struct View {
    /// Page coordinate shown at the pixmap's top-left.
    pub origin: (f64, f64),
    /// Device pixels per page unit.
    pub scale: f64,
    pub width: u32,
    pub height: u32,
}

impl View {
    pub fn transform(&self) -> Affine {
        Affine::scale(self.scale) * Affine::translate((-self.origin.0, -self.origin.1))
    }
    pub fn page_rect(&self) -> Rect {
        let s = self.scale.max(1e-9);
        Rect::new(self.origin.0, self.origin.1, self.origin.0 + f64::from(self.width) / s, self.origin.1 + f64::from(self.height) / s)
    }
}

/// Outline mode's options: what it draws besides the shapes' outlines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    /// Hidden layers are outlined too.
    pub hidden: bool,
    /// Every layer's box is drawn (groups, text, vectors: where their outline isn't the box).
    pub bounds: bool,
    /// Light lines, for a dark page (set by the renderer from the page's colour).
    pub light: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Fill the background (None = transparent, e.g. export without page colour).
    pub background: Option<Color>,
    pub outline_mode: bool,
    /// What outline mode draws besides the shapes' outlines.
    pub outline: Outline,
    /// Layers drawn in outline mode (with their contents) whatever `outline_mode` says.
    pub outlined: Vec<NodeId>,
    /// Nodes to leave out (an editor drawing them itself).
    pub skip: Vec<NodeId>,
    /// Draw only this layer of the page, where it is (Dev Mode's focus view).
    pub solo: Option<NodeId>,
    /// A preview (the canvas): when zoomed out, approximate what's too small on screen to see in
    /// detail, see [`lod`]; at any zoom, draw a large image shown smaller than its pixels from a
    /// smaller copy (see [`images::shown`]). Off for everything that must be exact (exports,
    /// thumbnails); no effect in outline mode.
    pub lod: bool,
    pub magnified_image_pixels: bool,
    /// A dot grid over the background, under the layers (a board's canvas; drawn only where the
    /// background is).
    pub dots: Option<Dots>,
    /// The interface is dark: sections draw their preset colours in dark tones (see
    /// [`figcraft_doc::section_dark_tone`]). The canvas only; the stored colours are unchanged.
    pub dark_sections: bool,
    /// What code shaders read (Motion's preview plays them; still by default).
    pub live: Live,
}

/// What code shaders read while a prototype or an animation plays: seconds into their `time`, and
/// the pointer (page units), which each shader sees in its own layer's coordinates. The default,
/// time 0 and no pointer (read as the layer's centre), draws them still, as the editing canvas and
/// every export do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Live {
    pub time: f64,
    pub pointer: Option<figcraft_geom::Point>,
}

pub(crate) fn new_pixmap(w: u32, h: u32) -> Option<Pixmap> {
    let w = w.clamp(1, 16_384);
    let h = h.clamp(1, 16_384);
    Pixmap::new(w, h)
}

/// The largest backdrop radius (background blur, glass: see [`figcraft_doc::Effect::backdrop_radius`])
/// in the document (0 without any).
pub(crate) fn max_backdrop_blur(doc: &Document) -> f64 {
    doc.max_backdrop_radius()
}

/// How far (device pixels) a background blur of `radius` reads its backdrop at `scale`.
pub(crate) fn backdrop_reach(radius: f64, scale: f64) -> f64 {
    // The three box passes of a blur with sigma = radius / 2 reach at most 3 sigma + 3 pixels.
    if radius > 0.0 { radius * 1.5 * scale + 3.0 } else { 0.0 }
}

/// Renders started (bands of one render count once): glass keeps the shapes a later render asks
/// for again.
static RENDERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The number of the render that just started.
pub(crate) fn start_render() -> u64 {
    RENDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// The number of the latest render started.
pub(crate) fn render_number() -> u64 {
    RENDERS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Render a page region, splitting it into horizontal bands rendered in parallel (desktop).
pub fn render_view(doc: &Document, page: NodeId, view: &View, opts: &Options) -> Option<Pixmap> {
    render_view_with(doc, page, view, opts, max_backdrop_blur(doc))
}

/// [`render_view`], where `backdrop` is at least the largest backdrop radius of what it draws (a
/// retained render works it out for the page: a blur on another page then widens no band's
/// overlap).
pub(crate) fn render_view_with(doc: &Document, page: NodeId, view: &View, opts: &Options, backdrop: f64) -> Option<Pixmap> {
    start_render();
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(pool) = band_pool() {
        let threads = pool.current_num_threads().clamp(1, 16) as u32;
        let bands = threads.min(view.height / 96).max(1);
        if bands > 1
            && view.width.saturating_mul(view.height) > 300_000
            && let Some(p) = pool.install(|| render_bands_with(doc, page, view, opts, bands, backdrop))
        {
            return Some(p);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = backdrop;
    render_one(doc, page, view, opts)
}

/// [`render_part_with`] for backdrop radii up to the file's largest.
#[cfg(test)]
pub(crate) fn render_part(doc: &Document, page: NodeId, view: &View, opts: &Options) -> Option<Pixmap> {
    render_part_with(doc, page, view, opts, max_backdrop_blur(doc))
}

/// [`render_view`] for a part of a view a retained render redraws (the strips a pan uncovers, the
/// area of an edit): in parallel bands however few pixels it has, along its longer side (rows of a
/// tall strip, columns of a wide one), since what it costs is the layers it crosses (a shadow is
/// drawn whole for a sliver of it), not its pixels. `backdrop` is at least the largest backdrop
/// radius of what it draws.
pub(crate) fn render_part_with(doc: &Document, page: NodeId, view: &View, opts: &Options, backdrop: f64) -> Option<Pixmap> {
    start_render();
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(pool) = band_pool() {
        let threads = pool.current_num_threads().clamp(1, 16) as u32;
        let rendered = if view.height >= view.width {
            let bands = threads.min(view.height / 96);
            (bands > 1).then(|| pool.install(|| render_bands_with(doc, page, view, opts, bands, backdrop))).flatten()
        } else {
            let bands = threads.min(view.width / 96);
            (bands > 1).then(|| pool.install(|| render_columns_with(doc, page, view, opts, bands, backdrop))).flatten()
        };
        if rendered.is_some() {
            return rendered;
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = backdrop;
    render_one(doc, page, view, opts)
}

/// [`render_columns_with`] for backdrop radii up to the file's largest.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn render_columns(doc: &Document, page: NodeId, view: &View, opts: &Options, bands: u32) -> Option<Pixmap> {
    render_columns_with(doc, page, view, opts, bands, max_backdrop_blur(doc))
}

/// [`render_bands_with`] across: `bands` columns, overlapping by what background blurs read.
#[cfg(not(target_arch = "wasm32"))]
fn render_columns_with(doc: &Document, page: NodeId, view: &View, opts: &Options, bands: u32, backdrop: f64) -> Option<Pixmap> {
    use rayon::prelude::*;
    let band_w = view.width.div_ceil(bands.max(1));
    let overlap = overlap_for(backdrop, view, band_w)?;
    let s = view.scale.max(1e-9);
    let parts: Vec<(u32, Option<Pixmap>)> = (0..bands)
        .into_par_iter()
        .map(|i| {
            let x0 = i * band_w;
            let w = band_w.min(view.width.saturating_sub(x0)).max(1);
            let left = x0.saturating_sub(overlap);
            let right = (x0 + w + overlap).min(view.width).max(x0 + w);
            let v =
                View { origin: (view.origin.0 + f64::from(left) / s, view.origin.1), scale: view.scale, width: right - left, height: view.height };
            let own = tiny_skia::IntRect::from_xywh((x0 - left) as i32, 0, w, view.height.clamp(1, 16_384));
            (x0, render_one(doc, page, &v, opts).zip(own).and_then(|(p, r)| p.clone_rect(r)))
        })
        .collect();
    let mut out = new_pixmap(view.width, view.height)?;
    let copy = tiny_skia::PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
    for (x0, part) in parts {
        let part = part?;
        out.draw_pixmap(x0 as i32, 0, part.as_ref(), &copy, tiny_skia::Transform::identity(), None);
    }
    Some(out)
}

/// The stack a thread that renders needs (#1082). A level of the layer tree takes about 6.5 KB of
/// stack in a render (6.8 KB in a debug build), so the deepest render [`MAX_EXPORT_DEPTH`] allows,
/// pattern sources included, needs about 1.7 MB: more than the 2 MiB threads get by default once
/// the rest of the stack is counted, and over 4x margin here. The desktop app's main thread has the
/// same 8 MiB.
pub const RENDER_STACK: usize = 8 << 20;

/// The pool bands render on, with [`RENDER_STACK`] (rayon's own threads have 2 MiB); `None` when
/// it can't be made (bands then render on the calling thread, in one piece).
#[cfg(not(target_arch = "wasm32"))]
fn band_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().thread_name(|i| format!("figcraft-band-{i}")).stack_size(RENDER_STACK).build().ok()).as_ref()
}

/// [`render_bands_with`] for backdrop radii up to the file's largest.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn render_bands(doc: &Document, page: NodeId, view: &View, opts: &Options, bands: u32) -> Option<Pixmap> {
    render_bands_with(doc, page, view, opts, bands, max_backdrop_blur(doc))
}

/// Render `view` as `bands` horizontal bands in parallel. Bands overlap by what background blurs
/// read (`backdrop` is at least the largest backdrop radius of what they draw) and each keeps only
/// its own rows, so a backdrop never ends at a band's edge. `None` when a blur reaches past a whole
/// band (every band would render most of the view: render it in one piece instead).
#[cfg(not(target_arch = "wasm32"))]
fn render_bands_with(doc: &Document, page: NodeId, view: &View, opts: &Options, bands: u32, backdrop: f64) -> Option<Pixmap> {
    use rayon::prelude::*;
    let band_h = view.height.div_ceil(bands.max(1));
    let overlap = overlap_for(backdrop, view, band_h)?;
    let parts: Vec<(u32, Option<Pixmap>)> = (0..bands)
        .into_par_iter()
        .map(|i| {
            let y0 = i * band_h;
            (y0, render_band(doc, page, view, opts, y0, band_h, overlap))
        })
        .collect();
    let mut out = new_pixmap(view.width, view.height)?;
    for (y0, part) in parts {
        if let Some(part) = part {
            put_band(&mut out, y0, &part);
        }
    }
    Some(out)
}

/// [`overlap_for`] for backdrop radii up to the file's largest.
#[cfg(test)]
pub(crate) fn band_overlap(doc: &Document, view: &View, band_h: u32) -> Option<u32> {
    overlap_for(max_backdrop_blur(doc), view, band_h)
}

/// How many rows bands of `band_h` rows of `view` overlap (what background blurs of radii up to
/// `backdrop` read); `None` when that is more than a band.
pub(crate) fn overlap_for(backdrop: f64, view: &View, band_h: u32) -> Option<u32> {
    let overlap = backdrop_reach(backdrop, view.scale).ceil();
    (overlap.is_finite() && overlap <= f64::from(band_h)).then_some(overlap as u32)
}

/// The rows `y0 .. y0 + band_h` of `view` (fewer at the bottom), rendered with `overlap` rows
/// more each way and cut back to their own.
pub(crate) fn render_band(doc: &Document, page: NodeId, view: &View, opts: &Options, y0: u32, band_h: u32, overlap: u32) -> Option<Pixmap> {
    let s = view.scale.max(1e-9);
    let h = band_h.min(view.height.saturating_sub(y0)).max(1);
    let top = y0.saturating_sub(overlap);
    let bottom = (y0 + h + overlap).min(view.height).max(y0 + h);
    let v = View { origin: (view.origin.0, view.origin.1 + f64::from(top) / s), scale: view.scale, width: view.width, height: bottom - top };
    let part = render_one(doc, page, &v, opts);
    if overlap == 0 {
        return part;
    }
    let own = tiny_skia::IntRect::from_xywh(0, (y0 - top) as i32, view.width.clamp(1, 16_384), h);
    part.zip(own).and_then(|(p, r)| p.clone_rect(r))
}

/// Copy a band's rows into `out` at row `y0` (bands are as wide as the view: their rows go
/// straight into place).
pub(crate) fn put_band(out: &mut Pixmap, y0: u32, part: &Pixmap) {
    let row = out.width() as usize * 4;
    let start = y0 as usize * row;
    let width = out.width();
    let dst = out.data_mut();
    let n = part.data().len().min(dst.len().saturating_sub(start));
    if part.width() == width
        && let (Some(d), Some(s)) = (dst.get_mut(start..start + n), part.data().get(..n))
    {
        d.copy_from_slice(s);
    }
}

/// Render a page region on the calling thread.
pub fn render_view_single(doc: &Document, page: NodeId, view: &View, opts: &Options) -> Option<Pixmap> {
    start_render();
    render_one(doc, page, view, opts)
}

/// [`render_view_single`] as part of a render already started (one of its bands).
fn render_one(doc: &Document, page: NodeId, view: &View, opts: &Options) -> Option<Pixmap> {
    let mut pix = new_pixmap(view.width, view.height)?;
    let bg = opts.background.or_else(|| match doc.node(page).map(|p| &p.kind) {
        Some(NodeKind::Page { background, .. }) => Some(*background),
        _ => None,
    });
    if let Some(bg) = bg {
        pix.fill(paint::ts_color(bg));
        if let Some(d) = &opts.dots {
            dots::draw(&mut pix, view, d);
        }
    }
    let lod = opts.lod && !opts.outline_mode && view.scale <= lod::MAX_SCALE;
    let bounds = draw::Bounds::default();
    let ctx = draw::Ctx {
        doc,
        scale: view.scale,
        outline_mode: opts.outline_mode,
        outline: Outline { light: bg.is_some_and(Color::is_dark), ..opts.outline },
        outlined: &opts.outlined,
        skip: &opts.skip,
        lod,
        preview: opts.lod,
        magnified_image_pixels: opts.magnified_image_pixels,
        under: None,
        time: 0.0,
        live: opts.live,
        casting: false,
        masking: false,
        designed_letters: false,
        dark_sections: opts.dark_sections,
        bounds: &bounds,
    };
    let xf = view.transform();
    let Some(p) = doc.node(page) else { return Some(pix) };
    match opts.solo.filter(|id| *id != page && doc.page_of(*id) == Some(page)) {
        Some(id) => draw::draw_node(&ctx, &mut pix, id, xf * parent_transform(doc, id), 0),
        None => {
            for c in &p.children {
                draw::draw_node(&ctx, &mut pix, *c, xf, 0);
            }
        }
    }
    Some(pix)
}

/// Render several nodes (in z-order) into an existing pixmap through `view`.
pub fn render_nodes_into(doc: &Document, ids: &[NodeId], view: &View, pix: &mut Pixmap) {
    nodes_into(doc, ids, view, pix, Live::default(), None, (false, false));
}

/// [`render_nodes_into`] `live.time` seconds into animated GIFs, with code shaders reading `live`.
/// `masking`: they are part of a mask being drawn ([`draw::Ctx::masking`]); `designed`: see
/// [`draw::Ctx::designed_letters`].
fn nodes_into(
    doc: &Document,
    ids: &[NodeId],
    view: &View,
    pix: &mut Pixmap,
    live: Live,
    under: Option<&backdrop::Under>,
    (masking, designed): (bool, bool),
) {
    let bounds = draw::Bounds::default();
    let ctx = draw::Ctx {
        doc,
        scale: view.scale,
        outline_mode: false,
        outline: Outline::default(),
        outlined: &[],
        skip: &[],
        lod: false,
        preview: false,
        magnified_image_pixels: false,
        under,
        time: live.time,
        live,
        casting: false,
        masking,
        designed_letters: designed,
        dark_sections: false,
        bounds: &bounds,
    };
    // 0, but inside an exporter's [`at_layer_depth`] its depth: one cap for both (#1082).
    let depth = draw::layer_depth();
    for id in ids {
        draw::draw_node(&ctx, pix, *id, view.transform() * parent_transform(doc, *id), depth);
    }
}

/// The page transform of layer `id`'s parent.
fn parent_transform(doc: &Document, id: NodeId) -> Affine {
    doc.node(id).and_then(|n| n.parent).map(|p| doc.world_transform(p)).unwrap_or(Affine::IDENTITY)
}

/// How an export draws a node by itself (see [`render_alone`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alone {
    /// With its effects, opacity and blend, but its backdrop effects (background blur and glass
    /// read what lies under it: see [`backdrop::effects_beneath`]).
    WithEffects,
    /// Its content only: no effects, opacity or blend, and letters as designed, as the export that
    /// draws what they cast has them.
    Plain,
}

/// Node `id` drawn by itself into `view` (a mask layer as a plain layer), for exports that draw
/// what vectors can't (blurs, grain, shadows) as images. `in_mask`: it is part of a mask being
/// drawn, where a shown mask is drawn once and masks through that drawing.
pub fn render_alone(doc: &Document, id: NodeId, view: &View, how: Alone, in_mask: bool) -> Option<Pixmap> {
    let mut tmp = doc.clone();
    let n = tmp.node_mut(id)?;
    n.is_mask = false;
    match how {
        Alone::WithEffects => {
            n.effects.retain(|e| !matches!(e.kind, figcraft_doc::EffectKind::BackgroundBlur(_) | figcraft_doc::EffectKind::Glass(_)))
        }
        Alone::Plain => {
            n.effects.clear();
            n.opacity = 1.0;
            n.blend = figcraft_color::BlendMode::Normal;
        }
    }
    let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
    nodes_into(&tmp, &[id], view, &mut pix, Live::default(), None, (in_mask, how == Alone::Plain));
    Some(pix)
}

/// The page area node `id` paints into with its effects (blurs, shadows and texture reach past
/// its bounds): what an export rasterises of it.
pub fn raster_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let n = doc.node(id)?;
    let sc = doc.world_transform(id).determinant().abs().sqrt();
    let sc = if sc.is_finite() && sc > 0.0 { sc } else { 1.0 };
    let m = draw::effect_margin(n).abs() * sc;
    let m = if m.is_finite() { m } else { 0.0 };
    Some(doc.world_render_bounds(id)?.inflate(m, m))
}

/// The page-space rectangle a node exports: a clipping frame's box (plus its own effects), else
/// everything it paints, as the reference tool's exports frame it. Each layer counts the fill
/// and stroke outlines it draws (see [`drawn_bounds`]), so a stroke inside its frame leaves the
/// export the frame's size; the renderer's own bounds ([`Document::world_render_bounds`]) only
/// bound how far a stroke can reach. Drop shadows count as far as their blur radius (see
/// [`figcraft_doc::Node::own_export_bounds`]), and a layer inside that draws nothing (no visible
/// paint, effect or children) doesn't count. On a page drawn as the system draws
/// ([`Document::system_drawing`]) the area starts and ends on whole page pixels, and an unpainted
/// frame inside counts for its children only (as a vector mask, for the outline they mask with).
pub fn export_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let system = doc.system_drawing(id);
    let holder = |n: &figcraft_doc::Node| system && n.id != id && n.kind.is_frame_like() && n.paints_nothing();
    let own = |n: &figcraft_doc::Node, world: Affine| {
        if holder(n) && !n.clip && n.is_mask && n.mask_type == figcraft_doc::MaskType::Vector {
            use figcraft_geom::kurbo::Shape;
            let (mut outline, _) = subtree_outline(doc, n, 0)?;
            outline.apply_affine(world);
            return (!outline.elements().is_empty()).then(|| outline.bounding_box());
        }
        // What masks by its outline reaches as far as it whatever it paints, and the layer exported
        // counts with its box.
        let masks = n.is_mask && n.mask_type == figcraft_doc::MaskType::Vector;
        let whole = system && (masks || n.id == id && n.kind.is_frame_like());
        (whole || !n.draws_nothing() && !holder(n)).then(|| {
            let letters = || system.then(|| draw::system_text_bounds(n, world, n.id == id)).flatten().map(|b| n.grow_by_export_effects(b));
            drawn_bounds(doc, n, world).or_else(letters).unwrap_or_else(|| n.own_export_bounds(world))
        })
    };
    // A layer that draws nothing at all exports at its box.
    doc.world_render_bounds_with(id, &own, &|n, kids| n.grow_by_export_effects(kids))
        .or_else(|| doc.world_render_bounds(id))
        .map(|b| if system { whole_pixels(b) } else { b })
}

/// `b` grown to whole page pixels. A side that only the noise of arithmetic keeps off one is on it:
/// files hold places rounded to a few decimals, or worked out in single precision.
fn whole_pixels(b: Rect) -> Rect {
    const HAIR: f64 = 0.01;
    let side = |from: f64, to: f64| match ((from + HAIR).floor(), (to - HAIR).ceil()) {
        (a, b) if a < b => (a, b),
        // Next to nothing, on such a side: the pixels it is in.
        _ => (from.floor(), to.ceil()),
    };
    let ((x0, x1), (y0, y1)) = (side(b.x0, b.x1), side(b.y0, b.y1));
    Rect::new(x0, y0, x1, y1)
}

/// The page area `n` paints itself under `world` (its children aside), measured on the outlines
/// it draws: its fill's and its stroke's (joins, caps and alignment as drawn), grown by its
/// effects (as an export frames them). A dashed stroke counts as a solid one too, so where the dashes fall doesn't change the
/// size, and as its dashes, whose square ends can stand out past it round a curve. `None` where
/// those outlines don't cover what it paints: text (glyphs and their
/// strokes), a layer without an outline of its own, and drop shadows whose spread grows the
/// outline (see [`figcraft_doc::Node::outline_spreads`]).
fn drawn_bounds(doc: &Document, n: &figcraft_doc::Node, world: Affine) -> Option<Rect> {
    if matches!(n.kind, NodeKind::Text(_)) || n.outline_spreads().next().is_some() {
        return None;
    }
    let shape = match n.kind {
        NodeKind::BooleanOp { .. } => node_outline(doc, n).map(|(p, _)| p),
        _ => figcraft_doc::geometry::shape_path(n),
    };
    let stroke = stroke_fill(doc, n).map(|(p, _)| p);
    let solid = (!n.stroke.dashes.is_empty())
        .then(|| {
            let mut undashed = n.clone();
            undashed.stroke.dashes.clear();
            stroke_fill(doc, &undashed).map(|(p, _)| p)
        })
        .flatten();
    let placed = |p: &figcraft_geom::BezPath| {
        use figcraft_geom::kurbo::Shape;
        let mut p = p.clone();
        p.apply_affine(world);
        (!p.elements().is_empty()).then(|| p.bounding_box())
    };
    let drawn = [shape.as_ref().and_then(placed), stroke.as_deref().and_then(placed), solid.as_deref().and_then(placed)]
        .into_iter()
        .flatten()
        .reduce(|a, b| a.union(b))?;
    Some(n.grow_by_export_effects(drawn))
}

/// Rasterise one node at `scale` (export). Transparent background.
pub fn render_node(doc: &Document, id: NodeId, scale: f64) -> Option<Pixmap> {
    render_node_at(doc, id, scale, Live::default())
}

/// [`render_node`] `live.time` seconds into animated GIFs, with code shaders reading `live` (the
/// presenter plays them).
pub fn render_node_at(doc: &Document, id: NodeId, scale: f64, live: Live) -> Option<Pixmap> {
    area_at(doc, &[id], None, export_bounds(doc, id)?, scale, live)
}

/// Rasterise `ids` (bottom to top) over page area `b` at `scale` (export): the image starts at the
/// area's top-left and its sides round up to whole pixels. `None` past 16384 pixels a side.
pub fn render_area(doc: &Document, ids: &[NodeId], b: Rect, scale: f64) -> Option<Pixmap> {
    area_at(doc, ids, None, b, scale, Live::default())
}

/// [`render_area`] as [`render_node_at`] draws it.
pub fn render_area_at(doc: &Document, ids: &[NodeId], b: Rect, scale: f64, live: Live) -> Option<Pixmap> {
    area_at(doc, ids, None, b, scale, live)
}

/// [`render_area`] for an export of layers that sit among `page_layers` (the page's top-level
/// layers, in z-order): a background blur or glass in `ids` reads what lies under the first of
/// them on that page, clipped to the area (#2213). Only `ids` are drawn; the layers above stay
/// out. Without such an effect it is [`render_area`].
pub fn render_area_over(doc: &Document, ids: &[NodeId], page_layers: &[NodeId], b: Rect, scale: f64) -> Option<Pixmap> {
    area_at(doc, ids, Some((page_layers, (0.0, 0.0))), b, scale, Live::default())
}

/// [`render_area_over`] for layers on their way `by` (page units) from where `doc` has them (a
/// drag): they are drawn as they are in `doc`, over area `b`, but their background blur or glass
/// reads what lies under them `by` away, so the image shows them as they look there, moved back.
pub fn render_area_moved(doc: &Document, ids: &[NodeId], page_layers: &[NodeId], b: Rect, scale: f64, by: (f64, f64)) -> Option<Pixmap> {
    area_at(doc, ids, Some((page_layers, by)), b, scale, Live::default())
}

/// The most pixels a side of a [`render_area`] image can have.
pub const MAX_AREA_SIDE: u32 = 16_384;

/// The pixel size (width, height) [`render_area`] gives page area `b` at `scale`, before the
/// [`MAX_AREA_SIDE`] check: an export that fails can say what it asked for.
pub fn area_pixels(b: Rect, scale: f64) -> (f64, f64) {
    let scale = area_scale(scale);
    ((b.width() * scale - 1e-6).ceil().max(1.0), (b.height() * scale - 1e-6).ceil().max(1.0))
}

fn area_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 { scale.min(64.0) } else { 1.0 }
}

fn area_at(doc: &Document, ids: &[NodeId], over: Option<(&[NodeId], (f64, f64))>, b: Rect, scale: f64, live: Live) -> Option<Pixmap> {
    let (w, h) = area_pixels(b, scale);
    let scale = area_scale(scale);
    let max = f64::from(MAX_AREA_SIDE);
    if !(w <= max && h <= max && b.x0.is_finite() && b.y0.is_finite()) {
        return None;
    }
    let view = View { origin: (b.x0, b.y0), scale, width: w as u32, height: h as u32 };
    let mut pix = new_pixmap(view.width, view.height)?;
    // What the backdrop effects read: the page under the first layer, with the margin they reach.
    let reach = over.and_then(|_| {
        ids.iter()
            .flat_map(|i| doc.subtree(*i))
            .filter_map(|i| doc.node(i))
            .filter(|n| n.visible && backdrop::has_effects(n))
            .map(|n| backdrop::pad(n, scale))
            .max()
    });
    let beneath = match (over, ids.first(), reach) {
        (Some((layers, by)), Some(first), Some(m)) => {
            let m = i32::try_from(m).unwrap_or(0);
            let p = f64::from(m) / scale;
            let around = View {
                origin: (b.x0 + by.0 - p, b.y0 + by.1 - p),
                scale,
                width: view.width.saturating_add(m.unsigned_abs() * 2),
                height: view.height.saturating_add(m.unsigned_abs() * 2),
            };
            backdrop::render_beneath(doc, layers, *first, &around).map(|back| (back, m))
        }
        _ => None,
    };
    let under = beneath.as_ref().map(|(back, m)| backdrop::Under::new(back, (*m, *m), None));
    nodes_into(doc, ids, &view, &mut pix, live, under.as_ref(), (false, false));
    Some(pix)
}

/// Composite the pixels over opaque white, as a JPG (which has no alpha) shows them.
pub fn flatten_over_white(p: &mut Pixmap) {
    // Premultiplied: white under a pixel adds what its alpha leaves uncovered.
    for [r, g, b, a] in p.data_mut().as_chunks_mut::<4>().0.iter_mut() {
        let under = 255 - *a;
        *r = r.saturating_add(under);
        *g = g.saturating_add(under);
        *b = b.saturating_add(under);
        *a = 255;
    }
}

/// Un-premultiply into straight RGBA8 bytes.
pub fn to_rgba8(p: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity(p.data().len());
    for px in p.data().as_chunks::<4>().0 {
        let a = px.get(3).copied().unwrap_or(0);
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            let un = |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
            out.extend_from_slice(&[
                un(px.first().copied().unwrap_or(0)),
                un(px.get(1).copied().unwrap_or(0)),
                un(px.get(2).copied().unwrap_or(0)),
                a,
            ]);
        }
    }
    out
}

/// Bring a render of a document in `profile` into sRGB, the space the screen and the system
/// clipboard expect (out-of-gamut colours clip). A no-op for sRGB documents.
pub fn to_srgb(pix: &mut Pixmap, profile: ColorProfile) {
    profile.conversion_to(ColorProfile::Srgb).apply_pixels(pix.data_mut());
}

/// Encode `img` with `craft_image_codecs` into `format`.
fn encode_with_codec(
    img: &craft_image_codecs::Image,
    format: craft_image_codecs::Format,
    opts: &craft_image_codecs::EncodeOptions,
) -> Result<Vec<u8>, String> {
    craft_image_codecs::encode(img, format, opts).map_err(|e| e.to_string())
}

/// Build a `craft_image_codecs::Image` from straight RGBA8 or RGB8 bytes.
fn codec_image(
    p: &Pixmap,
    layout: craft_image_codecs::ChannelLayout,
    data: Vec<u8>,
    icc: Option<Vec<u8>>,
    cicp: Option<craft_image_codecs::Cicp>,
) -> Result<craft_image_codecs::Image, String> {
    let mut img = craft_image_codecs::Image::from_u8(p.width(), p.height(), layout, data).map_err(|e| e.to_string())?;
    img.icc = icc;
    img.cicp = cicp;
    Ok(img)
}

/// Encode as PNG, with an `iCCP` chunk (and optional `cICP` chunk) when given.
fn png_with(p: &Pixmap, icc: Option<Vec<u8>>, cicp: Option<craft_image_codecs::Cicp>) -> Result<Vec<u8>, String> {
    let embed_icc = icc.is_some();
    let img = codec_image(p, craft_image_codecs::ChannelLayout::Rgba, to_rgba8(p), icc, cicp)?;
    let opts = craft_image_codecs::EncodeOptions { embed_icc, embed_metadata: false, ..Default::default() };
    encode_with_codec(&img, craft_image_codecs::Format::Png, &opts)
}

/// Encode as JPEG over `background` (JPEG has no alpha), with an ICC profile when given.
fn jpeg_with(p: &Pixmap, background: Color, quality: u8, icc: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    let rgba = to_rgba8(p);
    let bg = background.to_rgba8();
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    for px in rgba.as_chunks::<4>().0 {
        let a = u32::from(px.get(3).copied().unwrap_or(0));
        for c in 0..3 {
            let s = u32::from(px.get(c).copied().unwrap_or(0));
            let b = u32::from(bg.get(c).copied().unwrap_or(255));
            rgb.push(((s * a + b * (255 - a) + 127) / 255) as u8);
        }
    }
    let embed_icc = icc.is_some();
    let img = codec_image(p, craft_image_codecs::ChannelLayout::Rgb, rgb, icc, None)?;
    let opts = craft_image_codecs::EncodeOptions {
        jpeg_quality: quality.clamp(1, 100),
        jpeg_chroma_subsampling: false, // Preserve full chroma resolution from before the shared codec cutover.
        embed_icc,
        embed_metadata: false,
        ..Default::default()
    };
    encode_with_codec(&img, craft_image_codecs::Format::Jpeg, &opts)
}

/// Encode as lossless WebP, with an ICC profile when given.
fn webp_with(p: &Pixmap, icc: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    let embed_icc = icc.is_some();
    let img = codec_image(p, craft_image_codecs::ChannelLayout::Rgba, to_rgba8(p), icc, None)?;
    let opts = craft_image_codecs::EncodeOptions { webp_lossless: true, embed_icc, embed_metadata: false, ..Default::default() };
    encode_with_codec(&img, craft_image_codecs::Format::WebP, &opts)
}

/// Encode as PNG (untagged).
pub fn encode_png(p: &Pixmap) -> Result<Vec<u8>, String> {
    png_with(p, None, None)
}

/// Encode as JPEG over `background` (JPEG has no alpha).
pub fn encode_jpeg(p: &Pixmap, background: Color, quality: u8) -> Result<Vec<u8>, String> {
    jpeg_with(p, background, quality, None)
}

/// Encode as lossless WebP.
pub fn encode_webp(p: &Pixmap) -> Result<Vec<u8>, String> {
    webp_with(p, None)
}

/// Encode an export in `format` (PNG, JPEG over white, WebP) tagged with the document's colour
/// `profile`. An sRGB PNG gets an `sRGB` chunk; a Display P3 PNG gets the profile as `iCCP` plus
/// `cICP` code points; a JPEG embeds the ICC profile, sRGB too (JPEG has no small sRGB marker);
/// a Display P3 WebP embeds it (an untagged WebP is read as sRGB). JPEG at quality 90. SVG, PDF and
/// Vector Drawable are not pixel formats: an error.
pub fn encode_export(p: &Pixmap, format: ExportFormat, profile: ColorProfile) -> Result<Vec<u8>, String> {
    encode_export_with(p, format, profile, figcraft_doc::ExportSetting::DEFAULT_QUALITY)
}

/// [`encode_export`] with the JPEG `quality` (1-100); the other formats ignore it.
pub fn encode_export_with(p: &Pixmap, format: ExportFormat, profile: ColorProfile, quality: u8) -> Result<Vec<u8>, String> {
    let icc = (!profile.is_srgb()).then(|| profile.icc());
    match format {
        ExportFormat::Png => {
            let cicp = (!profile.is_srgb()).then(|| {
                let [primaries, transfer, matrix, full_range] = profile.cicp();
                craft_image_codecs::Cicp {
                    primaries: u16::from(primaries),
                    transfer: u16::from(transfer),
                    matrix: u16::from(matrix),
                    full_range: full_range != 0,
                }
            });
            let png = png_with(p, icc, cicp)?;
            Ok(if profile.is_srgb() { png_insert_chunk(png, b"sRGB", &[0]) } else { png })
        }
        ExportFormat::Jpg => jpeg_with(p, Color::WHITE, quality, Some(profile.icc())),
        ExportFormat::Webp => webp_with(p, icc),
        ExportFormat::Svg | ExportFormat::Pdf | ExportFormat::VectorDrawable => Err(format!("{} is not a pixel format", format.label())),
    }
}

/// Insert a chunk right after a PNG's `IHDR` (where colour-space chunks go: before `PLTE` and
/// `IDAT`). Anything that isn't a PNG comes back unchanged.
pub fn png_insert_chunk(png: Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    const IHDR_END: usize = 8 + 8 + 13 + 4;
    let (Some(head), Some(rest)) = (png.get(..IHDR_END), png.get(IHDR_END..)) else { return png };
    if head.get(12..16) != Some(b"IHDR".as_slice()) {
        return png;
    }
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(data);
    let mut out = Vec::with_capacity(png.len() + 12 + data.len());
    out.extend_from_slice(head);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
    out.extend_from_slice(rest);
    out
}

#[cfg(test)]
mod abutting_tests;
#[cfg(test)]
mod area_moved_tests;
#[cfg(test)]
mod backdrop_shadow_tests;
#[cfg(test)]
mod backdrop_tests;
#[cfg(test)]
mod band_tests;
#[cfg(test)]
mod boolean_budget_tests;
#[cfg(test)]
mod boolean_cache_tests;
#[cfg(test)]
mod boolean_operand_rule_tests;
#[cfg(test)]
mod boolean_radius_tests;
#[cfg(test)]
mod bounds_memo_tests;
#[cfg(test)]
mod clip_cover_tests;
#[cfg(test)]
mod corner_fit_tests;
#[cfg(test)]
mod dots_tests;
#[cfg(test)]
mod downscaled_image_tests;
#[cfg(test)]
mod effect_order_tests;
#[cfg(test)]
mod effects_behaviour_tests;
#[cfg(test)]
mod export_framing_tests;
#[cfg(test)]
mod fig_round_trip_tests;
#[cfg(test)]
mod fill_blend_tests;
#[cfg(test)]
mod frame_stroke_order_tests;
#[cfg(test)]
mod gif_tests;
#[cfg(test)]
mod glass_bench_tests;
#[cfg(test)]
mod glass_cut_tests;
#[cfg(test)]
mod grain_tests;
#[cfg(test)]
mod group_effects_tests;
#[cfg(test)]
mod image_budget_tests;
#[cfg(test)]
mod image_profile_tests;
#[cfg(test)]
mod image_reuse_tests;
#[cfg(test)]
mod image_shadow_tests;
#[cfg(test)]
mod join_tests;
#[cfg(test)]
mod jpeg_sampling_tests;
#[cfg(test)]
mod large_doc_bench_tests;
#[cfg(test)]
mod large_image_tests;
#[cfg(test)]
mod lod_tests;
#[cfg(test)]
mod magnified_image_tests;
#[cfg(test)]
mod mask_bounds_tests;
#[cfg(test)]
mod outline_shadow_tests;
#[cfg(test)]
mod paint_behaviour_tests;
#[cfg(test)]
mod pan_bench_tests;
#[cfg(test)]
mod progressive_tests;
#[cfg(test)]
mod real_file_bench_tests;
#[cfg(test)]
mod render_depth_tests;
#[cfg(test)]
mod retained_edit_tests;
#[cfg(test)]
mod retained_page_tests;
#[cfg(test)]
mod retained_tests;
#[cfg(test)]
mod rtl_list_tests;
#[cfg(test)]
mod section_tone_tests;
#[cfg(test)]
mod shader_tests;
#[cfg(test)]
mod shadow_silhouette_tests;
#[cfg(test)]
mod shown_mask_tests;
#[cfg(test)]
mod solo_tests;
#[cfg(test)]
mod spread_tests;
#[cfg(test)]
mod stroke_fringe_tests;
#[cfg(test)]
mod stroke_reach_tests;
#[cfg(test)]
mod system_text_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unclipped_spread_tests;
#[cfg(test)]
mod video_fill_tests;
#[cfg(test)]
mod width_tests;
#[cfg(test)]
mod zoom_bench_tests;
