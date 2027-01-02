//! A save confirmed some time after its bytes were taken (a page hosting the browser build stores
//! them, then answers): the file is saved as of those bytes, never as of edits made meanwhile.

use serde_json::json;

use crate::Session;
use crate::cmd::file::FileSnapshot;

fn rect(s: &mut Session, x: f64) {
    s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 10, "height": 10})).unwrap();
}

#[test]
fn a_confirmed_save_with_no_edits_since_clears_the_unsaved_changes() {
    let mut s = Session::new();
    rect(&mut s, 0.0);
    let snapshot = FileSnapshot::of(s.ds().unwrap());
    assert!(s.ds().unwrap().is_dirty());
    assert!(snapshot.delivered(&mut s));
    assert!(!s.ds().unwrap().is_dirty());
}

#[test]
fn edits_made_while_the_save_was_on_its_way_stay_unsaved() {
    let mut s = Session::new();
    rect(&mut s, 0.0);
    let snapshot = FileSnapshot::of(s.ds().unwrap());
    rect(&mut s, 20.0);
    assert!(snapshot.delivered(&mut s));
    assert!(s.ds().unwrap().is_dirty(), "the second rectangle never reached the host");
}

#[test]
fn a_later_snapshot_still_counts_after_an_earlier_one_was_confirmed() {
    let mut s = Session::new();
    rect(&mut s, 0.0);
    let first = FileSnapshot::of(s.ds().unwrap());
    rect(&mut s, 20.0);
    s.execute("file.saveVersion", &json!({"name": "v1"})).unwrap();
    let mut second = FileSnapshot::of(s.ds().unwrap());
    assert!(first.delivered_before(&mut s, &mut second));
    assert!(s.ds().unwrap().is_dirty(), "the second one isn't stored yet");
    assert!(second.delivered(&mut s));
    assert!(!s.ds().unwrap().is_dirty());
}

#[test]
fn a_confirmation_for_a_tab_saved_or_closed_since_changes_nothing() {
    let mut s = Session::new();
    rect(&mut s, 0.0);
    let snapshot = FileSnapshot::of(s.ds().unwrap());
    s.execute("file.markSaved", &json!({})).unwrap();
    rect(&mut s, 20.0);
    assert!(!snapshot.delivered(&mut s), "another save happened since");
    assert!(s.ds().unwrap().is_dirty());

    let snapshot = FileSnapshot::of(s.ds().unwrap());
    s.execute("file.close", &json!({"force": true})).unwrap();
    assert!(!snapshot.delivered(&mut s), "the tab is gone");
}

#[test]
fn recovering_a_blank_copy_stays_dirty_until_saved() {
    let dir = std::env::temp_dir().join(format!("figcraft-4408-recover-blank-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let disk_path = dir.join("single-layer.figcraft").to_string_lossy().into_owned();
    let copy_path = dir.join("recovery-copy.figcraft").to_string_lossy().into_owned();

    // Save a file with one default page and one layer, then delete the layer so the document is blank.
    let mut s = Session::new();
    let layer = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].as_u64().unwrap();
    s.execute("file.save", &json!({"path": disk_path})).unwrap();
    let stamp = s.ds().unwrap().on_disk.as_ref().unwrap().to_text();
    s.execute("edit.delete", &json!({"ids": [layer]})).unwrap();
    assert!(s.ds().unwrap().is_dirty());
    let copy_bytes = crate::cmd::file::file_bytes(s.ds().unwrap()).unwrap();
    std::fs::write(&copy_path, &copy_bytes).unwrap();

    // Recovering that blank copy must leave it dirty and prompt on close until saved.
    let mut recovered = Session::empty();
    recovered.execute("file.recover", &json!({"path": copy_path, "file": disk_path, "stamp": stamp})).unwrap();
    assert!(recovered.ds().unwrap().is_dirty(), "recovered blank copy must stay dirty until saved");
    recovered.ui_requests.clear();
    assert!(recovered.execute("file.close", &json!({})).is_err(), "closing a recovered blank copy without force must prompt");
    assert!(recovered.ui_requests.iter().any(|u| u.kind == "dialog.unsaved"), "closing must request dialog.unsaved");

    // Editing and undoing back to the recovered blank state must still stay dirty before a real save.
    rect(&mut recovered, 10.0);
    assert!(recovered.undo().unwrap());
    assert!(recovered.ds().unwrap().is_dirty(), "undoing back to an unsaved recovery copy must stay dirty");

    // Saving writes the blank copy over the disk file and clears dirty; closing then succeeds.
    recovered.execute("file.save", &json!({})).unwrap();
    assert!(!recovered.ds().unwrap().is_dirty(), "saving the recovered copy clears dirty");
    assert!(recovered.execute("file.close", &json!({})).is_ok(), "closing after saving succeeds without prompt");

    let mut reopened = Session::empty();
    reopened.execute("file.open", &json!({"path": disk_path})).unwrap();
    assert_eq!(reopened.doc().unwrap().nodes().filter(|n| !n.is_page()).count(), 0, "saved deletion persists on disk");

    // A recovered blank copy without a disk path stays dirty until delivered (or marked saved),
    // and undoing a post-snapshot edit clears dirty once that snapshot was delivered.
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(&copy_bytes);
    let mut unbacked = Session::empty();
    unbacked.execute("file.recover", &json!({"data": data})).unwrap();
    assert!(unbacked.ds().unwrap().is_dirty());
    let snapshot = FileSnapshot::of(unbacked.ds().unwrap());
    rect(&mut unbacked, 30.0);
    assert!(snapshot.delivered(&mut unbacked));
    assert!(unbacked.ds().unwrap().is_dirty(), "concurrent edit after snapshot stays dirty");
    assert!(unbacked.undo().unwrap());
    assert!(!unbacked.ds().unwrap().is_dirty(), "undoing back to the delivered snapshot clears dirty");

    // Even when a recovered document has the exact same content as its placeholder saved_doc
    // (without relying on distinct NodeGuids), unsaved() must stay dirty until saved.
    let mut matching = crate::DocState::new(figcraft_doc::Document::new("Blank"), None).unsaved();
    matching.doc = std::sync::Arc::new((*matching.saved_doc).clone());
    assert!(matching.doc.same_saved_content(&matching.saved_doc));
    assert!(matching.is_dirty(), "unsaved() must not treat its placeholder saved_doc as a real saved copy");
    matching.mark_saved();
    assert!(!matching.is_dirty());

    let _ = std::fs::remove_dir_all(&dir);
}
