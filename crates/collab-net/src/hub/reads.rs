//! Cached originals are read from disk here, never on the hub thread. A cache miss can read and
//! verify an image of up to `figcraft_assets::MAX_ASSET_BYTES`, and the hub thread carries every
//! connection's edits and answers, so one slow disk would stall the whole session. A few reader
//! threads with a bounded queue cap how many reads (and their buffers) are in flight at once.

use std::net::TcpStream;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use figcraft_collab::message::ServerMsg;

use super::conn::encode;
use super::queue::{Charges, Line};
use crate::net::shutdown;

type Job = Box<dyn FnOnce() + Send>;

/// Disk reads running at once.
const WORKERS: usize = 2;
/// Reads waiting for a reader; past it, requests are answered "busy" and the client retries.
const QUEUE: usize = 32;

/// A fixed set of reader threads behind a bounded queue.
pub(super) struct Readers {
    tx: SyncSender<Job>,
}

impl Readers {
    /// `None` when no reader thread could start.
    pub(super) fn new(workers: usize, queue: usize) -> Option<Self> {
        let (tx, rx) = sync_channel::<Job>(queue);
        let rx = Arc::new(Mutex::new(rx));
        let started = (0..workers)
            .filter(|_| {
                let rx = rx.clone();
                std::thread::Builder::new().name("image-read".into()).spawn(move || work(&rx)).is_ok()
            })
            .count();
        (started > 0).then_some(Self { tx })
    }

    /// Run `job` on a reader; false (and `job` dropped) when the queue is full.
    pub(super) fn submit(&self, job: Job) -> bool {
        self.tx.try_send(job).is_ok()
    }
}

fn work(rx: &Mutex<Receiver<Job>>) {
    loop {
        let job = rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else { break };
        job();
    }
}

/// Run `job` on the hub's shared readers; false when they are saturated.
pub(super) fn submit(job: Job) -> bool {
    static READERS: OnceLock<Option<Readers>> = OnceLock::new();
    READERS.get_or_init(|| Readers::new(WORKERS, QUEUE)).as_ref().is_some_and(|r| r.submit(job))
}

/// A connection's way out, usable off the hub thread. A connection whose queue can't take the
/// answer is cut, as the hub does with one that can't keep up.
#[derive(Clone)]
pub(super) struct Reply {
    out: Line,
    sock: Option<Arc<TcpStream>>,
}

impl Reply {
    pub(super) fn new(out: &Line, sock: &TcpStream) -> Self {
        Self { out: out.clone(), sock: sock.try_clone().ok().map(Arc::new) }
    }

    pub(super) fn send(&self, msg: &ServerMsg) {
        let sent = encode(msg, self.out.assets).is_some_and(|b| self.out.push(&b, &mut Charges::default(), false).is_ok());
        if !sent && let Some(sock) = &self.sock {
            shutdown(sock);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn reads_run_off_the_caller_and_a_full_queue_refuses_instead_of_blocking() {
        let readers = Readers::new(1, 2).unwrap();
        let (release, held) = channel::<()>();
        let (started, running) = channel::<()>();
        assert!(readers.submit(Box::new(move || {
            started.send(()).unwrap();
            held.recv().unwrap();
        })));
        running.recv_timeout(Duration::from_secs(10)).unwrap();
        // The one reader is busy: two reads wait, the third is refused at once.
        let (done, finished) = channel::<u8>();
        for n in 0..2 {
            let done = done.clone();
            assert!(readers.submit(Box::new(move || done.send(n).unwrap())));
        }
        assert!(!readers.submit(Box::new(|| {})));
        release.send(()).unwrap();
        let mut got = [finished.recv_timeout(Duration::from_secs(10)).unwrap(), finished.recv_timeout(Duration::from_secs(10)).unwrap()];
        got.sort_unstable();
        assert_eq!(got, [0, 1]);
    }
}
