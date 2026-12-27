//! What the commands that share refuse before anything is shared: options and parameters that can't
//! be read as they were meant.

use super::*;

/// An `access` that isn't one of the three is refused, never read as the default (edit).
#[test]
fn an_access_that_cant_be_read_shares_nothing() {
    let (mut s, script) = session();
    for bad in [json!(["view"]), json!({"level": "view"}), json!(1), json!("look")] {
        assert!(err(&mut s, "collab.share", json!({"via": "local", "access": bad})).contains("`access`"), "{bad}");
    }
    let asked = script.lock().unwrap();
    assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
}

/// A `via` that isn't one of the two is refused, never read as the default (online): a mistyped
/// "local" must not send the file to a server.
#[test]
fn a_way_of_sharing_that_cant_be_read_shares_nothing() {
    let (mut s, script) = session();
    for bad in [json!(["local"]), json!({"via": "local"}), json!(1), json!("locally")] {
        assert!(err(&mut s, "collab.share", json!({"via": bad})).contains("`via`"), "{bad}");
    }
    let asked = script.lock().unwrap();
    assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
}

/// Parameters that aren't an object read as one with everything left out: online, may edit. The
/// control channel passes them on as they came, so the commands refuse them.
#[test]
fn parameters_that_arent_an_object_share_nothing() {
    let (mut s, script) = session();
    for cmd in ["collab.share", "collab.host", "collab.publish"] {
        for p in [json!([{"via": "local"}]), json!(false), json!("local"), json!(1), Value::Null] {
            let e = err(&mut s, cmd, p.clone());
            assert!(e.contains("must be an object"), "{cmd} {p}: {e}");
        }
    }
    let asked = script.lock().unwrap();
    assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
}

/// An option given as null isn't one left out: the defaults share more than whoever wrote null may
/// have meant (online, may edit, for ever). Nothing is shared.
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
            refused(&mut s, "collab.share", json!({"via": "local", option: null}));
        }
    }
    for option in ["port", "bind"] {
        refused(&mut s, "collab.host", json!({option: null}));
    }
    for option in ["key", "name"] {
        refused(&mut s, "collab.publish", json!({"server": "wss://share.example/", option: null}));
    }
    let asked = script.lock().unwrap();
    assert!(asked.hosted.is_empty() && asked.published.is_empty() && asked.asked.is_empty());
}

/// An option given as a list or an object isn't one left out either: a mistyped `bind` would open
/// the file to the local network, and a mistyped `server` would send the file, and the key meant
/// for that server, to the one in Preferences.
#[test]
fn an_option_given_as_a_list_or_an_object_shares_nothing() {
    let (mut s, script) = session();
    assert!(!s.prefs.publish_server.is_empty(), "there is a server to fall back to");
    for (cmd, p) in [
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
        assert!(e.contains("via: \"local\""), "{p}: {e}");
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
