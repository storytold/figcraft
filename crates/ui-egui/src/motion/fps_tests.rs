//! The timeline's frame-rate readout, driven through egui headless: it shows the frames playback
//! draws next to the page's target while the animation plays, follows a slower frame rate, and
//! goes away with playback, after which the idle timeline asks for no frames.

use std::time::Duration;

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, ViewportId, pos2};
use figcraft_doc::NodeId;
use figcraft_doc::anim::motion::{Clip, ClipKind, ClipMode};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, texts};

/// A rectangle with one clip, selected, with the timeline open on a 1440×900 screen.
fn setup() -> Ui {
    // Scanned before the first frame, as the idle tests do: the scan makes the canvas render again.
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let v = s.execute("node.create", &json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    let layer = NodeId(v["id"].as_u64().unwrap());
    {
        let doc = s.doc_mut().unwrap();
        if let Some(n) = doc.node_mut(layer) {
            n.motion.clips.push(Clip::new(ClipKind::Position, ClipMode::In).delay(0).dur(500));
            n.motion.normalize();
        }
        doc.mark_dirty([layer]);
    }
    // A long, looping timeline, so playback doesn't end while the test watches it.
    let page = s.page().unwrap();
    let tl = s.doc_mut().unwrap().timelines.entry(page).or_default();
    tl.duration_ms = 60_000;
    tl.looping = true;
    s.execute("select.set", &json!({"ids": [layer]})).unwrap();
    let mut u = Ui::new(s);
    crate::motion::set_open(&mut u.app, true);
    u
}

/// One frame: the readout it drew (measured and target), and the repaint delay it asked for.
fn frame(u: &mut Ui, events: Vec<Event>) -> (Option<(Option<f64>, u32)>, Duration) {
    // Raw input: the harness's usual frame sends a modifiers event, and any event asks for a frame.
    let out = u.frame_raw(RawInput { events, ..Default::default() });
    let delay = out.viewport_output.get(&ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
    let readout = texts(&flat(&out.shapes)).into_iter().find_map(|(s, _, _)| {
        let (measured, target) = s.strip_suffix(" fps")?.split_once(" / ")?;
        Some((measured.parse().ok(), target.parse().ok()?))
    });
    (readout, delay)
}

/// Frames with no input until the window stops asking for any (the canvas render aside).
fn settle(u: &mut Ui) {
    let mut quiet = 0;
    let mut d = Duration::ZERO;
    for _ in 0..500 {
        let rendering = crate::idle_tests::wait_for_render(&u.app);
        d = frame(u, vec![]).1;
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

/// Plays `n` frames `step` seconds apart on the app's frame clock; the last readout.
fn play_at(u: &mut Ui, step: f64, n: usize) -> (Option<f64>, u32) {
    let mut last = None;
    for _ in 0..n {
        // The harness adds 1/60 s itself; move the clock so the frames land `step` apart.
        let now = u.app.clock.now();
        u.advance_clock(now + step - 1.0 / 60.0);
        let (readout, delay) = frame(u, vec![]);
        assert!(delay < Duration::from_secs(1), "playback must keep the frames coming: {delay:?}");
        last = readout;
    }
    last.expect("a frame-rate readout while the animation plays")
}

#[test]
fn the_readout_shows_while_playing_and_the_idle_timeline_draws_nothing() {
    let mut u = setup();
    settle(&mut u);
    for _ in 0..10 {
        let (readout, delay) = frame(&mut u, vec![]);
        assert!(readout.is_none(), "no readout while the timeline is stopped");
        assert!(delay >= Duration::from_secs(1), "an idle timeline asked for a frame in {delay:?}: {:?}", u.ctx.repaint_causes());
    }

    play_pause(&mut u);
    assert!(u.app.ui.motion.playing, "the play button starts playback");
    let (fast, target) = play_at(&mut u, 1.0 / 60.0, 90);
    assert_eq!(target, 60, "the page's own rate is shown beside the measured one");
    let fast = fast.expect("a measured rate after 90 frames");
    let (slow, _) = play_at(&mut u, 1.0 / 20.0, 60);
    let slow = slow.expect("a measured rate after 60 frames");
    assert!(slow < fast, "drawing fewer frames a second reads lower: {slow} vs {fast}");
    assert!(slow > 0.0);

    play_pause(&mut u);
    assert!(!u.app.ui.motion.playing, "the pause button stops playback");
    settle(&mut u);
    for _ in 0..10 {
        let (readout, delay) = frame(&mut u, vec![]);
        assert!(readout.is_none(), "the readout goes away with playback");
        assert!(delay >= Duration::from_secs(1), "a stopped timeline asked for a frame in {delay:?}: {:?}", u.ctx.repaint_causes());
    }
}
