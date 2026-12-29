//! Recovery copies in the browser: what a page kept when it stopped opens again, unsaved, on the
//! next page.

use std::cell::RefCell;

use figcraft_engine::Session;
use figcraft_ui_egui::browser_stopped;
use serde_json::json;

use crate::page_document::Rescue;
use crate::recovery::{Slot, Unsaved, add, reopen, restore, store};

fn edited(name: &str) -> Session {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    s.execute("file.rename", &json!({"name": name})).unwrap();
    s
}

/// The page's copies, stored as the panic hook stores them.
fn stored(u: &Unsaved) -> Option<String> {
    let mut out = None;
    let kept = store(u.files(), |v| {
        out = Some(v.to_string());
        true
    });
    assert_eq!(kept, u.count());
    out
}

#[test]
fn a_stopped_pages_unsaved_files_open_again_unsaved() {
    let s = edited("Poster");
    let mut u = Unsaved::default();
    u.follow(&s);
    assert_eq!(u.count(), 1);
    let mut next = Session::new();
    let before = next.docs.len();
    assert_eq!(restore(&mut next, stored(&u)), 1);
    assert_eq!(next.docs.len(), before + 1);
    let d = next.ds().unwrap();
    assert_eq!(d.doc.name, "Poster");
    assert!(d.is_dirty(), "a recovered file has unsaved changes");
    assert!(d.path.is_none(), "saving it asks where");
}

#[test]
fn the_latest_edit_is_kept_and_a_saved_file_is_not() {
    let mut s = edited("First");
    let mut u = Unsaved::default();
    u.follow(&s);
    u.follow(&s);
    assert_eq!(u.count(), 1, "following again without a change keeps the one copy");
    s.execute("file.rename", &json!({"name": "Later"})).unwrap();
    u.follow(&s);
    let mut next = Session::new();
    assert_eq!(restore(&mut next, stored(&u)), 1);
    assert_eq!(next.ds().unwrap().doc.name, "Later");
    s.execute("file.markSaved", &json!({})).unwrap();
    u.follow(&s);
    assert_eq!(u.count(), 0);
    assert!(u.files().is_empty());
}

#[test]
fn a_file_kept_another_way_is_left_out_and_the_others_come_back() {
    let mut s = edited("The page's own");
    let own = s.ds().unwrap().uid;
    s.execute("file.new", &json!({"name": "Another"})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut u = Unsaved::default();
    u.follow(&s);
    assert_eq!(u.count(), 2);
    u.leave_out(own);
    let mut next = Session::empty();
    assert_eq!(restore(&mut next, stored(&u)), 1);
    assert_eq!(next.ds().unwrap().doc.name, "Another");
}

#[test]
fn what_the_storage_has_no_room_for_is_left_out() {
    let files = vec!["a".repeat(10), "b".repeat(100), "c".repeat(10)];
    let mut kept = String::new();
    let n = store(files, |v| {
        let fits = v.len() < 60;
        if fits {
            kept = v.to_string();
        }
        fits
    });
    assert_eq!(n, 2);
    assert_eq!(kept, json!(["a".repeat(10), "c".repeat(10)]).to_string());
    assert_eq!(store(vec!["x".into()], |_| false), 0);
}

#[test]
fn junk_in_the_storage_opens_nothing() {
    let mut s = Session::new();
    let before = s.docs.len();
    for junk in [None, Some("not json"), Some("{}"), Some(r#"["!!"]"#), Some(r#"["aGVsbG8="]"#), Some("[1, null]")] {
        assert_eq!(restore(&mut s, junk.map(String::from)), 0, "{junk:?}");
    }
    assert_eq!(s.docs.len(), before);
}

#[test]
fn the_stopped_page_says_what_was_kept() {
    let says = |unsaved, kept, what: &str| {
        let text = browser_stopped(unsaved, kept);
        assert!(text.starts_with("FigCraft stopped because of an internal error. ") && text.contains(what), "{text}");
    };
    says(0, Some(0), "start again");
    says(2, Some(2), "get your unsaved files back");
    says(2, Some(0), "too large for the browser to keep");
    says(3, Some(1), "the browser had room for");
    // A host page keeps no copies: it must not blame their size.
    says(2, None, "not kept");
    says(0, None, "start again");
}

#[test]
fn a_copy_taken_while_a_version_is_previewed_is_of_the_file() {
    let mut s = edited("Poster");
    s.execute("file.saveVersion", &json!({"name": "v1"})).unwrap();
    s.execute("file.rename", &json!({"name": "Later"})).unwrap();
    // Version v1 (named Poster) shows in place of the file.
    s.execute("version.preview", &json!({"index": 0})).unwrap();
    assert_eq!(s.doc().unwrap().name, "Poster", "the preview shows");
    let mut u = Unsaved::default();
    u.follow(&s);
    let mut next = Session::new();
    assert_eq!(restore(&mut next, stored(&u)), 1);
    let d = next.ds().unwrap();
    assert_eq!(d.doc.name, "Later", "the file comes back, not the version shown");
    assert_eq!(d.versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["v1"]);
}

#[test]
fn a_host_page_leaves_the_editors_copies_for_the_editor() {
    let mut u = Unsaved::default();
    u.follow(&edited("Poster"));
    let storage = std::cell::RefCell::new(stored(&u));
    let take = || storage.borrow_mut().take();
    // The editor page stopped; a host page on the same origin starts before the editor comes back.
    let mut host = Session::new();
    let before = host.docs.len();
    assert_eq!(reopen(&mut host, false, take), 0);
    assert_eq!(host.docs.len(), before, "the host page opens none of them");
    assert!(storage.borrow().is_some(), "and leaves them stored");
    // The editor page then gets its file back.
    let mut editor = Session::new();
    assert_eq!(reopen(&mut editor, true, take), 1);
    assert!(editor.docs.iter().any(|d| d.doc.name == "Poster" && d.is_dirty()));
    assert!(storage.borrow().is_none(), "taken once");
}

/// Storage with room for this many bytes.
struct Room(usize, RefCell<Option<String>>);

impl Slot for Room {
    fn read(&self) -> Option<String> {
        self.1.borrow().clone()
    }
    fn write(&self, list: &str) -> bool {
        let fits = list.len() <= self.0;
        if fits {
            self.1.replace(Some(list.to_string()));
        }
        fits
    }
}

#[test]
fn a_second_tab_that_stops_keeps_its_files_behind_the_firsts() {
    let slot = Room(60, RefCell::default());
    let file = |c: &str, len| c.repeat(len);
    assert!(add(vec![file("a", 20)], &slot).is_empty());
    // The other tab's second file is over the room left; what is there stays, whatever fits joins it.
    assert_eq!(add(vec![file("b", 20), file("c", 20), file("d", 1)], &slot), [file("c", 20)]);
    assert_eq!(slot.read(), Some(json!([file("a", 20), file("b", 20), file("d", 1)]).to_string()));
}

#[test]
fn a_stopped_pages_own_document_opens_again_with_the_changes_the_store_lacks() {
    let mut s = edited("The page's own");
    let own = s.ds().unwrap().uid;
    s.execute("file.new", &json!({"name": "Another"})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut u = Unsaved::default();
    u.follow(&s);
    let slot = Room(usize::MAX, RefCell::default());
    let mut rescue = Rescue::keep(true, u.split(Some(own)), &slot);
    // A conflict: no save runs, and none will.
    assert!(rescue.says(false, false, &slot).contains("get your unsaved files back"));
    let mut next = Session::empty();
    assert_eq!(restore(&mut next, slot.read()), 2);
    let names: Vec<_> = next.docs.iter().map(|d| d.doc.name.as_str()).collect();
    assert_eq!(names, ["The page's own", "Another"]);
    assert!(next.docs.iter().all(|d| d.is_dirty()));
}

#[test]
fn a_document_too_large_for_the_storage_goes_to_the_store_without_a_copy() {
    let mut s = edited("The page's own");
    let own = s.ds().unwrap().uid;
    let photo = figcraft_engine::doc::ImageData::new(std::sync::Arc::new(vec![0; 16 << 20]), 1, 1);
    s.docs[0].doc_mut().images.insert("photo".into(), photo);
    s.execute("file.new", &json!({"name": "Another"})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut u = Unsaved::default();
    u.follow(&s);
    let copies = u.split(Some(own));
    assert!(copies.document.is_none(), "a copy no storage has room for was made");
    let slot = Room(usize::MAX, RefCell::default());
    let mut rescue = Rescue::keep(true, copies, &slot);
    assert!(rescue.says(false, true, &slot).contains("Keep this page open"));
    let mut next = Session::empty();
    assert_eq!(restore(&mut next, slot.read()), 1, "the other file is kept all the same");
}

#[test]
fn a_document_whose_last_file_was_too_large_gets_no_copy() {
    let s = edited("The page's own");
    let own = s.ds().unwrap().uid;
    let copied = |size| {
        let mut u = Unsaved::default();
        u.follow(&s);
        let copies = u.split_sized(Some(own), size);
        assert_eq!(copies.others, 0, "the document isn't one of the others");
        copies.document.is_some()
    };
    assert!(copied(1 << 20) && !copied(100 << 20));
}
