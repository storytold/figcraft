//! Whether pasted layers show where they are: each is drawn alone, inside the frames and masks round it.

use super::{Affine, BTreeMap, Document, Node, NodeId, NodeKind};
use figcraft_geom::{Rect, transform_rect_bbox};

/// Longest side, in pixels, of one drawing.
const DRAWN_SIDE: f64 = 2048.0;

/// How many drawings a long thin area takes at most.
const MOST_PARTS: f64 = 256.0;

/// The finest a layer is drawn, in pixels a unit.
const FINEST: f64 = 64.0;

/// A thinner area is rounding: what lies flush against an edge doesn't show past it.
const ROUNDING: f64 = 1e-6;

/// Whether a frame round the layers of `parent` clips, or a mask lies beside them or their containers.
pub(super) fn can_hide(doc: &Document, parent: NodeId) -> bool {
    let is_mask = |layer: &NodeId| doc.node(*layer).is_some_and(|n| n.is_mask);
    path_from(doc, parent).filter_map(|c| doc.node(c)).any(|c| clips(c) || c.children.iter().any(is_mask))
}

/// Whether `layer` is a mask or lies under one, directly or with a container round it.
pub(super) fn is_masked(doc: &Document, layer: NodeId) -> bool {
    let has_mask_over = |i: NodeId| doc.node(i).and_then(|n| doc.node(n.parent?)).is_some_and(|p| masks_over(doc, p).contains_key(&i));
    doc.node(layer).is_some_and(|n| n.is_mask) || path_from(doc, layer).any(has_mask_over)
}

/// Whether any of the `copies` put in `parent` since `before` will show. One that went elsewhere does, and one that an
/// auto layout places counts wherever that is.
pub(super) fn any_shows(doc: &Document, before: &Document, parent: NodeId, copies: &[NodeId]) -> bool {
    // As the end of the command leaves them: groups fitted to them, repeats spaced by that.
    let mut settled = doc.clone();
    crate::normalize(&mut settled, before);
    let doc = &settled;
    let levels = levels_from(doc, parent);
    let masks = doc.node(parent).map(|n| masks_over(doc, n)).unwrap_or_default();
    let lays_out = doc.node(parent).is_some_and(|n| n.layout.is_some());
    let is_placed = |copy: &Node| lays_out && copy.visible && !copy.child_layout.absolute;
    let mut trial = Trial::new(doc, &levels);
    copies.iter().any(|copy| {
        let Some(node) = doc.node(*copy).filter(|n| n.parent == Some(parent)) else { return true };
        is_placed(node) && draws_in(doc, *copy, painted(doc, *copy)) || trial.shows(&levels, *copy, masks.get(copy).copied())
    })
}

/// `parent` and the containers round it, the page last.
fn path_from(doc: &Document, parent: NodeId) -> impl Iterator<Item = NodeId> {
    std::iter::once(parent).chain(doc.ancestors(parent))
}

fn clips(container: &Node) -> bool {
    container.clip && container.kind.is_frame_like()
}

/// The mask over each layer of `container` that has one.
fn masks_over(doc: &Document, container: &Node) -> BTreeMap<NodeId, NodeId> {
    let is_mask = |layer: &NodeId| doc.node(*layer).is_some_and(|n| n.is_mask);
    let runs = doc.paint_runs(container).into_iter().filter_map(|run| container.children.get(run)?.split_first());
    runs.filter(|(first, _)| is_mask(first)).flat_map(|(mask, layers)| layers.iter().map(|layer| (*layer, *mask))).collect()
}

/// The page area `layer` paints in.
fn painted(doc: &Document, layer: NodeId) -> Rect {
    figcraft_render::raster_bounds(doc, layer).unwrap_or(Rect::ZERO)
}

/// A container on the way from the copies to the page.
struct Level {
    container: NodeId,
    /// The layer the copies are in, and the mask over it. `None` where they are its layers.
    inner: Option<(NodeId, Option<NodeId>)>,
    /// What cuts its layers off: its box when it clips, and that mask's area.
    limits: Vec<Rect>,
    /// The maps to each copy of its layers when it repeats them.
    repeats: Vec<Affine>,
}

fn levels_from(doc: &Document, parent: NodeId) -> Vec<Level> {
    let mut inner = None;
    let nodes = path_from(doc, parent).filter_map(|c| doc.node(c));
    nodes
        .map(|node| {
            let holds = inner.replace(node.id).map(|layer| (layer, masks_over(doc, node).get(&layer).copied()));
            let mask = holds.and_then(|(_, mask)| mask).map(|m| painted(doc, m));
            let clip = clips(node).then(|| doc.world_bounds(node.id).unwrap_or(Rect::ZERO));
            let repeats = doc.shown_repeat(node).map(|r| r.copies(node.width, node.height).collect()).unwrap_or_default();
            Level { container: node.id, inner: holds, limits: mask.into_iter().chain(clip).collect(), repeats }
        })
        .collect()
}

/// One of the places the repeats draw a copy in: the page area it can show in, and which map each
/// repeating container has there.
struct Place {
    area: Rect,
    maps: BTreeMap<NodeId, Affine>,
}

impl Place {
    /// This place where `container` repeats it by `map`.
    fn repeated(&self, doc: &Document, container: NodeId, map: Affine) -> Self {
        let world = doc.world_transform(container);
        let mut maps = self.maps.clone();
        maps.insert(container, map);
        Self { area: transform_rect_bbox(world * map * world.inverse(), self.area), maps }
    }
}

/// `doc` with one copy left to draw, inside what can hide it.
struct Trial<'a> {
    doc: &'a Document,
    drawn: Document,
}

impl<'a> Trial<'a> {
    fn new(doc: &'a Document, levels: &[Level]) -> Self {
        let mut trial = Self { doc, drawn: doc.clone() };
        for level in levels {
            if let Some(container) = trial.drawn.node_mut(level.container) {
                draw_only_its_layers(container);
            }
            if let Some((layer, mask)) = level.inner {
                trial.leave_only(level.container, layer, mask);
            }
        }
        trial
    }

    /// The other layers leave `container` but stay in the document: a pattern can draw them.
    fn leave_only(&mut self, container: NodeId, layer: NodeId, mask: Option<NodeId>) {
        if let Some(mask) = mask.and_then(|m| self.drawn.node_mut(m)) {
            mask.show_mask = false;
        }
        if let Some(container) = self.drawn.node_mut(container) {
            container.children = mask.into_iter().chain([layer]).collect();
        }
    }

    fn shows(&mut self, levels: &[Level], copy: NodeId, mask: Option<NodeId>) -> bool {
        let Some(parent) = levels.first() else { return false };
        self.leave_only(parent.container, copy, mask);
        // A mask over an earlier copy shows itself too.
        if let (Some(drawn), Some(node)) = (self.drawn.node_mut(copy), self.doc.node(copy)) {
            drawn.show_mask = node.show_mask;
        }
        let own = painted(self.doc, copy);
        let area = mask.map_or(own, |mask| own.intersect(painted(self.doc, mask)));
        self.shows_at(levels, levels, Place { area, maps: BTreeMap::new() }, false)
    }

    /// Whether the copy shows at `place` inside the `outer` ones of the levels. `drawn`: it does so far.
    fn shows_at(&mut self, levels: &[Level], outer: &[Level], mut place: Place, mut drawn: bool) -> bool {
        for (i, level) in outer.iter().enumerate() {
            place.area = level.limits.iter().fold(place.area, |area, limit| area.intersect(*limit));
            drawn &= level.limits.is_empty();
            if !level.repeats.is_empty() {
                // Only a place it shows in so far is worth repeating.
                let further = outer.get(i + 1..).unwrap_or_default();
                return (drawn || self.draws(levels, level.container, &place))
                    && level.repeats.iter().any(|map| self.shows_at(levels, further, place.repeated(self.doc, level.container, *map), true));
            }
        }
        drawn || levels.last().is_some_and(|page| self.draws(levels, page.container, &place))
    }

    /// Whether what `container` holds fills any pixel of `place`.
    fn draws(&mut self, levels: &[Level], container: NodeId, place: &Place) -> bool {
        for repeating in levels.iter().filter(|level| !level.repeats.is_empty()) {
            let map = place.maps.get(&repeating.container).copied().unwrap_or(Affine::IDENTITY);
            if let (Some(drawn), Some(node)) = (self.drawn.node_mut(repeating.container), self.doc.node(repeating.container)) {
                drawn.transform = node.transform * map;
                drawn.repeat = None;
            }
        }
        draws_in(&self.drawn, container, place.area)
    }
}

/// Whether `layer` fills any pixel of `area`.
fn draws_in(doc: &Document, layer: NodeId, area: Rect) -> bool {
    let is_empty = area.width() <= ROUNDING || area.height() <= ROUNDING;
    let (mut parts, scale) = parts_to_draw(area);
    !is_empty
        && parts.any(|part| {
            let drawn = figcraft_render::render_area(doc, &[layer], part, scale);
            drawn.is_some_and(|pixels| pixels.data().chunks_exact(4).any(|pixel| pixel.get(3).is_some_and(|alpha| *alpha > 0)))
        })
}

/// `area` cut along its longer side, and the scale to draw it at: enough for a sliver to fill some pixels.
fn parts_to_draw(area: Rect) -> (impl Iterator<Item = Rect>, f64) {
    let (short, long) = (area.width().min(area.height()), area.width().max(area.height()));
    let wanted = (4.0 / short).max((DRAWN_SIDE / long).min(2.0)).min(FINEST);
    let count = (long * wanted / DRAWN_SIDE).ceil().clamp(1.0, MOST_PARTS);
    let is_wide = area.width() >= area.height();
    let (size, step) = if is_wide { ((long / count, short), (long / count, 0.0)) } else { ((short, long / count), (0.0, long / count)) };
    let first = Rect::from_origin_size(area.origin(), size);
    let parts = (0..count as u32).map(move |i| first + figcraft_geom::Vec2::from(step) * f64::from(i));
    (parts, wanted.min(count * DRAWN_SIDE / long))
}

/// Draw what `container` holds and nothing of its own.
fn draw_only_its_layers(container: &mut Node) {
    container.visible = true;
    container.opacity = 1.0;
    container.blend = figcraft_color::BlendMode::Normal;
    container.fills.clear();
    container.strokes.clear();
    container.effects.clear();
    // A page and a section draw their own colour, and a boolean draws its layers as one shape.
    if !container.kind.is_frame_like() {
        container.kind = NodeKind::Group;
    }
    // A layer in a mask is drawn as part of it.
    container.show_mask = container.is_mask;
}
