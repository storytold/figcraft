//! Saves and renders the window runs on worker threads answer as the commands they stand for.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;
use std::sync::mpsc::channel;

use base64::Engine as _;
use figcraft_engine::Session;
use figcraft_engine::file_access::Roots;
use serde_json::{Value, json};

use crate::control::ControlRequest;
use crate::{FigApp, NoServices};

/// The PNG a `ui.render` answer carries.
fn png_of(answer: &Value) -> image::RgbaImage {
    let png = base64::engine::general_purpose::STANDARD.decode(answer["data"].as_str().unwrap()).unwrap();
    image::load_from_memory(&png).unwrap().to_rgba8()
}

/// `ui.render` with `params`, as the control channel runs it on a worker: its answer.
fn render_answer(app: &mut FigApp, params: Value) -> Value {
    let (reply, rx) = channel();
    let r = ControlRequest { roots: None, id: json!(1), method: "ui.render".into(), params, reply, state: Default::default() };
    assert!(crate::control_async::try_dispatch(app, &egui::Context::default(), r).is_none(), "rendered on a worker");
    rx.recv().unwrap().result.unwrap()
}

/// `ui.render` with `params`, as the control channel runs it: the size of the PNG it answers.
fn render(app: &mut FigApp, params: Value) -> (u32, u32) {
    png_of(&render_answer(app, params)).dimensions()
}

/// A render shows the design both ways the window answers it, on a worker and, while the window
/// is hidden or minimized, on the UI thread: a fill hidden from exports is drawn, as on the canvas.
#[test]
fn a_render_draws_fills_hidden_from_exports_on_either_path() {
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"ids": [f], "props": {"fills": [{"type": "solid", "color": "#FF0000", "showInExport": false}]}})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let params = json!({"ids": [f]});
    let worker = png_of(&render_answer(&mut app, params.clone()));
    let ui_thread = png_of(&crate::control::handle(&mut app, &egui::Context::default(), "ui.render", &params).unwrap());
    for (png, path) in [(worker, "worker"), (ui_thread, "UI thread")] {
        assert_eq!(png.get_pixel(1, 1).0, [255, 0, 0, 255], "the {path} render draws the fill");
    }
}

#[test]
fn a_render_without_ids_draws_the_selection_as_file_export_does() {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap();
    let small = s.execute("shape.rectangle", &json!({"x": 300, "y": 0, "width": 20, "height": 10})).unwrap()["id"].clone();
    let mut app = FigApp::new(s, Box::new(NoServices));
    app.session.execute("select.set", &json!({"ids": []})).unwrap();
    let page = render(&mut app, json!({}));
    app.session.execute("select.set", &json!({"ids": [small]})).unwrap();
    let selection = render(&mut app, json!({}));
    assert_eq!(selection, render(&mut app, json!({"ids": [small]})), "the selection, as if its ids were given");
    assert!(selection.0 < page.0, "not the whole page");
}

#[test]
fn save_chosen_again_while_writing_saves_the_tab_it_was_chosen_in() {
    let dir = std::env::temp_dir().join(format!("figcraft-save-again-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.figcraft"), dir.join("b.figcraft"));
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": a.to_string_lossy()})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.saveAs", &json!({"path": b.to_string_lossy()})).unwrap();
    s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    let b_bytes = std::fs::read(&b).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    app.session.active = 0;
    app.session.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    app.save_in_background();
    // Edited and saved again in A while A's file is written, then B comes to the front.
    app.session.execute("shape.rectangle", &json!({"x": 50, "width": 10, "height": 10})).unwrap();
    app.save_in_background();
    app.session.active = 1;
    crate::control_async::finish_saves(&mut app);
    assert!(!app.session.docs[0].is_dirty(), "A's second save wrote its later edit");
    assert!(app.session.docs[1].is_dirty(), "B was never saved");
    assert_eq!(std::fs::read(&b).unwrap(), b_bytes, "B's file is untouched");
    assert_eq!(app.session.active, 1, "B stays in front");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A due auto-save held back by an edit in progress: a short gesture says nothing, one that goes
/// on says so once, and saving going on again is said too (#3925).
#[test]
fn an_auto_save_held_back_by_an_edit_in_progress_says_so() {
    let dir = std::env::temp_dir().join(format!("figcraft-auto-save-blocked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.figcraft");
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": file.to_string_lossy()})).unwrap();
    s.execute("pref.autoSave", &json!({"on": true})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let ctx = egui::Context::default();
    // The gesture's end is a change of its own: the save waits its pause, then the file is written.
    let save = |app: &mut FigApp, now: f64| {
        let due = now + crate::AUTO_SAVE_SECS;
        app.auto_save_tick(&ctx, now);
        app.auto_save_tick(&ctx, due);
        while !app.ui.auto_saving.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.auto_save_tick(&ctx, due);
        }
    };
    let toast = |app: &mut FigApp| app.ui.toast.take().map(|(t, _)| t);
    // A short gesture holds the save back a moment, silently.
    app.session.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    app.auto_save_tick(&ctx, 0.0);
    app.session.begin_interaction("Move").unwrap();
    app.auto_save_tick(&ctx, 10.0);
    app.session.commit_interaction().unwrap();
    save(&mut app, 11.0);
    assert!(!app.session.ds().unwrap().is_dirty(), "saved once the gesture ended");
    assert_eq!(toast(&mut app), None);
    // One left open holds it back: past a while the window says so, once.
    app.session.execute("shape.rectangle", &json!({"x": 50, "width": 10, "height": 10})).unwrap();
    app.auto_save_tick(&ctx, 100.0);
    app.session.begin_interaction("Move").unwrap();
    app.auto_save_tick(&ctx, 110.0);
    app.auto_save_tick(&ctx, 110.0 + crate::clock::AUTO_SAVE_BLOCKED_SECS / 2.0);
    assert_eq!(toast(&mut app), None, "not yet");
    app.auto_save_tick(&ctx, 110.0 + crate::clock::AUTO_SAVE_BLOCKED_SECS);
    assert!(toast(&mut app).is_some_and(|t| t.contains("waiting")), "said");
    app.auto_save_tick(&ctx, 110.0 + crate::clock::AUTO_SAVE_BLOCKED_SECS * 2.0);
    assert_eq!(toast(&mut app), None, "only once");
    assert!(app.session.ds().unwrap().is_dirty());
    // Once it ends, the file is saved and the window says saving goes on.
    app.session.cancel_interaction().unwrap();
    save(&mut app, 1000.0);
    assert!(toast(&mut app).is_some_and(|t| t.contains("again")), "said again");
    assert!(!app.session.ds().unwrap().is_dirty(), "saved");
    // Short gestures between edits made less than the pause apart, for longer than the warning
    // waits: none holds the save back for long, and nothing is said.
    let r = app.session.execute("shape.rectangle", &json!({"x": 100, "width": 10, "height": 10})).unwrap()["id"].clone();
    let mut now = 2000.0;
    while now < 2000.0 + 1.5 * crate::clock::AUTO_SAVE_BLOCKED_SECS {
        app.session.begin_interaction("Move").unwrap();
        app.auto_save_tick(&ctx, now);
        app.session.cancel_interaction().unwrap();
        app.session.execute("node.set", &json!({"id": r, "props": {"name": format!("{now}")}})).unwrap();
        app.auto_save_tick(&ctx, now + 0.5);
        assert_eq!(toast(&mut app), None, "at {now}");
        now += 1.0;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A client reading the file more often than the auto-save pause (an agent polling) neither keeps
/// the save waiting nor hides that an edit in progress holds it back (#3925).
#[test]
fn reads_polled_faster_than_the_auto_save_pause_hold_neither_the_save_nor_its_warning() {
    let dir = std::env::temp_dir().join(format!("figcraft-auto-save-polled-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.figcraft");
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": file.to_string_lossy()})).unwrap();
    s.execute("pref.autoSave", &json!({"on": true})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let ctx = egui::Context::default();
    let r = app.session.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap()["id"].clone();
    let step = crate::AUTO_SAVE_SECS / 3.0;
    let mut now = 0.0;
    let poll = |app: &mut FigApp, now: &mut f64, until: f64| {
        let mut said = Vec::new();
        while *now < until && app.session.ds().unwrap().is_dirty() {
            app.session.execute("node.get", &json!({"id": r})).unwrap();
            app.auto_save_tick(&ctx, *now);
            while !app.ui.auto_saving.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                app.auto_save_tick(&ctx, *now);
            }
            said.extend(app.ui.toast.take().map(|(t, _)| t));
            *now += step;
        }
        said
    };
    app.session.begin_interaction("Move").unwrap();
    let said = poll(&mut app, &mut now, crate::clock::AUTO_SAVE_BLOCKED_SECS + 1.0);
    assert!(said.iter().any(|t| t.contains("waiting")), "the held-back save is said: {said:?}");
    assert!(app.session.ds().unwrap().is_dirty());
    app.session.cancel_interaction().unwrap();
    let start = now;
    let said = poll(&mut app, &mut now, start + crate::clock::AUTO_SAVE_BLOCKED_SECS);
    assert!(!app.session.ds().unwrap().is_dirty(), "saved while the reads went on");
    assert!(now - start <= crate::AUTO_SAVE_SECS + 2.0 * step, "after the pause");
    assert!(said.iter().any(|t| t.contains("again")), "{said:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_auto_save_waits_for_an_agents_save_instead_of_racing_it() {
    let dir = std::env::temp_dir().join(format!("figcraft-auto-save-race-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.figcraft");
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": file.to_string_lossy()})).unwrap();
    s.execute("pref.autoSave", &json!({"on": true})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let ctx = egui::Context::default();
    app.session.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    // The auto-save comes due and its file is encoded.
    app.auto_save_tick(&ctx, 0.0);
    app.auto_save_tick(&ctx, 1.0e6);
    assert!(!app.ui.auto_saving.is_empty(), "an auto-save started");
    while !app.ui.auto_saving.iter().all(|(_, h)| h.is_finished()) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // An agent edits and saves while that auto-save waits to be written.
    app.session.execute("shape.rectangle", &json!({"x": 50, "width": 10, "height": 10})).unwrap();
    let (reply, rx) = channel();
    let params = json!({"command": "file.save", "params": {}});
    let r = ControlRequest { roots: None, id: json!(1), method: "engine.execute".into(), params, reply, state: Default::default() };
    assert!(crate::control_async::try_dispatch(&mut app, &ctx, r).is_none(), "saved on a worker");
    app.auto_save_tick(&ctx, 1.0e6);
    crate::control_async::finish_saves(&mut app);
    app.auto_save_tick(&ctx, 1.0e6);
    let saved = rx.recv().unwrap().result;
    assert!(saved.is_ok(), "the agent's save wasn't refused: {saved:?}");
    assert!(app.ui.toast.is_none(), "nothing failed: {:?}", app.ui.toast);
    assert!(!app.session.ds().unwrap().is_dirty(), "the later edit is saved");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_chosen_again_by_a_confined_request_keeps_its_roots() {
    let dir = std::env::temp_dir().join(format!("figcraft-save-again-roots-{}", std::process::id()));
    let (inside, outside) = (dir.join("inside"), dir.join("outside"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let file = outside.join("doc.figcraft");
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": file.to_string_lossy()})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    app.session.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    app.save_in_background();
    // Edited, then Save chosen by a request confined to `inside` while the first save is written.
    app.session.execute("shape.rectangle", &json!({"x": 50, "width": 10, "height": 10})).unwrap();
    let inside_path = inside.display().to_string();
    let roots = Arc::new(Roots::new(std::slice::from_ref(&inside_path), std::slice::from_ref(&inside_path)).unwrap());
    figcraft_engine::file_access::confined(Some(&roots), || app.save_in_background());
    crate::control_async::finish_saves(&mut app);
    assert!(app.session.ds().unwrap().is_dirty(), "the confined Save didn't write outside its roots");
    let _ = std::fs::remove_dir_all(&dir);
}
