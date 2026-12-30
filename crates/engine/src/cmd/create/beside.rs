//! The room for a copy to the right of a frame, among the layers of its row (`frame.addBeside`).

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use figcraft_geom::Rect;

use crate::Result;

/// Less than this is rounding, which must not move a layer or stop at a locked one.
const ROUNDING: f64 = 1e-6;

/// Whether a layer at `r` lies to the right of the frame at `b`, touching it at most.
fn is_right_of(b: Rect, r: &Rect) -> bool {
    r.x0 + ROUNDING >= b.x1
}

/// Where a copy goes to the right of a frame.
pub(super) struct Room {
    /// The copy's left edge.
    pub(super) at: f64,
    /// The space it keeps from the layers beside it, when some move.
    space: f64,
    /// How far the layers on the right move to make room for it.
    pub(super) push: f64,
}

/// A layer on the page to the right of the frame, in its row.
struct Neighbour {
    id: NodeId,
    rect: Rect,
    /// What sticks out of it (see [`past_the_edges`]).
    past: Vec<Rect>,
    frame: bool,
    /// Whether the gap beside the frame ends there: at a frame, a section or a large layer, not at a note.
    ends_gap: bool,
    locked: bool,
}

impl Neighbour {
    /// The right edge of all it shows.
    fn end(&self) -> f64 {
        self.past.iter().map(|r| r.x1).fold(self.rect.x1, f64::max)
    }
}

/// The visible layers of a frame's row: those that overlap it from top to bottom.
pub(super) struct Row {
    right: Vec<Neighbour>,
    /// The boxes of the others, which stay where they are.
    staying: Vec<Rect>,
    /// Those of the frames among them.
    staying_frames: Vec<Rect>,
    /// What sticks out into the row of the layers that stay, the frame itself and the other rows included.
    staying_past: Vec<Rect>,
}

/// The least space beside a copy that is worth keeping the row in place for.
const USABLE: f64 = 10.0;

impl Row {
    /// The row of the frame `id` at `b`.
    pub(super) fn around(doc: &Document, page: NodeId, id: NodeId, b: Rect) -> Result<Row> {
        let in_row = |r: &Rect| r.y0 < b.y1 && r.y1 > b.y0;
        let mut row = Row { right: Vec::new(), staying: Vec::new(), staying_frames: Vec::new(), staying_past: Vec::new() };
        for c in &doc.get(page)?.children {
            let (Some(n), Some(rect)) = (doc.node(*c).filter(|n| n.visible), doc.world_bounds(*c)) else { continue };
            let past: Vec<Rect> = past_the_edges(doc, *c).into_iter().filter(in_row).collect();
            let frame = n.kind.is_frame_like();
            if *c != id && in_row(&rect) && is_right_of(b, &rect) {
                let ends_gap = frame || matches!(n.kind, NodeKind::Section { .. }) || rect.width() >= b.width() / 2.0;
                row.right.push(Neighbour { id: *c, rect, past, frame, ends_gap, locked: n.locked });
                continue;
            }
            row.staying_past.extend(past);
            if *c != id && in_row(&rect) {
                row.staying.push(rect);
                row.staying_frames.extend(frame.then_some(rect));
            }
        }
        Ok(row)
    }

    /// The room for a copy of the frame at `b` to its right: the first clear part of the gap that holds it, at the
    /// spacing of the frames or centred with less. Without one, where the fewest units of moving make room. Beside a
    /// locked layer, a part that only just holds the copy will do. `None`: a locked layer would have to move.
    pub(super) fn room_beside(&self, b: Rect) -> Option<Room> {
        let spacing = self.spacing(b);
        let parts = self.clear_parts(b);
        let part_with = |space: f64| {
            let (from, to) = parts.iter().find(|(from, to)| to - from + ROUNDING >= b.width() + 2.0 * space)?;
            Some(Room { at: from + spacing.min((to - from - b.width()) / 2.0).max(0.0), space: 0.0, push: 0.0 })
        };
        part_with(spacing.min(USABLE)).or_else(|| self.room_made(b, spacing)).or_else(|| part_with(0.0))
    }

    /// The spacing of the frames around the one at `b`: on its left and between the next two on its right, at most 100.
    fn spacing(&self, b: Rect) -> f64 {
        let frames: Vec<Rect> = self.right.iter().filter(|n| n.frame).map(|n| n.rect).collect();
        let next = frames.iter().min_by(|p, q| p.x0.total_cmp(&q.x0));
        let past_next = next.and_then(|f| frames.iter().filter(|r| is_right_of(*f, r)).map(|r| r.x0 - f.x1).min_by(f64::total_cmp));
        left_gap(b, &self.staying_frames).into_iter().chain(past_next).fold(DEFAULT_GAP, f64::min).max(0.0)
    }

    /// Where the gap beside the frame ends; infinite when only notes follow.
    fn gap_end(&self) -> f64 {
        self.right.iter().filter(|n| n.ends_gap).map(|n| n.rect.x0).fold(f64::INFINITY, f64::min)
    }

    /// All that takes room in the gap past the frame at `b`.
    fn in_the_gap(&self, b: Rect) -> Vec<Rect> {
        let right = self.right.iter().flat_map(|n| std::iter::once(&n.rect).chain(&n.past));
        let end = self.gap_end();
        right.chain(&self.staying).chain(&self.staying_past).filter(|r| r.x1 > b.x1 && r.x0 <= end).copied().collect()
    }

    /// The parts, from left to right, that the row leaves clear past the frame at `b`, up to the gap's end or
    /// else the last layer.
    fn clear_parts(&self, b: Rect) -> Vec<(f64, f64)> {
        let mut layers = self.in_the_gap(b);
        layers.sort_by(|p, q| p.x0.total_cmp(&q.x0));
        let mut clear_from = b.x1;
        let mut parts = Vec::new();
        for layer in layers {
            if layer.x0 > clear_from {
                parts.push((clear_from, layer.x0));
            }
            clear_from = clear_from.max(layer.x1);
        }
        parts
    }

    /// The place for the copy that takes the least moving, the first of them.
    fn room_made(&self, b: Rect, spacing: f64) -> Option<Room> {
        let mut rooms: Vec<Room> = self.places(b, spacing).into_iter().filter_map(|(at, space)| self.pushed_to(b, at, space)).collect();
        rooms.sort_by(|p, q| p.at.total_cmp(&q.at));
        rooms.into_iter().reduce(|best, room| if room.push + ROUNDING < best.push { room } else { best })
    }

    /// The places a copy can go once the row makes room, each with the space it keeps on both sides.
    fn places(&self, b: Rect, spacing: f64) -> Vec<(f64, f64)> {
        if self.right.is_empty() {
            let gap = left_gap(b, &self.staying).unwrap_or(DEFAULT_GAP);
            return vec![(clear_of(&self.staying_past, b.x1 + gap, b.width(), gap), gap)];
        }
        let gap = self.gap_end() - b.x1;
        let edges = self.right.iter().filter(|n| self.is_in_the_gap(n)).map(Neighbour::end);
        // A gap narrower than the frame is the row's own spacing.
        if gap + ROUNDING < b.width() {
            let first = clear_of(&self.staying_past, b.x1 + gap, b.width(), gap);
            let past_the_notes = edges.map(|from| from + gap.min(USABLE)).filter(|at| *at > first);
            return std::iter::once(first).chain(past_the_notes).map(|at| (at, gap)).collect();
        }
        let space = spacing.min(gap);
        let staying: Vec<Rect> = self.staying.iter().chain(&self.staying_past).copied().collect();
        let edges = std::iter::once(b.x1).chain(edges).chain(staying.iter().map(|r| r.x1).filter(|x| *x > b.x1 && *x <= b.x1 + gap));
        edges.map(|from| (clear_of(&staying, from + space, b.width(), space), space)).collect()
    }

    /// The room at `at`, `space` from the frame that ends the gap and at least [`USABLE`] of it from a
    /// note, once the layers from there on have moved. `None`: one of them is locked.
    fn pushed_to(&self, b: Rect, at: f64, space: f64) -> Option<Room> {
        let end = at + b.width();
        let missing = |n: &Neighbour| {
            let beside = if n.ends_gap { space } else { space.min(USABLE) };
            n.past.iter().map(|r| end - r.x0).fold(end + beside - n.rect.x0, f64::max)
        };
        let push = self.layers_moved(at, space).map(missing).fold(0.0, f64::max);
        let push = if push > ROUNDING { push } else { 0.0 };
        (push == 0.0 || !self.layers_moved(at, space).any(|n| n.locked)).then_some(Room { at, space, push })
    }

    /// Whether `n` lies in the gap beside the frame, before the layer that ends it.
    fn is_in_the_gap(&self, n: &Neighbour) -> bool {
        n.rect.x0 + ROUNDING < self.gap_end()
    }

    /// The layers on the right that move for a copy at `at`: those of the gap that don't leave [`USABLE`] or
    /// `space` before it, and all from the gap's end on.
    fn layers_moved(&self, at: f64, space: f64) -> impl Iterator<Item = &Neighbour> {
        self.right.iter().filter(move |n| !self.is_in_the_gap(n) || n.end() + space.min(USABLE) > at + ROUNDING)
    }

    /// The layers that move to make `room`.
    pub(super) fn moving_for(&self, room: &Room) -> Vec<NodeId> {
        if room.push > 0.0 { self.layers_moved(room.at, room.space).map(|n| n.id).collect() } else { Vec::new() }
    }

    /// Whether a layer that stays reaches into `room`, made for a copy of the frame at `b`.
    pub(super) fn stays_in(&self, room: &Room, b: Rect) -> bool {
        self.staying.iter().any(|r| r.x0 < room.at + b.width() && r.x1 > room.at + ROUNDING)
    }
}

/// The gap a copy takes when no neighbour gives one.
const DEFAULT_GAP: f64 = 100.0;

/// The gap to the nearest of the `layers` left of the frame at `b`.
fn left_gap(b: Rect, layers: &[Rect]) -> Option<f64> {
    layers.iter().filter(|r| r.x1 <= b.x0).map(|r| b.x0 - r.x1).min_by(f64::total_cmp)
}

/// The boxes of the layers in `id` that show past its edges: a frame that doesn't clip, a section or a
/// group with such a frame.
fn past_the_edges(doc: &Document, id: NodeId) -> Vec<Rect> {
    let hides = |n: &Node| n.clip && n.kind.is_frame_like() || n.hides_contents() || matches!(n.kind, NodeKind::BooleanOp { .. });
    let container = doc.node(id).filter(|n| n.visible && !hides(n));
    let Some((container, own)) = container.zip(doc.world_bounds(id)) else { return Vec::new() };
    let shown = doc.paint_runs(container).into_iter().flat_map(|run| shown_boxes(doc, container.children.get(run).unwrap_or(&[])));
    shown.filter(|r| !own.inflate(ROUNDING, ROUNDING).contains_rect(*r)).collect()
}

/// The boxes of the `layers` of one paint run (see [`Document::paint_runs`]), each inside the mask that
/// starts the run. A shown mask draws all of itself.
fn shown_boxes(doc: &Document, layers: &[NodeId]) -> Vec<Rect> {
    let own = |n: &Node, world| Some(figcraft_geom::transform_rect_bbox(world, n.local_rect()));
    let bounds = |n: &Node| doc.world_render_bounds_with(n.id, &own, &|_, layers| layers);
    let visible: Vec<&Node> = layers.iter().filter_map(|c| doc.node(*c)).filter(|n| n.visible).collect();
    let mask = visible.first().filter(|n| n.is_mask);
    let limit = mask.and_then(|m| bounds(m));
    if mask.is_some_and(|m| m.show_mask) {
        return limit.into_iter().collect();
    }
    let boxes = visible.iter().filter(|n| !n.is_mask).filter_map(|n| bounds(n)).map(|r| limit.map_or(r, |m| r.intersect(m)));
    boxes.filter(|r| r.width() > 0.0 && r.height() > 0.0).collect()
}

/// The first place from `at` on where `width` is clear of the `layers`, `space` past the one before it.
fn clear_of(layers: &[Rect], mut at: f64, width: f64, space: f64) -> f64 {
    let mut layers: Vec<_> = layers.iter().collect();
    layers.sort_by(|p, q| p.x0.total_cmp(&q.x0));
    for layer in layers {
        if layer.x0 + ROUNDING < at + width && layer.x1 > at + ROUNDING {
            at = layer.x1 + space;
        }
    }
    at
}
