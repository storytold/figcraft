//! A port held open on a fake router for a session that [`NetLink`](crate::NetLink) hosts: what
//! quitting leaves on the router, and the addresses invites name while it is open. The sessions
//! listen on this computer only, and no real router is asked for anything.

use std::sync::mpsc;

use figcraft_doc::Document;
use figcraft_engine::live::{Access, Bind, Event, HostOptions, LiveLink, NO_SESSION, WayIn};

use super::tests::{Home, LOCAL, Odd, PUBLIC, fault, router};
use super::*;
use crate::{Invite, NetLink};

const SESSION: u64 = 7;

/// Held by each test here that opens a port through a link: they share the line of one app
/// ([`Leaving::shared`]) and its ports. Quitting waits for all of the line and tells of every port
/// in it, so side by side one test would hear of another's, which is still open. In an app every
/// session quits together.
fn one_app() -> std::sync::MutexGuard<'static, ()> {
    static APP: Mutex<()> = Mutex::new(());
    APP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where the fake router is told to lead people: the same port, at the address it knows this
/// computer by. (The session listens on this computer only.)
fn as_seen(at: SocketAddrV4) -> SocketAddrV4 {
    SocketAddrV4::new(*LOCAL.ip(), at.port())
}

/// A link that hosts [`SESSION`] privately, whose port `r` holds open.
fn open_through(r: Router) -> NetLink {
    open_renewing(r, LIFETIME / 2)
}

/// The same, asking `r` again every `renew`.
fn open_renewing(r: Router, renew: Duration) -> NetLink {
    let mut link = NetLink::new(Arc::new(|| {}));
    let mut doc = Document::new("Shared file");
    doc.repair();
    let doc = Arc::new(doc);
    let o = HostOptions { port: None, bind: Bind::Local, name: "Hana".into(), doc, short: false, view: false, comment: false, private: true };
    link.host(SESSION, o).unwrap();
    let host = link.host_handle_mut(SESSION).unwrap();
    let (tx, rx) = mpsc::channel();
    let forward = |at, tell: Box<dyn Fn(Report) + Send>| {
        let tell = move |r| {
            let _ = tx.send(matches!(r, Report::Open { .. }));
            tell(r);
        };
        Forward::renewing(as_seen(at), Leaving::shared(), move |_| Ok(r), tell, renew)
    };
    host.let_in(Ipv4Addr::LOCALHOST, forward).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(true), "the port opens");
    link
}

/// The process ends as soon as the link is gone, so the port must be closed by then, however long
/// the router thinks before it says whose the port is. Also for a port that was turned off just
/// before: its forward is no session's any more, and still has the port to close.
#[test]
fn quitting_closes_the_port_on_a_slow_router() {
    let _app = one_app();
    for turned_off_first in [false, true] {
        let (r, home) = router(Home { ip: PUBLIC.into(), slow_lookup: Duration::from_millis(1200), ..Home::default() });
        let mut link = open_through(r);
        assert!(!home.lock().unwrap().open.is_empty());
        if turned_off_first {
            link.outside(SESSION, false).unwrap();
        }
        drop(link);
        assert!(home.lock().unwrap().open.is_empty(), "turned off first: {turned_off_first}");
    }
}

/// The router refuses as the app quits: it is told after the sessions are over, for the next start.
#[test]
fn a_port_the_router_keeps_as_the_app_quits_is_told() {
    let _app = one_app();
    let (r, _home) = router(Home { ip: PUBLIC.into(), keeps: true, ..Home::default() });
    let mut link = open_through(r);
    link.finish();
    let told = link.poll().into_iter().filter(|(id, e)| *id == NO_SESSION && matches!(e, Event::OutsideKept { .. }));
    assert_eq!(told.count(), 1);
}

/// Quitting has an end, whatever the router does, and what it stopped waiting for keeps its place:
/// a forward made after it still waits its turn.
#[test]
fn quitting_doesnt_wait_for_ever() {
    let leaving = Leaving::default();
    let (stuck, done) = mpsc::channel::<()>();
    leaving.stop(leaving.enter(LOCAL.port(), done));
    assert!(!leaving.settle(Duration::from_millis(20)));
    drop(stuck);
    assert!(leaving.settle(Duration::from_secs(10)));

    let (_stuck, done) = mpsc::channel::<()>();
    leaving.stop(leaving.enter(LOCAL.port(), done));
    assert!(!leaving.settle(Duration::from_millis(20)));
    let (_next, done) = mpsc::channel::<()>();
    assert!(!leaving.turn(leaving.enter(LOCAL.port(), done), LOCAL.port(), Duration::from_millis(20)));
}

/// Two forwards for one port, and nobody stopped the first: the second asks the router for nothing
/// while the first holds the port there, and has its turn once that one was stopped and is done.
#[test]
fn a_second_forward_waits_for_one_that_still_runs() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let leaving = Arc::<Leaving>::default();
    let start = |r: Router| {
        let (tx, rx) = mpsc::channel();
        (Forward::with(LOCAL, leaving.clone(), move |_| Ok(r), move |r| drop(tx.send(r))).unwrap(), rx)
    };
    let (first, opened) = start(r.clone());
    assert!(matches!(opened.recv_timeout(Duration::from_secs(10)), Ok(Report::Open { .. })));
    let (_second, waits) = start(r);
    assert!(waits.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(home.lock().unwrap().asked, 1, "only the first asked");
    drop(first);
    let Ok(Report::Open { at, .. }) = waits.recv_timeout(Duration::from_secs(10)) else { panic!("the second forward opens") };
    assert_eq!(at.port(), LOCAL.port(), "the first has closed it");
}

/// Two sessions on two addresses of this computer could listen on the same port, and the second's
/// forward would wait for the first's in vain: a session's door takes a port no forward has.
#[test]
fn a_door_takes_no_port_another_forward_has() {
    let _app = one_app();
    // The one it would take otherwise: nothing listens there now.
    let free = |port: &u16| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, *port)).is_ok();
    let taken = PORTS.into_iter().find(free).unwrap();
    let (busy, done) = mpsc::channel::<()>();
    let place = Leaving::shared().enter(taken, done);
    let (r, _home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let link = open_through(r);
    let door = link.host_handle(SESSION).unwrap().door().unwrap();
    assert!(PORTS.contains(&door) && door != taken);
    // Finished, or the link would wait for it as it is dropped.
    drop(busy);
    Leaving::shared().stop(place);
}

/// Whatever ends a forward's thread while its port is open, here what hears of it: the port is given
/// back all the same.
#[test]
fn a_port_whose_forward_failed_is_told() {
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let at = r.control.host.to_string();
    let leaving = Arc::<Leaving>::default();
    let (tx, rx) = mpsc::channel();
    let hears = move |_| {
        let _ = tx.send(());
        panic!("whoever hears of it fails");
    };
    let failed = Forward::with(LOCAL, leaving.clone(), move |_| Ok(r), hears).unwrap();
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(failed);
    let told: Vec<_> = unfinished(&leaving, Duration::from_secs(10)).into_iter().map(|k| (k.router, k.port)).collect();
    assert_eq!(told, [(at, LOCAL.port())]);
    assert_eq!(home.lock().unwrap().open.len(), 1, "it is open");
}

/// The router still thinks when the wait ends: the port may stay open after the process, so it is
/// given back for the next start, also when a later forward is the one waiting for it. Nothing is
/// given back once the port is closed.
#[test]
fn a_port_the_router_says_nothing_about_as_the_app_quits_is_told() {
    let (r, home) = router(Home { ip: PUBLIC.into(), slow_lookup: Duration::from_millis(1500), ..Home::default() });
    let at = r.control.host.to_string();
    let leaving = Arc::<Leaving>::default();
    let (tx, rx) = mpsc::channel();
    let first = Forward::with(LOCAL, leaving.clone(), move |_| Ok(r), move |r| drop(tx.send(r))).unwrap();
    let Ok(Report::Open { at: outside, .. }) = rx.recv_timeout(Duration::from_secs(10)) else { panic!("the port opens") };
    drop(first);
    let second = Forward::with(LOCAL, leaving.clone(), |_| Err("not asked".into()), |_| ()).unwrap();
    drop(second);

    let told: Vec<_> = unfinished(&leaving, Duration::from_millis(50)).into_iter().map(|k| (k.router, k.port)).collect();
    assert_eq!(told, [(at, outside.port())]);
    assert!(unfinished(&leaving, Duration::from_secs(10)).is_empty() && home.lock().unwrap().open.is_empty());
}

/// While the port is open an invite names the address outside, and beside it this computer's own,
/// for someone on the same network: many home routers don't lead them back in from outside.
#[test]
fn an_invite_keeps_a_way_in_for_people_on_the_same_network() {
    let _app = one_app();
    let (r, _home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let mut link = open_through(r);
    let own = link.host_handle(SESSION).unwrap().addr().to_string();
    let made = link.invite(SESSION, Access::View).unwrap();
    let near = made.near.clone().unwrap();
    assert!(made.way.url.contains(PUBLIC) && near.url.contains(&own) && !near.url.contains(PUBLIC));
    let read = |w: &WayIn| Invite::parse(&w.link).unwrap();
    assert_eq!((read(&made.way).token, read(&made.way).server.cert), (read(&near).token, read(&near).server.cert), "one invite, two ways");

    link.outside(SESSION, false).unwrap();
    assert!(link.readdress(SESSION, &made.way.link) == Some((near, None)), "closed: only its own address is left");
}

/// The router lost the mapping and won't make it again, and then takes its time over what is left to
/// ask it. An invite made meanwhile no longer names the address outside. The door's port is given up
/// only once the router is done with.
#[test]
fn an_invite_names_no_dead_address_while_the_router_is_slow() {
    let _app = one_app();
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let mut link = open_renewing(r, Duration::from_millis(50));
    assert!(link.invite(SESSION, Access::View).unwrap().way.url.contains(PUBLIC));
    {
        let mut home = home.lock().unwrap();
        home.open.clear();
        home.odd = Some(Odd { action: "AddPortMapping", body: Some(fault(606)), acts: false });
        home.slow_lookup = Duration::from_millis(1000);
    }
    let wait = |link: &mut NetLink, what: fn(&Event) -> bool| {
        let start = Instant::now();
        loop {
            let news: Vec<Event> = link.poll().into_iter().map(|(_, e)| e).collect();
            if news.iter().any(what) {
                return news;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "no news");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let failed = |e: &Event| matches!(e, Event::Outside { result: Err(_), .. });
    let news = wait(&mut link, |e| matches!(e, Event::OutsideLost { .. }));
    let made = link.invite(SESSION, Access::View).unwrap();
    assert!(!made.way.url.contains(PUBLIC) && made.near.is_none());
    assert!(!news.iter().any(failed) && link.host_handle(SESSION).unwrap().door().is_some(), "the router is still asked");
    wait(&mut link, failed);
    assert_eq!(link.host_handle(SESSION).unwrap().door(), None);
}

/// A session on `bind`: the port it listens on, or why it got none.
fn share(port: Option<u16>, bind: Bind, private: bool) -> Result<u16, String> {
    let mut link = NetLink::new(Arc::new(|| {}));
    let mut doc = Document::new("Another file");
    doc.repair();
    let doc = Arc::new(doc);
    let o = HostOptions { port, bind, name: "Hana".into(), doc, short: !private, view: false, comment: false, private };
    link.host(SESSION, o)?;
    let host = link.host_handle(SESSION).unwrap();
    assert_eq!(host.door(), None, "nobody asked for other networks");
    Ok(host.addr().port())
}

/// This session or one before it, another window, or this app before a crash, had a router open a
/// port, and the router keeps it, or is slow to close it. A new session made with no word of that
/// never ends up behind it, private or not: it would be open to the internet unasked.
#[test]
fn a_new_session_is_never_behind_a_port_left_open() {
    let _app = one_app();
    let network = Bind::Addr(Ipv4Addr::UNSPECIFIED.into());
    let (r, home) = router(Home { ip: PUBLIC.into(), keeps: true, ..Home::default() });
    let mut link = open_through(r);
    link.leave(SESSION);
    let left: u16 = home.lock().unwrap().open.values().next().unwrap().parse().unwrap();
    for private in [false, true] {
        assert!(share(Some(left), network, private).unwrap_err().contains("other networks"));
        assert!(PORTS.into_iter().all(|p| share(Some(p), network, private).is_err()));
        assert!(!PORTS.contains(&share(None, network, private).unwrap()));
        // The router leads nobody to this computer's own address.
        assert!(!share(Some(left), Bind::Local, private).is_err_and(|e| e.contains("other networks")));
    }
    link.finish();
    assert!(!home.lock().unwrap().open.is_empty(), "the router kept it");
}

/// The other half: the router is asked only for ports no session listens on otherwise, and a
/// session listens there only while its host lets other networks in and the router does too.
#[test]
fn a_session_listens_for_other_networks_only_while_they_are_let_in() {
    let _app = one_app();
    let (r, home) = router(Home { ip: PUBLIC.into(), ..Home::default() });
    let mut link = open_through(r);
    let host = link.host_handle(SESSION).unwrap();
    let door = host.door().expect("the port is open");
    assert!(PORTS.contains(&door) && door != host.addr().port());
    assert!(home.lock().unwrap().open.values().eq([&door.to_string()]));
    link.outside(SESSION, false).unwrap();
    assert_eq!(link.host_handle(SESSION).unwrap().door(), None);

    // The router says no: an earlier mapping may lead there all the same.
    let (r, _home) = router(Home { ip: "10.0.0.2".into(), ..Home::default() });
    let (tx, rx) = mpsc::channel();
    let host = link.host_handle_mut(SESSION).unwrap();
    let forward = |at, tell: Box<dyn Fn(Report) + Send>| {
        Forward::with(
            as_seen(at),
            Leaving::shared(),
            move |_| Ok(r),
            move |r| {
                let failed = matches!(r, Report::Failed(_));
                tell(r);
                let _ = tx.send(failed);
            },
        )
    };
    host.let_in(Ipv4Addr::LOCALHOST, forward).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(true));
    assert_eq!(host.door(), None);
}
