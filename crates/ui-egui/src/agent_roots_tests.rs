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
    assert_eq!(std::fs::read(&file).unwrap(), saved, "an agent's shortcut doesn't write outside its roots");
    assert!(app.applied_roots.is_none(), "the roots end with the frame that applied the batch");

    save_shortcut(&ctx, &mut app, None, &mut time);
    assert_ne!(std::fs::read(&file).unwrap(), saved, "the same shortcut without roots saves");

    let _ = std::fs::remove_dir_all(&inside);
    let _ = std::fs::remove_dir_all(&outside);
}
