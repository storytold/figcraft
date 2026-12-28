//! What quitting leaves on the router. The router is a fake one: no real router is asked for anything.

use std::sync::mpsc;

use super::tests::{Home, LOCAL, PUBLIC, router};
use super::*;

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
    assert!(!leaving.turn(leaving.enter(), LOCAL.port(), Duration::from_millis(20)));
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
