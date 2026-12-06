use figcraft_doc::{BoardShape, RouteEnd, ShapeFit, Sizing, TextAutoResize};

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
    // The shapes touched, or whose text was (typed in, resized).
    let shapes: BTreeSet<NodeId> = touched
        .iter()
        .map(|&id| owner_of_text(doc, id).unwrap_or(id))
        .filter(|&id| doc.node(id).is_some_and(|n| matches!(n.board, Some(BoardItem::Shape { .. }))))
        .collect();
    for id in shapes {
        fit_shape(doc, before, id);
        let Some(n) = doc.node(id) else { continue };
        if let Some(BoardItem::Shape { shape, .. }) = n.board
            && before.node(id).is_none_or(|b| (b.width, b.height) != (n.width, n.height))
        {
            let pad = shape_padding(shape, n.width, n.height);
            if n.layout.as_ref().is_some_and(|l| l.padding != pad)
                && let Some(l) = doc.node_mut(id).and_then(|k| k.layout.as_mut())
            {
                l.padding = pad;
            }
        }
    }
}

/// The tallest a shape grows to fit its text (as tall as `board.shape` makes one).
const MAX_SHAPE_HEIGHT: f64 = 100_000.0;

/// Shape with text `id` as tall as its text needs at its width and text size, and never less than
/// the height it was last given. A rectangle and most outlines grow and shrink downwards, their top
/// staying put; round and diamond-like ones both ways, their centre staying put
/// ([`BoardShape::grows_both_ways`]), back to exactly where they were given. A resize marks the
/// height it gives as `set_height` ([`crate::cmd::props::give_size`]), which a fitted shape never
/// holds (it keeps one only below its height); a height that changed since `before` to other
/// than what fitting gives was given too, and the one fitting gave (an edit from a live session, a
/// paste) keeps the height that was given. A height given shorter than the text needs is kept
/// (`short`): the text is cut off with an ellipsis and typing doesn't grow it until it is fitted
/// again (`board.fitShape`) or given another height. Text that is not sized by its lines is
/// left alone.
fn fit_shape(doc: &mut Document, before: &Document, id: NodeId) {
    let Some(n) = doc.node(id) else { return };
    let Some(BoardItem::Shape { shape, fit: stored }) = n.board else { return };
    let (w, h) = (n.width, n.height);
    if n.layout.is_none() || !(w.is_finite() && h.is_finite()) {
        return;
    }
    let Some(need) = text_need(doc, id, shape, w) else { return };
    let kept = stored.set_height.filter(|s| s.is_finite() && *s >= 0.0);
    let marked = kept.is_some_and(|s| (s - h).abs() <= 1e-6);
    let kept = kept.unwrap_or(h);
    let resized = before.node(id).is_some_and(|b| (b.height - h).abs() > 1e-6);
    let given = marked || (resized && !stored.short && (h - kept.max(need)).abs() > 0.5);
    let set = if given { h } else { kept };
    let short = if given && resized { need > h + 0.5 } else { stored.short };
    let fit = if short { h } else { set.max(need) };
    let set_height = (fit > set + 1e-6).then_some(set);
    // The box as given, kept while the shape stays where fitting put it (else it was moved: the
    // box is where it is now), so it shrinks back to exactly there with no drift.
    let lift = |height: f64, from: f64| if shape.grows_both_ways() { (height - from) / 2.0 } else { 0.0 };
    let [a, b, c, d, e, f] = n.transform.as_coeffs();
    let at = |p: [f64; 2], l: f64| [p[0] - c * l, p[1] - d * l];
    let was = if given { 0.0 } else { stored.set_height.map_or(0.0, |s| lift(h, s)) };
    let anchor = stored.set_at.filter(|p| at(*p, was) == [e, f]).unwrap_or([e + c * was, f + d * was]);
    let to = at(anchor, lift(fit, set));
    if (fit - h).abs() > 1e-6 {
        figcraft_layout::set_size(doc, id, w, fit);
        figcraft_layout::apply_constraints(doc, id, w, h);
    }
    let now = ShapeFit { set_height, set_at: set_height.filter(|_| shape.grows_both_ways()).map(|_| anchor), short };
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
    cut_text(doc, id, short && need > fit + 0.5);
}

/// The height shape with text `id` needs for its text at width `w` (rounded up), or `None` when
/// its text is not sized by its lines.
fn text_need(doc: &Document, id: NodeId, shape: BoardShape, w: f64) -> Option<f64> {
    let [top, right, bottom, left] = shape.text_insets();
    let room = 1.0 - top - bottom;
    let text = text_of(doc, id).and_then(|t| doc.node(t))?;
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
/// filling the room), or back to growing with its lines.
fn cut_text(doc: &mut Document, id: NodeId, cut: bool) {
    let (from, to, sizing) = if cut {
        (TextAutoResize::Height, TextAutoResize::Truncate, Sizing::Fill)
    } else {
        (TextAutoResize::Truncate, TextAutoResize::Height, Sizing::Hug)
    };
    let Some(t) = text_of(doc, id).filter(|t| doc.node(*t).and_then(|n| n.kind.text()).is_some_and(|td| td.auto_resize == from)) else { return };
    if let Some(n) = doc.node_mut(t)
        && let Some(td) = n.kind.text_mut()
    {
        td.auto_resize = to;
        n.child_layout.sizing_v = sizing;
    }
}

/// Whether shape with text `id` is shorter than its text, which is cut off: the fit button shows
/// under it.
pub fn cuts_text(doc: &Document, id: NodeId) -> bool {
    let short = doc.node(id).is_some_and(|n| matches!(n.board, Some(BoardItem::Shape { fit: ShapeFit { short: true, .. }, .. })));
    short && text_of(doc, id).and_then(|t| doc.node(t)).and_then(|t| t.kind.text()).is_some_and(|t| t.auto_resize == TextAutoResize::Truncate)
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
    for (label, connector) in labels {
        if rerouted.contains(&connector) || touched.contains(&connector) || hit(doc, label) {
            place_label(doc, label, connector);
        }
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
/// nothing and stays where it is.
pub(crate) fn settle_stamps(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    if !is_board(doc) || touched.is_empty() {
        return;
    }
    let hit = |doc: &Document, id: NodeId| touched.contains(&id) || doc.ancestors(id).iter().any(|a| touched.contains(a));
    let stamps: Vec<(NodeId, Option<NodeId>)> = doc
        .nodes()
        .filter_map(|n| match &n.board {
            Some(BoardItem::Stamp { on, .. }) => Some((n.id, *on)),
            _ => None,
        })
        .collect();
    for (id, on) in stamps {
        let moved_itself = touched.contains(&id) && before.node(id).zip(doc.node(id)).is_some_and(|(b, n)| b.transform != n.transform);
        let gone = on.is_some_and(|t| !doc.contains(t) || doc.page_of(t) != doc.page_of(id));
        let now = if moved_itself {
            match (doc.page_of(id), doc.world_bounds(id)) {
                (Some(page), Some(b)) => stamp_target(doc, page, b.center(), Some(id)),
                _ => None,
            }
        } else if gone {
            None
        } else {
            if let Some(t) = on.filter(|t| hit(doc, *t)) {
                carry(doc, before, id, t);
            }
            on
        };
        if now != on
            && let Some(BoardItem::Stamp { on: slot, .. }) = doc.node_mut(id).and_then(|n| n.board.as_mut())
        {
            *slot = now;
        }
    }
}

/// The object a stamp at `p` on `page` sits on: the topmost layer of the page whose box holds `p`,
/// other than stamps, connectors and their labels, ink and `except`.
pub(crate) fn stamp_target(doc: &Document, page: NodeId, p: Point, except: Option<NodeId>) -> Option<NodeId> {
    let top = doc.node(page)?.children.clone();
    top.into_iter().rev().filter(|c| Some(*c) != except).find(|c| {
        let takes = doc.node(*c).is_some_and(|n| {
            n.visible && !matches!(n.board, Some(BoardItem::Stamp { .. } | BoardItem::Connector(_) | BoardItem::Label { .. } | BoardItem::Ink))
        });
        takes && doc.world_bounds(*c).is_some_and(|b| b.contains(p))
    })
}

/// Stamp `id` follows object `on` from where it was in `before`: its centre goes where the object's
/// move takes it (the stamp itself neither turns nor scales).
fn carry(doc: &mut Document, before: &Document, id: NodeId, on: NodeId) {
    // One inside its object (dropped into it before objects stopped taking layers in) already
    // moves with it.
    if before.node(on).is_none() || doc.is_ancestor(on, id) {
        return;
    }
    let (was, is) = (before.world_transform(on), doc.world_transform(on));
    let Some(c) = doc.world_bounds(id).map(|b| b.center()) else { return };
    let d = is * (was.inverse() * c) - c;
    if !(d.x.is_finite() && d.y.is_finite()) || d.hypot() <= 1e-9 {
        return;
    }
    let parent = doc.node(id).and_then(|n| n.parent).map_or(Affine::IDENTITY, |p| doc.world_transform(p));
    if let Some(n) = doc.node_mut(id) {
        n.transform = parent.inverse() * Affine::translate(d) * parent * n.transform;
    }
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

/// Label `label` at the middle of connector `connector`; gone with it when it is gone.
fn place_label(doc: &mut Document, label: NodeId, connector: NodeId) {
    let Some(mid) = doc.node(connector).and_then(|_| route_mid(doc, connector)) else {
        let _ = doc.remove(label);
        return;
    };
    let Some(n) = doc.node(label) else { return };
    let pw = n.parent.map_or(Affine::IDENTITY, |p| doc.world_transform(p));
    let local = pw.inverse() * mid;
    let t = Affine::translate((local.x - n.width / 2.0, local.y - n.height / 2.0));
    if n.transform != t
        && let Some(n) = doc.node_mut(label)
    {
        n.transform = t;
    }
}

/// Connector `id`'s first and last points on the page as it is drawn now.
pub(super) fn ends_now(doc: &Document, id: NodeId) -> Option<(Point, Point)> {
    let NodeKind::Vector { network } = &doc.node(id)?.kind else { return None };
    let w = doc.world_transform(id);
    Some((w * network.vertices.first()?.point(), w * network.vertices.last()?.point()))
}

/// The middle of connector `id`'s route by length, on the page.
fn route_mid(doc: &Document, id: NodeId) -> Option<Point> {
    let NodeKind::Vector { network } = &doc.node(id)?.kind else { return None };
    let w = doc.world_transform(id);
    let mut pts: Vec<Point> = Vec::new();
    figcraft_geom::kurbo::flatten(network.stroke_path().iter(), 0.25, |el| {
        if let PathEl::MoveTo(p) | PathEl::LineTo(p) = el {
            pts.push(w * p);
        }
    });
    let total: f64 = pts.windows(2).map(|s| (s[1] - s[0]).hypot()).sum();
    let mut left = total / 2.0;
    for s in pts.windows(2) {
        let (a, b) = (s[0], s[1]);
        let l = (b - a).hypot();
        if l >= left && l > 0.0 {
            return Some(a.lerp(b, left / l));
        }
        left -= l;
    }
    pts.first().copied()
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
