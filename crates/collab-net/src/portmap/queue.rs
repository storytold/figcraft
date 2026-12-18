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

use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Forwards that were stopped and may still be with the router: the local port each was for, and
/// what hears when its thread has finished there.
#[derive(Default)]
pub(super) struct Leaving(Mutex<Vec<(u16, Receiver<()>)>>);

impl Leaving {
    /// The one every session this app hosts shares.
    pub(super) fn shared() -> Arc<Self> {
        static ALL: LazyLock<Arc<Leaving>> = LazyLock::new(Arc::default);
        ALL.clone()
    }

    /// A forward for `port` was stopped: `done` hears when it has finished with the router.
    pub(super) fn add(&self, port: u16, done: Receiver<()>) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Those that finished with nobody after them are forgotten here.
        all.retain(|(_, d)| d.try_recv() == Err(TryRecvError::Empty));
        all.push((port, done));
    }

    /// The stopped forwards for `port`, for the next one to wait for.
    pub(super) fn take(&self, port: u16) -> Vec<Receiver<()>> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *all).into_iter().partition(|(p, _)| *p == port);
        *all = rest;
        mine.into_iter().map(|(_, done)| done).collect()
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
