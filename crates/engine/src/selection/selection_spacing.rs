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
/// past `before` along the axis over some stretch across it (the next layer in its row for
/// horizontal gaps, in its column for vertical ones). A layer beside several smaller ones, such
/// as a wide layer above a row, has a gap to each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub before: NodeId,
    pub after: NodeId,
    /// Where `before` ends and `after` starts along the axis; `start - end` is the gap.
    pub end: f64,
    pub start: f64,
    /// The stretch across the axis where `after` is the nearest layer past `before`; from
    /// [`gaps`], the longest part of it that no other selected layer lies over.
    pub cross: (f64, f64),
    /// The gap can be set on its own ([`gap_offsets`]): moving `after` and what follows it changes
    /// no other gap, as it would where `after` is also the neighbour of a layer in another row.
    pub alone: bool,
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
    let Some(items) = spacing_items(doc, ids) else { return vec![] };
    let mut gaps = item_gaps(&items, vertical);
    mark_alone(&items, vertical, &mut gaps);
    uncovered(&items, vertical, gaps)
}

/// Trims each open gap's stretch across the axis to its longest part that no other selected layer
/// lies over, such as a wide layer behind a row, so a handle never sits on a layer; drops the gaps
/// left with none.
fn uncovered(items: &[(NodeId, Rect)], vertical: bool, gaps: Vec<Gap>) -> Vec<Gap> {
    let along = |b: Rect| if vertical { (b.y0, b.y1) } else { (b.x0, b.x1) };
    let cross = |b: Rect| if vertical { (b.x0, b.x1) } else { (b.y0, b.y1) };
    gaps.into_iter()
        .filter_map(|mut g| {
            if g.value() <= EPS {
                return Some(g);
            }
            let mut over = Cover::default();
            for (id, b) in items {
                let (b0, b1) = along(*b);
                if *id != g.before && *id != g.after && b0 < g.start - EPS && b1 > g.end + EPS {
                    over.add(cross(*b));
                }
            }
            g.cross = over.longest_open(g.cross)?;
            Some(g)
        })
        .collect()
}

/// Sets [`Gap::alone`] in one pass over the layers, last along the axis first, so each layer's
/// followers are summed up before it: whether each of them has no other neighbour before it, and
/// where across the axis the gaps leading to them lie. A gap can change alone when `after` has no
/// other neighbour before it, nor has anything that follows it (it would change that gap too), and
/// every gap on the way to them shares the edited gap's stretch across the axis: one that lies
/// wholly beyond it is a gap of another row, which would change too. A follower reached two ways,
/// such as a layer below two others, counts as shared even where both ways start at `after`; that
/// gap then shows no handle.
fn mark_alone(items: &[(NodeId, Rect)], vertical: bool, gaps: &mut [Gap]) {
    let [_, before] = next_of(gaps);
    let mut past: std::collections::HashMap<NodeId, Vec<Edge>> = std::collections::HashMap::new();
    for g in gaps.iter() {
        past.entry(g.before).or_default().push((g.after, g.cross));
    }
    let along = |b: &Rect| if vertical { b.y0 } else { b.x0 };
    let mut order: Vec<&(NodeId, Rect)> = items.iter().collect();
    order.sort_by(|a, b| along(&b.1).total_cmp(&along(&a.1)));
    let single = |id: &NodeId| before.get(id).is_some_and(|b| b.len() == 1);
    // For each layer: everything that follows it has one neighbour before it; the nearest end and
    // the furthest start across the axis among the gaps on the way to them.
    let mut sums: std::collections::HashMap<NodeId, (bool, f64, f64)> = std::collections::HashMap::new();
    for (id, _) in order {
        let mut sum = (true, f64::INFINITY, f64::NEG_INFINITY);
        for (c, (lo, hi)) in past.get(id).into_iter().flatten() {
            let Some(&(closed, end, start)) = sums.get(c) else { continue };
            sum = (sum.0 && closed && single(c), sum.1.min(end).min(*hi), sum.2.max(start).max(*lo));
        }
        sums.insert(*id, sum);
    }
    for g in gaps {
        let (lo, hi) = g.cross;
        g.alone = single(&g.after) && sums.get(&g.after).is_some_and(|&(closed, end, start)| closed && end - lo > EPS && hi - start > EPS);
    }
}

/// At most this many gaps per layer on average: a regular grid has fewer than one per layer and
/// axis, and layers that each span many others are too dense to show a handle in every gap.
const GAPS_PER_LAYER: usize = 8;

fn item_gaps(items: &[(NodeId, Rect)], vertical: bool) -> Vec<Gap> {
    let along = |b: Rect| if vertical { (b.y0, b.y1) } else { (b.x0, b.x1) };
    let cross = |b: Rect| if vertical { (b.x0, b.x1) } else { (b.y0, b.y1) };
    let mut items = items.to_vec();
    items.sort_by(|a, b| along(a.1).0.total_cmp(&along(b.1).0).then(a.0.cmp(&b.0)));
    let limit = items.len().saturating_mul(GAPS_PER_LAYER);
    let mut out = Vec::new();
    for (i, (id, a)) in items.iter().enumerate() {
        let (a0, a1) = along(*a);
        let (c0, c1) = cross(*a);
        // Later layers that reach further along the axis, nearest first, each the neighbour over
        // the stretch across it that no nearer one covers; one that starts with this one or lies
        // within it is beside it, not after it.
        let mut covered = Cover::default();
        for (after, b) in items.iter().skip(i + 1) {
            let (b0, b1) = along(*b);
            let (d0, d1) = cross(*b);
            let shared = (c0.max(d0), c1.min(d1));
            if b0 <= a0 + EPS || b1 <= a1 + EPS || shared.1 - shared.0 <= EPS {
                continue;
            }
            if let Some(open) = covered.longest_open(shared) {
                out.push(Gap { before: *id, after: *after, end: a1, start: b0, cross: open, alone: false });
                if out.len() > limit {
                    return vec![];
                }
                covered.add(shared);
            }
            if covered.covers((c0, c1)) {
                break;
            }
        }
    }
    out
}

/// Disjoint stretches across the axis, in order, merged as they are added: each addition and
/// look-up touches only the stretches it overlaps, which it then merges into one.
#[derive(Default)]
struct Cover(Vec<(f64, f64)>);

impl Cover {
    /// The stretches that reach into `span`, as a range of indices.
    fn within(&self, span: (f64, f64)) -> std::ops::Range<usize> {
        // Disjoint and in order, so their starts and ends are both sorted.
        let first = self.0.partition_point(|c| c.1 <= span.0);
        let end = self.0.partition_point(|c| c.0 < span.1).max(first);
        first..end
    }

    /// The longest part of `span` that no stretch covers, if any is longer than `EPS`.
    fn longest_open(&self, span: (f64, f64)) -> Option<(f64, f64)> {
        let mut best: Option<(f64, f64)> = None;
        let mut at = span.0;
        let cuts = self.0.get(self.within(span)).unwrap_or_default();
        for (lo, hi) in cuts.iter().copied().chain(std::iter::once((span.1, span.1))) {
            let lo = lo.min(span.1);
            if lo - at > EPS && best.is_none_or(|b| lo - at > b.1 - b.0) {
                best = Some((at, lo));
            }
            at = at.max(hi);
        }
        best
    }

    /// Whether one stretch covers all of `span` but `EPS` at either end: added stretches are merged,
    /// so a covered span lies in one of them.
    fn covers(&self, span: (f64, f64)) -> bool {
        let range = self.within(span);
        range.len() == 1 && self.0.get(range.start).is_some_and(|c| c.0 <= span.0 + EPS && c.1 >= span.1 - EPS)
    }

    fn add(&mut self, span: (f64, f64)) {
        let range = self.within(span);
        let merged = self.0.get(range.clone()).unwrap_or_default().iter().fold(span, |m, c| (m.0.min(c.0), m.1.max(c.1)));
        self.0.splice(range, [merged]);
    }
}

/// The neighbours past each layer, and the ones before it.
type Next = [std::collections::HashMap<NodeId, Vec<NodeId>>; 2];

/// A gap seen from its near layer: the layer past it, and the stretch across the axis it spans.
type Edge = (NodeId, (f64, f64));

fn next_of(gaps: &[Gap]) -> Next {
    let mut next = Next::default();
    for g in gaps {
        next[0].entry(g.before).or_default().push(g.after);
        next[1].entry(g.after).or_default().push(g.before);
    }
    next
}

/// `after` and every layer that follows it, each the neighbour past one before it: what moves when
/// a gap before `after` alone changes.
fn downstream(gaps: &[Gap], after: NodeId) -> std::collections::HashSet<NodeId> {
    let [past, _] = next_of(gaps);
    let mut moving = std::collections::HashSet::from([after]);
    let mut todo = vec![after];
    while let Some(at) = todo.pop() {
        for n in past.get(&at).into_iter().flatten() {
            if moving.insert(*n) {
                todo.push(*n);
            }
        }
    }
    moving
}

/// Page-space moves that set the gap between `before` and `after` along one axis to `value`:
/// `after` and the layers that follow it in its row (or column) move by the change, so the row's
/// other gaps keep their size and other rows stay where they are. An error, saying why, when the
/// two aren't neighbours along the axis, when the move would change another gap too (see
/// [`Gap::alone`]), or when a moving layer would run further into a layer that stays (a tall layer
/// reaching into a row whose nearest layer hides the one behind it). Only `after` may move onto
/// `before`, as a negative gap asks; nothing that follows it may.
pub fn gap_offsets(
    doc: &Document,
    ids: &[NodeId],
    vertical: bool,
    before: NodeId,
    after: NodeId,
    value: f64,
) -> Result<Vec<(NodeId, f64)>, &'static str> {
    let items = spacing_items(doc, ids).ok_or("these layers' spacing can't be edited")?;
    let mut gaps = item_gaps(&items, vertical);
    mark_alone(&items, vertical, &mut gaps);
    let gap = gaps.iter().find(|g| g.before == before && g.after == after).ok_or("`between` names no two neighbouring layers along this axis")?;
    if !gap.alone {
        return Err("this gap can't change alone: it would change a gap in another row too");
    }
    let shift = value - gap.value();
    let moving = downstream(&gaps, after);
    let along = |b: Rect| if vertical { (b.y0, b.y1) } else { (b.x0, b.x1) };
    let cross = |b: Rect| if vertical { (b.x0, b.x1) } else { (b.y0, b.y1) };
    let overlap = |a: (f64, f64), b: (f64, f64)| a.1.min(b.1) - a.0.max(b.0);
    // A negative gap may move `after` onto `before`; no other layer that stays, in this row or
    // reaching into it from another, may be run into further than it already is.
    let staying: Vec<&(NodeId, Rect)> = items.iter().filter(|(id, _)| !moving.contains(id)).collect();
    for (id, m) in items.iter().filter(|(id, _)| moving.contains(id)) {
        let (m0, m1) = along(*m);
        let near = |(t, b): &&&(NodeId, Rect)| !(*id == after && *t == before) && overlap(cross(*b), cross(*m)) > EPS;
        for (_, t) in staying.iter().filter(near) {
            if overlap((m0 + shift, m1 + shift), along(*t)) > overlap((m0, m1), along(*t)).max(0.0) + EPS {
                return Err("the gap can't be that small: a layer would run into one that stays");
            }
        }
    }
    Ok(items.iter().filter(|(id, _)| moving.contains(id)).map(|(id, _)| (*id, shift)).collect())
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
