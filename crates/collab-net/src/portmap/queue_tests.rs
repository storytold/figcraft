//! Who waits for whom. No router is asked for anything: a forward here is what it holds.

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
    let (_busy, other) = channel::<()>();
    let first = leaving.enter(PORT + 1, other);
    let (_own, done) = channel::<()>();
    let second = leaving.enter(PORT, done);
    leaving.stop(second);
    assert!(leaving.turn(second, PORT, SHORT), "another port, and its own end");
    assert!(leaving.turn(first, PORT, SHORT), "one that came after it");
    let (_last, done) = channel::<()>();
    assert!(!leaving.turn(leaving.enter(PORT, done), PORT, SHORT));
}

/// Several forwards wait for the same one, whichever of their threads runs first, and one that gave
/// up hides it from none of them: each goes on only once it has finished.
#[test]
fn everyone_behind_a_forward_waits_for_it() {
    let leaving = Leaving::default();
    let (stuck, done) = channel::<()>();
    leaving.stop(leaving.enter(PORT, done));
    let ((ends, second), (_last, third)) = (channel::<()>(), channel::<()>());
    let (second, third) = (leaving.enter(PORT, second), leaving.enter(PORT, third));
    assert!(!leaving.turn(third, PORT, SHORT), "the later one runs first");
    assert!(!leaving.turn(second, PORT, SHORT), "and the earlier one still waits");
    std::thread::scope(|s| {
        let line = &leaving;
        // Each finishes once it had its turn.
        let waiting = [(third, None), (second, Some(ends))].map(|(place, ends)| {
            s.spawn(move || {
                let _ends = ends;
                line.turn(place, PORT, LONG)
            })
        });
        drop(stuck);
        assert!(waiting.into_iter().all(|t| t.join().unwrap()));
    });
}

/// A forward holds its port from the moment it is made until it is stopped or has finished, and
/// quitting waits only for those that were stopped.
#[test]
fn a_running_forward_holds_its_port() {
    let leaving = Leaving::default();
    let (ends, done) = channel::<()>();
    let place = leaving.enter(PORT, done);
    assert!(leaving.in_use(PORT) && !leaving.in_use(PORT + 1));
    assert!(leaving.settle(SHORT), "it wasn't stopped");
    leaving.stop(place);
    assert!(!leaving.in_use(PORT) && !leaving.settle(SHORT));
    drop(ends);
    assert!(leaving.settle(LONG));

    let (ends, done) = channel::<()>();
    leaving.enter(PORT, done);
    drop(ends);
    assert!(!leaving.in_use(PORT), "its thread ended");
}
