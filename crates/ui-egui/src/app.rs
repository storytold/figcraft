use super::clock::{
    AUTO_SAVE_BLOCKED_SECS, AUTO_SAVE_RETRY_SECS, AUTO_SAVE_SECS, AUTOSAVE_SECS, CJK_CHANGES, FrameClock, TOAST_SECS, ToastClock, repaint_in,
};
use super::open::open_extensions;
use super::services::{DialogFuture, PickFuture, Picked, RepaintWaker, Services};
use super::state::{LEFT_PANEL, LeftTab, MOBILE_STRIP, MobilePanel, NARROW_WIDTH, PANEL_DEFAULT, RIGHT_PANEL, RightTab, TitleBar, fit_panels};
use super::{
    Arc, Done, FigApp, NodeId, OsStr, Path, PathBuf, PendingAck, PendingDialog, Poll, Session, TaskContext, UiState, Value, Waker, a11y, branch_ui,
    canvas, cjk, comments, cursors, dev_compare, dialogs, frame_stats, home, home_recents, i18n, icons, import_report, json, layers, live, menus,
    missing_fonts, motion, online, plugins_ui, present, render_worker, right, selection_spacing, shortcuts, style_picker, tabs, theme, toolbar,
    ui_scale, updates_ui, variable_ui, versions, widgets, windows,
};

mod clipboard;
mod commands;
mod control;
mod files;
mod frame;
mod ime;

#[cfg(test)]
pub(crate) use commands::TOGGLE_NOTES;

impl FigApp {
    /// Construct `FigApp` from a session and services, taking panel widths and pages height
    /// from preferences and initializing UI, canvas, clocks, capture/IME and transient channel
    /// state.
    pub fn new(session: Session, services: Box<dyn Services>) -> Self {
        // The main window's panels open as wide as they were left.
        // Widths saved under other limits are clamped to the current ones, not rejected; one that
        // isn't finite falls back to the default.
        let (left_width, right_width) = session.prefs.panel_widths;
        let within = |w: f32, range: std::ops::RangeInclusive<f32>| if w.is_finite() { w.clamp(*range.start(), *range.end()) } else { PANEL_DEFAULT };
        let (left_width, right_width) = (within(left_width, LEFT_PANEL), within(right_width, RIGHT_PANEL));
        let pages_height = session.prefs.pages_height;
        let host_files = Arc::new(crate::framework::HostFiles::default());
        Self {
            ui: UiState { left_width, right_width, pages_height, ..UiState::default() },
            session,
            canvas: canvas::CanvasState::default(),
            services,
            #[cfg(not(target_arch = "wasm32"))]
            design_paste: Default::default(),
            worker: None,
            fonts_installed: false,
            script_fonts: None,
            cjk_checked: None,
            language: None,
            field_focus: false,
            panels_unsaved: false,
            control_queue: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            async_control: crate::control_async::AsyncControl::default(),
            #[cfg(not(target_arch = "wasm32"))]
            chat: crate::chat::Chat::default(),
            control_waits: Default::default(),
            timer_music: Default::default(),
            control_input: Vec::new(),
            frame_stats: frame_stats::FrameStats::default(),
            windows: windows::Windows::default(),
            window_requests: Vec::new(),
            waiting: Vec::new(),
            monitors: Vec::new(),
            monitor_scales: Vec::new(),
            monitors_ppp: None,
            restore: crate::restore::Restore::default(),
            pending_dialog: None,
            dialog_front: None,
            ui_context: None,
            automation_roots: None,
            #[cfg(not(target_arch = "wasm32"))]
            agents: None,
            #[cfg(not(target_arch = "wasm32"))]
            in_app_folders: Default::default(),
            control_input_doc: None,
            control_synthetic: false,
            input_acks: Vec::new(),
            applied_acks: Vec::new(),
            applied_input: None,
            control_input_queued: false,
            control_input_roots: None,
            applied_roots: None,
            synthetic_tails: Vec::new(),
            applied_frame: None,
            clock: FrameClock::default(),
            capture: crate::control::CaptureState::default(),
            logic_ticked: false,
            ui_frame_stamp: None,
            console_seen: 0,
            ime: egui::ime_context::ImeContextTracker::new(),
            updates_rt: updates_ui::Runtime::default(),
            framework_dialogs: craft_ui::dialog::DialogHost::new(),
            framework_host: crate::framework::host(Arc::clone(&host_files)),
            host_files,
            #[cfg(test)]
            ime_observations: 0,
        }
    }

    /// UI-phase setup that needs a real current `Ui`: fonts/language/theme, interface zoom and the
    /// render worker. Runs once per frame (pass 0) for the main window, and once per frame for
    /// every child window (`windows::draw`), never on a logic-only tick.
    fn ui_setup(&mut self, ctx: &egui::Context) {
        self.viewport_setup(ctx);
    }

    /// The app-global part of [`Self::ui_setup`] that every window's frame needs: language, fonts,
    /// theme and `ui.dark`, the render worker, and the interface zoom plan. eframe only calls
    /// `App::ui` for the root window, so a child must run this itself before it draws; a child that
    /// only runs while the root is minimised still gets theme switches, CJK faces for its own
    /// document, and the right `ui.dark` for its tabs and dialogs.
    pub(crate) fn viewport_setup(&mut self, ctx: &egui::Context) {
        // The screens a scrubbed field's pointer wraps on (desktop).
        widgets::set_screens(ctx, &self.monitors);
        if self.language.as_ref() != Some(&self.session.prefs.language) {
            i18n::set(&self.session.prefs.language, self.services.system_language().as_deref());
            self.language = Some(self.session.prefs.language.clone());
            self.ui.mirrored = i18n::right_to_left();
        }
        // egui's own chrome follows: scroll bars on the left, submenus opening to the left,
        // checkboxes with their label on the left.
        if ctx.global_style().right_to_left != self.ui.mirrored {
            let mirrored = self.ui.mirrored;
            ctx.all_styles_mut(|s| s.right_to_left = mirrored);
        }
        // Screen-reader and bidi language of the UI (fork E17).
        ctx.set_language(i18n::current().map(|l| l.code.to_string()));
        if !self.fonts_installed {
            // A double-click's window is the platform's (0.5 s, Windows' default), not egui's
            // stricter 0.3 s: a double-click the OS takes must enter a shape's points too.
            ctx.memory_mut(|m| m.options.input_options.max_double_click_delay = 0.5);
            theme::install_fonts(ctx, false, 0);
            // The runtime lays this frame out again with them (`craft_ui::fonts::load`).
            self.fonts_installed = true;
        } else if figcraft_text::system_fonts_scanned() {
            // Once the system fonts are indexed: faces for names in scripts the UI fonts lack, and
            // for each CJK script once something shows it.
            let installed = self.script_fonts.map_or(0, |(s, _)| s);
            let cjk = installed | self.cjk_needed(ctx, installed);
            // The UI language's script leads the CJK faces, so another language lays them out again.
            let lang = i18n::current().map_or("en", |l| l.code);
            if self.script_fonts != Some((cjk, lang)) {
                self.script_fonts = Some((cjk, lang));
                theme::install_fonts(ctx, true, cjk);
            }
        }
        // egui's zoom is for the whole app and multiplies each window's own system scale, so the
        // size is the same relative to every screen; the main window, whose size can hold a size
        // back, sets it: the runtime applies the main window's plan as the interface scale
        // (`FigApp::before_input`). The browser keeps its own zoom. Every window records its own
        // plan (the Preferences warning and `ui.inspect` read it), from its own size.
        {
            let window_px = ctx.content_rect().size() * ctx.pixels_per_point();
            let size = if cfg!(target_arch = "wasm32") { 1.0 } else { self.session.prefs.ui_scale };
            let plan = ui_scale::plan(size, ctx.native_pixels_per_point(), Some((window_px.x, window_px.y)));
            // A size that just changed (a key, Preferences, a command) draws at the new size from
            // the next frame: ask for it rather than wait for the next input.
            if plan != self.ui.ui_scale {
                ctx.request_repaint();
            }
            self.ui.ui_scale = plan;
        }
        let dark = match self.session.prefs.theme.as_str() {
            "dark" => true,
            // The active visuals were set by us last frame (possibly for a manual theme). Read the
            // integration's OS theme; winit reports none on Linux and the BSDs, where the platform
            // services' colour scheme answers instead. Without either, keep the light fallback.
            "system" => ctx.system_theme().map(|t| t == egui::Theme::Dark).or_else(|| self.services.system_dark()).unwrap_or(false),
            _ => false,
        };
        self.ui.dark = dark;
        // New files take the theme's page colour (existing pages keep theirs).
        self.session.set_ui_dark(dark);
        let tokens = if dark { theme::Tokens::dark() } else { theme::Tokens::light() };
        let mut tokens = tokens.with_accent(theme::accent_color(&self.session.prefs.accent));
        if !self.session.prefs.tool_foreground.is_empty() {
            tokens.tool_foreground = theme::accent_color(&self.session.prefs.tool_foreground);
        }
        theme::apply_with(ctx, tokens, self.reduce_motion());
        if self.worker.is_none() {
            self.worker = Some(render_worker::Worker::new(ctx.clone()));
        }
    }

    /// The open files a prototype of plays now, in any window: presented in a window (its present
    /// tab's file), in a window that only presents (its files), in a presentation window of its
    /// own, or in a preview pane (over the canvas or in a window of its own). Their widget timers wait unless they asked not to.
    pub(crate) fn presented_files(&self) -> Vec<u64> {
        let mut out = Vec::new();
        // The window drawing now has its state in the app; the one it swapped out (the main
        // window's, when another window draws) is in that window's place.
        let current = self.windows.current;
        self.played_in(&self.ui, current, &mut out);
        for w in &self.windows.list {
            self.played_in(&w.pane.ui, if w.id == current { 0 } else { w.id }, &mut out);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The files whose prototypes window `window` (0: the main window), with state `ui`, plays.
    fn played_in(&self, ui: &UiState, window: u64, out: &mut Vec<u64>) {
        let own = || self.session.docs.iter().map(|d| d.uid).filter(|u| self.windows.of(*u) == window);
        if ui.view_only.is_some() {
            out.extend(own());
        }
        if ui.present.is_some() {
            match ui.present_active.and_then(|id| ui.presents.iter().find(|t| t.id == id)) {
                Some(tab) => out.push(tab.doc_uid),
                None => out.extend(own()),
            }
        }
        if let Some(pane) = &ui.preview {
            out.push(pane.doc_uid());
        }
        if let Some(w) = &ui.present_window {
            out.push(w.doc_uid);
        }
    }

    /// Fire the widget timers due in every open file (app-wide background work, see
    /// [`Self::background_tick`]): the windows showing the files they changed draw again, and the
    /// main window, whose background work this is, wakes for the next one.
    pub(crate) fn widget_timers_tick(&mut self, ctx: &egui::Context) {
        let presented = self.presented_files();
        let (fired, wait) = self.session.widget_timers_tick(&presented);
        for uid in fired {
            ctx.request_repaint_of(windows::viewport(self.windows.of(uid)));
        }
        if let Some(wait) = wait {
            ctx.request_repaint_after_for(wait, egui::ViewportId::ROOT);
        }
    }

    /// After another window's frame, which runs none of the main window's background work: wake
    /// the main window for the next widget timer that frame asked for or let fire (a presentation
    /// it ended), so the timer tick finds it.
    pub(crate) fn wake_for_widget_timers(&self, ctx: &egui::Context) {
        if let Some(wait) = self.session.widget_timers_wait(&self.presented_files()) {
            ctx.request_repaint_after_for(wait, egui::ViewportId::ROOT);
        }
    }

    /// After a window's frame: when the session's plugin console changed (a plugin ran or it was
    /// cleared, in any window or headless), every window with the console open draws again, so an
    /// idle one shows and announces it at once.
    pub(crate) fn wake_consoles(&mut self, ctx: &egui::Context) {
        let revision = self.session.plugins.console_revision();
        if std::mem::replace(&mut self.console_seen, revision) == revision {
            return;
        }
        // As in `presented_files`: the app holds the drawing window's state, its place the swapped-out one.
        let current = self.windows.current;
        let open = std::iter::once((current, &self.ui))
            .chain(self.windows.list.iter().map(|w| (if w.id == current { 0 } else { w.id }, &w.pane.ui)))
            .filter(|(_, ui)| ui.plugin_console.is_some());
        for (window, _) in open {
            ctx.request_repaint_of(windows::viewport(window));
        }
    }

    /// Draw the whole UI: the main window (the other windows draw themselves).
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        #[cfg(not(target_arch = "wasm32"))]
        let t0 = std::time::Instant::now();
        let ctx = ui.ctx().clone();
        self.ui_context = Some(ctx.clone());
        // `App::logic` already ticked this pass; direct harnesses do not call it. The marker only
        // covers the tick that shares this pass: clearing it here keeps a direct `App::ui` harness
        // ticking on every frame (it used to tick every other frame).
        if !std::mem::take(&mut self.logic_ticked) {
            self.background_tick(&ctx);
            self.logic_ticked = false;
        }
        // Setup once per frame (pass 0), not once per pass and never on a logic-only tick.
        let stamp = (ctx.viewport_id(), ctx.cumulative_frame_nr());
        if ctx.current_pass_index() == 0 && self.ui_frame_stamp != Some(stamp) {
            self.ui_frame_stamp = Some(stamp);
            self.frame_stats.record(&ctx);
            self.ui_setup(&ctx);
            // The root `Ui` copied the style before the setup set this frame's theme: this pass
            // draws with the theme it just set.
            ui.set_style(ctx.global_style());
        }
        windows::begin(self, &ctx);
        let (files, prefs) = (self.session.docs.len(), self.session.prefs.clone());
        // The Comments panel says again which row the pointer is over, if it shows at all.
        self.ui.comments.panel_hover = None;
        self.frame(ui);
        crate::board_mention::forget_closed(self);
        windows::quit_key(&ctx);
        windows::settle(self, &ctx, files);
        if self.session.prefs != prefs {
            // This window too: a preference set during the frame (the interface size, the theme)
            // is applied as the next frame begins, so ask for it now rather than wait for input.
            ctx.request_repaint();
            windows::repaint_others(self, &ctx);
        }
        windows::show(self, &ctx);
        self.wake_consoles(&ctx);
        // After every window drew: the music follows the timers as they stand now.
        crate::timer_music::sync(self, &ctx);
        crate::restore::keep(self, &ctx);
        // The injected batch was applied by the frame that took it. A discarded sizing pass keeps
        // its acknowledgement for the presented pass but never replays the input (its side effects
        // already happened and would otherwise duplicate).
        self.end_input_frame(&ctx);
        // Plugins installed, removed or set up are kept at once: a crash doesn't lose them.
        // So are the owner tokens of files put online, and preferences a command keeps at once.
        if std::mem::take(&mut self.session.plugins.unsaved)
            | std::mem::take(&mut self.session.live.unsaved)
            | std::mem::take(&mut self.session.prefs_unsaved)
        {
            self.save_prefs();
        }
        // So is the project library, each time it changes.
        self.save_projects();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.ui.frame_ms = t0.elapsed().as_secs_f64() * 1000.0;
            self.frame_stats.timed(self.ui.frame_ms);
        }
    }

    /// One frame of the window drawing now (the main window and every other window). Around it
    /// and its early returns: a Motion timeline that didn't draw stops its sound in this frame.
    pub(crate) fn frame(&mut self, ui: &mut egui::Ui) {
        motion::begin_frame(self);
        self.frame_body(ui);
        // Picks the frame's Browse… buttons asked for, while dialogs still have this window as parent.
        self.open_host_picks(ui.ctx());
        motion::end_frame(self);
    }

    fn frame_body(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Before anything reads the keys: the window's Escape, which the runtime routes to no
        // component while nothing has the keyboard, reaches FigCraft's handlers through egui.
        crate::framework::return_window_escape(&ctx);
        // Bind this input batch before controls or pointer input can replace its composing
        // target/caret. Outgoing IME receipts run after mutation and cannot authorize it.
        let ime_input = shortcuts::ImeInputBaseline::capture(self);
        let t = theme::Tokens::get(&ctx);
        // The agent's settings are read once, before the first frame lays out the panels: a
        // window last left on the Agent tab opens on it.
        #[cfg(not(target_arch = "wasm32"))]
        if !self.chat.is_loaded() {
            let path = self.services.agent_config_path();
            self.chat.ensure_loaded(path);
            if self.chat.agents.panel {
                self.ui.left_tab = LeftTab::Agent;
                self.ui.left_collapsed = false;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::chat::publish_model(self);
        #[cfg(not(target_arch = "wasm32"))]
        crate::chat::shortcut(self, &ctx);
        // A field that had the keyboard when the frame began keeps its keys from the shortcuts
        // even if it lets go during the frame (Enter commits it), or as it began (egui drops the
        // focus on Escape before the frame, which cancels the field's edit and nothing else).
        let typing = std::mem::take(&mut self.field_focus) || a11y::field_focused(&ctx);
        // Bind the originating field/file before tabs can switch. Its widget commits only after
        // processing this batch; delivery remains deferred until the following frame.
        let field_save = shortcuts::prepare_field_save(self, &ctx);
        let paste = shortcuts::paste_events(self, &ctx);
        // A dialog that closed acts first, in the window it was opened from.
        self.poll_dialog(&ctx);
        // A GIF made for a download takes a step a frame.
        crate::menus::poll_gif_export(self);
        #[cfg(not(target_arch = "wasm32"))]
        crate::design_paste::poll(self);
        // An overlay background scrub whose row went away last frame is its own undo step before
        // this frame's requests and keys edit or undo.
        crate::proto_panel::finish_lost_scrub(self, &ctx, false);
        // Control requests run first so their results reflect this frame.
        crate::control::drain(self, &ctx);
        windows::requests(self, &ctx);
        selection_spacing::sync(self, &ctx);
        // Before any click handler can change the file, page, selection or tab under it.
        crate::right::paints::commit_range_opacity(self, ui);
        let doc_uid = self.session.ds().ok().map(|d| d.uid);
        let cur_sel = self.session.selection().to_vec();
        widgets::update_selection_snapshot(&ctx, doc_uid, cur_sel);
        // Before any widget: the navigation keys (F6, Tab, arrows, Escape) move the keyboard.
        a11y::begin(self, &ctx, ui.scope_id());
        if self.ui.title_bar == TitleBar::Custom {
            tabs::resize_edges(&ctx);
        }
        if self.ui.icon_gallery {
            icons::gallery(&ctx);
        }
        theme::set_doc_profile(&ctx, self.session.doc().map_or(figcraft_color::ColorProfile::Srgb, |d| d.color_profile));
        widgets::set_nudge(&ctx, self.session.prefs.nudge_small, self.session.prefs.nudge_big);
        widgets::field_wheel::set_on(&ctx, self.session.prefs.wheel_steps_fields);
        self.sync_dev_mode();
        self.end_pen_outside_design();
        tabs::relink_presents(self);
        // A library style followed from another window opens in this window's editor.
        style_picker::leave_for_requested(self, &ctx);
        // A window that only presents has no tabs to go to (crate::view_only).
        let view_only = self.ui.view_only.is_some();
        // An embed of a file's canvas: the editor below draws it, its interface hidden.
        let embed_canvas = view_only && crate::view_only::canvas(self);
        // A presentation in a window of its own plays on whatever this window shows.
        present::show_window(self, &ctx);
        if !view_only {
            tabs::tab_bar(self, ui);
        }
        // Control/window work and this pass's physical tab click may have replaced the owner.
        // A shared field ID in that replacement must never consume the old commit marker.
        let field_save = shortcuts::revalidate_field_save(self, &ctx, field_save);
        // First, on every screen the Local variables window shows over (the editor, Home, the
        // presenter), before the panels, the canvas (an open comment thread closes on Escape) and the
        // dialogs: Escape during a drag in that window ends the drag, and nothing else.
        crate::variables_panel::keys(self, &ctx);
        crate::plugins_ui::console_keys(self, &ctx);
        if self.ui.present.is_some() || (view_only && !embed_canvas) {
            // Leaving the editor ends the way back from a main component to its instance.
            self.leave_return_to_instance();
            // A close request can arrive while the presenter fills the window. Let its unsaved
            // changes dialog take Escape and draw above the player just as it does in the editor.
            dialogs::keys(self, &ctx);
            if view_only {
                crate::view_only::show(self, ui);
            } else {
                present::show(self, ui);
            }
            dialogs::show(self, &ctx);
            updates_ui::show(self, ui);
            // What went wrong while presenting (a widget's plugin failing) shows over it.
            self.toast_ui(&ctx);
            windows::requests(self, &ctx);
            shortcuts::clear_field_save_marker(&ctx);
            self.observe_ime(&ctx, false);
            return;
        }
        if !self.has_files() || self.ui.home {
            self.leave_return_to_instance();
            let docs = &self.session.docs;
            self.canvas.drop_closed(|uid| docs.iter().any(|d| d.uid == uid));
            home::show(self, ui);
            // The shortcuts panel belongs to the canvas; it doesn't hang over the home screen
            // (cleared after the home widgets, which may have just asked for it).
            self.ui.shortcuts_panel = false;
            // The keymap runs with the canvas; here only the shortcuts that still apply are read.
            shortcuts::home_keys(self, &ctx);
            dialogs::keys(self, &ctx);
            dialogs::show(self, &ctx);
            updates_ui::show(self, ui);
            self.toast_ui(&ctx);
            windows::requests(self, &ctx);
            shortcuts::clear_field_save_marker(&ctx);
            self.observe_ime(&ctx, false);
            return;
        }
        let hidden = self.session.ds().map(|d| d.view.ui_hidden).unwrap_or(false);
        // Minimized (Shift+Cmd/Ctrl+\, the Minimize button by the file name): "collapses the
        // navigation bar, left sidebar, and right sidebar"; "If you select an object while the
        // panels are minimized, the left sidebar remains minimized while the right sidebar expands
        // [...] Once all objects are deselected, the right panel minimizes again" (Explore the
        // navigation bar and left sidebar). The toolbar stays; Hide UI takes everything.
        let narrow = !hidden && ui.available_width() < NARROW_WIDTH;
        // A narrow window has no sidebars beside the canvas to take: its panels open from their
        // buttons as before, and the interface is minimized again once the window is wide.
        let minimized = !hidden && !narrow && self.session.ds().is_ok_and(|d| d.view.ui_minimized);
        let right_minimized = minimized && self.session.selection().is_empty();
        let mobile = self.ui.mobile_panel.filter(|_| narrow);
        self.ui.narrow = narrow;
        // A narrow window shows the right panel when its button asks for it, a board's too.
        let right_open = (self.right_panel_shown(hidden) && !narrow && !right_minimized) || mobile == Some(MobilePanel::Right);
        // A field left for the canvas commits as the panels draw, before the canvas takes the press.
        canvas::release_fields_for_press(&ctx);
        // A highlighted fill, stroke or effect row goes with the panel it's in, before it draws.
        crate::property_rows::reconcile(self, &ctx, right_open);
        // A right-to-left UI language mirrors the window: the "left" rail and panel go on the
        // right, the "right" (Design) panel on the left. Their ids and widths stay as they are.
        let mirrored = self.ui.mirrored;
        let side = |start: bool, id: &'static str| if start != mirrored { egui::Panel::left(id) } else { egui::Panel::right(id) };
        // The Motion timeline docks at the bottom of the window, full width, above both side panels.
        if !hidden && !narrow && self.ui.motion_open {
            // The panel takes an exact size and its own top edge drags it. A shrunken window keeps
            // a strip of canvas rather than eating it whole.
            let tallest = (ui.available_height() - 160.0).max(motion::timeline::MIN_H);
            let h = motion::timeline::height(&self.ui.motion).min(tallest);
            self.ui.motion.timeline_h = h;
            egui::Panel::bottom("motion_timeline")
                .exact_size(h)
                .resizable(false)
                .frame(egui::Frame::NONE.fill(t.panel))
                .show(ui, |ui| motion::timeline::panel(self, ui));
        }
        let rail_shown = !hidden && !minimized && (!narrow || mobile == Some(MobilePanel::Left));
        if rail_shown && self.session.prefs.nav_bar_auto_hide {
            self.nav_bar_peek(&ctx, ui.available_rect_before_wrap(), mirrored);
        } else {
            self.ui.nav_bar_out = false;
        }
        if rail_shown && !self.session.prefs.nav_bar_auto_hide {
            side(true, "left_rail")
                .exact_size(layers::RAIL_WIDTH)
                .resizable(false)
                .frame(egui::Frame::NONE.fill(t.panel).stroke(egui::Stroke::new(1.0, t.border)))
                .show(ui, |ui| {
                    a11y::region(&mut self.ui.nav, ui, a11y::Region::Layers, egui::accesskit::Role::Navigation, i18n::tr("Sidebar"));
                    layers::rail(self, ui);
                });
        }
        // The panels are as wide as asked, less in a window too small for them and the canvas.
        let left_open = !hidden && !minimized && if narrow { mobile == Some(MobilePanel::Left) } else { !self.ui.left_collapsed };
        // The buttons floating at the canvas's top left sit inside the corner the rulers leave, not
        // on them; a narrow window's strip beside the open panel grows by the left ruler to hold them.
        let ruler = self.ruler_inset();
        let strip = MOBILE_STRIP + ruler;
        let (left_w, right_w) = if narrow {
            let w = (ui.available_width() - strip).max(0.0);
            (if left_open { w } else { 0.0 }, w)
        } else {
            fit_panels(ui.available_width(), left_open.then_some(self.ui.left_width), right_open.then_some(self.ui.right_width))
        };
        let room = ui.available_rect_before_wrap();
        let rows = room.y_range();
        // The toolbar's pill, taken once, so the sidebars make room for the one it draws.
        let pill = (!hidden && mobile.is_none()).then(|| toolbar::kind(self));
        let bar = self.toolbar_footprint(&ctx, room, left_open.then_some(left_w), right_open.then_some(right_w), pill);
        let mut edges: Vec<(&str, f32, f32, f32)> = Vec::new();
        // The x of the edge facing the canvas of a panel `w` wide on the window's start (left)
        // side, or its end side, and which way a drag to the right sizes it.
        let edge = |ui: &egui::Ui, start: bool, w: f32| {
            let room = ui.available_rect_before_wrap();
            if start != mirrored { (room.min.x + w, 1.0) } else { (room.max.x - w, -1.0) }
        };
        if left_open {
            if !narrow {
                let (x, grows) = edge(ui, true, left_w);
                edges.push(("left", x, left_w, grows));
            }
            side(true, "left_panel")
                .resizable(false)
                .exact_size(left_w)
                .frame(egui::Frame::NONE.fill(t.panel).stroke(egui::Stroke::new(1.0, t.border)))
                .show(ui, |ui| {
                    let label = match self.ui.left_tab {
                        _ if self.ui.versions.open => i18n::tr("Version history"),
                        LeftTab::File => i18n::tr("Layers"),
                        LeftTab::Assets => i18n::tr("Assets"),
                        LeftTab::Plugins => i18n::tr("Plugins"),
                        LeftTab::Agent => i18n::tr("Agent"),
                        LeftTab::Icons => i18n::tr("Icons"),
                        LeftTab::Shapes => i18n::tr("More shapes"),
                    };
                    a11y::region(&mut self.ui.nav, ui, a11y::Region::Layers, egui::accesskit::Role::Pane, label);
                    self.above_toolbar(ui, bar, layers::left_panel)
                });
        }
        self.ui.right_panel_rect = None;
        self.ui.proto_editor_rect = None;
        self.ui.variant_preview.clear();
        // Set again only by a Design panel that draws the button, so another tab's press dismisses.
        self.ui.layout_settings_button = None;
        self.ui.stroke_settings_button = None;
        if right_open {
            if !narrow {
                let (x, grows) = edge(ui, false, right_w);
                edges.push(("right", x, right_w, grows));
            }
            side(false, "right_panel")
                .resizable(false)
                .exact_size(right_w)
                // No stroke: a frame's stroke is part of its margin, which would take 1 pt off
                // each side of the panel (240 pt by default). The edge is drawn in `right_panel`.
                .frame(egui::Frame::NONE.fill(t.panel))
                .show(ui, |ui| {
                    let label = right_tab_label(self.ui.right_tab);
                    a11y::region(&mut self.ui.nav, ui, a11y::Region::Properties, egui::accesskit::Role::Pane, label);
                    let doc_uid = self.session.ds().ok().map(|d| d.uid);
                    let cur_sel = self.session.selection().to_vec();
                    widgets::update_selection_snapshot(ui.ctx(), doc_uid, cur_sel);
                    self.above_toolbar(ui, bar, right::right_panel)
                });
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
            let worker = self.worker.take();
            let mut worker = worker.unwrap_or_else(|| render_worker::Worker::new(ctx.clone()));
            // The strip the floating bottom toolbar covers (Draw mode's standing tools included), for
            // Zoom to selection (0 when it's hidden), in the canvas's rect: set first, as the canvas's
            // first sizing may fit a join link's layer.
            let rect = ui.max_rect();
            let inset = pill.map_or(0.0, |pill| f64::from(rect.max.y - toolbar::covered_top(pill, rect)));
            if let Ok(ds) = self.session.ds_mut() {
                ds.view.bottom_inset = inset;
            }
            canvas::show(self, ui, &mut worker);
            self.worker = Some(worker);
            if let Some(pill) = pill {
                ui.scope_builder(egui::UiBuilder::new().id_salt("toolbar"), |ui| {
                    // Painted and pressed over the sidebars where the canvas is narrower than it.
                    ui.set_clip_rect(ctx.content_rect());
                    a11y::container(ui, egui::accesskit::Role::Toolbar, i18n::tr("Tools"));
                    toolbar::show(self, ui, pill);
                });
            }
        });
        if narrow {
            // In the strip beside the open panel; with none open, on the Design panel's side.
            let at_right = (mobile == Some(MobilePanel::Left)) != mirrored;
            let x = if at_right { ctx.content_rect().max.x - strip } else { ctx.content_rect().min.x } + ruler + 4.0;
            self.mobile_buttons(&ctx, egui::pos2(x, rows.min + ruler + 8.0));
        } else if minimized {
            // Where the navigation bar was: on the right in a mirrored window.
            let x = if mirrored { ctx.content_rect().max.x - 40.0 } else { ctx.content_rect().min.x + ruler + 8.0 };
            self.expand_button(&ctx, egui::pos2(x, rows.min + ruler + 8.0));
        }
        // The panels' edges, over the canvas and the panels (drawn after them: they take the press),
        // stopping above the toolbar where it reaches across one.
        for (name, x, shown, grows) in edges {
            let rows = Self::edge_rows(bar, x, rows);
            if let Some(w) = Self::panel_edge(ui, name, x, rows, shown, grows) {
                let (l, r) = if name == "left" { (w, self.ui.right_width) } else { (self.ui.left_width, w) };
                self.set_panel_widths(l, r);
                self.panels_unsaved = true;
            }
        }
        // Kept once the drag is over (not on every pointer move).
        if self.panels_unsaved && !ctx.input(|i| i.pointer.any_down()) {
            self.panels_unsaved = false;
            self.save_prefs();
        }
        // Before the shortcuts: keys the hovered pane's prototype uses don't reach the editor, and
        // the arrows step through comment threads with the Comment tool.
        // An embed's canvas has no shortcuts, menus or editing windows: it is only looked at.
        if embed_canvas {
            shortcuts::clear_field_save_marker(&ctx);
        } else {
            present::show_pane(self, &ctx);
            comments::keys(self, &ctx);
            dev_compare::keys(self, &ctx);
            branch_ui::keys(self, &ctx);
            crate::version_compare::keys(self, &ctx);
            live::dialog_keys(self, &ctx);
            super::shortcuts_panel::keys(self, &ctx);
            dialogs::keys(self, &ctx);
            // The editor may have closed under a scrub this frame (a press on the canvas), or the
            // interface been hidden: the panels drew its row this frame if it still shows.
            crate::proto_panel::finish_lost_scrub(self, &ctx, true);
            shortcuts::handle_input(self, &ctx, typing, paste, ime_input, field_save);
            menus::popups(self, &ctx);
            variable_ui::picker(self, &ctx);
            style_picker::show(self, &ctx);
            crate::component_panel::prop_edit_window(self, &ctx);
            crate::layout_panel::show(self, &ctx);
            crate::right::show_stroke_settings(self, &ctx);
        }
        self.end_unwanted_text_preview(&ctx);
        self.end_pen_outside_design();
        dialogs::show(self, &ctx);
        updates_ui::show(self, ui);
        // A scrub that changed speed (the pointer moved up or down) says so at the bottom.
        if let Some(notice) = ctx.data_mut(|d| d.remove_temp::<&'static str>(widgets::scrub_notice_id())) {
            self.toast(i18n::tr(notice));
        }
        self.toast_ui(&ctx);
        // A rename started after the layers panel drew (Cmd/Ctrl+R, a double-click) opens its field
        // next frame; while the panel isn't drawn (the interface hidden or minimized, the panel
        // closed in a narrow window) the rename waits for it without asking for frames.
        if self.ui.rename.is_some_and(|r| r.start) && left_open && self.ui.left_tab == LeftTab::File {
            ctx.request_repaint();
        }
        a11y::end(self, &ctx);
        self.field_focus = a11y::field_focused(&ctx);
        windows::requests(self, &ctx);
        // Your pointer, selection and view to the others in each live session (when they
        // changed), from the window with its file.
        let windows = &self.windows;
        self.session.live_sync_in(|uid| uid.map_or(0, |u| windows.of(u)) == windows.current);
        crate::live::agent::follow_check(self);
        if self.session.live_backlog() {
            ctx.request_repaint();
        }
        // The canvas editor's IME context is observed exactly once per pass, after every command
        // this pass ran (shortcuts, menus, dialogs, window requests and live sync). A focused panel
        // field or an open palette owns the platform IME instead; the early `home`/present paths
        // above make the same single idle observation.
        self.observe_ime(&ctx, !typing && !self.field_focus && self.ui.palette.is_none());
    }
}

/// The right panel's tab name, which its accessibility region reads.
pub(crate) fn right_tab_label(tab: RightTab) -> &'static str {
    match tab {
        RightTab::Design => i18n::tr("Design"),
        RightTab::Prototype => i18n::tr("Prototype"),
        RightTab::Inspect => i18n::tr("Developer Mode"),
    }
}

impl FigApp {
    /// The Simplify preview or current page, evaluated at the playhead while Motion is open to preview the
    /// animation. The result is cached per document revision, page and playhead: the renderer
    /// recognises what it draws by the document's pointer, so an unchanged preview must hand back
    /// the same one.
    ///
    /// The document in the session is never replaced: the canvas's input, hit tests, commands and
    /// undo all see the real document, so a gesture that starts while the preview is on cannot
    /// record evaluated values. Only the pixels are previewed.
    pub(crate) fn preview_document(&mut self) -> Option<Arc<figcraft_doc::Document>> {
        let simplified = self.simplify_preview();
        if !self.ui.motion_open {
            self.ui.motion.preview = None;
            return simplified;
        }
        let (uid, revision, page) = {
            let ds = self.session.ds().ok()?;
            (ds.uid, ds.revision, ds.page)
        };
        let key = motion::Preview { uid, revision, page, playhead: self.ui.motion.playhead_ms.to_bits() };
        if let Some((built, doc)) = &self.ui.motion.preview
            && *built == key
        {
            return Some(doc.clone());
        }
        let doc = simplified.as_deref().unwrap_or(self.session.doc().ok()?);
        if figcraft_doc::anim::motion::animated_nodes(doc, page).is_empty() {
            self.ui.motion.preview = None;
            return simplified;
        }
        let measure = figcraft_engine::cmd::animation::LaidOutText;
        let evaluated = Arc::new(figcraft_doc::anim::motion::evaluate_measured(doc, page, self.ui.motion.playhead_ms, &measure));
        self.ui.motion.preview = Some((key, evaluated.clone()));
        Some(evaluated)
    }

    /// What code shaders on the page read while Motion is open: the playhead as their `time`, and
    /// the pointer over the canvas. Still while it is closed, and for an input no shown shader on
    /// the page reads, so the canvas redraws for neither. What the page's shaders read is kept per
    /// document revision.
    pub(crate) fn motion_live(&mut self, ctx: &egui::Context) -> figcraft_render::Live {
        let Some(ds) = self.ui.motion_open.then(|| self.session.ds().ok()).flatten() else {
            return figcraft_render::Live::default();
        };
        let key = motion::Preview { uid: ds.uid, revision: ds.revision, page: ds.page, playhead: 0 };
        let (time, follows) = match self.ui.motion.live_reads {
            Some((built, reads)) if built == key => reads,
            _ => {
                let reads = figcraft_render::shader::reads_live(&ds.doc, ds.page);
                self.ui.motion.live_reads = Some((key, reads));
                reads
            }
        };
        let pointer = ctx.input(|i| i.pointer.hover_pos()).filter(|q| follows && self.canvas.rect.contains(*q)).map(|q| self.to_page(q));
        figcraft_render::Live { time: if time { self.ui.motion.playhead_ms / 1000.0 } else { 0.0 }, pointer }
    }
}
