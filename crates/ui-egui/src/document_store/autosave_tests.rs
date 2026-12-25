use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use figcraft_engine::{Session, textedit};
use serde_json::{Value, json};

use super::autosave::{SAVE_AFTER_IDLE_SECS, SAVE_AT_LEAST_EVERY_SECS};
use super::{
    AutosavePolicy, Conflict, DocKey, DocumentAutosave, DocumentStore, Ended, Opening, Revisions, SaveState, Stamp, StoreError, StoreReply, Ticket,
    Tickets, Trouble,
};

const FAILED: Ended = Ended::Failed(Trouble::Other);

/// When `p`'s next save is due, waiting from `now`.
fn next(p: &AutosavePolicy, now: f64) -> f64 {
    let at = now + p.wait(now).expect("a save waits for the clock");
    assert!(p.due(at), "not due once the wait is over");
    at
}

#[test]
fn a_save_waits_for_a_pause_and_a_change_restarts_the_wait() {
    let mut p = AutosavePolicy::default();
    p.changed(0.0);
    assert!(!p.due(0.0));
    let first = next(&p, 0.0);
    p.changed(first / 2.0);
    assert!(!p.due(first), "a change restarts the wait");
    assert!(next(&p, first) > first);
    assert_eq!(p.state(), SaveState::Saving);
}

#[test]
fn changes_that_keep_coming_are_saved_all_the_same() {
    let mut p = AutosavePolicy::default();
    let mut now = 0.0;
    while !p.due(now) {
        assert!(now <= SAVE_AT_LEAST_EVERY_SECS, "no save by {now} s");
        p.changed(now);
        now += SAVE_AFTER_IDLE_SECS / 2.0;
    }
}

#[test]
fn one_save_comes_due_at_a_time_and_changes_made_during_it_are_saved_next() {
    let mut p = AutosavePolicy::default();
    p.changed(0.0);
    let start = next(&p, 0.0);
    p.started(start);
    p.changed(start);
    let long_after = start + 10.0 * SAVE_AT_LEAST_EVERY_SECS;
    assert!(!p.due(long_after), "a second save while the first runs");
    p.finished(long_after, Ended::Stored);
    assert_eq!(p.state(), SaveState::Saving, "the change made during the save is still unsaved");
    assert!(p.due(long_after));
    p.started(long_after);
    p.finished(long_after, Ended::Stored);
    assert_eq!(p.state(), SaveState::Saved);
    assert_eq!(p.wait(long_after), None);
}

#[test]
fn failed_saves_keep_their_changes_and_are_tried_less_and_less_often_but_never_given_up() {
    let mut p = AutosavePolicy::default();
    p.changed(0.0);
    let mut now = next(&p, 0.0);
    let mut waits = Vec::new();
    for _ in 0..10 {
        p.started(now);
        p.finished(now, FAILED);
        assert_eq!(p.state(), SaveState::Failing(Trouble::Other));
        assert!(!p.due(now), "a failed save waits");
        let at = next(&p, now);
        waits.push(at - now);
        now = at;
    }
    assert!(waits[1] > waits[0], "{waits:?}");
    assert!(waits.windows(2).all(|w| w[1] >= w[0]), "{waits:?}");
    assert_eq!(waits[8], waits[9], "the wait has a longest: {waits:?}");
    // A change meanwhile doesn't hurry or delay the next try.
    p.changed(now);
    assert!(p.due(now));
    p.started(now);
    p.finished(now, Ended::Stored);
    assert_eq!(p.state(), SaveState::Saved);
}

#[test]
fn a_save_asked_for_starts_at_once_even_after_a_failed_one_and_hurries_only_itself() {
    let mut p = AutosavePolicy::default();
    p.changed(0.0);
    p.save_now();
    assert!(p.due(0.0));
    p.started(0.0);
    p.finished(0.0, FAILED);
    assert!(!p.due(0.0), "a failed save waits again");
    p.save_now();
    assert!(p.due(0.0));
    p.started(0.0);
    p.finished(0.0, Ended::Stored);
    p.changed(0.0);
    assert!(!p.due(0.0), "the next change waits as usual");
}

#[test]
fn asking_to_save_with_nothing_unsaved_does_nothing() {
    let mut p = AutosavePolicy::default();
    p.save_now();
    assert!(!p.due(0.0));
    assert_eq!(p.wait(0.0), None);
    assert_eq!(p.state(), SaveState::Saved);
}

#[test]
fn after_a_conflict_nothing_is_saved_any_more() {
    let mut p = AutosavePolicy::default();
    p.changed(0.0);
    p.started(0.0);
    p.finished(0.0, Ended::Conflict(Conflict::Changed));
    p.changed(1.0);
    p.save_now();
    assert_eq!(p.state(), SaveState::Conflict(Conflict::Changed));
    assert!(!p.due(1000.0) && !p.waiting());
    assert_eq!(p.wait(1.0), None);
}

/// What is kept in memory: name, file and stamp by key.
type Docs = Rc<RefCell<HashMap<String, (String, Vec<u8>, Stamp)>>>;

/// The stamp of a record another page wrote without an id or a revision.
const UNSTAMPED: Stamp = Stamp { id: None, revision: 0 };

fn new_id() -> String {
    figcraft_engine::doc::NodeGuid::fresh().to_string()
}

/// A document's name and file.
type NamedFile = (String, Vec<u8>);

/// One tab's way into a store in memory. Its requests are answered only when the test says so,
/// like a real store's on a later frame.
#[derive(Default)]
struct Tab {
    waiting: Vec<(Ticket, DocKey, Option<NamedFile>)>,
    answered: Vec<(Ticket, Result<StoreReply, StoreError>)>,
    tickets: Tickets,
    revisions: Revisions,
    fail_saves: Option<StoreError>,
    fail_loads: Option<StoreError>,
}

#[derive(Clone, Default)]
struct MemoryStore {
    docs: Docs,
    tab: Rc<RefCell<Tab>>,
}

impl MemoryStore {
    /// The same documents as another tab sees them.
    fn another_tab(&self) -> Self {
        Self { docs: self.docs.clone(), tab: Rc::default() }
    }

    /// Answer every request made so far.
    fn settle(&self) {
        let (mut docs, mut tab) = (self.docs.borrow_mut(), self.tab.borrow_mut());
        for (ticket, key, save) in std::mem::take(&mut tab.waiting) {
            let kept = docs.get(key.as_str());
            let stamp = kept.map(|d| d.2.clone());
            let reply = match save {
                None => match tab.fail_loads.clone() {
                    Some(e) => Err(e),
                    None => {
                        let file = kept.map(|d| d.1.clone());
                        tab.revisions.note(&key, stamp);
                        Ok(StoreReply::Loaded(file))
                    }
                },
                Some(_) if tab.fail_saves.is_some() => Err(tab.fail_saves.clone().unwrap()),
                Some((name, bytes)) => tab.revisions.next(&key, stamp.as_ref(), new_id).map(|next| {
                    docs.insert(key.as_str().to_string(), (name, bytes, next.clone()));
                    tab.revisions.note(&key, Some(next));
                    StoreReply::Saved
                }),
            };
            tab.answered.push((ticket, reply));
        }
    }

    fn saves_waiting(&self) -> usize {
        self.tab.borrow().waiting.iter().filter(|(_, _, save)| save.is_some()).count()
    }

    fn kept(&self, key: &str) -> Option<figcraft_format::Loaded> {
        figcraft_format::load_bytes_with_versions(&self.docs.borrow().get(key)?.1).ok()
    }

    fn pages_kept(&self, key: &str) -> Option<usize> {
        Some(self.kept(key)?.doc.pages.len())
    }

    fn ask(&self, key: &DocKey, save: Option<NamedFile>) -> Ticket {
        let mut tab = self.tab.borrow_mut();
        let ticket = tab.tickets.issue();
        tab.waiting.push((ticket, key.clone(), save));
        ticket
    }
}

impl DocumentStore for MemoryStore {
    fn load(&mut self, key: &DocKey) -> Ticket {
        self.ask(key, None)
    }
    fn save(&mut self, key: &DocKey, name: &str, bytes: Vec<u8>) -> Ticket {
        self.ask(key, Some((name.to_string(), bytes)))
    }
    fn poll(&mut self) -> Vec<(Ticket, Result<StoreReply, StoreError>)> {
        std::mem::take(&mut self.tab.borrow_mut().answered)
    }
}

/// A store keeping, under `key`, a document of three pages named "Old name".
fn store_with_three_pages(key: &str) -> MemoryStore {
    let mut s = Session::new();
    s.execute("page.add", &json!({})).unwrap();
    s.execute("page.add", &json!({})).unwrap();
    s.execute("file.rename", &json!({"name": "Old name"})).unwrap();
    let bytes = figcraft_engine::cmd::file::file_bytes(s.ds().unwrap()).unwrap();
    let store = MemoryStore::default();
    store.docs.borrow_mut().insert(key.to_string(), ("Old name".to_string(), bytes, UNSTAMPED));
    store
}

/// A page with the document `store` keeps under "u/d" open, and its clock.
struct Page {
    s: Session,
    autosave: DocumentAutosave,
    store: MemoryStore,
    now: f64,
}

impl Page {
    fn asking(store: &MemoryStore, key: &str) -> Self {
        let autosave = DocumentAutosave::start(DocKey::new(key).unwrap(), "Poster".into(), Box::new(store.clone()));
        let mut page = Self { s: Session::empty(), autosave, store: store.clone(), now: 0.0 };
        page.frame();
        assert!(page.s.docs.is_empty() && page.autosave.state().is_none(), "opened before the store answered");
        store.settle();
        page.frame();
        page
    }

    fn open(store: &MemoryStore) -> Self {
        let page = Self::asking(store, "u/d");
        assert_eq!(page.autosave.opening(), None);
        page
    }

    fn frame(&mut self) -> Option<f64> {
        self.autosave.frame(&mut self.s, self.now)
    }

    /// A frame, and one more when the save it waits for is due.
    fn until_due(&mut self) {
        self.now += self.frame().expect("a save waits for the clock");
        self.frame();
    }

    /// Everything due is saved and answered.
    fn save(&mut self) {
        self.until_due();
        self.answer();
    }

    fn answer(&mut self) {
        self.store.settle();
        self.frame();
    }

    fn run(&mut self, cmd: &str, p: Value) -> Value {
        self.s.execute(cmd, &p).unwrap()
    }

    fn add_page(&mut self) {
        self.run("page.add", json!({}));
    }

    fn state(&self) -> SaveState {
        self.autosave.state().unwrap()
    }

    /// Start typing `text` in a new text layer, and don't stop.
    fn type_text(&mut self, text: &str) {
        let id = self.run("text.create", json!({"x": 0, "y": 0, "text": "A"}))["id"].clone();
        let id = serde_json::from_value(id).unwrap();
        self.frame();
        textedit::begin(&mut self.s, id, Some(1), false).unwrap();
        textedit::insert(&mut self.s, text).unwrap();
    }
}

fn has_text(doc: &figcraft_doc::Document, text: &str) -> bool {
    serde_json::to_string(doc).unwrap().contains(text)
}

#[test]
fn the_kept_document_opens_under_the_hosts_name_and_another_key_opens_empty() {
    let store = store_with_three_pages("user-a/d1");
    let mut page = Page::asking(&store, "user-a/d1");
    assert_eq!(page.s.docs.len(), 1);
    assert_eq!(page.s.docs[0].doc.pages.len(), 3);
    assert_eq!(page.s.docs[0].doc.name, "Poster");
    // The host's name alone is nothing of the user's to save.
    assert_eq!(page.frame(), None);
    assert!(!page.s.docs[0].is_dirty());

    let page = Page::asking(&store, "user-b/d1");
    assert_eq!(page.s.docs.len(), 1);
    assert_eq!(page.s.docs[0].doc.pages.len(), 1, "another key's document opened");
    assert_eq!(page.s.docs[0].doc.name, "Poster");
    assert_eq!(page.state(), SaveState::Saved);
    assert_eq!(store.pages_kept("user-a/d1"), Some(3));
}

#[test]
fn no_change_is_lost_to_failed_saves_or_to_edits_made_while_saving() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    page.add_page();
    page.until_due();
    assert_eq!(store.saves_waiting(), 1);

    // It fails; a page added while the next try waits rides on it.
    store.tab.borrow_mut().fail_saves = Some(StoreError::QuotaExceeded);
    page.answer();
    assert_eq!(page.state(), SaveState::Failing(Trouble::StorageFull));
    page.add_page();
    page.frame();
    assert_eq!(store.saves_waiting(), 0, "tried again without a wait");
    page.until_due();
    assert_eq!(store.saves_waiting(), 1);

    // It works; a page added while it runs is saved by the next one.
    store.tab.borrow_mut().fail_saves = None;
    page.add_page();
    page.frame();
    assert_eq!(store.saves_waiting(), 1, "a second save while one runs");
    page.answer();
    assert_eq!(store.pages_kept("u/d"), Some(3));
    assert_eq!(page.state(), SaveState::Saving);
    page.save();
    assert_eq!(store.pages_kept("u/d"), Some(4));
    assert_eq!(page.state(), SaveState::Saved);
    assert!(!page.s.docs[0].is_dirty());
}

#[test]
fn typed_text_is_saved_while_the_text_is_still_open() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    page.type_text(" sentence");
    page.frame();
    assert_eq!(page.state(), SaveState::Saving, "typed text shown as saved");
    page.save();
    assert!(page.s.docs[0].text_edit.is_some());
    assert!(has_text(&store.kept("u/d").unwrap().doc, "A sentence"));
    assert_eq!(page.state(), SaveState::Saved);
    textedit::insert(&mut page.s, " more").unwrap();
    page.save();
    assert!(has_text(&store.kept("u/d").unwrap().doc, "A sentence more"));
}

#[test]
fn typing_in_a_widgets_field_waits_for_its_plugin() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    let widget = page.run("node.create", json!({"type": "frame"}))["id"].clone();
    let widget = serde_json::from_value(widget).unwrap();
    page.type_text(" sentence");
    let id = page.s.docs[0].text_edit.as_ref().unwrap().id;
    let doc = page.s.docs[0].doc_mut();
    doc.reparent(id, widget, None).unwrap();
    doc.node_mut(widget).unwrap().plugin_data.insert("figcraft.widget".into(), "test.plugin".into());
    doc.node_mut(id).unwrap().plugin_data.insert("figcraft.widget.field".into(), "name".into());
    page.until_due();
    store.settle();
    assert!(!has_text(&store.kept("u/d").unwrap().doc, "sentence"), "the plugin hasn't taken it yet");
    page.frame();
    assert_eq!(page.state(), SaveState::Saving);
}

#[test]
fn text_typed_in_a_branch_tab_is_saved_with_the_file() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    let branch = page.run("branch.create", json!({"name": "Try"}))["id"].clone();
    page.run("branch.open", json!({"id": branch}));
    assert_eq!(page.autosave.state_in_front(&page.s), page.autosave.state(), "a branch tab is the document's");
    page.type_text(" sentence");
    page.save();
    assert!(has_text(&store.kept("u/d").unwrap().branches[0].head, "A sentence"));
    assert_eq!(page.state(), SaveState::Saved);
}

#[test]
fn an_archived_branch_is_archived_in_the_store_too() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    let branch = page.run("branch.create", json!({"name": "Try"}))["id"].clone();
    page.save();
    page.run("branch.archive", json!({"id": branch}));
    page.frame();
    assert_eq!(page.state(), SaveState::Saving, "shown as saved");
    page.save();
    assert_eq!(store.kept("u/d").unwrap().branches[0].state, figcraft_format::BranchState::Archived);
}

#[test]
fn the_document_is_saved_while_its_tab_shows_an_earlier_version() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    let version = page.run("file.saveVersion", json!({"name": "One page"}))["id"].clone();
    page.add_page();
    page.run("version.preview", json!({"id": version}));
    assert_eq!(page.s.docs[0].doc.pages.len(), 1);
    page.save();
    assert_eq!(store.pages_kept("u/d"), Some(2), "the version shown took the document's place");
    assert_eq!(page.state(), SaveState::Saved);
    assert!(page.autosave.stored() && page.s.docs[0].preview.is_some());
}

#[test]
fn edits_are_saved_while_a_branch_tab_shows_an_earlier_version() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    let branch = page.run("branch.create", json!({"name": "Try"}))["id"].clone();
    page.run("branch.open", json!({"id": branch}));
    let version = page.run("file.saveVersion", json!({"name": "One page"}))["id"].clone();
    page.add_page();
    page.run("version.preview", json!({"id": version}));
    page.run("doc.switch", json!({"index": 0}));
    page.add_page();
    page.add_page();
    page.save();
    let kept = store.kept("u/d").unwrap();
    assert_eq!((kept.doc.pages.len(), kept.branches[0].head.pages.len()), (3, 2));
    assert_eq!(page.state(), SaveState::Saved);
}

#[test]
fn another_tabs_save_is_never_written_over() {
    let store = store_with_three_pages("u/d");
    let other = store.another_tab();
    let (mut a, mut b) = (Page::open(&store), Page::open(&other));
    a.add_page();
    a.save();
    a.add_page();
    a.save();
    assert_eq!(a.state(), SaveState::Saved, "a tab's own saves don't stop it");

    b.run("page.add", json!({"name": "Only here"}));
    b.save();
    assert_eq!(b.state(), SaveState::Conflict(Conflict::Changed));
    assert_eq!(store.pages_kept("u/d"), Some(5), "the other tab's pages were written over");
    // Nothing is saved from here on, asked for or not; the work stays open and can be taken along.
    b.add_page();
    b.autosave.save_now();
    b.autosave.save_at_once(b.now);
    assert_eq!(b.frame(), None);
    assert_eq!(other.saves_waiting(), 0);
    assert!(!b.autosave.stored());
    assert_eq!(b.s.docs[0].doc.pages.len(), 5);
    let copy = b.autosave.copy().unwrap().unwrap();
    assert!(has_text(&figcraft_format::load_bytes(&copy).unwrap().0, "Only here"));
}

#[test]
fn a_document_another_tab_made_or_removed_is_a_conflict_too() {
    let store = MemoryStore::default();
    let other = store.another_tab();
    let (mut a, mut b) = (Page::open(&store), Page::open(&other));
    a.add_page();
    a.save();
    b.add_page();
    b.save();
    assert_eq!(b.state(), SaveState::Conflict(Conflict::Changed), "both tabs opened it empty");

    store.docs.borrow_mut().clear();
    a.add_page();
    a.save();
    assert_eq!(a.state(), SaveState::Conflict(Conflict::Removed), "a removed document came back");
}

#[test]
fn a_page_going_away_is_held_to_the_same_check() {
    let store = store_with_three_pages("u/d");
    let other = store.another_tab();
    let (mut a, mut b) = (Page::open(&store), Page::open(&other));
    b.add_page();
    b.frame();
    a.add_page();
    a.save();
    b.autosave.save_at_once(b.now);
    other.settle();
    assert!(!b.autosave.stored());
    assert_eq!(store.pages_kept("u/d"), Some(4));
    b.frame();
    assert_eq!(b.state(), SaveState::Conflict(Conflict::Changed));
}

#[test]
fn a_record_without_a_revision_counts_as_the_first() {
    let mut r = Revisions::default();
    let key = DocKey::new("u/d").unwrap();
    let next = |r: &Revisions, kept: Option<&Stamp>| r.next(&key, kept, || "new".into());
    let first = Stamp { id: Some("new".into()), revision: 1 };
    assert_eq!(next(&r, None), Ok(first.clone()));
    assert_eq!(next(&r, Some(&UNSTAMPED)), Err(StoreError::Conflict(Conflict::Changed)));
    r.note(&key, Some(UNSTAMPED));
    assert_eq!(next(&r, Some(&UNSTAMPED)), Ok(first.clone()), "it gets an id with its next save");
    assert_eq!(next(&r, Some(&Stamp { revision: 1, ..UNSTAMPED })), Err(StoreError::Conflict(Conflict::Changed)));
    assert_eq!(next(&r, None), Err(StoreError::Conflict(Conflict::Removed)));
    r.note(&key, Some(first.clone()));
    assert_eq!(r.next(&key, Some(&first), || "another".into()), Ok(Stamp { revision: 2, ..first }), "a document keeps its id");
}

#[test]
fn a_save_never_takes_a_revision_the_browser_cannot_tell_from_the_next() {
    let mut r = Revisions::default();
    let key = DocKey::new("u/d").unwrap();
    let mut kept = Stamp { id: Some("d".into()), revision: (1 << 53) - 3 };
    for _ in 0..2 {
        r.note(&key, Some(kept.clone()));
        kept = r.next(&key, Some(&kept), String::new).unwrap();
        assert_ne!(kept.revision as f64, (kept.revision + 1) as f64);
    }
    r.note(&key, Some(kept.clone()));
    assert!(matches!(r.next(&key, Some(&kept), String::new), Err(StoreError::Corrupt(_))));
}

#[test]
fn a_new_document_under_a_removed_ones_key_is_never_written_over() {
    let store = MemoryStore::default();
    let mut old = Page::open(&store);
    old.add_page();
    old.save();
    store.docs.borrow_mut().clear();
    let mut new = Page::open(&store.another_tab());
    new.add_page();
    new.add_page();
    new.save();
    assert_eq!(store.docs.borrow()["u/d"].2.revision, 1, "saved as often as the removed one was");

    old.add_page();
    old.save();
    assert_eq!(old.state(), SaveState::Conflict(Conflict::Changed));
    assert_eq!(store.pages_kept("u/d"), Some(3));
}

/// Two tabs of a three-page document: the second has a page "Only here" that lost to the first's.
fn tab_in_conflict() -> (MemoryStore, Page) {
    let store = store_with_three_pages("u/d");
    let (mut a, mut b) = (Page::open(&store), Page::open(&store.another_tab()));
    a.add_page();
    a.save();
    b.run("page.add", json!({"name": "Only here"}));
    b.run("page.add", json!({}));
    b.save();
    assert_eq!(b.state(), SaveState::Conflict(Conflict::Changed));
    (store, b)
}

#[test]
fn the_stored_version_takes_the_documents_place_once_it_is_open() {
    let (store, mut page) = tab_in_conflict();
    page.run("file.new", json!({"name": "Another"}));
    page.autosave.load_stored();
    page.frame();
    assert!(page.autosave.replacing());
    assert_eq!(page.s.docs[0].doc.pages.len(), 5, "gone before the stored one was read");
    page.answer();
    assert!(!page.autosave.replacing() && !page.autosave.not_replaced());
    assert_eq!(page.s.docs.iter().map(|d| d.doc.name.as_str()).collect::<Vec<_>>(), ["Another", "Poster"]);
    assert_eq!(page.s.ds().unwrap().doc.pages.len(), 4);
    assert_eq!(page.state(), SaveState::Saved);
    // It is kept like the one before it.
    assert!(page.s.execute("file.close", &json!({"force": true})).is_err());
    page.add_page();
    page.save();
    assert_eq!(page.state(), SaveState::Saved);
    assert_eq!(store.pages_kept("u/d"), Some(5));
}

#[test]
fn a_stored_version_that_is_gone_or_cannot_be_opened_leaves_the_document_open() {
    let (store, mut page) = tab_in_conflict();
    let keeps_its_work = |page: &Page| assert!(has_text(&page.s.docs[0].doc, "Only here"));
    let load = |page: &mut Page| {
        page.autosave.load_stored();
        page.answer();
    };
    page.store.tab.borrow_mut().fail_loads = Some(StoreError::Unavailable("storage is off".into()));
    load(&mut page);
    assert!(page.autosave.not_replaced() && !page.autosave.not_replaced(), "told once");
    keeps_its_work(&page);

    page.store.tab.borrow_mut().fail_loads = None;
    store.docs.borrow_mut().get_mut("u/d").unwrap().1 = b"not a document".to_vec();
    load(&mut page);
    assert!(page.autosave.not_replaced());
    assert_eq!(page.state(), SaveState::Conflict(Conflict::Changed));
    keeps_its_work(&page);

    store.docs.borrow_mut().clear();
    load(&mut page);
    assert_eq!(page.state(), SaveState::Conflict(Conflict::Removed));
    assert!(!page.autosave.stored(), "closing the page must still ask");
    keeps_its_work(&page);
}

#[test]
fn a_save_asked_for_covers_a_change_no_frame_has_seen() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    page.add_page();
    assert_eq!(page.state(), SaveState::Saved, "as of the last frame");
    page.autosave.save_as_it_is(&page.s, page.now);
    assert_eq!(page.state(), SaveState::Saving);
    page.answer();
    assert_eq!(page.state(), SaveState::Saved);
    assert_eq!(store.pages_kept("u/d"), Some(2));
    page.autosave.save_as_it_is(&page.s, page.now);
    assert_eq!(page.state(), SaveState::Saved, "nothing new to save");
}

#[test]
fn a_change_from_before_the_last_save_ended_counts_as_saved_once_handed_over() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    page.add_page();
    page.until_due();
    page.add_page();
    page.run("file.saveVersion", json!({"name": "v1"}));
    page.frame();
    page.answer();
    page.autosave.save_at_once(page.now);
    page.answer();
    assert_eq!(store.pages_kept("u/d"), Some(3));
    assert!(!page.s.docs[0].is_dirty(), "stored, and shown as unsaved");
}

#[test]
fn a_store_that_cannot_answer_is_asked_again_instead_of_opening_empty_over_what_it_keeps() {
    let store = store_with_three_pages("u/d");
    store.tab.borrow_mut().fail_loads = Some(StoreError::Unavailable("storage is off".into()));
    let mut page = Page::asking(&store, "u/d");
    assert!(page.s.docs.is_empty());
    assert_eq!(page.autosave.opening(), Some(Opening::Retrying));

    store.tab.borrow_mut().fail_loads = None;
    page.save();
    assert_eq!(page.autosave.opening(), None);
    assert_eq!(page.s.docs[0].doc.pages.len(), 3);
}

#[test]
fn a_kept_file_that_cannot_be_opened_is_never_written_over() {
    let never_opens = |store: &MemoryStore, why: Opening| {
        let mut page = Page::asking(store, "u/d");
        assert_eq!(page.autosave.opening(), Some(why));
        for _ in 0..3 {
            page.now += SAVE_AT_LEAST_EVERY_SECS;
            page.autosave.save_now();
            page.autosave.save_at_once(page.now);
            assert_eq!(page.frame(), None, "asked again for what won't change");
            store.settle();
        }
    };
    let store = MemoryStore::default();
    store.docs.borrow_mut().insert("u/d".into(), ("Poster".into(), b"not a document".to_vec(), UNSTAMPED));
    never_opens(&store, Opening::Unreadable);
    assert_eq!(store.docs.borrow()["u/d"].1, b"not a document");

    let store = store_with_three_pages("u/d");
    for (e, why) in [(StoreError::TooLarge, Opening::TooLarge), (StoreError::Newer, Opening::NewerVersion)] {
        store.tab.borrow_mut().fail_loads = Some(e);
        never_opens(&store, why);
    }
    assert_eq!(store.pages_kept("u/d"), Some(3));
}

/// More tiny images than are read from one file, put in `doc`.
fn too_many_images(doc: &mut figcraft_doc::Document) {
    let image = figcraft_doc::ImageData::new(std::sync::Arc::new(vec![0]), 1, 1);
    doc.images.extend((0..=figcraft_format::IMAGE_BUDGET.images).map(|i| (format!("image-{i}"), image.clone())));
}

/// A document's file whose branch "Try" is damaged.
fn file_with_a_damaged_branch() -> Vec<u8> {
    let mut s = Session::new();
    let id = s.execute("branch.create", &json!({"name": "Try"})).unwrap()["id"].as_str().unwrap().to_string();
    let mut bytes = figcraft_engine::cmd::file::file_bytes(&s.docs[0]).unwrap();
    let member = format!("branches/{id}/head.json");
    let at = bytes.windows(member.len()).position(|w| w == member.as_bytes()).unwrap() + member.len();
    // Past any extra field of the member's header, in its data.
    bytes[at + 40..at + 80].fill(0);
    bytes
}

/// The page opens nothing of what `store` keeps, offers it as it is, and never writes over it.
fn is_left_as_it_is(store: &MemoryStore) {
    let kept = store.docs.borrow()["u/d"].1.clone();
    let mut page = Page::asking(store, "u/d");
    for _ in 0..3 {
        // An edit of the document, had it opened.
        let _ = page.s.execute("page.add", &json!({}));
        page.frame();
        page.now += SAVE_AT_LEAST_EVERY_SECS;
        page.autosave.save_now();
        page.autosave.save_at_once(page.now);
        page.answer();
    }
    assert!(store.docs.borrow()["u/d"].1 == kept, "written over without what couldn't be read");
    assert!(page.s.docs.is_empty(), "part of the document opened");
    assert_eq!(page.autosave.opening(), Some(Opening::Incomplete));
    assert!(page.autosave.refused_file() == Some(&kept[..]), "the kept file can't be taken along");
}

#[test]
fn a_kept_file_with_more_images_than_are_read_is_never_written_over() {
    let mut doc = figcraft_doc::Document::new("Poster");
    too_many_images(&mut doc);
    let store = MemoryStore::default();
    store.docs.borrow_mut().insert("u/d".into(), ("Poster".into(), figcraft_format::save_bytes(&doc, None).unwrap(), UNSTAMPED));
    is_left_as_it_is(&store);
}

#[test]
fn a_kept_file_with_a_damaged_branch_is_never_written_over() {
    let store = MemoryStore::default();
    store.docs.borrow_mut().insert("u/d".into(), ("Poster".into(), file_with_a_damaged_branch(), UNSTAMPED));
    is_left_as_it_is(&store);
}

#[test]
fn a_stored_version_that_would_not_open_in_full_leaves_the_document_open() {
    let (store, mut page) = tab_in_conflict();
    store.docs.borrow_mut().get_mut("u/d").unwrap().1 = file_with_a_damaged_branch();
    page.autosave.load_stored();
    page.answer();
    assert!(page.autosave.not_replaced());
    assert_eq!(page.s.docs.len(), 1, "part of the stored version opened");
    assert!(has_text(&page.s.docs[0].doc, "Only here"));
    assert_eq!(page.state(), SaveState::Conflict(Conflict::Changed));
}

#[test]
fn a_document_the_page_could_not_open_again_is_not_stored_and_stays_unsaved() {
    let store = store_with_three_pages("u/d");
    let mut page = Page::open(&store);
    too_many_images(page.s.docs[0].doc_mut());
    page.until_due();
    assert_eq!(store.saves_waiting(), 0, "a file that won't open again was on its way over the kept one");
    assert_eq!(page.state(), SaveState::Failing(Trouble::TooMuchContent));
    assert!(!page.autosave.stored(), "closing the page must still ask");
    page.autosave.save_at_once_without_thumbnail(page.now);
    assert_eq!(store.saves_waiting(), 0);

    page.s.docs[0].doc_mut().images.clear();
    page.add_page();
    page.save();
    assert_eq!(page.state(), SaveState::Saved);
    assert_eq!(store.pages_kept("u/d"), Some(4));
}

#[test]
fn a_history_the_page_could_not_read_again_is_not_stored_and_stays_unsaved() {
    let store = store_with_three_pages("u/d");
    let mut page = Page::open(&store);
    // Each version lists its images in the history's index, which passes what is read of one.
    let mut doc = figcraft_doc::Document::new("Poster");
    let image = figcraft_doc::ImageData::new(std::sync::Arc::new(vec![0]), 1, 1);
    let listed = figcraft_format::MAX_VERSION_INDEX as usize / figcraft_format::MAX_VERSIONS / 128 + 1;
    doc.images = (0..listed).map(|i| (format!("{i:0128}"), image.clone())).collect();
    let doc = std::sync::Arc::new(doc);
    let version = |i| figcraft_format::Version::new(format!("v{i}"), "Listed", "", 0, doc.clone());
    page.s.docs[0].versions = (0..figcraft_format::MAX_VERSIONS).map(version).collect();
    page.until_due();
    assert_eq!(store.saves_waiting(), 0, "a file that won't open again was on its way over the kept one");
    assert_eq!(page.state(), SaveState::Failing(Trouble::TooMuchContent));
    assert!(!page.autosave.stored(), "closing the page must still ask");

    page.s.docs[0].versions.truncate(1);
    page.save();
    assert_eq!(page.state(), SaveState::Saved);
}

#[test]
fn the_files_size_is_known_before_it_is_made() {
    let store = store_with_three_pages("u/d");
    let mut page = Page::open(&store);
    let kept = |store: &MemoryStore| store.docs.borrow()["u/d"].1.len() as u64;
    assert_eq!(page.autosave.file_size(), kept(&store), "as it was read");
    page.add_page();
    page.save();
    assert_eq!(page.autosave.file_size(), kept(&store), "as it was saved");
    let photo = figcraft_doc::ImageData::new(std::sync::Arc::new(vec![0; 1 << 20]), 1, 1);
    page.s.docs[0].doc_mut().images.insert("photo".into(), photo);
    page.frame();
    assert_eq!(page.autosave.file_size(), kept(&store) + (1 << 20), "with an image no save has taken yet");
}

#[test]
fn a_page_that_stopped_saves_without_drawing_a_thumbnail() {
    let has_thumbnail = |store: &MemoryStore| store.docs.borrow()["u/d"].1.windows(13).any(|w| w == b"thumbnail.png");
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    page.run("node.create", json!({"type": "rectangle"}));
    page.save();
    assert!(has_thumbnail(&store));
    page.add_page();
    page.frame();
    page.autosave.save_at_once_without_thumbnail(page.now);
    page.answer();
    assert!(page.autosave.stored() && !has_thumbnail(&store));
    assert_eq!(store.pages_kept("u/d"), Some(2));
}

#[test]
fn a_page_going_away_hands_over_what_is_not_stored_yet() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    assert!(page.autosave.stored());
    page.add_page();
    page.frame();
    page.autosave.save_at_once(page.now);
    assert_eq!(store.saves_waiting(), 1);
    assert!(!page.autosave.stored(), "still on its way to the store");
    page.autosave.save_at_once(page.now);
    assert_eq!(store.saves_waiting(), 1, "handed over twice");
    // No frame runs in between.
    store.settle();
    assert!(page.autosave.stored());
    page.frame();
    assert_eq!(page.state(), SaveState::Saved);
    assert_eq!(store.pages_kept("u/d"), Some(2));
}

#[test]
fn changes_made_while_a_save_runs_are_handed_over_as_the_page_goes_away() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    page.add_page();
    page.until_due();
    page.add_page();
    page.frame();
    page.autosave.save_at_once(page.now);
    assert_eq!(store.saves_waiting(), 2);
    page.answer();
    assert_eq!(store.pages_kept("u/d"), Some(3));
    assert_eq!(page.state(), SaveState::Saved);
}

#[test]
fn a_save_due_during_a_gesture_keeps_the_document_from_before_it() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    page.add_page();
    page.frame();
    page.s.docs[0].text_preview = Some(page.s.docs[0].doc.clone());
    page.s.docs[0].doc_mut().pages.pop();
    page.save();
    assert_eq!(store.pages_kept("u/d"), Some(2));
}

#[test]
fn a_gesture_that_changed_the_document_does_not_show_as_saved() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    let id = page.run("node.create", json!({"type": "rectangle"}))["id"].clone();
    page.save();
    assert_eq!(page.state(), SaveState::Saved);
    page.s.begin_interaction("Move").unwrap();
    page.run("node.set", json!({"id": id, "props": {"x": 50}}));
    page.frame();
    assert_eq!(page.state(), SaveState::Saving);
    assert!(!page.autosave.stored());
}

#[test]
fn the_save_state_shows_only_over_the_document_it_is_about() {
    let store = MemoryStore::default();
    let mut page = Page::open(&store);
    assert_eq!(page.autosave.state_in_front(&page.s), Some(SaveState::Saved));
    assert_eq!(page.autosave.others_unsaved(&page.s), 0);
    page.run("file.new", json!({"name": "Another"}));
    page.add_page();
    page.frame();
    assert_eq!(page.autosave.state_in_front(&page.s), None, "another tab shown as saved");
    assert_eq!(page.autosave.others_unsaved(&page.s), 1);
    page.run("doc.switch", json!({"index": 0}));
    page.add_page();
    assert_eq!(page.autosave.state_in_front(&page.s), Some(SaveState::Saved));
    assert_eq!(page.autosave.others_unsaved(&page.s), 1, "the document itself counted as another");
}

#[test]
fn the_document_cannot_be_closed_or_renamed() {
    let store = store_with_three_pages("u/d");
    let mut page = Page::open(&store);
    page.add_page();
    for params in [json!({}), json!({"force": true})] {
        assert!(page.s.execute("file.close", &params).is_err());
    }
    assert!(page.s.execute("file.rename", &json!({"name": "Mine"})).is_err());
    assert_eq!(page.s.docs[0].doc.name, "Poster");
    // Another file in the same window still can.
    page.run("file.new", json!({"name": "Another"}));
    page.run("file.rename", json!({"name": "Mine"}));
    page.run("file.close", json!({"force": true}));
    assert_eq!(page.s.docs.len(), 1);
}
