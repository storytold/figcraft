//! Documents kept by the app itself, for a host that has no file path to give: a page that opens
//! FigCraft on one of its own documents, named by a key (`data-document-key` on the canvas in the
//! browser build). The store holds each document's `.figcraft` bytes, as File ▸ Save writes them,
//! under that key.
//!
//! Every [`DocumentStore`] call returns at once with a [`Ticket`]; the result arrives later through
//! [`DocumentStore::poll`], read once per frame, so storing never holds up the window. The browser
//! keeps the documents in IndexedDB (`figcraft-web`).

use std::collections::HashMap;

mod autosave;
#[cfg(test)]
mod autosave_tests;
mod badge;
#[cfg(test)]
mod badge_tests;

pub use autosave::{AutosavePolicy, DocumentAutosave, Ended, Opening, SaveState, Trouble};
pub use badge::{
    Announcer, ConflictAnswer, LastChanges, conflict_question, not_replaced_message, opening_message, save_state_badge, stopped_message,
};

/// The longest key taken (bytes).
const MAX_KEY_BYTES: usize = 1024;
/// The longest document name taken (characters).
const MAX_NAME_CHARS: usize = 255;
/// The name of a document the host doesn't name.
const UNNAMED: &str = "Untitled";

/// The key a document is kept under. Opaque to FigCraft: the host chooses it (one per user and
/// document, say), and only documents under the same key are ever read or replaced.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DocKey(String);

impl DocKey {
    /// `key` as a key: not empty, at most 1 KiB, no control characters.
    pub fn new(key: &str) -> Option<Self> {
        (!key.is_empty() && key.len() <= MAX_KEY_BYTES && !key.chars().any(char::is_control)).then(|| Self(key.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One request to a store; its result comes back from [`DocumentStore::poll`] with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ticket(u64);

/// A store's ticket numbers, each used once.
#[derive(Debug, Default)]
pub struct Tickets(u64);

impl Tickets {
    pub fn issue(&mut self) -> Ticket {
        self.0 += 1;
        Ticket(self.0)
    }
}

/// What a finished request gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreReply {
    /// The document's file, or `None` when nothing is kept under the key.
    Loaded(Option<Vec<u8>>),
    Saved,
}

/// What became of a kept document elsewhere, in another tab for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// It was saved.
    Changed,
    /// It was removed: there is no stored version.
    Removed,
}

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The platform has no storage to offer (storage turned off, for one).
    Unavailable(String),
    QuotaExceeded,
    /// The file is over what the browser build reads ([`crate::browser_can_read`]).
    TooLarge,
    /// The storage is laid out in a way only a newer version knows.
    Newer,
    /// What is kept isn't what this store last read or wrote.
    Conflict(Conflict),
    /// What is kept can't be read as a document.
    Corrupt(String),
    Io(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(why) => write!(f, "no storage available: {why}"),
            Self::QuotaExceeded => f.write_str("the storage is full"),
            Self::TooLarge => f.write_str("the document is too large"),
            Self::Newer => f.write_str("the storage is a newer version's"),
            Self::Conflict(Conflict::Changed) => f.write_str("the kept document was changed elsewhere"),
            Self::Conflict(Conflict::Removed) => f.write_str("the kept document was removed elsewhere"),
            Self::Corrupt(why) => write!(f, "the kept document is damaged: {why}"),
            Self::Io(why) => f.write_str(why),
        }
    }
}

/// Documents kept by key. Non-blocking: every call returns at once; results arrive through `poll`,
/// read once per frame.
pub trait DocumentStore {
    fn load(&mut self, key: &DocKey) -> Ticket;
    /// Replace what is kept under `key` with `bytes` as one change: a reader sees the old file or
    /// the new one, never part of either. Refused ([`StoreError::Conflict`]) when what is kept isn't
    /// what this store last loaded or saved ([`Revisions`]). Saves of one key take effect in order,
    /// and one starts before this returns if it can: the page may be about to go away.
    fn save(&mut self, key: &DocKey, name: &str, bytes: Vec<u8>) -> Ticket;
    fn poll(&mut self) -> Vec<(Ticket, Result<StoreReply, StoreError>)>;
}

/// Which file is kept under a key: a different one there is another tab's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// The document's own, made up when it is first kept and never used again: one kept under the
    /// key of a removed document is another document. `None` in a record another page wrote
    /// without one.
    pub id: Option<String>,
    /// Each save counts one up from what is kept.
    pub revision: u64,
}

/// The highest [`Stamp::revision`]: a store whose numbers are floating point, as the browser's are,
/// can't tell the ones above it apart (2^53 - 1).
const MAX_REVISION: u64 = (1 << 53) - 1;

/// The [`Stamp`] of each document a store last loaded or saved.
#[derive(Debug, Default)]
pub struct Revisions(HashMap<DocKey, Stamp>);

impl Revisions {
    /// `key` was loaded or saved at `kept` (`None`: nothing is kept under it).
    pub fn note(&mut self, key: &DocKey, kept: Option<Stamp>) {
        match kept {
            Some(stamp) => self.0.insert(key.clone(), stamp),
            None => self.0.remove(key),
        };
    }

    /// The stamp a save of `key` writes over `kept`, what is there now, or why it must not. A
    /// document without an id gets `new_id`.
    pub fn next(&self, key: &DocKey, kept: Option<&Stamp>, new_id: impl FnOnce() -> String) -> Result<Stamp, StoreError> {
        if self.0.get(key) == kept {
            let (id, revision) = kept.map_or((None, 0), |k| (k.id.clone(), k.revision));
            if revision >= MAX_REVISION {
                return Err(StoreError::Corrupt(format!("no revision comes after {revision}")));
            }
            return Ok(Stamp { id: Some(id.unwrap_or_else(new_id)), revision: revision + 1 });
        }
        Err(StoreError::Conflict(if kept.is_some() { Conflict::Changed } else { Conflict::Removed }))
    }
}

/// The name a host gives its document (`data-document-name`), as a document name: trimmed, without
/// control characters, at most 255 characters; "Untitled" when there is none left.
pub fn document_name(given: Option<&str>) -> String {
    let name: String = given.unwrap_or_default().chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect();
    match name.trim() {
        "" => UNNAMED.to_string(),
        trimmed => trimmed.to_string(),
    }
}
