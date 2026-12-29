//! Letting other networks into private sessions, where more than one session or more than one try
//! is involved: whose the port on the router is, and what a try that failed at once leaves.

use super::private::{kept, opened};
use super::*;
use crate::live::Outside;

const PORT: u16 = 47_901;
const AT: &str = "81.2.69.160:47901";

/// Two files, each in a private session of its own: the first and the second session's id.
fn two_sessions() -> (Session, Arc<Mutex<Script>>, [u64; 2]) {
    let (mut s, script) = session();
    let first = ex(&mut s, "collab.share", json!({"via": "private"}))["session"].as_u64().unwrap();
    ex(&mut s, "file.new", json!({}));
    let second = ex(&mut s, "collab.share", json!({"via": "private"}))["session"].as_u64().unwrap();
    assert_ne!(first, second);
    (s, script, [first, second])
}

fn outside(s: &Session, id: u64) -> &Outside {
    &s.live.get(id).unwrap().private.as_ref().unwrap().outside
}

/// The router's news for session `id`, in a pass of its own; what the host is told in it.
fn news(s: &mut Session, script: &Arc<Mutex<Script>>, id: u64, e: Event) -> String {
    script.lock().unwrap().events_of.push((id, e));
    s.message = None;
    s.live_poll();
    s.message.clone().unwrap_or_default()
}

fn is_open(attempt: u32) -> Event {
    Event::Outside { attempt, result: Ok(opened(AT)) }
}

fn is_kept(attempt: u32) -> Event {
    Event::OutsideKept { attempt, kept: kept(PORT) }
}

/// Open the first session, turn it off, and the router keeps its port.
fn the_first_left_its_port(s: &mut Session, script: &Arc<Mutex<Script>>, first: u64) {
    ex(s, "doc.switch", json!({"index": 0}));
    ex(s, "collab.outside", json!({}));
    news(s, script, first, is_open(1));
    ex(s, "collab.outside", json!({"on": false}));
    assert!(news(s, script, first, is_kept(1)).contains("Remove the FigCraft entry"));
    assert_eq!(outside(s, first), &Outside::Kept(kept(PORT)));
    ex(s, "doc.switch", json!({"index": 1}));
}

/// A port one session left on the router, and another session opens it: people come in to that one
/// through it, so the first no longer tells the host to remove it. Nor does it once the second has
/// closed it properly: the router has nothing left then.
#[test]
fn a_port_another_session_took_over_isnt_to_be_removed() {
    let (mut s, script, [first, second]) = two_sessions();
    the_first_left_its_port(&mut s, &script, first);
    ex(&mut s, "collab.outside", json!({}));
    assert_eq!(outside(&s, first), &Outside::Kept(kept(PORT)), "nothing took it over yet");
    news(&mut s, &script, second, is_open(2));
    assert_eq!((outside(&s, first), outside(&s, second)), (&Outside::Off, &Outside::Open(AT.into())));
    ex(&mut s, "collab.outside", json!({"on": false}));
    assert_eq!((outside(&s, first), outside(&s, second)), (&Outside::Off, &Outside::Off));
}

/// The other session opens another port: the one left behind is still there.
#[test]
fn a_port_no_session_took_over_is_still_to_be_removed() {
    let (mut s, script, [first, second]) = two_sessions();
    the_first_left_its_port(&mut s, &script, first);
    ex(&mut s, "collab.outside", json!({}));
    news(&mut s, &script, second, Event::Outside { attempt: 2, result: Ok(opened("81.2.69.160:51234")) });
    assert_eq!(outside(&s, first), &Outside::Kept(kept(PORT)));
}

/// The word that the router kept a port comes late, for a session that goes on or one that is over
/// (its news comes with no session). While another session waits for its router it isn't said; once
/// that one has the port it is dropped, and once that one failed it is said.
#[test]
fn late_word_of_a_port_waits_for_the_session_that_may_take_it_over() {
    for over in [false, true] {
        for takes in [true, false] {
            let (mut s, script, [first, second]) = two_sessions();
            let from = if over { crate::live::NO_SESSION } else { first };
            ex(&mut s, "collab.outside", json!({}));
            assert_eq!(news(&mut s, &script, from, is_kept(1)), "", "the second may take it over");
            let answer = if takes { is_open(1) } else { Event::Outside { attempt: 1, result: Err("no router".into()) } };
            let said = news(&mut s, &script, second, answer);
            assert_eq!(said.contains("kept port 47901 open"), !takes, "over: {over}: {said}");
            // And word that comes when the port is open already.
            if takes {
                assert_eq!(news(&mut s, &script, from, is_kept(1)), "", "over: {over}");
                assert_eq!(outside(&s, first), &Outside::Off);
            }
        }
    }
}

/// Asked to open again while open, and it can't be: what was open was closed first, so neither the
/// status nor the invites go on naming an address that leads nowhere.
#[test]
fn a_repeat_that_fails_at_once_doesnt_stay_open() {
    let (mut s, script) = session();
    let own = ex(&mut s, "collab.share", json!({"via": "private"}))["link"].clone();
    ex(&mut s, "collab.outside", json!({}));
    script.lock().unwrap().events.push(is_open(1));
    s.live_poll();
    assert_ne!(ex(&mut s, "collab.peers", json!({}))["link"], own);
    script.lock().unwrap().cant_open = Some("the ports are all taken".into());
    assert!(err(&mut s, "collab.outside", json!({"on": true})).contains("all taken"));
    let now = ex(&mut s, "collab.peers", json!({}));
    assert_eq!(now["private"]["outside"], json!({"status": "failed", "reason": "the ports are all taken"}));
    assert_eq!((&now["link"], &now["private"]["invites"][0]["near"]), (&own, &Value::Null));
}

/// A request that can't be read, while other networks are let in: it is refused before the router is
/// asked for anything, so they still are, and `collab.peers` says so. Only a request to stop closes
/// it, and the router's word that it kept the port may follow.
#[test]
fn a_refused_request_leaves_what_is_open_open() {
    let (mut s, script) = session();
    let own = ex(&mut s, "collab.share", json!({"via": "private"}))["link"].clone();
    ex(&mut s, "collab.outside", json!({}));
    script.lock().unwrap().events.push(is_open(1));
    s.live_poll();
    let open = ex(&mut s, "collab.peers", json!({}));
    assert_eq!(open["private"]["outside"], json!({"status": "open", "address": AT}));
    for p in [json!({"on": "false"}), json!({"on": 0}), json!({"on": null}), json!({"on": [false]}), json!("off")] {
        err(&mut s, "collab.outside", p.clone());
        let now = ex(&mut s, "collab.peers", json!({}));
        assert_eq!((&now["private"], &now["link"]), (&open["private"], &open["link"]), "{p}");
        assert_eq!(script.lock().unwrap().outside, [true], "{p}: the transport isn't asked");
    }
    ex(&mut s, "collab.outside", json!({"on": false}));
    let now = ex(&mut s, "collab.peers", json!({}));
    assert_eq!((&now["private"]["outside"], &now["link"]), (&json!({"status": "off"}), &own));
    assert_eq!(script.lock().unwrap().outside, [true, false]);
    script.lock().unwrap().events.push(is_kept(1));
    s.live_poll();
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"]["status"], "kept");
}

/// Where to listen, given without saying that this app hosts: the file isn't put on a server, and
/// the error names what to add. A share from here takes both, and goes on when asked again.
#[test]
fn where_to_listen_never_shares_online() {
    let (mut s, script) = session();
    assert!(!s.prefs.publish_server.is_empty(), "there is a server it would go to");
    for p in [json!({"bind": "local"}), json!({"port": 5000}), json!({"via": "online", "bind": "lan"}), json!({"via": "online", "port": 0})] {
        let e = err(&mut s, "collab.share", p.clone());
        assert!(e.contains("via: \"local\"") && e.contains("via: \"private\""), "{p}: {e}");
    }
    {
        let asked = script.lock().unwrap();
        assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
    }
    ex(&mut s, "collab.share", json!({"via": "local", "bind": "local", "port": 5000}));
    ex(&mut s, "collab.share", json!({"bind": "local", "access": "view"}));
    let asked = script.lock().unwrap();
    assert_eq!((asked.hosted.len(), asked.published.len()), (1, 0));
}
