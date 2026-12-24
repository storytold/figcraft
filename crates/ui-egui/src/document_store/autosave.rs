//! Autosave of a document kept in a [`DocumentStore`]: it opens the document kept under its key
//! (or a new one when none is), and saves the whole document after every change, by
//! [`AutosavePolicy`]'s timing.

use std::borrow::Cow;
use std::sync::Arc;

use base64::Engine as _;
use figcraft_engine::cmd::file::FileSnapshot;
use figcraft_engine::doc::Document;
use figcraft_engine::{DocState, EngineError, Session, branches};
use figcraft_format::{Branch, BranchState, Version};
use serde_json::{Value, json};

use super::{Conflict, DocKey, DocumentStore, StoreError, StoreReply, Ticket};

/// A save starts this long after the last change (seconds)…
pub const SAVE_AFTER_IDLE_SECS: f64 = 1.0;
/// …or this long after the first unsaved change, whichever comes first (seconds).
pub const SAVE_AT_LEAST_EVERY_SECS: f64 = 10.0;
/// A failed save is tried again after this long, doubled after each failure in a row…
const FIRST_RETRY_SECS: f64 = 1.0;
/// …up to this long (seconds).
const LONGEST_RETRY_SECS: f64 = 30.0;

/// Where saving stands, as the page shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveState {
    /// Every change is in the store.
    Saved,
    /// Changes are waiting for their save, or being saved.
    Saving,
    /// The last save failed: the changes are kept and tried again.
    Failing(Trouble),
    /// The kept document was changed or removed elsewhere. Nothing more is saved, over it or anywhere.
    Conflict(Conflict),
}

/// Why saving fails for now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trouble {
    #[default]
    Other,
    StorageFull,
    TooLarge,
    /// Opening the document's file again would leave some of it out: it is over what is read of one.
    TooMuchContent,
    NewerVersion,
}

/// How a save ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Stored,
    Failed(Trouble),
    Conflict(Conflict),
}

impl Ended {
    fn of(reply: &Result<StoreReply, StoreError>) -> Self {
        match reply {
            Ok(StoreReply::Saved) => Self::Stored,
            Err(StoreError::Conflict(what)) => Self::Conflict(*what),
            Err(StoreError::QuotaExceeded) => Self::Failed(Trouble::StorageFull),
            Err(StoreError::TooLarge) => Self::Failed(Trouble::TooLarge),
            Err(StoreError::Newer) => Self::Failed(Trouble::NewerVersion),
            _ => Self::Failed(Trouble::Other),
        }
    }
}

/// Unsaved changes: when the first came and when the last did (seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Changes {
    first: f64,
    last: f64,
}

impl Changes {
    fn with(self, other: Option<Changes>) -> Changes {
        other.map_or(self, |o| Changes { first: self.first.min(o.first), last: self.last.max(o.last) })
    }
}

/// When to save, on a clock the caller gives (seconds, monotonic). Pure timing: it never sees the
/// document or the store. One save comes due at a time; changes made while one runs wait for the next;
/// a failed save puts its changes back and the next try waits longer after each failure in a row
/// ([`retry_delay`]). After a conflict nothing is due any more.
#[derive(Debug, Default)]
pub struct AutosavePolicy {
    unsaved: Option<Changes>,
    /// The save running, with the changes it covers.
    saving: Option<Changes>,
    failures: u32,
    trouble: Trouble,
    retry_at: f64,
    conflict: Option<Conflict>,
    /// The next save starts as soon as it can, without the waits above.
    asked: bool,
}

impl AutosavePolicy {
    /// The document changed at `now`.
    pub fn changed(&mut self, now: f64) {
        self.unsaved = Some(Changes { first: now, last: now }.with(self.unsaved));
    }

    /// Save what is unsaved as soon as no other save runs: the user asked, or is leaving.
    pub fn save_now(&mut self) {
        self.asked = true;
    }

    /// Whether a save should start at `now`.
    pub fn due(&self, now: f64) -> bool {
        match (self.unsaved, self.saving) {
            _ if self.conflict.is_some() => false,
            (Some(_), None) if self.asked => true,
            (Some(_), None) if self.failures > 0 => now >= self.retry_at,
            (Some(c), None) => now >= c.last + SAVE_AFTER_IDLE_SECS || now >= c.first + SAVE_AT_LEAST_EVERY_SECS,
            _ => false,
        }
    }

    /// A save started at `now`: it covers every change so far, those of a save it overtakes too.
    pub fn started(&mut self, now: f64) {
        self.saving = Some(self.unsaved.take().unwrap_or(Changes { first: now, last: now }).with(self.saving));
        self.asked = false;
    }

    /// The save running ended at `now`. One that didn't store its file keeps its changes unsaved.
    pub fn finished(&mut self, now: f64, how: Ended) {
        let Some(covered) = self.saving.take() else { return };
        if how == Ended::Stored {
            self.failures = 0;
            // Nothing is left to hurry: a later change waits as usual.
            self.asked &= self.unsaved.is_some();
            return;
        }
        self.unsaved = Some(covered.with(self.unsaved));
        match how {
            Ended::Failed(trouble) => {
                self.failures = self.failures.saturating_add(1);
                self.trouble = trouble;
                self.retry_at = now + retry_delay(self.failures);
            }
            Ended::Conflict(what) => self.conflict = Some(what),
            Ended::Stored => {}
        }
    }

    /// Changes no save has taken yet, that one may still take.
    pub fn waiting(&self) -> bool {
        self.unsaved.is_some() && self.conflict.is_none()
    }

    /// How long from `now` until a save is due; `None` when nothing waits for the clock (all saved,
    /// a save is running, or a conflict ended saving).
    pub fn wait(&self, now: f64) -> Option<f64> {
        let at = match (self.unsaved, self.saving) {
            _ if self.conflict.is_some() => return None,
            (Some(_), None) if self.asked => now,
            (Some(_), None) if self.failures > 0 => self.retry_at,
            (Some(c), None) => (c.last + SAVE_AFTER_IDLE_SECS).min(c.first + SAVE_AT_LEAST_EVERY_SECS),
            _ => return None,
        };
        Some((at - now).max(0.0))
    }

    pub fn state(&self) -> SaveState {
        if let Some(what) = self.conflict {
            SaveState::Conflict(what)
        } else if self.failures > 0 {
            SaveState::Failing(self.trouble)
        } else if self.saving.is_some() || self.unsaved.is_some() {
            SaveState::Saving
        } else {
            SaveState::Saved
        }
    }
}

/// How long the next try waits after `failures` failed saves in a row.
fn retry_delay(failures: u32) -> f64 {
    let doublings = failures.saturating_sub(1).min(16);
    (FIRST_RETRY_SECS * f64::from(1u32 << doublings)).min(LONGEST_RETRY_SECS)
}

/// What a `.figcraft` file holds of a document, as of one frame, compared by identity: the engine
/// replaces the document (and a branch's) on every change while anything else holds the old one,
/// and this does.
struct Contents {
    doc: Arc<Document>,
    versions: Vec<VersionMark>,
    branches: Vec<BranchMark>,
}

#[derive(PartialEq)]
struct VersionMark {
    id: String,
    name: String,
    description: String,
    auto: bool,
}

struct BranchMark {
    id: String,
    name: String,
    state: BranchState,
    base: Arc<Document>,
    head: Arc<Document>,
    versions: Vec<VersionMark>,
}

impl VersionMark {
    fn of(v: &Version) -> Self {
        Self { id: v.id.clone(), name: v.name.clone(), description: v.description.clone(), auto: v.auto }
    }

    fn is(&self, v: &Version) -> bool {
        self.id == v.id && self.name == v.name && self.description == v.description && self.auto == v.auto
    }
}

fn same_versions(marks: &[VersionMark], versions: &[Version]) -> bool {
    marks.len() == versions.len() && marks.iter().zip(versions).all(|(m, v)| m.is(v))
}

impl BranchMark {
    fn of(b: &Branch) -> Self {
        Self {
            id: b.id.clone(),
            name: b.name.clone(),
            state: b.state,
            base: b.base.clone(),
            head: b.head.clone(),
            versions: b.versions.iter().map(VersionMark::of).collect(),
        }
    }

    fn is(&self, b: &Branch) -> bool {
        self.id == b.id
            && self.name == b.name
            && self.state == b.state
            && Arc::ptr_eq(&self.base, &b.base)
            && Arc::ptr_eq(&self.head, &b.head)
            && same_versions(&self.versions, &b.versions)
    }
}

impl Contents {
    fn of(ds: &DocState, branches: &[Branch]) -> Self {
        Self {
            doc: ds.document_itself().clone(),
            versions: ds.versions.iter().map(VersionMark::of).collect(),
            branches: branches.iter().map(BranchMark::of).collect(),
        }
    }

    fn matches(&self, ds: &DocState, branches: &[Branch]) -> bool {
        Arc::ptr_eq(&self.doc, ds.document_itself())
            && same_versions(&self.versions, &ds.versions)
            && self.branches.len() == branches.len()
            && self.branches.iter().zip(branches).all(|(m, b)| m.is(b))
    }
}

/// The branches of the document `ds` with what its branch tabs hold now, which the engine puts in
/// only at its next command: typing in one runs none.
fn branches_now<'a>(s: &Session, ds: &'a DocState) -> Cow<'a, [Branch]> {
    if branches::tabs(s, ds.uid).next().is_some() { Cow::Owned(branches::current(s, ds.uid)) } else { Cow::Borrowed(&ds.branches) }
}

fn snapshot(ds: &DocState, branches: Cow<'_, [Branch]>) -> Box<FileSnapshot> {
    Box::new(FileSnapshot::of_document_itself(ds).with_branches(branches.into_owned()))
}

/// Why a kept document isn't open yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// The store was asked for it.
    Reading,
    /// The store couldn't answer; it is asked again.
    Retrying,
    /// The store has a file this version can't open. It is left as it is.
    Unreadable,
    /// The store has a file over what the browser build reads. It is left as it is.
    TooLarge,
    /// The store has a file that would open without some of its content (images past what is read
    /// from one file, a damaged version or branch), which the next save would then drop. It is left
    /// as it is.
    Incomplete,
    /// The store is laid out in a way only a newer version knows. It is left as it is.
    NewerVersion,
}

enum Phase {
    /// Asking the store for the document (`None`: the next try waits until `retry_at`).
    Loading { ticket: Option<Ticket>, failures: u32, retry_at: f64 },
    /// The kept file can't be opened, for the reason `why`. Nothing is written over it. `file` is what
    /// the store keeps, when it could be read.
    Refused { why: Opening, file: Option<Vec<u8>> },
    /// The document is open in the tab `uid`; `seen` is what it held when last looked at, `saving`
    /// the save running and the snapshot it wrote, `latest` the document as of the last change (as
    /// it was before a gesture or live text preview on screen now), `moving`: that gesture has
    /// changed it since.
    Open { uid: u64, seen: Contents, latest: Box<FileSnapshot>, saving: Option<(Ticket, Box<FileSnapshot>)>, moving: bool },
}

/// One document kept in a store under one key: opened from the store, saved back after each
/// change. Driven once per frame by [`frame`](Self::frame) with the app's monotonic clock.
pub struct DocumentAutosave {
    key: DocKey,
    /// The host's name for the document: the opened document takes it.
    name: String,
    store: Box<dyn DocumentStore>,
    /// Taken from the store since the last frame ([`stored`](Self::stored)).
    answers: Vec<(Ticket, Result<StoreReply, StoreError>)>,
    policy: AutosavePolicy,
    phase: Phase,
    /// The stored version, asked for to take the open document's place ([`load_stored`](Self::load_stored)).
    replacing: Option<Ticket>,
    /// The last one asked for couldn't take it.
    not_replaced: bool,
    /// What the document's last file, read or made, took besides what is known of it beforehand
    /// ([`FileSnapshot::known_size`]).
    unknown_size: u64,
}

impl DocumentAutosave {
    /// Ask `store` for the document kept under `key`; it opens in a later [`frame`](Self::frame),
    /// named `name`.
    pub fn start(key: DocKey, name: String, mut store: Box<dyn DocumentStore>) -> Self {
        let ticket = store.load(&key);
        Self {
            key,
            name,
            store,
            answers: Vec::new(),
            policy: AutosavePolicy::default(),
            phase: Phase::Loading { ticket: Some(ticket), failures: 0, retry_at: 0.0 },
            replacing: None,
            not_replaced: false,
            unknown_size: 0,
        }
    }

    /// Where saving stands; `None` until the document is open.
    pub fn state(&self) -> Option<SaveState> {
        let Phase::Open { moving, .. } = self.phase else { return None };
        let state = self.policy.state();
        Some(if moving && state == SaveState::Saved { SaveState::Saving } else { state })
    }

    /// [`state`](Self::state) while the file in front is this document; `None` over another tab,
    /// which is saved nowhere.
    pub fn state_in_front(&self, s: &Session) -> Option<SaveState> {
        let front = s.docs.get(branches::file_tab(s))?.uid;
        self.state().filter(|_| self.uid() == Some(front))
    }

    /// How many other files are open with unsaved changes: nothing here keeps those.
    pub fn others_unsaved(&self, s: &Session) -> usize {
        s.docs.iter().filter(|d| Some(d.uid) != self.uid() && branches::needs_copy(s, d)).count()
    }

    /// Why the document isn't open; `None` once it is.
    pub fn opening(&self) -> Option<Opening> {
        match &self.phase {
            Phase::Loading { failures: 0, .. } => Some(Opening::Reading),
            Phase::Loading { .. } => Some(Opening::Retrying),
            Phase::Refused { why, .. } => Some(*why),
            Phase::Open { .. } => None,
        }
    }

    /// The kept file that can't be opened here, as the store has it, to download: `None` while the
    /// document is read or open, and when the store didn't hand its file over.
    pub fn refused_file(&self) -> Option<&[u8]> {
        match &self.phase {
            Phase::Refused { file, .. } => file.as_deref(),
            _ => None,
        }
    }

    /// Save what is unsaved at the next frame, without waiting for the changes to settle.
    pub fn save_now(&mut self) {
        self.policy.save_now();
    }

    /// Save what `s` holds unsaved now, changes made since the last frame too: [`state`](Self::state)
    /// is then about the document as it is.
    pub fn save_as_it_is(&mut self, s: &Session, now: f64) {
        self.save_now();
        self.follow(s, now);
    }

    /// After a conflict: ask for the stored version, to open in a later [`frame`](Self::frame) in
    /// place of the document. The document stays open until then, and for good when there is no
    /// stored version any more (the conflict becomes [`Conflict::Removed`]) or it can't be opened
    /// ([`not_replaced`](Self::not_replaced)).
    pub fn load_stored(&mut self) {
        if matches!(self.policy.state(), SaveState::Conflict(_)) && self.replacing.is_none() {
            self.replacing = Some(self.store.load(&self.key));
        }
    }

    /// The stored version asked for isn't here yet.
    pub fn replacing(&self) -> bool {
        self.replacing.is_some()
    }

    /// Whether the stored version last asked for couldn't be opened. Told once.
    pub fn not_replaced(&mut self) -> bool {
        std::mem::take(&mut self.not_replaced)
    }

    /// Hand the store what no save has taken yet, now, for a page about to go away.
    pub fn save_at_once(&mut self, now: f64) {
        if self.policy.waiting() {
            self.save(now, FileSnapshot::encode);
        }
    }

    /// [`save_at_once`](Self::save_at_once) for a page that stopped on an error: the file is made
    /// without drawing its thumbnail, as drawing may be what failed.
    pub fn save_at_once_without_thumbnail(&mut self, now: f64) {
        if self.policy.waiting() {
            self.save(now, FileSnapshot::encode_without_thumbnail);
        }
    }

    /// Every change is in the store, by its answers up to this moment (between frames too).
    pub fn stored(&mut self) -> bool {
        self.answers.extend(self.store.poll());
        let Phase::Open { saving, moving, .. } = &self.phase else { return true };
        !moving
            && match (self.policy.state(), saving) {
                (SaveState::Saved, _) => true,
                (SaveState::Conflict(_), _) | (_, None) => false,
                (_, Some((ticket, _))) => {
                    !self.policy.waiting() && self.answers.iter().any(|(t, reply)| t == ticket && Ended::of(reply) == Ended::Stored)
                }
            }
    }

    /// The document's file as of its last change, to keep somewhere else.
    pub fn copy(&self) -> Option<figcraft_engine::Result<Vec<u8>>> {
        match &self.phase {
            Phase::Open { latest, .. } => Some(latest.encode()),
            _ => None,
        }
    }

    /// About how many bytes the document's file takes as of its last change, without making it.
    pub fn file_size(&self) -> u64 {
        match &self.phase {
            Phase::Open { latest, .. } => latest.known_size().saturating_add(self.unknown_size),
            _ => 0,
        }
    }

    /// The document as of its last change makes a file of `size` bytes.
    fn measured(&mut self, size: usize) {
        if let Phase::Open { latest, .. } = &self.phase {
            self.unknown_size = (size as u64).saturating_sub(latest.known_size());
        }
    }

    /// The tab the document is open in.
    pub fn uid(&self) -> Option<u64> {
        match self.phase {
            Phase::Open { uid, .. } => Some(uid),
            _ => None,
        }
    }

    /// Every frame: take the store's answers (the document opens once it is read; a save that ended
    /// marks the document saved as of its snapshot), note a change, and start the save that is due.
    /// Returns how long until the next frame is needed for it (`None`: only when the store answers,
    /// which wakes the app itself).
    pub fn frame(&mut self, s: &mut Session, now: f64) -> Option<f64> {
        self.answers.extend(self.store.poll());
        for (ticket, reply) in std::mem::take(&mut self.answers) {
            self.answer(s, now, ticket, reply);
        }
        match &mut self.phase {
            Phase::Loading { ticket: Some(_), .. } => None,
            Phase::Loading { ticket, retry_at, .. } if now >= *retry_at => {
                *ticket = Some(self.store.load(&self.key));
                None
            }
            Phase::Loading { retry_at, .. } => Some(*retry_at - now),
            Phase::Refused { .. } => None,
            Phase::Open { .. } => self.follow(s, now),
        }
    }

    fn answer(&mut self, s: &mut Session, now: f64, ticket: Ticket, reply: Result<StoreReply, StoreError>) {
        if self.replacing == Some(ticket) {
            self.replacing = None;
            self.replace(s, reply);
            return;
        }
        match &mut self.phase {
            Phase::Loading { ticket: asked, failures, retry_at } if *asked == Some(ticket) => match reply {
                Ok(StoreReply::Loaded(bytes)) => self.open(s, bytes),
                Err(StoreError::Corrupt(why)) => {
                    log::error!("the kept document is damaged ({why}); it is left as it is");
                    self.phase = Phase::Refused { why: Opening::Unreadable, file: None };
                }
                Err(StoreError::TooLarge) => self.phase = Phase::Refused { why: Opening::TooLarge, file: None },
                Err(StoreError::Newer) => self.phase = Phase::Refused { why: Opening::NewerVersion, file: None },
                // What is kept may be there: opening empty and saving would replace it.
                other => {
                    *failures = failures.saturating_add(1);
                    let wait = retry_delay(*failures);
                    log::warn!("couldn't read the kept document ({}); trying again in {wait} s", describe(&other));
                    *asked = None;
                    *retry_at = now + wait;
                }
            },
            Phase::Open { saving, latest, .. } if saving.as_ref().is_some_and(|(t, _)| *t == ticket) => {
                let Some((_, snapshot)) = saving.take() else { return };
                let how = Ended::of(&reply);
                if how == Ended::Stored {
                    snapshot.delivered_before(s, latest);
                } else {
                    log::warn!("couldn't save the document ({}); it stays unsaved", describe(&reply));
                }
                self.policy.finished(now, how);
            }
            _ => log::debug!("document store reply {ticket:?} isn't one this document waits for; ignored"),
        }
    }

    /// Open the kept file `bytes`, or a new document when nothing is kept, under the host's name.
    /// A kept file that can't be opened (damaged, or written by a newer version), or not in full,
    /// stays in the store untouched: what opened here would be saved over it.
    fn open(&mut self, s: &mut Session, bytes: Option<Vec<u8>>) {
        let size = bytes.as_ref().map_or(0, Vec::len);
        self.phase = self.opened(s, bytes.as_deref()).unwrap_or_else(|why| Phase::Refused { why, file: bytes });
        self.measured(size);
    }

    /// Put the stored version in the place of the open document, which goes only once that is open.
    fn replace(&mut self, s: &mut Session, reply: Result<StoreReply, StoreError>) {
        let bytes = match reply {
            Ok(StoreReply::Loaded(Some(bytes))) => bytes,
            Ok(StoreReply::Loaded(None)) => {
                self.policy.conflict = Some(Conflict::Removed);
                return;
            }
            other => {
                log::warn!("couldn't read the stored version ({}); this one stays open", describe(&other));
                self.not_replaced = true;
                return;
            }
        };
        let before = self.uid();
        let Ok(phase) = self.opened(s, Some(&bytes)) else {
            self.not_replaced = true;
            return;
        };
        self.phase = phase;
        self.measured(bytes.len());
        self.policy = AutosavePolicy::default();
        if let Some(index) = s.docs.iter().position(|d| Some(d.uid) == before) {
            s.docs[index].hosted = false;
            if let Err(e) = s.execute("file.close", &json!({ "index": index, "force": true })) {
                log::error!("couldn't close the version the stored one replaced: {e}");
            }
        }
    }

    /// `bytes` open as the document (`None`: a new one), or why they can't be. No tab opens then.
    fn opened(&self, s: &mut Session, bytes: Option<&[u8]>) -> Result<Phase, Opening> {
        let result = match bytes {
            Some(bytes) => {
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                s.execute("file.open", &json!({ "name": format!("{}.figcraft", self.name), "data": data, "whole": true }))
            }
            None => s.execute("file.new", &json!({ "name": self.name })),
        };
        let opened = match result {
            Ok(out) => out.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()),
            Err(e) => {
                log::error!("the kept document couldn't be opened ({e}); it is left as it is");
                return Err(if matches!(e, EngineError::Incomplete(_)) { Opening::Incomplete } else { Opening::Unreadable });
            }
        };
        let ds = opened.and_then(|i| s.docs.get_mut(i)).ok_or(Opening::Unreadable)?;
        ds.hosted = true;
        let renamed = ds.doc.name != self.name;
        if renamed {
            ds.doc_mut().name = self.name.clone();
            ds.revision += 1;
        }
        let (uid, seen, latest) = (ds.uid, Contents::of(ds, &ds.branches), Box::new(FileSnapshot::of(ds)));
        // The host gives its name each time: that alone is no change of the user's to save.
        if renamed && let Err(e) = s.execute("file.markSaved", &json!({})) {
            log::warn!("the renamed document shows as unsaved: {e}");
        }
        Ok(Phase::Open { uid, seen, latest, saving: None, moving: false })
    }

    /// Note what changed in the document since it was last looked at, and start the save that is due.
    /// [`frame`](Self::frame) does this too; call it again after the UI pass, so that an edit made in
    /// it counts before the page can go away. Returns how long until the next frame is needed for the
    /// document, as `frame` does.
    pub fn follow(&mut self, s: &Session, now: f64) -> Option<f64> {
        let Phase::Open { uid, seen, latest, moving, .. } = &mut self.phase else { return None };
        let ds = s.docs.iter().find(|d| d.uid == *uid)?;
        let branches = branches_now(s, ds);
        let changed = !seen.matches(ds, &branches);
        // In the middle of a gesture, the document isn't one to keep yet.
        let settled = !ds.unsettled() && !branches::tabs(s, *uid).any(DocState::unsettled);
        *moving = changed && !settled;
        if changed && settled {
            *seen = Contents::of(ds, &branches);
            *latest = snapshot(ds, branches);
            self.policy.changed(now);
        } else if settled && self.policy.due(now) {
            // A snapshot marks the document saved only if no other save was stored since it was
            // taken, so one taken before the last save ended is taken again.
            *latest = snapshot(ds, branches);
        }
        if self.policy.due(now) {
            self.save(now, FileSnapshot::encode);
        }
        self.policy.wait(now)
    }

    /// Start a save of the document as of its last change, its file made by `encode`.
    fn save(&mut self, now: f64, encode: fn(&FileSnapshot) -> figcraft_engine::Result<Vec<u8>>) {
        let Phase::Open { latest, saving, .. } = &mut self.phase else { return };
        self.policy.started(now);
        match encode(latest) {
            Ok(bytes) if !figcraft_format::reads_in_full(&bytes) => {
                log::warn!("opening the document again would leave some of it out; it stays unsaved");
                *saving = None;
                self.policy.finished(now, Ended::Failed(Trouble::TooMuchContent));
            }
            Ok(bytes) => {
                let size = bytes.len();
                *saving = Some((self.store.save(&self.key, &self.name, bytes), latest.clone()));
                self.measured(size);
            }
            Err(e) => {
                log::warn!("couldn't write the document's file ({e}); it stays unsaved and is tried again");
                *saving = None;
                self.policy.finished(now, Ended::Failed(Trouble::Other));
            }
        }
    }
}

fn describe(reply: &Result<StoreReply, StoreError>) -> String {
    match reply {
        Ok(other) => format!("unexpected answer {other:?}"),
        Err(e) => e.to_string(),
    }
}
