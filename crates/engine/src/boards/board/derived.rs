use figcraft_doc::{BoardShape, RouteEnd, ShapeFit, Sizing, TextAutoResize, stamp_target_of};

use super::items::{owner_of_text, shape_padding, text_of};
use super::{
    Affine, BTreeSet, BezPath, BoardItem, Connector, Document, End, NodeId, NodeKind, PathEl, Point, Rect, Routing, Shape, VectorNetwork, is_board,
};

// ---------------------------------------------------------------------------------------------
// Derived data (the normalize pass).

/// Before text is measured: a shape with text grows taller to fit its text ([`fit_shape`]) and a
/// resized shape keeps its text inside its outline. A sticky's text keeps whatever size it has
/// (FigJam's size is the note's own setting).
pub(crate) fn settle_text(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    if !is_board(doc) {
        return;
    }
    crate::board_table::settle_resize(doc, before, touched);
    super::code::settle_code(doc, touched);
    super::tape::settle_tape(doc, before, touched);
    // The shapes touched, or whose text was (typed in, resized).
    let shapes: BTreeSet<NodeId> = touched
        .iter()
        .map(|&id| owner_of_text(doc, id).unwrap_or(id))
        .filter(|&id| doc.node(id).is_some_and(|n| matches!(n.board, Some(BoardItem::Shape { .. }))))
        .collect();
    for id in shapes {
        let was = before.node(id).and_then(|b| match b.board {
            Some(BoardItem::Shape { shape, .. }) => Some((b.height, shape)),
            _ => None,
        });
        fit_shape(doc, id, was);
        if doc.node(id).is_some_and(|n| before.node(id).is_none_or(|b| (b.width, b.height) != (n.width, n.height))) {
            fit_padding(doc, id);
        }
    }
}

/// Shape with text `id`'s text room (its padding) for the size it has.
fn fit_padding(doc: &mut Document, id: NodeId) {
    let Some(n) = doc.node(id) else { return };
    if let Some(BoardItem::Shape { shape, .. }) = n.board {
        let pad = shape_padding(shape, n.width, n.height);
        if n.layout.as_ref().is_some_and(|l| l.padding != pad)
            && let Some(l) = doc.node_mut(id).and_then(|k| k.layout.as_mut())
        {
            l.padding = pad;
        }
    }
}

/// The tallest a shape grows to fit its text (as tall as `board.shape` makes one).
const MAX_SHAPE_HEIGHT: f64 = 100_000.0;

/// Shape with text `id` as tall as its text needs at its width and text size, and never less than
/// the height it was last given; `was` is its height and outline before the edit. A rectangle and
/// most outlines grow and shrink downwards, their top staying put; round and diamond-like ones both
/// ways, their centre staying put ([`BoardShape::grows_both_ways`]), back to exactly where they
/// were given, also after the outline changed (the box as given is kept in `set_at`, whichever way
/// it grows). A resize marks its height as given ([`crate::cmd::props::give_size`]), which becomes
/// `set_height`; any other height (an undo, a paste, an edit from a live session) keeps the
/// `set_height` it comes with. A height given shorter than the
/// text needs is kept (`short`): the text is cut off with an ellipsis and typing doesn't grow it
/// until it is fitted again (`board.fitShape`) or given another height. Text that is not sized by
/// its lines (fixed, or set to truncate) is left alone.
fn fit_shape(doc: &mut Document, id: NodeId, was: Option<(f64, BoardShape)>) {
    let Some(n) = doc.node(id) else { return };
    let Some(BoardItem::Shape { shape, fit: stored }) = n.board else { return };
    let (w, h) = (n.width, n.height);
    if n.layout.is_none() || !(w.is_finite() && h.is_finite()) {
        return;
    }
    let Some(need) = text_need(doc, id, shape, w, stored.cut) else { return };
    // Only a height given here on purpose (`given`, set by a resize) is taken as the one to keep.
    // Any other height (fitting's, an undo's, or one a live session merged in, perhaps beside
    // another person's change of outline) follows the height kept, so a grown height is never
    // mistaken for a given one.
    let given = stored.given;
    let kept = stored.set_height.filter(|s| s.is_finite() && *s >= 0.0).unwrap_or(h);
    let resized = was.is_some_and(|(b, _)| (b - h).abs() > 1e-6);
    let set = if given { h } else { kept };
    // A height given by a resize is kept whenever the text needs more, however little.
    let short = if given && resized { need > h + 1e-6 } else { stored.short };
    // A shape made shorter than its text by hand is as tall as it was given, whatever height an
    // edit from elsewhere (a live session merging another person's grown height) brought.
    let fit = if short { set } else { set.max(need) };
    let grown = fit > set + 1e-6;
    // The box as given, kept while the shape stays where fitting put it (else it was moved: the
    // box is where it is now), so it shrinks back to exactly there with no drift. Where fitting
    // put it follows the outline it had then, or the one it has (an edit from a live session
    // arrives fitted to its new outline).
    let lift = |kind: BoardShape, height: f64, from: f64| if kind.grows_both_ways() { (height - from) / 2.0 } else { 0.0 };
    let [a, b, c, d, e, f] = n.transform.as_coeffs();
    let at = |p: [f64; 2], l: f64| [p[0] - c * l, p[1] - d * l];
    let near = |p: [f64; 2]| (p[0] - e).abs() <= 1e-6 && (p[1] - f).abs() <= 1e-6;
    let before_kind = was.map_or(shape, |(_, k)| k);
    let anchor = if given {
        [e, f]
    } else {
        stored
            .set_at
            .filter(|p| [before_kind, shape].into_iter().any(|k| near(at(*p, lift(k, h, kept)))))
            .unwrap_or_else(|| at([e, f], -lift(before_kind, h, kept)))
    };
    let to = at(anchor, lift(shape, fit, set));
    if (fit - h).abs() > 1e-6 {
        figcraft_layout::set_size(doc, id, w, fit);
        figcraft_layout::apply_constraints(doc, id, w, h);
    }
    let cut = cut_text(doc, id, short && need > fit + 1e-6, stored.cut);
    let now = ShapeFit { set_height: Some(set), set_at: grown.then_some(anchor), short, cut, given: false };
    if (to != [e, f] || now != stored)
        && let Some(n) = doc.node_mut(id)
    {
        if to != [e, f] {
            n.transform = Affine::new([a, b, c, d, to[0], to[1]]);
        }
        if now != stored
            && let Some(BoardItem::Shape { fit, .. }) = n.board.as_mut()
        {
            *fit = now;
        }
    }
}

/// The height shape with text `id` needs for its text at width `w` (rounded up), or `None` when
/// its text is not sized by its lines: fixed, or truncating other than to be cut off (`cut`).
fn text_need(doc: &Document, id: NodeId, shape: BoardShape, w: f64, cut: bool) -> Option<f64> {
    let [top, right, bottom, left] = shape.text_insets();
    let room = 1.0 - top - bottom;
    let text = text_of(doc, id).and_then(|t| doc.node(t))?;
    if text.kind.text().is_some_and(|t| t.auto_resize == TextAutoResize::Truncate && !cut) {
        return None;
    }
    // An empty shape, or one with one blank line, needs no room (its caret's line may be taller
    // than a small shape's room); blank lines below one another do.
    if text.kind.text().is_none_or(|t| t.characters.trim().is_empty() && !t.characters.contains('\n')) {
        return Some(0.0);
    }
    let mut probe = text.clone();
    probe.width = (w * (1.0 - left - right)).max(1.0);
    // Measured as the auto-height text it is while it fits.
    if let Some(t) = probe.kind.text_mut().filter(|t| t.auto_resize == TextAutoResize::Truncate) {
        t.auto_resize = TextAutoResize::Height;
    }
    let (_, lines) = figcraft_text::auto_size(&probe).filter(|_| room > 0.0)?;
    let need = (lines / room).ceil();
    need.is_finite().then(|| need.clamp(0.0, MAX_SHAPE_HEIGHT))
}

/// Shape `id`'s text cut off at the bottom of its text room with an ellipsis (a truncating box
/// filling the room), or back to growing with its lines when it was cut off here (`was_cut`), never
/// when it was set to truncate otherwise. Whether it is cut off here now.
fn cut_text(doc: &mut Document, id: NodeId, cut: bool, was_cut: bool) -> bool {
    let Some(t) = text_of(doc, id) else { return false };
    let Some(mode) = doc.node(t).and_then(|n| n.kind.text()).map(|td| td.auto_resize) else { return false };
    let (to, sizing) = match (cut, mode) {
        (true, TextAutoResize::Height) => (TextAutoResize::Truncate, Sizing::Fill),
        (false, TextAutoResize::Truncate) if was_cut => (TextAutoResize::Height, Sizing::Hug),
        _ => return cut && was_cut && mode == TextAutoResize::Truncate,
    };
    if let Some(n) = doc.node_mut(t)
        && let Some(td) = n.kind.text_mut()
    {
        td.auto_resize = to;
        n.child_layout.sizing_v = sizing;
    }
    cut
}

/// Whether shape with text `id` is shorter than its text, which is cut off: the fit button shows
/// under it.
pub fn cuts_text(doc: &Document, id: NodeId) -> bool {
    let cut = doc.node(id).is_some_and(|n| matches!(n.board, Some(BoardItem::Shape { fit: ShapeFit { short: true, cut: true, .. }, .. })));
    cut && text_of(doc, id).and_then(|t| doc.node(t)).and_then(|t| t.kind.text()).is_some_and(|t| t.auto_resize == TextAutoResize::Truncate)
}

/// Board shapes with text and their widths, before auto layout runs (see [`refit_after_layout`]).
pub(crate) fn shape_widths(doc: &Document) -> Vec<(NodeId, f64)> {
    if !is_board(doc) {
        return Vec::new();
    }
    doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::Shape { .. }))).map(|n| (n.id, n.width)).collect()
}

/// After auto layout: a shape with text whose width the layout changed (`widths` are those before
/// it) takes the text room and the height its text needs at its final width, and it and the auto
/// layout frames around it lay out again.
pub(crate) fn refit_after_layout(doc: &mut Document, widths: &[(NodeId, f64)], m: &dyn figcraft_layout::Measure) {
    let mut frames = BTreeSet::new();
    for &(id, w) in widths {
        let Some(n) = doc.node(id) else { continue };
        if (n.width - w).abs() <= 1e-6 {
            continue;
        }
        let Some(BoardItem::Shape { shape, .. }) = n.board else { continue };
        // The layout gives no height: the one it has is the one fitting placed.
        fit_shape(doc, id, Some((n.height, shape)));
        fit_padding(doc, id);
        frames.extend(std::iter::once(id).chain(doc.ancestors(id)).filter(|a| doc.node(*a).is_some_and(|n| n.layout.is_some())));
    }
    let mut frames: Vec<NodeId> = frames.into_iter().collect();
    frames.sort_by_key(|id| std::cmp::Reverse(doc.ancestors(*id).len()));
    figcraft_layout::with_layout_budget(|| {
        for f in frames {
            figcraft_layout::layout_frame(doc, f, m);
        }
    });
}

/// After layout: connectors run between their ends again (an end whose layer is gone stays where
/// it was), one moved on its own takes its free ends along, and labels sit at their middles. Only
/// the connectors and labels an edit can have moved are looked at: touched themselves, or with a
/// touched (or gone) end, connector or layer around them.
pub(crate) fn settle_routes(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    if !is_board(doc) || touched.is_empty() {
        return;
    }
    let hit = |doc: &Document, id: NodeId| touched.contains(&id) || doc.ancestors(id).iter().any(|a| touched.contains(a));
    let moved = moved_areas(doc, before, touched);
    // An elbow near an object that moved, came or went can have it in its way now, or no longer.
    let near_moved = |id: NodeId, c: &Connector| {
        c.routing == Routing::Elbow && c.path.is_none() && doc.world_bounds(id).is_some_and(|b| moved.iter().any(|m| m.overlaps(b)))
    };
    let (mut connectors, mut labels) = (Vec::new(), Vec::new());
    for n in doc.nodes() {
        match &n.board {
            Some(BoardItem::Connector(c)) => {
                let ends = [c.from.node(), c.to.node()].into_iter().flatten();
                if hit(doc, n.id) || ends.into_iter().any(|e| !doc.contains(e) || hit(doc, e)) || near_moved(n.id, c) {
                    connectors.push((n.id, c.clone()));
                }
            }
            Some(BoardItem::Label { connector }) => labels.push((n.id, *connector)),
            _ => {}
        }
    }
    let rerouted: BTreeSet<NodeId> = connectors.iter().map(|(id, _)| *id).collect();
    for (id, mut c) in connectors {
        let changed = detach_gone_ends(doc, id, &mut c) | carry_free_ends(doc, before, touched, id, &mut c);
        if changed && let Some(n) = doc.node_mut(id) {
            n.board = Some(BoardItem::Connector(c.clone()));
        }
        if let Some(pts) = route(doc, &c) {
            place_route(doc, id, &pts, c.routing);
        }
    }
    let todo: Vec<(NodeId, NodeId)> = labels
        .into_iter()
        .filter(|&(label, connector)| {
            // An object moved onto a label, or off (or onto) the middle of its route, slides it
            // along its elbow, even when the connector itself didn't move.
            let covered =
                [doc.world_bounds(label), label_home(doc, label, connector)].into_iter().flatten().any(|b| moved.iter().any(|m| m.overlaps(b)));
            rerouted.contains(&connector) || touched.contains(&connector) || hit(doc, label) || covered
        })
        .collect();
    // Labels still to place are where they were before the edit: the ones placed after them keep
    // clear of where the earlier ones went.
    let mut pending: BTreeSet<NodeId> = todo.iter().map(|(l, _)| *l).collect();
    for (label, connector) in todo {
        pending.remove(&label);
        place_label(doc, label, connector, &pending);
    }
}

/// Where the objects an edit touched that elbows go around (or the sections and frames on the page
/// holding them) were before it and are now (#1707).
fn moved_areas(doc: &Document, before: &Document, touched: &BTreeSet<NodeId>) -> Vec<Rect> {
    let mut out = Vec::new();
    for &id in touched {
        for d in [before, doc] {
            let Some(n) = d.node(id) else { continue };
            let on_page = n.board.is_none() && n.parent.and_then(|p| d.node(p)).is_some_and(|p| p.is_page());
            if (is_obstacle(n.board.as_ref()) || on_page)
                && let Some(b) = d.world_bounds(id)
            {
                out.push(b);
            }
        }
    }
    out
}

/// After layout: a stamp moves with the object it sits on; one moved by itself (a drag, a nudge)
/// sits on whatever is under its centre now; one whose object is gone, or on another page, sits on
/// nothing and stays where it is. One already moved along with its object (sorting the object into
/// a group moves both), or not moved on the board at all, keeps it, even when its centre lies off it.
pub(crate) fn settle_stamps(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    if !is_board(doc) || touched.is_empty() {
        return;
    }
    let hit = |doc: &Document, id: NodeId| touched.contains(&id) || doc.ancestors(id).iter().any(|a| touched.contains(a));
    // Stickers stick by the same rules as stamps.
    let stamps: Vec<(NodeId, Option<NodeId>)> = doc.nodes().filter_map(|n| Some((n.id, n.board.as_ref()?.stuck_on()?))).collect();
    for (id, on) in stamps {
        // A group refitting around a moved note rewrites the stamps in it without moving them.
        let moved_on_board = || before.world_bounds(id).zip(doc.world_bounds(id)).is_some_and(|(b, n)| (b.center() - n.center()).hypot() > 1e-6);
        let moved_itself = touched.contains(&id)
            && before.node(id).zip(doc.node(id)).is_some_and(|(b, n)| b.transform != n.transform)
            && moved_on_board()
            && !on.and_then(|t| still_to_carry(doc, before, id, t)).is_some_and(|d| d.hypot() <= 1e-6);
        let gone = on.is_some_and(|t| !doc.contains(t) || doc.page_of(t) != doc.page_of(id));
        let now = if moved_itself {
            doc.world_bounds(id).and_then(|b| stamp_target_of(doc, id, b.center()))
        } else if gone {
            None
        } else {
            if let Some(t) = on.filter(|t| hit(doc, *t)) {
                carry(doc, before, id, t);
            }
            on
        };
        if now != on
            && let Some(slot) = doc.node_mut(id).and_then(|n| n.board.as_mut()).and_then(BoardItem::stuck_on_mut)
        {
            *slot = now;
        }
        if let Some(t) = now.filter(|_| moved_itself) {
            lift_above(doc, id, t);
        }
    }
}

/// Stamp `id`, sorted into a section or group and let go on object `on` in another layer, or in
/// its own one but painted over it, goes just above it there, where it shows (it keeps its place
/// on the board).
fn lift_above(doc: &mut Document, id: NodeId, on: NodeId) {
    let (Some(from), Some(to)) = (doc.node(id).and_then(|n| n.parent), doc.node(on).and_then(|n| n.parent)) else { return };
    if on == from || figcraft_doc::stamp_search_root(doc, from) == from {
        return;
    }
    let (Some(at), Some(own)) = (doc.index_in_parent(on), doc.index_in_parent(id)) else { return };
    if from == to && own > at {
        return;
    }
    if doc.reparent(id, to, Some(at + 1)).is_err() {
        return;
    }
    for g in [from, to] {
        if doc.node(g).is_some_and(|n| matches!(n.kind, NodeKind::Group)) {
            // A group's box follows its layers; one that can't be fitted keeps its old box.
            let _ = doc.fit_to_children(g);
        }
    }
}

/// Stamp `id` follows object `on` from where it was in `before`: its centre goes where the object's
/// move takes it (the stamp itself neither turns nor scales). Where it is taken from is its centre
/// in `before`, so a move it already made with a layer holding both (a section) isn't made twice.
fn carry(doc: &mut Document, before: &Document, id: NodeId, on: NodeId) {
    // One inside its object (dropped into it before objects stopped taking layers in) already
    // moves with it.
    if doc.is_ancestor(on, id) {
        return;
    }
    let Some(d) = still_to_carry(doc, before, id, on) else { return };
    if !(d.x.is_finite() && d.y.is_finite()) || d.hypot() <= 1e-9 {
        return;
    }
    let parent = doc.node(id).and_then(|n| n.parent).map_or(Affine::IDENTITY, |p| doc.world_transform(p));
    if let Some(n) = doc.node_mut(id) {
        n.transform = parent.inverse() * Affine::translate(d) * parent * n.transform;
    }
}

/// How far stamp `id`'s centre is from where object `on`'s move since `before` takes it.
fn still_to_carry(doc: &Document, before: &Document, id: NodeId, on: NodeId) -> Option<figcraft_geom::Vec2> {
    before.node(on)?;
    let (was, is) = (before.world_transform(on), doc.world_transform(on));
    let c = doc.world_bounds(id)?.center();
    let from = before.world_bounds(id).map_or(c, |b| b.center());
    Some(is * (was.inverse() * from) - c)
}

/// The ends of connector `id` (as `c`) whose layer is gone or on another page stay where they are
/// drawn, as points. Whether any did.
fn detach_gone_ends(doc: &Document, id: NodeId, c: &mut Connector) -> bool {
    let (page, ends) = (doc.page_of(id), ends_now(doc, id));
    let mut detached = false;
    for (end, at) in [(&mut c.from, ends.map(|e| e.0)), (&mut c.to, ends.map(|e| e.1))] {
        if let (End::Node { node, .. }, Some(p)) = (*end, at)
            && (!doc.contains(node) || doc.page_of(node) != page)
        {
            *end = End::Point { x: p.x, y: p.y };
            detached = true;
        }
    }
    detached
}

/// Connector `id` (as `c`) moved by itself (a drag, a nudge: its place changed but not what it
/// joins): its free ends move with it. Whether they did.
fn carry_free_ends(doc: &Document, before: &Document, touched: &BTreeSet<NodeId>, id: NodeId, c: &mut Connector) -> bool {
    let (Some(b), Some(n)) = (before.node(id), doc.node(id)) else { return false };
    if !touched.contains(&id) || b.transform == n.transform || b.board != n.board {
        return false;
    }
    let Some(expected) = route(doc, c).and_then(|pts| finite_box(&route_path(&pts, c.routing))).map(|b| b.origin()) else { return false };
    let d = (doc.world_transform(id) * Point::ZERO) - expected;
    if d.hypot() <= 1e-9 {
        return false;
    }
    let mut moved = false;
    for end in [&mut c.from, &mut c.to] {
        if let End::Point { x, y } = end {
            (*x, *y) = (*x + d.x, *y + d.y);
            moved = true;
        }
    }
    moved
}

/// Label `label` at the middle of connector `connector`; gone with it when it is gone. On an elbow
/// that goes around objects, a label that would cover one, or the label of another connector
/// joining the same objects (other than those `pending`, still to be placed), slides along the
/// route to the nearest place clear of them and of the objects it joins.
fn place_label(doc: &mut Document, label: NodeId, connector: NodeId, pending: &BTreeSet<NodeId>) {
    let pts = doc.node(connector).and_then(|_| route_page_points(doc, connector)).unwrap_or_default();
    let total: f64 = pts.windows(2).map(|s| (s[1] - s[0]).hypot()).sum();
    let Some(mid) = point_along(&pts, total / 2.0) else {
        let _ = doc.remove(label);
        return;
    };
    let Some(n) = doc.node(label) else { return };
    let (blocks, ends) = match &doc.node(connector).and_then(|c| c.board.as_ref()) {
        Some(BoardItem::Connector(c)) if c.routing == Routing::Elbow && c.path.is_none() => {
            let mut b = obstacles(doc, c);
            b.extend(sibling_labels(doc, label, connector, c, pending));
            let ends = [c.from.node(), c.to.node()].into_iter().flatten().filter_map(|e| doc.world_bounds(e)).collect();
            (b, ends)
        }
        _ => (Vec::new(), Vec::new()),
    };
    let size = (n.width, n.height);
    let off = |p: Point, rects: &[Rect]| {
        let r = Rect::from_center_size(p, size);
        !rects.iter().any(|b| b.intersect(r).area() > 0.0)
    };
    const TRIES: usize = 256;
    let step = total / (2 * TRIES) as f64;
    // Nothing in the way keeps it at the middle (even over the ends of a short connector); else
    // the nearest place clear of the ends too.
    let mid = if off(mid, &blocks) {
        mid
    } else {
        (0..=TRIES)
            .flat_map(|i| [total / 2.0 - i as f64 * step, total / 2.0 + i as f64 * step])
            .filter(|d| (0.0..=total).contains(d))
            .filter_map(|d| point_along(&pts, d))
            .find(|p| off(*p, &blocks) && off(*p, &ends))
            .unwrap_or(mid)
    };
    let pw = n.parent.map_or(Affine::IDENTITY, |p| doc.world_transform(p));
    let local = pw.inverse() * mid;
    let t = Affine::translate((local.x - n.width / 2.0, local.y - n.height / 2.0));
    if n.transform != t
        && let Some(n) = doc.node_mut(label)
    {
        n.transform = t;
    }
}

/// Where the labels (other than `label` and those `pending`) of the other connectors joining the
/// same two objects as connector `id` (`c`) are on the page: a detour can put two such routes on
/// one run, and their labels on one another.
fn sibling_labels(doc: &Document, label: NodeId, id: NodeId, c: &Connector, pending: &BTreeSet<NodeId>) -> Vec<Rect> {
    let pair = |c: &Connector| {
        let (a, b) = (c.from.node()?, c.to.node()?);
        Some((a.min(b), a.max(b)))
    };
    let Some(mine) = pair(c) else { return Vec::new() };
    doc.nodes()
        .filter(|n| n.id != label && !pending.contains(&n.id))
        .filter_map(|n| match n.board {
            Some(BoardItem::Label { connector }) if connector != id => Some((n.id, connector)),
            _ => None,
        })
        .filter(|(_, k)| matches!(doc.node(*k).and_then(|k| k.board.as_ref()), Some(BoardItem::Connector(k)) if pair(k) == Some(mine)))
        .filter_map(|(l, _)| doc.world_bounds(l))
        .collect()
}

/// Where connector `connector`'s label `label` sits when nothing is in its way: at the middle of
/// the route, on the page.
fn label_home(doc: &Document, label: NodeId, connector: NodeId) -> Option<Rect> {
    let pts = route_page_points(doc, connector)?;
    let total: f64 = pts.windows(2).map(|s| (s[1] - s[0]).hypot()).sum();
    let n = doc.node(label)?;
    Some(Rect::from_center_size(point_along(&pts, total / 2.0)?, (n.width, n.height)))
}

/// Connector `id`'s first and last points on the page as it is drawn now.
pub(super) fn ends_now(doc: &Document, id: NodeId) -> Option<(Point, Point)> {
    let NodeKind::Vector { network } = &doc.node(id)?.kind else { return None };
    let w = doc.world_transform(id);
    Some((w * network.vertices.first()?.point(), w * network.vertices.last()?.point()))
}

/// Connector `id`'s route as drawn, flattened to points on the page.
fn route_page_points(doc: &Document, id: NodeId) -> Option<Vec<Point>> {
    let NodeKind::Vector { network } = &doc.node(id)?.kind else { return None };
    let w = doc.world_transform(id);
    let mut pts: Vec<Point> = Vec::new();
    figcraft_geom::kurbo::flatten(network.stroke_path().iter(), 0.25, |el| {
        if let PathEl::MoveTo(p) | PathEl::LineTo(p) = el {
            pts.push(w * p);
        }
    });
    Some(pts)
}

/// The point `left` (from 0 to its length) along the line through `pts`.
fn point_along(pts: &[Point], mut left: f64) -> Option<Point> {
    for s in pts.windows(2) {
        let (a, b) = (s[0], s[1]);
        let l = (b - a).hypot();
        if l >= left && l > 0.0 {
            return Some(a.lerp(b, left / l));
        }
        left -= l;
    }
    pts.last().copied()
}

/// The path through a route's page points `pts` (see [`route`]): one curve for a curved
/// connector, straight runs otherwise.
fn route_path(pts: &[Point], routing: Routing) -> BezPath {
    let mut path = BezPath::new();
    match (routing, pts) {
        (Routing::Curved, [p0, c0, c1, p1]) => {
            path.move_to(*p0);
            path.curve_to(*c0, *c1, *p1);
        }
        _ => {
            for (i, p) in pts.iter().enumerate() {
                if i == 0 { path.move_to(*p) } else { path.line_to(*p) }
            }
        }
    }
    path
}

/// The box a path is drawn in, when it is finite.
fn finite_box(path: &BezPath) -> Option<Rect> {
    let b = path.bounding_box();
    (b.x0.is_finite() && b.y0.is_finite() && b.x1.is_finite() && b.y1.is_finite()).then_some(b)
}

/// Write the route `pts` (page points, see [`route`]) into connector `id`: its box, place and
/// path. Untouched when it already runs there, so a connector that didn't move isn't an edit.
pub(super) fn place_route(doc: &mut Document, id: NodeId, pts: &[Point], routing: Routing) {
    let Some(n) = doc.node(id) else { return };
    let pw = n.parent.map_or(Affine::IDENTITY, |p| doc.world_transform(p));
    let local = pw.inverse() * route_path(pts, routing);
    let Some(b) = finite_box(&local) else { return };
    let rel = Affine::translate((-b.x0, -b.y0)) * local;
    let network = match routing {
        Routing::Curved => VectorNetwork::from_path(&rel),
        _ => VectorNetwork::from_points(&rel.elements().iter().filter_map(PathEl::end_point).collect::<Vec<_>>(), false),
    };
    let t = Affine::translate((b.x0, b.y0));
    let same = n.transform == t
        && n.width == b.width()
        && n.height == b.height()
        && matches!(&n.kind, NodeKind::Vector { network: old } if **old == network);
    if same {
        return;
    }
    if let Some(n) = doc.node_mut(id) {
        n.kind = NodeKind::Vector { network: network.into() };
        n.transform = t;
        (n.width, n.height) = (b.width(), b.height());
    }
}

/// The page points connector `c` runs through (see [`figcraft_doc::route_points`]): from the
/// middle of the side of each attached layer facing the other end (or the side it names); an elbow
/// goes around the objects in its way (#1707, [`figcraft_doc::route_around`]).
pub fn route(doc: &Document, c: &Connector) -> Option<Vec<Point>> {
    let (from, to) = route_ends(doc, c)?;
    let obstacles = if c.routing == Routing::Elbow && c.path.is_none() { obstacles(doc, c) } else { Vec::new() };
    figcraft_doc::route_around(from, to, c.routing, c.path.as_ref(), &obstacles)
}

/// What an elbow connector keeps out of besides its ends: an object on the page that takes room
/// (a sticky, a shape, a code block, a table; not ink, stamps, text or other connectors), shown,
/// other than its ends and what holds them. Their boxes on the page.
fn obstacles(doc: &Document, c: &Connector) -> Vec<Rect> {
    let ends: Vec<NodeId> = [c.from.node(), c.to.node()].into_iter().flatten().collect();
    let Some(page) = ends.first().and_then(|e| doc.page_of(*e)) else { return Vec::new() };
    doc.nodes()
        .filter(|n| n.visible && is_obstacle(n.board.as_ref()) && !ends.iter().any(|e| *e == n.id || doc.is_ancestor(n.id, *e)))
        .filter(|n| doc.page_of(n.id) == Some(page))
        .filter_map(|n| doc.world_bounds(n.id))
        .collect()
}

/// A board object an elbow connector goes around (#1707).
fn is_obstacle(b: Option<&BoardItem>) -> bool {
    matches!(b, Some(BoardItem::Sticky { .. } | BoardItem::Shape { .. } | BoardItem::CodeBlock { .. } | BoardItem::Table))
}

/// Connector `c`'s ends as they are now.
pub(super) fn route_ends(doc: &Document, c: &Connector) -> Option<(RouteEnd, RouteEnd)> {
    let end = |e: &End| match e {
        End::Point { x, y } => Some(RouteEnd::Point(Point::new(*x, *y))),
        End::Node { node, side, at } => doc.world_bounds(*node).map(|b| match at {
            Some([x, y]) => RouteEnd::On(b, *side, Point::new(b.x0 + x * b.width(), b.y0 + y * b.height())),
            None => RouteEnd::Box(b, *side),
        }),
    };
    Some((end(&c.from)?, end(&c.to)?))
}
