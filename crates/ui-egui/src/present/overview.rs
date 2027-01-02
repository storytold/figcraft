//! Jump to a top-level frame in the same reading order as the presenter's arrow keys.
use super::{
    Align2, Color32, Document, Easing, HashMap, Icon, NodeId, Presenter, Rect, Sense, StrokeKind, Tip, Tokens, Transition, Ui, icons, pos2, regular,
    tr, vec2, widgets,
};

#[derive(Default)]
pub(super) struct Overview {
    frames: Vec<NodeId>,
    index: usize,
    focus: bool,
    previews: HashMap<NodeId, Option<egui::TextureHandle>>,
}

/// The existing preview at the left of the bar opens the overview.
pub(super) fn button(p: &mut Presenter, ui: &mut Ui, thumb: Rect, now: f64) {
    let resp = ui.interact(thumb, ui.scope_id().with("frame_overview"), Sense::click()).tip(tr("Frame overview"));
    let popup = egui::Popup::from_toggle_button_response(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let was_open = popup.is_open();
    let t = Tokens::get(ui.ctx());
    if resp.has_focus() || resp.hovered() || was_open {
        ui.painter().rect_stroke(thumb.expand(1.0), 4, (2.0, t.focus), StrokeKind::Outside);
    }
    let Some(doc) = p.doc.as_ref() else { return };
    let width = (ui.ctx().content_rect().width() - 32.0).clamp(96.0, 480.0);
    let shown = popup.width(width).show(|ui| {
        let grid = p.overview.get_or_insert_with(|| {
            let frames = doc.top_frames(doc.page_of(p.current).unwrap_or(p.current));
            let index = frames.iter().position(|&id| id == p.current).unwrap_or_default();
            Overview { frames, index, focus: true, ..Default::default() }
        });
        ui.set_width(width);
        grid.show(ui, p.source.as_deref().unwrap_or(doc), p.current, width)
    });
    let expanded = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    crate::a11y::disclosure(&resp, tr("Frame overview"), expanded);
    if !expanded {
        p.overview = None;
        if was_open && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            resp.request_focus();
        }
    }
    if let Some(frame) = shown.and_then(|r| r.inner) {
        resp.request_focus();
        if frame != p.current {
            p.go(frame, Transition::Instant, 0.0, Easing::Linear, now, true, false);
        }
    }
}

impl Overview {
    fn show(&mut self, ui: &mut Ui, doc: &Document, current: NodeId, width: f32) -> Option<NodeId> {
        if self.frames.is_empty() {
            ui.label(tr("No frames"));
            return None;
        }
        let columns = ((width / 138.0) as usize).clamp(1, 3);
        let rows = if ui.ctx().content_rect().height() < 320.0 { 1 } else { 2 };
        let count = rows * columns;
        let pages = self.frames.len().div_ceil(count);
        if pages > 1 {
            let page = self.index / count;
            ui.horizontal(|ui| {
                let prev = ui.add_enabled_ui(page > 0, |ui| widgets::icon_button(ui, Icon::ChevronLeft, tr("Previous frames"))).inner;
                ui.label(format!("{} / {pages}", page + 1));
                let next = ui.add_enabled_ui(page + 1 < pages, |ui| widgets::icon_button(ui, Icon::ChevronRight, tr("Next frames"))).inner;
                if prev || next {
                    self.index = if prev { (page - 1) * count } else { (page + 1) * count };
                    self.focus = true;
                }
            });
        }
        let start = self.index / count * count;
        let visible = &self.frames[start..self.frames.len().min(start + count)];
        self.previews.retain(|id, _| visible.contains(id));
        let mut chosen = None;
        for (row, group) in visible.chunks(columns).enumerate() {
            ui.columns(columns, |cells| {
                for (col, (ui, &id)) in cells.iter_mut().zip(group).enumerate() {
                    let i = start + row * columns + col;
                    let name = doc.node(id).map(|n| n.name.as_str()).filter(|s| !s.is_empty()).unwrap_or_else(|| tr("Frame"));
                    let label = format!("{}. {name}", i + 1);
                    let preview = self.previews.entry(id).or_insert_with(|| crate::assets_panel::thumbnail(ui.ctx(), doc, id, 160.0));
                    let response = tile(ui, id, &label, preview.as_ref(), current == id, self.focus && self.index == i);
                    if response.clicked() {
                        chosen = Some(id);
                        ui.close();
                    }
                }
            });
        }
        self.focus = false;
        chosen
    }
}

fn tile(ui: &mut Ui, id: NodeId, name: &str, picture: Option<&egui::TextureHandle>, current: bool, focus: bool) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 106.0), Sense::hover());
    let resp = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    if focus {
        resp.request_focus();
    }
    crate::a11y::named_button(&resp, name);
    ui.ctx()
        .accesskit_node_builder(resp.id, |n| n.set_toggled(if current { egui::accesskit::Toggled::True } else { egui::accesskit::Toggled::False }));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 5, if resp.hovered() { t.hover } else { t.field });
    if let Some(tex) = picture {
        let size = tex.size_vec2();
        let scale = ((rect.width() - 12.0) / size.x).min(72.0 / size.y);
        let dst = Rect::from_center_size(pos2(rect.center().x, rect.top() + 42.0), size * scale);
        painter.image(tex.id(), dst, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    let text = rect.left_bottom() + vec2(7.0, -13.0);
    if current {
        icons::paint(&painter, Rect::from_center_size(pos2(rect.right() - 13.0, text.y), vec2(14.0, 14.0)), Icon::Check, t.text);
    }
    let font = regular(11.5);
    let short = widgets::elide_font(ui, name, rect.width() - if current { 32.0 } else { 14.0 }, font.clone());
    painter.text(text, Align2::LEFT_CENTER, short, font, t.text);
    if resp.has_focus() {
        painter.rect_stroke(rect, 5, (2.0, t.focus), StrokeKind::Inside);
    }
    resp.on_hover_text(name)
}
