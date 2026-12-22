//! A port held open on a fake router for a session that [`NetLink`](crate::NetLink) hosts: what
//! quitting leaves on the router. The sessions
//! listen on this computer only, and no real router is asked for anything.

use std::sync::mpsc;

use figcraft_doc::Document;
use figcraft_engine::live::{Bind, Event, HostOptions, LiveLink, NO_SESSION};

use super::tests::{Home, LOCAL, PUBLIC, router};
use super::*;
use crate::NetLink;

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
