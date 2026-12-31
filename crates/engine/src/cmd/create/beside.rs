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
    /// How far the layers in `moving` go to the right to make room for it.
    pub(super) push: f64,
    pub(super) moving: Vec<NodeId>,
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
    /// Its box and those of what sticks out of it.
    fn boxes(&self) -> impl Iterator<Item = &Rect> {
        std::iter::once(&self.rect).chain(&self.past)
    }
}

/// How a copy fits in a row whose layers make room for it.
struct Fit {
    /// The least place of the copy.
    from: f64,
    /// The space between it and the frames beside it.
    space: f64,
    /// The space it leaves after a note.
    past_notes: f64,
    /// The space to leave between the layers that move and the next one, which stays.
    leave: f64,
}

/// The visible layers of a frame's row: those that overlap it from top to bottom.
pub(super) struct Row {
    right: Vec<Neighbour>,
    /// Where the gap beside the frame ends; infinite when only notes follow.
    gap_end: f64,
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
        let mut row = Row { right: Vec::new(), gap_end: f64::INFINITY, staying: Vec::new(), staying_frames: Vec::new(), staying_past: Vec::new() };
        for c in &doc.get(page)?.children {
            let (Some(n), Some(rect)) = (doc.node(*c).filter(|n| n.visible), doc.world_bounds(*c)) else { continue };
            let past: Vec<Rect> = past_the_edges(doc, *c).into_iter().filter(in_row).collect();
            let frame = n.kind.is_frame_like();
            if *c != id && in_row(&rect) && is_right_of(b, &rect) {
                let ends_gap = frame || matches!(n.kind, NodeKind::Section { .. }) || rect.width() >= b.width() / 2.0;
                if ends_gap {
                    row.gap_end = row.gap_end.min(rect.x0);
                }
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
    /// spacing of the frames or centred with less. Only without one do layers move, where that takes the fewest
    /// units. `None`: a locked layer would have to move.
    pub(super) fn room_beside(&self, b: Rect) -> Option<Room> {
        let spacing = self.spacing(b);
        let parts = self.clear_parts(b);
        let part_with = |space: f64| {
            let (from, to) = parts.iter().find(|(from, to)| to - from + ROUNDING >= b.width() + 2.0 * space)?;
            Some(Room { at: from + spacing.min((to - from - b.width()) / 2.0).max(0.0), push: 0.0, moving: Vec::new() })
        };
        let made = || self.fits(b, spacing).iter().find_map(|fit| self.room_made(b, fit));
        let unmoved = || made().filter(|room| room.push == 0.0 && !self.stays_in(room, b));
        part_with(spacing.min(USABLE)).or_else(unmoved).or_else(|| part_with(0.0)).or_else(made)
    }

    /// The ways to fit the copy, the next only where a locked layer is in the way of the one before.
    fn fits(&self, b: Rect, spacing: f64) -> [Fit; 3] {
        let gap = self.gap_end - b.x1;
        // A gap narrower than the frame is the row's own spacing.
        let is_narrow = gap + ROUNDING < b.width();
        let (from, space) = if is_narrow { (b.x1 + gap, gap) } else { (b.x1, spacing.min(gap)) };
        let (near, leave) = (space.min(USABLE), space.max(USABLE));
        [
            Fit { from, space, past_notes: if is_narrow { near } else { space }, leave },
            Fit { from, space, past_notes: near, leave },
            Fit { from: b.x1, space: near, past_notes: near, leave: 0.0 },
        ]
    }

    /// The spacing of the frames around the one at `b`: on its left and between the next two on its right, at most 100.
    fn spacing(&self, b: Rect) -> f64 {
        let frames: Vec<Rect> = self.right.iter().filter(|n| n.frame).map(|n| n.rect).collect();
        let next = frames.iter().min_by(|p, q| p.x0.total_cmp(&q.x0));
        let past_next = next.and_then(|f| frames.iter().filter(|r| is_right_of(*f, r)).map(|r| r.x0 - f.x1).min_by(f64::total_cmp));
        left_gap(b, &self.staying_frames).into_iter().chain(past_next).fold(DEFAULT_GAP, f64::min).max(0.0)
    }

    /// All that takes room in the gap past the frame at `b`.
    fn in_the_gap(&self, b: Rect) -> Vec<Rect> {
        let right = self.right.iter().flat_map(Neighbour::boxes);
        let end = self.gap_end;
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
    fn room_made(&self, b: Rect, fit: &Fit) -> Option<Room> {
        let least =
            |at: f64| self.right.iter().filter(|n| self.is_in_the_way(n, b, at, fit)).map(|n| missing(n, at + b.width(), fit)).fold(0.0, f64::max);
        let mut places: Vec<(f64, f64)> = self.places(b, fit).into_iter().map(|at| (least(at), at)).collect();
        places.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
        let mut best: Option<Room> = None;
        for (least, at) in places {
            if best.as_ref().is_some_and(|room| room.push + ROUNDING < least) {
                break;
            }
            let better = |room: &Room| {
                best.as_ref().is_none_or(|best| (room.push - best.push).abs() <= ROUNDING && at < best.at || room.push + ROUNDING < best.push)
            };
            if let Some(room) = self.pushed_to(b, at, least, fit).filter(better) {
                best = Some(room);
            }
        }
        best
    }

    /// The places a copy can go once the row makes room: beside the frame and past each layer of the gap.
    fn places(&self, b: Rect, fit: &Fit) -> Vec<f64> {
        if self.right.is_empty() {
            let gap = left_gap(b, &self.staying).unwrap_or(DEFAULT_GAP);
            return vec![clear_of(&self.staying_past, b.x1 + gap, b.width(), gap)];
        }
        let staying: Vec<Rect> = self.staying.iter().chain(&self.staying_past).copied().collect();
        let ends_in_gap = |n: &Neighbour| match self.is_in_the_gap(n) {
            true => vec![n.boxes().map(|r| r.x1).fold(n.rect.x1, f64::max)],
            false => n.past.iter().map(|r| r.x1).filter(|x| *x > b.x1 && *x < self.gap_end).collect(),
        };
        let past_notes = self.right.iter().flat_map(ends_in_gap).map(|x| x + fit.past_notes);
        let past_staying = staying.iter().map(|r| r.x1).filter(|x| *x > b.x1 && *x <= self.gap_end).map(|x| x + fit.space);
        let starts = std::iter::once(b.x1 + fit.space).chain(past_notes).chain(past_staying).filter(|at| *at + ROUNDING >= fit.from);
        starts.map(|at| clear_of(&staying, at, b.width(), fit.space)).collect()
    }

    /// Whether `n` has to move for a copy at `at`: it reaches there, or it is not a note of the gap and has to stay
    /// past the copy.
    fn is_in_the_way(&self, n: &Neighbour, b: Rect, at: f64, fit: &Fit) -> bool {
        let end = at + b.width();
        let reaches = |r: &Rect, space: f64| r.x0 + ROUNDING < end + space && r.x1 + fit.past_notes.min(USABLE) > at + ROUNDING;
        let past_the_gap = !self.is_in_the_gap(n);
        past_the_gap && missing(n, end, fit) > ROUNDING
            || !past_the_gap && reaches(&n.rect, fit.space.min(USABLE))
            || n.past.iter().any(|r| reaches(r, 0.0))
    }

    /// The room at `at` once the layers in its way have moved, by `least` or more, with those they would run into.
    /// `None`: one of them is locked.
    fn pushed_to(&self, b: Rect, at: f64, least: f64, fit: &Fit) -> Option<Room> {
        let copy = Rect::new(at, b.y0, at + b.width(), b.y1);
        let (mut moved, mut rest): (Vec<&Neighbour>, Vec<&Neighbour>) = self.right.iter().partition(|n| self.is_in_the_way(n, b, at, fit));
        rest.sort_by(|p, q| p.rect.x0.total_cmp(&q.rect.x0));
        // A note before the copy stays.
        let before = rest.extract_if(.., |n| n.rect.x0 < at).flat_map(Neighbour::boxes).copied();
        let still: Vec<Rect> = before.chain(self.staying.iter().chain(&self.staying_past).copied()).chain([b]).collect();
        let mut push = least;
        loop {
            push = clear_push(&moved, &still, copy, push);
            let count = moved.len();
            rest.retain(|n| {
                let is_hit = push > ROUNDING && moved.iter().flat_map(|m| m.boxes()).any(|m| n.boxes().any(|r| runs_into(m, r, push + fit.leave)));
                if is_hit {
                    moved.push(n);
                }
                !is_hit
            });
            if moved.len() == count {
                break;
            }
        }
        if push <= ROUNDING {
            return Some(Room { at, push: 0.0, moving: Vec::new() });
        }
        (!moved.iter().any(|n| n.locked)).then(|| Room { at, push, moving: moved.iter().map(|n| n.id).collect() })
    }

    /// Whether `n` lies in the gap beside the frame, before the layer that ends it.
    fn is_in_the_gap(&self, n: &Neighbour) -> bool {
        n.rect.x0 + ROUNDING < self.gap_end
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
/// starts the run. A shown mask draws all of itself, a closed section none of its layers.
fn shown_boxes(doc: &Document, layers: &[NodeId]) -> Vec<Rect> {
    let in_closed_section = |n: &Node| doc.ancestors(n.id).iter().any(|a| doc.node(*a).is_some_and(Node::hides_contents));
    let own = |n: &Node, world| (!in_closed_section(n)).then(|| figcraft_geom::transform_rect_bbox(world, n.local_rect()));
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

/// How far `n` has to move to lie past a copy that ends at `end`.
fn missing(n: &Neighbour, end: f64, fit: &Fit) -> f64 {
    end + if n.ends_gap { fit.space } else { fit.space.min(USABLE) } - n.rect.x0
}

/// Whether `layer`, moved up to `push` to the right, reaches or passes over `other`.
fn runs_into(layer: &Rect, other: &Rect, push: f64) -> bool {
    other.x0 + ROUNDING < layer.x1 + push && other.x1 > layer.x0 + ROUNDING
}

/// The least push from `push` on that puts nothing of the `moved` layers on the `copy`, or on one of the `still`
/// boxes it was clear of.
fn clear_push(moved: &[&Neighbour], still: &[Rect], copy: Rect, mut push: f64) -> f64 {
    let is_over = |part: &Rect, r: &Rect, push: f64| part.x0 + push + ROUNDING < r.x1 && part.x1 + push > r.x0 + ROUNDING;
    loop {
        let from = push;
        for part in moved.iter().flat_map(|n| n.boxes()) {
            let lands_on = |push: f64| still.iter().filter(|r| !is_over(part, r, 0.0)).chain([&copy]).find(|r| is_over(part, r, push));
            while let Some(r) = lands_on(push) {
                push = r.x1 - part.x0;
            }
        }
        if push <= from {
            return push;
        }
    }
}
