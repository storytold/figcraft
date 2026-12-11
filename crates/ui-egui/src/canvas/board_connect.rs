//! Boards: a "+" beside each side of the one selected sticky or shape (#1597). Hovering one shows
//! where the next one goes; clicking it makes the next of the same kind there, joined by a
//! connector, and starts typing in it (`board.addConnected`). Dragging one carries the preview
//! ("drag the preview to any location on your board", #1919): let go on empty board and a picker
//! of the kinds opens there, the dragged-from one's own kind first with the keyboard on it; the one chosen is
//! made there, joined by a connector leaving by the handle's side (Escape or a click elsewhere
//! makes nothing); let go on another sticky or shape (inside a section too) and a connector joins
//! the two; let go off the canvas or over the toolbar, nothing. Under the kinds, a row of the
//! connector types (straight, elbow, curved): the one chosen last this session, else the Connector
//! tool's. The bar above the selection stays away while a "+" is dragged or its picker is open,
//! as for any drag.

use egui::{Area, Color32, CornerRadius, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, pos2, vec2};
use figcraft_doc::{BoardItem, BoardShape, NodeId, Routing};
use figcraft_engine::ToolId;
use figcraft_engine::board::{STICKY, connected_place, sticky_or_shape_at};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::board_bar::{Mark, paint_choice, routings};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::theme::Tokens;

/// How far each "+" sits outside the object, from its edge to its centre (screen points): clear
/// of the selection's handles and of the size label under it.
pub(crate) const REACH: f32 = 36.0;
pub(crate) const RADIUS: f32 = 9.0;
const SIDES: [&str; 4] = ["above", "right", "below", "left"];

/// A drag from a "+": the object and the side it started from, kept while the button is down.
#[derive(Clone)]
struct Drag {
    from: NodeId,
    side: &'static str,
}

fn drag_id() -> Id {
    Id::unique("board_connect_drag")
}

/// A "+" let go on empty board: the picker of the next one's kind, open at `at` (a point of the
/// page) until one is chosen. `hot`: the kind Enter takes, the first at the start; `line`: the
/// keyboard is on the row of connector types instead.
#[derive(Clone)]
struct Pick {
    from: NodeId,
    side: &'static str,
    at: (f64, f64),
    hot: usize,
    line: bool,
}

/// The picker's area (and its key in egui's data while open).
pub(crate) fn pick_id() -> Id {
    Id::unique("board_connect_pick")
}

/// The picker's cells: their size, the room round them and between them, and how many in a row.
const CELL: f32 = 28.0;
const PICK_PAD: f32 = 6.0;
const PICK_GAP: f32 = 2.0;
const PICK_COLUMNS: usize = 6;
/// The room between the kinds and the row of connector types under them.
const LINE_GAP: f32 = 9.0;

/// The connector type chosen last in the picker this session.
fn routing_id() -> Id {
    Id::unique("board_connect_routing")
}

/// Cell `i` of the picker whose box is `area`.
pub(crate) fn pick_cell(area: Rect, i: usize) -> Rect {
    let (col, row) = ((i % PICK_COLUMNS) as f32, (i / PICK_COLUMNS) as f32);
    Rect::from_min_size(area.min + vec2(PICK_PAD + col * (CELL + PICK_GAP), PICK_PAD + row * (CELL + PICK_GAP)), vec2(CELL, CELL))
}

/// Connector type `j`'s cell ([`routings`]) in the row along the bottom of the picker whose box is
/// `area`.
pub(crate) fn line_cell(area: Rect, j: usize) -> Rect {
    Rect::from_min_size(pos2(area.min.x + PICK_PAD + j as f32 * (CELL + PICK_GAP), area.max.y - PICK_PAD - CELL), vec2(CELL, CELL))
}

/// What the picker offers after a sticky (`None`) or a shape: its own kind first, then the shapes.
pub(crate) fn kinds(own: Option<BoardShape>) -> Vec<Option<BoardShape>> {
    std::iter::once(own).chain(BoardShape::ALL.into_iter().filter(|b| Some(*b) != own).map(Some)).collect()
}

/// The sticky or shape the handles are for: its id, its box on the page and the next one's size.
fn target(app: &FigApp) -> Option<(NodeId, figcraft_geom::Rect, (f64, f64))> {
    let editable = app.session.active_read_only().is_none();
    if app.session.tool.busy() || !editable || app.session.tool.tool != ToolId::Move || !app.session.doc().is_ok_and(figcraft_engine::board::is_board)
    {
        return None;
    }
    let ds = app.session.ds().ok()?;
    let ([id], None) = (ds.selection.as_slice(), &ds.text_edit) else { return None };
    let n = ds.doc.node(*id)?;
    let next = match n.board {
        Some(BoardItem::Sticky { .. }) => (STICKY, STICKY),
        Some(BoardItem::Shape { .. }) => (n.width, n.height),
        _ => return None,
    };
    Some((*id, ds.doc.world_bounds(*id)?, next))
}

/// Handles show for the selection: the bar above it leaves them room.
pub(crate) fn shown(app: &FigApp) -> bool {
    target(app).is_some()
}

/// A "+" is being dragged or its picker is open: the bar above the selection stays away
/// meanwhile, as for any drag, so nothing is made behind it.
pub(crate) fn dragging(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Drag>(drag_id()).is_some() || d.get_temp::<Pick>(pick_id()).is_some())
}

fn end_pick(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<Pick>(pick_id()));
}

/// A round handle centred on `c`, filled with the accent while `hot` (hovered, focused or
/// dragged); returns the ink its glyph is drawn in.
pub(crate) fn paint_disc(p: &egui::Painter, c: Pos2, hot: bool, t: &Tokens, accent: Color32) -> Stroke {
    p.circle_filled(c, RADIUS, if hot { accent } else { t.panel });
    p.circle_stroke(c, RADIUS, Stroke::new(1.0, if hot { accent } else { t.border }));
    Stroke::new(1.5, if hot { crate::theme::ink_on(accent) } else { t.text_secondary })
}

/// A "+" with arms `arm` long centred on `c`.
pub(crate) fn paint_cross(p: &egui::Painter, c: Pos2, arm: f32, ink: Stroke) {
    p.line_segment([c - vec2(arm, 0.0), c + vec2(arm, 0.0)], ink);
    p.line_segment([c - vec2(0.0, arm), c + vec2(0.0, arm)], ink);
}

/// A "+" handle centred on `c`.
pub(crate) fn paint_plus(p: &egui::Painter, c: Pos2, hot: bool, t: &Tokens, accent: Color32) {
    let ink = paint_disc(p, c, hot, t, accent);
    paint_cross(p, c, RADIUS * 0.45, ink);
}

/// The centre of the "+" for `side` of the object's screen box `r`.
pub(crate) fn handle_at(r: Rect, side: &str) -> Pos2 {
    match side {
        "above" => pos2(r.center().x, r.min.y - REACH),
        "right" => pos2(r.max.x + REACH, r.center().y),
        "below" => pos2(r.center().x, r.max.y + REACH),
        _ => pos2(r.min.x - REACH, r.center().y),
    }
}

/// The middle of `side` of the object's screen box `r`, where its connector leaves.
fn side_middle(r: Rect, side: &str) -> Pos2 {
    match side {
        "above" => r.center_top(),
        "right" => r.right_center(),
        "below" => r.center_bottom(),
        _ => r.left_center(),
    }
}

/// A "+" side as `board.connector` names it.
fn connector_side(side: &str) -> &'static str {
    match side {
        "above" => "top",
        "below" => "bottom",
        "left" => "left",
        _ => "right",
    }
}

pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    let drag: Option<Drag> = ctx.data(|d| d.get_temp(drag_id()));
    let Some((id, b, next)) = target(app) else {
        // The selection or the tool changed under a drag or the picker: it is over.
        if drag.is_some() {
            ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
        }
        end_pick(ctx);
        return;
    };
    let r = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    // Too small on screen to tell the handles from the object.
    if r.width() < 2.0 * RADIUS || r.height() < 2.0 * RADIUS {
        return;
    }
    let t = Tokens::get(ctx);
    let accent = crate::theme::canvas_accent(ctx);
    // Not over the toolbar at the bottom of the canvas.
    let toolbar = crate::toolbar::pill_rect(app.canvas.rect, crate::toolbar::bar_width(app)).expand(RADIUS);
    let mut picked = None;
    let mut started = None;
    let mut let_go = false;
    for side in SIDES {
        let c = handle_at(r, side);
        if !app.canvas.rect.shrink(RADIUS).contains(c) || toolbar.contains(c) {
            continue;
        }
        let area = Area::new(Id::unique(("board_connect", side))).fixed_pos(c - vec2(RADIUS, RADIUS)).order(Order::Middle);
        let (clicked, drag_started, drag_stopped) = area
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(2.0 * RADIUS, 2.0 * RADIUS), Sense::click_and_drag());
                let hot = resp.hovered() || resp.dragged();
                paint_plus(ui.painter(), rect.center(), hot, &t, accent);
                // Where a click puts the next one; a drag shows its own preview.
                if hot && drag.is_none() && !resp.dragged() {
                    preview(app, ctx, b, next, side, accent);
                }
                let resp = resp.on_hover_text(tr("Add a connected shape"));
                (resp.clicked(), resp.drag_started(), resp.drag_stopped())
            })
            .inner;
        if clicked {
            picked = Some(side);
        }
        if drag_started {
            started = Some(side);
        }
        let_go |= drag_stopped;
    }
    if let Some(side) = picked {
        app.run("board.addConnected", json!({"id": id, "side": side, "edit": true}));
    }
    if let Some(side) = started {
        ctx.data_mut(|d| d.insert_temp(drag_id(), Drag { from: id, side }));
    }
    pick(app, ctx, id, (b, next), &t);
    // A drag carries the preview: the next one centred on the pointer, or the object under it,
    // which the connector joins instead.
    let Some(Drag { from, side }) = drag else { return };
    // The selection moved to another sticky or shape under the drag: it is over too.
    if from != id {
        ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
        return;
    }
    let Some(pointer) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let over = object_under(app, from, pointer);
    // Off the canvas (over a panel) or over the floating toolbar there is nothing to show and
    // nothing to make.
    let on_canvas = app.canvas.rect.contains(pointer) && !toolbar.contains(pointer);
    if on_canvas {
        drag_preview(app, ctx, (b, next, side), pointer, over);
    }
    if let_go {
        ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
        if !on_canvas {
            return;
        }
        match over {
            Some(to) => {
                app.run("board.connector", json!({"from": from, "to": to, "fromSide": connector_side(side)}));
            }
            None => {
                let q = app.to_page(pointer);
                ctx.data_mut(|d| d.insert_temp(pick_id(), Pick { from, side, at: (q.x, q.y), hot: 0, line: false }));
            }
        }
    } else if !ctx.input(|i| i.pointer.any_down()) {
        // The button came up without the handle hearing of it (the pointer left the window).
        ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
    }
}

/// The picker, while open for `id` (whose box on the page is `b`, the next one `next` big): the
/// next one's box at the drop point with the connector's line to it, and beside it a cell for each
/// kind. A cell chosen makes that one there and starts typing in it; Escape or a press elsewhere
/// closes it, making nothing. Under the kinds, the connector types, the one the connector takes lit.
/// The keyboard is the picker's while it is open: the arrows move through the kinds and, down from
/// their last row, to the connector types, where left and right choose one (up goes back); Enter or
/// Space makes the kind it was last on.
fn pick(app: &mut FigApp, ctx: &egui::Context, id: NodeId, (b, next): (figcraft_geom::Rect, (f64, f64)), t: &Tokens) {
    let Some(Pick { from, side, at, hot, line }) = ctx.data(|d| d.get_temp::<Pick>(pick_id())) else { return };
    if from != id || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        end_pick(ctx);
        return;
    }
    let own = match app.session.doc().ok().and_then(|d| d.node(from)).and_then(|n| n.board.as_ref()) {
        Some(BoardItem::Shape { shape, .. }) => Some(*shape),
        _ => None,
    };
    let centre = app.to_screen(at.0, at.1);
    drag_preview(app, ctx, (b, next, side), centre, None);
    let kinds = kinds(own);
    let was = ctx.data(|d| d.get_temp::<Routing>(routing_id())).unwrap_or(app.session.tool.board.routing);
    let types = routings();
    let was = types.iter().position(|r| r.2 == was).unwrap_or(0);
    let (moved, on_line, typed, taken) = pick_keys(ctx, (hot, line, was), (kinds.len(), types.len()));
    let mut routing = typed.unwrap_or(was);
    let mut chosen = taken.and_then(|i| kinds.get(i).copied());
    let ghost = Rect::from_center_size(centre, app.to_screen(next.0, next.1) - app.to_screen(0.0, 0.0));
    let rows = kinds.len().div_ceil(PICK_COLUMNS) as f32;
    let size =
        vec2(PICK_COLUMNS as f32 * (CELL + PICK_GAP) - PICK_GAP, rows * (CELL + PICK_GAP) - PICK_GAP + LINE_GAP + CELL) + vec2(2.0, 2.0) * PICK_PAD;
    let canvas = app.canvas.rect;
    // Right of the next one's box, or left of it when the canvas ends first.
    let right = ghost.max.x + 8.0;
    let x = if right + size.x <= canvas.max.x - 8.0 { right } else { ghost.min.x - 8.0 - size.x };
    let x = x.min(canvas.max.x - size.x - 8.0).max(canvas.min.x + 8.0);
    let y = ghost.min.y.min(canvas.max.y - size.y - 8.0).max(canvas.min.y + 8.0);
    let area = Area::new(pick_id()).fixed_pos(pos2(x, y)).order(Order::Foreground).show(ctx, |ui| {
        // A click between the cells stays in the picker.
        let (rect, _) = ui.allocate_exact_size(size, Sense::click());
        a11y::container(ui, egui::accesskit::Role::Menu, tr("Add a connected shape"));
        ui.painter().rect_filled(rect, CornerRadius::same(8), t.menu);
        ui.painter().rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, t.border), StrokeKind::Inside);
        for (i, kind) in kinds.iter().enumerate() {
            let r = pick_cell(rect, i);
            let (label, mark) = match kind {
                Some(b) => (tr(b.label()), Mark::Shape(*b)),
                None => (tr(ToolId::Sticky.label()), Mark::Icon(Icon::Board)),
            };
            let cell = ui.interact(r, Id::unique(("board_connect_pick", i)), Sense::click()).on_hover_text(label);
            a11y::menu_item(&cell, label, "", None);
            a11y::own_focus(&cell);
            if !on_line && i == moved && (moved != hot || line) {
                cell.request_focus();
            }
            let lit = cell.hovered() || i == moved;
            if lit {
                ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
            }
            paint_choice(ui.painter(), r.shrink(6.0), &mark, if lit { t.menu_text } else { t.icon });
            if cell.clicked() {
                chosen = Some(*kind);
            }
        }
        let divider = line_cell(rect, 0).min.y - LINE_GAP / 2.0;
        ui.painter().hline(rect.x_range().shrink(PICK_PAD), divider, Stroke::new(1.0, t.border));
        let mut clicked = false;
        for (j, (icon, tip, _)) in types.into_iter().enumerate() {
            let r = line_cell(rect, j);
            let cell = crate::toolbar::tool_cell(ui, t, r, ("board_connect_line", j), icon, j == routing, tip);
            if cell.clicked() {
                (routing, clicked) = (j, true);
            } else if on_line && j == routing {
                if !line || typed.is_some() {
                    cell.request_focus();
                }
                ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.5, t.focus), StrokeKind::Outside);
            }
        }
        (rect, clicked)
    });
    let (rect, clicked) = area.inner;
    let on_line = on_line || clicked;
    // A type chosen is remembered even when it is the Connector tool's now, which may change.
    if clicked || typed.is_some() {
        ctx.data_mut(|d| d.insert_temp(routing_id(), types[routing].2));
    }
    let pressed_off = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p)));
    if let Some(kind) = chosen {
        end_pick(ctx);
        let shape = kind.map_or("sticky", BoardShape::id);
        let style = types[routing].2.id();
        app.run("board.addConnected", json!({"id": from, "side": side, "at": [at.0, at.1], "shape": shape, "style": style, "edit": true}));
    } else if pressed_off {
        end_pick(ctx);
    } else if (moved, on_line) != (hot, line) {
        ctx.data_mut(|d| d.insert_temp(pick_id(), Pick { from, side, at, hot: moved, line: on_line }));
    }
}

/// The picker's keys this frame, taken from the canvas and the shortcuts: where the arrows move the
/// keyboard from kind `hot` among `count` (a row is [`PICK_COLUMNS`]), or, on the row of connector
/// types (`line`), from type `routing` among `types`; down from the last row of kinds is that row,
/// up from it the kinds again. Returns the kind, whether on that row, the type left or right chose
/// (if they were pressed there), and the kind Enter or Space takes.
fn pick_keys(
    ctx: &egui::Context,
    (hot, line, routing): (usize, bool, usize),
    (count, types): (usize, usize),
) -> (usize, bool, Option<usize>, Option<usize>) {
    // egui moves the focus with the arrows too, which would take it out of the picker.
    if ctx.input(|i| [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown].iter().any(|k| i.key_pressed(*k))) {
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }
    ctx.input_mut(|i| {
        let (mut at, mut line, mut routing, mut typed) = (hot as isize, line, routing as isize, false);
        let row = PICK_COLUMNS as isize;
        let last_row = (count as isize - 1) / row;
        for (key, step) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1), (Key::ArrowUp, -row), (Key::ArrowDown, row)] {
            while i.consume_key(Modifiers::NONE, key) {
                match (line, key) {
                    (true, Key::ArrowUp) => line = false,
                    (true, Key::ArrowLeft | Key::ArrowRight) => (routing, typed) = ((routing + step).clamp(0, types as isize - 1), true),
                    (true, _) => {}
                    (false, Key::ArrowDown) if at / row == last_row => line = true,
                    (false, _) => at = (at + step).clamp(0, count as isize - 1),
                }
            }
        }
        let at = at.max(0) as usize;
        let take = i.consume_key(Modifiers::NONE, Key::Enter) | i.consume_key(Modifiers::NONE, Key::Space);
        (at, line, typed.then_some(routing as usize), take.then_some(at))
    })
}

/// The sticky or shape under the screen point `p` on the canvas (inside a section or frame too),
/// other than `except`.
fn object_under(app: &FigApp, except: NodeId, p: Pos2) -> Option<NodeId> {
    if !app.canvas.rect.contains(p) {
        return None;
    }
    let ds = app.session.ds().ok()?;
    sticky_or_shape_at(&ds.doc, ds.page, app.to_page(p), Some(except))
}

/// Where the next one goes for `side`, faintly: its box and the connector's line to it.
fn preview(app: &FigApp, ctx: &egui::Context, b: figcraft_geom::Rect, next: (f64, f64), side: &str, accent: Color32) {
    let Some(((x, y), ..)) = connected_place((b.x0, b.y0), (b.width(), b.height()), next, side) else { return };
    let ghost = Rect::from_two_pos(app.to_screen(x, y), app.to_screen(x + next.0, y + next.1));
    let from = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    let (a, z) = match side {
        "above" => (from.center_top(), ghost.center_bottom()),
        "right" => (from.right_center(), ghost.left_center()),
        "below" => (from.center_bottom(), ghost.center_top()),
        _ => (from.left_center(), ghost.right_center()),
    };
    let p = ctx.layer_painter(LayerId::new(Order::Middle, Id::unique("board_connect_preview")));
    let faint = Stroke::new(1.5, accent.gamma_multiply(0.6));
    ghost_box(&p, ghost, accent);
    p.line_segment([a, z], faint);
}

/// The next one's box, faintly: a tint and a dashed outline.
fn ghost_box(p: &egui::Painter, ghost: Rect, accent: Color32) {
    let faint = Stroke::new(1.5, accent.gamma_multiply(0.6));
    p.rect_filled(ghost, CornerRadius::same(8), accent.gamma_multiply(0.08));
    let corners = [ghost.left_top(), ghost.right_top(), ghost.right_bottom(), ghost.left_bottom(), ghost.left_top()];
    p.extend(Shape::dashed_line(&corners, faint, 6.0, 4.0));
}

/// The dragged preview: the next one centred on `pointer` and the connector's line to it from
/// `side` of the object's box `b`, or, over another object, that object outlined and the line to
/// it; the line arrives at the side of the box facing the object.
fn drag_preview(app: &FigApp, ctx: &egui::Context, (b, next, side): (figcraft_geom::Rect, (f64, f64), &str), pointer: Pos2, over: Option<NodeId>) {
    let accent = crate::theme::canvas_accent(ctx);
    let from = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    let p = ctx.layer_painter(LayerId::new(Order::Middle, Id::unique("board_connect_preview")));
    let to_box = match over.and_then(|o| app.session.doc().ok()?.world_bounds(o)) {
        Some(ob) => {
            let r = Rect::from_two_pos(app.to_screen(ob.x0, ob.y0), app.to_screen(ob.x1, ob.y1));
            p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.5, accent), StrokeKind::Outside);
            r
        }
        None => {
            let size = app.to_screen(next.0, next.1) - app.to_screen(0.0, 0.0);
            let ghost = Rect::from_center_size(pointer, size);
            ghost_box(&p, ghost, accent);
            ghost
        }
    };
    let d = to_box.center() - from.center();
    let z = if d.x.abs() >= d.y.abs() {
        if d.x >= 0.0 { to_box.left_center() } else { to_box.right_center() }
    } else if d.y >= 0.0 {
        to_box.center_top()
    } else {
        to_box.center_bottom()
    };
    p.line_segment([side_middle(from, side), z], Stroke::new(1.5, accent.gamma_multiply(0.6)));
}
