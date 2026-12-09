//! Plus darker in the PDF. PDF has no such blend mode, so a layer that blends by it (its own
//! blend, a paint's or a shadow's) is drawn by the renderer together with what lies under it
//! within its bounds, and that image is placed in its stead: the pixels the PNG export has there.
//!
//! What lies under it is what the layer blends with: the layers the renderer composites together
//! before the result goes on (a [`Scope`]). Where that is a layer of its own (an isolating group,
//! a group with opacity) or a mask's layers, the image is that layer's content and is placed
//! inside the PDF's group for it, which then goes on as before.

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
    /// The layers a mask applies to (in z-order).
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

/// Whether the renderer draws `n`'s content into a layer of its own before it goes on (so a
/// blend inside it reaches only that content), as its layer drawing decides: opacity, a blend
/// mode, effects or isolated children, but not drop shadows alone that it casts from outlines.
/// Only a layer with children has content that blends inside it.
pub(crate) fn own_layer(doc: &Document, n: &Node) -> bool {
    if n.children.is_empty() {
        return false;
    }
    let plain_blend = matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough);
    let opaque = n.opacity >= 0.999;
    let mut effects = n.effects.iter().filter(|e| e.visible);
    if opaque && plain_blend && !n.isolates_children() {
        let mut any = false;
        let shadows_only = effects.all(|e| {
            any = true;
            matches!(&e.kind, EffectKind::DropShadow(s) if s.blend == BlendMode::Normal || s.color.a <= 0.0)
        });
        // Nothing asks for a layer, or the shadows go straight onto what lies under the layer.
        return any && !(shadows_only && figcraft_render::shadow::outline_caster(doc, n).is_some());
    }
    true
}

impl Exporter<'_> {
    /// Draw plus-darker layer `id` as an image of it over what lies under it; false (nothing
    /// drawn) when that can't be made: it is drawn as vectors, in the nearest PDF mode, instead.
    pub(crate) fn place_plus_darker(&mut self, s: &mut Surface, id: NodeId) -> bool {
        let Some((pix, view)) = self.plus_darker_pixels(id) else { return false };
        let r = Raster::new(&pix, Self::view_rect(&view), self.ink());
        self.place_raster(s, &r, 1.0, BlendMode::Normal);
        true
    }

    /// Node `id` drawn with everything under it in its [`Scope`] (the innermost one being drawn,
    /// else the page), over the area it paints into with its effects, and that area.
    pub(crate) fn plus_darker_pixels(&self, id: NodeId) -> Option<(Pixmap, View)> {
        let doc = self.doc;
        let view = self.raster_view(figcraft_render::raster_bounds(doc, id)?)?;
        let (roots, root_layer) = match self.scopes.last() {
            None => (self.page_ids.clone(), None),
            Some(Scope::Layer(a)) => (vec![*a], Some(*a)),
            Some(Scope::Run(ids)) => (ids.clone(), None),
        };
        let mut scene = doc.clone();
        if let Some(a) = root_layer {
            // What the PDF draws inside its group for the layer: its content, with its inner
            // shadows but not its drop shadows, opacity or blend (the group's). Its background
            // blur and glass read what lies outside the group: left to the nearest mode.
            let n = scene.node_mut(a)?;
            if backdrop::has_effects(n) {
                return None;
            }
            n.opacity = 1.0;
            n.blend = BlendMode::Normal;
            n.is_mask = false;
            n.effects.retain(|e| !matches!(e.kind, EffectKind::DropShadow(_)));
        }
        backdrop::hide_above(&mut scene, id, &roots);
        // The layer itself, and the strokes its frames draw under their children, lie under it.
        scene.node_mut(id)?.visible = true;
        let mut cur = id;
        for _ in 0..=MAX_DEPTH {
            if roots.contains(&cur) {
                break;
            }
            let Some(parent) = doc.node(cur).and_then(|n| n.parent) else { break };
            if let Some(p) = doc.node(parent).filter(|p| p.strokes_under_children())
                && let Some(sp) = scene.node_mut(parent)
            {
                sp.strokes.clone_from(&p.strokes);
            }
            cur = parent;
        }
        let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
        // The scope's layers count their depth from the page, as the export's own walk does.
        figcraft_render::at_layer_depth(0, || figcraft_render::render_nodes_into(&scene, &roots, &view, &mut pix));
        Some((pix, view))
    }
}
