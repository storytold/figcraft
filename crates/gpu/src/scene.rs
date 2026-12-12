//! Document → vello scene: what the GPU canvas draws (see `docs/gpu-rasterizer.md`).
//!
//! Geometry is the renderer's: [`figcraft_render::node_outline`] builds a node's outline (shapes,
//! vectors, booleans and text as glyph outlines), so both rasterizers draw the same paths. This
//! module only turns outlines and paints into vello commands, and refuses — with a reason — what
//! it cannot draw exactly yet, which makes the canvas fall back to the CPU for that frame.
//!
//! In P2/P3 it also supports a small set of visible effects by splitting effect nodes out of the
//! main scene into per-effect sub-scenes (see [`EffectPlan`]); the canvas blurs those with a wgpu
//! compute pass before compositing them back in.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use figcraft_color::{BlendMode, Color, Gradient, GradientKind, Paint, PaintKind};
use figcraft_doc::{Document, EffectKind, Node, NodeId, NodeKind};
use figcraft_geom::Affine;
use figcraft_render::paint::{Prepared, prepare_at};
use figcraft_render::{FillRule, Pixmap, View, node_outline};
use tiny_skia::{FilterQuality, SpreadMode, Transform};
use vello::Scene;
use vello::kurbo::{Affine as KAffine, Point, Rect as KRect, Stroke};
use vello::peniko::color::DynamicColor;
use vello::peniko::{
    BlendMode as PBlend, Blob, Brush, Color as PColor, ColorStop, ColorStops, Compose, Extend, Fill, Gradient as PGradient, ImageAlphaType,
    ImageBrush, ImageData, ImageFormat, ImageQuality, ImageSampler, Mix,
};

/// Why a page can't be drawn on the GPU yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    /// A visible effect (shadow, blur, glass, grain): drawn by GPU passes in a later phase.
    Effect,
    /// A paint the scene builder doesn't draw exactly (a skewed linear gradient, plus-darker).
    Paint,
    /// A stroke shape it doesn't draw yet (inside/outside, dashes, variable width, brushes, arrows).
    Stroke,
    /// A mask (its pixels, or how it covers its siblings).
    Mask,
    /// Clipping, opacity or blend in a place the builder doesn't handle.
    Structure,
}

impl Unsupported {
    /// A short reason for logs.
    pub fn reason(self) -> &'static str {
        match self {
            Unsupported::Effect => "an effect",
            Unsupported::Paint => "a paint",
            Unsupported::Stroke => "a stroke",
            Unsupported::Mask => "a mask",
            Unsupported::Structure => "a structure",
        }
    }
}

/// Deepest nesting drawn (the renderer's export cap).
const MAX_DEPTH: usize = 64;

/// The page's background colour, drawn under the scene.
pub fn background(doc: &Document, page: NodeId) -> Color {
    match doc.node(page).map(|p| &p.kind) {
        Some(NodeKind::Page { background, .. }) => *background,
        _ => Color::DEFAULT_PAGE,
    }
}

/// The key of a page-level node's encoded scene: its subtree, the view and the zoom — or `None`
/// when its pixels are not its own (a mask reads its siblings).
pub(crate) fn node_scene_key(doc: &Document, view: &View, id: NodeId) -> Option<u64> {
    let n = doc.node(id)?;
    if !n.visible || n.opacity <= 0.0 || n.is_mask {
        return None;
    }
    Some(step_key(doc, view, &[id]))
}

/// The key of a page-level node's own pixels: its subtree, the view and the zoom — plus the
/// document's shape and text layout, so a drag re-encodes only what it changed.
pub fn step_key(doc: &Document, view: &View, ids: &[NodeId]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut sources = std::collections::HashSet::new();
    for id in ids {
        if let Some(n) = doc.node(*id) {
            node_hash(doc, n, 0, true).hash(&mut h);
            hash_pattern_sources(doc, n, 0, &mut sources, &mut h);
        }
    }
    images_hash(doc).hash(&mut h);
    (doc.next_id(), doc.node_count()).hash(&mut h);
    figcraft_text::layout_generation().hash(&mut h);
    doc.color_profile.hash(&mut h);
    for v in [view.origin.0, view.origin.1, view.scale].into_iter().map(f64::to_bits) {
        v.hash(&mut h);
    }
    (view.width, view.height).hash(&mut h);
    h.finish()
}

/// A digest of the document's images (`doc.images`), by key and bytes: an edit to an image
/// changes the pixels of everything that paints it, without changing the nodes.
fn images_hash(doc: &Document) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (key, image) in &doc.images {
        key.hash(&mut h);
        image.width.hash(&mut h);
        image.height.hash(&mut h);
        if let Some(bytes) = image.bytes() {
            bytes.hash(&mut h);
        } else {
            image.byte_len().hash(&mut h);
        }
    }
    h.finish()
}

/// Hash the source of every pattern `n`'s subtree paints with (fills, strokes, a text run's own
/// fills), and their sources in turn: an edit there changes the pixels without changing `n`.
/// `seen` hashes each source once, so sources that pattern each other end.
fn hash_pattern_sources(doc: &Document, n: &Node, depth: usize, seen: &mut std::collections::HashSet<NodeId>, h: &mut impl Hasher) {
    if depth > MAX_DEPTH {
        return;
    }
    let spans = if let NodeKind::Text(t) = &n.kind { t.spans() } else { Vec::new() };
    let runs = spans.iter().filter_map(|(_, _, s)| s.fills.as_deref()).flatten();
    for p in n.fills.iter().chain(&n.strokes).chain(runs) {
        if let PaintKind::Pattern(pt) = &p.kind
            && seen.insert(NodeId(pt.source))
        {
            pt.source.hash(h);
            if let Some(src) = doc.node(NodeId(pt.source)) {
                node_hash(doc, src, 0, true).hash(h);
                hash_pattern_sources(doc, src, depth + 1, seen, h);
            }
        }
    }
    for c in &n.children {
        if let Some(cn) = doc.node(*c) {
            hash_pattern_sources(doc, cn, depth + 1, seen, h);
        }
    }
}

/// Draw one child of `page` into `out` — its kept encoded scene when `layers` has it under the
/// node's key, else encoded now and kept.
fn draw_top(
    doc: &Document,
    _page: NodeId,
    view: &View,
    layers: &mut dyn Layers,
    id: NodeId,
    out: &mut Scene,
    effect_plans: &mut Vec<EffectPlan>,
    ordered_entries: &mut Vec<NodeEntry>,
) -> Result<(), Unsupported> {
    // Only hash the node (its subtree and every image) when this build can reuse it.
    let key = layers.caching().then(|| node_scene_key(doc, view, id)).flatten();
    let mut b = Builder { doc, scene: Some(Scene::new()), no_strokes: Vec::new(), effect_plans: Vec::new(), effect_ancestor: false };
    b.node(id, view.transform(), 0)?;
    let Some(scene) = b.scene.take() else { return Ok(()) };

    let is_effect_node = !b.effect_plans.is_empty();
    let entry = NodeEntry { id, scene: scene.clone(), is_effect_node };
    ordered_entries.push(entry);

    if is_effect_node {
        effect_plans.extend(b.effect_plans);
        // Effect node's scene is already captured in the entry; do NOT append to main out
        // (canvas composites from effect_plans). But keep a tiny cached version around.
        if let Some(key) = key {
            layers.keep_node(key, Arc::new(scene));
        }
        return Ok(());
    }

    if let Some(key) = key
        && let Some(kept) = layers.cached_node(key)
    {
        out.append(&kept, None);
    } else if let Some(key) = key {
        layers.keep_node(key, Arc::new(scene.clone()));
        out.append(&scene, None);
    } else {
        out.append(&scene, None);
    }
    Ok(())
}

/// A layer's pixels for the scene to draw.
#[derive(Clone)]
pub struct Layer {
    pub image: ImageData,
    pub size: (u32, u32),
}

/// Where a node's effect layer goes. P1 keeps only the encoded-scene cache (a drag re-encodes only
/// what changed); every effect-layer method of the old trait is gone.
pub trait Layers {
    /// Whether this build reuses (and so needs) per-node encoded-scene keys at all. Computed keys
    /// hash every image in the document, so a build that never caches must not compute them.
    fn caching(&self) -> bool {
        false
    }
    /// A page-level node's encoded scene from an earlier frame under `key` (its subtree, the view
    /// and the zoom): what a drag reuses instead of encoding the node again.
    fn cached_node(&mut self, _key: u64) -> Option<Arc<Scene>> {
        None
    }
    /// Keep `scene` as the encoded scene for `key` (the GPU canvas does; exports build every frame).
    fn keep_node(&mut self, _key: u64, _scene: Arc<Scene>) {}
}

/// Refuses effect layers: a build without a device.
pub struct NoLayers;

impl Layers for NoLayers {}

/// One visible node in draw order — the canvas walks this incrementally so it can snapshot
/// "what's been drawn so far" before each BackgroundBlur node to blur as its backdrop.
#[derive(Clone)]
pub struct NodeEntry {
    pub id: NodeId,
    /// This node's own content (fills + children + strokes, already in page coordinates,
    /// pre-isolated with opacity/blend push_layer when needed).
    pub scene: Scene,
    /// True if this node has any effect the GPU pipeline handles — its content is NOT in main_scene,
    /// the canvas handles it through a corresponding [`EffectPlan`] in the incremental path.
    pub is_effect_node: bool,
}

/// Draw page `page` of `doc` as seen through `view` into a vello scene, returning both the main
/// flat scene, the effect plans the canvas must blur and composite, and ordered node entries for
/// the incremental path BackgroundBlur needs.
pub struct Build {
    /// All non-effect nodes already drawn in z-order. Effect nodes (LayerBlur, DropShadow,
    /// BackgroundBlur) are intentionally absent — the canvas composites them later from
    /// [`Self::effect_plans`].
    pub main_scene: Scene,
    /// Per-node effect plans: LayerBlur, DropShadow, and BackgroundBlur (uniform only).
    pub effect_plans: Vec<EffectPlan>,
    /// Every visible top-level child node of the page in draw order, with its pre-built content scene.
    /// The canvas walks this incrementally when any node has a BackgroundBlur so it can snapshot
    /// "everything before this node" for the blur's backdrop.
    pub ordered_entries: Vec<NodeEntry>,
}

/// Draw page `page` of `doc` as seen through `view`, encoding it for the GPU canvas.
pub fn build(doc: &Document, page: NodeId, view: &View) -> Result<Build, Unsupported> {
    build_with(doc, page, view, &mut NoLayers)
}

/// Draw page `page` of `doc` as seen through `view`, reusing page-level nodes' encoded scenes
/// from `layers` when they did not change. Same output as [`build`].
pub fn build_with(doc: &Document, page: NodeId, view: &View, layers: &mut dyn Layers) -> Result<Build, Unsupported> {
    let Some(p) = doc.node(page) else {
        return Ok(Build { main_scene: Scene::new(), effect_plans: Vec::new(), ordered_entries: Vec::new() });
    };
    let mut main_scene = Scene::new();
    let mut effect_plans = Vec::new();
    let mut ordered_entries = Vec::new();
    for c in &p.children {
        draw_top(doc, page, view, layers, *c, &mut main_scene, &mut effect_plans, &mut ordered_entries)?;
    }
    Ok(Build { main_scene, effect_plans, ordered_entries })
}

struct Builder<'a> {
    doc: &'a Document,
    /// `None` while only checking whether the page is supported.
    scene: Option<Scene>,
    /// Layers whose strokes are left out (they are painted after their children's).
    no_strokes: Vec<NodeId>,
    /// Node-level effect plans the canvas must blur and composite after this scene finishes.
    #[allow(dead_code)]
    effect_plans: Vec<EffectPlan>,
    /// An effect node is being drawn: a child with a supported effect here would need compositing
    /// inside its parent's clip/opacity, which the canvas does not do, so effects nested under
    /// another effect are refused (they fall back to the CPU) instead of drawn in the wrong place.
    effect_ancestor: bool,
}

/// Whether `n` carries anything the GPU canvas refuses in this frame. Rejects a node if it
/// has any mask, a plus-darker blend, or an effect kind the GPU pipeline cannot draw yet.
///
/// P1/P2/P3 together draw shapes, vectors, booleans, text, image/pattern fills, gradients,
/// per-paint blend, per-node opacity/blend, uniform layer blur, uniform drop shadow and
/// uniform background blur. Everything else (progressive blur, inner shadow, noise, glass,
/// texture effects, shader effects, masks, plus-darker) falls back to the CPU.
fn unsupported_feature(n: &Node) -> Option<Unsupported> {
    if n.is_mask {
        return Some(Unsupported::Mask);
    }
    if n.blend == BlendMode::PlusDarker {
        return Some(Unsupported::Structure);
    }
    effect_refusals(n)
}

impl Builder<'_> {
    fn children(&mut self, id: NodeId, xf: Affine, depth: usize) -> Result<(), Unsupported> {
        let Some(n) = self.doc.node(id) else { return Ok(()) };
        let reverse = n.layout.as_ref().is_some_and(|l| l.reverse_z);
        let ids: Vec<NodeId> = n.children.clone();
        if reverse {
            for c in ids.iter().rev() {
                self.node(*c, xf, depth)?;
            }
        } else {
            for c in ids {
                self.node(c, xf, depth)?;
            }
        }
        Ok(())
    }

    fn node(&mut self, id: NodeId, parent_xf: Affine, depth: usize) -> Result<(), Unsupported> {
        if depth > MAX_DEPTH {
            return Err(Unsupported::Structure);
        }
        let Some(n) = self.doc.node(id) else { return Ok(()) };
        if !n.visible || n.opacity <= 0.0 {
            return Ok(());
        }
        if let Some(e) = unsupported_feature(n) {
            return Err(e);
        }
        let xf = parent_xf * n.transform;

        // Node with supported visible effects: split off into EffectPlans; the canvas blurs and
        // composites them at runtime. We skip drawing anything from this node into the main scene
        // so the GPU pipeline composes the blurred image instead.
        //
        // Check first for an actionable effect (cheaper than encoding the whole content), and
        // refuse effects nested under another effect: the canvas draws an effect's blurred image
        // as a whole, so a child effect would need compositing inside its parent's clip and
        // opacity, which it does not do — such frames must fall back to the CPU, not draw the
        // child in the wrong place or silently drop it.
        let effectful = has_actionable_effect(n);
        if effectful && self.effect_ancestor {
            return Err(Unsupported::Effect);
        }
        if effectful {
            let plans = node_effect_plans(self.doc, n, xf)?;
            if !plans.is_empty() {
                self.effect_plans.extend(plans);
                return Ok(());
            }
        }
        let isolated = n.opacity < 1.0 || !matches!(n.blend, BlendMode::PassThrough | BlendMode::Normal);
        if isolated {
            self.push_layer(n);
        }
        self.content(n, xf, depth)?;
        if isolated && let Some(s) = &mut self.scene {
            s.pop_layer();
        }
        Ok(())
    }

    /// A layer for the node's opacity and blend mode, clipped to what the scene can see: the whole
    /// target (the builder doesn't know the view's bounds here; the canvas keeps its view).
    fn push_layer(&mut self, n: &Node) {
        self.push_blend_opacity(n.blend, n.opacity.clamp(0.0, 1.0));
    }

    /// A layer for a paint's own blend mode (`paint_layer`), clipped the same way.
    fn push_blend(&mut self, b: BlendMode) {
        self.push_blend_opacity(b, 1.0);
    }

    fn push_blend_opacity(&mut self, b: BlendMode, opacity: f32) {
        let Some(s) = &mut self.scene else { return };
        let target = KRect::new(0.0, 0.0, 32_768.0, 32_768.0);
        s.push_layer(Fill::NonZero, blend(b), opacity, KAffine::IDENTITY, &target);
    }

    fn pop_layer(&mut self) {
        if let Some(s) = &mut self.scene {
            s.pop_layer();
        }
    }

    /// Fills, children and strokes of `n`, without opacity, blend or effects.
    fn content(&mut self, n: &Node, xf: Affine, depth: usize) -> Result<(), Unsupported> {
        if matches!(n.kind, NodeKind::Page { .. } | NodeKind::Group) {
            return self.children(n.id, xf, depth + 1);
        }
        if matches!(n.kind, NodeKind::Text(_)) {
            return self.text(n, xf);
        }
        // The outline fills, clips children to rounded corners and strokes booleans.
        let outline = node_outline(self.doc, n);
        if let Some((path, rule)) = &outline
            && !path.is_empty()
        {
            for p in &n.fills {
                self.fill(p, path, *rule, (n.width, n.height), xf)?;
            }
        }
        if !matches!(n.kind, NodeKind::BooleanOp { .. }) && !n.hides_contents() {
            let clips = n.clip && n.kind.is_frame_like() && !n.children.is_empty();
            let clip = if clips { outline.as_ref().map(|(p, rule)| (p.clone(), *rule)) } else { None };
            if let Some((p, rule)) = &clip
                && let Some(s) = &mut self.scene
            {
                s.push_clip_layer(fill_rule(*rule), k_affine(xf), p);
            }
            self.children(n.id, xf, depth + 1)?;
            if clip.is_some()
                && let Some(s) = &mut self.scene
            {
                s.pop_layer();
            }
        }
        if n.has_visible_stroke()
            && !self.no_strokes.contains(&n.id)
            && let Some((path, _)) = &outline
        {
            self.strokes(n, path, (n.width, n.height), xf, false)?;
        }
        Ok(())
    }

    /// A text node: one outline per run (a run with its own fills paints with them), the colour
    /// glyphs' own ink, the inner shadows over them, then the strokes — the renderer's order.
    fn text(&mut self, n: &Node, xf: Affine) -> Result<(), Unsupported> {
        let Some((layout, dy)) = figcraft_text::layout_node(n) else { return Ok(()) };
        let gxf = xf * Affine::translate((0.0, dy));
        let scale = gxf.determinant().abs().sqrt();
        let mut runs: std::collections::BTreeMap<usize, figcraft_geom::BezPath> = std::collections::BTreeMap::new();
        // Colour glyphs (emoji) carry their own ink, which draws instead of their outline.
        let mut ink: Vec<(usize, Ink)> = Vec::new();
        for g in &layout.glyphs {
            match g.color(scale) {
                Some(figcraft_text::ColorInk::Bitmap(bitmap, place)) => ink.push((g.style, Ink::Bitmap(bitmap, place))),
                Some(figcraft_text::ColorInk::Layers(layers)) => {
                    for layer in layers.iter() {
                        ink.push((g.style, Ink::Layer(g.layer_path(layer.gid), layer.rgba)));
                    }
                }
                None => runs.entry(g.style).or_default().extend(g.path().elements().iter().copied()),
            }
        }
        for d in &layout.decorations {
            runs.entry(d.style).or_default().extend(d.path().elements().iter().copied());
        }
        let size = (n.width, n.height);
        // Every run's fills (its ink included), in order: a run with ink and no outline draws only
        // that (a bitmap-only font).
        let mut styles: Vec<usize> = runs.keys().copied().chain(ink.iter().map(|(style, _)| *style)).collect();
        styles.sort_unstable();
        styles.dedup();
        for style in &styles {
            let fills = layout.styles.get(*style).and_then(|s| s.fills.as_ref()).unwrap_or(&n.fills);
            if let Some(path) = runs.get(style) {
                for p in fills {
                    self.fill(p, path, FillRule::Winding, size, gxf)?;
                }
            }
            for (_, item) in ink.iter().filter(|(s, _)| s == style) {
                match item {
                    Ink::Bitmap(bitmap, place) => self.glyph_bitmap(bitmap, gxf * *place),
                    Ink::Layer(path, rgba) => {
                        let c = Color::new(
                            f32::from(rgba[0]) / 255.0,
                            f32::from(rgba[1]) / 255.0,
                            f32::from(rgba[2]) / 255.0,
                            f32::from(rgba[3]) / 255.0,
                        );
                        self.fill(&Paint::solid(c), path, FillRule::Winding, size, gxf)?;
                    }
                }
            }
        }
        if n.has_visible_stroke() && !self.no_strokes.contains(&n.id) {
            // Glyph outlines are closed: inside and outside strokes clip to them.
            let rule = if n.stroke.sides.is_some() || (n.stroke.dashes.is_empty() && n.stroke.align != figcraft_doc::StrokeAlign::Center) {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            };
            for path in runs.values() {
                let band = figcraft_render::draw::stroke_area(n, path, true);
                for p in &n.strokes {
                    self.fill(p, band.as_ref(), rule, size, gxf)?;
                }
            }
        }
        Ok(())
    }

    /// A colour glyph's embedded bitmap (premultiplied RGBA) through `place`.
    fn glyph_bitmap(&mut self, bitmap: &Arc<figcraft_text::ColorBitmap>, place: Affine) {
        let (w, h) = (bitmap.width, bitmap.height);
        if w == 0 || h == 0 || bitmap.rgba.len() != (w as usize * h as usize * 4) {
            return;
        }
        // The layout caches the bitmaps, so the same one comes back every frame: its pixels are
        // handed to vello once.
        let key = (Arc::as_ptr(bitmap) as usize, w, h);
        let mut cache = glyph_images().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() >= MAX_IMAGES && !cache.contains_key(&key) {
            cache.clear();
        }
        let image = cache.entry(key).or_insert_with(|| ImageData {
            data: Blob::new(Arc::new(bitmap.rgba.clone())),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::AlphaPremultiplied,
            width: w,
            height: h,
        });
        let sampler = ImageSampler { x_extend: Extend::Pad, y_extend: Extend::Pad, quality: ImageQuality::Medium, alpha: 1.0 };
        let image: &ImageData = image;
        if let Some(s) = &mut self.scene {
            s.draw_image(ImageBrush { image, sampler }, k_affine(place));
        }
    }

    fn fill(&mut self, paint: &Paint, path: &figcraft_geom::BezPath, rule: FillRule, size: (f64, f64), xf: Affine) -> Result<(), Unsupported> {
        let Some(spec) = self.spec(paint, size, xf.determinant().abs().sqrt())? else { return Ok(()) };
        let isolated = paint_layer(paint.blend)?;
        if isolated {
            self.push_blend(paint.blend);
        }
        self.fill_spec(&spec, path, rule, xf);
        if isolated {
            self.pop_layer();
        }
        Ok(())
    }

    fn strokes(&mut self, n: &Node, path: &figcraft_geom::BezPath, size: (f64, f64), xf: Affine, text: bool) -> Result<(), Unsupported> {
        let props = &n.stroke;
        let scale = xf.determinant().abs().sqrt();
        let plain = props.align == figcraft_doc::StrokeAlign::Center
            && props.sides.is_none()
            && props.dashes.is_empty()
            && props.profile().is_none()
            && props.brush.is_none()
            && is_plain_cap(props.cap_start)
            && props.cap_start == props.cap_end;
        if text {
            // Glyph outlines are closed: inside and outside strokes clip to them.
            return Err(Unsupported::Stroke);
        }
        if plain {
            let stroke = Stroke::new(props.weight.max(0.0)).with_join(join(props.join)).with_caps(cap(props.cap_start));
            for p in &n.strokes {
                let Some(spec) = self.spec(p, size, scale)? else { continue };
                let isolated = paint_layer(p.blend)?;
                if isolated {
                    self.push_blend(p.blend);
                }
                self.stroke_spec(&spec, &stroke, path, xf);
                if isolated {
                    self.pop_layer();
                }
            }
            return Ok(());
        }
        // Everything else is the band the CPU paints — inside and outside strokes, per-side widths,
        // dashes, width profiles, brushes — as the renderer works its outline out, filled.
        let Some((band, rule)) = figcraft_render::stroke_fill(self.doc, n) else { return Err(Unsupported::Stroke) };
        for p in &n.strokes {
            let Some(spec) = self.spec(p, size, scale)? else { continue };
            let isolated = paint_layer(p.blend)?;
            if isolated {
                self.push_blend(p.blend);
            }
            self.fill_spec(&spec, band.as_ref(), rule, xf);
            if isolated {
                self.pop_layer();
            }
        }
        Ok(())
    }

    /// The paint's brush (`None`: it draws nothing), with its own blend mode's layer around it.
    fn spec(&self, paint: &Paint, size: (f64, f64), scale: f64) -> Result<Option<BrushSpec>, Unsupported> {
        if !paint.visible || paint.opacity <= 0.0 {
            return Ok(None);
        }
        let op = paint.opacity.clamp(0.0, 1.0);
        let spec = match &paint.kind {
            PaintKind::Solid { color } => {
                let c = color.with_alpha(color.a * op);
                if c.a <= 0.0 {
                    return Ok(None);
                }
                BrushSpec::Solid(pcolor(c))
            }
            PaintKind::Gradient(g) if g.kind != GradientKind::Diamond => {
                // vello's linear gradient is a projection onto its axis: a width handle that isn't
                // square to it (only imported files skew one) would draw different bands there.
                if !squared_linear(g, size) {
                    return Err(Unsupported::Paint);
                }
                BrushSpec::Gradient(gradient(g, op)?, Some(k_affine(handle_frame(g, size.0, size.1))))
            }
            // Images, pattern fills and diamond gradients are the renderer's own pixmaps — decoded,
            // filtered and cached there — drawn as vello's image brush through the renderer's own
            // image transform.
            PaintKind::Gradient(_) | PaintKind::Image(_) | PaintKind::Pattern(_) => {
                // The canvas is what this scene draws, so a large image comes as the smaller copy
                // the screen shows, as the CPU canvas draws it.
                let Some(Prepared::Pattern { pixmap, mode, quality: filter, opacity, transform }) =
                    prepare_at(paint, size.0, size.1, scale, self.doc, (0.0, 0.0), true)
                else {
                    // A missing image, a pattern past its depth: the CPU paints nothing either.
                    return Ok(None);
                };
                let sampler = ImageSampler { x_extend: extend(mode), y_extend: extend(mode), quality: quality(filter), alpha: opacity };
                BrushSpec::Image(image_data(&pixmap), sampler, ts_affine(transform))
            }
        };
        Ok(Some(spec))
    }

    fn fill_spec(&mut self, spec: &BrushSpec, path: &figcraft_geom::BezPath, rule: FillRule, xf: Affine) {
        let Some(s) = &mut self.scene else { return };
        s.fill(fill_rule(rule), k_affine(xf), &spec.brush(), spec.transform(), path);
    }

    fn stroke_spec(&mut self, spec: &BrushSpec, stroke: &Stroke, path: &figcraft_geom::BezPath, xf: Affine) {
        let Some(s) = &mut self.scene else { return };
        s.stroke(stroke, k_affine(xf), &spec.brush(), spec.transform(), path);
    }
}

/// A colour glyph's own ink: an embedded bitmap and where it goes, or one COLR layer (its outline
/// and colour).
enum Ink {
    Bitmap(Arc<figcraft_text::ColorBitmap>, Affine),
    Layer(figcraft_geom::BezPath, [u8; 4]),
}

/// A paint's brush. Owned because an image's data lives in the cache, past the paint's life.
enum BrushSpec {
    Solid(PColor),
    Gradient(PGradient, Option<KAffine>),
    /// The image, how to sample it, and the image-pixel → local mapping.
    Image(ImageData, ImageSampler, KAffine),
}

impl BrushSpec {
    fn brush(&self) -> Brush {
        match self {
            BrushSpec::Solid(c) => Brush::Solid(*c),
            BrushSpec::Gradient(g, _) => Brush::Gradient(g.clone()),
            BrushSpec::Image(image, sampler, _) => Brush::Image(ImageBrush { image: image.clone(), sampler: *sampler }),
        }
    }

    /// The brush's own space → local mapping (`None`: the brush has no space of its own).
    fn transform(&self) -> Option<KAffine> {
        match self {
            BrushSpec::Solid(_) => None,
            BrushSpec::Gradient(_, t) => *t,
            BrushSpec::Image(_, _, t) => Some(*t),
        }
    }
}

/// Whether a paint's own blend mode needs a vello layer around it (`Err` for plus-darker, which
/// vello can't compose: the CPU draws it).
fn paint_layer(b: BlendMode) -> Result<bool, Unsupported> {
    if b == BlendMode::PlusDarker {
        return Err(Unsupported::Paint);
    }
    Ok(!matches!(b, BlendMode::PassThrough | BlendMode::Normal))
}

/// An image's identity in the caches below: the pixmap's (or bitmap's) address and its size.
type ImageKey = (usize, u32, u32);

/// The pixmaps handed to vello, by [`ImageKey`] (with the image the scene draws).
type ImageCache = Mutex<HashMap<ImageKey, (Arc<Pixmap>, ImageData)>>;

/// The pixmaps handed to vello, kept so their `Blob` outlives the frame: vello's atlas only keeps
/// an image's slot while the same blob is asked for, and a new one would upload it again.
fn images() -> &'static ImageCache {
    static IMAGES: OnceLock<ImageCache> = OnceLock::new();
    IMAGES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The most images kept (a page with more re-uploads them next frame: still correct, only slower).
const MAX_IMAGES: usize = 256;

/// Colour glyphs' bitmaps handed to vello, by the layout's own cached bitmap: kept so their `Blob`
/// outlives the frame (a new one would be uploaded again).
fn glyph_images() -> &'static Mutex<HashMap<ImageKey, ImageData>> {
    static GLYPHS: OnceLock<Mutex<HashMap<ImageKey, ImageData>>> = OnceLock::new();
    GLYPHS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `pm` as a vello image, cached by the pixmap's own identity (the renderer caches decoded images,
/// so a photo's pixmap is the same one every frame).
fn image_data(pm: &Arc<Pixmap>) -> ImageData {
    let key = (Arc::as_ptr(pm) as usize, pm.width(), pm.height());
    let mut cache = images().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, data)) = cache.get(&key) {
        return data.clone();
    }
    let data = ImageData {
        data: Blob::new(Arc::new(pm.data().to_vec())),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width: pm.width(),
        height: pm.height(),
    };
    if cache.len() >= MAX_IMAGES {
        cache.clear();
    }
    cache.insert(key, (pm.clone(), data.clone()));
    data
}

fn extend(mode: SpreadMode) -> Extend {
    match mode {
        SpreadMode::Pad => Extend::Pad,
        SpreadMode::Repeat => Extend::Repeat,
        SpreadMode::Reflect => Extend::Reflect,
    }
}

fn quality(q: FilterQuality) -> ImageQuality {
    match q {
        FilterQuality::Nearest => ImageQuality::Low,
        FilterQuality::Bilinear | FilterQuality::Bicubic => ImageQuality::Medium,
    }
}

/// tiny-skia's transform (image pixels → local) as kurbo's.
fn ts_affine(t: Transform) -> KAffine {
    KAffine::new([f64::from(t.sx), f64::from(t.ky), f64::from(t.kx), f64::from(t.sy), f64::from(t.tx), f64::from(t.ty)])
}

/// Whether a linear gradient's width handle is square to its axis in a `w` × `h` box — the way the
/// canvas keeps it, so its colour bands cross the axis at right angles (see
/// [`figcraft_color::Gradient::square_linear_width`]).
fn squared_linear(g: &Gradient, (w, h): (f64, f64)) -> bool {
    if g.kind != GradientKind::Linear {
        return true;
    }
    let (w, h) = (w.max(1e-6), h.max(1e-6));
    let d = ((g.to.0 - g.from.0) * w, (g.to.1 - g.from.1) * h);
    let k = ((g.width.0 - g.from.0) * w, (g.width.1 - g.from.1) * h);
    let len = (d.0 * d.0 + d.1 * d.1).sqrt() * (k.0 * k.0 + k.1 * k.1).sqrt();
    if !len.is_finite() || len <= 1e-12 {
        return true;
    }
    ((d.0 * k.0 + d.1 * k.1) / len).abs() <= 1e-6
}

/// A gradient brush in its unit box (`(0,0)` → from, `(1,0)` → to; see
/// [`figcraft_render::paint`]), which the brush transform maps onto the shape's box.
fn gradient(g: &Gradient, opacity: f32) -> Result<PGradient, Unsupported> {
    let kind = match g.kind {
        GradientKind::Linear => PGradient::new_linear(Point::new(0.0, 0.0), Point::new(1.0, 0.0)),
        GradientKind::Radial => PGradient::new_radial(Point::new(0.0, 0.0), 1.0),
        GradientKind::Angular => PGradient::new_sweep(Point::new(0.0, 0.0), 0.0, std::f32::consts::TAU),
        GradientKind::Diamond => return Err(Unsupported::Paint),
    };
    let mut stops = ColorStops::new();
    stops.extend(
        g.sorted_stops()
            .into_iter()
            .map(|s| ColorStop { offset: s.position, color: DynamicColor::from_alpha_color(pcolor(s.color.with_alpha(s.color.a * opacity))) }),
    );
    Ok(kind.with_extend(Extend::Pad).with_stops(stops))
}

/// The unit-box → local mapping for a gradient's handles (the renderer's `handle_frame`).
fn handle_frame(g: &Gradient, w: f64, h: f64) -> Affine {
    let w = w.max(1e-6);
    let h = h.max(1e-6);
    let f = (g.from.0 * w, g.from.1 * h);
    let t = (g.to.0 * w, g.to.1 * h);
    let k = (g.width.0 * w, g.width.1 * h);
    Affine::new([t.0 - f.0, t.1 - f.1, k.0 - f.0, k.1 - f.1, f.0, f.1])
}

/// A node and everything under it, hashed by value (what it draws, not where it lives): two nodes
/// that draw the same thing hash the same, and an address the allocator hands out again cannot
/// pass for an unchanged node — what keying nodes by their `Arc` address got wrong once a drag
/// freed the last document. `own_transform` says whether the node's own placement is part of it.
fn node_hash(doc: &Document, n: &Node, depth: usize, own_transform: bool) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut copy = n.clone();
    if !own_transform {
        copy.transform = Affine::IDENTITY;
    }
    if serde_json::to_writer(HashSink(&mut h), &copy).is_err() {
        // Unserialisable is as good as changed: make the key unique.
        (n as *const Node as usize).hash(&mut h);
    }
    if depth < MAX_DEPTH {
        for c in &n.children {
            if let Some(cn) = doc.node(*c) {
                node_hash(doc, cn, depth + 1, true).hash(&mut h);
            }
        }
    }
    h.finish()
}

/// A writer that feeds serialized bytes to a hasher (no allocation).
struct HashSink<'a>(&'a mut std::collections::hash_map::DefaultHasher);

impl std::io::Write for HashSink<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn fill_rule(r: FillRule) -> Fill {
    match r {
        FillRule::EvenOdd => Fill::EvenOdd,
        FillRule::Winding => Fill::NonZero,
    }
}

fn k_affine(a: Affine) -> KAffine {
    KAffine::new(a.as_coeffs())
}

/// `figcraft_color::Color` (sRGB, straight alpha) → peniko.
pub fn pcolor(c: Color) -> PColor {
    PColor::new([c.r, c.g, c.b, c.a])
}

fn blend(b: BlendMode) -> PBlend {
    use BlendMode as B;
    let mix = match b {
        B::PassThrough | B::Normal => Mix::Normal,
        B::Darken => Mix::Darken,
        B::Multiply => Mix::Multiply,
        B::ColorBurn => Mix::ColorBurn,
        B::Lighten => Mix::Lighten,
        B::Screen => Mix::Screen,
        B::ColorDodge => Mix::ColorDodge,
        B::Overlay => Mix::Overlay,
        B::SoftLight => Mix::SoftLight,
        B::HardLight => Mix::HardLight,
        B::Difference => Mix::Difference,
        B::Exclusion => Mix::Exclusion,
        B::Hue => Mix::Hue,
        B::Saturation => Mix::Saturation,
        B::Color => Mix::Color,
        B::Luminosity => Mix::Luminosity,
        B::PlusLighter => Mix::Normal,
        B::PlusDarker => Mix::Normal,
    };
    let compose = match b {
        B::PlusLighter => Compose::Plus,
        _ => Compose::SrcOver,
    };
    PBlend::new(mix, compose)
}

fn join(j: figcraft_doc::StrokeJoin) -> vello::kurbo::Join {
    match j {
        figcraft_doc::StrokeJoin::Miter => vello::kurbo::Join::Miter,
        figcraft_doc::StrokeJoin::Bevel => vello::kurbo::Join::Bevel,
        figcraft_doc::StrokeJoin::Round => vello::kurbo::Join::Round,
    }
}

fn is_plain_cap(c: figcraft_doc::StrokeCap) -> bool {
    matches!(c, figcraft_doc::StrokeCap::None | figcraft_doc::StrokeCap::Round | figcraft_doc::StrokeCap::Square)
}

fn cap(c: figcraft_doc::StrokeCap) -> vello::kurbo::Cap {
    match c {
        figcraft_doc::StrokeCap::Round => vello::kurbo::Cap::Round,
        figcraft_doc::StrokeCap::Square => vello::kurbo::Cap::Square,
        _ => vello::kurbo::Cap::Butt,
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// P2/P3 effects: split effect nodes out of the main scene into per-effect plans.
// ──────────────────────────────────────────────────────────────────────────────

/// Whether `n` carries a visible effect the GPU pipeline turns into a plan (LayerBlur,
/// BackgroundBlur or DropShadow with some reach). A cheap check over the node's effect list,
/// done before encoding its content so an effect-free subtree is not encoded twice.
fn has_actionable_effect(n: &Node) -> bool {
    n.effects.iter().filter(|e| e.visible).any(|e| match &e.kind {
        EffectKind::LayerBlur(b) | EffectKind::BackgroundBlur(b) => b.radius.max(0.0) > 0.0,
        EffectKind::DropShadow(s) => s.radius > 0.0 || s.offset != (0.0, 0.0),
        _ => false,
    })
}

/// Whether a node has any visible effect kind we draw with the GPU pass pipeline.
/// Returns the list of plan descriptors the canvas needs; `None` means refuse this frame.
pub fn effect_refusals(n: &Node) -> Option<Unsupported> {
    for e in &n.effects {
        if !e.visible {
            continue;
        }
        match &e.kind {
            EffectKind::DropShadow(_) => {}
            EffectKind::LayerBlur(b) | EffectKind::BackgroundBlur(b) => {
                if b.is_progressive() {
                    return Some(Unsupported::Effect);
                }
            }
            EffectKind::InnerShadow(_) | EffectKind::Noise(_) | EffectKind::Texture(_) | EffectKind::Glass(_) | EffectKind::Shader(_) => {
                return Some(Unsupported::Effect);
            }
        }
    }
    None
}

/// A node-level effect plan the canvas must run: the node's content (and, for drop shadow,
/// its shadow source outline) are drawn into per-pass wgpu textures, blurred, then composited
/// back at the node's transform on the main scene.
#[derive(Clone)]
pub struct EffectPlan {
    pub node_id: NodeId,
    pub kind: EffectPlanKind,
    /// Node content (fills + children + strokes, no opacity/blend isolation) already in the page
    /// coordinate space — the canvas renders this into a wgpu texture to blur it, or to stack on
    /// top of the blur shadow.
    pub content_scene: Scene,
    /// Node transform (local → page).
    pub transform: Affine,
    /// The node's opacity — applied by the canvas to the blurred content.
    pub opacity: f32,
    /// The node's blend mode.
    pub blend: BlendMode,
    /// How many device pixels the canvas must reserve for this effect's intermediate texture
    /// around the node's own bounds — the node's own content bounds plus blur reach.
    pub page_bounds: (f64, f64, f64, f64),
}

#[derive(Clone)]
pub enum EffectPlanKind {
    /// Blur `content_scene` with `radius_du` document units; the blurred image replaces the
    /// node in the main scene. Canvas converts to device pixels via view scale.
    LayerBlur { radius_du: f64 },
    /// First draw the blurred shadow, then the full node content on top of it.
    DropShadow {
        /// Blurred outline fill already tinted with the shadow colour at `offset`.
        shadow_scene: Box<Scene>,
        /// Drop shadow blur radius in document units (canvas converts to device pixels).
        blur_radius_du: f64,
        /// Opacity to apply to the blurred shadow layer (shadow tint alpha only — no extra field).
        shadow_opacity: f32,
        /// Blend mode for the shadow layer.
        blend: BlendMode,
    },
    /// The canvas walks nodes incrementally and snapshots whatever has been drawn *before* this
    /// node into a backdrop texture, blurs it, then composites it masked to the node's
    /// [`EffectPlan::page_bounds`]. The node's own content is drawn on top of the blurred backdrop.
    BackgroundBlur {
        /// Background blur radius in document units (canvas converts to device pixels).
        blur_radius_du: f64,
    },
}

/// Draw `n`'s own content (fills, children, strokes) into `out`, transformed by `xf`.
/// No opacity/blend isolation — the caller owns the layer if it needs one.
#[allow(dead_code)]
fn draw_node_content(doc: &Document, n: &Node, xf: Affine, depth: usize, out: &mut Scene) -> Result<(), Unsupported> {
    if depth > MAX_DEPTH {
        return Err(Unsupported::Structure);
    }
    let mut child_b = Builder { doc, scene: Some(Scene::new()), no_strokes: Vec::new(), effect_plans: Vec::new(), effect_ancestor: false };
    child_b.content(n, xf, depth)?;
    if let Some(child_scene) = child_b.scene.take() {
        out.append(&child_scene, None);
    }
    Ok(())
}

/// Build the node's `EffectPlan`s (one LayerBlur plan, one DropShadow plan per shadow).
/// Skips InnerShadow / progressive / glass / noise / texture / shader — `effect_refusals`
/// already rejected nodes with those. Plans are in document units; the canvas applies view scale.
pub fn node_effect_plans(doc: &Document, n: &Node, page_xf: Affine) -> Result<Vec<EffectPlan>, Unsupported> {
    let Some(nn) = doc.node(n.id) else { return Ok(Vec::new()) };

    // First, draw the node's full content (fills + children + strokes, in page coords) once. A
    // refusal inside it (a mask, a nested effect, …) makes the whole frame the CPU's, so its error
    // is propagated rather than wrapped in a partial plan.
    let mut content_scene = Scene::new();
    let mut mini = Builder { doc, scene: Some(Scene::new()), no_strokes: Vec::new(), effect_plans: Vec::new(), effect_ancestor: true };
    mini.content(nn, page_xf, 0)?;
    if let Some(s) = mini.scene.take() {
        content_scene = s;
    }

    let page_bounds = compute_page_bounds(nn, page_xf);

    let mut plans = Vec::new();
    let mut last_layer_blur_radius: Option<f64> = None;
    let mut last_backdrop_blur_radius: Option<f64> = None;
    for e in nn.effects.iter().filter(|e| e.visible) {
        match &e.kind {
            EffectKind::LayerBlur(b) => {
                let r = b.radius.max(0.0);
                if r > 0.0 {
                    last_layer_blur_radius = Some(r);
                }
            }
            EffectKind::BackgroundBlur(b) => {
                let r = b.radius.max(0.0);
                if r > 0.0 {
                    last_backdrop_blur_radius = Some(r);
                }
            }
            EffectKind::DropShadow(s) => {
                if s.radius <= 0.0 && s.offset == (0.0, 0.0) {
                    continue;
                }
                let shadow_scene = build_shadow_scene(doc, nn, page_xf, s);
                plans.push(EffectPlan {
                    node_id: nn.id,
                    kind: EffectPlanKind::DropShadow {
                        shadow_scene: Box::new(shadow_scene),
                        blur_radius_du: s.radius.abs(),
                        shadow_opacity: s.color.a.clamp(0.0, 1.0),
                        blend: s.blend,
                    },
                    content_scene: content_scene.clone(),
                    transform: page_xf,
                    opacity: nn.opacity.clamp(0.0, 1.0),
                    blend: nn.blend,
                    page_bounds: shadow_page_bounds(page_bounds, s),
                });
            }
            _ => {}
        }
    }

    if let Some(r) = last_backdrop_blur_radius {
        plans.push(EffectPlan {
            node_id: nn.id,
            kind: EffectPlanKind::BackgroundBlur { blur_radius_du: r },
            content_scene: content_scene.clone(),
            transform: page_xf,
            opacity: nn.opacity.clamp(0.0, 1.0),
            blend: nn.blend,
            // For BackgroundBlur the page_bounds is exactly the node's own bounds — the blurred
            // backdrop is clipped to this rect inside the canvas composite (blur reach outside
            // the node is not visible to the user).
            page_bounds,
        });
    }

    if let Some(r) = last_layer_blur_radius {
        plans.push(EffectPlan {
            node_id: nn.id,
            kind: EffectPlanKind::LayerBlur { radius_du: r },
            content_scene,
            transform: page_xf,
            opacity: nn.opacity.clamp(0.0, 1.0),
            blend: nn.blend,
            page_bounds,
        });
    }

    Ok(plans)
}

/// `n`'s bounding box in page coordinates via a naive `(w, h) * transform` — effects grow it
/// in `node_effect_plans` for per-effect types we support.
fn compute_page_bounds(n: &Node, xf: Affine) -> (f64, f64, f64, f64) {
    let w = n.width.max(0.0);
    let h = n.height.max(0.0);
    let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
    let pts: Vec<_> = corners
        .iter()
        .map(|c| {
            let p = xf * figcraft_geom::Point::new(c.0, c.1);
            (p.x, p.y)
        })
        .collect();
    let min_x = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let max_x = pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let min_y = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let max_y = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
    (min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
}

/// Bounds the shadow effect needs (its blur radius + offset + spread reach on top of the
/// node's page-space box), so the canvas knows how much larger its intermediate texture must be.
/// All values are in document units; the canvas applies view scale before allocating.
fn shadow_page_bounds(base: (f64, f64, f64, f64), s: &figcraft_doc::Shadow) -> (f64, f64, f64, f64) {
    let (bx, by, bw, bh) = base;
    let reach = s.radius.abs() * 1.5 + s.spread.max(0.0) + s.offset.0.abs().max(s.offset.1.abs());
    (bx - reach, by - reach, bw + reach * 2.0, bh + reach * 2.0)
}

/// Build the shadow outline's fill Scene (local → page `page_xf`). Falls back to the node's
/// silhouette outline (from `node_outline`) if there are no per-shape silhouettes, so the
/// shadow is cast from a single cover path. Groups with no outline at all produce an empty
/// shadow_scene — the canvas will blur and draw nothing, which is correct.
fn build_shadow_scene(doc: &Document, n: &Node, page_xf: Affine, s: &figcraft_doc::Shadow) -> Scene {
    let mut out = Scene::new();
    let tint = Color::new(
        s.color.r.clamp(0.0, 1.0),
        s.color.g.clamp(0.0, 1.0),
        s.color.b.clamp(0.0, 1.0),
        1.0, // full tint; shadow alpha lives on the layer opacity
    );
    let solid = pcolor(tint);
    // shadow.offset is in document units — add it to the page-space transform.
    let at = page_xf * Affine::translate((s.offset.0, s.offset.1));
    let pxf = k_affine(at);

    if let Some(outlines) = figcraft_render::shadow::silhouette(doc, n) {
        for (path, rule) in outlines {
            out.fill(fill_rule(rule), pxf, solid, None, &k_path(&path));
        }
        return out;
    }
    // Fallback: node_outline() — a single silhouette covering the node bounds.
    if let Some((path, rule)) = node_outline(doc, n) {
        out.fill(fill_rule(rule), pxf, solid, None, &k_path(&path));
    }
    out
}

fn k_path(path: &figcraft_geom::BezPath) -> vello::kurbo::BezPath {
    let mut out = vello::kurbo::BezPath::new();
    for e in path.elements() {
        out.push(*e);
    }
    out
}
