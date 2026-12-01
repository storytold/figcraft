//! Background saves: a Save pressed while another save is writing waits for it, so the file on
//! disk ends with the newest snapshot and the tab is marked saved as of that snapshot.
#![cfg(not(target_arch = "wasm32"))]

use figcraft_engine::Session;
use serde_json::json;

use crate::control_async::wait_for_saves as settle;
use crate::{FigApp, NoServices};

fn rectangles_in(path: &str) -> usize {
    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": path})).unwrap();
    let ds = t.ds().unwrap();
    ds.doc.get(ds.page).unwrap().children.len()
}

fn saved_app(name: &str) -> (FigApp, std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("figcraft-async-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.figcraft").to_string_lossy().to_string();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    app.session.execute("file.save", &json!({"path": path})).unwrap();
    (app, dir, path)
}

fn rectangle(app: &mut FigApp, x: i32) {
    app.session.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 10, "height": 10})).unwrap();
}

#[test]
fn a_held_save_saves_its_own_document_after_a_tab_switch() {
    let (mut app, dir, path) = saved_app("held-target");
    let ctx = egui::Context::default();
    rectangle(&mut app, 0);
    app.save();
    rectangle(&mut app, 20);
    app.save();
    let a = app.session.active;
    // Another tab comes to the front before the held Save runs.
    app.session.execute("file.new", &json!({})).unwrap();
    let b = app.session.active;
    assert_ne!(a, b);
    settle(&mut app, &ctx);
    assert_eq!(app.session.active, b, "the tab in front stays in front");
    assert!(!app.session.docs[a].is_dirty(), "the held Save saved the document it was asked for");
    assert_eq!(rectangles_in(&path), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_save_as_during_a_background_save_waits_for_it() {
    let (mut app, dir, path) = saved_app("held-save-as");
    let ctx = egui::Context::default();
    rectangle(&mut app, 0);
    app.save();
    rectangle(&mut app, 20);
    assert!(crate::control_async::hold_save_as(&mut app, &path, true), "Save As to the same file waits");
    assert_eq!(crate::control_async::counts(&app), (1, 1));
    settle(&mut app, &ctx);
    assert_eq!(rectangles_in(&path), 2, "the newer Save As is the last write");
    let _ = std::fs::remove_dir_all(&dir);
}

fn control(command: &str, params: serde_json::Value) -> crate::control::ControlRequest {
    crate::control::ControlRequest {
        roots: None,
        id: json!(1),
        method: "engine.execute".into(),
        params: json!({"command": command, "params": params}),
        reply: std::sync::mpsc::channel().0,
        state: Default::default(),
    }
}

#[test]
fn a_control_save_as_to_a_path_waits_for_a_save_in_flight() {
    let (mut app, dir, path) = saved_app("control-save-as");
    let ctx = egui::Context::default();
    let save_as = control("file.saveAs", json!({"path": path}));
    let download = control("file.saveAs", json!({"data": true}));
    assert!(!crate::control_async::save_must_wait(&app, &save_as), "nothing in flight: it runs");
    rectangle(&mut app, 0);
    app.save();
    assert!(crate::control_async::save_must_wait(&app, &save_as), "a write to disk waits its turn");
    assert!(crate::control_async::save_must_wait(&app, &control("file.save", json!({}))));
    assert!(!crate::control_async::save_must_wait(&app, &download), "a download writes no file");
    settle(&mut app, &ctx);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_held_save_as_that_fails_keeps_a_waiting_quit_open() {
    let (mut app, dir, path) = saved_app("held-fail");
    let ctx = egui::Context::default();
    rectangle(&mut app, 0);
    app.save();
    let nowhere = dir.join("missing-folder").join("b.figcraft").to_string_lossy().to_string();
    assert!(crate::control_async::hold_save_as(&mut app, &nowhere, true));
    crate::windows::quit(&mut app, &ctx);
    settle(&mut app, &ctx);
    assert!(!app.ui.quit, "the failed Save As keeps the app open so its error is seen");
    assert_eq!(rectangles_in(&path), 1, "the background Save before it was written");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_held_save_as_to_an_unconfirmed_name_refuses_a_file_made_meanwhile() {
    let (mut app, dir, _) = saved_app("held-unconfirmed");
    let ctx = egui::Context::default();
    rectangle(&mut app, 0);
    app.save();
    let typed = dir.join("typed.figcraft");
    assert!(crate::control_async::hold_save_as(&mut app, &typed.to_string_lossy(), false));
    // Another program makes that file while the Save As waits.
    std::fs::write(&typed, b"theirs").unwrap();
    settle(&mut app, &ctx);
    assert_eq!(std::fs::read(&typed).unwrap(), b"theirs", "not replaced without a confirmation");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_close_prompts_save_waits_for_a_save_in_flight() {
    let (mut app, dir, path) = saved_app("close-save");
    let ctx = egui::Context::default();
    rectangle(&mut app, 0);
    app.save();
    rectangle(&mut app, 20);
    // Close, then Save in the unsaved-changes question, while the first Save still writes.
    app.ui.save_on_close = true;
    crate::windows::confirm_close(&mut app, &ctx);
    assert!(app.ui.save_on_close, "it waits for the save in flight");
    assert!(app.session.ds().unwrap().is_dirty());
    settle(&mut app, &ctx);
    crate::windows::confirm_close(&mut app, &ctx);
    assert!(!app.ui.save_on_close);
    assert_eq!(rectangles_in(&path), 2, "the newest snapshot is the last write");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_held_save_that_fails_on_a_clean_document_keeps_a_waiting_quit_open() {
    let (mut app, dir, path) = saved_app("held-save-fail");
    let ctx = egui::Context::default();
    // Another program changed the file: a Save of this (clean) document now refuses to write
    // over it, and says so.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, b"changed elsewhere, and longer than before").unwrap();
    crate::control_async::hold_for_test(&mut app);
    crate::windows::quit(&mut app, &ctx);
    assert!(app.ui.quit, "the quit waits for the held Save");
    settle(&mut app, &ctx);
    assert!(!app.ui.quit, "the failed Save keeps the app open so its error is seen");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_a_tab_with_save_waits_for_a_save_in_flight() {
    let (mut app, dir, path) = saved_app("tab-close-save");
    let ctx = egui::Context::default();
    rectangle(&mut app, 0);
    app.save();
    rectangle(&mut app, 20);
    let uid = app.session.docs[app.session.active].uid;
    app.ui.close_tab = Some(crate::windows::TabClose::Save(uid));
    crate::windows::confirm_close_tab(&mut app, &ctx);
    assert!(app.ui.close_tab.is_some(), "it waits for the save in flight");
    assert!(app.session.docs.iter().any(|d| d.uid == uid), "the tab stays open meanwhile");
    settle(&mut app, &ctx);
    crate::windows::confirm_close_tab(&mut app, &ctx);
    assert!(app.ui.close_tab.is_none());
    assert_eq!(rectangles_in(&path), 2, "the newest snapshot is the last write");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quitting_waits_for_a_save_still_writing() {
    let (mut app, dir, path) = saved_app("quit-wait");
    let ctx = egui::Context::default();
    rectangle(&mut app, 0);
    app.save();
    crate::windows::quit(&mut app, &ctx);
    assert!(app.ui.quit);
    assert!(
        matches!(crate::windows::close_decision(&mut app, &ctx), craft_ui::shell::embed::CloseDecision::Hold),
        "the window stays while the save writes"
    );
    settle(&mut app, &ctx);
    assert!(matches!(crate::windows::close_decision(&mut app, &ctx), craft_ui::shell::embed::CloseDecision::Close));
    assert_eq!(rectangles_in(&path), 1, "the accepted save reached disk");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_save_during_a_background_save_waits_and_writes_the_newest_snapshot() {
    let dir = std::env::temp_dir().join(format!("figcraft-async-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("overlap.figcraft").to_string_lossy().to_string();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    app.session.execute("file.save", &json!({"path": path})).unwrap();
    let ctx = egui::Context::default();

    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    app.save();
    assert!(app.async_control.writing(), "the first save writes in the background");
    app.session.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    app.save();
    assert_eq!(crate::control_async::counts(&app), (1, 1), "the second save is held, not started");

    settle(&mut app, &ctx);
    assert_eq!(rectangles_in(&path), 2, "the file holds the newest snapshot");
    let _ = std::fs::remove_dir_all(&dir);
}
