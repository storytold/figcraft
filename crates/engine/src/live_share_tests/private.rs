//! Private sessions against the scripted link, where the engine decides: what a kept port shows,
//! what `collab.admit` says when the session didn't let someone in, and what is refused before
//! anything is shared.

use super::*;
use crate::live::{Kept, Opened};

/// The router the scripted transport's news comes from.
pub(super) const ROUTER: &str = "192.168.1.1";

/// `port` kept by [`ROUTER`].
pub(super) fn kept(port: u16) -> Kept {
    Kept { router: ROUTER.into(), port, why: "refused".into() }
}

/// Open at `address`, on [`ROUTER`].
pub(super) fn opened(address: &str) -> Opened {
    Opened { address: address.into(), router: ROUTER.into() }
}

/// Ada waits, as request 1.
fn ada_waits(s: &mut Session, script: &Arc<Mutex<Script>>) {
    let knock = Knock { id: 1, name: "Ada".into(), address: "10.0.0.7".into(), access: Access::Edit, code: None, shows_code: false };
    script.lock().unwrap().events.push(Event::Lobby { waiting: vec![knock], closed: vec![] });
    s.live_poll();
}

/// The host was told a router kept `port`.
fn kept_said(s: &Session, port: u16) -> bool {
    s.message.as_deref().is_some_and(|m| m.contains(&format!("kept port {port} open")))
}

/// A private session has invites, never a join code or a link of its own, and the host answers
/// each person waiting once.
#[test]
fn a_private_session_lets_in_the_people_its_host_answers() {
    let (mut s, script) = session();
    let r = ex(&mut s, "collab.share", json!({"via": "private"}));
    assert!(script.lock().unwrap().hosted.iter().all(|h| h.private && !h.short && !h.view && !h.comment));
    assert_eq!((&r["code"], &r["share"]["editCode"], &r["share"]["editLink"]), (&Value::Null, &Value::Null, &Value::Null));
    assert_eq!(r["private"]["invites"][0]["link"], r["link"]);
    assert!(err(&mut s, "collab.share", json!({"access": "view"})).contains("collab.invite"));
    assert_eq!(ex(&mut s, "collab.invite", json!({"access": "comment"}))["access"], "comment");
    let second = ex(&mut s, "collab.invite", json!({"access": "view"}));
    assert_ne!(second["link"], r["link"]);

    let knock =
        |id| Knock { id, name: "Ada".into(), address: "10.0.0.7".into(), access: Access::Edit, code: Some("1234 5678".into()), shows_code: true };
    script.lock().unwrap().events.push(Event::Lobby { waiting: vec![knock(1), knock(2)], closed: vec![] });
    s.live_poll();
    assert!(s.message.as_deref().is_some_and(|m| m.contains("Ada asks to join")));
    ex(&mut s, "collab.admit", json!({"request": 1}));
    ex(&mut s, "collab.decline", json!({"request": 2}));
    let answered: Vec<(u32, bool)> = script.lock().unwrap().answered.iter().map(|a| (a.1, a.2)).collect();
    assert_eq!(answered, [(1, true), (2, false)]);
    err(&mut s, "collab.admit", json!({"request": 1}));
    // A used invite isn't handed out again.
    script.lock().unwrap().events.push(Event::Lobby { waiting: vec![], closed: vec![1] });
    s.live_poll();
    let r = ex(&mut s, "collab.peers", json!({}));
    assert_eq!((r["private"]["invites"].as_array().map(Vec::len), &r["link"]), (Some(2), &second["link"]));
}

/// Opening to other networks: invites name the outside address only while it is open, late news
/// after turning it off is dropped, and a failure says why.
#[test]
fn a_private_session_opens_to_other_networks_when_asked() {
    let (mut s, script) = session();
    let start = ex(&mut s, "collab.share", json!({"via": "private"}));
    assert!(script.lock().unwrap().outside.is_empty() && start["private"]["outside"]["status"] == "off");
    let r = ex(&mut s, "collab.outside", json!({}));
    assert_eq!(r["private"]["outside"]["status"], "asking");
    let opened = |attempt| Event::Outside { attempt, result: Ok(opened("81.2.69.160:47900")) };
    script.lock().unwrap().events.push(opened(1));
    s.live_poll();
    let r = ex(&mut s, "collab.peers", json!({}));
    assert_eq!(r["private"]["outside"], json!({"status": "open", "address": "81.2.69.160:47900"}));
    assert!(r["link"].as_str().is_some_and(|l| l.contains("81.2.69.160")) && r["link"] != start["link"]);

    // The same invite for someone on the host's own network: their address there.
    let invites = &r["private"]["invites"];
    assert_eq!((&invites[0]["link"], &invites[0]["near"]["link"]), (&r["link"], &start["link"]));

    let r = ex(&mut s, "collab.outside", json!({"on": false}));
    assert_eq!((&r["private"]["outside"]["status"], &r["link"]), (&json!("off"), &start["link"]));
    assert_eq!(r["private"]["invites"][0]["near"], Value::Null);
    script.lock().unwrap().events.push(opened(1));
    s.live_poll();
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"]["status"], "off");

    // Asked again: what the first attempt still had to say is not about this one.
    ex(&mut s, "collab.outside", json!({}));
    script.lock().unwrap().events.push(Event::Outside { attempt: 1, result: Err("the first attempt's router".into()) });
    s.live_poll();
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"]["status"], "asking");
    script.lock().unwrap().events.push(opened(2));
    script.lock().unwrap().events.push(Event::Outside { attempt: 1, result: Err("the first attempt's router".into()) });
    script.lock().unwrap().events.push(Event::OutsideKept { attempt: 1, kept: kept(47900) });
    s.live_poll();
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"]["status"], "open");
    // The address is dead: no invite names it, while the router is still asked to close the port.
    script.lock().unwrap().lost = true;
    script.lock().unwrap().events.extend([1, 2].map(|attempt| Event::OutsideLost { attempt }));
    s.live_poll();
    let r = ex(&mut s, "collab.peers", json!({}));
    assert_eq!((&r["private"]["outside"]["status"], &r["link"]), (&json!("asking"), &start["link"]));
    script.lock().unwrap().events.push(Event::Outside { attempt: 2, result: Err("no router".into()) });
    s.live_poll();
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"], json!({"status": "failed", "reason": "no router"}));

    // Turned off, and the router didn't remove the port: the host is told it may still be open.
    ex(&mut s, "collab.outside", json!({}));
    script.lock().unwrap().events.push(opened(3));
    s.live_poll();
    ex(&mut s, "collab.outside", json!({"on": false}));
    script.lock().unwrap().events.push(Event::OutsideKept { attempt: 3, kept: kept(47900) });
    s.live_poll();
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"]["status"], "kept");
    assert!(s.message.as_deref().is_some_and(|m| m.contains("kept port 47900 open")));
}

/// An `access` that isn't one of the three is refused, never read as the default (edit).
#[test]
fn an_invite_with_an_access_that_cant_be_read_is_refused() {
    let (mut s, script) = session();
    for bad in [json!(["view"]), json!({"level": "view"}), json!(1), json!("look")] {
        assert!(err(&mut s, "collab.share", json!({"via": "private", "access": bad})).contains("`access`"), "{bad}");
    }
    assert!(script.lock().unwrap().hosted.is_empty());
    ex(&mut s, "collab.share", json!({"via": "private"}));
    assert!(err(&mut s, "collab.invite", json!({"access": ["view"]})).contains("`access`"));
    assert_eq!(script.lock().unwrap().invited, 1);
}

/// The lobby's commands need a private session: an ordinary hosted one has no lobby.
#[test]
fn a_session_that_isnt_private_has_no_lobby() {
    let (mut s, _) = session();
    ex(&mut s, "collab.host", json!({}));
    for (cmd, p) in [
        ("collab.invite", json!({})),
        ("collab.outside", json!({})),
        ("collab.admit", json!({"request": 1})),
        ("collab.decline", json!({"request": 1})),
    ] {
        assert!(err(&mut s, cmd, p).contains("private session"), "{cmd}");
    }
}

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
    ada_waits(&mut s, &script);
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
    let kept = |attempt| Event::OutsideKept { attempt, kept: kept(47900) };

    ex(&mut s, "collab.outside", json!({}));
    tell(&mut s, Event::Outside { attempt: 1, result: Err("the router stopped".into()) });
    assert_eq!(status(&mut s), "failed");
    tell(&mut s, kept(1));
    assert_eq!(status(&mut s), "kept");
    ex(&mut s, "collab.outside", json!({"on": false}));
    assert_eq!(status(&mut s), "kept", "nothing new was asked of the router");

    ex(&mut s, "collab.outside", json!({}));
    tell(&mut s, Event::Outside { attempt: 2, result: Ok(opened("81.2.69.160:47900")) });
    tell(&mut s, kept(1));
    assert_eq!((status(&mut s), &s.message), (json!("open"), &None), "the port people come in through isn't to be removed");

    ex(&mut s, "collab.stop", json!({}));
    tell(&mut s, kept(2));
    assert!(kept_said(&s, 47900));
}

/// A port the router kept, and the host asks again: the kept port isn't forgotten. An attempt that
/// fails leaves it there, so it shows again, and the host is told again which port it is.
#[test]
fn a_kept_port_is_still_told_when_the_next_attempt_fails() {
    let (mut s, script) = session();
    ex(&mut s, "collab.share", json!({"via": "private"}));
    let tell = |s: &mut Session, e: Event| {
        script.lock().unwrap().events.push(e);
        s.message = None;
        s.live_poll();
    };
    ex(&mut s, "collab.outside", json!({}));
    tell(&mut s, Event::Outside { attempt: 1, result: Ok(opened("81.2.69.160:47900")) });
    ex(&mut s, "collab.outside", json!({"on": false}));
    tell(&mut s, Event::OutsideKept { attempt: 1, kept: kept(47900) });
    ex(&mut s, "collab.outside", json!({}));
    tell(&mut s, Event::Outside { attempt: 2, result: Err("no router".into()) });
    assert!(kept_said(&s, 47900) && s.message.as_deref().is_some_and(|m| m.contains("no router")), "{:?}", s.message);
    assert_eq!(ex(&mut s, "collab.peers", json!({}))["private"]["outside"]["status"], "kept");
}

/// What a pass says about a kept port outlasts the pass: someone joining another session in the
/// same pass, or a second kept port, doesn't replace it. Each port is named, with its router.
#[test]
fn a_kept_port_is_said_whatever_else_the_pass_brings() {
    let (mut s, script) = session();
    ex(&mut s, "collab.share", json!({"via": "private"}));
    ex(&mut s, "collab.outside", json!({}));
    ex(&mut s, "collab.outside", json!({}));
    ex(&mut s, "collab.outside", json!({}));
    // Two earlier attempts each left a port, and the session ends before the third answers.
    script.lock().unwrap().events.extend([1, 2].map(|n| Event::OutsideKept { attempt: n, kept: kept(47899 + n as u16) }));
    s.live_poll();
    ex(&mut s, "collab.stop", json!({}));
    // The next pass tells them, and brings a newcomer to a session that goes on.
    ex(&mut s, "collab.host", json!({}));
    let peer = figcraft_collab::message::Peer { client_id: 9, name: "Ada".into(), color: "#FF0000".into() };
    script.lock().unwrap().events.push(Event::PeerJoined(peer));
    s.message = None;
    s.live_poll();
    let said = s.message.clone().unwrap_or_default();
    assert!(kept_said(&s, 47900) && kept_said(&s, 47901) && said.contains(ROUTER) && said.contains("Ada joined"), "{said}");
}

/// A port an earlier attempt left on the router, told while the attempt that replaced it has no
/// answer yet. The replacement doesn't prove the port is gone: the host is told unless it opened
/// that very port.
#[test]
fn a_port_an_earlier_attempt_left_is_told_unless_the_next_one_took_it_over() {
    let outside = |s: &mut Session| ex(s, "collab.peers", json!({}))["private"]["outside"].clone();
    let kept_said = |s: &Session| kept_said(s, 47900);
    let old = Event::OutsideKept { attempt: 1, kept: kept(47900) };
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
    let opened = |at: &str| Some(Event::Outside { attempt: 2, result: Ok(opened(at)) });

    let mut s = replaced(Some(Event::Outside { attempt: 2, result: Err("no router".into()) }));
    assert!(kept_said(&s), "the replacement failed: the old port may still be open");
    assert_eq!(outside(&mut s), json!({"status": "kept", "reason": "refused", "port": 47900, "router": ROUTER}));

    let mut s = replaced(opened("81.2.69.160:51234"));
    assert!(kept_said(&s), "the replacement took another port: the old one is left behind");
    assert_eq!(outside(&mut s)["status"], "open");
    // The replacement is turned off, and the router removes it: the old port is still there.
    ex(&mut s, "collab.outside", json!({"on": false}));
    assert_eq!((&outside(&mut s)["status"], &outside(&mut s)["port"]), (&json!("kept"), &json!(47900)));

    let mut s = replaced(opened("81.2.69.160:47900"));
    assert!(!kept_said(&s), "the port people come in through isn't to be removed");
    assert_eq!(outside(&mut s)["status"], "open");

    // The same port on another router (two on one network): the first router still has its own.
    let elsewhere = Opened { address: "81.2.69.161:47900".into(), router: "192.168.1.2".into() };
    let mut s = replaced(Some(Event::Outside { attempt: 2, result: Ok(elsewhere) }));
    assert!(kept_said(&s), "another router's port takes nothing over");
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

/// The app quits while the router won't close a port, with nobody left to tell: the preferences
/// keep it, and the next start says so, once.
#[test]
fn a_port_the_router_kept_as_the_app_quit_is_told_at_the_next_start() {
    let (mut s, script) = session();
    ex(&mut s, "collab.share", json!({"via": "private"}));
    ex(&mut s, "collab.outside", json!({}));
    // Told twice: by the forward, and as one that hadn't finished when the wait ended.
    let twice = [1, 0].map(|attempt| Event::OutsideKept { attempt, kept: kept(47900) });
    script.lock().unwrap().at_the_end.extend(twice);
    let left = s.live.finish();
    assert_eq!(left, [kept(47900)]);
    assert_eq!(script.lock().unwrap().left.len(), 1, "the session was ended first");

    let (mut next, _) = session();
    let prefs = crate::Prefs { kept_ports: left, ..crate::Prefs::default() };
    next.prefs = serde_json::from_value(json!(prefs)).unwrap();
    next.live_kept_ports();
    next.live_poll();
    assert!(kept_said(&next, 47900) && next.prefs.kept_ports.is_empty(), "{:?}", next.message);
    next.message = None;
    next.live_poll();
    assert_eq!(next.message, None);
}

/// Confined to automation roots, nothing that lets people into a private session that is already
/// hosted works: no invite, no yes or no to whoever waits, and the home router isn't asked for
/// anything, on or off. Servers the roots allow change nothing: they are leave to reach those
/// servers. Nor does `collab.peers` give it an invite or who waits. The person at the window goes on
/// using all of it.
#[test]
fn a_confined_command_lets_nobody_in() {
    let ways = [
        ("collab.invite", json!({})),
        ("collab.invite", json!({"access": "view"})),
        ("collab.admit", json!({"request": 1})),
        ("collab.decline", json!({"request": 1})),
        ("collab.outside", json!({"on": true})),
        ("collab.outside", json!({"on": false})),
        // Nobody waits as this one: the refusal doesn't say so.
        ("collab.admit", json!({"request": 9})),
    ];
    for allowed in [vec![], vec!["wss://figcraft.example.com/".to_string()]] {
        let (mut s, script) = session();
        ex(&mut s, "collab.share", json!({"via": "private"}));
        ada_waits(&mut s, &script);
        let dir = std::env::temp_dir().join(format!("figcraft-roots-private-{}-{}", std::process::id(), allowed.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let roots = crate::file_access::Roots::new(&[], &[dir.to_string_lossy().into_owned()]).unwrap().with_allowed_servers(allowed.clone());
        let roots = Arc::new(roots);
        for (cmd, p) in &ways {
            let e = crate::file_access::confined(Some(&roots), || err(&mut s, cmd, p.clone()));
            assert!(e.contains(crate::file_access::NETWORK_REFUSED), "{allowed:?} {cmd} {p}: {e}");
        }
        let told = crate::file_access::confined(Some(&roots), || ex(&mut s, "collab.peers", json!({})));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let asked = script.lock().unwrap();
            assert_eq!((asked.invited, asked.answered.len(), asked.outside.len()), (1, 0, 0), "{allowed:?}");
        }
        let now = ex(&mut s, "collab.peers", json!({}));
        assert_eq!((&now["private"]["outside"]["status"], &now["private"]["waiting"][0]["id"]), (&json!("off"), &json!(1)), "{allowed:?}");
        // It sees that there is a session, but not the invite or who waits.
        let said = told.to_string();
        let secrets = [now["link"].as_str().unwrap(), now["url"].as_str().unwrap(), "Ada"];
        assert!(told["status"] == "live" && secrets.iter().all(|x| !said.contains(x)), "{said}");
        assert_eq!(told["private"], json!({"waiting": null, "invites": null, "outside": {"status": "off"}}));

        ex(&mut s, "collab.invite", json!({}));
        ex(&mut s, "collab.admit", json!({"request": 1}));
        ex(&mut s, "collab.outside", json!({}));
        let asked = script.lock().unwrap();
        assert_eq!((asked.invited, asked.answered.len(), asked.outside.len()), (2, 1, 1), "{allowed:?}");
    }
}

/// Parameters that aren't an object read as one with everything left out: online, may edit, open to
/// the internet. The control channel passes them on as they came, so the commands refuse them.
#[test]
fn parameters_that_arent_an_object_share_nothing() {
    let (mut s, script) = session();
    let shapes = || [json!([{"via": "private"}]), json!(false), json!("private"), json!(1), Value::Null];
    let refused = |s: &mut Session, cmd: &str| {
        for p in shapes() {
            let e = err(s, cmd, p.clone());
            assert!(e.contains("must be an object"), "{cmd} {p}: {e}");
        }
    };
    for cmd in ["collab.share", "collab.host", "collab.publish"] {
        refused(&mut s, cmd);
    }
    {
        let asked = script.lock().unwrap();
        assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
    }
    ex(&mut s, "collab.share", json!({"via": "private"}));
    for cmd in ["collab.share", "collab.invite", "collab.outside"] {
        refused(&mut s, cmd);
    }
    let asked = script.lock().unwrap();
    assert_eq!((asked.invited, asked.outside.len()), (1, 0));
}

/// The access beside the link is that link's own: the latest unused invite's, whatever the session
/// started with, and none once every invite is used.
#[test]
fn the_access_given_is_the_shown_invites() {
    let (mut s, script) = session();
    let share = |s: &mut Session| {
        let r = ex(s, "collab.peers", json!({}));
        (r["share"]["access"].clone(), r["share"]["shared"].clone(), r["link"].is_null())
    };
    ex(&mut s, "collab.share", json!({"via": "private", "access": "view"}));
    assert_eq!(share(&mut s), (json!("view"), json!(true), false));
    ex(&mut s, "collab.invite", json!({"access": "edit"}));
    assert_eq!(share(&mut s), (json!("edit"), json!(true), false));
    let used = |s: &mut Session, id: u32| {
        script.lock().unwrap().events.push(Event::Lobby { waiting: vec![], closed: vec![id] });
        s.live_poll();
    };
    used(&mut s, 2);
    assert_eq!(share(&mut s), (json!("view"), json!(true), false));
    used(&mut s, 1);
    assert_eq!(share(&mut s), (Value::Null, json!(true), true));
}

/// An option given as null isn't one left out: the defaults share more than whoever wrote null may
/// have meant (online, may edit, open to the internet, for ever). Nothing is shared, invited or
/// asked of the router.
#[test]
fn an_option_given_as_null_shares_nothing() {
    let (mut s, script) = session();
    let refused = |s: &mut Session, cmd: &str, p: Value| {
        let e = err(s, cmd, p.clone());
        assert!(e.contains("can't be null"), "{cmd} {p}: {e}");
    };
    for option in ["via", "access", "server", "key", "name", "expires", "port", "bind"] {
        refused(&mut s, "collab.share", json!({option: null}));
        if option != "via" {
            refused(&mut s, "collab.share", json!({"via": "private", option: null}));
        }
    }
    for option in ["port", "bind"] {
        refused(&mut s, "collab.host", json!({option: null}));
    }
    for option in ["key", "name"] {
        refused(&mut s, "collab.publish", json!({"server": "wss://share.example/", option: null}));
    }
    {
        let asked = script.lock().unwrap();
        assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
    }
    ex(&mut s, "collab.share", json!({"via": "private"}));
    refused(&mut s, "collab.share", json!({"access": null}));
    refused(&mut s, "collab.invite", json!({"access": null}));
    refused(&mut s, "collab.outside", json!({"on": null}));
    let asked = script.lock().unwrap();
    assert_eq!((asked.invited, asked.outside.len()), (1, 0));
}

/// An option given as a list or an object isn't one left out either: a mistyped `bind` would open
/// the file to the local network, and a mistyped `server` would send the file, and the key meant
/// for that server, to the one in Preferences.
#[test]
fn an_option_given_as_a_list_or_an_object_shares_nothing() {
    let (mut s, script) = session();
    assert!(!s.prefs.publish_server.is_empty(), "there is a server to fall back to");
    for (cmd, p) in [
        ("collab.share", json!({"via": "private", "bind": ["local"]})),
        ("collab.share", json!({"via": "local", "bind": {"ip": "127.0.0.1"}})),
        ("collab.share", json!({"via": "online", "server": ["wss://team.example/"], "key": "secret"})),
        ("collab.share", json!({"via": "online", "server": {"url": "wss://team.example/"}, "key": "secret"})),
        ("collab.share", json!({"server": "wss://team.example/", "key": ["secret"]})),
        ("collab.host", json!({"bind": ["127.0.0.1"]})),
        ("collab.publish", json!({"server": "wss://team.example/", "key": ["secret"]})),
    ] {
        let e = err(&mut s, cmd, p.clone());
        assert!(e.contains("can't be a list") || e.contains("can't be an object"), "{cmd} {p}: {e}");
        assert!(!e.contains("secret"), "the key isn't repeated: {e}");
    }
    let asked = script.lock().unwrap();
    assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
}
