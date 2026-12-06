//! Native archives and document-scoped persistence acknowledgements.
use crate::{FigApp, file_providers::Action, windows::TabClose};
use base64::Engine as _;
use serde_json::json;

pub(crate) fn save(app: &mut FigApp, save_as: bool) -> Result<(), String> {
    let host = app.file_providers.clone();
    let tab = figcraft_engine::branches::file_tab(&app.session);
    let doc = app.session.docs.get(tab).ok_or("no document")?;
    if host.pending_for(doc.uid) {
        return Err("a provider save is already pending for this document".into());
    }
    let uid = doc.uid;
    let name = host.bound_filename(uid).unwrap_or_else(|| native_filename(&doc.doc.name));
    // The engine produces its complete native archive, including assets, versions and branches.
    // Asking for data does not mark the document saved or assign a path.
    let result = app.session.execute("file.saveAs", &json!({"data":true})).map_err(|e| e.to_string())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(result["data"].as_str().ok_or("native encoder returned no project")?)
        .map_err(|e| e.to_string())?;
    let snapshots: Vec<_> =
        app.session.docs.iter().filter(|d| d.uid == uid || d.branch_of.as_ref().is_some_and(|(main, _)| *main == uid)).cloned().collect();
    let revision = snapshots.iter().find(|d| d.uid == uid).map(|d| d.revision).ok_or("document closed during native capture")?;
    host.begin(snapshots, uid, revision, name, bytes, save_as)?;
    app.toast("Choose where to save the native project");
    Ok(())
}
fn native_filename(value: &str) -> String {
    const EXTENSION: &str = ".figcraft";
    let mut stem = String::new();
    for c in value.chars() {
        let c = if c.is_control() || matches!(c, '/' | '\\') { '_' } else { c };
        if stem.len() + c.len_utf8() + EXTENSION.len() > 255 {
            break;
        }
        stem.push(c);
    }
    if stem.trim().is_empty() {
        stem = "Untitled".into();
    }
    stem.push_str(EXTENSION);
    stem
}
pub(crate) fn tick(app: &mut FigApp) {
    let host = app.file_providers.clone();
    if !host.connected() {
        return;
    }
    for action in host.take_actions() {
        match action {
            Action::Save { request, capture, status, resource } => {
                let alive = app.session.docs.iter().any(|d| d.uid == capture.doc);
                let saved = status == "saved";
                // A result can arrive after the Save answer but before the UI's deferred close pass.
                if matches!(app.ui.close_tab, Some(TabClose::Save(uid) | TabClose::SavingToProvider(uid)) if uid == capture.doc) {
                    app.ui.close_tab = saved.then_some(TabClose::AfterSave(capture.doc));
                }
                if saved {
                    for alias in host.unbind_resource_aliases(capture.doc, &resource) {
                        let affected =
                            app.session.docs.iter_mut().filter(|d| d.uid == alias || d.branch_of.as_ref().is_some_and(|(main, _)| *main == alias));
                        for doc in affected {
                            doc.mark_unsaved();
                        }
                    }
                    for snapshot in &capture.snapshots {
                        if let Some(doc) = app.session.docs.iter_mut().find(|d| d.uid == snapshot.uid) {
                            doc.mark_saved_capture(snapshot);
                            doc.path = None;
                        }
                    }
                    app.toast("Saved with file provider");
                } else {
                    if app.ui.close_after_save_as == Some(capture.doc) {
                        app.ui.close_after_save_as = None;
                    }
                    if status == "failed" {
                        app.toast("File provider save failed; the document is still unsaved");
                    }
                }
                host.finish_save(&request, &capture, &status, &resource, alive);
            }
            Action::FocusOpen { request, resource, name } => {
                if let Some(index) = host.bound_document(&resource).and_then(|uid| app.session.docs.iter().position(|doc| doc.uid == uid)) {
                    app.session.active = index;
                    app.ui.home = false;
                    host.finish_open(&request, &resource, &name, Ok(app.session.docs[index].uid));
                } else {
                    host.fetch_open(&request);
                }
            }
            Action::Open { request, resource, name, bytes } => {
                let result = if let Some(uid) = host.bound_document(&resource).filter(|uid| app.session.docs.iter().any(|d| d.uid == *uid)) {
                    if let Some(index) = app.session.docs.iter().position(|d| d.uid == uid) {
                        app.session.active = index;
                    }
                    Ok(uid)
                } else {
                    app.run_user("file.open", json!({"name":name,"data":base64::engine::general_purpose::STANDARD.encode(&bytes),"nativeOnly":true}))
                        .and_then(|_| app.session.ds().ok().map(|d| d.uid))
                        .ok_or_else(|| "native project could not be opened".to_string())
                };
                if result.is_ok() {
                    app.ui.home = false;
                }
                host.finish_open(&request, &resource, &name, result);
            }
        }
    }
    host.refresh(app.session.docs.iter().map(|d| (d.uid, d.revision, d.doc.name.clone(), d.is_dirty())).collect());
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use figcraft_engine::Session;
    struct NoServices;
    impl crate::Services for NoServices {}
    fn app() -> FigApp {
        let mut session = Session::empty();
        session.execute("file.new", &json!({})).unwrap();
        let app = FigApp::new(session, Box::new(NoServices));
        app.file_providers.set_session("0123456789abcdef0123456789abcdef".into()).unwrap();
        app.file_providers.connect("test".into(), "Test storage".into(), "account".into()).unwrap();
        app
    }
    fn request(app: &mut FigApp) -> String {
        save(app, false).unwrap();
        let events = app.file_providers.take_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].metadata["type"], "saveDialog");
        events[0].metadata["requestId"].as_str().unwrap().to_string()
    }
    #[test]
    fn durable_overwrite_invalidates_main_and_branch_checkpoints_before_reopening() {
        for queued_together in [false, true] {
            for later_edit in [false, true] {
                let mut app = app();
                let first = app.session.ds().unwrap().uid;
                app.session.execute("branch.create", &json!({"name":"First branch"})).unwrap();
                let branch = app.session.ds().unwrap().uid;
                let first_request = request(&mut app);
                app.file_providers.resolve_dialog(&first_request, "provider", "shared.figcraft").unwrap();
                app.file_providers.take_events();
                app.session.execute("file.new", &json!({})).unwrap();
                let second = app.session.ds().unwrap().uid;
                std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Second".into();
                let second_request = request(&mut app);
                app.file_providers.resolve_dialog(&second_request, "provider", "shared.figcraft").unwrap();
                assert!(app.file_providers.take_events().is_empty(), "the second write waits for the first durable acknowledgement");
                assert!(
                    app.file_providers.result(second_request.clone(), "saved".into(), "shared".into()).is_err(),
                    "no acknowledgement is accepted before transfer"
                );
                if later_edit {
                    std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Second after capture".into();
                }
                let before: Vec<_> = app.session.docs.iter().map(|doc| (doc.uid, doc.revision, doc.doc.clone())).collect();
                app.file_providers.result(first_request, "saved".into(), "shared".into()).unwrap();
                if !queued_together {
                    assert!(app.file_providers.take_events().is_empty(), "an unapplied acknowledgement still owns the write slot");
                }
                tick(&mut app);
                let events = app.file_providers.take_events();
                let bytes = events.into_iter().find(|e| e.metadata["type"] == "save").unwrap().bytes.unwrap();
                app.file_providers.result(second_request, "saved".into(), "shared".into()).unwrap();
                tick(&mut app);
                assert_eq!(app.session.ds().unwrap().uid, second);
                for uid in [first, branch] {
                    assert!(app.session.docs.iter().find(|doc| doc.uid == uid).unwrap().is_dirty());
                    assert!(app.file_providers.bound_filename(uid).is_none());
                }
                assert_eq!(app.session.ds().unwrap().is_dirty(), later_edit);
                assert_eq!(app.file_providers.bound_document("shared"), Some(second));
                for (uid, revision, content) in before {
                    let doc = app.session.docs.iter().find(|doc| doc.uid == uid).unwrap();
                    assert_eq!(doc.revision, revision);
                    assert!(std::sync::Arc::ptr_eq(&doc.doc, &content));
                }
                app.session.active = 0;
                let read = app.file_providers.request_open("shared").unwrap();
                assert!(
                    app.file_providers.open(read, "shared.figcraft".into(), bytes).is_err(),
                    "an already-bound resource focuses its live tab without admitting fetched bytes"
                );
                tick(&mut app);
                assert_eq!(app.session.docs.len(), 3);
                assert_eq!(app.session.ds().unwrap().uid, second);
                assert_eq!(app.session.ds().unwrap().is_dirty(), later_edit);
            }
        }
    }

    struct Downloads(std::rc::Rc<std::cell::Cell<usize>>);
    impl crate::Services for Downloads {
        fn downloads(&self) -> bool {
            true
        }
        fn download(&mut self, _: &str, _: &[u8]) -> bool {
            self.0.set(self.0.get() + 1);
            true
        }
    }

    #[test]
    fn paused_bound_saves_including_branches_do_not_fall_back_to_downloads() {
        for on_branch in [false, true] {
            let mut app = app();
            let request = request(&mut app);
            app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
            app.file_providers.take_events();
            app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
            tick(&mut app);
            app.file_providers.take_events();
            let main = app.session.ds().unwrap().uid;
            if on_branch {
                app.session.execute("branch.create", &json!({"name":"Working branch"})).unwrap();
            }
            std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Unsaved provider edit".into();
            let downloads = std::rc::Rc::new(std::cell::Cell::new(0));
            app.services = Box::new(Downloads(downloads.clone()));
            app.file_providers.set_enabled(false).unwrap();
            app.save();
            app.save_as_dialog();
            assert_eq!(downloads.get(), 0);
            assert!(app.session.ds().unwrap().is_dirty());
            assert!(app.session.ds().unwrap().path.is_none());
            assert_eq!(app.file_providers.bound_document("file-1"), Some(main));
            assert!(app.file_providers.take_events().is_empty());
            assert!(!app.ui.quit);
            app.file_providers.set_enabled(true).unwrap();
            assert_eq!(app.file_providers.bound_document("file-1"), Some(main));
            assert!(app.session.ds().unwrap().is_dirty());
        }
    }

    #[test]
    fn pausing_an_unbound_pending_save_does_not_enable_a_fallback_save() {
        for status in ["failed", "cancel", "saved"] {
            let mut app = app();
            std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Captured".into();
            let request = request(&mut app);
            app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
            app.file_providers.take_events();
            let downloads = std::rc::Rc::new(std::cell::Cell::new(0));
            app.services = Box::new(Downloads(downloads.clone()));
            app.file_providers.set_enabled(false).unwrap();
            app.save();
            app.save_as_dialog();
            assert_eq!(downloads.get(), 0);
            assert!(app.session.ds().unwrap().is_dirty());
            assert!(app.file_providers.take_events().is_empty());
            app.file_providers.result(request, status.into(), if status == "saved" { "file-1".into() } else { String::new() }).unwrap();
            tick(&mut app);
            assert_eq!(app.session.ds().unwrap().is_dirty(), status != "saved");
        }
    }

    #[test]
    fn native_fallback_filename_is_safe_and_bounded() {
        let name = native_filename("folder/notes\\draft\n");
        assert_eq!(name, "folder_notes_draft_.figcraft");
        let unicode = native_filename(&"é".repeat(300));
        assert!(unicode.len() <= 255);
        assert!(unicode.ends_with(".figcraft"));
        assert_eq!(native_filename("   "), "Untitled.figcraft");
        let mut app = app();
        std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "folder/notes\\draft\n".into();
        save(&mut app, false).unwrap();
        let event = app.file_providers.take_events().remove(0);
        assert_eq!(event.metadata["type"], "saveDialog");
        assert_eq!(event.metadata["filename"], name);
    }

    #[test]
    fn bound_filename_is_preserved_when_the_document_name_changes() {
        let mut app = app();
        let first = request(&mut app);
        app.file_providers.resolve_dialog(&first, "provider", "Chosen.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(first, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        app.file_providers.take_events();
        std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "invalid/name".into();
        save(&mut app, false).unwrap();
        let event = app.file_providers.take_events().remove(0);
        assert_eq!(event.metadata["type"], "saveDialog");
        assert_eq!(event.metadata["filename"], "Chosen.figcraft");
    }

    fn captured_file_with_a_later_unsynced_branch_edit() -> (FigApp, u64, u64) {
        let mut app = app();
        app.session.execute("branch.create", &json!({"name":"Working branch"})).unwrap();
        let branch = app.session.ds().unwrap().uid;
        let main = app.session.ds().unwrap().branch_of.as_ref().unwrap().0;
        let request = request(&mut app);
        app.file_providers.resolve_dialog(&request, "provider", "Saved.figcraft").unwrap();
        app.file_providers.take_events();
        let doc = app.session.docs.iter_mut().find(|doc| doc.uid == branch).unwrap();
        std::sync::Arc::make_mut(&mut doc.doc).name = "Later branch edit".into();
        app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        // Mirror the browser's terminal publication before asking to close.
        let events = app.file_providers.take_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].metadata["type"], "saved");
        assert!(!app.file_providers.busy());
        assert!(!app.session.docs.iter().find(|doc| doc.uid == main).unwrap().is_dirty());
        assert!(app.session.docs.iter().find(|doc| doc.uid == branch).unwrap().is_dirty());
        (app, main, branch)
    }

    #[test]
    fn both_close_entrypoints_keep_post_capture_branch_edits_open() {
        for system_close in [false, true] {
            let (mut app, main, branch) = captured_file_with_a_later_unsynced_branch_edit();
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            if system_close {
                input.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { events: vec![egui::ViewportEvent::Close], ..Default::default() });
            }
            let mut output = ctx.run_ui(input, |ui| {
                if system_close {
                    crate::windows::on_close_request(&mut app, ui.ctx());
                } else {
                    crate::windows::request_close(&mut app, ui.ctx());
                }
            });
            output.textures_delta.clear();
            assert!(app.ui.confirm_close);
            assert!(app.session.docs.iter().find(|doc| doc.uid == main).unwrap().is_dirty());
            assert!(app.session.docs.iter().find(|doc| doc.uid == branch).unwrap().is_dirty());
        }
    }

    fn confirm_tab_close(app: &mut FigApp) {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| crate::windows::confirm_close_tab(app, ui.ctx()));
        output.textures_delta.clear();
    }

    fn answer_tab_close_with_save(app: &mut FigApp, index: usize) {
        crate::windows::ask_close_tab(app, index);
        crate::windows::answer_close_tab(app, &egui::Context::default(), crate::windows::CloseAnswer::Save);
    }

    fn start_tab_close_save(app: &mut FigApp, index: usize) -> String {
        answer_tab_close_with_save(app, index);
        confirm_tab_close(app);
        let events = app.file_providers.take_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].metadata["type"], "saveDialog");
        assert_eq!(events[0].metadata["intent"], "save");
        assert_eq!(events[0].metadata["documentId"], app.session.docs[index].uid.to_string());
        events[0].metadata["requestId"].as_str().unwrap().into()
    }

    #[test]
    fn closing_a_bound_tab_saves_to_its_resource_and_waits_for_acknowledgement() {
        let mut app = app();
        let first = request(&mut app);
        app.file_providers.resolve_dialog(&first, "provider", "saved.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(first, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        app.file_providers.take_events();
        let uid = app.session.ds().unwrap().uid;
        std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Tab to close".into();
        app.session.execute("file.new", &json!({})).unwrap();
        let other = app.session.ds().unwrap().uid;

        let request = start_tab_close_save(&mut app, 0);
        confirm_tab_close(&mut app);
        assert_eq!(app.ui.close_tab, Some(crate::windows::TabClose::SavingToProvider(uid)));
        app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
        let event = app.file_providers.take_events().remove(0);
        assert_eq!(event.metadata["type"], "save");
        assert_eq!(event.metadata["resourceId"], "file-1");
        app.session.active = 1;
        confirm_tab_close(&mut app);
        assert_eq!(app.session.docs.len(), 2);

        app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        confirm_tab_close(&mut app);
        assert_eq!(app.ui.close_tab, Some(crate::windows::TabClose::AfterSave(uid)));
        assert_eq!(app.session.docs.len(), 2);
        let event = app.file_providers.take_events().remove(0);
        assert_eq!(event.metadata["type"], "saved");
        confirm_tab_close(&mut app);
        assert!(app.ui.close_tab.is_none());
        assert_eq!(app.session.docs.len(), 1);
        assert_eq!(app.session.ds().unwrap().uid, other);
    }

    #[test]
    fn tab_close_save_reuses_the_existing_provider_save_for_the_target() {
        for settled_before_ui in [false, true] {
            let mut app = app();
            let uid = app.session.ds().unwrap().uid;
            std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Tab to close".into();
            let target_request = request(&mut app);
            app.session.execute("file.new", &json!({})).unwrap();
            let other = app.session.ds().unwrap().uid;
            let other_request = request(&mut app);

            if settled_before_ui {
                app.file_providers.resolve_dialog(&target_request, "provider", "target.figcraft").unwrap();
                app.file_providers.take_events();
            }
            app.file_providers.set_enabled(false).unwrap();
            answer_tab_close_with_save(&mut app, 0);
            if !settled_before_ui {
                confirm_tab_close(&mut app);
                assert_eq!(app.ui.close_tab, Some(TabClose::SavingToProvider(uid)));
                assert_eq!(app.session.ds().unwrap().uid, other);
                assert!(app.file_providers.take_events().is_empty(), "must not start another save");
                app.file_providers.resolve_dialog(&target_request, "provider", "target.figcraft").unwrap();
                app.file_providers.take_events();
            }

            app.file_providers.resolve_dialog(&other_request, "cancel", "").unwrap();
            tick(&mut app);
            let waiting = if settled_before_ui { TabClose::Save(uid) } else { TabClose::SavingToProvider(uid) };
            assert_eq!(app.ui.close_tab, Some(waiting), "another tab's result cannot settle this close");
            app.file_providers.take_events();

            app.file_providers.result(target_request.clone(), "saved".into(), "target-file".into()).unwrap();
            tick(&mut app);
            confirm_tab_close(&mut app);
            assert_eq!(app.ui.close_tab, Some(TabClose::AfterSave(uid)));
            assert_eq!(app.session.docs.len(), 2, "wait for the original terminal event");
            let events = app.file_providers.take_events();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].metadata["type"], "saved");
            assert_eq!(events[0].metadata["requestId"], target_request);
            confirm_tab_close(&mut app);
            assert!(app.ui.close_tab.is_none());
            assert_eq!(app.session.docs.len(), 1);
            assert_eq!(app.session.ds().unwrap().uid, other);
        }
    }

    #[test]
    fn provider_tab_close_stops_after_nondurable_results_or_later_edits() {
        for status in ["cancel-choice", "cancel", "failed", "download", "saved"] {
            let mut app = app();
            let clean = app.session.ds().unwrap().doc.clone();
            std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Captured".into();
            let request = request(&mut app);
            answer_tab_close_with_save(&mut app, 0);
            // The chooser can cancel before the deferred UI pass gets to attach to its save.
            if status != "cancel-choice" {
                confirm_tab_close(&mut app);
                assert_eq!(app.ui.close_tab, Some(TabClose::SavingToProvider(app.session.ds().unwrap().uid)));
                assert!(app.file_providers.take_events().is_empty());
            }
            if status == "saved" {
                std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Later edit".into();
            } else {
                // Even if the user returns to the clean checkpoint while waiting, a cancelled
                // or nondurable result must abandon this close.
                app.session.ds_mut().unwrap().doc = clean;
            }
            if status == "cancel-choice" {
                app.file_providers.resolve_dialog(&request, "cancel", "").unwrap();
            } else {
                let destination = if status == "download" { "device" } else { "provider" };
                app.file_providers.resolve_dialog(&request, destination, "saved.figcraft").unwrap();
                app.file_providers.take_events();
                let resource = if status == "saved" { "file-1" } else { "" };
                app.file_providers.result(request, status.into(), resource.into()).unwrap();
            }
            tick(&mut app);
            app.file_providers.take_events();
            confirm_tab_close(&mut app);
            assert!(app.ui.close_tab.is_none(), "{status}");
            assert_eq!(app.session.docs.len(), 1, "{status}");
            assert_eq!(app.session.ds().unwrap().is_dirty(), status == "saved", "{status}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn paused_provider_save_keeps_the_window_open_and_device_file_intact() {
        let mut app = app();
        let path = std::env::temp_dir().join(format!("figcraft-provider-window-close-{}.figcraft", std::process::id()));
        app.session.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        let original = std::fs::read(&path).unwrap();
        let doc = app.session.ds_mut().unwrap();
        let uid = doc.uid;
        std::sync::Arc::make_mut(&mut doc.doc).name = "Unsaved provider edit".into();

        let ctx = egui::Context::default();
        crate::windows::request_close(&mut app, &ctx);
        assert!(app.ui.confirm_close);
        let request = request(&mut app);
        app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.set_enabled(false).unwrap();
        crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);

        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::windows::confirm_close(&mut app, ui.ctx());
            crate::windows::begin(&mut app, ui.ctx());
        });
        output.textures_delta.clear();
        let on_disk = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();

        assert_eq!(on_disk, original);
        assert!(!app.ui.quit);
        assert!(app.session.ds().unwrap().is_dirty());
        assert!(app.file_providers.has_unapplied_save(uid));
        assert!(app.file_providers.take_events().is_empty(), "must not start another save");
    }

    #[test]
    fn close_save_continuation_refuses_post_capture_branch_edits() {
        let (mut app, main, branch) = captured_file_with_a_later_unsynced_branch_edit();
        app.ui.close_after_save_as = Some(main);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| crate::windows::confirm_close(&mut app, ui.ctx()));
        output.textures_delta.clear();
        assert!(app.ui.close_after_save_as.is_none());
        assert!(!app.ui.quit);
        assert!(app.session.docs.iter().find(|doc| doc.uid == main).unwrap().is_dirty());
        assert!(app.session.docs.iter().find(|doc| doc.uid == branch).unwrap().is_dirty());
    }

    #[test]
    fn provider_ack_cannot_clear_edits_made_after_capture() {
        let mut app = app();
        std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Before capture".into();
        let request = request(&mut app);
        app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
        let events = app.file_providers.take_events();
        assert!(!events[0].bytes.as_ref().unwrap().is_empty());
        std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "After capture".into();
        app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        assert!(app.session.ds().unwrap().is_dirty());
    }
    #[test]
    fn successful_ack_clears_captured_metadata_after_switching_tabs() {
        let mut app = app();
        app.session.execute("file.saveVersion", &json!({"name":"Captured version"})).unwrap();
        assert!(app.session.ds().unwrap().is_dirty());
        let uid = app.session.ds().unwrap().uid;
        let request = request(&mut app);
        app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
        let captured_revision = app.session.ds().unwrap().revision;
        let captured_document = app.session.ds().unwrap().doc.clone();
        app.session.execute("file.new", &json!({})).unwrap();
        assert_ne!(app.session.ds().unwrap().uid, uid);
        let original = app.session.docs.iter().find(|d| d.uid == uid).unwrap();
        assert!(original.revision > captured_revision);
        assert!(std::sync::Arc::ptr_eq(&original.doc, &captured_document));
        app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        assert!(!app.session.docs.iter().find(|d| d.uid == uid).unwrap().is_dirty());
        assert_eq!(app.file_providers.bound_document("file-1"), Some(uid));
    }
    #[test]
    fn provider_ack_keeps_later_versions_and_branches_unsaved() {
        for command in ["file.saveVersion", "branch.create"] {
            let mut app = app();
            std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Before capture".into();
            let uid = app.session.ds().unwrap().uid;
            let request = request(&mut app);
            app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
            app.session.execute(command, &json!({"name":"Later metadata"})).unwrap();
            app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
            tick(&mut app);
            let original = app.session.docs.iter().find(|d| d.uid == uid).unwrap();
            assert!(original.is_dirty(), "{command} metadata was not part of the durable capture");
            assert!(!original.versions.is_empty() || !original.branches.is_empty());
        }
    }

    #[test]
    fn provider_ack_keeps_later_branch_tab_edits_unsaved() {
        let mut app = app();
        app.session.execute("branch.create", &json!({"name":"Working branch"})).unwrap();
        let branch = app.session.ds().unwrap().uid;
        let request = request(&mut app);
        app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
        app.session.execute("shape.rectangle", &json!({"x":1,"y":2,"width":10,"height":10})).unwrap();
        app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        assert!(app.session.docs.iter().find(|d| d.uid == branch).unwrap().is_dirty());
    }

    #[test]
    fn exact_provider_capture_acknowledges_its_version_history() {
        let mut app = app();
        app.session.execute("file.saveVersion", &json!({"name":"Captured version"})).unwrap();
        assert!(app.session.ds().unwrap().is_dirty());
        let request = request(&mut app);
        app.file_providers.resolve_dialog(&request, "provider", "saved.figcraft").unwrap();
        app.file_providers.result(request, "saved".into(), "file-1".into()).unwrap();
        tick(&mut app);
        assert!(!app.session.ds().unwrap().is_dirty());
        assert_eq!(app.session.ds().unwrap().versions.len(), 1);
    }

    #[test]
    fn download_result_does_not_claim_durable_provider_storage() {
        let mut app = app();
        std::sync::Arc::make_mut(&mut app.session.ds_mut().unwrap().doc).name = "Before capture".into();
        let request = request(&mut app);
        app.file_providers.resolve_dialog(&request, "device", "local.figcraft").unwrap();
        app.file_providers.result(request, "download".into(), String::new()).unwrap();
        tick(&mut app);
        assert!(app.session.ds().unwrap().is_dirty());
        assert!(app.file_providers.snapshot()["resources"].as_array().unwrap().is_empty());
    }

    fn recovery_project(app: &mut FigApp) -> (String, Vec<u8>) {
        use base64::Engine as _;
        // Original synthetic PNG generated in Rust, MIT OR Apache-2.0; no external asset.
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([196, 40, 20, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let hash = figcraft_format::image_hash(&png);
        app.session
            .execute("file.placeImage", &json!({"name":"Synthetic.png","data":base64::engine::general_purpose::STANDARD.encode(&png)}))
            .unwrap();
        app.session.execute("file.saveVersion", &json!({"name":"Captured version"})).unwrap();
        let main_tab = app.session.active;
        app.session.execute("branch.create", &json!({"name":"Captured branch"})).unwrap();
        app.session.active = main_tab;
        assert!(app.session.ds().unwrap().doc.images.contains_key(&hash));
        (hash, png)
    }
    fn verify_recovery_archive(bytes: &[u8], hash: &str, png: &[u8]) {
        let archive = figcraft_format::load_bytes_with_versions(bytes).unwrap();
        assert!(archive.issues.is_empty());
        assert_eq!(archive.doc.images[hash].bytes().unwrap().as_slice(), png);
        let version = archive.versions.iter().find(|version| version.name == "Captured version").unwrap();
        assert_eq!(version.document().unwrap().images[hash].bytes().unwrap().as_slice(), png);
        let branch = archive.branches.iter().find(|branch| branch.name == "Captured branch").unwrap();
        assert_eq!(branch.base.images[hash].bytes().unwrap().as_slice(), png);
        assert_eq!(branch.head.images[hash].bytes().unwrap().as_slice(), png);
    }
    #[test]
    fn failed_delivery_preserves_fig_resources_history_branch_aliases_and_later_edits_then_retries() {
        let mut app = app();
        let (hash, png) = recovery_project(&mut app);
        let host = app.file_providers.clone();
        let original = app.session.ds().unwrap().uid;
        let initial = request(&mut app);
        host.resolve_dialog(&initial, "provider", "Original.figcraft").unwrap();
        host.publish_events_with(|_, _| Ok::<_, ()>(()), |_| {});
        host.result(initial, "saved".into(), "original-resource".into()).unwrap();
        tick(&mut app);
        host.take_events();
        assert!(!app.session.ds().unwrap().is_dirty());
        app.session.execute("shape.rectangle", &json!({"x":1,"y":1,"width":2,"height":2})).unwrap();
        let failed = request(&mut app);
        let captured_revision = app.session.ds().unwrap().revision;
        host.resolve_dialog(&failed, "provider", "Retry.figcraft").unwrap();
        app.session.execute("shape.rectangle", &json!({"x":4,"y":4,"width":2,"height":2})).unwrap();
        app.session.execute("file.saveVersion", &json!({"name":"Later version"})).unwrap();
        app.ui.comments.draft = Some((3.0, 4.0, "Comment typed after capture".into()));
        let draft = app.ui.comments.draft.clone();
        let before = app.session.docs.clone();
        let mut captured = Vec::new();
        assert!(host.publish_events_with(
            |metadata, bytes| {
                if metadata["type"] == "save" {
                    captured = bytes.unwrap();
                    Err("synthetic copy failure")
                } else {
                    Ok(())
                }
            },
            |_| {}
        ));
        verify_recovery_archive(&captured, &hash, &png);
        assert!(!figcraft_format::load_bytes_with_versions(&captured).unwrap().versions.iter().any(|version| version.name == "Later version"));
        for snapshot in &before {
            assert!(host.pending_for(snapshot.uid));
        }
        assert!(host.result(failed.clone(), "saved".into(), "wrong-resource".into()).is_err());
        tick(&mut app); // Actual app Action::Save failure consumption, including all branch aliases.
        assert_eq!(app.ui.comments.draft, draft);
        for old in &before {
            let current = app.session.docs.iter().find(|doc| doc.uid == old.uid).unwrap();
            assert_eq!(
                (current.revision, current.is_dirty(), current.versions.len(), current.branches.len(), &current.path),
                (old.revision, old.is_dirty(), old.versions.len(), old.branches.len(), &old.path)
            );
            assert!(std::sync::Arc::ptr_eq(&current.doc, &old.doc));
        }
        assert!(app.session.docs.iter().find(|doc| doc.uid == original).unwrap().is_dirty());
        assert_eq!(host.bound_document("original-resource"), Some(original));
        assert_eq!(host.bound_filename(original).as_deref(), Some("Original.figcraft"));
        let terminals = host.take_events();
        assert_eq!(terminals.len(), 1);
        assert_eq!(terminals[0].metadata["type"], "saveFailed");
        assert_eq!(terminals[0].metadata["requestId"], failed);
        assert_eq!(terminals[0].metadata["revision"], captured_revision.to_string());
        app.ui.comments.draft = None; // Explicit fixture cancellation; the draft was not persisted by Save.
        let retry = request(&mut app);
        host.resolve_dialog(&retry, "provider", "Retry.figcraft").unwrap();
        let mut delivered = Vec::new();
        host.publish_events_with(
            |metadata, bytes| {
                if metadata["type"] == "save" {
                    delivered = bytes.unwrap();
                }
                Ok::<_, ()>(())
            },
            |_| {},
        );
        verify_recovery_archive(&delivered, &hash, &png);
        assert!(figcraft_format::load_bytes_with_versions(&delivered).unwrap().versions.iter().any(|version| version.name == "Later version"));
        assert!(app.session.ds().unwrap().is_dirty());
        host.result(retry, "saved".into(), "original-resource".into()).unwrap();
        tick(&mut app);
        assert!(!app.session.ds().unwrap().is_dirty());
        assert_eq!(host.bound_document("original-resource"), Some(original));
    }
    #[test]
    fn failed_open_backpressure_rejects_late_fig_archive_before_actual_consumer_and_retries() {
        let mut app = app();
        let (hash, png) = recovery_project(&mut app);
        let encoded = app.session.execute("file.saveAs", &json!({"data":true})).unwrap();
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, encoded["data"].as_str().unwrap()).unwrap();
        let before = app.session.docs.clone();
        let active = app.session.active;
        let host = app.file_providers.clone();
        let connection = host.snapshot()["connectionId"].as_str().unwrap().to_string();
        host.set_resources(
            &connection,
            vec![crate::file_providers::Resource { id: "incoming".into(), name: "Incoming.figcraft".into(), updated_at: String::new() }],
        )
        .unwrap();
        let failed = host.request_open("incoming").unwrap();
        let later = host.request_open("incoming").unwrap();
        host.cancel_open(later.clone(), String::new()).unwrap();
        let mut rejected = false;
        host.publish_events_with(
            |metadata, _| {
                if metadata["type"] == "openRequested" && metadata["requestId"] == failed {
                    for _ in 0..32 {
                        let request = host.request_open("incoming").unwrap();
                        host.cancel_open(request, String::new()).unwrap();
                    }
                    return Err("read dispatch failed with full transport");
                }
                if metadata["type"] == "openRequested" && metadata["requestId"] == later {
                    assert!(host.open(failed.clone(), "Incoming.figcraft".into(), bytes.clone()).is_err());
                    assert!(host.cancel_open(failed.clone(), String::new()).is_err());
                    rejected = true;
                }
                Ok(())
            },
            |_| {},
        );
        assert!(rejected);
        tick(&mut app);
        assert_eq!((app.session.active, app.session.docs.len()), (active, before.len()));
        for (current, old) in app.session.docs.iter().zip(&before) {
            assert_eq!((current.uid, current.revision, current.is_dirty()), (old.uid, old.revision, old.is_dirty()));
            assert!(std::sync::Arc::ptr_eq(&current.doc, &old.doc));
        }
        let events = host.take_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].metadata["type"], "openFailed");
        assert_eq!(events[0].metadata["requestId"], failed);
        let retry = host.request_open("incoming").unwrap();
        host.open(retry.clone(), "Incoming.figcraft".into(), bytes).unwrap();
        tick(&mut app);
        let admitted = app.session.ds().unwrap();
        assert_ne!(admitted.uid, before[active].uid);
        assert_eq!(admitted.doc.images[&hash].bytes().unwrap().as_slice(), png.as_slice());
        assert!(admitted.versions.iter().any(|version| version.name == "Captured version"));
        assert!(admitted.branches.iter().any(|branch| branch.name == "Captured branch"));
        assert_eq!(host.bound_document("incoming"), Some(admitted.uid));
        assert!(host.take_events().iter().any(|event| event.metadata["type"] == "opened" && event.metadata["requestId"] == retry));
    }
    #[test]
    fn review_abandoning_an_unanswered_save_preserves_edits_and_refuses_late_ack() {
        for transferred in [false, true] {
            let mut app = app();
            app.session.execute("shape.rectangle", &json!({"width":20,"height":20})).unwrap();
            let uid = app.session.ds().unwrap().uid;
            let pending = request(&mut app);
            if transferred {
                app.file_providers.resolve_dialog(&pending, "provider", "saved.figcraft").unwrap();
                app.file_providers.take_events();
            }
            app.file_providers.cancel_save(&pending).unwrap();
            assert!(app.file_providers.result(pending.clone(), "saved".into(), "late".into()).is_err());
            tick(&mut app);
            app.file_providers.take_events();
            assert!(app.session.ds().unwrap().is_dirty());
            assert!(!app.file_providers.pending_for(uid));
            assert!(app.file_providers.bound_document("late").is_none());
            assert!(app.file_providers.pending_save(uid).is_none());
            let retry = request(&mut app);
            assert_ne!(retry, pending);
        }
    }

    #[test]
    fn review_save_as_keeps_original_identity_after_another_document_overwrites_it() {
        let mut app = app();
        let old = request(&mut app);
        app.file_providers.resolve_dialog(&old, "provider", "old.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(old, "saved".into(), "original".into()).unwrap();
        tick(&mut app);
        app.file_providers.take_events();
        let first = app.session.ds().unwrap().uid;
        save(&mut app, true).unwrap();
        let dialog = app.file_providers.take_events().remove(0);
        assert_eq!(dialog.metadata["originalResourceId"], "original");
        let save_as = dialog.metadata["requestId"].as_str().unwrap().to_string();
        app.session.execute("file.new", &json!({})).unwrap();
        let overwrite = request(&mut app);
        app.file_providers.resolve_dialog(&overwrite, "provider", "old.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(overwrite, "saved".into(), "original".into()).unwrap();
        tick(&mut app);
        app.file_providers.take_events();
        assert!(app.file_providers.bound_filename(first).is_none());
        app.file_providers.resolve_dialog(&save_as, "provider", "copy.figcraft").unwrap();
        let transfer = app.file_providers.take_events().remove(0);
        assert_eq!(transfer.metadata["originalResourceId"], "original", "the provider must exclude this before writing");
        assert!(app.file_providers.result(save_as, "saved".into(), "original".into()).is_err());
    }

    #[test]
    fn review_provider_open_refuses_interchange_bytes_disguised_as_a_native_project() {
        let mut app = app();
        let host = app.file_providers.clone();
        let connection = host.snapshot()["connectionId"].as_str().unwrap().to_string();
        host.set_resources(
            &connection,
            vec![crate::file_providers::Resource { id: "foreign".into(), name: "foreign.figcraft".into(), updated_at: String::new() }],
        )
        .unwrap();
        let bytes=serde_json::to_vec(&json!({"name":"Interchange","document":{"id":"0:0","type":"DOCUMENT","children":[{"id":"0:1","type":"CANVAS","children":[]}]},"components":{},"styles":{}})).unwrap();
        let original = app.session.docs.len();
        let request = host.request_open("foreign").unwrap();
        host.take_events();
        host.open(request.clone(), "foreign.figcraft".into(), bytes.clone()).unwrap();
        tick(&mut app);
        let events = host.take_events();
        assert!(events.iter().any(|e| e.metadata["type"] == "openFailed" && e.metadata["requestId"] == request));
        assert_eq!(app.session.docs.len(), original);
        assert!(host.bound_document("foreign").is_none());
        assert!(
            app.session.execute("file.open", &json!({"name":"normal.json","data":base64::engine::general_purpose::STANDARD.encode(bytes)})).is_ok(),
            "ordinary interchange imports still work"
        );
    }
    #[test]
    fn review_provider_recents_focus_live_tabs_without_a_fetch_and_retry_stale_bindings() {
        let mut app = app();
        let uid = app.session.ds().unwrap().uid;
        let saved = request(&mut app);
        app.file_providers.resolve_dialog(&saved, "provider", "saved.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(saved, "saved".into(), "remote".into()).unwrap();
        tick(&mut app);
        app.file_providers.take_events();
        app.session.execute("file.new", &json!({})).unwrap();
        let focused = app.file_providers.request_open("remote").unwrap();
        assert!(app.file_providers.take_events().is_empty(), "focus must not require a remote response");
        tick(&mut app);
        assert_eq!(app.session.ds().unwrap().uid, uid);
        assert!(app.file_providers.take_events().iter().any(|e| e.metadata["type"] == "opened" && e.metadata["requestId"] == focused));
        let stale = app.file_providers.request_open("remote").unwrap();
        app.session.docs.retain(|doc| doc.uid != uid);
        app.session.active = 0;
        tick(&mut app);
        assert!(
            app.file_providers.take_events().iter().any(|e| e.metadata["type"] == "openRequested" && e.metadata["requestId"] == stale),
            "a stale binding falls back to the ordinary fetch path"
        );
    }

    #[test]
    fn review_another_documents_failed_save_keeps_the_window_close_continuation() {
        let mut app = app();
        let waiting = app.session.ds().unwrap().uid;
        let first = request(&mut app);
        app.ui.close_after_save_as = Some(waiting);
        app.session.execute("file.new", &json!({})).unwrap();
        let other = request(&mut app);
        app.file_providers.resolve_dialog(&other, "provider", "other.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(other, "failed".into(), String::new()).unwrap();
        tick(&mut app);
        app.file_providers.take_events();
        assert_eq!(app.ui.close_after_save_as, Some(waiting));
        app.file_providers.cancel_save(&first).unwrap();
        tick(&mut app);
        assert!(app.ui.close_after_save_as.is_none(), "failure of the document being closed still stops its continuation");
    }

    #[test]
    fn review_a_clean_tab_close_waits_for_its_provider_terminal_event() {
        let mut app = app();
        let uid = app.session.ds().unwrap().uid;
        let saved = request(&mut app);
        app.file_providers.resolve_dialog(&saved, "provider", "saved.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(saved, "saved".into(), "remote".into()).unwrap();
        tick(&mut app);
        assert!(!app.session.ds().unwrap().is_dirty());
        app.ui.close_tab = Some(TabClose::Ask(uid));
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| crate::windows::confirm_close_tab(&mut app, ui.ctx())).textures_delta.clear();
        assert!(matches!(app.ui.close_tab,Some(TabClose::Ask(id)) if id==uid), "the close request must survive until the terminal drains");
        app.file_providers.take_events();
        ctx.run_ui(egui::RawInput::default(), |ui| crate::windows::confirm_close_tab(&mut app, ui.ctx())).textures_delta.clear();
        assert!(app.session.docs.iter().all(|doc| doc.uid != uid));
    }

    #[test]
    fn review_window_close_waits_for_an_unrelated_provider_open() {
        let mut app = app();
        let uid = app.session.ds().unwrap().uid;
        let saved = request(&mut app);
        app.file_providers.resolve_dialog(&saved, "provider", "saved.figcraft").unwrap();
        app.file_providers.take_events();
        app.file_providers.result(saved, "saved".into(), "remote".into()).unwrap();
        tick(&mut app);
        app.file_providers.take_events();
        let connection = app.file_providers.snapshot()["connectionId"].as_str().unwrap().to_string();
        app.file_providers
            .set_resources(
                &connection,
                vec![crate::file_providers::Resource { id: "incoming".into(), name: "incoming.figcraft".into(), updated_at: String::new() }],
            )
            .unwrap();
        let request = app.file_providers.request_open("incoming").unwrap();
        app.file_providers.take_events();
        app.ui.close_after_save_as = Some(uid);
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| crate::windows::confirm_close(&mut app, ui.ctx())).textures_delta.clear();
        assert_eq!(app.ui.close_after_save_as, Some(uid));
        assert!(!app.ui.quit);
        app.file_providers.cancel_open(request, String::new()).unwrap();
        app.file_providers.take_events();
        ctx.run_ui(egui::RawInput::default(), |ui| crate::windows::confirm_close(&mut app, ui.ctx())).textures_delta.clear();
        assert!(app.ui.close_after_save_as.is_none(), "the continuation resumes after the open settles");
    }

    #[test]
    fn review_home_search_includes_only_enabled_matching_provider_resources() {
        let mut ui = crate::layers_drag_tests::Ui::new(Session::new());
        ui.app = app();
        let host = ui.app.file_providers.clone();
        let connection = host.snapshot()["connectionId"].as_str().unwrap().to_string();
        host.set_resources(
            &connection,
            vec![crate::file_providers::Resource { id: "needle".into(), name: "Provider needle.figcraft".into(), updated_at: String::new() }],
        )
        .unwrap();
        ui.app.ui.home = true;
        ui.app.ui.home_view.section = crate::home::Section::Recents;
        ui.app.ui.home_view.file_query = "provider needle".into();
        for enabled in [false, true] {
            host.set_enabled(enabled).unwrap();
            ui.frame(vec![]);
            ui.frame(vec![]);
            let output = ui.frame_output(vec![]);
            let text: Vec<_> = crate::live_tests::flat(&output.shapes)
                .into_iter()
                .filter_map(|shape| if let egui::Shape::Text(text) = shape { Some(text.galley.text().to_string()) } else { None })
                .collect();
            assert_eq!(text.iter().any(|text| text == "Provider needle.figcraft"), enabled, "{text:?}");
            if enabled {
                assert!(!text.iter().any(|text| text == "No files or templates match your search"));
            }
        }
    }
}
