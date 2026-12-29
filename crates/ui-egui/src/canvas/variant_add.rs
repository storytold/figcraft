//! The "+" under a selected variant of a component set: it adds a copy of the variant beside it
//! (`component.addVariant {beside}`), named after its first value with " copy", selects it and
//! opens that value for typing in the Design panel's Current variant section.

use egui::{Rect, Sense, Stroke, pos2, vec2};
use figcraft_doc::NodeKind;
use figcraft_engine::components::variant_set;
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::i18n::tr;
use crate::theme::COMPONENT;

/// The button: a rounded square filled with the component colour, a white plus in it.
const SIZE: f32 = 16.0;
const RADIUS: u8 = 4;
/// How far below the selection its top is: under the "W × H" label (9 below the selection, 18
/// high), with 4 between them.
const BELOW: f32 = 31.0;
/// The plus's line width and half its arm length.
const LINE: f32 = 2.0;
const ARM: f32 = 4.0;
/// The component colour a shade darker, under the pointer.
const HOVER: egui::Color32 = egui::Color32::from_rgb(0x85, 0x3E, 0xE0);

/// The button, while one variant is the only layer selected, nothing is being dragged or edited
/// and the file can be edited.
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    // The value field of a variant added here is for that variant while it is selected.
    if let Some((v, _)) = app.ui.variant_value_edit
        && app.session.ds().map_or(true, |ds| ds.selection != [v])
    {
        app.ui.variant_value_edit = None;
    }
    if app.session.tool.busy() || app.session.active_read_only().is_some() {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let ([v], None) = (ds.selection.as_slice(), &ds.text_edit) else { return };
    let v = *v;
    let variant = ds.doc.node(v).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. })) && variant_set(&ds.doc, v).is_some();
    let Some(b) = ds.doc.world_bounds(v).filter(|_| variant) else { return };
    let sel = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    let at = pos2(sel.center().x, sel.max.y + BELOW + SIZE / 2.0);
    // Scrolled out of view: no button (it would float over the rest of the window).
    if !app.canvas.rect.contains(at) {
        return;
    }
    let mut add = false;
    egui::Area::new(egui::Id::unique("variant_add")).fixed_pos(at - vec2(SIZE, SIZE) / 2.0).order(egui::Order::Middle).show(ctx, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(SIZE, SIZE), Sense::click());
        let resp = resp.on_hover_text(tr("Add variant"));
        a11y::button(&resp, tr("Add variant"));
        let fill = if resp.hovered() { HOVER } else { COMPONENT };
        ui.painter().rect_filled(r, egui::CornerRadius::same(RADIUS), fill);
        let c = r.center();
        let ink = Stroke::new(LINE, egui::Color32::WHITE);
        ui.painter().line_segment([c - vec2(ARM, 0.0), c + vec2(ARM, 0.0)], ink);
        ui.painter().line_segment([c - vec2(0.0, ARM), c + vec2(0.0, ARM)], ink);
        add = resp.clicked();
    });
    if add && let Some(copy) = app.run("component.addVariant", json!({"id": v, "beside": true})).and_then(|r| r["id"].as_u64()) {
        app.ui.variant_value_edit = Some((figcraft_doc::NodeId(copy), false));
    }
}
