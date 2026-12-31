//! Prototype connections on the canvas (Prototype tab): noodles from layers to the frames they
//! act on, a "+" connection handle on selected layers that drags out a new Navigate interaction,
//! clicking or Shift-clicking noodles to edit their interactions, and dragging a flow tag to move its starting frame.

use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Galley, Id, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use figcraft_doc::proto::Flow;
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::{FigApp, RightTab};

mod overlay_ghost;

const HANDLE_R: f32 = 7.0;

/// A connection being dragged out of a layer's handle.
#[derive(Clone, Copy)]
struct Drag {
    source: NodeId,
    /// Where the connection leaves the layer, on the page: the view pans under a drag at the
    /// edge (#2015).
    from: figcraft_geom::Point,
    pos: Pos2,
}

/// Stable egui id for prototype connection dragging.
fn drag_id() -> Id {
    Id::unique("proto_canvas_drag")
}

/// A flow's starting point being dragged by its tag.
#[derive(Clone, Copy)]
struct StartDrag {
    owner: (u64, NodeId),
    start: NodeId,
    press: Pos2,
    grab_offset: egui::Vec2,
    pos: Pos2,
    dragged: bool,
}

fn start_drag_id(ctx: &egui::Context) -> Id {
    Id::unique(("proto_canvas_start_drag", ctx.viewport_id()))
}

fn start_drag(app: &FigApp, ctx: &egui::Context) -> Option<StartDrag> {
    let id = start_drag_id(ctx);
    ctx.data_mut(|data| {
        let drag = data.get_temp::<StartDrag>(id)?;
        if app.session.ds().is_ok_and(|ds| (ds.uid, ds.page) == drag.owner) {
            Some(drag)
        } else {
            data.remove::<StartDrag>(id);
            None
        }
    })
}

/// One drawn connection.
struct Noodle {
    source: NodeId,
    index: usize,
    pts: [Pos2; 4],
}

fn active(app: &FigApp) -> bool {
    app.ui.right_tab == RightTab::Prototype && app.ui.present.is_none()
}

/// Screen rect of a node's axis-aligned page bounds.
fn screen_rect(app: &FigApp, doc: &Document, id: NodeId) -> Option<Rect> {
    let b = doc.world_bounds(id)?;
    Some(Rect::from_min_max(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1)))
}

/// Curve from `a` (a layer) to `b` (a frame): leaves the side facing the destination.
fn curve_between(a: Rect, b: Rect) -> [Pos2; 4] {
    let right = b.center().x >= a.center().x;
    let (p0, p3) = if right { (a.right_center(), b.left_center()) } else { (a.left_center(), b.right_center()) };
    let s = if right { 1.0 } else { -1.0 };
    let dx = ((p3.x - p0.x).abs() * 0.5).max(40.0) * s;
    [p0, p0 + vec2(dx, 0.0), p3 - vec2(dx, 0.0), p3]
}

/// The layers on `page` with interactions, in tree order, found once per document version (the
/// tab redraws every frame; walking a large page each time would cost milliseconds).
#[derive(Clone, Default)]
struct Sources {
    doc: Option<Arc<Document>>,
    page: Option<NodeId>,
    ids: Arc<Vec<NodeId>>,
}

/// Return the cached subtree nodes with interactions for `page`, recomputing only when the
/// document pointer or page changes.
pub(crate) fn sources(ctx: &egui::Context, doc: &Arc<Document>, page: NodeId) -> Arc<Vec<NodeId>> {
    ctx.data_mut(|d| {
        let c = d.get_temp_mut_or_default::<Sources>(Id::unique("proto_canvas_sources"));
        if !(c.doc.as_ref().is_some_and(|d| Arc::ptr_eq(d, doc)) && c.page == Some(page)) {
            let ids = doc.subtree(page).into_iter().filter(|i| doc.node(*i).is_some_and(|n| !n.interactions.is_empty())).collect();
            *c = Sources { doc: Some(doc.clone()), page: Some(page), ids: Arc::new(ids) };
        }
        c.ids.clone()
    })
}

/// The prototype navigation edges (`source`, `interaction_index`, `dest`) on `page`, extracted
/// once per document version so pan, zoom, and remote-cursor repaints never re-walk every
/// interaction's action tree on every frame.
#[derive(Clone, Default)]
struct NoodleEdges {
    doc: Option<Arc<Document>>,
    page: Option<NodeId>,
    edges: Arc<Vec<(NodeId, usize, NodeId)>>,
}

pub(crate) fn noodle_edges(ctx: &egui::Context, doc: &Arc<Document>, page: NodeId) -> Arc<Vec<(NodeId, usize, NodeId)>> {
    let srcs = sources(ctx, doc, page);
    ctx.data_mut(|d| {
        let c = d.get_temp_mut_or_default::<NoodleEdges>(Id::unique("proto_canvas_noodle_edges"));
        if !(c.doc.as_ref().is_some_and(|d| Arc::ptr_eq(d, doc)) && c.page == Some(page)) {
            let mut edges = Vec::new();
            for &id in srcs.iter() {
                let Some(n) = doc.node(id) else { continue };
                for (k, it) in n.interactions.iter().enumerate() {
                    let Some(dest) = figcraft_doc::proto::walk(&it.actions).find_map(|a| a.dest()) else { continue };
                    if doc.page_of(dest) == Some(page) {
                        edges.push((id, k, dest));
                    }
                }
            }
            *c = NoodleEdges { doc: Some(doc.clone()), page: Some(page), edges: Arc::new(edges) };
        }
        c.edges.clone()
    })
}

fn noodles(app: &FigApp, ctx: &egui::Context, doc: &Arc<Document>, page: NodeId) -> Vec<Noodle> {
    let edges = noodle_edges(ctx, doc, page);
    let mut out = Vec::with_capacity(edges.len());
    for &(id, k, dest) in edges.iter() {
        let Some(from) = screen_rect(app, doc, id) else { continue };
        let Some(to) = screen_rect(app, doc, dest) else { continue };
        out.push(Noodle { source: id, index: k, pts: curve_between(from, to) });
    }
    out
}

fn bezier(p: &[Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    pos2(w[0] * p[0].x + w[1] * p[1].x + w[2] * p[2].x + w[3] * p[3].x, w[0] * p[0].y + w[1] * p[1].y + w[2] * p[2].y + w[3] * p[3].y)
}

/// Distance from `q` to a cubic (sampled).
fn bezier_distance(p: &[Pos2; 4], q: Pos2) -> f32 {
    let mut best = f32::INFINITY;
    let mut prev = p[0];
    for i in 1..=32 {
        let cur = bezier(p, i as f32 / 32.0);
        best = best.min(segment_distance(prev, cur, q));
        prev = cur;
    }
    best
}

/// Finish the ordinary canvas marquee by picking the connections it crosses. With no wires
/// inside, the layer selection made by the tool stands.
pub(super) fn marquee(app: &mut FigApp, ctx: &egui::Context, rect: Rect) {
    let Ok(ds) = app.session.ds() else { return };
    let hits = noodles(app, ctx, &ds.doc, ds.page)
        .into_iter()
        .filter(|n| {
            let mut a = n.pts[0];
            (1..=32).any(|i| {
                let b = bezier(&n.pts, i as f32 / 32.0);
                let intersects = rect.intersects(Rect::from_two_pos(a, b))
                    && (rect.contains(a) || rect.contains(b) || rect.intersects_ray(a, (b - a).normalized()));
                a = b;
                intersects
            })
        })
        .map(|n| (n.source, n.index))
        .collect::<Vec<_>>();
    if !hits.is_empty() {
        crate::proto_panel::pick(app, ctx, hits);
    }
}

fn segment_distance(a: Pos2, b: Pos2, q: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 { ((q - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t).distance(q)
}

/// Handle centres of the selected layers (right edge, vertically centred).
pub(crate) fn handles(app: &FigApp, doc: &Document, sel: &[NodeId]) -> Vec<(NodeId, Pos2)> {
    sel.iter()
        .take(32)
        .filter(|i| doc.node(**i).is_some_and(|n| !n.is_page()))
        .filter_map(|i| screen_rect(app, doc, *i).map(|r| (*i, r.right_center() + vec2(HANDLE_R + 4.0, 0.0))))
        .collect()
}

/// The top-level frame under a screen point (top-most first), else the innermost section there
/// (a connection to a section opens the frame of it shown last).
fn frame_at(app: &FigApp, doc: &Document, page: NodeId, p: Pos2) -> Option<NodeId> {
    let pt = app.to_page(p);
    let under = |i: &NodeId| doc.world_bounds(*i).is_some_and(|b| b.contains(pt));
    doc.top_frames(page).into_iter().rev().find(under).or_else(|| doc.sections_in(page).into_iter().rev().find(under))
}

pub(crate) fn flows_of(doc: &Document, page: NodeId) -> &[Flow] {
    match doc.node(page).map(|n| &n.kind) {
        Some(NodeKind::Page { flows, .. }) => flows,
        _ => &[],
    }
}

/// Top-level frames whose labels are visible on the current canvas.
pub(crate) fn visible_flow_frames<'a>(app: &FigApp, doc: &'a Document, page: NodeId) -> impl Iterator<Item = NodeId> + use<'a> {
    let focus = app.session.ds().ok().and_then(|ds| ds.focused());
    super::rulers::boards(doc, page)
        .into_iter()
        .filter(move |id| focus.is_none_or(|f| f == *id) && doc.node(*id).is_some_and(|n| n.kind.is_frame_like()))
}

pub(crate) fn move_start(app: &mut FigApp, start: NodeId, to: NodeId) {
    if app.run("proto.flow.move", json!({"start": start, "to": to})).is_some() {
        app.session.set_selection(vec![to]);
    }
}

/// Each flow's tag: the flow's name after a play mark, above its starting frame's name label.
fn start_tags(app: &FigApp, painter: &egui::Painter, doc: &Document, page: NodeId) -> Vec<(NodeId, Arc<Galley>, Rect)> {
    let flows = flows_of(doc, page);
    if flows.is_empty() {
        return Vec::new();
    }
    // Only frames that show a name label on the canvas get a tag (the same rule as the labels).
    let shown: std::collections::HashSet<_> = visible_flow_frames(app, doc, page).collect();
    let ink = crate::theme::ink_on(crate::theme::canvas_accent(painter.ctx()));
    flows
        .iter()
        .filter(|f| shown.contains(&f.start))
        .filter_map(|f| {
            let r = screen_rect(app, doc, f.start)?;
            let galley = crate::bidi::name_galley(painter, &f.name, crate::theme::semibold(11.0), ink, 240.0);
            let tag = Align2::LEFT_BOTTOM.anchor_size(pos2(r.min.x, r.min.y - 20.0), galley.size() + vec2(28.0, 6.0));
            Some((f.start, galley, tag))
        })
        .collect()
}

fn paint_tag(painter: &egui::Painter, galley: Arc<Galley>, r: Rect) {
    let fill = crate::theme::canvas_accent(painter.ctx());
    let ink = crate::theme::ink_on(fill);
    painter.rect_filled(r, CornerRadius::same(4), fill);
    crate::icons::paint(painter, Rect::from_min_size(r.min + vec2(5.0, (r.height() - 12.0) / 2.0), vec2(12.0, 12.0)), crate::icons::Icon::Play, ink);
    painter.galley(r.min + vec2(21.0, 3.0), galley, ink);
}

/// Screen readers find each shown flow tag by its flow's name, said with the frame it starts on
/// (the Prototype panel's flow rows move it by keyboard).
fn tag_nodes(app: &FigApp, ui: &egui::Ui) {
    use egui::accesskit;
    let Ok(ds) = app.session.ds() else { return };
    for (start, galley, r) in start_tags(app, ui.painter(), &ds.doc, ds.page) {
        let frame = ds.doc.node(start).map_or("", |n| n.name.as_str());
        let id = ui.unique_id().with(("flow_tag", start));
        ui.ctx().register_accesskit_parent(id, ui.unique_id());
        ui.ctx().accesskit_node_builder(id, |n| {
            n.set_role(accesskit::Role::Label);
            n.set_label(galley.text());
            n.set_description(crate::i18n::trf("Flow starting point on {frame}", &[("frame", &frame)]));
            n.set_bounds(accesskit::Rect { x0: r.min.x.into(), y0: r.min.y.into(), x1: r.max.x.into(), y1: r.max.y.into() });
        });
    }
}

/// Where a dragged flow start would land:a top-level frame other than its own where no flow
/// starts yet.
fn start_target(app: &FigApp, ctx: &egui::Context, doc: &Document, page: NodeId, start: NodeId, p: Pos2) -> Option<NodeId> {
    if !crate::shapes_panel::on_board(app, ctx, p) {
        return None;
    }
    let pt = app.to_page(p);
    let hit = app.session.hit_pick_opts(doc, page, pt, 0.0, figcraft_doc::geometry::HitOpts { locked: true, deep: false })?;
    let frame = doc.top_level_frame(hit)?;
    (visible_flow_frames(app, doc, page).any(|f| f == frame)
        && frame != start
        && doc.world_bounds(frame)?.contains(pt)
        && !flows_of(doc, page).iter().any(|f| f.start == frame))
    .then_some(frame)
}

/// Where a dragged connection would land.
#[derive(Clone, Copy)]
enum Target {
    /// A top-level frame or section: a Navigate to it.
    Navigate(NodeId),
    /// A sibling variant of the source's own variant: a Change to it.
    ChangeTo(NodeId),
}

impl Target {
    fn node(self) -> NodeId {
        match self {
            Target::Navigate(n) | Target::ChangeTo(n) => n,
        }
    }
}

/// The variant (a child of a component set) the layer is, or sits inside.
fn variant_of(doc: &Document, source: NodeId) -> Option<NodeId> {
    let is_set = |i: NodeId| doc.node(i).is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::ComponentSet { .. }));
    std::iter::once(source).chain(doc.ancestors(source)).find(|v| doc.node(*v).and_then(|n| n.parent).is_some_and(is_set))
}

/// What a connection dragged from `source` and released at screen point `p` targets: a sibling
/// variant of the source's own variant (Change to), else a frame other than the source's own
/// (Navigate to). `None` over the source's own variant, over the rest of its set (its background),
/// and where no frame or section is under the pointer.
fn target_at(app: &FigApp, doc: &Document, page: NodeId, source: NodeId, p: Pos2) -> Option<Target> {
    if let Some(v) = variant_of(doc, source)
        && let Some(set) = doc.node(v).and_then(|n| n.parent)
        && doc.node(set).is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::ComponentSet { .. }))
    {
        let pt = app.to_page(p);
        let siblings = doc.node(set).map(|n| n.children.clone()).unwrap_or_default();
        if let Some(w) = siblings.into_iter().rev().find(|w| doc.world_bounds(*w).is_some_and(|b| b.contains(pt))) {
            return (w != v).then_some(Target::ChangeTo(w));
        }
        // The set's own background: nothing, as in Figma, whatever holds the set. (A set in a
        // group has no top-level frame, so the fallback below would offer a section around it.)
        if doc.world_bounds(set).is_some_and(|b| b.contains(pt)) {
            return None;
        }
    }
    frame_at(app, doc, page, p).filter(|f| doc.top_level_frame(source) != Some(*f)).map(Target::Navigate)
}

fn arrow(painter: &egui::Painter, pts: &[Pos2; 4], col: Color32) {
    let tip = pts[3];
    let dir = (pts[3] - bezier(pts, 0.9)).normalized();
    let dir = if dir.is_finite() && dir.length() > 0.5 { dir } else { vec2(1.0, 0.0) };
    let n = vec2(-dir.y, dir.x);
    painter.add(Shape::convex_polygon(vec![tip, tip - dir * 8.0 + n * 4.5, tip - dir * 8.0 - n * 4.5], col, Stroke::NONE));
}

pub(crate) fn plus_handle(painter: &egui::Painter, c: Pos2, hot: bool) {
    let fill = crate::theme::canvas_accent(painter.ctx());
    // The "+" in ink that reads on the fill: white, or black on a white or near-white accent.
    let ink = crate::theme::text_ink(Color32::WHITE, fill);
    let width = crate::icons::ICON_STROKE;
    painter.circle_filled(c, HANDLE_R + if hot { 1.0 } else { 0.0 }, fill);
    painter.circle_stroke(c, HANDLE_R + if hot { 1.0 } else { 0.0 }, Stroke::new(width, Color32::WHITE));
    painter.line_segment([c - vec2(3.5, 0.0), c + vec2(3.5, 0.0)], Stroke::new(width, ink));
    painter.line_segment([c - vec2(0.0, 3.5), c + vec2(0.0, 3.5)], Stroke::new(width, ink));
}

/// Draw connections, handles and a connection being dragged.
pub fn draw(app: &FigApp, painter: &egui::Painter) {
    if !active(app) {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let (doc, page, sel) = (&ds.doc, ds.page, &ds.selection);
    let ctx = painter.ctx();
    let open = crate::proto_panel::editor(ctx);
    let picked = crate::proto_panel::picked(ctx, ctx.viewport_id(), ds);
    let hover = ctx.input(|i| i.pointer.hover_pos());
    let dragging: Option<Drag> = ctx.data(|d| d.get_temp(drag_id()));
    let moving = start_drag(app, ctx);
    overlay_ghost::draw(app, painter, doc, page);
    for nd in noodles(app, ctx, doc, page) {
        let selected = sel.contains(&nd.source);
        let is_open = open == Some((nd.source, nd.index)) || picked.contains(&(nd.source, nd.index));
        let near = dragging.is_none() && hover.is_some_and(|q| bezier_distance(&nd.pts, q) < 5.0);
        let col = if selected || is_open || near {
            crate::theme::canvas_accent(painter.ctx())
        } else {
            crate::theme::canvas_accent(painter.ctx()).gamma_multiply(0.55)
        };
        let w = if is_open || near {
            2.5
        } else if selected {
            2.0
        } else {
            1.5
        };
        // Destination outline for the selected layer's connections.
        if (selected || is_open)
            && let Some(dest) = doc
                .node(nd.source)
                .and_then(|n| n.interactions.get(nd.index))
                .and_then(|it| figcraft_doc::proto::walk(&it.actions).find_map(|a| a.dest()))
            && let Some(r) = screen_rect(app, doc, dest)
        {
            painter.rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(1.0, crate::theme::canvas_accent(painter.ctx()).gamma_multiply(0.7)),
                StrokeKind::Outside,
            );
        }
        painter.add(egui::epaint::CubicBezierShape::from_points_stroke(nd.pts, false, Color32::TRANSPARENT, Stroke::new(w, col)));
        painter.circle_filled(nd.pts[0], 3.5, col);
        painter.circle_stroke(nd.pts[0], 3.5, Stroke::new(1.0, Color32::WHITE));
        arrow(painter, &nd.pts, col);
    }
    for (start, galley, r) in start_tags(app, painter, doc, page) {
        match moving.filter(|m| m.dragged && m.start == start) {
            Some(m) => {
                if let Some(t) = start_target(app, ctx, doc, page, start, m.pos)
                    && let Some(fr) = screen_rect(app, doc, t)
                {
                    painter.rect_stroke(fr, CornerRadius::ZERO, Stroke::new(2.0, crate::theme::canvas_accent(ctx)), StrokeKind::Outside);
                }
                paint_tag(painter, galley, Rect::from_min_size(m.pos - m.grab_offset, r.size()));
            }
            None => paint_tag(painter, galley, r),
        }
    }
    match dragging {
        Some(d) => {
            let from = app.to_screen(d.from.x, d.from.y);
            if let Some(t) = target_at(app, doc, page, d.source, d.pos)
                && let Some(r) = screen_rect(app, doc, t.node())
            {
                painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(2.0, crate::theme::canvas_accent(painter.ctx())), StrokeKind::Outside);
            }
            let dx = ((d.pos.x - from.x).abs() * 0.5).max(30.0) * if d.pos.x >= from.x { 1.0 } else { -1.0 };
            let pts = [from, from + vec2(dx, 0.0), d.pos - vec2(dx, 0.0), d.pos];
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                pts,
                false,
                Color32::TRANSPARENT,
                Stroke::new(2.0, crate::theme::canvas_accent(painter.ctx())),
            ));
            arrow(painter, &pts, crate::theme::canvas_accent(painter.ctx()));
            plus_handle(painter, from, true);
        }
        None => {
            if ds.text_edit.is_none() {
                for (_, c) in handles(app, doc, sel) {
                    plus_handle(painter, c, hover.is_some_and(|q| q.distance(c) <= HANDLE_R + 3.0));
                }
            }
        }
    }
}

/// Follow only events after the tag press, up to the first release or cancellation.
fn update_start_drag(app: &mut FigApp, ctx: &egui::Context, doc: &Document, page: NodeId, mut drag: StartDrag, from_event: usize) {
    use egui::{Event, PointerButton};
    let mut release = None;
    let held = ctx.input(|i| {
        for event in &i.events[from_event..] {
            match *event {
                // Escape, losing the window (its release lands elsewhere) or a fresh press cancels.
                Event::Key { key: egui::Key::Escape, pressed: true, .. }
                | Event::WindowFocused(false)
                | Event::PointerButton { button: PointerButton::Primary, pressed: true, .. } => return false,
                Event::PointerMoved(p) => drag.pos = p,
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } => {
                    release = Some(pos);
                    drag.pos = pos;
                }
                _ => continue,
            }
            drag.dragged |= drag.pos.distance(drag.press) >= 4.0;
            if release.is_some() {
                return false;
            }
        }
        i.pointer.primary_down()
    });
    let id = start_drag_id(ctx);
    ctx.request_repaint();
    if held {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        if drag.dragged {
            super::autopan::pan(app, ctx, drag.pos);
        }
        ctx.data_mut(|d| d.insert_temp(id, drag));
    } else {
        ctx.data_mut(|d| d.remove::<StartDrag>(id));
        if let Some(pos) = release {
            if drag.dragged {
                if let Some(to) = start_target(app, ctx, doc, page, drag.start, pos) {
                    move_start(app, drag.start, to);
                }
            } else if crate::shapes_panel::on_board(app, ctx, pos) {
                app.session.set_selection(vec![drag.start]);
            }
        }
    }
}

/// Canvas input while the Prototype tab is open. Returns true when it consumed the gesture
/// (dragging from a connection handle, or clicking a noodle).
pub fn input(app: &mut FigApp, ui: &egui::Ui, resp: &egui::Response) -> bool {
    let ctx = ui.ctx().clone();
    let drag: Option<Drag> = ctx.data(|d| d.get_temp(drag_id()));
    let moving = start_drag(app, &ctx);
    if !active(app) {
        if drag.is_some() {
            ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
        }
        if moving.is_some() {
            let id = start_drag_id(&ctx);
            ctx.data_mut(|d| d.remove::<StartDrag>(id));
        }
        overlay_ghost::end(app, &ctx);
        return false;
    }
    if crate::a11y::active(&ctx) {
        tag_nodes(app, ui);
    }
    // A colour picker's eyedropper or a scrubby zoom chord/drag takes the press ahead of starting
    // a new prototype connection or flow-start drag.
    if drag.is_none() && moving.is_none() && (app.session.tool.pick_only || app.canvas.scrubby_zoom_armed || app.canvas.scrubby_zoom.is_some()) {
        return false;
    }
    let (pos, press, down, released) = ctx.input(|i| {
        let press = i.events.iter().enumerate().find_map(|(index, event)| match event {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some((index, *pos)),
            _ => None,
        });
        (i.pointer.hover_pos(), press, i.pointer.primary_down(), i.pointer.button_released(egui::PointerButton::Primary))
    });
    let hit_pos = press.map(|(_, p)| p).or(pos);
    let hovered = press.map_or_else(|| resp.hovered(), |(_, p)| crate::shapes_panel::on_board(app, &ctx, p));
    if drag.is_none() && moving.is_none() && overlay_ghost::input(app, &ctx, hit_pos, hit_pos.is_some_and(|p| app.canvas.rect.contains(p)) && hovered)
    {
        return true;
    }
    let Ok(ds) = app.session.ds() else { return false };
    let (doc, page, sel) = (ds.doc.clone(), ds.page, ds.selection.clone());
    if let Some(m) = moving {
        update_start_drag(app, &ctx, &doc, page, m, 0);
        // A fresh press ended the drag (its release was lost); the press is a gesture of its own.
        return press.is_none() || input(app, ui, resp);
    }
    if let Some(mut d) = drag {
        if let Some(p) = pos.or_else(|| ctx.input(|i| i.pointer.latest_pos())) {
            d.pos = p;
        }
        ctx.request_repaint();
        // Held near the edge of the canvas, or past it, the view pans toward it (#2015); the
        // connection's end stays under the pointer, and its start stays on its layer.
        if down && !released {
            super::autopan::pan(app, &ctx, d.pos);
        }
        if released || !down {
            ctx.data_mut(|m| m.remove::<Drag>(drag_id()));
            let params = target_at(app, &doc, page, d.source, d.pos).map(|t| match t {
                Target::Navigate(dest) => json!({"ids": [d.source], "dest": dest}),
                Target::ChangeTo(dest) => json!({"ids": [d.source], "action": {"type": "changeTo", "dest": dest}}),
            });
            if let Some(params) = params
                && let Some(r) = app.run("proto.interaction.add", params)
            {
                let k = r.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                crate::proto_panel::open_editor(&ctx, Some((d.source, k)));
            }
        } else {
            ctx.data_mut(|m| m.insert_temp(drag_id(), d));
        }
        return true;
    }
    let Some(pos) = hit_pos.filter(|p| app.canvas.rect.contains(*p)) else { return false };
    if !hovered || ds.text_edit.is_some() {
        return false;
    }
    let over_handle = handles(app, &doc, &sel).into_iter().find(|(_, c)| c.distance(pos) <= HANDLE_R + 3.0);
    let over_tag = start_tags(app, ui.painter(), &doc, page).into_iter().rev().find(|(_, _, r)| r.contains(pos));
    if over_handle.is_some() {
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
    } else if over_tag.is_some() {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
    let Some((press_index, _)) = press else { return false };
    if let Some((source, from)) = over_handle {
        ctx.data_mut(|m| m.insert_temp(drag_id(), Drag { source, from: app.to_page(from), pos }));
        return true;
    }
    if let Some((start, _, tag)) = over_tag {
        let drag = StartDrag { owner: (ds.uid, page), start, press: pos, grab_offset: pos - tag.min, pos, dragged: false };
        update_start_drag(app, &ctx, &doc, page, drag, press_index + 1);
        return true;
    }
    let drawn = noodles(app, &ctx, &doc, page);
    let hit = drawn
        .iter()
        .filter(|n| bezier_distance(&n.pts, pos) < 5.0)
        .min_by(|a, b| bezier_distance(&a.pts, pos).total_cmp(&bezier_distance(&b.pts, pos)));
    if let Some(n) = hit {
        let c = (n.source, n.index);
        // Shift adds the connection to those selected, or takes it out.
        let mut picked = Vec::new();
        if ctx.input(|i| i.modifiers.shift) {
            picked = crate::proto_panel::picked(&ctx, ctx.viewport_id(), ds);
            picked.retain(|c| drawn.iter().any(|wire| (wire.source, wire.index) == *c));
        }
        match picked.iter().position(|p| *p == c) {
            Some(i) => {
                picked.remove(i);
            }
            None => picked.push(c),
        }
        crate::proto_panel::pick(app, &ctx, picked);
        return true;
    }
    crate::proto_panel::open_editor(&ctx, None);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press on a connection handle takes the keyboard from the Pages list, as a press anywhere
    /// else on the canvas does, so a later Delete can't take the page (#859).
    #[test]
    fn a_press_on_a_connection_handle_ends_the_pages_list_focus() {
        let mut s = figcraft_engine::Session::new();
        let a = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 150})).unwrap();
        let a = crate::present_tests::id(&a);
        s.execute("select.set", &json!({"ids": [a]})).unwrap();
        let mut u = crate::present_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        u.run("view.zoomSelection", json!({}));
        u.frames(2, Vec::new);
        u.app.ui.pages_focus = u.app.session.ds().ok().map(|d| d.uid);
        let doc = u.app.session.doc().unwrap().clone();
        let (_, at) = *handles(&u.app, &doc, &[a]).first().unwrap();
        u.button(at, true);
        assert!(u.app.ui.pages_focus.is_none());
        u.button(at, false);
    }

    /// A connection dragged out of a layer and held at the canvas's edge pans the view toward it
    /// (520 px/s 2 px inside), so a frame off screen scrolls under the pointer and the link can
    /// reach it (#2015). The connection keeps leaving its layer.
    #[test]
    fn a_connection_dragged_to_the_edge_pans_until_a_frame_off_screen_is_under_it() {
        use egui::Event;
        let mut s = figcraft_engine::Session::new();
        let a = s.execute("frame.create", &json!({"x": -300, "y": -100, "width": 200, "height": 150})).unwrap();
        let a = crate::present_tests::id(&a);
        // Beyond the right edge of a 1440 x 900 screen at 100%.
        let b = s.execute("frame.create", &json!({"x": 1500, "y": -200, "width": 400, "height": 400})).unwrap();
        let b = crate::present_tests::id(&b);
        s.execute("select.set", &json!({"ids": [a]})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        {
            let v = &mut u.app.session.ds_mut().unwrap().view;
            v.zoom = 1.0;
            v.cx = 0.0;
            v.cy = 0.0;
        }
        u.frame(vec![]);
        u.frame(vec![]);
        let rect = u.app.canvas.rect;
        let doc = u.app.session.doc().unwrap().clone();
        let (_, at) = *handles(&u.app, &doc, &[a]).first().unwrap();
        let start = u.app.to_page(at);
        u.button(at, true);
        let out = pos2(rect.max.x - 40.0, at.y);
        u.frame(vec![Event::PointerMoved(out)]);
        u.frame(vec![]);
        assert_eq!(u.app.session.ds().unwrap().view.cx, 0.0, "40 px in: no pan");
        let edge = pos2(rect.max.x - 2.0, at.y);
        u.frame(vec![Event::PointerMoved(edge)]);
        let mut frames = 1;
        let under_pointer = |u: &crate::layers_drag_tests::Ui| {
            let doc = u.app.session.doc().unwrap().clone();
            frame_at(&u.app, &doc, u.app.session.ds().unwrap().page, edge)
        };
        assert_eq!(under_pointer(&u), None, "nothing there yet");
        while under_pointer(&u) != Some(b) && frames < 600 {
            u.frame(vec![]);
            frames += 1;
        }
        let cx = u.app.session.ds().unwrap().view.cx;
        assert!((cx - 520.0 * f64::from(frames) / 60.0).abs() < 1.0, "{frames} frames panned {cx}");
        // It still leaves the layer where it started, now pushed off to the left on screen.
        let drag: Drag = u.ctx.data(|d| d.get_temp(drag_id())).expect("the drag goes on");
        assert_eq!(drag.from, start);
        assert!(u.app.to_screen(start.x, start.y).x < at.x - 600.0);
        u.button(edge, false);
        let doc = u.app.session.doc().unwrap().clone();
        let links = doc.node(a).map(|n| n.interactions.clone()).unwrap_or_default();
        assert_eq!(links.len(), 1, "the link was made");
        assert!(
            matches!(links[0].actions.as_slice(), [figcraft_doc::proto::Action::Navigate { dest, .. }] if *dest == b),
            "to the frame that scrolled in"
        );
    }

    fn release_at(pos: Pos2) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }
    }

    /// A flow's tag dragged from its frame onto another moves the start there, keeping the flow's
    /// name and description; one undo puts it back. Dropped on another flow's start, it stays.
    #[test]
    fn a_flow_start_dragged_by_its_tag_moves_to_the_frame_under_it() {
        use egui::Event;
        let mut s = figcraft_engine::Session::new();
        let mut frame = |x: i32| crate::present_tests::id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 200, "height": 150})).unwrap());
        // The frame behind B is farther right (later in reading order). The one above B is hidden.
        let (a, _behind, b, hidden, c) = (frame(0), frame(350), frame(300), frame(320), frame(600));
        s.execute("node.set", &json!({"id": hidden, "props": {"visible": false}})).unwrap();
        s.execute("proto.flow.add", &json!({"start": c})).unwrap();
        s.execute("proto.flow.add", &json!({"start": a, "name": "Checkout"})).unwrap();
        s.execute("proto.flow.rename", &json!({"start": a, "description": "Pay"})).unwrap();
        s.execute("select.none", &json!({})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        u.app.run("view.zoomFit", json!({}));
        u.frame(vec![]);
        u.frame(vec![]);
        let flows = |u: &crate::layers_drag_tests::Ui| {
            let doc = u.app.session.doc().unwrap().clone();
            let page = u.app.session.ds().unwrap().page;
            flows_of(&doc, page).iter().map(|f| (f.start, f.name.clone(), f.description.clone())).collect::<Vec<_>>()
        };
        let drag = |u: &mut crate::layers_drag_tests::Ui, start: NodeId, onto: NodeId| {
            let doc = u.app.session.doc().unwrap().clone();
            let page = u.app.session.ds().unwrap().page;
            let tag = start_tags(&u.app, &u.ctx.layer_painter(egui::LayerId::background()), &doc, page);
            let (_, _, r) = tag.into_iter().find(|t| t.0 == start).unwrap();
            let to = screen_rect(&u.app, &doc, onto).unwrap().center();
            u.button(r.center(), true);
            u.frame(vec![Event::PointerMoved(to)]);
            u.frame(vec![release_at(to), Event::PointerGone]);
        };
        let history = u.app.session.undo_depth();
        drag(&mut u, a, b);
        assert_eq!(u.app.session.undo_depth(), (history.0 + 1, 0));
        let moved = flows(&u);
        assert_eq!(moved[0].0, c);
        assert_eq!(moved[1], (b, "Checkout".to_string(), "Pay".to_string()));
        assert_eq!(moved.len(), 2, "still one entry for the flow");
        // The toolbar's Preview command has no explicit start and prefers the selection.
        u.app.run("proto.preview", json!({})).unwrap();
        u.frame(vec![]);
        assert_eq!(u.app.inspect()["preview"]["current"], json!(b));
        u.app.run("proto.closePreview", json!({})).unwrap();
        u.frame(vec![]);
        drag(&mut u, b, c);
        assert_eq!(flows(&u), moved, "another flow's start takes no second flow");
        u.app.run("edit.undo", json!({}));
        assert_eq!(flows(&u)[1].0, a);
    }

    #[test]
    fn flow_tag_uses_the_press_position_and_escape_cancels_the_drag() {
        use egui::Event;
        // Supply a complete backend batch after the test runtime's one-press input filter.
        #[derive(Default)]
        struct Batch(Vec<Event>);
        impl egui::Plugin for Batch {
            fn debug_name(&self) -> &'static str {
                "flow drag input"
            }
            fn input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
                raw.events.append(&mut self.0);
            }
        }
        let (mut u, a, b, page, tag, to) = flow_drag_scene();
        let batch = u.ctx.plugin_or_default::<Batch>();
        let history = u.app.session.undo_depth();
        let outside = tag - vec2(0.0, 30.0);
        let press = |pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };

        batch.lock().0 = vec![press(outside), Event::PointerMoved(tag)];
        u.frame(vec![]);
        assert!(start_drag(&u.app, &u.ctx).is_none());
        u.frame(vec![release_at(to)]);
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a);
        assert_eq!(u.app.session.undo_depth(), history);

        batch.lock().0 = vec![press(tag), Event::PointerMoved(to)];
        u.frame(vec![]);
        let drag = start_drag(&u.app, &u.ctx).map(|d| (d.dragged, d.press, d.pos));
        assert_eq!(drag, Some((true, tag, to)));
        u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        assert!(start_drag(&u.app, &u.ctx).is_none());
        u.frame(vec![release_at(to)]);
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a);
        assert_eq!(u.app.session.undo_depth(), history);

        batch.lock().0 = vec![press(tag), Event::PointerMoved(to), release_at(to), Event::PointerGone];
        u.frame(vec![]);
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, b);
        assert_eq!(u.app.session.undo_depth(), (history.0 + 1, 0));
    }

    fn flow_drag_scene() -> (crate::layers_drag_tests::Ui, NodeId, NodeId, NodeId, Pos2, Pos2) {
        let mut s = figcraft_engine::Session::new();
        let mut frame = |x| crate::present_tests::id(&s.execute("frame.create", &json!({"x": x, "width": 100, "height": 100})).unwrap());
        let (a, b) = (frame(0), frame(200));
        s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        u.app.run("view.zoomFit", json!({}));
        u.frame(vec![]);
        u.frame(vec![]);
        let page = u.app.session.page().unwrap();
        let doc = u.app.session.doc().unwrap();
        let tag = start_tags(&u.app, &u.ctx.layer_painter(egui::LayerId::background()), doc, page)[0].2.center();
        let to = screen_rect(&u.app, doc, b).unwrap().center();
        (u, a, b, page, tag, to)
    }

    /// A drag whose release was lost (to another window) never drops on a later click.
    #[test]
    fn losing_focus_or_a_fresh_press_cancels_a_held_flow_tag() {
        for lose_focus in [true, false] {
            let (mut u, a, _, page, tag, to) = flow_drag_scene();
            let history = u.app.session.undo_depth();
            u.button(tag, true);
            u.frame(vec![egui::Event::PointerMoved(to)]);
            if lose_focus {
                u.frame(vec![egui::Event::WindowFocused(false)]);
                assert!(start_drag(&u.app, &u.ctx).is_none());
                u.frame(vec![egui::Event::WindowFocused(true)]);
            }
            u.button(to, true);
            u.button(to, false);
            assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a, "lose focus: {lose_focus}");
            assert_eq!(u.app.session.undo_depth(), history);
        }
    }

    #[test]
    fn a_flow_tag_is_named_for_screen_readers_with_its_starting_frame() {
        let (mut u, a, ..) = flow_drag_scene();
        u.app.run("proto.flow.rename", json!({"start": a, "name": "Checkout"}));
        u.app.run("node.set", json!({"id": a, "props": {"name": "Cart"}}));
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        let tag = nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Checkout")).expect("the flow's tag is in the tree");
        assert!(tag.description().is_some_and(|d| d.contains("Cart")), "it names the frame the flow starts on");
    }

    #[test]
    fn repainting_another_viewport_preserves_a_held_flow_tag() {
        let (mut u, a, b, page, tag, to) = flow_drag_scene();
        let history = u.app.session.undo_depth();
        u.button(tag, true);
        let copy = figcraft_engine::DocState::new(u.app.session.doc().unwrap().clone(), None);
        u.app.session.docs.push(copy);
        u.app.session.active = 1;
        let viewport_id = egui::ViewportId::from_hash_of("other editor");
        let mut raw = egui::RawInput { viewport_id, ..Default::default() };
        raw.viewports.entry(viewport_id).or_default();
        u.frame_raw(raw);
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a);
        u.app.session.active = 0;
        u.button(to, false);
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, b);
        assert_eq!(u.app.session.undo_depth(), (history.0 + 1, 0));
    }

    #[test]
    fn switching_tabs_or_pages_cancels_a_held_flow_tag() {
        let mut s = figcraft_engine::Session::new();
        let page = s.page().unwrap();
        s.execute("page.add", &json!({})).unwrap();
        s.execute("page.select", &json!({"id": page})).unwrap();
        let mut frame = |x| crate::present_tests::id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 100, "height": 100})).unwrap());
        let (a, b) = (frame(0), frame(200));
        s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        let copy = figcraft_engine::DocState::new(s.doc().unwrap().clone(), None);
        s.docs.push(copy);
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        let history = u.app.session.undo_depth();
        for switch_tab in [false, true] {
            u.app.run("view.zoomFit", json!({}));
            u.frame(vec![]);
            u.frame(vec![]);
            let doc = u.app.session.doc().unwrap();
            let tag = start_tags(&u.app, &u.ctx.layer_painter(egui::LayerId::background()), doc, page)[0].2.center();
            u.button(tag, true);
            assert!(start_drag(&u.app, &u.ctx).is_some());
            if switch_tab {
                u.app.run("doc.nextTab", json!({})).unwrap();
                assert_eq!(u.app.session.active, 1);
            } else {
                u.app.run("page.select", json!({"index": 1})).unwrap();
                u.frame(vec![]);
                u.app.run("page.select", json!({"id": page})).unwrap();
            }
            u.app.run("view.zoomFit", json!({}));
            u.frame(vec![]);
            let doc = u.app.session.doc().unwrap();
            let to = screen_rect(&u.app, doc, b).unwrap().center();
            assert_eq!(start_target(&u.app, &u.ctx, doc, page, a, to), Some(b));
            u.frame(vec![egui::Event::PointerMoved(to)]);
            u.button(to, false);
            for ds in &u.app.session.docs {
                assert_eq!(flows_of(&ds.doc, page)[0].start, a);
            }
            assert_eq!(u.app.session.undo_depth(), if switch_tab { (0, 0) } else { history });
        }
        u.app.run("doc.nextTab", json!({})).unwrap();
        assert_eq!(u.app.session.undo_depth(), history);
    }

    #[test]
    fn clicking_a_flow_tag_over_another_frame_only_selects_its_start() {
        let mut s = figcraft_engine::Session::new();
        let mut frame = |y| crate::present_tests::id(&s.execute("frame.create", &json!({"x": 0, "y": y, "width": 200, "height": 150})).unwrap());
        let (a, b) = (frame(0), frame(-150));
        s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        s.execute("select.set", &json!({"ids": [b]})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        u.app.run("view.zoomFit", json!({}));
        u.frame(vec![]);
        u.frame(vec![]);
        let doc = u.app.session.doc().unwrap().clone();
        let page = u.app.session.page().unwrap();
        let tag = start_tags(&u.app, &u.ctx.layer_painter(egui::LayerId::background()), &doc, page)[0].2.center();
        assert_eq!(start_target(&u.app, &u.ctx, &doc, page, a, tag), Some(b));
        let history = u.app.session.undo_depth();
        u.button(tag, true);
        u.button(tag, false);
        assert_eq!(u.app.session.selection(), vec![a]);
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a);
        assert_eq!(u.app.session.undo_depth(), history);
    }

    #[test]
    fn a_tag_stays_under_the_pointer_while_panning_and_cancels_over_the_sidebar() {
        let mut s = figcraft_engine::Session::new();
        let a = crate::present_tests::id(&s.execute("frame.create", &json!({"x": -200, "y": -80, "width": 100, "height": 100})).unwrap());
        let b = crate::present_tests::id(&s.execute("frame.create", &json!({"x": 200, "y": -200, "width": 1500, "height": 400})).unwrap());
        s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        let view = &mut u.app.session.ds_mut().unwrap().view;
        view.zoom = 1.0;
        view.cx = 0.0;
        view.cy = 0.0;
        u.frame(vec![]);
        u.frame(vec![]);
        let doc = u.app.session.doc().unwrap().clone();
        let page = u.app.session.page().unwrap();
        let tag = start_tags(&u.app, &u.ctx.layer_painter(egui::LayerId::background()), &doc, page)[0].2;
        let offset = vec2(5.0, 4.0);
        let edge = pos2(u.app.canvas.rect.right() - 2.0, tag.min.y + offset.y);
        let history = u.app.session.undo_depth();
        u.button(tag.min + offset, true);
        u.frame(vec![egui::Event::PointerMoved(edge)]);
        let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        assert!(u.app.session.ds().unwrap().view.cx > 0.0);
        assert!(
            shapes
                .iter()
                .any(|s| matches!(s, Shape::Rect(r) if r.rect.min.distance(edge - offset) < 0.01 && (r.rect.size() - tag.size()).length() < 0.01))
        );
        let outside = edge + vec2(12.0, 0.0);
        assert!(screen_rect(&u.app, &doc, b).unwrap().contains(outside));
        u.button(outside, false);
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a);
        assert_eq!(u.app.session.undo_depth(), history);
    }

    #[test]
    fn hidden_frames_and_collapsed_section_contents_keep_their_flows_without_canvas_tags() {
        let mut s = figcraft_engine::Session::new();
        let section = crate::present_tests::id(&s.execute("node.create", &json!({"type": "section"})).unwrap());
        let a = crate::present_tests::id(&s.execute("frame.create", &json!({"parent": section})).unwrap());
        s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        let page = u.app.session.page().unwrap();
        let tags = |u: &crate::layers_drag_tests::Ui| {
            let doc = u.app.session.doc().unwrap();
            assert_eq!(flows_of(doc, page)[0].start, a);
            start_tags(&u.app, &u.ctx.layer_painter(egui::LayerId::background()), doc, page)
        };
        assert_eq!(tags(&u).len(), 1);
        u.app.run("node.set", json!({"id": a, "props": {"visible": false}})).unwrap();
        assert!(tags(&u).is_empty());
        u.app.run("node.set", json!({"id": a, "props": {"visible": true}})).unwrap();
        u.app.run("section.toggleContents", json!({"ids": [section], "hidden": true})).unwrap();
        assert!(tags(&u).is_empty());
    }

    #[test]
    fn releasing_over_preview_or_a_hidden_outline_cancels_the_move() {
        let mut s = figcraft_engine::Session::new();
        let a = crate::present_tests::id(&s.execute("frame.create", &json!({"x": -270, "y": -80, "width": 100, "height": 100})).unwrap());
        let b = crate::present_tests::id(&s.execute("frame.create", &json!({"x": 0, "y": -500, "width": 1000, "height": 1000})).unwrap());
        s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        let page = u.app.session.page().unwrap();
        u.app.run("proto.preview", json!({"start": a, "follow": false})).unwrap();
        for pane in [true, false] {
            if !pane {
                u.app.run("proto.closePreview", json!({})).unwrap();
                u.app.run("node.set", json!({"id": b, "props": {"visible": false}})).unwrap();
            }
            let view = &mut u.app.session.ds_mut().unwrap().view;
            view.zoom = 1.0;
            view.cx = 0.0;
            view.cy = 0.0;
            view.outlines = !pane;
            view.outline_hidden = !pane;
            u.frame(vec![]);
            u.frame(vec![]);
            let doc = u.app.session.doc().unwrap();
            let tag = start_tags(&u.app, &u.ctx.layer_painter(egui::LayerId::background()), doc, page)[0].2.center();
            let target = if pane { u.ctx.memory(|m| m.area_rect(crate::present::pane_id())).unwrap().center() } else { u.app.to_screen(0.0, 0.0) };
            assert!(screen_rect(&u.app, doc, b).unwrap().contains(target) && u.app.canvas.rect.contains(target));
            assert_eq!(
                u.app.session.hit_pick_opts(doc, page, u.app.to_page(target), 0.0, figcraft_doc::geometry::HitOpts { locked: true, deep: false }),
                Some(b)
            );
            let depth = u.app.session.undo_depth();
            u.button(tag, true);
            u.frame(vec![egui::Event::PointerMoved(target)]);
            assert!(start_drag(&u.app, &u.ctx).is_some_and(|m| m.dragged));
            if pane {
                let uncovered = u.app.to_screen(5.0, 0.0);
                assert_eq!(start_target(&u.app, &u.ctx, u.app.session.doc().unwrap(), page, a, uncovered), Some(b));
                u.frame(vec![release_at(target), egui::Event::PointerMoved(uncovered)]);
            } else {
                u.button(target, false);
            }
            assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a);
            assert_eq!(u.app.session.undo_depth(), depth);
        }
    }

    #[test]
    fn keyboard_moves_a_named_flow_from_its_row() {
        use crate::component_swap_search_tests::key;
        use egui::Key;
        let mut s = figcraft_engine::Session::new();
        let mut frame = |name| crate::present_tests::id(&s.execute("frame.create", &json!({"name": name})).unwrap());
        let a = frame("A");
        frame("Other frame");
        let b = frame("Destination");
        s.execute("proto.flow.add", &json!({"start": a, "name": "Checkout"})).unwrap();
        s.execute("proto.flow.rename", &json!({"start": a, "description": "Pay"})).unwrap();
        s.set_selection(vec![a]);
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let tree = crate::component_swap_default_tests::tree(&mut u);
        assert!(tree.iter().any(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some("Move Checkout to frame")));
        let button = Id::unique(("flow_move", a));
        u.ctx.memory_mut(|m| m.request_focus(Id::unique(("flow_play", a))));
        for _ in 0..3 {
            key(&mut u, Key::Tab);
            if u.ctx.memory(|m| m.has_focus(button)) {
                break;
            }
        }
        assert!(u.ctx.memory(|m| m.has_focus(button)));
        key(&mut u, Key::Enter);
        let tree = crate::component_swap_default_tests::tree(&mut u);
        assert!(tree.iter().any(|n| n.role() == egui::accesskit::Role::MenuItem && n.label() == Some("Destination")));
        key(&mut u, Key::ArrowDown);
        key(&mut u, Key::Enter);
        let page = u.app.session.page().unwrap();
        let flows = flows_of(u.app.session.doc().unwrap(), page);
        assert_eq!(flows.len(), 1);
        assert_eq!((flows[0].start, flows[0].name.as_str(), flows[0].description.as_str()), (b, "Checkout", "Pay"));
        assert_eq!(u.app.session.selection(), [b]);
        let modifiers = egui::Modifiers::COMMAND;
        for pressed in [true, false] {
            u.frame_with(vec![egui::Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers }], modifiers);
        }
        assert_eq!(flows_of(u.app.session.doc().unwrap(), page)[0].start, a);
    }

    /// Shift-clicking two navigation wires selects both (their layers too), and a destination
    /// picked for them points both at it in one undo step; another interaction of a button, ahead
    /// of its navigation in its list, keeps its own destination. Delete then removes just those two.
    #[test]
    fn shift_clicked_connections_change_destination_together() {
        connection_workflow(false);
    }

    #[test]
    fn marquee_connections_change_destination_together() {
        connection_workflow(true);
    }

    fn click(u: &mut crate::layers_drag_tests::Ui, p: Pos2, modifiers: egui::Modifiers) {
        use egui::{Event, PointerButton};
        // A second apart: separate clicks, never a double-click.
        u.advance_clock(u.ctx.input(|i| i.time) + 1.0);
        for pressed in [true, false] {
            let press = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers };
            u.frame_with(vec![Event::PointerMoved(p), press], modifiers);
        }
    }

    fn connection_workflow(marquee: bool) {
        use egui::{Event, Modifiers};
        use figcraft_doc::proto::Action;
        let mut s = figcraft_engine::Session::new();
        let mut make = |p: Value| crate::present_tests::id(&s.execute("node.create", &p).unwrap());
        let a = make(json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 400}));
        let b1 = make(json!({"type": "rectangle", "parent": a, "x": 20, "y": 30, "width": 80, "height": 30}));
        let b2 = make(json!({"type": "rectangle", "parent": a, "x": 20, "y": 330, "width": 80, "height": 30}));
        let old = make(json!({"type": "frame", "name": "Old destination", "x": 500, "y": 0, "width": 300, "height": 400}));
        let scroller = make(json!({"type": "frame", "parent": a, "x": 150, "y": 40, "width": 100, "height": 80, "props": {"overflow": "vertical"}}));
        let hover = make(json!({"type": "rectangle", "parent": scroller, "x": 0, "y": 160, "width": 40, "height": 20}));
        let new = make(json!({"type": "frame", "name": "New destination", "x": 1000, "y": 0, "width": 300, "height": 400}));
        s.execute(
            "proto.interaction.add",
            &json!({"ids": [b2], "trigger": {"type": "onHover"}, "action": {"type": "scrollTo", "dest": hover, "offset": [0,0]}}),
        )
        .unwrap();
        for b in [b1, b2] {
            s.execute("proto.interaction.add", &json!({"ids": [b], "dest": old})).unwrap();
        }
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        u.app.run("view.zoomFit", json!({}));
        u.frame(vec![]);
        let (doc, page) = u.app.session.ds().map(|ds| (ds.doc.clone(), ds.page)).unwrap();
        let wire = |u: &crate::layers_drag_tests::Ui, c: (NodeId, usize)| {
            let nd = noodles(&u.app, &u.ctx, &doc, page).into_iter().find(|n| (n.source, n.index) == c).expect("drawn");
            bezier(&nd.pts, 0.5)
        };
        let (w1, w2) = (wire(&u, (b1, 0)), wire(&u, (b2, 1)));
        if marquee {
            let start = u.app.to_screen(380.0, 50.0);
            let end = u.app.to_screen(400.0, 340.0);
            u.drag_to(start, end);
            u.button(end, false);
        } else {
            click(&mut u, w1, Modifiers::NONE);
            click(&mut u, w2, Modifiers::SHIFT);
        }
        let sel = u.app.session.ds().unwrap().selection.clone();
        assert_eq!(crate::proto_panel::picked(&u.ctx, u.ctx.viewport_id(), u.app.session.ds().unwrap()), vec![(b1, 0), (b2, 1)]);
        assert_eq!(crate::proto_panel::editor(&u.ctx), None, "edited together, not one at a time");
        assert!(sel.contains(&b1) && sel.contains(&b2) && sel.len() == 2);

        let navs = |u: &crate::layers_drag_tests::Ui| {
            let doc = u.app.session.doc().unwrap();
            [(b1, 0), (b2, 0), (b2, 1)].map(|(n, k)| doc.node(n).unwrap().interactions[k].actions.clone())
        };
        let before = navs(&u);
        u.ctx.enable_accesskit();
        use egui::accesskit::Role;
        // The Layers list also shows both frame names. The destination is a child of its page in the picker.
        let qualified = format!("{} / Old destination", doc.node(page).unwrap().name);
        for (role, name) in [(Role::ComboBox, qualified.as_str()), (Role::TreeItem, "New destination")] {
            u.frame(vec![]);
            let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
            let control = update.nodes.iter().map(|(_, n)| n).find(|n| {
                n.role() == role && (role != Role::TreeItem || n.level() == Some(2)) && (n.value() == Some(name) || n.label() == Some(name))
            });
            let r = control.and_then(|n| n.bounds()).unwrap_or_else(|| panic!("no {role:?} for {name}"));
            click(&mut u, pos2((r.x0 + r.x1) as f32 * 0.5, (r.y0 + r.y1) as f32 * 0.5), Modifiers::NONE);
        }
        let after = navs(&u);
        let to = |d| vec![Action::Navigate { dest: d, preserve_scroll: false }];
        assert_eq!(after, [to(new), before[1].clone(), to(new)], "both reach the new frame; the hover stays");
        for button in [b1, b2] {
            let mut player = crate::present_tests::Ui::new(figcraft_engine::Session::with_document(u.app.session.doc().unwrap().clone()));
            player.run("proto.present", json!({"start": a}));
            let state = player.app.inspect();
            let hit = state["presenter"]["hotspots"].as_array().unwrap().iter().find(|h| h["id"] == json!(button)).unwrap();
            let [x0, y0, x1, y1]: [f32; 4] = serde_json::from_value(hit["rect"].clone()).unwrap();
            let at = pos2((x0 + x1) * 0.5, (y0 + y1) * 0.5);
            player.frame(vec![Event::PointerMoved(at)]);
            if button == b2 {
                assert!(player.app.ui.present.as_ref().unwrap().scroll.get(&scroller).is_some_and(|s| s.1 > 0.0));
            }
            player.button(at, true);
            player.button(at, false);
            assert_eq!(player.app.inspect()["presenter"]["current"], json!(new));
        }
        u.app.run("edit.undo", json!({}));
        assert_eq!(navs(&u), before, "one undo restores both");

        // Shift-clicking one of them again leaves the other, open in the editor.
        u.frame(vec![]);
        click(&mut u, w2, Modifiers::SHIFT);
        assert_eq!(crate::proto_panel::editor(&u.ctx), Some((b1, 0)));
        click(&mut u, w2, Modifiers::SHIFT);
        assert!(crate::proto_panel::delete_selected_interaction(&mut u.app, &u.ctx));
        let doc = u.app.session.doc().unwrap();
        assert!(doc.node(b1).unwrap().interactions.is_empty());
        assert_eq!(doc.node(b2).unwrap().interactions.iter().map(|i| i.actions.clone()).collect::<Vec<_>>(), [before[1].clone()]);
    }

    #[test]
    fn shift_click_excludes_a_replaced_wire_and_a_sidebar_interaction() {
        let mut s = figcraft_engine::Session::new();
        let mut frame = |x, y| crate::present_tests::id(&s.execute("frame.create", &json!({"x":x,"y":y,"width":100,"height":100})).unwrap());
        let a = frame(0, 0);
        let b = frame(0, 400);
        let dest = frame(400, 400);
        for (source, target) in [(a, b), (a, dest), (b, dest)] {
            s.execute("proto.interaction.add", &json!({"ids":[source],"dest":target})).unwrap();
        }
        s.execute("proto.interaction.add", &json!({"ids":[a],"action":{"type":"back"}})).unwrap();
        s.set_selection(vec![a]);
        let original = s.doc().unwrap().node(a).unwrap().interactions.clone();
        s.execute("proto.interaction.remove", &json!({"ids":[a],"index":0})).unwrap();

        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        u.app.run("view.zoomFit", json!({}));
        u.frame(vec![]);
        let ds = u.app.session.ds().unwrap();
        let drawn = noodles(&u.app, &u.ctx, &ds.doc, ds.page);
        let midpoint = |source| bezier(&drawn.iter().find(|n| n.source == source).unwrap().pts, 0.5);
        click(&mut u, midpoint(a), egui::Modifiers::NONE);
        assert_eq!(crate::proto_panel::editor(&u.ctx), Some((a, 0)));
        u.app.run("edit.undo", json!({}));

        for sidebar in [false, true] {
            if sidebar {
                u.app.session.set_selection(vec![a]);
                crate::proto_panel::open_editor(&u.ctx, Some((a, 2)));
            }
            click(&mut u, midpoint(b), egui::Modifiers::SHIFT);
            assert!(crate::proto_panel::delete_selected_interaction(&mut u.app, &u.ctx));
            let doc = u.app.session.doc().unwrap();
            assert_eq!(doc.node(a).unwrap().interactions, original);
            assert!(doc.node(b).unwrap().interactions.is_empty());
            u.app.run("edit.undo", json!({}));
        }
    }

    #[test]
    fn undo_restoring_an_interaction_invalidates_picked_indices() {
        let mut s = figcraft_engine::Session::new();
        let source = crate::present_tests::id(&s.execute("frame.create", &json!({})).unwrap());
        for _ in 0..3 {
            let dest = crate::present_tests::id(&s.execute("frame.create", &json!({})).unwrap());
            s.execute("proto.interaction.add", &json!({"ids":[source],"dest":dest})).unwrap();
        }
        s.set_selection(vec![source]);
        s.execute("proto.interaction.remove", &json!({"ids":[source],"index":0})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.ui.right_tab = RightTab::Prototype;
        crate::proto_panel::pick(&mut u.app, &u.ctx, vec![(source, 0), (source, 1)]);
        u.app.run("edit.undo", json!({}));
        assert_eq!(u.app.session.selection(), [source]);
        assert!(!crate::proto_panel::delete_selected_interaction(&mut u.app, &u.ctx));
        assert_eq!(u.app.session.doc().unwrap().node(source).unwrap().interactions.len(), 3);

        // Opening a copy of the file gives its identical layers and interactions a new owner.
        crate::proto_panel::pick(&mut u.app, &u.ctx, vec![(source, 1), (source, 2)]);
        let mut other = figcraft_engine::DocState::new(u.app.session.doc().unwrap().clone(), None);
        other.selection = vec![source];
        assert!(crate::proto_panel::picked(&u.ctx, u.ctx.viewport_id(), &other).is_empty());
    }

    #[test]
    fn curves_leave_the_facing_side() {
        let a = Rect::from_min_size(pos2(0.0, 0.0), vec2(50.0, 20.0));
        let b = Rect::from_min_size(pos2(200.0, 100.0), vec2(100.0, 200.0));
        let c = curve_between(a, b);
        assert_eq!(c[0], pos2(50.0, 10.0));
        assert_eq!(c[3], pos2(200.0, 200.0));
        let back = curve_between(b, a);
        assert_eq!(back[0], pos2(200.0, 200.0));
        assert_eq!(back[3], pos2(50.0, 10.0));
        assert!(bezier_distance(&c, bezier(&c, 0.5)) < 0.5);
        assert!(bezier_distance(&c, pos2(0.0, 300.0)) > 50.0);
    }
}
