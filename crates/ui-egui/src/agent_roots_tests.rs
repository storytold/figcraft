//! A control request carrying roots (an agent let in by the ArtCraft Launcher's switch, #2740)
//! reads and writes files only inside them, while the app itself runs without roots.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use egui::{RawInput, ViewportId, ViewportInfo};
use figcraft_engine::Session;
use figcraft_engine::file_access::Roots;
use serde_json::{Value, json};

use crate::control::{ControlReply, ControlRequest};
use crate::{FigApp, NoServices};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-roots-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn request(app: &mut FigApp, method: &str, params: Value, roots: &Arc<Roots>) -> Receiver<ControlReply> {
    let (reply, rx) = channel();
    app.control_queue.push(ControlRequest {
        roots: Some(roots.clone()),
        id: json!(1),
        method: method.into(),
        params,
        reply,
        state: Default::default(),
    });
    rx
}

/// The desktop app's logic pass for a visible main window, which answers state-only requests.
fn logic(ctx: &egui::Context, app: &mut FigApp) {
    let mut input = RawInput::default();
    input.viewports.insert(ViewportId::ROOT, ViewportInfo { minimized: Some(false), occluded: Some(false), ..Default::default() });
    let _ = ctx.run_logic(&input, |ctx| crate::control::background(app, ctx));
}

/// Run frames until `rx` has the reply.
fn answer(ctx: &egui::Context, app: &mut FigApp, rx: &Receiver<ControlReply>) -> Result<Value, String> {
    for _ in 0..20 {
        logic(ctx, app);
        app.before_input(ctx);
        let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
        out.textures_delta.clear();
        if let Ok(reply) = rx.try_recv() {
            return reply.result;
        }
    }
    panic!("no reply");
}

#[test]
fn a_request_with_roots_saves_inside_them_and_nowhere_else() {
    let inside = folder("inside");
    let outside = folder("outside");
    let roots = Arc::new(Roots::new(&[inside.display().to_string()], &[inside.display().to_string()]).unwrap());
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    assert!(app.automation_roots.is_none(), "the app itself has no roots");

    let away = outside.join("away.figcraft");
    let rx = request(&mut app, "engine.execute", json!({"command": "file.saveAs", "params": {"path": away.display().to_string()}}), &roots);
    let refused = answer(&ctx, &mut app, &rx).unwrap_err();
    assert!(refused.contains("automation path rejected"), "a path outside the roots is refused: {refused}");
    assert!(!away.exists(), "nothing written outside the roots");

    let here = inside.join("here.figcraft");
    let rx = request(&mut app, "engine.execute", json!({"command": "file.saveAs", "params": {"path": here.display().to_string()}}), &roots);
    let saved = answer(&ctx, &mut app, &rx);
    assert!(saved.is_ok(), "{saved:?}");
    assert!(here.exists(), "saved inside the roots");

    // A screenshot's file is written frames later: its path is checked as it is admitted.
    let shot = outside.join("shot.png");
    let rx = request(&mut app, "ui.screenshot", json!({"path": shot.display().to_string()}), &roots);
    let refused = answer(&ctx, &mut app, &rx).unwrap_err();
    assert!(refused.contains("automation path rejected"), "a screenshot outside the roots is refused: {refused}");
    assert!(!shot.exists());

    let _ = std::fs::remove_dir_all(&inside);
    let _ = std::fs::remove_dir_all(&outside);
}

/// One production frame of the main window with `events`, guarded as the desktop app runs it.
fn guarded_frame(ctx: &egui::Context, app: &mut FigApp, events: Vec<egui::Event>, time: f64) {
    app.clock.set_test_now(Some(time));
    let input = RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
        time: Some(time),
        events,
        ..Default::default()
    };
    app.before_input(ctx);
    let mut out = ctx.run_ui(input, |ui| crate::windows::guard(app, &ui.ctx().clone(), |app| app.ui(ui)));
    out.textures_delta.clear();
}

/// Queue a Save shortcut through `ui.input` with `roots`, and run the frames that apply it.
fn save_shortcut(ctx: &egui::Context, app: &mut FigApp, roots: Option<Arc<Roots>>, time: &mut f64) {
    let (reply, _rx) = channel();
    app.control_queue.push(ControlRequest {
        roots,
        id: json!(1),
        method: "ui.input".into(),
        params: json!({"events": [{"key": "S", "cmd": true}]}),
        reply,
        state: Default::default(),
    });
    *time += 1.0 / 60.0;
    guarded_frame(ctx, app, vec![], *time);
    let events = crate::windows::take_input(app, ViewportId::ROOT);
    assert!(!events.is_empty(), "the injected shortcut");
    *time += 1.0 / 60.0;
    guarded_frame(ctx, app, events, *time);
}

// An agent's queued Save shortcut runs in the frame that applies it, confined to the agent's roots:
// it can't overwrite the open file outside them. The same shortcut without roots saves.
#[test]
fn a_queued_shortcut_runs_confined_to_the_roots_of_the_request_that_sent_it() {
    let inside = folder("input-inside");
    let outside = folder("input-outside");
    let file = outside.join("doc.figcraft");
    let mut session = Session::new();
    session.execute("file.saveAs", &json!({"path": file.display().to_string()})).unwrap();
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(session, Box::new(NoServices));
    let mut time = 0.0;
    for _ in 0..3 {
        time += 1.0 / 60.0;
        guarded_frame(&ctx, &mut app, vec![], time);
    }
    let roots = Arc::new(Roots::new(&[inside.display().to_string()], &[inside.display().to_string()]).unwrap());

    let saved = std::fs::read(&file).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
    save_shortcut(&ctx, &mut app, Some(roots), &mut time);
    settle(&ctx, &mut app, &mut time);
    assert_eq!(std::fs::read(&file).unwrap(), saved, "an agent's shortcut doesn't write outside its roots");
    assert!(app.applied_roots.is_none(), "the roots end with the frame that applied the batch");

    save_shortcut(&ctx, &mut app, None, &mut time);
    settle(&ctx, &mut app, &mut time);
    assert_ne!(std::fs::read(&file).unwrap(), saved, "the same shortcut without roots saves");

    let _ = std::fs::remove_dir_all(&inside);
    let _ = std::fs::remove_dir_all(&outside);
}

/// Run guarded frames until no save is writing in the background: Save writes on a worker thread
/// and commits on a later frame.
fn settle(ctx: &egui::Context, app: &mut FigApp, time: &mut f64) {
    let start = std::time::Instant::now();
    while app.async_control.has_in_flight() {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the background save ends");
        *time += 1.0 / 60.0;
        guarded_frame(ctx, app, vec![], *time);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// An app whose open file was saved to `file`, after three guarded frames.
fn app_with_file(ctx: &egui::Context, file: &std::path::Path, time: &mut f64) -> FigApp {
    let mut session = Session::new();
    session.execute("file.saveAs", &json!({"path": file.display().to_string()})).unwrap();
    let mut app = FigApp::new(session, Box::new(NoServices));
    for _ in 0..3 {
        *time += 1.0 / 60.0;
        guarded_frame(ctx, &mut app, vec![], *time);
    }
    app
}

// A save an agent's chord deferred until a panel field commits runs a frame later, still inside
// the agent's roots. Without roots the same deferred save writes.
#[test]
fn a_deferred_field_save_keeps_the_roots_of_the_input_that_pressed_it() {
    let inside = folder("field-inside");
    let outside = folder("field-outside");
    let file = outside.join("doc.figcraft");
    let ctx = crate::framework::headless_context();
    let mut time = 0.0;
    let mut app = app_with_file(&ctx, &file, &mut time);
    let roots = Arc::new(Roots::new(&[inside.display().to_string()], &[inside.display().to_string()]).unwrap());
    let saved = std::fs::read(&file).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
    let document = app.session.ds().unwrap().uid;

    app.ui.after_field = Some(crate::shortcuts::AfterFieldSave::deferred("file.save", document, 0, Some(roots)));
    time += 1.0 / 60.0;
    guarded_frame(&ctx, &mut app, vec![], time);
    assert!(app.ui.after_field.is_none(), "the deferred save ran");
    settle(&ctx, &mut app, &mut time);
    assert_eq!(std::fs::read(&file).unwrap(), saved, "it didn't write outside the agent's roots");

    app.ui.after_field = Some(crate::shortcuts::AfterFieldSave::deferred("file.save", document, 0, None));
    time += 1.0 / 60.0;
    guarded_frame(&ctx, &mut app, vec![], time);
    settle(&ctx, &mut app, &mut time);
    assert_ne!(std::fs::read(&file).unwrap(), saved, "without roots the deferred save writes");

    let _ = std::fs::remove_dir_all(&inside);
    let _ = std::fs::remove_dir_all(&outside);
}

// Each window's queued batch keeps its own roots: another window drawing first neither takes the
// agent's roots nor leaves the agent's batch without them.
#[test]
fn a_windows_queued_input_keeps_its_own_roots() {
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    let mut time = 0.0;
    for _ in 0..3 {
        time += 1.0 / 60.0;
        guarded_frame(&ctx, &mut app, vec![], time);
    }
    ctx.set_embed_viewports(false);
    let other = crate::windows::open(&mut app, &ctx, None, None, None).unwrap();
    time += 1.0 / 60.0;
    guarded_frame(&ctx, &mut app, vec![], time);
    let dir = folder("windows");
    let roots = Arc::new(Roots::new(&[dir.display().to_string()], &[dir.display().to_string()]).unwrap());
    // The main window's batch, queued by an agent; the other window's, by a client without roots.
    assert!(app.push_control_input(vec![egui::Event::Text("a".into())]));
    app.control_input_roots = Some(roots);
    crate::windows::as_window(&mut app, other, |app| assert!(app.push_control_input(vec![egui::Event::Text("b".into())])));

    let theirs = crate::windows::take_input(&mut app, crate::windows::viewport(other));
    assert!(!theirs.is_empty(), "the other window's batch");
    assert!(app.applied_roots.is_none(), "the other window's frame doesn't take the agent's roots");
    app.applied_frame = None;
    let ours = crate::windows::take_input(&mut app, ViewportId::ROOT);
    assert!(!ours.is_empty(), "the agent's batch");
    assert!(app.applied_roots.is_some(), "the agent's batch keeps its roots");
    app.applied_frame = None;

    // The other way round: the agent queues in the other window, which keeps its roots in its pane.
    let roots = app.applied_roots.take();
    crate::windows::as_window(&mut app, other, |app| {
        assert!(app.push_control_input(vec![egui::Event::Text("c".into())]));
        app.control_input_roots = roots;
    });
    assert!(app.push_control_input(vec![egui::Event::Text("d".into())]));
    let ours = crate::windows::take_input(&mut app, ViewportId::ROOT);
    assert!(!ours.is_empty());
    assert!(app.applied_roots.is_none(), "the main window's batch has no roots");
    app.applied_frame = None;
    let theirs = crate::windows::take_input(&mut app, crate::windows::viewport(other));
    assert!(!theirs.is_empty());
    assert!(app.applied_roots.is_some(), "the other window's agent batch keeps its roots");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A control Save As to the file a background Save is still writing waits in the control queue
/// for it, then writes: the newest snapshot is the one left on disk.
#[test]
fn a_queued_control_save_as_lands_after_a_background_save() {
    let dir = folder("queued-save-as");
    let roots = Arc::new(Roots::new(&[dir.display().to_string()], &[dir.display().to_string()]).unwrap());
    let file = dir.join("doc.figcraft");
    let ctx = crate::framework::headless_context();
    let mut time = 0.0;
    let mut app = app_with_file(&ctx, &file, &mut time);
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    // The background Save stays in flight until released, so the Save As surely meets it.
    let release = crate::control_async::hold_next_write(&mut app);
    app.save();
    assert!(app.async_control.writing(), "the Save writes in the background");
    app.session.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    let before = std::fs::read(&file).unwrap();
    let rx = request(&mut app, "engine.execute", json!({"command": "file.saveAs", "params": {"path": file.display().to_string()}}), &roots);
    for _ in 0..5 {
        logic(&ctx, &mut app);
        app.before_input(&ctx);
        let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
        out.textures_delta.clear();
    }
    assert!(rx.try_recv().is_err(), "the Save As waits in the queue while the Save writes");
    assert_eq!(std::fs::read(&file).unwrap(), before, "nothing was written meanwhile");
    release.send(()).unwrap();
    let start = std::time::Instant::now();
    let reply = loop {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the Save As is answered");
        logic(&ctx, &mut app);
        app.before_input(&ctx);
        let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
        out.textures_delta.clear();
        if let Ok(reply) = rx.try_recv() {
            break reply.result;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert!(reply.is_ok(), "{reply:?}");
    assert!(!app.async_control.has_in_flight(), "the background Save committed before the Save As ran");
    let mut reopened = Session::empty();
    reopened.execute("file.open", &json!({"path": file.display().to_string()})).unwrap();
    let ds = reopened.ds().unwrap();
    assert_eq!(ds.doc.get(ds.page).unwrap().children.len(), 2, "the file holds the newest snapshot");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run frames, as the desktop app does, until `rx` has the reply (background workers answer on
/// a later frame).
fn reply_of(ctx: &egui::Context, app: &mut FigApp, rx: &Receiver<ControlReply>) -> Result<Value, String> {
    let start = std::time::Instant::now();
    loop {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the request is answered");
        logic(ctx, app);
        app.before_input(ctx);
        let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
        out.textures_delta.clear();
        if let Ok(reply) = rx.try_recv() {
            return reply.result;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The pixel width of a PNG answered as base64 `data`.
fn png_width(reply: &Value) -> u32 {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(reply["data"].as_str().unwrap()).unwrap();
    u32::from_be_bytes(bytes[16..20].try_into().unwrap())
}

/// An agent's `ui.render` renders on a worker: without ids it renders the selection (else the
/// page), as the synchronous path does; a missing layer is an error; a path writes inside the roots.
#[test]
fn an_agent_render_runs_in_the_background_and_renders_the_selection() {
    let dir = folder("render-async");
    let roots = Arc::new(Roots::new(&[dir.display().to_string()], &[dir.display().to_string()]).unwrap());
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    let small = app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 20, "height": 20})).unwrap();
    let small = small["id"].clone();
    app.session.execute("select.set", &json!({"ids": [small]})).unwrap();

    let rx = request(&mut app, "ui.render", json!({}), &roots);
    let selection = reply_of(&ctx, &mut app, &rx).unwrap();
    app.session.execute("select.set", &json!({"ids": []})).unwrap();
    let rx = request(&mut app, "ui.render", json!({}), &roots);
    let page = reply_of(&ctx, &mut app, &rx).unwrap();
    assert!(png_width(&selection) < png_width(&page), "the selection alone is narrower than the page");

    let rx = request(&mut app, "ui.render", json!({"ids": ["999:999"]}), &roots);
    assert!(reply_of(&ctx, &mut app, &rx).is_err(), "a missing layer is an error");

    let shot = dir.join("render.png");
    let rx = request(&mut app, "ui.render", json!({"path": shot.display().to_string()}), &roots);
    assert!(reply_of(&ctx, &mut app, &rx).is_ok());
    assert!(shot.exists(), "the render is written inside the roots");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent's `file.save` writes on a worker and commits on a later frame: the reply comes once
/// the file is on disk and the tab is saved.
#[test]
fn an_agent_file_save_runs_in_the_background_and_commits() {
    let dir = folder("save-async");
    let roots = Arc::new(Roots::new(&[dir.display().to_string()], &[dir.display().to_string()]).unwrap());
    let file = dir.join("doc.figcraft");
    let ctx = crate::framework::headless_context();
    let mut time = 0.0;
    let mut app = app_with_file(&ctx, &file, &mut time);
    let before = std::fs::read(&file).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    assert!(app.session.ds().unwrap().is_dirty());
    let rx = request(&mut app, "engine.execute", json!({"command": "file.save", "params": {}}), &roots);
    assert!(reply_of(&ctx, &mut app, &rx).is_ok());
    assert!(!app.session.ds().unwrap().is_dirty(), "the tab is saved once the reply comes");
    assert_ne!(std::fs::read(&file).unwrap(), before, "the edit is on disk");
    let _ = std::fs::remove_dir_all(&dir);
}
