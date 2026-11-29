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
