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
//!
//! A selected node with nodes under it also shows a fold toggle at the edge its branches leave
//! from ([`show_folds`]): a click folds them away and the toggle shows how many nodes it hides,
//! on the node whether it is selected or not; a click on that count unfolds them.

use egui::{Area, Id, Order, Rect, Sense, Vec2, vec2};
use figcraft_doc::{BoardItem, NodeId};
use figcraft_engine::ToolId;
use figcraft_engine::board::{MindFold, is_board, mind_child_sides, mind_fold, mind_folded_nodes, mind_sibling, owner_of_text};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::board_connect::{RADIUS, handle_at, paint_cross, paint_disc};
use crate::i18n::{tr, trn};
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
    // A node out of sight (folded away, or hidden) shows no handles where it was.
    let n = ds.doc.node(node)?;
    if !matches!(n.board, Some(BoardItem::MindNode { .. })) || !n.visible {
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

/// The fold toggle's radius, and how far its centre stands off the node's edge.
pub(crate) const FOLD_RADIUS: f32 = 8.0;
const FOLD_OFF: f32 = FOLD_RADIUS + 3.0;
/// A folded node's count is filled in the grey of a mind map's branches.
const FOLDED: egui::Color32 = egui::Color32::from_rgb(0x75, 0x75, 0x75);

/// The area a node's fold toggle is drawn in.
pub(crate) fn fold_id(node: NodeId) -> Id {
    Id::unique(("mind_fold", node))
}

/// The nodes that show a fold toggle, with their fold: the one selected node when it has nodes
/// under it, and every folded node of the page in sight (its count shows whether it is selected or
/// not). Only with the Move tool, on a board that can be edited, and not during a drag.
fn fold_targets(app: &FigApp) -> Vec<(NodeId, MindFold)> {
    let editable = app.session.active_read_only().is_none();
    if app.session.tool.busy() || !editable || app.session.tool.tool != ToolId::Move || !app.session.doc().is_ok_and(is_board) {
        return Vec::new();
    }
    let (Ok(ds), Ok(page)) = (app.session.ds(), app.session.page()) else { return Vec::new() };
    let mut nodes = mind_folded_nodes(&ds.doc, page);
    if let ([id], None) = (ds.selection.as_slice(), &ds.text_edit) {
        let node = owner_of_text(&ds.doc, *id).unwrap_or(*id);
        // Only one in sight: a node selected in the outline while folded away shows no toggle.
        if !nodes.contains(&node) && ds.doc.node(node).is_some_and(|n| n.visible) {
            nodes.push(node);
        }
    }
    nodes.into_iter().filter_map(|n| mind_fold(&ds.doc, n).map(|f| (n, f))).collect()
}

/// The fold toggle beside each node [`fold_targets`] gives, at the middle of the side its branches
/// leave from: a "−" while open, the number of nodes under it once folded. A click folds or
/// unfolds it (`board.mindMapFold`), one undo step.
pub fn show_folds(app: &mut FigApp, ctx: &egui::Context) {
    let targets = fold_targets(app);
    if targets.is_empty() {
        return;
    }
    let t = Tokens::get(ctx);
    let accent = crate::theme::canvas_accent(ctx);
    let toolbar = crate::toolbar::pill_rect(app.canvas.rect, crate::toolbar::bar_width(app)).expand(FOLD_RADIUS);
    let mut picked = None;
    for (node, fold) in targets {
        let Some(b) = app.session.doc().ok().and_then(|d| d.world_bounds(node)) else { continue };
        let r = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
        let label = fold.count.to_string();
        // Folded, it is a pill as wide as its count needs.
        let font = egui::FontId::proportional(11.0);
        let text_w = if fold.folded { ctx.fonts_mut(|f| f.layout_no_wrap(label.clone(), font.clone(), t.text).size().x) } else { 0.0 };
        let size = vec2((text_w + 8.0).max(2.0 * FOLD_RADIUS), 2.0 * FOLD_RADIUS);
        let c = match fold.side {
            "left" => egui::pos2(r.min.x - FOLD_OFF - (size.x / 2.0 - FOLD_RADIUS), r.center().y),
            "down" => egui::pos2(r.center().x, r.max.y + FOLD_OFF),
            _ => egui::pos2(r.max.x + FOLD_OFF + (size.x / 2.0 - FOLD_RADIUS), r.center().y),
        };
        if !app.canvas.rect.shrink(FOLD_RADIUS).contains(c) || toolbar.contains(c) {
            continue;
        }
        let name = if fold.folded { trn("Unfold {n} topics", fold.count, &[]) } else { tr("Fold branches").to_string() };
        let area = Area::new(fold_id(node)).fixed_pos(c - size / 2.0).order(Order::Middle);
        let clicked = area
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                let (p, hot) = (ui.painter(), resp.hovered() || resp.has_focus());
                // Folded, it is filled in the branches' grey, as the end of the branches it hides.
                let (fill, edge) = match (hot, fold.folded) {
                    (true, _) => (accent, accent),
                    (false, true) => (FOLDED, FOLDED),
                    (false, false) => (t.panel, t.border),
                };
                p.rect_filled(rect, FOLD_RADIUS, fill);
                p.rect_stroke(rect, FOLD_RADIUS, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
                // On the accent, ink that reads on it (black on a white or near-white accent).
                let ink = if hot {
                    crate::theme::ink_on(accent)
                } else if fold.folded {
                    egui::Color32::WHITE
                } else {
                    t.text_secondary
                };
                if fold.folded {
                    p.text(rect.center(), egui::Align2::CENTER_CENTER, &label, font, ink);
                } else {
                    let c = rect.center();
                    p.line_segment([c - vec2(FOLD_RADIUS * 0.45, 0.0), c + vec2(FOLD_RADIUS * 0.45, 0.0)], egui::Stroke::new(1.5, ink));
                }
                a11y::named_button(&resp, &name);
                a11y::own_focus(&resp);
                resp.on_hover_text(name.as_str()).clicked()
            })
            .inner;
        if clicked {
            picked = Some((node, !fold.folded));
        }
    }
    if let Some((node, folded)) = picked {
        app.run("board.mindMapFold", json!({"id": node, "folded": folded}));
    }
}
