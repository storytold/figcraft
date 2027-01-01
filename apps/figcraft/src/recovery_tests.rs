//! Recovery copies: a run that ends without closing leaves copies of its unsaved documents that the
//! next start opens again (a running app's are left alone); a normal quit leaves nothing.

use figcraft_engine::Session;
use serde_json::json;

use crate::recovery::{Recovery, recover, recover_all};

fn root(name: &str) -> std::path::PathBuf {
    let r = std::env::temp_dir().join(format!("figcraft-recovery-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&r);
    r
}

fn edited() -> Session {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    s
}

#[test]
fn a_crashed_runs_unsaved_documents_come_back() {
    let root = root("crash");
    let s = edited();
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    // While it runs, another start leaves its copies alone.
    let mut other = Session::empty();
    assert_eq!(recover(&root, &mut other), 0);
    // It ends without closing (the lock goes with the process).
    drop(r);
    let mut next = Session::empty();
    assert_eq!(recover(&root, &mut next), 1);
    let ds = next.docs.first().unwrap();
    assert!(ds.is_dirty() && ds.path.is_none());
    assert_eq!(next.doc().unwrap().node(next.doc().unwrap().pages[0]).map(|p| p.children.len()), Some(1));
    assert!(std::fs::read_dir(&root).unwrap().next().is_some(), "the copy stays until a run has its own");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn copies_follow_saves_and_a_normal_quit_leaves_nothing() {
    let root = root("quit");
    let mut s = edited();
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let dir = std::fs::read_dir(&root).unwrap().flatten().next().unwrap().path();
    let copies =
        |d: &std::path::Path| std::fs::read_dir(d).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "figcraft")).count();
    assert_eq!(copies(&dir), 1);
    // Saved: the copy goes.
    s.ds_mut().unwrap().mark_saved();
    r.write(&s, true);
    assert_eq!(copies(&dir), 0);
    // Changes pending while the interval runs: it asks to be woken for them.
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    assert!(r.tick(&s, 0.0).is_none());
    assert!(r.tick(&s, 1.0).is_none(), "copied at 0 s: nothing new");
    s.execute("shape.rectangle", &json!({"x": 9, "y": 0, "width": 4, "height": 4})).unwrap();
    assert!(r.tick(&s, 1.0).is_some_and(|w| w > 0.0));
    r.finish();
    assert!(!dir.exists(), "a normal quit removes the copies");
    let _ = std::fs::remove_dir_all(&root);
}

/// A run that ended without closing, leaving a copy of `s`'s unsaved document: its folder (as
/// another process's).
fn crashed(s: &Session, root: &std::path::Path) -> std::path::PathBuf {
    let mut r = Recovery::start(root).unwrap();
    r.write(s, true);
    drop(r);
    let left = root.join("crashed");
    std::fs::rename(root.join(std::process::id().to_string()), &left).unwrap();
    left
}

/// A copy whose file note can't be written isn't counted as kept (a quit then asks), and the copy
/// on disk never sits beside a note of another file: it comes back with no path.
#[test]
fn a_copy_whose_file_note_cant_be_written_isnt_kept() {
    let root = root("file-note");
    let files = self::root("file-note-saved");
    std::fs::create_dir_all(&files).unwrap();
    let path = files.join("A.figcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut r = Recovery::start(&root).unwrap();
    // A folder stands where the note goes (a full disk or a lost permission alike).
    let note = root.join(std::process::id().to_string()).join(format!("{}.file", s.docs[0].uid));
    std::fs::create_dir_all(&note).unwrap();
    std::fs::write(note.join("in the way"), b"x").unwrap();
    assert!(!r.keep_all(&s), "the note wasn't written: not kept");
    std::fs::remove_dir_all(&note).unwrap();
    assert!(r.keep_all(&s), "once it can be, it is");
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&files);
}

/// A run that ends after writing a copy's note but before the copy takes its place (the file was
/// saved as another since the copy before) leaves that copy beside a note of another copy: it
/// comes back with no path, never as the other file, where saving would replace newer work.
#[test]
fn a_note_written_for_another_copy_gives_no_path() {
    let (root, other) = (root("note-of"), self::root("note-of-other"));
    let files = self::root("note-of-saved");
    std::fs::create_dir_all(&files).unwrap();
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": files.join("A.figcraft").to_string_lossy()})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let left = crashed(&s, &root);
    s.execute("file.saveAs", &json!({"path": files.join("B.figcraft").to_string_lossy()})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    let newer = crashed(&s, &other);
    // The newer write got as far as its note.
    let note = format!("{}.file", s.docs[0].uid);
    std::fs::copy(newer.join(&note), left.join(&note)).unwrap();
    let mut next = Session::empty();
    assert_eq!(recover(&root, &mut next), 1);
    assert!(next.docs[0].is_dirty() && next.docs[0].path.is_none(), "not B's, nor anyone's");
    for d in [root, other, files] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// A copy of a saved file comes back as that file (#3470): a tab already showing it as saved takes
/// the copy in its place, so the file is one tab that saves to it; when another app saved the file
/// before the copy was written, a save still refuses to replace that until asked.
#[test]
fn a_copy_comes_back_as_its_file_and_keeps_what_another_app_saved() {
    let root = root("file");
    let files = self::root("file-saved");
    std::fs::create_dir_all(&files).unwrap();
    let path = files.join("A.figcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    crashed(&s, &root);
    // Opened from the command line before the copies are looked at.
    let mut next = Session::empty();
    next.execute("file.open", &json!({"path": path})).unwrap();
    let uid = next.docs[0].uid;
    assert_eq!(recover(&root, &mut next), 1);
    assert_eq!(next.docs.len(), 1, "one tab of A");
    let ds = &next.docs[0];
    assert!(ds.uid == uid && ds.is_dirty() && ds.path.as_deref() == Some(path.as_str()));
    // Another app saves the file while this run has unsaved changes, and the copy is written after.
    std::thread::sleep(std::time::Duration::from_millis(50));
    std::fs::write(&path, std::fs::read(&path).unwrap()).unwrap();
    next.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    let _ = std::fs::remove_dir_all(root.join("crashed"));
    crashed(&next, &root);
    let mut later = Session::empty();
    assert_eq!(recover(&root, &mut later), 1);
    assert_eq!(later.docs[0].path.as_deref(), Some(path.as_str()));
    // The save refuses to replace the other app's, as it would have in the run that made the copy.
    assert!(later.execute("file.save", &json!({})).is_err(), "the other app's save is kept");
    assert!(later.ds().unwrap().is_dirty());
    later.execute("file.save", &json!({"overwrite": true})).expect("replacing it when asked");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&files);
}

fn copies_in(d: &std::path::Path) -> usize {
    std::fs::read_dir(d).map_or(0, |d| d.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "figcraft")).count())
}

/// The next start: the copies come back, and this run's recovery keeps them until it covers them.
fn restart(root: &std::path::Path) -> (Session, Recovery) {
    let mut next = Session::empty();
    let recovered = recover_all(root, &mut next);
    assert_eq!(recovered.copies, 1);
    let mut r = Recovery::start(root).unwrap();
    r.adopt(recovered.waiting);
    (next, r)
}

#[test]
fn a_recovered_copy_stays_until_this_run_has_its_own_copy() {
    let root = root("handoff");
    let left = crashed(&edited(), &root);
    let (next, mut r) = restart(&root);
    assert_eq!(copies_in(&left), 1, "the only copy on disk until this run writes one");
    r.write(&next, true);
    r.tick(&next, 100.0);
    assert!(!left.exists(), "covered by this run's copy, the old one goes");
    assert_eq!(copies_in(&root.join(std::process::id().to_string())), 1);
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_recovered_copy_stays_while_its_replacement_cant_be_written() {
    let root = root("blocked");
    let left = crashed(&edited(), &root);
    let (next, mut r) = restart(&root);
    // Something is in the way of this run's copy: writing it fails.
    let mine = root.join(std::process::id().to_string()).join(format!("{}.figcraft", next.docs[0].uid));
    std::fs::create_dir_all(&mine).unwrap();
    r.write(&next, true);
    r.tick(&next, 100.0);
    assert_eq!(copies_in(&left), 1, "kept: the work is nowhere else on disk");
    // Once it can be written, the old copy goes.
    std::fs::remove_dir(&mine).unwrap();
    let mut next = next;
    next.execute("shape.rectangle", &json!({"x": 1, "y": 1, "width": 2, "height": 2})).unwrap();
    r.write(&next, true);
    r.tick(&next, 200.0);
    assert!(!left.exists());
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn without_a_recovery_of_its_own_the_copy_stays_for_the_next_start() {
    let root = root("nocopies");
    crashed(&edited(), &root);
    let mut next = Session::empty();
    let recovered = recover_all(&root, &mut next);
    assert_eq!(recovered.copies, 1);
    // This run couldn't take a folder of its own: it ends (or crashes) with nothing copied.
    drop(recovered);
    let mut after = Session::empty();
    assert_eq!(recover(&root, &mut after), 1, "the work comes back again");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_recovered_copy_goes_once_its_document_is_saved_or_closed() {
    for close in [false, true] {
        let root = root(if close { "closed" } else { "saved" });
        let left = crashed(&edited(), &root);
        let (mut next, mut r) = restart(&root);
        if close {
            next.docs.clear();
        } else {
            next.ds_mut().unwrap().mark_saved();
        }
        r.tick(&next, 0.0);
        assert!(!left.exists(), "close {close}");
        r.finish();
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn a_normal_quit_removes_the_recovered_copies_it_took_over() {
    let root = root("quitafter");
    let left = crashed(&edited(), &root);
    let (_, r) = restart(&root);
    // Quitting asked to save or discard every document.
    r.finish();
    assert!(!left.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn quitting_without_the_unsaved_question_keeps_copies_for_the_next_start() {
    let root = root("quitunasked");
    // macOS's Quit menu: nothing asked, so the unsaved document comes back next time.
    let s = edited();
    Recovery::start(&root).unwrap().quit(&s, false);
    let mut next = Session::empty();
    assert_eq!(recover(&root, &mut next), 1);
    let _ = std::fs::remove_dir_all(&root);
    // Asked (saved or discarded on purpose), or nothing unsaved: nothing is left.
    for (s, asked) in [(edited(), true), (Session::new(), false)] {
        Recovery::start(&root).unwrap().quit(&s, asked);
        assert!(std::fs::read_dir(&root).unwrap().next().is_none(), "asked: {asked}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_run_whose_folder_name_is_still_held_takes_another() {
    let root = root("pidreuse");
    // A crashed run with this process's id whose folder the start still holds (its copy waits).
    let held = root.join(std::process::id().to_string());
    std::fs::create_dir_all(&held).unwrap();
    let lock = std::fs::File::create(held.join("lock")).unwrap();
    lock.try_lock().unwrap();
    let mut r = Recovery::start(&root).expect("a folder of its own");
    let s = edited();
    r.write(&s, true);
    assert_eq!(copies_in(&held), 0);
    let dirs = std::fs::read_dir(&root).unwrap().flatten().filter(|e| e.path() != held).count();
    assert_eq!(dirs, 1);
    r.finish();
    drop(lock);
    let _ = std::fs::remove_dir_all(&root);
}

/// #334: a lock that frees itself is not a run that is still going. A child between its `fork` and
/// its `exec` inherits the run's open descriptors and a `flock` lasts while any descriptor for the
/// file is open, so a crashed run's copies must still come back once that child has exec'd.
#[cfg(unix)]
#[test]
fn a_lock_freed_a_moment_later_is_not_a_run_that_is_still_going() {
    let root = root("fork-window");
    crashed(&edited(), &root);
    // Hold the crashed run's folder lock on a second descriptor, the way a child forked before its
    // exec holds it, and free it shortly after.
    let lock = std::fs::File::options().write(true).create(true).truncate(false).open(root.join("crashed").join("lock")).unwrap();
    lock.try_lock().unwrap();
    let freed = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(10));
        drop(lock);
    });
    // The next start waits for that lock rather than reading the run as still going.
    let mut next = Session::empty();
    assert_eq!(recover(&root, &mut next), 1, "the copies come back once the lock frees itself");
    freed.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

/// The rectangles in `doc`.
fn rectangles(doc: &figcraft_engine::doc::Document) -> usize {
    doc.nodes().filter(|n| matches!(n.kind, figcraft_engine::doc::NodeKind::Rectangle)).count()
}

/// The documents a crashed run's copies under `root` open as.
fn crash_and_recover(r: Recovery, root: &std::path::Path) -> Session {
    drop(r);
    let mut next = Session::empty();
    assert_eq!(recover(root, &mut next), 1);
    next
}

#[test]
fn copies_keep_the_version_history_and_branches() {
    // #185: a copy has what a save would write, the latest edits on a branch tab included.
    let root = root("history");
    let mut s = edited();
    s.execute("file.saveVersion", &json!({"name": "v1"})).unwrap();
    s.execute("branch.create", &json!({"name": "Explore"})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let next = crash_and_recover(r, &root);
    let ds = next.docs.first().unwrap();
    assert_eq!(ds.versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["v1"]);
    assert_eq!(ds.branches.iter().map(|b| (b.name.as_str(), rectangles(&b.head))).collect::<Vec<_>>(), [("Explore", 2)]);
    let _ = std::fs::remove_dir_all(&root);
}

/// The one copy under `root` (the run's folder), read back.
fn copy(root: &std::path::Path) -> figcraft_format::Loaded {
    let dir = std::fs::read_dir(root).unwrap().flatten().next().unwrap().path();
    let file = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).find(|f| f.extension().is_some_and(|e| e == "figcraft")).unwrap();
    figcraft_format::load_bytes_with_versions(&std::fs::read(file).unwrap()).unwrap()
}

#[test]
fn a_change_only_on_a_branch_tab_or_to_the_history_is_copied() {
    let root = root("history-only");
    let mut s = edited();
    s.execute("file.saveVersion", &json!({"name": "v1"})).unwrap();
    s.execute("branch.create", &json!({"name": "Explore"})).unwrap();
    for d in &mut s.docs {
        d.mark_saved();
    }
    let mut r = Recovery::start(&root).unwrap();
    // An edit on the branch tab only: the main file has no changes of its own yet.
    s.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    r.write(&s, true);
    assert_eq!(copy(&root).branches.iter().map(|b| rectangles(&b.head)).collect::<Vec<_>>(), [2]);
    s.execute("shape.rectangle", &json!({"x": 40, "y": 0, "width": 10, "height": 10})).unwrap();
    r.write(&s, true);
    assert_eq!(copy(&root).branches.iter().map(|b| rectangles(&b.head)).collect::<Vec<_>>(), [3]);
    // A version renamed on the main file leaves its document as it was.
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    r.write(&s, true);
    let id = s.docs[0].versions[0].id.clone();
    s.execute("version.rename", &json!({"id": id, "name": "v1 (renamed)"})).unwrap();
    r.write(&s, true);
    assert_eq!(copy(&root).versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["v1 (renamed)"]);
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

fn slow_write(path: std::path::PathBuf) -> std::thread::JoinHandle<bool> {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        std::fs::write(path, b"stale").is_ok()
    })
}

/// Whether `path` is gone, or goes within a few seconds: on a busy machine a cleanup can end a
/// little after the slow write it waits for, while a copy that came back stays.
fn gone_soon(path: &std::path::Path) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while path.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    !path.exists()
}

#[test]
fn saving_or_closing_waits_for_a_slow_write_so_the_copy_does_not_come_back() {
    let root = root("slow-cleanup");
    let mut s = edited();
    let mut r = Recovery::start(&root).unwrap();
    let dir = std::fs::read_dir(&root).unwrap().flatten().next().unwrap().path();
    let uid = s.docs[0].uid;
    let copy = dir.join(format!("{uid}.figcraft"));
    r.hold(uid, 1, slow_write(copy.clone()));
    s.ds_mut().unwrap().mark_saved();
    r.write(&s, false);
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(gone_soon(&copy), "a saved document's copy stays removed");
    // Closed: the same.
    let s = edited();
    let uid = s.docs[0].uid;
    let copy = dir.join(format!("{uid}.figcraft"));
    r.hold(uid, 1, slow_write(copy.clone()));
    r.write(&Session::empty(), false);
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(gone_soon(&copy), "a closed document's copy stays removed");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn quitting_without_asking_ends_a_closed_documents_cleanup_first() {
    // A closed document's cancelled write is still running when Quit copies the unsaved one.
    // Quit waits for that cleanup: past the exit, its copy would stay and reopen next start.
    let root = root("quit-drain");
    let s = edited();
    let mut r = Recovery::start(&root).unwrap();
    let dir = std::fs::read_dir(&root).unwrap().flatten().next().unwrap().path();
    let closed = s.docs[0].uid + 1000;
    let copy = dir.join(format!("{closed}.figcraft"));
    let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (writer_copy, writer_ended) = (copy.clone(), std::sync::Arc::clone(&ended));
    r.hold(
        closed,
        1,
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let ok = std::fs::write(writer_copy, b"stale").is_ok();
            writer_ended.store(true, std::sync::atomic::Ordering::Release);
            ok
        }),
    );
    r.write(&s, false);
    r.quit(&s, false);
    assert!(ended.load(std::sync::atomic::Ordering::Acquire), "quit waited for the cancelled write");
    assert!(!copy.exists(), "the closed document's copy was removed before the exit");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_copy_made_after_a_dropped_one_is_not_removed_with_it() {
    let root = root("recopy");
    let mut s = edited();
    let mut r = Recovery::start(&root).unwrap();
    let dir = std::fs::read_dir(&root).unwrap().flatten().next().unwrap().path();
    let uid = s.docs[0].uid;
    let copy = dir.join(format!("{uid}.figcraft"));
    let (go, held) = std::sync::mpsc::channel::<()>();
    let to = copy.clone();
    r.hold(
        uid,
        1,
        std::thread::spawn(move || {
            let _ = held.recv();
            std::fs::write(to, b"stale").is_ok()
        }),
    );
    // Saved while its copy is still being written: the copy is dropped once that write ends.
    s.ds_mut().unwrap().mark_saved();
    r.write(&s, false);
    s.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    r.write(&s, false);
    assert!(!r.copying(uid), "the replacement waits for the cleanup");
    go.send(()).unwrap();
    r.write(&s, true);
    assert!(std::fs::read(&copy).is_ok_and(|b| b != b"stale"), "the new edit's copy is kept");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_emergency_save_waits_for_the_write_in_flight_and_copies_the_newest_revision() {
    let root = root("slow-emergency");
    let s = edited();
    let mut r = Recovery::start(&root).unwrap();
    let dir = std::fs::read_dir(&root).unwrap().flatten().next().unwrap().path();
    let uid = s.docs[0].uid;
    let copy = dir.join(format!("{uid}.figcraft"));
    r.hold(uid, 0, slow_write(copy.clone()));
    r.write(&s, true);
    assert!(std::fs::read(&copy).is_ok_and(|b| b != b"stale"), "the newest revision replaced the slow write");
    let _ = std::fs::remove_dir_all(&root);
}

/// The files named `*.figcraft` in the run folder under `root`.
fn copy_count(root: &std::path::Path) -> usize {
    let Some(dir) = std::fs::read_dir(root).unwrap().flatten().next().map(|e| e.path()) else { return 0 };
    std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "figcraft")).count()
}

/// A folder at the path of `s`'s first document's copy in the run folder under `root`.
fn blocked_copy(root: &std::path::Path, s: &Session) -> std::path::PathBuf {
    let dir = std::fs::read_dir(root).unwrap().flatten().next().unwrap().path();
    let blocker = dir.join(format!("{}.figcraft", s.docs[0].uid));
    std::fs::create_dir(&blocker).unwrap();
    blocker
}

#[test]
fn a_copy_that_failed_is_tried_again_without_another_edit() {
    let root = root("retry");
    let s = edited();
    let mut r = Recovery::start(&root).unwrap();
    // A folder where the copy goes makes its write fail on every platform (renaming the run folder
    // away fails on Windows, where the run's lock file keeps it open).
    let blocker = blocked_copy(&root, &s);
    r.write(&s, true);
    std::fs::remove_dir(&blocker).unwrap();
    // Nothing was edited since: the same revision still has to be copied.
    r.write(&s, true);
    assert_eq!(copy_count(&root), 1, "the failed revision was copied again");
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_background_copy_that_failed_is_tried_again_without_another_edit() {
    let root = root("retry-bg");
    let s = edited();
    let mut r = Recovery::start(&root).unwrap();
    let blocker = blocked_copy(&root, &s);
    r.write(&s, false);
    // Let the failing write end before the way is clear again.
    std::thread::sleep(std::time::Duration::from_millis(300));
    std::fs::remove_dir(&blocker).unwrap();
    for _ in 0..50 {
        r.write(&s, false);
        if copy_count(&root) == 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(copy_count(&root), 1, "the failed revision was copied again");
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_document_too_large_to_be_opened_again_is_not_copied_again_until_it_changes_and_is_told_once() {
    let root = root("too-large");
    let mut s = edited();
    let mut r = Recovery::start(&root).unwrap();
    r.hold_up_to(|_, _| 100);
    r.write(&s, true);
    assert_eq!((r.take_uncopied(&s).len(), copy_count(&root)), (1, 0));
    // The same revision would fail again: nothing is written or waited for. A quit still asks.
    r.hold_up_to(figcraft_format::document_limit);
    assert_eq!(r.tick(&s, 0.0), None);
    assert!(!r.keep_all(&s) && copy_count(&root) == 0);
    // An edit makes another try, and a second failure isn't told again.
    let shape = json!({"x": 0, "y": 0, "width": 4, "height": 4});
    r.hold_up_to(|_, _| 100);
    s.execute("shape.rectangle", &shape).unwrap();
    assert!(!r.keep_all(&s) && r.take_uncopied(&s).is_empty());
    r.hold_up_to(figcraft_format::document_limit);
    s.execute("shape.rectangle", &shape).unwrap();
    assert!(r.keep_all(&s) && copy_count(&root) == 1);
    // Once a copy was made, a document that no longer has one is told again.
    r.hold_up_to(|_, _| 100);
    s.execute("shape.rectangle", &shape).unwrap();
    assert!(!r.keep_all(&s) && r.take_uncopied(&s).len() == 1);
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_copy_made_while_a_version_is_previewed_is_of_the_file_not_the_version() {
    let root = root("preview");
    let mut s = edited();
    s.execute("file.saveVersion", &json!({"name": "v1"})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    // The one-rectangle version shows in place of the two-rectangle file.
    s.execute("version.preview", &json!({"index": 0})).unwrap();
    assert_eq!(rectangles(s.doc().unwrap()), 1, "the preview shows");
    assert!(s.ds().unwrap().is_dirty(), "the file itself still has unsaved changes");
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let next = crash_and_recover(r, &root);
    assert_eq!(rectangles(next.doc().unwrap()), 2, "the file comes back, not the version shown");
    assert_eq!(next.docs[0].versions.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["v1"]);
    let _ = std::fs::remove_dir_all(&root);
}

/// `s` with an image placed in its document: the image's key and bytes.
fn place_image(s: &mut Session, root: &std::path::Path) -> (String, Vec<u8>) {
    place_image_from(s, root, 7)
}

/// [`place_image`] of a picture made from `seed` (the same seed, the same picture).
fn place_image_from(s: &mut Session, root: &std::path::Path, mut seed: u32) -> (String, Vec<u8>) {
    // Noise, so the image doesn't compress to almost nothing.
    let picture = image::RgbaImage::from_fn(96, 96, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        image::Rgba([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255])
    });
    let file = root.with_extension("png");
    picture.save(&file).unwrap();
    let placed = s.execute("image.place", &json!({"path": file.to_string_lossy()})).unwrap();
    let _ = std::fs::remove_file(&file);
    let hash = placed["image"].as_str().unwrap().to_string();
    let bytes = s.doc().unwrap().images[&hash].bytes().unwrap().to_vec();
    (hash, bytes)
}

#[test]
fn images_are_written_once_beside_the_copies_and_come_back_after_a_crash() {
    // #3180: a copy rewrote every image each time the document changed.
    let root = root("images");
    let mut s = edited();
    let (hash, bytes) = place_image(&mut s, &root);
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let dir = root.join(std::process::id().to_string());
    let image = dir.join("images").join(&hash);
    assert_eq!(std::fs::read(&image).unwrap(), bytes, "the image is kept beside the copy");
    let copy = dir.join(format!("{}.figcraft", s.docs[0].uid));
    assert!(std::fs::metadata(&copy).unwrap().len() < bytes.len() as u64, "the copy itself holds no image");
    // A later copy leaves the image already written alone.
    std::fs::write(&image, b"left alone").unwrap();
    s.execute("shape.rectangle", &json!({"x": 30, "y": 0, "width": 4, "height": 4})).unwrap();
    r.write(&s, true);
    assert_eq!(std::fs::read(&image).unwrap(), b"left alone");
    std::fs::write(&image, &bytes).unwrap();
    // The run crashes; the next start puts the image back into the document.
    drop(r);
    let left = root.join("crashed");
    std::fs::rename(&dir, &left).unwrap();
    let (next, mut r) = restart(&root);
    assert_eq!(next.doc().unwrap().images.get(&hash).and_then(|i| i.bytes()).map(|b| b.to_vec()), Some(bytes.clone()));
    assert_eq!(rectangles(next.doc().unwrap()), 3, "two rectangles and the image layer");
    // Once this run has its own copy, the old folder goes, images and all.
    r.write(&next, true);
    r.tick(&next, 100.0);
    assert!(!left.exists());
    assert_eq!(std::fs::read(dir.join("images").join(&hash)).unwrap(), bytes);
    r.finish();
    assert!(!dir.exists(), "a normal quit removes the images too");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_copy_whose_image_is_missing_or_damaged_comes_back_without_it() {
    for damage in ["missing", "damaged"] {
        let root = root(&format!("image-{damage}"));
        let mut s = edited();
        let (hash, _) = place_image(&mut s, &root);
        let mut r = Recovery::start(&root).unwrap();
        r.write(&s, true);
        let image = root.join(std::process::id().to_string()).join("images").join(&hash);
        if damage == "missing" {
            std::fs::remove_file(&image).unwrap();
        } else {
            std::fs::write(&image, b"not the image").unwrap();
        }
        let next = crash_and_recover(r, &root);
        assert_eq!(rectangles(next.doc().unwrap()), 2, "the document comes back, its image layer too");
        assert!(!next.doc().unwrap().images.contains_key(&hash), "{damage}: left out");
        assert!(next.message.as_deref().is_some_and(|m| m.contains("missing or damaged")), "{damage}: the app says so: {:?}", next.message);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// A copy of a saved file that lost an image isn't the whole document: it comes back with no path,
/// so a save can't replace the file, which still has the image (#3470).
#[test]
fn a_copy_that_lost_an_image_doesnt_come_back_as_its_file() {
    let root = root("image-of-file");
    let files = self::root("image-of-file-saved");
    std::fs::create_dir_all(&files).unwrap();
    let path = files.join("A.figcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    let (hash, _) = place_image(&mut s, &root);
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    let saved = std::fs::read(&path).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    std::fs::remove_file(root.join(std::process::id().to_string()).join("images").join(&hash)).unwrap();
    let mut next = crash_and_recover(r, &root);
    let ds = next.ds().unwrap();
    assert!(ds.is_dirty() && ds.path.is_none() && !ds.doc.images.contains_key(&hash));
    assert!(next.execute("file.save", &json!({})).is_err(), "saving asks where");
    assert_eq!(std::fs::read(&path).unwrap(), saved, "the file keeps its image");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&files);
}

/// A file opened with images left in it (past what is read from one file) isn't whole in its tab,
/// nor in the tab's copy: the copy comes back with no path, so a save can't cut them from the file.
#[test]
fn a_copy_of_a_file_with_images_left_in_it_doesnt_come_back_as_it() {
    let root = root("left-in-file");
    let files = self::root("left-in-file-saved");
    std::fs::create_dir_all(&files).unwrap();
    let path = files.join("A.figcraft").to_string_lossy().into_owned();
    Session::new().execute("file.saveAs", &json!({"path": path})).unwrap();
    let saved = std::fs::read(&path).unwrap();
    let mut s = Session::empty();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let tab = s.docs.remove(0).with_images_left_in_file(&path, 3);
    s.docs.push(tab);
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    crashed(&s, &root);
    let mut next = Session::empty();
    assert_eq!(recover(&root, &mut next), 1);
    assert!(next.ds().unwrap().is_dirty() && next.ds().unwrap().path.is_none());
    assert!(next.execute("file.save", &json!({})).is_err(), "saving asks where");
    assert_eq!(std::fs::read(&path).unwrap(), saved, "the file keeps its images");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&files);
}

/// `s` with a second unsaved document holding the same image as the first.
fn two_documents_sharing_an_image(root: &std::path::Path) -> (Session, String) {
    let mut s = edited();
    let (hash, _) = place_image(&mut s, root);
    s.execute("file.new", &json!({})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    assert_eq!(place_image(&mut s, root).0, hash);
    (s, hash)
}

#[test]
fn documents_sharing_an_image_write_it_once_even_at_the_same_time() {
    let root = root("image-shared");
    let (s, hash) = two_documents_sharing_an_image(&root);
    let mut r = Recovery::start(&root).unwrap();
    // Both copies are written on threads of their own at once.
    r.write(&s, false);
    // Wait for them.
    r.write(&s, true);
    assert_eq!(copy_count(&root), 2);
    assert_eq!(r.image_writes(), 1, "one write of the shared image");
    assert!(root.join(std::process::id().to_string()).join("images").join(&hash).is_file());
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_image_goes_once_no_copy_uses_it() {
    let root = root("image-reclaim");
    let (mut s, hash) = two_documents_sharing_an_image(&root);
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let image = root.join(std::process::id().to_string()).join("images").join(&hash);
    // One of them is saved: the other's copy still uses the image.
    s.docs[0].mark_saved();
    r.write(&s, true);
    assert_eq!(copy_count(&root), 1);
    assert!(image.is_file());
    // Then the other is closed without saving: nothing needs the image any more.
    s.execute("file.close", &json!({"index": 1, "force": true})).unwrap();
    r.write(&s, true);
    assert_eq!(copy_count(&root), 0);
    assert!(!image.exists(), "the image goes with the last copy that used it");
    // Edited again, the document's copy writes it again.
    s.execute("shape.rectangle", &json!({"x": 40, "y": 0, "width": 4, "height": 4})).unwrap();
    r.write(&s, true);
    assert!(image.is_file());
    assert_eq!(r.image_writes(), 2);
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_image_a_newer_copy_no_longer_uses_goes() {
    let root = root("image-superseded");
    let mut s = edited();
    let (old, _) = place_image_from(&mut s, &root, 7);
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let images = root.join(std::process::id().to_string()).join("images");
    assert!(images.join(&old).is_file());
    // The image is taken out again and another put in its place.
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!s.doc().unwrap().images.contains_key(&old), "undone with its layer");
    let (new, _) = place_image_from(&mut s, &root, 8);
    r.write(&s, true);
    assert!(images.join(&new).is_file());
    assert!(!images.join(&old).exists(), "no copy uses it any more");
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_copy_that_cant_be_removed_keeps_its_images() {
    let root = root("image-stuck");
    let mut s = edited();
    let (hash, _) = place_image(&mut s, &root);
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let dir = root.join(std::process::id().to_string());
    // Something takes the copy's place that its removal can't remove: a folder.
    let copy = dir.join(format!("{}.figcraft", s.docs[0].uid));
    std::fs::remove_file(&copy).unwrap();
    std::fs::create_dir(&copy).unwrap();
    s.ds_mut().unwrap().mark_saved();
    r.write(&s, true);
    assert!(copy.exists());
    assert!(dir.join("images").join(&hash).is_file(), "what stays on disk keeps the images it needs");
    std::fs::remove_dir(&copy).unwrap();
    r.finish();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_copy_whose_images_cant_be_put_back_stays_as_it_was() {
    let root = root("image-unjoinable");
    let mut s = edited();
    place_image(&mut s, &root);
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let dir = root.join(std::process::id().to_string());
    let copy = dir.join(format!("{}.figcraft", s.docs[0].uid));
    // The copy is cut short: its images can't be put back into it.
    let whole = std::fs::read(&copy).unwrap();
    let damaged = whole[..whole.len() / 2].to_vec();
    std::fs::write(&copy, &damaged).unwrap();
    drop(r);
    let mut next = Session::empty();
    assert_eq!(recover(&root, &mut next), 0, "not opened without its images");
    assert_eq!(std::fs::read(&copy).unwrap(), damaged, "left as it was, for a later start");
    let leftovers = std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "tmp")).count();
    assert_eq!(leftovers, 0, "no partial archive is left behind");
    assert!(dir.join("images").is_dir(), "its images stay with it");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn entries_that_arent_regular_files_are_passed_over_at_startup() {
    let root = root("not-files");
    let mut s = edited();
    let (hash, _) = place_image(&mut s, &root);
    let mut r = Recovery::start(&root).unwrap();
    r.write(&s, true);
    let dir = root.join(std::process::id().to_string());
    // A folder where an image was, and a folder named like a copy.
    let image = dir.join("images").join(&hash);
    std::fs::remove_file(&image).unwrap();
    std::fs::create_dir(&image).unwrap();
    std::fs::create_dir(dir.join("7.figcraft")).unwrap();
    drop(r);
    let mut next = Session::empty();
    assert_eq!(recover(&root, &mut next), 1, "the real copy still comes back");
    assert!(!next.doc().unwrap().images.contains_key(&hash), "the folder isn't read as the image");
    assert!(next.message.as_deref().is_some_and(|m| m.contains("missing or damaged")));
    assert!(dir.join("7.figcraft").is_dir(), "left where it is");
    let _ = std::fs::remove_dir_all(&root);
}
