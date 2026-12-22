//! Starting the app with the last session: the windows and tabs kept in the preferences file
//! open again, with the restoring mark up; a mark left by a run that never got through restoring
//! starts this one without them, on offer; Start on the Home screen and `--fresh` start without them
//! too; a file given on the command line opens in front of them; a preferences file that is
//! junk, cut off or huge never stops the app starting; and after a crash the unsaved documents
//! come back from their recovery copies beside the restored tabs, while a normal quit keeps none.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use figcraft_engine::Session;
use figcraft_ui_egui::FigApp;
use serde_json::json;

use crate::recovery::{Recovery, recover, wait_for_ended_runs};
use crate::services::{Desktop, Start, mark_restoring, start_session};

fn root(name: &str) -> PathBuf {
    let r = std::env::temp_dir().join(format!("figcraft-session-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&r);
    std::fs::create_dir_all(&r).unwrap();
    r
}

/// A run of the app with its preferences in `dir`: files `names` saved there and open, drawn
/// until the session is kept, then gone without a word (a crash or a kill; a quit writes the
/// same preferences). Returns the files' paths.
fn left_open(dir: &Path, names: &[&str]) -> Vec<String> {
    let mut s = Session::empty();
    let mut paths = Vec::new();
    for n in names {
        let path = dir.join(format!("{n}.figcraft")).to_string_lossy().into_owned();
        s.execute("file.new", &json!({"name": n})).unwrap();
        s.execute("file.saveAs", &json!({"path": path})).unwrap();
        paths.push(path);
    }
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    let mut app = FigApp::new(s, Box::new(Desktop::load_from(Some(dir.to_path_buf()), Arc::new(Mutex::new(None)))));
    let ctx = egui::Context::default();
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui)).textures_delta.clear();
    }
    paths
}

/// The next run's session, with the preferences in `dir` loaded.
fn next(dir: &Path) -> Session {
    let svc = Desktop::load_from(Some(dir.to_path_buf()), Arc::new(Mutex::new(None)));
    let mut s = Session::empty();
    s.prefs = svc.prefs.clone().expect("the preferences were kept");
    s
}

fn names(s: &Session) -> Vec<String> {
    s.docs.iter().map(|d| d.doc.name.clone()).collect()
}

fn marked(dir: &Path) -> bool {
    dir.join("restoring").exists()
}

#[test]
fn the_tabs_left_open_come_back_and_a_command_line_file_opens_in_front() {
    let dir = root("restart");
    let paths = left_open(&dir, &["A", "B", "C"]);
    let extra = left_open(&root("restart-extra"), &["Extra"]).remove(0);
    let mut s = next(&dir);
    assert_eq!(s.prefs.session.tabs(), 3, "kept while the app ran, not only when it quits");
    assert_eq!(start_session(Some(&dir), &mut s, false), Start::Restore);
    assert!(marked(&dir), "the mark is up until the interface says the restore settled");
    assert_eq!((names(&s), s.ds().unwrap().doc.name.as_str()), (vec!["A".to_string(), "B".into(), "C".into()], "A"));
    assert_eq!(s.docs.iter().map(|d| d.path.clone().unwrap()).collect::<Vec<_>>(), paths);
    // What the app was started with opens in addition, in front.
    s.execute("file.open", &json!({"path": extra})).unwrap();
    let mut app = FigApp::new(s, Box::new(Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None)))));
    app.handle_ui_requests();
    let ctx = egui::Context::default();
    for i in 0..4 {
        let input = egui::RawInput { time: Some(f64::from(i)), ..Default::default() };
        ctx.run_ui(input, |ui| app.ui(ui)).textures_delta.clear();
    }
    assert_eq!(
        (names(&app.session), app.session.ds().unwrap().doc.name.as_str()),
        (vec!["A".to_string(), "B".into(), "C".into(), "Extra".into()], "Extra")
    );
    assert!(!marked(&dir), "settled: the mark is down");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_run_that_never_got_through_restoring_is_not_tried_again() {
    let dir = root("guard");
    left_open(&dir, &["A", "B"]);
    // The last run put the mark up and never took it down.
    mark_restoring(&dir, true);
    let mut s = next(&dir);
    assert_eq!(start_session(Some(&dir), &mut s, false), Start::Guarded);
    assert!(s.docs.is_empty() && !marked(&dir));
    assert_eq!(s.restore.last.as_ref().map(figcraft_engine::restore::SavedSession::tabs), Some(2), "on offer instead");
    // The home screen's button restores it, with the mark up meanwhile; a crash then is
    // guarded the same way.
    let mut app = FigApp::new(s, Box::new(Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None)))));
    assert!(app.restore_offered());
    app.restore_last();
    assert!(marked(&dir));
    assert_eq!(names(&app.session), ["A", "B"]);
    let mut s = next(&dir);
    assert_eq!(start_session(Some(&dir), &mut s, false), Start::Guarded);
    // The run after that one starts as any other.
    let mut s = next(&dir);
    assert_eq!(start_session(Some(&dir), &mut s, false), Start::Restore);
    assert_eq!(names(&s), ["A", "B"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn start_on_home_and_fresh_start_without_restoring() {
    let given: Vec<String> = ["--fresh", "a.figcraft"].iter().map(|a| a.to_string()).collect();
    let args = crate::args::parse(&given);
    assert!(args.fresh && args.files == ["a.figcraft"] && !crate::args::parse(&given[1..]).fresh);
    let dir = root("off");
    left_open(&dir, &["A"]);
    let mut s = next(&dir);
    assert_eq!(start_session(Some(&dir), &mut s, true), Start::Fresh, "--fresh");
    assert!(s.docs.is_empty() && !marked(&dir));
    assert!(s.restore.last.is_some(), "`session.restore` still brings it back when asked");
    let mut s = next(&dir);
    s.execute("pref.startOnHome", &json!({"on": true})).unwrap();
    assert_eq!(start_session(Some(&dir), &mut s, false), Start::Fresh, "Start on the Home screen");
    assert!(s.docs.is_empty() && !marked(&dir));
    s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(names(&s), ["A"]);
    // Nothing kept (a first run): nothing to restore, nothing offered.
    let mut s = Session::empty();
    assert_eq!(start_session(None, &mut s, false), Start::Fresh);
    assert!(s.restore.last.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_preferences_file_that_is_junk_never_stops_the_app_starting() {
    let dir = root("junk");
    let paths = left_open(&dir, &["A"]);
    let state = dir.join("state.json");
    let whole = std::fs::read_to_string(&state).unwrap();
    let load = || Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None))).prefs;
    // Cut off anywhere: the preferences are the defaults, or whole.
    for cut in (0..whole.len()).step_by((whole.len() / 60).max(1)).filter(|c| whole.is_char_boundary(*c)) {
        std::fs::write(&state, &whole[..cut]).unwrap();
        assert!(load().is_none_or(|p| p.session.tabs() <= 1));
    }
    // The session as anything at all: the other preferences are still read.
    let nan_rect = "[1e999, 0, 800, 600]";
    for session in
        ["null", "7", "\"x\"", "[]", "{\"windows\": 4}", "{\"windows\": [[], 3, {\"tabs\": [{\"path\": 9}, 4], \"rect\": \"wide\"}]}", nan_rect]
    {
        std::fs::write(&state, format!("{{\"prefs\": {{\"theme\": \"dark\", \"session\": {session}}}}}")).unwrap();
        let mut s = Session::empty();
        if let Some(p) = load() {
            assert_eq!((p.theme.as_str(), p.session.tabs()), ("dark", 0), "{session}");
            s.prefs = p;
        }
        // (A window without tabs still comes back where it was.)
        assert_ne!(start_session(Some(&dir), &mut s, false), Start::Guarded, "{session}");
        assert!(s.docs.is_empty(), "{session}");
        mark_restoring(&dir, false);
    }
    // Wrong types beside usable tabs, absurd rectangles: what is usable comes back.
    let session = json!({"windows": [{"rect": [0, 0, 0, 0], "maximized": "no", "tabs": [{"path": paths[0], "page": "first", "view": [1, 2]}, {"path": 5}], "front": 99}]});
    std::fs::write(&state, json!({"prefs": {"session": session}}).to_string()).unwrap();
    let mut s = next(&dir);
    assert_eq!(s.prefs.session.windows[0].rect, None);
    assert_eq!(start_session(Some(&dir), &mut s, false), Start::Restore);
    assert_eq!(names(&s), ["A"]);
    mark_restoring(&dir, false);
    // Huge: thousands of windows and tabs are cut to the limits; a file too large to be ours
    // isn't read at all.
    let tabs: Vec<_> = (0..2000).map(|i| json!({"path": format!("{i}.figcraft")})).collect();
    let windows: Vec<_> = (0..100).map(|_| json!({"tabs": tabs})).collect();
    std::fs::write(&state, json!({"prefs": {"session": {"windows": windows}}}).to_string()).unwrap();
    let p = load().unwrap();
    assert_eq!(
        (p.session.windows.len(), p.session.windows[0].tabs.len()),
        (figcraft_engine::restore::MAX_WINDOWS, figcraft_engine::restore::MAX_TABS)
    );
    let file = std::fs::File::create(&state).unwrap();
    file.set_len(80 << 20).unwrap();
    drop(file);
    assert!(load().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn after_a_crash_unsaved_documents_come_back_beside_the_restored_tabs_and_a_quit_keeps_none() {
    let dir = root("crash");
    let recovery = dir.join("Recovery");
    let paths = left_open(&dir, &["A"]);
    // The run had A open with a change that wasn't saved, and a document never saved.
    let mut s = next(&dir);
    s.execute("file.open", &json!({"path": paths[0]})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    s.execute("file.new", &json!({"name": "Scratch"})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut r = Recovery::start(&recovery).unwrap();
    r.write(&s, true);
    // Killed: the lock goes with the process. The next start gets both back, and the tab.
    drop(r);
    wait_for_ended_runs(&recovery);
    let mut killed = next(&dir);
    assert_eq!(recover(&recovery, &mut killed), 2);
    assert_eq!(start_session(Some(&dir), &mut killed, false), Start::Restore);
    // A's copy is A's tab, unsaved and saving to A (#3470); the document never saved has no path.
    assert_eq!(killed.docs.len(), 2, "no second tab of A beside its copy");
    assert_eq!(killed.docs.iter().filter(|d| d.is_dirty() && d.path.is_none()).count(), 1, "Scratch, unsaved");
    let a = killed.docs.iter().position(|d| d.path.as_deref() == Some(paths[0].as_str())).expect("A's tab");
    assert!(killed.docs[a].is_dirty(), "with the change it had");
    killed.active = a;
    killed.execute("file.save", &json!({})).expect("saves to A without asking where");
    assert!(!killed.ds().unwrap().is_dirty());
    mark_restoring(&dir, false);
    // A normal quit instead (Don't save was the answer, or there was nothing to ask): the
    // copies go, and the saved file is all that comes back. (This run takes back the folder the
    // recover above let go of, once it is free.)
    wait_for_ended_runs(&recovery);
    let mut r = Recovery::start(&recovery).unwrap();
    r.write(&s, true);
    r.finish();
    let mut quit = next(&dir);
    assert_eq!(recover(&recovery, &mut quit), 0);
    assert_eq!(start_session(Some(&dir), &mut quit, false), Start::Restore);
    assert_eq!((names(&quit), quit.ds().unwrap().is_dirty()), (vec!["A".to_string()], false));
    let _ = std::fs::remove_dir_all(dir);
}

/// A run of the app with its preferences in `dir`, its recovery folder under `recovery`, and one
/// new document with a change that isn't saved; `keep`: Preferences ▸ Keep unsaved files when
/// quitting.
fn unsaved_run(dir: &Path, recovery: &Path, keep: bool) -> (FigApp, crate::recovery::Shared) {
    let mut s = Session::empty();
    s.execute("file.new", &json!({"name": "Scratch"})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    s.prefs.keep_unsaved = keep;
    wait_for_ended_runs(recovery);
    let shared: crate::recovery::Shared = Arc::new(Mutex::new(Recovery::start(recovery)));
    let app = FigApp::new(s, Box::new(Desktop::load_from(Some(dir.to_path_buf()), shared.clone())));
    (app, shared)
}

/// Preferences ▸ Keep unsaved files when quitting: the quit goes without asking once the unsaved
/// documents' copies are written, keeps them, and the next start opens them again; with the
/// preference off the quit (Don't Save was the answer) keeps none.
#[test]
fn a_quit_that_keeps_unsaved_files_brings_them_back_at_the_next_start() {
    let dir = root("keep-unsaved");
    let recovery = dir.join("Recovery");
    for keep in [false, true] {
        let (mut app, shared) = unsaved_run(&dir, &recovery, keep);
        assert_eq!(app.quit_keeps_unsaved(), keep, "the quit goes without asking: {keep}");
        app.ui.quit = true;
        let r = crate::recovery::lock(&shared).take();
        crate::services::shutdown(&mut app, Some(&dir), r);
        wait_for_ended_runs(&recovery);
        let mut after = next(&dir);
        let back = recover(&recovery, &mut after);
        assert_eq!(back > 0, keep, "kept: {keep}");
        if keep {
            assert_eq!(names(&after), ["Scratch"]);
            assert!(after.ds().unwrap().is_dirty(), "still unsaved");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn kept_unsaved_tabs_reopen_in_place_with_the_same_tab_in_front() {
    let dir = root("keep-tab-order");
    let recovery = dir.join("Recovery");
    let (mut app, shared) = unsaved_run(&dir, &recovery, true);
    let s = &mut app.session;
    s.execute("file.new", &json!({"name": "Saved"})).unwrap();
    s.execute("file.saveAs", &json!({"path": dir.join("Saved.figcraft")})).unwrap();
    // Both unsaved tabs have the same name. Only the first contains a rectangle.
    s.execute("file.new", &json!({"name": "Scratch"})).unwrap();
    s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui)).textures_delta.clear();
    assert!(app.quit_keeps_unsaved());
    app.ui.quit = true;
    let copies = crate::recovery::lock(&shared).take();
    crate::services::shutdown(&mut app, Some(&dir), copies);
    wait_for_ended_runs(&recovery);
    let mut after = next(&dir);
    assert_eq!(recover(&recovery, &mut after), 2);
    assert_eq!(start_session(Some(&dir), &mut after, false), Start::Restore);
    assert_eq!(names(&after), ["Scratch", "Saved", "Scratch"]);
    assert_eq!(after.active, 0);
    let layers = |d: &figcraft_engine::DocState| d.doc.nodes().map(|n| n.name.clone()).collect::<Vec<_>>();
    for (reopened, original) in after.docs.iter().zip(&app.session.docs) {
        assert_eq!(layers(reopened), layers(original));
        assert_eq!(reopened.path, original.path);
        assert_eq!(reopened.is_dirty(), original.is_dirty());
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn restore_kept_main_and_branch_views() {
    let dir = root("kept-branch");
    let recovery = dir.join("Recovery");
    let (mut app, shared) = unsaved_run(&dir, &recovery, true);
    let s = &mut app.session;
    s.execute("page.add", &json!({"name": "Second"})).unwrap();
    s.execute("page.select", &json!({"index": 1})).unwrap();
    let d = s.ds_mut().unwrap();
    (d.view.cx, d.view.cy, d.view.zoom) = (123.0, -45.0, 2.5);
    let id = s.execute("branch.create", &json!({"name": "Try"})).unwrap()["id"].as_str().unwrap().to_owned();
    s.execute("page.add", &json!({"name": "Branch edit"})).unwrap();
    assert!(app.quit_keeps_unsaved());
    app.ui.quit = true;
    crate::services::shutdown(&mut app, Some(&dir), crate::recovery::lock(&shared).take());
    wait_for_ended_runs(&recovery);
    let mut after = next(&dir);
    assert_eq!(recover(&recovery, &mut after), 1);
    assert_eq!(start_session(Some(&dir), &mut after, false), Start::Restore);
    let main = &after.docs[0];
    assert_eq!(main.page, main.doc.pages[1]);
    assert_eq!((main.view.cx, main.view.cy, main.view.zoom), (123.0, -45.0, 2.5));
    assert_eq!((after.docs.len(), after.active), (2, 1));
    let branch = after.ds().unwrap();
    assert_eq!(branch.branch_of, Some((main.uid, id)));
    assert_eq!(branch.doc.pages.len(), 3);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn restore_untouched_tabs_on_a_keep_enabled_quit() {
    let dir = root("kept-clean");
    let recovery = dir.join("Recovery");
    let shared = Arc::new(Mutex::new(Recovery::start(&recovery)));
    let mut s = Session::empty();
    s.prefs.keep_unsaved = true;
    s.execute("file.new", &json!({"name": "Empty"})).unwrap();
    s.execute("file.new", &json!({"name": "Saved"})).unwrap();
    s.execute("file.saveAs", &json!({"path": dir.join("Saved.figcraft")})).unwrap();
    s.execute("file.newBoard", &json!({"name": "Empty"})).unwrap();
    let mut app = FigApp::new(s, Box::new(Desktop::load_from(Some(dir.clone()), shared.clone())));
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui)).textures_delta.clear();
    assert!(app.quit_keeps_unsaved());
    app.ui.quit = true;
    crate::services::shutdown(&mut app, Some(&dir), crate::recovery::lock(&shared).take());
    wait_for_ended_runs(&recovery);
    let mut after = next(&dir);
    // Leaving the Home screen without taking the offer keeps the copies for the following run.
    let recovered = crate::recovery::recover_all(&recovery, &mut after);
    assert_eq!(recovered.copies, 0);
    assert_eq!(start_session(Some(&dir), &mut after, true), Start::Fresh);
    assert!(after.docs.is_empty());
    let mut run = Recovery::start(&recovery).unwrap();
    run.adopt(recovered.waiting);
    run.tick(&after, 1.0);
    run.quit(&after, true);
    wait_for_ended_runs(&recovery);
    let mut after = next(&dir);
    assert_eq!(recover(&recovery, &mut after), 0);
    assert_eq!(start_session(Some(&dir), &mut after, false), Start::Restore);
    assert_eq!(names(&after), ["Empty", "Saved", "Empty"]);
    assert_eq!(after.active, 2);
    for (d, original) in after.docs.iter().zip(&app.session.docs) {
        assert_eq!(d.doc.kind, original.doc.kind);
        assert_eq!(d.path, original.path);
        assert!(!d.is_dirty());
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn deferred_restore_opens_only_edited_work_until_the_session_is_requested() {
    for fresh in [false, true] {
        let dir = root(if fresh { "fresh-clean" } else { "home-clean" });
        let recovery = dir.join("Recovery");
        let (mut app, shared) = unsaved_run(&dir, &recovery, true);
        app.session.execute("file.new", &json!({"name": "Untouched"})).unwrap();
        assert!(app.quit_keeps_unsaved());
        app.ui.quit = true;
        crate::services::shutdown(&mut app, Some(&dir), crate::recovery::lock(&shared).take());
        wait_for_ended_runs(&recovery);
        let mut after = next(&dir);
        after.prefs.start_on_home = !fresh;
        assert_eq!(recover(&recovery, &mut after), 1);
        assert_eq!(start_session(Some(&dir), &mut after, fresh), Start::Fresh);
        assert_eq!(names(&after), ["Scratch"]);
        after.execute("session.restore", &json!({})).unwrap();
        assert_eq!(names(&after), ["Scratch", "Untouched"]);
        assert!(!after.ds().unwrap().is_dirty());
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn quitting_after_a_fresh_start_keeps_the_deferred_tabs_in_order() {
    let dir = root("deferred-quit");
    let recovery = dir.join("Recovery");
    let (mut app, shared) = unsaved_run(&dir, &recovery, true);
    app.session.execute("file.new", &json!({"name": "Saved"})).unwrap();
    app.session.execute("file.saveAs", &json!({"path": dir.join("Saved.figcraft")})).unwrap();
    app.session.execute("file.new", &json!({"name": "Untouched"})).unwrap();
    assert!(app.quit_keeps_unsaved());
    app.ui.quit = true;
    crate::services::shutdown(&mut app, Some(&dir), crate::recovery::lock(&shared).take());
    wait_for_ended_runs(&recovery);

    let mut fresh = next(&dir);
    let recovered = crate::recovery::recover_all(&recovery, &mut fresh);
    assert_eq!(recovered.copies, 1);
    assert_eq!(start_session(Some(&dir), &mut fresh, true), Start::Fresh);
    assert_eq!(names(&fresh), ["Scratch"]);
    let mut run = Recovery::start(&recovery).unwrap();
    run.adopt(recovered.waiting);
    let shared = Arc::new(Mutex::new(Some(run)));
    let mut app = FigApp::new(fresh, Box::new(Desktop::load_from(Some(dir.clone()), shared.clone())));
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui)).textures_delta.clear();
    assert!(app.quit_keeps_unsaved());
    app.ui.quit = true;
    crate::services::shutdown(&mut app, Some(&dir), crate::recovery::lock(&shared).take());
    wait_for_ended_runs(&recovery);

    let mut after = next(&dir);
    assert_eq!(recover(&recovery, &mut after), 1);
    assert_eq!(start_session(Some(&dir), &mut after, true), Start::Fresh);
    let restored = after.execute("session.restore", &json!({})).unwrap();
    assert_eq!(restored["missing"], json!([]));
    assert_eq!(names(&after), ["Scratch", "Saved", "Untouched"]);
    assert_eq!(after.active, 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_unwritable_clean_copy_refuses_quit_and_is_omitted_from_the_snapshot() {
    let dir = root("clean-blocked");
    let recovery = dir.join("Recovery");
    let shared = Arc::new(Mutex::new(Recovery::start(&recovery)));
    let mut s = Session::empty();
    s.prefs.keep_unsaved = true;
    s.execute("file.new", &json!({"name": "Kept"})).unwrap();
    s.execute("file.newBoard", &json!({"name": "Blocked"})).unwrap();
    let blocked = recovery.join(std::process::id().to_string()).join(format!("{}.clean.figcraft", s.ds().unwrap().uid));
    std::fs::create_dir(&blocked).unwrap();
    let mut app = FigApp::new(s, Box::new(Desktop::load_from(Some(dir.clone()), shared.clone())));
    let ctx = figcraft_ui_egui::framework::headless_context();
    let mut input = egui::RawInput::default();
    input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
    app.before_input(&ctx);
    let mut output = ctx.run_ui(input, |ui| {
        app.close_path(ui.ctx());
        app.ui(ui);
    });
    output.textures_delta.clear();
    assert!(output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::CancelClose));
    assert!(!app.ui.quit);
    assert!(figcraft_ui_egui::control::handle(&mut app, &ctx, "app.quit", &json!({})).is_err());
    assert!(!app.ui.quit);
    // A forced shutdown still records the tab whose copy succeeded.
    crate::services::shutdown(&mut app, Some(&dir), crate::recovery::lock(&shared).take());
    let mut after = next(&dir);
    assert_eq!(after.prefs.session.tabs(), 1);
    recover(&recovery, &mut after);
    assert_eq!(start_session(Some(&dir), &mut after, false), Start::Restore);
    assert_eq!(names(&after), ["Kept"]);
    let _ = std::fs::remove_dir_all(dir);
}

/// With Keep unsaved files when quitting on, a copy that can't be written (here a folder stands
/// where it goes; a full disk or a lost permission alike) means the quit asks about the unsaved
/// changes instead of going and losing them; so does one whose newest change can't be copied
/// after an earlier copy was.
#[test]
fn a_copy_that_cant_be_written_makes_the_quit_ask() {
    let dir = root("keep-unsaved-blocked");
    let recovery = dir.join("Recovery");
    let (mut app, shared) = unsaved_run(&dir, &recovery, true);
    let uid = app.session.docs[0].uid;
    let blocked = recovery.join(std::process::id().to_string()).join(format!("{uid}.figcraft"));
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join("in the way"), b"x").unwrap();
    assert!(!app.quit_keeps_unsaved(), "the copy wasn't written: the quit asks");
    assert!(!app.ui.kept_unsaved);
    // Once the copy can be written, the quit may go without asking.
    std::fs::remove_dir_all(&blocked).unwrap();
    assert!(app.quit_keeps_unsaved());
    // A later change whose copy can't be written: the earlier copy doesn't have it, so the quit
    // asks again.
    std::fs::remove_file(&blocked).unwrap();
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join("in the way"), b"x").unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    assert!(!app.quit_keeps_unsaved(), "the newest change wasn't copied: the quit asks");
    assert!(!app.ui.kept_unsaved);
    drop(crate::recovery::lock(&shared).take());
    let _ = std::fs::remove_dir_all(dir);
}
