//! Timer music in the app: what the sound output is asked to do as a board's timer starts,
//! pauses and stops, with music muted, and where there is no sound output; and the loops it plays.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_engine::timer_music::Track;
use serde_json::json;

use crate::Services;
use crate::board_ui_tests::board;
use crate::timer_music::{RATE, make};

/// A sound output that keeps what it was asked ("play", "volume", "stop"), or refuses to play,
/// or fails once it started (`failed`, set by the test).
struct Speaker {
    log: Log,
    works: bool,
    failed: Rc<std::cell::Cell<bool>>,
}

/// What the sound output was asked, in order.
type Log = Rc<RefCell<Vec<&'static str>>>;

impl Services for Speaker {
    fn sound(&self) -> bool {
        true
    }
    fn loop_play(&mut self, pcm: Arc<[f32]>, _rate: u32, _volume: f32) -> bool {
        assert!(!pcm.is_empty());
        self.log.borrow_mut().push("play");
        self.works
    }
    fn loop_volume(&mut self, _volume: f32) {
        self.log.borrow_mut().push("volume");
    }
    fn loop_stop(&mut self) {
        self.log.borrow_mut().push("stop");
    }
    fn loop_failed(&mut self) -> bool {
        self.failed.get()
    }
}

fn with_speaker(works: bool) -> (crate::layers_drag_tests::Ui, Log) {
    let (u, log, _) = with_failing_speaker(works);
    (u, log)
}

fn with_failing_speaker(works: bool) -> (crate::layers_drag_tests::Ui, Log, Rc<std::cell::Cell<bool>>) {
    let mut u = board();
    let log = Rc::new(RefCell::new(Vec::new()));
    let failed = Rc::new(std::cell::Cell::new(false));
    u.app.services = Box::new(Speaker { log: log.clone(), works, failed: failed.clone() });
    (u, log, failed)
}

/// An output that took the loop and failed afterwards (one that opens in the background) is
/// silent as if it had refused it: the popover says so, and the next start asks again.
#[test]
fn an_output_that_fails_after_starting_is_silent() {
    let (mut u, log, failed) = with_failing_speaker(true);
    u.app.run("board.timer", json!({"action": "start"}));
    u.frame(vec![]);
    assert!(!u.app.timer_music.is_silent());
    failed.set(true);
    u.frame(vec![]);
    assert!(u.app.timer_music.is_silent(), "the popover says there is no sound");
    assert_eq!(*log.borrow(), ["play", "stop"], "what is left of the output is closed");
    u.app.run("board.timer", json!({"action": "stop"}));
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play", "stop"], "nothing more to stop");
    failed.set(false);
    u.app.run("board.timer", json!({"action": "start"}));
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play", "stop", "play"], "asked again");
    assert!(!u.app.timer_music.is_silent());
}

/// The volume slider in the music settings follows the arrow keys once it has the keyboard.
#[test]
fn the_volume_follows_the_arrow_keys() {
    use egui::{Event, Key, Modifiers};
    let (mut u, _) = with_speaker(true);
    let ctx = u.ctx.clone();
    let draw = |u: &mut crate::layers_drag_tests::Ui, events: Vec<Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), events, ..Default::default() };
        ctx.run_ui(input, |ui| crate::timer_music::settings(&mut u.app, ui)).textures_delta.clear();
    };
    let press = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let slider = egui::Id::unique("board_timer_music_volume");
    draw(&mut u, vec![]);
    ctx.memory_mut(|m| m.request_focus(slider));
    draw(&mut u, vec![]);
    let before = u.app.session.prefs.timer_music.volume;
    draw(&mut u, vec![press(Key::ArrowRight)]);
    let louder = u.app.session.prefs.timer_music.volume;
    assert!(louder > before, "{before} → {louder}");
    draw(&mut u, vec![press(Key::ArrowLeft), press(Key::ArrowLeft)]);
    assert!(u.app.session.prefs.timer_music.volume < before);
    draw(&mut u, vec![press(Key::End)]);
    assert!(u.app.session.prefs.timer_music.volume > louder);
    assert!(ctx.memory(|m| m.has_focus(slider)), "the arrows leave the keyboard on the slider");
}

#[test]
fn the_music_starts_and_stops_with_the_timer() {
    let (mut u, log) = with_speaker(true);
    u.frame(vec![]);
    assert!(log.borrow().is_empty(), "no timer, no music");
    u.app.run("board.timer", json!({"action": "start", "minutes": 5}));
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play"], "played once, not every frame");
    u.app.run("board.timer", json!({"action": "add"}));
    u.app.run("board.timerMusic", json!({"volume": 0.2}));
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play", "volume"], "a minute more goes on with the music");
    u.app.run("board.timer", json!({"action": "pause"}));
    u.frame(vec![]);
    u.app.run("board.timer", json!({"action": "resume"}));
    u.frame(vec![]);
    u.app.run("board.timer", json!({"action": "stop"}));
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play", "volume", "stop", "play", "stop"]);
}

/// A hidden window draws no frames, only the logic-only tick: a pause from someone else in the
/// live session, or the countdown running out, still silences the music there.
#[test]
fn a_hidden_window_follows_a_remote_pause_and_the_timer_running_out() {
    use figcraft_doc::BoardTimer;
    let (mut u, log) = with_speaker(true);
    let ctx = u.ctx.clone();
    let now = figcraft_engine::cmd::facilitate::now_ms();
    // Started by someone else: the timer arrives in the document, not through a command.
    u.app.session.doc_mut().unwrap().timer = Some(BoardTimer::Running { ends: now + 60_000 });
    u.app.background_tick(&ctx);
    assert_eq!(*log.borrow(), ["play"]);
    u.app.session.doc_mut().unwrap().timer = Some(BoardTimer::Paused { left: 30_000 });
    u.app.background_tick(&ctx);
    assert_eq!(*log.borrow(), ["play", "stop"], "a remote pause");
    u.app.session.doc_mut().unwrap().timer = Some(BoardTimer::Running { ends: now + 60_000 });
    u.app.background_tick(&ctx);
    // Its end time has passed by the next tick (as if the window was woken at 0:00).
    u.app.session.doc_mut().unwrap().timer = Some(BoardTimer::Running { ends: now.saturating_sub(1) });
    u.app.background_tick(&ctx);
    assert_eq!(*log.borrow(), ["play", "stop", "play", "stop"], "run out");
}

#[test]
fn muted_or_without_sound_output_nothing_plays() {
    let (mut u, log) = with_speaker(true);
    u.app.run("board.timerMusic", json!({"muted": true}));
    u.app.run("board.timer", json!({"action": "start"}));
    u.frame(vec![]);
    assert!(log.borrow().is_empty(), "muted");
    u.app.run("board.timerMusic", json!({"muted": false}));
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play"], "unmuted while it runs: it starts");

    // The output refuses: asked once, and the popover can say there is no sound.
    let (mut u, log) = with_speaker(false);
    u.app.run("board.timer", json!({"action": "start"}));
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play"]);
    assert!(u.app.timer_music.is_silent());
    u.app.run("board.timer", json!({"action": "stop"}));
    u.frame(vec![]);
    assert_eq!(*log.borrow(), ["play"], "nothing played, nothing to stop");
}

/// The popover's music settings draw muted or not, with or without sound output, and change
/// nothing by being shown.
#[test]
fn the_music_settings_draw_in_every_state() {
    let draw = |u: &mut crate::layers_drag_tests::Ui| {
        let ctx = u.ctx.clone();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        ctx.run_ui(input, |ui| crate::timer_music::settings(&mut u.app, ui)).textures_delta.clear();
    };
    for works in [true, false] {
        let (mut u, _) = with_speaker(works);
        for muted in [false, true] {
            u.app.run("board.timerMusic", json!({"muted": muted, "track": "focus"}));
            let before = u.app.session.prefs.timer_music;
            draw(&mut u);
            assert_eq!(u.app.session.prefs.timer_music, before);
        }
    }
    // Where the output refused the loop, the popover says there is no sound.
    let (mut u, _) = with_speaker(false);
    u.app.run("board.timer", json!({"action": "start"}));
    u.frame(vec![]);
    assert!(u.app.timer_music.is_silent());
    draw(&mut u);
}

#[test]
fn each_loop_is_heard_and_its_own() {
    let loops: Vec<Vec<f32>> = Track::ALL.iter().map(|t| make(*t, RATE)).collect();
    for (pcm, track) in loops.iter().zip(Track::ALL) {
        let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.1 && peak <= 1.0, "{track:?}: audible, never clipped");
        assert!(pcm.len() > RATE as usize * 4, "{track:?}: long enough not to tire at once");
    }
    assert!(loops[0] != loops[1] && loops[1] != loops[2] && loops[0] != loops[2]);
    // The same loop every time it is made.
    assert!(make(Track::Upbeat, RATE) == loops[2]);
}
