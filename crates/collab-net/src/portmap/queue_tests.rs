//! Who waits for whom. No router is asked for anything: a stopped forward here is what it holds.

use std::sync::mpsc::channel;

use super::*;

const PORT: u16 = 47900;
const SHORT: Duration = Duration::from_millis(20);
const LONG: Duration = Duration::from_secs(10);

/// A forward waits only for those ahead of it, for its own port: another port's mapping isn't the
/// one a late removal names, and its own end (it may be stopped before its thread first runs) is
/// nothing to wait for. What it leaves is for the next one.
#[test]
fn a_forward_waits_only_for_those_ahead_of_it_on_its_port() {
    let leaving = Leaving::default();
    let (first, second) = (leaving.enter(), leaving.enter());
    let (_busy, other) = channel::<()>();
    leaving.add(first, PORT + 1, other);
    assert!(leaving.turn(second, PORT, SHORT), "another port");
    let (_own, done) = channel::<()>();
    leaving.add(second, PORT, done);
    assert!(leaving.turn(second, PORT, SHORT), "its own end");
    assert!(leaving.turn(first, PORT, SHORT), "one that came after it");
    assert!(!leaving.turn(leaving.enter(), PORT, SHORT));
}

/// Several forwards wait for the same one, whichever of their threads runs first, and one that gave
/// up hides it from none of them: each goes on only once it has finished.
#[test]
fn everyone_behind_a_forward_waits_for_it() {
    let leaving = Leaving::default();
    let (stuck, done) = channel::<()>();
    leaving.add(leaving.enter(), PORT, done);
    let (second, third) = (leaving.enter(), leaving.enter());
    assert!(!leaving.turn(third, PORT, SHORT), "the later one runs first");
    assert!(!leaving.turn(second, PORT, SHORT), "and the earlier one still waits");
    std::thread::scope(|s| {
        let line = &leaving;
        let waiting = [third, second].map(|place| s.spawn(move || line.turn(place, PORT, LONG)));
        drop(stuck);
        assert!(waiting.into_iter().all(|t| t.join().unwrap()));
    });
}
