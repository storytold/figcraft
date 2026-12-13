//! Design panel extras for frames and sections: section colours, hiding a section's contents,
//! handoff status (with resolving a change to a ready-for-dev layer) and resize to fit.

use egui::{CornerRadius, Rect, Sense, Stroke, Ui, vec2};
use figcraft_doc::{DevStatus, Document, NodeId, NodeKind};
use serde_json::json;

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};
use crate::icons::{self, Icon};
use crate::right::{common, menu_check, menu_popup, row};
use crate::widgets;

/// The names of the section fill presets ([`figcraft_doc::SECTION_COLORS`], in its order).
const SECTION_COLOR_NAMES: [&str; 8] =
    [tr_noop("White"), tr_noop("Gray"), tr_noop("Red"), tr_noop("Orange"), tr_noop("Yellow"), tr_noop("Green"), tr_noop("Blue"), tr_noop("Violet")];

fn is_section(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. }))
}

pub use figcraft_engine::devinspect::has_status;

/// The handoff status shown by either control ("Changed" when edited since marked ready,
/// "Mixed" when the selection differs).
fn status_label(doc: &Document, ids: &[NodeId]) -> String {
    match common(doc, ids, |n| (n.dev_status, n.dev_changed)) {
        Some((DevStatus::ReadyForDev, true)) => tr("Changed"),
        Some((d, _)) => tr(d.label()),
        None => tr("Mixed"),
    }
    .to_string()
}

fn status_menu(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], doc: &Document) {
    let current = common(doc, ids, |n| n.dev_status);
    for d in DevStatus::ALL {
        if menu_check(ui, current == Some(d), tr(d.label()), "") {
            app.set_props(ids, json!({"devStatus": d.id()}));
            ui.close();
        }
    }
}

pub fn status_dropdown(app: &mut FigApp, ui: &mut Ui, doc: &Document, ids: &[NodeId], width: f32) {
    let resp = widgets::dropdown(ui, &status_label(doc, ids), width, Some(Icon::Code));
    menu_popup(&resp).show(|ui| {
        status_menu(app, ui, ids, doc);
    });
}

/// Compact handoff control in a single frame's selection header.
pub fn status_icon(app: &mut FigApp, ui: &mut Ui, doc: &Document, ids: &[NodeId], rect: Rect) {
    let t = crate::theme::Tokens::get(ui.ctx());
    let tip = format!("{}: {}", tr("Status"), status_label(doc, ids));
    let resp = ui.interact(rect, ui.scope_id().with("frame_dev_status"), Sense::click()).on_hover_text(tip.clone());
    crate::a11y::menu_button(&resp, &tip, crate::a11y::menu_open(&resp));
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), t.hover);
    }
    let color = match common(doc, ids, |n| (n.dev_status, n.dev_changed)) {
        Some((DevStatus::ReadyForDev, true)) => t.warning,
        Some((DevStatus::None, _)) | None => t.icon,
        Some(_) => t.accent_text,
    };
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(rect), Icon::Code, color);
    menu_popup(&resp).width(160.0).show(|ui| status_menu(app, ui, ids, doc));
}

/// Draw section colour and hide-contents controls, Dev status, changed-reason Resolve, the
/// last-change note and Resize to fit; returns for an empty selection or one without a Dev
/// status.
pub fn section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    let sections = !sel.is_empty() && sel.iter().all(|i| is_section(doc, *i));
    if sel.is_empty() || !sel.iter().all(|i| has_status(doc, *i)) {
        return;
    }
    let t = crate::theme::Tokens::get(ui.ctx());
    let ids = sel.to_vec();
    let single_frame = sel.len() == 1 && sel.first().and_then(|id| doc.node(*id)).is_some_and(|n| matches!(n.kind, NodeKind::Frame));
    let col = widgets::col_width(ui.available_width());
    if sections {
        widgets::sublabels(ui, tr("Section color"), None);
        row(ui, 32.0, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let current = common(doc, sel, |n| n.fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()));
            for (name, (light, dark)) in SECTION_COLOR_NAMES.into_iter().zip(figcraft_doc::SECTION_COLORS) {
                let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                // The swatch shows the tone the canvas draws: the dark one on a dark interface.
                let shown = if t.dark { dark } else { light };
                ui.painter().rect_filled(r, CornerRadius::same(9), crate::theme::doc_c32(ui.ctx(), shown));
                let hex = light.to_hex();
                let on = current.as_ref().and_then(|c| c.as_ref()).is_some_and(|h| *h == hex);
                if on && t.contrast {
                    // A ring of its own a pixel outside the swatch, so it stands 3:1 apart from the
                    // panel whatever the swatch's tone.
                    ui.painter().rect_stroke(r, CornerRadius::same(9), Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
                    ui.painter().rect_stroke(r.expand(1.0), CornerRadius::same(10), Stroke::new(2.0, t.indicator()), egui::StrokeKind::Outside);
                } else {
                    let stroke = if on { Stroke::new(2.0, crate::theme::ACCENT) } else { Stroke::new(1.0, t.border) };
                    ui.painter().rect_stroke(r, CornerRadius::same(9), stroke, egui::StrokeKind::Inside);
                }
                let name = tr(name);
                crate::a11y::radio(&resp, name, on);
                if resp.on_hover_text(name).clicked() {
                    app.set_props(&ids, json!({"fills": [format!("#{hex}")]}));
                }
            }
        });
        row(ui, 28.0, |ui| {
            let hidden = crate::selection_cache::every(doc, sel, |n| n.hides_contents());
            if widgets::checkbox(ui, hidden, tr("Hide contents")) {
                app.run("section.toggleContents", json!({"ids": ids, "hidden": !hidden}));
            }
        });
    }
    if !single_frame {
        widgets::sublabels(ui, tr("Status"), None);
        row(ui, 32.0, |ui| status_dropdown(app, ui, doc, &ids, col * 2.0 + 8.0));
    }
    let changed = sel.iter().any(|i| doc.node(*i).is_some_and(|n| n.dev_status == DevStatus::ReadyForDev && n.dev_changed));
    if changed {
        // Changed since marked ready: say why to resolve it (back to Ready for dev).
        row(ui, 32.0, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let id = egui::Id::unique(("dev_reason", ids.first().copied()));
            let draft_id = id.with("draft");
            // The typed reason stays a draft until Enter or Resolve: clicking away keeps it.
            let mut draft: String = ui.data(|d| d.get_temp(draft_id)).unwrap_or_default();
            let committed = widgets::text_field(ui, id, &draft, col * 2.0 - 64.0, tr("Why it changed"));
            let enter = committed.is_some() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if let Some(text) = committed {
                draft = text;
                ui.data_mut(|d| d.insert_temp(draft_id, draft.clone()));
            }
            let button = widgets::button(ui, tr("Resolve"), true, true).on_hover_text(tr("Back to Ready for dev"));
            if enter || button.clicked() {
                let reason = draft.trim();
                let params = if reason.is_empty() { json!({"ids": ids}) } else { json!({"ids": ids, "reason": reason}) };
                app.run("dev.resolveChange", params);
                ui.data_mut(|d| d.remove::<String>(draft_id));
            }
        });
    } else if let Some(note) = common(doc, sel, |n| n.dev_note.clone()).filter(|n| !n.is_empty()) {
        row(ui, 24.0, |ui| {
            let t = crate::theme::Tokens::get(ui.ctx());
            let text = widgets::elide(ui, &trf("Last change: {note}", &[("note", &note)]), col * 2.0 + 8.0);
            widgets::label(ui, &text, t.text_secondary);
        });
    }
    // A single frame has the same action beside its type in the selection header.
    if !single_frame {
        row(ui, 32.0, |ui| {
            let fit = ui
                .add_sized(vec2(col * 2.0 + 8.0, widgets::FIELD_H), egui::Button::new(tr("Resize to fit")))
                .on_hover_text(crate::shortcuts::tip(tr("Fit to contents"), "object.resizeToFit"));
            if fit.clicked() {
                app.run("object.resizeToFit", json!({"ids": ids}));
            }
        });
    }
    ui.add_space(4.0);
    widgets::separator(ui);
}

#[cfg(test)]
mod tests {
    use crate::layers_drag_tests::Ui;
    use egui::{Color32, Shape};
    use figcraft_engine::Session;
    use serde_json::json;

    /// With enhanced contrast in either theme, the chosen section colour is ringed 3:1 apart from
    /// the panel, whichever of the colours it is.
    #[test]
    fn the_chosen_section_colour_stands_out_with_enhanced_contrast() {
        let c = |x: Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
        for theme in ["view.themeLight", "view.themeDark"] {
            for (light, _) in figcraft_doc::SECTION_COLORS {
                let mut s = Session::new();
                let sec = s.execute("node.create", &json!({"type": "section", "x": 0, "y": 0, "width": 200, "height": 200})).unwrap()["id"].clone();
                s.execute("node.set", &json!({"ids": [sec], "props": {"fills": [format!("#{}", light.to_hex())]}})).unwrap();
                s.execute("select.set", &json!({"ids": [sec]})).unwrap();
                s.execute(theme, &json!({})).unwrap();
                s.prefs.enhanced_contrast = true;
                let mut u = Ui::new(s);
                u.frame(vec![]);
                let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
                let t = crate::theme::Tokens::get(&u.ctx);
                assert!(t.contrast);
                let rings: Vec<Color32> = shapes
                    .iter()
                    .filter_map(|s| match s {
                        Shape::Rect(r)
                            if r.stroke_kind == egui::StrokeKind::Outside && (r.rect.width() - 20.0).abs() < 0.01 && r.stroke.width >= 2.0 =>
                        {
                            Some(r.stroke.color)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(rings.len(), 1, "{theme} {}: one swatch is ringed", light.to_hex());
                let ratio = c(rings[0]).contrast(c(t.panel));
                assert!(ratio >= 3.0, "{theme} {}: the ring {:?} on the panel is {ratio:.2}:1", light.to_hex(), rings[0]);
            }
        }
    }
}
