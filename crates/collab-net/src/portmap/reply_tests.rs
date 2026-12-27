//! What counts as the router's word that it did something, and whose a port is before it is asked for.
//! The router is a fake one: what it did is read from its own table, apart from what is reported.

use std::sync::mpsc::Receiver;

use super::tests::{Home, LOCAL, Odd, PUBLIC, close, forward_and_more, router, said};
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

/// A renewal the router gave no word on doesn't count as one.
#[test]
fn a_renewal_without_the_routers_word_confirms_nothing() {
    let (r, home) = router(at_home(Home::default()));
    let mut lease = Lease::open(r, PUBLIC.parse().unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
    let confirmed = lease.good;
    home.lock().unwrap().odd = Some(Odd { action: "AddPortMapping", body: Some(PAGE.into()), acts: false });
    assert!(lease.renew().is_err());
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
    assert!(lease.renew().is_err());
    assert!(lease.close().is_err(), "a renewal may come after the removal");
}

/// Some routers let this computer's new mapping replace one it had for another program: such a port
/// is left alone, and still there afterwards. One that leads to this very port (a crash left it) is
/// taken over.
#[test]
fn a_port_another_program_has_isnt_replaced() {
    let port = LOCAL.port();
    for (inside, taken_over) in [("8080".to_string(), false), (port.to_string(), true)] {
        let open = [(port, inside.clone())];
        let (r, home) = router(at_home(Home { open: open.clone().into(), ..Home::default() }));
        let (f, opened, _) = forward_and_more(r);
        assert_eq!(opened.unwrap().port() == port, taken_over, "{inside}");
        close(f);
        let left = home.lock().unwrap().open.clone();
        assert_eq!(left, if taken_over { Default::default() } else { open.into() });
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
