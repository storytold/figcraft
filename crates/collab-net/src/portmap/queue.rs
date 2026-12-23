//! Whose turn it is with the router. A forward that was stopped may still be removing its mapping
//! on a thread of its own; the removal names only the outside port, so one that lands late takes
//! away whatever was mapped there since. The next forward for the same port waits for it here.
//!
//! Invariants:
//! - The wait outlives whoever started the forward: a session that stopped and one that starts
//!   after it share [`Leaving::shared`], so Stop sharing and sharing again is held to the same
//!   order as off and on within one session.
//! - A forward takes what it waits for on its own thread, so one whose thread can't be started
//!   takes nothing and the next still waits.
//! - Each forward has a place in line ([`Leaving::enter`]) and waits only for those ahead of it:
//!   never for itself (it may be stopped before its thread first runs), and what a later one
//!   left is not its to take.
//! - Quitting waits for all of them ([`Leaving::settle`]) without taking them.
//! - The port a forward may have on a router is kept by its place, not with the stopped ones: one
//!   that a later forward took to wait for has its port to remove all the same.
//! - A local port a router was once asked to lead to counts as led to for as long as the app runs
//!   ([`Leaving::leads_to`]). A stopped forward's mapping may stay for a while, or for good, and
//!   nothing says for certain when it is gone.

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A stopped forward that may still be with the router.
struct Left {
    /// Its place in line.
    place: u64,
    /// The local port it was for.
    port: u16,
    /// Hears when its thread has finished with the router.
    done: Receiver<()>,
}

/// Forwards that were stopped and may still be with the router, and the next place in line; the
/// outside port each may have; and the local ports any of them was for.
#[derive(Default)]
pub(super) struct Leaving(Mutex<(u64, Vec<Left>)>, Mutex<BTreeMap<u64, (Ipv4Addr, u16)>>, Mutex<BTreeSet<u16>>);

impl Leaving {
    /// The one every session this app hosts shares.
    pub(super) fn shared() -> Arc<Self> {
        static ALL: LazyLock<Arc<Leaving>> = LazyLock::new(Arc::default);
        ALL.clone()
    }

    /// A new forward's place in line: behind every one made before it.
    pub(super) fn enter(&self) -> u64 {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.0 += 1;
        all.0
    }

    /// A router is about to be asked to lead people outside to local `port`.
    pub(super) fn lead_to(&self, port: u16) {
        self.2.lock().unwrap_or_else(PoisonError::into_inner).insert(port);
    }

    /// A router may lead people outside to local `port`.
    pub(super) fn leads_to(&self, port: u16) -> bool {
        self.2.lock().unwrap_or_else(PoisonError::into_inner).contains(&port)
    }

    /// The forward at `place`, for `port`, was stopped: `done` hears when it has finished with the
    /// router.
    pub(super) fn add(&self, place: u64, port: u16, done: Receiver<()>) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Those that finished with nobody after them are forgotten here.
        all.1.retain(|l| l.done.try_recv() == Err(TryRecvError::Empty));
        all.1.push(Left { place, port, done });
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

    /// The stopped forwards for `port` ahead of `place`, for the one there to wait for.
    pub(super) fn take(&self, place: u64, port: u16) -> Vec<Receiver<()>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (ahead, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut all.1).into_iter().partition(|l| l.port == port && l.place < place);
        all.1 = rest;
        ahead.into_iter().map(|l| l.done).collect()
    }

    /// Wait until every stopped forward has finished with the router, at most `limit`; whether they
    /// all have. They stay in line meanwhile and the line isn't locked while this waits, so a
    /// forward made now still waits for its own.
    pub(super) fn settle(&self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        loop {
            {
                let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
                all.1.retain(|l| l.done.try_recv() == Err(TryRecvError::Empty));
                if all.1.is_empty() {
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

/// Wait for the forwards `before` this one to finish with the router: a thread's end (its sender
/// dropped) is as good as its word. False when one hasn't within `limit`: asking now, its late
/// removal could take the new mapping away, so `busy` is called and nothing is to be asked for.
/// It returns only once every one before has finished, so whatever comes next still waits for them.
pub(super) fn turn(before: &[Receiver<()>], limit: Duration, busy: impl FnOnce()) -> bool {
    let until = Instant::now() + limit;
    let late = before.iter().any(|b| b.recv_timeout(until.saturating_duration_since(Instant::now())) == Err(RecvTimeoutError::Timeout));
    if late {
        busy();
        for b in before {
            let _ = b.recv();
        }
    }
    !late
}
