//! Geometry for reordering a smart selection. Rows, columns and grids with one uniform,
//! non-negative gap per axis have unambiguous insertion slots: a grid's cells may differ in size
//! (each column and row keeps how its layers line up: by their start, centre or end) and may be
//! empty, the occupied cells being the slots in reading order. Several marked layers move as one
//! block.
use figcraft_doc::{Document, NodeId};
use figcraft_geom::{Point, Rect, Vec2};

use crate::selection_spacing::{Axis, selection_spacing, spacing_items, tracks};

const EPS: f64 = 0.01;

/// How the layers of one column (or row) line up across it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Align {
    Start,
    Centre,
    End,
}

impl Align {
    /// The alignment every span shares, start first; `None` when they share none.
    fn of(spans: &[(f64, f64)]) -> Option<Self> {
        let first = spans.first()?;
        let all = |f: fn(&(f64, f64)) -> f64| spans.iter().all(|s| (f(s) - f(first)).abs() <= EPS);
        if all(|s| s.0) {
            Some(Self::Start)
        } else if all(|s| (s.0 + s.1) * 0.5) {
            Some(Self::Centre)
        } else if all(|s| s.1) {
            Some(Self::End)
        } else {
            None
        }
    }

    /// Where a layer `size` long starts in a track `extent` long that starts at `at`.
    fn place(self, at: f64, extent: f64, size: f64) -> f64 {
        match self {
            Self::Start => at,
            Self::Centre => at + (extent - size) * 0.5,
            Self::End => at + extent - size,
        }
    }
}

/// Page-space moves, one per layer.
pub type Offsets = Vec<(NodeId, Vec2)>;

#[derive(Clone, Debug)]
pub struct ReorderLayout {
    /// Visual order, independent of selection order and layer stacking.
    pub slots: Vec<(NodeId, Rect)>,
    /// The (row, column) of each slot, in the same order.
    cells: Vec<(usize, usize)>,
    columns: Vec<Align>,
    rows: Vec<Align>,
    gap_x: f64,
    gap_y: f64,
}

impl ReorderLayout {
    pub fn new(doc: &Document, ids: &[NodeId]) -> Option<Self> {
        // Rows, columns and grids whose tracks overlap across their axis are what the spacing
        // handles see; a row keeps its layers' offsets across it there.
        let spacing = selection_spacing(doc, ids);
        Self::from_axes(doc, ids, spacing.horizontal.as_ref(), spacing.vertical.as_ref()).or_else(|| {
            // The tracks of an incomplete grid need not overlap across their axis (a staircase
            // does not), so they come from the layers themselves.
            let items = spacing_items(doc, ids)?;
            let axis = |vertical: bool| Some(tracks(&items, vertical)).filter(|a| a.tracks.len() > 1);
            let (h, v) = (axis(false), axis(true));
            Self::from_axes(doc, ids, h.as_ref(), v.as_ref())
        })
    }

    /// The slots of `ids` laid out in the columns `h` and rows `v`, a missing axis being one track.
    fn from_axes(doc: &Document, ids: &[NodeId], h: Option<&Axis>, v: Option<&Axis>) -> Option<Self> {
        let gap = |axis: Option<&Axis>| match axis {
            Some(a) => a.value.filter(|v| *v >= 0.0),
            None => Some(0.0),
        };
        let (gap_x, gap_y) = (gap(h)?, gap(v)?);
        if ids.len() < 2 {
            return None;
        }
        let track = |axis: Option<&Axis>, id: &NodeId| match axis {
            Some(a) => a.tracks.iter().position(|t| t.ids.contains(id)),
            None => Some(0),
        };
        let mut cells = std::collections::BTreeMap::new();
        for id in ids {
            let (row, col) = (track(v, id)?, track(h, id)?);
            if cells.insert((row, col), (*id, doc.world_bounds(*id)?)).is_some() {
                return None;
            }
        }
        // The occupied cells must connect through shared rows and columns: a diagonal is no grid.
        let mut rows_in = std::collections::BTreeSet::from([cells.keys().next()?.0]);
        let mut cols_in = std::collections::BTreeSet::new();
        loop {
            let reached = rows_in.len() + cols_in.len();
            for (row, col) in cells.keys() {
                if rows_in.contains(row) || cols_in.contains(col) {
                    rows_in.insert(*row);
                    cols_in.insert(*col);
                }
            }
            if rows_in.len() + cols_in.len() == reached {
                break;
            }
        }
        if cells.keys().any(|(row, _)| !rows_in.contains(row)) {
            return None;
        }
        // A row keeps each layer's Y and a column each layer's X, so only a grid's tracks need
        // an alignment; one whose layers share no edge or centre has no single place to fill.
        let aligns = |axis: Option<&Axis>, vertical: bool| -> Option<Vec<Align>> {
            let Some(a) = axis else { return Some(vec![Align::Start]) };
            a.tracks
                .iter()
                .map(|t| {
                    let spans: Vec<_> =
                        t.ids.iter().filter_map(|id| doc.world_bounds(*id)).map(|b| if vertical { (b.y0, b.y1) } else { (b.x0, b.x1) }).collect();
                    if h.is_none() || v.is_none() { Some(Align::Start) } else { Align::of(&spans) }
                })
                .collect()
        };
        let (columns, rows) = (aligns(h, false)?, aligns(v, true)?);
        let (cells, slots) = cells.into_iter().unzip();
        Some(Self { slots, cells, columns, rows, gap_x, gap_y })
    }

    /// Whether each of `marked` can be duplicated in line in this row or column (see
    /// [`Self::duplicate_offsets`]), measured with copies the size of their originals.
    pub fn fits_in_line(&self, doc: &Document, marked: &[NodeId]) -> bool {
        let at: Vec<_> = marked.iter().filter_map(|m| Some((*m, doc.world_bounds(*m)?))).collect();
        at.len() == marked.len() && self.duplicate_offsets(&at).is_some()
    }

    /// Room in a row (or column) for a copy of each marked layer right after it, `copies` pairing
    /// each marked layer with its copy's page bounds: the page-space shift of each later layer that
    /// moves, and the move of each copy (keyed by its original) from where it is to one gap after
    /// its original. Each copy takes its own width (height) plus the gap, so the spacing stays even
    /// whatever size the copy is. `None` for a grid or a marked layer outside the slots.
    pub fn duplicate_offsets(&self, copies: &[(NodeId, Rect)]) -> Option<(Offsets, Offsets)> {
        let vertical = match (self.rows.len(), self.columns.len()) {
            (1, c) if c > 1 => false,
            (r, 1) if r > 1 => true,
            _ => return None,
        };
        if !copies.iter().all(|(m, _)| self.slots.iter().any(|(id, _)| id == m)) {
            return None;
        }
        // Where a box starts along the axis, and how long it is.
        let span = |b: &Rect| if vertical { (b.y0, b.height()) } else { (b.x0, b.width()) };
        let gap = if vertical { self.gap_y } else { self.gap_x };
        let along = |d: f64| if vertical { Vec2::new(0.0, d) } else { Vec2::new(d, 0.0) };
        let (mut shift, mut moves, mut placed) = (0.0, Vec::new(), Vec::new());
        for (id, b) in &self.slots {
            if shift > 0.0 {
                moves.push((*id, along(shift)));
            }
            if let Some((_, c)) = copies.iter().find(|(m, _)| m == id) {
                let ((at, size), (from, copy_size)) = (span(b), span(c));
                placed.push((*id, along(at + shift + size + gap - from)));
                shift += copy_size + gap;
            }
        }
        Some((moves, placed))
    }

    /// Insertion shifts intervening items; swapping exchanges just two entries. Sizes and
    /// original gaps are retained, so unequal-sized layers reflow instead of overlapping.
    pub fn positions(&self, source: NodeId, target: NodeId, swap: bool) -> Option<Vec<(NodeId, Point)>> {
        self.block_positions(source, &[], target, swap)
    }

    /// Like [`Self::positions`], with the `marked` layers moved along with `source` as one block,
    /// in their visual order: the block lands so that `source` takes `target`'s slot (as near as
    /// the ends allow), and the others close up and make room around it. Swapping exchanges one
    /// layer only, so it is `None` when other layers are marked; so is a layer outside the slots.
    pub fn block_positions(&self, source: NodeId, marked: &[NodeId], target: NodeId, swap: bool) -> Option<Vec<(NodeId, Point)>> {
        let from = self.slots.iter().position(|(id, _)| *id == source)?;
        let to = self.slots.iter().position(|(id, _)| *id == target)?;
        if !marked.iter().all(|m| self.slots.iter().any(|(id, _)| id == m)) || (swap && marked.iter().any(|m| *m != source)) {
            return None;
        }
        if from == to {
            return Some(self.slots.iter().map(|(id, b)| (*id, Point::new(b.x0, b.y0))).collect());
        }
        let mut order = self.slots.clone();
        if swap {
            order.swap(from, to);
        } else {
            let moving = |id: &NodeId| *id == source || marked.contains(id);
            let (block, mut rest): (Vec<_>, Vec<_>) = order.into_iter().partition(|(id, _)| moving(id));
            let before = self.slots.iter().take(from).filter(|(id, _)| moving(id)).count();
            let at = to.saturating_sub(before).min(rest.len());
            rest.splice(at..at, block);
            order = rest;
        }
        self.place(&order)
    }

    /// Where the layers left after removing `removed` go when they close up, with the gaps kept:
    /// along a row or a column each takes the next slot from the start; in a grid the layers of a
    /// column that lost some move up in it, from its top, and the other columns stay as they are.
    /// `None` when a removed layer is not one of the slots.
    pub fn closed_positions(&self, removed: &[NodeId]) -> Option<Vec<(NodeId, Point)>> {
        if !removed.iter().all(|r| self.slots.iter().any(|(id, _)| id == r)) {
            return None;
        }
        if self.rows.len() == 1 || self.columns.len() == 1 {
            let order: Vec<_> = self.slots.iter().filter(|(id, _)| !removed.contains(id)).copied().collect();
            return self.place(&order);
        }
        let mut out = Vec::new();
        for col in 0..self.columns.len() {
            // Slots are in reading order, so a column's layers come top to bottom.
            let column: Vec<_> = self.slots.iter().zip(&self.cells).filter(|(_, (_, c))| *c == col).map(|(slot, _)| *slot).collect();
            let shrinks = column.iter().any(|(id, _)| removed.contains(id));
            let mut y = column.iter().map(|(_, b)| b.y0).fold(f64::INFINITY, f64::min);
            for (id, b) in column.iter().filter(|(id, _)| !removed.contains(id)) {
                out.push((*id, Point::new(b.x0, if shrinks { y } else { b.y0 })));
                y += b.height() + self.gap_y;
            }
        }
        Some(out)
    }

    /// The positions of `order`, laid out in the first `order.len()` cells.
    fn place(&self, order: &[(NodeId, Rect)]) -> Option<Vec<(NodeId, Point)>> {
        // Each layer fills the next occupied cell; a track is as long as its longest layer.
        let mut widths = vec![0.0_f64; self.columns.len()];
        let mut heights = vec![0.0_f64; self.rows.len()];
        for ((_, b), (row, col)) in order.iter().zip(&self.cells) {
            let w = widths.get_mut(*col)?;
            *w = w.max(b.width());
            let h = heights.get_mut(*row)?;
            *h = h.max(b.height());
        }
        let x0 = self.slots.iter().map(|(_, b)| b.x0).fold(f64::INFINITY, f64::min);
        let y0 = self.slots.iter().map(|(_, b)| b.y0).fold(f64::INFINITY, f64::min);
        let starts = |sizes: &[f64], mut at: f64, gap: f64| {
            sizes
                .iter()
                .map(|size| {
                    let start = at;
                    at += size + gap;
                    start
                })
                .collect::<Vec<_>>()
        };
        let xs = starts(&widths, x0, self.gap_x);
        let ys = starts(&heights, y0, self.gap_y);
        order
            .iter()
            .zip(&self.cells)
            .map(|((id, b), (row, col))| {
                let x = if self.columns.len() == 1 { b.x0 } else { self.columns.get(*col)?.place(*xs.get(*col)?, *widths.get(*col)?, b.width()) };
                let y = if self.rows.len() == 1 { b.y0 } else { self.rows.get(*row)?.place(*ys.get(*row)?, *heights.get(*row)?, b.height()) };
                Some((*id, Point::new(x, y)))
            })
            .collect()
    }
}
