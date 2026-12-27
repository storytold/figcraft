//! Private sessions against the scripted link, where the engine decides: what `collab.admit` says
//! when the session didn't let someone in, and what is refused before anything is shared.

use super::*;

/// Ada waits, as request 1.
fn ada_waits(s: &mut Session, script: &Arc<Mutex<Script>>) {
    let knock = Knock { id: 1, name: "Ada".into(), address: "10.0.0.7".into(), access: Access::Edit, code: None, shows_code: false };
    script.lock().unwrap().events.push(Event::Lobby { waiting: vec![knock], closed: vec![] });
    s.live_poll();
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
    for (cmd, p) in [("collab.invite", json!({})), ("collab.admit", json!({"request": 1})), ("collab.decline", json!({"request": 1}))] {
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

/// Confined to automation roots, nothing that lets people into a private session that is already
/// hosted works: no invite, no yes or no to whoever waits. Servers the roots allow change nothing:
/// they are leave to reach those servers. Nor does `collab.peers` give it an invite or who waits.
/// The person at the window goes on using all of it.
#[test]
fn a_confined_command_lets_nobody_in() {
    let ways = [
        ("collab.invite", json!({})),
        ("collab.invite", json!({"access": "view"})),
        ("collab.admit", json!({"request": 1})),
        ("collab.decline", json!({"request": 1})),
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
            assert_eq!((asked.invited, asked.answered.len()), (1, 0), "{allowed:?}");
        }
        let now = ex(&mut s, "collab.peers", json!({}));
        assert_eq!(now["private"]["waiting"][0]["id"], json!(1), "{allowed:?}");
        // It sees that there is a session, but not the invite or who waits.
        let said = told.to_string();
        let secrets = [now["link"].as_str().unwrap(), now["url"].as_str().unwrap(), "Ada"];
        assert!(told["status"] == "live" && secrets.iter().all(|x| !said.contains(x)), "{said}");
        assert_eq!((&told["private"]["invites"], &told["private"]["waiting"]), (&Value::Null, &Value::Null));

        ex(&mut s, "collab.invite", json!({}));
        ex(&mut s, "collab.admit", json!({"request": 1}));
        let asked = script.lock().unwrap();
        assert_eq!((asked.invited, asked.answered.len()), (2, 1), "{allowed:?}");
    }
}

/// Parameters that aren't an object read as one with everything left out: online, may edit. The
/// control channel passes them on as they came, so the commands refuse them.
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
    for cmd in ["collab.share", "collab.invite"] {
        refused(&mut s, cmd);
    }
    assert_eq!(script.lock().unwrap().invited, 1);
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
/// have meant (online, may edit, for ever). Nothing is shared or invited.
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
    assert_eq!(script.lock().unwrap().invited, 1);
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
