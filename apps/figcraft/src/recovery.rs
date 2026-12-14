//! Recovery copies, so a crash, a forced quit or a power cut loses at most a few seconds of work.
//!
//! While the app runs, each document with unsaved changes is copied to `Recovery/<pid>/<uid>.figcraft`
//! in the config folder, in the background, at most every [`INTERVAL`] seconds, and the copy goes
//! once the document is saved or closed. The app holds a lock on its folder. At startup, the folders
//! whose lock is free belong to runs that ended without closing: their copies open again as
//! unsaved documents (`file.recover`), each of the file it was a copy of: a note beside the copy
//! (`<uid>.file`, written whole just before the copy, headed by the copy's content hash so it
//! counts only beside that very copy) holds the file's path, so saving writes back
//! there and the restored tab of that file is the recovered document, not a second tab beside it
//! (#3470), and the file as the document last read or wrote it, so a save refuses to replace what
//! another app wrote to the file since, as it would have in that run. Each such copy **stays until this run has its own copy of
//! the document** (or it is saved or closed): until then it is the only copy on disk, and a run
//! that can't keep copies of its own leaves it for the next start. Then it goes, and its folder
//! with its last copy. Closing the app normally removes its own.
//!
//! A copy leaves out the images whose keys are content hashes: they are written once per run
//! beside the copies, as `Recovery/<pid>/images/<hash>`, when a copy first needs them, so each
//! copy after that writes only the document, its versions and its branches (#3180). An image goes
//! once no copy uses it (its documents saved or closed). The next start puts them back into each
//! copy before opening it; an image that is missing or doesn't match its hash is left out, and the
//! app says so.
//!
//! A document that is one of your online files has a note beside its copy (`<uid>.online`, written
//! after the copy it describes and headed by its content hash, so it counts only beside that very
//! copy; a copy without one of its own opens as any other, and one an earlier version wrote, with no
//! hash, still joins its file again, the copy opening beside it with nothing sent): the server, the file's id, and who the app was in the file with
//! the last change of the server's it had, and whether the copy holds a branch merge the server
//! never decided (then it always opens beside the file); never a token. The next start joins that file again
//! as its owner (`collab.recoverFile`) and **keeps the copy until the outcome is known**: the
//! server has everything in it (the copy goes), the copy's own unconfirmed changes were put on
//! top of the server's file and sent, the copy was opened beside the file because both had
//! changed, or the file couldn't be joined and the copy was opened as any other. Whatever a copy
//! became is copied into this run's folder before the old copy is removed. Without the note, or
//! when the file is no longer recorded, the copy opens as any other.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

use figcraft_engine::branches::{needs_copy, recovery_copy_marked, recovery_file, stamp};
use figcraft_engine::{DocState, Session};
use figcraft_format::{Branch, Version};
use serde_json::json;

/// Seconds between copies of a document that keeps changing.
pub const INTERVAL: f64 = 10.0;

const LOCK: &str = "lock";

/// The folder beside the copies that holds their images, one file per content hash.
const IMAGES: &str = "images";

/// The app's recovery, shared by its frame loop and its services (the panic path).
pub type Shared = Arc<Mutex<Option<Recovery>>>;

pub fn lock(r: &Shared) -> MutexGuard<'_, Option<Recovery>> {
    r.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct Recovery {
    dir: PathBuf,
    /// Held while the app runs: a free lock means the run that wrote the folder is gone.
    _lock: File,
    /// What was copied of each document, and the write in flight.
    written: HashMap<u64, Copy>,
    /// Copies dropped while their write was in flight (by document): a helper thread waits for the
    /// write and removes the copy, so the UI thread never waits on a slow write.
    stale: Vec<(u64, JoinHandle<()>)>,
    /// When (UI clock) the next copies are due.
    next: f64,
    /// Copies of online files from earlier runs, kept until their outcome is known.
    waiting: Vec<Waiting>,
    /// The images beside this run's copies.
    images: Arc<Images>,
}

/// The images beside a run's copies, in its [`IMAGES`] folder: each written once, while a copy
/// (on disk or being written) uses it, and removed once none does.
struct Images {
    dir: PathBuf,
    state: Mutex<ImagesState>,
    /// Signalled when an image's write ends.
    written_one: Condvar,
}

#[derive(Default)]
struct ImagesState {
    /// The images on disk.
    written: HashSet<String>,
    /// The images being written (one writer each; the others wait for it).
    writing: HashSet<String>,
    /// The images each document's copies use: the one on disk and the one being written.
    used: HashMap<u64, HashSet<String>>,
    /// How many images were written (tests).
    #[cfg(test)]
    writes: usize,
}

impl Images {
    fn new(dir: PathBuf) -> Self {
        Self { dir, state: Mutex::default(), written_one: Condvar::new() }
    }

    fn state(&self) -> MutexGuard<'_, ImagesState> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A copy of document `uid` about to be written uses `hashes` (as well as the copy on disk).
    fn claim(&self, uid: u64, hashes: impl IntoIterator<Item = String>) {
        self.state().used.entry(uid).or_default().extend(hashes);
    }

    /// The copy of document `uid` on disk now uses only `hashes`: the images it no longer uses go,
    /// unless another copy uses them (or claimed them for its write).
    fn settle_copy(&self, uid: u64, hashes: HashSet<String>) {
        let mut state = self.state();
        state.used.insert(uid, hashes);
        self.remove_unused(&mut state);
    }

    /// Make sure image `hash` (claimed first) is on disk: written unless it is there, or waiting for
    /// the copy that is writing it.
    fn ensure(&self, hash: &str, image: &figcraft_engine::doc::ImageData, copy: &Path) -> std::io::Result<()> {
        let mut state = self.state();
        loop {
            if state.written.contains(hash) {
                return Ok(());
            }
            if !state.writing.contains(hash) {
                break;
            }
            state = self.written_one.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        state.writing.insert(hash.to_string());
        drop(state);
        let result = write_image(&self.dir, hash, image, copy);
        let mut state = self.state();
        state.writing.remove(hash);
        if result.is_ok() {
            state.written.insert(hash.to_string());
            #[cfg(test)]
            {
                state.writes += 1;
            }
        }
        drop(state);
        self.written_one.notify_all();
        result
    }

    /// Document `uid` has no copy any more: remove the images no other copy uses.
    fn release(&self, uid: u64) {
        let mut state = self.state();
        state.used.remove(&uid);
        self.remove_unused(&mut state);
    }

    /// Remove the images on disk that no copy uses or claimed (one being written isn't on disk yet).
    fn remove_unused(&self, state: &mut ImagesState) {
        let unused: Vec<String> = state.written.iter().filter(|h| !state.used.values().any(|u| u.contains(*h))).cloned().collect();
        for hash in unused {
            let file = self.dir.join(&hash);
            match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => log::warn!("recovery: can't remove {}: {error}", file.display()),
                _ => {
                    state.written.remove(&hash);
                }
            }
        }
    }

    /// How many images were written (tests).
    #[cfg(test)]
    fn writes(&self) -> usize {
        self.state().writes
    }
}

/// The state of the copy of one document: only a write that succeeded counts as a copy.
#[derive(Default)]
struct Copy {
    /// The [`stamp`] whose copy was written.
    done: Option<Vec<u64>>,
    /// The write in flight: the stamp it copies, cancellation signal, and completion handle.
    flight: Option<(Vec<u64>, Arc<AtomicBool>, JoinHandle<bool>)>,
}

impl Copy {
    /// Take in the result of the write in flight once it ended; a failed one leaves its revision uncopied.
    fn reap(&mut self) {
        if self.flight.as_ref().is_some_and(|f| f.2.is_finished()) {
            self.join();
        }
    }

    /// Wait for the write in flight and take in its result.
    fn join(&mut self) {
        if let Some((stamp, _, h)) = self.flight.take()
            && h.join().unwrap_or(false)
        {
            self.done = Some(stamp);
        }
    }

    /// Whether `stamp` has neither been copied nor is being copied.
    fn pending(&self, stamp: &[u64]) -> bool {
        self.done.as_deref() != Some(stamp) && self.flight.as_ref().is_none_or(|f| f.0 != stamp)
    }
}

/// A dropped copy's removal: when dropped, waits for its write in flight, then removes the copy and
/// its note, so the write can't bring them back, and the images only it used.
struct Cleanup {
    flight: Option<JoinHandle<bool>>,
    path: PathBuf,
    uid: u64,
    images: Arc<Images>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(h) = self.flight.take() {
            let _ = h.join();
        }
        let removed = remove_copy(&self.path);
        // A copy that stays on disk keeps its images, which it needs to be recovered.
        if removed {
            self.images.release(self.uid);
        }
    }
}

/// A copy from an earlier run, kept until what it became is safe.
pub struct Waiting {
    until: Until,
    copy: PathBuf,
    /// The lock of the folder it is in: no other start takes the copy meanwhile (none for a copy
    /// left directly in the root by older versions).
    _lock: Option<Arc<File>>,
}

/// What a kept copy waits for.
enum Until {
    /// One of your online files, joined again as this session: its outcome.
    Session(u64),
    /// Opened as document `uid`: this run's own copy of it (or its save or close).
    Copied(u64),
}

/// What [`recover_all`] brought back.
#[derive(Default)]
pub struct Recovered {
    /// Documents opened from their copies.
    pub copies: usize,
    /// The copies kept until what they became is safe ([`Recovery::adopt`]).
    pub waiting: Vec<Waiting>,
}

impl Recovery {
    /// Take this run's folder under `root` (`None` when it can't be created or locked: no copies).
    /// A crashed run with the same process id may still hold its folder (its copies kept): then
    /// another name is taken.
    pub fn start(root: &Path) -> Option<Self> {
        let pid = std::process::id();
        (0..10).find_map(|n| {
            let dir = root.join(if n == 0 { pid.to_string() } else { format!("{pid}-{n}") });
            if let Err(error) = std::fs::create_dir_all(&dir) {
                log::warn!("recovery: can't create {}: {error}", dir.display());
                return None;
            }
            let lock = match lock_folder(&dir) {
                Ok(lock) => lock,
                Err(error) => {
                    log::warn!("recovery: can't lock {}: {error}", dir.display());
                    return None;
                }
            };
            let images = Arc::new(Images::new(dir.join(IMAGES)));
            Some(Self { dir, _lock: lock, written: HashMap::new(), stale: Vec::new(), next: 0.0, waiting: Vec::new(), images })
        })
    }

    /// Keep earlier runs' copies until what they became is safe.
    pub fn adopt(&mut self, waiting: Vec<Waiting>) {
        self.waiting.extend(waiting);
    }

    /// Copy the documents that changed since their last copy and drop the copies of documents that
    /// were saved or closed. Returns how long until it needs to run again (`None`: nothing pending,
    /// an idle window can sleep).
    pub fn tick(&mut self, s: &Session, now: f64) -> Option<f64> {
        self.written.values_mut().for_each(Copy::reap);
        self.reap_stale();
        self.settle(s);
        // A join on its way settles within its timeouts: look again soon. A copy waiting for this
        // run's own is looked at again with the next copies.
        let joining = self.waiting.iter().any(|w| matches!(w.until, Until::Session(_)));
        let settling = if joining { Some(0.5) } else { (!self.waiting.is_empty()).then_some(INTERVAL) };
        if now < self.next {
            return self.pending(s).then_some(self.next - now).or(settling);
        }
        self.write(s, false);
        self.next = now + INTERVAL;
        // A copy that failed is tried again at the next turn, without another edit.
        settling.or(self.pending(s).then_some(INTERVAL))
    }

    /// Whether a document with unsaved changes has a revision that is neither copied nor being copied.
    fn pending(&self, s: &Session) -> bool {
        s.docs.iter().any(|d| needs_copy(s, d) && self.written.get(&d.uid).is_none_or(|w| w.pending(&stamp(s, d))))
    }

    /// Remove earlier runs' copies once what they became is safe: copied here (the write
    /// succeeded), saved or closed. An online file's copy goes once its outcome is known and every
    /// document is safe, since which of them it became isn't known.
    pub fn settle(&mut self, s: &Session) {
        let joined = |w: &Waiting| matches!(w.until, Until::Session(id) if !s.live.recovering(id));
        if self.waiting.iter().any(joined) {
            self.write(s, true);
        }
        let all_safe = s.docs.iter().all(|d| self.safe(s, d));
        let (done, waiting): (Vec<Waiting>, Vec<Waiting>) = std::mem::take(&mut self.waiting).into_iter().partition(|w| match w.until {
            Until::Session(_) => joined(w) && all_safe,
            Until::Copied(uid) => s.docs.iter().find(|d| d.uid == uid).is_none_or(|d| self.safe(s, d)),
        });
        self.waiting = waiting;
        done.into_iter().for_each(remove_kept);
    }

    /// Whether document `d`'s work is on disk: saved (or nothing to keep), or copied here (a write
    /// that succeeded) with no write in flight.
    fn safe(&self, s: &Session, d: &DocState) -> bool {
        !needs_copy(s, d) || self.written.get(&d.uid).is_some_and(|w| w.done.is_some() && w.flight.is_none())
    }

    fn reap_stale(&mut self) {
        for (_, h) in self.stale.extract_if(.., |(_, h)| h.is_finished()) {
            let _ = h.join();
        }
    }

    /// Drop document `uid`'s copy: a write in flight is cancelled, and the copy is removed once it
    /// ended (on a helper thread unless `wait`), so the write can't bring it back; then the images
    /// only it used.
    fn cancel_in_flight(&mut self, uid: u64, mut w: Copy, path: PathBuf, wait: bool) {
        let stale = &mut self.stale;
        let flight = w.flight.take();
        let finished = flight.as_ref().is_none_or(|f| f.2.is_finished());
        if let Some((_, cancel, _)) = &flight {
            cancel.store(true, Ordering::Release);
        }
        let cleanup = Cleanup { flight: flight.map(|(_, _, h)| h), path, uid, images: Arc::clone(&self.images) };
        if wait || finished {
            drop(cleanup);
        // A helper that can't start drops the cleanup, which then runs here.
        } else if let Ok(h) = std::thread::Builder::new().name("recovery-cleanup".into()).spawn(move || drop(cleanup)) {
            stale.push((uid, h));
        }
    }

    /// Copy every document with unsaved changes; `wait`: before returning (after a panic).
    pub fn write(&mut self, s: &Session, wait: bool) {
        for d in &s.docs {
            let path = self.dir.join(format!("{}.figcraft", d.uid));
            if !needs_copy(s, d) {
                if let Some(w) = self.written.remove(&d.uid) {
                    self.cancel_in_flight(d.uid, w, path, wait);
                }
                continue;
            }
            // A dropped copy's cleanup would remove the new copy: it ends first.
            if let Some(k) = self.stale.iter().position(|(uid, _)| *uid == d.uid) {
                if !wait && !self.stale[k].1.is_finished() {
                    continue;
                }
                let _ = self.stale.swap_remove(k).1.join();
            }
            let entry = self.written.entry(d.uid).or_default();
            // An emergency save must copy the newest revision: let the write in flight finish first.
            if wait {
                entry.join();
            } else {
                entry.reap();
            }
            // A write still in flight (for any revision) is waited for; a failed one is tried again.
            let stamp = stamp(s, d);
            if entry.done.as_ref() == Some(&stamp) || entry.flight.is_some() {
                continue;
            }
            let (doc, versions, branches, holds_merge) = recovery_copy_marked(s, d);
            // Which online file it is and what of the server's this very copy has (a line each:
            // the server, the file's id, then the session, client id, last change and the secret the
            // client id resumes with), while it
            // is one. Written after the copy, never before: a note must not promise more of the
            // server's changes than its copy holds; headed by the copy's content hash, it counts
            // only beside that copy ([`online_note`]).
            // A last line marks a copy that holds some of a branch merge the server never decided.
            let merge = if holds_merge { "\nundecided merge" } else { "" };
            let online = s
                .online_of(d.uid)
                .map(|(server, file, at)| format!("{server}\n{file}\n{} {} {} {}{merge}", at.session, at.client_id, at.seq, at.secret));
            // The file it is of, so the next start saves it back there (#3470).
            let file = recovery_file(d);
            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_bg = Arc::clone(&cancel);
            let (images, uid) = (Arc::clone(&self.images), d.uid);
            let job = move || {
                if cancel_bg.load(Ordering::Acquire) {
                    remove_copy(&path);
                    return false;
                }
                let Some(hash) = write_atomic(&path, uid, &doc, &versions, &branches, &images, file.as_deref()) else {
                    // The copy before it may be of the file as it was before a save: without a
                    // note it comes back with no path rather than with this one's.
                    let note = path.with_extension(FILE);
                    settle(std::fs::remove_file(&note), &note);
                    return false;
                };
                if cancel_bg.load(Ordering::Acquire) {
                    remove_copy(&path);
                    return false;
                }
                let note = path.with_extension(ONLINE);
                let _ = match online {
                    // The note holds the secret the client resumes with: owner-only, as the copy.
                    Some(text) => write_bound_note(&note, &hash, &text),
                    None => std::fs::remove_file(&note),
                };
                if cancel_bg.load(Ordering::Acquire) {
                    remove_copy(&path);
                    return false;
                }
                true
            };
            // The stamp counts as copied only once its write succeeded.
            if wait {
                if job() {
                    entry.done = Some(stamp);
                }
            } else {
                entry.flight = match std::thread::Builder::new().name("recovery".into()).spawn(job) {
                    Ok(h) => Some((stamp, cancel, h)),
                    Err(error) => {
                        log::warn!("recovery: can't start the copy thread: {error}");
                        None
                    }
                };
            }
        }
        // Closed documents.
        let open: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
        let closed: Vec<u64> = self.written.keys().copied().filter(|uid| !open.contains(uid)).collect();
        for uid in closed {
            if let Some(w) = self.written.remove(&uid) {
                let path = self.dir.join(format!("{uid}.figcraft"));
                self.cancel_in_flight(uid, w, path, wait);
            }
        }
    }

    /// Copy every document with unsaved changes now, and say whether each one's latest revision
    /// is on disk: only then may a quit skip the unsaved-changes question (Preferences ▸ Keep
    /// unsaved files when quitting). A copy that can't be written (a full disk, no permission)
    /// answers `false`, and the quit asks.
    pub fn keep_all(&mut self, s: &Session) -> bool {
        self.write(s, true);
        // The copy must be of the document as it is now: an older copy that was written before a
        // later write failed doesn't count.
        s.docs
            .iter()
            .all(|d| !needs_copy(s, d) || self.written.get(&d.uid).is_some_and(|w| w.flight.is_none() && w.done.as_deref() == Some(&*stamp(s, d))))
    }

    /// Test hook: pretend a write of `uid` at `revision` is in flight in `writer`.
    #[cfg(test)]
    pub fn hold(&mut self, uid: u64, revision: u64, writer: JoinHandle<bool>) {
        self.written.insert(uid, Copy { done: None, flight: Some((vec![revision], Arc::new(AtomicBool::new(false)), writer)) });
    }

    /// Test hook: whether a write of `uid` is in flight.
    #[cfg(test)]
    pub fn copying(&self, uid: u64) -> bool {
        self.written.get(&uid).is_some_and(|w| w.flight.is_some())
    }

    /// Test hook: how many images this run wrote beside its copies.
    #[cfg(test)]
    pub fn image_writes(&self) -> usize {
        self.images.writes()
    }

    /// Quitting: a normal quit ([`finish`](Self::finish)) when the unsaved-changes question was
    /// `asked` or nothing is unsaved. Otherwise (macOS's Quit menu ends the app without asking) the
    /// unsaved documents are copied and the copies stay for the next start, as after a crash.
    pub fn quit(mut self, s: &Session, asked: bool) {
        if asked || !s.docs.iter().any(|d| needs_copy(s, d)) {
            return self.finish();
        }
        // Saved or closed documents' cancelled writes end and are removed first: past the exit
        // their copies would stay and reopen at the next start, as if unsaved.
        for (_, h) in std::mem::take(&mut self.stale) {
            let _ = h.join();
        }
        self.write(s, true);
        self.settle(s);
    }

    /// A normal quit: the documents were saved or their changes discarded on purpose. (Earlier
    /// runs' copies still waiting for their outcome stay for the next start.)
    pub fn finish(self) {
        let Self { dir, _lock, written, stale, waiting, .. } = self;
        // The documents earlier runs' copies became were saved or discarded too.
        waiting.into_iter().filter(|w| matches!(w.until, Until::Copied(_))).for_each(remove_kept);
        // Windows removes a folder only once nothing in it is open: copies being written first.
        for (_, cancel, h) in written.into_values().filter_map(|w| w.flight) {
            cancel.store(true, Ordering::Release);
            let _ = h.join();
        }
        for (_, h) in stale {
            let _ = h.join();
        }
        drop(_lock);
        settle(std::fs::remove_dir_all(&dir), &dir);
    }
}

/// Logs a failed removal of `path`, except that it was gone already; whether `path` is gone.
fn settle(removed: std::io::Result<()>, path: &Path) -> bool {
    if let Err(error) = removed
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("recovery: can't remove {}: {error}", path.display());
        return false;
    }
    true
}

/// Remove the images beside the copies in `dir` once no copy is left there to need them.
fn remove_unused_images(dir: &Path) {
    let copies = std::fs::read_dir(dir).into_iter().flatten().flatten().any(|f| f.path().extension().is_some_and(|e| e == "figcraft"));
    let images = dir.join(IMAGES);
    if !copies && images.is_dir() {
        settle(std::fs::remove_dir_all(&images), &images);
    }
}

/// Remove a kept copy and its note, and its folder with its last copy (while another is kept
/// there, its lock is held).
fn remove_kept(w: Waiting) {
    remove_copy(&w.copy);
    let last = w._lock.as_ref().is_some_and(|l| Arc::strong_count(l) == 1);
    let dir = w.copy.parent().map(Path::to_path_buf).filter(|_| last);
    drop(w);
    if let Some(dir) = dir {
        remove_unused_images(&dir);
        let lock = dir.join(LOCK);
        settle(std::fs::remove_file(&lock), &lock);
        settle(std::fs::remove_dir(&dir), &dir);
    }
}

/// The extension of the note beside the copy of a document that is one of your online files.
const ONLINE: &str = "online";

/// The extension of the note beside the copy of a document that has a file: the file's path.
const FILE: &str = "file";

/// Remove the copy at `copy` and its notes; whether the copy is gone.
fn remove_copy(copy: &Path) -> bool {
    let removed = settle(std::fs::remove_file(copy), copy);
    for ext in [ONLINE, FILE] {
        let note = copy.with_extension(ext);
        settle(std::fs::remove_file(&note), &note);
    }
    removed
}

/// How long the startup waits, once, for folder locks that may free themselves (#334).
#[cfg(unix)]
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(100);

/// Lock the folder `dir` (`WouldBlock` while another process holds it).
fn lock_folder(dir: &Path) -> Result<File, std::fs::TryLockError> {
    let lock = File::options().write(true).create(true).truncate(false).open(dir.join(LOCK)).map_err(std::fs::TryLockError::Error)?;
    lock.try_lock()?;
    Ok(lock)
}

/// The online note of the copy at `copy` ([`ONLINE`]), when it was written for this very copy
/// (headed by its content hash, as the file note): a note beside another copy (a run that ended
/// between a copy and its note) could take an undecided merge for changes the server never got.
/// Read before the copy's images are put back, which rewrites it.
fn online_note(copy: &Path) -> Option<String> {
    let note_path = copy.with_extension(ONLINE);
    let note = match std::fs::read_to_string(&note_path) {
        Ok(note) => note,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                log::warn!("recovery: can't read {}: {error}", note_path.display());
            }
            return None;
        }
    };
    let (hash, text) = note.split_once('\n')?;
    let hash = hash.trim();
    // A note from an earlier version starts with the server, not a hash: which copy it was written
    // for can't be told, so its file is joined again and the copy only opens beside it ([`UNBOUND`]).
    if !(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Some(format!("{}\n{UNBOUND}", note.trim_end()));
    }
    read_copy(copy).is_ok_and(|bytes| figcraft_format::image_hash(&bytes) == hash).then(|| text.to_string())
}

/// The last line of an online note read from an earlier version's ([`online_note`]): kept when the
/// note is written again, so the copy never counts as one the server can take changes from.
const UNBOUND: &str = "unbound";

/// The copy at `file` is of one of your online files (its verified [`online_note`]): join that
/// file again as its owner, keeping the copy to compare with what arrives. The session, or `None`
/// when the copy isn't one (or its file isn't recorded any more, or is open already): then it
/// opens as any other copy.
fn rejoin_online(file: &Path, note: &str, s: &mut Session) -> Option<u64> {
    let mut lines = note.lines().map(str::trim);
    let (server, id, at) = (lines.next()?, lines.next()?, lines.next()?);
    let mut at = at.split(' ').map(|n| n.parse::<u64>().ok());
    let (session, client, seq) = (at.next()??, at.next()??, at.next()??);
    // Absent in notes written before ids had secrets.
    let secret = at.next().flatten().unwrap_or(0);
    let marks: Vec<&str> = lines.collect();
    let undecided = marks.contains(&"undecided merge");
    let unbound = marks.contains(&UNBOUND);
    let params = json!({"path": file.to_string_lossy(), "server": server, "file": id, "session": session, "client": client, "seq": seq, "secret": secret, "undecided": undecided, "unbound": unbound});
    s.execute("collab.recoverFile", &params).ok()?.get("session")?.as_u64()
}

/// Write the note of the file the copy `archive` is of (`text`, from [`recovery_file`]) at `note`
/// through a temporary file and a rename, so it is whole or the one before it, headed by the
/// archive's content hash: a note counts only beside the very copy it was written for, so a run
/// that ends between the note and its copy leaves the copy before with no note of its own. Without
/// `text`, the note is removed.
fn write_file_note(note: &Path, archive: &[u8], text: Option<&str>) -> std::io::Result<()> {
    let Some(text) = text else {
        return match std::fs::remove_file(note) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    write_bound_note(note, &figcraft_format::image_hash(archive), text)
}

/// Write `text` at `note`, headed by `hash` (the content hash of the copy it is of), through a
/// temporary file and a rename, so it is whole or the one before it. Owner-only, as the copy.
fn write_bound_note(note: &Path, hash: &str, text: &str) -> std::io::Result<()> {
    let ext = note.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = note.with_extension(format!("{ext}.tmp"));
    let body = format!("{hash}\n{text}");
    let written = write_private(&tmp, body.as_bytes()).and_then(|()| std::fs::rename(&tmp, note));
    if written.is_err() {
        settle(std::fs::remove_file(&tmp), &tmp);
    }
    written
}

/// The bytes of the copy at `copy`.
fn read_copy(copy: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular(copy, figcraft_engine::cmd::file::MAX_DOCUMENT_FILE)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `file.recover`'s `file` and `stamp` for the copy at `copy`, from its note (none without one, or
/// with a note written for another copy): the file it is of, and that file as the copy's document
/// last read or wrote it, so a save refuses to replace what was written to it since (another
/// app's save, say). Read before the copy's images are put back, which rewrites it.
fn file_of(copy: &Path) -> (Option<String>, Option<String>) {
    let Ok(note) = std::fs::read_to_string(copy.with_extension(FILE)) else { return (None, None) };
    let mut lines = note.lines();
    let of_this_copy = lines.next().is_some_and(|hash| read_copy(copy).is_ok_and(|bytes| figcraft_format::image_hash(&bytes) == hash));
    if !of_this_copy {
        return (None, None);
    }
    let file = lines.next().filter(|f| !f.is_empty()).map(str::to_string);
    match lines.next() {
        // A stamp that can't be read: which file the changes were made on is unknown, so the copy
        // comes back with no path, as one without a note.
        Some(stamp) if figcraft_engine::file_access::Stamp::parse(stamp).is_none() => (None, None),
        stamp => (file, stamp.map(str::to_string)),
    }
}

/// Write document `uid`'s `doc` with its version history and branches to `path` through a
/// temporary file, its images keyed by content hash in `images` beside it (each written once);
/// `None` when it couldn't be written (the copy before it is still there), else the copy's content
/// hash, which heads the notes written for it. `file`: the note of the file it is of
/// ([`write_file_note`]), written whole just before the copy takes its place.
fn write_atomic(
    path: &Path,
    uid: u64,
    doc: &figcraft_engine::doc::Document,
    versions: &[Version],
    branches: &[Branch],
    images: &Images,
    file: Option<&str>,
) -> Option<String> {
    let copy = figcraft_format::save_bytes_images_beside(doc, versions, branches).ok()?;
    // Claimed before they are looked for, so they aren't removed meanwhile.
    images.claim(uid, copy.images.keys().cloned());
    // The images first: a copy never lists an image that isn't on disk yet.
    for (hash, image) in &copy.images {
        if let Err(error) = images.ensure(hash, image, path) {
            log::warn!("recovery: can't write image {hash} in {}: {error}", images.dir.display());
            return None;
        }
    }
    let tmp = path.with_extension("tmp");
    if write_private(&tmp, &copy.archive).is_err() {
        settle(std::fs::remove_file(&tmp), &tmp);
        return None;
    }
    // A copy whose note can't be written isn't counted (a quit that keeps unsaved files asks).
    if let Err(error) = write_file_note(&path.with_extension(FILE), &copy.archive, file) {
        log::warn!("recovery: can't write the file note of {}: {error}", path.display());
        settle(std::fs::remove_file(&tmp), &tmp);
        return None;
    }
    std::fs::rename(&tmp, path).ok()?;
    images.settle_copy(uid, copy.images.into_keys().collect());
    Some(figcraft_format::image_hash(&copy.archive))
}

/// Write `image` as `<hash>` in the folder `images` through a temporary file named after the copy
/// `copy` (whose writes never overlap), so a file there is always a whole image.
fn write_image(images: &Path, hash: &str, image: &figcraft_engine::doc::ImageData, copy: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(images)?;
    let stem = copy.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = images.join(format!("{hash}.{stem}.tmp"));
    let written = (|| {
        let mut out = BufWriter::new(create_private(&tmp)?);
        if !image.stream_to(&mut out)? {
            return Err(std::io::Error::other("its data is unavailable"));
        }
        out.into_inner().map_err(std::io::IntoInnerError::into_error)?;
        std::fs::rename(&tmp, images.join(hash))
    })();
    if written.is_err() {
        settle(std::fs::remove_file(&tmp), &tmp);
    }
    written
}

/// Put the images `copy` keeps beside it (in the folder `images`) back into it, so it opens as any
/// other copy. Returns how many of its images were missing or damaged and are left out; `None`
/// when that failed (the copy is left as it was).
fn join_images(copy: &Path, images: &Path) -> Option<usize> {
    let tmp = copy.with_extension("tmp");
    let joined = (|| -> Result<Option<usize>, String> {
        let source = BufReader::new(open_regular(copy, figcraft_engine::cmd::file::MAX_DOCUMENT_FILE).map_err(|e| e.to_string())?);
        let mut out = BufWriter::new(create_private(&tmp).map_err(|e| e.to_string())?);
        let Some(left_out) =
            figcraft_format::join_images_beside(source, |hash| read_image(&images.join(hash)), &mut out).map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        out.into_inner().map_err(|e| e.error().to_string())?;
        std::fs::rename(&tmp, copy).map_err(|e| e.to_string())?;
        for hash in &left_out {
            log::warn!("recovery: image {hash} of {} is missing or damaged: it is left out", copy.display());
        }
        Ok(Some(left_out.len()))
    })();
    match joined {
        Ok(Some(left_out)) => Some(left_out),
        // It holds its images itself.
        Ok(None) => {
            settle(std::fs::remove_file(&tmp), &tmp);
            Some(0)
        }
        Err(error) => {
            log::warn!("recovery: can't put the images back into {}: {error}", copy.display());
            settle(std::fs::remove_file(&tmp), &tmp);
            None
        }
    }
}

/// The bytes of the image file at `path` (`None` when it can't be read or is larger than an
/// archive member may be, or isn't a regular file).
fn read_image(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular(path, figcraft_format::MAX_MEMBER).ok()?.take(figcraft_format::MAX_MEMBER.saturating_add(1)).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= figcraft_format::MAX_MEMBER).then_some(bytes)
}

/// Open the file at `path` for reading when it is a regular file of at most `max` bytes, as the
/// app's file reader does: looked at before opening (opening a pipe waits for whoever writes it)
/// and again once open (the path could have been swapped in between).
fn open_regular(path: &Path, max: u64) -> std::io::Result<File> {
    let check = |meta: std::fs::Metadata| {
        if !meta.is_file() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "isn't a regular file, so it isn't read"));
        }
        if meta.len() > max {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("is larger than the {max} bytes allowed here")));
        }
        Ok(())
    };
    check(std::fs::metadata(path)?)?;
    let f = File::open(path)?;
    check(f.metadata()?)?;
    Ok(f)
}

/// Create (or cut back) the file at `path`, readable by its owner only on Unix.
fn create_private(path: &Path) -> std::io::Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true).mode(0o600);
        let f = opts.open(path)?;
        // `mode` applies to a new file only: one that was there keeps its mode unless set.
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(f)
    }
    #[cfg(not(unix))]
    {
        File::create(path)
    }
}

/// Write `bytes` to `path`, created (or cut back) readable by its owner only on Unix.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    create_private(path)?.write_all(bytes)
}

/// [`recover_all`], for a start that keeps nothing waiting: how many documents came back as
/// unsaved copies.
#[cfg(test)]
pub fn recover(root: &Path, s: &mut Session) -> usize {
    recover_all(root, s).copies
}

/// Test hook: wait, up to a deadline, until no folder under `root` looks held. Another test's
/// child between its `fork` and its `exec` can hold an ended run's lock for longer than
/// `LOCK_WAIT` on a loaded machine (#3015).
#[cfg(test)]
pub fn wait_for_ended_runs(root: &Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let held =
        || std::fs::read_dir(root).into_iter().flatten().flatten().any(|e| matches!(lock_folder(&e.path()), Err(std::fs::TryLockError::WouldBlock)));
    while held() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Open the copies left by runs that ended without closing (folders under `root` whose lock is
/// free, and copies directly in `root` from older versions) as unsaved documents. Each is kept
/// until this run has its own copy of the document ([`Recovered::waiting`]); a copy of one of your
/// online files, while its file is joined again. A copy that can't be read stays where it is.
pub fn recover_all(root: &Path, s: &mut Session) -> Recovered {
    let mut out = Recovered::default();
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    // `of`: its file and stamp ([`file_of`]), and `online` its online note ([`online_note`]), read
    // before its images are put back.
    let mut open = |file: &Path, lock: Option<&Arc<File>>, s: &mut Session, (of, stamp): (Option<String>, Option<String>), online: Option<String>| {
        if file.extension().is_none_or(|e| e != "figcraft") {
            return;
        }
        // One of your online files comes back from its server, its copy kept until then.
        if let Some((session, lock)) = lock.and_then(|l| Some((rejoin_online(file, online.as_deref()?, s)?, l))) {
            out.waiting.push(Waiting { until: Until::Session(session), copy: file.to_path_buf(), _lock: Some(lock.clone()) });
            return;
        }
        let params = json!({"path": file.to_string_lossy(), "file": of, "stamp": stamp});
        if let Ok(r) = s.execute("file.recover", &params) {
            out.copies += 1;
            // Its tab: a new one, or the file's own when it was open already.
            if let Some(uid) = r.get("index").and_then(serde_json::Value::as_u64).and_then(|i| s.docs.get(i as usize)).map(|d| d.uid) {
                out.waiting.push(Waiting { until: Until::Copied(uid), copy: file.to_path_buf(), _lock: lock.cloned() });
            }
        }
    };
    let (mut free, mut held) = (Vec::new(), Vec::new());
    for e in entries.flatten() {
        let path = e.path();
        if !path.is_dir() {
            let of = file_of(&path);
            open(&path, None, s, of, None);
            continue;
        }
        // Still running (another window of the app), or not ours to take.
        match lock_folder(&path) {
            Ok(lock) => free.push((path, lock)),
            Err(std::fs::TryLockError::WouldBlock) => held.push(path),
            Err(error) => log::warn!("recovery: can't lock {}: {error}", path.display()),
        }
    }
    // A child between its `fork` and its `exec` shares the run's open descriptors, and a `flock`
    // lasts while any of them is open, so an ended run's folder can look held for a moment. Wait
    // once, however many folders are held, and try those again (#334). Windows doesn't pass the
    // lock to child processes.
    #[cfg(unix)]
    if !held.is_empty() {
        std::thread::sleep(LOCK_WAIT);
        free.extend(held.into_iter().filter_map(|path| match lock_folder(&path) {
            Ok(lock) => Some((path, lock)),
            Err(std::fs::TryLockError::WouldBlock) => None,
            Err(error) => {
                log::warn!("recovery: can't lock {}: {error}", path.display());
                None
            }
        }));
    }
    // Images that were missing or damaged beside their copies.
    let mut lost = 0;
    for (path, lock) in free {
        let lock = Arc::new(lock);
        let files: Vec<PathBuf> = std::fs::read_dir(&path).into_iter().flatten().flatten().map(|f| f.path()).collect();
        for f in &files {
            if f.extension().is_some_and(|e| e == "tmp") {
                // A copy cut off mid-write; the one before it is still there.
                settle(std::fs::remove_file(f), f);
            } else if f.extension().is_some_and(|e| e == "figcraft") {
                let of = file_of(f);
                let online = online_note(f);
                // A copy whose images can't be put back stays as it is, for the next start.
                if let Some(left_out) = join_images(f, &path.join(IMAGES)) {
                    lost += left_out;
                    // A copy that lost images isn't the whole document: it comes back with no
                    // path, so a save can't replace the file, which still has them.
                    let of = if left_out > 0 { (None, None) } else { of };
                    // Its note follows it, now that it holds its images, should it stay for a
                    // later start; failing that, it comes back then with no path.
                    if let (Some(file), stamp) = &of {
                        let text = stamp.as_ref().map_or_else(|| file.clone(), |stamp| format!("{file}\n{stamp}"));
                        let note = f.with_extension(FILE);
                        if read_copy(f).and_then(|bytes| write_file_note(&note, &bytes, Some(&text))).is_err() {
                            settle(std::fs::remove_file(&note), &note);
                        }
                    }
                    // So does its online note; one written for another copy goes.
                    let note = f.with_extension(ONLINE);
                    let kept = online.as_deref().is_some_and(|text| {
                        read_copy(f).and_then(|bytes| write_bound_note(&note, &figcraft_format::image_hash(&bytes), text)).is_ok()
                    });
                    if !kept {
                        settle(std::fs::remove_file(&note), &note);
                    }
                    open(f, Some(&lock), s, of, online);
                }
            }
        }
        // The notes go with their copies (one whose copy stays, stays with it).
        for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == ONLINE || e == FILE) && !f.with_extension("figcraft").exists()) {
            settle(std::fs::remove_file(f), f);
        }
        // Empty now unless a copy couldn't be read, or is kept (its lock held).
        if Arc::strong_count(&lock) == 1 {
            drop(lock);
            remove_unused_images(&path);
            let lock_file = path.join(LOCK);
            settle(std::fs::remove_file(&lock_file), &lock_file);
            settle(std::fs::remove_dir(&path), &path);
        }
    }
    // The documents open without them: the app says so.
    if lost > 0 {
        s.message = Some(match lost {
            1 => "Recovered documents: an image was missing or damaged and is left out".to_string(),
            n => format!("Recovered documents: {n} images were missing or damaged and are left out"),
        });
    }
    out
}
