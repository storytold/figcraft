//! Whose turn it is with the router. A forward that runs renews its mapping, and one that was
//! stopped may still be removing it, each on a thread of its own; the removal names only the outside
//! port, so one that lands late takes away whatever was mapped there since. The next forward for the
//! same port waits here for the one before it.
//!
//! Invariants:
//! - The wait outlives whoever started the forward: a session that stopped and one that starts
//!   after it share [`Leaving::shared`], so Stop sharing and sharing again is held to the same
//!   order as off and on within one session.
//! - A forward is in line from the moment it is made, before its thread runs, until that has
//!   finished, stopped or not, whoever waits for it and whether they gave up ([`Leaving::turn`]): the
//!   order in which the threads of later ones run can't hide it from any of them.
//! - Each forward has a place in line ([`Leaving::enter`]) and waits only for those ahead of it:
//!   never for itself (it may be stopped before its thread first runs), nor for a later one.
//! - Quitting waits for all that were stopped ([`Leaving::settle`]).
//! - The port a forward may have on a router is kept by its place, not with those in line: one
//!   whose thread ended before it was done has its port open all the same.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A forward that may still be with the router.
struct Queued {
    /// Its place in line.
    place: u64,
    /// The local port it was for.
    port: u16,
    /// Hears when its thread has finished with the router.
    done: Receiver<()>,
    /// It was told to finish.
    stopped: bool,
}

impl Queued {
    /// It hasn't finished with the router. A thread's end (its sender dropped) is as good as its word.
    fn busy(&self) -> bool {
        self.done.try_recv() == Err(TryRecvError::Empty)
    }
}

/// Forwards that may still be with the router, and the last place given out.
#[derive(Default)]
pub(super) struct Leaving(Mutex<(u64, Vec<Queued>)>, Mutex<BTreeMap<u64, (Ipv4Addr, u16)>>);

impl Leaving {
    /// The one every session this app hosts shares.
    pub(super) fn shared() -> Arc<Self> {
        static ALL: LazyLock<Arc<Leaving>> = LazyLock::new(Arc::default);
        ALL.clone()
    }

    /// Puts a new forward for `port` in line, behind every one made before it: its place. `done` hears
    /// when it has finished with the router.
    pub(super) fn enter(&self, port: u16, done: Receiver<()>) -> u64 {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Those that finished with nobody after them are forgotten here.
        all.1.retain(Queued::busy);
        all.0 += 1;
        let place = all.0;
        all.1.push(Queued { place, port, done, stopped: false });
        place
    }

    /// The forward at `place` was told to finish.
    pub(super) fn stop(&self, place: u64) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.1.iter_mut().filter(|q| q.place == place).for_each(|q| q.stopped = true);
    }

    /// Whether a forward for `port` is with the router and wasn't told to finish.
    pub(super) fn in_use(&self, port: u16) -> bool {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.1.iter().any(|q| q.port == port && !q.stopped && q.busy())
    }

    /// The forward at `place` is about to ask `router` for outside `port`, and no longer has the one
    /// it asked for before: from here on the router may have it open.
    pub(super) fn may_have(&self, place: u64, router: Ipv4Addr, port: u16) {
        self.1.lock().unwrap_or_else(PoisonError::into_inner).insert(place, (router, port));
    }

    /// The forward at `place` has finished with the router, and has told of a port that stays.
    pub(super) fn has_none(&self, place: u64) {
        self.1.lock().unwrap_or_else(PoisonError::into_inner).remove(&place);
    }

    /// The router and outside port of every forward that hasn't finished with one it asked for.
    pub(super) fn may_be_open(&self) -> Vec<(Ipv4Addr, u16)> {
        self.1.lock().unwrap_or_else(PoisonError::into_inner).values().copied().collect()
    }

    /// Wait until it is the turn of the forward at `place`, for `port`: every one ahead of it for that
    /// port, stopped or not, has finished with the router. False when that didn't come within `limit`: asking
    /// now, a late removal could take the new mapping away, so nothing is to be asked for.
    pub(super) fn turn(&self, place: u64, port: u16, limit: Duration) -> bool {
        self.wait(limit, |q| q.port == port && q.place < place)
    }

    /// Wait until every stopped forward has finished with the router, at most `limit`; whether they
    /// all have.
    pub(super) fn settle(&self, limit: Duration) -> bool {
        self.wait(limit, |q| q.stopped)
    }

    /// Wait until none of the forwards that `ahead` picks is still with the router, at most
    /// `limit`; whether that came. They stay in line meanwhile, and the line isn't locked while this
    /// waits, so any number can wait for the same one.
    fn wait(&self, limit: Duration, ahead: impl Fn(&Queued) -> bool) -> bool {
        let until = Instant::now() + limit;
        loop {
            {
                let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
                all.1.retain(Queued::busy);
                if !all.1.iter().any(&ahead) {
                    return true;
                }
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
