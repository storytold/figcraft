//! Cursor chat, spotlights and high-fives in the engine's live state, against the scripted link.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::{Accepted, ClientMsg, ServerMsg};
use figcraft_collab::{Change, Prop};
use serde_json::json;
use web_time::Instant;

use crate::live::{Event, Peer, Presence, Role, Signal};
use crate::live_tests::{Script, info, push, serve, session};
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
fn a_hand_raised_back_is_a_high_five_when_the_host_says_so() {
    let (mut s, script) = joined(true);
    let r = s.execute("collab.highFive", &json!({"peer": 1})).unwrap();
    assert_eq!((r["peer"].clone(), r["name"].clone(), r["answers"].clone()), (json!(1), json!("Hana"), json!(false)));
    assert_eq!(sent(&script), vec![Signal::high_five(1)]);
    assert_eq!(s.live_summary()["highFive"], json!({"to": 1, "clapped": false}));
    // The host passes yours back still waiting: nothing changes.
    push(&script, vec![Event::Signal(2, Signal::high_five(1))]);
    s.live_poll();
    assert_eq!(s.live_summary()["highFive"], json!({"to": 1, "clapped": false}));
    // Hana raises hers back and the host says it met yours: both hands play the high-five.
    push(&script, vec![Event::Signal(1, Signal::high_five_clap(2))]);
    s.live_poll();
    let summary = s.live_summary();
    assert_eq!(summary["highFive"], json!({"to": 1, "clapped": true}));
    assert_eq!(summary["peers"][0]["highFive"], json!({"to": 2, "clapped": true}));
    assert_eq!(summary["peers"][1]["highFive"], json!(null));
    // Others' hands show too: Ada's raised to Hana.
    push(&script, vec![Event::Signal(3, Signal::high_five(1))]);
    s.live_poll();
    assert_eq!(s.live_summary()["peers"][1]["highFive"], json!({"to": 1, "clapped": false}));
    // Answering a hand raised to you: the command says it answers one; the high-five plays when
    // the host passes yours back as met.
    let (mut s, script) = joined(true);
    push(&script, vec![Event::Signal(3, Signal::high_five(2))]);
    s.live_poll();
    assert_eq!(s.execute("collab.highFive", &json!({"peer": 3})).unwrap()["answers"], true);
    assert_eq!(s.live_summary()["highFive"], json!({"to": 3, "clapped": false}), "not before the host says so");
    push(&script, vec![Event::Signal(2, Signal::high_five_clap(3))]);
    s.live_poll();
    let summary = s.live_summary();
    assert_eq!(summary["highFive"], json!({"to": 3, "clapped": true}));
    assert_eq!(summary["peers"][1]["highFive"], json!({"to": 2, "clapped": true}));
    // The host said no (it came too late on its clock): yours waits alone, whatever this app saw.
    let (mut s, script) = joined(true);
    push(&script, vec![Event::Signal(3, Signal::high_five(2))]);
    s.live_poll();
    s.execute("collab.highFive", &json!({"peer": 3})).unwrap();
    push(&script, vec![Event::Signal(2, Signal::high_five(3))]);
    s.live_poll();
    assert_eq!(s.live_summary()["highFive"], json!({"to": 3, "clapped": false}));
}

#[test]
fn your_hands_coming_back_late_end_as_the_host_sent_them() {
    // You raise a hand to Hana, she raises hers back in time, and a gap later you raise another
    // to her, all before anything comes back from the host.
    let (mut s, script) = joined(true);
    s.execute("collab.highFive", &json!({"peer": 1})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(Signal::HIGH_FIVE_GAP_MS));
    s.execute("collab.highFive", &json!({"peer": 1})).unwrap();
    // Then it all arrives, in the host's order: your first hand, the high-five, your second hand.
    push(&script, vec![Event::Signal(2, Signal::high_five(1)), Event::Signal(1, Signal::high_five_clap(2)), Event::Signal(2, Signal::high_five(1))]);
    s.live_poll();
    // Your newer hand waits, as everyone else sees it; Hana's high-five still plays.
    let summary = s.live_summary();
    assert_eq!(summary["highFive"], json!({"to": 1, "clapped": false}));
    assert_eq!(summary["peers"][0]["highFive"], json!({"to": 2, "clapped": true}));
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

/// Hands as (who, to whom and whether it is a high-five).
type Shown = Vec<(u32, Option<(u32, bool)>)>;

/// The hands `s` shows, for Hana (1) and Ada (3).
fn hands_of(s: &Session) -> Shown {
    [1, 3].into_iter().map(|who| (who, s.live().hands.get(who, Instant::now()).map(|h| (h.to, h.clap.is_some())))).collect()
}

/// `events` delivered all in one poll, and one poll each: what each shows.
fn both_ways(events: &[Event]) -> (Shown, Shown) {
    let (mut s, script) = joined(true);
    push(&script, events.to_vec());
    s.live_poll();
    let (mut t, script) = joined(true);
    for e in events {
        push(&script, vec![e.clone()]);
        t.live_poll();
    }
    (hands_of(&s), hands_of(&t))
}

#[test]
fn hands_arriving_together_end_as_everyone_sees_them() {
    // Hana raised a hand to Ada, Ada raised hers back within the wait (the host says they met),
    // then Hana raised one to you. Delivered all at once or one at a time: the same hands, as on
    // every other screen.
    let met = [Event::Signal(1, Signal::high_five(3)), Event::Signal(3, Signal::high_five_clap(1)), Event::Signal(1, Signal::high_five(2))];
    let (together, apart) = both_ways(&met);
    assert_eq!(together, apart);
    assert_eq!(together, vec![(1, Some((2, false))), (3, Some((1, true)))], "Ada's high-five with Hana, then Hana's hand to you");
}

#[test]
fn hands_raised_back_too_late_never_meet_however_they_arrive() {
    // Ada raised hers back five seconds after Hana's, on the host's clock: the host passed it on
    // as not met. Held back and delivered together here (within the wait on this app's clock),
    // it still isn't a high-five; delivered promptly, it isn't either.
    let late = [Event::Signal(1, Signal::high_five(3)), Event::Signal(3, Signal::high_five(1))];
    let (together, apart) = both_ways(&late);
    assert_eq!(together, apart);
    assert_eq!(together, vec![(1, Some((3, false))), (3, Some((1, false)))]);
    // In time, on the host's clock, but delivered late here, after Hana's hand would have faded:
    // the high-five plays, as everywhere else.
    let (mut s, script) = joined(true);
    push(&script, vec![Event::Signal(3, Signal::high_five_clap(1))]);
    s.live_poll();
    assert_eq!(hands_of(&s), vec![(1, Some((3, true))), (3, Some((1, true)))]);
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
fn a_wave_counts_only_next_to_a_cursor_you_can_see() {
    let (mut s, script) = joined(true);
    let page = s.page().unwrap();
    push(&script, vec![Event::Presence(1, Presence { cursor: Some((page, 100.0, 100.0)), ..Default::default() })]);
    s.live_poll();
    let pointer = |s: &mut Session, xs: &[f64]| {
        for x in xs {
            s.live_pointer(Some((*x, 120.0)), Some((*x, 120.0)));
        }
    };
    // Two turns far from Hana, the third next to her: not a wave next to her.
    pointer(&mut s, &[460.0, 430.0, 400.0, 420.0, 440.0, 400.0, 300.0, 200.0, 140.0, 160.0]);
    assert!(sent(&script).is_empty());
    // With others' cursors hidden, a whole wave where Hana's would be does nothing.
    s.live_pointer(None, None);
    s.execute("view.multiplayerCursors", &json!({"on": false})).unwrap();
    let side_to_side = [120.0, 140.0, 160.0, 140.0, 120.0, 140.0, 160.0, 140.0, 120.0];
    pointer(&mut s, &side_to_side);
    assert!(sent(&script).is_empty());
    // Half a wave while hidden, the rest once they show again: not one either.
    pointer(&mut s, &side_to_side[..5]);
    s.execute("view.multiplayerCursors", &json!({"on": true})).unwrap();
    pointer(&mut s, &side_to_side[5..]);
    assert!(sent(&script).is_empty());
    // A whole wave next to her, seen, does it.
    pointer(&mut s, &side_to_side);
    assert_eq!(sent(&script), vec![Signal::high_five(1)]);
    // Agents raise hands whatever the view shows.
    let (mut s, script) = joined(true);
    s.execute("view.multiplayerCursors", &json!({"on": false})).unwrap();
    s.execute("collab.highFive", &json!({"peer": 1})).unwrap();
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

/// Through the engine's own signal path (not `Client::receive` directly): until the host's
/// `ready_for(nodeGuid)` lands here, this client's creations go out tokenless; after it, the
/// token rides along and the server's ack of that batch leaves the optimistic token untouched.
#[test]
fn tokens_ride_only_after_the_hosts_node_guid_ready() {
    let (mut s, script) = session();
    s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    let (_server, me, mut welcome) = serve(s.doc().unwrap());
    // As a welcome from a server of before the capability field: no token readiness in it.
    if let Event::Sync(ServerMsg::Welcome { guid_capable, .. }) = &mut welcome {
        *guid_capable = false;
    }
    push(&script, vec![Event::Welcome { info: info(Role::Guest, me), peers: vec![] }, welcome, Event::Signal(me, Signal::ready())]);
    s.live_poll();
    let page = s.doc().unwrap().first_page().unwrap();
    let carries_guid = |changes: &[Change]| {
        changes.iter().any(|c| match c {
            Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Guid),
            Change::Set { prop: Prop::Guid, .. } => true,
            _ => false,
        })
    };
    let last_batch = |script: &Arc<Mutex<Script>>| {
        script
            .lock()
            .unwrap()
            .msgs
            .iter()
            .rev()
            .find_map(|m| match m {
                ClientMsg::Changes { batch_id, changes, .. } => Some((*batch_id, changes.clone())),
                _ => None,
            })
            .expect("a batch went out")
    };
    let rect = |s: &mut Session, name: &str| {
        let out = s.execute("node.create", &json!({"type": "rectangle", "parent": page, "name": name, "width": 10, "height": 10})).unwrap();
        crate::params::id_of(&out["id"]).unwrap()
    };

    let _first = rect(&mut s, "First");
    let (batch1, changes1) = last_batch(&script);
    assert!(!carries_guid(&changes1), "no token rides before the host's ready_for: {changes1:?}");
    push(&script, vec![Event::Sync(ServerMsg::Changes(Accepted { seq: 1, batch_id: batch1, author: me, changes: changes1 }))]);
    s.live_poll();

    push(&script, vec![Event::Signal(me, Signal::ready_for(Signal::NODE_GUID))]);
    s.live_poll();
    let second = rect(&mut s, "Second");
    let optimistic = s.doc().unwrap().node(second).unwrap().guid;
    assert!(!optimistic.is_zero());
    let (batch2, changes2) = last_batch(&script);
    assert!(carries_guid(&changes2), "the token rides after ready_for(nodeGuid): {changes2:?}");
    push(&script, vec![Event::Sync(ServerMsg::Changes(Accepted { seq: 2, batch_id: batch2, author: me, changes: changes2 }))]);
    s.live_poll();
    assert_eq!(s.doc().unwrap().node(second).unwrap().guid, optimistic, "the ack does not change the token");
}

/// A server older than repeats couldn't decode one: until the host says it reads them (its
/// welcome, or its `ready_for(repeat)`), a repeat edit in the session is refused (nothing
/// changes), not stripped on its way out. A branch tab of the session's file syncs through the
/// same server: a repeat edit there is refused too, a repeat-only one and one that changes
/// something the server reads as well.
#[test]
fn a_repeat_edit_waits_for_the_hosts_repeat_ready() {
    let (mut s, script) = session();
    s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    let (_server, me, mut welcome) = serve(s.doc().unwrap());
    // As a welcome from a server of before repeats: no repeat readiness in it.
    if let Event::Sync(ServerMsg::Welcome { repeat_capable, .. }) = &mut welcome {
        *repeat_capable = false;
    }
    push(&script, vec![Event::Welcome { info: info(Role::Guest, me), peers: vec![] }, welcome, Event::Signal(me, Signal::ready())]);
    s.live_poll();
    let page = s.doc().unwrap().first_page().unwrap();
    let out = s.execute("node.create", &json!({"type": "rectangle", "parent": page, "name": "Petal", "width": 10, "height": 10})).unwrap();
    let petal = crate::params::id_of(&out["id"]).unwrap();
    let out = s.execute("object.group", &json!({"ids": [petal]})).unwrap();
    let g = crate::params::id_of(&out["id"]).unwrap();
    let repeat = json!({"ids": [g], "props": {"repeat": {"count": 8}}});
    let renamed = json!({"ids": [g], "props": {"name": "Ring", "repeat": {"count": 8}}});
    assert!(s.execute("node.set", &repeat).is_err(), "an older server: refused");
    assert!(s.doc().unwrap().node(g).unwrap().repeat.is_none(), "and nothing changed");

    s.execute("branch.create", &json!({"name": "Explore"})).unwrap();
    assert!(s.ds().unwrap().branch_of.is_some(), "on the branch tab");
    assert!(s.execute("node.set", &repeat).is_err(), "on a branch of the file: refused");
    assert!(s.execute("node.set", &renamed).is_err(), "with a change the server reads beside it too");
    let n = s.doc().unwrap().node(g).unwrap();
    assert!(n.repeat.is_none() && n.name != "Ring", "and nothing of it changed");

    push(&script, vec![Event::Signal(me, Signal::ready_for(Signal::REPEAT))]);
    s.live_poll();
    s.execute("node.set", &renamed).unwrap();
    assert!(s.doc().unwrap().node(g).unwrap().repeat.is_some(), "the branch takes it once the server reads repeats");
}
