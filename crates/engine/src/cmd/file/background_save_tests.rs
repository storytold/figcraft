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

#[test]
fn disk_conflict_overwrite_does_not_replace_a_later_unseen_save() {
    let path = file("newer-save");
    let mut app = Session::new();
    app.execute("file.save", &json!({"path": path})).unwrap();
    app.execute("page.rename", &json!({"name": "Local edit"})).unwrap();
    let mut other = Session::empty();
    other.execute("file.open", &json!({"path": path})).unwrap();
    other.execute("page.rename", &json!({"name": "First external edit"})).unwrap();
    other.execute("file.save", &json!({})).unwrap();
    app.execute("file.refresh", &json!({})).unwrap();
    let pending = PreparedNativeSave::prepare(&mut app, &json!({"overwrite": true})).unwrap().unwrap();
    other.execute("page.rename", &json!({"name": "Later external edit"})).unwrap();
    other.execute("file.save", &json!({})).unwrap();
    let latest = std::fs::read(&path).unwrap();
    assert!(pending.write().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), latest);
    assert!(app.ds().unwrap().is_dirty());
    let _ = std::fs::remove_file(path);
}

/// An open branch holds back refresh, with or without a no-op rename detaching the saved snapshot.
fn deferred_external_save(path: &str, repeat_rename: bool) -> (Session, Session) {
    let (mut app, _) = on_a_branch(path);
    app.execute("doc.switch", &json!({"index": 0})).unwrap();
    app.execute("page.rename", &json!({"name": "Local page"})).unwrap();
    app.execute("file.save", &json!({})).unwrap();
    let baseline = app.ds().unwrap().on_disk.clone();
    if repeat_rename {
        app.execute("page.rename", &json!({"name": "Local page"})).unwrap();
    }

    let mut other = Session::empty();
    other.execute("file.open", &json!({"path": path})).unwrap();
    other.execute("page.rename", &json!({"name": "External save"})).unwrap();
    other.execute("file.save", &json!({})).unwrap();
    let result = app.execute("file.refresh", &json!({})).unwrap();
    assert_eq!(result["refreshed"], json!([]));
    assert_eq!(result["conflicts"], json!([]));
    assert_eq!(result["errors"], json!([]));
    let ds = app.ds().unwrap();
    assert_eq!(ds.on_disk, baseline);
    assert_eq!(ds.is_dirty(), repeat_rename);
    assert!(!app.docs[1].is_dirty());
    assert!(ds.disk_conflict(&app).is_none());
    let observed = crate::file_access::stamp(path).unwrap();
    assert_eq!(ds.reload_stamp(&app), repeat_rename.then_some(&observed));
    (app, other)
}

#[test]
fn disk_conflict_overwrite_saves_only_the_branch_history_in_its_snapshot() {
    for background in [false, true] {
        let path = file("branch-version-overwrite");
        let (mut app, _) = deferred_external_save(&path, false);
        app.execute("doc.switch", &json!({"index": 1})).unwrap();
        let add_version = |s: &mut Session| {
            s.execute("file.saveVersion", &json!({"name": "Branch draft"})).unwrap();
            // The next command moves the new version into the main tab's branch history.
            s.execute("version.list", &json!({})).unwrap();
        };
        let version_on_disk = || {
            let loaded = figcraft_format::load_file_with_versions(std::path::Path::new(&path)).unwrap();
            loaded.branches[0].versions.iter().any(|v| v.name == "Branch draft")
        };
        if background {
            save_in_background(&mut app, json!({"overwrite": true}), add_version);
            assert!(!version_on_disk());
            assert!(app.docs[0].is_dirty(), "the main file still needs to save the branch version");
            app.execute("file.save", &json!({})).unwrap();
        } else {
            add_version(&mut app);
            app.execute("file.save", &json!({"overwrite": true})).unwrap();
        }
        assert!(version_on_disk());
        assert!(app.docs.iter().all(|tab| !tab.is_dirty()));
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn disk_conflict_api_overwrite_only_accepts_the_deferred_save_it_observed() {
    for repeat_rename in [true, false] {
        let path = file("deferred-overwrite");
        let (mut app, mut other) = deferred_external_save(&path, repeat_rename);
        other.execute("page.rename", &json!({"name": "Later external save"})).unwrap();
        other.execute("file.save", &json!({})).unwrap();
        let latest = std::fs::read(&path).unwrap();
        assert!(app.execute("file.save", &json!({"overwrite": true})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), latest);
        assert_eq!(app.ds().unwrap().is_dirty(), repeat_rename);

        app.execute("file.refresh", &json!({})).unwrap();
        app.execute("file.save", &json!({"overwrite": true})).unwrap();
        assert!(!app.ds().unwrap().is_dirty());
        other.execute("file.revert", &json!({})).unwrap();
        assert_eq!(other.doc().unwrap().node(other.page().unwrap()).unwrap().name, "Local page");
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn disk_conflict_background_overwrite_from_a_branch_rechecks_the_deferred_save() {
    for repeat_rename in [true, false] {
        let path = file("deferred-branch-overwrite");
        let (mut app, mut other) = deferred_external_save(&path, repeat_rename);
        app.execute("doc.switch", &json!({"index": 1})).unwrap();
        let pending = PreparedNativeSave::prepare(&mut app, &json!({"overwrite": true})).unwrap().unwrap();
        other.execute("page.rename", &json!({"name": "Later external save"})).unwrap();
        other.execute("file.save", &json!({})).unwrap();
        let latest = std::fs::read(&path).unwrap();
        assert!(pending.write().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), latest);
        assert_eq!(app.docs[0].is_dirty(), repeat_rename);

        app.execute("file.refresh", &json!({})).unwrap();
        save_in_background(&mut app, json!({"overwrite": true}), |_| {});
        assert!(!app.docs[0].is_dirty());
        other.execute("file.revert", &json!({})).unwrap();
        assert_eq!(other.doc().unwrap().node(other.page().unwrap()).unwrap().name, "Local page");
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn disk_conflict_overwrite_rechecks_when_a_gesture_or_read_error_kept_the_old_document() {
    for busy in [true, false] {
        let path = file(if busy { "busy-overwrite" } else { "damaged-overwrite" });
        let mut app = Session::new();
        app.execute("file.save", &json!({"path": path})).unwrap();
        let mut other = Session::empty();
        other.execute("file.open", &json!({"path": path})).unwrap();
        if busy {
            app.begin_interaction("Drag").unwrap();
            other.execute("page.rename", &json!({"name": "External save"})).unwrap();
            other.execute("file.save", &json!({})).unwrap();
        } else {
            std::fs::write(&path, b"damaged replacement").unwrap();
        }
        let refresh = app.execute("file.refresh", &json!({"automatic": true})).unwrap();
        assert_eq!(refresh["refreshed"], json!([]));
        assert_eq!(refresh["errors"].as_array().unwrap().is_empty(), busy);
        if busy {
            assert!(app.ds().unwrap().interaction.is_some());
            app.cancel_interaction().unwrap();
        }
        assert!(!app.ds().unwrap().is_dirty());
        other.execute("page.rename", &json!({"name": "Latest external save"})).unwrap();
        other.execute("file.save", &json!({"overwrite": true})).unwrap();
        let latest = std::fs::read(&path).unwrap();
        assert!(app.execute("file.save", &json!({"overwrite": true})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), latest);

        let retry = app.execute("file.refresh", &json!({})).unwrap();
        assert_eq!(retry["refreshed"].as_array().unwrap().len(), 1);
        assert!(app.ds().unwrap().refresh_failure.is_none());
        assert_eq!(app.doc().unwrap().node(app.page().unwrap()).unwrap().name, "Latest external save");
        app.execute("file.save", &json!({"overwrite": true})).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn disk_conflict_an_unreadable_path_cannot_authorise_an_overwrite() {
    let path = file("unreadable-overwrite");
    let mut app = Session::new();
    app.execute("file.save", &json!({"path": path})).unwrap();
    std::fs::remove_file(&path).unwrap();
    let result = app.execute("file.refresh", &json!({})).unwrap();
    assert!(!result["errors"].as_array().unwrap().is_empty());
    assert!(app.execute("file.save", &json!({"overwrite": true})).is_err());
    assert!(!std::path::Path::new(&path).exists());

    let mut other = Session::new();
    other.execute("page.rename", &json!({"name": "Returned file"})).unwrap();
    other.execute("file.save", &json!({"path": path})).unwrap();
    let returned = std::fs::read(&path).unwrap();
    assert!(PreparedNativeSave::prepare(&mut app, &json!({"overwrite": true})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), returned);
    app.execute("file.refresh", &json!({})).unwrap();
    assert_eq!(app.doc().unwrap().node(app.page().unwrap()).unwrap().name, "Returned file");
    app.execute("file.save", &json!({"overwrite": true})).unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn disk_conflict_a_confirmed_overwrite_cannot_recreate_a_moved_file() {
    for overwrite in [false, true] {
        let path = file(if overwrite { "overwrite-moved" } else { "save-moved" });
        let mut app = Session::new();
        app.execute("file.save", &json!({"path": path})).unwrap();
        app.execute("page.rename", &json!({"name": "Local edit"})).unwrap();
        if overwrite {
            let mut other = Session::empty();
            other.execute("file.open", &json!({"path": path})).unwrap();
            other.execute("page.rename", &json!({"name": "External edit"})).unwrap();
            other.execute("file.save", &json!({})).unwrap();
            let refresh = app.execute("file.refresh", &json!({})).unwrap();
            assert_eq!(refresh["conflicts"].as_array().unwrap().len(), 1);
        }
        let params = json!({"overwrite": overwrite});
        let pending = PreparedNativeSave::prepare(&mut app, &params).unwrap().unwrap();
        let original = std::fs::read(&path).unwrap();
        let moved = format!("{path}.moved");
        std::fs::rename(&path, &moved).unwrap();
        let refresh = app.execute("file.refresh", &json!({})).unwrap();
        assert!(!refresh["errors"].as_array().unwrap().is_empty());
        if overwrite {
            assert!(pending.write().is_err());
            assert!(PreparedNativeSave::prepare(&mut app, &params).is_err());
            assert!(!std::path::Path::new(&path).exists());
            assert!(app.ds().unwrap().is_dirty());
        } else {
            pending.write().unwrap().commit(&mut app);
            assert!(!app.ds().unwrap().is_dirty());
            app.execute("file.revert", &json!({})).unwrap();
            assert_eq!(app.doc().unwrap().node(app.page().unwrap()).unwrap().name, "Local edit");
            std::fs::remove_file(&path).unwrap();
        }
        assert_eq!(std::fs::read(&moved).unwrap(), original);
        if overwrite {
            // The very same file is back. The temporary stat error must not hide a match.
            std::fs::rename(moved, &path).unwrap();
            app.execute("file.save", &params).unwrap();
            assert!(app.ds().unwrap().refresh_failure.is_none());
            std::fs::remove_file(path).unwrap();
        } else {
            std::fs::remove_file(moved).unwrap();
        }
    }
}

#[test]
fn disk_conflict_an_ordinary_save_does_not_conflict_with_its_own_rename() {
    let path = file("own-rename");
    let mut app = Session::new();
    for name in ["First save", "Replace the saved file"] {
        app.execute("page.rename", &json!({"name": name})).unwrap();
        save_in_background(&mut app, json!({"path": path}), |_| {});
        let refresh = app.execute("file.refresh", &json!({})).unwrap();
        assert_eq!(refresh["refreshed"], json!([]), "a save must not cause a reload of its own file");
        app.execute("page.rename", &json!({"name": "Next edit"})).unwrap();
        assert_eq!(app.execute("file.refresh", &json!({})).unwrap()["conflicts"], json!([]));
    }
    app.execute("file.save", &json!({})).unwrap();
    let _ = std::fs::remove_file(path);
}

#[test]
fn disk_conflict_overwrite_rechecks_after_finding_image_stores() {
    use std::sync::atomic::{AtomicBool, Ordering};

    // Make a later write land at a precise point, without sleeping or racing a thread.
    #[derive(Debug)]
    struct Writer {
        path: std::path::PathBuf,
        armed: AtomicBool,
    }
    impl figcraft_doc::ImageLoader for Writer {
        fn store_id(&self) -> u64 {
            1
        }
        fn load(&self, _: &str) -> Option<Arc<Vec<u8>>> {
            Some(Arc::new(vec![1]))
        }
        fn stream_to(&self, _: &str, _: &mut dyn std::io::Write) -> std::io::Result<bool> {
            Ok(false)
        }
        fn source_path(&self) -> Option<&std::path::Path> {
            if self.armed.swap(false, Ordering::Relaxed) {
                std::fs::write(&self.path, b"saved during image lookup").unwrap();
            }
            Some(&self.path)
        }
    }

    let path = file("image-lookup");
    let mut app = Session::new();
    app.execute("file.save", &json!({"path": path})).unwrap();
    app.execute("page.rename", &json!({"name": "Local edit"})).unwrap();
    std::fs::write(&path, b"first external save").unwrap();
    app.execute("file.refresh", &json!({})).unwrap();
    // An image kept only for Undo is pinned during preparation. Its store still needs
    // to release the backing handle before the archive can be replaced.
    let writer = Arc::new(Writer { path: path.clone().into(), armed: AtomicBool::new(false) });
    let image = figcraft_doc::ImageData::lazy("old".into(), 1, 1, 1, writer.clone());
    Arc::make_mut(&mut app.ds_mut().unwrap().saved_doc).images.insert("old".into(), image);
    let pending = PreparedNativeSave::prepare(&mut app, &json!({"overwrite": true})).unwrap().unwrap();
    writer.armed.store(true, Ordering::Relaxed);
    assert!(pending.write().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"saved during image lookup");
    assert!(app.ds().unwrap().is_dirty());
    let _ = std::fs::remove_file(path);
}

#[test]
fn disk_conflict_commit_cannot_claim_another_writers_save() {
    for edit_again in [false, true] {
        let path = file(if edit_again { "commit-dirty" } else { "commit-clean" });
        let mut app = Session::new();
        app.execute("file.save", &json!({"path": path})).unwrap();
        app.execute("page.rename", &json!({"name": "Local edit"})).unwrap();
        let write_elsewhere = |name| {
            let mut other = Session::empty();
            other.execute("file.open", &json!({"path": path})).unwrap();
            other.execute("page.rename", &json!({"name": name})).unwrap();
            other.execute("file.save", &json!({})).unwrap();
        };
        write_elsewhere("First external edit");
        app.execute("file.refresh", &json!({})).unwrap();
        let pending = PreparedNativeSave::prepare(&mut app, &json!({"overwrite": true})).unwrap().unwrap();
        let done = pending.write().unwrap();
        // The worker has replaced the file. Its completion is still waiting for the UI thread.
        write_elsewhere("Newest external edit");
        let latest = std::fs::read(&path).unwrap();
        if edit_again {
            app.execute("page.rename", &json!({"name": "Unsaved after write"})).unwrap();
        }
        done.commit(&mut app);
        let refresh = app.execute("file.refresh", &json!({})).unwrap();
        let ds = app.ds().unwrap();
        let page = &ds.doc.node(ds.page).unwrap().name;
        if edit_again {
            assert_eq!(page, "Unsaved after write");
            assert!(ds.is_dirty());
            assert_eq!(refresh["conflicts"].as_array().unwrap().len(), 1);
            assert!(app.execute("file.save", &json!({})).is_err(), "another save still needs consent");
        } else {
            assert_eq!(page, "Newest external edit", "a clean tab reloads the later write");
            assert!(!ds.is_dirty());
        }
        assert_eq!(std::fs::read(&path).unwrap(), latest);
        let _ = std::fs::remove_file(path);
    }
}

/// Recovery recorded the original path, but the file wasn't there to get a stamp from.
fn recovered_without_stamp(name: &str) -> (Session, String) {
    use base64::Engine as _;

    let path = file(name);
    let mut source = Session::new();
    source.execute("page.rename", &json!({"name": "Recovered edit"})).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(file_bytes(source.ds().unwrap()).unwrap());
    let mut app = Session::empty();
    app.execute("file.recover", &json!({"data": data, "file": path})).unwrap();
    let ds = app.ds().unwrap();
    assert_eq!(ds.path.as_deref(), Some(path.as_str()));
    assert!(ds.on_disk.is_none() && ds.is_dirty());
    (app, path)
}

#[test]
fn disk_conflict_a_returning_original_stops_recovery_saves_even_during_encoding() {
    let (mut app, path) = recovered_without_stamp("recovery-return");
    let pending = PreparedNativeSave::prepare(&mut app, &json!({})).unwrap().unwrap();
    let auto = FileSnapshot::of(app.ds().unwrap());
    let mut other = Session::new();
    other.execute("page.rename", &json!({"name": "External edit"})).unwrap();
    other.execute("file.save", &json!({"path": path})).unwrap();
    let original = std::fs::read(&path).unwrap();

    assert!(pending.write().is_err(), "the original returned after the initial checks");
    let bytes = auto.encode().unwrap();
    assert!(auto.save(&mut app, &bytes).is_err(), "auto-save must also check after encoding");
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let refresh = app.execute("file.refresh", &json!({"automatic": true})).unwrap();
    assert_eq!(refresh["conflicts"].as_array().unwrap().len(), 1);
    assert!(app.execute("file.save", &json!({})).is_err());
    assert!(app.execute("file.saveAs", &json!({"path": path})).is_err());
    let auto = FileSnapshot::of(app.ds().unwrap());
    assert!(auto.save(&mut app, &bytes).is_err(), "refresh did not authorise auto-save");
    let ds = app.ds().unwrap();
    assert!(ds.is_dirty());
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Recovered edit");
    assert_eq!(std::fs::read(&path).unwrap(), original);

    app.execute("file.save", &json!({"overwrite": true})).unwrap();
    assert!(!app.ds().unwrap().is_dirty());
    other.execute("file.revert", &json!({})).unwrap();
    assert_eq!(other.doc().unwrap().node(other.page().unwrap()).unwrap().name, "Recovered edit");
    let _ = std::fs::remove_file(path);
}

#[test]
fn disk_conflict_recovery_overwrite_respects_an_absent_or_moved_original_after_refresh() {
    let (mut app, path) = recovered_without_stamp("recovery-overwrite");
    let overwrite = json!({"overwrite": true});
    app.execute("file.refresh", &json!({})).unwrap();
    let pending = PreparedNativeSave::prepare(&mut app, &overwrite).unwrap().unwrap();
    std::fs::write(&path, b"returned original").unwrap();
    assert!(pending.write().is_err());
    assert!(app.execute("file.save", &overwrite).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"returned original");

    let refresh = app.execute("file.refresh", &json!({})).unwrap();
    assert_eq!(refresh["conflicts"].as_array().unwrap().len(), 1);
    std::fs::remove_file(&path).unwrap();
    app.execute("file.refresh", &json!({})).unwrap();
    assert!(app.ds().unwrap().disk_conflict(&app).is_none());
    assert!(app.execute("file.save", &overwrite).is_err());
    assert!(!std::path::Path::new(&path).exists());
    std::fs::write(&path, b"another external save").unwrap();
    assert!(app.execute("file.save", &overwrite).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"another external save");
    app.execute("file.refresh", &json!({})).unwrap();
    app.execute("file.save", &overwrite).unwrap();
    app.execute("file.save", &overwrite).unwrap(); // No stale guard after a successful save.
    app.execute("file.revert", &json!({})).unwrap();
    assert_eq!(app.doc().unwrap().node(app.page().unwrap()).unwrap().name, "Recovered edit");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn disk_conflict_recovery_keeps_the_cli_overwrite_choice_without_a_refresh() {
    let (mut app, path) = recovered_without_stamp("recovery-cli");
    std::fs::write(&path, b"the returning file").unwrap();
    assert!(app.execute("file.save", &json!({})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"the returning file");
    app.execute("file.save", &json!({"overwrite": true})).unwrap();
    let mut reopened = Session::empty();
    reopened.execute("file.open", &json!({"path": path})).unwrap();
    let ds = reopened.ds().unwrap();
    assert_eq!(ds.doc.node(ds.page).unwrap().name, "Recovered edit");
    let _ = std::fs::remove_file(path);
}

#[test]
fn disk_conflict_recovery_can_create_a_missing_original_and_save_it_again() {
    for auto in [false, true] {
        let (mut app, path) = recovered_without_stamp(if auto { "recovery-create-auto" } else { "recovery-create" });
        let refresh = app.execute("file.refresh", &json!({"automatic": true})).unwrap();
        assert_eq!(refresh["conflicts"], json!([]));
        assert_eq!(refresh["errors"], json!([]));
        if auto {
            let snapshot = FileSnapshot::of(app.ds().unwrap());
            let bytes = snapshot.encode().unwrap();
            assert!(snapshot.save(&mut app, &bytes).unwrap());
        } else {
            save_in_background(&mut app, json!({}), |_| {});
        }
        let ds = app.ds().unwrap();
        assert!(!ds.is_dirty());
        assert_eq!(ds.on_disk.as_ref(), Some(&crate::file_access::stamp(&path).unwrap()));
        app.execute("page.rename", &json!({"name": "Next edit"})).unwrap();
        app.execute("file.save", &json!({})).unwrap();
        let _ = std::fs::remove_file(path);
    }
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
