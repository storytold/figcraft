use super::{
    Done, FigApp, LeftTab, MobilePanel, NodeId, PANEL_DEFAULT, RightTab, Value, comments, dev_compare, dialogs, home, import_report, json, layers,
    live, menus, missing_fonts, plugins_ui, present, tabs, updates_ui, versions,
};

use crate::i18n::tr_noop;

/// The toggles [`FigApp::note_toggle`] announces: command, then what it says turned on and off.
pub(crate) const TOGGLE_NOTES: &[(&str, &str, &str)] = &[
    ("view.pixelGrid", tr_noop("Pixel grid on"), tr_noop("Pixel grid off")),
    ("view.layoutGrids", tr_noop("Layout grids on"), tr_noop("Layout grids off")),
    ("view.maskOutlines", tr_noop("Mask outlines on"), tr_noop("Mask outlines off")),
    ("view.frameOutlines", tr_noop("Frame outlines on"), tr_noop("Frame outlines off")),
    ("view.outlinesHiddenLayers", tr_noop("Hidden layers shown in outline mode"), tr_noop("Hidden layers left out of outline mode")),
    ("view.outlinesObjectBounds", tr_noop("Object bounds shown in outline mode"), tr_noop("Object bounds left out of outline mode")),
    ("view.snapGeometry", tr_noop("Snap to geometry on"), tr_noop("Snap to geometry off")),
    ("view.snapObjects", tr_noop("Snap to objects on"), tr_noop("Snap to objects off")),
    ("view.snapPixel", tr_noop("Snap to pixel grid on"), tr_noop("Snap to pixel grid off")),
    ("component.multiEditVariants", tr_noop("Editing matching layers in all variants"), tr_noop("Editing one variant at a time")),
    ("pref.liveDrag", tr_noop("Redraw layers while dragging on"), tr_noop("Redraw layers while dragging off: only the outline moves")),
    ("pref.followSpotlight", tr_noop("Following spotlights on"), tr_noop("Following spotlights off: your view stays when someone spotlights")),
];

impl FigApp {
    /// Dismiss the composer after a successful switch away from the Comment tool.
    pub(crate) fn clear_comment_draft_after_tool_set(&mut self, id: &str, succeeded: bool) {
        if id == "tool.set" && succeeded && self.session.tool.tool != figcraft_engine::tools::ToolId::Comment {
            self.ui.comments.draft = None;
        }
    }

    /// Run a command, surfacing errors as a toast. Returns the result.
    pub fn run(&mut self, id: &str, params: Value) -> Option<Value> {
        self.run_command(id, &params).map_err(|e| self.failed(id, &e)).ok()
    }

    fn run_command(&mut self, id: &str, params: &Value) -> figcraft_engine::Result<Value> {
        let layers_generation = self.session.clipboard.layers_generation;
        let r = self.session.execute(id, params);
        self.clear_comment_draft_after_tool_set(id, r.is_ok());
        self.handle_ui_requests();
        self.invalidate_synthetic_copy(layers_generation);
        // A command may change the file the window shows (`doc.switch`, `doc.nextTab`,
        // `file.open`/`file.close`). Record that presentation before returning, so an in-flight
        // screenshot admitted on the old file cannot accept pixels from the new one.
        self.observe_presentation();
        if let Ok(v) = &r {
            self.note_toggle(id, v);
            self.note_skipped(id, v);
            self.note_elsewhere(id, v);
        }
        r
    }

    /// Settings whose change may not show on the canvas at once say which way they went at the
    /// bottom: snapping and Redraw layers while dragging act on the next drag, the pixel grid shows
    /// only zoomed in, and the outline settings only where there is something for them to outline.
    fn note_toggle(&mut self, id: &str, result: &Value) {
        let Some(on) = result.get("on").and_then(Value::as_bool) else { return };
        if let Some((_, on_msg, off_msg)) = TOGGLE_NOTES.iter().find(|(k, ..)| *k == id) {
            self.toast(crate::i18n::tr(if on { on_msg } else { off_msg }));
        }
    }

    /// Replace math with result says how many of the selected text layers weren't math and stayed
    /// as they were.
    fn note_skipped(&mut self, id: &str, result: &Value) {
        let n = result.get("skipped").and_then(Value::as_array).map_or(0, Vec::len);
        if id == "text.calculate" && n > 0 {
            self.toast(crate::i18n::trn("{n} text layers aren't math and stayed as they were", n, &[]));
        }
    }

    /// Undo and redo take back only the page shown's steps: when it has none, or its step waits
    /// for a later one on another page, say which page (#3421).
    fn note_elsewhere(&mut self, id: &str, result: &Value) {
        let Some(elsewhere) = result.get("elsewhere") else { return };
        let Some(name) = elsewhere.get("name").and_then(Value::as_str) else { return };
        let after = elsewhere.get("after").and_then(Value::as_bool).unwrap_or(false);
        let page = [("page", &name as &dyn std::fmt::Display)];
        let msg = match (id, after) {
            ("edit.undo", false) => crate::i18n::trf("Nothing to undo on this page. The last change was made on {page}.", &page),
            ("edit.redo", false) => crate::i18n::trf("Nothing to redo on this page. The next change was made on {page}.", &page),
            ("edit.undo", true) => crate::i18n::trf("Undo the later change on {page} first: this page's change can't go before it.", &page),
            ("edit.redo", true) => crate::i18n::trf("Redo the change on {page} first: this page's change can't come back before it.", &page),
            _ => return,
        };
        self.toast(msg);
    }

    /// A programmatic command that changed the engine clipboard never wrote the system clipboard:
    /// forget the old system mirror so a later user paste does not trust it as our own copy.
    /// `before` is the layers generation captured before the command ran.
    pub(crate) fn invalidate_synthetic_copy(&mut self, before: u64) {
        if self.control_synthetic && self.session.clipboard.layers_generation != before {
            self.ui.last_copy = None;
        }
    }

    /// Record the file the window drawing now shows, with a monotonic generation that changes on
    /// every switch (an A→B→A switch is two generations, never the admitted one again).
    pub(crate) fn observe_presentation(&mut self) {
        let window = self.windows.current;
        self.windows.presentation(&self.session, window);
    }

    /// [`run`](Self::run) for something the user did (a dialog, a drop, a paste, a recent file):
    /// a file it imports shows its import report. Programmatic calls use `run` and never open one.
    pub fn run_user(&mut self, id: &str, params: Value) -> Option<Value> {
        match self.run_command(id, &params) {
            Ok(result) => {
                self.user_ran(id, params, &result);
                Some(result)
            }
            Err(error) => {
                if !matches!(&error, figcraft_engine::EngineError::FigImportBudget(_)) || !import_report::offer_retry(self, id, params, false) {
                    self.failed(id, &error);
                }
                None
            }
        }
    }

    /// [`run_user`](Self::run_user) that hands its error back instead of showing it, for a caller
    /// that has something else to fall back on.
    pub(crate) fn try_run_user(&mut self, id: &str, params: Value) -> figcraft_engine::Result<Value> {
        let result = self.run_command(id, &params)?;
        self.user_ran(id, params, &result);
        Ok(result)
    }

    /// What follows a user's command that worked: the import report, missing fonts, a retry offer.
    fn user_ran(&mut self, id: &str, params: Value, result: &Value) {
        import_report::capture(self, id, &params, result);
        missing_fonts::check_later(self, id, Some(result));
        if result.get("retryWithHigherFigLimits").and_then(Value::as_bool) == Some(true) {
            import_report::offer_retry(self, id, params, true);
        }
    }

    /// Show command `id`'s error: the toast in the UI language ([`FigApp::toast_engine`]), the last
    /// error and the notifications (which the control channel reports) and the log in the engine's
    /// English. One that needs a selection is quietly ignored with nothing selected (automation
    /// still gets the error).
    pub(crate) fn failed(&mut self, id: &str, e: &figcraft_engine::EngineError) {
        if e.is_nothing_selected() {
            return;
        }
        let msg = e.to_string();
        // A plugin's failure text may carry CR or terminal controls: log it escaped.
        log::warn!("{id}: {}", msg.escape_debug());
        self.toast_engine(e);
        self.ui.last_error = Some(msg);
    }

    /// Show an error as a toast, kept as the last error.
    pub fn show_error(&mut self, msg: String) {
        self.toast(msg.clone());
        self.ui.last_error = Some(msg);
    }

    /// Run a command that may talk to a server without waiting for it (the engine's
    /// [`start_background`](Session::start_background)): `done` gets the result, at once or when
    /// the answer arrives (the network wakes the window then); errors show as with [`run`](Self::run).
    /// [`Session::waiting_for`] tells the panels to show that it's on its way.
    pub fn run_background(&mut self, ctx: &egui::Context, id: &str, params: Value, done: Done) {
        self.waiting.retain(|(c, _)| c != id);
        let r = self.session.start_background(id, params);
        self.handle_ui_requests();
        match r {
            Ok(Some(v)) => done(self, ctx, v),
            Ok(None) => self.waiting.push((id.to_string(), done)),
            Err(e) => self.failed(id, &e),
        }
    }

    /// Stop waiting for command `id` (Cancel, or its window closed): its answer is dropped.
    pub fn cancel_background(&mut self, id: &str) {
        self.session.cancel_background(id);
        self.waiting.retain(|(c, _)| c != id);
    }

    /// Hand the results of background commands that finished to what's waiting for them.
    fn background_done(&mut self, ctx: &egui::Context) {
        while let Some((id, r)) = self.session.take_background_done() {
            self.handle_ui_requests();
            let done = self.waiting.iter().position(|(c, _)| *c == id).map(|i| self.waiting.remove(i).1);
            match (r, done) {
                (Ok(v), Some(done)) => done(self, ctx, v),
                (Ok(_), None) => {}
                (Err(e), _) => self.failed(&id, &e),
            }
        }
    }

    /// Dev Mode (the Inspect tab): the canvas measures on hover without Alt and edits nothing;
    /// entering it ends editing text or vectors.
    pub(super) fn sync_dev_mode(&mut self) {
        let dev = self.ui.right_tab == RightTab::Inspect;
        if dev && !self.session.tool.dev_mode {
            let _ = self.session.drop_gesture();
            let editing = self.session.ds().map(|d| (d.text_edit.is_some(), d.vector_edit.is_some())).unwrap_or_default();
            for (on, cmd) in [(editing.0, "text.edit.end"), (editing.1, "vector.edit.end")] {
                if on {
                    self.run(cmd, json!({}));
                }
            }
        }
        self.session.tool.dev_mode = dev;
    }

    /// The Design panel's Markdown field shown, with the keyboard in it.
    fn edit_document_source(&mut self) {
        self.show_right_tab(RightTab::Design);
        // Boards hide the Design panel until asked for: the field is in it.
        self.ui.board_panel |= self.session.doc().is_ok_and(figcraft_engine::board::is_board);
        // So does a hidden interface, and a narrow window until its button opens the panel.
        if self.session.ds().is_ok_and(|d| d.view.ui_hidden) {
            self.run("view.toggleUi", json!({"on": false}));
        }
        if self.ui.narrow {
            self.ui.mobile_panel = Some(MobilePanel::Right);
        }
        self.ui.focus_markdown = true;
    }

    /// A direct request for a tab also reveals it when its sidebar is closed.
    fn show_right_tab(&mut self, tab: RightTab) {
        self.ui.right_tab = tab;
        if self.session.doc().is_ok_and(figcraft_engine::board::is_board) {
            return;
        }
        if self.ui.narrow {
            self.ui.mobile_panel = Some(MobilePanel::Right);
        } else if let Ok(ds) = self.session.ds_mut()
            && ds.view.ui_minimized
        {
            ds.view.minimized_right = Some(true);
        } else {
            self.ui.right_collapsed = false;
        }
    }

    fn toggle_sidebar(&mut self, side: MobilePanel) {
        if self.ui.narrow {
            self.ui.mobile_panel = (self.ui.mobile_panel != Some(side)).then_some(side);
            return;
        }
        if side == MobilePanel::Right && self.session.doc().is_ok_and(figcraft_engine::board::is_board) {
            self.ui.board_panel = !self.ui.board_panel;
            return;
        }
        if self.session.ds().is_ok_and(|d| d.view.ui_minimized) {
            let right = self.right_panel_shown(false);
            if let Ok(ds) = self.session.ds_mut() {
                match side {
                    MobilePanel::Left => ds.view.minimized_left = !ds.view.minimized_left,
                    MobilePanel::Right => ds.view.minimized_right = Some(!right),
                }
            }
            return;
        }
        match side {
            MobilePanel::Left if self.ui.left_collapsed => self.ui.open_left_panel(),
            MobilePanel::Left => self.ui.close_left_panel(),
            MobilePanel::Right => self.ui.right_collapsed = !self.ui.right_collapsed,
        }
    }

    /// Act on UI requests queued by commands (dialogs, panels).
    pub fn handle_ui_requests(&mut self) {
        let reqs = std::mem::take(&mut self.session.ui_requests);
        for r in reqs {
            match r.kind.as_str() {
                "dialog.about" => {
                    self.ui.about = true;
                    self.ui.about_tab = dialogs::AboutTab::About;
                }
                "dialog.preferences" => self.ui.preferences = true,
                "dialog.missingFonts" => missing_fonts::request(self),
                "dialog.createFromColor" => crate::sampled_color::request(self, &r.data),
                "panel.shortcuts" => self.ui.shortcuts_panel = !self.ui.shortcuts_panel,
                "palette.actions" => menus::toggle_palette(&mut self.ui),
                "panel.design" if self.session.doc().is_ok_and(figcraft_engine::board::is_board) => self.ui.board_panel = !self.ui.board_panel,
                "panel.design" => self.show_right_tab(RightTab::Design),
                "board.editText" => {
                    if let Some(id) = r.data.get("id").and_then(figcraft_engine::params::id_of)
                        && let Err(e) = figcraft_engine::board::edit_text(&mut self.session, id)
                    {
                        self.toast_engine(&e);
                    }
                }
                "document.editSource" => self.edit_document_source(),
                #[cfg(not(target_arch = "wasm32"))]
                "agent.renameLayers" => crate::rename_layers::start(self, &r.data),
                #[cfg(not(target_arch = "wasm32"))]
                "agent.generateVector" => crate::generate_vector::start(self, &r.data),
                // A document's variable link (`document.followLink`): the engine found the variable.
                "variable.open" => {
                    if let (Some(c), Some(id)) = (r.data["collection"].as_str(), r.data["id"].as_str()) {
                        let next = crate::variables_panel::Editor::at_variable(c.into(), id.into());
                        crate::variables_panel::replace(self, Some(next));
                    }
                }
                "panel.prototype" => self.show_right_tab(RightTab::Prototype),
                "panel.designPrototype" => {
                    self.show_right_tab(if self.ui.right_tab == RightTab::Prototype { RightTab::Design } else { RightTab::Prototype });
                }
                "panel.devMode" => {
                    self.show_right_tab(if self.ui.right_tab == RightTab::Inspect { RightTab::Design } else { RightTab::Inspect });
                }
                "panel.leftSidebar" => self.toggle_sidebar(MobilePanel::Left),
                "panel.rightSidebar" => self.toggle_sidebar(MobilePanel::Right),
                "panel.widths" => {
                    let width = |k: &str| r.data.get(k).and_then(Value::as_f64).map(|w| w as f32);
                    let (left, right) = (width("left"), width("right"));
                    let reset = left.is_none() && right.is_none();
                    self.set_panel_widths(
                        left.unwrap_or(if reset { PANEL_DEFAULT } else { self.ui.left_width }),
                        right.unwrap_or(if reset { PANEL_DEFAULT } else { self.ui.right_width }),
                    );
                    self.save_prefs();
                }
                "focus.region" => self.ui.nav.step(r.data.get("step").and_then(Value::as_i64).unwrap_or(1).clamp(-4, 4) as i32),
                "panel.layers" => self.ui.left_tab = LeftTab::File,
                "panel.assets" => {
                    self.ui.left_tab = LeftTab::Assets;
                    self.ui.open_left_panel();
                    self.ui.versions = Default::default();
                }
                "panel.moreShapes" => {
                    self.ui.left_tab = LeftTab::Shapes;
                    self.ui.open_left_panel();
                    self.ui.versions = Default::default();
                }
                "panel.versionHistory" => versions::open(self),
                "view.versionCompare" => {
                    self.ui.version_compare = Some(crate::version_compare::CompareView::requested(&r.data));
                }
                "view.devCompare" => {
                    self.ui.dev.compare = dev_compare::CompareView::requested(&r.data);
                }
                "panel.libraries" => {
                    self.ui.left_tab = LeftTab::Assets;
                    self.ui.open_left_panel();
                    self.ui.libraries = true;
                    self.ui.design_map = false;
                }
                "panel.designSystem" => {
                    self.ui.left_tab = LeftTab::Assets;
                    self.ui.open_left_panel();
                    self.ui.libraries = false;
                    self.ui.design_map = true;
                }
                "home" => self.ui.home = true,
                "home.templates" => {
                    self.ui.home = true;
                    self.ui.home_view.section = home::Section::Templates;
                }
                "home.gettingStarted" => {
                    self.ui.home = true;
                    self.ui.home_view.section = home::Section::Recents;
                    self.save_prefs();
                }
                "dialog.saveAs" => self.save_as_dialog(),
                "dialog.colorProfile" => self.ui.color_profile = self.session.doc().ok().map(|d| d.color_profile),
                "present" => {
                    if let Some(start) = r.data.get("start").and_then(figcraft_engine::params::id_of) {
                        if r.data.get("window").and_then(Value::as_bool) == Some(true) {
                            present::open_window(self, start);
                        } else {
                            tabs::open_present(self, start);
                        }
                    }
                }
                "present.options" => {
                    let v = &mut self.ui.present_view;
                    if let Some(s) = r.data.get("scale").and_then(|s| s.as_str()).and_then(present::PresentScale::parse) {
                        v.scale = s;
                    }
                    if let Some(f) = r.data.get("deviceFrame").and_then(|f| f.as_bool()) {
                        v.device_frame = f;
                    }
                    if let Some(h) = r.data.get("hotspotHints").and_then(|h| h.as_bool()) {
                        v.hotspot_hints = h;
                    }
                    if let Some(i) = r.data.get("inspect").and_then(|i| i.as_bool()) {
                        v.inspect = i;
                    }
                    if let Some(h) = r.data.get("hideUi").and_then(|h| h.as_bool()) {
                        v.hide_ui = h;
                    }
                    // The presenter on screen and the one in a window of its own both take them.
                    let window = self.ui.present_window.as_mut().map(|w| &mut w.pres);
                    for p in self.ui.present.as_mut().into_iter().chain(window) {
                        p.view.device_frame = v.device_frame;
                        p.view.hotspot_hints = v.hotspot_hints;
                        p.view.inspect = v.inspect;
                        p.view.hide_ui = v.hide_ui;
                        p.set_scale(v.scale);
                    }
                }
                "preview" => {
                    if let Some(start) = r.data.get("start").and_then(figcraft_engine::params::id_of) {
                        // The preview draws over the editor and must not stay behind the presenter.
                        tabs::pause_present(self);
                        self.ui.home = false;
                        let mut pane = present::Pane::new(start, &self.session);
                        pane.window = r.data.get("window").and_then(Value::as_bool).unwrap_or(false);
                        pane.set_follow(r.data.get("follow").and_then(Value::as_bool).unwrap_or(false));
                        self.ui.preview = Some(pane);
                    }
                }
                "preview.close" => self.ui.preview = None,
                "open.help" => self.services.open_url("https://getartcraft.com/apps/figcraft"),
                // A link in text activated while editing (`text.openLink`): the engine checked it
                // is a web or mail link.
                "open.url" => {
                    if let Some(url) = r.data["url"].as_str() {
                        self.services.open_url(url);
                    }
                }
                // Edit in PhotoCraft wrote the image to `path`; when PhotoCraft can't start, the file is shown
                // in its folder, since a save from any editor updates the layer.
                "open.photocraft" => {
                    if let Some(path) = r.data["path"].as_str().map(std::path::Path::new)
                        && !self.services.open_in_photocraft(path)
                    {
                        self.services.reveal_path(path);
                        self.toast(crate::i18n::tr(
                            "PhotoCraft couldn't be started, so the image is shown in its folder: save it from any image editor to update the layer.",
                        ));
                    }
                }
                "layers.collapseAll" => layers::collapse_all(self),
                "contextMenu" => self.ui.key_menu = true,
                "selectArea" => self.start_key_box(),
                "image.crop" => {
                    let target = r
                        .data
                        .get("id")
                        .and_then(figcraft_engine::params::id_of)
                        .zip(r.data.get("index").and_then(Value::as_u64))
                        .map(|(id, i)| (id, i as usize));
                    if r.data.get("picker").and_then(Value::as_bool) == Some(true) {
                        // A double-click on the image: its fill opens in the colour picker, which
                        // shows the Crop paint's handles on the canvas (crop mode would close it).
                        self.ui.crop = None;
                        if let Some((id, index)) = target {
                            self.open_picker(crate::colorpicker::PickerTarget::Paint { fills: true, index, ids: vec![id] }, None);
                        }
                    } else {
                        // Crop mode takes the canvas: an open colour picker would edit the same paint.
                        self.ui.picker = None;
                        self.ui.crop = target;
                        self.ui.crop_ratio = None;
                    }
                }
                "canvas.renameLabel" => {
                    self.ui.rename_label = r.data.get("id").and_then(figcraft_engine::params::id_of).map(|id| layers::Rename { id, start: true });
                }
                "layers.rename" => {
                    let ids: Vec<NodeId> =
                        r.data.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(figcraft_engine::params::id_of).collect();
                    if ids.len() > 1 {
                        dialogs::open_batch_rename(self, &ids);
                    } else {
                        layers::start_rename(self, &ids);
                    }
                }
                "comment.open" => {
                    if let Some(id) = r.data.get("id").and_then(Value::as_u64) {
                        self.ui.comments.show(id);
                    }
                }
                "annotation.new" => {
                    // The Annotation tool: show the Inspect tab (never toggle it away) and put the
                    // caret in the layer's new-note field.
                    // Only a selected layer's field can show; a request for anything else would wait
                    // and take the keyboard later.
                    let shown =
                        |id| self.session.selection().contains(&id) && self.session.doc().is_ok_and(|d| d.node(id).is_some_and(|n| !n.is_page()));
                    if let Some(id) = r.data.get("id").and_then(figcraft_engine::params::id_of).filter(|id| shown(*id)) {
                        self.show_right_tab(RightTab::Inspect);
                        self.ui.dev.focus_new_note = Some(id);
                    }
                }
                "comment.new" => {
                    let x = r.data.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let y = r.data.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    // A drag with the Comment tool marked out a region.
                    let area = r.data.get("width").and_then(Value::as_f64).zip(r.data.get("height").and_then(Value::as_f64)).map(|(w, h)| [w, h]);
                    comments::start_draft_on(self, x, y, area);
                }
                "dialog.unsaved" => {
                    // `file.close` refused a file with unsaved changes: ask about it.
                    let i = r.data.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).unwrap_or(self.session.active);
                    if let Some(d) = self.session.docs.get(i) {
                        self.ui.close_tab = Some(crate::windows::TabClose::Ask(d.uid));
                    }
                }
                "dialog.plugins" => self.ui.plugins_window = true,
                "dialog.pluginSave" => plugins_ui::save_file(self, &r.data),
                "dialog.cursorChat" => live::open_chat(self),
                "window.new" | "window.focus" | "window.fullscreen" | "session.restore" => self.window_requests.push(r),
                _ => {}
            }
        }
        if let Some(m) = self.session.message.take() {
            self.toast(m);
        }
    }

    /// Work safe from a logic-only callback (`App::logic`, which also runs while hidden) and from
    /// a normal UI pass: consumed control work, live polling, background completions, autosave and
    /// recovery deadlines. It never reads UI input, so it must not scan events, run shortcuts or
    /// lay out anything.
    pub fn background_tick(&mut self, ctx: &egui::Context) {
        // The agents link follows the launcher's switch and the agent settings without a restart.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(agents) = self.agents.as_mut() {
            let consent = figcraft_engine::agents_consent(self.session.prefs.connect_agents);
            agents.sync(&self.session.prefs.agents, consent, &self.session.prefs.agent_servers, &craft_ui::runtime::windows::WindowHost::of(ctx));
        }
        crate::control::background(self, ctx);
        self.restore.main_was = self.session.ds().ok().map(|d| d.uid);
        // What happened in a live session (the network woke us for it).
        let panels = plugins_ui::panel_windows_now(self);
        if self.session.live_poll() {
            if let Some(m) = self.session.message.take() {
                self.toast(live::failure_text(&m));
            }
            self.background_done(ctx);
            plugins_ui::wake_detached_panels(self, ctx, &panels);
        }
        // A pass applies others' batches for a limited time: the rest come next frame.
        if self.session.live_backlog() {
            ctx.request_repaint();
        }
        // Files that arrived without a command (joined, recovered) take the kept View toggles too.
        self.session.apply_view_prefs();
        // Widget timers fire here whichever window shows their file, even while it is hidden.
        self.widget_timers_tick(ctx);
        let now = self.clock.now();
        self.autosave_tick(ctx, now);
        self.auto_save_tick(ctx, now);
        updates_ui::tick(self, ctx);
        crate::plugins_ui::check_updates(self, ctx);
        crate::assets_panel::refresh_libraries(self, ctx);
        crate::assets_panel::forget_moved_publish_choices(self, ctx);
        // The timer music follows a pause, stop or 0:00 that arrived while the window is hidden;
        // it asks to be woken when the soonest timer runs out.
        crate::timer_music::sync(self, ctx);
        self.logic_ticked = true;
    }
}
