//! Videos in the player: the playback options, video actions on a video layer's playhead and
//! video triggers, on the harness's clock (a frame is 1/60 s; the test clip is 0.3 s long).

use egui::{Key, pos2};
use figcraft_color::{ImageScaleMode, Paint};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui as Harness, id};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// Screen A holding a video layer with playback `options` and `interactions` (trigger, action) on
/// it, and screen B; A presented. An action's `dest` is "video" or "B".
fn presented(options: Value, interactions: &[(Value, Value)]) -> Harness {
    presented_clip(figcraft_format::video::test_clip(&[30, 220, 120]).unwrap(), options, interactions)
}

/// [`presented`], the video layer filled with the video file `bytes`.
fn presented_clip(bytes: Vec<u8>, options: Value, interactions: &[(Value, Value)]) -> Harness {
    let mut s = Session::new();
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "A"})));
    let b = id(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 300, "height": 400, "name": "B"})));
    let video = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 64, "height": 64, "parent": a})));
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

/// The grey the presenter last drew at the video's middle: the red of screen A's newest uploaded
/// picture there (the video layer is 64 × 64 at 20, 20 on the 300 × 400 screen).
fn shown_grey(u: &Harness) -> u8 {
    let p = u.app.ui.present.as_ref().expect("presenting");
    let (_, img) = p.uploaded.iter().rev().find(|(id, _)| id.is_some()).expect("screen A was drawn");
    let [w, h] = img.size;
    let (x, y) = (52 * w / 300, 52 * h / 400);
    img.pixels[y * w + x].r()
}

/// Steps the harness a frame at a time until the video has played into `lo..hi` seconds (as the
/// presenter counts them: a looping video's time runs on past its end).
fn play_until(u: &mut Harness, lo: f64, hi: f64) {
    for _ in 0..120 {
        let at = video(u).0;
        if (lo..hi).contains(&at) {
            return;
        }
        assert!(at < hi, "it played past {hi}: {at}");
        u.frame(Vec::new());
    }
    panic!("it never reached {lo}: {}", video(u).0);
}

#[test]
fn a_vp8_webm_fill_plays_by_its_options() {
    // Three frames 0.1 s apart: dark, light, mid grey; 0.3 s in all.
    let vp8 = || figcraft_format::video::test_vp8_webm(&[30, 220, 120]).unwrap();
    let (dark, light, mid) = (|g: u8| g < 80, |g: u8| g > 170, |g: u8| (80..=170).contains(&g));
    // Defaults: it plays from the start, muted, through its frames and round to the first again.
    let mut u = presented_clip(vp8(), json!({}), &[]);
    play_until(&mut u, 0.13, 0.17);
    let (_, playing, muted) = video(&u);
    assert!(playing && muted, "it plays by itself, muted");
    assert!(light(shown_grey(&u)), "its second frame shows: {}", shown_grey(&u));
    play_until(&mut u, 0.33, 0.37);
    assert!(video(&u).1, "it plays on past its end");
    assert!(dark(shown_grey(&u)), "looped, its first frame shows again: {}", shown_grey(&u));
    // Unmuted and without autoplay, it waits on its first frame until played, then moves on.
    let mut u = presented_clip(vp8(), json!({"autoplay": false, "mute": false}), &[(key("L"), op("play"))]);
    u.frames(10, Vec::new);
    assert_eq!(video(&u), (0.0, false, false), "it waits, unmuted");
    assert!(dark(shown_grey(&u)), "on its first frame: {}", shown_grey(&u));
    press(&mut u, Key::L);
    play_until(&mut u, 0.13, 0.17);
    assert!(video(&u).1, "played");
    assert!(light(shown_grey(&u)), "played, it moves on to its second frame: {}", shown_grey(&u));
    // Without loop, it holds its last frame.
    let mut u = presented_clip(vp8(), json!({"loop": false}), &[]);
    u.frames(30, Vec::new);
    let (at, playing, _) = video(&u);
    assert!(!playing && at > 0.2 && at < 0.3, "held on its last frame: {at}");
    assert!(mid(shown_grey(&u)), "its last frame shows: {}", shown_grey(&u));
    u.frames(6, Vec::new);
    assert!(mid(shown_grey(&u)), "and stays: {}", shown_grey(&u));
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

#[test]
fn a_skip_goes_where_it_says_and_only_play_restarts_an_ended_video() {
    let to = |secs: f64| json!({"type": "video", "op": "skipTo", "secs": secs});
    let mut u = presented(json!({"loop": false}), &[(key("T"), to(0.25)), (key("E"), to(5.0)), (key("L"), op("play"))]);
    press(&mut u, Key::T);
    let (at, playing, _) = video(&u);
    assert!(playing && (0.25..0.3).contains(&at), "a skip into the last frame goes there: {at}");
    press(&mut u, Key::L);
    let (at, playing, _) = video(&u);
    assert!(playing && at >= 0.25, "Play on a playing video leaves it where it is: {at}");
    press(&mut u, Key::E);
    let (at, playing, _) = video(&u);
    assert!(!playing && at > 0.2, "a skip past the end holds the last frame: {at}");
    press(&mut u, Key::L);
    let (at, playing, _) = video(&u);
    assert!(playing && at < 0.1, "Play on an ended video starts it over: {at}");
}

#[test]
fn pausing_an_ended_video_keeps_it_ended() {
    let mut u = presented(json!({"loop": false}), &[(key("P"), op("pause")), (key("L"), op("play"))]);
    u.frames(30, Vec::new);
    let (end, playing, _) = video(&u);
    assert!(!playing && end > 0.2, "it ended: {end}");
    press(&mut u, Key::P);
    let (at, playing, _) = video(&u);
    assert!(!playing && at == end, "paused, it still shows its last frame: {at}");
    u.frames(3, Vec::new);
    press(&mut u, Key::L);
    let (at, playing, _) = video(&u);
    assert!(playing && at < 0.1, "Play after the pause starts it over: {at}");
}

/// Screen A holding a video layer with REST file JSON `interactions` on it, and screen B, imported
/// from REST file JSON (B is `1:3`); A presented.
fn imported(interactions: Value) -> Harness {
    let at = |x: f64| json!([[1, 0, x], [0, 1, 0]]);
    let file = json!({"name": "Videos", "document": {"id": "0:0", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page", "type": "CANVAS", "children": [
            {"id": "1:1", "name": "A", "type": "FRAME", "relativeTransform": at(0.0), "size": {"x": 300, "y": 400}, "children": [
                {"id": "1:2", "name": "Video", "type": "RECTANGLE", "relativeTransform": at(20.0), "size": {"x": 64, "y": 64},
                 "fills": [{"type": "IMAGE", "imageRef": "clip", "scaleMode": "FILL"}], "interactions": interactions}
            ]},
            {"id": "1:3", "name": "B", "type": "FRAME", "relativeTransform": at(400.0), "size": {"x": 300, "y": 400}}
        ]}
    ]}});
    let images = |r: &str| if r == "clip" { figcraft_format::video::test_clip(&[30, 220, 120]) } else { None };
    let (doc, warnings) = figcraft_format::rest::import(&file, &images).unwrap();
    assert!(!warnings.iter().any(|w| w.contains("video")), "{warnings:?}");
    let a = doc.nodes().find(|n| n.name == "A").unwrap().id;
    let mut u = Harness::new(Session::with_document(doc));
    u.run("proto.present", json!({"start": a}));
    u
}

fn rest_key(code: u32, action: Value) -> Value {
    json!({"trigger": {"type": "ON_KEY_DOWN", "device": "KEYBOARD", "keyCodes": [code]}, "actions": [action]})
}

fn rest_media(media: &str) -> Value {
    json!({"type": "UPDATE_MEDIA_RUNTIME", "destinationId": null, "mediaAction": media})
}

fn rest_to_b() -> Value {
    json!({"type": "NODE", "destinationId": "1:3", "navigation": "NAVIGATE"})
}

#[test]
fn imported_video_actions_play_as_made_ones_do() {
    let skip = json!({"type": "UPDATE_MEDIA_RUNTIME", "destinationId": "1:2", "mediaAction": "SKIP_TO", "amountToSkip": 0, "newTimestamp": 0.25});
    let mut u = imported(json!([
        rest_key(80, rest_media("PAUSE")),
        rest_key(76, rest_media("PLAY")),
        rest_key(77, rest_media("TOGGLE_MUTE_UNMUTE")),
        rest_key(84, skip)
    ]));
    u.frames(6, Vec::new);
    press(&mut u, Key::P);
    let (held, playing, muted) = video(&u);
    assert!(held > 0.0 && !playing && muted, "it played until paused: {held}");
    u.frames(8, Vec::new);
    assert_eq!(video(&u).0, held, "a paused video stays where it is");
    press(&mut u, Key::L);
    u.frames(2, Vec::new);
    let (moved, playing, _) = video(&u);
    assert!(playing && moved > held, "played again it moves on: {held} → {moved}");
    press(&mut u, Key::M);
    assert!(!video(&u).2, "mute/unmute flips the state");
    press(&mut u, Key::T);
    let at = video(&u).0;
    assert!((0.25..0.3).contains(&at), "skip to goes to the new timestamp: {at}");
}

#[test]
fn imported_video_triggers_fire_as_made_ones_do() {
    let mut u = imported(json!([{"trigger": {"type": "ON_MEDIA_HIT", "mediaHitTime": 0.2}, "actions": [rest_to_b()]}]));
    u.frames(6, Vec::new);
    assert_eq!(screen(&u), json!("A"), "not before the time");
    u.frames(12, Vec::new);
    assert_eq!(screen(&u), json!("B"), "playing through the time fires it");

    // The import keeps the default playback (looping): the video ends each time round.
    let mut u = imported(json!([{"trigger": {"type": "ON_MEDIA_END"}, "actions": [rest_to_b()]}]));
    u.frames(8, Vec::new);
    assert_eq!(screen(&u), json!("A"), "not before its end");
    u.frames(20, Vec::new);
    assert_eq!(screen(&u), json!("B"), "after its end");
}

/// Screen A holding a video layer that doesn't loop, overlay O holding one too, and screen B; A
/// presented, with `on_a` and `on_o` (trigger, action) on the two videos. An action's `dest` is
/// "O" or "B". Gives the harness and O's video.
fn with_overlay(on_a: &[(Value, Value)], on_o: &[(Value, Value)]) -> (Harness, NodeId) {
    let mut s = Session::new();
    let frame = |s: &mut Session, x: i32, name: &str| id(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 300, "height": 400, "name": name})));
    let (a, b, o) = (frame(&mut s, 0, "A"), frame(&mut s, 400, "B"), frame(&mut s, 800, "O"));
    let bytes = figcraft_format::video::test_clip(&[30, 220, 120]).unwrap();
    let mut videos = Vec::new();
    for parent in [a, o] {
        let v = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 64, "height": 64, "parent": parent})));
        let doc = s.doc_mut().unwrap();
        let (hash, ..) = figcraft_format::add_image(doc, bytes.clone()).unwrap();
        doc.get_mut(v).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
        ex(&mut s, "proto.videoPlayback", json!({"id": v, "loop": false}));
        videos.push(v);
    }
    for (v, interactions) in videos.iter().zip([on_a, on_o]) {
        for (trigger, action) in interactions {
            let mut action = action.clone();
            action["dest"] = json!(if action["dest"] == "B" { b } else { o });
            ex(&mut s, "proto.interaction.add", json!({"id": v, "trigger": trigger, "action": action, "transition": {"type": "instant"}}));
        }
    }
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    (u, videos[1])
}

fn open_o() -> Value {
    json!({"type": "openOverlay", "dest": "O"})
}

fn overlays(u: &Harness) -> usize {
    presenter(u)["overlays"].as_array().map_or(0, Vec::len)
}

#[test]
fn an_overlays_videos_play_from_when_it_opens() {
    let (mut u, in_o) = with_overlay(&[(key("O"), open_o())], &[(json!({"type": "afterVideoEnds"}), to_b())]);
    u.frames(30, Vec::new);
    press(&mut u, Key::O);
    assert_eq!(overlays(&u), 1);
    let videos = presenter(&u)["videos"].clone();
    let shown = videos.as_array().and_then(|v| v.iter().find(|v| v["id"] == json!(in_o))).cloned().unwrap_or_default();
    assert!(shown["time"].as_f64().is_some_and(|t| t < 0.1) && shown["playing"] == json!(true), "it starts with the overlay: {shown}");
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), json!("A"), "its end is still to come");
    u.frames(25, Vec::new);
    assert_eq!(screen(&u), json!("B"), "and fires when it comes");
}

#[test]
fn videos_under_an_overlay_still_fire_their_triggers() {
    let (mut u, _) = with_overlay(&[(key("O"), open_o()), (json!({"type": "afterVideoEnds"}), to_b())], &[]);
    press(&mut u, Key::O);
    assert_eq!(overlays(&u), 1);
    u.frames(30, Vec::new);
    assert_eq!(screen(&u), json!("B"), "the screen's video ended under the overlay");
}

#[test]
fn an_edit_replaces_the_playback_actions_set() {
    let mut u = presented(json!({}), &[(key("P"), op("pause"))]);
    u.frames(6, Vec::new);
    press(&mut u, Key::P);
    let (held, playing, _) = video(&u);
    assert!(held > 0.0 && !playing, "paused partway: {held}");
    let v = presenter(&u)["videos"][0]["id"].clone();
    u.run("proto.videoPlayback", json!({"id": v, "autoplay": false}));
    u.frames(2, Vec::new);
    assert_eq!(video(&u), (0.0, false, true), "the edited options apply: it waits on its first frame");
}

#[test]
fn each_video_fill_of_a_layer_plays_by_its_own_options() {
    let mut s = Session::new();
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "A"})));
    let v = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 64, "height": 64, "parent": a})));
    let doc = s.doc_mut().unwrap();
    let mut clip = |lumas: &[u8]| figcraft_format::add_image(doc, figcraft_format::video::test_clip(lumas).unwrap()).unwrap().0;
    let (first, second) = (clip(&[30, 220, 120]), clip(&[200, 40, 90]));
    doc.get_mut(v).unwrap().fills = vec![Paint::image(first, ImageScaleMode::Fill), Paint::image(second, ImageScaleMode::Fill)];
    ex(&mut s, "proto.videoPlayback", json!({"id": v, "index": 0, "loop": false}));
    ex(&mut s, "proto.videoPlayback", json!({"id": v, "index": 1, "autoplay": false, "mute": false}));
    let skip = json!({"type": "video", "dest": v, "op": "skipTo", "secs": 0.1});
    for (k, action) in
        [("L", json!({"type": "video", "dest": v, "op": "play"})), ("P", json!({"type": "video", "dest": v, "op": "pause"})), ("F", skip)]
    {
        ex(&mut s, "proto.interaction.add", json!({"id": v, "trigger": key(k), "action": action, "transition": {"type": "instant"}}));
    }
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    let fill = |u: &Harness, k: usize| {
        let all = presenter(u)["videos"].clone();
        let v = all.as_array().and_then(|l| l.iter().find(|v| v["fill"] == json!(k))).cloned().unwrap_or_else(|| panic!("no fill {k}: {all}"));
        (v["time"].as_f64().unwrap_or(f64::NAN), v["playing"] == json!(true), v["muted"] == json!(true))
    };
    u.frames(6, Vec::new);
    let (at, playing, muted) = fill(&u, 0);
    assert!(at > 0.0 && playing && muted, "fill 0 plays by itself, muted: {at}");
    assert_eq!(fill(&u, 1), (0.0, false, false), "fill 1 waits on its first frame, unmuted");
    u.frames(30, Vec::new);
    let (at, playing, _) = fill(&u, 0);
    assert!(!playing && at > 0.2 && at < 0.3, "fill 0 doesn't loop: it holds its last frame: {at}");
    assert_eq!(fill(&u, 1), (0.0, false, false), "fill 1 still waits");
    // Play, pause and skip move the layer's playback, but each fill keeps its own Mute.
    for (k, playing) in [(Key::L, true), (Key::P, false), (Key::F, false)] {
        press(&mut u, k);
        let (first, second) = (fill(&u, 0), fill(&u, 1));
        assert_eq!((first.1, second.1), (playing, playing), "{k:?} plays or holds the layer's videos");
        assert!(first.2 && !second.2, "{k:?} leaves fill 0 muted and fill 1 unmuted: {first:?} {second:?}");
    }
}

#[test]
fn muting_a_layer_leaves_each_video_fill_playing_by_its_own_options() {
    let mut s = Session::new();
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "A"})));
    let v = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 64, "height": 64, "parent": a})));
    let doc = s.doc_mut().unwrap();
    let mut clip = |lumas: &[u8]| figcraft_format::add_image(doc, figcraft_format::video::test_clip(lumas).unwrap()).unwrap().0;
    let (first, second) = (clip(&[30, 220, 120]), clip(&[200, 40, 90]));
    doc.get_mut(v).unwrap().fills = vec![Paint::image(first, ImageScaleMode::Fill), Paint::image(second, ImageScaleMode::Fill)];
    ex(&mut s, "proto.videoPlayback", json!({"id": v, "index": 1, "autoplay": false}));
    for (k, o) in [("M", "muteUnmute"), ("U", "unmute")] {
        let action = json!({"type": "video", "dest": v, "op": o});
        ex(&mut s, "proto.interaction.add", json!({"id": v, "trigger": key(k), "action": action, "transition": {"type": "instant"}}));
    }
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    let fill = |u: &Harness, k: usize| {
        let all = presenter(u)["videos"].clone();
        let v = all.as_array().and_then(|l| l.iter().find(|v| v["fill"] == json!(k))).cloned().unwrap_or_else(|| panic!("no fill {k}: {all}"));
        (v["time"].as_f64().unwrap_or(f64::NAN), v["playing"] == json!(true), v["muted"] == json!(true))
    };
    u.frames(4, Vec::new);
    let (before, ..) = fill(&u, 0);
    for (k, muted) in [(Key::M, false), (Key::U, false), (Key::M, true)] {
        press(&mut u, k);
        let (at, playing, m) = fill(&u, 0);
        assert!(playing && at >= before && m == muted, "fill 0 plays on where it was: {before} → {at}, muted {m}");
        assert_eq!(fill(&u, 1), (0.0, false, muted), "fill 1 still waits on its first frame");
    }
    u.frames(4, Vec::new);
    let (after, playing, _) = fill(&u, 0);
    assert!(playing && after > before, "fill 0 kept playing: {before} → {after}");
    assert_eq!(fill(&u, 1), (0.0, false, true), "fill 1 still doesn't autoplay");
}

#[test]
fn the_prototype_tabs_checkboxes_set_the_playback_options() {
    let mut s = Session::new();
    let v = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 64, "height": 64})));
    let bytes = figcraft_format::video::test_clip(&[30, 220, 120]).unwrap();
    let doc = s.doc_mut().unwrap();
    let (hash, ..) = figcraft_format::add_image(doc, bytes).unwrap();
    doc.get_mut(v).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
    let mut u = Harness::new(s);
    u.run("select.set", json!({"ids": [v]}));
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.frame(vec![]);
    u.ctx.enable_accesskit();
    for (label, key) in [("Autoplay", "autoplay"), ("Loop", "loop"), ("Mute", "mute")] {
        u.frame(vec![]);
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        let b = nodes
            .iter()
            .find(|(_, n)| n.label().is_some_and(|l| l.trim() == label))
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("no {label:?} checkbox"));
        let at = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        u.button(at, true);
        u.button(at, false);
        u.frame(vec![]);
        let now = u.app.session.execute("proto.videoPlayback", &json!({"id": v})).unwrap();
        assert_eq!(now[key], json!(false), "{label} turned off: {now}");
    }
}

#[test]
fn a_layer_with_two_video_fills_shows_options_for_each() {
    let mut s = Session::new();
    let v = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 64, "height": 64})));
    let doc = s.doc_mut().unwrap();
    let mut clip = |lumas: &[u8]| figcraft_format::add_image(doc, figcraft_format::video::test_clip(lumas).unwrap()).unwrap().0;
    let (first, second) = (clip(&[30, 220, 120]), clip(&[200, 40, 90]));
    doc.get_mut(v).unwrap().fills = vec![Paint::image(first, ImageScaleMode::Fill), Paint::image(second, ImageScaleMode::Fill)];
    let mut u = Harness::new(s);
    u.run("select.set", json!({"ids": [v]}));
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.frame(vec![]);
    u.ctx.enable_accesskit();
    let read = |u: &mut Harness, k: usize| u.app.session.execute("proto.videoPlayback", &json!({"id": v, "index": k})).unwrap();
    // The topmost fill (the last) is listed first, as in the Fill section.
    for (nth, label, key, fill) in [(1, "Loop", "loop", 0), (0, "Mute", "mute", 1)] {
        u.frame(vec![]);
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        let mut boxes: Vec<_> = nodes.iter().filter(|(_, n)| n.label().is_some_and(|l| l.trim() == label)).filter_map(|(_, n)| n.bounds()).collect();
        boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        assert_eq!(boxes.len(), 2, "a {label:?} checkbox for each video fill");
        let b = boxes[nth];
        let at = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        u.button(at, true);
        u.button(at, false);
        u.frame(vec![]);
        let (set, other) = (read(&mut u, fill), read(&mut u, 1 - fill));
        assert_eq!((set[key].clone(), other[key].clone()), (json!(false), json!(true)), "{label} turned off on fill {fill} only");
    }
}
