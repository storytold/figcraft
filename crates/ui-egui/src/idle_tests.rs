//! An idle window draws no frames: once renders and animations settle, the whole UI (driven
//! headless through egui) asks for no further immediate repaint, only far-off deadlines (the
//! autosave checkpoint, a toast going away). What does need a frame wakes the UI: a finished
//! background render, a screenshot on its way, a control request.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use egui::{Event, Pos2, RawInput, Rect, ViewportId, vec2};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::id;
use crate::{ControlRequest, FigApp, NoServices};

/// The shortest repaint delay that counts as idle (a blinking caret wakes twice a second; nothing
/// here edits text).
const IDLE: Duration = Duration::from_secs(1);

pub(crate) struct Harness {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
}

impl Harness {
    pub(crate) fn new(s: Session) -> Self {
        // The one system font scan bumps the layout generation, which makes the canvas render
        // again: scanned here, before the first frame, rather than by whichever test happens to
        // run first while this one waits for idle (#333).
        figcraft_text::scan_system_fonts();
        Self { ctx: crate::framework::headless_context(), app: FigApp::new(s, Box::new(NoServices)), time: 0.0 }
    }

    /// One frame with `events`, 1/60 s after the last; returns the repaint delay it asked for.
    fn frame(&mut self, events: Vec<Event>) -> Duration {
        self.time += 1.0 / 60.0;
        self.app.clock.set_test_now(Some(self.time));
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        let app = &mut self.app;
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        out.textures_delta.clear();
        out.viewport_output.get(&ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay)
    }

    /// Draw frames with no input until the UI is idle: no render in flight and three frames in a
    /// row asking for no repaint sooner than [`IDLE`]. Returns the last frame's delay; fails with
    /// what kept asking for frames.
    fn settle(&mut self) -> Duration {
        let mut quiet = 0;
        for _ in 0..2000 {
            let delay = self.frame(vec![]);
            let rendering = wait_for_render(&self.app);
            // The window icon renders on the Craft UI queue and wakes the window when ready.
            assert!(craft_ui::runtime::pending::finish_jobs(&self.ctx, Duration::from_secs(120)), "pending UI jobs never finished");
            quiet = if delay >= IDLE && !rendering { quiet + 1 } else { 0 };
            if quiet >= 3 {
                return delay;
            }
        }
        panic!("still asking for frames after 2000 with no input: {:?}", self.ctx.repaint_causes());
    }

    fn run(&mut self, cmd: &str, params: Value) -> Value {
        let r = self.app.session.execute(cmd, &params).unwrap();
        self.app.handle_ui_requests();
        r
    }

    /// Settles, then stays idle: more frames with no input ask for nothing sooner.
    pub(crate) fn assert_idle(&mut self, what: &str) {
        self.settle();
        for _ in 0..10 {
            let delay = self.frame(vec![]);
            assert!(delay >= IDLE, "{what}: asked for a repaint in {delay:?}: {:?}", self.ctx.repaint_causes());
        }
    }
}

/// Waits (without drawing frames, however slow the machine) until the render thread is done with
/// every job and has woken the UI for it; returns whether one was in flight.
pub(crate) fn wait_for_render(app: &FigApp) -> bool {
    let start = Instant::now();
    let mut waited = false;
    while app.worker.as_ref().is_some_and(crate::render_worker::Worker::in_flight) {
        assert!(start.elapsed() < Duration::from_secs(120), "the render thread never finished");
        std::thread::sleep(Duration::from_millis(2));
        waited = true;
    }
    waited
}

/// A page with a rectangle, an ellipse and a text layer; returns the text's id.
fn document() -> (Harness, Value) {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 200, "height": 120})).unwrap();
    s.execute("shape.ellipse", &json!({"x": 300, "y": 40, "width": 120, "height": 120})).unwrap();
    let text = s.execute("text.create", &json!({"x": 40, "y": 220, "text": "Idle"})).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": []})).unwrap();
    (Harness::new(s), text)
}

#[test]
fn an_open_document_draws_no_frames_while_idle() {
    let (mut h, _) = document();
    h.assert_idle("a document");
    // The next deadline is the autosave checkpoint, minutes away.
    assert!(h.frame(vec![]) > Duration::from_secs(60));
}

#[test]
fn a_selected_text_layer_draws_no_frames_while_idle() {
    let (mut h, text) = document();
    h.run("select.set", json!({"ids": [text]}));
    h.assert_idle("a selected text layer");
}

#[test]
fn the_comments_panel_draws_no_frames_while_idle() {
    let (mut h, _) = document();
    h.run("comment.add", json!({"x": 50, "y": 50, "text": "Looks good", "author": "Ada", "anchor": true}));
    h.run("tool.comment", json!({}));
    h.assert_idle("the comments panel");
}

#[test]
fn the_prototype_curve_preview_plays_then_rests() {
    let mut s = Session::new();
    let a = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 300})).unwrap());
    let b = id(&s.execute("frame.create", &json!({"x": 300, "y": 0, "width": 200, "height": 300})).unwrap());
    s.execute("proto.interaction.add", &json!({"id": a, "dest": b, "transition": {"type": "dissolve"}, "durationMs": 300})).unwrap();
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut h = Harness::new(s);
    h.app.ui.right_tab = crate::RightTab::Prototype;
    crate::proto_panel::open_editor(&h.ctx, Some((a, 0)));
    // It plays when it shows (the dot moves: frames at animation pace) …
    h.frame(vec![]);
    h.frame(vec![]);
    assert!(h.frame(vec![]) < Duration::from_millis(50), "the curve preview plays when it opens");
    // … then rests …
    h.assert_idle("the interaction editor");
    // … and plays again when it shows again.
    crate::proto_panel::open_editor(&h.ctx, None);
    h.frame(vec![]);
    crate::proto_panel::open_editor(&h.ctx, Some((a, 0)));
    h.frame(vec![]);
    h.frame(vec![]);
    assert!(h.frame(vec![]) < Duration::from_millis(50), "the curve preview plays when it shows again");
    h.assert_idle("the interaction editor, again");
}

#[test]
fn presenting_a_still_frame_draws_no_frames_while_idle() {
    let mut s = Session::new();
    let a = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 300})).unwrap());
    let mut h = Harness::new(s);
    h.run("proto.present", json!({"start": a}));
    assert!(h.app.ui.present.is_some());
    h.assert_idle("the presenter");
}

#[test]
fn an_after_delay_wakes_the_presenter_when_due_even_under_an_overlay() {
    let mut s = Session::new();
    let a = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 300})).unwrap());
    let b = id(&s.execute("frame.create", &json!({"x": 300, "y": 0, "width": 200, "height": 300})).unwrap());
    let o = id(&s.execute("frame.create", &json!({"x": 600, "y": 0, "width": 100, "height": 100})).unwrap());
    let delay = |ms: u64, action: Value| json!({"id": a, "trigger": {"type": "afterDelay", "ms": ms}, "action": action});
    s.execute("proto.interaction.add", &delay(2000, json!({"type": "navigate", "dest": b}))).unwrap();
    s.execute("proto.interaction.add", &delay(100, json!({"type": "openOverlay", "dest": o}))).unwrap();
    let mut h = Harness::new(s);
    h.run("proto.present", json!({"start": a}));
    h.settle();
    let presenter = || h.app.ui.present.as_ref().map(crate::present::Presenter::inspect).unwrap();
    assert_eq!(presenter()["overlays"], json!([o]), "the overlay opened after 100 ms");
    // The 2 s timer belongs to the frame under the overlay, which can't fire it while the overlay
    // is open: once it's past due the presenter doesn't spin waiting for it.
    h.time += 3.0;
    h.assert_idle("an overlay over a frame with a pending delay");
    let presenter = h.app.ui.present.as_ref().map(crate::present::Presenter::inspect).unwrap();
    assert_eq!(presenter["current"], json!(a), "{presenter}");
}

#[test]
fn a_toast_wakes_the_ui_only_to_go_away() {
    let (mut h, _) = document();
    h.settle();
    h.app.toast("Saved");
    // Once it has faded in, the next frame it asks for is the one that hides it.
    let delay = h.settle();
    assert!(delay > Duration::from_secs(2) && delay <= Duration::from_secs(3), "{delay:?}");
    assert!(h.app.ui.toast.is_some());
    h.time += 3.0;
    h.frame(vec![]);
    assert!(h.app.ui.toast.is_none(), "gone after 3 s");
}

#[test]
fn a_toast_raised_by_a_slow_frame_still_shows_for_3_s() {
    let (mut h, _) = document();
    h.settle();
    // The Open dialog and a failed open block the frame that raises the error: the next frame
    // comes 5 s after it started.
    h.app.toast("can't open file.fig");
    h.frame(vec![]);
    h.time += 5.0;
    h.frame(vec![]);
    assert!(h.app.ui.toast.is_some(), "shown, not expired by the wait");
    h.time += 2.0;
    h.frame(vec![]);
    assert!(h.app.ui.toast.is_some());
    h.time += 1.5;
    h.frame(vec![]);
    assert!(h.app.ui.toast.is_none(), "gone after 3 s");
}

#[test]
fn a_finished_background_render_wakes_the_ui() {
    let ctx = egui::Context::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    ctx.set_request_repaint_callback(move |_| {
        w.fetch_add(1, Ordering::SeqCst);
    });
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    let ds = s.ds().unwrap();
    let mut worker = crate::render_worker::Worker::new(ctx.clone());
    worker.submit(crate::render_worker::Job {
        scale_hint: None,
        doc: ds.doc.clone(),
        page: ds.page,
        view: figcraft_render::View { origin: (0.0, 0.0), scale: 1.0, width: 120, height: 120 },
        outline: false,
        outline_extras: Default::default(),
        outlined: vec![],
        skip: vec![],
        solo: None,
        proof: false,
        dots: None,
        dark_sections: false,
        uid: 0,
        highlighter_generation: None,
        live: Default::default(),
        zoom_preview: false,
        at: web_time::Instant::now(),
    });
    let start = Instant::now();
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "the render thread never woke the UI");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(worker.poll().is_some(), "the woken frame finds the image");
}

/// Asserts a control request wakes an idle UI and is answered, and screenshots keep frames
/// coming until delivered before the UI rests again.
#[test]
fn control_requests_and_screenshots_wake_an_idle_ui() {
    let (mut h, _) = document();
    h.settle();
    // A request is answered in the next frame, which asks for one more to show its effect.
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_queue.push(ControlRequest {
        roots: None,
        id: json!(1),
        method: "ui.inspect".into(),
        params: json!({}),
        reply: tx.clone(),
        state: Default::default(),
    });
    assert_eq!(h.frame(vec![]), Duration::ZERO);
    assert!(rx.try_recv().unwrap().result.is_ok());
    h.assert_idle("after a control request");
    // A screenshot keeps frames coming until the window delivers it, then the UI rests again.
    let path = std::env::temp_dir().join(format!("figcraft-idle-shot-{}.png", std::process::id()));
    let params = json!({"path": path.to_string_lossy()});
    h.app.control_queue.push(ControlRequest {
        roots: None,
        id: json!(2),
        method: "ui.screenshot".into(),
        params,
        reply: tx,
        state: Default::default(),
    });
    for _ in 0..5 {
        let delay = h.frame(vec![]);
        assert!(delay <= Duration::from_secs_f64(crate::control::SHOT_TIMEOUT), "waiting for the screenshot");
    }
    assert!(rx.try_recv().is_err(), "not delivered yet");
    // The settled UI issued the viewport capture command; the renderer completes its one-shot
    // slot, and the next UI pass writes the reply.
    let spec = h.app.capture.shots.first().and_then(|r| r.spec).expect("admitted against real geometry");
    let slot = h.app.capture.shots.first().and_then(|r| r.slot.clone()).expect("issued after settling");
    slot.complete(Arc::new(egui::ColorImage::filled(spec.size_px, egui::Color32::RED)));
    h.frame(vec![]);
    let reply = rx.try_recv().unwrap();
    assert_eq!(reply.result.unwrap()["width"], json!(spec.size_px[0]));
    let _ = std::fs::remove_file(&path);
    h.assert_idle("after a screenshot");
}

/// A synthetic animated GIF: red, then green, 100 ms each.
pub(crate) fn animated_gif() -> String {
    use base64::Engine as _;
    use image::codecs::gif::{GifEncoder, Repeat};
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        enc.set_repeat(Repeat::Infinite).unwrap();
        let frame = |c: [u8; 4]| {
            image::Frame::from_parts(image::RgbaImage::from_pixel(8, 8, image::Rgba(c)), 0, 0, image::Delay::from_numer_denom_ms(100, 1))
        };
        enc.encode_frames([frame([255, 0, 0, 255]), frame([0, 255, 0, 255])]).unwrap();
    }
    base64::engine::general_purpose::STANDARD.encode(out)
}

#[test]
fn an_animated_gif_wakes_only_the_presenter_and_only_at_its_frames() {
    let mut s = Session::new();
    let a = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap());
    s.execute("image.place", &json!({"data": animated_gif(), "parent": a, "x": 10, "y": 10, "width": 100, "height": 100})).unwrap();
    s.execute("select.set", &json!({"ids": []})).unwrap();
    let mut h = Harness::new(s);
    h.assert_idle("an animated GIF on the canvas (it shows its first frame)");
    h.run("proto.present", json!({"start": a}));
    let delays: Vec<Duration> = (0..30).map(|_| h.frame(vec![])).collect();
    // Past the first frames (the presenter opening), it wakes for the GIF's next frame: no sooner
    // than needed, never later than one GIF frame (plus the display frame egui wakes early by).
    for d in &delays[5..] {
        assert!(*d <= Duration::from_millis(100 + 17), "{delays:?}");
    }
    assert!(delays[5..].iter().any(|d| *d > Duration::from_millis(20)), "it doesn't draw every frame: {delays:?}");
    h.app.ui.present = None;
    h.assert_idle("the presenter closed");
}

#[test]
fn cjk_names_are_looked_for_in_edits_not_on_every_pan() {
    let mut s = Session::new();
    let a = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    let b = s.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"id": a, "name": "中文"})).unwrap();
    let mut h = Harness::new(s);
    let ctx = h.ctx.clone();
    assert_eq!(h.app.cjk_needed(&ctx, 0), crate::cjk::HAN, "the first look reads every name");
    // A pan or zoom changes the revision but not the document: its hundreds of thousands of
    // names aren't read again (that took 70 ms a frame in a 900 000-layer file).
    let revision = h.app.session.ds().unwrap().revision;
    h.run("view.set", json!({"zoom": 2, "cx": 300, "cy": 200}));
    assert_ne!(h.app.session.ds().unwrap().revision, revision);
    assert_eq!(h.app.cjk_needed(&ctx, 0), 0);
    // An edit is read: the layers it changed.
    h.run("node.set", json!({"id": b, "name": "한국어"}));
    assert_eq!(h.app.cjk_needed(&ctx, 0), crate::cjk::HANGUL);
}

/// #1673: the UI runs a queued request only if the transport hasn't given up on it, and marks it
/// started first, so a timeout can tell "not applied" from "still running". Both from a frame and
/// from a hidden window's logic pass.
#[test]
fn a_request_the_transport_gave_up_on_is_never_applied() {
    let (mut h, text) = document();
    h.settle();
    let (tx, rx) = std::sync::mpsc::channel();
    let rename = |id: u64, name: &str| ControlRequest {
        roots: None,
        id: json!(id),
        method: "engine.execute".into(),
        params: json!({"command": "node.set", "params": {"ids": [text.clone()], "props": {"name": name}}}),
        reply: tx.clone(),
        state: Default::default(),
    };
    let node = figcraft_doc::NodeId(text.as_u64().unwrap());
    let name = |h: &Harness| h.app.session.doc().unwrap().node(node).unwrap().name.clone();
    let before = name(&h);
    let mut hidden = RawInput::default();
    hidden.viewports.insert(ViewportId::ROOT, egui::ViewportInfo { minimized: Some(true), ..Default::default() });
    for on_screen in [true, false] {
        let gave_up = rename(1, "late");
        gave_up.state.cancel_if_open();
        let wanted = rename(2, "wanted");
        let gate = wanted.state.clone();
        h.app.control_queue.extend([gave_up, wanted]);
        if on_screen {
            h.frame(vec![]);
        } else {
            let ctx = h.ctx.clone();
            let _ = ctx.run_logic(&hidden, |ctx| crate::control::background(&mut h.app, ctx));
        }
        let reply = rx.try_recv().expect("the wanted request is answered");
        assert_eq!(reply.id, json!(2), "on screen: {on_screen}");
        assert!(rx.try_recv().is_err(), "nothing answers the cancelled one");
        assert_eq!(gate.state(), crate::RequestState::Running, "started before it ran");
        assert_eq!(name(&h), "wanted");
        h.app.session.execute("node.set", &json!({"ids": [text.clone()], "props": {"name": before.clone()}})).unwrap();
    }
}

/// Asserts a hidden window answers edits and inspection at once, while a screenshot is
/// parked with a deadline and times out once instead of waiting for a frame.
#[test]
fn a_hidden_window_answers_at_once() {
    // #269, #720: minimised or covered, the window draws no frames, but the app's logic still runs:
    // it answers edits, inspection, saves and the interface's state; what needs a frame (a capture
    // of the window) queues for a forced hidden paint and otherwise expires at its deadline.
    let dir = std::env::temp_dir().join(format!("figcraft-hidden-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("hidden.figcraft");
    let (mut h, _) = document();
    h.settle();
    // Exercise admission well after startup, independently of settling speed.
    h.time += 120.0;
    h.app.clock.set_test_now(Some(h.time));
    let (tx, rx) = std::sync::mpsc::channel();
    let request = |id: u64, method: &str, params: Value| ControlRequest {
        roots: None,
        id: json!(id),
        method: method.into(),
        params,
        reply: tx.clone(),
        state: Default::default(),
    };
    h.app.control_queue.push(request(
        1,
        "engine.execute",
        json!({"command": "file.save", "params": {"path": path.to_string_lossy()}, "ticket": "mine"}),
    ));
    h.app.control_queue.push(request(2, "ui.inspect", json!({})));
    h.app.control_queue.push(request(3, "ui.screenshot", json!({"path": dir.join("shot.png").to_string_lossy()})));
    let mut hidden = RawInput::default();
    hidden.viewports.insert(ViewportId::ROOT, egui::ViewportInfo { minimized: Some(true), ..Default::default() });
    let ctx = h.ctx.clone();
    let _ = ctx.run_logic(&hidden, |ctx| crate::control::background(&mut h.app, ctx));
    // #3926: the save is written on a worker, so the pass answers what comes after it meanwhile.
    let inspected = rx.try_recv().unwrap();
    assert_eq!(inspected.id, json!(2));
    assert!(inspected.result.is_ok(), "the interface's state: {:?}", inspected.result);
    assert!(rx.try_recv().is_err(), "the save is still being written, and a capture queues for a forced hidden paint");
    let mut status = |ticket: &str| crate::control::handle(&mut h.app, &ctx, "save.status", &json!({"ticket": ticket})).unwrap();
    assert_eq!(status("mine")["state"], "saving");
    assert_eq!(status("theirs")["state"], "unknown", "another client's ticket isn't this save");
    crate::control_async::finish_saves(&mut h.app);
    let saved = rx.try_recv().unwrap();
    assert_eq!(saved.id, json!(1));
    assert!(saved.result.is_ok() && path.exists(), "saved while hidden: {:?}", saved.result);
    let done = crate::control::handle(&mut h.app, &ctx, "save.status", &json!({"ticket": "mine"})).unwrap();
    assert_eq!((&done["state"], &done["ok"], &done["result"]), (&json!("done"), &json!(true), &saved.result.unwrap()), "how it ended: {done}");
    assert_eq!(h.app.capture.shots.len(), 1, "one admitted capture");
    assert!(h.app.control_queue.is_empty(), "nothing waits for the window");
    // Its deadline expires it once, with the same error the transport used to get.
    h.app.clock.set_test_now(Some(h.time + crate::control::SHOT_TIMEOUT + 1.0));
    let _ = ctx.run_logic(&hidden, |ctx| crate::control::background(&mut h.app, ctx));
    let shot = rx.try_recv().expect("expired");
    assert_eq!(shot.id, json!(3));
    assert!(shot.result.unwrap_err().contains("didn't deliver a screenshot"), "a capture needs paint");
    assert!(h.app.capture.shots.is_empty(), "released after its deadline");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #3926: saves sent by two clients each keep their own outcome under their own ticket; a third,
/// given up on while it waited in the queue behind them, never starts.
#[test]
fn each_queued_save_answers_for_its_own_ticket() {
    let dir = std::env::temp_dir().join(format!("figcraft-ticket-saves-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| dir.join(format!("{name}.figcraft"));
    let (mut h, _) = document();
    h.settle();
    let (tx, rx) = std::sync::mpsc::channel();
    let save = |id: u64, name: &str| ControlRequest {
        roots: None,
        id: json!(id),
        method: "engine.execute".into(),
        params: json!({"command": "file.save", "params": {"path": file(name).to_string_lossy()}, "ticket": name}),
        reply: tx.clone(),
        state: Default::default(),
    };
    let given_up = save(3, "c");
    let gate = given_up.state.clone();
    h.app.control_queue.extend([save(1, "a"), save(2, "b"), given_up]);
    let mut hidden = RawInput::default();
    hidden.viewports.insert(ViewportId::ROOT, egui::ViewportInfo { minimized: Some(true), ..Default::default() });
    let ctx = h.ctx.clone();
    let _ = ctx.run_logic(&hidden, |ctx| crate::control::background(&mut h.app, ctx));
    assert_eq!(h.app.control_queue.len(), 2, "the later saves wait for the one being written");
    // The client stopped waiting for its reply (the transport's timeout).
    gate.cancel_if_open();
    // Each save finishes, and the next logic pass starts what waited behind it.
    for _ in 0..2 {
        crate::control_async::finish_saves(&mut h.app);
        let _ = ctx.run_logic(&hidden, |ctx| crate::control::background(&mut h.app, ctx));
    }
    crate::control_async::finish_saves(&mut h.app);
    assert!(h.app.control_queue.is_empty(), "nothing still waits");
    let replies: Vec<_> = rx.try_iter().collect();
    assert_eq!(replies.iter().map(|r| r.id.clone()).collect::<Vec<_>>(), [json!(1), json!(2)], "the given-up save is not answered");
    let mut status = |ticket: &str| crate::control::handle(&mut h.app, &ctx, "save.status", &json!({"ticket": ticket})).unwrap();
    for (ticket, reply) in ["a", "b"].into_iter().zip(&replies) {
        let done = status(ticket);
        assert_eq!((&done["state"], &done["ok"]), (&json!("done"), &json!(true)), "{ticket}: {done}");
        assert_eq!(Some(&done["result"]), reply.result.as_ref().ok(), "{ticket} keeps its own outcome");
        assert!(file(ticket).exists());
    }
    assert_ne!(status("a")["result"], status("b")["result"], "each its own file");
    assert_eq!(status("c")["state"], "unknown", "never started");
    assert!(!file("c").exists(), "a save given up on before it started writes nothing");
    // Answers are kept a while, then forgotten without another save.
    crate::control_async::age_tickets(&mut h.app, Duration::from_secs(16 * 60));
    let aged = crate::control::handle(&mut h.app, &ctx, "save.status", &json!({"ticket": "a"})).unwrap();
    assert_eq!(aged["state"], "unknown", "too long ago");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #1906: under Wayland a minimised window still reports itself visible (no `minimized`, no
/// `occluded`) and draws no frames; eframe runs only its logic. A request waiting for that
/// window's frame is answered from the logic passes once the window has drawn nothing for
/// [`crate::control::NOT_DRAWING_AFTER`], instead of timing out after 60 s. A window that draws
/// keeps answering from its frame.
#[test]
fn a_window_that_stopped_drawing_answers_from_its_logic_passes() {
    let (mut h, text) = document();
    h.settle();
    h.time += 120.0;
    h.app.clock.set_test_now(Some(h.time));
    let (tx, rx) = std::sync::mpsc::channel();
    let rename = |id: u64, name: &str| ControlRequest {
        roots: None,
        id: json!(id),
        method: "engine.execute".into(),
        params: json!({"command": "node.set", "params": {"ids": [text.clone()], "props": {"name": name}}}),
        reply: tx.clone(),
        state: Default::default(),
    };
    let node = figcraft_doc::NodeId(text.as_u64().unwrap());
    let name = |h: &Harness| h.app.session.doc().unwrap().node(node).unwrap().name.clone();
    // What Wayland reports for a minimised window: nothing about its visibility.
    let unknown = RawInput::default();
    let ctx = h.ctx.clone();
    h.app.control_queue.push(rename(1, "while minimised"));
    let _ = ctx.run_logic(&unknown, |ctx| crate::control::background(&mut h.app, ctx));
    assert!(rx.try_recv().is_err(), "a window that may still draw answers from its frame");
    assert_eq!(h.app.control_queue.len(), 1);
    // No frame comes: the next logic pass answers.
    h.app.clock.set_test_now(Some(h.time + crate::control::NOT_DRAWING_AFTER + 0.05));
    let _ = ctx.run_logic(&unknown, |ctx| crate::control::background(&mut h.app, ctx));
    let reply = rx.try_recv().expect("answered while the window draws nothing");
    assert_eq!(reply.id, json!(1));
    assert!(reply.result.is_ok(), "{:?}", reply.result);
    assert_eq!(name(&h), "while minimised");
    assert!(h.app.control_queue.is_empty(), "nothing waits for the window");
    // Back on screen: a frame drawn after the wait began starts it again, and the frame answers.
    h.time += 1.0;
    h.app.clock.set_test_now(Some(h.time));
    h.app.control_queue.push(rename(2, "on screen"));
    let _ = ctx.run_logic(&unknown, |ctx| crate::control::background(&mut h.app, ctx));
    h.app.clock.set_test_now(Some(h.time + crate::control::NOT_DRAWING_AFTER + 0.05));
    h.frame(vec![]);
    let reply = rx.try_recv().expect("the frame answers");
    assert_eq!((reply.id, name(&h)), (json!(2), "on screen".to_string()));
}

#[test]
fn auto_save_writes_a_changed_file_then_rests() {
    let dir = std::env::temp_dir().join(format!("figcraft-auto-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("auto.figcraft").to_string_lossy().to_string();
    let (mut h, _) = document();
    h.run("file.save", json!({"path": path}));
    h.run("pref.autoSave", json!({"on": true}));
    h.assert_idle("a saved file");
    h.run("shape.rectangle", json!({"x": 500, "y": 300, "width": 40, "height": 40}));
    assert!(h.frame(vec![]) <= Duration::from_secs_f64(crate::AUTO_SAVE_SECS), "wakes up to save it");
    assert!(h.app.session.ds().unwrap().is_dirty(), "not saved at once");
    // Another change restarts the wait.
    h.time += crate::AUTO_SAVE_SECS - 0.5;
    h.run("shape.rectangle", json!({"x": 600, "y": 300, "width": 40, "height": 40}));
    h.frame(vec![]);
    h.time += 1.0;
    h.frame(vec![]);
    assert!(h.app.ui.auto_saving.is_empty() && h.app.session.ds().unwrap().is_dirty(), "waits for a pause in the changes");
    h.time += crate::AUTO_SAVE_SECS;
    // The file is encoded on a thread of its own, then written.
    let start = Instant::now();
    while h.app.session.ds().unwrap().is_dirty() {
        assert!(start.elapsed() < Duration::from_secs(20), "saved");
        let delay = h.frame(vec![]);
        assert!(h.app.ui.auto_saving.is_empty() || delay <= Duration::from_millis(100), "looks again for the file being encoded");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": path})).unwrap();
    let ds = t.ds().unwrap();
    assert!(ds.doc.page_content_bounds(ds.page).unwrap().x1 >= 640.0, "the new rectangles are in the file");
    h.assert_idle("an auto-saved file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Asserts a hidden logic tick runs background work and advances the autosave deadline
/// without counting a UI frame, and is idempotent at the same time.
#[test]
fn a_hidden_logic_tick_runs_background_work_but_counts_no_ui_frame() {
    let (mut h, _) = document();
    h.settle();
    let frames = h.app.frame_stats.frames;
    let deadline_before = h.app.ui.next_autosave;
    h.time += crate::AUTOSAVE_SECS + 1.0;
    h.app.clock.set_test_now(Some(h.time));
    let mut input = RawInput::default();
    input.viewports.insert(ViewportId::ROOT, egui::ViewportInfo { minimized: Some(true), ..Default::default() });
    let ctx = h.ctx.clone();
    let _ = ctx.run_logic(&input, |ctx| h.app.background_tick(ctx));
    assert_eq!(h.app.frame_stats.frames, frames, "a logic-only tick is not a UI frame");
    let deadline = h.app.ui.next_autosave;
    assert!(deadline > deadline_before + crate::AUTOSAVE_SECS - 1.0, "the autosave deadline advanced");
    // Repeating the same due instant does not advance it again (consumed/deadline-driven work).
    let _ = ctx.run_logic(&input, |ctx| h.app.background_tick(ctx));
    assert_eq!(h.app.ui.next_autosave, deadline, "idempotent at the same monotonic time");
}

/// Asserts a discarded sizing pass counts one drawn frame, not one per pass.
#[test]
fn a_discarded_sizing_pass_sets_up_and_counts_one_frame_only() {
    let (mut h, _) = document();
    h.settle();
    let frames = h.app.frame_stats.frames;
    let input =
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(h.time + 1.0 / 60.0), ..Default::default() };
    let mut passes = 0;
    let app = &mut h.app;
    app.before_input(&h.ctx);
    let mut out = h.ctx.run_ui(input, |ui| {
        passes += 1;
        app.ui(ui);
        if passes == 1 {
            ui.ctx().request_discard("test sizing pass");
        }
    });
    out.textures_delta.clear();
    assert_eq!(passes, 2, "egui reran the frame");
    assert_eq!(app.frame_stats.frames, frames + 1, "one frame was drawn, not one per pass");
}

#[test]
fn a_rename_started_while_minimized_waits_for_the_layers_panel_quietly() {
    let (mut h, _) = document();
    let r = h.run("shape.rectangle", json!({"x": 500, "y": 500, "width": 40, "height": 40}));
    h.run("view.minimize", json!({"on": true}));
    h.settle();
    // What Cmd/Ctrl+R leaves: the field opens when the layers panel next draws, which a minimized
    // interface doesn't do; no frame is asked for meanwhile.
    h.app.ui.rename = Some(crate::panels::layers::Rename { id: id(&r), start: true });
    h.assert_idle("a rename started while the interface is minimized");
    h.run("view.minimize", json!({"on": false}));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    assert!(h.app.ui.rename.is_some_and(|r| !r.start), "the field opened once the interface expanded");
}

/// An auto-save whose file may not record every font its text uses says so, as a Save does (#1025).
#[test]
fn auto_save_says_when_the_font_record_may_be_incomplete() {
    let dir = std::env::temp_dir().join(format!("figcraft-auto-save-fonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fonts.figcraft").to_string_lossy().to_string();
    let mut s = Session::new();
    let layer = figcraft_engine::params::id_of(&s.execute("text.create", &json!({"x": 0, "y": 0, "text": "Bound"})).unwrap()["id"]).unwrap();
    // Two collections of 65 modes each: more combinations than a save checks.
    for (collection, var, key) in [("Families", "Family", "fontFamily"), ("Styles", "Style", "fontStyle")] {
        let modes: Vec<String> = (0..65).map(|i| format!("M{i}")).collect();
        s.execute("variable.createCollection", &json!({"name": collection, "modes": modes})).unwrap();
        s.execute("variable.create", &json!({"collection": collection, "name": var, "type": "string", "value": var})).unwrap();
        let id = s.doc().unwrap().variables.get(var).unwrap().id.clone();
        s.doc_mut().unwrap().get_mut(layer).unwrap().bound.insert(key.into(), id);
    }
    let mut h = Harness::new(s);
    h.run("file.save", json!({"path": path}));
    h.run("pref.autoSave", json!({"on": true}));
    h.app.ui.toast = None;
    h.run("shape.rectangle", json!({"x": 500, "y": 300, "width": 40, "height": 40}));
    h.frame(vec![]);
    h.time += crate::AUTO_SAVE_SECS + 1.0;
    let start = Instant::now();
    while h.app.session.ds().unwrap().is_dirty() {
        assert!(start.elapsed() < Duration::from_secs(20), "saved");
        h.frame(vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    let toast = h.app.ui.toast.as_ref().map(|(t, _)| t.clone()).unwrap_or_default();
    assert!(toast.contains("font record"), "{toast:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
