//! File ▸ Reopen closed tab brings the closed tabs back, the last closed first.

use super::open::MAX_CLOSED_TABS;
use super::*;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// A test's folder, removed when the test ends, a failing one too.
struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("figcraft-reopen-closed-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// A new file saved as `name` in `d`, in front.
fn saved(s: &mut Session, d: &Dir, name: &str) -> String {
    let path = d.0.join(format!("{name}.figcraft")).to_string_lossy().into_owned();
    ex(s, "file.new", json!({"name": name}));
    ex(s, "file.save", json!({"path": path}));
    path
}

fn front(s: &Session) -> Option<String> {
    s.ds().unwrap().path.clone()
}

fn nothing_to_reopen(s: &mut Session) -> bool {
    matches!(s.execute("file.reopenClosed", &json!({})), Err(EngineError::Disabled(..)))
}

#[test]
fn closed_tabs_come_back_the_last_closed_first_where_they_were_left() {
    let d = dir("order");
    let mut s = Session::empty();
    assert!(nothing_to_reopen(&mut s), "nothing closed yet");
    let a = saved(&mut s, &d, "A");
    let b = saved(&mut s, &d, "B");
    ex(&mut s, "page.add", json!({"name": "Second"}));
    let second = s.doc().unwrap().pages[1];
    ex(&mut s, "page.select", json!({"id": second.0}));
    s.ds_mut().unwrap().view.zoom = 2.0;
    ex(&mut s, "file.save", json!({}));
    // Never saved: no file to open again.
    ex(&mut s, "file.new", json!({}));
    // The new file, then A, then B: B is closed last.
    ex(&mut s, "file.close", json!({"index": 2}));
    ex(&mut s, "file.close", json!({"index": 0}));
    ex(&mut s, "file.close", json!({"index": 0}));
    assert!(s.docs.is_empty());

    ex(&mut s, "file.reopenClosed", json!({}));
    assert_eq!(front(&s), Some(b));
    let ds = s.ds().unwrap();
    assert_eq!((ds.page, ds.view.zoom), (second, 2.0), "on the page and at the view it was left at");
    ex(&mut s, "file.reopenClosed", json!({}));
    assert_eq!(front(&s), Some(a));
    assert_eq!(s.docs.len(), 2);
    assert!(nothing_to_reopen(&mut s), "every closed file is open again");
}

#[test]
fn files_open_again_are_passed_over_and_a_missing_one_is_dropped() {
    let d = dir("skip");
    let mut s = Session::empty();
    let a = saved(&mut s, &d, "A");
    let b = saved(&mut s, &d, "B");
    let c = saved(&mut s, &d, "C");
    for _ in 0..3 {
        ex(&mut s, "file.close", json!({}));
    }
    // Closed C, B, A in that order; A is opened again by hand and B is deleted.
    ex(&mut s, "file.open", json!({"path": a}));
    std::fs::remove_file(&b).unwrap();

    let gone = s.execute("file.reopenClosed", &json!({})).unwrap_err().to_string();
    assert!(gone.contains("no longer exists"), "{gone}");
    assert_eq!(s.docs.len(), 1, "nothing opened for the missing file");
    ex(&mut s, "file.reopenClosed", json!({}));
    assert_eq!(front(&s), Some(c), "past the missing file to the one closed before it");
    assert!(nothing_to_reopen(&mut s), "A was open already");
    assert_eq!(s.docs.len(), 2, "A not opened twice");
}

#[test]
fn closing_the_same_file_twice_lists_it_once_and_the_list_is_bounded() {
    let mut s = Session::new();
    for k in 0..MAX_CLOSED_TABS + 5 {
        ex(&mut s, "file.new", json!({}));
        s.ds_mut().unwrap().path = Some(format!("/nowhere/{}.figcraft", k % (MAX_CLOSED_TABS + 3)));
        ex(&mut s, "file.close", json!({"force": true}));
    }
    assert_eq!(s.closed_tabs.len(), MAX_CLOSED_TABS);
    let last = format!("/nowhere/{}.figcraft", (MAX_CLOSED_TABS + 4) % (MAX_CLOSED_TABS + 3));
    assert_eq!(s.closed_tabs.last(), Some(&last), "the last closed is reopened first");
    assert_eq!(s.closed_tabs.iter().filter(|p| **p == last).count(), 1, "listed once");
}

#[test]
fn a_file_that_cannot_be_read_now_can_be_reopened_once_it_can() {
    let d = dir("unreadable");
    let mut s = Session::empty();
    let a = saved(&mut s, &d, "A");
    ex(&mut s, "file.close", json!({}));
    let good = std::fs::read(&a).unwrap();
    std::fs::write(&a, b"not a FigCraft file").unwrap();

    assert!(s.execute("file.reopenClosed", &json!({})).is_err(), "the damaged file doesn't open");
    assert!(s.docs.is_empty());
    std::fs::write(&a, good).unwrap();
    ex(&mut s, "file.reopenClosed", json!({}));
    assert_eq!(front(&s), Some(a), "still on the list, and it opens once it can be read");
}

/// Only a file the file system says isn't there is dropped: one it can't even look at (here a path
/// it refuses outright, standing in for no permission or a drive not ready) stays on the list.
#[test]
fn a_file_that_cannot_be_looked_at_now_stays_on_the_list() {
    let mut s = Session::empty();
    let odd = "unreachable\0now.figcraft".to_string();
    s.closed_tabs.push(odd.clone());
    let e = s.execute("file.reopenClosed", &json!({})).unwrap_err().to_string();
    assert!(!e.contains("no longer exists"), "{e}");
    assert_eq!(s.closed_tabs, vec![odd], "kept, to try again");
}
