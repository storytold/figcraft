//! Timer music: the play/stop state machine following the shared timer, and the settings kept
//! with each person's preferences.

use figcraft_doc::BoardTimer;
use serde_json::json;

use crate::board_tests::board;
use crate::collab_live_tests::Room;
use crate::timer_music::{Cue, MusicPlayer, TimerMusic, Track, running_left};
use crate::{Prefs, Session};

fn running(s: &Session) -> bool {
    running_left(s.docs.iter().map(|d| d.doc.as_ref()), crate::cmd::facilitate::now_ms()).is_some()
}

#[test]
fn music_follows_the_timer_through_start_pause_resume_add_and_stop() {
    let mut s = board();
    let music = TimerMusic::default();
    let mut player = MusicPlayer::default();
    assert_eq!(player.step(running(&s), &music), None, "no timer, no music");
    s.execute("board.timer", &json!({"action": "start", "minutes": 3})).unwrap();
    assert!(matches!(player.step(running(&s), &music), Some(Cue::Play { track: Track::Calm, .. })));
    assert_eq!(player.step(running(&s), &music), None, "it plays on without being asked again");
    s.execute("board.timer", &json!({"action": "pause"})).unwrap();
    assert_eq!(player.step(running(&s), &music), Some(Cue::Stop));
    assert_eq!(player.step(running(&s), &music), None);
    s.execute("board.timer", &json!({"action": "resume"})).unwrap();
    assert!(matches!(player.step(running(&s), &music), Some(Cue::Play { .. })));
    // A minute more changes when it ends, not the music.
    s.execute("board.timer", &json!({"action": "add"})).unwrap();
    assert_eq!(player.step(running(&s), &music), None);
    s.execute("board.timer", &json!({"action": "stop"})).unwrap();
    assert_eq!(player.step(running(&s), &music), Some(Cue::Stop));
    assert!(!player.playing());
}

#[test]
fn music_stops_when_the_timer_runs_out_or_on_a_design_file() {
    let mut s = board();
    // Run out: the timer stays (red at 0:00) but the music stops.
    s.doc_mut().unwrap().timer = Some(BoardTimer::Running { ends: 1 });
    assert!(!running(&s));
    // A board's running timer counts while another file is in front.
    let now = crate::cmd::facilitate::now_ms();
    s.doc_mut().unwrap().timer = Some(BoardTimer::Running { ends: now + 60_000 });
    s.execute("file.new", &json!({})).unwrap();
    let left = running_left(s.docs.iter().map(|d| d.doc.as_ref()), now).unwrap();
    assert!(left > 0 && left <= 60_000);
    // A design file never has a board timer counting, whatever its data says.
    let mut design = s.doc().unwrap().clone();
    design.timer = Some(BoardTimer::Running { ends: now + 60_000 });
    assert_eq!(running_left([&design], now), None);
}

#[test]
fn every_client_follows_the_shared_timer_with_its_own_settings() {
    let mut s = board();
    s.execute("board.timer", &json!({"action": "start", "minutes": 5})).unwrap();
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 11);
    // Each person's own choice: one hears Focus, the other muted it.
    let loud = TimerMusic { track: Track::Focus, ..TimerMusic::default() };
    let muted = TimerMusic { muted: true, ..TimerMusic::default() };
    let (mut a, mut b) = (MusicPlayer::default(), MusicPlayer::default());
    assert!(matches!(a.step(running(room.s(0)), &loud), Some(Cue::Play { track: Track::Focus, .. })));
    assert_eq!(b.step(running(room.s(1)), &muted), None);
    // A pause on one client silences the other once the timer reaches it.
    room.s(1).execute("board.timer", &json!({"action": "pause"})).unwrap();
    room.settle();
    assert_eq!(a.step(running(room.s(0)), &loud), Some(Cue::Stop));
    room.s(0).execute("board.timer", &json!({"action": "resume"})).unwrap();
    room.settle();
    assert!(matches!(a.step(running(room.s(0)), &loud), Some(Cue::Play { .. })));
    assert!(matches!(b.step(running(room.s(1)), &TimerMusic::default()), Some(Cue::Play { .. })), "unmuted, it plays");
    room.s(1).execute("board.timer", &json!({"action": "stop"})).unwrap();
    room.settle();
    assert_eq!(a.step(running(room.s(0)), &loud), Some(Cue::Stop));
}

#[test]
fn muting_the_volume_and_the_track_change_what_plays() {
    let mut player = MusicPlayer::default();
    let mut music = TimerMusic::default();
    assert!(matches!(player.step(true, &music), Some(Cue::Play { .. })));
    music.volume = 0.2;
    assert_eq!(player.step(true, &music), Some(Cue::Volume(0.2)), "louder or softer without starting over");
    music.track = Track::Upbeat;
    assert!(matches!(player.step(true, &music), Some(Cue::Play { track: Track::Upbeat, .. })));
    music.muted = true;
    assert_eq!(player.step(true, &music), Some(Cue::Stop));
    assert_eq!(player.step(true, &music), None, "muted: nothing starts while the timer runs");
    music.muted = false;
    assert!(matches!(player.step(true, &music), Some(Cue::Play { track: Track::Upbeat, .. })));
    music.volume = 0.0;
    assert_eq!(player.step(true, &music), Some(Cue::Stop), "no volume is silence too");
}

#[test]
fn without_sound_output_the_player_asks_once_per_start() {
    let mut player = MusicPlayer::default();
    let mut music = TimerMusic::default();
    assert!(matches!(player.step(true, &music), Some(Cue::Play { .. })));
    player.refused();
    assert!(player.is_silent() && !player.playing());
    music.volume = 0.9;
    assert_eq!(player.step(true, &music), None, "nothing to make louder");
    assert_eq!(player.step(false, &music), None, "nothing to silence");
    assert!(!player.is_silent());
    // The next start tries again.
    assert!(matches!(player.step(true, &music), Some(Cue::Play { .. })));
}

#[test]
fn timer_music_sets_and_reads_back_the_preferences() {
    let mut s = Session::new();
    let r = s.execute("board.timerMusic", &json!({})).unwrap();
    assert_eq!((r["track"].as_str(), r["muted"].as_bool()), (Some("calm"), Some(false)));
    assert_eq!(r["tracks"].as_array().map(Vec::len), Some(Track::ALL.len()));
    assert!(!s.prefs_unsaved, "reading it changes nothing");
    s.execute("board.timerMusic", &json!({"track": "Focus", "volume": 30, "muted": true})).unwrap();
    assert_eq!(s.prefs.timer_music, TimerMusic { track: Track::Focus, volume: 0.3, muted: true });
    assert!(s.prefs_unsaved, "kept at once");
    // Refused, and nothing changes.
    let before = s.prefs.timer_music;
    for p in [json!({"track": "jazz"}), json!({"volume": "loud"}), json!({"muted": "maybe"}), json!({"track": 2})] {
        assert!(s.execute("board.timerMusic", &p).is_err(), "{p}");
    }
    assert_eq!(s.prefs.timer_music, before);
    s.execute("board.timerMusic", &json!({"reset": true})).unwrap();
    assert_eq!(s.prefs.timer_music, TimerMusic::default());
}

#[test]
fn saved_timer_music_survives_a_restart_and_hand_edits() {
    let p = Prefs { timer_music: TimerMusic { track: Track::Upbeat, volume: 0.25, muted: true }, ..Prefs::default() };
    let back: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.timer_music, p.timer_music);
    let back: Prefs = serde_json::from_value(json!({"nudge_small": 3.0, "timer_music": {"track": "polka"}})).unwrap();
    assert_eq!((back.nudge_small, back.timer_music), (3.0, TimerMusic::default()));
    let back: Prefs = serde_json::from_value(json!({"timer_music": {"volume": 7, "muted": true}})).unwrap();
    assert!(back.timer_music.volume <= 1.0 && back.timer_music.muted);
}
