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
        let (mut roots, root_layer, mask) = match self.scopes.last() {
            None => (self.page_ids.clone(), None, None),
            Some(Scope::Layer(a)) => (vec![*a], Some(*a), None),
            Some(Scope::Run { mask, layers }) => (layers.clone(), None, *mask),
        };
        // In a scope, a background blur or glass reads what lies under the scope on the page, as
        // the PDF draws it (not in soft masks or pattern tiles).
        let scoped = self.scopes.last().is_some();
        let reads_outside = scoped
            && self.masking == 0
            && self.tiling == 0
            && roots.iter().any(|r| doc.subtree(*r).iter().filter_map(|i| doc.node(*i)).any(|n| n.visible && backdrop::has_effects(n)));
        let mut scene = doc.clone();
        // A mask drawn as one (its soft mask's drawing) is drawn as a plain layer.
        for r in &roots {
            if let Some(n) = scene.node_mut(*r) {
                n.is_mask = false;
            }
        }
        if let Some(a) = root_layer {
            // What the PDF draws inside its group for the layer: its background blur and glass
            // (an image of what lies outside the group, see `Exporter::backdrop`) and its content
            // with its inner shadows, but not its drop shadows, opacity or blend (the group's): its
            // content goes straight onto these pixels, which stand for the group. Blurs and glass
            // in it read it with its opacity and blend over what lies under it: it keeps them
            // then, and its opacity comes out of the pixels afterwards.
            let n = scene.node_mut(a)?;
            if !reads_outside {
                n.opacity = 1.0;
                n.blend = BlendMode::PassThrough;
            }
            n.effects.retain(|e| match e.kind {
                EffectKind::DropShadow(_) => false,
                EffectKind::BackgroundBlur(_) | EffectKind::Glass(_) => reads_outside,
                _ => true,
            });
        }
        // A mask's layers drawn as one, as the renderer draws them over what lies under them:
        // through their mask (not shown), so their blurs and glass read them as masked. The PDF
        // masks the image: the mask's coverage comes out of the pixels afterwards.
        let mut coverage = None;
        if reads_outside && root_layer.is_none() {
            let members: Vec<NodeId> = mask.into_iter().chain(roots.iter().copied()).collect();
            if let Some(m) = mask.and_then(|m| scene.node_mut(m)) {
                m.show_mask = false;
            }
            if let Some(run) = gather(&mut scene, &members) {
                roots = vec![run];
                coverage = match mask {
                    Some(m) => Some(mask_coverage(doc, m, &view)?),
                    None => None,
                };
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
        // The scope's layers count their depth from the page, as the export's own walk does. A
        // scope whose blurs and glass read outside it is drawn over what lies under it on the page.
        let page = self.page_ids.clone();
        let keep = self.page_rect;
        // The scope's opacity, which the pixels drawn over what lies under it have.
        let op = root_layer.filter(|_| reads_outside).and_then(|a| doc.node(a)).map_or(1.0, |n| n.opacity.clamp(1e-3, 1.0));
        // Blurs and glass near the area's edges read beyond it: drawn over a larger one, cut back.
        let pad = roots
            .iter()
            .flat_map(|r| scene.subtree(*r))
            .filter_map(|i| scene.node(i))
            .filter(|n| backdrop::has_effects(n))
            .map(|n| backdrop::pad(n, view.scale))
            .max()
            .unwrap_or(0)
            .min(4096);
        let render = |scene: &Document| {
            figcraft_render::at_layer_depth(0, || match roots.as_slice() {
                [root] if reads_outside => {
                    let p = f64::from(pad) / view.scale.max(1e-9);
                    let around = View {
                        origin: (view.origin.0 - p, view.origin.1 - p),
                        scale: view.scale,
                        width: view.width.saturating_add(pad * 2),
                        height: view.height.saturating_add(pad * 2),
                    };
                    let pix = backdrop::render_with_backdrop(scene, &page, *root, &around, Some(keep), false)?;
                    let area = tiny_skia::IntRect::from_xywh(i32::try_from(pad).ok()?, i32::try_from(pad).ok()?, view.width, view.height)?;
                    let mut pix = pix.clone_rect(area)?;
                    let cover = |i: usize| coverage.as_ref().map_or(1.0, |c| c.get(i).copied().unwrap_or(0.0));
                    for (i, px) in pix.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let k = op * cover(i);
                        if k <= 0.0 {
                            *px = [0; 4];
                        } else if k < 1.0 {
                            let a = (f32::from(px[3]) / k).round().min(255.0);
                            for c in 0..3 {
                                px[c] = (f32::from(px[c]) / k).round().min(a) as u8;
                            }
                            px[3] = a as u8;
                        }
                    }
                    Some(pix)
                }
                _ => {
                    let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
                    figcraft_render::render_nodes_into(scene, &roots, &view, &mut pix);
                    Some(pix)
                }
            })
        };
        // Without the layer, though there for what depends on it (the shadows its ancestors cast
        // from what they hold).
        let n = scene.node_mut(id)?;
        let opacity = n.opacity;
        (n.visible, n.opacity) = (true, 0.0);
        let under = render(&scene)?;
        scene.node_mut(id)?.opacity = opacity;
        let with = render(&scene)?;
        Some((under, with, view))
    }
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

/// How much of what mask `mask` applies to shows through it over `view`, pixel by pixel (its
/// alpha or luminance, as the renderer masks).
fn mask_coverage(doc: &Document, mask: NodeId, view: &View) -> Option<Vec<f32>> {
    let mut cov = doc.clone();
    cov.node_mut(mask)?.show_mask = false;
    let parent = cov.node(mask)?.parent?;
    // A white layer over the whole area, through the mask.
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
    Some(pix.pixels().iter().map(|p| f32::from(p.alpha()) / 255.0).collect())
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
