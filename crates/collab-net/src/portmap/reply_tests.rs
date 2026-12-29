//! What counts as the router's word that it did something, and whose a port is before it is asked for.
//! The router is a fake one: what it did is read from its own table, apart from what is reported.

use std::sync::mpsc::Receiver;

use super::tests::{Home, LOCAL, Odd, PUBLIC, SERVICE, close, fault, forward_and_more, router, said};
use super::*;

const PAGE: &str = "<!DOCTYPE html><html><head><title>Router</title></head><body><p>Sign in</p></body></html>";

fn at_home(home: Home) -> Home {
    Home { ip: PUBLIC.into(), ..home }
}

/// The router's only word on the removal, cut off in the middle.
fn cut_off() -> Option<String> {
    let whole = said("DeletePortMapping", "");
    whole.split_once("</u:").map(|(start, _)| start.to_string())
}

fn kept(more: &Receiver<Report>) -> bool {
    more.iter().any(|r| matches!(r, Report::Kept { .. }))
}

/// Many routers answer with nothing in the element, written as one tag.
#[test]
fn a_self_closing_answer_is_the_routers_word() {
    for action in ["AddPortMapping", "DeletePortMapping"] {
        let full = said(action, "");
        let (start, end) = full.split_once("></u:").unwrap();
        let body = format!("{start}/>{}", end.split_once('>').unwrap().1);
        assert!(body.contains("/></s:Body>"), "{body}");
        let (r, home) = router(at_home(Home { odd: Some(Odd { action, body: Some(body), acts: true }), ..Home::default() }));
        let (f, opened, more) = forward_and_more(r);
        assert!(opened.is_ok() && !home.lock().unwrap().open.is_empty(), "{action}");
        close(f);
        assert!(home.lock().unwrap().open.is_empty() && !kept(&more), "{action}");
    }
}

/// Status 200 with something else than the answer to the request: no port is reported open, whether
/// or not the router made the mapping, and none stays behind.
#[test]
fn an_answer_that_isnt_the_routers_word_opens_nothing() {
    let half = said("AddPortMapping", "").split_once("</u:").unwrap().0.to_string();
    for body in [PAGE.to_string(), String::new(), half, said("DeletePortMapping", "")] {
        for acts in [false, true] {
            let odd = Some(Odd { action: "AddPortMapping", body: Some(body.clone()), acts });
            let (r, home) = router(at_home(Home { odd, ..Home::default() }));
            let (f, opened, more) = forward_and_more(r);
            assert!(opened.is_err() && f.address().is_none(), "{acts} {body}");
            assert!(home.lock().unwrap().open.is_empty() && !kept(&more), "{acts} {body}");
        }
    }
}

/// A compressed answer counts by what it holds: one that is small as sent and far over the limit once
/// decompressed is not read, though it says all the right things.
#[test]
fn an_answer_has_its_limit_once_decompressed() {
    let (r, _home) = router(at_home(Home { packs: true, ..Home::default() }));
    let (_f, opened, _) = forward_and_more(r);
    opened.unwrap();

    let padded = said("GetExternalIPAddress", &format!("<NewExternalIPAddress>{PUBLIC}</NewExternalIPAddress>{}", " ".repeat(2 * MAX_BODY as usize)));
    let odd = Some(Odd { action: "GetExternalIPAddress", body: Some(padded), acts: false });
    let (r, home) = router(at_home(Home { packs: true, odd, ..Home::default() }));
    let (_f, opened, _) = forward_and_more(r);
    assert!(opened.is_err());
    assert_eq!(home.lock().unwrap().asked, 0);
}

/// An answer in an envelope that isn't SOAP's, or from another service, or a "no such mapping" that
/// isn't SOAP's either, says nothing about the removal: the mapping is there, and that is told.
#[test]
fn an_answer_in_foreign_namespaces_isnt_the_routers_word() {
    let done = said("DeletePortMapping", "");
    let soap = "http://schemas.xmlsoap.org/soap/envelope/";
    assert!(done.contains(soap) && done.contains(SERVICE));
    for (action, body) in [
        ("DeletePortMapping", done.replace(soap, "urn:other")),
        ("DeletePortMapping", done.replace(SERVICE, "urn:schemas-upnp-org:service:Layer3Forwarding:1")),
        ("GetSpecificPortMappingEntry", fault(NO_ENTRY).replace(soap, "urn:other")),
    ] {
        let (r, home) = router(at_home(Home::default()));
        let lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
        home.lock().unwrap().odd = Some(Odd { action, body: Some(body.clone()), acts: false });
        assert!(lease.close().is_err(), "{body}");
        assert!(!home.lock().unwrap().open.is_empty(), "{body}");
    }
}

/// An answer that says two things, or isn't well-formed, says nothing about the removal or about whose
/// the port is: the mapping is there, it isn't touched on a guess, and that is told.
#[test]
fn an_answer_that_says_two_things_isnt_the_routers_word() {
    let done = said("DeletePortMapping", "");
    let refused = fault(501);
    let body = |answer: &str| answer.split_once("<s:Body>").unwrap().1.split_once("</s:Body>").unwrap().0.to_string();
    let gone = fault(NO_ENTRY);
    let whose = |more: &str| {
        let ours = format!("<NewInternalPort>{}</NewInternalPort><NewInternalClient>{}</NewInternalClient>", LOCAL.port(), LOCAL.ip());
        said("GetSpecificPortMappingEntry", &format!("{ours}{more}"))
    };
    let removal = [
        done.replace("</s:Body>", &format!("</s:Body><s:Body>{}</s:Body>", body(&refused))),
        done.replace("</s:Body>", &format!("{}</s:Body>", body(&refused))),
        format!("{done} but it failed"),
        done.replace("</s:Body>", "</u:Body>"),
    ];
    let lookup = [
        gone.replace("</s:Body>", &format!("</s:Body><s:Body>{}</s:Body>", body(&whose("")))),
        gone.replace("<errorCode>", "<errorCode xmlns=\"urn:other\">"),
        gone.replace("</errorCode>", "</errorCode><errorCode>501</errorCode>"),
        whose("<NewInternalClient>192.168.1.77</NewInternalClient>"),
        whose("<NewInternalPort>8080</NewInternalPort>"),
    ];
    let odd = |action| move |body: String| Odd { action, body: Some(body), acts: false };
    for odd in removal.map(odd("DeletePortMapping")).into_iter().chain(lookup.map(odd("GetSpecificPortMappingEntry"))) {
        let (r, home) = router(at_home(Home::default()));
        let (f, opened, more) = forward_and_more(r);
        opened.unwrap();
        home.lock().unwrap().odd = Some(odd.clone());
        close(f);
        assert!(kept(&more), "{:?}", odd.body);
        assert!(!home.lock().unwrap().open.is_empty(), "{:?}", odd.body);
    }
}

/// The router started again: it says the mapping is gone, and doesn't make it again (it refuses, or
/// gives no answer). The address leads nobody here, so the forward gives up at once. While the
/// mapping is there, a refusal only makes it try again.
#[test]
fn a_mapping_that_is_gone_for_good_is_given_up() {
    for (gone, body) in [(true, Some(fault(606))), (true, None), (false, Some(fault(606)))] {
        let (r, home) = router(at_home(Home::default()));
        let mut lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
        let answers = body.is_some();
        {
            let mut home = home.lock().unwrap();
            home.odd = Some(Odd { action: "AddPortMapping", body, acts: false });
            if gone {
                home.open.clear();
            }
        }
        assert!(lease.renew(&|| false).is_err());
        assert_eq!(lease.lost, gone);
        assert_eq!(lease.close().is_ok(), answers, "one without an answer may still come");
    }
}

/// A renewal the router gave no word on doesn't count as one.
#[test]
fn a_renewal_without_the_routers_word_confirms_nothing() {
    let (r, home) = router(at_home(Home::default()));
    let mut lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
    let confirmed = lease.good;
    home.lock().unwrap().odd = Some(Odd { action: "AddPortMapping", body: Some(PAGE.into()), acts: false });
    assert!(lease.renew(&|| false).is_err());
    assert_eq!(lease.good, confirmed);
}

/// The answer to a removal is cut off, or a web page: whoever asked is warned while the mapping is
/// there, and not when the router then says it is gone.
#[test]
fn a_removal_without_the_routers_word_is_checked() {
    for body in [cut_off(), Some(PAGE.into()), None] {
        for acts in [false, true] {
            let odd = Some(Odd { action: "DeletePortMapping", body: body.clone(), acts });
            let (r, home) = router(at_home(Home { odd, ..Home::default() }));
            let (f, opened, more) = forward_and_more(r);
            opened.unwrap();
            close(f);
            assert_eq!(home.lock().unwrap().open.is_empty(), acts, "{body:?}");
            assert_eq!(kept(&more), !acts, "{acts} {body:?}");
        }
    }
}

/// The router never answers a request for a mapping, and has none when asked: it may still make it,
/// so that is told. One that answered won't.
#[test]
fn a_mapping_that_may_still_come_is_reported() {
    let silent = || Some(Odd { action: "AddPortMapping", body: None, acts: false });
    let (r, _home) = router(at_home(Home { odd: silent(), ..Home::default() }));
    let (_f, opened, more) = forward_and_more(r);
    assert!(opened.is_err() && kept(&more));

    let (r, home) = router(at_home(Home::default()));
    let mut lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
    home.lock().unwrap().odd = silent();
    assert!(lease.renew(&|| false).is_err());
    assert!(lease.close().is_err(), "a renewal may come after the removal");
}

/// Some routers let this computer's new mapping replace one it had for another program: such a port
/// is left alone, and still there afterwards. So is one that leads to this very port: it may have been
/// made by hand.
#[test]
fn a_port_that_is_taken_already_is_left_alone() {
    let port = LOCAL.port();
    for inside in ["8080".to_string(), port.to_string()] {
        let open = [(port, inside.clone())];
        let (r, home) = router(at_home(Home { open: open.clone().into(), ..Home::default() }));
        let (f, opened, _) = forward_and_more(r);
        assert_ne!(opened.unwrap().port(), port, "{inside}");
        close(f);
        assert_eq!(home.lock().unwrap().open, open.into());
    }
}

/// Another program on this computer took the port over since: renewing would replace its mapping, so
/// the forward gives up and leaves it there. A mapping that is gone is made again.
#[test]
fn a_renewal_replaces_nobody_elses_mapping() {
    let (r, home) = router(at_home(Home::default()));
    let port = LOCAL.port();
    let mut lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
    home.lock().unwrap().open.clear();
    lease.renew(&|| false).unwrap();
    assert!(home.lock().unwrap().open.contains_key(&port));

    home.lock().unwrap().open.insert(port, "8080".into());
    assert!(lease.renew(&|| false).is_err() && lease.lost);
    assert_eq!(lease.close(), Ok(()));
    assert_eq!(home.lock().unwrap().open, [(port, "8080".to_string())].into());
}

/// Stopped while a renewal is under way: the router is asked for nothing more than to close the port.
#[test]
fn a_renewal_that_is_stopped_asks_for_nothing_more() {
    let (r, home) = router(at_home(Home::default()));
    let mut lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
    assert!(lease.renew(&|| true).is_err());
    assert_eq!(home.lock().unwrap().asked, 1, "only the first time");
    assert_eq!(lease.close(), Ok(()));
}

/// A refusal says nothing of an earlier request that got no answer. A renewal that works does: the
/// router has caught up.
#[test]
fn a_refusal_doesnt_settle_an_earlier_request() {
    for works in [false, true] {
        let (r, home) = router(at_home(Home::default()));
        let mut lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
        home.lock().unwrap().odd = Some(Odd { action: "AddPortMapping", body: None, acts: false });
        assert!(lease.renew(&|| false).is_err());
        home.lock().unwrap().odd = (!works).then(|| Odd { action: "AddPortMapping", body: Some(fault(606)), acts: false });
        assert_eq!(lease.renew(&|| false).is_ok(), works);
        assert_eq!(lease.close().is_ok(), works);
    }
}

/// A refusal of the removal whose details name the answer hoped for, and half an answer that there is
/// no such mapping: neither says the port is closed.
#[test]
fn a_fault_is_never_the_routers_word_that_it_did_it() {
    let nested = fault(501).replace("<detail>", "<detail><u:DeletePortMappingResponse/>");
    let half = fault(NO_ENTRY).split_once("</detail>").unwrap().0.to_string();
    for (action, body) in [("DeletePortMapping", nested), ("GetSpecificPortMappingEntry", half)] {
        let (r, home) = router(at_home(Home::default()));
        let lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
        home.lock().unwrap().odd = Some(Odd { action, body: Some(body), acts: false });
        assert!(lease.close().is_err(), "{action}");
        assert!(!home.lock().unwrap().open.is_empty(), "{action}");
    }
}

/// A router that can't say whose a port is couldn't be asked to close it either: it is asked for none.
#[test]
fn a_router_that_cant_say_whose_a_port_is_is_asked_for_none() {
    let odd = Some(Odd { action: "GetSpecificPortMappingEntry", body: Some(PAGE.into()), acts: false });
    let (r, home) = router(at_home(Home { odd, ..Home::default() }));
    let (_f, opened, more) = forward_and_more(r);
    assert!(opened.is_err() && !kept(&more));
    assert_eq!(home.lock().unwrap().asked, 0);
}
