//! The stamp wheel on a board, drawn headless: held and let go over a stamp it places that stamp
//! where it opened (stuck to the object there, one undo step, as the Stamp tool does), over an
//! emote it plays it, in the middle or with Escape it places nothing, and the keys move it.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, vec2};
use figcraft_doc::{BoardItem, NodeId, Stamp};
use figcraft_engine::board::Emote;
use serde_json::json;

use crate::board_ui_tests::board;
use crate::layers_drag_tests::Ui;
use crate::stamp_wheel::{KEY, slot_at};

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
    assert_eq!(slot_at(vec2(0.0, 0.0)), None, "the middle cancels");
    assert_eq!(slot_at(vec2(0.0, -100.0)), Some(0), "the stamps go round the outside, the first at the top");
    assert_eq!(slot_at(vec2(0.0, -400.0)), Some(0), "past the edge still picks the stamp that way");
    assert_eq!(slot_at(vec2(0.0, -50.0)), Some(Stamp::ALL.len()), "the emotes go round the inside");
    let right = slot_at(vec2(100.0, 0.0)).unwrap();
    assert!(right > 0 && right < Stamp::ALL.len(), "clockwise from the top");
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
