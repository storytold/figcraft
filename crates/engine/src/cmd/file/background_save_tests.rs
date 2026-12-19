// The browser build writes no files on another thread.
#![cfg(not(target_arch = "wasm32"))]

use super::*;

fn file(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("figcraft-engine-background-save-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join("design.figcraft").to_string_lossy().into_owned()
}

/// `file.save` with `p`, written as the window writes it: prepared, then written while the
/// document may change (`meanwhile`), then committed.
fn save_in_background(s: &mut Session, p: Value, meanwhile: impl FnOnce(&mut Session)) {
    let prepared = PreparedNativeSave::prepare(s, &p).unwrap().expect("a native save");
    meanwhile(s);
    prepared.write().unwrap().commit(s);
}

#[test]
fn a_save_to_a_new_file_reads_as_saved_and_edits_made_while_writing_do_not() {
    let path = file("edits");
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    save_in_background(&mut s, json!({"path": path}), |_| {});
    let ds = s.ds().unwrap();
    assert_eq!(ds.path.as_deref(), Some(path.as_str()));
    assert!(!ds.is_dirty(), "the tab took the saved file's name and reads as saved");

    save_in_background(&mut s, json!({}), |s| {
        s.execute("shape.rectangle", &json!({"width": 20, "height": 20})).unwrap();
    });
    assert!(s.ds().unwrap().is_dirty(), "the edit made while writing is not in the file");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_background_save_from_a_branch_tab_writes_the_branch_as_edited() {
    let path = file("branch");
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.save", &json!({"path": path})).unwrap();
    s.execute("branch.create", &json!({"name": "Explore"})).unwrap();
    s.execute("node.set", &json!({"id": r, "props": {"name": "Edited on the branch"}})).unwrap();
    save_in_background(&mut s, json!({}), |_| {});
    let loaded = figcraft_format::load_file_with_versions(std::path::Path::new(&path)).unwrap();
    let head = &loaded.branches.first().expect("the branch was saved").head;
    assert_eq!(head.node(NodeId(r)).unwrap().name, "Edited on the branch");
    assert!(!s.ds().unwrap().is_dirty(), "the branch tab was saved with its file");
    let _ = std::fs::remove_file(&path);
}

/// A session on the tab of a branch of a file saved at `path`, and the id of its rectangle.
fn on_a_branch(path: &str) -> (Session, u64) {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.save", &json!({"path": path})).unwrap();
    s.execute("branch.create", &json!({"name": "Explore"})).unwrap();
    (s, r)
}

#[test]
fn a_branch_tab_edited_while_its_file_is_written_stays_unsaved() {
    let path = file("branch-edited");
    let (mut s, r) = on_a_branch(&path);
    save_in_background(&mut s, json!({}), |s| {
        s.execute("node.set", &json!({"id": r, "props": {"name": "Edited while writing"}})).unwrap();
    });
    let head = || figcraft_format::load_file_with_versions(std::path::Path::new(&path)).unwrap().branches.remove(0).head;
    assert_ne!(head().node(NodeId(r)).unwrap().name, "Edited while writing");
    assert!(s.ds().unwrap().is_dirty(), "the branch edit made while writing is not in the file");

    s.execute("file.save", &json!({})).unwrap();
    assert_eq!(head().node(NodeId(r)).unwrap().name, "Edited while writing");
    assert!(!s.ds().unwrap().is_dirty());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_version_saved_on_a_branch_tab_while_its_file_is_written_is_in_the_next_save() {
    let path = file("branch-version");
    let (mut s, _) = on_a_branch(&path);
    save_in_background(&mut s, json!({}), |s| {
        s.execute("file.saveVersion", &json!({"name": "While writing"})).unwrap();
    });
    s.execute("file.save", &json!({})).unwrap();
    let loaded = figcraft_format::load_file_with_versions(std::path::Path::new(&path)).unwrap();
    assert!(loaded.branches[0].versions.iter().any(|v| v.name == "While writing"), "the branch's version was saved");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_file_changed_on_disk_while_it_is_written_is_not_replaced() {
    let path = file("changed");
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    s.execute("file.save", &json!({"path": path})).unwrap();
    s.execute("shape.rectangle", &json!({"width": 20, "height": 20})).unwrap();
    let prepared = PreparedNativeSave::prepare(&mut s, &json!({})).unwrap().expect("a native save");
    // Another app writes the file after the checks passed, while the save is being written.
    std::fs::write(&path, b"another app's file").unwrap();
    assert!(prepared.write().is_err(), "the save is refused");
    assert_eq!(std::fs::read(&path).unwrap(), b"another app's file", "the other app's changes stay");
    assert!(s.ds().unwrap().is_dirty());
    let _ = std::fs::remove_file(&path);
}

/// A save prepared, then `then` (a revert or a discarding close) before it is written: the file
/// keeps what it held, and the save says why it didn't replace it.
fn discarded_while_written(name: &str, then: &str, params: Value) {
    let path = file(name);
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap();
    s.execute("file.save", &json!({"path": path})).unwrap();
    let saved = std::fs::read(&path).unwrap();
    s.execute("shape.rectangle", &json!({"width": 20, "height": 20})).unwrap();
    let prepared = PreparedNativeSave::prepare(&mut s, &json!({})).unwrap().expect("a native save");
    s.execute(then, &params).unwrap();
    assert!(prepared.write().is_err(), "the save after {then} is refused");
    assert_eq!(std::fs::read(&path).unwrap(), saved, "the file keeps what {then} went back to");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_revert_while_a_save_is_written_keeps_the_file() {
    discarded_while_written("revert", "file.revert", json!({}));
}

#[test]
fn closing_without_saving_while_a_save_is_written_keeps_the_file() {
    discarded_while_written("close", "file.close", json!({"force": true}));
}

#[test]
fn background_acknowledgement_does_not_adopt_a_later_writers_generation() {
    let path = file("generation");
    let mut s = Session::new();
    let saved = PreparedNativeSave::prepare(&mut s, &json!({"path":path})).unwrap().unwrap().write().unwrap();
    let our_stamp = crate::file_access::stamp(&path).unwrap();
    figcraft_format::save_file(&figcraft_doc::Document::new("Other"), std::path::Path::new(&path), None).unwrap();
    saved.commit(&mut s);
    assert_eq!(s.ds().unwrap().on_disk.as_ref(), Some(&our_stamp));
    s.execute("page.rename", &json!({"name":"Edit"})).unwrap();
    assert!(s.execute("file.save", &json!({})).unwrap_err().to_string().contains("changed on disk"));
    std::fs::remove_file(path).unwrap();
}
