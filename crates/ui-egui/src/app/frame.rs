use super::{
    Arc, CJK_CHANGES, FigApp, LEFT_PANEL, MobilePanel, PANEL_DEFAULT, RIGHT_PANEL, RightTab, TOAST_SECS, ToastClock, Value, a11y, cjk, i18n, icons,
    json, repaint_in, theme,
};

impl FigApp {
    /// Show what `command params` would do on the canvas as a live preview (`text.preview`) while
    /// a font family, font style, text style, named instance or axis slider is hovered or dragged. Call it every frame
    /// the preview should stay: it ends on the first frame nothing asks for it.
    pub fn preview_text(&mut self, ctx: &egui::Context, command: &str, params: Value) {
        self.ui.text_preview_wanted = true;
        let revision = self.session.ds().map_or(0, |d| d.revision);
        if let Some((c, p, rev)) = &self.ui.text_preview
            && c == command
            && *p == params
            && (*rev == revision || figcraft_engine::textpreview::active(&self.session))
        {
            return;
        }
        let shown = self.session.execute("text.preview", &json!({"command": command, "params": params})).is_ok();
        let revision = self.session.ds().map_or(0, |d| d.revision);
        self.ui.text_preview = shown.then(|| (command.to_string(), params, revision));
        // The canvas drew before the panels: show the preview next frame.
        ctx.request_repaint();
    }

    /// End the live text preview the panels show (Escape, or nothing hovered any more).
    pub fn end_text_preview(&mut self, ctx: &egui::Context) {
        if self.ui.text_preview.take().is_some() {
            let _ = self.session.execute("text.endPreview", &json!({}));
            ctx.request_repaint();
        }
    }

    /// Clicking the control that opened the colour picker closes it again; clicking another opens
    /// the picker for that one.
    pub fn toggle_picker(&mut self, target: crate::colorpicker::PickerTarget, button: Option<egui::Rect>) {
        if self.ui.picker.as_ref() == Some(&target) {
            crate::colorpicker::close(self);
        } else {
            self.open_picker(target, button);
        }
    }

    /// Start a fresh picker beside its control, committing edits to the previous target first.
    pub fn open_picker(&mut self, target: crate::colorpicker::PickerTarget, button: Option<egui::Rect>) {
        if self.ui.picker.is_some() {
            crate::colorpicker::close(self);
        }
        self.ui.picker_popover = None;
        self.ui.picker_button_id = None;
        self.ui.picker = Some(target);
        self.ui.picker_button = button;
    }

    /// Follow only the widget that opened this target, even when several controls edit it.
    pub fn refresh_picker_control(&mut self, target: &crate::colorpicker::PickerTarget, response: &egui::Response) {
        if self.ui.picker.as_ref() == Some(target) && self.ui.picker_button_id.is_none_or(|id| id == response.id) {
            self.ui.picker_button = response.interact_rect.is_positive().then_some(response.rect);
            self.ui.picker_button_id = Some(response.id);
        }
    }

    /// Drawn colour controls refresh their held rectangle and toggle the picker on a click.
    pub fn picker_control(&mut self, target: crate::colorpicker::PickerTarget, response: &egui::Response) {
        self.refresh_picker_control(&target, response);
        if response.clicked() {
            self.toggle_picker(target, Some(response.rect));
            if self.ui.picker.is_some() {
                self.ui.picker_button_id = Some(response.id);
            }
        }
    }

    /// Whether the canvas hides the selection's frame and a text's coloured selection right now:
    /// while a field is scrubbed ([`crate::widgets::scrubbing`]) or the colour picker is used on
    /// the selection ([`Self::picker_hides_selection`]), so the value being changed shows on the
    /// layer itself.
    pub(crate) fn hides_selection(&self, ctx: &egui::Context) -> bool {
        crate::widgets::scrubbing(ctx) || self.picker_hides_selection(ctx)
    }

    /// Whether the colour picker is being used right now for the selected layers' own look (a
    /// paint, an effect, a text range or Selection colors): a drag on its value controls (the
    /// palette, the hue and alpha sliders, a number field, the gradient bar and its stops), the
    /// keyboard in one of its fields, the eyedropper sampling, or a drag of the canvas handles it
    /// owns (gradient stops and handles, image crop). Only then does the canvas hide the selection
    /// frame and a text's coloured selection, so the colour being chosen shows against the page.
    /// Merely having the picker open, or pressing a button, a menu or a swatch, leaves it visible.
    pub(crate) fn picker_hides_selection(&self, ctx: &egui::Context) -> bool {
        let edits_selection = matches!(
            self.ui.picker,
            Some(
                crate::colorpicker::PickerTarget::Paint { .. }
                    | crate::colorpicker::PickerTarget::Effect { .. }
                    | crate::colorpicker::PickerTarget::Grid { .. }
                    | crate::colorpicker::PickerTarget::TextRange { .. }
                    | crate::colorpicker::PickerTarget::SelectionColor { .. }
            )
        );
        if !edits_selection {
            return false;
        }
        // The picker draws after the canvas, so its card comes from the previous frame.
        let card = self.ui.picker_popover.as_ref();
        // A drag changes the colour live; a press alone does not. Buttons, menus, swatches and the
        // paint-type switches are clicks and must not hide the selection while held (they used to,
        // which flickered it). Dragging the card by its header moves the popover, not the colour.
        let header_drag = card.map(|c| c.header_drag_id());
        let dragging = ctx.dragged_id().is_some_and(|id| header_drag != Some(id))
            && ctx.input(|i| i.pointer.any_down() && i.pointer.press_origin().is_some_and(|p| card.is_some_and(|c| c.rect.contains(p))));
        // A value field keeps the keyboard after its click: hide until focus leaves the picker.
        // Only a text edit counts: every clicked control takes focus in egui, and a focused
        // palette square or swatch must not keep the selection hidden after the drag.
        let typing = ctx.text_edit_focused()
            && ctx
                .memory(|m| m.focused())
                .is_some_and(|id| ctx.read_response(id).is_some_and(|r| card.is_some_and(|c| c.rect.contains_rect(r.rect))));
        dragging || typing || self.session.tool.pick_only || crate::handles::gradient_dragging(ctx) || crate::handles::crop_dragging(self, ctx)
    }

    /// This window shows Home or a presentation instead of the editor: when it holds the tab the
    /// main of "Return to instance" is in, the way back is gone for good. Another window doing so
    /// leaves it alone.
    pub(super) fn leave_return_to_instance(&mut self) {
        if self.session.return_to_instance_tab().is_some_and(|uid| self.windows.of(uid) == self.windows.current) {
            self.session.forget_return_to_instance();
        }
    }

    /// Leaving Design ends a pen path as Escape does and goes back to Move: Prototype and Inspect
    /// don't draw (#307). Checked as the frame starts (the control channel) and after the panels
    /// and shortcuts (the mode switcher, the tabs, Shift+E/Shift+D), before the canvas sees more.
    pub(super) fn end_pen_outside_design(&mut self) {
        if self.ui.right_tab == self.ui.last_right_tab {
            return;
        }
        self.ui.last_right_tab = self.ui.right_tab;
        if self.ui.right_tab != RightTab::Design && self.session.tool.tool == figcraft_engine::tools::ToolId::Pen {
            self.run("tool.set", json!({"tool": "move"}));
        }
    }

    /// Once a frame, after the panels: a preview nothing asked for this frame ends.
    pub(super) fn end_unwanted_text_preview(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.ui.text_preview_wanted) {
            self.end_text_preview(ctx);
        }
    }

    /// Finish the frame that applies an injected batch: acknowledge it once the pass is presented,
    /// and stop fencing the system clipboard. Only the viewport whose batch this frame took acts.
    pub(crate) fn end_input_frame(&mut self, ctx: &egui::Context) {
        if self.applied_frame != Some(ctx.viewport_id()) {
            // Only the viewport the click was sent to counts its frames down: another window's
            // frames don't end it early.
            if self.applied_frame.is_none() && !ctx.will_discard() {
                let here = ctx.viewport_id();
                for (_, left) in self.synthetic_tails.iter_mut().filter(|(viewport, _)| *viewport == here) {
                    *left = left.saturating_sub(1);
                }
                self.synthetic_tails.retain(|(_, left)| *left > 0);
            }
            return;
        }
        if self.applied_input.as_ref().is_some_and(|events| events.iter().any(|e| matches!(e, egui::Event::PointerButton { .. }))) {
            let here = ctx.viewport_id();
            self.synthetic_tails.retain(|(viewport, _)| *viewport != here);
            self.synthetic_tails.push((here, 2));
        }
        self.applied_input = None;
        if ctx.will_discard() {
            // Keep `applied_frame`/`applied_acks`: the rerun pass must present (and acknowledge)
            // the same frame without replaying the input.
            return;
        }
        self.applied_frame = None;
        self.applied_roots = None;
        for ack in self.applied_acks.drain(..) {
            let _ = ack.tx.send(ack.reply);
        }
        self.control_synthetic = false;
    }

    /// The app's monotonic clock in seconds, also usable from logic-only callbacks (recovery,
    /// control deadlines). Never `ctx.input(i.time)`, which is stale there.
    pub fn now_secs(&self) -> f64 {
        self.clock.now()
    }

    /// Keep the preferences now ([`Services::save_prefs`](crate::Services::save_prefs)); when they
    /// couldn't be kept, say so and why.
    pub fn save_prefs(&mut self) {
        self.services.save_prefs(&self.session.prefs);
        if let Some(why) = self.services.prefs_not_saved() {
            self.toast(i18n::trf("Preferences weren't saved: {why}", &[("why", &why)]));
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast_as(msg.into(), None);
    }

    /// Toast engine error `e` in the UI language ([`i18n::engine_error`]); the notifications the
    /// control channel reads keep the engine's English.
    pub fn toast_engine(&mut self, e: &figcraft_engine::EngineError) {
        self.toast_translated(i18n::engine_error(e), e.to_string());
    }

    /// Toast an engine refusal's reason `why` (its English, as [`figcraft_engine::MESSAGES`] has
    /// it) in the UI language ([`i18n::engine_reason`]); the notifications keep the English.
    pub(crate) fn toast_reason(&mut self, why: &str) {
        self.toast_translated(i18n::engine_reason(why).to_owned(), why.to_owned());
    }

    fn toast_translated(&mut self, shown: String, english: String) {
        let english = (shown != english).then_some(english);
        self.toast_as(shown, english);
    }

    fn toast_as(&mut self, msg: String, english: Option<String>) {
        self.ui.notices.push_translated(&msg, english.as_deref(), figcraft_engine::cmd::comment::now_secs());
        self.ui.toast = Some((msg, ToastClock::Raised));
    }

    /// Say which of the shortcuts kept from an earlier run this version left out (`warnings`, as
    /// `pref.shortcutsImport` answers them): each in the notifications, counted at the bottom, as
    /// Load… in the Keyboard shortcuts panel says it. Nothing left out: nothing said.
    pub fn note_shortcuts_left_out(&mut self, warnings: &[String]) {
        if !warnings.is_empty() {
            crate::panels::shortcuts_panel::report_load(self, &json!({"warnings": warnings}));
        }
    }

    /// Say that `n` documents left unsaved by a crash, or kept by a quit that doesn't ask
    /// (Preferences ▸ Keep unsaved files when quitting), were opened again from recovery copies.
    pub fn note_recovered(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        // The copies may be a crash's or a quit's that kept them, whatever the preference says now:
        // the message doesn't say which.
        self.toast(i18n::trn("Reopened {n} unsaved files from the app's last run: save them to keep them", n, &[]));
    }

    /// Set the widths asked for this window's side panels (within their limits); the main
    /// window's are kept in the preferences.
    pub fn set_panel_widths(&mut self, left: f32, right: f32) {
        let within = |w: f32, range: std::ops::RangeInclusive<f32>| if w.is_finite() { w.clamp(*range.start(), *range.end()) } else { PANEL_DEFAULT };
        (self.ui.left_width, self.ui.right_width) = (within(left, LEFT_PANEL), within(right, RIGHT_PANEL));
        if self.windows.current == 0 {
            self.session.prefs.panel_widths = (self.ui.left_width, self.ui.right_width);
        }
    }

    /// What the toolbar covers this frame, when it shows the frame's `pill`: under the canvas that `room` leaves
    /// beside the left and right panels, `left` and `right` wide when open (the left one on the
    /// window's right when mirrored). Worked out before the panels draw, so they keep clear of where
    /// the toolbar is now, a resize included, not of where it was.
    pub(super) fn toolbar_footprint(
        &self,
        ctx: &egui::Context,
        room: egui::Rect,
        left: Option<f32>,
        right: Option<f32>,
        pill: Option<crate::toolbar::Kind>,
    ) -> Option<egui::Rect> {
        let (left, right) = (left.unwrap_or(0.0), right.unwrap_or(0.0));
        let (start, end) = if self.ui.mirrored { (right, left) } else { (left, right) };
        let canvas = egui::Rect::from_x_y_ranges(room.min.x + start..=room.max.x - end, room.y_range());
        pill.map(|pill| crate::toolbar::covered(pill, self, ctx, canvas))
    }

    /// The rows of the panel edge at `x`: all of `rows`, or where the toolbar reaches across it, down
    /// to what the toolbar covers (`bar`), so the edge doesn't take the toolbar's presses.
    pub(super) fn edge_rows(bar: Option<egui::Rect>, x: f32, rows: egui::Rangef) -> egui::Rangef {
        match bar {
            Some(bar) if bar.x_range().expand(8.0).contains(x) => egui::Rangef::new(rows.min, bar.min.y.max(rows.min)),
            _ => rows,
        }
    }

    /// Draws a sidebar's content `add` in `ui`, ended above what the toolbar covers (`bar`) where it
    /// reaches across the sidebar, so the controls pinned to its bottom and the ends of its lists
    /// stay clear of it. (A child `Ui` whether it reaches or not, so its widgets keep their ids as it
    /// comes and goes.)
    pub(super) fn above_toolbar<R>(&mut self, ui: &mut egui::Ui, bar: Option<egui::Rect>, add: impl FnOnce(&mut Self, &mut egui::Ui) -> R) -> R {
        let r = ui.max_rect();
        let clear = crate::toolbar::clearance(bar, r.x_range(), r.max.y);
        let room = r.with_max_y((r.max.y - clear).max(r.min.y));
        ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| add(self, ui)).inner
    }

    /// The edge between a side panel and the canvas, at `x` down `rows`: dragging it sizes the
    /// panel (`grows`: +1 for the left panel, whose edge is on its right, −1 for the right one), a
    /// double-click puts back the default width. Returns the width asked for, when it changed.
    pub(super) fn panel_edge(ui: &mut egui::Ui, name: &str, x: f32, rows: egui::Rangef, width: f32, grows: f32) -> Option<f32> {
        let grab = ui.style().interaction.resize_grab_radius_side;
        let rect = egui::Rect::from_x_y_ranges(x - grab..=x + grab, rows);
        let id = egui::Id::unique(("panel_edge", name));
        // Not focusable: an edge is a pointer target, so it must not take Tab/F6 focus from the
        // panels' controls (see `a11y::focusables`).
        let resp = ui.interact(rect, id, egui::Sense::CLICK | egui::Sense::DRAG);
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            ui.painter().vline(
                x,
                rows,
                egui::Stroke::new(2.0, {
                    let t = theme::Tokens::get(ui.ctx());
                    theme::accent_over(&t, t.panel)
                }),
            );
        }
        if resp.double_clicked() {
            return Some(PANEL_DEFAULT);
        }
        // The edge stays under the pointer where it was grabbed (also back from past a limit).
        let at = resp.interact_pointer_pos().filter(|_| resp.dragged())?;
        if resp.drag_started() {
            let pressed = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
            ui.data_mut(|d| d.insert_temp(id, pressed.x - x));
        }
        let grabbed: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
        let w = width + (at.x - grabbed - x) * grows;
        (w != width).then_some(w)
    }

    /// Reduced motion: the preference or the system's setting.
    pub fn reduce_motion(&self) -> bool {
        self.session.prefs.reduce_motion || self.services.reduce_motion()
    }

    /// The CJK, Bengali and Thai scripts the UI shows: the language's, the language picker's (Preferences open),
    /// typed text's, and those in the open file's names and comments (read when it changes, not
    /// mid-drag). Nothing is checked once every script has a face.
    pub(crate) fn cjk_needed(&mut self, ctx: &egui::Context, installed: u8) -> u8 {
        if installed == cjk::ALL {
            return installed;
        }
        let mut need = i18n::current().map_or(0, |l| cjk::language(l.code));
        if self.ui.preferences {
            need |= i18n::languages().iter().filter(|l| cjk::can_show(l.code)).fold(0, |m, l| m | cjk::language(l.code));
        }
        need |= ctx.input(|i| {
            i.events.iter().fold(0, |m, e| match e {
                egui::Event::Text(t) | egui::Event::Ime(egui::ImeEvent::Preedit { text: t, .. } | egui::ImeEvent::Commit(t)) => m | cjk::scripts(t),
                _ => m,
            })
        });
        let dragging = ctx.input(|i| i.pointer.any_down());
        // Pans and zooms change the revision too: only a new version of the document is looked
        // at, and only the layers it changed (a large file has hundreds of thousands of names).
        let current = self.session.docs.get(self.session.active).filter(|_| !dragging).map(|d| (d.uid, d.doc.clone()));
        if let Some((uid, doc)) = current {
            let before = self.cjk_checked.take().filter(|(u, _)| *u == uid).map(|(_, b)| b);
            if !before.as_ref().is_some_and(|b| Arc::ptr_eq(b, &doc)) {
                let mut scan = |s: &str| need |= cjk::scripts(s);
                scan(&doc.name);
                match before.as_ref().and_then(|b| doc.changed_ids(b, CJK_CHANGES)) {
                    Some(ids) => ids.into_iter().filter_map(|id| doc.node(id)).for_each(|n| scan(&n.name)),
                    None => doc.nodes().for_each(|n| scan(&n.name)),
                }
                doc.comments.iter().flat_map(|c| std::iter::once(&c.first).chain(&c.replies)).for_each(|m| {
                    scan(&m.author);
                    scan(&m.text);
                });
            }
            self.cjk_checked = Some((uid, doc));
        }
        need
    }

    /// Whether the right panel shows: never with the UI `hidden`; always on a design file; on a
    /// board, which has no prototypes or Dev Mode (its tab stays Design), only when asked for.
    pub(super) fn right_panel_shown(&mut self, hidden: bool) -> bool {
        let board = self.session.doc().is_ok_and(figcraft_engine::board::is_board);
        if board {
            self.ui.right_tab = RightTab::Design;
        }
        !hidden && (!board || self.ui.board_panel)
    }

    /// A narrow window's two buttons for the side panels (touch-sized); the open one closes again.
    pub(super) fn mobile_buttons(&mut self, ctx: &egui::Context, at: egui::Pos2) {
        let t = theme::Tokens::get(ctx);
        egui::Area::new(egui::Id::unique("mobile_panel_buttons")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
            for (side, icon, name) in
                [(MobilePanel::Left, icons::Icon::Layers, i18n::tr("Layers")), (MobilePanel::Right, icons::Icon::Panels, i18n::tr("Design"))]
            {
                let open = self.ui.mobile_panel == Some(side);
                let (r, resp) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::click());
                let resp = resp.on_hover_text(name);
                a11y::toggle(&resp, name, open);
                // Open: the accent fill and a heavier edge that reads on the panel, so the state shows
                // even when the accent is the panel's own colour.
                let (fill, edge) = if open {
                    (t.accent, egui::Stroke::new(2.0, theme::accent_over(&t, t.panel)))
                } else {
                    (t.panel, egui::Stroke::new(1.0, t.border))
                };
                ui.painter().rect(r, 8.0, fill, edge, egui::StrokeKind::Inside);
                icons::paint(ui.painter(), r.shrink(10.0), icon, if open { t.accent_on } else { t.icon });
                if resp.clicked() {
                    if side == MobilePanel::Left && !open {
                        self.ui.open_left_panel();
                    } else {
                        self.ui.mobile_panel = if open { None } else { Some(side) };
                    }
                }
                ui.add_space(4.0);
            }
        });
    }

    /// What the navigation bar, when `docked`, leaves of `room` for the side panels and the canvas.
    /// Worked out before the bar draws, so it keeps clear of the toolbar as the panels do.
    pub(super) fn beside_rail(room: egui::Rect, docked: bool, mirrored: bool) -> egui::Rect {
        match (docked, mirrored) {
            (false, _) => room,
            (true, false) => room.with_min_x(room.min.x + crate::layers::RAIL_WIDTH),
            (true, true) => room.with_max_x(room.max.x - crate::layers::RAIL_WIDTH),
        }
    }

    /// The navigation bar in its place at the window's edge (`side`), its controls clear of what
    /// the `toolbar` covers.
    pub(super) fn docked_rail(&mut self, ui: &mut egui::Ui, side: egui::Panel, toolbar: Option<egui::Rect>) {
        let t = theme::Tokens::get(ui.ctx());
        side.exact_size(crate::layers::RAIL_WIDTH)
            .resizable(false)
            .frame(egui::Frame::NONE.fill(t.panel))
            .show(ui, |ui| {
                a11y::region(&mut self.ui.nav, ui, a11y::Region::Layers, egui::accesskit::Role::Navigation, i18n::tr("Sidebar"));
                self.above_toolbar(ui, toolbar, crate::layers::rail);
            });
    }

    /// The navigation bar when it hides itself (`view.autoHideNavBar`): it comes out over the layers
    /// panel (the canvas keeps its width) when the pointer reaches the window's edge in `room`, and
    /// stays while the pointer is on it, the main menu it opened is open or one of its controls has
    /// the keyboard. Its controls keep clear of what the `toolbar` covers. Pointer moves already draw
    /// frames, so this asks for none.
    pub(super) fn nav_bar_peek(&mut self, ctx: &egui::Context, room: egui::Rect, mirrored: bool, toolbar: Option<egui::Rect>) {
        /// How far in from the window's edge the pointer brings the bar out.
        const EDGE: f32 = 4.0;
        let at_edge = |w: f32| if mirrored { room.with_min_x(room.max.x - w) } else { room.with_max_x(room.min.x + w) };
        let bar = at_edge(crate::layers::RAIL_WIDTH);
        let (pointer, down) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.any_down()));
        let over = |r: egui::Rect| pointer.is_some_and(|p| r.contains(p));
        // A drag that reaches the edge (a layer row, a panel's edge) doesn't bring it out.
        self.ui.nav_bar_out =
            if self.ui.nav_bar_out { over(bar) || self.ui.main_menu || self.ui.nav_bar_focus } else { !down && over(at_edge(EDGE)) };
        if !self.ui.nav_bar_out {
            self.ui.nav_bar_focus = false;
            return;
        }
        let t = theme::Tokens::get(ctx);
        egui::Area::new(egui::Id::unique("nav_bar_peek")).order(egui::Order::Middle).fixed_pos(bar.min).show(ctx, |ui| {
            ui.set_min_size(bar.size());
            ui.set_max_size(bar.size());
            ui.painter().rect(bar, 0.0, t.panel, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            a11y::region(&mut self.ui.nav, ui, a11y::Region::Layers, egui::accesskit::Role::Navigation, i18n::tr("Sidebar"));
            self.ui.nav_bar_focus = self.above_toolbar(ui, toolbar, crate::layers::rail);
        });
    }

    /// Leave room for Expand and the rulers. The strip stays within the canvas when
    /// selecting a layer brings the properties panel back.
    pub(super) fn minimized_actions(&mut self, ctx: &egui::Context, canvas: egui::Rect, mirrored: bool) {
        use i18n::tr;
        use icons::Icon;
        let prefs = &self.session.prefs;
        let (undo, redo) = self.session.undo_depth();
        let history = [(Icon::Undo, tr("Undo"), "edit.undo", undo > 0), (Icon::Redo, tr("Redo"), "edit.redo", redo > 0)];
        let zoom = [
            (Icon::Minus, tr("Zoom out"), "view.zoomOut", true),
            (Icon::Plus, tr("Zoom in"), "view.zoomIn", true),
            (Icon::FitContents, tr("Zoom to fit"), "view.zoomFit", true),
        ];
        let buttons = history
            .into_iter()
            .take(if prefs.minimized_history { history.len() } else { 0 })
            .chain(zoom.into_iter().take(if prefs.minimized_zoom { zoom.len() } else { 0 }));
        let count = buttons.clone().count();
        let inset = self.ruler_inset();
        let width = 8.0 + 26.0 * count as f32;
        if count == 0 || canvas.width() < inset + 56.0 + width || canvas.height() < inset + 48.0 {
            return;
        }
        let x = if mirrored { canvas.right() - 48.0 - width } else { canvas.left() + inset + 48.0 };
        let at = egui::pos2(x, canvas.top() + inset + 8.0);
        let t = theme::Tokens::get(ctx);
        egui::Area::new(egui::Id::unique("minimized_actions")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
            a11y::container(ui, egui::accesskit::Role::Toolbar, tr("Minimized canvas controls"));
            let (bar, _) = ui.allocate_exact_size(egui::vec2(width, 32.0), egui::Sense::hover());
            ui.painter().rect(bar, 16.0, t.panel, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            for (index, (icon, label, command, enabled)) in buttons.enumerate() {
                let col = if mirrored { count - 1 - index } else { index };
                let r = egui::Rect::from_min_size(bar.min + egui::vec2(5.0 + 26.0 * col as f32, 4.0), egui::vec2(24.0, 24.0));
                let id = ui.scope_id().with(command);
                if enabled {
                    if crate::widgets::icon_button_at(ui, id, r, icon, crate::shortcuts::tip(label, command)) {
                        self.run(command, json!({}));
                    }
                } else {
                    let resp = ui.interact(r, id, egui::Sense::hover());
                    a11y::button(&resp, label);
                    a11y::disabled(&resp);
                    icons::paint(ui.painter(), r.shrink(4.0), icon, t.icon_secondary);
                }
            }
        });
    }

    /// The way back from a minimized interface by mouse: a small Panels button at the top left of
    /// the canvas, where the navigation bar was (the shortcut works too).
    /// How far the rulers reach in from the canvas's top and left edges: 0 while they're hidden.
    pub(super) fn ruler_inset(&self) -> f32 {
        if self.session.ds().is_ok_and(|d| d.view.rulers_shown()) { crate::canvas::RULER } else { 0.0 }
    }

    pub(super) fn expand_button(&mut self, ctx: &egui::Context, at: egui::Pos2) {
        use a11y::Tip as _;
        let t = theme::Tokens::get(ctx);
        egui::Area::new(egui::Id::unique("expand_interface")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
            let resp = resp.tip(i18n::tr("Expand the interface"));
            ui.painter().rect(r, 8.0, t.panel, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            icons::paint(ui.painter(), r.shrink(8.0), icons::Icon::Panels, t.icon);
            if resp.clicked() {
                self.run("view.minimize", serde_json::json!({}));
            }
        });
    }

    /// Draw the toast: start its lifetime on the frame **after** the first drawn frame, request
    /// that frame and the frame that hides it, expire and remove it at the deadline, and place it
    /// at the bottom centre.
    pub(super) fn toast_ui(&mut self, ctx: &egui::Context) {
        let Some((msg, clock)) = &mut self.ui.toast else { return };
        let now = ctx.input(|i| i.time);
        // The clock starts on the frame after the one that first draws the toast: that frame's
        // time was taken before whatever raised it ran (a file dialog, a long open), and would
        // count that wait against it, so a failed open's message expired before it was seen.
        let left = match *clock {
            ToastClock::Raised => {
                *clock = ToastClock::Drawn;
                ctx.request_repaint();
                TOAST_SECS
            }
            ToastClock::Drawn => {
                *clock = ToastClock::Since(now);
                TOAST_SECS
            }
            ToastClock::Since(t) => TOAST_SECS - (now - t),
        };
        if left <= 0.0 {
            self.ui.toast = None;
            return;
        }
        let msg = msg.clone();
        // Nothing moves while it shows: the next frame it needs is the one that hides it.
        if matches!(clock, ToastClock::Since(_)) {
            repaint_in(ctx, left);
        }
        Self::draw_toast(ctx, msg);
    }

    /// Draw a toast saying `msg` at the bottom centre of the window `ctx` draws in (the main
    /// window, or another OS window from inside its viewport).
    pub(crate) fn draw_toast(ctx: &egui::Context, msg: String) {
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("toast"))
            .fixed_pos(egui::pos2(screen.center().x, screen.max.y - 96.0))
            .pivot(egui::Align2::CENTER_BOTTOM)
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(0x1E, 0x1E, 0x1E))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        // Wrapped at a readable width (the area alone would wrap at a sliver).
                        let width = (screen.width() - 64.0).clamp(120.0, 480.0);
                        let galley = ui.painter().layout(msg.clone(), theme::regular(12.0), egui::Color32::WHITE, width);
                        crate::a11y::announce(&ui.label(galley), &msg);
                    });
            });
    }
}
