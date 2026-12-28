use super::{
    AUTO_SAVE_BLOCKED_SECS, AUTO_SAVE_RETRY_SECS, AUTO_SAVE_SECS, AUTOSAVE_SECS, Arc, DialogFuture, FigApp, OsStr, Path, PathBuf, PendingDialog,
    PickFuture, Picked, Poll, RepaintWaker, Services, TaskContext, Value, Waker, dialogs, i18n, json, repaint_in, windows,
};
use crate::Delivery;
use figcraft_engine::cmd::file::FileSnapshot;

impl FigApp {
    pub fn save_as_dialog(&mut self) {
        if self.services.downloads() {
            let _ = self.save_download(None);
            return;
        }
        let Ok(name) = self.session.doc().map(|d| d.name.clone()) else { return };
        self.pick_save(i18n::tr("Save as"), &format!("{name}.figcraft"), &["figcraft", "fig"], |app, mut p| {
            if p.extension().is_none_or(OsStr::is_empty) {
                if !p.set_extension("figcraft") {
                    app.toast(i18n::tr("Use the .figcraft or .fig extension."));
                    return;
                }
                // This name wasn't confirmed by the system dialog: don't replace an existing file.
                match p.try_exists() {
                    Ok(false) => {}
                    Ok(true) => {
                        app.toast(i18n::tr("A .figcraft file with this name already exists. Choose its full name to confirm replacement."));
                        return;
                    }
                    Err(e) => {
                        app.toast(e.to_string());
                        return;
                    }
                }
            } else if !p.extension().and_then(OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("figcraft") || e.eq_ignore_ascii_case("fig")) {
                app.toast(i18n::tr("Use the .figcraft or .fig extension."));
                return;
            }
            if let Some(r) = app.run("file.saveAs", json!({"path": p.to_string_lossy()})) {
                dialogs::file_saved(app, &r);
            }
        });
    }

    /// Save by handing the file over as a download. `keep`: the name a Save of a host-opened
    /// document keeps; `None` is a Save As, under the document's own name. A host that confirms
    /// what it stores leaves the file unsaved until it answers ([`Delivery::Pending`]).
    ///
    /// The result is the save's own (`file.saveAs`'s, without the file's `data`) under the name it
    /// was handed over as, with `saved` and, while the host has yet to confirm it, `pending`. The
    /// error says why nothing was handed over; it was shown as the user's Save shows it.
    pub(crate) fn save_download(&mut self, keep: Option<&str>) -> Result<Value, String> {
        // Kept by the platform itself: no file to write here only to hand it over.
        let tab = self.session.docs.get(figcraft_engine::branches::file_tab(&self.session)).filter(|_| keep.is_some());
        let kept = tab.and_then(|d| Some((self.services.save_kept(&self.session, d.uid)?, FileSnapshot::of_document_itself(d))));
        let (kept, file) = kept.unzip();
        let by_platform = kept.is_some();
        let mut r = if let Some(file) = file {
            file.with_font_warning(json!({}))
        } else {
            match self.session.execute("file.saveAs", &json!({"data": true})) {
                Ok(r) => r,
                Err(e) => {
                    self.failed("file.saveAs", &e);
                    return Err(e.to_string());
                }
            }
        };
        let name = keep.unwrap_or_else(|| r["name"].as_str().unwrap_or_default()).to_string();
        let delivery = kept.unwrap_or_else(|| self.deliver_document(&name, &r, keep.is_none()));
        if let Some(out) = r.as_object_mut() {
            out.remove("data");
            out.insert("name".into(), json!(name));
            out.insert("saved".into(), json!(delivery == Delivery::Saved));
        }
        match delivery {
            Delivery::Saved => {
                self.run("file.markSaved", json!({}));
                dialogs::file_saved(self, &r);
            }
            Delivery::Pending => {
                // A host's answer brings the warning along later (`document_stored`), the platform's doesn't.
                self.toast(if by_platform && r.get("warnings").is_some() {
                    i18n::trf(
                        "Saving {name}… Some fonts may be missing from the file's font record: text is bound to font variables in too many mode combinations.",
                        &[("name", &name)],
                    )
                } else {
                    i18n::trf("Saving {name}…", &[("name", &name)])
                });
                r["pending"] = json!(true);
            }
            Delivery::Refused => return Err(format!("{name} wasn't saved: it couldn't be handed over")),
        }
        Ok(r)
    }

    /// The name a Save of the file in front hands it to the host under, instead of writing a file:
    /// the host opened a document file as that file ([`Services::host_file`]) and the file in
    /// front has no native path of its own to save to (as for [`save`](Self::save)). Another tab,
    /// a new file or one opened since, never goes out under the host's file.
    pub(crate) fn host_save_name(&self) -> Option<String> {
        if self.has_native_path() {
            return None;
        }
        let uid = self.session.docs.get(figcraft_engine::branches::file_tab(&self.session))?.uid;
        self.services.host_file(uid).filter(|n| is_document_file(n))
    }

    /// The file in front (a branch tab: its main file) has a path a Save writes to. A path ending
    /// in .fig is never saved over silently: a .fig destination is an export copy.
    fn has_native_path(&self) -> bool {
        let tab = figcraft_engine::branches::file_tab(&self.session);
        self.session
            .docs
            .get(tab)
            .and_then(|d| d.path.as_deref())
            .is_some_and(|path| !Path::new(path).extension().and_then(OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("fig")))
    }

    /// [`download`](Self::download) for the document's own file (`file.saveAs {data: true}`'s
    /// result), through [`Services::deliver_document`] with the file as it is now.
    fn deliver_document(&mut self, name: &str, result: &Value, save_as: bool) -> Delivery {
        use base64::Engine as _;
        let bytes = result["data"].as_str().and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok());
        let file = self.session.docs.get(figcraft_engine::branches::file_tab(&self.session)).map(FileSnapshot::of);
        let delivery = match (bytes, file) {
            (Some(bytes), Some(file)) => self.services.deliver_document(name, &bytes, file, save_as),
            _ => Delivery::Refused,
        };
        if delivery == Delivery::Refused {
            self.toast(i18n::trf("Couldn't download {name}", &[("name", &name)]));
        }
        delivery
    }

    /// The host stored the document file handed over as `file` under `name`
    /// ([`Delivery::Pending`]): the document is saved as of then, and edits made since stay
    /// unsaved. Nothing changes for a tab closed, saved or reverted meanwhile.
    pub fn document_stored(&mut self, name: &str, file: FileSnapshot) {
        let result = file.with_font_warning(json!({"name": name}));
        if file.delivered(&mut self.session) {
            dialogs::file_saved(self, &result);
        }
    }

    /// The host didn't store the document file handed over under `name` ([`Delivery::Pending`]),
    /// for the reason `why`: the document keeps its unsaved changes, and the user is told.
    pub fn document_not_stored(&mut self, name: &str, why: &str) {
        self.show_error(i18n::trf("{name} wasn't saved: {why}", &[("name", &name), ("why", &why)]));
    }

    /// [`save`](Self::save), writing a native file on another thread so a large one doesn't
    /// freeze the window (Save in the menu and its shortcut).
    pub fn save_in_background(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if crate::control_async::spawn_ui_save(self) {
            return;
        }
        self.save();
    }

    /// Says a save is done, and that the file's font record may be incomplete when the save warns so.
    pub(crate) fn toast_saved(&mut self, result: &Value) {
        if result["warnings"].as_array().is_some_and(|w| !w.is_empty()) {
            self.toast(i18n::tr(
                "Saved. Some fonts may be missing from the file's font record: text is bound to font variables in too many mode combinations.",
            ));
        } else {
            self.toast(i18n::tr("Saved"));
        }
    }

    pub fn save(&mut self) {
        // A branch tab saves its main file.
        if self.has_native_path() {
            if let Some(r) = self.run("file.save", json!({})) {
                self.toast_saved(&r);
            }
        } else if let Some(name) = self.host_save_name() {
            // A host-opened document is saved as the file the host gave: the host updates that file.
            let _ = self.save_download(Some(&name));
        } else {
            self.save_as_dialog();
        }
    }

    pub fn open_dialog(&mut self) {
        // Opening needs no file in front: it goes ahead even if that file closed meanwhile.
        self.pick_file(i18n::tr("Open"), &super::open_extensions(), false, |app, file| {
            if app.run_user("file.open", file).is_some() {
                app.ui.home = false;
            }
        });
    }

    pub fn import_dialog(&mut self, place: bool) {
        let exts: &[&str] = if place {
            &["png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "heic", "heif", "avif"]
        } else {
            &["penpot", "svg", "png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "heic", "heif", "avif", "figcraft", "fig", "jam", "sketch", "xd"]
        };
        // Camera raw files place as the image they develop to; videos as a layer with a video fill.
        let mut exts: Vec<&str> =
            exts.iter().chain(figcraft_format::raw::openable_extensions()).chain(&figcraft_format::video::EXTENSIONS).copied().collect();
        if !place {
            if self.session.doc().is_ok_and(figcraft_engine::board::is_board) {
                exts.push("csv");
            }
            #[cfg(not(target_arch = "wasm32"))]
            exts.push("psd");
            self.pick_file(i18n::tr("Import"), &exts, true, |app, file| {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = file["path"].as_str()
                    && super::psd_transfer::offer_file(app, std::path::Path::new(path), None)
                {
                    return;
                }
                app.run_user("file.import", file);
            });
            return;
        }
        // Several images picked wait in the placement queue, to be placed one at a time.
        self.start_pick(
            |services| -> PickFuture {
                let title = i18n::tr("Place image");
                match services.pick_open_contents_many(title, &exts) {
                    Some(read) => Box::pin(async move { read.await.map(Picked::Several) }),
                    None => {
                        let pick = services.pick_open_many(title, &exts);
                        Box::pin(async move { pick.await.map(Picked::Paths) })
                    }
                }
            },
            true,
            |app, picked| {
                // Those that could be read are placed; the user is told about the others.
                let (files, unread) = picked.files();
                if !unread.is_empty() {
                    app.show_error(unread.join("\n"));
                }
                crate::place_queue::start(app, files);
            },
        );
    }

    /// Pick a file to open or import; `done` gets it as `file.open` and `file.import` take it (a
    /// path, or the name and contents where the platform has no paths). `pin`: as
    /// [`FigApp::pick_open`]'s file in front.
    pub(crate) fn pick_file(&mut self, title: &str, exts: &[&str], pin: bool, done: impl FnOnce(&mut FigApp, Value) + 'static) {
        self.start_pick(
            |services| -> PickFuture {
                match services.pick_open_contents(title, exts) {
                    Some(read) => picked_contents(read),
                    None => {
                        let pick = services.pick_open(title, exts);
                        Box::pin(async move { pick.await.map(Picked::Path) })
                    }
                }
            },
            pin,
            move |app, picked| match picked.file_params() {
                Ok(file) => done(app, file),
                Err(why) => app.show_error(why),
            },
        );
    }

    /// Pick a file to open. `done` runs with the file in front now back in front (and not at all
    /// if that file closed meanwhile).
    pub fn pick_open(&mut self, title: &str, exts: &[&str], done: impl FnOnce(&mut FigApp, PathBuf) + 'static) {
        self.start_dialog(|services| services.pick_open(title, exts), true, done);
    }

    /// Pick where to save; `done` runs as [`FigApp::pick_open`]'s does.
    pub fn pick_save(&mut self, title: &str, name: &str, exts: &[&str], done: impl FnOnce(&mut FigApp, PathBuf) + 'static) {
        self.start_dialog(|services| services.pick_save(title, name, exts), true, done);
    }

    /// Hand a command result's base64 `data` (or a text export's `text`) over as a download named
    /// `name`, where the platform saves by downloads rather than save dialogs (the browser, #969).
    /// Says so when nothing arrived.
    pub(crate) fn download(&mut self, name: &str, result: &Value) -> bool {
        use base64::Engine as _;
        let data = result["data"].as_str().and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok());
        let bytes = data.or_else(|| result["text"].as_str().map(|t| t.as_bytes().to_vec()));
        if bytes.is_some_and(|b| self.services.download(name, &b)) {
            return true;
        }
        self.toast(i18n::trf("Couldn't download {name}", &[("name", &name)]));
        false
    }

    /// Pick a folder; `done` runs as [`FigApp::pick_open`]'s does.
    pub fn pick_folder(&mut self, title: &str, done: impl FnOnce(&mut FigApp, PathBuf) + 'static) {
        self.start_dialog(|services| services.pick_folder(title), true, done);
    }

    /// Open a native dialog from the window drawing now, for the file in front (`pin`).
    fn start_dialog(&mut self, start: impl FnOnce(&mut dyn Services) -> DialogFuture, pin: bool, done: impl FnOnce(&mut FigApp, PathBuf) + 'static) {
        self.start_pick(
            |services| -> PickFuture {
                let pick = start(services);
                Box::pin(async move { pick.await.map(Picked::Path) })
            },
            pin,
            move |app, picked| {
                if let Picked::Path(p) = picked {
                    done(app, p);
                }
            },
        );
    }

    /// [`FigApp::start_dialog`] for any kind of pick.
    pub(crate) fn start_pick(
        &mut self,
        start: impl FnOnce(&mut dyn Services) -> PickFuture,
        pin: bool,
        done: impl FnOnce(&mut FigApp, Picked) + 'static,
    ) {
        if self.pending_dialog.is_some() {
            return;
        }
        let doc = if pin { self.session.ds().ok().filter(|d| self.shows(d.uid)).map(|d| d.uid) } else { None };
        let future = start(self.services.as_mut());
        self.pending_dialog = Some(PendingDialog { future, picked: None, done: Box::new(done), doc, window: self.windows.current });
        if let Some(ctx) = &self.ui_context {
            ctx.request_repaint();
        }
    }

    /// Once the dialog has a path, its continuation runs in the window that holds its file, with
    /// that file in front; then the tab in front before comes back (unless the dialog opened a file).
    pub(crate) fn poll_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.pending_dialog else { return };
        if d.picked.is_none() {
            let waker = Waker::from(Arc::new(RepaintWaker(ctx.clone())));
            let Poll::Ready(picked) = d.future.as_mut().poll(&mut TaskContext::from_waker(&waker)) else { return };
            d.picked = picked;
        }
        let (doc, origin, picked) = (d.doc, d.window, d.picked.is_some());
        let index = doc.map(|u| self.session.docs.iter().position(|ds| ds.uid == u));
        // Cancelled, or its file closed meanwhile.
        if !picked || index == Some(None) {
            self.pending_dialog = None;
            return;
        }
        let window = match doc {
            Some(u) => self.windows.of(u),
            None if self.windows.exists(origin) => origin,
            None => 0,
        };
        if window != self.windows.current {
            ctx.request_repaint_of(windows::viewport(window));
            return;
        }
        let Some(PendingDialog { picked: Some(picked), done, .. }) = self.pending_dialog.take() else { return };
        let before = self.session.ds().ok().map(|d| d.uid);
        if let Some(Some(i)) = index {
            self.session.active = i;
        }
        self.dialog_front = before;
        done(self, picked);
        self.dialog_front = None;
        if doc.is_some()
            && self.session.ds().ok().map(|d| d.uid) == doc
            && let Some(i) = before.and_then(|u| self.session.docs.iter().position(|d| d.uid == u))
        {
            self.session.active = i;
        }
    }

    /// Every [`AUTOSAVE_SECS`], each open document with unsaved changes since its last version
    /// gets an autosave checkpoint in its version history.
    pub(super) fn autosave_tick(&mut self, ctx: &egui::Context, now: f64) {
        if now < self.ui.next_autosave {
            // Wake up for it even if nothing else draws a frame by then.
            repaint_in(ctx, self.ui.next_autosave - now);
            return;
        }
        // A vector edit click whose point may not stay (a double-click's first): checkpoint once
        // it is settled, a moment later.
        if self.ui.next_autosave > 0.0 && self.session.click_pending() {
            repaint_in(ctx, 0.1);
            return;
        }
        if self.ui.next_autosave > 0.0 {
            let active = self.session.active;
            for i in 0..self.session.docs.len() {
                self.session.active = i;
                let _ = self.session.execute("version.autosave", &json!({}));
            }
            self.session.active = active;
        }
        self.ui.next_autosave = now + AUTOSAVE_SECS;
        repaint_in(ctx, AUTOSAVE_SECS);
    }

    /// With auto-save on, files that have a path are saved [`AUTO_SAVE_SECS`] after they last
    /// changed (not during a gesture, a live preview or while a version is shown). The file is
    /// encoded on a thread of its own, so a big one doesn't hold up the window, and written here.
    pub(crate) fn auto_save_tick(&mut self, ctx: &egui::Context, now: f64) {
        // A Save (the menu's, or an agent's `file.save`) is writing a file on another thread:
        // writing here too would make one of the two refuse, as if another app had changed the
        // file. Wait until it is committed; the window looks again shortly while it is in flight.
        #[cfg(not(target_arch = "wasm32"))]
        if self.async_control.has_in_flight() {
            return;
        }
        let mut failed = self.auto_save_done();
        // The browser has no files to save to.
        let on = !cfg!(target_arch = "wasm32") && self.session.prefs.auto_save;
        let saving = &self.ui.auto_saving;
        let due = |d: &&figcraft_engine::DocState| {
            d.path.as_deref().is_some_and(|p| d.images_lost_saving_to(p).is_none())
                && d.branch_of.is_none()
                && d.preview.is_none()
                && d.is_dirty()
                && !saving.iter().any(|(uid, _)| *uid == d.uid)
        };
        // The documents themselves, not their revisions: a command that only reads (an agent
        // polling) is no change to wait a pause after.
        let changes = if on {
            self.session.docs.iter().filter(due).map(|d| Arc::as_ptr(d.document_itself()) as usize as u64).reduce(u64::wrapping_add)
        } else {
            None
        };
        let busy = self.session.docs.iter().any(|d| d.interaction.is_some() || d.text_preview.is_some());
        // An edit in progress (one left open, even) holds unsaved changes back: past a while, say
        // so, once, and again when saving goes on.
        let mut notice = None;
        match changes {
            None => (self.ui.auto_save_at, self.ui.auto_save_blocked) = (None, None),
            Some(changes) => {
                let at = match self.ui.auto_save_at {
                    Some((at, c)) if c == changes && failed.is_none() => at,
                    _ => now + if failed.is_some() { AUTO_SAVE_RETRY_SECS } else { AUTO_SAVE_SECS },
                };
                self.ui.auto_save_at = Some((at, changes));
                if busy {
                    let (since, said) = self.ui.auto_save_blocked.get_or_insert((now, false));
                    if !*said && now - *since >= AUTO_SAVE_BLOCKED_SECS {
                        *said = true;
                        notice = Some(i18n::tr("Auto-save is waiting for an edit in progress to finish"));
                    }
                } else if self.ui.auto_save_blocked.is_some_and(|(_, said)| !said) {
                    // Idle between gestures: the next one held back is timed afresh.
                    self.ui.auto_save_blocked = None;
                }
                if now < at {
                    repaint_in(ctx, at - now);
                } else if busy {
                    // Due but busy: look again in a second.
                    repaint_in(ctx, 1.0);
                } else {
                    if self.ui.auto_save_blocked.take().is_some_and(|(_, said)| said) {
                        notice = Some(i18n::tr("Saving automatically again"));
                    }
                    self.ui.auto_save_at = None;
                    let files: Vec<_> =
                        self.session.docs.iter().filter(due).map(|d| (d.uid, figcraft_engine::cmd::file::FileSnapshot::of(d))).collect();
                    for (uid, file) in files {
                        let encode = move || {
                            let bytes = file.encode();
                            (file, bytes)
                        };
                        match std::thread::Builder::new().name("figcraft-save".into()).stack_size(figcraft_render::RENDER_STACK).spawn(encode) {
                            Ok(h) => self.ui.auto_saving.push((uid, h)),
                            Err(e) => {
                                failed.get_or_insert(e.to_string());
                                self.ui.auto_save_at = Some((now + AUTO_SAVE_RETRY_SECS, changes));
                            }
                        }
                    }
                }
            }
        }
        if !self.ui.auto_saving.is_empty() {
            // Look again shortly for the files being encoded.
            repaint_in(ctx, 0.1);
        }
        if let Some(notice) = notice {
            self.toast(notice);
        }
        if let Some(e) = failed {
            self.toast(i18n::trf("Couldn't save automatically: {error}", &[("error", &e)]));
        }
    }

    /// Write the files whose auto-save encoding finished; the first error, if one failed.
    fn auto_save_done(&mut self) -> Option<String> {
        if self.ui.auto_saving.is_empty() {
            return None;
        }
        let mut failed = None;
        // A written file whose font record may be incomplete says so, as a Save does (#1025).
        let mut incomplete = None;
        let done: Vec<_> = self.ui.auto_saving.extract_if(.., |(_, h)| h.is_finished()).collect();
        for (_, h) in done {
            let saved = match h.join() {
                Ok((snapshot, Ok(bytes))) => {
                    let result = snapshot.with_font_warning(json!({}));
                    let saved = snapshot.save(&mut self.session, &bytes).map_err(|e| e.to_string());
                    if saved == Ok(true) && result.get("warnings").is_some() {
                        incomplete = Some(result);
                    }
                    saved.map(|_| ())
                }
                Ok((_, Err(e))) => Err(e.to_string()),
                Err(_) => Err("the file couldn't be encoded".to_string()),
            };
            if let Err(e) = saved {
                failed.get_or_insert(e);
            }
        }
        if let Some(result) = incomplete {
            self.toast_saved(&result);
        }
        failed
    }
}

/// A file the platform picked and read ([`Services::pick_open_contents`]) as a pick.
fn picked_contents(read: crate::ContentsFuture) -> PickFuture {
    Box::pin(async move { read.await.map(|r| r.map_or_else(Picked::Unreadable, |(name, bytes)| Picked::Contents(name, bytes))) })
}

/// A `.figcraft` file name: the document format a Save writes (a `.fig` is an export copy).
fn is_document_file(name: &str) -> bool {
    Path::new(name).extension().and_then(OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("figcraft"))
}
