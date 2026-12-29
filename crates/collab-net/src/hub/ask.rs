//! A question to the hub thread that somebody waits for, for a limited time only.
//!
//! Invariant: exactly one side takes the question. Either the hub takes it, and then whoever asked
//! waits for what came of it, or whoever asked gives up, and then the hub never acts on it. A
//! plain channel doesn't give that: the question stays queued when its asker gives up, so the hub
//! would let someone in after the person hosting was told that nothing happened.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

/// The hub's end.
pub(crate) struct Question<T> {
    /// One side has it: set once, by whichever is first.
    taken: Arc<AtomicBool>,
    answer: SyncSender<T>,
}

/// The end of whoever asked.
pub(super) struct Asked<T> {
    taken: Arc<AtomicBool>,
    answer: Receiver<T>,
}

/// Why there is no answer. Nothing was done either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unanswered {
    /// The hub didn't get to it in time, and won't act on it any more.
    Late,
    /// The session is over.
    Over,
}

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Late => "the session didn't answer in time, so nothing was done: try again",
            Self::Over => "this session is over",
        })
    }
}

pub(super) fn ask<T>() -> (Question<T>, Asked<T>) {
    let taken = Arc::new(AtomicBool::new(false));
    let (tx, rx) = sync_channel(1);
    (Question { taken: taken.clone(), answer: tx }, Asked { taken, answer: rx })
}

impl<T> Question<T> {
    /// Do `act` and answer with what came of it, unless whoever asked has given up.
    pub(super) fn answer(self, act: impl FnOnce() -> T) {
        if self.taken.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.answer.try_send(act());
    }
}

impl<T> Asked<T> {
    /// Wait `limit` for the hub to take the question. One it has taken by then is waited for: the
    /// hub is acting on it at that moment, and what it does must not go untold.
    pub(super) fn wait(self, limit: Duration) -> Result<T, Unanswered> {
        match self.answer.recv_timeout(limit) {
            Ok(answer) => Ok(answer),
            Err(RecvTimeoutError::Disconnected) => Err(Unanswered::Over),
            Err(RecvTimeoutError::Timeout) if !self.taken.swap(true, Ordering::AcqRel) => Err(Unanswered::Late),
            Err(RecvTimeoutError::Timeout) => self.answer.recv().map_err(|_| Unanswered::Over),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_given_up_on_is_never_acted_on() {
        let (question, asked) = ask::<()>();
        assert_eq!(asked.wait(Duration::from_millis(1)), Err(Unanswered::Late));
        question.answer(|| panic!("nobody waits for this any more"));
    }

    /// The hub took it just in time: whoever asked hears what came of it, however long that takes.
    #[test]
    fn a_question_taken_in_time_is_always_answered() {
        let (question, asked) = ask();
        let (taken, wait) = std::sync::mpsc::channel::<()>();
        let (go, hold) = std::sync::mpsc::channel::<()>();
        let hub = std::thread::spawn(move || {
            question.answer(|| {
                taken.send(()).unwrap();
                let _ = hold.recv();
                7
            });
        });
        wait.recv().unwrap();
        let asker = std::thread::spawn(move || asked.wait(Duration::from_millis(1)));
        std::thread::sleep(Duration::from_millis(50));
        go.send(()).unwrap();
        assert_eq!(asker.join().unwrap(), Ok(7));
        hub.join().unwrap();
    }

    #[test]
    fn a_question_dropped_unanswered_says_the_session_is_over() {
        let (question, asked) = ask::<()>();
        drop(question);
        assert_eq!(asked.wait(Duration::from_secs(10)), Err(Unanswered::Over));
    }
}
