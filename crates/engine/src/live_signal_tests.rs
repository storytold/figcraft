//! Cursor chat, spotlights and high-fives in the engine's live state, against the scripted link.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::ClientMsg;
use serde_json::json;
use web_time::Instant;

use crate::live::{Event, Peer, Presence, Role, Signal};
use crate::live_tests::{Script, info, push, session};
use crate::{EngineError, Session};

fn peer(id: u32, name: &str) -> Peer {
    Peer { client_id: id, name: name.into(), color: "#9747FF".into() }
}

/// The signals sent so far.
fn sent(script: &Arc<Mutex<Script>>) -> Vec<Signal> {
    script.lock().unwrap().msgs.iter().filter_map(|m| if let ClientMsg::Signal(s) = m { Some(s.clone()) } else { None }).collect()
}

/// Joined as client 2 with Hana (1) and Ada (3) in the session; `ready`: the host reads signals,
/// high-fives among them.
fn joined(ready: bool) -> (Session, Arc<Mutex<Script>>) {
    joined_with(if ready { vec![Signal::ready(), Signal::ready_for(Signal::HIGH_FIVE)] } else { Vec::new() })
}

/// [`joined`], the host saying `readies` about you after the welcome.
fn joined_with(readies: Vec<Signal>) -> (Session, Arc<Mutex<Script>>) {
    let (mut s, script) = session();
    s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    let mut events = vec![Event::Welcome { info: info(Role::Guest, 2), peers: vec![peer(1, "Hana"), peer(3, "Ada")] }];
    events.extend(readies.into_iter().map(|r| Event::Signal(2, r)));
    push(&script, events);
    s.live_poll();
    (s, script)
}

#[test]
fn chat_needs_a_session_whose_host_reads_it() {
    let (mut s, _) = session();
    assert!(matches!(s.execute("collab.cursorChat", &json!({"text": "hi"})), Err(EngineError::Disabled(..))));
    // Opening the box outside a session does nothing (the `/` key stays quiet).
    assert_eq!(s.execute("collab.cursorChat", &json!({})).unwrap()["open"], false);
    assert!(s.ui_requests.is_empty());
    assert!(s.execute("collab.spotlight", &json!({"on": true})).is_err());
    let (mut s, script) = joined(false);
    let err = s.execute("collab.cursorChat", &json!({"text": "hi"})).unwrap_err().to_string();
    assert!(err.contains("older version"), "{err}");
    assert!(sent(&script).is_empty());
    // Someone else's "ready" isn't the host speaking to you.
    push(&script, vec![Event::Signal(1, Signal::ready())]);
    s.live_poll();
    assert!(!s.live().signals);
    push(&script, vec![Event::Signal(2, Signal::ready())]);
    s.live_poll();
    assert!(s.live().signals);
    assert_eq!(s.live_summary()["signals"], true);
}

#[test]
fn your_chat_goes_out_cleaned_once_per_change() {
    let (mut s, script) = joined(true);
    assert_eq!(s.execute("collab.cursorChat", &json!({})).unwrap()["open"], true);
    assert_eq!(s.ui_requests.last().map(|r| r.kind.as_str()), Some("dialog.cursorChat"));
    let r = s.execute("collab.cursorChat", &json!({"text": "hello\nthere"})).unwrap();
    assert_eq!(r["chat"], "hello there");
    s.live_chat("hello there").unwrap();
    let long = "x".repeat(500);
    assert_eq!(s.live_chat(&long).unwrap().len(), Signal::MAX_CHAT);
    s.execute("collab.cursorChat", &json!({"text": ""})).unwrap();
    s.execute("collab.cursorChat", &json!({"text": ""})).unwrap();
    let texts: Vec<String> = sent(&script).into_iter().map(|s| s.text).collect();
    assert_eq!(texts, ["hello there".to_string(), "x".repeat(Signal::MAX_CHAT), String::new()], "unchanged text isn't sent again");
    assert!(s.execute("collab.cursorChat", &json!({"text": 5})).is_err());
    assert_eq!(s.live_summary()["chat"], "");
}

#[test]
fn others_chat_shows_until_closed_or_they_leave() {
    let (mut s, script) = joined(true);
    push(
        &script,
        vec![
            Event::Signal(1, Signal::chat("hey")),
            Event::Signal(3, Signal::chat("bad\u{1b}[2J")),
            // A high-five raised to you: accepted.
            Event::Signal(1, Signal { kind: "highFive".into(), text: "2".into() }),
            // Not in the session, unknown kinds and malformed signals: ignored.
            Event::Signal(9, Signal::chat("ghost")),
            Event::Signal(3, Signal { kind: "highFive".into(), text: String::new() }),
            Event::Signal(1, Signal { kind: "fistBump".into(), text: String::new() }),
            Event::Signal(1, Signal { kind: "spotlight".into(), text: "maybe".into() }),
        ],
    );
    s.live_poll();
    assert_eq!(s.live().hands.get(1, Instant::now()).map(|h| h.to), Some(2));
    assert!(s.live().hands.get(3, Instant::now()).is_none());
    assert_eq!(s.live().chats.get(&1).map(String::as_str), Some("hey"));
    assert_eq!(s.live().chats.get(&3).map(String::as_str), Some("bad [2J"), "control characters never reach the canvas");
    assert_eq!(s.live().chats.len(), 2);
    assert_eq!(s.live().spotlight, None);
    let peers = s.live_summary()["peers"].clone();
    assert_eq!(peers[0]["chat"], "hey");
    push(&script, vec![Event::Signal(1, Signal::chat("")), Event::PeerLeft(3)]);
    s.live_poll();
    assert!(s.live().chats.is_empty());
}

#[test]
fn a_spotlight_makes_you_follow_until_you_move() {
    let (mut s, script) = joined(true);
    push(&script, vec![Event::Signal(1, Signal::spotlight(true)), Event::Presence(1, Presence::default())]);
    s.live_poll();
    assert_eq!((s.live().spotlight, s.live().follow), (Some(1), Some(1)));
    assert!(s.message.take().unwrap().contains("Hana is spotlighting"));
    // Moving your view stops following; the spotlight goes on (the banner offers to follow again).
    push(&script, vec![Event::Presence(1, Presence { viewport: Some((s.page().unwrap(), 0.0, 0.0, 600.0, 400.0)), ..Default::default() })]);
    s.live_poll();
    s.ds_mut().unwrap().view.cx += 50.0;
    s.live_sync();
    assert_eq!((s.live().spotlight, s.live().follow), (Some(1), None));
    s.execute("collab.follow", &json!({"client": 1})).unwrap();
    // Ada takes over; then she stops and nobody is followed.
    push(&script, vec![Event::Signal(3, Signal::spotlight(true))]);
    s.live_poll();
    assert_eq!((s.live().spotlight, s.live().follow), (Some(3), Some(3)));
    push(&script, vec![Event::Signal(1, Signal::spotlight(false))]);
    s.live_poll();
    assert_eq!(s.live().spotlight, Some(3), "an old presenter stopping changes nothing");
    push(&script, vec![Event::Signal(3, Signal::spotlight(false))]);
    s.live_poll();
    assert_eq!((s.live().spotlight, s.live().follow), (None, None));
    // The presenter leaving ends it too.
    push(&script, vec![Event::Signal(1, Signal::spotlight(true)), Event::PeerLeft(1)]);
    s.live_poll();
    assert_eq!((s.live().spotlight, s.live().follow), (None, None));
}

#[test]
fn spotlighting_yourself() {
    let (mut s, script) = joined(true);
    s.execute("collab.follow", &json!({"client": 1})).unwrap();
    assert_eq!(s.execute("collab.spotlight", &json!({})).unwrap()["spotlighting"], true);
    assert_eq!(s.live().follow, None, "a presenter follows nobody");
    s.execute("collab.spotlight", &json!({"on": true})).unwrap();
    assert_eq!(sent(&script), vec![Signal::spotlight(true)], "on twice is sent once");
    assert!(s.execute("collab.spotlight", &json!({"on": "yes"})).is_err());
    // Someone else's spotlight takes over yours.
    push(&script, vec![Event::Signal(3, Signal::spotlight(true))]);
    s.live_poll();
    assert!(!s.live().spotlighting);
    assert_eq!(s.live().follow, Some(3));
    s.execute("collab.spotlight", &json!({"on": true})).unwrap();
    // A reconnect: the host hears it again once it reads signals again.
    push(&script, vec![Event::Status(crate::live::Status::Reconnecting { attempt: 1 })]);
    s.live_poll();
    assert!(!s.live().signals && s.live().spotlighting);
    push(&script, vec![Event::Welcome { info: info(Role::Guest, 2), peers: vec![peer(1, "Hana")] }, Event::Signal(2, Signal::ready())]);
    s.live_poll();
    assert_eq!(sent(&script).last(), Some(&Signal::spotlight(true)));
    assert_eq!(sent(&script).len(), 3);
    s.execute("collab.spotlight", &json!({})).unwrap();
    assert_eq!(sent(&script).last(), Some(&Signal::spotlight(false)));
    // Leaving forgets it all.
    s.execute("collab.leave", &json!({})).unwrap();
    assert!(!s.live().spotlighting && !s.live().signals && s.live().chat.is_empty());
}

#[test]
fn high_fives_need_a_session_whose_host_reads_them() {
    let (mut s, _) = session();
    assert!(matches!(s.execute("collab.highFive", &json!({"peer": 1})), Err(EngineError::Disabled(..))));
    let (mut s, script) = joined(false);
    let err = s.execute("collab.highFive", &json!({"peer": 1})).unwrap_err().to_string();
    assert!(err.contains("older version"), "{err}");
    assert!(sent(&script).is_empty());
    // A host that reads signals but is older than high-fives: chat works, high-fives don't.
    let (mut s, script) = joined_with(vec![Signal::ready()]);
    assert!(s.live().signals && !s.live().high_fives);
    let err = s.execute("collab.highFive", &json!({"peer": 1})).unwrap_err().to_string();
    assert!(err.contains("older version without high-fives"), "{err}");
    assert!(sent(&script).is_empty(), "nothing goes out for the host to drop");
    assert_eq!(s.live_summary()["highFives"], false);
    s.execute("collab.cursorChat", &json!({"text": "hi"})).unwrap();
    // Someone else's "ready for high-fives" isn't the host speaking to you.
    push(&script, vec![Event::Signal(1, Signal::ready_for(Signal::HIGH_FIVE))]);
    s.live_poll();
    assert!(!s.live().high_fives);
    push(&script, vec![Event::Signal(2, Signal::ready_for(Signal::HIGH_FIVE))]);
    s.live_poll();
    assert!(s.live().high_fives);
    assert_eq!(s.live_summary()["highFives"], true);
    // A reconnect forgets it until the host says so again.
    push(&script, vec![Event::Status(crate::live::Status::Reconnecting { attempt: 1 })]);
    s.live_poll();
    assert!(!s.live().high_fives);
}

#[test]
fn a_hand_raised_back_is_a_high_five() {
    let (mut s, script) = joined(true);
    let r = s.execute("collab.highFive", &json!({"peer": 1})).unwrap();
    assert_eq!((r["peer"].clone(), r["name"].clone(), r["clapped"].clone()), (json!(1), json!("Hana"), json!(false)));
    assert_eq!(sent(&script), vec![Signal::high_five(1)]);
    assert_eq!(s.live_summary()["highFive"], json!({"to": 1, "clapped": false}));
    // Hana raises hers back: both hands play the high-five.
    push(&script, vec![Event::Signal(1, Signal::high_five(2))]);
    s.live_poll();
    let summary = s.live_summary();
    assert_eq!(summary["highFive"], json!({"to": 1, "clapped": true}));
    assert_eq!(summary["peers"][0]["highFive"], json!({"to": 2, "clapped": true}));
    assert_eq!(summary["peers"][1]["highFive"], json!(null));
    // Others' hands show too: Ada's raised to Hana.
    push(&script, vec![Event::Signal(3, Signal::high_five(1))]);
    s.live_poll();
    assert_eq!(s.live_summary()["peers"][1]["highFive"], json!({"to": 1, "clapped": false}));
    // Answering a hand raised to you, the command says it was a high-five.
    let (mut s, script) = joined(true);
    push(&script, vec![Event::Signal(3, Signal::high_five(2))]);
    s.live_poll();
    assert_eq!(s.execute("collab.highFive", &json!({"peer": 3})).unwrap()["clapped"], true);
}

#[test]
fn your_high_five_goes_to_someone_in_the_session_at_most_once_a_gap() {
    let (mut s, script) = joined(true);
    for bad in [json!({}), json!({"peer": "1"}), json!({"peer": -1}), json!({"peer": 2}), json!({"peer": 9}), json!({"peer": 1.5})] {
        assert!(s.execute("collab.highFive", &bad).is_err(), "{bad}");
    }
    assert!(sent(&script).is_empty());
    s.execute("collab.highFive", &json!({"peer": 1})).unwrap();
    let err = s.execute("collab.highFive", &json!({"peer": 3})).unwrap_err().to_string();
    assert!(err.contains("wait a moment"), "{err}");
    assert_eq!(sent(&script), vec![Signal::high_five(1)], "too soon: not sent");
    // Hana leaving takes your hand to her, not your wait (the host keeps it too).
    push(&script, vec![Event::PeerLeft(1)]);
    s.live_poll();
    assert!(s.live().hands.get(2, Instant::now()).is_none());
    let err = s.execute("collab.highFive", &json!({"peer": 3})).unwrap_err().to_string();
    assert!(err.contains("wait a moment"), "{err}");
    assert_eq!(sent(&script).len(), 1);
}

#[test]
fn others_high_fives_are_checked_again() {
    let (mut s, script) = joined(true);
    let hand = |s: &Session, who: u32| s.live().hands.get(who, Instant::now()).map(|h| h.to);
    push(
        &script,
        vec![
            // To nobody in the session, to themselves, or from nobody in it: ignored.
            Event::Signal(1, Signal::high_five(9)),
            Event::Signal(3, Signal::high_five(3)),
            Event::Signal(9, Signal::high_five(2)),
        ],
    );
    s.live_poll();
    assert_eq!(s.live().hands.showing(Instant::now()).count(), 0);
    // Two hands the host passed on arriving together (delivery held them back): both count, the
    // later one shows. The gap is the host's to keep, on its clock, not this app's.
    push(&script, vec![Event::Signal(3, Signal::high_five(2)), Event::Signal(3, Signal::high_five(1))]);
    s.live_poll();
    assert_eq!(hand(&s, 3), Some(1));
    // Hana leaving takes her hand and the ones raised to her.
    push(&script, vec![Event::Signal(1, Signal::high_five(2)), Event::PeerLeft(1)]);
    s.live_poll();
    assert_eq!((hand(&s, 1), hand(&s, 3)), (None, None));
    // A reconnect forgets them all.
    s.execute("collab.highFive", &json!({"peer": 3})).unwrap();
    push(&script, vec![Event::Status(crate::live::Status::Reconnecting { attempt: 1 })]);
    s.live_poll();
    assert_eq!(s.live().hands.showing(Instant::now()).count(), 0);
}

#[test]
fn hands_arriving_together_end_as_everyone_sees_them() {
    // Hana raised a hand to Ada, then a second later one to you; Ada raised hers back to Hana in
    // between. Delivered late, all at once, here: the high-five with Ada still happened, and
    // Hana's hand to you is up, as on every other screen.
    let (mut s, script) = joined(true);
    let now = Instant::now;
    push(&script, vec![Event::Signal(1, Signal::high_five(3)), Event::Signal(3, Signal::high_five(1)), Event::Signal(1, Signal::high_five(2))]);
    s.live_poll();
    assert!(s.live().hands.get(3, now()).is_some_and(|h| h.to == 1 && h.clap.is_some()), "Ada's high-five with Hana");
    assert!(s.live().hands.get(1, now()).is_some_and(|h| h.to == 2 && h.clap.is_none()), "Hana's later hand, to you");
    // You raise yours back: the high-five with Hana, at once.
    assert_eq!(s.execute("collab.highFive", &json!({"peer": 1})).unwrap()["clapped"], true);
    // The same two hands from Hana arriving one poll apart end the same way.
    let (mut t, script) = joined(true);
    for e in [Event::Signal(1, Signal::high_five(3)), Event::Signal(3, Signal::high_five(1)), Event::Signal(1, Signal::high_five(2))] {
        push(&script, vec![e]);
        t.live_poll();
    }
    for who in [1, 3] {
        let (a, b) = (s.live().hands.get(who, now()).map(|h| h.to), t.live().hands.get(who, now()).map(|h| h.to));
        assert_eq!(a, b, "client {who}'s hand");
    }
    assert_eq!(t.execute("collab.highFive", &json!({"peer": 1})).unwrap()["clapped"], true);
}

#[test]
fn a_wave_next_to_someones_cursor_raises_your_hand_to_them() {
    let (mut s, script) = joined(true);
    let page = s.page().unwrap();
    let at = |x: f64, y: f64| Presence { cursor: Some((page, x, y)), ..Default::default() };
    push(&script, vec![Event::Presence(1, at(100.0, 100.0)), Event::Presence(3, at(400.0, 100.0))]);
    s.live_poll();
    // The pointer side to side and back twice, 40 screen pixels each way, the view at `zoom` (the
    // screen point is the page point times the zoom: the view isn't panned).
    let wave = |s: &mut Session, x0: f64, zoom: f64| {
        s.ds_mut().unwrap().view.zoom = zoom;
        for dx in [0.0, 20.0, 40.0, 20.0, 0.0, 20.0, 40.0, 20.0, 0.0] {
            let x = x0 + dx / zoom;
            s.live_pointer(Some((x, 120.0)), Some((x * zoom, 120.0 * zoom)));
        }
    };
    // Far from everyone: nothing.
    wave(&mut s, 1000.0, 1.0);
    assert!(sent(&script).is_empty());
    assert_eq!(s.live().cursor, Some((1000.0, 120.0)), "the pointer is your cursor");
    // Just moving past someone: nothing.
    for x in [60.0, 80.0, 100.0, 120.0, 140.0] {
        s.live_pointer(Some((x, 120.0)), Some((x, 120.0)));
    }
    assert!(sent(&script).is_empty());
    // Next to Hana: your hand goes up to her (the nearest).
    wave(&mut s, 120.0, 1.0);
    assert_eq!(sent(&script), vec![Signal::high_five(1)]);
    assert_eq!(s.live().hands.get(2, Instant::now()).map(|h| h.to), Some(1));
    // Waving on: not again until the gap is over.
    wave(&mut s, 120.0, 1.0);
    assert_eq!(sent(&script).len(), 1);
    // Nearness is on screen: zoomed out to 10 %, Ada 280 units away is 28 pixels away.
    let (mut s, script) = joined(true);
    push(&script, vec![Event::Presence(3, at(400.0, 100.0))]);
    s.live_poll();
    wave(&mut s, 120.0, 0.1);
    assert_eq!(sent(&script), vec![Signal::high_five(3)]);
    // Off the canvas: no cursor, and nothing.
    s.live_pointer(None, None);
    assert_eq!(s.live().cursor, None);
}

#[test]
fn only_the_pointer_itself_waves() {
    let (mut s, script) = joined(true);
    let page = s.page().unwrap();
    push(&script, vec![Event::Presence(1, Presence { cursor: Some((page, 100.0, 100.0)), ..Default::default() })]);
    s.live_poll();
    let side_to_side = [0.0, 20.0, 40.0, 20.0, 0.0, 20.0, 40.0, 20.0, 0.0];
    // The view panning side to side under a still pointer moves your cursor on the page, not the
    // pointer: no wave.
    for dx in side_to_side {
        s.live_pointer(Some((120.0 + dx, 120.0)), Some((500.0, 300.0)));
    }
    assert!(sent(&script).is_empty());
    assert_eq!(s.live().cursor, Some((120.0, 120.0)), "your cursor still follows the page");
    // A drag (a button held, or a gesture under way) is no gesture sample: the same movement
    // while dragging sends nothing.
    for dx in side_to_side {
        s.live_pointer(Some((120.0 + dx, 120.0)), None);
    }
    assert!(sent(&script).is_empty());
    // A drag in the middle of a wave starts it over: half a wave, a drag step, half a wave.
    s.live_pointer(None, None);
    for (i, dx) in side_to_side.iter().enumerate() {
        let screen = (i != 4).then_some((120.0 + dx, 120.0));
        s.live_pointer(Some((120.0 + dx, 120.0)), screen);
    }
    assert!(sent(&script).is_empty());
    // Leaving the canvas does too.
    s.live_pointer(None, None);
    for (i, dx) in side_to_side.iter().enumerate() {
        if i == 4 {
            s.live_pointer(None, None);
        } else {
            s.live_pointer(Some((120.0 + dx, 120.0)), Some((120.0 + dx, 120.0)));
        }
    }
    assert!(sent(&script).is_empty());
    // A whole wave of the pointer itself does it.
    s.live_pointer(None, None);
    for dx in side_to_side {
        s.live_pointer(Some((120.0 + dx, 120.0)), Some((120.0 + dx, 120.0)));
    }
    assert_eq!(sent(&script), vec![Signal::high_five(1)]);
}

#[test]
fn a_host_without_high_fives_gets_no_wave() {
    let (mut s, script) = joined_with(vec![Signal::ready()]);
    let page = s.page().unwrap();
    push(&script, vec![Event::Presence(1, Presence { cursor: Some((page, 100.0, 100.0)), ..Default::default() })]);
    s.live_poll();
    for dx in [0.0, 20.0, 40.0, 20.0, 0.0, 20.0, 40.0, 20.0, 0.0] {
        s.live_pointer(Some((120.0 + dx, 120.0)), Some((120.0 + dx, 120.0)));
    }
    assert!(sent(&script).is_empty());
    assert_eq!(s.live().hands.showing(Instant::now()).count(), 0);
}
