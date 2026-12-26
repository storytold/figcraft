//! A panel's optional view lays out the same buttons that plugin.event addresses.
use egui::{Id, RichText, Ui};
use figcraft_engine::plugins::{OpenPanel, WidgetKind, WidgetLayout, WidgetNode};

use super::{IMAGE_MAX_H, Tokens, Used, cached_image, regular, semibold};

pub(super) fn show(ui: &mut Ui, open: &OpenPanel, view: &WidgetNode, t: &Tokens) -> Vec<Used> {
    let mut used = Vec::new();
    let gap = view.gap.unwrap_or(8.0) as f32;
    let preferred = view.children.iter().map(|n| n.width.unwrap_or(120.0) as f32).fold(80.0, f32::max);
    let columns = if view.layout == Some(WidgetLayout::Horizontal) {
        (((ui.available_width() + gap) / (preferred + gap)).floor() as usize).min(view.children.len()).max(1)
    } else {
        1
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::splat(gap);
        for row in view.children.chunks(columns) {
            ui.columns(columns, |cells| {
                for (cell, node) in cells.iter_mut().zip(row) {
                    let Some(button) = open.panel.control(&node.target) else { continue };
                    let id = Id::unique(("plugin_card", &open.manifest.id, &node.target));
                    if card(cell, id, node, button.title(), t) {
                        used.push(Used::Set(node.target.clone(), serde_json::Value::Null));
                    }
                }
            });
        }
    });
    used
}

fn card(ui: &mut Ui, id: Id, node: &WidgetNode, title: &str, t: &Tokens) -> bool {
    let radius = node.radius.unwrap_or(4.0) as u8;
    let fill = if node.fill.as_deref() == Some("panel") { t.panel } else { t.field };
    let frame = egui::Frame::NONE.inner_margin(node.padding.unwrap_or(8.0) as i8).corner_radius(radius).fill(fill);
    let rect = frame
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = node.gap.unwrap_or(4.0) as f32;
            label(ui, title, true, false, t);
            for item in &node.children {
                if item.kind == WidgetKind::Image {
                    picture(ui, item, t);
                } else {
                    label(ui, &item.text, item.bold, item.color.as_deref() == Some("secondary"), t);
                }
            }
        })
        .response
        .rect;
    let resp = ui.interact(rect, id, egui::Sense::click());
    if resp.clicked() {
        resp.request_focus();
    }
    crate::a11y::named_button(&resp, title);
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let stroke = if resp.has_focus() {
        (2.0, t.focus)
    } else if resp.hovered() {
        (1.0, t.text)
    } else {
        (1.0, t.border)
    };
    ui.painter().rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
    resp.clicked()
}

fn label(ui: &mut Ui, text: &str, bold: bool, secondary: bool, t: &Tokens) {
    let font = if bold { semibold(12.0) } else { regular(11.0) };
    let color = if secondary { t.text_secondary } else { t.text };
    ui.add(egui::Label::new(RichText::new(text).font(font).color(color)).wrap().selectable(false));
}

fn picture(ui: &mut Ui, item: &WidgetNode, t: &Tokens) {
    let Some(tex) = cached_image(ui, &item.data) else {
        label(ui, &item.name, false, true, t);
        return;
    };
    let width = ui.available_width().min(item.width.unwrap_or(320.0) as f32);
    let height = item.height.unwrap_or(IMAGE_MAX_H as f64) as f32;
    let size = tex.size_vec2();
    let size = size * (width / size.x).min(height / size.y).min(1.0);
    let resp = ui.add(egui::Image::new(&tex).fit_to_exact_size(size));
    crate::a11y::image(&resp, &item.name);
}
