//! A second way into a running hub, for people a router leads here from other networks
//! ([`Hosting::also_on`](super::Hosting::also_on)).
//!
//! Invariant: once it is shut nobody gets in who came through it and hadn't been let in: not a
//! connection that still has to say hello, not one that waits in the [lobby](super::lobby), and
//! not one the person hosting answers at that moment. Closing the listener alone would be too
//! little, since a connection outlives it. Whoever was let in before stays.

use super::queue::HubIn;
use super::{Arc, AtomicBool, JoinHandle, Ordering, Sender};

/// Why someone who came through a door that is shut by now isn't let in. In words that aren't
/// final to a client that was in before ([`crate::join::final_refusal`]): the person hosting may
/// let other networks in again.
pub(super) const SHUT: &str = "the host stopped letting people on other networks join";

/// Another listener into a running hub. Dropping it shuts it, and waits until its port is free.
pub(crate) struct Door {
    port: u16,
    shutter: Shutter,
    accept_thread: Option<JoinHandle<()>>,
}

impl Door {
    pub(super) fn new(port: u16, shutter: Shutter, accept_thread: JoinHandle<()>) -> Self {
        Self { port, shutter, accept_thread: Some(accept_thread) }
    }

    /// The port it listens on.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// What shuts it from any thread, without waiting for it.
    pub(crate) fn shutter(&self) -> Shutter {
        self.shutter.clone()
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.shutter.shut();
        // Only once its thread has ended is the port free.
        if let Some(t) = self.accept_thread.take() {
            let _ = t.join();
        }
    }
}

/// Shuts a [`Door`].
#[derive(Clone)]
pub(crate) struct Shutter {
    shut: Arc<AtomicBool>,
    hub: Sender<HubIn>,
}

impl Shutter {
    pub(super) fn new(shut: Arc<AtomicBool>, hub: Sender<HubIn>) -> Self {
        Self { shut, hub }
    }

    /// From here on nobody new gets in through it, and it stops listening within moments. Whoever
    /// waits to be let in is turned away as soon as the hub gets to it.
    pub(crate) fn shut(&self) {
        // The flag first: the hub reads it before it lets anyone in, so it holds for what the hub
        // still does before it gets to the message.
        if !self.shut.swap(true, Ordering::SeqCst) {
            let _ = self.hub.send(HubIn::DoorShut);
        }
    }

    #[cfg(test)]
    pub(crate) fn is_shut(&self) -> bool {
        self.shut.load(Ordering::SeqCst)
    }
}

/// The way a connection came in: through a door, which may be shut by now, or (the default)
/// through the hub's own listener, which stays for as long as the hub does.
#[derive(Clone, Default)]
pub(super) struct Way(Option<Arc<AtomicBool>>);

impl Way {
    /// Through the door that `shut` shuts.
    pub(super) fn door(shut: Arc<AtomicBool>) -> Self {
        Self(Some(shut))
    }

    pub(super) fn is_shut(&self) -> bool {
        self.0.as_ref().is_some_and(|shut| shut.load(Ordering::SeqCst))
    }
}
