//! The room for a copy to the right of a frame, among the layers of its row (`frame.addBeside`).

use std::collections::BTreeSet;

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use figcraft_geom::{Rect, Vec2};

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
    /// The layers that make room for it, and how far each goes to the right.
    pub(super) moves: Vec<(NodeId, f64)>,
}

/// A layer on the page to the right of the frame, in its row.
#[derive(Clone)]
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

    /// How far `other` has to move when this layer moves by `push`: along with it where they overlap, else once the
    /// gap between them is down to `space`, or less beside a note, or to what it was.
    fn pushes(&self, other: &Neighbour, push: f64, space: f64) -> f64 {
        let between = if self.ends_gap && other.ends_gap { space } else { space.min(USABLE) };
        let of_boxes = |p: &Rect, q: &Rect, space: f64| {
            let spare = q.x0 - p.x1 - space;
            if q.x1 <= p.x0 + ROUNDING { 0.0 } else { push - spare.max(0.0) }
        };
        let level = self.boxes().flat_map(|p| other.boxes().filter(|q| are_level(p, q)).map(move |q| (p, q)));
        let sticking_out = level.map(|(p, q)| of_boxes(p, q, 0.0));
        sticking_out.fold(of_boxes(&self.rect, &other.rect, between), f64::max)
    }
}

/// The frame copied: its box, and what sticks out of its copy.
struct Copied {
    rect: Rect,
    /// How far that reaches past the edges in the row.
    left: f64,
    right: f64,
    /// The boxes of it that reach above or below the row, where they are in the frame copied.
    off_the_row: Vec<Rect>,
}

impl Copied {
    /// A copy at `at`, with what sticks out of it in the row.
    fn in_row(&self, at: f64) -> Rect {
        Rect::new(at - self.left, self.rect.y0, at + self.rect.width() + self.right, self.rect.y1)
    }

    /// All the boxes of a copy at `at`.
    fn placed(&self, at: f64) -> Vec<Rect> {
        let off_the_row = self.off_the_row.iter().map(|r| *r + Vec2::new(at - self.rect.x0, 0.0));
        std::iter::once(self.in_row(at)).chain(off_the_row).collect()
    }

    /// The stretches of places where what reaches above or below the row would lie on one of the `layers` it is
    /// clear of now, or on that of the frame copied. From left to right, apart from each other.
    fn blocked<'a>(&self, layers: impl Iterator<Item = &'a Rect>) -> Vec<(f64, f64)> {
        let stretch = |out: &Rect, r: &Rect| (self.rect.x0 + r.x0 - out.x1, self.rect.x0 + r.x1 - out.x0);
        let by = |r: &Rect, its_own: bool| -> Vec<(f64, f64)> {
            self.off_the_row.iter().filter(|out| are_level(out, r) && (its_own || !overlap(out, r))).map(|out| stretch(out, r)).collect()
        };
        merged(layers.flat_map(|r| by(r, false)).chain(self.off_the_row.iter().flat_map(|r| by(r, true))).collect())
    }
}

/// How a copy fits in a row whose layers make room for it.
struct Fit {
    /// The space beside the copy, less beside a note.
    space: f64,
    /// The space to leave between a layer that moves and the next one.
    leave: f64,
}

/// The visible layers of a frame's row: those that overlap it from top to bottom.
pub(super) struct Row {
    copied: Copied,
    /// The layers past the frame, from left to right.
    right: Vec<Neighbour>,
    /// Where the gap beside the frame ends; infinite when only notes follow.
    gap_end: f64,
    /// The boxes of the others, which stay where they are.
    staying: Vec<Rect>,
    /// Those of the frames among them.
    staying_frames: Vec<Rect>,
    /// What sticks out of the layers that stay, the frame itself included, and the layers of the other rows.
    staying_past: Vec<Rect>,
}

/// The least space beside a copy that is worth keeping the row in place for, and the one to leave beside a note.
const USABLE: f64 = 10.0;

impl Row {
    /// The row of the frame `id` at `b`, for a copy of it or an `empty` frame of its size.
    pub(super) fn around(doc: &Document, page: NodeId, id: NodeId, b: Rect, empty: bool) -> Result<Row> {
        let in_row = |r: &Rect| are_level(r, &b);
        // What reaches into the row takes all of its height.
        let whole_height = |r: Rect| if in_row(&r) { Rect::new(r.x0, r.y0.min(b.y0), r.x1, r.y1.max(b.y1)) } else { r };
        let copied = Copied { rect: b, left: 0.0, right: 0.0, off_the_row: Vec::new() };
        let mut row =
            Row { copied, right: Vec::new(), gap_end: f64::INFINITY, staying: Vec::new(), staying_frames: Vec::new(), staying_past: Vec::new() };
        for c in &doc.get(page)?.children {
            let (Some(n), Some(rect)) = (doc.node(*c).filter(|n| n.visible), doc.world_bounds(*c).map(whole_height)) else { continue };
            let past: Vec<Rect> = past_the_edges(doc, *c).into_iter().map(whole_height).collect();
            let frame = n.kind.is_frame_like();
            if *c != id && in_row(&rect) && is_right_of(b, &rect) {
                let ends_gap = frame || matches!(n.kind, NodeKind::Section { .. }) || rect.width() >= b.width() / 2.0;
                if ends_gap {
                    row.gap_end = row.gap_end.min(rect.x0);
                }
                row.right.push(Neighbour { id: *c, rect, past, frame, ends_gap, locked: n.locked });
                continue;
            }
            if *c == id && !empty {
                let in_the_row = past.iter().filter(|r| in_row(r));
                (row.copied.left, row.copied.right) =
                    in_the_row.fold((0.0, 0.0), |(left, right), r| (f64::max(left, b.x0 - r.x0), f64::max(right, r.x1 - b.x1)));
                row.copied.off_the_row = past.iter().filter(|r| r.y0 < b.y0 || r.y1 > b.y1).copied().collect();
            }
            row.staying_past.extend(past);
            if *c == id {
                continue;
            }
            if in_row(&rect) {
                row.staying.push(rect);
                row.staying_frames.extend(frame.then_some(rect));
            } else {
                row.staying_past.push(rect);
            }
        }
        row.right.sort_by(|p, q| p.rect.x0.total_cmp(&q.rect.x0));
        row.leave_out_far_layers();
        Ok(row)
    }

    /// Leave out the layers that stay above or below all that moves and the copy.
    fn leave_out_far_layers(&mut self) {
        let b = self.copied.rect;
        let moving: Vec<Rect> = self.right.iter().flat_map(Neighbour::boxes).chain(&self.copied.off_the_row).copied().collect();
        self.staying_past.retain(|r| are_level(r, &b) || moving.iter().any(|m| are_level(r, m)));
    }

    /// Whether `r` reaches into the row.
    fn has(&self, r: &Rect) -> bool {
        are_level(r, &self.copied.rect)
    }

    /// The row on its own, as if nothing lay above or below it.
    fn alone(&self) -> Row {
        let b = self.copied.rect;
        let in_row = |boxes: &[Rect]| boxes.iter().filter(|r| self.has(r)).map(|r| Rect::new(r.x0, b.y0, r.x1, b.y1)).collect::<Vec<_>>();
        let alone = |n: &Neighbour| Neighbour { rect: Rect::new(n.rect.x0, b.y0, n.rect.x1, b.y1), past: in_row(&n.past), ..n.clone() };
        Row {
            copied: Copied { off_the_row: Vec::new(), ..self.copied },
            right: self.right.iter().map(alone).collect(),
            gap_end: self.gap_end,
            staying: in_row(&self.staying),
            staying_frames: in_row(&self.staying_frames),
            staying_past: in_row(&self.staying_past),
        }
    }

    /// The room for a copy of the frame to its right, clear of the rows above and below too unless that takes
    /// something further than the frame's width and the gap beside it. `None`: a locked layer would have to move.
    pub(super) fn room_beside(&self) -> Option<Room> {
        let b = self.copied.rect;
        let in_the_row = self.alone().room_within(f64::INFINITY)?;
        let gap = self.right.iter().map(|n| n.rect.x0 - b.x1).min_by(f64::total_cmp).or_else(|| left_gap(b, &self.staying));
        let step = b.width() + gap.unwrap_or(DEFAULT_GAP);
        let limit = step.max(self.reach(&in_the_row));
        Some(self.room_within(limit).filter(|room| !self.stays_in(room)).unwrap_or(in_the_row))
    }

    /// How far the copy is from the frame, or the layer that moves the most from its place.
    fn reach(&self, room: &Room) -> f64 {
        room.moves.iter().map(|(_, by)| *by).fold(room.at - self.copied.rect.x0, f64::max)
    }

    /// The room for a copy that takes nothing further than `limit`: the first clear part of the gap that holds it, at
    /// the spacing of the frames or centred with less. Only without one do layers move, as little as possible.
    fn room_within(&self, limit: f64) -> Option<Room> {
        let blocked = self.copied.blocked(self.right.iter().flat_map(Neighbour::boxes).chain(&self.staying).chain(&self.staying_past));
        let spacing = self.spacing();
        let parts = self.clear_parts();
        let part_with = |space: f64| parts.iter().find_map(|part| self.centred_in(*part, spacing, space, &blocked, limit));
        // Less than the spacing only where a locked layer or the limit leaves no more, and none only for the limit.
        let near = spacing.min(USABLE);
        let fits = [Fit { space: spacing, leave: spacing }, Fit { space: near, leave: near }, Fit { space: near, leave: 0.0 }];
        let made = || match self.right.is_empty() {
            true => self.past_the_last(&blocked, limit).map(|at| Room { at, moves: Vec::new() }),
            false => fits.iter().find_map(|fit| self.room_made(fit, limit)),
        };
        let touching = || limit.is_finite().then(|| self.room_made(&Fit { space: 0.0, leave: 0.0 }, limit)).flatten();
        let unmoved = || made().filter(|room| room.moves.is_empty() && !self.stays_in(room));
        part_with(near).or_else(unmoved).or_else(|| part_with(0.0)).or_else(made).or_else(touching)
    }

    /// The place in the clear `part` for a copy with `least` space on both sides or more, up to the `spacing`: the
    /// nearest one that isn't `blocked`, at most `limit` from the frame.
    fn centred_in(&self, (from, to): (f64, f64), spacing: f64, least: f64, blocked: &[(f64, f64)], limit: f64) -> Option<Room> {
        let Copied { rect, left, right, .. } = &self.copied;
        let spare = to - from - rect.width();
        if spare + ROUNDING < left.max(least) + right.max(least) {
            return None;
        }
        let beside = ((spare - left - right) / 2.0).clamp(0.0, USABLE);
        let space = spacing.min(spare / 2.0).max(left + beside).min(spare - right - beside).max(0.0);
        let (first, last) = (from + left.max(least), (to - rect.width() - right.max(least)).min(rect.x0 + limit));
        let wanted = (from + space).min(last);
        if last + ROUNDING < first {
            return None;
        }
        let at = match blocked.iter().find(|stretch| is_within(wanted, stretch)) {
            None => Some(wanted),
            Some((start, end)) => {
                let ends = [*start, *end].into_iter().filter(|at| *at >= first && *at <= last);
                ends.min_by(|p, q| (p - wanted).abs().total_cmp(&(q - wanted).abs()))
            }
        };
        at.map(|at| Room { at, moves: Vec::new() })
    }

    /// The spacing of the frames around: the least of the gaps on the left of the one copied, beside it and between
    /// the next two, at most 100 unless the row is even and its gaps don't hold a copy.
    fn spacing(&self) -> f64 {
        let b = self.copied.rect;
        let frames: Vec<Rect> = self.right.iter().filter(|n| n.frame).map(|n| n.rect).collect();
        let next = frames.iter().min_by(|p, q| p.x0.total_cmp(&q.x0));
        let past_next = next.and_then(|f| frames.iter().filter(|r| is_right_of(*f, r)).map(|r| r.x0 - f.x1).min_by(f64::total_cmp));
        let others = left_gap(b, &self.staying_frames).into_iter().chain(past_next).fold(f64::INFINITY, f64::min);
        let beside = self.gap_end - b.x1;
        let is_even = beside + ROUNDING < b.width() && (others - beside).abs() <= ROUNDING;
        let spacing = others.min(beside).max(0.0);
        if is_even { spacing } else { spacing.min(DEFAULT_GAP) }
    }

    /// All that takes room in the gap past the frame.
    fn in_the_gap(&self) -> Vec<Rect> {
        let b = self.copied.rect;
        let right = self.right.iter().flat_map(Neighbour::boxes);
        let end = self.gap_end;
        right.chain(&self.staying).chain(&self.staying_past).filter(|r| self.has(r) && r.x1 > b.x1 && r.x0 <= end).copied().collect()
    }

    /// The parts, from left to right, that the row leaves clear past the frame, up to the gap's end.
    fn clear_parts(&self) -> Vec<(f64, f64)> {
        let mut layers = self.in_the_gap();
        layers.sort_by(|p, q| p.x0.total_cmp(&q.x0));
        let mut clear_from = self.copied.rect.x1;
        let mut parts = Vec::new();
        for layer in layers {
            if layer.x0 > clear_from {
                parts.push((clear_from, layer.x0));
            }
            clear_from = clear_from.max(layer.x1);
        }
        // Past the last note.
        if !self.right.is_empty() && self.gap_end.is_infinite() {
            parts.push((clear_from, f64::INFINITY));
        }
        parts
    }

    /// The place past the last frame of the row, at the gap on its left: the first clear one from there on, or the last
    /// clear one before `limit` when that is further.
    fn past_the_last(&self, blocked: &[(f64, f64)], limit: f64) -> Option<f64> {
        let Copied { rect: b, left, right, .. } = &self.copied;
        let gap = left_gap(*b, &self.staying).unwrap_or(DEFAULT_GAP);
        let next_clear = |at: f64| self.clear_of(&self.staying_past, blocked, at, gap);
        let wanted = b.x1 + gap.max(*left);
        let is_near = |at: &f64| *at <= b.x0 + limit + ROUNDING;
        let past = Some(next_clear(wanted)).filter(is_near);
        let beside_layers = self.staying_past.iter().filter(|r| self.has(r)).flat_map(|r| [r.x0 - b.width() - right, r.x1 + left]);
        let edges = blocked.iter().flat_map(|(start, end)| [*start, *end]).chain(beside_layers);
        let clear = edges.filter(|at| *at + ROUNDING >= b.x1 + left && is_near(at) && next_clear(*at) <= *at);
        past.or_else(|| clear.max_by(f64::total_cmp))
    }

    /// The place for the copy that moves no layer further than another place would, the first of them, with nothing
    /// further than `limit`.
    fn room_made(&self, fit: &Fit, limit: f64) -> Option<Room> {
        let is_near = |by: f64| by <= limit + ROUNDING;
        let least = |at: f64| self.right.iter().map(|n| self.missing(n, at, fit.space)).fold(0.0, f64::max);
        let near = self.places(fit.space).into_iter().filter(|at| is_near(*at - self.copied.rect.x0));
        let mut places: Vec<(f64, f64)> = near.map(|at| (least(at), at)).collect();
        places.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
        let mut best: Option<(f64, Room)> = None;
        for (least, at) in places {
            if best.as_ref().is_some_and(|(most, _)| *most + ROUNDING < least) {
                break;
            }
            let Some(moves) = self.moves_for(at, fit) else { continue };
            let most = moves.iter().map(|(_, by)| *by).fold(0.0, f64::max);
            if !is_near(most) {
                continue;
            }
            let better = best.as_ref().is_none_or(|(m, room)| (most - m).abs() <= ROUNDING && at < room.at || most + ROUNDING < *m);
            if better {
                best = Some((most, Room { at, moves }));
            }
        }
        best.map(|(_, room)| room)
    }

    /// The places a copy can go once the row makes room: beside the frame, past each layer of the gap and past each
    /// one, in the row or not, that what sticks out of the copy would lie on.
    fn places(&self, space: f64) -> Vec<f64> {
        let Copied { rect: b, left, .. } = &self.copied;
        let staying: Vec<Rect> = self.staying.iter().chain(&self.staying_past).copied().collect();
        let blocked = self.copied.blocked(staying.iter());
        // The place past the edge `x` of a layer.
        let past = |x: f64, space: f64| x + space.max(*left);
        let ends_in_gap = |n: &Neighbour| match self.is_in_the_gap(n) {
            true => vec![n.boxes().filter(|r| self.has(r)).map(|r| r.x1).fold(n.rect.x1, f64::max)],
            false => n.past.iter().filter(|r| self.has(r)).map(|r| r.x1).filter(|x| *x > b.x1 && *x < self.gap_end).collect(),
        };
        let past_notes = self.right.iter().flat_map(ends_in_gap).map(|x| past(x, space.min(USABLE)));
        let past_staying = staying.iter().filter(|r| self.has(r)).map(|r| r.x1).filter(|x| *x > b.x1 && *x <= self.gap_end).map(|x| past(x, space));
        let past_others = self.right.iter().flat_map(Neighbour::boxes).chain(&staying).flat_map(|r| self.copied.blocked(std::iter::once(r)));
        let first = past(b.x1, space);
        let starts =
            std::iter::once(first).chain(past_notes).chain(past_staying).chain(past_others.map(|(_, end)| end)).filter(|at| *at + ROUNDING >= first);
        starts.map(|at| self.clear_of(&staying, &blocked, at, space)).collect()
    }

    /// The first place from `at` on that isn't `blocked` and where the copy is clear of the row's `layers`, `space`
    /// past the one before it.
    fn clear_of(&self, layers: &[Rect], blocked: &[(f64, f64)], mut at: f64, space: f64) -> f64 {
        let mut layers: Vec<_> = layers.iter().collect();
        layers.sort_by(|p, q| p.x0.total_cmp(&q.x0));
        let past_layer = |at: f64| layers.iter().find(|r| overlap(r, &self.copied.in_row(at))).map(|r| r.x1 + space.max(self.copied.left));
        let past_stretch = |at: f64| blocked.iter().find(|stretch| is_within(at, stretch)).map(|(_, end)| *end);
        while let Some(next) = past_layer(at).or_else(|| past_stretch(at)).filter(|next| *next > at) {
            at = next;
        }
        at
    }

    /// How far `n` has to move at least for a copy at `at`: past it, unless it is a note before it.
    fn missing(&self, n: &Neighbour, at: f64, space: f64) -> f64 {
        let near = space.min(USABLE);
        let is_before = self.is_in_the_gap(n) && n.rect.x1 + near.max(self.copied.left) <= at + ROUNDING;
        let end = at + self.copied.rect.width() + if n.ends_gap { space } else { near }.max(self.copied.right);
        if is_before { 0.0 } else { (end - n.rect.x0).max(0.0) }
    }

    /// The layers that make room for a copy at `at`, each moved no further than it must. `None`: one of them is locked.
    fn moves_for(&self, at: f64, fit: &Fit) -> Option<Vec<(NodeId, f64)>> {
        let copy = self.copied.placed(at);
        let mut by: Vec<f64> = self.right.iter().map(|n| self.missing(n, at, fit.space)).collect();
        let reaches = |n: &Neighbour| n.boxes().any(|r| copy.iter().any(|c| overlap(r, c)));
        // A note before the copy stays.
        let stays: Vec<bool> = self.right.iter().zip(&by).map(|(n, by)| *by <= ROUNDING && n.rect.x0 < at && !reaches(n)).collect();
        let before = self.right.iter().zip(&stays).filter(|(_, stays)| **stays).flat_map(|(n, _)| n.boxes()).copied();
        let still: Vec<Rect> = before.chain(self.staying.iter().chain(&self.staying_past).copied()).chain([self.copied.rect]).collect();
        // The layers whose move the others have yet to follow, from left to right.
        let mut to_follow: BTreeSet<usize> = (0..by.len()).filter(|i| stays.get(*i) == Some(&false)).collect();
        while let Some(i) = to_follow.pop_first() {
            let (Some(n), Some(slot)) = (self.right.get(i), by.get_mut(i)) else { continue };
            *slot = clear_push(n, &still, &copy, *slot);
            let moved = *slot;
            if moved <= ROUNDING {
                continue;
            }
            if n.locked {
                return None;
            }
            for (j, (other, by)) in self.right.iter().zip(&mut by).enumerate() {
                let follows = n.pushes(other, moved, fit.leave);
                if j != i && stays.get(j) == Some(&false) && follows > *by + ROUNDING {
                    *by = follows;
                    to_follow.insert(j);
                }
            }
        }
        Some(self.right.iter().zip(by).filter(|(_, by)| *by > ROUNDING).map(|(n, by)| (n.id, by)).collect())
    }

    /// Whether `n` lies in the gap beside the frame, before the layer that ends it.
    fn is_in_the_gap(&self, n: &Neighbour) -> bool {
        n.rect.x0 + ROUNDING < self.gap_end
    }

    /// Whether a layer that stays reaches into `room`, made for the copy.
    pub(super) fn stays_in(&self, room: &Room) -> bool {
        self.staying.iter().any(|r| overlap(r, &self.copied.in_row(room.at)))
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

/// Whether two boxes share a height.
fn are_level(p: &Rect, q: &Rect) -> bool {
    p.y0 + ROUNDING < q.y1 && q.y0 + ROUNDING < p.y1
}

/// Whether two boxes overlap, by more than rounding.
fn overlap(p: &Rect, q: &Rect) -> bool {
    are_level(p, q) && p.x0 + ROUNDING < q.x1 && q.x0 + ROUNDING < p.x1
}

/// Whether `at` is inside the stretch, not at its ends.
fn is_within(at: f64, (start, end): &(f64, f64)) -> bool {
    *start + ROUNDING < at && at + ROUNDING < *end
}

/// The stretches from left to right, those that overlap as one.
fn merged(mut stretches: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    stretches.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut apart: Vec<(f64, f64)> = Vec::new();
    for (start, end) in stretches {
        match apart.last_mut().filter(|last| start + ROUNDING < last.1) {
            Some(last) => last.1 = last.1.max(end),
            None => apart.push((start, end)),
        }
    }
    apart
}

/// The least push of `n`, from `push` on, that puts nothing of it on the `copy`, or on one of the `still` boxes it
/// was clear of.
fn clear_push(n: &Neighbour, still: &[Rect], copy: &[Rect], mut push: f64) -> f64 {
    let is_over = |part: &Rect, r: &Rect, push: f64| overlap(&(*part + Vec2::new(push, 0.0)), r);
    let lands_on = |push: f64| {
        let hit = |part: &Rect| still.iter().filter(|r| !is_over(part, r, 0.0)).chain(copy).find(|r| is_over(part, r, push)).map(|r| r.x1 - part.x0);
        n.boxes().find_map(hit)
    };
    while let Some(past) = lands_on(push).filter(|past| *past > push) {
        push = past;
    }
    push
}
