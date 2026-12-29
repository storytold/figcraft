//! Recovery copies in the browser. The browser build can't catch a panic (wasm32 always aborts),
//! so a command or frame that panics ends the page instead of failing as on the desktop. The page
//! follows its files with unsaved changes after every frame ([`Unsaved::follow`]: cheap shared
//! copies, taken only when a file changed); the panic hook adds them to the list in the page's local
//! storage ([`add`]) before the page stops, and the next page opens them again as unsaved files
//! ([`restore`], `file.recover`), as the desktop app does with its recovery copies.

use std::sync::Arc;

use base64::Engine as _;
use figcraft_engine::branches::{needs_copy, recovery_copy, stamp};
use figcraft_engine::doc::Document;
use figcraft_engine::{DocState, Session};
use figcraft_format::{Branch, Version};
use serde_json::json;

/// The most text a page's local storage may take in a list of copies: browsers give it about 5 MB,
/// so this leaves room for one that gives more.
const MOST_KEPT: u64 = 10 * 1024 * 1024;

/// Whether a file of `bytes` may fit in the storage, as base64. Asked before its copy is made: that
/// takes several times the file's memory, and running out of it in the panic hook ends the page
/// before the store gets the document.
fn may_fit(bytes: u64) -> bool {
    bytes.saturating_mul(4) / 3 <= MOST_KEPT
}

/// A file with unsaved changes as of the last frame.
struct Copy {
    uid: u64,
    /// [`stamp`]: the revisions this copy is of.
    stamp: Vec<u64>,
    doc: Arc<Document>,
    versions: Vec<Version>,
    branches: Vec<Branch>,
}

impl Copy {
    fn of(s: &Session, d: &DocState) -> Self {
        let (doc, versions, branches) = recovery_copy(s, d);
        Self { uid: d.uid, stamp: stamp(s, d), doc, versions, branches }
    }

    /// A `.figcraft` file in base64, made without a thumbnail: drawing may be what stopped the page.
    /// None for one the storage can't have room for.
    fn file(&self) -> Option<String> {
        if !may_fit(figcraft_format::known_size(&self.doc, &self.versions, &self.branches)) {
            return None;
        }
        let bytes = figcraft_format::save_bytes_with_history(&self.doc, None, &self.versions, &self.branches).ok()?;
        Some(base64::engine::general_purpose::STANDARD.encode(bytes))
    }
}

/// The page's files with unsaved changes, as of the last frame.
#[derive(Default)]
pub struct Unsaved(Vec<Copy>);

impl Unsaved {
    /// Catch up with `s`: a file that changed is taken again, the others are kept as they are.
    pub fn follow(&mut self, s: &Session) {
        let mut before = std::mem::take(&mut self.0);
        for d in s.docs.iter().filter(|d| needs_copy(s, d)) {
            let now = stamp(s, d);
            let copy = match before.iter().position(|c| c.uid == d.uid && c.stamp == now) {
                Some(i) => before.swap_remove(i),
                None => Copy::of(s, d),
            };
            self.0.push(copy);
        }
    }

    /// What a page that stopped has to keep: the copy of its own document, in the tab `document`,
    /// apart from the others'.
    pub fn split(&mut self, document: Option<u64>) -> Copies {
        let own = self.0.iter().find(|c| Some(c.uid) == document).and_then(Copy::file);
        if let Some(uid) = document {
            self.leave_out(uid);
        }
        Copies { document: own, others: self.count(), files: self.files() }
    }

    /// [`split`](Self::split) where the document's file takes about `size` bytes: no copy is made of
    /// one the storage can't have room for.
    pub fn split_sized(&mut self, document: Option<u64>, size: u64) -> Copies {
        let Some(uid) = document.filter(|_| !may_fit(size)) else { return self.split(document) };
        self.leave_out(uid);
        self.split(None)
    }

    /// Leave out the tab `uid`.
    pub fn leave_out(&mut self, uid: u64) {
        self.0.retain(|c| c.uid != uid);
    }

    /// How many files have unsaved changes.
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// Each file as a saved `.figcraft` file in base64 (one that can't be written, or is too large to
    /// be kept, is left out).
    pub fn files(&self) -> Vec<String> {
        self.0.iter().filter_map(Copy::file).collect()
    }
}

/// The recovery copies of a page that stopped ([`Unsaved::split`]), as files.
#[derive(Default)]
pub struct Copies {
    /// The page's own document, when it has unsaved changes and may fit in the storage.
    pub document: Option<String>,
    /// How many other files have unsaved changes.
    pub others: usize,
    /// Those of them that could be written.
    pub files: Vec<String>,
}

/// Keep as many of `files` as the storage takes, in order: `put` stores the list's JSON and says
/// whether it fitted (a refused write leaves what was stored before). Returns how many were kept.
pub fn store(files: Vec<String>, mut put: impl FnMut(&str) -> bool) -> usize {
    let mut kept = Vec::new();
    for f in files {
        kept.push(f);
        if !put(&json!(kept).to_string()) {
            kept.pop();
        }
    }
    kept.len()
}

/// Where a list of recovery copies is kept. Other tabs of the page keep theirs in the same one.
pub trait Slot {
    fn read(&self) -> Option<String>;
    /// Keep `list` in place of what is there: false when it doesn't fit, which leaves that as it is.
    fn write(&self, list: &str) -> bool;
}

/// Add as many of `files` as fit, in order, behind the copies the list has already. Returns those
/// that didn't fit.
pub fn add(files: Vec<String>, slot: &impl Slot) -> Vec<String> {
    let doesnt_fit = |file: &String| {
        let there = copies(slot.read());
        let before = there.len();
        let mut tried = 0;
        let list = there.into_iter().chain([file.clone()]).collect();
        // The copies already there fit: only the list with the new one behind them is written.
        let kept = store(list, |list| {
            tried += 1;
            tried <= before || slot.write(list)
        });
        kept == before
    };
    files.into_iter().filter(doesnt_fit).collect()
}

/// Take one copy of `file` out of the list. The others stay, those of other tabs too.
pub fn take_out(file: &str, slot: &impl Slot) {
    let mut there = copies(slot.read());
    if let Some(at) = there.iter().position(|c| c == file) {
        there.remove(at);
        slot.write(&json!(there).to_string());
    }
}

/// The copies in a stored list; none when it holds junk.
fn copies(list: Option<String>) -> Vec<String> {
    list.and_then(|l| serde_json::from_str(&l).ok()).unwrap_or_default()
}

/// Open the copies the last page kept (`kept`: the list as it was stored, if any) as files with
/// unsaved changes. Returns how many came back; junk in the storage is skipped.
pub fn restore(s: &mut Session, kept: Option<String>) -> usize {
    let files = copies(kept);
    files.iter().filter(|f| s.execute("file.recover", &json!({"data": f})).is_ok()).count()
}

/// At start, open the copies the last page kept when this page `opens` them: `take` reads them and
/// removes them from the storage. A page that doesn't (a host's page, one that only presents)
/// leaves them in place for the editor page they belong to. Returns how many came back.
pub fn reopen(s: &mut Session, opens: bool, take: impl FnOnce() -> Option<String>) -> usize {
    if opens { restore(s, take()) } else { 0 }
}
