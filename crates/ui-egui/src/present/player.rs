use super::chrome::{BarAction, layer_at, paint_menu_chevron};
use super::device::{device_body, device_glass};
use super::draw::draw;
use super::input::{InputMode, input};
use super::layout::{Chrome, Layout, hotspots, layout};
use super::navigate::next_delay;
use super::transition::lerp;
use super::{
    Action, Align2, Arc, Color32, CornerRadius, Device, Icon, NodeId, NodeKind, PresentScale, Presenter, Rect, Sense, Stroke, StrokeKind, Tip,
    Tokens, Trigger, Ui, icons, pos2, regular, semibold, tr, tr_noop, vec2,
};
use crate::controls::EditorUi as _;

/// One frame of the player in `rect`: the top bar, then the prototype (on its device) below.
/// Returns what the bar asked for (restarting is done here).
pub(super) fn player(p: &mut Presenter, ui: &mut Ui, rect: Rect, now: f64, chrome: Chrome) -> Option<BarAction> {
    let ctx = ui.ctx().clone();
    p.clock = now;
    // Fit, panning and scrolling measure the timelines' frame of this clock.
    p.step_timelines();
    // Hide UI (the full-window presenter only): no bar, the prototype takes the whole window.
    let hidden = p.view.hide_ui && !chrome.pane;
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), if hidden { 0.0 } else { chrome.bar_h }));
    let area = Rect::from_min_max(pos2(rect.min.x, bar.max.y), pos2(rect.max.x - chrome.covered_right, rect.max.y));
    let bg = crate::theme::doc_c32(ui.ctx(), p.doc.as_ref().map(|d| p.settings(d)).unwrap_or_default().background);
    let r = chrome.round;
    ui.painter().rect_filled(area, CornerRadius { nw: 0, ne: 0, sw: r, se: r }, bg);
    // A menu open as the frame began (the bar's Options or flows, or any other) takes this frame's
    // click and keys: a click outside it, or Escape, only closes it.
    let menu_open = egui::Popup::is_any_open(&ctx);
    let action = if hidden { None } else { top_bar(p, ui, bar, now, chrome) };
    if action == Some(BarAction::Restart) {
        p.restart(p.start, now);
    }
    if p.doc.as_ref().is_none_or(|d| !d.contains(p.current)) {
        // Controller buttons pressed with no frame to show are dropped, as they are while a link
        // notice shows.
        super::input::drop_pads(p);
        if !chrome.pane {
            return Some(BarAction::Close);
        }
        ui.painter().text(area.center(), Align2::CENTER_CENTER, tr("Select a frame to preview it"), regular(12.0), Color32::from_gray(170));
        return action;
    }
    // Scroll animation (Scroll to).
    if let Some(sa) = &p.scroll_anim {
        let raw = ((now - sa.start) / sa.dur.max(1e-3)).clamp(0.0, 1.0);
        let e = sa.easing.eval(raw);
        for (f, from, to) in &sa.frames {
            p.scroll.insert(*f, (lerp(from.0, to.0, e), lerp(from.1, to.1, e)));
        }
        p.rev += 1;
        if raw >= 1.0 {
            p.scroll_anim = None;
        }
        ctx.request_repaint();
    }
    // Scrolling that carries on after the input let go (repaints only while it moves).
    if p.step_fling(now) {
        ctx.request_repaint();
    }
    let resp = ui.interact(area, ui.scope_id().with("present_area"), Sense::click_and_drag());
    let over = resp.contains_pointer();
    // Not in the full presenter's comment mode, where a click places a comment.
    let clicks = !p.view.comments || chrome.pane;
    let mut focused = None;
    if let Some(l) = layout(p, area, chrome, ctx.pixels_per_point()) {
        // The pane only takes the keyboard while the pointer is over it or one of its hotspots has
        // the keyboard. While a link notice shows the prototype takes neither keys nor the pointer
        // (Escape there cancels the notice). Nor while a widget's field is typed in.
        let keys = chrome.keys && p.link_notice.is_none() && p.field_edit.is_none() && !menu_open && (!chrome.pane || over || hotspot_focused(&ctx));
        let (root, place, clip) = l.active(p.current);
        let hot = hotspots(&l.disp, root, &place, clip);
        let mut activate = None;
        if clicks {
            (activate, focused) = hotspot_controls(p, ui, &l, &hot, area, p.link_notice.is_none() && !menu_open);
        }
        input(
            p,
            &ctx,
            &l,
            InputMode { over_area: over && p.link_notice.is_none() && !menu_open, clicks, keys_on: keys, pane: chrome.pane, now, activate, hot },
        );
    } else {
        super::input::drop_pads(p);
    }
    let Some(l) = layout(p, area, chrome, ctx.pixels_per_point()) else { return action };
    p.shown = Some((p.current, l.place, l.clip.intersect(area)));
    let painter = ui.painter_at(area);
    let body = l.device.zip(l.color);
    if l.device.is_some() {
        if let Some((d, c)) = body {
            device_body(&painter, d.name, l.screen, l.landscape, c);
        }
        painter.rect_filled(l.screen, CornerRadius::ZERO, bg);
    }
    draw(p, &painter, &ctx, &l, now);
    if crate::a11y::active(&ctx) {
        alt_texts(ui, &l, p.current, painter.clip_rect());
    }
    if p.view.inspect && !chrome.pane {
        inspect_hover(p, &painter, &ctx, &l, area);
    }
    // (Not once the activated hotspot left its screen.)
    if let Some((root, r)) = focused
        && l.active(p.current).0 == root
    {
        outline(&painter, l.active(p.current).2, r, Tokens::get(&ctx).focus);
    }
    if let Some((d, _)) = body {
        device_glass(&painter, d.name, l.screen, l.landscape);
    }
    // A paint-only marker: the prototype keeps receiving hover, drag and activation.
    if p.view.laser_pointer
        && !chrome.pane
        && over
        && !menu_open
        && p.link_notice.is_none()
        && p.field_edit.is_none()
        && let Some(at) = ctx.pointer_hover_pos().filter(|at| l.screen.contains(*at))
    {
        let marker = painter.with_clip_rect(l.screen);
        let accent = Tokens::get(&ctx).accent;
        marker.circle_stroke(at, 10.0, Stroke::new(5.0, crate::theme::ink_on(accent)));
        marker.circle_stroke(at, 10.0, Stroke::new(2.5, accent));
        marker.circle_filled(at, 3.0, accent);
    }
    field_editor(p, ui, &l);
    // Timers: wake up for the soonest pending "after delay" of the layer that can fire it (they
    // wait while a transition plays, which draws every frame anyway).
    if p.anim.is_none()
        && let Some((_, due)) = next_delay(p, &l.disp, l.active(p.current).0, now)
    {
        crate::repaint_in(&ctx, due.min(60.0));
    }
    // And for the next frame of a Motion timeline playing.
    if let Some(due) = p.next_timeline_frame() {
        crate::repaint_in(&ctx, due);
    }
    // And for the soonest mouse trigger waiting out its delay.
    if let Some(due) = p.waiting.iter().map(|w| w.due - now).reduce(f64::min) {
        crate::repaint_in(&ctx, due.clamp(0.0, 60.0));
    }
    // And for the soonest key/gamepad press a held key is waiting out the hold time of.
    if let Some((.., due)) = super::input::next_hold(p, &l.disp, l.active(p.current).0, now) {
        crate::repaint_in(&ctx, due.clamp(0.0, 60.0));
    }
    // And at once for keys and controller buttons still waiting their turn (one interaction
    // fires a frame), so they play without further input.
    if !p.key_queue.is_empty() {
        ctx.request_repaint();
    }
    action
}

/// The text box over the widget field being typed in: its placeholder while it's empty, no more
/// characters than its `maxLength`, and in a single-line field one line, which Enter ends. Ending
/// it (Enter there, or a click elsewhere) hands the value to the widget; Escape drops it.
fn field_editor(p: &mut Presenter, ui: &mut Ui, l: &Layout) {
    let (root, place, clip) = l.active(p.current);
    let Some(layer) = p.field_edit.as_ref().map(|e| e.layer) else { return };
    let id = ui.make_persistent_id(("present_field", layer));
    // A field no longer on the screen shown (the prototype went to another frame, or an overlay
    // opened over it or closed with it) ends its typing, as a click elsewhere does.
    let shown = layer == root || l.disp.is_ancestor(root, layer);
    let (Some(b), Some(n)) = (l.disp.world_bounds(layer).filter(|_| shown), l.disp.node(layer)) else {
        ui.memory_mut(|m| m.surrender_focus(id));
        p.end_field_edit();
        return;
    };
    let Some(e) = p.field_edit.as_mut() else { return };
    // Escape cancels the edit here, before the presenter would end on it.
    if e.had_focus && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        ui.memory_mut(|m| m.surrender_focus(id));
        p.field_edit = None;
        return;
    }
    // Line endings are made one character (a single line's a space) before the box counts them
    // against its limit, as the canvas counts them.
    if e.had_focus {
        let single = e.options.single_line;
        ui.input_mut(|i| {
            for ev in &mut i.events {
                if let egui::Event::Paste(t) | egui::Event::Text(t) = ev
                    && t.contains('\r')
                {
                    *t = t.replace("\r\n", "\n").replace('\r', "\n");
                }
                if let egui::Event::Paste(t) | egui::Event::Text(t) = ev
                    && single
                    && t.contains('\n')
                {
                    *t = t.replace('\n', " ");
                }
            }
        });
    }
    let size = (n.kind.text().map_or(14.0, |t| t.style.font_size) * place.scale).clamp(6.0, 96.0) as f32;
    let rect = place.rect(b);
    let rect = Rect::from_min_size(rect.min, vec2(rect.width().max(size * 8.0), rect.height().max(size * 1.5))).intersect(clip);
    let o = &e.options;
    let edit = if o.single_line { egui::TextEdit::singleline(&mut e.value) } else { egui::TextEdit::multiline(&mut e.value) };
    let resp = ui.put(
        rect,
        edit.id(id).font(egui::FontId::proportional(size)).hint_text(o.placeholder.as_str()).char_limit(o.max_chars()).desired_width(rect.width()),
    );
    crate::a11y::text(&resp, &n.name, &e.value);
    if std::mem::take(&mut e.focus) {
        resp.request_focus();
    }
    e.had_focus = resp.has_focus();
    // Whatever else brought a line break into one line (the platform's own input) is a space.
    if o.single_line && e.value.contains(['\n', '\r']) {
        e.value = o.fit(&e.value, usize::MAX);
    }
    if resp.lost_focus() {
        p.end_field_edit();
    }
}

/// Screen readers read each image shown on the screen (the top overlay, else the frame) by its alt
/// text, or without one by its layer's name ([`crate::a11y::image_alts`]), within the player's own
/// area (`shown_area`: a device bigger than it).
fn alt_texts(ui: &Ui, l: &Layout, current: figcraft_doc::NodeId, shown_area: Rect) {
    let (root, place, clip) = l.active(current);
    crate::a11y::image_alts(ui, &l.disp, root, clip.intersect(shown_area), true, |b| place.rect(b));
}

/// How far the inspected layer's outline, halo included, reaches outside it.
const INSPECT_HALO: f32 = 3.5;

/// Inspecting: the layer under the pointer becomes the inspected one; it is outlined.
fn inspect_hover(p: &mut Presenter, painter: &egui::Painter, ctx: &egui::Context, l: &Layout, area: Rect) {
    let (root, place, clip) = l.active(p.current);
    if let Some(q) = ctx.pointer_hover_pos().filter(|q| area.contains(*q) && clip.contains(*q))
        && let Some(id) = layer_at(&l.disp, root, &place, q)
    {
        p.inspected = Some(id);
    }
    if let Some(id) = p.inspected.filter(|id| *id == root || l.disp.is_ancestor(root, *id))
        && let Some(b) = l.disp.world_bounds(id)
    {
        let t = Tokens::get(ctx);
        outline(painter, clip, place.rect(b), crate::theme::accent_over(&t, t.canvas));
    }
}

/// Outlines `whole` on the screen `clip` in `mark`. A rectangle reaching the screen's edges is
/// outlined inside them, where the outline still shows; one too thin for that (a line along an
/// edge) keeps its own bounds, clipped to the screen.
fn outline(painter: &egui::Painter, clip: Rect, whole: Rect, mark: Color32) {
    let inset = whole.intersect(clip.shrink(INSPECT_HALO));
    let r = if inset.is_positive() { inset } else { whole };
    let clipped = painter.with_clip_rect(clip);
    // A contrasting halo outside the line keeps it visible over any colour the prototype has.
    clipped.rect_stroke(r, CornerRadius::ZERO, Stroke::new(INSPECT_HALO, crate::theme::ink_on(mark)), StrokeKind::Outside);
    clipped.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.5, mark), StrokeKind::Outside);
}

/// The shown screen's click hotspots (`hot`: the top overlay's, else the frame's) as controls the
/// keyboard and screen readers reach, in [`reading_order`], within the player's area: a click that
/// navigates or opens a link is a link, any other a button, named by its layer. Hidden layers have
/// no hotspots. Tab moves through them, and Enter or Space on the focused one, or a screen reader's
/// click on any, activates it (`active`: the prototype takes clicks now). Returns the hotspot
/// activated, and the screen and place of the focused one.
fn hotspot_controls(
    p: &Presenter,
    ui: &mut Ui,
    l: &Layout,
    hot: &[(NodeId, Rect)],
    shown_area: Rect,
    active: bool,
) -> (Option<NodeId>, Option<(NodeId, Rect)>) {
    let (mut activated, mut focused) = (None, None);
    if hot.is_empty() {
        return (activated, focused);
    }
    let root = l.active(p.current).0;
    // The order the designer gave the layers, before the player raised fixed ones.
    let order = reading_order(p.design.as_ref().unwrap_or(&l.disp), root);
    let mut controls: Vec<(NodeId, Rect)> = hot.iter().map(|&(id, r)| (id, r.intersect(shown_area))).filter(|(_, r)| r.is_positive()).collect();
    controls.sort_by_key(|(id, _)| order.get(id).copied().unwrap_or(usize::MAX));
    for (id, r) in controls {
        let Some(n) = l.disp.node(id) else { continue };
        let Some(it) = n.interactions.iter().find(|it| it.trigger == Trigger::OnClick) else { continue };
        let resp = ui.interact(r, ui.scope_id().with(("present_hotspot", id)), Sense::focusable_noninteractive());
        // Named as the Layers panel names it: an unnamed layer by its kind.
        let name = if n.name.is_empty() { tr(n.kind.label()) } else { &n.name };
        if it.actions.iter().any(|a| matches!(a, Action::Navigate { .. } | Action::OpenUrl { .. })) {
            crate::a11y::link(&resp, name);
        } else {
            crate::a11y::named_button(&resp, name);
        }
        ui.ctx().accesskit_node_builder(resp.id, |b| b.add_action(egui::accesskit::Action::Click));
        let clicked = ui.input(|i| i.has_accesskit_action_request(resp.id, egui::accesskit::Action::Click));
        if resp.has_focus() {
            focused = Some((root, r));
            ui.data_mut(|d| d.insert_temp(hotspot_focus_key(), resp.id));
            // The arrows stay the prototype's: they don't move the keyboard on.
            let arrows = egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: false };
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, arrows));
        }
        let keyed =
            || ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) || i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
        if active && (clicked || (resp.has_focus() && keyed())) {
            activated = Some(id);
        }
    }
    (activated, focused)
}

/// Where the player keeps the hotspot control that last had the keyboard.
fn hotspot_focus_key() -> egui::Id {
    egui::Id::unique("present_hotspot_focus")
}

/// Whether one of the player's hotspot controls has the keyboard: the prototype keeps its keys then.
pub(super) fn hotspot_focused(ctx: &egui::Context) -> bool {
    let hotspot = ctx.data(|d| d.get_temp::<egui::Id>(hotspot_focus_key()));
    hotspot.is_some() && ctx.memory(|m| m.focused()) == hotspot
}

/// Whether a control other than the canvas and the player's hotspots has the keyboard (a comment
/// being typed, a focused button): the prototype's keys stay off then.
pub(super) fn typing_elsewhere(ctx: &egui::Context) -> bool {
    crate::a11y::field_focused(ctx) && !hotspot_focused(ctx)
}

/// Where each layer of `root` comes when screen readers and Tab go through it: as the Layers panel
/// lists them, the top of the stack first, except that an auto-layout frame's layers follow its
/// layout (top to bottom, left to right; a grid's by the cells they take, row by row).
fn reading_order(doc: &figcraft_doc::Document, root: NodeId) -> std::collections::HashMap<NodeId, usize> {
    let mut order = std::collections::HashMap::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        order.insert(id, order.len());
        let Some(n) = doc.node(id) else { continue };
        let kids: Vec<NodeId> = match &n.layout {
            Some(al) if al.mode == figcraft_doc::LayoutMode::Grid => {
                let (cells, _) = figcraft_layout::grid_place(doc, al, &figcraft_layout::flow_children(doc, id));
                let mut kids = n.children.clone();
                // Layers out of the grid (absolute ones) after its cells.
                kids.sort_by_key(|c| cells.iter().find(|g| g.id == *c).map_or((usize::MAX, 0), |g| (g.row, g.column)));
                kids
            }
            Some(_) => n.children.clone(),
            None => n.children.iter().rev().copied().collect(),
        };
        // Pushed last to first visited.
        stack.extend(kids.into_iter().rev());
    }
    order
}

/// The bar above the prototype: the flow picker and the frame's name on the left, the buttons on
/// the right (text on the dark full-window bar, icons in the pane, which follows the theme).
/// The room the full presenter's bar keeps for the flow picker and the frame's name before its
/// buttons turn to icons.
const BAR_LEFT_MIN: f32 = 160.0;

fn top_bar(p: &mut Presenter, ui: &mut Ui, bar: Rect, now: f64, chrome: Chrome) -> Option<BarAction> {
    let t = Tokens::get(ui.ctx());
    let (fill, text, dim, hover) = (t.panel, t.text, t.text_secondary, t.hover);
    let r = chrome.round;
    ui.painter().rect_filled(bar, CornerRadius { nw: r, ne: r, sw: 0, se: 0 }, fill);
    if chrome.pane {
        ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0, t.border));
    }
    let source_key = p.source.as_ref().map_or(0, |s| Arc::as_ptr(s) as usize);
    if !chrome.pane && p.bar_thumb.as_ref().is_none_or(|(id, source, _)| *id != p.current || *source != source_key) {
        p.bar_thumb =
            p.source.as_ref().and_then(|d| crate::assets_panel::thumbnail(ui.ctx(), d, p.current, 38.0)).map(|tex| (p.current, source_key, tex));
    }
    let doc = p.doc.as_ref()?;
    let name = doc.node(p.current).map(|n| n.name.clone()).unwrap_or_default();
    let flows = match doc.page_of(p.start).and_then(|pg| doc.node(pg)).map(|n| &n.kind) {
        Some(NodeKind::Page { flows, .. }) => flows.clone(),
        _ => vec![],
    };
    let settings = p.settings(doc);
    let device = settings.device();
    let mut action = None;
    // Right: the buttons, right to left (English labels key their ids; shown translated).
    let buttons: &[(BarAction, &str, Icon)] = if chrome.pane {
        &[
            (BarAction::Close, tr_noop("Close preview"), Icon::Close),
            (BarAction::Present, tr_noop("Present"), Icon::Play),
            (BarAction::Restart, tr_noop("Restart"), Icon::Reset),
            (BarAction::Follow, tr_noop("Follow on the canvas"), Icon::Frame),
        ]
    } else if chrome.view_only {
        // Nothing to close to, and nothing that changes the file.
        &[
            (BarAction::Restart, tr_noop("Restart"), Icon::Reset),
            (BarAction::Options, tr_noop("Options"), Icon::Dots),
            (BarAction::Inspect, tr_noop("Inspect"), Icon::Code),
        ]
    } else {
        &[
            (BarAction::Close, tr_noop("Close"), Icon::Close),
            (BarAction::Restart, tr_noop("Restart"), Icon::Reset),
            (BarAction::Options, tr_noop("Options"), Icon::Dots),
            (BarAction::Comments, tr_noop("Comments"), Icon::Comment),
            (BarAction::Inspect, tr_noop("Inspect"), Icon::Code),
        ]
    };
    // The pane's pop-out button sits next to Close (where the build can open another window); the
    // full presenter has it in its Options menu.
    let pop = chrome.pop.filter(|_| chrome.pane).map(|windowed| {
        let label = if windowed { tr_noop("Return preview to the editor") } else { tr_noop("Open preview in a new window") };
        (BarAction::PopOut, label, if windowed { Icon::PopIn } else { Icon::PopOut })
    });
    let split = buttons.len().min(1);
    let text_w = |label: &str| ui.painter().layout_no_wrap(tr(label).to_string(), regular(11.5), text).size().x + 16.0;
    // A narrow window shows the buttons as icons (named by their tips), keeping room for the name.
    let icons_only = chrome.pane || buttons.iter().map(|b| text_w(b.1) + 4.0).sum::<f32>() > bar.width() - BAR_LEFT_MIN;
    let mut x = bar.max.x - if chrome.pane { 6.0 } else { 8.0 };
    for (act, label, icon) in buttons[..split].iter().copied().chain(pop).chain(buttons[split..].iter().copied()) {
        let shown = tr(label);
        let w = if icons_only { 24.0 } else { text_w(label) };
        let br = Rect::from_min_size(pos2(x - w, bar.center().y - 12.0), vec2(w, 24.0));
        x = br.min.x - if icons_only { 2.0 } else { 4.0 };
        let mut resp = ui.interact(br, ui.scope_id().with(("pbar", label)), Sense::click());
        if icons_only {
            resp = resp.tip(shown);
        }
        let on = (act == BarAction::Comments && p.view.comments)
            || (act == BarAction::Inspect && p.view.inspect)
            || (act == BarAction::Follow && chrome.follow);
        if act == BarAction::Follow {
            resp = resp.tip(tr("Select and show each screen the prototype reaches on the canvas"));
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, shown));
        }
        if on {
            crate::theme::accent_box(ui.painter(), &t, br, CornerRadius::same(5), t.accent);
        } else if resp.hovered() {
            ui.painter().rect_filled(br, CornerRadius::same(5), hover);
        }
        if act == BarAction::Comments {
            resp = resp.tip(tr("Show comments (Shift+C)"));
        }
        if act == BarAction::Inspect {
            resp = resp.tip(tr("Inspect the layer under the pointer: size, colours, typography"));
        }
        if icons_only {
            icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(br), icon, if on { t.accent_on } else { t.icon });
        } else {
            ui.painter().text(br.center(), Align2::CENTER_CENTER, shown, regular(11.5), if on { t.accent_on } else { text });
        }
        if act == BarAction::Options {
            let pop_out = chrome.pop == Some(false);
            let menu = crate::right::menu_popup(&resp)
                .width(220.0)
                .show(|ui| options_menu(p, ui, device, settings.responsive, !chrome.view_only, pop_out, now));
            crate::a11y::menu_button(&resp, shown, crate::a11y::menu_open(&resp));
            action = action.or(menu.and_then(|m| m.inner));
        } else if resp.clicked() {
            action = Some(act);
        }
    }
    // Left: the flow picker and the frame's name, clipped before the buttons.
    let left = ui.painter().with_clip_rect(Rect::from_min_max(bar.min, pos2(x, bar.max.y)));
    let mut lx = bar.min.x + if chrome.pane { 8.0 } else { 12.0 };
    if !chrome.pane {
        let thumb = Rect::from_center_size(pos2(lx + 15.0, bar.center().y), vec2(28.0, 28.0));
        left.rect_filled(thumb, CornerRadius::same(4), t.field);
        if let Some((_, _, tex)) = &p.bar_thumb {
            let size = tex.size_vec2();
            if size.x > 0.0 && size.y > 0.0 {
                let scaled = size * (26.0 / size.x.max(size.y));
                let dst = Rect::from_center_size(thumb.center(), scaled);
                left.image(tex.id(), dst, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        lx += 38.0;
    }
    // The flow playing: its name on the picker, its description on hover; the menu lists each
    // flow with its description, formatted, its links opening through the link notice.
    let playing = flows.iter().find(|f| f.start == p.start);
    if !flows.is_empty() {
        let label = playing.map_or(tr("Flows"), |f| f.name.as_str()).to_owned();
        let tip = playing.map(|f| super::flow_description_plain(f, "\n")).filter(|d| !d.is_empty()).unwrap_or_else(|| tr("Flows").to_string());
        let galley = left.layout_no_wrap(label, semibold(11.5), text);
        let fr = Rect::from_min_size(pos2(lx, bar.center().y - 12.0), vec2(galley.size().x + 30.0, 24.0));
        let resp = ui.interact(fr.intersect(left.clip_rect()), ui.scope_id().with("pflows"), Sense::click()).tip(tip);
        if resp.hovered() {
            left.rect_filled(fr, CornerRadius::same(5), hover);
        }
        left.galley(pos2(fr.min.x + 8.0, fr.center().y - galley.size().y / 2.0), galley, text);
        paint_menu_chevron(&left, fr, t.icon_secondary);
        crate::right::menu_popup(&resp).width(240.0).show(|ui| {
            let t = Tokens::get(ui.ctx());
            for f in &flows {
                if crate::right::menu_check(ui, f.start == p.start, &f.name, "") {
                    p.restart(f.start, now);
                    ui.close();
                }
                if !f.description.trim().is_empty() {
                    let link = egui::Frame::NONE
                        .inner_margin(egui::Margin { left: 26, right: 8, top: 0, bottom: 4 })
                        .show(ui, |ui| super::flow_text::flow_description(ui, f, 10.5, t.text_secondary))
                        .inner;
                    if let Some(url) = link {
                        // The viewer's own click: it opens as the prototype's own links do.
                        p.urls.push((url, true, true));
                        ui.close();
                    }
                }
            }
        });
        lx = fr.max.x + 8.0;
        left.text(pos2(lx, bar.center().y), Align2::LEFT_CENTER, "/", regular(11.5), dim);
        lx += 14.0;
    }
    left.text(pos2(lx, bar.center().y), Align2::LEFT_CENTER, name, regular(11.5), text);
    action
}

/// The full-window presenter's options menu: how the prototype is sized (Z cycles them), whether
/// the frame is responsive (a file setting: the frame takes the window's size, or on a device the
/// screen's, instead of being scaled or shown at a fixed size; only with `changes`: the file may
/// change), the device's body, hotspot hints, restart (R), and with `pop_out` moving the
/// presentation into a window of its own beside the editor.
fn options_menu(
    p: &mut Presenter,
    ui: &mut Ui,
    device: Option<Device>,
    responsive: bool,
    changes: bool,
    pop_out: bool,
    now: f64,
) -> Option<BarAction> {
    use crate::right::menu_check;
    let mut action = None;
    let on_device = device.is_some();
    // Without a device, responsive is one of the sizes: the frame fills the window at 100%.
    if changes && !on_device && menu_check(ui, responsive, tr("Responsive"), "") {
        action = Some(BarAction::Responsive(true));
        ui.close();
    }
    for s in PresentScale::options(on_device) {
        if menu_check(ui, p.view.scale == *s && (on_device || !responsive), s.label(on_device), "") {
            p.set_scale(*s);
            if !on_device && responsive {
                action = Some(BarAction::Responsive(false));
            }
            ui.close();
        }
    }
    if (on_device || !responsive) && menu_check(ui, false, tr("Next size option"), "Z") {
        p.set_scale(p.view.scale.next(on_device));
        ui.close();
    }
    ui.rule();
    // On a device: the frame takes the screen's size, or keeps its own (clipped or scrolling).
    if changes && on_device {
        for (on, label) in [(true, tr("Responsive")), (false, tr("Fixed size"))] {
            if menu_check(ui, responsive == on, label, "") {
                action = (responsive != on).then_some(BarAction::Responsive(on));
                ui.close();
            }
        }
        ui.rule();
    }
    if device.is_some_and(|d| !d.colors.is_empty()) && menu_check(ui, p.view.device_frame, tr("Show device frame"), "") {
        p.view.device_frame = !p.view.device_frame;
        ui.close();
    }
    if menu_check(ui, p.view.hotspot_hints, tr("Show hotspot hints"), "") {
        p.view.hotspot_hints = !p.view.hotspot_hints;
        ui.close();
    }
    if menu_check(ui, p.view.laser_pointer, tr("Laser pointer"), "") {
        p.view.laser_pointer = !p.view.laser_pointer;
        ui.close();
    }
    // Hide UI, as the reference tool's Options menu has it (#1820): the bars go away, the key
    // (the editor's Show/Hide UI key) brings them back.
    if menu_check(ui, p.view.hide_ui, tr("Hide UI"), &crate::toolbar::pretty_shortcut("Cmd+\\")) {
        action = Some(BarAction::HideUi);
        ui.close();
    }
    if menu_check(ui, false, tr("Restart"), "R") {
        p.restart(p.start, now);
        ui.close();
    }
    if pop_out {
        ui.rule();
        if menu_check(ui, false, tr("Open in new window"), "") {
            action = Some(BarAction::PopOut);
            ui.close();
        }
    }
    action
}
