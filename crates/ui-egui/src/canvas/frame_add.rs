//! Frame tool handles. Hover an unlocked page frame to copy it, or the selected set it
//! belongs to, along any side. Alt makes matching empty frames.

use egui::{Area, Id, Order, Pos2, Rect, Sense, vec2};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::ToolId;
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::board_connect::{RADIUS, REACH, handle_at, paint_plus};
use crate::i18n::tr;
use crate::theme::Tokens;

/// The frame the "+" was last shown for: its document's uid, its page and its id.
type Shown = (u64, NodeId, NodeId);

/// Where [`Shown`] is kept while the pointer crosses over to the "+".
fn shown_id() -> Id {
    Id::unique("frame_add")
}

/// Whether `id` takes a "+": a visible, unlocked frame placed on the page shown.
fn eligible(app: &FigApp, id: NodeId) -> bool {
    app.session
        .ds()
        .is_ok_and(|ds| ds.doc.node(id).is_some_and(|n| n.parent == Some(ds.page) && n.visible && !n.locked && matches!(n.kind, NodeKind::Frame)))
}

/// The frame that takes a "+" and is the topmost visible layer of the page under page point `at`.
fn frame_at(app: &FigApp, at: Pos2) -> Option<NodeId> {
    let ds = app.session.ds().ok()?;
    let q = app.to_page(at);
    let top = ds
        .doc
        .node(ds.page)?
        .children
        .iter()
        .rev()
        .copied()
        .find(|c| ds.doc.node(*c).is_some_and(|n| n.visible) && ds.doc.world_bounds(*c).is_some_and(|b| b.contains(q)))?;
    eligible(app, top).then_some(top)
}

/// Keep the hovered frame as the anchor while crossing the space between selected frames.
fn frames<'a>(app: &'a FigApp, id: &'a NodeId) -> &'a [NodeId] {
    if let Ok(ds) = app.session.ds()
        && ds.selection.len() > 1
        && ds.selection.contains(id)
        && ds.selection.iter().all(|i| eligible(app, *i))
    {
        return &ds.selection;
    }
    std::slice::from_ref(id)
}

fn place(app: &FigApp, id: NodeId) -> Option<Rect> {
    let b = app.session.doc().ok()?.bounds_of(frames(app, &id))?;
    Some(Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1)))
}

pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    // Dev Mode edits nothing.
    let idle = !app.session.tool.busy()
        && !app.session.tool.dev_mode
        && app.session.tool.tool == ToolId::Frame
        && app.session.active_read_only().is_none()
        && !app.session.doc().is_ok_and(figcraft_engine::board::is_board)
        && app.session.ds().is_ok_and(|ds| ds.text_edit.is_none());
    let pointer = ctx.input(|i| i.pointer.hover_pos()).filter(|p| idle && app.canvas.rect.contains(*p));
    // Ids are per document: the frame is remembered with its document and page.
    let Ok(here) = app.session.ds().map(|ds| (ds.uid, ds.page)) else { return };
    let was: Option<Shown> = ctx.data(|d| d.get_temp(shown_id()));
    // The frame last shown keeps its "+" while the pointer is on it, its "+" or the room between.
    let kept = was
        .filter(|w| (w.0, w.1) == here)
        .map(|w| w.2)
        .filter(|w| pointer.zip(place(app, *w)).is_some_and(|(p, r)| r.expand(REACH + RADIUS + 2.0).contains(p)) && eligible(app, *w));
    let target = kept.or_else(|| pointer.and_then(|p| frame_at(app, p)));
    let now = target.map(|t| (here.0, here.1, t));
    if now != was {
        ctx.data_mut(|d| {
            if let Some(t) = now {
                d.insert_temp(shown_id(), t);
            } else {
                d.remove::<Shown>(shown_id());
            }
        });
    }
    let Some((id, r)) = target.and_then(|t| Some((t, place(app, t)?))) else { return };
    let empty = ctx.input(|i| i.modifiers.alt);
    let t = Tokens::get(ctx);
    let accent = crate::theme::canvas_accent(ctx);
    let action = if empty { tr("Add an empty frame beside") } else { tr("Add a copy beside") };
    for (side, direction) in [("right", tr("Right")), ("left", tr("Left")), ("above", tr("Top")), ("below", tr("Bottom"))] {
        let label = format!("{action} · {direction}");
        let c = handle_at(r, side);
        let edge = if matches!(side, "left" | "right") { r.height() } else { r.width() };
        if edge < 2.0 * RADIUS || !app.canvas.rect.shrink(RADIUS).contains(c) {
            continue;
        }
        let clicked = Area::new(Id::unique(("frame_add", side)))
            .fixed_pos(c - vec2(RADIUS, RADIUS))
            .order(Order::Middle)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(vec2(2.0, 2.0) * RADIUS, Sense::click());
                if resp.hovered() || resp.has_focus() {
                    paint_plus(ui.painter(), rect.center(), true, &t, accent);
                } else {
                    ui.painter().circle_filled(rect.center(), 3.0, accent);
                }
                let resp = resp.on_hover_text(&label);
                a11y::button(&resp, &label);
                resp.clicked()
            })
            .inner;
        if clicked {
            ctx.data_mut(|d| d.remove::<Shown>(shown_id()));
            app.run("frame.addBeside", json!({"ids": frames(app, &id), "side": side, "empty": empty}));
            break;
        }
    }
}
