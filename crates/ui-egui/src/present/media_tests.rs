//! Videos in the player: the playback options, video actions on a video layer's playhead and
//! video triggers, on the harness's clock (a frame is 1/60 s; the test clip is 0.3 s long).

use egui::{Key, pos2};
use figcraft_color::{ImageScaleMode, Paint};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui as Harness, id};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// Screen A holding a video layer with playback `options` and `interactions` (trigger, action) on
/// it, and screen B; A presented. An action's `dest` is "video" or "B".
fn presented(options: Value, interactions: &[(Value, Value)]) -> Harness {
    let mut s = Session::new();
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "A"})));
    let b = id(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 300, "height": 400, "name": "B"})));
    let video = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 64, "height": 64, "parent": a})));
    let bytes = figcraft_format::video::test_clip(&[30, 220, 120]).unwrap();
    let doc = s.doc_mut().unwrap();
    let (hash, ..) = figcraft_format::add_image(doc, bytes).unwrap();
    doc.get_mut(video).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
    let mut p = options;
    p["id"] = json!(video);
    ex(&mut s, "proto.videoPlayback", p);
    for (trigger, action) in interactions {
        let mut action = action.clone();
        action["dest"] = json!(if action["dest"] == "B" { b } else { video });
        ex(&mut s, "proto.interaction.add", json!({"id": video, "trigger": trigger, "action": action, "transition": {"type": "instant"}}));
    }
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u
}

fn key(k: &str) -> Value {
    json!({"type": "keyPress", "key": k})
}

fn op(op: &str) -> Value {
    json!({"type": "video", "op": op})
}

fn to_b() -> Value {
    json!({"type": "navigate", "dest": "B"})
}

fn presenter(u: &Harness) -> Value {
    u.app.inspect()["presenter"].clone()
}

/// The screen shown.
fn screen(u: &Harness) -> Value {
    presenter(u)["name"].clone()
}

/// The video's place (seconds in), whether it plays and whether it is muted.
fn video(u: &Harness) -> (f64, bool, bool) {
    let v = presenter(u)["videos"][0].clone();
    (v["time"].as_f64().unwrap_or(f64::NAN), v["playing"] == json!(true), v["muted"] == json!(true))
}

fn press(u: &mut Harness, k: Key) {
    u.key(pos2(700.0, 450.0), k);
}

#[test]
fn pause_holds_the_video_and_play_moves_it_on() {
    let mut u = presented(json!({}), &[(key("P"), op("pause")), (key("L"), op("play")), (key("M"), op("muteUnmute"))]);
    u.frames(6, Vec::new);
    press(&mut u, Key::P);
    let (held, playing, muted) = video(&u);
    assert!(held > 0.0 && !playing, "it played until paused: {held}");
    assert!(muted, "videos start muted");
    u.frames(8, Vec::new);
    assert_eq!(video(&u).0, held, "a paused video stays where it is");
    press(&mut u, Key::L);
    u.frames(4, Vec::new);
    let (moved, playing, _) = video(&u);
    assert!(playing && moved > held, "played again it moves on from there: {held} → {moved}");
    press(&mut u, Key::M);
    assert!(!video(&u).2, "mute/unmute flips the state (no sound is played either way)");
}

#[test]
fn without_autoplay_a_video_waits_for_play() {
    let skip = json!({"type": "video", "op": "skipForward", "secs": 0.1});
    let mut u = presented(json!({"autoplay": false}), &[(key("L"), op("play")), (key("F"), skip)]);
    u.frames(10, Vec::new);
    assert_eq!(video(&u), (0.0, false, true), "it shows its first frame");
    press(&mut u, Key::F);
    let (skipped, playing, _) = video(&u);
    assert!(skipped > 0.05 && !playing, "a skip moves it without playing it: {skipped}");
    press(&mut u, Key::L);
    u.frames(3, Vec::new);
    let (at, playing, _) = video(&u);
    assert!(playing && at > skipped, "{skipped} → {at}");
}

#[test]
fn a_video_that_doesnt_loop_holds_its_last_frame_and_fires_after_video_ends() {
    let mut u = presented(json!({"loop": false}), &[]);
    u.frames(30, Vec::new);
    let (at, playing, _) = video(&u);
    assert!(!playing && at > 0.2 && at < 0.3, "held on its last frame: {at}");

    let mut u = presented(json!({"loop": false}), &[(json!({"type": "afterVideoEnds"}), to_b())]);
    u.frames(8, Vec::new);
    assert_eq!(screen(&u), json!("A"), "not before its end");
    u.frames(20, Vec::new);
    assert_eq!(screen(&u), json!("B"), "after its end");
}

#[test]
fn a_video_reaching_a_time_fires_but_a_skip_past_it_does_not() {
    let at = json!({"type": "videoTime", "secs": 0.2});
    let skip = json!({"type": "video", "op": "skipTo", "secs": 0.25});
    let mut u = presented(json!({"autoplay": false}), &[(key("T"), skip), (at.clone(), to_b())]);
    press(&mut u, Key::T);
    u.frames(5, Vec::new);
    assert_eq!(screen(&u), json!("A"), "skipping past the time isn't reaching it");

    let mut u = presented(json!({}), &[(at, to_b())]);
    u.frames(6, Vec::new);
    assert_eq!(screen(&u), json!("A"), "not before the time");
    u.frames(12, Vec::new);
    assert_eq!(screen(&u), json!("B"), "playing through the time fires it");
}
