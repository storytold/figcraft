//! Boards: a round button with a down chevron on the bottom edge of the one selected shape with
//! text whose text is cut off (made shorter than its text by hand). Clicking it, or Enter or Space
//! on it, grows the shape to fit its text again (`board.fitShape`).

use egui::{Color32, Id, Rect, Sense, Stroke, vec2};
use figcraft_engine::ToolId;
use figcraft_engine::board::cuts_text;
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::i18n::tr;
use crate::icons::Icon;

const RADIUS: f32 = 9.0;

/// The button, while one shape with its text cut off is the only layer selected, the Move tool is
/// on, nothing is being dragged or typed and the file can be edited.
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    if app.session.tool.busy() || app.session.tool.tool != ToolId::Move || app.session.active_read_only().is_some() {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let ([id], None) = (ds.selection.as_slice(), &ds.text_edit) else { return };
    let id = *id;
    let Some(n) = ds.doc.node(id).filter(|_| cuts_text(&ds.doc, id)) else { return };
    // The middle of its own bottom edge, wherever it or its parents are rotated to.
    let p = ds.doc.world_transform(id) * figcraft_geom::Point::new(n.width / 2.0, n.height);
    let at = app.to_screen(p.x, p.y);
    // Scrolled out of view: no button (it would float over the rest of the window).
    if !app.canvas.rect.shrink(RADIUS).contains(at) {
        return;
    }
    let accent = crate::theme::under_white(&crate::theme::Tokens::get(ctx), crate::theme::canvas_accent(ctx));
    let fit = egui::Area::new(Id::unique("board_fit")).fixed_pos(at - vec2(RADIUS, RADIUS)).order(egui::Order::Middle).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(2.0 * RADIUS, 2.0 * RADIUS), Sense::click());
        let name = tr("Fit to text");
        let resp = resp.on_hover_text(name);
        a11y::button(&resp, name);
        let p = ui.painter();
        p.circle_filled(r.center(), RADIUS, if resp.hovered() { accent.gamma_multiply(0.85) } else { accent });
        p.circle_stroke(r.center(), RADIUS, Stroke::new(1.0, Color32::WHITE));
        crate::icons::paint(p, Rect::from_center_size(r.center(), vec2(14.0, 14.0)), Icon::Chevron, Color32::WHITE);
        resp.clicked()
    });
    if fit.inner {
        app.run("board.fitShape", json!({"ids": [id]}));
    }
}
