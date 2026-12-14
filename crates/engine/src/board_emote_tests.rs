//! Emotes (`board.emote` on boards, `collab.emote` in any file's live session): checked, kept only as passing session state (never the document or an
//! undo step), and carried to the others in a live session as a signal.

use std::sync::Arc;

use figcraft_collab::message::{ClientMsg, Hello, ServerMsg, Signal, client_version};
use figcraft_collab::{Client, Outgoing};
use serde_json::json;

use crate::board::Emote;
use crate::live::{Event, Role};
use crate::live_tests::{info, peer, push, serve, session};
use crate::{EngineError, Session};

fn board() -> Session {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s
}

#[test]
fn an_emote_refuses_bad_input_and_never_touches_the_document() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let err = s.execute("board.emote", &json!({"kind": "heart", "x": 0, "y": 0})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)), "design files have no emotes: {err}");
    let mut s = board();
    let doc = s.ds().unwrap().doc.clone();
    let undo = s.ds().unwrap().history.undo.len();
    for bad in [
        json!({"kind": "wave", "x": 0, "y": 0}),
        json!({"x": 0, "y": 0}),
        json!({"kind": "heart", "x": "NaN", "y": 0}),
        json!({"kind": "heart", "x": 0, "y": "inf"}),
        json!({"kind": "heart", "x": 0}),
    ] {
        assert!(matches!(s.execute("board.emote", &bad), Err(EngineError::BadParams { .. })), "{bad}");
    }
    assert!(s.ds().unwrap().emotes.is_empty());
    let r = s.execute("board.emote", &json!({"kind": "fire", "x": 40, "y": -12.5})).unwrap();
    assert_eq!((&r["kind"], &r["shared"]), (&json!("fire"), &json!(false)), "no live session: nobody else sees it");
    let ds = s.ds().unwrap();
    assert!(Arc::ptr_eq(&ds.doc, &doc), "the document is untouched");
    assert_eq!(ds.history.undo.len(), undo, "not an undo step");
    assert!(!ds.is_dirty());
    let b = ds.emotes.last().unwrap();
    assert_eq!((b.emote, b.page, b.x, b.y, b.by.as_deref()), (Emote::Fire, ds.page, 40.0, -12.5, None));
}

#[test]
fn emotes_closer_together_than_the_gap_play_nothing() {
    let mut s = board();
    let at = |x| json!({"kind": "heart", "x": x, "y": 0});
    assert_eq!(s.execute("board.emote", &at(0)).unwrap()["played"], true);
    let r = s.execute("board.emote", &at(10)).unwrap();
    assert_eq!((&r["played"], &r["shared"]), (&json!(false), &json!(false)), "too soon: nothing plays or goes out");
    let wait = r["retryIn"].as_f64().unwrap();
    assert!(wait > 0.0 && wait <= crate::board::EMOTE_GAP, "it says when one would play: {wait}");
    assert_eq!(s.ds().unwrap().emotes.len(), 1);
    // Someone else's burst doesn't hold yours back.
    let page = s.ds().unwrap().page;
    s.ds_mut().unwrap().emotes.push(crate::board::EmoteBurst {
        emote: Emote::Clap,
        page,
        x: 0.0,
        y: 0.0,
        at: web_time::Instant::now(),
        by: Some("Ada".into()),
    });
    std::thread::sleep(std::time::Duration::from_secs_f64(crate::board::EMOTE_GAP));
    assert_eq!(s.execute("board.emote", &at(20)).unwrap()["played"], true, "after the gap it plays again");
    assert_eq!(s.ds().unwrap().emotes.iter().filter(|b| b.by.is_none()).map(|b| b.x).collect::<Vec<_>>(), [0.0, 20.0]);
}

#[test]
fn a_flood_of_others_emotes_does_not_clear_your_gap() {
    let mut s = board();
    let at = json!({"kind": "heart", "x": 0, "y": 0});
    assert_eq!(s.execute("board.emote", &at).unwrap()["played"], true);
    let page = s.ds().unwrap().page;
    for _ in 0..200 {
        let burst = crate::board::EmoteBurst { emote: Emote::Clap, page, x: 0.0, y: 0.0, at: web_time::Instant::now(), by: Some("Ada".into()) };
        crate::board::record_emote(s.ds_mut().unwrap(), burst);
    }
    assert!(s.ds().unwrap().emotes.iter().any(|b| b.by.is_none()), "yours stays among the others");
    assert_eq!(s.execute("board.emote", &at).unwrap()["played"], false, "still too soon");
}

#[test]
fn an_emote_reaches_the_others_in_a_live_session() {
    // The host plays one on its board.
    let (mut a, script) = session();
    a.execute("file.newBoard", &json!({})).unwrap();
    a.execute("collab.host", &json!({})).unwrap();
    let (mut server, me, welcome) = serve(a.doc().unwrap());
    push(&script, vec![welcome, Event::Signal(me, Signal::ready())]);
    a.live_poll();
    let page = a.ds().unwrap().page;
    // Someone who reads signals is in the session.
    let ClientMsg::Hello(h) = Client::hello("f", "", "Ada", "#FF8800") else { panic!("not a hello") };
    let (ada, outs) = server.join(Hello { client_version: client_version(), ..h }).unwrap();
    let ada_welcome = outs.into_iter().find_map(|o| if let Outgoing::To(_, w @ ServerMsg::Welcome { .. }) = o { Some(w) } else { None }).unwrap();
    assert_eq!(a.execute("board.emote", &json!({"kind": "clap", "x": 5, "y": 6})).unwrap()["shared"], true);
    let sent: Vec<ClientMsg> = std::mem::take(&mut script.lock().unwrap().msgs);
    let got: Vec<Signal> = sent
        .into_iter()
        .flat_map(|m| server.receive(me, m))
        .filter_map(|o| match o {
            Outgoing::To(to, ServerMsg::Signal { client_id, signal }) if to == ada && client_id == me => Some(signal),
            _ => None,
        })
        .collect();
    assert_eq!(got, vec![Signal::emote("clap", page, 5.0, 6.0)]);
    // Ada's app shows it on the session's board, with the host's name.
    let (mut b, script_b) = session();
    b.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    push(&script_b, vec![Event::Welcome { info: info(Role::Guest, ada), peers: vec![peer(me, "Hana")] }, Event::Sync(ada_welcome)]);
    b.live_poll();
    assert!(b.live_shared() && crate::board::is_board(b.doc().unwrap()));
    let before = b.ds().unwrap().doc.clone();
    push(&script_b, got.into_iter().map(|sig| Event::Signal(me, sig)).collect());
    b.live_poll();
    let ds = b.ds().unwrap();
    let burst = ds.emotes.last().expect("the emote shows");
    assert_eq!((burst.emote, burst.page, burst.x, burst.y, burst.by.as_deref()), (Emote::Clap, page, 5.0, 6.0, Some("Hana")));
    assert!(Arc::ptr_eq(&ds.doc, &before), "nothing in the document");
}

#[test]
fn a_design_file_emote_goes_round_a_live_session_at_the_pointer() {
    // Outside a session a design file has nobody to react to.
    let (mut a, script) = session();
    a.execute("file.new", &json!({})).unwrap();
    let err = a.execute("collab.emote", &json!({"kind": "heart", "x": 0, "y": 0})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)), "{err}");
    a.execute("collab.host", &json!({})).unwrap();
    let (mut server, me, welcome) = serve(a.doc().unwrap());
    // Live, but the host hasn't said it reads signals yet (as an older one never does).
    push(&script, vec![welcome]);
    a.live_poll();
    let err = a.execute("collab.emote", &json!({"kind": "heart", "x": 0, "y": 0})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)), "{err}");
    push(&script, vec![Event::Signal(me, Signal::ready())]);
    a.live_poll();
    let page = a.ds().unwrap().page;
    let ClientMsg::Hello(h) = Client::hello("f", "", "Ada", "#FF8800") else { panic!("not a hello") };
    let (ada, outs) = server.join(Hello { client_version: client_version(), ..h }).unwrap();
    let ada_welcome = outs.into_iter().find_map(|o| if let Outgoing::To(_, w @ ServerMsg::Welcome { .. }) = o { Some(w) } else { None }).unwrap();
    for bad in [json!({"kind": "wave"}), json!({"kind": "fire", "x": 3}), json!({"kind": "fire", "x": 3, "y": "NaN"})] {
        assert!(matches!(a.execute("collab.emote", &bad), Err(EngineError::BadParams { .. })), "{bad}");
    }
    assert!(matches!(a.execute("collab.emote", &json!({"kind": "fire"})), Err(EngineError::BadParams { .. })), "no pointer yet");
    // At the pointer, by default.
    a.execute("collab.cursor", &json!({"x": 30, "y": 40})).unwrap();
    std::mem::take(&mut script.lock().unwrap().msgs);
    let doc = a.ds().unwrap().doc.clone();
    let undo = a.ds().unwrap().history.undo.len();
    let r = a.execute("collab.emote", &json!({"kind": "laugh"})).unwrap();
    assert_eq!((&r["x"], &r["y"], &r["shared"]), (&json!(30.0), &json!(40.0), &json!(true)));
    let ds = a.ds().unwrap();
    assert!(Arc::ptr_eq(&ds.doc, &doc) && !ds.is_dirty(), "the file is untouched");
    assert_eq!(ds.history.undo.len(), undo, "not an undo step");
    assert_eq!(ds.emotes.last().map(|b| (b.emote, b.by.clone())), Some((Emote::Laugh, None)), "it plays here too");
    let sent: Vec<ClientMsg> = std::mem::take(&mut script.lock().unwrap().msgs);
    let got: Vec<Signal> = sent
        .into_iter()
        .flat_map(|m| server.receive(me, m))
        .filter_map(|o| match o {
            Outgoing::To(to, ServerMsg::Signal { client_id, signal }) if to == ada && client_id == me => Some(signal),
            _ => None,
        })
        .collect();
    assert_eq!(got, vec![Signal::emote("laugh", page, 30.0, 40.0)]);
    // Ada's design file shows it at the host's pointer, with the host's name.
    let (mut b, script_b) = session();
    b.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    push(&script_b, vec![Event::Welcome { info: info(Role::Guest, ada), peers: vec![peer(me, "Hana")] }, Event::Sync(ada_welcome)]);
    b.live_poll();
    assert!(b.live_shared() && !crate::board::is_board(b.doc().unwrap()));
    let before = b.ds().unwrap().doc.clone();
    let undo_b = b.ds().unwrap().history.undo.len();
    push(&script_b, got.into_iter().map(|sig| Event::Signal(me, sig)).collect());
    b.live_poll();
    let ds = b.ds().unwrap();
    let burst = ds.emotes.last().expect("the emote shows");
    assert_eq!((burst.emote, burst.page, burst.x, burst.y, burst.by.as_deref()), (Emote::Laugh, page, 30.0, 40.0, Some("Hana")));
    assert!(Arc::ptr_eq(&ds.doc, &before), "nothing in the document");
    assert_eq!(ds.history.undo.len(), undo_b, "nor in the undo history");
}
