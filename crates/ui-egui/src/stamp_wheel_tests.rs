//! The stamp wheel on a board, drawn headless: held and let go over a stamp it places that stamp
//! where it opened (stuck to the object there, one undo step, as the Stamp tool does), over an
//! emote it plays it, in the middle or with Escape it places nothing, and the keys move it.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, vec2};
use figcraft_doc::{BoardItem, NodeId, Stamp};
use figcraft_engine::board::{EMOTE_GAP, Emote, EmoteBurst};
use serde_json::json;

use crate::board_ui_tests::board;
use crate::layers_drag_tests::Ui;
use crate::stamp_wheel::{KEY, burst_at, click_at, slot_at};

fn key(u: &mut Ui, key: Key, pressed: bool) {
    u.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
}

fn tap(u: &mut Ui, k: Key) {
    key(u, k, true);
    key(u, k, false);
}

fn point(u: &mut Ui, p: Pos2) {
    u.frame(vec![Event::PointerMoved(p)]);
}

/// A board with a sticky; the sticky's id and its middle on screen.
fn board_with_sticky() -> (Ui, NodeId, Pos2) {
    let mut u = board();
    let r = u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "Idea"})).unwrap();
    let id = NodeId(r["id"].as_u64().unwrap());
    u.frame(vec![]);
    let at = u.app.to_screen(100.0, 100.0);
    (u, id, at)
}

fn stamps(u: &Ui) -> Vec<(Stamp, Option<NodeId>, (f64, f64))> {
    let doc = u.app.session.doc().unwrap();
    doc.nodes()
        .filter_map(|n| match n.board {
            Some(BoardItem::Stamp { stamp, on, .. }) => doc.world_bounds(n.id).map(|b| (stamp, on, (b.center().x, b.center().y))),
            _ => None,
        })
        .collect()
}

fn undo_steps(u: &Ui) -> usize {
    u.app.session.ds().unwrap().history.undo.len()
}

#[test]
fn the_segments_lie_on_their_rings() {
    assert_eq!(slot_at(vec2(0.0, 0.0), true), None, "the middle cancels");
    assert_eq!(slot_at(vec2(0.0, -100.0), true), Some(0), "the stamps go round the outside, the first at the top");
    assert_eq!(slot_at(vec2(0.0, -400.0), true), Some(0), "past the edge still picks the stamp that way");
    assert_eq!(slot_at(vec2(0.0, -50.0), true), Some(Stamp::ALL.len()), "the emotes go round the inside");
    let right = slot_at(vec2(100.0, 0.0), true).unwrap();
    assert!(right > 0 && right < Stamp::ALL.len(), "clockwise from the top");
    // A design file's wheel is the emotes alone: farther out is still the emote that way.
    assert_eq!(slot_at(vec2(0.0, -50.0), false), Some(0));
    assert_eq!(slot_at(vec2(0.0, -400.0), false), Some(0));
    assert_eq!(click_at(vec2(0.0, -100.0), false), None, "past its edge a click picks nothing");
}

#[test]
fn letting_go_over_a_stamp_places_it_where_the_wheel_opened_on_the_object_there() {
    let (mut u, sticky, at) = board_with_sticky();
    let opened = u.app.to_page(at);
    let steps = undo_steps(&u);
    point(&mut u, at);
    key(&mut u, KEY, true);
    assert!(crate::stamp_wheel::open(&u.app), "holding the key opens the wheel");
    // Up onto the stamp ring's first segment, then let go.
    point(&mut u, at - vec2(0.0, 100.0));
    assert_eq!(u.app.canvas.wheel.and_then(|w| w.hi), Some(0));
    key(&mut u, KEY, false);
    assert!(!crate::stamp_wheel::open(&u.app));
    let placed = stamps(&u);
    assert_eq!(placed.len(), 1);
    let (stamp, on, c) = placed[0];
    assert_eq!((stamp, on), (Stamp::ThumbsUp, Some(sticky)), "it sticks to the sticky under the point it opened at");
    assert!((c.0 - opened.x).abs() < 1e-6 && (c.1 - opened.y).abs() < 1e-6, "centred where the wheel opened, not where it was let go");
    assert_eq!(undo_steps(&u), steps + 1, "one undo step, as the Stamp tool's");
    u.app.run("edit.undo", json!({}));
    assert!(stamps(&u).is_empty());
}

#[test]
fn the_middle_and_escape_place_nothing() {
    let (mut u, sticky, at) = board_with_sticky();
    u.app.run("select.set", json!({"ids": [sticky]}));
    let steps = undo_steps(&u);
    point(&mut u, at);
    key(&mut u, KEY, true);
    // Out to a stamp and back to the middle, held a while, then let go.
    point(&mut u, at - vec2(0.0, 100.0));
    point(&mut u, at);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    key(&mut u, KEY, false);
    assert!(!crate::stamp_wheel::open(&u.app));
    // A quick tap leaves it open; Escape closes it.
    tap(&mut u, KEY);
    assert!(crate::stamp_wheel::open(&u.app), "a tap keeps it open for a click or the keys");
    tap(&mut u, Key::Escape);
    assert!(!crate::stamp_wheel::open(&u.app));
    assert!(stamps(&u).is_empty() && u.app.session.ds().unwrap().emotes.is_empty());
    assert_eq!(undo_steps(&u), steps);
    assert_eq!(u.app.session.ds().unwrap().selection, [sticky], "Escape closed the wheel, it didn't deselect");
}

#[test]
fn letting_go_over_an_emote_plays_it_and_leaves_the_board_as_it_was() {
    let (mut u, _, at) = board_with_sticky();
    let (steps, doc) = (undo_steps(&u), u.app.session.ds().unwrap().doc.clone());
    point(&mut u, at);
    key(&mut u, KEY, true);
    point(&mut u, at - vec2(0.0, 50.0));
    key(&mut u, KEY, false);
    let ds = u.app.session.ds().unwrap();
    assert_eq!(ds.emotes.iter().map(|b| b.emote).collect::<Vec<_>>(), [Emote::Heart]);
    assert!(std::sync::Arc::ptr_eq(&ds.doc, &doc) && undo_steps(&u) == steps, "an emote is no edit");
}

/// Let a stream's gap pass, on the wall clock (the command's cap) and the input clock (the stream's
/// schedule).
fn wait_gap(u: &mut Ui) {
    std::thread::sleep(std::time::Duration::from_secs_f64(EMOTE_GAP));
    let now = u.ctx.input(|i| i.time);
    u.advance_clock(now + EMOTE_GAP);
}

/// The wheel opened at `at` and the heart emote pressed and held: a stream has started.
fn start_stream(u: &mut Ui, at: Pos2) {
    point(u, at);
    tap(u, KEY);
    u.button(at - vec2(0.0, 50.0), true);
    assert!(!crate::stamp_wheel::open(&u.app) && u.app.canvas.emote_stream.is_some());
}

fn emote_count(u: &Ui) -> usize {
    u.app.session.ds().unwrap().emotes.len()
}

#[test]
fn an_emote_clicked_streams_from_the_pointer_until_the_button_goes_up() {
    let (mut u, _, at) = board_with_sticky();
    let (steps, doc) = (undo_steps(&u), u.app.session.ds().unwrap().doc.clone());
    start_stream(&mut u, at);
    let mut want = vec![u.app.to_page(at)];
    // Held, moving right.
    for k in 1..=3 {
        wait_gap(&mut u);
        let p = at + vec2(40.0 * k as f32, 0.0);
        point(&mut u, p);
        want.push(u.app.to_page(p));
    }
    let got: Vec<_> = u.app.session.ds().unwrap().emotes.iter().map(|b| (b.emote, b.x, b.y)).collect();
    assert_eq!(got.len(), want.len(), "a burst where it was picked, then one per gap at the pointer: {got:?}");
    for ((e, x, y), w) in got.iter().zip(&want) {
        assert!(*e == Emote::Heart && (x - w.x).abs() < 1e-6 && (y - w.y).abs() < 1e-6, "{got:?} follows {want:?}");
    }
    // Let go: no more.
    let end = at + vec2(120.0, 0.0);
    u.button(end, false);
    wait_gap(&mut u);
    point(&mut u, end + vec2(10.0, 0.0));
    assert_eq!(emote_count(&u), want.len(), "letting go stops it");
    assert!(std::sync::Arc::ptr_eq(&u.app.session.ds().unwrap().doc, &doc) && undo_steps(&u) == steps, "the drag edited nothing");
}

#[test]
fn a_stream_sends_nothing_until_its_next_burst_is_due() {
    let (mut u, _, at) = board_with_sticky();
    start_stream(&mut u, at);
    let journal = u.app.session.journal.clone();
    // The command would play again (the wall clock has passed the gap), but the stream's schedule
    // hasn't: these frames send nothing.
    std::thread::sleep(std::time::Duration::from_secs_f64(EMOTE_GAP));
    for k in 1..=3 {
        point(&mut u, at + vec2(5.0 * k as f32, 0.0));
    }
    assert_eq!(emote_count(&u), 1);
    assert!(u.app.session.journal == journal, "no commands between bursts");
    wait_gap(&mut u);
    point(&mut u, at + vec2(30.0, 0.0));
    assert_eq!(emote_count(&u), 2, "then one when it's due");
}

#[test]
fn a_stream_the_command_holds_back_waits_for_the_commands_cap() {
    let (mut u, _, at) = board_with_sticky();
    start_stream(&mut u, at);
    // The stream's clock passes the gap while the command's (the wall clock) hasn't: the try is
    // held back, and the stream waits for the rest of the command's gap rather than every frame.
    let now = u.ctx.input(|i| i.time);
    u.advance_clock(now + EMOTE_GAP);
    point(&mut u, at + vec2(10.0, 0.0));
    let journal = u.app.session.journal.clone();
    for k in 2..=4 {
        point(&mut u, at + vec2(10.0 * k as f32, 0.0));
    }
    assert_eq!(emote_count(&u), 1);
    assert!(u.app.session.journal == journal, "no tries until the command's gap is over");
    wait_gap(&mut u);
    point(&mut u, at + vec2(50.0, 0.0));
    assert_eq!(emote_count(&u), 2, "then it plays");
}

#[test]
fn a_wheel_click_let_go_in_its_frame_streams_nothing_into_the_next_press() {
    let (mut u, _, at) = board_with_sticky();
    point(&mut u, at);
    tap(&mut u, KEY);
    // The emote pressed and let go within one frame, then an unrelated press.
    let on = at - vec2(0.0, 50.0);
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(on), button(on, true), button(on, false)]);
    assert_eq!(emote_count(&u), 1, "the click plays it once");
    // (egui may hand the release to the next frame, ahead of that frame's own events.)
    let elsewhere = at + vec2(200.0, 0.0);
    u.button(elsewhere, true);
    wait_gap(&mut u);
    point(&mut u, elsewhere + vec2(10.0, 0.0));
    assert!(u.app.canvas.emote_stream.is_none());
    assert_eq!(emote_count(&u), 1, "the new press streams nothing");
}

#[test]
fn a_release_and_press_in_one_frame_ends_the_stream() {
    let (mut u, _, at) = board_with_sticky();
    start_stream(&mut u, at);
    let p = at + vec2(60.0, 0.0);
    let button = |pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(p), button(false), button(true)]);
    assert!(u.app.canvas.emote_stream.is_none(), "the press that picked it is over");
    wait_gap(&mut u);
    point(&mut u, p + vec2(10.0, 0.0));
    assert_eq!(emote_count(&u), 1, "the new press streams nothing");
}

#[test]
fn the_canvas_has_the_pointer_in_the_frame_a_stream_ends() {
    let (mut u, _, at) = board_with_sticky();
    start_stream(&mut u, at);
    let p = at + vec2(60.0, 0.0);
    point(&mut u, p);
    assert_ne!(u.app.canvas.last_pointer, Some(u.app.to_page(p)), "the stream has the pointer while it lasts");
    let q = p + vec2(20.0, 0.0);
    u.button(q, false);
    assert_eq!(u.app.canvas.last_pointer, Some(u.app.to_page(q)), "the frame it ends in already reaches the canvas");
}

#[test]
fn a_press_on_an_emote_that_moves_on_in_its_frame_streams_that_emote() {
    let (mut u, _, at) = board_with_sticky();
    point(&mut u, at);
    tap(&mut u, KEY);
    // Pressed on the heart, and in the same frame moved over the first stamp.
    let (heart, stamp) = (at - vec2(0.0, 50.0), at - vec2(0.0, 100.0));
    let press = Event::PointerButton { pos: heart, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(heart), press, Event::PointerMoved(stamp)]);
    assert!(stamps(&u).is_empty(), "no stamp placed");
    assert!(u.app.canvas.emote_stream.is_some(), "the heart streams");
    wait_gap(&mut u);
    let p = stamp + vec2(10.0, 0.0);
    point(&mut u, p);
    let want = u.app.to_page(p);
    let bursts: Vec<_> = u.app.session.ds().unwrap().emotes.iter().map(|b| (b.emote, b.x, b.y)).collect();
    assert_eq!(bursts.len(), 2, "{bursts:?}");
    assert!(bursts.iter().all(|b| b.0 == Emote::Heart), "{bursts:?}");
    assert!((bursts[1].1 - want.x).abs() < 1e-6 && (bursts[1].2 - want.y).abs() < 1e-6, "at the pointer: {bursts:?}");
}

#[test]
fn losing_the_window_focus_ends_the_stream() {
    let (mut u, _, at) = board_with_sticky();
    start_stream(&mut u, at);
    // The button goes up in another window: this one never hears the release.
    u.frame(vec![Event::WindowFocused(false)]);
    u.frame(vec![Event::WindowFocused(true)]);
    wait_gap(&mut u);
    point(&mut u, at + vec2(20.0, 0.0));
    assert!(u.app.canvas.emote_stream.is_none());
    assert_eq!(emote_count(&u), 1, "no bursts after the focus went");
}

#[test]
fn the_keys_move_the_highlight_with_the_keyboard_and_enter_picks() {
    let (mut u, _, at) = board_with_sticky();
    u.ctx.enable_accesskit();
    point(&mut u, at);
    tap(&mut u, KEY);
    tap(&mut u, Key::ArrowRight);
    tap(&mut u, Key::ArrowRight);
    u.frame(vec![]);
    assert_eq!(u.app.canvas.wheel.and_then(|w| w.hi), Some(1));
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Heart stamp", "the highlighted segment has the keyboard");
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    for name in ["Thumbs up stamp", "Check stamp", "Fire emote"] {
        assert!(nodes.iter().any(|(_, n)| n.role() == Role::MenuItem && n.label() == Some(name)), "{name} is named for screen readers");
    }
    // Back to the first.
    tap(&mut u, Key::ArrowLeft);
    tap(&mut u, Key::Enter);
    assert!(!crate::stamp_wheel::open(&u.app));
    assert_eq!(stamps(&u).first().map(|s| s.0), Some(Stamp::ThumbsUp));
    assert_eq!(u.ctx.memory(|m| m.focused()), crate::a11y::canvas_id(&u.ctx), "the keyboard goes back to the canvas");
}

#[test]
fn a_click_outside_the_wheel_cancels_it() {
    let (mut u, _, at) = board_with_sticky();
    let steps = undo_steps(&u);
    assert_eq!(click_at(vec2(0.0, -100.0), true), Some(0), "a click on a stamp picks it");
    assert_eq!(click_at(vec2(0.0, -400.0), true), None, "past the edge a click picks nothing");
    point(&mut u, at);
    tap(&mut u, KEY);
    assert!(crate::stamp_wheel::open(&u.app));
    // Straight above the wheel, past its stamp ring.
    let outside = at - vec2(0.0, 200.0);
    u.button(outside, true);
    u.button(outside, false);
    assert!(!crate::stamp_wheel::open(&u.app), "the click closed it");
    assert!(stamps(&u).is_empty() && u.app.session.ds().unwrap().emotes.is_empty(), "and placed nothing");
    assert_eq!(undo_steps(&u), steps);
}

#[test]
fn the_key_during_a_marker_stroke_leaves_the_stroke_to_finish() {
    let mut u = board();
    u.app.run("tool.marker", json!({"color": "#3067A9"}));
    u.frame(vec![]);
    let start = u.app.to_screen(10.0, 20.0);
    let end = u.app.to_screen(120.0, 40.0);
    u.drag_to(start, end);
    key(&mut u, KEY, true);
    assert!(!crate::stamp_wheel::open(&u.app), "no wheel in the middle of a stroke");
    key(&mut u, KEY, false);
    u.button(end, false);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.nodes().filter(|n| n.board == Some(BoardItem::Ink)).count(), 1, "the stroke ended normally");
    assert!(u.app.session.ds().unwrap().interaction.is_none());
}

#[test]
fn the_key_during_a_move_drag_leaves_the_drag_to_finish() {
    let (mut u, sticky, at) = board_with_sticky();
    let before = u.app.session.doc().unwrap().world_bounds(sticky).unwrap();
    let steps = undo_steps(&u);
    u.drag_to(at, at + vec2(60.0, 0.0));
    key(&mut u, KEY, true);
    assert!(!crate::stamp_wheel::open(&u.app), "no wheel in the middle of a drag");
    key(&mut u, KEY, false);
    u.button(at + vec2(60.0, 0.0), false);
    let after = u.app.session.doc().unwrap().world_bounds(sticky).unwrap();
    assert!(after.x0 > before.x0, "the sticky moved");
    assert!(u.app.session.ds().unwrap().interaction.is_none() && undo_steps(&u) == steps + 1, "the drag ended as one step");
}

#[test]
fn switching_pages_closes_the_wheel_without_placing() {
    let (mut u, _, at) = board_with_sticky();
    point(&mut u, at);
    tap(&mut u, KEY);
    assert!(crate::stamp_wheel::open(&u.app));
    u.app.run("page.add", json!({}));
    u.frame(vec![]);
    assert!(!crate::stamp_wheel::open(&u.app), "the wheel belongs to the page it opened on");
    // Enter would have picked; nothing lands on either page.
    tap(&mut u, Key::Enter);
    let doc = u.app.session.doc().unwrap();
    assert!(!doc.nodes().any(|n| matches!(n.board, Some(BoardItem::Stamp { .. }))));
}

#[test]
fn the_key_with_one_of_the_apps_menus_open_opens_no_wheel() {
    let (mut u, _, at) = board_with_sticky();
    point(&mut u, at);
    u.app.ui.main_menu = true;
    tap(&mut u, KEY);
    assert!(!crate::stamp_wheel::open(&u.app), "the main menu has the keys");
    u.app.ui.main_menu = false;
    u.frame(vec![]);
    tap(&mut u, KEY);
    assert!(crate::stamp_wheel::open(&u.app), "and once it closes the key opens the wheel");
}

#[test]
fn bursts_that_land_past_the_screen_are_skipped() {
    let (mut u, _, _) = board_with_sticky();
    let clip = u.app.canvas.rect;
    assert!(burst_at(&u.app, clip, 100.0, 100.0).is_some(), "one on the canvas shows");
    for (x, y) in [(1e300, 0.0), (0.0, -1e300), (f64::MAX, f64::MAX), (1e7, 1e7), (-1e6, 50.0)] {
        assert_eq!(burst_at(&u.app, clip, x, y), None, "({x}, {y}) shows nowhere on screen");
    }
    // Yours, through the command, and someone else's, as the live session records it: drawn
    // without a fault and kept until they end.
    let r = u.app.session.execute("board.emote", &json!({"kind": "fire", "x": 1e300, "y": -1e300})).unwrap();
    assert_eq!(r["kind"], "fire");
    let page = u.app.session.ds().unwrap().page;
    u.app.session.ds_mut().unwrap().emotes.push(EmoteBurst {
        emote: Emote::Clap,
        page,
        x: f64::MAX,
        y: f64::MIN,
        at: web_time::Instant::now(),
        by: Some("Ada".into()),
    });
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.ds().unwrap().emotes.len(), 2);
}
