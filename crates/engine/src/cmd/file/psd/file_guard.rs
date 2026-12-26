//! Engine-side cancellation and deadline shared by desktop file jobs and PSD commands.
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, TryLockError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::file_access;

#[derive(Clone)]
pub struct FileGuard {
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
}

#[derive(Clone, Copy)]
pub enum Stop {
    Cancelled,
    TimedOut,
}

impl FileGuard {
    pub fn new(limit: Duration) -> Self {
        Self { cancelled: Arc::new(AtomicBool::new(false)), deadline: Instant::now() + limit }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn remaining(&self) -> Result<Duration, Stop> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(Stop::Cancelled);
        }
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() { Err(Stop::TimedOut) } else { Ok(left) }
    }

    pub fn write(&self, path: &Path, bytes: &[u8]) -> crate::Result<()> {
        self.time_left().map_err(|e| crate::EngineError::Other(e.to_string()))?;
        let destination = Destination::shared(path);
        file_access::write_checked(path, bytes, || destination.before_replace(self))
    }

    fn time_left(&self) -> io::Result<Duration> {
        self.remaining().map_err(|_| io::ErrorKind::Interrupted.into())
    }
}

struct Destination {
    path: PathBuf,
    replace: Mutex<()>,
}

impl Destination {
    // Only simultaneous writes need to share a lock. Weak entries retain no file paths.
    fn shared(path: &Path) -> Arc<Self> {
        static WRITERS: Mutex<Vec<Weak<Destination>>> = Mutex::new(Vec::new());
        let mut writers = WRITERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        writers.retain(|writer| writer.strong_count() > 0);
        if let Some(writer) = writers.iter().filter_map(Weak::upgrade).find(|writer| writer.path == path) {
            return writer;
        }
        let writer = Arc::new(Self { path: path.to_owned(), replace: Mutex::new(()) });
        writers.push(Arc::downgrade(&writer));
        writer
    }

    // Staging stays parallel. A retry cannot overtake a rename already in progress.
    // Only the writer waits, and a stalled filesystem must not extend its deadline.
    fn before_replace(&self, job: &FileGuard) -> io::Result<MutexGuard<'_, ()>> {
        loop {
            let permit = match self.replace.try_lock() {
                Ok(permit) => permit,
                Err(TryLockError::Poisoned(error)) => error.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(job.time_left()?.min(Duration::from_millis(25)));
                    continue;
                }
            };
            job.time_left()?;
            return Ok(permit);
        }
    }
}
