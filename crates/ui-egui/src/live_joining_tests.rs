//! The Join dialog follows a join from the click until its file is ready: joining (with Cancel),
//! then the file in a tab of its own; or why it failed, with Try again (#1381).

use egui::{Event, Key};
use figcraft_engine::live::{Event as LiveEvent, Status};
use serde_json::json;

use crate::live_tests::{Harness, has_text, text_center};

const LINK: &str = "figcraft://join?host=127.0.0.1:47900&file=f&token=t";

/// Join from the Join dialog with the invite link: the session it started.
fn join(h: &mut Harness) -> u64 {
    crate::live::open_invite(&mut h.app, LINK);
    // A new window measures itself first.
    let shapes = h.frames(3);
    h.click(text_center(&shapes, "Join"));
    let shapes = h.frames(1);
    assert!(has_text(&shapes, "Joining live session…") && has_text(&shapes, "Cancel"), "the dialog shows the join at once");
    let (id, typed) = h.app.ui.live.joining.clone().unwrap();
    assert_eq!(typed, LINK);
    id
}

fn joining_shown(h: &mut Harness) -> bool {
    has_text(&h.frames(2), "Joining live session…")
}

#[test]
fn joining_shows_until_the_file_is_ready() {
    let (mut h, _) = Harness::new();
    let id = join(&mut h);
    // One join at a time: the home screen's field waits.
    h.app.ui.home = true;
    h.app.ui.live.code = LINK.into();
    let shapes = h.frames(2);
    h.click(text_center(&shapes, "Join"));
    assert_eq!(h.app.ui.live.joining.as_ref().map(|j| j.0), Some(id), "no second join");
    assert_eq!(h.app.session.live.iter().count(), 1);
    // Welcomed, but the file isn't here yet: still joining.
    h.welcome();
    assert!(joining_shown(&mut h));
    h.sync();
    assert!(!joining_shown(&mut h) && h.app.ui.live.joining.is_none(), "it goes once the file is ready");
    assert!(!h.app.ui.home, "and the joined file shows");
    assert_eq!(h.app.session.docs.len(), 2);
}

#[test]
fn a_failed_join_says_why_and_tries_again() {
    let (mut h, _) = Harness::new();
    let first = join(&mut h);
    h.send(vec![LiveEvent::Status(Status::Failed { reason: "Couldn't reach 127.0.0.1:47900".into() })]);
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "Couldn't reach 127.0.0.1:47900") && has_text(&shapes, "Try again"));
    assert!(!has_text(&shapes, "Joining live session…"));
    h.click(text_center(&shapes, "Try again"));
    let second = h.app.ui.live.joining.as_ref().map(|j| j.0).unwrap();
    assert_ne!(second, first, "a new join with the same link");
    assert!(h.app.session.live.get(first).is_none(), "the failed one is gone");
    assert_eq!(h.app.session.live.get(second).map(|l| l.status.clone()), Some(Status::Connecting));
    assert!(joining_shown(&mut h));
    h.welcome();
    h.sync();
    assert!(h.app.ui.live.joining.is_none() && h.app.session.live.get(second).is_some_and(|l| l.syncing()));
}

#[test]
fn cancel_and_escape_call_the_join_off() {
    let (mut h, _) = Harness::new();
    let id = join(&mut h);
    let shapes = h.frames(1);
    h.click(text_center(&shapes, "Cancel"));
    assert!(h.app.ui.live.joining.is_none() && h.app.session.live.get(id).is_none(), "the join ended");
    assert_eq!(h.app.session.live().status, Status::Off);
    assert!(!joining_shown(&mut h));
    // Escape is Cancel, and so is a failed join's Cancel (it is forgotten).
    let id = join(&mut h);
    for pressed in [true, false] {
        h.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
    }
    assert!(h.app.ui.live.joining.is_none() && h.app.session.live.get(id).is_none());
    let id = join(&mut h);
    h.send(vec![LiveEvent::Status(Status::Failed { reason: "No session with that code".into() })]);
    let shapes = h.frames(2);
    h.click(text_center(&shapes, "Cancel"));
    assert!(h.app.ui.live.joining.is_none() && h.app.session.live.get(id).is_none());
    assert!(!has_text(&h.frames(2), "Try again"));
}

#[test]
fn leave_takes_a_session_id() {
    let (mut h, _) = Harness::new();
    let id = h.app.session.execute("collab.join", &json!({"link": LINK})).unwrap()["session"].as_u64().unwrap();
    assert!(h.app.session.execute("collab.leave", &json!({"session": "one"})).is_err());
    assert_eq!(h.app.session.execute("collab.leave", &json!({"session": id + 7})).unwrap()["ended"], false, "an unknown one is no error");
    assert_eq!(h.app.session.execute("collab.leave", &json!({"session": id})).unwrap()["ended"], true);
    assert!(h.app.session.live.get(id).is_none());
}

/// Joined, with the file in its tab.
fn joined(h: &mut Harness) -> u64 {
    join(h);
    h.welcome();
    h.sync();
    h.app.session.docs[h.app.session.active].uid
}

const STRIP: &str = "Disconnected. Your edits stay here and sync when the connection returns. Reconnecting…";

#[test]
fn a_dropped_connection_shows_on_the_tab_and_across_the_canvas_with_retry() {
    let (mut h, _) = Harness::new();
    let uid = joined(&mut h);
    assert!(!crate::tabs::live_lost(&h.app, uid));
    assert!(!has_text(&h.frames(2), STRIP), "not while connected");
    h.send(vec![LiveEvent::Status(Status::Reconnecting { attempt: 3 })]);
    let shapes = h.frames(2);
    assert!(crate::tabs::live_lost(&h.app, uid));
    assert!(has_text(&shapes, STRIP));
    h.click(text_center(&shapes, "Retry now"));
    assert!(h.app.ui.last_error.is_none(), "{:?}", h.app.ui.last_error);
    assert_eq!(h.app.session.live().status, Status::Reconnecting { attempt: 3 });
    // Back: the strip goes.
    h.welcome();
    assert!(!has_text(&h.frames(2), STRIP));
    assert!(!crate::tabs::live_lost(&h.app, uid));
}

#[test]
fn a_session_that_ended_stays_on_its_tab_until_dismissed() {
    let (mut h, _) = Harness::new();
    let uid = joined(&mut h);
    h.send(vec![LiveEvent::Status(Status::Failed { reason: "The host refused: this link isn't valid".into() })]);
    let shapes = h.frames(2);
    assert!(crate::tabs::live_lost(&h.app, uid));
    assert!(has_text(&shapes, "Not connected: The host refused: this link isn't valid. Your work is still in this tab."));
    assert!(has_text(&shapes, "Save a copy…"));
    h.click(text_center(&shapes, "Try again"));
    assert_eq!(h.app.session.live().status, Status::Connecting);
    assert!(crate::tabs::live_lost(&h.app, uid), "still disconnected while it tries");
    h.send(vec![LiveEvent::Status(Status::Failed { reason: "no".into() })]);
    let shapes = h.frames(2);
    h.click(text_center(&shapes, "Dismiss"));
    assert!(!has_text(&h.frames(2), "Try again"));
    assert!(!crate::tabs::live_lost(&h.app, uid));
    assert_eq!(h.app.session.live().status, Status::Off);
}

/// The Online section with one session remembered, and the frames it painted.
fn online_section(h: &mut Harness) -> Vec<egui::Shape> {
    h.app.session.prefs.joined_files = vec![figcraft_engine::joined::JoinedFile {
        address: "127.0.0.1:47900".into(),
        file: "f".into(),
        name: "Team file".into(),
        link: LINK.into(),
        access: "edit".into(),
        opened: 1,
    }];
    h.app.ui.home = true;
    h.app.ui.home_view.section = crate::home::Section::Online;
    h.frames(3)
}

#[test]
fn a_joined_session_shows_on_the_home_screen_and_a_click_joins_it_again() {
    let (mut h, _) = Harness::new();
    let shapes = online_section(&mut h);
    assert!(has_text(&shapes, "Sessions you joined") && has_text(&shapes, "Team file"));
    assert!(!has_text(&shapes, "Server not reachable"), "not until a server has answered");
    h.click(text_center(&shapes, "Team file"));
    assert_eq!(h.app.session.live().status, Status::Connecting);
    assert!(h.app.ui.live.home_join.is_some());
}

#[test]
fn a_card_says_why_a_session_cant_be_reached() {
    use figcraft_engine::live::Reach;
    let (mut h, _) = Harness::new();
    online_section(&mut h);
    for (reach, said, not) in
        [(Reach::ServerDown, "Server not reachable", "You're offline"), (Reach::NoNetwork, "You're offline", "Server not reachable")]
    {
        h.app.session.live.reach.insert("127.0.0.1:47900".into(), reach);
        let shapes = h.frames(2);
        assert!(has_text(&shapes, said) && !has_text(&shapes, not));
    }
    h.app.session.live.reach.insert("127.0.0.1:47900".into(), Reach::Online);
    let shapes = h.frames(2);
    assert!(!has_text(&shapes, "Server not reachable") && !has_text(&shapes, "You're offline"));
}

#[test]
fn previews_of_sessions_no_longer_listed_are_removed() {
    let dir = std::env::temp_dir().join(format!("figcraft-joined-previews-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let kept = figcraft_engine::joined::JoinedFile { address: "a:1".into(), file: "f".into(), ..Default::default() };
    let (mine, old) = (dir.join(format!("{}.png", kept.preview_key())), dir.join("0123456789abcdef.png"));
    let unfinished = dir.join("0123456789abcdef.json.tmp");
    let (text, picture) = (dir.join("0123456789abcdef.txt"), dir.join("holiday.png"));
    for p in [&mine, &old, &unfinished, &text, &picture] {
        std::fs::write(p, b"x").unwrap();
    }
    crate::home::joined::prune_previews(&dir, &[kept]);
    assert!(mine.exists() && !old.exists() && !unfinished.exists());
    assert!(text.exists() && picture.exists(), "what isn't named as a preview stays");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Keeps joined sessions' previews in a folder of the test's own.
struct PreviewDir(std::path::PathBuf);

impl crate::Services for PreviewDir {
    fn joined_previews_dir(&self) -> Option<std::path::PathBuf> {
        Some(self.0.clone())
    }
}

#[test]
fn forgetting_by_command_removes_the_preview_too() {
    let dir = std::env::temp_dir().join(format!("figcraft-joined-forget-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut h, _) = Harness::new();
    h.app.services = Box::new(PreviewDir(dir.clone()));
    let file = figcraft_engine::joined::JoinedFile { address: "a:1".into(), file: "f".into(), link: LINK.into(), ..Default::default() };
    let preview = dir.join(format!("{}.png", file.preview_key()));
    let unfinished = dir.join(format!("{}.json.tmp", file.preview_key()));
    std::fs::write(&preview, b"x").unwrap();
    std::fs::write(&unfinished, b"x").unwrap();
    h.app.session.prefs.joined_files.push(file);
    // As an agent or the control channel would: not from the Home card, and Home isn't showing.
    h.app.ui.home = false;
    h.app.run("collab.forgetJoined", json!({"file": "f"})).expect("forgotten");
    h.frames(1);
    assert!(!preview.exists() && !unfinished.exists(), "a forgotten session's pixels don't stay on disk, nor an unfinished write's");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_preview_that_cant_be_removed_is_tried_again() {
    let dir = std::env::temp_dir().join(format!("figcraft-joined-retry-{}", std::process::id()));
    let (mut h, _) = Harness::new();
    h.app.services = Box::new(PreviewDir(dir.clone()));
    let file = figcraft_engine::joined::JoinedFile { address: "a:1".into(), file: "f".into(), link: LINK.into(), ..Default::default() };
    // A folder where the preview is: removing it as a file fails on every platform.
    let preview = dir.join(format!("{}.png", file.preview_key()));
    std::fs::create_dir_all(&preview).unwrap();
    let unfinished = dir.join(format!("{}.json.tmp", file.preview_key()));
    std::fs::write(&unfinished, b"x").unwrap();
    h.app.session.prefs.joined_files.push(file);
    h.app.ui.home = false;
    h.app.run("collab.forgetJoined", json!({"file": "f"})).expect("forgotten");
    h.frames(2);
    assert!(preview.exists() && !h.app.session.live.forgotten_previews.is_empty(), "still waiting to be removed");
    assert!(!unfinished.exists(), "what can be removed is, though the preview can't be");
    std::fs::remove_dir(&preview).unwrap();
    std::fs::write(&preview, b"x").unwrap();
    h.frames(1);
    assert!(!preview.exists() && h.app.session.live.forgotten_previews.is_empty(), "removed once it can be");
    std::fs::remove_dir_all(&dir).unwrap();
}
