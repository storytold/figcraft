//! The right panel: Design, Prototype and Inspect tabs.

use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use figcraft_color::{BlendMode, Paint, PaintKind};
use figcraft_doc::{
    Blur, BlurType, BoolOp, Brush, Document, Effect, EffectKind, ExportFormat, ExportSetting, Glass, GridAlign, GridKind, LayoutGrid,
    MAX_BLUR_RADIUS, MaskType, Node, NodeId, NodeKind, Noise, NoiseMode, Shadow, StrokeAlign, StrokeCap, StrokeJoin, StrokeProps, Texture,
    VariableType, WidthPoint, WidthPreset, WidthProfile,
};
use figcraft_engine::cmd::lists::{moved_index, removed_index};
use serde_json::{Value, json};

use crate::a11y::{self, Tip};
use crate::i18n::{tr, trf, trn};
use crate::icons::{self, Icon};
use crate::list_drag::{ListDrag, move_flags, remove_flags};
use crate::style_picker::{self, StyleSlot};
use crate::theme::{COMPONENT, Tokens, regular, semibold};
use crate::widgets::{self, Edit, FIELD_H, FieldEdit, Lead, PAD, Rel};
use crate::{FigApp, RightTab};

pub(crate) mod effects;
mod inspect;
mod menu;
pub(crate) mod paints;
mod stroke;

pub(crate) use effects::effect_open;
use effects::{effects, grids};
use inspect::inspect;
pub(crate) use inspect::{inspect_section, prop_row};
#[cfg(test)]
pub(crate) use menu::menu_row_width;
#[cfg(test)]
pub(crate) use menu::preview_blend;
pub use menu::{
    blend_menu, context_popup, context_popup_or_keys, menu_check, menu_icon_item, menu_item, menu_item_beside_checks, menu_item_with, menu_popup,
    menu_row,
};
pub(crate) use menu::{block, menu_row_lit, menu_style, row, row_menu, row_rect, submenu};
use paints::{appearance, page_variable_modes, paints, variable_modes};
#[cfg(test)]
pub(crate) use stroke::open_settings as open_stroke_settings;
pub(crate) use stroke::{CAP_ART_W, Settings as StrokeSettings, cap_art, join_label};
pub use stroke::{close_settings as close_stroke_settings, show as show_stroke_settings};

/// Common value of `f` across `ids` (None when mixed or empty).
pub(crate) fn common<T: PartialEq + Clone>(doc: &Document, ids: &[NodeId], f: impl Fn(&Node) -> T) -> Option<T> {
    crate::selection_cache::with_nodes(doc, ids, |it| {
        let mut it = it.flatten();
        let first = f(it.next()?);
        if it.all(|n| f(n) == first) { Some(first) } else { None }
    })
}

impl FigApp {
    /// Set properties on `ids` (one undo step).
    pub fn set_props(&mut self, ids: &[NodeId], props: Value) {
        if ids.is_empty() {
            return;
        }
        self.run("node.set", json!({"ids": ids, "props": props}));
    }

    /// Apply a field edit: scrubs are live previews committed as one step.
    pub fn field(&mut self, ids: &[NodeId], key: &str, edit: Option<FieldEdit>, map: impl Fn(f64) -> Value) {
        if ids.is_empty() {
            return;
        }
        self.field_run(edit, "node.set", |v| json!({"ids": ids, "props": { key: map(v) }}));
    }

    /// [`Self::field`] for a field showing `shown(layer)`: a relative edit of mixed values (`+10`,
    /// `*2`, an arrow key's step, a scrub) goes to each layer from its own value, in one undo step.
    /// `shown` reads a layer's value in the document given (as it was before a scrub).
    pub fn field_of(&mut self, ids: &[NodeId], key: &str, edit: Option<Edit>, shown: impl Fn(&Document, &Node) -> f64, map: impl Fn(f64) -> Value) {
        let (rel, scrub) = match edit {
            Some(Edit::Each(rel)) => (rel, None),
            // A scrub's amount is from where each layer was when it began: the frames before
            // are taken back, so the layers move from their own values again. Back where it began
            // (or not moved sideways) it sets nothing: a setter can change more than the value it
            // reads (a rectangle's largest corner radius set on all four).
            Some(Edit::EachScrub(by, done)) => {
                let _ = self.session.cancel_interaction();
                if by == 0.0 {
                    return;
                }
                (Rel::Add(by), Some(done))
            }
            Some(Edit::All(e)) => return self.field(ids, key, Some(e), map),
            None => return,
        };
        let Ok(doc) = self.session.doc() else { return };
        let mut values: Vec<(NodeId, f64)> = ids.iter().filter_map(|i| Some((*i, rel.apply(shown(doc, doc.node(*i)?))?))).collect();
        if key == "absoluteRotation" {
            // A page angle depends on the parents': turn a selected parent before the layers in it
            // (as `node.set` orders a multi-id call), whatever order the selection is in.
            values.sort_by_key(|(i, _)| doc.ancestors(*i).len());
        }
        if values.is_empty() || self.session.begin_interaction("Edit").is_err() {
            return;
        }
        for (id, v) in values {
            // As with a scrub of one value, what a frame of it can't set is left as it was.
            if let Err(e) = self.session.execute("node.set", &json!({"ids": [id], "props": { key: map(v) }}))
                && scrub.is_none()
            {
                self.failed("node.set", &e);
            }
        }
        // A scrub stays open until it is let go: one undo step for all of it.
        if scrub.is_none_or(|done| done) {
            let _ = self.session.commit_interaction();
        }
    }

    /// Apply a field edit through any command: `params` builds the command's params from the value.
    pub fn field_run(&mut self, edit: Option<FieldEdit>, cmd: &str, params: impl Fn(f64) -> Value) {
        self.field_run_named(edit, "Edit", cmd, params);
    }

    /// Apply a field edit with a specific undo label for scrubs; commit only on release.
    /// Typed edits use `run`; scrub errors are discarded as in `field_run`.
    pub(crate) fn field_run_named(&mut self, edit: Option<FieldEdit>, label: &str, cmd: &str, params: impl Fn(f64) -> Value) {
        match edit {
            Some(FieldEdit::Set(v)) => {
                self.run(cmd, params(v));
            }
            Some(FieldEdit::Scrub(v, done)) => {
                let _ = self.session.begin_interaction(label);
                let _ = self.session.execute(cmd, &params(v));
                if done {
                    let _ = self.session.commit_interaction();
                }
            }
            None => {}
        }
    }
}

/// The Share button's width: as wide as its label needs (longer in some languages).
pub(crate) fn share_width(ui: &Ui) -> f32 {
    let label = ui.painter().layout_no_wrap(tr("Share").to_string(), semibold(11.5), Color32::WHITE);
    (label.size().x + 24.0).max(56.0)
}

/// The Share button in `at` (the right panel's top bar, or a board's top-right pill while its
/// panel is hidden), with the share popover under it.
pub(crate) fn share_button(app: &mut FigApp, ui: &mut Ui, at: Rect) {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(at, ui.scope_id().with("share"), Sense::click()).tip(tr("Share: live session, export"));
    let fill = if resp.hovered() { t.accent_hover } else { t.accent };
    let ink = crate::theme::text_ink(t.tool_foreground, fill);
    let label = ui.painter().layout_no_wrap(tr("Share").to_string(), semibold(11.5), ink);
    ui.painter().rect_filled(at, CornerRadius::same(6), fill);
    ui.painter().rect_stroke(at, CornerRadius::same(6), egui::Stroke::new(1.0, t.accent_edge), egui::StrokeKind::Inside);
    ui.painter().galley(at.center() - label.size() / 2.0, label, ink);
    crate::live::share_popover(app, &resp);
}

/// Draw the right panel: people, present and share controls, Design/Prototype tabs and zoom
/// menu, then route the scroll area to comments, frame presets, design, prototype or inspect.
pub fn right_panel(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    // Motion mode replaces the right panel with the animation inspector.
    if app.ui.motion_open {
        crate::motion::inspector::panel(app, ui, ui.max_rect(), &t);
        return;
    }
    // The panel's edge, drawn here: the frame has no stroke (a stroke counts as margin and would
    // take 1 pt off each side of the panel (240 pt by default)).
    let edge = ui.max_rect();
    app.ui.right_panel_rect = Some(edge);
    // On the side facing the canvas (its right in a mirrored window).
    let x = if app.ui.mirrored { edge.max.x } else { edge.min.x };
    ui.painter().vline(x, edge.y_range(), Stroke::new(1.0, t.border));
    let w = ui.available_width();
    // Top bar: people (you and the others in a live session), present, share.
    let (top, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
    // As wide as its label needs (longer in some languages).
    let sw = share_width(ui);
    let share = Rect::from_min_size(pos2(top.max.x - 14.0 - sw, top.center().y - 16.0), vec2(sw, 32.0));
    share_button(app, ui, share);
    // Play presents; its chevron opens the play menu (present, or preview in a pane).
    let play = Rect::from_min_size(pos2(share.min.x - 50.0, top.center().y - 14.0), vec2(42.0, 28.0));
    let (tri_r, chev_r) =
        (Rect::from_min_max(play.min, pos2(play.max.x - 16.0, play.max.y)), Rect::from_min_max(pos2(play.max.x - 16.0, play.min.y), play.max));
    let present_keys = crate::toolbar::pretty_shortcut(crate::shortcuts::shortcut("proto.present").unwrap_or(""));
    let presp = ui.interact(tri_r, ui.scope_id().with("play"), Sense::click()).tip(format!("{}  {present_keys}", tr("Present")));
    let mresp = ui.interact(chev_r, ui.scope_id().with("play_menu"), Sense::click()).tip(tr("Present or preview"));
    if presp.hovered() || mresp.hovered() {
        ui.painter().rect_filled(play, CornerRadius::same(5), t.hover);
    }
    let present_icon = Rect::from_center_size(play.center() - vec2(7.0, 0.0), vec2(16.0, 16.0));
    icons::paint(ui.painter(), present_icon, Icon::Preview, t.icon);
    icons::paint(ui.painter(), Rect::from_center_size(play.center() + vec2(12.0, 0.0), vec2(10.0, 10.0)), Icon::Chevron, t.icon_secondary);
    let mut people = Rect::from_min_max(pos2(top.min.x + 12.0, top.min.y), pos2(play.min.x - 6.0, top.max.y));
    if !app.ui.narrow && !app.session.doc().is_ok_and(figcraft_engine::board::is_board) {
        let r = Rect::from_center_size(pos2(top.min.x + 20.0, top.center().y), vec2(24.0, 24.0));
        let resp = ui.interact(r, ui.scope_id().with("hide_right"), Sense::click()).tip(tr("Hide right sidebar"));
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        let icon = if app.ui.mirrored { Icon::ChevronLeft } else { Icon::ChevronRight };
        icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(r), icon, t.icon);
        if resp.clicked() {
            app.run("view.rightSidebar", json!({}));
        }
        people.min.x = r.max.x + 8.0;
    }
    crate::live::people_bar(app, ui, people);
    if presp.clicked() {
        app.run("proto.present", json!({}));
    }
    menu_popup(&mresp).width(200.0).show(|ui| {
        if menu_item(ui, tr("Present"), &present_keys) {
            app.run("proto.present", json!({}));
            ui.close();
        }
        let (label, cmd) = if app.ui.preview.is_some() { (tr("Close preview"), "proto.closePreview") } else { (tr("Preview"), "proto.preview") };
        if menu_item(ui, label, "") {
            app.run(cmd, json!({}));
            ui.close();
        }
    });
    // Tabs row.
    let (tabs, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    ui.painter().line_segment([tabs.left_top(), tabs.right_top()], Stroke::new(1.0, t.border));
    let mut x = tabs.min.x + 8.0;
    for (tab, label) in [(RightTab::Design, tr("Design")), (RightTab::Prototype, tr("Prototype"))] {
        let galley = ui.painter().layout_no_wrap(label.into(), semibold(11.0), t.text);
        let r = Rect::from_min_size(pos2(x, tabs.center().y - 12.0), vec2(galley.size().x + 16.0, 24.0));
        let resp = ui.interact(r, ui.scope_id().with(("rtab", label)), Sense::click());
        let active = app.ui.right_tab == tab;
        a11y::tab(&resp, label, active);
        if active {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        ui.painter().galley(pos2(r.min.x + 8.0, r.center().y - galley.size().y / 2.0), galley, if active { t.text } else { t.text_secondary });
        if resp.clicked() {
            if app.ui.right_tab != tab {
                crate::proto_panel::open_editor(ui.ctx(), None);
            }
            app.ui.right_tab = tab;
        }
        x = r.max.x + 2.0;
    }
    // Zoom menu.
    let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0);
    let zr = Rect::from_min_size(pos2(tabs.max.x - 64.0, tabs.center().y - 12.0), vec2(56.0, 24.0));
    let zresp = ui.interact(zr, ui.scope_id().with("zoommenu"), Sense::click());
    // The value is only spelled out while a screen reader reads the tree.
    let value = if a11y::active(&zresp.ctx) { format!("{}%", (zoom * 100.0).round()) } else { String::new() };
    a11y::combo(&zresp, tr("Zoom"), &value, a11y::menu_open(&zresp));
    if zresp.hovered() {
        ui.painter().rect_filled(zr, CornerRadius::same(5), t.hover);
    }
    ui.painter().text(pos2(zr.min.x + 6.0, zr.center().y), Align2::LEFT_CENTER, format!("{}%", (zoom * 100.0).round()), regular(11.0), t.text);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(zr.max.x - 9.0, zr.center().y), vec2(10.0, 10.0)), Icon::Chevron, t.icon_secondary);
    menu_popup(&zresp).width(200.0).show(|ui| {
        for (label, cmd) in [
            (tr("Zoom in"), "view.zoomIn"),
            (tr("Zoom out"), "view.zoomOut"),
            (tr("Zoom to fit"), "view.zoomFit"),
            (tr("Zoom to 50%"), "view.zoom50"),
            (tr("Zoom to 100%"), "view.zoom100"),
            (tr("Zoom to 200%"), "view.zoom200"),
            (tr("Zoom to selection"), "view.zoomSelection"),
            (tr("Zoom to selection or fit"), "view.zoomSelectionOrFit"),
        ] {
            if menu_item(ui, label, crate::shortcuts::shortcut(cmd).unwrap_or("")) {
                app.run(cmd, json!({}));
                ui.close();
            }
        }
        ui.separator();
        let Ok(v) = app.session.ds().map(|d| d.view.clone()) else { return };
        for (label, scale) in [(tr("Pixel preview 1x"), 1u8), (tr("Pixel preview 2x"), 2)] {
            let on = v.pixel_preview && v.pixel_scale == scale;
            if menu_check(ui, on, label, "") {
                app.run("view.pixelPreview", json!({"on": !on, "scale": scale}));
                ui.close();
            }
        }
        let toggles: [(&str, &str, bool); 5] = [
            (tr("Pixel grid"), "view.pixelGrid", v.pixel_grid),
            (tr("Snap to pixel grid"), "view.snapPixel", v.snap_pixel),
            (tr("Layout grids"), "view.layoutGrids", v.layout_grids),
            (tr("Rulers"), "view.rulers", v.rulers),
            (tr("Outlines"), "view.outlines", v.outlines),
        ];
        for (label, cmd, on) in toggles {
            if menu_check(ui, on, label, crate::shortcuts::shortcut(cmd).unwrap_or("")) {
                app.run(cmd, json!({}));
                ui.close();
            }
        }
    });
    ui.painter().line_segment([tabs.left_bottom(), tabs.right_bottom()], Stroke::new(1.0, t.border));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        if app.session.tool.tool == figcraft_engine::ToolId::Comment {
            crate::comments::panel(app, ui);
            ui.add_space(80.0);
            return;
        }
        match app.ui.right_tab {
            // The Frame tool shows the frame presets.
            RightTab::Design if app.session.tool.tool == figcraft_engine::ToolId::Frame => crate::frame_presets::panel(app, ui),
            RightTab::Design => design(app, ui),
            RightTab::Prototype => crate::proto_panel::prototype(app, ui),
            RightTab::Inspect => inspect(app, ui),
        }
        ui.add_space(80.0);
        a11y::scroll_focus(&mut app.ui.nav, ui);
    });
}

/// Whether the widget with the keyboard is a field drawn inside `panel`.
fn field_focused_in(ctx: &egui::Context, panel: Rect) -> bool {
    a11y::field_focused(ctx) && ctx.memory(|m| m.focused()).and_then(|f| ctx.read_response(f)).is_some_and(|r| panel.intersects(r.rect))
}

/// The layers the Design panel shows: the selection, except while one of its fields has the
/// keyboard and for the pass after, when it shows the layers that field was edited for (while
/// they are still there). A field commits when it lets go, and the click that takes the keyboard
/// may select another layer first (a layers panel row draws before this panel): the field's text
/// still goes to the layers it was typed for, not into the ones just selected.
fn design_selection(app: &mut FigApp, ctx: &egui::Context) -> Vec<NodeId> {
    let pass = ctx.cumulative_pass_nr();
    let focused = app.ui.right_panel_rect.is_some_and(|panel| field_focused_in(ctx, panel));
    let Ok(ds) = app.session.ds() else { return Vec::new() };
    let held = app.ui.field_selection.as_ref().filter(|(at, ids)| at + 1 >= pass && !ids.is_empty() && ids.iter().all(|&n| ds.doc.node(n).is_some()));
    let sel = held.map_or_else(|| ds.selection.clone(), |(_, ids)| ids.clone());
    if focused {
        app.ui.field_selection = Some((pass, sel.clone()));
    }
    sel
}

fn design(app: &mut FigApp, ui: &mut Ui) {
    let sel = design_selection(app, ui.ctx());
    let Ok(ds) = app.session.ds() else { return };
    // The panel shows the document itself, not a live text preview over it.
    let doc = ds.text_preview.clone().unwrap_or_else(|| ds.doc.clone());
    // While a gesture only moves the selection, nothing the sections show changes but where it
    // is: they show the document it started from, so what they keep stays kept (#1571).
    let shown = crate::selection_cache::moved(ds).filter(|_| ds.text_preview.is_none()).map_or_else(|| doc.clone(), |(b, _)| b);
    let vector_edit = ds.vector_edit.clone();
    if sel.is_empty() {
        if app.session.tool.tool == figcraft_engine::ToolId::Scale {
            crate::scale_panel::note_no_selection(ui);
        }
        page_section(app, ui, &doc);
        return;
    }
    crate::selection_cache::show(&shown, &sel);
    header(app, ui, &shown, &sel);
    widgets::separator(ui);
    if crate::mind_outline::section(app, ui, &shown, &sel) {
        widgets::separator(ui);
    }
    if crate::markdown_panel::section(app, ui, &shown, &sel) {
        widgets::separator(ui);
    }
    // Editing a vector with points selected, the points' fields stand in for the layer's position
    // and dimensions.
    let points_selected = vector_edit.as_ref().is_some_and(|ve| !ve.vertices.is_empty() || !ve.segments.is_empty());
    let vector_edit_none = vector_edit.is_none();
    match vector_edit {
        Some(ve) => crate::vector_panel::points(app, ui, &shown, &ve),
        None => {
            crate::section_panel::section(app, ui, &shown, &sel);
            if app.session.tool.tool == figcraft_engine::ToolId::Scale {
                crate::scale_panel::section(app, ui, &shown, &sel);
                widgets::separator(ui);
            }
            position(app, ui, &doc, &shown, &sel);
        }
    }
    widgets::separator(ui);
    if !points_selected {
        crate::layout_panel::layout_section(app, ui, &shown, &sel);
        widgets::separator(ui);
    }
    if vector_edit_none && arc_section(app, ui, &shown, &sel) || points_section(app, ui, &shown, &sel) {
        widgets::separator(ui);
    }
    appearance(app, ui, &shown, &sel);
    widgets::separator(ui);
    if variable_modes(app, ui, &shown, &sel) {
        widgets::separator(ui);
    }
    if crate::selection_cache::with_nodes(&shown, &sel, |it| it.flatten().any(|n| matches!(n.kind, NodeKind::Text(_)))) {
        crate::typography::typography(app, ui, &shown, &sel);
        widgets::separator(ui);
    }
    paints(app, ui, &shown, &sel, true, None);
    widgets::separator(ui);
    paints(app, ui, &shown, &sel, false, None);
    widgets::separator(ui);
    effects(app, ui, &shown, &sel);
    widgets::separator(ui);
    crate::selection_colors::section(app, ui, &shown, &sel);
    if crate::selection_cache::every(&shown, &sel, |n| n.kind.is_frame_like()) {
        grids(app, ui, &shown, &sel);
        widgets::separator(ui);
    }
    crate::export_panel::section(app, ui, &shown, &sel);
}

/// Draw the page section: background and colour profile, local variables/styles, and the
/// page export section.
fn page_section(app: &mut FigApp, ui: &mut Ui, doc: &Document) {
    let Ok(page) = app.session.page() else { return };
    let bg = match doc.node(page).map(|n| &n.kind) {
        Some(NodeKind::Page { background, .. }) => *background,
        _ => figcraft_color::Color::DEFAULT_PAGE,
    };
    widgets::section_header(ui, tr("Page"), &[], false);
    // The new colour and, from a scrub, whether the scrub is over (live edits stay one undo step).
    let mut new_color: Option<(figcraft_color::Color, Option<bool>)> = None;
    // The colour variable the background follows in the page's mode (#2343), as a fill shows one.
    let bound = crate::variable_ui::bound_name(doc, &[page], "background");
    row(ui, 32.0, |ui| {
        let p = Paint::solid(bg);
        let mut hex_area = None;
        let (sw, opacity) =
            widgets::paint_field(ui, Id::unique("pagebg_swatch"), Id::unique("pagebg_a"), &p, ui.available_width(), |child, text_r| {
                if let Some(name) = &bound {
                    if crate::variable_ui::paint_chip(app, child, &[page], "background", name, text_r, Id::unique("pagebg_bound")) {
                        crate::variable_ui::open(child, &[page], "background", VariableType::Color, text_r.left_bottom());
                    }
                    return;
                }
                hex_area = Some(text_r);
                // A typed colour keeps the page's opacity unless it carries one: 4 or 8 hex digits
                // (`FF000080`; `FF0000FF` asks for opaque).
                if let Some(h) = widgets::text_field_inline(child, Id::unique("pagebg"), &bg.to_hex(), text_r.shrink2(vec2(0.0, 4.0)), regular(11.0))
                    && let Some(c) = figcraft_color::Color::from_hex_or_name(&h)
                {
                    let digits = h.trim().trim_start_matches('#');
                    let carries_alpha = matches!(digits.len(), 4 | 8) && digits.chars().all(|ch| ch.is_ascii_hexdigit());
                    new_color = Some((if carries_alpha { c } else { c.with_alpha(bg.a) }, None));
                }
            });
        if let Some(area) = hex_area {
            crate::variable_ui::bind_button(ui, area, &[page], "background", VariableType::Color);
        }
        app.picker_control(crate::colorpicker::PickerTarget::PageBackground, &sw);
        // The opacity: a field like every other opacity field, not a label (#1748).
        let alpha = |v: f64| bg.with_alpha((v / 100.0).clamp(0.0, 1.0) as f32);
        match opacity {
            Some(FieldEdit::Set(v)) => new_color = Some((alpha(v), None)),
            Some(FieldEdit::Scrub(v, done)) => new_color = Some((alpha(v), Some(done))),
            None => {}
        }
    });
    if let Some((c, scrub)) = new_color {
        let p = json!({"color": c.to_css_hex()});
        match scrub {
            None => {
                app.run("page.setBackground", p);
            }
            Some(done) => {
                let _ = app.session.begin_interaction("Page background");
                let _ = app.session.execute("page.setBackground", &p);
                if done {
                    let _ = app.session.commit_interaction();
                }
            }
        }
    }
    widgets::separator(ui);
    if page_variable_modes(app, ui, doc, page) {
        widgets::separator(ui);
    }
    widgets::section_header(ui, tr("Color profile"), &[], false);
    row(ui, 32.0, |ui| {
        let resp = widgets::dropdown(ui, doc.color_profile.label(), 140.0, None);
        menu_popup(&resp).show(|ui| {
            for p in figcraft_color::ColorProfile::ALL {
                if menu_item(ui, p.label(), "") {
                    if p != doc.color_profile {
                        app.ui.color_profile = Some(p);
                    }
                    ui.close();
                }
            }
        });
    });
    widgets::separator(ui);
    // Local variables & styles.
    let vars = doc.variables.variables.iter().filter(|v| !figcraft_engine::library::is_remote_variable(doc, &v.id)).count();
    widgets::section_header(ui, tr("Local variables"), &[], vars == 0);
    row(ui, 32.0, |ui| {
        let r = widgets::dropdown(ui, &trf("Open variables ({count})", &[("count", &vars)]), 200.0, Some(Icon::Variable));
        if r.clicked() {
            app.ui.preferences = false;
            app.ui.palette = None;
            app.ui.variables.get_or_insert_with(Default::default);
        }
    });
    widgets::separator(ui);
    widgets::section_header(ui, tr("Local styles"), &[], figcraft_engine::library::local_styles(doc).next().is_none());
    crate::style_picker::local_styles(app, ui, doc);
    widgets::separator(ui);
    widgets::section_header(ui, tr("Check designs"), &[], false);
    row(ui, 32.0, |ui| {
        if widgets::button(ui, tr("Find hard-coded values"), false, true).clicked() {
            crate::check_designs::open(app);
        }
    });
    widgets::separator(ui);
    crate::export_panel::page_section(app, ui, doc, page);
}

/// One component or component set selected: it goes by its name, after its icon, in the header;
/// its type shows on hover (#2347).
fn named_component<'a>(doc: &'a Document, sel: &[NodeId]) -> Option<(&'a Node, Icon)> {
    let [id] = sel else { return None };
    let n = doc.node(*id)?;
    match n.kind {
        NodeKind::Component { .. } => Some((n, Icon::Component)),
        NodeKind::ComponentSet { .. } => Some((n, Icon::ComponentSet)),
        _ => None,
    }
}

/// The header label's hover: a component's type (and its name when cut short), else the whole
/// label when cut short.
fn label_hover(resp: egui::Response, named: Option<&Node>, shown: &str, label: &str) -> egui::Response {
    match named {
        Some(n) if shown != label => resp.on_hover_text(format!("{} · {label}", tr(n.kind.label()))),
        Some(n) => resp.on_hover_text(tr(n.kind.label())),
        None if shown != label => resp.on_hover_text(label),
        None => resp,
    }
}

/// The header's name: the named component or set, else the selection's type ("Frame", "Frames"),
/// else Mixed.
fn header_label(doc: &Document, sel: &[NodeId], named: Option<(&Node, Icon)>) -> String {
    if let Some((n, _)) = named {
        return n.name.clone();
    }
    match common(doc, sel, |n| n.kind.label()) {
        Some(l) if sel.len() == 1 => tr(l).to_string(),
        // The plural ("Frames") is a key of its own.
        Some(l) => tr(&format!("{l}s")).to_string(),
        None => tr("Mixed").into(),
    }
}

/// Draw the selection header: type name (or Mixed), frame/group conversion, orientation
/// swap and frame presets, component/mask/boolean quick actions, and instance details.
fn header(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    let t = Tokens::get(ui.ctx());
    let named = named_component(doc, sel);
    let label = header_label(doc, sel, named);
    // One or several frames: the presets resize them all.
    let is_frame = !sel.is_empty() && crate::selection_cache::every(doc, sel, |n| matches!(n.kind, NodeKind::Frame));
    // Frames and groups convert into each other from the type menu.
    let is_group = !sel.is_empty() && crate::selection_cache::every(doc, sel, |n| matches!(n.kind, NodeKind::Group));
    let kind_items = |app: &mut FigApp, ui: &mut Ui, frame: bool| {
        for (to_frame, label, cmd) in [(true, tr("Frame"), "object.convertToFrame"), (false, tr("Group"), "object.convertToGroup")] {
            if menu_check(ui, to_frame == frame, label, "") {
                if to_frame != frame {
                    app.run(cmd, json!({"ids": sel}));
                }
                ui.close();
            }
        }
    };
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    // Laid out left to right, then mirrored inside the header in a right-to-left window.
    let rtl = widgets::rtl(ui);
    let flip = |rect: Rect| widgets::flip_rect(rtl, r, rect);
    // Keep the type menu and frame actions together. A short label must not leave
    // the orientation icon floating in the middle of the header.
    // The handoff icon also fits beside the frame controls at the panel minimum.
    // A name keeps clear of the three quick actions on the right.
    let max_label_width = match (is_frame, sel.len(), named) {
        (true, 1, _) => (w - 202.0).clamp(40.0, 120.0),
        // Several frames omit the two resize buttons and status icon, but have a wider component button.
        (true, _, _) => (w - 134.0).clamp(40.0, 120.0),
        (_, _, Some(_)) => (w - 132.0).clamp(40.0, 200.0),
        _ => 92.0,
    };
    let elided = is_frame || is_group || named.is_some();
    let shown = if elided { widgets::elide_font(ui, &label, max_label_width, semibold(13.0)) } else { label.clone() };
    let text_width = || ui.painter().layout_no_wrap(shown.clone(), semibold(13.0), t.text).size().x;
    let label_width = match named {
        Some(_) => text_width() + 38.0,
        None if elided => text_width() + 28.0,
        None => 120.0,
    };
    let lr_ltr = Rect::from_min_size(pos2(r.min.x + 8.0, r.center().y - 12.0), vec2(label_width, 24.0));
    let lr = flip(lr_ltr);
    let resp = ui.interact(lr, ui.scope_id().with("typedd"), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(lr, CornerRadius::same(5), t.hover);
    }
    let resp = label_hover(resp, named.map(|(n, _)| n), &shown, &label);
    // The component icon at the label's start, the text after it: from the right when mirrored.
    let fx = |x: f32| widgets::flip_x(rtl, lr, x);
    let text_x = match named {
        Some((_, icon)) => {
            icons::paint(ui.painter(), Rect::from_center_size(pos2(fx(lr.min.x + 14.0), lr.center().y), vec2(14.0, 14.0)), icon, COMPONENT);
            lr.min.x + 26.0
        }
        None => lr.min.x + 8.0,
    };
    let align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    let label_rect = ui.painter().text(pos2(fx(text_x), lr.center().y), align, &shown, semibold(13.0), t.text);
    if is_frame || is_group {
        let chevron_x = if rtl { label_rect.left() - 8.0 } else { label_rect.right() + 8.0 };
        icons::paint(ui.painter(), Rect::from_center_size(pos2(chevron_x, lr.center().y), vec2(10.0, 10.0)), Icon::Chevron, t.icon_secondary);
    }
    if is_group {
        menu_popup(&resp).width(180.0).show(|ui| kind_items(app, ui, false));
    }
    if is_frame && sel.len() == 1 {
        let sr_ltr = Rect::from_min_size(pos2(lr_ltr.max.x + 2.0, r.center().y - 12.0), vec2(24.0, 24.0));
        let sr = flip(sr_ltr);
        let sresp = ui.interact(sr, ui.scope_id().with("swap_orient"), Sense::click()).tip(tr("Swap orientation"));
        if sresp.hovered() {
            ui.painter().rect_filled(sr, CornerRadius::same(5), t.hover);
        }
        icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(sr), Icon::Rotate, t.icon);
        if sresp.clicked() {
            app.run("frame.swapOrientation", json!({"ids": sel}));
        }
        let fit_ltr = sr_ltr.translate(vec2(26.0, 0.0));
        let fit_r = flip(fit_ltr);
        let fit_tip = crate::shortcuts::tip(tr("Fit to contents"), "object.resizeToFit");
        if widgets::icon_button_at(ui, ui.scope_id().with("frame_fit_contents"), fit_r, Icon::FitContents, fit_tip) {
            app.run("object.resizeToFit", json!({"ids": sel}));
        }
        if figcraft_engine::devinspect::has_status(doc, sel[0]) {
            crate::section_panel::status_icon(app, ui, doc, sel, flip(fit_ltr.translate(vec2(26.0, 0.0))));
        }
    }
    if is_frame {
        let search_id = ui.scope_id().with("frame_preset_search");
        let query_id = search_id.with("query");
        let focus_id = search_id.with("focus");
        // Opening the menu starts a new search, typed into straight away.
        if resp.clicked() {
            ui.data_mut(|d| {
                d.remove::<String>(query_id);
                d.insert_temp(focus_id, true);
            });
        }
        // A click into the search field keeps the menu open; its rows close it themselves.
        let menu = menu_popup(&resp).width(260.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        menu.show(|ui| {
            kind_items(app, ui, true);
            ui.separator();
            let mut query: String = ui.data(|d| d.get_temp(query_id)).unwrap_or_default();
            let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), FIELD_H), Sense::hover());
            let search = widgets::search_box(ui, field, search_id, &mut query, tr("Search presets"));
            a11y::text(&search, tr("Search presets"), &query);
            // Asked for until the field has it: the menu's first, measuring pass can't take it.
            if ui.data(|d| d.get_temp::<bool>(focus_id)).is_some() {
                if search.has_focus() {
                    ui.data_mut(|d| d.remove::<bool>(focus_id));
                } else {
                    search.request_focus();
                }
            }
            ui.data_mut(|d| d.insert_temp(query_id, query.clone()));
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                let mut cat = "";
                let found = figcraft_engine::cmd::create::FRAME_PRESETS
                    .iter()
                    .filter(|(c, name, pw, ph)| crate::frame_presets::preset_matches(&query, c, name, *pw, *ph));
                for (c, name, pw, ph) in found {
                    if *c != cat {
                        cat = c;
                        ui.label(egui::RichText::new(tr(c)).font(semibold(11.0)).color(t.text_secondary));
                    }
                    if menu_item(ui, name, &format!("{}×{}", pw, ph)) {
                        app.set_props(sel, json!({"width": pw, "height": ph}));
                        ui.close();
                    }
                }
                if cat.is_empty() {
                    let message = tr("No matching presets");
                    let row = ui.label(egui::RichText::new(message).font(regular(11.0)).color(t.text_tertiary));
                    a11y::announce(&row, message);
                }
            });
        });
        a11y::menu_button(&resp, &label, a11y::menu_open(&resp));
    }
    // Quick actions on the right.
    let mut x = r.max.x - 8.0;
    let (mask_label, mask_cmd) = mask_action(doc, sel);
    let actions = [
        (Icon::Component, tr("Create component"), "component.create"),
        (Icon::Mask, mask_label, mask_cmd),
        (Icon::Union, tr("Boolean groups"), "bool.union"),
    ];
    // Layers in boolean groups, or one boolean group: the operation they use (checked in the menu).
    let current = figcraft_engine::booleans::shown_op(doc, sel);
    // A component or component set already selected has nothing to create (#892).
    let can_create = figcraft_engine::cmd::component::can_create(doc, sel);
    for (icon, label, cmd) in actions.into_iter().rev().filter(|a| a.2 != "component.create" || can_create) {
        // With several layers the component button is a dropdown: a small chevron sits beside its icon.
        let dropdown = cmd == "component.create" && sel.len() > 1;
        let bw = if dropdown { 34.0 } else { 24.0 };
        let br = flip(Rect::from_min_size(pos2(x - bw, r.center().y - 12.0), vec2(bw, 24.0)));
        // The release mask label already names its key (see `mask_action`).
        let tip = if matches!(cmd, "bool.union" | "object.releaseMask") { label } else { crate::shortcuts::tip(label, cmd) };
        let bresp = ui.interact(br, ui.scope_id().with(("qa", cmd)), Sense::click()).tip(tip);
        quick_action_state(ui, &bresp, cmd, tip);
        // The boolean button shows the operation in use.
        let icon = match (cmd, current) {
            ("bool.union", Some(op)) => crate::layers::op_icon(op),
            _ => icon,
        };
        icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(br), icon, t.icon);
        if dropdown {
            icons::paint(ui.painter(), Rect::from_center_size(pos2(br.max.x - 6.0, br.center().y), vec2(8.0, 8.0)), Icon::Chevron, t.icon_secondary);
        }
        if cmd == "bool.union" {
            menu_popup(&bresp).width(180.0).show(|ui| {
                for (op, c) in [
                    (BoolOp::Union, "bool.union"),
                    (BoolOp::Subtract, "bool.subtract"),
                    (BoolOp::Intersect, "bool.intersect"),
                    (BoolOp::Exclude, "bool.exclude"),
                ] {
                    // Each entry leads with its operation's icon (the result it previews).
                    let key = crate::shortcuts::shortcut(c).unwrap_or("");
                    let icon = crate::layers::op_icon(op);
                    let picked = menu_icon_item(ui, Some(icon), current.map(|cur| cur == op), tr(op.label()), key);
                    if picked {
                        app.run(c, json!({}));
                        ui.close();
                    }
                }
                // Several layers: the top one can cut each of the others on its own (#3046).
                if sel.len() > 1 {
                    for (op, c, english) in [
                        (BoolOp::Subtract, "bool.subtractEach", "Subtract top layer from each"),
                        (BoolOp::Intersect, "bool.intersectEach", "Intersect each with top layer"),
                    ] {
                        let label = crate::i18n::command(c, english);
                        if menu_icon_item(ui, Some(crate::layers::op_icon(op)), None, &label, "") {
                            app.run(c, json!({}));
                            ui.close();
                        }
                    }
                }
                let key = crate::shortcuts::shortcut("vector.flatten").unwrap_or("");
                let flatten = menu_icon_item(ui, None, None, tr("Flatten"), key);
                if flatten {
                    app.run("vector.flatten", json!({}));
                    ui.close();
                }
            });
        } else if cmd == "component.create" && sel.len() > 1 {
            // Several layers: the button opens a menu, as Figma's does (#2088). One layer keeps the plain click.
            let create = crate::i18n::command("component.create", "Create component");
            let multiple = crate::i18n::command("component.createMultiple", "Create multiple components");
            let set = crate::i18n::command("component.createSet", "Create component set");
            // Like the layers menu, leave out what the selection can't use.
            let can_set = figcraft_engine::cmd::component::can_create_set(doc, sel);
            let mut entries = vec![("component.create", &create)];
            // One component per layer: left out when one of them already is a component (#892).
            if figcraft_engine::cmd::component::can_create_multiple(doc, sel) {
                entries.push(("component.createMultiple", &multiple));
            }
            if can_set {
                entries.push(("component.createSet", &set));
            }
            // Wide enough for the longest translated label (the rows grow with it, the menu never clips).
            let widest = entries
                .iter()
                .map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), regular(11.5), Color32::PLACEHOLDER).size().x)
                .fold(0.0f32, f32::max);
            menu_popup(&bresp).width(menu::menu_row_width(widest, 0.0).ceil().max(160.0)).show(|ui| {
                for (c, label) in &entries {
                    let key = crate::shortcuts::shortcut(c).unwrap_or("");
                    if menu_item(ui, label, key) {
                        app.run(c, json!({}));
                        ui.close();
                    }
                }
            });
        } else if bresp.clicked() {
            app.run(cmd, json!({}));
        }
        x -= bw + 2.0;
    }
    crate::component_panel::instance_section(app, ui, doc, sel);
}

/// The mask quick action's label and command: Use as mask, or Release mask when every selected
/// layer is a mask already (#3234). The release label names the Use as mask key, which takes
/// the masks off too when they are all that is selected.
fn mask_action(doc: &Document, sel: &[NodeId]) -> (&'static str, &'static str) {
    if !figcraft_engine::cmd::structure::releases_mask(doc, sel) {
        return (tr("Use as mask"), "object.mask");
    }
    // The command's own label: the catalog's, so static (it ends in no "…" to add).
    let label = match crate::i18n::command("object.releaseMask", "Release mask") {
        std::borrow::Cow::Borrowed(s) => s,
        std::borrow::Cow::Owned(_) => "Release mask",
    };
    (crate::shortcuts::tip(label, "object.mask"), "object.releaseMask")
}

/// A quick action's background: filled while it is on (Release mask), else on hover. The mask
/// button is a toggle for screen readers too, pressed while it releases.
fn quick_action_state(ui: &Ui, resp: &egui::Response, cmd: &str, tip: &str) {
    let t = Tokens::get(ui.ctx());
    let on = cmd == "object.releaseMask";
    if on || cmd == "object.mask" {
        crate::a11y::toggle(resp, tip, on);
    }
    if on {
        ui.painter().rect_filled(resp.rect, CornerRadius::same(5), t.pressed);
    } else if resp.hovered() {
        ui.painter().rect_filled(resp.rect, CornerRadius::same(5), t.hover);
    }
}

/// Whether a selected layer is an instance or in one, and whether one is inside an instance (not
/// the instance itself): the Design panel asks every frame, kept while the document and the
/// selection stay the same ([`crate::selection_cache`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InInstance {
    pub any: bool,
    pub nested: bool,
}

pub(crate) fn in_instance(ctx: &egui::Context, doc: &Arc<Document>, sel: &[NodeId]) -> InInstance {
    use figcraft_engine::components::{inside_instance, owning_instance};
    crate::selection_cache::cached(ctx, "in instance", doc, sel, &[], || InInstance {
        any: sel.iter().any(|i| owning_instance(doc, *i).is_some()),
        nested: sel.iter().any(|i| inside_instance(doc, *i)),
    })
}

/// The Position section: its values from `doc`, what doesn't change with where the layers are from
/// `shown` (the panel's document, see `design`).
fn position(app: &mut FigApp, ui: &mut Ui, doc: &Arc<Document>, shown: &Arc<Document>, sel: &[NodeId]) {
    widgets::section_header(ui, tr("Position"), &[], false);
    // Layers inside an instance take their place and constraints from the main component.
    let nested = in_instance(ui.ctx(), shown, sel).nested;
    ui.add_enabled_ui(!nested, |ui| position_fields(app, ui, doc, sel))
        .response
        .on_disabled_hover_text(tr("Layers in an instance take their position from the main component"));
    ui.add_space(8.0);
}

/// What the position fields show of the selection (`None`: mixed), kept like [`in_instance`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PositionValues {
    pub can_align: bool,
    /// Align is off because the one selected layer is placed by its auto layout frame.
    pub align_blocked: bool,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub rot: Option<f64>,
    /// Every selected layer is in an auto layout frame, and whether they ignore its layout.
    pub parent_al: bool,
    pub absolute: Option<bool>,
    /// Every selected layer is in a frame that places it by constraints, and those constraints.
    pub in_frame: bool,
    pub constraints: SelConstraints,
}

/// The selection's constraints, each axis on its own (`None`: mixed on that axis), so layers that
/// differ only vertically still show, and add to, their common horizontal constraint.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) struct SelConstraints {
    pub horizontal: Option<figcraft_doc::HConstraint>,
    pub vertical: Option<figcraft_doc::VConstraint>,
}

/// What the X field shows of a layer (in its frame's space: groups have none of their own); a
/// relative edit of mixed values starts from it.
fn x_of(doc: &Document, n: &Node) -> f64 {
    (doc.frame_relative(n.id).as_coeffs()[4] * 100.0).round() / 100.0
}

fn y_of(doc: &Document, n: &Node) -> f64 {
    (doc.frame_relative(n.id).as_coeffs()[5] * 100.0).round() / 100.0
}

/// The layer's rotation on the page (its own angle plus its parents'), what the field shows.
fn rot_of(doc: &Document, n: &Node) -> f64 {
    (figcraft_geom::rotation_degrees(doc.world_transform(n.id)) * 100.0).round() / 100.0
}

pub(crate) fn position_values(ctx: &egui::Context, doc: &Arc<Document>, sel: &[NodeId]) -> PositionValues {
    let parent = |n: &Node| n.parent.and_then(|p| doc.node(p));
    crate::selection_cache::cached(ctx, "position", doc, sel, &[], || PositionValues {
        can_align: figcraft_engine::cmd::arrange::can_align(doc, sel),
        align_blocked: figcraft_engine::cmd::arrange::align_blocked_by_auto_layout(doc, sel),
        x: common(doc, sel, |n| x_of(doc, n)),
        y: common(doc, sel, |n| y_of(doc, n)),
        rot: common(doc, sel, |n| rot_of(doc, n)),
        parent_al: sel.iter().all(|i| doc.node(*i).and_then(parent).is_some_and(|p| p.layout.is_some())),
        absolute: common(doc, sel, |n| n.child_layout.absolute),
        // Constraints: children of frames without auto layout, or ignoring it.
        in_frame: sel.iter().all(|i| {
            doc.node(*i).is_some_and(|n| parent(n).is_some_and(|p| p.kind.is_frame_like() && (p.layout.is_none() || n.child_layout.absolute)))
        }),
        constraints: SelConstraints {
            horizontal: common(doc, sel, |n| n.constraints.horizontal),
            vertical: common(doc, sel, |n| n.constraints.vertical),
        },
    })
}

/// Whether the Design panel offers Tidy up for `sel`: three or more layers forming a row, a column
/// or a full grid, none in an auto layout flow (`can_tidy`).
pub(crate) fn tidy_available(ctx: &egui::Context, doc: &Arc<Document>, sel: &[NodeId]) -> bool {
    crate::selection_cache::cached(ctx, "tidy", doc, sel, &[], || figcraft_engine::tidy::can_tidy(doc, sel))
}

/// Draw alignment and distribution, X/Y and rotation with flip/rotate controls, the
/// absolute-position toggle and frame constraints.
fn position_fields(app: &mut FigApp, ui: &mut Ui, doc: &Arc<Document>, sel: &[NodeId]) {
    let pv = position_values(ui.ctx(), doc, sel);
    let col = widgets::col_width(ui.available_width());
    align_row(app, ui, AlignTarget::Layers(sel), pv.can_align, pv.align_blocked, col);
    position_row(app, ui, sel, &pv, col);
    rotation_row(app, ui, sel, pv.rot, col);
    if pv.in_frame {
        constraints_row(app, ui, sel, pv.constraints);
    }
}

/// What the alignment row acts on.
#[derive(Clone, Copy)]
pub enum AlignTarget<'a> {
    /// These layers (distribution and tidy up from three).
    Layers(&'a [NodeId]),
    /// The selected points in vector edit mode, this many of them (distribution from three, no
    /// tidy up).
    Points(usize),
}

/// Alignment, and distribution and tidy up for three or more layers (or the selected points).
pub fn align_row(app: &mut FigApp, ui: &mut Ui, target: AlignTarget, can_align: bool, blocked: bool, col: f32) {
    let (ids, count, points) = match target {
        AlignTarget::Layers(sel) => (sel.to_vec(), sel.len(), false),
        AlignTarget::Points(n) => (vec![], n, true),
    };
    // Points take the commands with no ids: they act on the selected points.
    let params = || if points { json!({}) } else { json!({"ids": ids}) };
    widgets::sublabels(ui, tr("Alignment"), None);
    row(ui, 32.0, |ui| {
        let cmds = ["align.left", "align.hcenter", "align.right", "align.top", "align.vcenter", "align.bottom"];
        let tip = crate::shortcuts::tip;
        let items = [
            (Icon::AlignLeft, tip(tr("Align left"), cmds[0])),
            (Icon::AlignHCenter, tip(tr("Align horizontal centers"), cmds[1])),
            (Icon::AlignRight, tip(tr("Align right"), cmds[2])),
            (Icon::AlignTop, tip(tr("Align top"), cmds[3])),
            (Icon::AlignVCenter, tip(tr("Align vertical centers"), cmds[4])),
            (Icon::AlignBottom, tip(tr("Align bottom"), cmds[5])),
        ];
        let w = col / 3.0;
        let picked = ui.add_enabled_ui(can_align, |ui| {
            let h = widgets::segmented(ui, &items[..3], None, w);
            let v = widgets::segmented(ui, &items[3..], None, w).map(|i| i + 3);
            h.or(v)
        });
        let why = if blocked {
            tr("A layer in an auto layout frame is placed by its frame")
        } else {
            tr("A layer on its own aligns to its frame: select more layers, or one in a frame")
        };
        picked.response.on_disabled_hover_text(why);
        if let Some(i) = picked.inner {
            // Shift aligns each layer to its own parent frame.
            let mut p = params();
            if !points && ui.input(|i| i.modifiers.shift) {
                p["perParent"] = json!(true);
            }
            app.run(cmds[i], p);
        }
        if count > 2 {
            let more = icons::button(ui, Icon::DistributeH, 24.0, false, tr("Distribute and tidy"));
            menu_popup(&more).show(|ui| {
                let can_tidy = !points && app.session.ds().is_ok_and(|ds| tidy_available(ui.ctx(), &ds.doc, &ids));
                let tidy = (tr("Tidy up"), "arrange.tidy", can_tidy);
                let entries = [
                    (tr("Distribute horizontal spacing"), "distribute.horizontal", true),
                    (tr("Distribute vertical spacing"), "distribute.vertical", true),
                ];
                // Points have no tidy up.
                for (l, c, on) in entries.into_iter().chain((!points).then_some(tidy)) {
                    let item = ui.add_enabled_ui(on, |ui| menu_item(ui, l, crate::shortcuts::shortcut(c).unwrap_or("")));
                    if !on {
                        item.response
                            .on_disabled_hover_text(tr("Select a row, a column or a full grid of three or more layers, outside an auto layout flow"));
                    }
                    if item.inner {
                        app.run(c, params());
                        ui.close();
                    }
                }
            });
        }
    });
}

/// X and Y, and the absolute-position toggle for children of auto layout frames.
fn position_row(app: &mut FigApp, ui: &mut Ui, sel: &[NodeId], pv: &PositionValues, col: f32) {
    let ids = sel.to_vec();
    widgets::sublabels(ui, tr("Position"), None);
    row(ui, 32.0, |ui| {
        let e = widgets::number_field_mixed(ui, Id::unique("pos_x"), Lead::Text("X"), pv.x, "", col, 1.0);
        app.field_of(&ids, "x", e, x_of, |v| json!(v));
        let e = widgets::number_field_mixed(ui, Id::unique("pos_y"), Lead::Text("Y"), pv.y, "", col, 1.0);
        app.field_of(&ids, "y", e, y_of, |v| json!(v));
        // Children of auto layout frames can ignore the layout (absolute position).
        if pv.parent_al {
            let on = pv.absolute.unwrap_or(false);
            if icons::button(
                ui,
                Icon::AbsolutePosition,
                24.0,
                on,
                if on { tr("Use auto layout") } else { tr("Ignore auto layout (absolute position)") },
            )
            .clicked()
            {
                app.set_props(&ids, json!({"absolute": !on}));
            }
        }
    });
}

/// Rotation, with the rotate and flip buttons.
fn rotation_row(app: &mut FigApp, ui: &mut Ui, sel: &[NodeId], rot: Option<f64>, col: f32) {
    let ids = sel.to_vec();
    widgets::sublabels(ui, tr("Rotation"), None);
    row(ui, 32.0, |ui| {
        let e = widgets::number_field_mixed(ui, Id::unique("pos_rot"), Lead::Icon(Icon::Angle, tr("Rotation")), rot, "°", col, 1.0);
        app.field_of(&ids, "absoluteRotation", e, rot_of, |v| json!(v));
        let items = [
            (Icon::Rotate, tr("Rotate 90° right")),
            (Icon::FlipH, crate::shortcuts::tip(tr("Flip horizontal"), "object.flipH")),
            (Icon::FlipV, crate::shortcuts::tip(tr("Flip vertical"), "object.flipV")),
        ];
        if let Some(i) = widgets::segmented(ui, &items, None, col / 3.0) {
            app.run(["object.rotateRight", "object.flipH", "object.flipV"][i], json!({"ids": ids}));
        }
    });
}

/// One part of the constraints square: an edge's bar, or a centre line of the inner square.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pin {
    Left,
    Right,
    Top,
    Bottom,
    /// The inner square's horizontal line: centred left to right.
    HCenter,
    /// The inner square's vertical line: centred top to bottom.
    VCenter,
}

impl Pin {
    pub(crate) const ALL: [Pin; 6] = [Pin::Left, Pin::Right, Pin::Top, Pin::Bottom, Pin::HCenter, Pin::VCenter];

    /// Its name, translated: the constraint it sets.
    fn name(self) -> &'static str {
        match self {
            Pin::Left => tr("Left"),
            Pin::Right => tr("Right"),
            Pin::Top => tr("Top"),
            Pin::Bottom => tr("Bottom"),
            Pin::HCenter => tr("Horizontal center"),
            Pin::VCenter => tr("Vertical center"),
        }
    }

    /// Whether constraints `c` light this part: a mixed axis and scale light none of that axis's
    /// parts (its dropdown says which).
    pub(crate) fn lit(self, c: SelConstraints) -> bool {
        use figcraft_doc::{HConstraint as H, VConstraint as V};
        match self {
            Pin::Left => matches!(c.horizontal, Some(H::Left | H::LeftRight)),
            Pin::Right => matches!(c.horizontal, Some(H::Right | H::LeftRight)),
            Pin::Top => matches!(c.vertical, Some(V::Top | V::TopBottom)),
            Pin::Bottom => matches!(c.vertical, Some(V::Bottom | V::TopBottom)),
            Pin::HCenter => c.horizontal == Some(H::Center),
            Pin::VCenter => c.vertical == Some(V::Center),
        }
    }

    /// The constraint a click on this part sets, as `node.set`'s `constraints` takes it. A click
    /// pins its side; with Shift it adds or takes away that side, keeping the opposite one (both
    /// sides pinned stretch with the frame). `c` is the selection's constraints.
    pub(crate) fn click(self, c: SelConstraints, shift: bool) -> Value {
        use figcraft_doc::{HConstraint as H, VConstraint as V};
        let (h, v) = (c.horizontal, c.vertical);
        match self {
            Pin::Left | Pin::Right => {
                let (this, other) = if self == Pin::Left { ("left", "right") } else { ("right", "left") };
                let other_on = matches!((self, h), (Pin::Left, Some(H::Right)) | (Pin::Right, Some(H::Left)));
                let value = match h {
                    Some(H::LeftRight) if shift => other,
                    _ if shift && other_on => "leftRight",
                    _ => this,
                };
                json!({"horizontal": value})
            }
            Pin::Top | Pin::Bottom => {
                let (this, other) = if self == Pin::Top { ("top", "bottom") } else { ("bottom", "top") };
                let other_on = matches!((self, v), (Pin::Top, Some(V::Bottom)) | (Pin::Bottom, Some(V::Top)));
                let value = match v {
                    Some(V::TopBottom) if shift => other,
                    _ if shift && other_on => "topBottom",
                    _ => this,
                };
                json!({"vertical": value})
            }
            Pin::HCenter => json!({"horizontal": "center"}),
            Pin::VCenter => json!({"vertical": "center"}),
        }
    }
}

/// The side of the constraints square: as tall as its two stacked dropdowns.
const PIN_SQUARE: f32 = 2.0 * FIELD_H + 8.0;

/// The constraints square: an inner square with a bar from each of its sides to the outer edge
/// and a centre line each way, lit where the selection is pinned. A click (or Enter on the focused
/// part) sets that constraint; Shift adds or takes away a side.
fn pin_square(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], c: SelConstraints) {
    let t = Tokens::get(ui.ctx());
    let (outer, _) = ui.allocate_exact_size(vec2(PIN_SQUARE, PIN_SQUARE), Sense::hover());
    ui.painter().rect_filled(outer, CornerRadius::same(5), t.field);
    let center = outer.center();
    let inner = Rect::from_center_size(center, vec2(PIN_SQUARE * 0.36, PIN_SQUARE * 0.36));
    ui.painter().rect_stroke(inner, CornerRadius::same(2), Stroke::new(1.0, t.icon_secondary), egui::StrokeKind::Inside);
    let (inset, band) = (4.0, 4.0);
    for pin in Pin::ALL {
        // What the part reaches over (its pointer target) and the line drawn in it.
        let (target, from, to) = match pin {
            Pin::Left => (
                Rect::from_x_y_ranges(outer.min.x..=inner.min.x, inner.y_range()),
                pos2(outer.min.x + inset, center.y),
                pos2(inner.min.x - inset, center.y),
            ),
            Pin::Right => (
                Rect::from_x_y_ranges(inner.max.x..=outer.max.x, inner.y_range()),
                pos2(inner.max.x + inset, center.y),
                pos2(outer.max.x - inset, center.y),
            ),
            Pin::Top => (
                Rect::from_x_y_ranges(inner.x_range(), outer.min.y..=inner.min.y),
                pos2(center.x, outer.min.y + inset),
                pos2(center.x, inner.min.y - inset),
            ),
            Pin::Bottom => (
                Rect::from_x_y_ranges(inner.x_range(), inner.max.y..=outer.max.y),
                pos2(center.x, inner.max.y + inset),
                pos2(center.x, outer.max.y - inset),
            ),
            Pin::HCenter => (
                Rect::from_x_y_ranges(inner.x_range(), center.y - band..=center.y + band),
                pos2(inner.min.x + inset, center.y),
                pos2(inner.max.x - inset, center.y),
            ),
            Pin::VCenter => (
                Rect::from_x_y_ranges(center.x - band..=center.x + band, inner.y_range()),
                pos2(center.x, inner.min.y + inset),
                pos2(center.x, inner.max.y - inset),
            ),
        };
        let resp = ui.interact(target, Id::unique(("pin_square", pin)), Sense::click());
        let on = pin.lit(c);
        let name = pin.name();
        a11y::toggle(&resp, name, on);
        let stroke = if on {
            Stroke::new(2.0, crate::theme::accent_mark(&t, t.field))
        } else if resp.hovered() || resp.has_focus() {
            Stroke::new(2.0, t.text)
        } else {
            Stroke::new(1.0, t.icon_secondary)
        };
        ui.painter().line_segment([from, to], stroke);
        // The part the keyboard is on shows a ring of its own, lit or not, inside the square (the
        // shared ring round its target would cover its neighbours).
        if resp.has_focus() && a11y::keyboard(ui.ctx()) {
            let ring = Rect::from_two_pos(from, to).expand(3.0).intersect(outer.shrink(1.0));
            ui.painter().rect_stroke(ring, CornerRadius::same(3), Stroke::new(1.5, t.focus), egui::StrokeKind::Outside);
            a11y::own_focus(&resp);
        }
        let resp = resp.on_hover_text(name);
        if resp.clicked() {
            let shift = ui.input(|i| i.modifiers.shift);
            app.set_props(ids, json!({"constraints": pin.click(c, shift)}));
        }
    }
}

/// The horizontal and vertical constraints of children of frames without auto layout: the
/// constraints square, with the two dropdowns stacked beside it.
fn constraints_row(app: &mut FigApp, ui: &mut Ui, sel: &[NodeId], c: SelConstraints) {
    let ids = sel.to_vec();
    widgets::sublabels(ui, tr("Constraints"), None);
    block(ui, PIN_SQUARE + 12.0, 6.0, |ui| {
        pin_square(app, ui, &ids, c);
        ui.vertical(|ui| constraint_dropdowns(app, ui, &ids, c));
    });
}

/// The horizontal and vertical constraint dropdowns, stacked, ending where the panel's fields do.
fn constraint_dropdowns(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], c: SelConstraints) {
    let col = (ui.available_width() - 32.0).max(40.0);
    let h = c.horizontal.map(|h| format!("{h:?}")).unwrap_or_else(|| "Mixed".into());
    let resp = widgets::dropdown(ui, tr(&pretty(&h)), col, None);
    menu_popup(&resp).show(|ui| {
        for (l, v) in
            [(tr("Left"), "left"), (tr("Right"), "right"), (tr("Left & right"), "leftRight"), (tr("Center"), "center"), (tr("Scale"), "scale")]
        {
            if menu_item(ui, l, "") {
                app.set_props(ids, json!({"constraints": {"horizontal": v}}));
                ui.close();
            }
        }
    });
    ui.add_space(8.0);
    let v = c.vertical.map(|v| format!("{v:?}")).unwrap_or_else(|| "Mixed".into());
    let resp = widgets::dropdown(ui, tr(&pretty(&v)), col, None);
    menu_popup(&resp).show(|ui| {
        for (l, val) in
            [(tr("Top"), "top"), (tr("Bottom"), "bottom"), (tr("Top & bottom"), "topBottom"), (tr("Center"), "center"), (tr("Scale"), "scale")]
        {
            if menu_item(ui, l, "") {
                app.set_props(ids, json!({"constraints": {"vertical": val}}));
                ui.close();
            }
        }
    });
}

/// The selected ellipses' arc: Start (degrees), Sweep (a share of a full turn, negative running
/// the other way) and Ratio (the inner radius), the same values the canvas arc handles drag
/// (`node.set`'s `arcStart` / `arcSweep` / `arcInner`; bindable to number variables, sweep and
/// ratio ones holding percentages). Returns whether it showed.
fn arc_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) -> bool {
    let arcs: Vec<(f64, f64, f64)> = crate::selection_cache::with_nodes(doc, sel, |it| {
        it.flatten()
            .filter_map(|n| match n.kind {
                NodeKind::Ellipse { start, sweep, inner } => Some((start, sweep, inner)),
                _ => None,
            })
            .collect()
    });
    if arcs.is_empty() || arcs.len() != sel.len() {
        return false;
    }
    let ids = sel.to_vec();
    let same = |f: &dyn Fn(&(f64, f64, f64)) -> f64| -> Option<f64> {
        let v = (f(arcs.first()?) * 100.0).round() / 100.0;
        arcs.iter().all(|a| ((f(a) * 100.0).round() / 100.0 - v).abs() < 1e-9).then_some(v)
    };
    let start = same(&|a| a.0.to_degrees().rem_euclid(360.0));
    let sweep = same(&|a| a.1 / std::f64::consts::TAU * 100.0);
    let ratio = same(&|a| a.2 * 100.0);
    widgets::section_header(ui, tr("Arc"), &[], false);
    let col = widgets::col_width(ui.available_width());
    let field = |app: &mut FigApp, ui: &mut Ui, key: &str, icon: Icon, name: &str, value: Option<f64>, suffix: &str| {
        crate::variable_ui::number_field(app, ui, &ids, key, Id::unique(("arc", key)), Lead::Icon(icon, name), value, suffix, col)
    };
    widgets::sublabels(ui, tr("Start"), Some(tr("Sweep")));
    row(ui, 32.0, |ui| {
        let e = field(app, ui, "arcStart", Icon::ArcStart, tr("Arc start"), start, "°");
        app.field(&ids, "arcStart", e, |v| json!(v));
        let e = field(app, ui, "arcSweep", Icon::ArcSweep, tr("Arc sweep"), sweep, "%");
        app.field(&ids, "arcSweep", e, |v| json!(v.clamp(-100.0, 100.0) * 3.6));
    });
    widgets::sublabels(ui, tr("Ratio"), None);
    row(ui, 32.0, |ui| {
        let e = field(app, ui, "arcInner", Icon::ArcRatio, tr("Arc ratio"), ratio, "%");
        app.field(&ids, "arcInner", e, |v| json!((v / 100.0).clamp(0.0, 0.99)));
    });
    ui.add_space(8.0);
    true
}

/// The selected polygons' and stars' point count (3 to 60 on stars), and the stars' ratio (the
/// inner radius as a share of the outer one), as `node.set`'s `pointCount` / `innerRadius`.
/// Returns whether it showed.
fn points_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) -> bool {
    let shapes: Vec<(u32, Option<f64>)> = crate::selection_cache::with_nodes(doc, sel, |it| {
        it.flatten()
            .filter_map(|n| match n.kind {
                NodeKind::Polygon { count } => Some((count, None)),
                NodeKind::Star { count, inner_ratio } => Some((count, Some(inner_ratio))),
                _ => None,
            })
            .collect()
    });
    if shapes.is_empty() || shapes.len() != sel.len() {
        return false;
    }
    let ids = sel.to_vec();
    let count = shapes.first().map(|s| s.0).filter(|c| shapes.iter().all(|s| s.0 == *c)).map(f64::from);
    let stars: Vec<f64> = shapes.iter().filter_map(|s| s.1).collect();
    let ratio = stars.first().map(|r| (r * 1000.0).round() / 10.0).filter(|r| stars.iter().all(|x| ((x * 1000.0).round() / 10.0 - r).abs() < 1e-9));
    let all_stars = stars.len() == shapes.len();
    widgets::section_header(ui, tr(if all_stars { "Star" } else { "Polygon" }), &[], false);
    let col = widgets::col_width(ui.available_width());
    widgets::sublabels(ui, tr("Count"), all_stars.then_some(tr("Ratio")));
    row(ui, 32.0, |ui| {
        let e = widgets::number_field(ui, Id::unique("pts_count"), Lead::Icon(Icon::Polygon, tr("Count")), count, "", col, 1.0);
        app.field(&ids, "pointCount", e, |v| json!(v.round().clamp(3.0, 120.0)));
        if all_stars {
            let e = widgets::number_field(ui, Id::unique("pts_ratio"), Lead::Icon(Icon::Star, tr("Ratio")), ratio, "%", col, 1.0);
            app.field(&ids, "innerRadius", e, |v| json!((v / 100.0).clamp(0.001, 1.0)));
        }
    });
    ui.add_space(8.0);
    true
}

/// Constraint names as shown (English keys, translated at display).
fn pretty(s: &str) -> String {
    match s {
        "LeftRight" => "Left & right".into(),
        "TopBottom" => "Top & bottom".into(),
        other => other.to_string(),
    }
}
