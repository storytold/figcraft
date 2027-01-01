//! Several windows: a window holds its own tabs; closing it closes its files, asking first when
//! one has unsaved changes, and the main window takes over another window instead of quitting.

use std::sync::mpsc::{Receiver, channel};

use egui::{RawInput, ViewportEvent, ViewportId, ViewportInfo};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::control::{ControlReply, ControlRequest};
use crate::{FigApp, NoServices};

mod branch_close;

/// One main-window frame, as the desktop app runs it; `close` asks the window to close. Returns
/// the commands the frame sent the main window.
fn frame(ctx: &egui::Context, app: &mut FigApp, close: bool) -> Vec<egui::ViewportCommand> {
    let mut input = RawInput::default();
    if close {
        input.viewports.insert(ViewportId::ROOT, ViewportInfo { events: vec![ViewportEvent::Close], ..Default::default() });
    }
    app.before_input(ctx);
    let mut out = ctx.run_ui(input, |ui| {
        app.close_path(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
    out.viewport_output.remove(&ViewportId::ROOT).map(|v| v.commands).unwrap_or_default()
}

/// A control request queued for the UI, and where its reply arrives.
fn request(app: &mut FigApp, method: &str, params: Value) -> Receiver<ControlReply> {
    let (reply, rx) = channel();
    app.control_queue.push(ControlRequest { roots: None, id: json!(1), method: method.into(), params, reply, state: Default::default() });
    rx
}

/// The desktop app's logic as eframe runs it for the main window, with each window's visibility
/// (`hidden`: minimised or covered). While the main window is hidden too this is all that runs.
fn logic(ctx: &egui::Context, app: &mut FigApp, hidden: &[ViewportId]) {
    let mut input = RawInput::default();
    for id in std::iter::once(ViewportId::ROOT).chain(app.windows.list.iter().map(|w| crate::windows::viewport(w.id))) {
        input.viewports.insert(id, ViewportInfo { minimized: Some(false), occluded: Some(hidden.contains(&id)), ..Default::default() });
    }
    let _ = ctx.run_logic(&input, |ctx| crate::control::background(app, ctx));
}

fn names(app: &FigApp) -> Vec<String> {
    app.session.docs.iter().map(|d| d.doc.name.clone()).collect()
}

/// Asserts closing a window in the presenter shows the unsaved-changes dialog and does not
/// dismiss the preview.
#[test]
fn closing_a_window_in_the_presenter_shows_the_unsaved_changes_dialog() {
    let mut session = Session::new();
    let frame_id = session.execute("node.create", &json!({"type": "frame", "width": 402, "height": 874})).unwrap()["id"].clone();
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(session, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    app.session.execute("proto.present", &json!({"start": frame_id})).unwrap();
    app.handle_ui_requests();
    frame(&ctx, &mut app, false);
    assert!(app.ui.present.is_some());

    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close);
    assert!(ctx.memory(|memory| memory.area_rect(egui::Id::unique(Some(crate::i18n::tr("Unsaved changes")))).is_some()), "dialog must be on screen");
    frame(&ctx, &mut app, false);
    assert!(app.ui.present.is_some(), "asking to close does not dismiss the preview");
}

#[test]
fn windows_hold_tabs_and_close_with_their_files() {
    let mut s = Session::empty();
    for n in ["A", "B", "C"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    // As eframe does where windows are native.
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    let list = crate::windows::list(&app);
    assert_eq!(list[0]["files"], json!(["B", "C"]));
    assert_eq!(list[1]["files"], json!(["A"]));
    assert_eq!(list[1]["id"], json!(w));
    assert!(app.session.ds().unwrap().doc.name != "A", "the main window shows its own files");
    assert!(crate::control::handle(&mut app, &ctx, "window.focus", &json!({"id": 99})).is_err());

    // Unsaved changes: the window stays and asks.
    let b = app.session.docs.iter().position(|d| d.doc.name == "B").unwrap();
    app.session.execute("doc.switch", &json!({"index": b})).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close);
    assert_eq!(names(&app), ["A", "B", "C"]);

    // Saved (here: discarded) files close with the main window, which takes over the other one.
    app.ui.confirm_close = false;
    let b = app.session.docs.iter().position(|d| d.doc.name == "B").unwrap();
    app.session.execute("file.close", &json!({"index": b, "force": true})).unwrap();
    frame(&ctx, &mut app, true);
    frame(&ctx, &mut app, false);
    assert_eq!(names(&app), ["A"]);
    assert!(app.windows.list.is_empty());
    assert!(!app.ui.quit, "the app keeps running");
    assert_eq!(app.session.ds().unwrap().doc.name, "A");
}

/// The viewport builder one main-window frame gives window `id`.
fn builder_of(ctx: &egui::Context, app: &mut FigApp, id: u64) -> egui::ViewportBuilder {
    app.before_input(ctx);
    let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
    out.textures_delta.clear();
    out.viewport_output.remove(&crate::windows::viewport(id)).expect("the window is shown").builder
}

/// Asserts another window opens where it is placed and then is never moved or resized by the app
/// as the person moves it: the place it reports, a frame late and in the points of the screen it
/// was on, used to go back to it as a move, which fought a drag and, between screens of different
/// scales, threw the window back across (#1318).
#[test]
fn another_window_moved_by_the_person_gets_no_move_or_resize_back() {
    use egui::{ViewportCommand, pos2, vec2};
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let a = app.session.docs[0].uid;
    let at = crate::restore::Geometry {
        pos: Some(pos2(300.0, 200.0)),
        size: vec2(1000.0, 700.0),
        maximized: false,
        fullscreen: false,
        ..Default::default()
    };
    let w = crate::windows::push(&mut app, crate::UiState::default(), at);
    crate::windows::take_tabs(&mut app, w, &[a], Some(a));
    let opened = builder_of(&ctx, &mut app, w);
    assert_eq!((opened.position, opened.inner_size), (at.pos, Some(at.size)), "it opens where it was placed");

    // The person drags it onto another screen, resizes it and maximizes it; the window reports it.
    let moved = crate::restore::Geometry {
        pos: Some(pos2(-1500.0, 400.0)),
        size: vec2(1200.0, 800.0),
        maximized: true,
        fullscreen: false,
        ..Default::default()
    };
    app.windows.list.iter_mut().find(|x| x.id == w).unwrap().geo = moved;
    for _ in 0..2 {
        // As eframe does: the change from the window's current builder is what it sends the window.
        let (sent, recreate) = opened.clone().patch(builder_of(&ctx, &mut app, w));
        let moves = sent.iter().filter(|c| {
            matches!(
                c,
                ViewportCommand::OuterPosition(_) | ViewportCommand::InnerSize(_) | ViewportCommand::Maximized(_) | ViewportCommand::Fullscreen(_)
            )
        });
        assert_eq!(moves.count(), 0, "no move or resize back: {sent:?}");
        assert!(!recreate);
    }
    // Where it is now is still what the session keeps.
    let rect = crate::windows::list(&app).as_array().unwrap().iter().find(|x| x["id"] == json!(w)).unwrap()["rect"].clone();
    assert_eq!(rect, json!([-1500.0, 400.0, 1200.0, 800.0]));
}

/// Asserts a hidden other window answers edits and inspection in its own file while the main
/// window keeps its file, and a capture parks with a deadline and times out once.
#[test]
fn another_hidden_window_answers_requests_that_need_no_frame_in_its_own_file() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    let other = crate::windows::viewport(w);
    let rect = |size: u32| json!({"window": w, "command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": size, "height": size}});
    let dirty = |app: &FigApp, name: &str| app.session.docs.iter().find(|d| d.doc.name == name).unwrap().is_dirty();

    // The main window is on screen, the other one covered: the request to it is answered in its
    // file (A), and the main window keeps showing its own (B).
    let edit = request(&mut app, "engine.execute", rect(10));
    logic(&ctx, &mut app, &[other]);
    assert!(edit.try_recv().expect("answered without the other window's frame").result.is_ok());
    assert!(dirty(&app, "A") && !dirty(&app, "B"), "in the other window's file");
    assert_eq!(app.session.ds().unwrap().doc.name, "B");
    assert_eq!(app.windows.current, 0);

    // Both hidden: still answered, and inspection sees the other window's file.
    let inspect = request(&mut app, "document.inspect", json!({"window": w, "depth": 0}));
    logic(&ctx, &mut app, &[ViewportId::ROOT, other]);
    assert_eq!(inspect.try_recv().expect("answered").result.unwrap()["name"], json!("A"));
    assert_eq!(app.session.ds().unwrap().doc.name, "B");

    // A capture that needs a frame is admitted and asks the hidden window to paint, rather than
    // failing at once; only its deadline expires it (once).
    // Model a request admitted long after startup, without waiting in real time.
    app.clock.set_test_now(Some(120.0));
    let shot = request(&mut app, "ui.screenshot", json!({"window": w, "path": "unused.png"}));
    let unknown = request(&mut app, "window.list", json!({"window": 99}));
    logic(&ctx, &mut app, &[ViewportId::ROOT, other]);
    assert!(shot.try_recv().is_err(), "waits for a forced hidden paint");
    assert_eq!(app.capture.shots.len(), 1, "one admitted capture");
    assert!(unknown.try_recv().expect("answered").result.unwrap_err().contains("no window 99"));
    assert!(app.control_queue.is_empty());
    // The whole request lifetime is over: one timeout reply, and nothing retained.
    app.clock.set_test_now(Some(app.clock.now() + crate::control::SHOT_TIMEOUT + 1.0));
    logic(&ctx, &mut app, &[ViewportId::ROOT, other]);
    assert!(shot.try_recv().expect("answered").result.unwrap_err().contains("didn't deliver a screenshot"));
    assert!(app.capture.shots.is_empty(), "released after its deadline");
    app.clock.set_test_now(None);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_agent_edit_is_checked_against_the_mode_of_the_window_it_runs_in() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    let other = crate::windows::viewport(w);
    let dirty = |app: &FigApp, name: &str| app.session.docs.iter().find(|d| d.doc.name == name).unwrap().is_dirty();
    let set_mode = |app: &mut FigApp, inspect: bool| {
        crate::windows::as_window(app, w, |app| app.ui.right_tab = if inspect { crate::RightTab::Inspect } else { crate::RightTab::Design });
    };
    // An agent edit, as the Agent tab queues it: `turn` is whether its turn was sent in Developer Mode.
    let edit = |window: u64, turn: bool| json!({"window": window, "command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}, crate::chat::READ_ONLY_MARK: turn});

    // Queued while the other window designs, run after it switched to Developer Mode: refused there.
    set_mode(&mut app, false);
    let queued = request(&mut app, "engine.execute", edit(w, false));
    set_mode(&mut app, true);
    logic(&ctx, &mut app, &[other]);
    assert!(queued.try_recv().expect("answered").result.unwrap_err().contains("Developer Mode only inspects"));
    assert!(!dirty(&app, "A"), "nothing changed in the other window's file");

    // The main window still designs: the same edit, run in its next frame, changes its file.
    assert!(!crate::chat::developer_mode(&app));
    let main = request(&mut app, "engine.execute", edit(0, false));
    logic(&ctx, &mut app, &[other]);
    frame(&ctx, &mut app, false);
    assert!(main.try_recv().expect("answered").result.is_ok());
    assert!(dirty(&app, "B"));

    // A turn sent in Developer Mode stays read-only in a window that designs.
    set_mode(&mut app, false);
    let read_only = request(&mut app, "engine.execute", edit(w, true));
    logic(&ctx, &mut app, &[other]);
    assert!(read_only.try_recv().expect("answered").result.is_err());
    assert!(!dirty(&app, "A"));
    // And a read runs in Developer Mode.
    set_mode(&mut app, true);
    let read = request(&mut app, "document.inspect", json!({"window": w, "depth": 0, crate::chat::READ_ONLY_MARK: true}));
    logic(&ctx, &mut app, &[other]);
    assert_eq!(read.try_recv().expect("answered").result.unwrap()["name"], json!("A"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_agent_save_queued_in_design_writes_nothing_once_its_window_is_in_developer_mode() {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-save-mode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.figcraft");
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": file.to_string_lossy()})).unwrap();
    let saved = std::fs::read(&file).unwrap();
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    app.session.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();

    // Queued while the window designs; it switches to Developer Mode before its frame runs it.
    let save = request(&mut app, "engine.execute", json!({"window": 0, "command": "file.save", "params": {}, crate::chat::READ_ONLY_MARK: false}));
    app.ui.right_tab = crate::RightTab::Inspect;
    logic(&ctx, &mut app, &[]);
    frame(&ctx, &mut app, false);
    crate::control_async::finish_saves(&mut app);
    assert!(save.try_recv().expect("answered").result.unwrap_err().contains("Developer Mode only inspects"));
    assert!(app.session.ds().unwrap().is_dirty(), "not saved");
    assert_eq!(std::fs::read(&file).unwrap(), saved, "the file is untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_agents_calls_follow_the_mode_of_the_window_its_turn_works_in_not_the_main_one() {
    use std::time::{Duration, Instant};
    for main_inspects in [true, false] {
        let mut s = Session::empty();
        for n in ["A", "B"] {
            s.execute("file.new", &json!({"name": n})).unwrap();
        }
        let ctx = crate::framework::headless_context();
        ctx.set_embed_viewports(false);
        let mut app = FigApp::new(s, Box::new(NoServices));
        frame(&ctx, &mut app, false);
        let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
        frame(&ctx, &mut app, false);
        let other = crate::windows::viewport(w);
        let tab = |inspect: bool| if inspect { crate::RightTab::Inspect } else { crate::RightTab::Design };
        app.ui.right_tab = tab(main_inspects);
        crate::windows::as_window(&mut app, w, |app| app.ui.right_tab = tab(!main_inspects));
        // A turn sent from the other window, in its mode then (Design or not), working there.
        let (bridge, remote) = figcraft_agent::bridge::pair("Test Agent", std::sync::Arc::new(|| {}));
        app.chat.bridge = Some(bridge);
        app.chat.running = true;
        app.chat.window = Some(w);
        let agent = std::thread::spawn(move || {
            remote.request("engine.execute", json!({"command": "shape.rectangle", "params": {"width": 10, "height": 10}}))
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !agent.is_finished() && Instant::now() < deadline {
            logic(&ctx, &mut app, &[other]);
            std::thread::sleep(Duration::from_millis(2));
        }
        let answer = agent.join().expect("the agent thread");
        let a_dirty = app.session.docs.iter().find(|d| d.doc.name == "A").unwrap().is_dirty();
        assert_eq!(app.chat.live_read_only, !main_inspects, "main inspects: {main_inspects}: the agent's flag is the other window's mode");
        if main_inspects {
            assert!(answer.is_ok(), "the other window designs: the edit runs there: {answer:?}");
            assert!(a_dirty);
        } else {
            assert!(answer.is_err_and(|e| e.contains("Developer Mode only inspects")), "the other window inspects");
            assert!(!a_dirty);
        }
    }
}

#[test]
fn a_request_for_a_window_on_screen_wakes_it_while_the_main_window_is_hidden() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    let other = crate::windows::viewport(w);
    // Which windows are asked to draw from now on (an idle window draws no frames until asked).
    let woken = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = woken.clone();
    ctx.set_request_repaint_callback(move |info| log.lock().unwrap().push(info.viewport_id));

    // Only the main window's logic runs while it is hidden: the request for the other window,
    // which is on screen, waits for that window's frame, and that window is asked to draw it.
    let ui = request(&mut app, "ui.inspect", json!({"window": w}));
    logic(&ctx, &mut app, &[ViewportId::ROOT]);
    assert!(ui.try_recv().is_err(), "answered in the other window's frame");
    assert!(woken.lock().unwrap().contains(&other), "the other window is asked to draw: {:?}", woken.lock().unwrap());
}

/// Asserts every direct UI frame clears the logic-tick marker so background work runs each
/// frame.
#[test]
fn every_direct_ui_frame_runs_background_work() {
    // Direct `App::ui` harnesses never call `App::logic`: the tick marker the UI pass consumes
    // must not leak into the next frame, or autosave/live/control work would run every other frame.
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::empty(), Box::new(NoServices));
    for _ in 0..3 {
        frame(&ctx, &mut app, false);
        assert!(!app.logic_ticked, "the next direct frame ticks for itself");
    }
}

/// Asserts synthetic input for a child window reaches the pane that draws it, leaving the
/// main window's pane untouched.
#[test]
fn synthetic_input_for_a_child_window_reaches_the_pane_that_draws_it() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    let other = crate::windows::viewport(w);
    let events = vec![egui::Event::PointerMoved(egui::pos2(10.0, 10.0))];
    // A request applied while the child draws must go to the live pane, not the swapped-out
    // default `Pane` that `enter` took out (which `leave` would overwrite).
    let pushed = crate::windows::as_window(&mut app, w, |app| app.push_control_input(events.clone()));
    assert_eq!(pushed, Some(true));
    assert!(app.control_input.is_empty(), "the main window's pane is untouched");
    assert_eq!(crate::windows::take_input(&mut app, other), events, "the child's next frame takes its batch");
}

/// Asserts a child raw-input hook with no batch does not error or drain the root window's
/// pending acknowledgement.
#[test]
fn a_frame_without_a_batch_does_not_error_another_windows_acknowledgement() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    // The root's batch awaits the pass that presents it.
    let (tx, rx) = channel();
    app.input_acks.push(crate::PendingAck { viewport: ViewportId::ROOT, tx, reply: ControlReply { id: json!(5), result: Ok(json!({})) } });
    // The child's raw-input hook runs first in the same frame and has no batch of its own: that
    // is not a document change, so the root's acknowledgement must neither be errored nor drained.
    let events = crate::windows::take_input(&mut app, crate::windows::viewport(w));
    assert!(events.is_empty());
    assert!(rx.try_recv().is_err(), "no bogus document-change reply");
    assert_eq!(app.input_acks.len(), 1, "the root's ack still waits for its own batch");
    assert_eq!(app.input_acks[0].reply.id, json!(5));
}

/// Asserts a child window runs `viewport_setup` and its pane keeps the dark theme after the
/// swap back.
#[test]
fn a_child_window_runs_the_ui_setup_the_main_window_does() {
    // eframe calls `App::ui` only for the root window, so a child that draws while the root does
    // not must still install the theme/language/fonts and its own `ui.dark`.
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    app.session.prefs.theme = "dark".into();
    let dark = crate::windows::as_window(&mut app, w, |app| {
        app.viewport_setup(&ctx);
        app.inspect()["dark"].clone()
    });
    assert_eq!(dark, Some(json!(true)), "the child's pane knows the dark theme");
    // It stays with the pane after the swap back, so its tabs and dialogs choose the right theme.
    let again = crate::windows::as_window(&mut app, w, |app| app.inspect()["dark"].clone());
    assert_eq!(again, Some(json!(true)));
}

/// Asserts a closed and later reused viewport does not inherit its old IME context
/// generation.
#[test]
fn an_emptied_window_forgets_its_ime_context() {
    // `windows::begin` ends the viewport when a window loses its last file; a later window that
    // reuses the viewport identity must not inherit the old context generation.
    use egui::ime_context::{CommittedText, ImeContextTracker, ImeObservation, ImeTarget};
    use egui::{IMEPurpose, Id};

    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    let vp = crate::windows::viewport(w);
    let target = ImeTarget::new(Id::unique("figcraft.test.ime"), 3);
    let observe = |tracker: &mut ImeContextTracker| {
        let text = "a";
        let observation = ImeObservation::new(1, 1, target).purpose(IMEPurpose::Normal).committed(Some(CommittedText::new(text, 1, 1)));
        tracker.observe(vp, Some(observation))
    };
    let first = observe(&mut app.ime).expect("first focused observation");

    if let Some(win) = app.windows.list.iter_mut().find(|x| x.id == w) {
        win.docs.clear();
    }
    frame(&ctx, &mut app, false);
    assert!(!app.windows.exists(w), "the empty window closed");
    let again = observe(&mut app.ime).expect("a new context");
    assert_ne!(again.context_generation, first.context_generation, "the closed viewport's context was forgotten");
}

/// Answers each Save as with the next of `paths` (none left: cancelled) and counts the dialogs
/// asked for.
struct SaveAs {
    paths: Vec<std::path::PathBuf>,
    asked: std::rc::Rc<std::cell::Cell<usize>>,
}

impl crate::Services for SaveAs {
    fn pick_save(&mut self, _title: &str, _name: &str, _exts: &[&str]) -> crate::DialogFuture {
        self.asked.set(self.asked.get() + 1);
        let next = if self.paths.is_empty() { None } else { Some(self.paths.remove(0)) };
        Box::pin(std::future::ready(next))
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("figcraft-close-save-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The main window with one file that has unsaved changes, saved at `path` first when given, and
/// the window asked to close (the question shows).
fn asking(path: Option<&std::path::Path>, save_as: Vec<std::path::PathBuf>) -> (egui::Context, FigApp, std::rc::Rc<std::cell::Cell<usize>>) {
    let mut s = Session::new();
    if let Some(p) = path {
        s.execute("file.saveAs", &json!({"path": p.to_string_lossy()})).unwrap();
    }
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(s, Box::new(SaveAs { paths: save_as, asked: asked.clone() }));
    frame(&ctx, &mut app, false);
    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close, "the question shows");
    (ctx, app, asked)
}

fn rects_in(path: &std::path::Path) -> usize {
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    s.doc().unwrap().nodes().filter(|n| n.name.starts_with("Rectangle")).count()
}

/// A few frames, as the window draws them.
fn settle(ctx: &egui::Context, app: &mut FigApp) {
    for _ in 0..4 {
        frame(ctx, app, false);
    }
}

#[test]
fn the_unsaved_changes_question_offers_save_dont_save_and_cancel() {
    // As the other Craft apps ask it (#1170): Don't Save, Cancel, and Save as the default.
    let (ctx, mut app, _) = asking(None, vec![]);
    ctx.enable_accesskit();
    frame(&ctx, &mut app, false);
    app.before_input(&ctx);
    let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
    // A canvas picture that lands in this frame uploads a texture nobody applies here.
    out.textures_delta.clear();
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let buttons: Vec<String> =
        nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::Button).filter_map(|(_, n)| n.label().map(str::to_string)).collect();
    for want in ["Don't Save", "Cancel", "Save"] {
        assert!(buttons.iter().any(|b| b == want), "{want} in {buttons:?}");
    }
    assert!(!buttons.iter().any(|b| b == "Close without saving"));
}

#[test]
fn save_saves_a_file_with_a_path_and_then_closes() {
    let d = temp_dir("path");
    let path = d.join("a.figcraft");
    let (ctx, mut app, asked) = asking(Some(&path), vec![]);
    assert_eq!(rects_in(&path), 0);
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    settle(&ctx, &mut app);
    assert_eq!(rects_in(&path), 1, "saved where it was");
    assert_eq!(asked.get(), 0, "no Save as for a file with a path");
    assert!(app.ui.quit, "then the window closes");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn save_waits_for_a_panel_field_to_commit() {
    // The click on Save takes the keyboard from a panel field, which commits what was typed next
    // frame: the save comes after that commit (stood in for by a command run before the frame).
    let d = temp_dir("field");
    let path = d.join("a.figcraft");
    let (ctx, mut app, _) = asking(Some(&path), vec![]);
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    app.session.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    settle(&ctx, &mut app);
    assert_eq!(rects_in(&path), 2, "the committed edit is saved too");
    assert!(app.ui.quit);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn save_asks_where_for_an_untitled_file_and_closes_once_saved() {
    let d = temp_dir("untitled");
    let path = d.join("new.figcraft");
    let (ctx, mut app, asked) = asking(None, vec![path.clone()]);
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    settle(&ctx, &mut app);
    assert_eq!(asked.get(), 1, "Save as asks where");
    assert_eq!(rects_in(&path), 1, "saved there");
    assert!(app.ui.quit, "then the window closes");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn a_cancelled_save_as_or_a_failed_save_keeps_the_window_open() {
    // Save as cancelled: nothing is written, the file keeps its changes and the window stays.
    let (ctx, mut app, asked) = asking(None, vec![]);
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    settle(&ctx, &mut app);
    assert_eq!(asked.get(), 1);
    assert!(!app.ui.quit && !app.ui.confirm_close, "open, and not asking again");
    assert!(app.session.ds().unwrap().is_dirty());
    assert_eq!(app.ui.close_after_save_as, None);

    // The save fails (its folder is gone): the error shows and the window stays.
    let d = temp_dir("gone");
    let path = d.join("a.figcraft");
    let (ctx, mut app, _) = asking(Some(&path), vec![]);
    std::fs::remove_dir_all(&d).unwrap();
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    settle(&ctx, &mut app);
    assert!(!app.ui.quit, "a failed save keeps the window open");
    assert!(app.session.ds().unwrap().is_dirty());
}

#[test]
fn dont_save_closes_and_cancel_keeps_the_window() {
    let d = temp_dir("answers");
    let path = d.join("a.figcraft");
    let (ctx, mut app, _) = asking(Some(&path), vec![]);
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Cancel);
    settle(&ctx, &mut app);
    assert!(!app.ui.quit && !app.ui.confirm_close);
    frame(&ctx, &mut app, true);
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::DontSave);
    settle(&ctx, &mut app);
    assert!(app.ui.quit, "Don't Save closes");
    assert_eq!(rects_in(&path), 0, "without saving");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn one_save_saves_every_untitled_file_of_the_window_then_closes() {
    // Two new files with changes: Save asks where for each in turn, then the window closes,
    // without asking the question again in between (#1173 review).
    let d = temp_dir("two");
    let (a, b) = (d.join("a.figcraft"), d.join("b.figcraft"));
    let (ctx, mut app, asked) = asking(None, vec![a.clone(), b.clone()]);
    app.session.execute("file.new", &json!({"name": "Second"})).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::Save);
    for _ in 0..8 {
        frame(&ctx, &mut app, false);
        assert!(!app.ui.confirm_close, "not asked again");
    }
    assert_eq!(asked.get(), 2);
    assert_eq!((rects_in(&a), rects_in(&b)), (1, 1), "both saved");
    assert!(app.ui.quit);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn enter_answers_save() {
    let d = temp_dir("enter");
    let path = d.join("a.figcraft");
    let (ctx, mut app, _) = asking(Some(&path), vec![]);
    frame(&ctx, &mut app, false);
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let input = RawInput { events: vec![enter(true), enter(false)], ..Default::default() };
    app.before_input(&ctx);
    ctx.run_ui(input, |ui| {
        app.close_path(ui.ctx());
        app.ui(ui);
    })
    .textures_delta
    .clear();
    settle(&ctx, &mut app);
    assert_eq!(rects_in(&path), 1, "Enter saved");
    assert!(app.ui.quit);
    std::fs::remove_dir_all(&d).ok();
}

/// macOS's Quit (⌘Q, the app menu's Quit item, the Dock) reaches the app as a close request on
/// the main window (#857: the craft-menu app menu replaces winit's, whose Quit ended the process
/// at once). With unsaved changes the window cancels the close, so the process stays, and asks;
/// Don't Save then closes it.
#[test]
fn a_quit_with_unsaved_changes_waits_for_the_answer() {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let sent = frame(&ctx, &mut app, true);
    assert!(sent.contains(&egui::ViewportCommand::CancelClose), "the quit is held: {sent:?}");
    assert!(app.ui.confirm_close && !app.ui.quit, "and the question asks");
    crate::windows::answer_close(&mut app, &ctx, crate::windows::CloseAnswer::DontSave);
    let sent = frame(&ctx, &mut app, false);
    assert!(app.ui.quit && sent.contains(&egui::ViewportCommand::Close), "Don't Save quits: {sent:?}");
}

/// The desktop app, which keeps recovery copies; `writes`: whether writing them now succeeds
/// (a full disk or a folder it can't write to: not).
struct KeepsCopies {
    writes: bool,
}

impl crate::Services for KeepsCopies {
    fn keeps_unsaved(&self) -> bool {
        true
    }
    fn copy_unsaved(&mut self, _session: &Session) -> bool {
        self.writes
    }
}

/// Preferences ▸ Keep unsaved files when quitting: the quit doesn't ask, and the unsaved file is
/// left as it is for the copies the next start reopens. Closing a window that isn't the last
/// still asks (its files close), and so does a quit where no copies can be kept or a copy can't
/// be written: then nothing is lost without the person's answer.
#[test]
fn keeping_unsaved_files_quits_without_asking() {
    let unsaved = |services: Box<dyn crate::Services>| {
        let mut s = Session::new();
        s.execute("pref.keepUnsaved", &json!({"on": true})).unwrap();
        s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        let ctx = crate::framework::headless_context();
        ctx.set_embed_viewports(false);
        let mut app = FigApp::new(s, services);
        frame(&ctx, &mut app, false);
        (ctx, app)
    };
    let (ctx, mut app) = unsaved(Box::new(KeepsCopies { writes: true }));
    let sent = frame(&ctx, &mut app, true);
    assert!(!app.ui.confirm_close, "not asked");
    assert!(app.ui.quit && sent.contains(&egui::ViewportCommand::Close), "quits: {sent:?}");
    assert!(app.ui.kept_unsaved, "and the copies are kept");
    assert!(app.session.ds().unwrap().is_dirty(), "the changes stay for the recovery copy");

    // Without the preference, or where copies can't be kept, the quit asks.
    let (ctx, mut app) = unsaved(Box::new(NoServices));
    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close && !app.ui.quit, "no copies: asked");
    let (ctx, mut app) = unsaved(Box::new(KeepsCopies { writes: false }));
    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close && !app.ui.quit && !app.ui.kept_unsaved, "a copy couldn't be written: asked");
    let (ctx, mut app) = unsaved(Box::new(KeepsCopies { writes: true }));
    app.session.execute("pref.keepUnsaved", &json!({"on": false})).unwrap();
    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close && !app.ui.quit, "preference off: asked");

    // With another window open, closing the main window closes its files: asked.
    let (ctx, mut app) = unsaved(Box::new(KeepsCopies { writes: true }));
    app.session.execute("file.new", &json!({"name": "Other"})).unwrap();
    let other = app.session.active;
    crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": other})).unwrap();
    frame(&ctx, &mut app, false);
    assert!(!app.windows.list.is_empty());
    frame(&ctx, &mut app, true);
    assert!(app.ui.confirm_close && !app.ui.quit, "not the last window: asked");
}

/// The control channel's `app.quit` with Keep unsaved files when quitting on: a copy that can't be
/// written refuses the quit and leaves the files open; once it can be, the quit goes and keeps
/// the copies.
#[test]
fn app_quit_refuses_when_unsaved_files_cant_be_kept() {
    let ctx = crate::framework::headless_context();
    let quit_with = |writes: bool| {
        let mut s = Session::new();
        s.execute("pref.keepUnsaved", &json!({"on": true})).unwrap();
        s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        let mut app = FigApp::new(s, Box::new(KeepsCopies { writes }));
        let out = crate::control::handle(&mut app, &ctx, "app.quit", &json!({}));
        (app, out)
    };
    let (app, out) = quit_with(false);
    assert!(out.is_err(), "refused: {out:?}");
    assert!(!app.ui.quit && !app.ui.kept_unsaved, "the app stays open");
    assert!(app.session.ds().unwrap().is_dirty(), "with its unsaved changes");
    let (app, out) = quit_with(true);
    assert!(out.is_ok() && app.ui.quit && app.ui.kept_unsaved, "copied: quits and keeps them: {out:?}");
}

/// A quit while the main window is hidden reaches only the app's logic, which runs without the
/// frame that acts on it; a second quit before the window draws again must not count twice. The
/// main window has no unsaved changes and another window has: one quit lets the main window take
/// that window over (its files keep their changes), and a doubled one must not then quit the app
/// as if those files had been answered for.
#[test]
fn quitting_twice_before_the_window_draws_closes_it_once() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap();
    frame(&ctx, &mut app, false);
    // A, in the other window, has unsaved changes; B, in the main window, has none.
    let a = app.session.docs.iter().position(|d| d.doc.name == "A").unwrap();
    app.session.execute("doc.switch", &json!({"index": a})).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    frame(&ctx, &mut app, false);
    // Two quits while the main window is hidden: only the logic runs.
    for _ in 0..2 {
        let mut input = RawInput::default();
        input.viewports.insert(ViewportId::ROOT, ViewportInfo { events: vec![ViewportEvent::Close], occluded: Some(true), ..Default::default() });
        let _ = ctx.run_logic(&input, |ctx| app.close_path(ctx));
    }
    frame(&ctx, &mut app, false);
    frame(&ctx, &mut app, false);
    assert!(app.session.docs.iter().any(|d| d.doc.name == "A" && d.is_dirty()), "A keeps its changes: {:?}", names(&app));
    assert!(!app.session.docs.iter().any(|d| d.doc.name == "B"), "the clean main window's file B closed: {:?}", names(&app));
    assert!(!app.ui.quit, "the app didn't quit over A's unsaved changes");
}

/// The main window and another one, driven as eframe drives them: a pass of one at a time, and a
/// close a pass asked a window for reaches that window in its next pass. The app is installed,
/// because the other window draws itself from there.
struct Desk {
    ctx: egui::Context,
    other: ViewportId,
    draw_other: Option<std::sync::Arc<egui::DeferredViewportUiCallback>>,
    closing: Vec<ViewportId>,
    /// The unsaved-changes question was on screen in the last pass.
    asks: bool,
    /// The screen-reader tree the other window published in its last pass, while one runs.
    tree: Option<egui::accesskit::TreeUpdate>,
}

impl Desk {
    /// File A in another window, with unsaved changes when `dirty`, and file B in the main window
    /// with none.
    fn new(dirty: bool) -> (Desk, u64) {
        let mut s = Session::empty();
        for n in ["A", "B"] {
            s.execute("file.new", &json!({"name": n})).unwrap();
        }
        let ctx = crate::framework::headless_context();
        ctx.set_embed_viewports(false);
        let mut app = FigApp::new(s, Box::new(NoServices));
        frame(&ctx, &mut app, false);
        let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
        if dirty {
            let drawn = crate::windows::as_window(&mut app, w, |app| {
                app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).is_ok()
            });
            assert_eq!(drawn, Some(true));
        }
        crate::windows::install(app);
        let mut desk = Desk { ctx, other: crate::windows::viewport(w), draw_other: None, closing: vec![], asks: false, tree: None };
        desk.frames(2);
        (desk, w)
    }

    fn pass(&mut self, id: ViewportId, events: Vec<egui::Event>) {
        let mut input = RawInput { viewport_id: id, events, ..Default::default() };
        for window in [ViewportId::ROOT, self.other] {
            let info = input.viewports.entry(window).or_default();
            info.focused = Some(window == id);
            if window == id && self.closing.contains(&id) {
                info.events.push(ViewportEvent::Close);
            }
        }
        self.closing.retain(|closing| *closing != id);
        let draw = if id == self.other { Some(self.draw_other.clone().expect("the main window shows the other one")) } else { None };
        with_app(|app| app.before_input(&self.ctx));
        let mut out = self.ctx.run_ui(input, |ui| {
            match &draw {
                Some(draw) => draw(ui),
                None => with_app(|app| {
                    app.close_path(ui.ctx());
                    app.ui(ui);
                }),
            }
            let question = egui::Id::unique(Some(crate::i18n::tr("Unsaved changes")));
            self.asks = ui.ctx().memory(|memory| memory.area_rect(question).is_some());
        });
        out.textures_delta.clear();
        let closing = out.viewport_output.iter().filter(|(_, window)| window.commands.contains(&egui::ViewportCommand::Close));
        self.closing.extend(closing.map(|(window, _)| *window));
        if id == ViewportId::ROOT {
            self.draw_other = out.viewport_output.get(&self.other).and_then(|window| window.viewport_ui_cb.clone());
        } else {
            self.tree = out.platform_output.accesskit_update;
        }
    }

    /// `n` passes of the main window, each followed by one of the other window while it is open.
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.pass(ViewportId::ROOT, vec![]);
            if self.draw_other.is_some() {
                self.pass(self.other, vec![]);
            }
        }
    }

    /// Ctrl+Q pressed in the other window, and the frames it takes to act.
    fn quit_in_other(&mut self) {
        let key = |pressed| egui::Event::Key { key: egui::Key::Q, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
        self.pass(self.other, vec![key(true), key(false)]);
        self.frames(3);
    }
}

fn with_app<R>(f: impl FnOnce(&mut FigApp) -> R) -> R {
    crate::windows::with_app(f).expect("the app is installed and idle")
}

/// Ctrl+Q closes the window it is pressed in: one whose file has unsaved changes asks and stays, and
/// the main window, with nothing unsaved, neither closes nor takes the file over. One with nothing
/// unsaved closes with its file.
#[test]
fn ctrl_q_in_another_window_asks_about_its_own_files_and_closes_only_it() {
    let (mut desk, w) = Desk::new(true);
    desk.quit_in_other();
    assert!(desk.asks, "the question is on screen in the window the key was pressed in");
    with_app(|app| {
        assert_eq!(crate::windows::as_window(app, w, |app| app.ui.confirm_close), Some(true));
        assert!(!app.ui.confirm_close && !app.ui.quit, "the main window is not asked to close");
        let list = crate::windows::list(app);
        assert_eq!((&list[0]["files"], &list[1]["files"]), (&json!(["B"]), &json!(["A"])), "no file closed or moved");
        assert!(app.session.docs.iter().any(|d| d.doc.name == "A" && d.is_dirty()), "A keeps its changes");
    });

    let (mut desk, w) = Desk::new(false);
    desk.quit_in_other();
    with_app(|app| {
        assert!(!app.windows.exists(w), "nothing to ask about: the window closes");
        assert_eq!(names(app), ["B"], "with its file, and the main window keeps its own");
        assert!(!app.ui.quit);
    });
}

/// With a screen reader running, a file opens in a window of its own (not a tab of the main one),
/// and that window publishes its own screen-reader tree: its tab strip, its panels and the control
/// with the keyboard, named.
#[test]
fn another_window_publishes_its_own_screen_reader_tree() {
    use egui::accesskit::Role;
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    ctx.enable_accesskit();
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    // Opened from a frame that builds the tree, as File ▸ New window does.
    let mut opened = None;
    app.before_input(&ctx);
    let mut out = ctx.run_ui(RawInput::default(), |ui| {
        app.ui(ui);
        assert!(crate::a11y::active(ui.ctx()), "a screen reader reads the tree");
        opened = Some(crate::windows::open(&mut app, ui.ctx(), Some(0), None, None));
    });
    out.textures_delta.clear();
    let w = opened.unwrap().expect("a window of its own");
    crate::windows::install(app);
    let mut desk = Desk { ctx, other: crate::windows::viewport(w), draw_other: None, closing: vec![], asks: false, tree: None };
    desk.frames(2);
    // F6 in the other window gives a control there the keyboard.
    let f6 = |pressed| egui::Event::Key { key: egui::Key::F6, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    desk.pass(desk.other, vec![f6(true), f6(false)]);
    desk.frames(2);

    let tree = desk.tree.take().expect("the other window's own AccessKit update");
    let named = |role: Role, label: &str| tree.nodes.iter().any(|(_, n)| n.role() == role && n.label() == Some(label));
    assert!(named(Role::Tab, "A"), "its tab strip shows its file");
    assert!(!named(Role::Tab, "B"), "not the main window's");
    assert!(named(Role::Pane, "Layers") && named(Role::Pane, "Design"), "its panels");
    let focused = tree.nodes.iter().find(|(id, _)| *id == tree.focus).map(|(_, n)| n).expect("the focused node is in the tree");
    assert!(focused.role() != Role::Window && focused.label().is_some_and(|l| !l.is_empty()), "the control with the keyboard is named: {focused:?}");
}

/// Asserts another window drawing its own file, or showing Home, leaves "Return to instance"
/// on offer in the window that holds the main.
#[test]
fn another_window_drawing_keeps_return_to_instance() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    s.active = 0;
    let id = |v: Value| crate::present_tests::id(&v);
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})).unwrap());
    let comp = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 0, "y": 400})).unwrap());
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 1})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    let a = app.session.docs[0].uid;
    assert_eq!(app.session.ds().unwrap().uid, a, "the main window shows A");
    app.run("component.goToMain", json!({"id": inst}));
    frame(&ctx, &mut app, false);
    assert!(app.session.can_return_to_instance());

    // The other window draws B, then shows Home: neither is the main window going anywhere.
    let other = crate::framework::headless_context();
    for home in [false, true] {
        crate::windows::as_window(&mut app, w, |app| {
            app.ui.home = home;
            let mut out = other.run_ui(egui::RawInput::default(), |ui| {
                app.viewport_setup(ui.ctx());
                app.frame(ui);
            });
            out.textures_delta.clear();
        });
        frame(&ctx, &mut app, false);
        assert_eq!(app.session.ds().unwrap().uid, a);
        assert!(app.session.can_return_to_instance(), "the way back stands after the other window drew (home: {home})");
    }
    app.run("component.returnToInstance", json!({}));
    assert_eq!(app.session.ds().unwrap().selection, vec![inst]);
}

/// Asserts a menu outside the windows (the macOS menu bar) that, as the focused window, shows
/// another window's file leaves that file shown there, as a frame does.
#[test]
fn a_file_of_another_window_chosen_outside_a_frame_stays_shown() {
    let mut s = Session::empty();
    for n in ["A1", "A2", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 2})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    app.session.active = 0;
    frame(&ctx, &mut app, false);
    let a2 = app.session.docs[1].uid;
    assert_ne!(app.session.ds().unwrap().uid, a2);
    app.windows.focused = w;
    crate::windows::as_focused(&mut app, &ctx, |app| app.session.active = 1);
    assert_eq!(app.session.ds().unwrap().uid, a2, "the main window shows A2");
    assert_eq!(app.windows.focused, 0, "and has the focus");
}

/// Asserts the main window, with the focus, keeps the tab it showed when a menu outside the
/// windows shows another window's file there.
#[test]
fn the_main_window_keeps_its_tab_when_another_windows_file_is_chosen() {
    let mut s = Session::empty();
    for n in ["A1", "A2", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 2})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    app.session.active = 1;
    frame(&ctx, &mut app, false);
    let a2 = app.session.docs[1].uid;
    assert_eq!(app.session.ds().unwrap().uid, a2);
    app.windows.focused = 0;
    crate::windows::as_focused(&mut app, &ctx, |app| app.session.active = 2);
    assert_eq!(app.windows.focused, w, "B's window has the focus");
    assert_eq!(app.session.ds().unwrap().uid, a2, "the main window still shows A2");
}

/// Asserts Full screen run as a focused other window outside its frame (the macOS menu bar)
/// fills the screen with that window, not the main one that acts on the request.
#[test]
fn full_screen_from_another_window_outside_a_frame_goes_to_that_window() {
    let mut s = Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).unwrap();
    }
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(s, Box::new(NoServices));
    frame(&ctx, &mut app, false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 1})).unwrap()["window"].as_u64().unwrap();
    frame(&ctx, &mut app, false);
    app.windows.focused = w;
    crate::windows::as_focused(&mut app, &ctx, |app| app.run("view.fullscreen", json!({"on": true})));
    app.before_input(&ctx);
    let mut out = ctx.run_ui(RawInput::default(), |ui| app.ui(ui));
    out.textures_delta.clear();
    let full = |id: ViewportId| {
        out.viewport_output.get(&id).is_some_and(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Fullscreen(true))))
    };
    assert!(full(crate::windows::viewport(w)), "the other window fills the screen");
    assert!(!full(ViewportId::ROOT), "the main window doesn't");
}

thread_local! {
    /// The window and keys the last frame handed to [`crate::on_keys_held`]'s hook on this thread.
    static HANDED: std::cell::Cell<Option<(u64, crate::KeysHeld)>> = const { std::cell::Cell::new(None) };
}

fn hand(app: &FigApp) {
    HANDED.with(|h| h.set(Some((app.windows.current, app.ui.keys_held))));
}

/// Asserts a focused other window hands what has its keys to a menu outside the windows (the macOS
/// menu bar) at the end of its own frame: a key the bar sorts next must not wait for the main
/// window's next pass to go to the shortcut being recorded there.
#[test]
fn a_focused_other_window_hands_its_keys_on_as_its_frame_ends() {
    crate::on_keys_held(hand);
    let (mut desk, w) = Desk::new(false);
    with_app(|app| {
        crate::windows::as_window(app, w, |app| {
            app.ui.shortcuts_panel = true;
            app.ui.shortcut_rebind =
                Some(crate::panels::shortcuts_panel::Rebind { id: "text.bold", recording: true, focus: true, ..Default::default() });
        })
    });
    HANDED.with(|h| h.set(None));
    desk.pass(desk.other, vec![]);
    let (window, held) = HANDED.with(std::cell::Cell::get).expect("the other window's frame handed its keys on");
    assert_eq!(window, w, "as the other window");
    assert!(held.recording, "with the shortcut it records");
}
