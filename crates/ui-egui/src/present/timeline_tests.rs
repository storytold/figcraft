//! The Motion timeline played in the player: on the display copy, from when the screen shows, at
//! the timeline's fps, looping or holding its end, and left behind on navigating away.

use figcraft_doc::anim::motion::{AnimProperty, AnimValue, TimelineSettings};
use figcraft_geom::Vec2 as GVec2;

use super::timeline::timeline_frame;
use super::*;
use crate::present_tests::{Ui as Harness, id};

/// Screen A holding "Card" (keyed to slide x 0 → 100 and fade 1 → 0 over the first second), and
/// screen B; the page's timeline is `settings`.
fn animated(settings: TimelineSettings) -> (Document, NodeId, NodeId, NodeId) {
    let mut d = Document::new("motion");
    let page = d.first_page().unwrap();
    let a = d.create(page, NodeKind::Frame, "A", 0.0, 0.0, 300.0, 400.0).unwrap();
    let b = d.create(page, NodeKind::Frame, "B", 400.0, 0.0, 300.0, 400.0).unwrap();
    let card = d.create(a, NodeKind::Rectangle, "Card", 0.0, 20.0, 50.0, 50.0).unwrap();
    let n = d.node_mut(card).unwrap();
    let pos = n.motion.ensure_track(AnimProperty::Position);
    pos.set_key(0, AnimValue::Vec2(GVec2::new(0.0, 20.0)), None);
    pos.set_key(1000, AnimValue::Vec2(GVec2::new(100.0, 20.0)), None);
    let op = n.motion.ensure_track(AnimProperty::Opacity);
    op.set_key(0, AnimValue::Scalar(1.0), None);
    op.set_key(1000, AnimValue::Scalar(0.0), None);
    d.timelines.insert(page, settings);
    (d, a, b, card)
}

/// The card's left edge and opacity as the player shows it at `secs` on its clock.
fn card_at(p: &mut Presenter, card: NodeId, secs: f64) -> (f64, f32) {
    p.clock = secs;
    let d = p.display().unwrap();
    (d.world_bounds(card).unwrap().x0, d.node(card).unwrap().opacity)
}

/// Equal up to the evaluation's single-precision rounding.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn the_timeline_steps_on_its_fps_and_loops_or_holds_its_end() {
    let s = TimelineSettings { duration_ms: 1000, fps: 10, looping: false };
    assert_eq!(timeline_frame(&s, 0.0).0, 0);
    let (frame, t, next) = timeline_frame(&s, 250.0);
    assert_eq!(frame, 2);
    assert!(close(t, 200.0), "on the 100 ms grid: {t}");
    assert!(close(next.unwrap(), 0.05), "the next frame is due at 300 ms");
    assert!(close(timeline_frame(&s, 300.0).1, 300.0), "a clock on a boundary shows that frame");
    let (end, t, next) = timeline_frame(&s, 5000.0);
    assert!(close(t, 1000.0) && next.is_none(), "held at the end, nothing more to draw");
    assert_eq!(timeline_frame(&s, 9000.0).0, end, "no new frame after the end");
    let looping = TimelineSettings { looping: true, ..s };
    let (_, t, next) = timeline_frame(&looping, 1250.0);
    assert!(close(t, 200.0) && next.is_some(), "a loop starts over: {t}");
    assert!(close(timeline_frame(&looping, f64::NAN).1, 0.0), "a broken clock is the start");
}

#[test]
fn a_timeline_off_the_fps_grid_shows_its_end_at_its_duration() {
    // 1050 ms is ten and a half frames at 10 fps: the end shows at 1050 ms, not at 1100 ms.
    let s = TimelineSettings { duration_ms: 1050, fps: 10, looping: false };
    let (_, t, next) = timeline_frame(&s, 1000.0);
    assert!(close(t, 1000.0) && close(next.unwrap(), 0.05), "the end is due at 1050 ms: {t}, {next:?}");
    let (_, t, next) = timeline_frame(&s, 1050.0);
    assert!(close(t, 1050.0) && next.is_none(), "the end at its duration: {t}, {next:?}");
}

#[test]
fn every_round_of_a_loop_shows_the_same_frames_from_its_first() {
    // 1050 ms is ten and a half frames at 10 fps: each round still starts on its first frame.
    let s = TimelineSettings { duration_ms: 1050, fps: 10, looping: true };
    let times = |from: f64| (0..11).map(|k| timeline_frame(&s, from + k as f64 * 100.0).1).collect::<Vec<_>>();
    let first = times(0.0);
    assert!(close(first[10], 1000.0), "the round's last frame: {first:?}");
    for round in 1..4 {
        let again = times(round as f64 * 1050.0);
        assert!(first.iter().zip(&again).all(|(a, b)| close(*a, *b)), "round {round}: {first:?} vs {again:?}");
    }
    let (at_end, ..) = timeline_frame(&s, 1049.0);
    let (_, t, _) = timeline_frame(&s, 1050.0);
    assert!(close(t, 0.0) && timeline_frame(&s, 1050.0).0 > at_end, "the next round is a new frame at the start");
    let (_, _, next) = timeline_frame(&s, 1020.0);
    assert!(close(next.unwrap(), 0.03), "the next frame is the next round's first, at 1050 ms");
}

#[test]
fn a_detail_drawn_before_the_timelines_frame_is_not_shown() {
    let mut s = figcraft_engine::Session::new();
    let frame = id(&s.execute("node.create", &json!({"type": "frame", "width": 1440, "height": 9701})).unwrap());
    let card = id(&s.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 0, "y": 100, "width": 300, "height": 200})).unwrap());
    for (time, x) in [(0, 0.0), (1000, 600.0)] {
        let p = json!({"ids": [card], "property": "Position", "time": time, "value": {"Vec2": [x, 100.0]}});
        s.execute("motion.keyframe", &p).unwrap();
    }
    s.execute("motion.timeline", &json!({"duration": 1000, "fps": 10})).unwrap();
    let mut u = Harness::new(s);
    u.hidpi = Some((2.0, 16_384));
    u.run("proto.present", json!({"start": frame}));
    u.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
    u.frames(2, Vec::new);
    let ctx = u.ctx.clone();
    let p = u.app.ui.present.as_mut().unwrap();
    assert!(p.detail_asked.is_none(), "no detail is rendered while the timeline plays");
    let whole = figcraft_geom::Rect::new(0.0, 0.0, 1440.0, 9701.0);
    let view = figcraft_geom::Rect::new(0.0, 0.0, 1440.0, 860.0);
    let now = p.clock;
    let doc = p.display().unwrap();
    p.detail_texture(&ctx, &doc, frame, 2.0, whole, view, false, now);
    p.settle_detail(&ctx);
    assert!(p.detail_texture(&ctx, &doc, frame, 2.0, whole, view, true, now).is_some(), "a detail of this frame shows");
    p.clock = now + 0.2;
    let moved = p.display().unwrap();
    assert!(moved.world_bounds(card).unwrap().x0 > doc.world_bounds(card).unwrap().x0, "the card moved on");
    assert!(p.detail_texture(&ctx, &moved, frame, 2.0, whole, view, true, now + 0.2).is_none(), "the earlier frame's detail stays hidden");
    // Held at its end, the detail of the last frame is rendered and shown.
    u.frames(70, Vec::new);
    let p = u.app.ui.present.as_mut().unwrap();
    assert_eq!(p.next_timeline_frame(), None);
    let doc = p.display().unwrap();
    let now = p.clock;
    p.detail_texture(&ctx, &doc, frame, 2.0, whole, view, false, now);
    p.settle_detail(&ctx);
    assert!(p.detail_texture(&ctx, &doc, frame, 2.0, whole, view, false, now).is_some(), "a detail once it holds its end");
}

#[test]
fn a_presented_frame_plays_its_keyframes_from_when_it_shows() {
    let (d, a, _, card) = animated(TimelineSettings { duration_ms: 1000, fps: 10, looping: false });
    let source = Arc::new(d);
    let mut p = Presenter::new(a);
    p.sync(&source, 2.0);
    assert_eq!(card_at(&mut p, card, 2.0), (0.0, 1.0), "it starts at the first keyframe");
    let (x, o) = card_at(&mut p, card, 2.55);
    assert!(close(x, 50.0) && (o - 0.5).abs() < 1e-6, "half-way at 500 ms (the frame of 550 ms at 10 fps): {x}, {o}");
    assert_eq!(card_at(&mut p, card, 2.59).0, x, "the same frame until the next one is due");
    let next = card_at(&mut p, card, 2.6).0;
    assert!(close(next, 60.0), "the next frame at 600 ms: {next}");
    assert_eq!(card_at(&mut p, card, 9.0), (100.0, 0.0), "a timeline that doesn't loop holds its end");
    assert_eq!(p.next_timeline_frame(), None, "and asks for no more frames");
    let file = source.node(card).unwrap();
    assert_eq!((file.transform.as_coeffs()[4], file.opacity), (0.0, 1.0), "the file doesn't change");
    let inspected = p.inspect()["timelines"].clone();
    assert_eq!(inspected, json!([{"root": a, "timeMs": 1000.0, "loop": false}]));
}

#[test]
fn a_looping_timeline_repeats_and_navigating_away_stops_it() {
    let (d, a, b, card) = animated(TimelineSettings { duration_ms: 1000, fps: 20, looping: true });
    let mut p = Presenter::new(a);
    p.sync(&Arc::new(d), 0.0);
    assert!(close(card_at(&mut p, card, 0.25).0, 25.0));
    assert!(close(card_at(&mut p, card, 1.25).0, 25.0), "a second later it is there again");
    assert!(p.next_timeline_frame().is_some_and(|s| s > 0.0 && s <= 0.05), "the next frame at 20 fps");
    p.go(b, Transition::Instant, 0.0, Easing::Linear, 3.0, true, false);
    p.clock = 3.5;
    p.display();
    assert_eq!(p.next_timeline_frame(), None, "nothing animates on B");
    assert_eq!(p.inspect()["timelines"], json!([]));
    p.go(a, Transition::Instant, 0.0, Easing::Linear, 4.0, true, false);
    assert_eq!(card_at(&mut p, card, 4.0).0, 0.0, "back on A it starts over");
    assert!(close(card_at(&mut p, card, 4.5).0, 50.0));
}

#[test]
fn a_screen_a_temporary_navigation_puts_back_plays_from_its_start() {
    let (d, a, b, card) = animated(TimelineSettings { duration_ms: 1000, fps: 10, looping: false });
    let mut p = Presenter::new(a);
    p.sync(&Arc::new(d), 0.0);
    let held = |p: &Presenter| Temp {
        rect: egui::Rect::NOTHING,
        press: true,
        snap: p.snapshot().unwrap(),
        transition: Transition::Instant,
        dur: 0.0,
        easing: Easing::Linear,
    };
    // A change within the screen, put back: its timeline plays on.
    p.temp = Some(held(&p));
    p.revert(0.5);
    assert!(close(card_at(&mut p, card, 0.6).0, 60.0));
    // Held on B past A's end, then back on A: A starts over.
    let temp = held(&p);
    p.go(b, Transition::Instant, 0.0, Easing::Linear, 0.6, false, false);
    p.temp = Some(temp);
    p.revert(3.0);
    assert_eq!(card_at(&mut p, card, 3.0).0, 0.0, "put back, A plays from its start");
    assert!(close(card_at(&mut p, card, 3.5).0, 50.0));
}

#[test]
fn an_animated_frame_keeps_its_size_within_the_devices_screen() {
    // A 180 → 260 wide screen on a 393-wide phone: all of it fits, so it shows at its animated width.
    let mut d = Document::new("motion");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { prototype, .. } = &mut d.get_mut(page).unwrap().kind {
        prototype.device = "iPhone 16".into();
    }
    let a = d.create(page, NodeKind::Frame, "A", 0.0, 0.0, 180.0, 300.0).unwrap();
    let w = d.node_mut(a).unwrap().motion.ensure_track(AnimProperty::Width);
    w.set_key(0, AnimValue::Scalar(180.0), None);
    w.set_key(1000, AnimValue::Scalar(260.0), None);
    d.timelines.insert(page, TimelineSettings { duration_ms: 1000, fps: 10, looping: false });
    let mut p = Presenter::new(a);
    p.sync(&Arc::new(d), 0.0);
    p.clock = 0.5;
    let shown = p.display().unwrap();
    assert!(close(shown.node(a).unwrap().width, 220.0), "half-way: {}", shown.node(a).unwrap().width);
}

/// Presents a scrolling frame "A" growing from 700 to 1,000 tall over a second, holding a card
/// that moves from y 600 to 900, on `device` (None: no device), held at its end.
fn growing(device: Option<&str>) -> (Harness, NodeId, NodeId) {
    let mut s = figcraft_engine::Session::new();
    let ex = |s: &mut figcraft_engine::Session, cmd: &str, p: Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    if let Some(device) = device {
        ex(&mut s, "proto.settings", json!({"device": device}));
    }
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 393, "height": 700, "name": "A"})));
    ex(&mut s, "node.set", json!({"id": a, "props": {"overflow": "vertical"}}));
    let card = id(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 600, "width": 100, "height": 50, "parent": a})));
    for (time, h, y) in [(0, 700.0, 600.0), (1000, 1000.0, 900.0)] {
        ex(&mut s, "motion.keyframe", json!({"ids": [a], "property": "Height", "time": time, "value": {"Scalar": h}}));
        ex(&mut s, "motion.keyframe", json!({"ids": [card], "property": "Position", "time": time, "value": {"Vec2": [100.0, y]}}));
    }
    ex(&mut s, "motion.timeline", json!({"duration": 1000, "fps": 10}));
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frames(80, Vec::new);
    assert_eq!(u.app.ui.present.as_ref().unwrap().next_timeline_frame(), None, "held at its end");
    (u, a, card)
}

#[test]
fn a_frame_growing_past_the_devices_screen_scrolls_to_its_animated_content() {
    let (mut u, a, card) = growing(Some("iPhone 16"));
    let shown = u.app.inspect()["presenter"].clone();
    let screen_h = shown["viewport"][1].as_f64().unwrap();
    assert!(shown["frameSize"][1].as_f64().unwrap() > screen_h, "the frame grew past the screen: {shown}");
    assert!(shown["scrollRange"][1].as_f64().unwrap() > 0.0, "so it scrolls: {shown}");
    let p = u.app.ui.present.as_mut().unwrap();
    p.scroll_to(0.0, f64::MAX / 2.0);
    let d = p.display().unwrap();
    let (frame, card) = (d.world_bounds(a).unwrap(), d.world_bounds(card).unwrap());
    assert!(card.y1 <= frame.y0 + screen_h + 1e-6, "scrolled to its end, the card shows on the screen: {card:?} in {frame:?}");
}

/// A scrolling frame "A" (`width` wide) keyed from `from` to `to` over a second (`key`: "Width" or
/// "Height"), holding "Card" 20 below its top, on `device` (None: no device).
fn keyed(device: Option<&str>, width: f64, height: f64, key: &str, from: f64, to: f64) -> (figcraft_engine::Session, NodeId, NodeId) {
    let mut s = figcraft_engine::Session::new();
    let ex = |s: &mut figcraft_engine::Session, cmd: &str, p: Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    if let Some(device) = device {
        ex(&mut s, "proto.settings", json!({"device": device}));
    }
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": width, "height": height, "name": "A"})));
    ex(&mut s, "node.set", json!({"id": a, "props": {"overflow": "vertical"}}));
    let card = id(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 20, "width": 100, "height": 50, "parent": a})));
    for (time, v) in [(0, from), (1000, to)] {
        ex(&mut s, "motion.keyframe", json!({"ids": [a], "property": key, "time": time, "value": {"Scalar": v}}));
    }
    ex(&mut s, "motion.timeline", json!({"duration": 1000, "fps": 10}));
    (s, a, card)
}

/// How far below the top of `a` the card shows.
fn card_top(p: &mut Presenter, a: NodeId, card: NodeId) -> f64 {
    let d = p.display().unwrap();
    d.world_bounds(card).unwrap().y0 - d.world_bounds(a).unwrap().y0
}

#[test]
fn a_frame_shrinking_to_fit_the_screen_scrolls_back() {
    // 1,000 → 700 tall on an iPhone 16 (852 tall): scrolled to its end, then it comes to fit.
    let (s, a, card) = keyed(Some("iPhone 16"), 393.0, 1000.0, "Height", 1000.0, 700.0);
    let mut p = Presenter::new(a);
    p.sync(&Arc::new(s.doc().unwrap().clone()), 0.0);
    let top = |p: &mut Presenter| card_top(p, a, card);
    let unscrolled = top(&mut p);
    p.scroll_to(0.0, f64::MAX / 2.0);
    assert!(top(&mut p) < unscrolled, "scrolled to its end");
    p.clock = 2.0;
    assert!(close(top(&mut p), unscrolled), "fitting the screen, it shows from its top");
    assert_eq!(p.inspect()["scroll"], json!([0.0, 0.0]));
}

#[test]
fn a_scroll_to_ending_after_the_frame_shrank_settles_at_its_top() {
    let (s, a, card) = keyed(Some("iPhone 16"), 393.0, 1000.0, "Height", 1000.0, 700.0);
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    let p = u.app.ui.present.as_mut().unwrap();
    let unscrolled = card_top(p, a, card);
    // Started towards the end of the 1,000 tall frame, it ends after the frame came to fit.
    p.scroll_anim = Some(ScrollAnim { frames: vec![(a, (0.0, 0.0), (0.0, 148.0))], start: p.clock, dur: 1.5, easing: Easing::Linear });
    u.frames(120, Vec::new);
    let p = u.app.ui.present.as_mut().unwrap();
    assert!(p.scroll_anim.is_none() && p.next_timeline_frame().is_none(), "both ended");
    assert!(close(card_top(p, a, card), unscrolled), "it shows from its top");
    assert_eq!(p.inspect()["scroll"], json!([0.0, 0.0]));
}

#[test]
fn a_frame_widening_to_fit_the_window_in_fit_width_scrolls_back() {
    // No device, a fixed layer: the window is the screen. 400 → 4,000 wide at fit width, the
    // 1,000 tall frame comes to fit the 900 tall window.
    let (mut s, a, card) = keyed(None, 400.0, 1000.0, "Width", 400.0, 4000.0);
    let pinned = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": a})).unwrap());
    s.execute("node.set", &json!({"id": pinned, "props": {"scrollPosition": "fixed"}})).unwrap();
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    let p = u.app.ui.present.as_mut().unwrap();
    p.view.scale = PresentScale::FitWidth;
    u.frames(2, Vec::new);
    let p = u.app.ui.present.as_mut().unwrap();
    let unscrolled = card_top(p, a, card);
    p.scroll_to(0.0, f64::MAX / 2.0);
    assert!(card_top(p, a, card) < unscrolled, "taller than the window, it scrolled");
    u.frames(80, Vec::new);
    let p = u.app.ui.present.as_mut().unwrap();
    assert_eq!(p.inspect()["scrollRange"], json!([0.0, 0.0]), "it fits the window");
    assert!(close(card_top(p, a, card), unscrolled), "it shows from its top");
    assert_eq!(p.inspect()["scroll"], json!([0.0, 0.0]));
}

#[test]
fn preserve_scroll_keeps_what_the_destinations_opening_pose_scrolls() {
    // B is 700 tall in the file but opens 1,000 tall on an iPhone 16 (852 tall): 148 to scroll.
    let (mut s, b, _) = keyed(Some("iPhone 16"), 393.0, 700.0, "Height", 1000.0, 700.0);
    let a = id(&s.execute("frame.create", &json!({"x": 500, "y": 0, "width": 393, "height": 2000, "name": "A"})).unwrap());
    s.execute("node.set", &json!({"id": a, "props": {"overflow": "vertical"}})).unwrap();
    let mut p = Presenter::new(a);
    p.sync(&Arc::new(s.doc().unwrap().clone()), 0.0);
    p.scroll_to(0.0, 100.0);
    // Long after A showed: B's timeline starts on arriving, not with A's.
    p.clock = 5.0;
    p.go(b, Transition::Instant, 0.0, Easing::Linear, 5.0, true, true);
    assert_eq!(p.inspect()["scroll"], json!([0.0, 100.0]), "the offset fits B as it opens");
}

#[test]
fn preserve_scroll_at_fit_width_keeps_what_the_destinations_window_scrolls() {
    // No device, fixed layers: the window is each frame's screen. B is 1,400 wide in the file but
    // opens 400 wide, so at fit width its 700 units are taller than the 900 point window.
    let (mut s, b, _) = keyed(None, 1400.0, 700.0, "Width", 400.0, 1400.0);
    let ex = |s: &mut figcraft_engine::Session, cmd: &str, p: Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    let a = id(&ex(&mut s, "frame.create", json!({"x": 2000, "y": 0, "width": 1400, "height": 2000, "name": "Long"})));
    ex(&mut s, "node.set", json!({"id": a, "props": {"overflow": "vertical"}}));
    for parent in [a, b] {
        let pinned = id(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": parent})));
        ex(&mut s, "node.set", json!({"id": pinned, "props": {"scrollPosition": "fixed"}}));
    }
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
    u.frames(2, Vec::new);
    let p = u.app.ui.present.as_mut().unwrap();
    p.scroll_to(0.0, 100.0);
    let now = p.clock;
    p.go(b, Transition::Instant, 0.0, Easing::Linear, now, true, true);
    u.frames(1, Vec::new);
    let shown = u.app.inspect()["presenter"].clone();
    assert!(shown["scrollRange"][1].as_f64().unwrap() > 100.0, "B scrolls in the window as it opens: {shown}");
    assert_eq!(shown["scroll"], json!([0.0, 100.0]), "the offset is kept");
}

#[test]
fn an_overlay_reopened_while_it_closes_plays_from_its_reopening() {
    let (d, a, b, card) = animated(TimelineSettings { duration_ms: 1000, fps: 10, looping: false });
    let mut p = Presenter::new(b);
    p.sync(&Arc::new(d), 0.0);
    let open = Action::OpenOverlay {
        dest: a,
        position: OverlayPosition::Center,
        close_on_outside: true,
        background: None,
        offset: None,
        anchor: Default::default(),
    };
    // A slow transition: closed at 0.5 s, it is still closing when it opens again at 0.6 s.
    assert!(p.perform(&open, b, Transition::Dissolve, 2.0, Easing::Linear, None, 0.0));
    assert!(p.perform(&Action::CloseOverlay, a, Transition::Instant, 0.0, Easing::Linear, None, 0.5));
    assert!(p.perform(&open, b, Transition::Dissolve, 2.0, Easing::Linear, None, 0.6));
    assert!(!p.closing.is_empty(), "the closing copy still plays");
    assert_eq!(card_at(&mut p, card, 0.6), (0.0, 1.0), "the reopened overlay starts at its first keyframe");
}

#[test]
fn fit_keeps_a_growing_frame_in_the_window() {
    let (u, ..) = growing(None);
    let shown = u.app.inspect()["presenter"].clone();
    assert_eq!(shown["panRange"], json!([0.0, 0.0]), "nothing pans: {shown}");
    let p = u.app.ui.present.as_ref().unwrap();
    assert!(p.zoom * 1000.0 < f64::from(u.size.y), "the 1,000 tall frame fits the window at {}", p.zoom);
}

#[test]
fn animated_text_is_laid_out_as_on_the_canvas() {
    let mut s = figcraft_engine::Session::new();
    let page = s.page().unwrap();
    let a = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "A"})).unwrap());
    let text = id(&s.execute("text.create", &json!({"text": "Hello", "x": 10, "y": 10, "parent": a, "props": {"fontSize": 12}})).unwrap());
    s.execute("motion.keyframe", &json!({"ids": [text], "property": "Font size", "time": 0})).unwrap();
    s.execute("motion.keyframe", &json!({"ids": [text], "property": "Font size", "time": 1000, "value": {"Scalar": 36.0}})).unwrap();
    s.execute("motion.timeline", &json!({"duration": 1000, "fps": 10})).unwrap();
    let doc = Arc::new(s.doc().unwrap().clone());
    let mut p = Presenter::new(a);
    p.sync(&doc, 0.0);
    let size = |d: &Document| d.node(text).map(|n| (n.width, n.height)).unwrap();
    let start = size(&p.display().unwrap());
    p.clock = 0.5;
    let half = size(&p.display().unwrap());
    let canvas = figcraft_doc::anim::motion::evaluate_measured(&doc, page, 500.0, &figcraft_engine::cmd::animation::LaidOutText);
    assert_eq!(half, size(&canvas), "the box the canvas shows at 500 ms");
    assert!(half.1 > start.1, "the auto-size box grows with the font: {start:?} → {half:?}");
}

#[test]
fn presenting_plays_the_timeline_frame_by_frame() {
    let mut s = figcraft_engine::Session::new();
    let ex = |s: &mut figcraft_engine::Session, cmd: &str, p: Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 400, "name": "A"})));
    let card = id(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 20, "width": 50, "height": 50, "parent": a})));
    ex(&mut s, "motion.keyframe", json!({"ids": [card], "property": "Opacity", "time": 0, "value": {"Scalar": 1.0}}));
    ex(&mut s, "motion.keyframe", json!({"ids": [card], "property": "Opacity", "time": 1000, "value": {"Scalar": 0.0}}));
    ex(&mut s, "motion.timeline", json!({"duration": 1000, "fps": 30, "loop": true}));
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    let shown = |u: &Harness| u.app.inspect()["presenter"]["timelines"][0]["timeMs"].as_f64().unwrap();
    u.frames(3, Vec::new);
    let early = shown(&u);
    u.frames(30, Vec::new);
    let later = shown(&u);
    assert!(later > early, "it plays on: {early} → {later}");
    u.frames(40, Vec::new);
    assert!(shown(&u) < later, "past its end a looping timeline starts over: {later} → {}", shown(&u));
    let opacity = u.app.ui.present.as_mut().unwrap().display().unwrap().node(card).unwrap().opacity;
    assert!(opacity < 1.0, "the presented layer fades: {opacity}");
    assert_eq!(u.app.session.doc().unwrap().node(card).unwrap().opacity, 1.0, "the file doesn't change");
}
