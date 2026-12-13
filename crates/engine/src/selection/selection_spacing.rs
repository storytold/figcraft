//! Smart-selection spacing in page coordinates. Tracks contain aligned siblings (columns for
//! horizontal spacing, rows for vertical spacing); moving a track preserves its internal layout.
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::Rect;

const EPS: f64 = 0.01;

#[derive(Clone, Debug)]
pub struct Track {
    pub ids: Vec<NodeId>,
    pub bounds: Rect,
    anchor: Rect,
}

#[derive(Clone, Debug)]
pub struct Axis {
    pub tracks: Vec<Track>,
    pub vertical: bool,
    /// None means the existing distances are mixed; setting a value makes them uniform.
    pub value: Option<f64>,
}

impl Axis {
    pub fn start(&self, b: Rect) -> f64 {
        if self.vertical { b.y0 } else { b.x0 }
    }
    pub fn end(&self, b: Rect) -> f64 {
        if self.vertical { b.y1 } else { b.x1 }
    }
    pub fn gap(&self, a: &Track, b: &Track) -> f64 {
        self.start(b.bounds) - self.end(a.bounds)
    }
    /// Desired page-space translations, keeping the first track fixed.
    pub fn offsets(&self, value: f64) -> Vec<(NodeId, f64)> {
        let mut pos = self.tracks.first().map_or(0.0, |t| self.start(t.bounds));
        let mut out = Vec::new();
        for t in &self.tracks {
            let delta = pos - self.start(t.bounds);
            out.extend(t.ids.iter().map(|id| (*id, delta)));
            pos += self.end(t.bounds) - self.start(t.bounds) + value;
        }
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct SelectionSpacing {
    pub horizontal: Option<Axis>,
    pub vertical: Option<Axis>,
}

/// Available only for movable, visible siblings outside normal auto-layout flow. Parent/child
/// selections, instance internals and locked layers must not be moved indirectly by a gap edit.
pub fn selection_spacing(doc: &Document, ids: &[NodeId]) -> SelectionSpacing {
    let Some(items) = spacing_items(doc, ids) else { return SelectionSpacing::default() };
    SelectionSpacing { horizontal: axis(&items, false), vertical: axis(&items, true) }
}

/// The distinct layers of a selection whose spacing may be edited, with their page bounds;
/// `None` when any of them may not be moved (see [`selection_spacing`]).
pub(crate) fn spacing_items(doc: &Document, ids: &[NodeId]) -> Option<Vec<(NodeId, Rect)>> {
    let first = ids.first().and_then(|id| doc.node(*id))?;
    if ids.len() < 2 || ids.len() > 2000 {
        return None;
    }
    let mut items = Vec::new();
    for id in ids {
        let n = doc.node(*id)?;
        if n.parent != first.parent
            || !n.visible
            || doc.ancestors(*id).into_iter().any(|a| doc.node(a).is_some_and(|n| !n.visible))
            || crate::tools::locked_in(doc, *id)
            || crate::components::inside_instance(doc, *id)
            || matches!(n.kind, NodeKind::Page { .. })
            || n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some() && !n.child_layout.absolute)
        {
            return None;
        }
        let determinant = n.parent.map(|p| doc.world_transform(p).determinant()).unwrap_or(1.0);
        if !determinant.is_finite() || determinant.abs() < 1e-12 {
            return None;
        }
        let b = doc.world_bounds(*id)?;
        if ![b.x0, b.y0, b.x1, b.y1].into_iter().all(f64::is_finite) || b.width() <= EPS || b.height() <= EPS {
            return None;
        }
        if !items.iter().any(|(i, _)| i == id) {
            items.push((*id, b));
        }
    }
    Some(items)
}

fn axis(items: &[(NodeId, Rect)], vertical: bool) -> Option<Axis> {
    let result = tracks(items, vertical);
    if result.tracks.len() < 2 {
        return None;
    }
    // Diagonally scattered layers aren't a row/column/grid selection.
    let cross = |b: Rect| if vertical { (b.x0, b.x1) } else { (b.y0, b.y1) };
    let low = result.tracks.iter().map(|t| cross(t.bounds).0).fold(f64::NEG_INFINITY, f64::max);
    let high = result.tracks.iter().map(|t| cross(t.bounds).1).fold(f64::INFINITY, f64::min);
    if high - low <= EPS {
        return None;
    }
    // Tracks must follow one another for one uniform gap: one that ends at or past where the next
    // ends (a wide layer lined up with one column of a row, reaching over the others) has no
    // single gap after it, and a uniform gap would move the row's layers over each other.
    let end = |b: Rect| if vertical { b.y1 } else { b.x1 };
    if result.tracks.windows(2).any(|p| p.first().zip(p.get(1)).is_some_and(|(a, b)| end(b.bounds) <= end(a.bounds) + EPS)) {
        return None;
    }
    Some(result)
}

/// The gap between two neighbouring layers of a smart selection: `after` is the nearest layer
/// past `before` along the axis among those sharing a stretch across it with `before` (the next
/// layer in its row for horizontal gaps, in its column for vertical ones).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub before: NodeId,
    pub after: NodeId,
    /// Where `before` ends and `after` starts along the axis; `start - end` is the gap.
    pub end: f64,
    pub start: f64,
    /// The stretch across the axis the two layers share.
    pub cross: (f64, f64),
}

impl Gap {
    pub fn value(&self) -> f64 {
        self.start - self.end
    }
}

/// The gaps between neighbouring layers along one axis, each layer to the next in its own row
/// (or column), whatever the other rows hold: a wide layer elsewhere doesn't pair layers across
/// it, however it lines up with them. Each pair stands on its own, so diagonally scattered layers,
/// which share no row, have none. Empty when the selection's layers may not be moved (see
/// [`selection_spacing`]).
pub fn gaps(doc: &Document, ids: &[NodeId], vertical: bool) -> Vec<Gap> {
    spacing_items(doc, ids).map_or_else(Vec::new, |items| item_gaps(&items, vertical))
}

fn item_gaps(items: &[(NodeId, Rect)], vertical: bool) -> Vec<Gap> {
    let along = |b: Rect| if vertical { (b.y0, b.y1) } else { (b.x0, b.x1) };
    let cross = |b: Rect| if vertical { (b.x0, b.x1) } else { (b.y0, b.y1) };
    let mut items = items.to_vec();
    items.sort_by(|a, b| along(a.1).0.total_cmp(&along(b.1).0).then(a.0.cmp(&b.0)));
    let mut out = Vec::new();
    for (i, (id, a)) in items.iter().enumerate() {
        let (a0, a1) = along(*a);
        let (c0, c1) = cross(*a);
        // The first later layer that shares a stretch across the axis and reaches further along
        // it; one that starts with this one or lies within it is beside it, not after it.
        let next = items.iter().skip(i + 1).find(|(_, b)| {
            let (b0, b1) = along(*b);
            let (d0, d1) = cross(*b);
            b0 > a0 + EPS && b1 > a1 + EPS && c1.min(d1) - c0.max(d0) > EPS
        });
        if let Some((after, b)) = next {
            let (d0, d1) = cross(*b);
            out.push(Gap { before: *id, after: *after, end: a1, start: along(*b).0, cross: (c0.max(d0), c1.min(d1)) });
        }
    }
    out
}

/// Page-space moves that set the gap between `before` and `after` along one axis to `value`:
/// `after` and the layers that follow it in its row (or column), each the next of the one before,
/// move by the change, so the row's other gaps keep their size and other rows stay where they are.
/// `None` when the two aren't neighbours along the axis.
pub fn gap_offsets(doc: &Document, ids: &[NodeId], vertical: bool, before: NodeId, after: NodeId, value: f64) -> Option<Vec<(NodeId, f64)>> {
    let items = spacing_items(doc, ids)?;
    let gaps = item_gaps(&items, vertical);
    let gap = gaps.iter().find(|g| g.before == before && g.after == after)?;
    let shift = value - gap.value();
    let next: std::collections::HashMap<NodeId, NodeId> = gaps.iter().map(|g| (g.before, g.after)).collect();
    // Each next layer starts further along, so the chain ends; it is at most one pass long.
    let mut out = vec![(after, shift)];
    let mut at = after;
    while let Some(n) = next.get(&at).filter(|_| out.len() <= items.len()) {
        out.push((*n, shift));
        at = *n;
    }
    Some(out)
}

/// Group layers into tracks along one axis (columns for horizontal, rows for vertical) by a
/// shared start, end or centre, in order along it, with the gap between them if it is uniform.
/// Unlike [`selection_spacing`], tracks need not overlap across the axis.
pub(crate) fn tracks(items: &[(NodeId, Rect)], vertical: bool) -> Axis {
    let edges = |b: Rect| if vertical { (b.y0, b.y1) } else { (b.x0, b.x1) };
    let mut items = items.to_vec();
    items.sort_by(|a, b| edges(a.1).0.total_cmp(&edges(b.1).0).then(a.0.cmp(&b.0)));
    let mut tracks: Vec<Track> = Vec::new();
    for (id, b) in items {
        let (lo, hi) = edges(b);
        let aligned = tracks.iter_mut().find(|t| {
            let (a, z) = edges(t.anchor);
            (lo - a).abs() <= EPS || (hi - z).abs() <= EPS || ((lo + hi - a - z) * 0.5).abs() <= EPS
        });
        if let Some(t) = aligned {
            t.ids.push(id);
            t.bounds = t.bounds.union(b);
        } else {
            tracks.push(Track { ids: vec![id], bounds: b, anchor: b });
        }
    }
    tracks.sort_by(|a, b| edges(a.bounds).0.total_cmp(&edges(b.bounds).0));
    let mut result = Axis { tracks, vertical, value: None };
    let gaps: Vec<f64> = result.tracks.windows(2).filter_map(|p| p.first().zip(p.get(1)).map(|(a, b)| result.gap(a, b))).collect();
    result.value = gaps.first().copied().filter(|v| gaps.iter().all(|g| (g - v).abs() <= EPS));
    result
}

/// A spacing gesture never changes selection. Roll it back in its owning document, preserving
/// a subsequent tab/page/selection change and leaving another document's gesture alone.
pub fn cancel_gesture(session: &mut crate::Session, uid: u64) {
    if let Some(ds) = session.docs.iter_mut().find(|d| d.uid == uid)
        && let Some(it) = ds.interaction.take()
    {
        ds.doc = it.doc;
        ds.revision += 1;
        ds.clean_selection();
    }
}
