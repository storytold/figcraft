//! Confirmed saves: what the bridge ([`crate::host`]) knows about the files it handed a host page,
//! kept apart from the browser so every step is testable without one (like [`crate::hostmode`]).
//!
//! A host that confirms saves (`?save=managed`, [`crate::query::confirms_saves`]) gets each
//! Save and Save As of the document with an `id` and answers `saved` with that `id` once it stored
//! the file. Until then the document keeps its unsaved changes. Only one document save waits at a
//! time: a newer one replaces it, and an answer for any other `id` (an older save, a repeat, one
//! the host made up) is ignored. A save the host doesn't answer within the timeout counts as not
//! stored. A file the host opens forgets the save still waiting, so a late answer can't touch
//! the file opened since.
//!
//! The bridge also tracks which tab owns the host's file ([`HostSaves::file_of`]). A Save As
//! becomes that tab's file once the host confirms it. A failed Save As keeps the previous file,
//! and saving another tab never overwrites it under the same name.

/// How long a document save waits for the host's answer before it counts as not stored.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

/// A document save handed to the host and not answered yet.
#[derive(Debug)]
pub struct PendingSave<F> {
    /// The `id` the save carried; the host's `saved` names it.
    pub id: String,
    /// The file name it went out under.
    pub name: String,
    /// The tab (document uid) it saved.
    pub doc: u64,
    /// It went out as `saveAs: true`: confirmed, it becomes the document's file.
    pub save_as: bool,
    /// When it was handed over, in the caller's clock (milliseconds).
    pub started_at_ms: u64,
    /// The document as handed over. In the app this is its `FileSnapshot` (the tab's uid, its
    /// revision and contents), which marks the document saved as of the snapshot once confirmed.
    pub file: F,
}

/// A document save just handed to [`HostSaves::start`]: what to post with it.
#[derive(Debug, PartialEq, Eq)]
pub struct Started {
    pub id: String,
    pub save_as: bool,
}

/// The bridge's record of the document's file and the save waiting for the host.
#[derive(Debug)]
pub struct HostSaves<F> {
    host_file: Option<String>,
    /// The tab `host_file` belongs to; `None` while it is still opening, or when it became none.
    host_doc: Option<u64>,
    /// The ticket of the host's file still opening ([`opened`](Self::opened)).
    opening: Option<u64>,
    /// The last ticket handed out. Never reset, so a ticket is never used twice on a page.
    next_open: u64,
    /// The number in the next save's `id`. Never reset, so an `id` is never used twice on a page.
    next_id: u64,
    pending: Option<PendingSave<F>>,
    timeout_ms: u64,
}

impl<F> Default for HostSaves<F> {
    fn default() -> Self {
        Self::new(DEFAULT_TIMEOUT_MS)
    }
}

impl<F> HostSaves<F> {
    pub fn new(timeout_ms: u64) -> Self {
        Self { host_file: None, host_doc: None, opening: None, next_open: 0, next_id: 1, pending: None, timeout_ms }
    }

    /// How long a save waits for its answer, in milliseconds.
    pub fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }

    /// The file the host opened, or the one the last confirmed (or, without confirmation, posted)
    /// Save As made.
    pub fn host_file(&self) -> Option<&str> {
        self.host_file.as_deref()
    }

    /// [`host_file`](Self::host_file) when it is the file of the tab `doc` (a document uid): a
    /// Save of that tab keeps its name. Any other tab has none.
    pub fn file_of(&self, doc: u64) -> Option<&str> {
        self.host_file.as_deref().filter(|_| self.host_doc == Some(doc))
    }

    /// Whether a file named `name` goes out as `saveAs: true` now ([`crate::hostmode::save_as`]).
    /// `doc`: the tab whose own file it is, if it is one. Only the tab the host's file belongs to
    /// saves that file (`saveAs: false`): another document under the same name (a document named
    /// like it, or a file handed over for no tab) is a new file, so it never silently replaces
    /// the host's.
    pub fn save_as(&self, name: &str, doc: Option<u64>, force_save_as: bool) -> bool {
        let own = doc.is_some() && doc == self.host_doc;
        force_save_as || crate::hostmode::save_as(name, self.host_file.as_deref().filter(|_| own))
    }

    /// A Save As went to a host that doesn't confirm saves: `name` is the file of the tab `doc`
    /// now (`None`: a file handed over for no tab, so no tab has the host's file).
    pub fn adopt(&mut self, name: &str, doc: Option<u64>) {
        self.host_file = Some(name.to_string());
        self.host_doc = doc;
        self.opening = None;
    }

    /// The host sent the file `name` to open: it is the document's file now, and the tab that
    /// open makes is its tab ([`open_done`](Self::open_done) with [`opening`](Self::opening)'s
    /// ticket); until then no tab has it. A save still waiting was for the document open before,
    /// so it is forgotten and returned; its answer, if one comes, is ignored, and that document
    /// keeps its unsaved changes.
    pub fn opened(&mut self, name: &str) -> Option<PendingSave<F>> {
        self.host_file = Some(name.to_string());
        self.host_doc = None;
        self.next_open += 1;
        self.opening = Some(self.next_open);
        self.pending.take()
    }

    /// The ticket of the host's file still opening ([`opened`](Self::opened)), if one is.
    pub fn opening(&self) -> Option<u64> {
        self.opening
    }

    /// The open with the ticket `ticket` ran and made the tab `doc` (`None`: it opened none). Only
    /// the latest host open counts: the file of an older one (another file the host sent since)
    /// or one a Save As has replaced meanwhile isn't the host's file, so its tab gets none.
    pub fn open_done(&mut self, ticket: u64, doc: Option<u64>) {
        if self.opening == Some(ticket) {
            self.opening = None;
            self.host_doc = doc;
        }
    }

    /// A Save or Save As of the tab `doc` as `file`, under `name`, handed over at `now_ms`: the
    /// `id` and `saveAs` to post it with. A save still waiting is replaced, so its answer is ignored.
    pub fn start(&mut self, name: &str, doc: u64, file: F, now_ms: u64, force_save_as: bool) -> Started {
        let id = format!("save-{}", self.next_id);
        self.next_id += 1;
        let save_as = self.save_as(name, Some(doc), force_save_as);
        self.pending = Some(PendingSave { id: id.clone(), name: name.to_string(), doc, save_as, started_at_ms: now_ms, file });
        Started { id, save_as }
    }

    /// The host's `saved` for `id`: the save it confirms, when that is the one waiting. A Save As
    /// becomes the document's file now. Any other `id` changes nothing.
    pub fn saved(&mut self, id: &str) -> Option<PendingSave<F>> {
        let save = self.take(id)?;
        if save.save_as {
            self.host_file = Some(save.name.clone());
            self.host_doc = Some(save.doc);
            self.opening = None;
        }
        Some(save)
    }

    /// The save `id` could not be stored (the post failed, or the host refused it): the save,
    /// when that is the one waiting. The document's file stays as it was. Any other `id` changes
    /// nothing.
    pub fn failed(&mut self, id: &str) -> Option<PendingSave<F>> {
        self.take(id)
    }

    /// The save waiting since longer than the timeout at `now_ms`, which then counts as failed.
    pub fn expire(&mut self, now_ms: u64) -> Option<PendingSave<F>> {
        let waiting = self.pending.as_ref()?;
        if now_ms.saturating_sub(waiting.started_at_ms) < self.timeout_ms {
            return None;
        }
        self.pending.take()
    }

    /// How long from `now_ms` until the waiting save times out (so the app wakes then), or
    /// `None` when none waits.
    pub fn wait_ms(&self, now_ms: u64) -> Option<u64> {
        let waiting = self.pending.as_ref()?;
        Some((waiting.started_at_ms.saturating_add(self.timeout_ms)).saturating_sub(now_ms))
    }

    fn take(&mut self, id: &str) -> Option<PendingSave<F>> {
        if self.pending.as_ref().is_some_and(|p| p.id == id) { self.pending.take() } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The document as handed over: in these tests, a label for the revision saved.
    type Saves = HostSaves<&'static str>;

    fn opened(name: &str) -> Saves {
        let mut saves = Saves::default();
        assert!(saves.opened(name).is_none());
        saves.open_done(saves.opening().unwrap(), Some(1));
        saves
    }

    #[test]
    fn explicit_save_as_of_the_current_file_asks_the_host_for_a_new_name() {
        let mut saves = opened("Poster.figcraft");
        assert!(saves.save_as("Poster.figcraft", Some(1), true), "an immediate Save As");
        let started = saves.start("Poster.figcraft", 1, "r1", 0, true);
        assert!(started.save_as);
        saves.saved(&started.id).unwrap();
        assert!(!saves.start("Poster.figcraft", 1, "r2", 1, false).save_as);
    }

    #[test]
    fn each_save_gets_an_id_of_its_own() {
        let mut saves = opened("Poster.figcraft");
        let first = saves.start("Poster.figcraft", 1, "r1", 0, false).id;
        let second = saves.start("Poster.figcraft", 1, "r2", 0, false).id;
        assert_ne!(first, second);
        saves.opened("Other.figcraft");
        let third = saves.start("Other.figcraft", 1, "r3", 0, false).id;
        assert!(third != first && third != second, "opening a file doesn't start the ids over");
    }

    #[test]
    fn a_confirmed_save_hands_back_what_was_saved() {
        let mut saves = opened("Poster.figcraft");
        let started = saves.start("Poster.figcraft", 1, "r1", 5, false);
        assert!(!started.save_as, "a Save of the host's own file");
        let save = saves.saved(&started.id).expect("the waiting save");
        assert_eq!((save.file, save.name.as_str(), save.started_at_ms), ("r1", "Poster.figcraft", 5));
        assert!(saves.wait_ms(5).is_none(), "nothing waits any more");
        assert!(saves.saved(&started.id).is_none(), "a repeated answer changes nothing");
    }

    #[test]
    fn a_save_as_becomes_the_document_s_file_only_once_confirmed() {
        let mut saves = opened("Poster.figcraft");
        let started = saves.start("Poster 2.figcraft", 1, "r1", 0, false);
        assert!(started.save_as);
        assert_eq!(saves.host_file(), Some("Poster.figcraft"), "not before the host stored it");
        saves.saved(&started.id);
        assert_eq!(saves.host_file(), Some("Poster 2.figcraft"));
        assert!(!saves.start("Poster 2.figcraft", 1, "r2", 0, false).save_as, "the next Save is of that file");
    }

    #[test]
    fn a_failed_save_as_leaves_the_document_s_file_so_a_retry_is_still_a_save_as() {
        let mut saves = opened("Poster.figcraft");
        let started = saves.start("Poster 2.figcraft", 1, "r1", 0, false);
        let save = saves.failed(&started.id).expect("the waiting save");
        assert_eq!(save.file, "r1");
        assert_eq!(saves.host_file(), Some("Poster.figcraft"));
        assert!(saves.start("Poster 2.figcraft", 1, "r1", 0, false).save_as);
    }

    #[test]
    fn answers_for_other_ids_change_nothing() {
        let mut saves = opened("Poster.figcraft");
        let started = saves.start("Poster 2.figcraft", 1, "r1", 0, false);
        for id in ["", "save-0", "save-99", "Save-1 ", "nonsense"] {
            assert!(saves.saved(id).is_none(), "{id:?}");
            assert!(saves.failed(id).is_none(), "{id:?}");
        }
        assert_eq!(saves.host_file(), Some("Poster.figcraft"));
        assert!(saves.saved(&started.id).is_some(), "the real answer still counts");
    }

    #[test]
    fn a_newer_save_replaces_the_one_waiting() {
        let mut saves = opened("Poster.figcraft");
        let older = saves.start("Poster 2.figcraft", 1, "r1", 0, false);
        let newer = saves.start("Poster.figcraft", 1, "r2", 10, false);
        assert!(saves.saved(&older.id).is_none(), "a late answer for the older save is ignored");
        assert!(saves.failed(&older.id).is_none());
        assert_eq!(saves.host_file(), Some("Poster.figcraft"), "the older Save As never became the file");
        assert_eq!(saves.saved(&newer.id).map(|s| s.file), Some("r2"));
    }

    #[test]
    fn a_save_left_unanswered_times_out() {
        let mut saves = Saves::new(1_000);
        saves.opened("Poster.figcraft");
        let started = saves.start("Poster 2.figcraft", 1, "r1", 100, false);
        assert!(saves.expire(100).is_none());
        assert!(saves.expire(1_099).is_none(), "still inside the timeout");
        let remaining = saves.wait_ms(600).expect("a save waits");
        assert!(remaining > 0 && remaining < saves.timeout_ms(), "{remaining}");
        let save = saves.expire(1_100).expect("timed out");
        assert_eq!(save.file, "r1");
        assert_eq!(saves.host_file(), Some("Poster.figcraft"), "a timed-out Save As isn't the file");
        assert!(saves.saved(&started.id).is_none(), "an answer after the timeout is ignored");
        assert!(saves.expire(5_000).is_none() && saves.wait_ms(5_000).is_none());
    }

    #[test]
    fn a_clock_that_goes_back_does_not_end_the_wait_early() {
        let mut saves = Saves::new(1_000);
        saves.start("Untitled.figcraft", 1, "r1", 500, false);
        assert!(saves.expire(0).is_none());
        assert!(saves.wait_ms(0).is_some_and(|w| w >= saves.timeout_ms()));
    }

    #[test]
    fn opening_a_file_forgets_the_save_still_waiting() {
        let mut saves = opened("Poster.figcraft");
        let started = saves.start("Poster 2.figcraft", 1, "r1", 0, false);
        let dropped = saves.opened("Other.figcraft").expect("the save that waited");
        assert_eq!(dropped.file, "r1");
        assert!(saves.saved(&started.id).is_none(), "its late answer is ignored");
        assert_eq!(saves.host_file(), Some("Other.figcraft"), "and can't rename the file opened since");
        assert!(saves.expire(u64::MAX).is_none());
    }

    #[test]
    fn without_confirmation_a_save_as_is_the_document_s_file_once_posted() {
        let mut saves = Saves::default();
        assert!(saves.save_as("Untitled.figcraft", Some(1), false), "the host never sent a file");
        saves.adopt("Untitled.figcraft", Some(1));
        assert!(!saves.save_as("Untitled.figcraft", Some(1), false));
        assert!(!saves.save_as("Untitled.png", Some(1), false), "an export is never the document's file");
        assert_eq!(saves.file_of(1), Some("Untitled.figcraft"));
    }

    /// Another document whose own name matches the host's file (a new file named like it) is a
    /// new file to the host, never a Save of the host's: with or without confirmed saves.
    #[test]
    fn another_document_under_the_host_s_file_name_is_a_new_file() {
        let mut saves = opened("Poster.figcraft");
        assert!(!saves.save_as("Poster.figcraft", Some(1), false), "the host's own tab saves its file");
        assert!(saves.save_as("Poster.figcraft", Some(2), false), "without confirmation: another tab");
        assert!(saves.save_as("poster.FIGCRAFT", Some(2), false), "names compare without case");
        assert!(saves.save_as("Poster.figcraft", None, false), "a file handed over for no tab");
        assert!(!saves.save_as("Poster.png", Some(2), false), "an export is still no document file");
        let started = saves.start("Poster.figcraft", 2, "other", 0, false);
        assert!(started.save_as, "with confirmation: another tab");
        assert_eq!(saves.file_of(1), Some("Poster.figcraft"), "the host's tab keeps its file until the host stores the new one");
        saves.saved(&started.id);
        assert_eq!((saves.file_of(2), saves.file_of(1)), (Some("Poster.figcraft"), None), "stored, the new file is that tab's");
    }

    #[test]
    fn a_host_file_still_opening_is_saved_by_no_tab() {
        let mut saves = Saves::default();
        saves.opened("Poster.figcraft");
        assert!(saves.save_as("Poster.figcraft", Some(1), false), "no tab has it yet");
    }

    #[test]
    fn the_host_s_file_belongs_to_the_tab_its_open_made() {
        let mut saves = Saves::default();
        saves.opened("Poster.figcraft");
        let ticket = saves.opening().expect("an open waits");
        assert_eq!(saves.file_of(7), None, "no tab has it while it is still opening");
        saves.open_done(ticket, Some(7));
        assert_eq!(saves.file_of(7), Some("Poster.figcraft"));
        assert_eq!(saves.opening(), None);
        saves.open_done(ticket, Some(8));
        assert_eq!((saves.file_of(7), saves.file_of(8)), (Some("Poster.figcraft"), None), "a ticket counts once");
    }

    #[test]
    fn a_host_file_that_opened_no_tab_belongs_to_none() {
        let mut saves = opened("Poster.figcraft");
        saves.opened("Broken.figcraft");
        saves.open_done(saves.opening().unwrap(), None);
        assert_eq!(saves.file_of(1), None, "the tab of the file before isn't this file's");
        assert_eq!(saves.host_file(), Some("Broken.figcraft"));
    }

    /// Two files from the host open one after the other, and the second fails: the first one's
    /// tab doesn't take the second name, and neither does anything opened afterwards.
    #[test]
    fn only_the_latest_host_open_names_a_tab() {
        let mut saves = Saves::default();
        saves.opened("First.figcraft");
        let first = saves.opening().unwrap();
        saves.opened("Second.figcraft");
        let second = saves.opening().unwrap();
        assert_ne!(first, second);
        saves.open_done(first, Some(4));
        assert_eq!(saves.file_of(4), None, "the first file was replaced by the second");
        saves.open_done(second, None);
        assert_eq!(saves.file_of(4), None, "the second file opened no tab");
    }

    #[test]
    fn a_save_as_while_the_host_s_file_opens_keeps_its_tab() {
        let mut saves = opened("Poster.figcraft");
        saves.opened("Other.figcraft");
        let ticket = saves.opening().unwrap();
        saves.adopt("Mine.figcraft", Some(2));
        saves.open_done(ticket, Some(3));
        assert_eq!((saves.file_of(2), saves.file_of(3)), (Some("Mine.figcraft"), None));
    }

    #[test]
    fn a_save_as_moves_the_host_s_file_to_the_tab_it_saved() {
        let mut saves = opened("Poster.figcraft");
        let started = saves.start("Other.figcraft", 2, "r1", 0, false);
        saves.saved(&started.id);
        assert_eq!((saves.file_of(2), saves.file_of(1)), (Some("Other.figcraft"), None));
        saves.adopt("Third.figcraft", Some(5));
        assert_eq!((saves.file_of(5), saves.file_of(2)), (Some("Third.figcraft"), None));
        saves.adopt("Plugin.figcraft", None);
        assert_eq!(saves.file_of(5), None, "a file handed over for no tab belongs to none");
    }
}
