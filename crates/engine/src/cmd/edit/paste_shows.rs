//! Whether a paste shows where it would land: the copies are drawn there in a trial document,
//! inside the frames and masks round them.

use super::{Affine, BTreeMap, Document, Node, NodeId, NodeKind};
use crate::Clipboard;

/// Longest side, in pixels, the copies are drawn at.
const DRAWN_SIDE: f64 = 2048.0;

/// Whether the copies, moved by `by`, show on the page and none of them does in `parent` above its
/// first `below` layers.
pub(super) fn only_shows_on_the_page(doc: &Document, parent: NodeId, below: usize, clip: &Clipboard, by: Affine) -> bool {
    let shows = |at: NodeId, below: usize| draws_something(doc, at, below, clip, by).unwrap_or(true);
    can_hide(doc, parent) && !shows(parent, below) && doc.page_of(parent).is_some_and(|page| shows(page, usize::MAX))
}

/// Whether a frame round the layers of `parent` clips, or a mask lies beside them or their containers.
fn can_hide(doc: &Document, parent: NodeId) -> bool {
    let is_mask = |layer: &NodeId| doc.node(*layer).is_some_and(|n| n.is_mask);
    let mut containers = std::iter::once(parent).chain(doc.ancestors(parent)).filter_map(|c| doc.node(c));
    containers.any(|c| clips(c) || c.children.iter().any(is_mask))
}

fn clips(container: &Node) -> bool {
    container.clip && container.kind.is_frame_like()
}

/// `None` when it can't be told.
fn draws_something(doc: &Document, parent: NodeId, below: usize, clip: &Clipboard, by: Affine) -> Option<bool> {
    let mut trial = doc.clone();
    trial.images.extend(clip.images.iter().map(|(hash, image)| (hash.clone(), image.clone())));
    let copies = put_copies(&mut trial, parent, below, &clip.nodes, by)?;
    let frames: Vec<_> = std::iter::once(parent).chain(doc.ancestors(parent)).filter(|c| doc.node(*c).is_some_and(clips)).collect();
    let layer = leave_only(&mut trial, parent, &copies)?;
    // Each copy at its own scale: a small one far from the others is still drawn.
    for copy in copies {
        let whole = figcraft_render::raster_bounds(&trial, copy)?;
        let area = frames.iter().filter_map(|f| doc.world_bounds(*f)).fold(whole, |area, frame| area.intersect(frame));
        if area.width() <= 0.0 || area.height() <= 0.0 {
            continue;
        }
        // Enough for a sliver of a layer to fill some pixels.
        let scale = (4.0 / area.width().min(area.height())).max(2.0).min(DRAWN_SIDE / area.width().max(area.height()));
        let drawn = figcraft_render::render_area(&trial, &layer, area, scale)?;
        if drawn.data().chunks_exact(4).any(|pixel| pixel[3] > 0) {
            return Some(true);
        }
    }
    Some(false)
}

fn put_copies(doc: &mut Document, parent: NodeId, below: usize, copied: &[(NodeId, Vec<Node>)], by: Affine) -> Option<Vec<NodeId>> {
    let to_parent = doc.world_transform(parent).inverse() * by;
    let below = below.min(doc.node(parent)?.children.len());
    let mut copies = Vec::new();
    for (k, (root, layers)) in copied.iter().enumerate() {
        let map: BTreeMap<NodeId, NodeId> = layers.iter().map(|n| (n.id, doc.alloc_id())).collect();
        let copy = doc.paste_nodes(layers, &map, *root, parent, Some(below + k)).ok()?;
        let node = doc.node_mut(copy)?;
        node.transform = to_parent * node.transform;
        copies.push(copy);
    }
    Some(copies)
}

/// Leave `copies` in `parent` and what can hide them, the frames and masks round them, as the only
/// things that draw. Gives the layers left on the page.
fn leave_only(doc: &mut Document, parent: NodeId, copies: &[NodeId]) -> Option<Vec<NodeId>> {
    let mut kept = copies.to_vec();
    let mut container = parent;
    loop {
        let layers = doc.node(container)?.children.clone();
        let mut left = Vec::new();
        for layer in layers {
            let other_mask = !kept.contains(&layer) && doc.node(layer)?.is_mask;
            if other_mask {
                doc.node_mut(layer)?.show_mask = false;
            }
            if other_mask || kept.contains(&layer) {
                left.push(layer);
            }
        }
        // The others leave the container but stay in the document: a pattern can draw them.
        doc.node_mut(container)?.children.clone_from(&left);
        if doc.node(container)?.is_page() {
            return Some(left);
        }
        draw_only_its_layers(doc.node_mut(container)?);
        kept = vec![container];
        container = doc.node(container)?.parent?;
    }
}

fn draw_only_its_layers(container: &mut Node) {
    container.visible = true;
    container.opacity = 1.0;
    container.blend = figcraft_color::BlendMode::Normal;
    container.fills.clear();
    container.strokes.clear();
    container.effects.clear();
    // A section draws its name, and a boolean draws its layers as one shape.
    if !container.kind.is_frame_like() {
        container.kind = NodeKind::Group;
    }
    // A layer in a mask is drawn as part of it.
    container.show_mask = container.is_mask;
}
