//! Native Save as accepts both file formats; .fig copies preserve native save state.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use figcraft_engine::Session;
use serde_json::json;

use crate::dialogs::file_saved;
use crate::live_tests::{Harness, has_text, text_center};
use crate::{DialogFuture, FigApp, Services};

type Picks = Arc<Mutex<Vec<(String, String, Vec<String>)>>>;

struct Picker {
    path: Option<PathBuf>,
    picks: Picks,
}

impl Services for Picker {
    fn pick_save(&mut self, title: &str, name: &str, exts: &[&str]) -> DialogFuture {
        self.picks.lock().unwrap().push((title.into(), name.into(), exts.iter().map(|e| (*e).into()).collect()));
        Box::pin(std::future::ready(self.path.take()))
    }
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("figcraft-save-as-{}-{stamp}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Ok(files) = std::fs::read_dir(&self.0) {
            for file in files.flatten() {
                let _ = std::fs::remove_file(file.path());
            }
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn session() -> Session {
    let mut s = Session::new();
    s.doc_mut().unwrap().name = "Prototype".into();
    s.execute("shape.rectangle", &json!({"width": 100, "height": 80})).unwrap();
    s
}

fn picker(path: Option<PathBuf>) -> (Picker, Picks) {
    let picks = Picks::default();
    (Picker { path, picks: picks.clone() }, picks)
}

fn app(path: Option<PathBuf>) -> (FigApp, Picks) {
    let (picker, picks) = picker(path);
    (FigApp::new(session(), Box::new(picker)), picks)
}

fn toast(app: &FigApp) -> &str {
    &app.ui.toast.as_ref().unwrap().0
}

fn expected_picker() -> Vec<(String, String, Vec<String>)> {
    picker_named("Prototype")
}

/// The Save as picker suggesting `name` with the native extension.
fn picker_named(name: &str) -> Vec<(String, String, Vec<String>)> {
    vec![("Save as".into(), format!("{name}.figcraft"), vec!["figcraft".into(), "fig".into()])]
}

#[test]
fn save_as_menu_and_first_save_open_the_platform_picker_directly_with_both_extensions() {
    for action in ["direct", "menu", "first"] {
        let (mut app, picks) = app(None);
        let before = app.session.doc().unwrap().clone();
        match action {
            "direct" => app.save_as_dialog(),
            "menu" => crate::menus::invoke(&mut app, "file.saveAs"),
            "first" => app.save(),
            _ => panic!("unknown save action {action}"),
        }
        app.poll_dialog(&egui::Context::default());
        assert_eq!(*picks.lock().unwrap(), expected_picker());
        assert_eq!(app.session.doc().unwrap(), &before);
        assert!(app.session.ds().unwrap().path.is_none());
        assert!(app.session.ds().unwrap().is_dirty());
        assert!(app.ui.toast.is_none());
    }
}

#[test]
fn a_pathless_engine_request_uses_the_same_platform_picker() {
    let (mut app, picks) = app(None);
    let before = app.session.doc().unwrap().clone();
    assert!(app.run("file.saveAs", json!({})).is_none(), "the engine requests the UI and refuses a pathless programmatic save");
    app.poll_dialog(&egui::Context::default());
    assert_eq!(*picks.lock().unwrap(), expected_picker());
    assert_eq!(app.session.doc().unwrap(), &before);
    assert!(app.session.ds().unwrap().path.is_none());
    assert!(app.session.ds().unwrap().is_dirty());
}

#[test]
fn native_paths_and_an_extensionless_default_save_native_files_and_show_the_written_name() {
    let temp = Temp::new();
    for (chosen, written) in [("native", "native.figcraft"), ("saved.figcraft", "saved.figcraft"), ("upper.FIGCRAFT", "upper.FIGCRAFT")] {
        let (mut app, picks) = app(Some(temp.path(chosen)));
        app.save_as_dialog();
        app.poll_dialog(&egui::Context::default());
        let path = temp.path(written);
        assert_eq!(*picks.lock().unwrap(), expected_picker());
        assert!(path.is_file());
        assert_eq!(app.session.ds().unwrap().path.as_deref(), path.to_str());
        assert!(!app.session.ds().unwrap().is_dirty());
        assert_eq!(toast(&app), format!("Saved {written}"));
        let mut reopened = Session::empty();
        reopened.execute("file.open", &json!({"path": path})).unwrap();
        assert_eq!(reopened.doc().unwrap().nodes().count(), app.session.doc().unwrap().nodes().count());
        let stem = std::path::Path::new(written).file_stem().unwrap().to_str().unwrap();
        assert_eq!(reopened.doc().unwrap().name, stem, "named after the file it was saved as");
    }
}

#[test]
fn returned_fig_paths_export_real_copies_without_changing_native_save_state() {
    let temp = Temp::new();
    for name in ["copy.fig", "upper.FIG"] {
        let path = temp.path(name);
        let (mut app, picks) = app(Some(path.clone()));
        let native = temp.path("working.figcraft").to_string_lossy().into_owned();
        app.session.ds_mut().unwrap().path = Some(native.clone());
        let before = app.session.doc().unwrap().clone();
        app.save_as_dialog();
        app.poll_dialog(&egui::Context::default());
        assert_eq!(*picks.lock().unwrap(), expected_picker());
        assert!(path.is_file());
        assert_eq!(app.session.doc().unwrap(), &before);
        assert_eq!(app.session.ds().unwrap().path.as_deref(), Some(native.as_str()));
        assert!(app.session.ds().unwrap().is_dirty());
        assert_eq!(toast(&app), format!("Exported {name}"));
        let mut reopened = Session::empty();
        reopened.execute("file.open", &json!({"path": path})).unwrap();
        assert_eq!(reopened.doc().unwrap().nodes().count(), before.nodes().count());
    }
}

#[test]
fn a_fig_copy_reports_actual_engine_warnings_and_keeps_the_original_content() {
    let temp = Temp::new();
    let (mut app, _) = app(Some(temp.path("comments.fig")));
    app.run("comment.add", json!({"x": 10, "y": 20, "text": "Synthetic comment"})).unwrap();
    let before = app.session.doc().unwrap().clone();
    app.save_as_dialog();
    app.poll_dialog(&egui::Context::default());
    assert!(temp.path("comments.fig").is_file());
    assert_eq!(toast(&app), "Exported comments.fig; 1 kind of content was left out");
    assert_eq!(app.session.doc().unwrap(), &before);
    assert_eq!(app.session.doc().unwrap().comments.len(), 1);
    assert!(app.session.ds().unwrap().path.is_none());
    assert!(app.session.ds().unwrap().is_dirty());
}

#[test]
fn cancelling_the_platform_dialog_preserves_document_selection_path_and_dirty_state() {
    let (mut app, picks) = app(None);
    app.session.ds_mut().unwrap().path = Some("working.figcraft".into());
    let before = app.session.doc().unwrap().clone();
    let selection = app.session.ds().unwrap().selection.clone();
    app.save_as_dialog();
    app.poll_dialog(&egui::Context::default());
    assert_eq!(*picks.lock().unwrap(), expected_picker());
    assert_eq!(app.session.doc().unwrap(), &before);
    assert_eq!(app.session.ds().unwrap().selection, selection);
    assert_eq!(app.session.ds().unwrap().path.as_deref(), Some("working.figcraft"));
    assert!(app.session.ds().unwrap().is_dirty());
    assert!(app.ui.toast.is_none());
}

#[test]
fn unsupported_extensions_are_rejected_without_overwriting_the_chosen_file() {
    let temp = Temp::new();
    for name in ["wrong.svg", "wrong.png"] {
        let path = temp.path(name);
        std::fs::write(&path, b"existing document").unwrap();
        let (mut app, _) = app(Some(path.clone()));
        let before = app.session.doc().unwrap().clone();
        app.save_as_dialog();
        app.poll_dialog(&egui::Context::default());
        assert_eq!(std::fs::read(&path).unwrap(), b"existing document");
        assert_eq!(app.session.doc().unwrap(), &before);
        assert!(app.session.ds().unwrap().path.is_none());
        assert!(app.session.ds().unwrap().is_dirty());
        assert_eq!(toast(&app), "Use the .figcraft or .fig extension.");
    }
}

#[test]
fn adding_the_default_extension_never_overwrites_another_existing_path_without_confirmation() {
    let temp = Temp::new();
    let path = temp.path("existing.figcraft");
    std::fs::write(&path, b"existing document").unwrap();
    let (mut app, _) = app(Some(temp.path("existing")));
    app.save_as_dialog();
    app.poll_dialog(&egui::Context::default());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing document");
    assert!(!temp.path("existing").exists());
    assert!(app.session.ds().unwrap().path.is_none());
    assert!(app.session.ds().unwrap().is_dirty());
    assert_eq!(toast(&app), "A .figcraft file with this name already exists. Choose its full name to confirm replacement.");
}

#[test]
fn fig_save_results_report_the_actual_name_and_plural_warning_count_without_marking_native_state_saved() {
    let (mut app, _) = app(None);
    let before = app.session.doc().unwrap().clone();
    app.session.ds_mut().unwrap().path = Some("working.figcraft".into());
    file_saved(&mut app, &json!({"format": "fig", "path": "written.fig", "warnings": ["synthetic warning", "another synthetic warning"]}));
    assert_eq!(toast(&app), "Exported written.fig; 2 kinds of content were left out");
    assert_eq!(app.session.doc().unwrap(), &before);
    assert_eq!(app.session.ds().unwrap().path.as_deref(), Some("working.figcraft"));
    assert!(app.session.ds().unwrap().is_dirty());
}

/// #1025: a Save As or download whose font record may be incomplete says so, not just "Saved".
#[test]
fn a_native_save_that_warns_says_its_font_record_may_be_incomplete() {
    let (mut app, _) = app(None);
    file_saved(&mut app, &json!({"path": "written.figcraft", "bytes": 1}));
    assert_eq!(toast(&app), "Saved written.figcraft");
    file_saved(&mut app, &json!({"name": "download.figcraft", "data": "", "warnings": ["the font record may be incomplete"]}));
    assert!(toast(&app).starts_with("Saved download.figcraft. Some fonts may be missing"), "{}", toast(&app));
}

#[test]
fn save_with_a_native_path_keeps_using_it_without_a_dialog() {
    let temp = Temp::new();
    let (mut app, picks) = app(None);
    let path = temp.path("working.figcraft");
    app.run("file.saveAs", json!({"path": path})).unwrap();
    app.run("shape.rectangle", json!({"width": 10, "height": 20})).unwrap();
    assert!(app.session.ds().unwrap().is_dirty());
    app.save();
    assert!(picks.lock().unwrap().is_empty());
    assert_eq!(app.session.ds().unwrap().path.as_deref(), path.to_str());
    assert!(!app.session.ds().unwrap().is_dirty());
    assert_eq!(toast(&app), "Saved");
}

#[test]
fn saving_legacy_fig_paths_keeps_the_success_toast_and_original_source_bytes() {
    for legacy_name in ["legacy.fig", "legacy.FIG"] {
        for destination in ["corrected.figcraft", "copy.fig"] {
            let temp = Temp::new();
            let target = temp.path(destination);
            let legacy = temp.path(legacy_name);
            let (mut app, picks) = app(Some(target.clone()));
            let original = temp.path("original.figcraft");
            app.run("file.saveAs", json!({"path": original})).unwrap();
            std::fs::rename(&original, &legacy).unwrap();
            let legacy_path = legacy.to_string_lossy().into_owned();
            app.session.ds_mut().unwrap().path = Some(legacy_path.clone());
            app.run("shape.rectangle", json!({"width": 10, "height": 20})).unwrap();
            let before = app.session.doc().unwrap().clone();
            let legacy_bytes = std::fs::read(&legacy).unwrap();
            app.save();
            app.poll_dialog(&egui::Context::default());
            assert_eq!(*picks.lock().unwrap(), picker_named("original"), "named after the file it was saved as first");
            assert_eq!(std::fs::read(&legacy).unwrap(), legacy_bytes);
            assert!(target.is_file());
            assert!(app.ui.last_error.is_none());
            if destination == "corrected.figcraft" {
                let mut renamed = before.clone();
                renamed.name = "corrected".into();
                assert_eq!(app.session.doc().unwrap(), &renamed, "saved to another file: named after it");
                assert_eq!(toast(&app), "Saved corrected.figcraft");
                assert_eq!(app.session.ds().unwrap().path.as_deref(), target.to_str());
                assert!(!app.session.ds().unwrap().is_dirty());
            } else {
                assert_eq!(app.session.doc().unwrap(), &before, "an export leaves the document alone");
                assert_eq!(toast(&app), "Exported copy.fig");
                assert_eq!(app.session.ds().unwrap().path.as_deref(), Some(legacy_path.as_str()));
                assert!(app.session.ds().unwrap().is_dirty());
            }
        }
    }
}

#[test]
fn failed_writes_surface_the_engine_error_and_keep_the_document_dirty() {
    let temp = Temp::new();
    for extension in ["figcraft", "fig"] {
        let path = temp.path(&format!("missing/copy.{extension}"));
        let (mut app, _) = app(Some(path.clone()));
        let before = app.session.doc().unwrap().clone();
        app.save_as_dialog();
        app.poll_dialog(&egui::Context::default());
        assert!(!path.exists());
        assert_eq!(app.session.doc().unwrap(), &before);
        assert!(app.session.ds().unwrap().path.is_none());
        assert!(app.session.ds().unwrap().is_dirty());
        assert_eq!(app.ui.last_error.as_deref(), Some(toast(&app)));
        assert!(!toast(&app).starts_with("Saved") && !toast(&app).starts_with("Exported"));
    }
}

#[test]
fn an_empty_destination_is_rejected_without_writing_or_changing_save_state() {
    let (mut app, _) = app(Some(PathBuf::new()));
    let before = app.session.doc().unwrap().clone();
    app.save_as_dialog();
    app.poll_dialog(&egui::Context::default());
    assert_eq!(app.session.doc().unwrap(), &before);
    assert!(app.session.ds().unwrap().path.is_none());
    assert!(app.session.ds().unwrap().is_dirty());
    assert_eq!(toast(&app), "Use the .figcraft or .fig extension.");
}

#[test]
fn save_as_with_no_document_never_opens_a_dialog() {
    let (picker, picks) = picker(None);
    let mut app = FigApp::new(Session::empty(), Box::new(picker));
    app.save_as_dialog();
    app.poll_dialog(&egui::Context::default());
    assert!(picks.lock().unwrap().is_empty());
    assert!(app.ui.toast.is_none());
}

/// A second process writes a file while its tab holds a different unsaved edit.
fn unreported_conflict(temp: &Temp) -> Harness {
    let path = temp.path("Sketch.figcraft");
    let (mut h, _) = Harness::new();
    h.ctx.enable_accesskit();
    h.app.run("file.saveAs", json!({"path": path})).unwrap();
    h.app.run("page.rename", json!({"name": "Local edit"})).unwrap();
    save_elsewhere(&path, "External edit");
    h
}

fn save_elsewhere(path: &std::path::Path, name: &str) {
    let mut other = Session::empty();
    other.execute("file.open", &json!({"path": path})).unwrap();
    other.execute("page.rename", &json!({"name": name})).unwrap();
    other.execute("file.save", &json!({})).unwrap();
}

fn conflict(temp: &Temp) -> Harness {
    let mut h = unreported_conflict(temp);
    h.app.run("file.refresh", json!({"automatic": true})).unwrap();
    h.frames(3);
    h.skip(30.0);
    h.frames(2);
    h
}

fn saved_page(path: &std::path::Path) -> String {
    let mut s = Session::empty();
    s.execute("file.open", &json!({"path": path})).unwrap();
    s.doc().unwrap().node(s.page().unwrap()).unwrap().name.clone()
}

fn choose(h: &mut Harness, name: &str) {
    let at = text_center(&h.frames(2), name);
    h.click(at);
    h.frames(2);
}

#[test]
fn disk_conflict_follows_its_tab_after_the_toast_and_save_as_keeps_both_edits() {
    use egui::accesskit::{Live, Role};

    let temp = Temp::new();
    let mut h = conflict(&temp);
    assert!(h.app.ui.toast.is_none());
    h.app.run("file.new", json!({})).unwrap();
    assert!(!has_text(&h.frames(2), "Reload from disk…"));
    h.app.run("doc.switch", json!({"index": 0})).unwrap();
    h.frames(2);
    let nodes = h.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, n)| { n.role() == Role::Status && n.live() == Some(Live::Polite) && n.label().is_some_and(|s| s.contains("changed on disk")) })
    );
    for action in ["Save as…", "Reload from disk…", "Overwrite…"] {
        assert!(nodes.iter().any(|(_, n)| n.role() == Role::Button && n.label() == Some(action)), "{action}");
    }
    let copy = temp.path("Local.figcraft");
    h.app.services = Box::new(picker(None).0);
    choose(&mut h, "Save as…");
    assert!(has_text(&h.frames(1), "Reload from disk…"), "cancelling keeps the warning");
    h.app.services = Box::new(picker(Some(copy.clone())).0);
    choose(&mut h, "Save as…");
    assert_eq!(saved_page(&copy), "Local edit");
    assert_eq!(saved_page(&temp.path("Sketch.figcraft")), "External edit");
    assert!(!has_text(&h.frames(1), "Reload from disk…"));
}

fn conflict_announced(h: &mut Harness, phrase: &str) -> bool {
    use egui::accesskit::{Live, Role};
    let nodes = h.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    nodes.iter().any(|(_, n)| n.role() == Role::Status && n.live() == Some(Live::Polite) && n.label().is_some_and(|s| s.contains(phrase)))
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }).to_vec()
}

#[test]
fn disk_conflict_waits_for_confirmation_and_escape_returns_to_the_choice() {
    use egui::Key;

    let temp = Temp::new();
    let mut h = conflict(&temp);
    choose(&mut h, "Reload from disk…");
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Cancel");
    let nodes = h.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    assert!(nodes.iter().any(|(_, n)| {
        n.role() == egui::accesskit::Role::Dialog && n.is_modal() && n.description().is_some_and(|s| s.contains("unsaved changes"))
    }));
    h.frame(key(Key::Escape));
    h.frames(2);
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Reload from disk…");
    assert!(h.app.session.ds().unwrap().is_dirty());
    crate::menus::invoke(&mut h.app, "file.revert");
    assert!(h.app.session.ds().unwrap().is_dirty(), "the menu asks too");
    h.frames(3);
    h.frame(key(Key::Tab));
    h.frames(1);
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Discard and reload");
    h.frame(key(Key::Enter));
    h.frames(1);
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "External edit");
    assert!(!ds.is_dirty());
    assert!(!has_text(&h.frames(1), "Reload from disk…"));
}

#[test]
fn disk_conflict_overwrite_requires_a_separate_choice() {
    let temp = Temp::new();
    let mut h = conflict(&temp);
    let file = temp.path("Sketch.figcraft");
    choose(&mut h, "Overwrite…");
    choose(&mut h, "Cancel");
    assert_eq!(saved_page(&file), "External edit");
    assert!(h.app.session.ds().unwrap().is_dirty());
    // A later external save invalidates the question about the previous version.
    choose(&mut h, "Overwrite…");
    let mut other = Session::empty();
    other.execute("file.open", &json!({"path": file})).unwrap();
    other.execute("page.rename", &json!({"name": "Newer external edit"})).unwrap();
    other.execute("file.save", &json!({})).unwrap();
    h.app.run("file.refresh", json!({})).unwrap();
    assert!(!has_text(&h.frames(2), "Overwrite file"));
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Overwrite…");
    assert!(conflict_announced(&mut h, "changed again"));
    assert_eq!(saved_page(&file), "Newer external edit");
    choose(&mut h, "Overwrite…");
    choose(&mut h, "Overwrite file");
    #[cfg(not(target_arch = "wasm32"))]
    crate::control_async::finish_saves(&mut h.app);
    assert_eq!(saved_page(&file), "Local edit");
    assert!(!h.app.session.ds().unwrap().is_dirty());
    assert!(!has_text(&h.frames(1), "Overwrite…"));
}

#[test]
fn disk_conflict_revert_protects_the_current_document_during_a_version_preview() {
    let temp = Temp::new();
    let mut h = conflict(&temp);
    h.app.run("file.saveVersion", json!({"name": "Earlier"})).unwrap();
    h.app.run("page.rename", json!({"name": "Unpublished edit"})).unwrap();
    h.app.run("version.preview", json!({"index": 0})).unwrap();
    h.frames(2);
    crate::menus::invoke(&mut h.app, "file.revert");
    assert!(h.app.session.ds().unwrap().preview.is_some(), "asking must leave the preview in place");
    choose(&mut h, "Cancel");
    h.app.run("version.exitPreview", json!({})).unwrap();
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Unpublished edit");
    assert!(ds.is_dirty());
    assert_eq!(saved_page(&temp.path("Sketch.figcraft")), "External edit");
}

#[test]
fn disk_conflict_inspect_prevents_reload_even_for_a_previous_choice() {
    let temp = Temp::new();
    let mut h = conflict(&temp);
    choose(&mut h, "Reload from disk…");
    assert!(has_text(&h.frames(1), "Discard and reload"));
    h.app.ui.right_tab = crate::RightTab::Inspect;
    assert!(!has_text(&h.frames(2), "Discard and reload"));
    choose(&mut h, "Reload from disk…");
    assert!(!has_text(&h.frames(2), "Discard and reload"));
    assert!(h.app.session.ds().unwrap().is_dirty());
    assert_eq!(saved_page(&temp.path("Sketch.figcraft")), "External edit");
}

#[test]
fn disk_conflict_escape_from_a_palette_revert_returns_to_a_live_button() {
    let temp = Temp::new();
    let mut h = conflict(&temp);
    h.app.ui.palette = Some("Revert to saved".into());
    h.frames(3);
    h.frame(key(egui::Key::Enter));
    h.frames(3);
    assert!(h.app.ui.palette.is_none());
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Cancel");
    h.frame(key(egui::Key::Escape));
    h.frames(2);
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Reload from disk…");
    assert!(h.app.session.ds().unwrap().is_dirty());
}

#[test]
fn disk_conflict_switching_tabs_closes_the_question_without_moving_focus_back() {
    let temp = Temp::new();
    let mut h = conflict(&temp);
    h.app.run("file.new", json!({})).unwrap();
    h.app.run("page.rename", json!({"name": "Second tab"})).unwrap();
    h.app.run("doc.switch", json!({"index": 0})).unwrap();
    choose(&mut h, "Reload from disk…");
    assert!(has_text(&h.frames(1), "Discard and reload"));
    h.app.run("doc.switch", json!({"index": 1})).unwrap();
    assert!(!has_text(&h.frames(2), "Discard and reload"));
    assert_ne!(crate::a11y::focused_name(&h.ctx), "Reload from disk…");
    assert!(conflict_announced(&mut h, "switched files"));
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Second tab");
    h.app.run("doc.switch", json!({"index": 0})).unwrap();
    assert!(has_text(&h.frames(2), "Reload from disk…"));
    assert!(!has_text(&h.frames(1), "Discard and reload"));
    assert!(h.app.session.ds().unwrap().is_dirty());
}

#[test]
fn disk_conflict_confirm_rechecks_the_file_even_before_the_next_refresh() {
    for action in ["Reload from disk…", "Overwrite…"] {
        let temp = Temp::new();
        let mut h = conflict(&temp);
        let file = temp.path("Sketch.figcraft");
        choose(&mut h, action);
        let mut other = Session::empty();
        other.execute("file.open", &json!({"path": file})).unwrap();
        other.execute("page.rename", &json!({"name": "Newer external edit"})).unwrap();
        other.execute("file.save", &json!({})).unwrap();
        choose(&mut h, if action == "Overwrite…" { "Overwrite file" } else { "Discard and reload" });
        #[cfg(not(target_arch = "wasm32"))]
        crate::control_async::finish_saves(&mut h.app);
        let ds = h.app.session.ds().unwrap();
        assert_eq!(ds.doc.node(ds.page).unwrap().name, "Local edit");
        assert!(ds.is_dirty());
        assert_eq!(saved_page(&file), "Newer external edit");
        assert_eq!(crate::a11y::focused_name(&h.ctx), action);
        assert!(conflict_announced(&mut h, "changed again"));
    }
}

#[test]
fn disk_conflict_reload_respects_new_history_in_the_file_and_its_open_branches() {
    for branch in [false, true] {
        let temp = Temp::new();
        let mut h = conflict(&temp);
        let main = h.app.session.ds().unwrap().uid;
        if branch {
            h.app.run("branch.create", json!({"name": "Draft"})).unwrap();
        }
        let target = h.app.session.ds().unwrap().uid;
        if branch {
            assert_ne!(target, main);
            h.app.run("doc.switch", json!({"index": 0})).unwrap();
        }
        choose(&mut h, "Reload from disk…");
        h.app.run("version.list", json!({})).unwrap();
        assert!(has_text(&h.frames(2), "Discard and reload"), "reading history does not change it");
        // A command can target the open branch without switching the visible tab.
        crate::control::in_document(&mut h.app, &json!({"document": target}), |s| {
            s.execute("file.saveVersion", &json!({"name": "Keep me"})).map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(h.app.session.ds().unwrap().uid, main);
        assert!(!has_text(&h.frames(2), "Discard and reload"));
        assert!(conflict_announced(&mut h, "document changed"));
        let saved = h.app.session.docs.iter().find(|ds| ds.uid == target).unwrap();
        assert!(saved.versions.iter().any(|v| v.name == "Keep me"));
        assert!(h.app.session.ds().unwrap().is_dirty());
        assert_eq!(saved_page(&temp.path("Sketch.figcraft")), "External edit");
    }
}

#[test]
fn disk_conflict_first_seen_during_preview_protects_the_edits_behind_it() {
    let temp = Temp::new();
    let path = temp.path("Preview.figcraft");
    let (mut h, _) = Harness::new();
    h.app.run("file.saveAs", json!({"path": path})).unwrap();
    h.app.run("file.saveVersion", json!({"name": "Saved"})).unwrap();
    h.app.run("file.save", json!({})).unwrap();
    let saved = h.app.session.ds().unwrap().doc.clone();
    h.app.run("page.rename", json!({"name": "Local edit"})).unwrap();
    h.app.run("version.preview", json!({"index": 0})).unwrap();
    assert_eq!(h.app.session.ds().unwrap().doc, saved, "the preview looks just like the saved file");

    save_elsewhere(&path, "External edit");
    let refresh = h.app.run("file.refresh", json!({"automatic": true})).unwrap();
    assert_eq!(refresh["conflicts"].as_array().unwrap().len(), 1);
    crate::menus::invoke(&mut h.app, "file.revert");
    choose(&mut h, "Cancel");
    assert!(h.app.session.ds().unwrap().preview.is_some());
    h.app.run("version.exitPreview", json!({})).unwrap();
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Local edit");
    assert!(ds.is_dirty());
    assert_eq!(saved_page(&path), "External edit");
    assert!(has_text(&h.frames(2), "Reload from disk…"));
}

#[test]
fn disk_conflict_revert_checks_the_file_before_the_first_refresh() {
    let temp = Temp::new();
    let mut h = unreported_conflict(&temp);
    crate::menus::invoke(&mut h.app, "file.revert");
    assert!(has_text(&h.frames(3), "Discard and reload"));
    h.frame(key(egui::Key::Escape));
    assert!(has_text(&h.frames(2), "Reload from disk…"));
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Local edit");
    assert!(ds.is_dirty());
    assert_eq!(saved_page(&temp.path("Sketch.figcraft")), "External edit");
}

fn with_saved_branch(path: &std::path::Path) -> Harness {
    let (mut h, _) = Harness::new();
    h.ctx.enable_accesskit();
    h.app.run("branch.create", json!({"name": "Draft"})).unwrap();
    h.app.run("doc.switch", json!({"index": 0})).unwrap();
    h.app.run("file.saveAs", json!({"path": path})).unwrap();
    assert!(!figcraft_engine::branches::needs_copy(&h.app.session, h.app.session.ds().unwrap()));
    h
}

fn edit_branch_behind_main(h: &mut Harness, index: usize) {
    let branch = h.app.session.docs[index].uid;
    crate::control::in_document(&mut h.app, &json!({"document": branch}), |s| {
        s.execute("page.rename", &json!({"name": "Branch edit"})).map_err(|e| e.to_string())
    })
    .unwrap();
}

fn rename_to_same_name(h: &mut Harness) {
    let ds = h.app.session.ds().unwrap();
    let saved = ds.doc.clone();
    let name = saved.node(ds.page).unwrap().name.clone();
    h.app.run("page.rename", json!({"name": name})).unwrap();
    let ds = h.app.session.ds().unwrap();
    assert!(ds.is_dirty());
    assert_eq!(ds.doc, saved, "renaming to the same name only detached the snapshot");
}

#[test]
fn disk_conflict_revert_protects_branch_edits_before_the_next_sync() {
    let temp = Temp::new();
    let path = temp.path("Sketch.figcraft");
    let mut h = with_saved_branch(&path);
    edit_branch_behind_main(&mut h, 1);
    save_elsewhere(&path, "External edit");
    let refresh = h.app.run("file.refresh", json!({"automatic": true})).unwrap();
    let main = h.app.session.ds().unwrap();
    assert!(!main.is_dirty(), "the targeted edit is still only in the branch tab");
    assert!(figcraft_engine::branches::needs_copy(&h.app.session, main));
    assert_eq!(refresh["conflicts"].as_array().unwrap().len(), 1);
    crate::menus::invoke(&mut h.app, "file.revert");
    assert!(has_text(&h.frames(3), "Discard and reload"));
    h.frame(key(egui::Key::Escape));
    assert!(has_text(&h.frames(2), "Reload from disk…"));
    assert!(h.app.ui.disk_confirmation.is_none());
    let branch = &h.app.session.docs[1];
    assert_eq!(branch.doc.node(branch.page).unwrap().name, "Branch edit");
    assert_eq!(saved_page(&path), "External edit");
}

#[test]
fn disk_conflict_revert_confirms_when_an_open_branch_defers_refresh() {
    let temp = Temp::new();
    let path = temp.path("Sketch.figcraft");
    let mut h = with_saved_branch(&path);
    let saved = h.app.session.ds().unwrap().doc.clone();
    rename_to_same_name(&mut h);
    save_elsewhere(&path, "External edit");
    crate::menus::invoke(&mut h.app, "file.revert");
    assert!(has_text(&h.frames(3), "Discard and reload"));
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Cancel");
    let nodes = h.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    assert!(nodes.iter().any(|(_, n)| n.is_modal() && n.description().is_some_and(|s| s.contains("open branches"))));
    h.frame(key(egui::Key::Escape));
    assert!(!has_text(&h.frames(2), "Overwrite…"));
    assert!(h.app.ui.disk_confirmation.is_none());
    assert_eq!(h.app.session.docs.len(), 2);
    assert_eq!(h.app.session.ds().unwrap().doc, saved);

    crate::menus::invoke(&mut h.app, "file.revert");
    h.frames(3);
    save_elsewhere(&path, "Newer external edit");
    choose(&mut h, "Discard and reload");
    assert_eq!(h.app.session.docs.len(), 2);
    assert_eq!(h.app.session.ds().unwrap().doc, saved);
    assert_eq!(saved_page(&path), "Newer external edit");

    crate::menus::invoke(&mut h.app, "file.revert");
    choose(&mut h, "Discard and reload");
    assert_eq!(h.app.session.docs.len(), 1);
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Newer external edit");
    assert!(!ds.is_dirty());
}

#[test]
fn disk_conflict_undo_then_deferred_refresh_uses_the_new_external_save() {
    let temp = Temp::new();
    let path = temp.path("Sketch.figcraft");
    let mut h = with_saved_branch(&path);
    h.app.run("page.rename", json!({"name": "Local edit"})).unwrap();
    save_elsewhere(&path, "External edit");
    let first = h.app.run("file.refresh", json!({})).unwrap();
    assert_eq!(first["conflicts"].as_array().unwrap().len(), 1);
    h.app.run("edit.undo", json!({})).unwrap();
    rename_to_same_name(&mut h);
    save_elsewhere(&path, "Newer external edit");
    let second = h.app.run("file.refresh", json!({})).unwrap();
    assert_eq!(second["conflicts"], json!([]));
    assert!(!has_text(&h.frames(2), "Overwrite…"));
    crate::menus::invoke(&mut h.app, "file.revert");
    choose(&mut h, "Discard and reload");
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Newer external edit");
    assert_eq!(h.app.session.docs.len(), 1);
}

#[test]
fn disk_conflict_deferred_revert_checks_the_first_frame_and_later_branch_edits() {
    let temp = Temp::new();
    let path = temp.path("Sketch.figcraft");
    let mut h = with_saved_branch(&path);
    h.app.run("branch.create", json!({"name": "Second draft"})).unwrap();
    h.app.run("doc.switch", json!({"index": 0})).unwrap();
    h.app.run("file.save", json!({})).unwrap();
    rename_to_same_name(&mut h);
    save_elsewhere(&path, "External edit");
    crate::menus::invoke(&mut h.app, "file.revert");
    save_elsewhere(&path, "Newer external edit");
    assert!(!has_text(&h.frames(3), "Discard and reload"));
    assert!(conflict_announced(&mut h, "changed again"));

    crate::menus::invoke(&mut h.app, "file.revert");
    assert!(has_text(&h.frames(3), "Discard and reload"));
    edit_branch_behind_main(&mut h, 2);
    assert!(!has_text(&h.frames(2), "Discard and reload"));
    assert_eq!(h.app.session.docs.len(), 3);
    let branch = &h.app.session.docs[2];
    assert_eq!(branch.doc.node(branch.page).unwrap().name, "Branch edit");
    assert_eq!(saved_page(&path), "Newer external edit");
}

#[test]
fn disk_conflict_revert_waits_for_a_missing_file_and_rechecks_when_it_returns() {
    let temp = Temp::new();
    let mut h = unreported_conflict(&temp);
    let path = temp.path("Sketch.figcraft");
    let moved = temp.path("Moved.figcraft");
    std::fs::rename(&path, &moved).unwrap();
    // A repeated failure may be absent from the refresh result until the next retry.
    for _ in 0..2 {
        h.app.run("file.refresh", json!({"automatic": true})).unwrap();
        assert!(h.app.session.ds().unwrap().refresh_failure.is_some());
        h.app.ui.toast = None;
        crate::menus::invoke(&mut h.app, "file.revert");
        assert!(toast(&h.app).contains("Use Save as to keep a copy"));
        let ds = h.app.session.ds().unwrap();
        assert_eq!(ds.doc.node(ds.page).unwrap().name, "Local edit");
        assert!(ds.is_dirty());
    }
    std::fs::rename(&moved, &path).unwrap();
    crate::menus::invoke(&mut h.app, "file.revert");
    assert!(has_text(&h.frames(3), "Discard and reload"));
    choose(&mut h, "Cancel");
    assert!(h.app.session.ds().unwrap().is_dirty());
    assert_eq!(saved_page(&path), "External edit");
}

#[test]
fn disk_conflict_revert_protects_a_recovered_copy_without_a_saved_stamp() {
    let temp = Temp::new();
    let recovery = temp.path("Recovery.figcraft");
    let path = temp.path("Original.figcraft");
    let copy = temp.path("Copy.figcraft");
    let (mut h, _) = Harness::new();
    h.app.run("page.rename", json!({"name": "Recovered edit"})).unwrap();
    h.app.run("file.saveAs", json!({"path": recovery})).unwrap();
    h.app.run("file.recover", json!({"path": recovery, "file": path})).unwrap();
    // The original was missing at recovery time. It returns before the user chooses Revert.
    std::fs::copy(&recovery, &path).unwrap();
    save_elsewhere(&path, "External edit");
    crate::menus::invoke(&mut h.app, "file.revert");
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Recovered edit");
    assert!(ds.is_dirty());
    assert!(toast(&h.app).contains("Use Save as to keep a copy"));
    let refresh = h.app.run("file.refresh", json!({"automatic": true})).unwrap();
    assert_eq!(refresh["conflicts"].as_array().unwrap().len(), 1);
    crate::menus::invoke(&mut h.app, "file.save");
    #[cfg(not(target_arch = "wasm32"))]
    crate::control_async::finish_saves(&mut h.app);
    assert_eq!(saved_page(&path), "External edit");
    assert!(h.app.session.ds().unwrap().is_dirty());
    choose(&mut h, "Overwrite…");
    choose(&mut h, "Cancel");
    h.app.services = Box::new(picker(Some(copy.clone())).0);
    choose(&mut h, "Save as…");
    assert_eq!(saved_page(&copy), "Recovered edit");
    assert_eq!(saved_page(&path), "External edit");
    assert!(!h.app.session.ds().unwrap().is_dirty());
}

#[test]
fn disk_conflict_revert_ignores_a_refresh_failure_in_another_tab() {
    let temp = Temp::new();
    let missing = temp.path("Missing.figcraft");
    let active = temp.path("Active.figcraft");
    let (mut h, _) = Harness::new();
    h.app.run("file.saveAs", json!({"path": missing})).unwrap();
    h.app.run("file.new", json!({})).unwrap();
    h.app.run("page.rename", json!({"name": "Saved page"})).unwrap();
    h.app.run("file.saveAs", json!({"path": active})).unwrap();
    h.app.run("page.rename", json!({"name": "Local edit"})).unwrap();
    std::fs::remove_file(&missing).unwrap();
    h.app.run("file.refresh", json!({})).unwrap();
    assert!(h.app.session.docs[0].refresh_failure.is_some());
    crate::menus::invoke(&mut h.app, "file.revert");
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Saved page");
    assert!(!ds.is_dirty());
    assert!(h.app.session.docs[0].refresh_failure.is_some());
}
