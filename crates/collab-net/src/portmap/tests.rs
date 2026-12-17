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
/// leases, and the mappings made (outside port to lease seconds).
#[derive(Default)]
struct Home {
    ip: String,
    taken: Vec<u16>,
    permanent_only: bool,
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
        home.open.remove(&port);
        return (200, String::new());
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
    (200, String::new())
}

/// Opens a forward on `router`; what it reported first.
fn forward(router: Router) -> (Forward, Result<SocketAddrV4, String>) {
    let (tx, rx) = mpsc::channel();
    let f = Forward::with(LOCAL, move || Ok(router), move |r| tx.send(r).unwrap()).unwrap();
    (f, rx.recv_timeout(Duration::from_secs(10)).unwrap())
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
    let find = move || {
        let _ = wait.recv();
        Ok(r)
    };
    let f = Forward::with(LOCAL, find, move |r| tx.send(r).unwrap()).unwrap();
    drop(f);
    go.send(()).unwrap();
    // The thread's end drops its reporter.
    assert!(rx.recv().is_err());
    assert!(home.lock().unwrap().open.is_empty());
}

#[test]
fn only_the_router_itself_is_trusted() {
    let answer = b"HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.1:5000/rootDesc.xml\r\n\r\n";
    assert!(trusted_location(answer, Ipv4Addr::new(192, 168, 1, 1)).is_some());
    assert!(trusted_location(answer, Ipv4Addr::new(192, 168, 1, 66)).is_none(), "it names another device");
    let far = b"HTTP/1.1 200 OK\r\nLOCATION: http://81.2.69.160:5000/d.xml\r\n\r\n";
    assert!(trusted_location(far, Ipv4Addr::new(81, 2, 69, 160)).is_none(), "it isn't local");
}
