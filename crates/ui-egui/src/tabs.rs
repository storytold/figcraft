//! The desktop tab strip: home, one tab per open file, new tab. In a frameless window it is also
//! the title bar: its empty space drags the window (double-click maximises), and it carries the
//! window buttons; the window's edges resize it.

use egui::{Align2, Color32, CornerRadius, Key, Modifiers, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::tab_groups::{COLORS, MAX_NAME, TabGroups};
use serde_json::json;

use crate::a11y::Tip;
use crate::i18n::{tr, trf, trn};
use crate::icons::{self, Icon};
use crate::present::{PresentTab, Presenter};
use crate::theme::{Tokens, regular};
use crate::{FigApp, TitleBar};

pub const HEIGHT: f32 = 40.0;

/// The tab bar's height and the room its content leaves at the start for the window's own buttons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub height: f32,
    pub inset: f32,
    /// The lights, and so the inset, are at the window's right end (a right-to-left system language).
    pub lights_right: bool,
}

impl Fit {
    /// The inset at the strip's start edge: the left one, or the right one in a mirrored window.
    pub fn start_inset(&self, mirrored: bool) -> f32 {
        if self.lights_right == mirrored { self.inset } else { 0.0 }
    }
}

impl Default for Fit {
    fn default() -> Self {
        Self { height: HEIGHT, inset: 0.0, lights_right: false }
    }
}

/// The bar for the traffic lights AppKit drew (macOS inset windows): as tall as the band the lights
/// are centred in and starting where they end, the Craft apps' convention. Without lights (full
/// screen, other systems) the usual height and no inset. The lights are measured in the screen's
/// points and the bar is laid out in egui's, which the interface size `zoom` scales: at a large
/// interface size the band is fewer egui points than the bar's icons, which shrink to it
/// ([`icon_in`]) as the native title bar's do.
pub fn fit(lights: Option<craft_window::policy::MacInset>, zoom: f32) -> Fit {
    lights.map_or_else(Fit::default, |l| Fit { height: 2.0 * l.centre_from_top / zoom, inset: l.leading / zoom, lights_right: l.lights_right })
}

/// The bar's icon in `r` (a tab, a button or the bar): [`BAR_ICON`], or less with a little room
/// left in a bar shorter than that (the macOS lights' band at a large interface size).
fn icon_in(r: Rect) -> Vec2 {
    Vec2::splat(BAR_ICON.min(r.height() - 4.0).max(0.0))
}

/// Whether this window's bar sits beside macOS's own traffic lights.
fn beside_lights(app: &FigApp) -> bool {
    cfg!(target_os = "macos") && app.ui.title_bar == TitleBar::Inset
}

fn fullscreen(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

/// This window's [`Fit`]: measured on macOS in an inset window, [`Fit::default`] elsewhere.
fn measure_fit(app: &mut FigApp, ctx: &egui::Context) -> Fit {
    if !beside_lights(app) {
        return Fit::default();
    }
    use craft_window::mac;
    let full = fullscreen(ctx);
    let lights = app.ui.mac_lights.inset(ctx.pixels_per_point(), full, mac::os_default, mac::measure);
    if !full && lights.is_some() {
        // The cache forgets its measurement in full screen; a tab dragged out of it needs it.
        app.ui.mac_windowed_lights = lights;
    }
    fit(lights, ctx.zoom_factor())
}

/// The bar a tab dragged off the strip gets in its new window, which never opens full screen: this
/// window's own or, when this window is full screen and has no lights, the bar of its last windowed
/// measurement.
fn detached_fit(app: &FigApp, ctx: &egui::Context) -> Fit {
    if beside_lights(app) && fullscreen(ctx) {
        fit(Some(app.ui.mac_windowed_lights.unwrap_or_else(craft_window::mac::os_default)), ctx.zoom_factor())
    } else {
        app.ui.tab_bar
    }
}
const MIN_TAB_WIDTH: f32 = 96.0;
const OVERFLOW_WIDTH: f32 = 32.0;
/// Size of the Home, new tab and theme icons, and of a tab's file, live and play marks and the
/// overflow chevron. 20 pt is drawn at 20 pt at 100 % and 200 % display scale (`icons::paint`
/// steps the 16 pt grid by quarters).
const BAR_ICON: f32 = 20.0;
/// Size of the new tab and theme buttons that hold their icons.
const BAR_BUTTON: f32 = 32.0;
/// The notifications bell's place left of the theme toggle (centre to centre).
const BELL_ROOM: f32 = BAR_BUTTON + 2.0;
/// Size of a tab's close cross.
const CLOSE_ICON: f32 = 12.0;
/// Room kept for a tab's live mark.
const LIVE_MARK_WIDTH: f32 = 26.0;
const OPEN_TIME: f64 = 0.18;

/// Which tabs were open last frame and when the newly opened ones appeared. It is updated in place
/// in egui's memory; it only allocates when the set of tabs changes.
#[derive(Clone, Default)]
struct TabMotion {
    initialized: bool,
    known: Vec<u64>,
    opening: Vec<(u64, f64)>,
}

impl TabMotion {
    /// Track tabs added since the previous frame and expire their animations.
    fn begin_frame(&mut self, current: impl Iterator<Item = u64> + Clone, now: f64, reduce_motion: bool) {
        if !self.known.iter().copied().eq(current.clone()) {
            if self.initialized && !reduce_motion {
                for uid in current.clone().filter(|uid| !self.known.contains(uid)) {
                    self.opening.push((uid, now));
                }
            }
            self.known = current.collect();
        }
        self.initialized = true;
        if reduce_motion {
            self.opening.clear();
        } else {
            let known = &self.known;
            self.opening.retain(|(uid, started)| known.contains(uid) && now - *started < OPEN_TIME);
        }
    }
}

/// The entering tab's progress among `opening` (from [`TabMotion`]), or 1 when it is not animating.
fn open_progress(opening: &[(u64, f64)], uid: u64, now: f64) -> f32 {
    opening.iter().find(|(u, _)| *u == uid).map_or(1.0, |(_, started)| ((now - started) / OPEN_TIME).clamp(0.0, 1.0) as f32)
}

struct TabLayout {
    first: usize,
    widths: Vec<f32>,
    overflow: bool,
}

/// Shrink open tabs before moving the excess into the overflow menu.
fn tab_layout(preferred: &[f32], available: f32, active: Option<usize>) -> TabLayout {
    let count = preferred.len();
    let overflow = count as f32 * MIN_TAB_WIDTH > available;
    let visible = if overflow { ((available - OVERFLOW_WIDTH).max(0.0) / MIN_TAB_WIDTH).floor() as usize } else { count }.min(count);
    let first = active.unwrap_or(0).saturating_sub(visible / 2).min(count - visible);
    let mut widths = preferred[first..first + visible].to_vec();
    let budget = (available - if overflow { OVERFLOW_WIDTH } else { 0.0 }).max(0.0);
    let mut excess = (widths.iter().sum::<f32>() - budget).max(0.0);
    while excess > 0.01 {
        let flexible = widths.iter().filter(|w| **w > MIN_TAB_WIDTH + 0.01).count();
        if flexible == 0 {
            break;
        }
        let share = excess / flexible as f32;
        let mut removed = 0.0;
        for width in &mut widths {
            let shrink = (*width - MIN_TAB_WIDTH).max(0.0).min(share);
            *width -= shrink;
            removed += shrink;
        }
        excess -= removed;
    }
    TabLayout { first, widths, overflow }
}

/// Final document index and insertion marker for a tab dropped among `places` in strip order: each
/// the first and last document index it stands for and its rect (a file tab stands for itself, a
/// folded group's header for its tabs).
fn drop_position(places: &[(usize, usize, Rect)], from: usize, pointer_x: f32) -> Option<(usize, f32)> {
    let others: Vec<_> = places.iter().copied().filter(|(first, last, _)| !(*first..=*last).contains(&from)).collect();
    let slot = others.partition_point(|(_, _, rect)| rect.center().x < pointer_x);
    if let Some(&(first, _, rect)) = others.get(slot) {
        Some((first - usize::from(from < first), rect.min.x))
    } else {
        let &(_, last, rect) = others.last()?;
        Some((last + usize::from(from > last), rect.max.x))
    }
}

/// Draw the top tab bar: Home, document and presenter tabs, new-tab and window controls,
/// open/close/reorder animation and tab closing, pausing the presenter when going Home.
pub fn tab_bar(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let bar = measure_fit(app, ui.ctx());
    app.ui.tab_bar = bar;
    egui::Panel::top("tab_bar").exact_size(bar.height).frame(egui::Frame::NONE.fill(t.tab_bar)).show(ui, |ui| {
        let rect = ui.max_rect();
        let (left_w, buttons_w) = if app.ui.title_bar == TitleBar::Custom { window_buttons(app, ui, rect) } else { (0.0, 0.0) };
        // The strip is laid out from its start, its left, and mirrored across the bar in a
        // right-to-left window: Home and the first tab at the right. The window buttons stay where
        // the desktop puts them, so the room they take is kept at the strip's start or end.
        let rtl = app.ui.mirrored;
        let flip = |r: Rect| crate::widgets::flip_rect(rtl, rect, r);
        let fx = |x: f32| crate::widgets::flip_x(rtl, rect, x);
        // macOS's lights are at the window's left, or its right in a right-to-left system language.
        let (lights_left, lights_right) = if bar.lights_right { (0.0, bar.inset) } else { (bar.inset, 0.0) };
        let (left, right) = (left_w + lights_left, buttons_w + lights_right);
        let (start_w, end_w) = if rtl { (right, left) } else { (left, right) };
        let mut x = rect.min.x + start_w + 8.0;
        x += home_tab(app, ui, &t, x, rect);
        // How far the first file tab is from the strip's start edge: a tab dragged off the strip
        // is the first one of its new window, which has these window buttons and Home too.
        let tabs_from_start = x - rect.min.x;
        ui.painter().line_segment([pos2(fx(x), rect.min.y), pos2(fx(x), rect.max.y)], Stroke::new(1.0, t.border));
        let document_tabs: Vec<usize> = app.session.docs.iter().enumerate().filter_map(|(i, d)| app.shows(d.uid).then_some(i)).collect();
        let shown: Vec<(usize, u64)> = document_tabs.iter().filter_map(|&i| Some((i, app.session.docs.get(i)?.uid))).collect();
        let (slots, views) = strip_slots(&app.session.tab_groups, &shown, app.session.active);
        let now = ui.input(|input| input.time);
        let motion_id = ui.scope_id().with("tab_motion");
        let current_uids = document_tabs.iter().filter_map(|&i| app.session.docs.get(i).map(|d| d.uid));
        let reduce_motion = app.reduce_motion();
        // Cloning `opening` is free while nothing animates (an empty Vec).
        let opening = ui.ctx().data_mut(|data| {
            let motion = data.get_temp_mut_or_default::<TabMotion>(motion_id);
            motion.begin_frame(current_uids, now, reduce_motion);
            motion.opening.clone()
        });
        let preferred: Vec<f32> = slots
            .iter()
            .map(|s| match *s {
                Slot::Tab(i) => preferred_width(app, i),
                Slot::Group(k) => header_width(&views[k]),
            })
            .collect();
        // Leave the new-tab button, bell, theme toggle, window controls and a draggable gap free.
        let room = (rect.max.x - end_w - 70.0 - x - 34.0 - BELL_ROOM).max(0.0);
        let present_pref: Vec<f32> = app.ui.presents.iter().map(present_tab_width).collect();
        let present_on = app.ui.present.as_ref().and(app.ui.present_active);
        let active_present = present_on.and_then(|id| app.ui.presents.iter().position(|p| p.id == id));
        let present_layout = tab_layout(&present_pref, present_room(room, &present_pref, !document_tabs.is_empty()), active_present);
        let present_used = present_layout.widths.iter().sum::<f32>() + if present_layout.overflow { OVERFLOW_WIDTH } else { 0.0 };
        let available = (room - present_used).max(0.0);
        let layout = tab_layout(&preferred, available, layout_anchor(ui, app.session.active, &slots, (&views, &shown)));
        let mut tab_rects = Vec::with_capacity(layout.widths.len());
        let mut tab_x = x;
        for &width in &layout.widths {
            tab_rects.push(Rect::from_min_size(pos2(tab_x, rect.min.y), vec2(width, bar.height)));
            tab_x += width;
        }
        let mut switch = None;
        let mut close = None;
        // A tab dragged off the strip, or "Open in new window", moves to a window of its own.
        let mut detach = None;
        // Copy file ID: the file's link (`figcraft://file/<id>`), which an agent's call takes as its
        // `document`.
        let mut copy_id = None;
        let mut dragging = None;
        let mut dropped = None;
        let several = !ui.ctx().embed_viewports();
        // The tabs picked to group together (Cmd/Ctrl+click, Shift+click for a run of them).
        let picks_id = ui.scope_id().with("tab_picks");
        let mut picks: Vec<u64> = ui.data(|d| d.get_temp(picks_id)).unwrap_or_default();
        // Only tabs on show can be picked: a folded group's tabs are left out of runs and drop out
        // of the picks as it folds.
        let pickable: Vec<(usize, u64)> = shown.iter().copied().filter(|(i, _)| slots.contains(&Slot::Tab(*i))).collect();
        picks.retain(|u| pickable.iter().any(|(_, s)| s == u));
        // Tab group commands from the headers and the tabs' menus.
        let mut runs: Vec<(&str, serde_json::Value)> = Vec::new();
        // The headers and tabs in strip order, for the arrow keys; the headers' rects, for drops.
        let mut nav_ids = Vec::with_capacity(layout.widths.len());
        let mut headers: Vec<(u64, Rect)> = Vec::new();
        for (slot, &w) in layout.widths.iter().enumerate() {
            let i = match slots[layout.first + slot] {
                Slot::Tab(i) => i,
                Slot::Group(k) => {
                    nav_ids.push(header_slot(ui, &t, &views[k], flip(tab_rects[slot]), rtl, &mut runs));
                    headers.push((views[k].id, tab_rects[slot]));
                    // No divider: the header and its tabs read as one, joined by the group's bar.
                    x += w;
                    continue;
                }
            };
            let d = &app.session.docs[i];
            let group = app.session.tab_groups.of(d.uid).and_then(|g| views.iter().find(|v| v.id == g.id));
            let active = i == app.session.active && !app.ui.home && app.ui.present.is_none();
            let name = &d.doc.name;
            // In a live session: a mark after the name says whether others get in.
            let live = live_mark(app, d.uid);
            let lost = live_lost(app, d.uid);
            let dirty = d.is_dirty();
            let logical = tab_rects[slot];
            let body_r = Rect::from_min_max(logical.min, pos2(logical.max.x - 32.0, logical.max.y));
            let close_r = Rect::from_min_max(body_r.right_top(), logical.max);
            // Mirrored, the close button is at the tab's left.
            let (r, body_r, close_r) = (flip(logical), flip(body_r), flip(close_r));
            let resp = ui.interact(body_r, ui.scope_id().with(("tab", d.uid)), Sense::click_and_drag());
            let cresp = ui.interact(close_r, ui.scope_id().with(("tabclose", d.uid)), Sense::click()).tip(tr("Close tab"));
            // Drops are placed among the tabs in their order, read from the strip's start.
            match tab_gesture(ui, &resp, rect, several, bar.height) {
                Some(TabGesture::Detach(p)) => detach = Some((i, Some(p))),
                Some(TabGesture::Drop(x)) => dropped = Some((i, fx(x))),
                Some(TabGesture::Drag(p)) => dragging = Some((i, p)),
                None => {}
            }
            nav_ids.push(resp.id);
            let targets = menu_targets(&picks, &pickable, (i, d.uid));
            match tab_menu(ui, &resp, r, several, &GroupingMenu { targets, own: group.map(|g| g.id), views: &views }) {
                Some(TabMenuChoice::NewWindow) => detach = Some((i, None)),
                Some(TabMenuChoice::CopyId) => copy_id = Some(d.uid),
                Some(TabMenuChoice::Group(run)) => runs.push(run),
                None => {}
            }
            let branch_parent =
                d.branch_of.as_ref().and_then(|(main, _)| app.session.docs.iter().find(|m| m.uid == *main)).map(|m| m.doc.name.as_str());
            let upload = crate::live::tab_upload(app, ui.ctx(), d.uid);
            let label =
                if lost { trf("{name}, disconnected from its live session", &[("name", name)]) } else { tab_label(name, branch_parent, live) };
            let label = crate::live::with_upload(label, upload.as_ref());
            let resp = if live.is_some() || lost || branch_parent.is_some() || upload.is_some() { resp.on_hover_text(&label) } else { resp };
            let picked = picks.contains(&d.uid);
            name_tab(&resp, label, active, group, picked);
            let progress = open_progress(&opening, d.uid, now);
            let tab = TabPaint {
                name,
                kind: d.doc.kind,
                branch: d.branch_of.is_some(),
                rects: [r, close_r],
                width: w,
                state: [active, resp.hovered(), cresp.hovered(), dirty],
                live,
                lost,
                upload: upload.map(|(_, done)| done),
                progress,
                rtl,
                group: group.map(|g| group_color(&t, g.color)),
                picked,
            };
            paint_tab(ui, &t, &tab);
            if cresp.clicked() {
                close = Some(i);
            }
            if resp.clicked() && close.is_none() && !picked_by_click(app, ui, &mut picks, &pickable, d.uid) {
                switch = Some(i);
            }
            if resp.middle_clicked() {
                close = Some(i);
            }
            x += w;
            ui.painter().line_segment(
                [pos2(fx(x), rect.min.y + rect.height() / 4.0), pos2(fx(x), rect.max.y - rect.height() / 4.0)],
                Stroke::new(1.0, t.border),
            );
        }
        ui.data_mut(|d| d.insert_temp(picks_id, picks));
        focus_along(ui, &nav_ids, rtl);
        // The visible tabs as laid out from the strip's start (`tab_rects`, not mirrored).
        let visible: Vec<(usize, Rect)> = tab_rects
            .iter()
            .enumerate()
            .filter_map(|(slot, r)| match slots[layout.first + slot] {
                Slot::Tab(i) => Some((i, *r)),
                Slot::Group(_) => None,
            })
            .collect();
        let reorder = tab_drop(app, ui, &visible, &headers, (rect, rtl), dragging, dropped);
        if layout.overflow {
            let resp = overflow_button(
                ui,
                &t,
                flip(Rect::from_min_size(pos2(x, rect.min.y), vec2(OVERFLOW_WIDTH, bar.height))),
                "tab_overflow",
                tr("Open files"),
            );
            switch = doc_overflow_menu(app, &resp, (&slots, &views, &t), &mut runs).or(switch);
            x += OVERFLOW_WIDTH;
        }
        // Presentations live in their own tabs. Switching back to the design keeps the player
        // state (current screen, navigation history and scroll position) for the return trip.
        let mut to_present = None;
        let mut close_present_tab = None;
        // On screen: mirrored with the strip in a right-to-left window.
        let strip = flip(Rect::from_min_size(pos2(x, rect.min.y), vec2(present_used, bar.height)));
        note_field_at_press(app, ui, present_on.is_some(), strip);
        for (tab, &w) in app.ui.presents.iter().skip(present_layout.first).zip(&present_layout.widths) {
            let active = present_on == Some(tab.id);
            let (clicked, closed) = present_tab(ui, &t, tab, Rect::from_min_size(pos2(x, rect.min.y), vec2(w, bar.height)), active, (rect, rtl));
            if clicked && !active {
                to_present = Some(tab.id);
            }
            if closed {
                close_present_tab = Some(tab.id);
            }
            x += w;
            ui.painter().line_segment(
                [pos2(fx(x), rect.min.y + rect.height() / 4.0), pos2(fx(x), rect.max.y - rect.height() / 4.0)],
                Stroke::new(1.0, t.border),
            );
        }
        if present_layout.overflow {
            let r = flip(Rect::from_min_size(pos2(x, rect.min.y), vec2(OVERFLOW_WIDTH, bar.height)));
            let resp = overflow_button(ui, &t, r, "present_overflow", tr("Open presentations"));
            to_present = present_overflow_menu(app, &resp, present_on).or(to_present);
            x += OVERFLOW_WIDTH;
        }
        strip_end(app, ui, &t, rect, x, end_w);
        if let Some(i) = switch {
            pause_present(app);
            app.run("doc.switch", json!({"index": i}));
            app.ui.home = false;
        }
        if let Some(id) = close_present_tab {
            close_present(app, id);
        } else if let Some(id) = to_present {
            show_present_from_strip(app, ui, id, present_on.is_none());
        }
        refocus_field(app, ui);
        if let Some((i, at)) = detach {
            detach_tab(app, ui, i, at, tabs_from_start);
        }
        if let Some(uid) = copy_id {
            crate::menus::copy_file_id(app, uid);
        }
        if let Some((from, to, group, own)) = reorder
            && (from != to || group != own)
        {
            app.run("file.moveTab", json!({"from": from, "to": to, "group": group}));
        }
        if !runs.is_empty() {
            ui.data_mut(|d| d.remove::<Vec<u64>>(picks_id));
        }
        for (id, params) in runs {
            app.run(id, params);
        }
        if let Some(i) = close {
            close_tab(app, ui, i);
        }
        if !opening.is_empty() {
            ui.ctx().request_repaint();
        }
    });
}

/// The new-tab button at `x` after the last tab, the bell and the theme toggle at the strip's end
/// (`end_w` from the bar's edge, for the window buttons), and the draggable gap between them; all
/// laid out from the strip's start and mirrored across the bar `rect` in a right-to-left window.
fn strip_end(app: &mut FigApp, ui: &mut Ui, t: &Tokens, rect: Rect, x: f32, end_w: f32) {
    let rtl = app.ui.mirrored;
    let flip = |r: Rect| crate::widgets::flip_rect(rtl, rect, r);
    // A bar shorter than the buttons (a large interface size on macOS) gets buttons that fit it.
    let button = BAR_BUTTON.min(rect.height());
    let nr = flip(Rect::from_center_size(pos2(x + 22.0, rect.center().y), Vec2::splat(button)));
    let nresp = ui.interact(nr, ui.scope_id().with("newtab"), Sense::click()).tip(crate::shortcuts::tip(tr("New design file"), "file.new"));
    if nresp.hovered() {
        ui.painter().rect_filled(nr, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(nr.center(), icon_in(nr)), Icon::Plus, t.icon);
    if nresp.clicked() {
        pause_present(app);
        app.run("file.new", json!({}));
        app.ui.home = false;
    }
    let theme_r = theme_toggle(app, ui, t, flip(Rect::from_center_size(pos2(rect.max.x - end_w - 26.0, rect.center().y), Vec2::splat(button))));
    // The bell before the theme toggle, on its left (its right when mirrored).
    let fx = |x: f32| crate::widgets::flip_x(rtl, rect, x);
    let bell_at = pos2(fx(fx(theme_r.center().x) - BELL_ROOM), theme_r.center().y);
    let bell_r = crate::notices::bell(app, ui, t, bell_at, button, icon_in(nr).x);
    if app.ui.title_bar != TitleBar::Native {
        let (from, to) = if rtl { (bell_r.max.x, nr.min.x) } else { (nr.max.x, bell_r.min.x) };
        drag_free_space(ui, rect, from, to);
    }
}

/// A field that had the keyboard as the design gave way to a presentation: its editor, and the
/// file and selection it edited. It gets the keyboard back when the design returns as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldReturn {
    doc: u64,
    editor: egui::Id,
    selection: Vec<NodeId>,
}

fn field_at_press_id(ui: &Ui) -> egui::Id {
    ui.scope_id().with("field_at_press")
}

/// Notes the field with the keyboard as a press on the presentation tabs (`strip`, their
/// overflow button included) begins: the press takes the keyboard from it later in its frame. A
/// pick in the menu of presentations that did not fit keeps what the press that opened the menu
/// noted; a press anywhere else forgets it.
fn note_field_at_press(app: &FigApp, ui: &Ui, presenting: bool, strip: Rect) {
    let Some(at) = ui.input(|i| i.pointer.press_origin().filter(|_| i.pointer.any_pressed())) else { return };
    let ctx = ui.ctx();
    let key = field_at_press_id(ui);
    // The overflow menu's layer: egui's `Popup::default_response_id` of its button.
    let menu = ui.scope_id().with("present_overflow").with("popup");
    let in_menu = egui::Popup::is_id_open(ctx, menu) && ctx.layer_id_at(at).is_some_and(|l| l.id == menu);
    if !presenting && strip.contains(at) {
        let editor = ctx.memory(|m| m.focused()).filter(|_| ctx.text_edit_focused());
        let found = app.session.ds().ok().zip(editor).map(|(ds, editor)| FieldReturn { doc: ds.uid, editor, selection: app.session.selection() });
        ctx.data_mut(|d| d.insert_temp(key, found));
    } else if !in_menu {
        ctx.data_mut(|d| d.remove::<Option<FieldReturn>>(key));
    }
}

/// Brings presentation tab `id` to the front from the tab strip. `from_design`: the design gave
/// way to it, and a field the pointer's press found ([`note_field_at_press`]) gets the keyboard
/// back on the return trip. The note is spent either way.
fn show_present_from_strip(app: &mut FigApp, ui: &Ui, id: u64, from_design: bool) {
    let noted = ui.ctx().data_mut(|d| d.remove_temp::<Option<FieldReturn>>(field_at_press_id(ui))).flatten();
    if from_design {
        app.ui.present_return = noted.filter(|_| ui.input(|i| i.pointer.any_click()));
    }
    show_present(app, id);
}

/// Back from a presentation to the file it left, with the same selection: the field that had the
/// keyboard opens again (it ended its edit as it lost the keyboard). It waits out a frame with a
/// click, which would take the keyboard straight back from it, then asks once: a field not shown
/// that frame (its panel hidden) stays closed.
fn refocus_field(app: &mut FigApp, ui: &Ui) {
    if app.ui.present.is_some() || app.ui.present_return.is_none() {
        return;
    }
    if ui.input(|i| i.pointer.any_click() || i.pointer.any_pressed()) {
        ui.ctx().request_repaint();
        return;
    }
    let Some(back) = app.ui.present_return.take() else { return };
    let same = app.session.ds().is_ok_and(|d| d.uid == back.doc) && app.session.selection() == back.selection;
    if same && !app.ui.home {
        crate::widgets::reopen_editor(ui.ctx(), back.editor);
    }
}

/// A row of a file tab's menu.
enum TabMenuChoice {
    NewWindow,
    CopyId,
    /// Into a new tab group, another group or out of its group: the command to run.
    Group((&'static str, serde_json::Value)),
}

/// What a file tab's menu offers for tab groups: the tabs it acts on (the picked ones, when the
/// tab is one of them), the tab's group, and this window's groups.
struct GroupingMenu<'a> {
    targets: Vec<usize>,
    own: Option<u64>,
    views: &'a [GroupView],
}

/// The menu of a control of the strip, `resp` (at `rect`): a secondary click opens it, and so do
/// Shift+F10 and the Menu key with the control focused, below it; closed after the keyboard
/// opened it, the control takes the keyboard back. `close`: how it closes (a menu with a field
/// stays open on a click inside it, and its rows close it).
fn strip_menu(ui: &mut Ui, resp: &egui::Response, rect: Rect, close: egui::PopupCloseBehavior, content: impl FnOnce(&mut Ui)) {
    let by_keys = resp.id.with("menu_keys");
    let pressed = resp.has_focus().then(|| crate::a11y::binding_pressed(ui.ctx(), &["view.contextMenu"])).flatten();
    if let Some((_, key, m)) = pressed {
        ui.input_mut(|i| i.consume_key(m, key));
        ui.data_mut(|data| data.insert_temp(by_keys, true));
    }
    if resp.secondary_clicked() {
        ui.data_mut(|data| data.remove_temp::<bool>(by_keys));
    }
    // The tab strip's own menu takes the theme like its overflow menus (the in-app menus stay
    // dark, #843): its rows read on the white popup of the light theme.
    let mut menu = crate::right::context_popup(resp).close_behavior(close);
    if ui.data(|data| data.get_temp::<bool>(by_keys)).is_some() {
        menu = menu.open_below(pressed.is_some(), rect);
    }
    let shown = menu.show(content);
    if shown.is_none() && ui.data_mut(|data| data.remove_temp::<bool>(by_keys)).is_some() {
        resp.request_focus();
    }
}

/// The menu of the file tab `resp` (at `rect`; see [`strip_menu`]). `several`: tabs can move to
/// windows of their own.
fn tab_menu(ui: &mut Ui, resp: &egui::Response, rect: Rect, several: bool, grouping: &GroupingMenu) -> Option<TabMenuChoice> {
    let mut choice = None;
    strip_menu(ui, resp, rect, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        let mut item = |ui: &mut Ui, label: &str, pick: TabMenuChoice| {
            if crate::right::menu_item(ui, label, "") {
                choice = Some(pick);
                ui.close();
            }
        };
        if several {
            item(ui, tr("Open in new window"), TabMenuChoice::NewWindow);
        }
        item(ui, tr("Copy file ID"), TabMenuChoice::CopyId);
        ui.separator();
        let tabs = &grouping.targets;
        let new = if tabs.len() > 1 { tr("Add tabs to new group") } else { tr("Add tab to new group") };
        item(ui, new, TabMenuChoice::Group(("tabGroup.create", json!({"tabs": tabs}))));
        let others: Vec<&GroupView> = grouping.views.iter().filter(|v| Some(v.id) != grouping.own).collect();
        if !others.is_empty() {
            crate::right::submenu(ui, tr("Add to group"), |ui| {
                for v in others {
                    item(ui, &v.label(), TabMenuChoice::Group(("tabGroup.add", json!({"group": v.id, "tabs": tabs}))));
                }
            });
        }
        if grouping.own.is_some() {
            item(ui, tr("Remove from group"), TabMenuChoice::Group(("tabGroup.remove", json!({"tabs": tabs}))));
        }
    });
    choice
}

/// A place in the strip of file tabs: a tab group's header (its place among the window's groups)
/// or a file tab (its document's index).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    Group(usize),
    Tab(usize),
}

/// A tab group as this window shows it.
#[derive(Clone, Debug, PartialEq)]
struct GroupView {
    id: u64,
    name: String,
    color: &'static str,
    folded: bool,
    /// How many of this window's tabs it holds.
    tabs: usize,
    /// It holds the tab in front.
    front: bool,
}

impl GroupView {
    /// Its name, or how many tabs it holds when it has none.
    fn label(&self) -> String {
        if self.name.is_empty() { trn("{n} files", self.tabs, &[]) } else { self.name.clone() }
    }
}

/// The strip's places for the window's tabs `shown` (index and uid, in order): each group's header
/// before its tabs, which a folded group leaves out; and the window's groups. `active`: the index
/// of the tab in front.
fn strip_slots(groups: &TabGroups, shown: &[(usize, u64)], active: usize) -> (Vec<Slot>, Vec<GroupView>) {
    let mut slots = Vec::with_capacity(shown.len());
    let mut views: Vec<GroupView> = Vec::new();
    for &(i, uid) in shown {
        let Some(g) = groups.of(uid) else {
            slots.push(Slot::Tab(i));
            continue;
        };
        let k = views.iter().position(|v| v.id == g.id).unwrap_or_else(|| {
            views.push(GroupView { id: g.id, name: g.name.clone(), color: g.color, folded: g.folded, tabs: 0, front: false });
            slots.push(Slot::Group(views.len() - 1));
            views.len() - 1
        });
        views[k].tabs += 1;
        views[k].front |= i == active;
        if !g.folded {
            slots.push(Slot::Tab(i));
        }
    }
    (slots, views)
}

/// The place the strip keeps in view (`slots`, of the window's group `views` and tabs `shown`): a
/// header or tab with the keyboard, when the keyboard moved since the file in front last changed
/// (it stays as a group folds or unfolds, and as the arrows move along); else the tab in front
/// (document `active`), or the header of the folded group that holds it.
fn layout_anchor(ui: &Ui, active: usize, slots: &[Slot], (views, shown): (&[GroupView], &[(usize, u64)])) -> Option<usize> {
    let focused = ui.ctx().memory(|m| m.focused());
    let front = shown.iter().find(|(i, _)| *i == active).map(|(_, uid)| *uid);
    // (the file in front, the control with the keyboard, whether the strip follows the keyboard)
    let key = ui.scope_id().with("strip_anchor");
    let (was_front, was_focused, follow) = ui.data(|d| d.get_temp::<(Option<u64>, Option<egui::Id>, bool)>(key)).unwrap_or_default();
    let follow = if front != was_front { false } else { follow || focused != was_focused };
    ui.data_mut(|d| d.insert_temp(key, (front, focused, follow)));
    let focused = focused.filter(|_| follow);
    let slot_of = |k: usize| slots.iter().position(|s| *s == Slot::Group(k));
    let tab_slot = |i: usize| slots.iter().position(|s| *s == Slot::Tab(i));
    let header = views.iter().position(|v| focused == Some(header_id(ui, v.id))).and_then(slot_of);
    let tab = || shown.iter().find(|(_, uid)| focused == Some(ui.scope_id().with(("tab", *uid)))).and_then(|(i, _)| tab_slot(*i));
    header.or_else(tab).or_else(|| tab_slot(active)).or_else(|| {
        let k = views.iter().position(|v| v.front)?;
        slot_of(k)
    })
}

/// The id of group `id`'s header in the strip `ui`.
fn header_id(ui: &Ui, id: u64) -> egui::Id {
    ui.scope_id().with(("tab_group", id))
}

/// How wide a group's header wants to be: its fold chevron, colour dot and name, and its count
/// when folded.
fn header_width(view: &GroupView) -> f32 {
    let count = if view.folded && !view.name.is_empty() { 20.0 } else { 0.0 };
    (regular(12.0).size * 0.6 * view.label().chars().count() as f32 + 52.0 + count).clamp(64.0, 200.0)
}

/// A group colour's tone in the theme.
fn group_color(t: &Tokens, name: &str) -> Color32 {
    t.tab_groups[COLORS.iter().position(|c| *c == name).unwrap_or(0)]
}

/// A group colour's name, translated.
fn color_name(name: &str) -> &'static str {
    match name {
        "blue" => tr("Blue"),
        "purple" => tr("Purple"),
        "pink" => tr("Pink"),
        "red" => tr("Red"),
        "orange" => tr("Orange"),
        "yellow" => tr("Yellow"),
        "green" => tr("Green"),
        _ => tr("Gray"),
    }
}

/// A tab group's header in `r` (on screen): it folds and unfolds the group, and is named with its
/// state for screen readers. The group's colour marks it, its name and chevron say the same.
fn group_header(ui: &mut Ui, t: &Tokens, view: &GroupView, r: Rect, rtl: bool) -> egui::Response {
    let label = view.label();
    let tip = if view.folded { tr("Unfold group") } else { tr("Fold group") };
    let resp = ui.interact(r, header_id(ui, view.id), Sense::click()).tip(tip);
    crate::a11y::disclosure(&resp, &trf("{name}, tab group", &[("name", &label)]), !view.folded);
    let painter = ui.painter().with_clip_rect(r);
    // A folded group holding the tab in front shows as the front tab does.
    if view.folded && view.front {
        painter.rect_filled(r, CornerRadius::ZERO, t.tab_active);
    } else if resp.hovered() {
        painter.rect_filled(r, CornerRadius::ZERO, t.hover);
    }
    let fx = |x: f32| crate::widgets::flip_x(rtl, r, x);
    let chevron = match (view.folded, rtl) {
        (false, _) => Icon::Chevron,
        (true, false) => Icon::ChevronRight,
        (true, true) => Icon::ChevronLeft,
    };
    icons::paint(&painter, Rect::from_center_size(pos2(fx(r.min.x + 16.0), r.center().y), Vec2::splat(16.0)), chevron, t.icon_secondary);
    let col = group_color(t, view.color);
    painter.circle_filled(pos2(fx(r.min.x + 31.0), r.center().y), 4.5, col);
    let count = view.folded && !view.name.is_empty();
    let room = r.width() - 52.0 - if count { 20.0 } else { 0.0 };
    let shown = crate::bidi::paint_name_from(&painter, pos2(fx(r.min.x + 40.0), r.center().y), rtl, &label, regular(12.0), t.text, room.max(0.0));
    if count {
        let (x, align) = if rtl { (shown.min.x - 6.0, Align2::RIGHT_CENTER) } else { (shown.max.x + 6.0, Align2::LEFT_CENTER) };
        painter.text(pos2(x, r.center().y), align, view.tabs.to_string(), regular(11.0), t.text_secondary);
    }
    // The group's bar: under the header, and on along its tabs while it is unfolded.
    let (from, to) = if view.folded { (r.min.x + 8.0, r.max.x - 8.0) } else { (fx(r.min.x + 8.0), fx(r.max.x)) };
    painter.line_segment([pos2(from, r.max.y - 1.5), pos2(to, r.max.y - 1.5)], Stroke::new(3.0, col));
    resp
}

/// A group's header in `r` (on screen): a click folds or unfolds the group, and its menu acts on
/// it; the commands go to `runs`. The header's id, for the keyboard.
fn header_slot(ui: &mut Ui, t: &Tokens, view: &GroupView, r: Rect, rtl: bool, runs: &mut Vec<(&str, serde_json::Value)>) -> egui::Id {
    let resp = group_header(ui, t, view, r, rtl);
    if resp.clicked() {
        runs.push(("tabGroup.set", json!({"group": view.id, "toggleFolded": true})));
    }
    runs.extend(group_menu(ui, &resp, r, view, t));
    resp.id
}

/// A file tab's name for screen readers, `label`: with its group's name (not its colour alone),
/// and whether it is picked to group.
fn name_tab(resp: &egui::Response, label: String, active: bool, group: Option<&GroupView>, picked: bool) {
    let label = match group {
        Some(g) => trf("{name}, in group {group}", &[("name", &label), ("group", &g.label())]),
        None => label,
    };
    crate::a11y::tab(resp, &label, active);
    if picked {
        crate::a11y::describe(resp, tr("Picked for grouping"));
    }
}

/// The menu of a group's header `resp` (at `rect`; see [`strip_menu`]): its name, its colour, fold
/// or unfold, and ungroup. The command to run.
fn group_menu(ui: &mut Ui, resp: &egui::Response, rect: Rect, view: &GroupView, t: &Tokens) -> Option<(&'static str, serde_json::Value)> {
    let mut out = None;
    // The name as typed, kept while the menu is open: the group's own name is trimmed, and a space
    // typed between two words must still be there for the next one.
    let draft_id = resp.id.with("name_draft");
    let mut open = false;
    strip_menu(ui, resp, rect, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        open = true;
        out = group_controls(ui, view, t, draft_id);
    });
    if !open {
        ui.data_mut(|d| d.remove::<String>(draft_id));
    }
    out
}

/// A group's controls in a menu: its name (as typed, kept under `draft_id` while the menu is
/// open), its colour, fold or unfold, and ungroup. The command to run.
fn group_controls(ui: &mut Ui, view: &GroupView, t: &Tokens, draft_id: egui::Id) -> Option<(&'static str, serde_json::Value)> {
    let mut out = None;
    let mut name = ui.data(|d| d.get_temp::<String>(draft_id)).unwrap_or_else(|| view.name.clone());
    let field = ui.add(egui::TextEdit::singleline(&mut name).hint_text(tr("Group name")).char_limit(MAX_NAME).desired_width(180.0));
    crate::a11y::text(&field, tr("Group name"), &name);
    if field.changed() {
        out = Some(("tabGroup.set", json!({"group": view.id, "name": name})));
    }
    ui.data_mut(|d| d.insert_temp(draft_id, name));
    ui.separator();
    crate::right::submenu(ui, tr("Colour"), |ui| {
        for c in COLORS {
            let on = view.color == c;
            let swatch = group_color(t, c);
            let label = color_name(c);
            // The check mark says which colour it is, not the swatch alone.
            let row = crate::right::menu_row(ui, &format!("{}{label}", if on { "✓ " } else { "    " }), "", 14.0, |p, r, _| {
                p.circle_filled(pos2(r.max.x - 15.0, r.center().y), 6.0, swatch);
            });
            crate::a11y::menu_item(&row, label, "", Some(on));
            if row.clicked() {
                out = Some(("tabGroup.set", json!({"group": view.id, "color": c})));
                ui.close();
            }
        }
    });
    let fold = if view.folded { tr("Unfold group") } else { tr("Fold group") };
    if crate::right::menu_item(ui, fold, "") {
        out = Some(("tabGroup.set", json!({"group": view.id, "folded": !view.folded})));
        ui.close();
    }
    if crate::right::menu_item(ui, tr("Ungroup"), "") {
        out = Some(("tabGroup.ungroup", json!({"group": view.id})));
        ui.close();
    }
    out
}

/// The tabs the menu of tab `i` (document `uid`) acts on: the picked tabs when it is one of them,
/// else itself. Their places among the open documents.
fn menu_targets(picks: &[u64], shown: &[(usize, u64)], (i, uid): (usize, u64)) -> Vec<usize> {
    if picks.len() > 1 && picks.contains(&uid) { shown.iter().filter(|(_, u)| picks.contains(u)).map(|(i, _)| *i).collect() } else { vec![i] }
}

/// A click on tab `uid` with Cmd/Ctrl or Shift held picks it to group ([`pick`]): whether it did.
/// A plain click clears the picks (and shows the tab).
fn picked_by_click(app: &FigApp, ui: &Ui, picks: &mut Vec<u64>, shown: &[(usize, u64)], uid: u64) -> bool {
    let m = ui.input(|inp| inp.modifiers);
    if !(m.command || m.shift) {
        picks.clear();
        return false;
    }
    let order: Vec<u64> = shown.iter().map(|(_, u)| *u).collect();
    let front = app.session.docs.get(app.session.active).map(|d| d.uid);
    pick(picks, &order, front, uid, m.shift);
    true
}

/// Pick tab `uid` to group (Cmd/Ctrl+click): it joins the picked tabs or leaves them, the tab in
/// front `front` with it when nothing was picked yet. `run` (Shift+click): the tabs from the one in
/// front to it, in the window's order `order`.
fn pick(picks: &mut Vec<u64>, order: &[u64], front: Option<u64>, uid: u64, run: bool) {
    let at = |u: Option<u64>| u.and_then(|u| order.iter().position(|o| *o == u));
    if run {
        // From the tab in front, or the clicked one alone when the front tab isn't on show.
        let b = at(Some(uid)).unwrap_or(0);
        let a = at(front).unwrap_or(b);
        *picks = order[a.min(b)..=a.max(b)].to_vec();
    } else if let Some(k) = picks.iter().position(|p| *p == uid) {
        picks.remove(k);
    } else {
        if picks.is_empty() {
            picks.extend(front.filter(|f| *f != uid && order.contains(f)));
        }
        picks.push(uid);
    }
}

/// The group a tab dropped among the visible tabs at `pointer_x` goes in (`group_of` a document's
/// index): the one the tabs either side of it share; else its own when it stays beside one of its
/// tabs; else none.
fn drop_group(visible: &[(usize, Rect)], from: usize, pointer_x: f32, group_of: impl Fn(usize) -> Option<u64>) -> Option<u64> {
    let others: Vec<usize> = visible.iter().filter(|(i, _)| *i != from).map(|(i, _)| *i).collect();
    let slot = visible.iter().filter(|(i, _)| *i != from).take_while(|(_, r)| r.center().x < pointer_x).count();
    let before = slot.checked_sub(1).and_then(|k| others.get(k)).and_then(|&i| group_of(i));
    let after = others.get(slot).and_then(|&i| group_of(i));
    let own = group_of(from);
    if before.is_some() && before == after { before } else { own.filter(|o| before == Some(*o) || after == Some(*o)) }
}

/// A tab dragged along the strip, among the `visible` tabs and the group `headers` (their groups'
/// ids), all laid out from the strip's start in the tab bar `rect`: marks where it would go, and
/// once `dropped` gives the move (from, to, the group it goes in, the group it was in). A drop on a
/// header puts it after that group's tabs, in the group.
fn tab_drop(
    app: &FigApp,
    ui: &Ui,
    visible: &[(usize, Rect)],
    headers: &[(u64, Rect)],
    (rect, rtl): (Rect, bool),
    dragging: Option<(usize, egui::Pos2)>,
    dropped: Option<(usize, f32)>,
) -> Option<(usize, usize, Option<u64>, Option<u64>)> {
    let fx = |x: f32| crate::widgets::flip_x(rtl, rect, x);
    let header_at = |x: f32| headers.iter().find(|(_, r)| (r.min.x..=r.max.x).contains(&x)).copied();
    let docs = &app.session.docs;
    // Where a tab can go: beside a file tab, or before or past all of a folded group's tabs.
    let mut places: Vec<(usize, usize, Rect)> = visible.iter().map(|&(i, r)| (i, i, r)).collect();
    for &(id, r) in headers {
        let Some(g) = app.session.tab_groups.get(id).filter(|g| g.folded) else { continue };
        let first = docs.iter().position(|d| g.tabs.contains(&d.uid));
        let last = docs.iter().rposition(|d| g.tabs.contains(&d.uid));
        if let (Some(first), Some(last)) = (first, last) {
            places.push((first, last, r));
        }
    }
    places.sort_by(|a, b| a.2.min.x.total_cmp(&b.2.min.x));
    if let Some((from, p)) = dragging
        && (rect.min.y - 12.0..=rect.max.y + 12.0).contains(&p.y)
    {
        // Drawn on a header or across a tab's edge: it reads on the strip and on every fill a tab
        // or a header takes.
        let t = Tokens::get(ui.ctx());
        let bar = |f: Color32| crate::theme::over(f, t.tab_bar);
        let mark = crate::theme::accent_over_all(&t, &[t.tab_bar, t.tab_active, bar(t.hover), bar(t.selected_row)]);
        if let Some((_, r)) = header_at(fx(p.x)) {
            let r = crate::widgets::flip_rect(rtl, rect, r).shrink(3.0);
            ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(2.0, mark), egui::StrokeKind::Inside);
        } else if let Some((_, at)) = drop_position(&places, from, fx(p.x)) {
            ui.painter().line_segment([pos2(fx(at), rect.min.y + 5.0), pos2(fx(at), rect.max.y - 5.0)], Stroke::new(3.0, mark));
        }
    }
    let (from, at) = dropped?;
    let group_at = |i: usize| docs.get(i).and_then(|d| app.session.tab_groups.of(d.uid)).map(|g| g.id);
    let own = group_at(from);
    if let Some((g, _)) = header_at(at) {
        let last = docs.iter().rposition(|d| app.session.tab_groups.of(d.uid).is_some_and(|o| o.id == g))?;
        let to = if from < last { last } else { (last + 1).min(docs.len() - 1) };
        return Some((from, to, Some(g), own));
    }
    // The only tab shown: it stays where it is, and may still leave its group.
    let to = drop_position(&places, from, at).map_or(from, |(to, _)| to);
    // Outside a group's header and tabs (in empty strip space past them), a tab is in no group;
    // the only tab of its group dropped on itself stays in it.
    let within = |g: &u64| {
        let header = headers.iter().find(|(id, _)| id == g).map(|(_, r)| *r);
        let span = visible.iter().filter(|(i, _)| group_at(*i) == Some(*g)).map(|(_, r)| *r).fold(header, |a, r| Some(a.map_or(r, |a| a.union(r))));
        span.is_some_and(|s| (s.min.x..=s.max.x).contains(&at))
    };
    let group = drop_group(visible, from, at, group_at).or(own).filter(within);
    Some((from, to, group, own))
}

/// Left and Right move the keyboard along the strip's headers and tabs (`ids`, from its start;
/// mirrored, the other way round).
fn focus_along(ui: &Ui, ids: &[egui::Id], rtl: bool) {
    let Some(k) = ui.ctx().memory(|m| m.focused()).and_then(|f| ids.iter().position(|id| *id == f)) else { return };
    let (back, ahead) = if rtl { (Key::ArrowRight, Key::ArrowLeft) } else { (Key::ArrowLeft, Key::ArrowRight) };
    let step = ui.input_mut(|i| {
        if i.consume_key(Modifiers::NONE, ahead) {
            1
        } else if i.consume_key(Modifiers::NONE, back) {
            -1
        } else {
            0
        }
    });
    if step != 0
        && let Some(id) = k.checked_add_signed(step).and_then(|n| ids.get(n))
    {
        ui.ctx().memory_mut(|m| m.request_focus(*id));
    }
}

/// The chevron button in `r` that opens a menu of the tabs that did not fit.
fn overflow_button(ui: &mut Ui, t: &Tokens, r: Rect, salt: &str, label: &'static str) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(salt), Sense::click()).tip(label);
    crate::a11y::menu_button(&resp, label, crate::a11y::menu_open(&resp));
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(r.center(), icon_in(r)), Icon::Chevron, t.icon);
    resp
}

/// Only the free space between `from_x` and `to_x` drags the window (a full-bar drag target would
/// steal tab drags); double click maximizes.
pub(crate) fn drag_free_space(ui: &mut Ui, rect: Rect, from_x: f32, to_x: f32) {
    if from_x >= to_x {
        return;
    }
    let free = Rect::from_min_max(pos2(from_x, rect.min.y), pos2(to_x, rect.max.y));
    let drag = ui.interact(free, ui.scope_id().with("titlebar_drag"), Sense::click_and_drag());
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
    }
}

/// Closes tab `i`: with unsaved changes it asks first (Don't Save / Cancel / Save), and Alt held
/// drops them without asking.
fn close_tab(app: &mut FigApp, ui: &Ui, i: usize) {
    // A branch tab's edits live on in its main file: closing it loses nothing.
    let dirty = app.session.docs.get(i).is_some_and(|d| d.is_dirty() && d.branch_of.is_none());
    if dirty && ui.input(|inp| inp.modifiers.alt) {
        app.run("file.close", json!({"index": i, "force": true}));
    } else {
        crate::windows::ask_close_tab(app, i);
    }
}

/// The Home tab at `x` from the strip's start (its right end when mirrored); returns its width.
/// Without inset window buttons its divider continues the icon rail's edge below (a mirrored
/// window has the rail on the right: no edge to continue).
fn home_tab(app: &mut FigApp, ui: &mut Ui, t: &Tokens, x: f32, rect: Rect) -> f32 {
    // Window buttons at the left end push Home past the rail, so it keeps its own width there.
    let w = if app.ui.title_bar == TitleBar::Inset || app.ui.mirrored { 44.0 } else { (rect.min.x + crate::layers::RAIL_WIDTH - x).max(44.0) };
    let hr = crate::widgets::flip_rect(app.ui.mirrored, rect, Rect::from_min_size(pos2(x, rect.min.y), vec2(w, app.ui.tab_bar.height)));
    let hresp = ui.interact(hr, ui.scope_id().with("home"), Sense::click()).tip(tr("Home"));
    let home_active = (app.ui.home || !app.has_files()) && app.ui.present.is_none();
    crate::a11y::tab(&hresp, tr("Home"), home_active);
    if home_active {
        ui.painter().rect_filled(hr, CornerRadius::ZERO, t.tab_active);
    } else if hresp.hovered() {
        ui.painter().rect_filled(hr, CornerRadius::ZERO, t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(hr.center(), icon_in(hr)), Icon::Home, t.icon);
    if hresp.clicked() {
        pause_present(app);
        app.ui.home = true;
    }
    w
}

/// The theme toggle in `theme_r`, at the strip's end; returns its rect.
fn theme_toggle(app: &mut FigApp, ui: &mut Ui, t: &Tokens, theme_r: Rect) -> Rect {
    let tresp = ui.interact(theme_r, ui.scope_id().with("theme"), Sense::click()).tip(tr("Toggle light/dark theme"));
    if tresp.hovered() {
        ui.painter().rect_filled(theme_r, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(theme_r.center(), icon_in(theme_r)), if app.ui.dark { Icon::Sun } else { Icon::Moon }, t.icon);
    if tresp.clicked() {
        let cmd = if app.ui.dark { "view.themeLight" } else { "view.themeDark" };
        app.run(cmd, json!({}));
    }
    theme_r
}

/// What a drag on a document tab is doing.
enum TabGesture {
    /// Released far off the strip: the tab moves to a window of its own, at this point.
    Detach(egui::Pos2),
    /// Released on the strip, at this x.
    Drop(f32),
    /// Still dragging, at this point.
    Drag(egui::Pos2),
}

/// The drag on a tab body `resp` in the tab bar `rect`, if any.
fn tab_gesture(ui: &Ui, resp: &egui::Response, rect: Rect, several: bool, bar_height: f32) -> Option<TabGesture> {
    if !(resp.dragged() || resp.drag_stopped()) {
        return None;
    }
    let p = ui.input(|inp| inp.pointer.latest_pos())?;
    if !resp.drag_stopped() {
        return Some(TabGesture::Drag(p));
    }
    if several && (p.y - rect.center().y).abs() > bar_height * 2.0 {
        Some(TabGesture::Detach(p))
    } else if (rect.min.y - 12.0..=rect.max.y + 12.0).contains(&p.y) {
        Some(TabGesture::Drop(p.x))
    } else {
        None
    }
}

/// The menu of document tabs that did not fit, in the strip's order (`slots`, with the window's
/// group `views`): each group by its name and whether it is folded, with its header's controls (the
/// command goes to `runs`), and the tabs of the unfolded ones (a folded group's stay hidden). The
/// tab picked.
fn doc_overflow_menu(
    app: &FigApp,
    resp: &egui::Response,
    (slots, views, t): (&[Slot], &[GroupView], &Tokens),
    runs: &mut Vec<(&'static str, serde_json::Value)>,
) -> Option<usize> {
    let mut pick = None;
    let draft = |id: u64| resp.id.with(("name_draft", id));
    let mut open = false;
    // A click in a group's name field leaves it open; its rows close it.
    let menu = crate::right::menu_popup(resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    menu.show(|ui| {
        open = true;
        egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
            for slot in slots {
                match *slot {
                    Slot::Group(k) => {
                        let Some(v) = views.get(k) else { continue };
                        let label = v.label();
                        let label = if v.folded {
                            trf("{name}, tab group, folded", &[("name", &label)])
                        } else {
                            trf("{name}, tab group", &[("name", &label)])
                        };
                        // The header's own controls: a group off the strip is named, coloured,
                        // folded and ungrouped here as well.
                        crate::right::submenu(ui, &label, |ui| runs.extend(group_controls(ui, v, t, draft(v.id))));
                    }
                    Slot::Tab(i) => {
                        let Some(d) = app.session.docs.get(i) else { continue };
                        let on = i == app.session.active && !app.ui.home && app.ui.present.is_none();
                        let label = if d.is_dirty() { format!("{} •", d.doc.name) } else { d.doc.name.clone() };
                        if crate::right::menu_check(ui, on, &label, "") {
                            pick = Some(i);
                            ui.close();
                        }
                    }
                }
            }
        });
    });
    if !open {
        resp.ctx.data_mut(|d| views.iter().for_each(|v| d.remove::<String>(draft(v.id))));
    }
    pick
}

/// The menu of presentation tabs that did not fit: the one picked (not the one already shown).
fn present_overflow_menu(app: &FigApp, resp: &egui::Response, present_on: Option<u64>) -> Option<u64> {
    let mut to_present = None;
    crate::right::menu_popup(resp).show(|ui| {
        egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
            for tab in &app.ui.presents {
                let on = present_on == Some(tab.id);
                if crate::right::menu_check(ui, on, &present_tab_name(tab), "") {
                    if !on {
                        to_present = Some(tab.id);
                    }
                    ui.close();
                }
            }
        });
    });
    to_present
}

/// Moves tab `i` to a window of its own; `at` is where the pointer let go, in the tab bar, and
/// `tabs_from_start` how far the first file tab is from the strip's start edge.
fn detach_tab(app: &mut FigApp, ui: &Ui, i: usize, at: Option<egui::Pos2>, tabs_from_start: f32) {
    // Where the pointer let go, on the screen, with the new window's tab under it.
    let rtl = app.ui.mirrored;
    let window = ui.input(|inp| inp.viewport().inner_rect.map(|inner| (inner, inp.viewport().outer_rect)));
    let at = at.zip(window).map(|(p, (inner, outer))| {
        // The new window is placed by its outer corner: its title bar and borders, as this
        // window's, come before the inside that holds the tab.
        let frame = outer.map_or(Vec2::ZERO, |o| inner.min - o.min);
        // The tab sits where the new window's own bar puts it, which can differ from this one's.
        let (here, there) = (app.ui.tab_bar, detached_fit(app, ui.ctx()));
        inner.min + p.to_vec2()
            - grab_offset(inner.width(), rtl, tabs_from_start - here.start_inset(rtl) + there.start_inset(rtl), there.height)
            - frame
    });
    if let Err(e) = crate::windows::open(app, ui.ctx(), Some(i), None, at) {
        app.toast(e);
    }
}

/// Where a tab dragged off the strip holds a new window `width` wide (as wide as the one it left),
/// from its top left: just inside the window's one file tab, `tabs_from_start` from the strip's
/// start edge (past the window buttons at that end and Home), from its left edge or, mirrored, its
/// right edge.
fn grab_offset(width: f32, rtl: bool, tabs_from_start: f32, bar_height: f32) -> Vec2 {
    /// How far inside the tab the pointer holds it.
    const IN: f32 = 4.0;
    let from_start = tabs_from_start + IN;
    vec2(if rtl { width - from_start } else { from_start }, bar_height / 2.0)
}

/// How wide document tab `i` wants to be: its name, the live mark and the unsaved dot.
fn preferred_width(app: &FigApp, i: usize) -> f32 {
    let d = &app.session.docs[i];
    let mark_w = if live_mark(app, d.uid).is_some() || live_lost(app, d.uid) { LIVE_MARK_WIDTH } else { 0.0 };
    let dot_w = if d.is_dirty() && mark_w > 0.0 { 12.0 } else { 0.0 };
    (regular(12.0).size * 0.6 * d.doc.name.chars().count() as f32 + 64.0 + mark_w + dot_w).clamp(120.0, 220.0)
}

/// A tab's accessible name: `name`, its main file when a branch, and in a live session whether
/// others get in.
fn tab_label(name: &str, branch_of: Option<&str>, live: Option<bool>) -> String {
    let base = match branch_of {
        Some(file) => trf("{name}, branch of {file}", &[("name", &name), ("file", &file)]),
        None => name.to_string(),
    };
    match live {
        Some(true) => trf("{name}, in a live session", &[("name", &base)]),
        Some(false) => trf("{name}, online, open only to you", &[("name", &base)]),
        None => base,
    }
}

/// What to draw for one document tab.
struct TabPaint<'a> {
    name: &'a str,
    kind: figcraft_doc::FileKind,
    branch: bool,
    /// The tab, and its close target.
    rects: [Rect; 2],
    width: f32,
    /// [active, body hovered, close hovered, unsaved changes].
    state: [bool; 4],
    /// In a live session: whether others get in.
    live: Option<bool>,
    /// Disconnected from its live session.
    lost: bool,
    /// Its changes on their way to the server: how far (`Some(None)`: a stage without a measure).
    upload: Option<Option<f32>>,
    /// How far the opening animation is (0..=1).
    progress: f32,
    /// Mirrored: the mark and the name from the tab's right, the close button on its left.
    rtl: bool,
    /// Its tab group's colour, for the group's bar along its bottom.
    group: Option<Color32>,
    /// Picked to group with other tabs.
    picked: bool,
}

/// Draws a document tab: background, icon, name, live mark, unsaved dot and close button.
fn paint_tab(ui: &Ui, t: &Tokens, tab: &TabPaint) {
    let TabPaint {
        name,
        kind,
        branch,
        rects: [r, close_r],
        width: w,
        state: [active, hovered, close_hovered, dirty],
        live,
        lost,
        upload,
        progress,
        rtl,
        group,
        picked,
    } = *tab;
    let mark_w = if live.is_some() || lost { LIVE_MARK_WIDTH } else { 0.0 };
    // An opening tab slides in from the strip's start.
    let slide = 28.0 * (1.0 - progress).powi(2);
    let paint_r = r.translate(vec2(if rtl { slide } else { -slide }, 0.0));
    // Offsets from the tab's start edge, on screen.
    let fx = |x: f32| crate::widgets::flip_x(rtl, paint_r, x);
    let painter = ui.painter().with_clip_rect(r);
    // The tab's fill, over the strip; its icon is drawn on that.
    let fill = if active {
        Some(t.tab_active)
    } else if picked {
        Some(t.selected_row)
    } else if hovered || close_hovered {
        Some(t.hover)
    } else {
        None
    };
    if let Some(fill) = fill {
        painter.rect_filled(paint_r, CornerRadius::ZERO, fill.linear_multiply(progress));
    }
    let ground = fill.map_or(t.tab_bar, |f| crate::theme::over(f, t.tab_bar));
    if let Some(col) = group {
        painter.line_segment(
            [pos2(paint_r.min.x, paint_r.max.y - 1.5), pos2(paint_r.max.x, paint_r.max.y - 1.5)],
            Stroke::new(3.0, col.linear_multiply(progress)),
        );
    }
    icons::paint(
        &painter,
        Rect::from_center_size(pos2(fx(paint_r.min.x + 17.0), paint_r.center().y), icon_in(paint_r)),
        if branch { Icon::Branch } else { icons::file_mark(kind) },
        crate::theme::accent_over(t, ground).linear_multiply(progress),
    );
    // The unsaved-changes dot follows the name on screen, whichever way the name reads: after its
    // right end, or mirrored before its left end.
    let shown = crate::bidi::paint_name_from(
        &painter,
        pos2(fx(paint_r.min.x + 32.0), paint_r.center().y),
        rtl,
        name,
        regular(12.0),
        t.text.linear_multiply(progress),
        (w - mark_w - if dirty { 72.0 } else { 60.0 }).max(0.0),
    );
    let at = Rect::from_center_size(pos2(fx(paint_r.max.x - 42.0), paint_r.center().y), icon_in(paint_r));
    if lost {
        icons::paint(&painter, at, Icon::LiveDisconnected, t.danger.linear_multiply(progress));
    } else if let Some(shared) = live {
        icons::paint(&painter, at, crate::online::mark(shared), if shared { t.success } else { t.icon_secondary }.linear_multiply(progress));
    }
    if dirty {
        let (x, align) = if rtl { (shown.min.x - 4.0, Align2::RIGHT_CENTER) } else { (shown.max.x + 4.0, Align2::LEFT_CENTER) };
        painter.text(pos2(x, paint_r.center().y), align, "•", regular(12.0), t.text.linear_multiply(progress));
    }
    if let Some(done) = upload {
        let bar = Rect::from_min_max(pos2(paint_r.min.x + 8.0, paint_r.max.y - 4.0), pos2(paint_r.max.x - 8.0, paint_r.max.y - 2.0));
        crate::live::paint_upload_bar(&painter, bar, done, t);
    }
    let cr = Rect::from_center_size(close_r.center() + vec2(paint_r.min.x - r.min.x, 0.0), Vec2::splat(20.0));
    // The close target never overlaps the draggable body, including on inactive tabs.
    if hovered || close_hovered || active {
        if close_hovered {
            painter.rect_filled(cr, CornerRadius::same(4), t.pressed.linear_multiply(progress));
        }
        icons::paint(&painter, Rect::from_center_size(cr.center(), Vec2::splat(CLOSE_ICON)), Icon::Close, t.icon_secondary.linear_multiply(progress));
    }
}

/// One presentation tab in `r`, laid out from the start of the strip `bar` and mirrored across it
/// when `rtl`: whether it was clicked and whether it was closed (its X or a middle click).
fn present_tab(ui: &mut Ui, t: &Tokens, tab: &PresentTab, r: Rect, active: bool, (bar, rtl): (Rect, bool)) -> (bool, bool) {
    let label = present_tab_name(tab);
    let flip = |r: Rect| crate::widgets::flip_rect(rtl, bar, r);
    let body_r = Rect::from_min_max(r.min, pos2(r.max.x - 32.0, r.max.y));
    let close_r = Rect::from_min_max(body_r.right_top(), r.max);
    let (r, body_r, close_r) = (flip(r), flip(body_r), flip(close_r));
    let fx = |x: f32| crate::widgets::flip_x(rtl, r, x);
    let resp = ui.interact(body_r, ui.scope_id().with(("presentation_tab", tab.id)), Sense::click()).tip(tr("Present"));
    let cresp = ui.interact(close_r, ui.scope_id().with(("presentation_close", tab.id)), Sense::click()).tip(tr("Close preview"));
    crate::a11y::tab(&resp, &label, active);
    let hovered = resp.hovered() || cresp.hovered();
    if active {
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.tab_active);
    } else if hovered {
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(pos2(fx(r.min.x + 19.0), r.center().y), icon_in(r)), Icon::Play, t.icon);
    crate::bidi::paint_name_from(ui.painter(), pos2(fx(r.min.x + 34.0), r.center().y), rtl, &label, regular(12.0), t.text, r.width() - 62.0);
    if hovered || active {
        let cr = Rect::from_center_size(close_r.center(), Vec2::splat(20.0));
        if cresp.hovered() {
            ui.painter().rect_filled(cr, CornerRadius::same(4), t.pressed);
        }
        icons::paint(ui.painter(), Rect::from_center_size(cr.center(), Vec2::splat(CLOSE_ICON)), Icon::Close, t.icon_secondary);
    }
    let closed = cresp.clicked() || resp.middle_clicked() || cresp.middle_clicked();
    (resp.clicked(), closed)
}

/// The part of the strip's free `room` the presentation tabs may use: all they want, but at most
/// half of it while file tabs share the strip, so they shrink or overflow before covering controls.
fn present_room(room: f32, preferred: &[f32], files: bool) -> f32 {
    preferred.iter().sum::<f32>().min(if files { room / 2.0 } else { room })
}

fn present_tab_width(tab: &PresentTab) -> f32 {
    (regular(12.0).size * 0.6 * present_tab_name(tab).chars().count() as f32 + 64.0).clamp(140.0, 260.0)
}

/// "file - page", or the file alone when the page has no name.
fn present_tab_name(tab: &PresentTab) -> String {
    if tab.page_name.is_empty() { tab.file.clone() } else { format!("{} - {}", tab.file, tab.page_name) }
}

/// The presentation tabs for `ui.inspect`: each one's name and whether it is on screen.
pub fn present_tabs_inspect(app: &FigApp) -> serde_json::Value {
    let on_screen = |id| app.ui.present.is_some() && app.ui.present_active == Some(id);
    app.ui.presents.iter().map(|t| json!({"name": present_tab_name(t), "active": on_screen(t.id)})).collect()
}

/// The presenter on screen, else the paused one of the active presentation tab.
pub fn shown_or_paused(app: &FigApp) -> Option<&Presenter> {
    app.ui.present.as_ref().or_else(|| {
        let id = app.ui.present_active?;
        app.ui.presents.iter().find(|t| t.id == id)?.pres.as_ref()
    })
}

/// The index of the open file with `uid`, when a file tab shows it.
fn owner(app: &FigApp, uid: u64) -> Option<usize> {
    app.session.docs.iter().position(|d| d.uid == uid && app.shows(uid))
}

/// The presentation on screen plays the file in front (or no tab holds it). Only then may it read
/// and change that file.
pub fn present_owner_active(app: &FigApp) -> bool {
    let Some(tab) = app.ui.present_active.and_then(|id| app.ui.presents.iter().find(|t| t.id == id)) else { return true };
    owner(app, tab.doc_uid).is_some_and(|i| i == app.session.active)
}

/// Puts the presenter on screen back into its tab, where it keeps its state.
pub(crate) fn pause_present(app: &mut FigApp) {
    let Some(p) = app.ui.present.take() else { return };
    let id = app.ui.present_active;
    if let Some(t) = app.ui.presents.iter_mut().find(|t| Some(t.id) == id) {
        t.pres = Some(p);
    }
}

/// Presents from `start`: the tab of its page in this file shows again (from `start` when that
/// changed), else a new tab opens.
pub fn open_present(app: &mut FigApp, start: NodeId) {
    let Ok(ds) = app.session.ds() else { return };
    let (uid, path) = (ds.uid, ds.path.clone());
    let page = ds.doc.page_of(start).unwrap_or(ds.page);
    let file = ds.doc.name.clone();
    let page_name = ds.doc.node(page).map(|n| n.name.clone()).unwrap_or_default();
    let mut pres = Presenter::new(start);
    pres.view = app.ui.present_view;
    let same = |t: &&PresentTab| t.page == page && (t.doc_uid == uid || (path.is_some() && t.path == path));
    if let Some(id) = app.ui.presents.iter().find(same).map(|t| t.id) {
        show_present(app, id);
        if app.ui.present.as_ref().is_some_and(|p| p.start() != start) {
            app.ui.present = Some(pres);
        }
        return;
    }
    pause_present(app);
    let id = app.ui.present_next;
    app.ui.present_next += 1;
    app.ui.presents.push(PresentTab { id, pres: None, doc_uid: uid, path, page, file, page_name });
    app.ui.present = Some(pres);
    app.ui.present_active = Some(id);
    app.ui.home = false;
}

/// Brings tab `id` to the front and its file too, when that file is open.
fn show_present(app: &mut FigApp, id: u64) {
    app.ui.home = false;
    if app.ui.present.is_some() && app.ui.present_active == Some(id) {
        return;
    }
    pause_present(app);
    let Some(tab) = app.ui.presents.iter_mut().find(|t| t.id == id) else { return };
    let Some(p) = tab.pres.take() else { return };
    let uid = tab.doc_uid;
    if let Some(i) = owner(app, uid).filter(|i| *i != app.session.active) {
        app.run("doc.switch", json!({"index": i}));
    }
    app.ui.present = Some(p);
    app.ui.present_active = Some(id);
}

/// Closes tab `id`. If it was on screen, its file comes to the front, or Home when it is closed.
/// Gives back the tab's presenter (to go on in a window of its own).
pub fn close_present(app: &mut FigApp, id: u64) -> Option<Presenter> {
    let k = app.ui.presents.iter().position(|t| t.id == id)?;
    let mut tab = app.ui.presents.remove(k);
    if app.ui.present_active != Some(id) {
        return tab.pres.take();
    }
    app.ui.present_active = None;
    let pres = app.ui.present.take()?;
    match owner(app, tab.doc_uid) {
        Some(i) => {
            if i != app.session.active {
                app.run("doc.switch", json!({"index": i}));
            }
            app.ui.home = false;
        }
        None => app.ui.home = true,
    }
    Some(pres)
}

/// A file that opens again has a new uid. Find it by its path to give its tabs back.
pub fn relink_presents(app: &mut FigApp) {
    let docs = &app.session.docs;
    for t in &mut app.ui.presents {
        let found = docs.iter().find(|d| d.uid == t.doc_uid).or_else(|| docs.iter().find(|d| t.path.is_some() && d.path == t.path));
        if let Some(d) = found {
            t.doc_uid = d.uid;
            t.path = d.path.clone();
            t.file = d.doc.name.clone();
            if let Some(n) = d.doc.node(t.page) {
                t.page_name = n.name.clone();
            }
        }
    }
}

/// What the tab of document `uid` says about its live session: others get in (`true`: a session
/// this app hosts or joined, a file shared online), only you do (`false`: a file of yours on a
/// server, not shared now), or it has none.
pub fn live_mark(app: &FigApp, uid: u64) -> Option<bool> {
    let live = app.session.live_of(uid);
    live.shared().filter(|_| live.doc_uid == Some(uid))
}

/// Document `uid` is a live session's whose connection is gone: what happens in it reaches no one.
/// Or it is the tab of an online file whose server couldn't be reached when the session was
/// restored.
pub fn live_lost(app: &FigApp, uid: u64) -> bool {
    let live = app.session.live_of(uid);
    (live.disconnected() && live.doc_uid == Some(uid)) || app.session.restore.unreachable(uid).is_some()
}

/// The window buttons at the title bar's ends, in the desktop's order and look (`UiState::captions`): square
/// Windows buttons, or GNOME's round ones in its `button-layout` (#2277). Returns the widths taken at the left and
/// right ends.
fn window_buttons(app: &mut FigApp, ui: &mut Ui, bar: Rect) -> (f32, f32) {
    let (left, right, close) = caption_buttons(&app.ui.captions, ui, bar);
    if close {
        crate::windows::request_close(app, ui.ctx());
    }
    (left, right)
}

/// The window buttons of the window `ui` draws in, along `bar`: Minimize and Maximize (Restore)
/// act on that window; Close is left to the caller, as closing means something else in each
/// window. Returns the widths taken at the left and right ends, and whether Close was clicked.
pub(crate) fn caption_buttons(captions: &craft_window::policy::Captions, ui: &mut Ui, bar: Rect) -> (f32, f32, bool) {
    use craft_ui::shell::{Caption, CaptionFamily, CaptionPlan};
    /// The round buttons' disc, as libadwaita's.
    const DISC: f32 = 24.0;
    let t = Tokens::get(ui.ctx());
    let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let round = captions.family != CaptionFamily::Windows;
    let plan = CaptionPlan::new(captions, false);
    let mut closed = false;
    for slot in plan.place(bar, bar.min.x, bar.max.x) {
        let (icon, tip, cmd) = match slot.caption {
            Caption::Minimize => (Icon::WinMinimize, tr("Minimize"), egui::ViewportCommand::Minimized(true)),
            Caption::Maximize if max => (Icon::WinRestore, tr("Restore"), egui::ViewportCommand::Maximized(false)),
            Caption::Maximize => (Icon::WinMaximize, tr("Maximize"), egui::ViewportCommand::Maximized(true)),
            Caption::Close => (Icon::Close, tr("Close"), egui::ViewportCommand::Close),
            _ => continue,
        };
        let r = slot.rect;
        let resp = ui.interact(r, ui.scope_id().with(("window_button", slot.caption)), Sense::click()).tip(tip);
        let close = slot.caption == Caption::Close;
        let mut col = t.icon;
        if round {
            // A faint disc that darkens under the pointer, as GNOME's header bar buttons.
            let tint = if resp.is_pointer_button_down_on() {
                0.3
            } else if resp.hovered() {
                0.15
            } else {
                0.1
            };
            ui.painter().circle_filled(r.center(), DISC / 2.0, t.text.gamma_multiply(tint));
        } else if resp.hovered() {
            // Closing turns the button red, the others take the hover tint.
            let fill = if close { Color32::from_rgb(0xE8, 0x11, 0x23) } else { t.hover };
            ui.painter().rect_filled(r, CornerRadius::ZERO, fill);
            if close {
                col = Color32::WHITE;
            }
        }
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), icon, col);
        if resp.clicked() {
            if close {
                closed = true;
            } else {
                ui.ctx().send_viewport_cmd(cmd);
            }
        }
    }
    (plan.left_width(), plan.right_width(), closed)
}

/// Invisible strips along a frameless window's edges and corners that resize it.
pub fn resize_edges(ctx: &egui::Context) {
    use egui::{CursorIcon, ResizeDirection as D};
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    const E: f32 = 5.0;
    let s = ctx.content_rect();
    let (x0, y0, x1, y1) = (s.min.x, s.min.y, s.max.x, s.max.y);
    let zones = [
        (Rect::from_min_max(pos2(x0 + E, y0), pos2(x1 - E, y0 + E)), D::North, CursorIcon::ResizeNorth),
        (Rect::from_min_max(pos2(x0 + E, y1 - E), pos2(x1 - E, y1)), D::South, CursorIcon::ResizeSouth),
        (Rect::from_min_max(pos2(x0, y0 + E), pos2(x0 + E, y1 - E)), D::West, CursorIcon::ResizeWest),
        (Rect::from_min_max(pos2(x1 - E, y0 + E), pos2(x1, y1 - E)), D::East, CursorIcon::ResizeEast),
        (Rect::from_min_max(pos2(x0, y0), pos2(x0 + E, y0 + E)), D::NorthWest, CursorIcon::ResizeNorthWest),
        (Rect::from_min_max(pos2(x1 - E, y0), pos2(x1, y0 + E)), D::NorthEast, CursorIcon::ResizeNorthEast),
        (Rect::from_min_max(pos2(x0, y1 - E), pos2(x0 + E, y1)), D::SouthWest, CursorIcon::ResizeSouthWest),
        (Rect::from_min_max(pos2(x1 - E, y1 - E), pos2(x1, y1)), D::SouthEast, CursorIcon::ResizeSouthEast),
    ];
    egui::Area::new(egui::Id::unique("window_resize_edges")).order(egui::Order::Foreground).fixed_pos(s.min).interactable(true).show(ctx, |ui| {
        for (k, (r, dir, cursor)) in zones.into_iter().enumerate() {
            let resp = ui.interact(r, egui::Id::unique(("window_edge", k)), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(cursor);
            }
            if resp.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    });
}

#[cfg(test)]
mod layout_tests {
    use super::{
        MIN_TAB_WIDTH, OPEN_TIME, OVERFLOW_WIDTH, Slot, TabMotion, drop_group, drop_position, grab_offset, open_progress, pick, present_room,
        strip_slots, tab_layout,
    };
    use egui::{Rect, pos2};
    use figcraft_engine::tab_groups::TabGroups;

    fn row(n: usize) -> Vec<(usize, Rect)> {
        (0..n).map(|index| (index, Rect::from_min_max(pos2(index as f32 * 120.0, 0.0), pos2((index + 1) as f32 * 120.0, 40.0)))).collect()
    }

    #[test]
    fn a_groups_header_comes_before_its_tabs_and_folding_hides_them() {
        let mut groups = TabGroups::default();
        let g = groups.create(&[11, 12], String::new(), None, false);
        let shown = [(0, 10), (1, 11), (2, 12), (3, 13)];
        let (slots, views) = strip_slots(&groups, &shown, 2);
        assert_eq!(slots, [Slot::Tab(0), Slot::Group(0), Slot::Tab(1), Slot::Tab(2), Slot::Tab(3)]);
        assert!(views[0].front && views[0].tabs == 2 && views[0].label().contains('2'), "unnamed, it shows how many tabs it holds");
        groups.list.iter_mut().filter(|x| x.id == g).for_each(|x| x.folded = true);
        let (slots, _) = strip_slots(&groups, &shown, 0);
        assert_eq!(slots, [Slot::Tab(0), Slot::Group(0), Slot::Tab(3)]);
    }

    #[test]
    fn picking_tabs_toggles_them_or_takes_a_run() {
        let order = [1, 2, 3, 4];
        let mut picks = Vec::new();
        pick(&mut picks, &order, Some(1), 3, false);
        assert_eq!(picks, [1, 3], "the tab in front comes along");
        pick(&mut picks, &order, Some(1), 3, false);
        assert_eq!(picks, [1]);
        pick(&mut picks, &order, Some(4), 2, true);
        assert_eq!(picks, [2, 3, 4]);
    }

    #[test]
    fn a_dropped_tab_joins_the_group_around_it_and_leaves_its_own_past_its_edge() {
        let visible = row(5);
        // Tabs 1 to 3 are a group.
        let group_of = |i: usize| (1..=3).contains(&i).then_some(7);
        assert_eq!(drop_group(&visible, 0, 250.0, group_of), Some(7), "between two of its tabs");
        assert_eq!(drop_group(&visible, 4, 30.0, group_of), None, "before the group");
        assert_eq!(drop_group(&visible, 3, 590.0, group_of), None, "a member past the group's end leaves");
        assert_eq!(drop_group(&visible, 1, 410.0, group_of), Some(7), "a member at the group's edge stays");
    }

    #[test]
    fn many_presentation_tabs_stay_inside_their_share_of_the_strip() {
        let preferred = vec![260.0; 8];
        let room = 900.0;
        let layout = tab_layout(&preferred, present_room(room, &preferred, true), Some(7));
        assert!(layout.overflow);
        assert!(layout.first <= 7 && 7 < layout.first + layout.widths.len());
        assert!(layout.widths.iter().all(|&width| width >= MIN_TAB_WIDTH));
        assert!(layout.widths.iter().sum::<f32>() + OVERFLOW_WIDTH <= room / 2.0 + 0.01);
        assert_eq!(present_room(room, &preferred, false), room);
        assert_eq!(present_room(room, &[200.0], true), 200.0);
    }

    #[test]
    fn tabs_shrink_to_fit_before_overflowing() {
        let preferred = vec![120.0; 10];
        let layout = tab_layout(&preferred, 1100.0, Some(5));
        assert!(!layout.overflow);
        assert_eq!(layout.first, 0);
        assert_eq!(layout.widths.len(), preferred.len());
        assert!(layout.widths.iter().all(|&width| (width - 110.0).abs() < 0.01));
    }

    #[test]
    fn excess_tabs_leave_room_for_overflow_and_keep_the_active_tab_visible() {
        let preferred = vec![120.0; 24];
        let available = 1100.0;
        let layout = tab_layout(&preferred, available, Some(23));
        assert!(layout.overflow);
        assert!(layout.first <= 23 && 23 < layout.first + layout.widths.len());
        assert!(layout.widths.iter().all(|&width| width >= MIN_TAB_WIDTH));
        assert!(layout.widths.iter().sum::<f32>() + OVERFLOW_WIDTH <= available + 0.01);
    }

    #[test]
    fn drop_position_places_a_tab_between_its_neighbors() {
        let at = |k: usize| Rect::from_min_max(pos2(k as f32 * 120.0, 0.0), pos2((k + 1) as f32 * 120.0, 40.0));
        let visible = (0..4).map(|index| (index, index, at(index))).collect::<Vec<_>>();
        assert_eq!(drop_position(&visible, 0, 330.0).map(|(to, _)| to), Some(2));
        assert_eq!(drop_position(&visible, 3, 30.0).map(|(to, _)| to), Some(0));
        // Tabs 0 and 1, then a folded group's header standing for tabs 2 to 4, then tab 5.
        let places = [(0, 0, at(0)), (1, 1, at(1)), (2, 4, at(2)), (5, 5, at(3))];
        assert_eq!(drop_position(&places, 0, 380.0).map(|(to, _)| to), Some(4), "past all of the folded group's tabs");
        assert_eq!(drop_position(&places, 5, 230.0).map(|(to, _)| to), Some(2), "before all of them");
    }

    /// A tab dragged off the strip holds its new window by that window's one tab: 60 in from its
    /// left edge, or mirrored 60 in from its right edge.
    #[test]
    fn a_detached_tab_holds_its_window_at_the_strips_start() {
        // Home's 48 after the strip's 8-point margin, as in a window with no window buttons there.
        assert_eq!(grab_offset(800.0, false, 56.0, super::HEIGHT).x, 60.0);
        assert_eq!(grab_offset(800.0, true, 56.0, super::HEIGHT).x, 740.0);
        // Window buttons 138 wide at the strip's start push the tab, and the grab, along.
        assert_eq!(grab_offset(800.0, true, 194.0, super::HEIGHT).x, 602.0);
        assert_eq!(grab_offset(800.0, true, 56.0, super::HEIGHT).y, grab_offset(800.0, false, 56.0, super::HEIGHT).y);
    }

    #[test]
    fn new_tabs_animate_unless_motion_is_reduced() {
        let mut motion = TabMotion::default();
        motion.begin_frame([1].into_iter(), 0.0, false);
        assert!(motion.opening.is_empty(), "the tabs open at start-up don't animate");
        motion.begin_frame([1, 2].into_iter(), 1.0, false);
        assert_eq!(open_progress(&motion.opening, 2, 1.0), 0.0);
        assert_eq!(open_progress(&motion.opening, 1, 1.0), 1.0);
        motion.begin_frame([1, 2].into_iter(), 1.0 + 2.0 * OPEN_TIME, false);
        assert!(motion.opening.is_empty(), "the animation ends");
        motion.begin_frame([1, 2, 3].into_iter(), 2.0, true);
        assert!(motion.opening.is_empty(), "Reduce motion opens tabs at once");
    }

    /// The bar fits the lights AppKit drew: they sit on its centre line and the content starts
    /// past them. Without lights (full screen, other systems) it is the usual bar with no inset.
    #[test]
    fn the_bar_follows_the_measured_lights() {
        use craft_window::policy::MacInset;
        for centre in [14.0, 16.0] {
            let lights = MacInset { leading: 70.0 + centre, centre_from_top: centre, lights_right: false };
            let fit = super::fit(Some(lights), 1.0);
            assert_eq!(fit.height / 2.0, centre, "the lights' centre is the bar's centre");
            assert!(fit.inset >= 70.0, "the content starts past the buttons");
            for zoom in crate::ui_scale::SIZES.map(|z| z as f32) {
                let scaled = super::fit(Some(lights), zoom);
                assert!((scaled.inset * zoom - fit.inset).abs() < 1e-3, "at {zoom}x the content starts past the buttons on screen");
                // However large the interface, the lights stay on the bar's centre line and its icons fit in it.
                assert!((scaled.height * zoom / 2.0 - centre).abs() < 1e-3, "at {zoom}x the bar's centre on screen is the lights'");
                let bar = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, scaled.height));
                assert!(super::icon_in(bar).y < scaled.height && super::icon_in(bar).y > 0.0, "at {zoom}x the icons fit the bar");
            }
        }
        // Lights at the right (a right-to-left system language) leave the start of an unmirrored
        // strip free and push the start of a mirrored one.
        let right = super::fit(Some(MacInset { leading: 86.0, centre_from_top: 16.0, lights_right: true }), 1.0);
        let left = super::fit(Some(MacInset { leading: 86.0, centre_from_top: 16.0, lights_right: false }), 1.0);
        assert!(right.start_inset(false) < left.start_inset(false));
        assert!(right.start_inset(true) > left.start_inset(true));
        for zoom in [0.75, 1.0, 1.25] {
            let none = super::fit(None, zoom);
            assert_eq!((none.height, none.inset), (super::HEIGHT, 0.0), "no lights: the usual bar at {zoom}x");
        }
    }
}
