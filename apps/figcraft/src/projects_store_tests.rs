//! The project library's file: kept and read back, a backup of the last good one, a damaged or
//! repaired file kept aside (never lost), one that can't be read or a newer build's backup never
//! written over, two windows that never silently undo each other's changes, and a first run that
//! starts from the recent design files.

use std::path::{Path, PathBuf};

use figcraft_engine::projects::{Favorite, Projects};
use figcraft_ui_egui::{ProjectsNotSaved, ProjectsNotice};

use crate::projects_store::{BACKUP, FILE, read, reload, seeded, write};

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("figcraft-projects-store-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn library() -> Projects {
    let mut p = Projects::default();
    let northwind = p.create_folder("NORTHWIND BUILDERS", 1).unwrap();
    let social = p.create_folder("Social Media", 2).unwrap();
    p.move_files(&["/w/post.figcraft".to_string()], Some(&social), 3).unwrap();
    p.set_favorite(&Favorite::Folder(northwind), true, 4).unwrap();
    p.unsaved = false;
    p
}

/// Keep `p` as a window that has read the file as it is now does.
fn save(d: &Path, p: &Projects) -> Result<(), ProjectsNotSaved> {
    let mut seen = std::fs::read(d.join(FILE)).ok();
    write(d, p, &mut seen, false)
}

/// The files in `d`, but the lock the saves take turns at.
fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.ends_with(".lock")).collect();
    v.sort();
    v
}

#[test]
fn kept_and_read_back_whole() {
    let d = dir("roundtrip");
    assert!(read(&d).projects.is_none(), "none yet");
    let p = library();
    save(&d, &p).unwrap();
    let back = read(&d);
    assert_eq!(back.projects.as_ref(), Some(&p));
    assert!(back.notice.is_none() && back.blocked.is_none());
    // The second save keeps the first as the backup; no staging file is left behind.
    let mut q = p.clone();
    q.create_folder("LUMEN", 5).unwrap();
    save(&d, &q).unwrap();
    assert_eq!(names(&d), [FILE, BACKUP]);
    let (bak, _) = Projects::from_json(&std::fs::read_to_string(d.join(BACKUP)).unwrap()).unwrap();
    assert_eq!(bak, p);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_damaged_file_is_kept_aside_and_the_backup_comes_back() {
    let d = dir("damaged");
    let p = library();
    save(&d, &p).unwrap();
    save(&d, &p).unwrap();
    std::fs::write(d.join(FILE), b"{ \"folders\": [ truncated").unwrap();
    let back = read(&d);
    assert_eq!(back.projects.as_ref().map(|x| &x.folders), Some(&p.folders), "the last good copy");
    assert!(back.projects.as_ref().is_some_and(|x| x.unsaved), "kept again at once");
    let Some(ProjectsNotice::Restored { kept: Some(kept) }) = back.notice else { panic!("{:?}", back.notice) };
    assert_eq!(std::fs::read(&kept).unwrap(), b"{ \"folders\": [ truncated", "the damaged file is kept as it was");
    assert!(back.blocked.is_none());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn damaged_without_a_backup_starts_empty_and_keeps_the_file() {
    let d = dir("nobackup");
    std::fs::write(d.join(FILE), b"not json").unwrap();
    let back = read(&d);
    assert_eq!(back.projects, Some(Projects::default()));
    let Some(ProjectsNotice::Damaged { kept: Some(kept) }) = back.notice else { panic!("{:?}", back.notice) };
    assert_eq!(std::fs::read(kept).unwrap(), b"not json");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn broken_references_are_repaired_and_the_original_kept() {
    let d = dir("repaired");
    let text = r#"{"version":1,"next_id":3,"folders":[{"id":"f1","name":"A"}],"files":[{"path":"/a.figcraft","folder":"f7"}],"favorites":[{"type":"folder","id":"f8"}]}"#;
    std::fs::write(d.join(FILE), text).unwrap();
    let back = read(&d);
    let p = back.projects.unwrap();
    assert!(p.folder("f1").is_some());
    assert_eq!(p.file("/a.figcraft").unwrap().folder, None, "the file is kept, in no folder");
    assert!(p.favorites.is_empty());
    assert!(p.unsaved);
    let Some(ProjectsNotice::Repaired { fixes, kept: Some(kept) }) = back.notice else { panic!() };
    assert_eq!(fixes, 2);
    assert_eq!(std::fs::read_to_string(kept).unwrap(), text);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_file_that_cant_be_read_is_never_written_over() {
    let d = dir("unreadable");
    // A folder where the file should be: it can't be read as text.
    std::fs::create_dir_all(d.join(FILE)).unwrap();
    let back = read(&d);
    assert!(back.projects.is_none());
    assert!(back.blocked.is_some());
    assert!(matches!(back.notice, Some(ProjectsNotice::Unreadable { .. })));
    // The services refuse to save over it.
    let mut svc = crate::services::Desktop::load_from(Some(d.clone()), crate::recovery::Shared::default());
    assert!(figcraft_ui_egui::Services::save_projects(&mut svc, &library(), false).is_err());
    assert!(d.join(FILE).is_dir(), "left as it was");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_removed_file_comes_back_from_its_backup() {
    let d = dir("removed");
    save(&d, &library()).unwrap();
    save(&d, &library()).unwrap();
    std::fs::remove_file(d.join(FILE)).unwrap();
    let back = read(&d);
    assert_eq!(back.projects.map(|p| p.folders.len()), Some(2));
    assert!(matches!(back.notice, Some(ProjectsNotice::Restored { kept: None })));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_first_run_starts_from_the_recent_design_files() {
    let recents: Vec<String> = ["/w/new.figcraft", "/w/pic.png", "/w/old.fig", "/w/x.sketch"].iter().map(|s| s.to_string()).collect();
    let p = seeded(&recents);
    let paths: Vec<&str> = p.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["/w/x.sketch", "/w/old.fig", "/w/new.figcraft"], "oldest first, images left out");
    assert!(p.unsaved);
    assert!(!seeded(&[]).unsaved);
}

#[test]
fn the_services_keep_the_library_where_the_preferences_are() {
    let d = dir("services");
    let mut svc = crate::services::Desktop::load_from(Some(d.clone()), crate::recovery::Shared::default());
    assert!(svc.projects.is_none());
    figcraft_ui_egui::Services::save_projects(&mut svc, &library(), false).unwrap();
    let again = crate::services::Desktop::load_from(Some(d.clone()), crate::recovery::Shared::default());
    assert_eq!(again.projects, Some(library()));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_file_past_the_size_cap_is_set_aside_unread_and_the_backup_comes_back() {
    let d = dir("huge");
    save(&d, &library()).unwrap();
    save(&d, &library()).unwrap();
    let cap = u64::try_from(figcraft_engine::projects::MAX_BYTES).unwrap();
    std::fs::File::create(d.join(FILE)).unwrap().set_len(cap + 1).unwrap();
    let back = read(&d);
    assert!(matches!(back.notice, Some(ProjectsNotice::Restored { kept: Some(_) })), "{:?}", back.notice);
    assert_eq!(back.projects.unwrap().folders, library().folders);
    let _ = std::fs::remove_dir_all(d);
}

/// Repaired, but the original can't be copied aside: the repaired library is never saved over it.
#[cfg(unix)]
#[test]
fn a_repair_whose_original_cant_be_kept_is_never_saved() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("unprotected");
    let text = r#"{"version":1,"next_id":2,"folders":[{"id":"f1","name":"A"}],"files":[{"path":"/a.figcraft","folder":"f9"}]}"#;
    std::fs::write(d.join(FILE), text).unwrap();
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
    let writable = std::fs::write(d.join("probe"), b"").is_ok();
    let back = read(&d);
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !writable {
        assert!(matches!(back.notice, Some(ProjectsNotice::Unprotected { .. })), "{:?}", back.notice);
        assert!(back.blocked.is_some());
        assert!(back.projects.is_some_and(|p| !p.unsaved));
    }
    let _ = std::fs::remove_dir_all(d);
}

/// A library of files with long paths whose saved form is exactly `len` bytes.
fn of_size(len: usize) -> Projects {
    use figcraft_engine::projects::ProjectFile;
    let file = |i: usize, pad: usize| ProjectFile { path: format!("/w/{i:06}-{}.figcraft", "x".repeat(pad)), ..Default::default() };
    let mut p = Projects::default();
    let base = p.to_json().len();
    p.files.push(file(0, 4_000));
    let each = p.to_json().len() - base;
    let n = (len - base) / each - 1;
    p.files = (0..n).map(|i| file(i, 4_000)).collect();
    // The last file's path takes up what is left.
    p.files.push(file(n, 0));
    let short = p.to_json().len();
    *p.files.last_mut().unwrap() = file(n, len - short);
    assert_eq!(p.to_json().len(), len);
    p
}

#[test]
fn a_library_saved_at_the_size_cap_reads_back_whole() {
    let d = dir("at-cap");
    let p = of_size(figcraft_engine::projects::MAX_BYTES);
    save(&d, &p).unwrap();
    let back = read(&d);
    assert!(back.notice.is_none(), "{:?}", back.notice);
    assert_eq!(back.projects.unwrap().files, p.files);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_library_past_the_size_cap_isnt_saved_and_the_last_good_file_stays() {
    let d = dir("past-cap");
    save(&d, &library()).unwrap();
    assert!(save(&d, &of_size(figcraft_engine::projects::MAX_BYTES + 1)).is_err());
    let back = read(&d);
    assert!(back.notice.is_none(), "{:?}", back.notice);
    assert_eq!(back.projects.unwrap().files, library().files);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_backup_past_the_size_cap_is_not_restored() {
    let d = dir("huge-backup");
    let cap = u64::try_from(figcraft_engine::projects::MAX_BYTES).unwrap();
    std::fs::File::create(d.join(BACKUP)).unwrap().set_len(cap + 1).unwrap();
    let back = read(&d);
    assert!(back.projects.is_none() && back.notice.is_none(), "no library and nothing restored: {:?}", back.notice);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_newer_library_is_left_as_it_is_and_never_written_over() {
    let d = dir("newer");
    let text = format!(r#"{{"version":{},"folders":[{{"id":"f1","name":"A"}}],"shelves":[1]}}"#, figcraft_engine::projects::VERSION + 1);
    std::fs::write(d.join(FILE), &text).unwrap();
    let back = read(&d);
    assert!(back.projects.is_none() && back.blocked.is_some());
    assert!(matches!(back.notice, Some(ProjectsNotice::Unreadable { .. })));
    let mut svc = crate::services::Desktop::load_from(Some(d.clone()), crate::recovery::Shared::default());
    assert!(figcraft_ui_egui::Services::save_projects(&mut svc, &library(), false).is_err());
    assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), text, "kept whole for the newer build");
    assert_eq!(names(&d), [FILE], "nothing set aside or added");
    let _ = std::fs::remove_dir_all(d);
}

#[cfg(unix)]
#[test]
fn the_library_and_its_backup_are_readable_by_their_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("private");
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    // An older world-readable file: its backup and the new file are narrowed.
    save(&d, &library()).unwrap();
    std::fs::set_permissions(d.join(FILE), std::fs::Permissions::from_mode(0o644)).unwrap();
    save(&d, &library()).unwrap();
    assert_eq!((mode(&d.join(FILE)), mode(&d.join(BACKUP))), (0o600, 0o600));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_window_never_saves_over_a_library_another_window_changed() {
    let d = dir("two-windows");
    save(&d, &library()).unwrap();
    // Two windows read the same library.
    let (mut a, mut b) = (read(&d), read(&d));
    let mut mine = a.projects.take().unwrap();
    mine.create_folder("Lumen", 5).unwrap();
    mine.unsaved = false;
    write(&d, &mine, &mut a.baseline, false).unwrap();
    // The other window's older copy: refused, and the first window's folder stays.
    let mut theirs = b.projects.take().unwrap();
    theirs.create_folder("Studio Nine", 6).unwrap();
    assert_eq!(write(&d, &theirs, &mut b.baseline, false), Err(ProjectsNotSaved::Changed));
    assert_eq!(read(&d).projects.as_ref(), Some(&mine));
    // Taking the other window's library, later saves build on it.
    let mut fresh = reload(&d, &mut b.baseline).unwrap();
    assert_eq!(fresh, mine);
    fresh.create_folder("Studio Nine", 6).unwrap();
    write(&d, &fresh, &mut b.baseline, false).unwrap();
    // Or kept over it, when the person chose this window's.
    let mut a_again = a.baseline.clone();
    assert_eq!(write(&d, &mine, &mut a_again, false), Err(ProjectsNotSaved::Changed));
    write(&d, &mine, &mut a.baseline, true).unwrap();
    assert_eq!(read(&d).projects, Some(mine));
    let _ = std::fs::remove_dir_all(d);
}

/// A newer build's backup standing in for a missing or damaged library: kept whole, and nothing
/// is saved that would replace it.
#[test]
fn a_newer_backup_is_never_written_over() {
    let newer = format!(r#"{{"version":{},"folders":[{{"id":"f1","name":"A"}}],"shelves":[1]}}"#, figcraft_engine::projects::VERSION + 1);
    for damaged in [false, true] {
        let d = dir(if damaged { "newer-backup-damaged" } else { "newer-backup-missing" });
        std::fs::write(d.join(BACKUP), &newer).unwrap();
        if damaged {
            std::fs::write(d.join(FILE), b"{ broken").unwrap();
        }
        let back = read(&d);
        assert!(back.projects.is_none() && back.blocked.is_some(), "damaged: {damaged}");
        assert!(matches!(back.notice, Some(ProjectsNotice::Unreadable { .. })));
        let mut svc = crate::services::Desktop::load_from(Some(d.clone()), crate::recovery::Shared::default());
        for _ in 0..2 {
            assert!(figcraft_ui_egui::Services::save_projects(&mut svc, &library(), false).is_err());
        }
        assert_eq!(std::fs::read_to_string(d.join(BACKUP)).unwrap(), newer, "damaged: {damaged}");
        let _ = std::fs::remove_dir_all(d);
    }
}

/// A newer build's backup next to a good library: the library reads, but no save replaces it.
#[test]
fn a_newer_backup_beside_a_good_library_is_never_written_over() {
    let d = dir("newer-backup-good");
    save(&d, &library()).unwrap();
    let newer = format!(r#"{{"version":{},"folders":[]}}"#, figcraft_engine::projects::VERSION + 1);
    std::fs::write(d.join(BACKUP), &newer).unwrap();
    assert_eq!(read(&d).projects, Some(library()));
    assert!(matches!(save(&d, &library()), Err(ProjectsNotSaved::Failed(_))));
    assert_eq!(std::fs::read_to_string(d.join(BACKUP)).unwrap(), newer);
    let _ = std::fs::remove_dir_all(d);
}

/// Recovery takes the save lock: while another window holds it, a damaged file stays where it is.
#[test]
fn a_damaged_file_is_left_in_place_while_another_window_saves() {
    use craft_settings::SettingsFiles;
    let d = dir("recover-locked");
    std::fs::write(d.join(FILE), b"{ broken").unwrap();
    let held = craft_settings::DiskFiles.lock(&d.join(FILE)).unwrap();
    let back = std::thread::spawn({
        let d = d.clone();
        move || read(&d)
    })
    .join()
    .unwrap();
    drop(held);
    assert!(back.blocked.is_some());
    assert_eq!(std::fs::read(d.join(FILE)).unwrap(), b"{ broken");
    let _ = std::fs::remove_dir_all(d);
}

/// A missing library whose backup can't be looked at under the lock: never a first run that a
/// later save would put in place of the backup.
#[test]
fn a_backup_read_while_another_window_saves_is_never_replaced() {
    use craft_settings::SettingsFiles;
    let d = dir("backup-locked");
    save(&d, &library()).unwrap();
    std::fs::rename(d.join(FILE), d.join(BACKUP)).unwrap();
    let held = craft_settings::DiskFiles.lock(&d.join(FILE)).unwrap();
    let back = std::thread::spawn({
        let d = d.clone();
        move || read(&d)
    })
    .join()
    .unwrap();
    drop(held);
    // Saving is blocked for this run, so a seeded library never becomes the file a second save
    // would turn into the backup.
    assert!(back.projects.is_none() && back.blocked.is_some(), "{:?}", back.notice);
    // Once the lock is free, the backup comes back as before.
    assert_eq!(
        read(&d).projects.map(|mut p| {
            p.unsaved = false;
            p
        }),
        Some(library())
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_damaged_backup_is_kept_aside_rather_than_replaced_unseen() {
    let d = dir("damaged-backup");
    std::fs::write(d.join(BACKUP), b"{ half a backup").unwrap();
    let back = read(&d);
    assert!(back.projects.is_none() && back.blocked.is_none(), "{:?}", back.notice);
    let aside: Vec<String> = names(&d).into_iter().filter(|n| n.contains("broken")).collect();
    assert_eq!(aside.len(), 1, "{:?}", names(&d));
    assert_eq!(std::fs::read(d.join(&aside[0])).unwrap(), b"{ half a backup");
    let _ = std::fs::remove_dir_all(d);
}
