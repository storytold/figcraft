//! A router on this machine's loopback that answers as a home router's WAN service does.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use super::*;

const LOCAL: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 20), 47900);
const SERVICE: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";
const PUBLIC: &str = "81.2.69.160";

/// What the fake router holds: its outside address, ports other devices have, whether it refuses
/// leases, whether it refuses to remove a mapping, whether it makes a mapping and then answers
/// nothing that can be read, the status it answers a question about a mapping with and nothing
/// else, and the mappings made (outside port to lease seconds).
#[derive(Default)]
struct Home {
    ip: String,
    taken: Vec<u16>,
    permanent_only: bool,
    keeps: bool,
    garbles: bool,
    blank_lookup: Option<u16>,
    open: BTreeMap<u16, String>,
}

fn router(home: Home) -> (Router, Arc<Mutex<Home>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let control = RouterUrl::parse(&format!("http://{}/ctl", listener.local_addr().unwrap())).unwrap();
    let home = Arc::new(Mutex::new(home));
    let held = home.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let request = read_request(&mut stream);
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
        let (client, inside) = (LOCAL.ip(), LOCAL.port());
        let entry = format!("<NewInternalPort>{inside}</NewInternalPort><NewInternalClient>{client}</NewInternalClient>");
        return if home.open.contains_key(&port) { (200, entry) } else { refuse(714) };
    }
    assert_eq!((field("NewProtocol"), field("NewInternalClient")), ("TCP".into(), LOCAL.ip().to_string()));
    let lease = field("NewLeaseDuration");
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

/// Opens a forward on `router`; what it reported first, and what it reports after.
fn forward_and_more(router: Router) -> (Forward, Result<SocketAddrV4, String>, mpsc::Receiver<Report>) {
    let (tx, rx) = mpsc::channel();
    let f = Forward::with(LOCAL, None, move || Ok(router), move |r| drop(tx.send(r))).unwrap();
    let first = match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        Report::Open(at) => Ok(at),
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
    drop(f);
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
    drop(f);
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
    let find = move || {
        searching.send(()).unwrap();
        let _ = wait.recv();
        Ok(r)
    };
    let f = Forward::with(LOCAL, None, find, move |r: Report| tx.send(r).unwrap()).unwrap();
    // (One stopped before its search begins doesn't search at all.)
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(f);
    go.send(()).unwrap();
    // The thread's end drops its reporter.
    assert!(rx.recv().is_err());
    assert!(home.lock().unwrap().open.is_empty());
}

/// Off, then on again at once: the new forward asks the router for nothing until the one before it
/// has finished there, so the old one's removal can't take the new mapping away.
#[test]
fn a_replacement_waits_for_the_forward_before_it() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let order = Arc::new(Mutex::new(Vec::new()));
    let (go, wait) = mpsc::channel::<()>();
    let (searching, entered) = mpsc::channel::<()>();
    let (first_order, first_router) = (order.clone(), r.clone());
    let slow = move || {
        searching.send(()).unwrap();
        let _ = wait.recv();
        first_order.lock().unwrap().push("first");
        Ok(first_router)
    };
    let first = Forward::with(LOCAL, None, slow, |_| {}).unwrap();
    // Retired in the middle of its work with the router.
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let before = first.retire();
    let (tx, rx) = mpsc::channel();
    let second_order = order.clone();
    let find = move || {
        second_order.lock().unwrap().push("second");
        Ok(r)
    };
    let _second = Forward::with(LOCAL, before, find, move |r| drop(tx.send(r))).unwrap();
    // The first is still with the router: the second has not started.
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err() && order.lock().unwrap().is_empty());
    go.send(()).unwrap();
    let Report::Open(at) = rx.recv_timeout(Duration::from_secs(10)).unwrap() else { panic!("the second forward opens") };
    assert_eq!(*order.lock().unwrap(), ["first", "second"]);
    assert!(home.lock().unwrap().open.contains_key(&at.port()));
}

/// A router that grants the mapping but no longer has a public address: the renewal fails and
/// doesn't count as confirmed, so the address given out stops being advertised when its time is up.
#[test]
fn a_renewal_without_a_public_address_confirms_nothing() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let mut lease = Lease::open(r, LOCAL).unwrap();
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

/// A forward before this one that is still with the router when the wait is up: the new one fails
/// and asks for nothing, and it isn't done until the old one is, so the next still waits its turn.
#[test]
fn a_replacement_fails_when_the_forward_before_it_doesnt_finish() {
    let (old, before) = mpsc::channel::<()>();
    let (tx, rx) = mpsc::channel();
    let waiting = std::thread::spawn(move || turn(&before, Duration::from_millis(20), &|r| drop(tx.send(r))));
    assert!(matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(Report::Failed(_))));
    assert!(!waiting.is_finished(), "the old forward hasn't finished");
    drop(old);
    assert!(!waiting.join().unwrap());
    // One that finishes in time lets the next go on, with nothing reported.
    let (old, before) = mpsc::channel::<()>();
    drop(old);
    assert!(turn(&before, Duration::from_secs(10), &|_| panic!("nothing to report")));
}

#[test]
fn only_the_router_itself_is_trusted() {
    let answer = b"HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.1:5000/rootDesc.xml\r\n\r\n";
    assert!(trusted_location(answer, Ipv4Addr::new(192, 168, 1, 1)).is_some());
    assert!(trusted_location(answer, Ipv4Addr::new(192, 168, 1, 66)).is_none(), "it names another device");
    let far = b"HTTP/1.1 200 OK\r\nLOCATION: http://81.2.69.160:5000/d.xml\r\n\r\n";
    assert!(trusted_location(far, Ipv4Addr::new(81, 2, 69, 160)).is_none(), "it isn't local");
}
