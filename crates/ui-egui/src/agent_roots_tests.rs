//! A control request carrying roots (an agent let in by the ArtCraft Launcher's switch, #2740)
//! reads and writes files only inside them, while the app itself runs without roots.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::task::Poll;

use egui::{RawInput, ViewportId, ViewportInfo};
use figcraft_engine::Session;
use figcraft_engine::file_access::Roots;
use serde_json::{Value, json};

use crate::control::{ControlReply, ControlRequest};
use crate::{DialogFuture, FigApp, NoServices, Services};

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
fn guarded_frame(ctx: &egui::Context, app: &mut FigApp, events: Vec<egui::Event>, time: f64) -> egui::FullOutput {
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
    out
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
    // Save writes on another thread: wait for it as the frames that follow would.
    crate::control_async::finish_saves(app);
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
    crate::control_async::finish_saves(&mut app);
    assert!(app.ui.after_field.is_none(), "the deferred save ran");
    assert_eq!(std::fs::read(&file).unwrap(), saved, "it didn't write outside the agent's roots");

    app.ui.after_field = Some(crate::shortcuts::AfterFieldSave::deferred("file.save", document, 0, None));
    time += 1.0 / 60.0;
    guarded_frame(&ctx, &mut app, vec![], time);
    crate::control_async::finish_saves(&mut app);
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

// An agent never grants or keeps its own permission: a request over the agent link (with the agent
// folders) or the `--control`/`--attach` channel (no roots) that tries to let agents in or move the
// port is refused, and the person's settings stay as they were.
#[test]
fn no_control_request_can_let_agents_in() {
    let agent = Arc::new(Roots::none());
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    let before = (app.session.prefs.connect_agents, app.session.prefs.agents.clone());
    let grant = json!({"command": "pref.agents", "params": {"connectAgents": true, "controlPort": 7979}});
    for roots in [Some(agent), None] {
        let (reply, rx) = channel();
        app.control_queue.push(ControlRequest {
            roots: roots.clone(),
            id: json!(1),
            method: "engine.execute".into(),
            params: grant.clone(),
            reply,
            state: Default::default(),
        });
        let refused = answer(&ctx, &mut app, &rx).unwrap_err();
        assert!(refused.contains("the person sets them"), "{refused}");
        assert_eq!((app.session.prefs.connect_agents, app.session.prefs.agents.clone()), before, "unchanged (roots: {})", roots.is_some());
    }
    // The person's own change, outside any request, is kept.
    assert!(app.session.execute("pref.agents", &json!({"connectAgents": true})).is_ok());
    assert_eq!(app.session.prefs.connect_agents, Some(true));
}

// Simulated input is no way in either: a click sent with `ui.input` over the agent link (with the
// agent folders) or `--control`/`--attach` (no roots) on *Let AI agents use this window* leaves it
// unticked. The same click from the person's own pointer ticks it.
#[test]
fn a_simulated_click_cannot_tick_the_consent() {
    use egui::accesskit::Role;
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    let switch = craft_automation::agents::AgentSwitch::fixed(false, false);
    app.agents = Some(crate::agents::Agents::new(None, "FigCraft test".into(), switch, Box::new(|_, _| None)));
    app.ui.preferences = true;
    app.ui.agent_settings = true;
    ctx.enable_accesskit();
    let mut time = 0.0;
    let mut frame = |app: &mut FigApp, events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        app.clock.set_test_now(Some(time));
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        app.before_input(&ctx);
        let mut out = ctx.run_ui(input, |ui| crate::windows::guard(app, &ui.ctx().clone(), |app| app.ui(ui)));
        out.textures_delta.clear();
        out
    };
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let nodes = frame(&mut app, vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes
        .iter()
        .find(|(_, n)| n.role() == Role::CheckBox && n.label().is_some_and(|l| l.starts_with("Let AI agents use this window")))
        .and_then(|(_, n)| n.bounds())
        .expect("the consent checkbox");
    let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    let agent = Arc::new(Roots::none());
    for roots in [Some(agent), None] {
        let (reply, _rx) = channel();
        let events = json!({"events": [{"down": [x, y]}, {"up": [x, y]}]});
        app.control_queue.push(ControlRequest {
            roots: roots.clone(),
            id: json!(1),
            method: "ui.input".into(),
            params: events,
            reply,
            state: Default::default(),
        });
        frame(&mut app, vec![]);
        let events = crate::windows::take_input(&mut app, ViewportId::ROOT);
        assert!(!events.is_empty(), "the simulated click");
        frame(&mut app, events);
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        assert_eq!(app.session.prefs.connect_agents, None, "a simulated click lets no agent in (roots: {})", roots.is_some());
    }
    let p = egui::pos2(x as f32, y as f32);
    let button = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut app, vec![egui::Event::PointerMoved(p), button(true), button(false)]);
    frame(&mut app, vec![]);
    assert_eq!(app.session.prefs.connect_agents, Some(true), "the person's own click ticks it");
    // A window started with automation roots confines the person's own frames too, but they stay
    // the person's: the same click unticks it there.
    app.automation_roots = Some(Arc::new(Roots::none()));
    frame(&mut app, vec![egui::Event::PointerMoved(p), button(true), button(false)]);
    frame(&mut app, vec![]);
    assert_eq!(app.session.prefs.connect_agents, Some(false), "the person's click in a window started with roots");
}

/// Folder dialogs that stay open until `answer` holds a folder; `opened` counts them.
#[derive(Clone, Default)]
struct SlowFolderDialogs {
    opened: Rc<Cell<usize>>,
    answer: Rc<RefCell<Option<PathBuf>>>,
}

impl Services for SlowFolderDialogs {
    fn pick_folder(&mut self, _title: &str) -> DialogFuture {
        self.opened.set(self.opened.get() + 1);
        let answer = Rc::clone(&self.answer);
        Box::pin(std::future::poll_fn(move |_| answer.borrow_mut().take().map_or(Poll::Pending, |folder| Poll::Ready(Some(folder)))))
    }
}

// Nor can it pick an agent folder: the dialog may answer long after the simulated click's frames, in
// a frame that is the person's own, so a click sent with `ui.input` on Browse… opens none. The
// person's own click does, and the folder is kept however late the answer comes.
#[test]
fn a_simulated_click_cannot_browse_for_an_agent_folder() {
    use egui::accesskit::Role;
    let ctx = crate::framework::headless_context();
    let dialogs = SlowFolderDialogs::default();
    let mut app = FigApp::new(Session::new(), Box::new(dialogs.clone()));
    let switch = craft_automation::agents::AgentSwitch::fixed(true, false);
    app.agents = Some(crate::agents::Agents::new(None, "FigCraft test".into(), switch, Box::new(|_, _| None)));
    app.ui.preferences = true;
    app.ui.agent_settings = true;
    ctx.enable_accesskit();
    let mut time = 0.0;
    let mut frames = |app: &mut FigApp, events: Vec<egui::Event>, more: usize| {
        time += 1.0 / 60.0;
        let mut out = guarded_frame(&ctx, app, events, time);
        for _ in 0..more {
            time += 1.0 / 60.0;
            out = guarded_frame(&ctx, app, vec![], time);
        }
        out
    };
    let nodes = frames(&mut app, vec![], 5).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    // Open from comes first, save to second.
    let mut browse: Vec<_> = nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Browse…")))
        .filter_map(|(_, n)| n.bounds())
        .map(|b| egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .collect();
    browse.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(browse.len(), 2, "a Browse… beside each folder");
    let folders = |app: &FigApp| (app.session.prefs.agents.read_root.clone(), app.session.prefs.agents.write_root.clone());

    for roots in [Some(Arc::new(Roots::none())), None] {
        for at in &browse {
            let (reply, _rx) = channel();
            app.control_queue.push(ControlRequest {
                roots: roots.clone(),
                id: json!(1),
                method: "ui.input".into(),
                params: json!({"events": [{"down": [at.x, at.y]}, {"up": [at.x, at.y]}]}),
                reply,
                state: Default::default(),
            });
            frames(&mut app, vec![], 1);
            let events = crate::windows::take_input(&mut app, ViewportId::ROOT);
            assert!(!events.is_empty(), "the simulated click");
            app.ui.last_error = None;
            frames(&mut app, events, 5);
            *dialogs.answer.borrow_mut() = Some("/agent".into());
            frames(&mut app, vec![], 5);
            assert_eq!(folders(&app), Default::default(), "a simulated click picks no folder (roots: {})", roots.is_some());
            assert_eq!(dialogs.opened.get(), 0, "nor opens a dialog");
            assert!(app.ui.last_error.is_some(), "and is told so");
        }
    }

    *dialogs.answer.borrow_mut() = None;
    for (at, folder) in browse.iter().zip(["/work/in", "/work/out"]) {
        for pressed in [true, false] {
            let button = egui::Event::PointerButton { pos: *at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frames(&mut app, vec![egui::Event::PointerMoved(*at), button], 1);
        }
        frames(&mut app, vec![], 5);
        *dialogs.answer.borrow_mut() = Some(folder.into());
        frames(&mut app, vec![], 5);
    }
    assert_eq!(folders(&app), ("/work/in".into(), "/work/out".into()), "the person's own picks are kept");
}

// The frames that may still finish a simulated click are the frames of the window it was sent
// to: another window's frames don't end them early, and a simulated click in another window
// doesn't replace them.
#[test]
fn another_windows_frames_leave_a_simulated_clicks_frames() {
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    let other = crate::windows::viewport(7);
    app.synthetic_tails = vec![(other, 2)];
    for i in 1..=4 {
        guarded_frame(&ctx, &mut app, vec![], f64::from(i) / 60.0);
    }
    assert!(app.synthetic_tails.iter().any(|(viewport, _)| *viewport == other), "still counted for the other window");

    // A simulated click in this window starts its own frames, next to the other window's.
    let p = egui::pos2(5.0, 5.0);
    let button = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    app.applied_frame = Some(ctx.viewport_id());
    app.applied_input = Some(vec![button(true), button(false)]);
    app.end_input_frame(&ctx);
    let tails: Vec<_> = app.synthetic_tails.iter().map(|(viewport, _)| *viewport).collect();
    assert!(tails.contains(&other) && tails.contains(&ctx.viewport_id()), "both windows' clicks still count: {tails:?}");
}

/// What the Agent tab's own agent gets for `method`: its call crosses the bridge and runs through
/// the window's frames, as a command-line agent's or an API connection's does.
fn in_app_call(ctx: &egui::Context, app: &mut FigApp, method: &'static str, params: Value) -> Result<Value, String> {
    let (bridge, remote) = figcraft_agent::bridge::pair("Test Agent", Arc::new(|| {}));
    app.chat.bridge = Some(bridge);
    let agent = std::thread::spawn(move || remote.request(method, params));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !agent.is_finished() && std::time::Instant::now() < deadline {
        logic(ctx, app);
        app.before_input(ctx);
        let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
        out.textures_delta.clear();
        app.chat.pump();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    app.chat.bridge = None;
    agent.join().expect("the agent thread")
}

// A window opened normally has no automation roots: the Agent tab's agent still saves only inside
// the agent folders (#3866).
#[test]
fn the_in_app_agent_saves_inside_the_agent_folders_and_nowhere_else() {
    let inside = folder("in-app-inside");
    let outside = folder("in-app-outside");
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::new(), Box::new(NoServices));
    app.session.prefs.agents.read_root = inside.display().to_string();
    app.session.prefs.agents.write_root = inside.display().to_string();
    assert!(app.automation_roots.is_none(), "the app itself has no roots");

    let away = outside.join("away.figcraft");
    let params = json!({"command": "file.saveAs", "params": {"path": away.display().to_string()}});
    let refused = in_app_call(&ctx, &mut app, "engine.execute", params).unwrap_err();
    assert!(refused.contains("automation path rejected"), "a path outside the agent folders is refused: {refused}");
    assert!(!away.exists(), "nothing written outside the agent folders");

    let here = inside.join("here.figcraft");
    let params = json!({"command": "file.saveAs", "params": {"path": here.display().to_string()}});
    let saved = in_app_call(&ctx, &mut app, "engine.execute", params);
    assert!(saved.is_ok(), "{saved:?}");
    assert!(here.exists(), "saved inside the agent folders");

    let _ = std::fs::remove_dir_all(&inside);
    let _ = std::fs::remove_dir_all(&outside);
}
