//! Boards: round handles beside the one selected mind map node (#2226). A "+" on each side its
//! children grow on: right of it in a map growing right, left in one growing left, the node's own
//! side on both sides (the first node shows both), below it in an org chart. Clicking one adds a
//! child after the node's other children on that side (`board.mindMapAdd {side}`). A node other
//! than the first also has a sibling handle, a "+" beside a bar, where its next sibling goes: below
//! it in a sideways map, right of it in an org chart. Clicking it adds a sibling right after the
//! node (`board.mindMapAdd {relation: sibling}`). Either selects the new node and starts typing in
//! it, one undo step; Cmd/Ctrl+Enter and Shift+Cmd/Ctrl+Enter do the same from the keyboard. They
//! are drawn as the "+" beside a sticky or shape is ([`crate::board_connect`]), and hide with them:
//! during a drag, with another tool, while typing and with more than one layer selected.

use egui::{Area, Id, Order, Rect, Sense, Vec2, vec2};
use figcraft_doc::{BoardItem, NodeId};
use figcraft_engine::ToolId;
use figcraft_engine::board::{is_board, mind_child_sides, mind_sibling, owner_of_text};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::board_connect::{RADIUS, handle_at, paint_cross, paint_disc};
use crate::i18n::tr;
use crate::theme::Tokens;

/// The sibling handle's key among the handles (the others are keyed by their way).
pub(crate) const SIBLING: &str = "sibling";

/// A handle: its key (a child's way, right, left or down, or [`SIBLING`]) and the side of the node
/// it sits on.
type Handle = (&'static str, &'static str);

/// The mind map node the handles are for, its box on the page and its handles.
fn target(app: &FigApp) -> Option<(NodeId, figcraft_geom::Rect, Vec<Handle>)> {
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
    let sides = mind_child_sides(&ds.doc, node)?;
    let down = sides == ["down"];
    let mut handles: Vec<_> = sides.into_iter().map(|s| (s, if s == "down" { "below" } else { s })).collect();
    // Only a node with a parent has siblings (the first node has none).
    if mind_sibling(&ds.doc, node, 0).is_some() {
        handles.push((SIBLING, if down { "right" } else { "below" }));
    }
    Some((node, ds.doc.world_bounds(node)?, handles))
}

/// A handle shows below the selected node: the bar above it keeps clear of it.
pub(crate) fn below(app: &FigApp) -> bool {
    target(app).is_some_and(|(.., handles)| handles.iter().any(|h| h.1 == "below"))
}

/// The area a handle is drawn in, by its key.
pub(crate) fn handle_id(key: &str) -> Id {
    Id::unique(("mind_handle", key))
}

pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    let Some((id, b, handles)) = target(app) else { return };
    let r = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    let t = Tokens::get(ctx);
    let accent = crate::theme::canvas_accent(ctx);
    let toolbar = crate::toolbar::pill_rect(app.canvas.rect, crate::toolbar::bar_width(app)).expand(RADIUS);
    let mut picked = None;
    for (key, side) in handles {
        let c = handle_at(r, side);
        // Each says what it adds and where: a first node on both sides has two that do different things.
        let name = match key {
            SIBLING => tr("Add a sibling topic"),
            "left" => tr("Add a subtopic on the left"),
            "down" => tr("Add a subtopic below"),
            _ => tr("Add a subtopic on the right"),
        };
        if !app.canvas.rect.shrink(RADIUS).contains(c) || toolbar.contains(c) {
            continue;
        }
        let area = Area::new(handle_id(key)).fixed_pos(c - vec2(RADIUS, RADIUS)).order(Order::Middle);
        let clicked = area
            .show(ctx, |ui| {
                // A drag from a handle does nothing: only a click adds.
                let (rect, resp) = ui.allocate_exact_size(vec2(2.0 * RADIUS, 2.0 * RADIUS), Sense::click());
                let (p, c) = (ui.painter(), rect.center());
                let ink = paint_disc(p, c, resp.hovered() || resp.has_focus(), &t, accent);
                if key == SIBLING {
                    // A bar for the node and a small "+" past it, the way the sibling goes.
                    let along = if side == "right" { Vec2::X } else { Vec2::Y };
                    let across = along.rot90() * RADIUS * 0.45;
                    let bar = c - along * RADIUS * 0.3;
                    p.line_segment([bar - across, bar + across], ink);
                    paint_cross(p, c + along * RADIUS * 0.25, RADIUS * 0.25, ink);
                } else {
                    paint_cross(p, c, RADIUS * 0.45, ink);
                }
                a11y::named_button(&resp, name);
                a11y::own_focus(&resp);
                resp.on_hover_text(name).clicked()
            })
            .inner;
        if clicked {
            picked = Some(key);
        }
    }
    let params = match picked {
        Some(SIBLING) => json!({"id": id, "relation": "sibling", "edit": true}),
        Some(side) => json!({"id": id, "side": side, "edit": true}),
        None => return,
    };
    app.run("board.mindMapAdd", params);
}
