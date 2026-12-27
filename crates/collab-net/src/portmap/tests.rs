//! A router on this machine's loopback that answers as a home router's WAN service does.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use super::queue::turn;
use super::*;

pub(super) const LOCAL: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 20), 47900);
const SERVICE: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";
pub(super) const PUBLIC: &str = "81.2.69.160";

/// What the fake router holds: its outside address, ports other devices have, whether it refuses
/// leases, whether it refuses to remove a mapping, whether it makes a mapping and then answers
/// nothing that can be read, how long it thinks before it says whose a mapping is, the status it answers a question about a mapping with and nothing
/// else, where it says a mapping leads when that isn't to [`LOCAL`] (address and port, as it
/// writes them), a stop in the middle of answering for its outside address (it says it got there,
/// then waits for word), how often it was asked for a mapping, and the mappings made (outside
/// port to lease seconds).
#[derive(Default)]
pub(super) struct Home {
    pub(super) ip: String,
    pub(super) taken: Vec<u16>,
    pub(super) permanent_only: bool,
    pub(super) keeps: bool,
    pub(super) garbles: bool,
    pub(super) slow_lookup: Duration,
    pub(super) blank_lookup: Option<u16>,
    pub(super) leads_to: Option<(String, String)>,
    pub(super) pause: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
    pub(super) asked: u32,
    pub(super) open: BTreeMap<u16, String>,
    /// The port on this computer that the last mapping leads to.
    pub(super) inside: String,
}

pub(super) fn router(home: Home) -> (Router, Arc<Mutex<Home>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let control = RouterUrl::parse(&format!("http://{}/ctl", listener.local_addr().unwrap())).unwrap();
    let home = Arc::new(Mutex::new(home));
    let held = home.clone();
    std::thread::spawn(move || {
        let pause = held.lock().unwrap().pause.take();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let request = read_request(&mut stream);
            if let Some((entered, go)) = pause.as_ref().filter(|_| request.contains("#GetExternalIPAddress")) {
                let _ = entered.send(());
                let _ = go.recv();
            }
            if request.contains("#GetSpecificPortMappingEntry") {
                let thinks = held.lock().unwrap().slow_lookup;
                std::thread::sleep(thinks);
            }
            let (status, body) = answer(&request, &mut held.lock().unwrap());
            let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all((head + &body).as_bytes()).unwrap();
        }
    });
    (Router { control, service: SERVICE.into() }, home)
}

/// A whole request: up to the end of the body its length names.
fn read_request(stream: &mut impl Read) -> String {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stream.read(&mut buf).unwrap();
        data.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&data).into_owned();
        let len = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()));
        if n == 0 || text.split_once("\r\n\r\n").is_some_and(|(_, body)| body.len() >= len.unwrap_or(0)) {
            return text;
        }
    }
}

fn answer(request: &str, home: &mut Home) -> (u16, String) {
    let refuse = |code: u16| (500, format!("<errorCode>{code}</errorCode>"));
    let field = |name: &str| text::element(request, name).unwrap_or_default();
    let port: u16 = field("NewExternalPort").parse().unwrap_or(0);
    if request.starts_with("GET ") {
        return (200, format!("<service><serviceType>{SERVICE}</serviceType><controlURL>/ctl</controlURL></service>"));
    }
    if request.contains("#GetExternalIPAddress") {
        return (200, format!("<NewExternalIPAddress>{}</NewExternalIPAddress>", home.ip));
    }
    if request.contains("#DeletePortMapping") {
        if home.keeps {
            return refuse(501);
        }
        home.open.remove(&port);
        return (200, String::new());
    }
    if let Some(status) = home.blank_lookup.filter(|_| request.contains("#GetSpecificPortMappingEntry")) {
        return (status, String::new());
    }
    if request.contains("#GetSpecificPortMappingEntry") {
        let (client, inside) = home.leads_to.clone().unwrap_or((LOCAL.ip().to_string(), home.inside.clone()));
        let entry = format!("<NewInternalPort>{inside}</NewInternalPort><NewInternalClient>{client}</NewInternalClient>");
        return if home.open.contains_key(&port) { (200, entry) } else { refuse(714) };
    }
    assert_eq!((field("NewProtocol"), field("NewInternalClient")), ("TCP".into(), LOCAL.ip().to_string()));
    let lease = field("NewLeaseDuration");
    home.asked += 1;
    home.inside = field("NewInternalPort");
    if home.taken.contains(&port) {
        return refuse(CONFLICT);
    }
    if home.permanent_only && lease != "0" {
        return refuse(ONLY_PERMANENT);
    }
    home.open.insert(port, lease);
    if home.garbles {
        return (500, String::new());
    }
    (200, String::new())
}

/// Drops `f` and waits, as quitting does, until it has finished with the router.
fn close(f: Forward) {
    let leaving = f.leaving.clone();
    drop(f);
    assert!(leaving.settle(EXIT_LIMIT));
}

/// Opens a forward on `router`; what it reported first, and what it reports after.
fn forward_and_more(router: Router) -> (Forward, Result<SocketAddrV4, String>, mpsc::Receiver<Report>) {
    let (tx, rx) = mpsc::channel();
    let f = Forward::with(LOCAL, Arc::default(), move |_| Ok(router), move |r| drop(tx.send(r))).unwrap();
    let first = match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        Report::Open { at, .. } => Ok(at),
        Report::Failed(why) | Report::Kept { why, .. } => Err(why),
    };
    (f, first, rx)
}

/// Opens a forward on `router`; what it reported first.
fn forward(router: Router) -> (Forward, Result<SocketAddrV4, String>) {
    let (f, first, _) = forward_and_more(router);
    (f, first)
}

#[test]
fn a_port_is_open_outside_until_the_forward_is_dropped() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let (f, opened) = forward(r);
    let at = opened.unwrap();
    assert_eq!((f.address(), at.ip().to_string()), (Some(at), PUBLIC.into()));
    assert!(home.lock().unwrap().open.contains_key(&at.port()));
    close(f);
    assert!(home.lock().unwrap().open.is_empty());
}

#[test]
fn another_port_is_taken_when_a_device_has_it() {
    let (r, home) = router(Home { ip: PUBLIC.into(), taken: vec![LOCAL.port()], ..Home::default() });
    let (_f, opened) = forward(r);
    let port = opened.unwrap().port();
    assert_ne!(port, LOCAL.port());
    assert!(home.lock().unwrap().open.contains_key(&port));
}

#[test]
fn a_router_without_leases_still_forgets_the_port() {
    let (r, home) = router(Home { ip: PUBLIC.into(), permanent_only: true, ..Home::default() });
    let (f, opened) = forward(r);
    opened.unwrap();
    close(f);
    assert!(home.lock().unwrap().open.is_empty());
}

/// A router behind another one opens nothing people can reach, so nothing is opened on it.
#[test]
fn a_router_without_a_public_address_opens_nothing() {
    for ip in ["100.64.0.9", "10.0.0.2", "0.0.0.0", "not an address"] {
        let (r, home) = router(Home { ip: ip.into(), ..Home::default() });
        let (f, opened) = forward(r);
        assert!(opened.is_err() && f.address().is_none(), "{ip}");
        assert!(home.lock().unwrap().open.is_empty(), "{ip}");
    }
}

/// Stop sharing while the search still runs: no port is opened after it.
#[test]
fn stopping_during_the_search_opens_nothing() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let (go, wait) = mpsc::channel::<()>();
    let (tx, rx) = mpsc::channel();
    let (searching, entered) = mpsc::channel::<()>();
    let find = move |_: &dyn Fn() -> bool| {
        searching.send(()).unwrap();
        let _ = wait.recv();
        Ok(r)
    };
    let f = Forward::with(LOCAL, Arc::default(), find, move |r: Report| tx.send(r).unwrap()).unwrap();
    // (One stopped before its search begins doesn't search at all.)
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(f);
    go.send(()).unwrap();
    // The thread's end drops its reporter.
    assert!(rx.recv().is_err());
    assert!(home.lock().unwrap().open.is_empty());
}

/// Stop sharing while the router is asked for its outside address: no mapping is asked for after
/// that (one made then would be open until it was removed again, or for good if that failed).
#[test]
fn stopping_while_the_router_is_asked_where_it_is_opens_nothing() {
    let (reached, entered) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    let (r, home) = router(Home { ip: PUBLIC.into(), pause: Some((reached, wait)), ..Home::default() });
    let (tx, rx) = mpsc::channel();
    let f = Forward::with(LOCAL, Arc::default(), move |_| Ok(r), move |r: Report| drop(tx.send(r))).unwrap();
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(f);
    go.send(()).unwrap();
    assert!(rx.recv().is_err(), "nothing is reported, and its thread ends");
    assert_eq!(home.lock().unwrap().asked, 0);
}

/// Off, then on again at once, or Stop sharing and a new session on the same port: the new forward
/// asks the router for nothing until the one before it has finished there, so the old one's
/// removal can't take the new mapping away. Nothing ties the two but the port and what every
/// session shares ([`Leaving`]).
#[test]
fn a_replacement_waits_for_the_forward_before_it() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let leaving: Arc<Leaving> = Arc::default();
    let order = Arc::new(Mutex::new(Vec::new()));
    let (go, wait) = mpsc::channel::<()>();
    let (searching, entered) = mpsc::channel::<()>();
    let (first_order, first_router) = (order.clone(), r.clone());
    let slow = move |_: &dyn Fn() -> bool| {
        searching.send(()).unwrap();
        let _ = wait.recv();
        first_order.lock().unwrap().push("first");
        Ok(first_router)
    };
    let first = Forward::with(LOCAL, leaving.clone(), slow, |_| {}).unwrap();
    // Stopped in the middle of its work with the router.
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(first);
    let (tx, rx) = mpsc::channel();
    let second_order = order.clone();
    let find = move |_: &dyn Fn() -> bool| {
        second_order.lock().unwrap().push("second");
        Ok(r)
    };
    let _second = Forward::with(LOCAL, leaving, find, move |r| drop(tx.send(r))).unwrap();
    // The first is still with the router: the second has not started.
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err() && order.lock().unwrap().is_empty());
    go.send(()).unwrap();
    let Report::Open { at, .. } = rx.recv_timeout(Duration::from_secs(10)).unwrap() else { panic!("the second forward opens") };
    assert_eq!(*order.lock().unwrap(), ["first", "second"]);
    assert!(home.lock().unwrap().open.contains_key(&at.port()));
}

/// A forward waits only for those ahead of it, for its own port: another port's mapping isn't the
/// one a late removal names, and its own end (it may be stopped before its thread first runs) is
/// nothing to wait for. What it leaves is for the next one.
#[test]
fn a_forward_waits_only_for_those_ahead_of_it_on_its_port() {
    let leaving = Leaving::default();
    let (first, second) = (leaving.enter(), leaving.enter());
    let (_busy, other) = mpsc::channel::<()>();
    leaving.add(first, LOCAL.port() + 1, other);
    assert!(leaving.take(second, LOCAL.port()).is_empty(), "another port");
    let (_own, done) = mpsc::channel::<()>();
    leaving.add(second, LOCAL.port(), done);
    assert!(leaving.take(second, LOCAL.port()).is_empty(), "its own end");
    assert!(leaving.take(first, LOCAL.port()).is_empty(), "one that came after it");
    assert_eq!(leaving.take(leaving.enter(), LOCAL.port()).len(), 1);
}

/// Turned off at once, before the forward's thread first runs: it ends, and the next one's turn
/// comes (it would wait for ever on a forward that waited for itself).
#[test]
fn a_forward_stopped_before_it_runs_still_ends() {
    for _ in 0..50 {
        let (r, _home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
        let leaving: Arc<Leaving> = Arc::default();
        drop(Forward::with(LOCAL, leaving.clone(), |_| Err("no router".into()), |_| {}).unwrap());
        let (tx, rx) = mpsc::channel();
        let _next = Forward::with(LOCAL, leaving, move |_| Ok(r), move |r| drop(tx.send(r))).unwrap();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(Report::Open { .. })));
    }
}

/// Stop sharing while the router answers the first request for a mapping with "taken" or "only
/// without an end": no other port and no permanent mapping is asked for after that.
#[test]
fn stopping_during_the_first_request_asks_for_nothing_more() {
    for home in [Home { taken: vec![LOCAL.port()], ..Home::default() }, Home { permanent_only: true, ..Home::default() }] {
        let (r, home) = router(Home { ip: PUBLIC.into(), ..home });
        let ip = public_ip(&r).unwrap();
        // Stopped by the time the router has answered once.
        let asked = home.clone();
        assert!(Lease::open(r, ip, LOCAL, &|| asked.lock().unwrap().asked > 0, &|_| ()).is_err());
        let home = home.lock().unwrap();
        assert_eq!((home.asked, home.open.len()), (1, 0));
    }
}

/// A router that grants the mapping but no longer has a public address: the renewal fails and
/// doesn't count as confirmed, so the address given out stops being advertised when its time is up.
#[test]
fn a_renewal_without_a_public_address_confirms_nothing() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let mut lease = Lease::open(r.clone(), public_ip(&r).unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
    let confirmed = lease.good;
    home.lock().unwrap().ip = "100.64.0.9".into();
    assert!(lease.renew().is_err());
    assert_eq!(lease.good, confirmed);
    home.lock().unwrap().ip = PUBLIC.into();
    lease.renew().unwrap();
    assert!(lease.good > confirmed);
}

/// A router that refuses to remove the mapping: whoever asked is told the port may still be open.
#[test]
fn a_mapping_the_router_keeps_is_reported() {
    let (r, home) = router(Home { ip: PUBLIC.into(), keeps: true, ..Home::default() });
    let (f, opened, more) = forward_and_more(r);
    let port = opened.unwrap().port();
    drop(f);
    assert_eq!(more.recv_timeout(Duration::from_secs(10)).map(|r| matches!(r, Report::Kept { port: p, .. } if p == port)), Ok(true));
    assert!(!home.lock().unwrap().open.is_empty());
}

/// A router that makes the mapping and then answers nothing that can be read: the port isn't
/// reported open, and the mapping doesn't stay behind. When the router won't remove it either,
/// whoever asked is told it may still be open.
#[test]
fn a_mapping_made_without_the_routers_word_doesnt_stay_behind() {
    let (r, home) = router(Home { ip: PUBLIC.into(), garbles: true, ..Home::default() });
    let (_f, opened, more) = forward_and_more(r);
    assert!(opened.is_err());
    assert!(home.lock().unwrap().open.is_empty());
    assert!(more.recv_timeout(Duration::from_millis(300)).is_err(), "nothing is left to warn about");

    let (r, home) = router(Home { ip: PUBLIC.into(), garbles: true, keeps: true, ..Home::default() });
    let (_f, opened, more) = forward_and_more(r);
    assert!(opened.is_err());
    assert!(matches!(more.recv_timeout(Duration::from_secs(10)), Ok(Report::Kept { .. })));
    assert!(!home.lock().unwrap().open.is_empty());
}

/// The same router, and then it can't be asked whether the mapping is there (no answer that can be
/// read, or one without the mapping's fields): nothing proves the port is closed, so whoever asked
/// is told it may be open.
#[test]
fn a_mapping_the_router_cant_be_asked_about_is_reported() {
    for status in [500, 200] {
        let (r, home) = router(Home { ip: PUBLIC.into(), garbles: true, blank_lookup: Some(status), ..Home::default() });
        let (_f, opened, more) = forward_and_more(r);
        assert!(opened.is_err(), "{status}");
        let left: Vec<u16> = home.lock().unwrap().open.keys().copied().collect();
        assert_eq!(
            more.recv_timeout(Duration::from_secs(10)).map(|r| matches!(r, Report::Kept { port, .. } if left == [port])),
            Ok(true),
            "{status}"
        );
    }
}

/// The router says the mapping leads nowhere that can be read (nothing, a name, a port that isn't
/// a number): that isn't another device's mapping, so nothing proves the port is closed and
/// whoever asked is told it may be open. Nothing is removed on a guess.
#[test]
fn a_mapping_whose_owner_cant_be_read_is_reported() {
    for leads_to in [("", ""), ("192.168.1.20", "x"), ("router.lan", "47900")] {
        let said = Some((leads_to.0.to_string(), leads_to.1.to_string()));
        let (r, home) = router(Home { ip: PUBLIC.into(), garbles: true, leads_to: said, ..Home::default() });
        let (_f, opened, more) = forward_and_more(r);
        assert!(opened.is_err(), "{leads_to:?}");
        assert!(matches!(more.recv_timeout(Duration::from_secs(10)), Ok(Report::Kept { .. })), "{leads_to:?}");
        assert!(!home.lock().unwrap().open.is_empty(), "{leads_to:?}");
    }
}

/// Removal names only the outside port, so the router is asked first where the port leads. One
/// that went to another device since (the lease ran out, the router started again) is left alone.
/// With no word that can be read on where it leads, nothing is removed on a guess: it is told.
#[test]
fn a_port_that_went_to_another_device_isnt_removed() {
    let opened = || {
        let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
        (Lease::open(r.clone(), public_ip(&r).unwrap(), LOCAL, &|| false, &|_| ()).unwrap(), home)
    };
    let (lease, home) = opened();
    home.lock().unwrap().leads_to = Some(("192.168.1.77".into(), "47900".into()));
    assert_eq!(lease.close(), Ok(()));
    assert!(!home.lock().unwrap().open.is_empty(), "the other device keeps its port");

    let (lease, home) = opened();
    home.lock().unwrap().leads_to = Some((String::new(), String::new()));
    assert!(lease.close().is_err(), "it may be anyone's: told");
    assert!(!home.lock().unwrap().open.is_empty(), "and left alone");
}

/// A forward before this one that is still with the router when the wait is up: the new one fails
/// and asks for nothing, and it isn't done until the old one is, so the next still waits its turn.
#[test]
fn a_replacement_fails_when_the_forward_before_it_doesnt_finish() {
    let (old, before) = mpsc::channel::<()>();
    let (tx, rx) = mpsc::channel();
    let waiting = std::thread::spawn(move || turn(&[before], Duration::from_millis(20), || tx.send(()).unwrap()));
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(()), "it says the router is busy");
    assert!(!waiting.is_finished(), "the old forward hasn't finished");
    drop(old);
    assert!(!waiting.join().unwrap());
    // One that finishes in time lets the next go on, with nothing reported.
    let (old, before) = mpsc::channel::<()>();
    drop(old);
    assert!(turn(&[before], Duration::from_secs(10), || panic!("nothing to report")));
}

/// A forward that gives up on its turn gives its port up too, and whoever takes that port next must
/// not have a mapping made while the removal both waited for is still to come: it waits as well.
#[test]
fn a_forward_that_gave_up_on_its_turn_keeps_the_next_one_waiting() {
    let leaving: Arc<Leaving> = Arc::default();
    let (stuck, done) = mpsc::channel::<()>();
    leaving.add(leaving.enter(), LOCAL.port(), done);
    let (gave_up, heard) = mpsc::channel();
    let (line, place) = (leaving.clone(), leaving.enter());
    let second = std::thread::spawn(move || line.turn(place, LOCAL.port(), Duration::from_millis(20), || gave_up.send(()).unwrap()));
    heard.recv_timeout(Duration::from_secs(10)).unwrap();
    let before = leaving.take(leaving.enter(), LOCAL.port());
    assert!(!turn(&before[..], Duration::from_millis(20), || drop(stuck)), "the first is still with the router");
    assert!(!second.join().unwrap());
}

/// A renewal that failed for good: whoever hears of it gives the port up, so by then the mapping
/// must be gone. Another session may have the same port mapped the moment it is free, and a removal
/// that came later would take that mapping away.
#[test]
fn a_forward_that_failed_has_nothing_left_to_remove() {
    for keeps in [false, true] {
        let (r, home) = router(Home { ip: PUBLIC.into(), keeps, ..Home::default() });
        let at = r.control.host;
        let lease = Lease::open(r.clone(), public_ip(&r).unwrap(), LOCAL, &|| false, &|_| ()).unwrap();
        let said = Mutex::new(Vec::new());
        end(lease, at, Some("no answer".into()), |report| {
            // As another session would, once it has the port.
            if matches!(report, Report::Failed(_)) && !keeps {
                assert!(home.lock().unwrap().open.is_empty(), "removed before it is told");
                add(&r, LOCAL.port(), LOCAL, LIFETIME).unwrap();
            }
            said.lock().unwrap().push(matches!(report, Report::Kept { .. }));
        });
        assert_eq!(home.lock().unwrap().open.len(), 1, "the other session's mapping is there");
        assert_eq!(*said.lock().unwrap(), if keeps { vec![false, true] } else { vec![false] }, "that it is kept comes last");
    }
}

#[test]
fn only_the_router_itself_is_trusted() {
    let answer = b"HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.1:5000/rootDesc.xml\r\n\r\n";
    assert!(search::trusted_location(answer, Ipv4Addr::new(192, 168, 1, 1)).is_some());
    assert!(search::trusted_location(answer, Ipv4Addr::new(192, 168, 1, 66)).is_none(), "it names another device");
    let far = b"HTTP/1.1 200 OK\r\nLOCATION: http://81.2.69.160:5000/d.xml\r\n\r\n";
    assert!(search::trusted_location(far, Ipv4Addr::new(81, 2, 69, 160)).is_none(), "it isn't local");
}

/// Two devices that say they are the router and name different addresses outside: one of them
/// lies, and which can't be told, so neither gets a port. One that names no public address says
/// nothing about the way in, and two that agree are no conflict.
#[test]
fn routers_that_disagree_on_the_address_outside_are_asked_for_nothing() {
    let at = |ip: &str| {
        let (r, home) = router(Home { ip: ip.into(), ..Home::default() });
        (RouterUrl { path: "/desc.xml".into(), ..r.control }, home)
    };
    let (real, real_home) = at(PUBLIC);
    let (rogue, rogue_home) = at("81.2.69.161");
    for both in [[rogue.clone(), real.clone()], [real.clone(), rogue.clone()]] {
        let why = search::choose(&both, &|| false).unwrap_err();
        assert!(why.contains(PUBLIC) && why.contains("81.2.69.161"), "{why}");
    }
    assert_eq!((real_home.lock().unwrap().asked, rogue_home.lock().unwrap().asked), (0, 0));
    let (inner, _inner_home) = at("10.0.0.2");
    let (same, _same_home) = at(PUBLIC);
    assert_eq!(search::choose(&[inner.clone(), real.clone(), same], &|| false).unwrap().control.port, real.port);
    assert!(search::choose(&[inner], &|| false).is_err() && search::choose(&[], &|| false).is_err());
    assert!(search::choose(&[real], &|| true).is_err(), "stopped: nobody is asked");
}
