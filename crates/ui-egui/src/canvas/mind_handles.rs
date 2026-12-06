//! Boards: a "+" beside the one selected mind map node on each side its children grow on (#2226):
//! right of it in a map growing right, left in one growing left, the node's own side on both sides
//! (the first node shows both), below it in an org chart. Clicking one adds a child after the
//! node's other children on that side, selects it and starts typing in it (`board.mindMapAdd
//! {side}`), one undo step; Cmd/Ctrl+Enter does the same from the keyboard. They are drawn as the
//! "+" beside a sticky or shape is ([`crate::board_connect`]), and hide with them: during a drag,
//! with another tool, while typing and with more than one layer selected.

use egui::{Area, Id, Order, Rect, Sense, vec2};
use figcraft_doc::{BoardItem, NodeId};
use figcraft_engine::ToolId;
use figcraft_engine::board::{is_board, mind_child_sides, owner_of_text};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::board_connect::{RADIUS, handle_at, paint_plus};
use crate::i18n::tr;
use crate::theme::Tokens;

/// The mind map node the handles are for, its box on the page and the ways its children grow.
fn target(app: &FigApp) -> Option<(NodeId, figcraft_geom::Rect, Vec<&'static str>)> {
    let editable = app.session.active_read_only().is_none();
    if app.session.tool.busy() || !editable || app.session.tool.tool != ToolId::Move || !app.session.doc().is_ok_and(is_board) {
        return None;
    }
    let ds = app.session.ds().ok()?;
    let ([id], None) = (ds.selection.as_slice(), &ds.text_edit) else { return None };
    let node = owner_of_text(&ds.doc, *id).unwrap_or(*id);
    if ds.doc.node(node)?.board != Some(BoardItem::MindNode) {
        return None;
    }
    Some((node, ds.doc.world_bounds(node)?, mind_child_sides(&ds.doc, node)?))
}

/// A handle shows below the selected node (an org chart's): the bar above it keeps clear of it.
pub(crate) fn below(app: &FigApp) -> bool {
    target(app).is_some_and(|(.., sides)| sides.contains(&"down"))
}

/// Where the "+" for the way `side` (right, left or down) of the node's screen box `r` goes.
pub(crate) fn handle_center(r: Rect, side: &str) -> egui::Pos2 {
    handle_at(r, if side == "down" { "below" } else { side })
}

/// The area a handle is drawn in.
pub(crate) fn handle_id(side: &str) -> Id {
    Id::unique(("mind_handle", side))
}

pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    let Some((id, b, sides)) = target(app) else { return };
    let r = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    let t = Tokens::get(ctx);
    let accent = crate::theme::canvas_accent(ctx);
    let toolbar = crate::toolbar::pill_rect(app.canvas.rect, crate::toolbar::bar_width(app)).expand(RADIUS);
    let mut picked = None;
    for side in sides {
        let c = handle_center(r, side);
        // Each says its side: a first node on both sides has two that do different things.
        let name = match side {
            "left" => tr("Add a subtopic on the left"),
            "down" => tr("Add a subtopic below"),
            _ => tr("Add a subtopic on the right"),
        };
        if !app.canvas.rect.shrink(RADIUS).contains(c) || toolbar.contains(c) {
            continue;
        }
        let area = Area::new(handle_id(side)).fixed_pos(c - vec2(RADIUS, RADIUS)).order(Order::Middle);
        let clicked = area
            .show(ctx, |ui| {
                // A drag from a handle does nothing: only a click adds.
                let (rect, resp) = ui.allocate_exact_size(vec2(2.0 * RADIUS, 2.0 * RADIUS), Sense::click());
                paint_plus(ui.painter(), rect.center(), resp.hovered() || resp.has_focus(), &t, accent);
                a11y::named_button(&resp, name);
                a11y::own_focus(&resp);
                resp.on_hover_text(name).clicked()
            })
            .inner;
        if clicked {
            picked = Some(side);
        }
    }
    if let Some(side) = picked {
        app.run("board.mindMapAdd", json!({"id": id, "side": side, "edit": true}));
    }
}
