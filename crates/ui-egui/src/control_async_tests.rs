//! Background saves: a Save pressed while another save is writing waits for it, so the file on
//! disk ends with the newest snapshot and the tab is marked saved as of that snapshot.
#![cfg(not(target_arch = "wasm32"))]

use std::time::{Duration, Instant};

use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, NoServices};

fn rectangles_in(path: &str) -> usize {
    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": path})).unwrap();
    let ds = t.ds().unwrap();
    ds.doc.get(ds.page).unwrap().children.len()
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
    assert!(app.async_control.has_in_flight(), "the second save is held, not started");

    let start = Instant::now();
    while app.async_control.has_in_flight() || app.session.ds().unwrap().is_dirty() {
        assert!(start.elapsed() < Duration::from_secs(20), "both saves finish");
        crate::control_async::poll(&mut app, &ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(rectangles_in(&path), 2, "the file holds the newest snapshot");
    let _ = std::fs::remove_dir_all(&dir);
}
