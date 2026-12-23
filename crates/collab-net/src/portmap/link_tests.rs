//! A port held open on a fake router for a session that [`NetLink`](crate::NetLink) hosts: what
//! quitting leaves on the router, and the addresses invites name while it is open. The sessions
//! listen on this computer only, and no real router is asked for anything.

use std::sync::mpsc;

use figcraft_doc::Document;
use figcraft_engine::live::{Access, Bind, Event, HostOptions, LiveLink, NO_SESSION, WayIn};

use super::tests::{Home, LOCAL, PUBLIC, router};
use super::*;
use crate::{Invite, NetLink};

const SESSION: u64 = 7;

/// A link that hosts [`SESSION`] privately, whose port `r` holds open.
fn open_through(r: Router) -> NetLink {
    let mut link = NetLink::new(Arc::new(|| {}));
    let mut doc = Document::new("Shared file");
    doc.repair();
    let doc = Arc::new(doc);
    let o = HostOptions { port: None, bind: Bind::Local, name: "Hana".into(), doc, short: false, view: false, comment: false, private: true };
    link.host(SESSION, o).unwrap();
    let host = link.host_handle_mut(SESSION).unwrap();
    let tell = host.reporter(1);
    let (tx, rx) = mpsc::channel();
    let report = move |r: Report| {
        let _ = tx.send(matches!(r, Report::Open { .. }));
        tell(r);
    };
    host.opened_by(Forward::with(LOCAL, Leaving::shared(), move |_| Ok(r), report).unwrap());
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(true), "the port opens");
    link
}

/// The process ends as soon as the link is gone, so the port must be closed by then, however long
/// the router thinks before it says whose the port is. Also for a port that was turned off just
/// before: its forward is no session's any more, and still has the port to close.
#[test]
fn quitting_closes_the_port_on_a_slow_router() {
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
    leaving.add(leaving.enter(), LOCAL.port(), done);
    assert!(!leaving.settle(Duration::from_millis(20)));
    drop(stuck);
    assert!(leaving.settle(Duration::from_secs(10)));

    let (_stuck, done) = mpsc::channel::<()>();
    leaving.add(leaving.enter(), LOCAL.port(), done);
    assert!(!leaving.settle(Duration::from_millis(20)));
    assert_eq!(leaving.take(leaving.enter(), LOCAL.port()).len(), 1);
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

/// A private session is over, and its router was asked for a port, which may stay open for a while
/// or for good. A share for the local network that comes after it takes another port, or says why
/// it can't have that one: behind it, it would be open to the internet unasked. The fake router
/// leads to [`LOCAL`]'s port, the one such a share tries first.
#[test]
fn a_local_network_share_never_takes_a_port_the_router_was_asked_for() {
    let (r, _home) = router(Home { ip: PUBLIC.into(), keeps: true, ..Home::default() });
    let mut link = open_through(r);
    link.leave(SESSION);
    let mut doc = Document::new("Another file");
    doc.repair();
    let doc = Arc::new(doc);
    let mut port_of = |session, port, bind| {
        let o = HostOptions { port, bind, name: "Hana".into(), doc: doc.clone(), short: true, view: false, comment: false, private: false };
        let made = link.host(session, o).map(|_| link.host_handle(session).unwrap().addr().port());
        link.leave(session);
        made
    };
    let network = Bind::Addr(Ipv4Addr::UNSPECIFIED.into());
    assert_ne!(port_of(8, None, network).unwrap(), LOCAL.port());
    assert!(port_of(9, Some(LOCAL.port()), network).unwrap_err().contains("internet"));
    // The router leads nobody to this computer's own address.
    assert!(!port_of(10, Some(LOCAL.port()), Bind::Local).is_err_and(|e| e.contains("internet")));
}

/// What a crash or a restart leaves on the router isn't known to the next start: so a private
/// session and a share for the local network don't try the same port first.
#[test]
fn a_private_session_and_a_local_network_share_try_different_ports() {
    let first = |private| {
        let mut link = NetLink::new(Arc::new(|| {}));
        let mut doc = Document::new("Shared file");
        doc.repair();
        let doc = Arc::new(doc);
        // When something else holds the usual port, this gets any free one.
        let o = HostOptions { port: None, bind: Bind::Local, name: "Hana".into(), doc, short: false, view: false, comment: false, private };
        link.host(SESSION, o).unwrap();
        link.host_handle(SESSION).unwrap().addr().port()
    };
    assert_ne!(first(true), first(false));
}
