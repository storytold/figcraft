//! Plus darker in the PDF. PDF has no such blend mode, so a layer that blends by it (its own
//! blend, a paint's or a shadow's) is drawn by the renderer over what lies under it within its
//! bounds, and the PDF gets an image of what that changes: drawn normally over what the PDF has
//! already drawn there, it gives the pixels the PNG export has.
//!
//! What lies under it is what the layer blends with: the layers the renderer composites together
//! before the result goes on (a [`Scope`]). Where that is a layer of its own (an isolating group,
//! a group with opacity), a mask's layers or a mask's own drawing, what lies under it is that
//! content, and the image goes inside the PDF's group for it, which then goes on as before.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use figcraft_color::{BlendMode, Paint};
use figcraft_doc::{Document, EffectKind, Node, NodeId, NodeKind};
use figcraft_render::{Pixmap, View, backdrop};
use krilla::surface::Surface;

use crate::draw::{Exporter, MAX_DEPTH};
use crate::raster::Raster;

/// Layers the renderer composites together before the result goes onto what lies under them:
/// what a blend inside reaches. Outside any, the page.
pub(crate) enum Scope {
    /// A layer drawn by itself first (see [`own_layer`]): its content.
    Layer(NodeId),
    /// The layers `mask` applies to (in z-order), or (no `mask`) a mask layer drawn into its soft
    /// mask.
    Run { mask: Option<NodeId>, layers: Vec<NodeId> },
}

/// Whether `n` blends anything by plus darker: itself, a visible fill, stroke or text run paint,
/// or a visible shadow.
pub(crate) fn uses_plus_darker(n: &Node) -> bool {
    let paints = |ps: &[Paint]| ps.iter().any(|p| p.visible && p.blend == BlendMode::PlusDarker);
    let kind = match &n.kind {
        NodeKind::Vector { network } => network.regions.iter().any(|r| r.fills.as_deref().is_some_and(paints)),
        NodeKind::Text(t) => t.style.fills.as_deref().is_some_and(paints) || t.runs.iter().any(|r| r.style.fills.as_deref().is_some_and(paints)),
        _ => false,
    };
    n.blend == BlendMode::PlusDarker
        || paints(&n.fills)
        || (n.has_visible_stroke() && paints(&n.strokes))
        || kind
        || n.effects.iter().filter(|e| e.shows()).any(|e| match &e.kind {
            EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => s.blend == BlendMode::PlusDarker,
            _ => false,
        })
}

/// Whether one of `n`'s own visible paints (fills, strokes, region and text fills) blends by a
/// mode of its own.
fn paints_blend(n: &Node) -> bool {
    let own = |ps: &[Paint]| ps.iter().any(|p| p.visible && !matches!(p.blend, BlendMode::Normal | BlendMode::PassThrough));
    let kind = match &n.kind {
        NodeKind::Vector { network } => network.regions.iter().any(|r| r.fills.as_deref().is_some_and(own)),
        NodeKind::Text(t) => t.style.fills.as_deref().is_some_and(own) || t.runs.iter().any(|r| r.style.fills.as_deref().is_some_and(own)),
        _ => false,
    };
    own(&n.fills) || own(&n.strokes) || kind
}

/// Whether the renderer draws `n`'s content into a layer of its own before it goes on (so a
/// blend inside it reaches only that content), as its layer drawing decides: opacity, a blend
/// mode, effects or isolated children, but not drop shadows alone that it casts from outlines,
/// nor a pass-through layer with only shadows and something blending inside, which it draws
/// straight onto what lies under it once its shadows are there. Only a layer with children has
/// content that blends inside it.
pub(crate) fn own_layer(doc: &Document, n: &Node) -> bool {
    if n.children.is_empty() {
        return false;
    }
    let plain_blend = matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough);
    let opaque = n.opacity >= 0.999;
    let effects = || n.effects.iter().filter(|e| e.shows());
    if !(opaque && plain_blend && !n.isolates_children()) {
        return true;
    }
    if effects().next().is_none() {
        return false;
    }
    let shadows_only = effects().all(|e| matches!(&e.kind, EffectKind::DropShadow(s) if s.blend == BlendMode::Normal || s.color.a <= 0.0));
    if shadows_only && figcraft_render::shadow::outline_caster(doc, n).is_some() {
        return false;
    }
    let shadows = effects().all(|e| matches!(e.kind, EffectKind::DropShadow(_) | EffectKind::InnerShadow(_)));
    let inner_from_pixels = figcraft_render::shadow::inner_from_pixels(doc, n) && effects().any(|e| matches!(e.kind, EffectKind::InnerShadow(_)));
    let blending_inside = || {
        paints_blend(n)
            || doc.subtree(n.id).iter().skip(1).filter_map(|c| doc.node(*c)).any(|c| match c.blend {
                _ if !c.visible => false,
                BlendMode::Normal => false,
                BlendMode::PassThrough => paints_blend(c),
                _ => true,
            })
    };
    let through = n.blend == BlendMode::PassThrough && shadows && !inner_from_pixels && blending_inside();
    !through
}

impl Exporter<'_> {
    /// Draw plus-darker layer `id` as an image that, drawn normally over what the PDF has already
    /// drawn under it, gives the renderer's pixels; false (nothing drawn) when that can't be made:
    /// it is drawn as vectors, in the nearest PDF mode, instead.
    pub(crate) fn place_plus_darker(&mut self, s: &mut Surface, id: NodeId) -> bool {
        let Some((pix, view)) = self.plus_darker_pixels(id) else { return false };
        if pix.pixels().iter().any(|p| p.alpha() > 0) {
            let r = Raster::new(&pix, Self::view_rect(&view), self.ink());
            self.place_raster(s, &r, 1.0, BlendMode::Normal);
        }
        true
    }

    /// The hyperlinks of the text in layer `id` (at `xf`, `depth` deep), drawn as an image: noted
    /// as its vectors would note them (not inside a soft mask, where nothing is clickable; a mask
    /// layer's own text only when the mask is shown).
    pub(crate) fn plus_darker_links(&mut self, id: NodeId, xf: figcraft_geom::Affine, depth: usize) {
        let doc = self.doc;
        let Some(n) = doc.node(id) else { return };
        if self.masking > 0 || depth > MAX_DEPTH {
            return;
        }
        if matches!(n.kind, NodeKind::Text(_)) {
            crate::text::record_text_links(self, n, xf);
        }
        for c in &n.children {
            if let Some(cn) = doc.node(*c)
                && cn.visible
                && cn.opacity > 0.0
                && (!cn.is_mask || cn.show_mask)
            {
                self.plus_darker_links(*c, xf * cn.transform, depth + 1);
            }
        }
    }

    /// What node `id` adds to what lies under it in its [`Scope`] (the innermost one being drawn,
    /// else the page), over the area it paints into with its effects: the image that, drawn
    /// normally over what lies under it, gives that drawn with the layer (see [`unblend`]). That
    /// part of what lies under it is drawn already, so the image holds none of it where the layer
    /// leaves it as it is.
    pub(crate) fn plus_darker_pixels(&self, id: NodeId) -> Option<(Pixmap, View)> {
        let (under, with, view) = self.plus_darker_renders(id)?;
        Some((unblend(&under, &with)?, view))
    }

    /// What lies under node `id` in its scope, and that with the layer drawn, over the area it
    /// paints into with its effects, and that area.
    pub(crate) fn plus_darker_renders(&self, id: NodeId) -> Option<(Pixmap, Pixmap, View)> {
        let bled = self.bleed_root.and_then(|(r, b)| with_bleed(self.doc, r, b));
        let doc = bled.as_ref().unwrap_or(self.doc);
        let view = self.raster_view(figcraft_render::raster_bounds(doc, id)?)?;
        // The least this render charges (its own area, twice): when even that no longer fits, skip
        // the scope scans below, so layers past the allowance stop walking the scene.
        let least = u64::from(view.width).saturating_mul(u64::from(view.height)).saturating_mul(2);
        if !self.backdrop_fits(least, 2) {
            self.backdrop_left_out.set(true);
            return None;
        }
        // The scans below walk the page's layers even when the charge further down refuses the
        // render: count that walk, so refused layers cannot repeat it without end.
        self.backdrop_layers.set(self.backdrop_layers.get().saturating_add(self.page_layer_count()));
        let roots = self.scopes.last().map_or_else(|| self.page_ids.clone(), Scope::layers);
        // In a scope, a background blur or glass reads what lies under the scope through every
        // scope it is in, as on the canvas (not in soft masks or pattern tiles, which the PDF draws
        // without them).
        let mut reads_outside = !self.scopes.is_empty()
            && self.masking == 0
            && self.tiling == 0
            && roots.iter().any(|r| doc.subtree(*r).iter().filter_map(|i| doc.node(*i)).any(|n| n.visible && backdrop::has_effects(n)));
        // Blurs and glass near the area's edges read beyond it: drawn over a larger one (within
        // the page, where the export ends), cut back.
        let pad = roots
            .iter()
            .flat_map(|r| doc.subtree(*r))
            .filter_map(|i| doc.node(i))
            .filter(|n| backdrop::has_effects(n))
            .map(|n| backdrop::pad(n, view.scale))
            .max()
            .unwrap_or(0)
            .min(4096);
        let k = view.scale.max(1e-9);
        let (vr, pr) = (Self::view_rect(&view), self.page_rect);
        let room = |space: f64| if (space * k).is_finite() { ((space * k).floor().max(0.0) as u32).min(pad) } else { 0 };
        let (left, top) = (room(vr.x0 - pr.x0), room(vr.y0 - pr.y0));
        let around = View {
            origin: (view.origin.0 - f64::from(left) / k, view.origin.1 - f64::from(top) / k),
            scale: view.scale,
            width: view.width.saturating_add(left + room(pr.x1 - vr.x1)),
            height: view.height.saturating_add(top + room(pr.y1 - vr.y1)),
        };
        reads_outside = reads_outside && chain_fits(&self.scopes, &around);
        // In addition to the final pair, levels_under renders the page and one
        // surface per further scope. Each masked run renders its own coverage.
        let passes = if reads_outside {
            self.scopes.iter().fold(2u64, |n, scope| n.saturating_add(if matches!(scope, Scope::Run { mask: Some(_), .. }) { 2 } else { 1 }))
        } else {
            2
        };
        let pixels = u64::from(around.width).saturating_mul(u64::from(around.height)).saturating_mul(passes);
        if !self.charge_backdrop_work(pixels, passes) {
            return None;
        }
        let area = tiny_skia::IntRect::from_xywh(i32::try_from(left).ok()?, i32::try_from(top).ok()?, view.width, view.height)?;
        let mut scene = doc.clone();
        if let Some(scope) = self.scopes.last() {
            scope.as_content(&mut scene, reads_outside);
        }
        backdrop::hide_above(&mut scene, id, &roots);
        keep_under(doc, &mut scene, id, &roots);
        // Without the layer, though there for what depends on it (the shadows its ancestors cast
        // from what they hold).
        let n = scene.node_mut(id)?;
        let opacity = n.opacity;
        (n.visible, n.opacity) = (true, 0.0);
        if !reads_outside {
            let render = |scene: &Document| {
                let mut pix = Pixmap::new(around.width.clamp(1, 16_384), around.height.clamp(1, 16_384))?;
                // The scope's layers count their depth from the page, as the export's own walk does.
                // Each render is of a scene in its own state: no pattern tile carries over.
                figcraft_render::pattern::with_fresh_samples(|| {
                    figcraft_render::at_layer_depth(0, || figcraft_render::render_nodes_into(scene, &roots, &around, &mut pix))
                });
                pix.clone_rect(area)
            };
            let under = render(&scene)?;
            scene.node_mut(id)?.opacity = opacity;
            let with = render(&scene)?;
            return Some((under, with, view));
        }
        let levels = self.levels_under(doc, &around)?;
        let render = |scene: &Document| {
            figcraft_render::pattern::with_fresh_samples(|| within(&levels, None, &|u| draw_roots(scene, &roots, &around, u)))?.clone_rect(area)
        };
        let under = render(&scene)?;
        scene.node_mut(id)?.opacity = opacity;
        let with = render(&scene)?;
        Some((under, with, view))
    }

    /// The surfaces the scopes being drawn lie on, over `around`, outermost first: what lies under
    /// the outermost on the page, then each scope's content up to the next scope, each with how
    /// the scope drawn over it goes onto it (as the renderer's layers read their backdrops).
    fn levels_under(&self, doc: &Document, around: &View) -> Option<Vec<Level>> {
        let first = self.scopes.first()?.start()?;
        let mut page = doc.clone();
        backdrop::hide_above(&mut page, first, &self.page_ids);
        keep_under(doc, &mut page, first, &self.page_ids);
        let mut below = Pixmap::new(around.width.clamp(1, 16_384), around.height.clamp(1, 16_384))?;
        figcraft_render::pattern::with_fresh_samples(|| {
            figcraft_render::at_layer_depth(0, || figcraft_render::render_nodes_into(&page, &self.page_ids, around, &mut below))
        });
        let mut out: Vec<Level> = Vec::new();
        for (j, scope) in self.scopes.iter().enumerate() {
            let (opacity, blend, clip) = scope.onto(doc, around)?;
            out.push(Level { pix: below, opacity, blend, clip });
            let Some(next) = self.scopes.get(j + 1) else { break };
            let start = next.start()?;
            let layers = scope.layers();
            let mut scene = doc.clone();
            scope.as_content(&mut scene, true);
            backdrop::hide_above(&mut scene, start, &layers);
            keep_under(doc, &mut scene, start, &layers);
            below = figcraft_render::pattern::with_fresh_samples(|| within(&out, None, &|u| draw_roots(&scene, &layers, around, u)))?;
        }
        Some(out)
    }
}

impl Scope {
    /// Its layers, in z-order.
    fn layers(&self) -> Vec<NodeId> {
        match self {
            Scope::Layer(a) => vec![*a],
            Scope::Run { layers, .. } => layers.clone(),
        }
    }

    /// The first of what it draws on the page (its mask, for a mask's layers): hidden with all
    /// that is drawn after it, what lies under it is left.
    fn start(&self) -> Option<NodeId> {
        match self {
            Scope::Layer(a) => Some(*a),
            Scope::Run { mask: Some(m), .. } => Some(*m),
            Scope::Run { mask: None, layers } => layers.first().copied(),
        }
    }

    /// Its layers in `scene` made into its content: a layer of its own without its drop
    /// shadows, opacity or blend (they are how it goes on, see [`Scope::onto`], or the PDF's
    /// group's), its background blur and glass only with `backdrops` (else the PDF draws them, see
    /// `Exporter::backdrop`); a mask drawn as one, as a plain layer.
    fn as_content(&self, scene: &mut Document, backdrops: bool) {
        for r in self.layers() {
            let Some(n) = scene.node_mut(r) else { continue };
            n.is_mask = false;
            if matches!(self, Scope::Layer(_)) {
                n.opacity = 1.0;
                n.blend = BlendMode::PassThrough;
                n.effects.retain(|e| match e.kind {
                    EffectKind::DropShadow(_) => false,
                    EffectKind::BackgroundBlur(_) | EffectKind::Glass(_) => backdrops,
                    _ => true,
                });
            }
        }
    }

    /// How its content goes onto what lies under it, over `around`: its opacity and blend, or
    /// its mask's coverage.
    fn onto(&self, doc: &Document, around: &View) -> Option<(f32, BlendMode, Option<tiny_skia::Mask>)> {
        match self {
            Scope::Layer(a) => doc.node(*a).map(|n| (n.opacity.clamp(0.0, 1.0), n.blend, None)),
            Scope::Run { mask: Some(m), .. } => {
                let c = mask_coverage(doc, *m, around)?;
                Some((1.0, BlendMode::Normal, Some(tiny_skia::Mask::from_pixmap(c.as_ref(), tiny_skia::MaskType::Alpha))))
            }
            Scope::Run { mask: None, .. } => Some((1.0, BlendMode::Normal, None)),
        }
    }
}

/// Bytes the surfaces a plus-darker layer's backdrop is rebuilt on may hold at once, as the
/// renderer's own budget for nested layers: two of its largest layer.
const BUDGET: u64 = 2 << 30;

thread_local! {
    /// The budget (tests lower it), and the most a rebuilt backdrop has held in this thread's life.
    static LIMIT: Cell<u64> = const { Cell::new(BUDGET) };
    static PEAK: Cell<u64> = const { Cell::new(0) };
}

static WARNED: AtomicBool = AtomicBool::new(false);

/// Whether the surfaces [`Exporter::levels_under`] and the two renders over it hold for `scopes`
/// over `around` are within the budget: one RGBA surface per scope, one it is drawing, the two
/// renders, and a coverage mask (and the surface it is measured on) per mask. Past it, the
/// scope's blurs and glass read the scope alone, as in soft masks, and a warning says so (once).
fn chain_fits(scopes: &[Scope], around: &View) -> bool {
    let px = u64::from(around.width.clamp(1, 16_384)) * u64::from(around.height.clamp(1, 16_384));
    let masks = scopes.iter().filter(|s| matches!(s, Scope::Run { mask: Some(_), .. })).count() as u64;
    let surfaces = scopes.len() as u64 + 3 + u64::from(masks > 0);
    let bytes = px.saturating_mul(surfaces * 4 + masks);
    if bytes > LIMIT.with(Cell::get) {
        if !WARNED.swap(true, Ordering::Relaxed) {
            log::warn!(
                "PDF export: plus darker under {} nested layers needs more than {} MB; blurs inside them read those layers alone",
                scopes.len(),
                LIMIT.with(Cell::get) >> 20
            );
        }
        return false;
    }
    PEAK.with(|c| c.set(c.get().max(bytes)));
    true
}

/// Tests: run `f` with a budget of `limit` bytes on this thread; returns what it gave and the most
/// a rebuilt backdrop held in it.
#[cfg(test)]
pub(crate) fn within_budget<T>(limit: u64, f: impl FnOnce() -> T) -> (T, u64) {
    let was = LIMIT.with(|c| c.replace(limit));
    PEAK.with(|c| c.set(0));
    let out = f();
    LIMIT.with(|c| c.set(was));
    (out, PEAK.with(Cell::get))
}

/// A surface that a scope is drawn onto, and how the scope goes onto it.
pub(crate) struct Level {
    pix: Pixmap,
    opacity: f32,
    blend: BlendMode,
    clip: Option<tiny_skia::Mask>,
}

/// `f` given what is drawn onto the last of `levels` (outermost first, over `below`) lies on.
fn within<R>(levels: &[Level], below: Option<&backdrop::Under<'_>>, f: &dyn Fn(Option<&backdrop::Under<'_>>) -> R) -> R {
    match levels.split_first() {
        None => f(below),
        Some((l, rest)) => {
            let u = backdrop::Under { pix: &l.pix, at: (0, 0), opacity: l.opacity, blend: l.blend, clip: l.clip.as_ref(), replaces: false, below };
            within(rest, Some(&u), f)
        }
    }
}

/// `roots` (in z-order) drawn into a new pixmap of `view` that lies on `under`, as the renderer
/// draws an isolated layer's content.
fn draw_roots(scene: &Document, roots: &[NodeId], view: &View, under: Option<&backdrop::Under<'_>>) -> Option<Pixmap> {
    let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
    let bounds = figcraft_render::draw::Bounds::default();
    let ctx = figcraft_render::draw::Ctx {
        doc: scene,
        scale: view.scale,
        outline_mode: false,
        outline: figcraft_render::Outline::default(),
        outlined: &[],
        skip: &[],
        lod: false,
        preview: false,
        magnified_image_pixels: false,
        under,
        time: 0.0,
        live: figcraft_render::Live::default(),
        casting: false,
        masking: false,
        dark_sections: false,
        bounds: &bounds,
    };
    // Counting depth from the page, as the export's own walk does.
    figcraft_render::at_layer_depth(0, || {
        for r in roots {
            let parent = scene.node(*r).and_then(|n| n.parent).map_or(figcraft_geom::Affine::IDENTITY, |p| scene.world_transform(p));
            figcraft_render::draw::draw_node(&ctx, &mut pix, *r, view.transform() * parent, figcraft_render::layer_depth());
        }
    });
    Some(pix)
}

/// After [`backdrop::hide_above`] hid `id` and what follows it in `scene` (in `roots`): the
/// strokes its frames draw under their children lie under it again, and the inner shadows its
/// groups cast over their layers, which lie over it, are left out.
fn keep_under(doc: &Document, scene: &mut Document, id: NodeId, roots: &[NodeId]) {
    let mut cur = id;
    for _ in 0..=MAX_DEPTH {
        if roots.contains(&cur) {
            break;
        }
        let Some(parent) = scene.node(cur).and_then(|n| n.parent) else { break };
        if let (Some(p), Some(sp)) = (doc.node(parent), scene.node_mut(parent)) {
            if p.strokes_under_children() {
                sp.strokes.clone_from(&p.strokes);
            }
            if matches!(p.kind, NodeKind::Group) {
                sp.effects.retain(|e| !matches!(e.kind, EffectKind::InnerShadow(_)));
            }
        }
        cur = parent;
    }
}

/// `doc` with frame `root` drawn as the PDF draws a page's frame into a bleed `b` points wide: its
/// fills reach out to the bleed (their paints keep the frame's box) and it clips to the bleed,
/// not its box (`Exporter::raster_view` ends at the bleed). `None` when `root` isn't a frame.
fn with_bleed(doc: &Document, root: NodeId, b: f64) -> Option<Document> {
    use figcraft_geom::kurbo::Shape;
    let n = doc.node(root).filter(|n| n.kind.is_frame_like())?;
    let mut d = doc.clone();
    // Its children go into a pass-through group, in the order they are drawn, so their order
    // (reversed in some auto layouts) and their masks stay among themselves. A reversed layout
    // reverses whole mask runs (a mask stays under what it masks): each run with a mask (a
    // mask alone too) goes into a pass-through group of its own, so it masks only its own layers.
    let runs = doc.paint_runs(n);
    if !runs.is_empty() {
        let pass = |d: &mut Document, parent: NodeId| -> Option<NodeId> {
            let g = d.create(parent, NodeKind::Group, "", 0.0, 0.0, 0.0, 0.0).ok()?;
            d.node_mut(g)?.blend = BlendMode::PassThrough;
            Some(g)
        };
        let g = pass(&mut d, root)?;
        for run in runs {
            let ids = n.children.get(run).unwrap_or(&[]);
            // A mask by itself too: in a new order it would mask what follows it.
            let masks = ids.iter().any(|c| doc.node(*c).is_some_and(|c| c.is_mask));
            let into = if masks { pass(&mut d, g)? } else { g };
            for c in ids {
                d.reparent(*c, into, None).ok()?;
            }
        }
    }
    if let Some(l) = d.node_mut(root)?.layout.as_mut() {
        l.reverse_z = false;
    }
    // The frame's fills and strokes become layers of their own in it, as plain layers at its box:
    // the fills first, the strokes over its children when it clips, else under them.
    let mut part = |at: Option<usize>, kind: NodeKind, fills: bool, grow: f64| -> Option<()> {
        let id = d.create(root, NodeKind::Rectangle, "", 0.0, 0.0, n.width, n.height).ok()?;
        d.reparent(id, root, at).ok()?;
        let parent = d.node(id)?.parent;
        // The layer just made keeps its own token; the rest is rebuilt from `n` below.
        let guid = d.node(id)?.guid;
        *d.node_mut(id)? = figcraft_doc::Node {
            id,
            guid,
            parent,
            children: Vec::new(),
            kind,
            transform: figcraft_geom::Affine::translate((-grow, -grow)),
            width: n.width + 2.0 * grow,
            height: n.height + 2.0 * grow,
            fills: if fills { n.fills.clone() } else { Vec::new() },
            strokes: if fills { Vec::new() } else { n.strokes.clone() },
            // The bleed is square-cornered, as the PDF draws it.
            corners: if fills { figcraft_doc::Corners::default() } else { n.corners },
            effects: Vec::new(),
            opacity: 1.0,
            blend: BlendMode::Normal,
            is_mask: false,
            clip: false,
            layout: None,
            ..n.clone()
        };
        Some(())
    };
    // A vector network over the bleed, its paints over the frame's box (`width` × `height`).
    let (w, h) = (n.width + 2.0 * b, n.height + 2.0 * b);
    let mut network = figcraft_doc::VectorNetwork::from_path(&figcraft_geom::Rect::new(0.0, 0.0, w, h).to_path(0.1));
    for r in &mut network.regions {
        r.paint_space =
            Some(figcraft_doc::RegionPaintSpace { width: n.width, height: n.height, transform: figcraft_geom::Affine::translate((b, b)) });
    }
    part(Some(0), NodeKind::Vector { network: network.into() }, true, b)?;
    if n.has_visible_stroke() {
        part(if n.clip { None } else { Some(1) }, NodeKind::Rectangle, false, 0.0)?;
    }
    let r = d.node_mut(root)?;
    r.fills.clear();
    r.strokes.clear();
    r.clip = false;
    Some(d)
}

/// `run` (siblings, in z-order) moved into a new pass-through group in their place, which draws
/// them as they were; the group.
fn gather(scene: &mut Document, run: &[NodeId]) -> Option<NodeId> {
    let first = *run.first()?;
    let parent = scene.node(first)?.parent?;
    let at = scene.node(parent)?.children.iter().position(|c| *c == first)?;
    let group = scene.create(parent, NodeKind::Group, "", 0.0, 0.0, 0.0, 0.0).ok()?;
    // In the parent's own space, before the first of the run.
    scene.reparent(group, parent, Some(at)).ok()?;
    scene.node_mut(group)?.blend = BlendMode::PassThrough;
    for id in run {
        scene.reparent(*id, group, None).ok()?;
    }
    Some(group)
}

/// How much of what mask `mask` applies to shows through it over `view`, pixel by pixel: the
/// alpha of a white layer over the whole area drawn through it (its alpha or luminance, as the
/// renderer masks).
fn mask_coverage(doc: &Document, mask: NodeId, view: &View) -> Option<Pixmap> {
    let mut cov = doc.clone();
    cov.node_mut(mask)?.show_mask = false;
    let parent = cov.node(mask)?.parent?;
    let k = view.scale.max(1e-9);
    let (w, h) = (f64::from(view.width) / k, f64::from(view.height) / k);
    let white = cov.create(parent, NodeKind::Rectangle, "", 0.0, 0.0, w, h).ok()?;
    let to_parent = cov.world_transform(parent).inverse();
    let n = cov.node_mut(white)?;
    n.transform = to_parent * figcraft_geom::Affine::translate(view.origin);
    n.fills = vec![Paint::solid(figcraft_color::Color::WHITE)];
    n.strokes.clear();
    n.effects.clear();
    let group = gather(&mut cov, &[mask, white])?;
    let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
    figcraft_render::at_layer_depth(0, || figcraft_render::render_nodes_into(&cov, &[group], view, &mut pix));
    Some(pix)
}

/// The image `s` that, drawn normally over `under`, gives `with` (premultiplied pixmaps of one
/// size), with the least opacity that does: transparent where `with` is `under`. Over a
/// translucent pixel its opacity is what the alpha asks for; over an opaque one, what the
/// colours ask for. `with` must be `under` composited with something (any separable blend), as
/// it then is an image over `under`.
pub(crate) fn unblend(under: &Pixmap, with: &Pixmap) -> Option<Pixmap> {
    if (under.width(), under.height()) != (with.width(), with.height()) {
        return None;
    }
    let mut out = Pixmap::new(under.width(), under.height())?;
    let pairs = under.data().as_chunks::<4>().0.iter().zip(with.data().as_chunks::<4>().0);
    for (o, (b, r)) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(pairs) {
        if b == r {
            continue;
        }
        let f = |v: u8| f32::from(v) / 255.0;
        let (ba, ra) = (f(b[3]), f(r[3]));
        // s + b·(1 − t) = r, alpha and colours, with 0 ≤ s ≤ t.
        let mut t: f32 = if ba < 1.0 { (ra - ba) / (1.0 - ba) } else { 0.0 };
        for c in 0..3 {
            let (bc, rc) = (f(b[c]), f(r[c]));
            if bc > rc {
                t = t.max((bc - rc) / bc);
            } else if rc > bc && bc < 1.0 {
                t = t.max((rc - bc) / (1.0 - bc));
            }
        }
        let t = t.clamp(0.0, 1.0);
        let a = (t * 255.0).round();
        for c in 0..3 {
            let s = (f(r[c]) - f(b[c]) * (1.0 - t)).clamp(0.0, t);
            o[c] = (s * 255.0).round().min(a) as u8;
        }
        o[3] = a as u8;
    }
    Some(out)
}
