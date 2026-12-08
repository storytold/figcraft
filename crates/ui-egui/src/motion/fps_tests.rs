//! The timeline's frame-rate readout. The meter counts new canvas images, not UI passes; driven
//! through egui headless, the readout shows the rate playback draws at next to the page's target,
//! a rerun pass doesn't count twice, and it goes away with playback, after which the idle timeline
//! asks for no frames.

use std::time::Duration;

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, ViewportId, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_doc::anim::motion::{Clip, ClipKind, ClipMode};
use figcraft_engine::Session;
use serde_json::json;

use crate::idle_tests::wait_for_render;
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, texts};
use crate::motion::FpsMeter;

/// The page's own frame rate, not the default, so the readout must take it from the page.
const TARGET: u32 = 24;

#[test]
fn ui_passes_that_show_no_new_image_are_not_frames() {
    let mut m = FpsMeter::default();
    // The UI draws at 60 Hz, but a new image arrives only every third pass.
    for i in 0..120u64 {
        m.tick(i / 3, i as f64 / 60.0);
    }
    let fps = m.fps().expect("a rate");
    assert!((fps - 20.0).abs() < 1.0, "{fps}");
}

#[test]
fn a_rate_slower_than_the_window_still_reads() {
    let mut m = FpsMeter::default();
    for i in 0..4u64 {
        m.tick(i, i as f64 * 2.0);
    }
    let fps = m.fps().expect("a rate with frames 2 s apart");
    assert!((fps - 0.5).abs() < 0.01, "{fps}");
}

#[test]
fn the_rate_falls_while_no_new_image_comes() {
    let mut m = FpsMeter::default();
    let mut t = 0.0;
    for i in 0..60u64 {
        t = i as f64 / 60.0;
        m.tick(i, t);
    }
    let before = m.fps().expect("a rate");
    // The UI keeps drawing, but the canvas keeps showing the same image.
    let mut readings = Vec::new();
    for _ in 0..120 {
        t += 1.0 / 60.0;
        m.tick(59, t);
        readings.push(m.fps().expect("a rate"));
    }
    assert!(readings.windows(2).all(|w| w[1] <= w[0]), "a stall never reads higher: {readings:?}");
    let after = *readings.last().unwrap();
    assert!(after < 1.0 && after < before, "two seconds without an image: {before} -> {after}");
}

/// A rectangle sliding in over the whole timeline, selected, with the timeline open on a 1440×900
/// screen.
fn setup() -> Ui {
    // Scanned before the first frame, as the idle tests do: the scan makes the canvas render again.
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let v = s.execute("node.create", &json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    let layer = NodeId(v["id"].as_u64().unwrap());
    {
        let doc = s.doc_mut().unwrap();
        if let Some(n) = doc.node_mut(layer) {
            n.motion.clips.push(Clip::new(ClipKind::Position, ClipMode::In).delay(0).dur(60_000));
            n.motion.normalize();
        }
        doc.mark_dirty([layer]);
    }
    // A long, looping timeline, so playback doesn't end while the test watches it.
    let page = s.page().unwrap();
    let tl = s.doc_mut().unwrap().timelines.entry(page).or_default();
    tl.duration_ms = 60_000;
    tl.looping = true;
    tl.fps = TARGET;
    s.execute("select.set", &json!({"ids": [layer]})).unwrap();
    let mut u = Ui::new(s);
    crate::motion::set_open(&mut u.app, true);
    u
}

/// The readout drawn by `out` (measured and target), and the repaint delay it asked for.
fn read(out: &egui::FullOutput) -> (Option<(Option<f64>, u32)>, Duration) {
    let delay = out.viewport_output.get(&ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
    let readout = texts(&flat(&out.shapes)).into_iter().find_map(|(s, _, _)| {
        let (measured, target) = s.strip_suffix(" fps")?.split_once(" / ")?;
        Some((measured.parse().ok(), target.parse().ok()?))
    });
    (readout, delay)
}

/// One frame with no input. Raw input: the harness's usual frame sends a modifiers event, and any
/// event asks for a frame.
fn frame(u: &mut Ui) -> (Option<(Option<f64>, u32)>, Duration) {
    read(&u.frame_raw(RawInput::default()))
}

/// Frames with no input until the window stops asking for any (the canvas render aside).
fn settle(u: &mut Ui) {
    let mut quiet = 0;
    let mut d = Duration::ZERO;
    for _ in 0..500 {
        let rendering = wait_for_render(&u.app);
        d = frame(u).1;
        quiet = if d >= Duration::from_secs(1) && !rendering { quiet + 1 } else { 0 };
        if quiet >= 3 {
            return;
        }
    }
    panic!("the timeline kept asking for frames ({d:?}): {:?}", u.ctx.repaint_causes());
}

/// Click the timeline's play / pause button.
fn play_pause(u: &mut Ui) {
    let p: Pos2 = pos2(15.0, 900.0 - crate::motion::timeline::HEIGHT + 47.0 / 2.0);
    u.frame(vec![Event::PointerMoved(p)]);
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
}

/// Plays `n` frames `step` seconds apart on the app's frame clock, each with the render it asked
/// for finished before the next (egui reruns each pass when `discard`); the last readout.
fn play_at(u: &mut Ui, step: f64, n: usize, discard: bool) -> (f64, u32) {
    let mut last = None;
    for _ in 0..n {
        wait_for_render(&u.app);
        // The harness adds 1/60 s itself; move the clock so the frames land `step` apart.
        let now = u.app.clock.now();
        u.advance_clock(now + step - 1.0 / 60.0);
        let out = if discard { u.frame_raw_with_discard(RawInput::default()) } else { u.frame_raw(RawInput::default()) };
        let (readout, delay) = read(&out);
        assert!(delay < Duration::from_secs(1), "playback must keep the frames coming: {delay:?}");
        last = readout;
    }
    let (measured, target) = last.expect("a frame-rate readout while the animation plays");
    (measured.expect("a measured rate"), target)
}

/// One frame `1/60 s` after the last, which egui runs twice (the first pass discarded), with a new
/// image going on screen in each pass: only the second is ever presented.
fn frame_with_two_images(u: &mut Ui, next: &mut u64) -> egui::FullOutput {
    let t = u.app.clock.now() + 1.0 / 60.0;
    u.advance_clock(t);
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(t), ..Default::default() };
    let Ui { ctx, app, .. } = u;
    app.before_input(ctx);
    let mut out = ctx.run_ui(input, |ui| {
        app.ui(ui);
        *next += 1;
        app.canvas.set_tex_seq(*next);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a render arrives in each pass");
        }
    });
    out.textures_delta.clear();
    out
}

#[test]
fn images_taken_in_a_discarded_pass_are_not_frames() {
    let mut u = setup();
    play_pause(&mut u);
    assert!(u.app.ui.motion.playing);
    // Far above any request the real renders number, so every image is new.
    let mut next = 1 << 40;
    let mut last = None;
    for _ in 0..90 {
        last = read(&frame_with_two_images(&mut u, &mut next)).0;
    }
    let measured = last.and_then(|(m, _)| m).expect("a measured rate");
    assert!((55.0..=65.0).contains(&measured), "one presented image a frame at 60 Hz reads about 60: {measured}");
}

#[test]
fn closing_motion_forgets_the_last_playback() {
    let mut u = setup();
    play_pause(&mut u);
    play_at(&mut u, 1.0 / 60.0, 30, false);
    crate::motion::set_open(&mut u.app, false);
    crate::motion::set_open(&mut u.app, true);
    assert!(u.app.ui.motion.fps.fps().is_none(), "a reopened timeline starts its count again");
}

#[test]
fn the_readout_shows_while_playing_and_the_idle_timeline_draws_nothing() {
    let mut u = setup();
    settle(&mut u);
    for _ in 0..10 {
        let (readout, delay) = frame(&mut u);
        assert!(readout.is_none(), "no readout while the timeline is stopped");
        assert!(delay >= Duration::from_secs(1), "an idle timeline asked for a frame in {delay:?}: {:?}", u.ctx.repaint_causes());
    }

    play_pause(&mut u);
    assert!(u.app.ui.motion.playing, "the play button starts playback");
    let (fast, target) = play_at(&mut u, 1.0 / 60.0, 90, false);
    assert_eq!(target, TARGET, "the page's own rate is shown beside the measured one");
    assert!((55.0..=65.0).contains(&fast), "a new image every 1/60 s reads about 60: {fast}");
    let (slow, _) = play_at(&mut u, 1.0 / 20.0, 60, false);
    assert!((17.0..=23.0).contains(&slow), "a new image every 1/20 s reads about 20: {slow}");
    // A pass egui reruns shows the same image: it is not another frame.
    let (rerun, _) = play_at(&mut u, 1.0 / 60.0, 90, true);
    assert!((55.0..=65.0).contains(&rerun), "rerun passes must not count twice: {rerun}");

    play_pause(&mut u);
    assert!(!u.app.ui.motion.playing, "the pause button stops playback");
    settle(&mut u);
    for _ in 0..10 {
        let (readout, delay) = frame(&mut u);
        assert!(readout.is_none(), "the readout goes away with playback");
        assert!(delay >= Duration::from_secs(1), "a stopped timeline asked for a frame in {delay:?}: {:?}", u.ctx.repaint_causes());
    }
}
