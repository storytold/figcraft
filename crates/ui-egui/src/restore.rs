//! Session restore in the interface (the engine's [`figcraft_engine::restore`] has the tabs): each
//! window's place on screen, state and panels are kept with the preferences as they change, and
//! put back when `session.restore` opened the tabs again. A window comes back where it was only
//! where a screen still shows it ([`place`]).

use egui::{Context, Pos2, Vec2, ViewportCommand, ViewportId};
use figcraft_engine::restore::{Placed, SavedPlace, SavedSession, SavedTab, SavedWindow};
use serde_json::{Value, json};

use crate::{FigApp, LeftTab, RightTab, ToastClock, UiState};

/// How much of a window's top strip (where it is grabbed to move it) a screen must show for the
/// window to count as on it: this high, and this wide (or the whole window, when narrower).
const STRIP: f32 = 32.0;
const HOLD: f32 = 120.0;

/// The seconds at most between two writes of a session that keeps changing, and how long after
/// windows were put back a crash still counts as one during the restore.
const WRITE_EVERY: f64 = 1.0;
const SETTLED_AFTER: f64 = 1.0;

/// How many times at most a restored window is moved again onto its place in pixels, how many
/// seconds apart (the system moves it, and changes its scale, a while after it is asked), and how
/// long it is waited for ([`Geometry::settle`]).
pub(crate) const SETTLE_MOVES: u8 = 4;
pub(crate) const SETTLE_EVERY: f64 = 0.25;
pub(crate) const SETTLE_WAIT: f64 = 3.0;

/// Where a window is: its outer position and inner size while it is neither maximized nor full
/// screen (in the points of the screen it is on), and those states.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub pos: Option<Pos2>,
    pub size: Vec2,
    pub maximized: bool,
    pub fullscreen: bool,
    /// The pixels a point `pos` and `size` are in (the screen's scale times the interface's size);
    /// `None`: not known (they are taken as the main window's points).
    pub scale: Option<f32>,
    /// A restored window on its way to its place ([`Geometry::settle`]).
    pub(crate) settle: Option<Settle>,
}

/// A restored window on its way: its place in pixels, `[x, y, width, height]`, and the screen
/// that is on (pixels); how many more times it is moved there, and when next (UI clock); when it
/// stops being waited for; and the states it takes once it is on that screen (it travels without
/// them, so it reaches its own screen first).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settle {
    px: [f32; 4],
    screen: Option<[f32; 4]>,
    moves: u8,
    next: f64,
    until: Option<f64>,
    maximized: bool,
    fullscreen: bool,
}

impl Default for Geometry {
    fn default() -> Self {
        Self { pos: None, size: Vec2::new(1280.0, 800.0), maximized: false, fullscreen: false, scale: None, settle: None }
    }
}

/// `r` times `k`.
fn times(r: [f32; 4], k: f32) -> [f32; 4] {
    r.map(|n| n * k)
}

/// A pixels-a-point that is one.
fn scale_ok(n: &f32) -> bool {
    n.is_finite() && *n > 0.0
}

impl Geometry {
    /// Follow the window drawing now. A minimized window says nothing about where it is; nor does
    /// a frame without the window's rectangles, which leaves its place and scale as they were.
    pub(crate) fn track(&mut self, ctx: &Context) {
        ctx.input(|i| {
            let v = i.viewport();
            self.maximized = v.maximized.unwrap_or(self.maximized);
            self.fullscreen = v.fullscreen.unwrap_or(self.fullscreen);
            if v.minimized == Some(true) || self.maximized || self.fullscreen || (v.outer_rect.is_none() && v.inner_rect.is_none()) {
                return;
            }
            let ppp = Some(i.pixels_per_point).filter(scale_ok);
            // What isn't measured now keeps its place in pixels, in the points measured now.
            if let (Some(was), Some(now)) = (self.scale, ppp) {
                let k = was / now;
                self.pos = self.pos.map(|p| Pos2::new(p.x * k, p.y * k));
                self.size *= k;
            }
            self.pos = v.outer_rect.map(|r| r.min).or(self.pos);
            self.size = v.inner_rect.map_or(self.size, |r| r.size());
            self.scale = ppp.or(self.scale);
        });
    }

    fn rect(&self) -> Option<[f32; 4]> {
        self.pos.map(|p| [p.x, p.y, self.size.x, self.size.y])
    }

    /// Maximized, or to be once it is at its place.
    pub(crate) fn left_maximized(&self) -> bool {
        self.maximized || self.settle.is_some_and(|s| s.maximized)
    }

    /// Full screen, or to be once it is at its place.
    pub(crate) fn left_fullscreen(&self) -> bool {
        self.fullscreen || self.settle.is_some_and(|s| s.fullscreen)
    }

    /// The screen showing most of the window, in the window's points (`monitors`: the screens in
    /// the main window's points; `screens`: the same in pixels, with their scales).
    fn monitor(&self, monitors: &[[f32; 4]], screens: &[Screen]) -> Option<[f32; 4]> {
        let rect = self.rect()?;
        match self.scale {
            Some(s) if !screens.is_empty() => {
                let px: Vec<[f32; 4]> = screens.iter().map(|m| m.px).collect();
                monitor_of(times(rect, s), &px).map(|m| times(m, 1.0 / s))
            }
            _ => monitor_of(rect, monitors),
        }
    }

    /// As saved, fitted to the screens there are now: one saved with its screen's scale is placed
    /// in pixels and opens in the points of the screen it lands on, neither maximized nor full
    /// screen until it is there ([`Geometry::settle`]); one saved without, in the main window's
    /// points (`monitors`).
    fn of(saved: &SavedWindow, monitors: &[[f32; 4]], screens: &[Screen]) -> Self {
        if let (Some(r), Some(s)) = (saved.rect, saved.scale)
            && !screens.is_empty()
        {
            let (r, t) = place_on(r, saved.monitor, s, screens);
            let px = times(r, t);
            let all: Vec<[f32; 4]> = screens.iter().map(|m| m.px).collect();
            let settle = Settle {
                px,
                screen: monitor_of(px, &all),
                moves: SETTLE_MOVES,
                next: 0.0,
                until: None,
                maximized: saved.maximized,
                fullscreen: saved.fullscreen,
            };
            return Self {
                pos: Some(Pos2::new(r[0], r[1])),
                size: Vec2::new(r[2], r[3]),
                maximized: false,
                fullscreen: false,
                scale: Some(t),
                settle: Some(settle),
            };
        }
        let rect = saved.rect.map(|r| place(r, saved.monitor, monitors));
        Self {
            pos: rect.map(|r| Pos2::new(r[0], r[1])),
            size: rect.map_or(Self::default().size, |r| Vec2::new(r[2], r[3])),
            maximized: saved.maximized,
            fullscreen: saved.fullscreen,
            scale: saved.scale,
            settle: None,
        }
    }

    /// A restored window on its way to its place in pixels (the system may have put it there at
    /// another screen's scale than the one it landed on) is moved there again, in the points it
    /// has now: a few times at most, [`SETTLE_EVERY`] seconds apart, while it is still in its state
    /// from before not at all. It takes the state it was left in once it is at its place, or once
    /// it is on its screen after the last move. When it is grabbed, or not on its screen after
    /// [`SETTLE_WAIT`] seconds, it takes that state only if it is on its screen; otherwise it stays
    /// as it is. While it is minimized (it says nothing of where it is then), or its rectangles
    /// come without a usable scale, it is waited for the same way. A window that isn't minimized
    /// and has no rectangles is on a system that can't say where windows are (it places them
    /// itself, as Wayland does): there is nothing to wait for, and it takes its state at once.
    pub(crate) fn settle(&mut self, ctx: &Context) {
        let Some(mut s) = self.settle.take() else { return };
        let (now, ppp, outer, inner, minimized, held) = ctx.input(|i| {
            let v = i.viewport();
            (i.time, i.pixels_per_point, v.outer_rect, v.inner_rect, v.minimized == Some(true), i.pointer.any_down())
        });
        let until = *s.until.get_or_insert(now + SETTLE_WAIT);
        let unplaceable = !minimized && outer.is_none() && inner.is_none();
        if unplaceable {
            self.enter(ctx, s);
            return;
        }
        let (Some(outer), Some(inner), false, true) = (outer, inner, minimized, scale_ok(&ppp)) else {
            if now >= until {
                log::info!("session restore: a window never said where it is; it stays as it is, without its state");
            } else {
                self.settle = Some(s);
                crate::repaint_in(ctx, SETTLE_EVERY / 2.0);
            }
            return;
        };
        // Within a pixel or two: the system rounds.
        let near = |a: f32, b: f32| (a - b).abs() <= 2.0;
        let (at, size) = (outer.min * ppp, inner.size() * ppp);
        let before = self.maximized || self.fullscreen;
        let moved = near(at.x, s.px[0]) && near(at.y, s.px[1]);
        let sized = near(size.x, s.px[2]) && near(size.y, s.px[3]);
        let middle = outer.center() * ppp;
        let on_screen = !before && s.screen.is_none_or(|m| middle.x >= m[0] && middle.x < m[0] + m[2] && middle.y >= m[1] && middle.y < m[1] + m[3]);
        if (!before && moved && sized) || (on_screen && s.moves == 0 && now >= s.next) {
            self.enter(ctx, s);
            return;
        }
        if held || now >= until {
            if on_screen {
                self.enter(ctx, s);
            } else {
                log::info!("session restore: a window didn't reach its screen; it stays as it is, without its state");
            }
            return;
        }
        if !before && s.moves > 0 && now >= s.next {
            if !moved {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(s.px[0] / ppp, s.px[1] / ppp)));
            }
            if !sized {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(s.px[2] / ppp, s.px[3] / ppp)));
            }
            s.moves -= 1;
            s.next = now + SETTLE_EVERY;
        }
        self.settle = Some(s);
        crate::repaint_in(ctx, SETTLE_EVERY / 2.0);
    }

    /// At its place: the restored window takes the state it was left in.
    fn enter(&mut self, ctx: &Context, s: Settle) {
        if s.maximized && !self.maximized {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            self.maximized = true;
        }
        if s.fullscreen && !self.fullscreen {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
            self.fullscreen = true;
        }
    }

    pub(crate) fn json(&self, monitors: &[[f32; 4]], screens: &[Screen]) -> Value {
        json!({
            "rect": self.rect(),
            "scale": self.scale,
            "maximized": self.left_maximized(),
            "fullscreen": self.left_fullscreen(),
            "monitor": self.monitor(monitors, screens),
        })
    }
}

/// A screen there is now: `[x, y, width, height]` in pixels, and its pixels a point (its scale
/// times the interface's size).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub px: [f32; 4],
    pub ppp: f32,
}

/// The screens at `px` (`[x, y, width, height]` in pixels), each with its own scale of `scales`
/// (in the same order) times the interface's size `zoom`; one whose scale isn't known takes the
/// main window's pixels a point, `main`.
pub fn screens(px: &[[f32; 4]], scales: &[f32], main: f32, zoom: f32) -> Vec<Screen> {
    if !scale_ok(&main) {
        return Vec::new();
    }
    let zoom = Some(zoom).filter(scale_ok).unwrap_or(1.0);
    let scale = |i: usize| scales.get(i).map(|s| s * zoom).filter(scale_ok).unwrap_or(main);
    px.iter().enumerate().map(|(i, m)| Screen { px: *m, ppp: scale(i) }).collect()
}

/// `monitors` (the app's look-up, in the main window's points) in pixels: by the main window's
/// pixels a point they were measured at (`at`, as the app says), which may not be its scale now
/// (`main`, taken when the app doesn't say).
pub(crate) fn measure(monitors: &[[f32; 4]], at: Option<f32>, main: f32) -> Vec<[f32; 4]> {
    let Some(k) = at.filter(scale_ok).or(Some(main).filter(scale_ok)) else { return Vec::new() };
    monitors.iter().map(|m| times(*m, k)).collect()
}

/// Where a window saved at `rect` on screen `monitor`, both in the points of its screen then (at
/// `scale` pixels a point), opens on `screens`: [`place`]d in pixels, then in the points of the
/// screen showing most of it there. That rectangle, and that screen's pixels a point.
pub fn place_on(rect: [f32; 4], monitor: Option<[f32; 4]>, scale: f32, screens: &[Screen]) -> ([f32; 4], f32) {
    if !(scale.is_finite() && scale > 0.0) {
        return (rect, scale);
    }
    let here: Vec<[f32; 4]> = screens.iter().map(|m| times(m.px, 1.0 / scale)).collect();
    let placed = place(rect, monitor, &here);
    let on = monitor_of(placed, &here);
    let to = screens.iter().zip(&here).find(|(_, h)| Some(**h) == on).map_or(scale, |(m, _)| m.ppp);
    (times(placed, scale / to), to)
}

/// How much of `[x, y, width, height]` rectangles `a` and `b` share: width and height.
fn shared(a: [f32; 4], b: [f32; 4]) -> (f32, f32) {
    let side = |a0: f32, al: f32, b0: f32, bl: f32| ((a0 + al).min(b0 + bl) - a0.max(b0)).max(0.0);
    (side(a[0], a[2], b[0], b[2]), side(a[1], a[3], b[1], b[3]))
}

/// The screen showing most of `rect`.
pub fn monitor_of(rect: [f32; 4], monitors: &[[f32; 4]]) -> Option<[f32; 4]> {
    let area = |m: &[f32; 4]| {
        let (w, h) = shared(rect, *m);
        w * h
    };
    monitors.iter().copied().filter(|m| area(m) > 0.0).max_by(|a, b| area(a).total_cmp(&area(b)))
}

/// Where a window saved at `rect` (`[x, y, width, height]`) on screen `monitor` opens on the
/// screens there are now: where it was while a screen shows enough of its top strip to grab;
/// otherwise moved onto its screen if that is still there, else the nearest one, and no larger
/// than it. With no screens known it stays as saved.
pub fn place(rect: [f32; 4], monitor: Option<[f32; 4]>, monitors: &[[f32; 4]]) -> [f32; 4] {
    let [x, y, w, h] = rect;
    let sane = |m: &&[f32; 4]| m.iter().all(|n| n.is_finite()) && m[2] >= 1.0 && m[3] >= 1.0;
    let monitors: Vec<[f32; 4]> = monitors.iter().filter(sane).copied().collect();
    if monitors.is_empty() || !rect.iter().all(|n| n.is_finite()) {
        return rect;
    }
    let grabbable = |m: &[f32; 4]| {
        let (sw, sh) = shared([x, y, w, STRIP.min(h)], *m);
        sw >= HOLD.min(w) && sh >= (STRIP / 2.0).min(h)
    };
    if monitors.iter().any(grabbable) {
        return rect;
    }
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let away = |m: &[f32; 4]| (m[0] + m[2] / 2.0 - cx).hypot(m[1] + m[3] / 2.0 - cy);
    let same = |m: &&[f32; 4]| monitor.is_some_and(|s| m.iter().zip(s).all(|(a, b)| (a - b).abs() < 1.0));
    let Some(m) = monitors.iter().find(same).or_else(|| monitors.iter().min_by(|a, b| away(a).total_cmp(&away(b)))) else { return rect };
    let (w, h) = (w.min(m[2]), h.min(m[3]));
    [x.clamp(m[0], m[0] + m[2] - w), y.clamp(m[1], m[1] + m[3] - h), w, h]
}

/// The left panel's tab; one that is there only while something runs (plugins, the agent) or
/// that a build may lack comes back as the file's layers.
fn left_id(t: LeftTab) -> &'static str {
    if t == LeftTab::Assets { "assets" } else { "file" }
}

fn right_id(t: RightTab) -> &'static str {
    match t {
        RightTab::Design => "design",
        RightTab::Prototype => "prototype",
        RightTab::Inspect => "inspect",
    }
}

/// Put a saved window's panels back into `ui`.
fn panels(ui: &mut UiState, saved: &SavedWindow) {
    ui.left_tab = if saved.left_tab == "assets" { LeftTab::Assets } else { LeftTab::File };
    ui.right_tab = match saved.right_tab.as_str() {
        "prototype" => RightTab::Prototype,
        "inspect" => RightTab::Inspect,
        _ => RightTab::Design,
    };
    ui.left_collapsed = saved.left_collapsed;
    if let Some([left, right]) = saved.panel_widths {
        let within = |w: f32, range: std::ops::RangeInclusive<f32>| w.clamp(*range.start(), *range.end());
        (ui.left_width, ui.right_width) = (within(left, crate::LEFT_PANEL), within(right, crate::RIGHT_PANEL));
    }
}

/// Where the Agent tab's conversation is in a window of its own, when it was moved out of window
/// `id` (`None`: whichever window it was moved out of).
fn agent_window(app: &FigApp, id: Option<u64>) -> Option<SavedPlace> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = app.chat.popped.as_ref().filter(|p| id.is_none_or(|id| p.home == id)) {
        let geo = &p.geo;
        return Some(SavedPlace {
            rect: geo.rect(),
            maximized: geo.left_maximized(),
            monitor: geo.monitor(&app.monitors, &app.restore.screens),
            scale: geo.scale.filter(|_| geo.rect().is_some()),
            size: Some([geo.size.x, geo.size.y]).filter(|s| s.iter().all(|n| n.is_finite() && *n > 0.0)),
        });
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, id);
    None
}

/// The Agent tab's conversation goes back into its own window where it was, when it had been
/// moved out of `saved`, now window `id`.
fn agent_back(app: &mut FigApp, ctx: &Context, id: u64, saved: &SavedWindow) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(place) = &saved.agent_window {
        let at = SavedWindow { rect: place.rect, maximized: place.maximized, monitor: place.monitor, scale: place.scale, ..SavedWindow::default() };
        let mut geo = Geometry::of(&at, &app.monitors, &app.restore.screens);
        // Saved without a place (a system that doesn't say where windows are): the size it had,
        // or the chat's own default, not an editor window's.
        if place.rect.is_none() {
            geo.size = place.size.map_or(crate::chat::WINDOW_SIZE, |[w, h]| egui::vec2(w, h));
        }
        crate::chat::restore_window(app, ctx, id, geo);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx, id, saved);
}

/// The windows and tabs open now (the main window draws: `app.ui` is its own).
pub(crate) fn snapshot(app: &FigApp) -> SavedSession {
    let wins = &app.windows;
    let window = |id: u64, geo: &Geometry, ui: &UiState, active: Option<u64>| {
        let open: Vec<(u64, SavedTab)> =
            app.session.docs.iter().filter(|d| wins.of(d.uid) == id).filter_map(|d| Some((d.uid, app.session.saved_tab(d)?))).collect();
        // Online files still on their way back stay tabs of their windows, in their places (of the
        // main window, when theirs is gone), and in their groups.
        let (mut tabs, front, groups) = app.session.saved_window_tabs(open, active, |k| wins.restored(k) == id);
        tabs.truncate(figcraft_engine::restore::MAX_TABS);
        SavedWindow {
            rect: geo.rect(),
            maximized: geo.left_maximized(),
            fullscreen: geo.left_fullscreen(),
            monitor: geo.monitor(&app.monitors, &app.restore.screens),
            scale: geo.scale.filter(|_| geo.rect().is_some()),
            front: front.filter(|i| *i < tabs.len()).unwrap_or(0),
            tabs,
            left_tab: left_id(ui.left_tab).into(),
            right_tab: right_id(ui.right_tab).into(),
            left_collapsed: ui.left_collapsed,
            panel_widths: Some([ui.left_width, ui.right_width]),
            groups,
            agent_window: agent_window(app, Some(id)),
        }
    };
    let main = window(0, &wins.main, &app.ui, app.session.ds().ok().map(|d| d.uid));
    let others = wins.list.iter().map(|w| window(w.id, &w.geo, &w.pane.ui, w.active)).filter(|w| !w.tabs.is_empty());
    let mut windows: Vec<SavedWindow> = std::iter::once(main).chain(others).take(figcraft_engine::restore::MAX_WINDOWS).collect();
    // The chat's own window is kept even when the window it was moved out of isn't (it holds only
    // files never saved): it comes back with the main window.
    if windows.iter().all(|w| w.agent_window.is_none())
        && let Some(first) = windows.first_mut()
    {
        first.agent_window = agent_window(app, None);
    }
    SavedSession { windows }
}

/// After the main window drew: keep the session with the preferences when it changed (at once,
/// then at most every [`WRITE_EVERY`] seconds while it keeps changing; nothing while it doesn't),
/// and tell the app once a restore has settled.
pub(crate) fn keep(app: &mut FigApp, ctx: &Context) {
    // The browser keeps no preferences: nothing to keep a session in.
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let now = ctx.input(|i| i.time);
    if let Some(at) = app.restore.settles {
        if now >= at {
            app.restore.settles = None;
            app.services.restoring(false);
        } else {
            crate::repaint_in(ctx, at - now);
        }
    }
    // A window on its way out isn't how the app was left.
    if app.ui.quit || app.session.restore.placing.is_some() {
        return;
    }
    let session = snapshot(app);
    // While the last run's session is on offer, a run with no tabs of its own keeps it: a quit
    // before the offer is taken mustn't lose it. Opening a file (or the offer) replaces it.
    let keeps_offer = session.tabs() == 0 && app.restore_offered();
    if session != app.session.prefs.session && !keeps_offer {
        app.session.prefs.session = session;
        app.restore.unsaved = true;
    }
    if !app.restore.unsaved {
        return;
    }
    // Not while something is dragged (a panel's edge): the frame it is let go in writes.
    if ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    if now < app.restore.next_write {
        crate::repaint_in(ctx, app.restore.next_write - now);
        return;
    }
    app.restore.unsaved = false;
    app.restore.next_write = now + WRITE_EVERY;
    app.save_prefs();
}

/// What the interface remembers between frames about keeping and restoring the session.
#[derive(Default)]
pub struct Restore {
    /// The saved session changed and isn't written yet; when (UI clock) it may be written next.
    unsaved: bool,
    next_write: f64,
    /// When (UI clock) the restore under way counts as done (the app's crash guard goes then).
    settles: Option<f64>,
    /// The tab each restored window (its number in the saved session) showed when it was put
    /// back: an online file that was in front comes to the front when it arrives only while its
    /// window still shows that (nobody picked another tab meanwhile).
    shown: Vec<(usize, Option<u64>)>,
    /// Restored from the home screen with only online files on their way: the first to arrive
    /// leaves the home screen.
    leave_home: bool,
    /// The main window's tab before this frame's live events: a file that arrives from its
    /// server is put in front of it, which is undone unless it is to be in front.
    pub(crate) main_was: Option<u64>,
    /// The screens there are, in pixels with their scales, as the main window's frame last saw
    /// them ([`screens`]).
    pub(crate) screens: Vec<Screen>,
}

impl FigApp {
    /// Restore the session on offer (the home screen's button): the app's crash guard is up
    /// first, so a crash on the way starts the next run without restoring.
    pub fn restore_last(&mut self) {
        self.services.restoring(true);
        let _ = self.run("session.restore", json!({}));
        self.ui.home = !self.has_files();
        self.restore.leave_home = self.ui.home && self.session.restore.joining().next().is_some();
    }

    /// The last run's session is on offer (this run started without it).
    pub fn restore_offered(&self) -> bool {
        self.session.restore.last.as_ref().is_some_and(|s| s.tabs() > 0)
    }

    /// The saved session and what restoring knows (`ui.inspect`'s `session`).
    pub(crate) fn inspect_session(&self) -> Value {
        json!({
            "saved": self.session.prefs.session,
            "startOnHome": self.session.prefs.start_on_home,
            "offered": self.restore_offered(),
            "joining": self.session.restore.joining().count(),
            "unreachable": self.session.restore.unreachable_tabs().filter(|u| self.session.docs.iter().any(|d| d.uid == u.uid)).count(),
            "monitors": self.monitors,
            "monitorScales": self.monitor_scales,
        })
    }
}

/// The main window's frame begins: put the windows `session.restore` opened the tabs of where
/// they were, and restored online files that arrived since into theirs.
pub(crate) fn begin(app: &mut FigApp, ctx: &Context) {
    let px = measure(&app.monitors, app.monitors_ppp, ctx.pixels_per_point());
    app.restore.screens = screens(&px, &app.monitor_scales, ctx.pixels_per_point(), ctx.zoom_factor());
    app.windows.main.settle(ctx);
    if let Some((placed, missing)) = app.session.restore.placing.take() {
        apply(app, ctx, placed);
        if missing > 0 {
            // With what is waiting to be said (documents recovered after a crash), not instead.
            let said = app
                .ui
                .toast
                .take()
                .filter(|(_, clock)| *clock == ToastClock::Raised)
                .map(|(m, _)| {
                    format!(
                        "{m}
"
                    )
                })
                .unwrap_or_default();
            app.toast(said + &crate::i18n::trn("{n} files couldn't be reopened", missing, &[]));
        }
        app.restore.settles = Some(ctx.input(|i| i.time) + SETTLED_AFTER);
    }
    if app.session.restore.joining().next().is_none() {
        app.restore.leave_home = false;
        if !app.session.restore.retrying() {
            return;
        }
    }
    for a in app.session.restore_arrivals() {
        // A file Try again joined goes where its tab is, in front where that tab was.
        let id = a.replaces.map_or_else(|| app.windows.restored(a.window), |was| app.windows.of(was));
        let now = if id == 0 { app.restore.main_was } else { shown(app, id) };
        let left = match a.replaces {
            Some(was) => Some(Some(was)),
            None => app.restore.shown.iter().find(|(k, _)| *k == a.window).map(|(_, uid)| *uid),
        };
        // Nobody picked another tab there since the restore put it back.
        let untouched = left.is_some_and(|uid| uid == now);
        let front = (a.front || a.replaces.is_some()) && untouched;
        if !(front && id == 0) && shown(app, 0) == Some(a.uid) {
            let was = app.restore.main_was.and_then(|u| app.session.docs.iter().position(|d| d.uid == u));
            app.session.active = was.unwrap_or(app.session.active);
        }
        crate::windows::take_tabs(app, id, &[a.uid], front.then_some(a.uid));
        // What the window shows now is the restore's doing, not a pick (the first tab to arrive in
        // a window showing nothing shows): one in front that arrives later still comes to the front.
        if untouched {
            let after = shown(app, id);
            if id == 0 {
                app.restore.main_was = after;
            }
            if a.replaces.is_none()
                && let Some(s) = app.restore.shown.iter_mut().find(|(k, _)| *k == a.window)
            {
                s.1 = after;
            }
        }
        if std::mem::take(&mut app.restore.leave_home) {
            app.ui.home = false;
        }
        ctx.request_repaint_of(crate::windows::viewport(id));
    }
    // One that couldn't be joined says so.
    if let Some(m) = app.session.message.take() {
        app.toast(m);
    }
}

/// The tab window `id` shows (the main window draws: the session's file is its own).
fn shown(app: &FigApp, id: u64) -> Option<u64> {
    if id == 0 { app.session.ds().ok().map(|d| d.uid) } else { app.windows.list.iter().find(|w| w.id == id).and_then(|w| w.active) }
}

fn apply(app: &mut FigApp, ctx: &Context, placed: Vec<Placed>) {
    // One window (the browser): every tab stays here.
    let one = ctx.embed_viewports();
    let mut any = false;
    // A file opened since (one the app was started with) stays in front.
    let active = app.session.ds().ok().map(|d| d.uid);
    let keep_front = active.is_some_and(|a| !placed.iter().any(|p| p.docs.contains(&a)));
    for w in &mut app.windows.list {
        w.restored = None;
    }
    for (k, p) in placed.iter().enumerate() {
        any |= !p.docs.is_empty();
        let geo = Geometry::of(&p.saved, &app.monitors, &app.restore.screens);
        if k == 0 {
            let (root, now) = (ViewportId::ROOT, app.windows.main);
            let send = |cmd| ctx.send_viewport_cmd_to(root, cmd);
            // A window is placed while it is neither maximized nor full screen: it leaves a
            // state first and enters one last, and one it stays in keeps the place under it. One
            // saved with its screen's scale enters its state once it is on that screen
            // ([`Geometry::settle`]).
            if now.fullscreen && !geo.fullscreen {
                send(ViewportCommand::Fullscreen(false));
            }
            if now.maximized && !geo.maximized {
                send(ViewportCommand::Maximized(false));
            }
            let stays = (now.maximized && geo.maximized) || (now.fullscreen && geo.fullscreen);
            if let Some(pos) = geo.pos.filter(|_| !stays) {
                // It moves in the points of the screen it is on now, and takes its size in those
                // of the screen it lands on.
                let now = ctx.pixels_per_point();
                let pos = geo.scale.filter(scale_ok).filter(|_| scale_ok(&now)).map_or(pos, |s| pos * (s / now));
                send(ViewportCommand::OuterPosition(pos));
                send(ViewportCommand::InnerSize(geo.size));
            }
            if geo.maximized && !now.maximized {
                send(ViewportCommand::Maximized(true));
            }
            if geo.fullscreen && !now.fullscreen {
                send(ViewportCommand::Fullscreen(true));
            }
            app.windows.main = Geometry { pos: geo.pos.or(app.windows.main.pos), ..geo };
            panels(&mut app.ui, &p.saved);
            app.session.prefs.panel_widths = (app.ui.left_width, app.ui.right_width);
            crate::windows::take_tabs(app, 0, &p.docs, p.front.filter(|_| !keep_front));
            agent_back(app, ctx, 0, &p.saved);
        } else if one || (p.docs.is_empty() && !app.session.restore.joining().any(|(w, _)| w == k)) {
            // Its tabs (none open yet) are the main window's, and so is the chat's own window.
            crate::windows::take_tabs(app, 0, &p.docs, None);
            agent_back(app, ctx, 0, &p.saved);
        } else {
            let mut ui = UiState { title_bar: app.ui.title_bar, ..UiState::default() };
            panels(&mut ui, &p.saved);
            let id = crate::windows::push(app, ui, geo);
            if let Some(w) = app.windows.list.last_mut() {
                w.restored = Some(k);
            }
            crate::windows::take_tabs(app, id, &p.docs, p.front);
            agent_back(app, ctx, id, &p.saved);
        }
    }
    app.windows.focused = 0;
    // A file opened since (`keep_front`) stays in front of the main window when others arrive.
    app.restore.shown = (0..placed.len())
        .map(|k| (k, app.windows.restored(k)))
        .filter(|(_, id)| *id != 0 || !keep_front)
        .map(|(k, id)| (k, shown(app, id)))
        .collect();
    if any {
        app.ui.home = false;
    }
}
