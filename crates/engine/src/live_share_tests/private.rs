//! Private sessions against the scripted link, where the engine decides: what a kept port shows,
//! what `collab.admit` says when the session didn't let someone in, and what is refused before
//! anything is shared.

use super::*;

/// A `via` that isn't one of the three is refused, never read as the default (online): a mistyped
/// "private" must not send the file to a server.
#[test]
fn a_way_of_sharing_that_cant_be_read_shares_nothing() {
    let (mut s, script) = session();
    for bad in [json!(["private"]), json!({"via": "private"}), json!(1), json!("privately")] {
        assert!(err(&mut s, "collab.share", json!({"via": bad})).contains("`via`"), "{bad}");
    }
    let asked = script.lock().unwrap();
    assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
}

/// Let in, and the session didn't seat them: the command fails with the session's reason.
#[test]
fn letting_in_someone_the_session_refuses_fails() {
    let (mut s, script) = session();
    ex(&mut s, "collab.share", json!({"via": "private"}));
    let knock = Knock { id: 1, name: "Ada".into(), address: "10.0.0.7".into(), access: Access::Edit, code: None, shows_code: false };
    script.lock().unwrap().events.push(Event::Lobby { waiting: vec![knock], closed: vec![] });
    s.live_poll();
    script.lock().unwrap().not_let_in = Some("their address was removed".into());
    assert!(err(&mut s, "collab.admit", json!({"request": 1})).contains("their address was removed"));
}

/// A port the router kept: it shows after a failure as it does after turning it off, it stays
/// through turning it off again, news of an earlier attempt says nothing, and it is said also
/// when the session is over.
#[test]
fn a_port_the_router_kept_stays_shown() {
    let (mut s, script) = session();
    ex(&mut s, "collab.share", json!({"via": "private"}));
    let status = |s: &mut Session| ex(s, "collab.peers", json!({}))["private"]["outside"]["status"].clone();
    let tell = |s: &mut Session, e: Event| {
        script.lock().unwrap().events.push(e);
        s.message = None;
        s.live_poll();
    };
    let kept = |attempt| Event::OutsideKept { attempt, port: 47900, why: "refused".into() };

    ex(&mut s, "collab.outside", json!({}));
    tell(&mut s, Event::Outside { attempt: 1, result: Err("the router stopped".into()) });
    assert_eq!(status(&mut s), "failed");
    tell(&mut s, kept(1));
    assert_eq!(status(&mut s), "kept");
    ex(&mut s, "collab.outside", json!({"on": false}));
    assert_eq!(status(&mut s), "kept", "nothing new was asked of the router");

    ex(&mut s, "collab.outside", json!({}));
    tell(&mut s, Event::Outside { attempt: 2, result: Ok("81.2.69.160:47900".into()) });
    tell(&mut s, kept(1));
    assert_eq!((status(&mut s), &s.message), (json!("open"), &None), "the port people come in through isn't to be removed");

    ex(&mut s, "collab.stop", json!({}));
    tell(&mut s, kept(2));
    assert!(s.message.as_deref().is_some_and(|m| m.contains("kept the port open")));
}

/// A port an earlier attempt left on the router, told while the attempt that replaced it has no
/// answer yet. The replacement doesn't prove the port is gone: the host is told unless it opened
/// that very port.
#[test]
fn a_port_an_earlier_attempt_left_is_told_unless_the_next_one_took_it_over() {
    let outside = |s: &mut Session| ex(s, "collab.peers", json!({}))["private"]["outside"].clone();
    let kept_said = |s: &Session| s.message.as_deref().is_some_and(|m| m.contains("kept the port open"));
    let old = Event::OutsideKept { attempt: 1, port: 47900, why: "refused".into() };
    // Two attempts, the first one's port kept, and what the second one says.
    let replaced = |second: Option<Event>| {
        let (mut s, script) = session();
        ex(&mut s, "collab.share", json!({"via": "private"}));
        ex(&mut s, "collab.outside", json!({}));
        ex(&mut s, "collab.outside", json!({}));
        script.lock().unwrap().events.push(old.clone());
        s.live_poll();
        assert!(!kept_said(&s) && outside(&mut s)["status"] == "asking", "the second attempt may take the port over");
        script.lock().unwrap().events.extend(second);
        s.live_poll();
        s
    };
    let opened = |at: &str| Some(Event::Outside { attempt: 2, result: Ok(at.into()) });

    let mut s = replaced(Some(Event::Outside { attempt: 2, result: Err("no router".into()) }));
    assert!(kept_said(&s), "the replacement failed: the old port may still be open");
    assert_eq!(outside(&mut s), json!({"status": "kept", "reason": "refused"}));

    let mut s = replaced(opened("81.2.69.160:51234"));
    assert!(kept_said(&s), "the replacement took another port: the old one is left behind");
    assert_eq!(outside(&mut s)["status"], "open");

    let mut s = replaced(opened("81.2.69.160:47900"));
    assert!(!kept_said(&s), "the port people come in through isn't to be removed");
    assert_eq!(outside(&mut s)["status"], "open");

    // Turned off before the replacement answered: nothing will take the old port over.
    let mut s = replaced(None);
    ex(&mut s, "collab.outside", json!({"on": false}));
    assert!(kept_said(&s));
    assert_eq!(outside(&mut s)["status"], "kept");

    // Stop sharing before it answered: the session is gone, and the port is still told.
    let mut s = replaced(None);
    ex(&mut s, "collab.stop", json!({}));
    s.message = None;
    s.live_poll();
    assert!(kept_said(&s));
}

/// Confined to automation roots, the home router isn't asked for anything.
#[test]
fn a_confined_command_doesnt_ask_the_router() {
    let (mut s, script) = session();
    ex(&mut s, "collab.share", json!({"via": "private"}));
    let dir = std::env::temp_dir().join(format!("figcraft-roots-outside-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let roots = Arc::new(crate::file_access::Roots::new(&[], &[dir.to_string_lossy().into_owned()]).unwrap());
    let e = crate::file_access::confined(Some(&roots), || err(&mut s, "collab.outside", json!({})));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(e.contains(crate::file_access::NETWORK_REFUSED), "{e}");
    assert!(script.lock().unwrap().outside.is_empty());
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"]["status"], "off");
}
