//! The project library: folders, files in them, favourites, and reading back what was kept.

use serde_json::json;

use crate::Session;
use crate::projects::*;

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// A library kept and read back, as the app does across a restart.
fn restarted(p: &Projects) -> Projects {
    let (back, fixes) = Projects::from_json(&p.to_json()).unwrap();
    assert_eq!(fixes, 0, "a library the app kept needs no repair");
    back
}

#[test]
fn a_folder_is_created_named_and_kept() {
    let mut p = Projects::default();
    let id = p.create_folder("  NORTHWIND BUILDERS ", 100).unwrap();
    assert!(p.unsaved);
    let f = p.folder(&id).unwrap();
    assert_eq!((f.name.as_str(), f.created), ("NORTHWIND BUILDERS", 100));
    let back = restarted(&p);
    assert_eq!(back.folder(&id).unwrap().name, "NORTHWIND BUILDERS");
    assert!(!back.unsaved);
}

#[test]
fn renaming_keeps_the_id_and_refuses_a_name_another_folder_has() {
    let mut p = Projects::default();
    let a = p.create_folder("Lumen", 0).unwrap();
    let b = p.create_folder("Studio Nine", 0).unwrap();
    p.rename_folder(&a, "LUMEN Branding").unwrap();
    assert_eq!(restarted(&p).folder(&a).unwrap().name, "LUMEN Branding");
    // Another folder has the name (case aside): refused, nothing changes.
    assert!(p.rename_folder(&b, "lumen branding").is_err());
    assert!(p.rename_folder(&b, "   ").is_err());
    assert_eq!(p.folder(&b).unwrap().name, "Studio Nine");
    // Its own name in another case is fine.
    p.rename_folder(&a, "Lumen branding").unwrap();
    assert_eq!(p.folder(&a).unwrap().name, "Lumen branding");
}

#[test]
fn a_folder_colour_is_kept_and_taken_away() {
    let mut s = kept();
    let id = run(&mut s, "projects.createFolder", json!({"name": "Lumen"}))["id"].as_str().unwrap().to_string();
    s.projects.unsaved = false;
    assert_eq!(run(&mut s, "projects.colorFolder", json!({"id": id, "color": "teal"}))["color"], "teal");
    assert!(s.projects.unsaved);
    assert_eq!(restarted(&s.projects).folder(&id).unwrap().color.as_deref(), Some("teal"), "survives a restart");
    // Only the palette's colours, and only a name or null.
    for bad in [json!("pink"), json!(3)] {
        assert!(s.execute("projects.colorFolder", &json!({"id": id, "color": bad})).is_err(), "{bad}");
    }
    assert_eq!(s.projects.folder(&id).unwrap().color.as_deref(), Some("teal"), "a refused colour changes nothing");
    assert_eq!(run(&mut s, "projects.colorFolder", json!({"id": id, "color": null}))["color"], json!(null));
    assert!(!restarted(&s.projects).to_json().contains("color"), "no colour, nothing written");
    // A colour this app doesn't know, read from a file, is repaired away.
    let mut raw: serde_json::Value = serde_json::from_str(&s.projects.to_json()).unwrap();
    raw["folders"][0]["color"] = json!("chartreuse");
    let (back, fixes) = Projects::from_json(&raw.to_string()).unwrap();
    assert_eq!((back.folder(&id).unwrap().color.as_deref(), fixes), (None, 1));
}

#[test]
fn the_same_name_twice_gets_a_number() {
    let mut p = Projects::default();
    let a = p.create_folder("Branding", 0).unwrap();
    let b = p.create_folder("branding", 0).unwrap();
    let c = p.create_folder("Branding", 0).unwrap();
    assert_eq!(p.folder(&b).unwrap().name, "branding 2");
    assert_eq!(p.folder(&c).unwrap().name, "Branding 3");
    assert_ne!(a, b);
    assert_ne!(b, c);
}

#[test]
fn names_are_cleaned_and_capped() {
    let mut p = Projects::default();
    let id = p.create_folder("a\nb\tc", 0).unwrap();
    assert_eq!(p.folder(&id).unwrap().name, "a b c");
    let long = "é".repeat(MAX_NAME + 50);
    let id = p.create_folder(&long, 0).unwrap();
    assert_eq!(p.folder(&id).unwrap().name.chars().count(), MAX_NAME);
    let id = p.create_folder("", 0).unwrap();
    assert_eq!(p.folder(&id).unwrap().name, UNTITLED);
}

#[test]
fn files_move_into_folders_and_out_and_stay_known() {
    let mut p = Projects::default();
    let northwind = p.create_folder("Northwind", 0).unwrap();
    assert!(p.touch("/w/logo.figcraft", None, 5));
    assert!(!p.touch("/w/logo.figcraft", None, 6), "a known file is left as it is");
    assert_eq!(p.move_files(&paths(&["/w/logo.figcraft", "/w/post.figcraft"]), Some(&northwind), 7).unwrap(), 2);
    let back = restarted(&p);
    let inside: Vec<&str> = back.files_in(Some(&northwind)).map(|f| f.path.as_str()).collect();
    assert_eq!(inside, ["/w/logo.figcraft", "/w/post.figcraft"]);
    assert_eq!(back.file("/w/logo.figcraft").unwrap().added, 5);
    // Out of the folder: still in the library, in no folder.
    p.move_files(&paths(&["/w/logo.figcraft"]), None, 8).unwrap();
    assert_eq!(p.files_in(Some(&northwind)).count(), 1);
    assert_eq!(p.file("/w/logo.figcraft").unwrap().folder, None);
    assert!(p.move_files(&paths(&["/w/a.figcraft"]), Some("f404"), 0).is_err());
    assert!(p.move_files(&paths(&[""]), None, 0).is_err());
}

#[test]
fn favourite_folders_and_files_come_and_go_without_touching_them() {
    let mut p = Projects::default();
    let northwind = p.create_folder("Northwind", 0).unwrap();
    p.move_files(&paths(&["/w/a.figcraft"]), Some(&northwind), 0).unwrap();
    assert!(p.set_favorite(&Favorite::Folder(northwind.clone()), true, 0).unwrap());
    assert!(!p.set_favorite(&Favorite::Folder(northwind.clone()), true, 0).unwrap(), "once only");
    assert!(p.set_favorite(&Favorite::File("/w/b.figcraft".into()), true, 0).unwrap());
    assert!(p.file("/w/b.figcraft").is_some(), "a favourite file joins the library");
    let back = restarted(&p);
    assert_eq!(back.favorites, [Favorite::Folder(northwind.clone()), Favorite::File("/w/b.figcraft".into())]);
    // Taken out of Favorites: the folder, its file and the file stay.
    p.set_favorite(&Favorite::Folder(northwind.clone()), false, 0).unwrap();
    p.set_favorite(&Favorite::File("/w/b.figcraft".into()), false, 0).unwrap();
    assert!(p.favorites.is_empty());
    assert!(p.folder(&northwind).is_some());
    assert_eq!(p.files.len(), 2);
    assert!(p.set_favorite(&Favorite::Folder("f404".into()), true, 0).is_err());
}

#[test]
fn deleting_a_folder_keeps_its_files_in_no_folder() {
    let mut p = Projects::default();
    let northwind = p.create_folder("Northwind", 0).unwrap();
    let social = p.create_folder("Social", 0).unwrap();
    p.move_files(&paths(&["/w/a.figcraft", "/w/b.figcraft"]), Some(&social), 0).unwrap();
    p.move_files(&paths(&["/w/c.figcraft"]), Some(&northwind), 0).unwrap();
    p.set_favorite(&Favorite::Folder(social.clone()), true, 0).unwrap();
    assert_eq!(p.delete_folder(&social).unwrap(), 2);
    assert!(p.folder(&social).is_none());
    assert_eq!(p.files.len(), 3, "no file is lost");
    assert_eq!(p.files_in(None).count(), 2);
    assert_eq!(p.files_in(Some(&northwind)).count(), 1, "another folder's files stay in it");
    assert!(p.favorites.is_empty(), "a deleted folder's favourite goes with it");
    assert!(p.delete_folder("f404").is_err());
}

#[test]
fn removing_from_the_library_forgets_only_the_record() {
    let mut p = Projects::default();
    p.set_favorite(&Favorite::File("/w/a.figcraft".into()), true, 0).unwrap();
    p.touch("/w/b.figcraft", None, 0);
    assert_eq!(p.remove_files(&paths(&["/w/a.figcraft", "/w/zzz.figcraft"])), 1);
    assert!(p.favorites.is_empty());
    assert_eq!(p.files.len(), 1);
}

#[test]
fn a_moved_file_is_found_again_with_its_place() {
    let mut p = Projects::default();
    let northwind = p.create_folder("Northwind", 0).unwrap();
    p.move_files(&paths(&["/old/a.figcraft"]), Some(&northwind), 0).unwrap();
    p.set_favorite(&Favorite::File("/old/a.figcraft".into()), true, 0).unwrap();
    p.relink("/old/a.figcraft", "/new/a.figcraft").unwrap();
    let f = p.file("/new/a.figcraft").unwrap();
    assert_eq!(f.folder.as_deref(), Some(northwind.as_str()));
    assert_eq!(p.favorites, [Favorite::File("/new/a.figcraft".into())]);
    p.touch("/other.figcraft", None, 0);
    assert!(p.relink("/new/a.figcraft", "/other.figcraft").is_err(), "a path known already");
    assert!(p.relink("/nope", "/x").is_err());
}

#[test]
fn ids_are_never_reused() {
    let mut p = Projects::default();
    let a = p.create_folder("A", 0).unwrap();
    p.delete_folder(&a).unwrap();
    let b = p.create_folder("B", 0).unwrap();
    assert_ne!(a, b);
    let back = restarted(&p);
    let mut back = back;
    let c = back.create_folder("C", 0).unwrap();
    assert!(c != a && c != b);
}

#[test]
fn damaged_references_are_repaired_and_counted() {
    let text = r#"{
        "version": 1, "next_id": 1,
        "folders": [
            {"id": "f1", "name": "A"},
            {"id": "f2", "name": "B"},
            {"id": "f1", "name": "duplicate"},
            {"id": "f3", "name": "  "},
            {"id": "", "name": "No id"}
        ],
        "files": [
            {"path": "/a.figcraft", "folder": "gone"},
            {"path": "/a.figcraft", "folder": "f1"},
            {"path": ""},
            {"path": "/b.figcraft", "folder": "f2"}
        ],
        "favorites": [
            {"type": "folder", "id": "gone"},
            {"type": "file", "id": "/c.figcraft"},
            {"type": "folder", "id": "f2"},
            {"type": "folder", "id": "f2"}
        ],
        "future_field": true
    }"#;
    let (p, fixes) = Projects::from_json(text).unwrap();
    assert!(fixes > 0);
    assert_eq!(p.folders.len(), 3, "a duplicate id and an empty one go");
    assert_eq!(p.folder("f1").unwrap().name, "A", "the first of a duplicate id stays");
    assert_eq!(p.folder("f3").unwrap().name, UNTITLED);
    assert_eq!(p.files.len(), 3, "duplicates and empty paths go; /c.figcraft joins as a favourite");
    assert_eq!(p.file("/a.figcraft").unwrap().folder, None, "its folder was gone");
    assert_eq!(p.file("/b.figcraft").unwrap().folder.as_deref(), Some("f2"));
    assert_eq!(p.favorites, [Favorite::File("/c.figcraft".into()), Favorite::Folder("f2".into())]);
    assert!(p.next_id > 3);
    // Repaired once, it stays as it is.
    assert_eq!(restarted(&p), p);
}

#[test]
fn text_that_isnt_a_library_is_refused() {
    assert!(Projects::from_json("").is_err());
    assert!(Projects::from_json("{ broken").is_err());
    assert!(Projects::from_json("[1, 2]").is_err());
    assert!(Projects::from_json(r#"{"folders": 5}"#).is_err());
    let (empty, _) = Projects::from_json("{}").unwrap();
    assert_eq!(empty, Projects::default());
}

// ------------------------------------------------------------------------------------------------
// The `projects.*` commands.

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-projects-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A session whose library an app keeps, as the desktop app's is.
fn kept() -> Session {
    let mut s = Session::empty();
    s.projects.kept = true;
    s
}

fn run(s: &mut Session, id: &str, p: serde_json::Value) -> serde_json::Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

#[test]
fn a_saved_file_joins_the_library_and_stays_when_it_leaves_the_recent_files() {
    let dir = temp_dir("saved");
    let mut s = Session::new();
    let path = dir.join("Logo.figcraft").to_string_lossy().into_owned();
    run(&mut s, "file.saveAs", json!({"path": path}));
    assert!(s.projects.file(&path).is_some());
    assert!(s.projects.unsaved);
    // Twenty other files later it is no longer recent, and still in the library.
    for i in 0..crate::cmd::file::MAX_RECENT {
        s.projects.unsaved = false;
        let other = dir.join(format!("other{i}.figcraft")).to_string_lossy().into_owned();
        run(&mut s, "file.saveAs", json!({"path": other}));
    }
    assert!(!s.prefs.recent_files.contains(&path));
    assert!(s.projects.file(&path).is_some());
    // An exported image isn't a project.
    let png = dir.join("x.png").to_string_lossy().into_owned();
    assert!(s.projects.file(&png).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn folders_files_and_favourites_through_commands() {
    let mut s = kept();
    let northwind = run(&mut s, "projects.createFolder", json!({"name": "NORTHWIND BUILDERS"}))["id"].as_str().unwrap().to_string();
    let social = run(&mut s, "projects.createFolder", json!({"name": "Social Media"}))["id"].as_str().unwrap().to_string();
    let r = run(&mut s, "projects.moveFiles", json!({"paths": ["/w/post.figcraft"], "folder": social}));
    assert_eq!(r["moved"], 1);
    run(&mut s, "projects.favorite", json!({"folder": northwind}));
    run(&mut s, "projects.favorite", json!({"path": "/w/post.figcraft", "on": true}));
    run(&mut s, "projects.renameFolder", json!({"id": social, "name": "Social"}));
    let listed = run(&mut s, "projects.list", json!({"folder": social}));
    assert_eq!(listed["files"][0]["path"], "/w/post.figcraft");
    assert_eq!(listed["files"][0]["favorite"], true);
    assert_eq!(listed["files"][0]["exists"], false);
    let all = run(&mut s, "projects.list", json!({}));
    assert_eq!(all["folders"].as_array().unwrap().len(), 2);
    assert_eq!(all["favorites"][0], json!({"type": "folder", "id": northwind}));
    // Toggled off again.
    assert_eq!(run(&mut s, "projects.favorite", json!({"folder": northwind}))["favorite"], false);
    run(&mut s, "projects.deleteFolder", json!({"id": northwind}));
    let d = run(&mut s, "projects.deleteFolder", json!({"id": social}));
    assert_eq!(d, json!({"files": 1}));
    assert_eq!(s.projects.files.len(), 1);
    assert_eq!(run(&mut s, "projects.removeFiles", json!({"path": "/w/post.figcraft"}))["removed"], 1);
    assert!(s.projects.files.is_empty() && s.projects.favorites.is_empty());
}

#[test]
fn bad_parameters_are_refused_and_change_nothing() {
    let mut s = kept();
    let before = s.projects.clone();
    for (id, p) in [
        ("projects.renameFolder", json!({"id": "f9", "name": "x"})),
        ("projects.renameFolder", json!({"id": "f9"})),
        ("projects.deleteFolder", json!({})),
        ("projects.moveFiles", json!({"paths": []})),
        ("projects.moveFiles", json!({"paths": [""]})),
        ("projects.moveFiles", json!({"paths": "nope"})),
        ("projects.moveFiles", json!({"path": "/a", "folder": "f9"})),
        ("projects.favorite", json!({})),
        ("projects.colorFolder", json!({"id": "f9", "color": "red"})),
        ("projects.favorite", json!({"folder": "f9"})),
        ("projects.relink", json!({"from": "/a", "to": "/definitely/not/here.figcraft"})),
        ("projects.list", json!({"folder": "f9"})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
    }
    assert_eq!(s.projects, before);
}

#[test]
fn a_malformed_folder_or_path_list_is_refused_whole() {
    let mut s = kept();
    let b = run(&mut s, "projects.createFolder", json!({"name": "B"}))["id"].as_str().unwrap().to_string();
    run(&mut s, "projects.moveFiles", json!({"paths": ["/w/a.figcraft", "/w/b.figcraft"], "folder": b}));
    let before = s.projects.clone();
    for (id, p) in [
        // Not "no folder": these would take the files out of B.
        ("projects.moveFiles", json!({"paths": ["/w/a.figcraft"], "folder": {}})),
        ("projects.moveFiles", json!({"paths": ["/w/a.figcraft"], "folder": 5})),
        // One entry that isn't a path: nothing moves or goes.
        ("projects.moveFiles", json!({"paths": ["/w/a.figcraft", 42]})),
        ("projects.removeFiles", json!({"paths": ["/w/a.figcraft", null]})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
    }
    assert_eq!(s.projects, before);
    // `null` still means no folder.
    assert_eq!(run(&mut s, "projects.moveFiles", json!({"paths": ["/w/a.figcraft"], "folder": null}))["moved"], 1);
}

#[test]
fn a_moved_file_is_located_again() {
    let dir = temp_dir("relink");
    let now = dir.join("new.figcraft");
    std::fs::write(&now, b"x").unwrap();
    let mut s = kept();
    let f = s.projects.create_folder("Northwind", 0).unwrap();
    s.projects.move_files(&["/missing/old.figcraft".to_string()], Some(&f), 0).unwrap();
    run(&mut s, "projects.relink", json!({"from": "/missing/old.figcraft", "to": now.to_string_lossy()}));
    assert_eq!(s.projects.file(&now.to_string_lossy()).unwrap().folder.as_deref(), Some(f.as_str()));
    // A folder isn't a file.
    s.projects.touch("/b.figcraft", None, 0);
    assert!(s.execute("projects.relink", &json!({"from": "/b.figcraft", "to": dir.to_string_lossy()})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn folder_ids_running_out_refuse_a_new_folder_instead_of_hanging() {
    let text = format!(r#"{{"next_id":{max},"folders":[{{"id":"f{max}","name":"Last"}}]}}"#, max = u64::MAX);
    let (mut p, _) = Projects::from_json(&text).unwrap();
    assert!(p.create_folder("Next", 0).is_err());
    assert_eq!(p.folders.len(), 1, "nothing was added");
}

#[test]
fn a_library_text_past_the_size_cap_is_refused() {
    let text = format!(r#"{{"files":[],"pad":"{}"}}"#, " ".repeat(MAX_BYTES));
    assert!(Projects::from_json(&text).is_err());
}

#[test]
fn a_file_is_favourited_only_when_the_library_has_room_for_it() {
    let files = (0..MAX_FILES).map(|i| ProjectFile { path: format!("/w/{i}.figcraft"), folder: None, added: 0, kind: None }).collect();
    let mut p = Projects { files, ..Projects::default() };
    let new = Favorite::File("/w/new.figcraft".into());
    assert!(p.set_favorite(&new, true, 0).is_err(), "no room: refused, not shown until the next start");
    assert!(!p.is_favorite(&new) && p.file("/w/new.figcraft").is_none());
    // One already in it still can be.
    assert!(p.set_favorite(&Favorite::File("/w/7.figcraft".into()), true, 0).unwrap());
    assert!(restarted(&p).is_favorite(&Favorite::File("/w/7.figcraft".into())));
}

#[test]
fn a_newer_library_is_refused_not_downgraded() {
    let newer = json!({"version": VERSION + 1, "next_id": 2, "folders": [{"id": "f1", "name": "A"}], "shelves": []});
    assert_eq!(Projects::from_json(&newer.to_string()), Err(LoadError::Newer(u64::from(VERSION) + 1)));
    // Even one this build couldn't read at all.
    let odd = json!({"version": 99_999_999_999u64, "folders": "a new shape"});
    assert_eq!(Projects::from_json(&odd.to_string()), Err(LoadError::Newer(99_999_999_999)));
    let older = json!({"version": 0, "folders": [{"id": "f1", "name": "A"}]});
    assert!(Projects::from_json(&older.to_string()).is_ok());
}

#[test]
fn folder_colours_move_the_library_to_a_format_older_builds_refuse() {
    let version = |p: &Projects| serde_json::from_str::<serde_json::Value>(&p.to_json()).unwrap()["version"].as_u64().unwrap();
    // A library from before colours reads, and without colours is still written as it was.
    let old = json!({"version": PLAIN_VERSION, "next_id": 2, "folders": [{"id": "f1", "name": "A", "created": 1}]});
    let (mut p, _) = Projects::from_json(&old.to_string()).unwrap();
    assert_eq!(version(&p), u64::from(PLAIN_VERSION));
    // With a colour it is written in the newer format: a build that would drop the colour on its
    // next save refuses that file (it reads only formats up to its own).
    p.set_folder_color("f1", Some("red")).unwrap();
    assert!(version(&p) > u64::from(PLAIN_VERSION));
    let (back, _) = Projects::from_json(&p.to_json()).unwrap();
    assert_eq!(back.folder("f1").unwrap().color.as_deref(), Some("red"));
    // Taking the last colour away writes the older format again.
    p.set_folder_color("f1", None).unwrap();
    assert_eq!(version(&p), u64::from(PLAIN_VERSION));
}

#[test]
fn a_library_at_its_limits_reads_back_with_its_favourites() {
    // Every file a favourite, and favourites of files past the cap: read in one pass by path.
    let files: Vec<_> = (0..MAX_FILES).map(|i| json!({"path": format!("/w/{i}.figcraft")})).collect();
    let favorites: Vec<_> = (0..MAX_FILES + 10).rev().map(|i| json!({"type": "file", "id": format!("/w/{i}.figcraft")})).collect();
    let text = json!({"version": VERSION, "next_id": 1, "files": files, "favorites": favorites}).to_string();
    let (p, fixes) = Projects::from_json(&text).unwrap();
    assert_eq!(p.files.len(), MAX_FILES);
    assert_eq!(p.favorites.len(), MAX_FILES, "the ten past the cap are dropped, the rest kept");
    assert_eq!(fixes, 10);
    assert!(p.is_favorite(&Favorite::File("/w/0.figcraft".into())));
    assert!(!p.is_favorite(&Favorite::File(format!("/w/{MAX_FILES}.figcraft"))));
}

#[test]
fn without_an_app_that_keeps_the_library_the_commands_are_refused() {
    // The CLI and headless MCP: nothing would keep a change, so nothing is pretended.
    let mut s = Session::empty();
    for (id, p) in [
        ("projects.list", json!({})),
        ("projects.createFolder", json!({"name": "A"})),
        ("projects.moveFiles", json!({"path": "/w/a.figcraft"})),
        ("projects.favorite", json!({"path": "/w/a.figcraft"})),
    ] {
        let e = s.execute(id, &p).unwrap_err();
        assert!(e.to_string().contains("window"), "{id}: {e}");
    }
    assert_eq!(s.projects, Projects::default());
    // A saved file still joins the session's library, for the app to keep once it has one.
}
