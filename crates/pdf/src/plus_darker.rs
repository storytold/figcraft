//! Plus darker in the PDF. PDF has no such blend mode, so a layer that blends by it (its own
//! blend, a paint's or a shadow's) is drawn by the renderer over what lies under it within its
//! bounds, and the PDF gets an image of what that changes: drawn normally over what the PDF has
//! already drawn there, it gives the pixels the PNG export has.
//!
//! What lies under it is what the layer blends with: the layers the renderer composites together
//! before the result goes on (a [`Scope`]). Where that is a layer of its own (an isolating group,
//! a group with opacity), a mask's layers or a mask's own drawing, what lies under it is that
//! content, and the image goes inside the PDF's group for it, which then goes on as before.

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
    /// The layers a mask applies to (in z-order), or a mask layer drawn into its soft mask.
    Run(Vec<NodeId>),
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
        || n.effects.iter().filter(|e| e.visible).any(|e| match &e.kind {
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
    let effects = || n.effects.iter().filter(|e| e.visible);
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
        let doc = self.doc;
        let view = self.raster_view(figcraft_render::raster_bounds(doc, id)?)?;
        let (roots, root_layer) = match self.scopes.last() {
            None => (self.page_ids.clone(), None),
            Some(Scope::Layer(a)) => (vec![*a], Some(*a)),
            Some(Scope::Run(ids)) => (ids.clone(), None),
        };
        let mut scene = doc.clone();
        // A mask drawn as one (its soft mask's drawing) is drawn as a plain layer.
        for r in &roots {
            if let Some(n) = scene.node_mut(*r) {
                n.is_mask = false;
            }
        }
        let mut base = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
        if let Some(a) = root_layer {
            // What the PDF draws inside its group for the layer: its background blur and glass
            // (an image of what lies outside the group, see `Exporter::backdrop`) and its content
            // with its inner shadows, but not its drop shadows, opacity or blend (the group's): its
            // content goes straight onto these pixels, which stand for the group.
            let n = scene.node_mut(a)?;
            n.opacity = 1.0;
            n.blend = BlendMode::PassThrough;
            n.effects.retain(|e| !matches!(e.kind, EffectKind::DropShadow(_) | EffectKind::BackgroundBlur(_) | EffectKind::Glass(_)));
            let shown = self.masking == 0 && self.tiling == 0 && doc.node(a).is_some_and(backdrop::has_effects);
            if shown && let Some((fx, at)) = self.backdrop_pixels(a) {
                // From the backdrop's pixels to this view's.
                let k = view.scale / at.scale.max(1e-9);
                let t = tiny_skia::Transform::from_row(
                    k as f32,
                    0.0,
                    0.0,
                    k as f32,
                    ((at.origin.0 - view.origin.0) * view.scale) as f32,
                    ((at.origin.1 - view.origin.1) * view.scale) as f32,
                );
                base.draw_pixmap(0, 0, fx.as_ref(), &tiny_skia::PixmapPaint::default(), t, None);
            }
        }
        backdrop::hide_above(&mut scene, id, &roots);
        // The strokes its frames draw under their children lie under it; the inner shadows its
        // groups cast over their layers lie over it.
        let mut cur = id;
        for _ in 0..=MAX_DEPTH {
            if roots.contains(&cur) {
                break;
            }
            let Some(parent) = doc.node(cur).and_then(|n| n.parent) else { break };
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
        // The scope's layers count their depth from the page, as the export's own walk does.
        let render = |scene: &Document| {
            let mut pix = base.clone();
            figcraft_render::at_layer_depth(0, || figcraft_render::render_nodes_into(scene, &roots, &view, &mut pix));
            pix
        };
        // Without the layer, though there for what depends on it (the shadows its ancestors cast
        // from what they hold).
        let n = scene.node_mut(id)?;
        let opacity = n.opacity;
        (n.visible, n.opacity) = (true, 0.0);
        let under = render(&scene);
        scene.node_mut(id)?.opacity = opacity;
        let with = render(&scene);
        Some((under, with, view))
    }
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
