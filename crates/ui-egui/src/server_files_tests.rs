//! Home ▸ Online ▸ Files on a server… (#2496) against a scripted server: with its key the window
//! lists every file the server keeps, Remove from server… asks first and then removes the file as
//! the server's operator, and the key never shows in `ui.inspect`.

use figcraft_engine::figcraft_collab::message::Admin;
use serde_json::json;

use crate::live_tests::has_text;
use crate::online_tests::{SERVER, click, harness, open, toast};

const KEYED: &str = "wss://share.example/?key=ServerKey";

#[test]
fn editing_the_address_retires_the_previous_servers_removal_buttons() {
    let (mut h, script) = harness(vec![]);
    script.lock().unwrap().files = vec!["k1".into()];
    h.app.session.prefs.publish_server = SERVER.into();
    h.app.ui.live.share_key = Some((SERVER.into(), "ServerKey".into()));
    let shapes = open(&mut h);
    let shapes = click(&mut h, &shapes, "Files on a server…");
    let shapes = click(&mut h, &shapes, "Show files");
    assert!(has_text(&shapes, "File k1"));
    click(&mut h, &shapes, SERVER);
    h.frame(vec![egui::Event::Text("other".into())]);
    let shapes = h.frames(2);
    assert!(!has_text(&shapes, "Remove from server…"));
    assert!(h.app.inspect()["online"]["serverFiles"]["files"].is_null());
}

#[test]
fn removal_keeps_the_listed_dates_and_size_and_enter_cancels() {
    use egui::{Event, Key};
    use figcraft_engine::live::utc_date;

    let (mut h, script) = harness(vec![]);
    script.lock().unwrap().files = vec!["k1".into()];
    h.app.session.prefs.publish_server = SERVER.into();
    h.app.ui.live.share_key = Some((SERVER.into(), "ServerKey".into()));
    let shapes = open(&mut h);
    let shapes = click(&mut h, &shapes, "Files on a server…");
    let shapes = click(&mut h, &shapes, "Show files");
    click(&mut h, &shapes, "Remove from server…");
    // The operator can close the listing while the confirmation remains open.
    h.app.ui.online.server_files = None;
    let shapes = h.frames(2);
    assert!(has_text(&shapes, &format!("Created {}", utc_date(1))));
    assert!(has_text(&shapes, &format!("Changed {}", utc_date(1_791_800_000))));
    assert!(has_text(&shapes, "9 B"));
    assert_eq!(crate::a11y::focused_name(&h.ctx), "Cancel");
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    h.frame(vec![enter(true), enter(false)]);
    h.frames(2);
    assert!(h.app.inspect()["online"]["confirmRemove"].is_null());
    assert_eq!(script.lock().unwrap().files, ["k1"]);
}

#[test]
fn a_server_key_lists_every_file_and_removes_one_after_asking() {
    let (mut h, script) = harness(vec![]);
    script.lock().unwrap().files = vec!["k1".into(), "k2".into()];
    h.app.session.prefs.publish_server = SERVER.into();
    let shapes = open(&mut h);

    // Without a key there is nothing to ask with.
    let shapes = click(&mut h, &shapes, "Files on a server…");
    assert!(has_text(&shapes, "Files on a server"));
    assert_eq!(h.app.inspect()["online"]["serverFiles"], json!({"server": "share.example", "hasKey": false, "files": null, "asking": false}));
    let before = script.lock().unwrap().asked.len();
    click(&mut h, &shapes, "Show files");
    assert_eq!(script.lock().unwrap().asked.len(), before, "Show files is off without the key");

    // The key entered for this server in Share fills it in.
    h.app.ui.online.server_files = None;
    h.app.ui.live.share_key = Some((SERVER.into(), "ServerKey".into()));
    crate::home::server_files::open(&mut h.app);
    let shapes = h.frames(2);
    let shapes = click(&mut h, &shapes, "Show files");
    assert_eq!(script.lock().unwrap().asked.last().cloned(), Some((KEYED.to_string(), Some(Admin::Files))));
    assert!(has_text(&shapes, "File k1") && has_text(&shapes, "File k2"), "every file is listed");
    assert!(has_text(&shapes, "Changed 2026-10-12"));

    // Remove from server… asks first, naming the file and the server.
    let shapes = click(&mut h, &shapes, "Remove from server…");
    assert!(has_text(&shapes, "Remove File k1 from share.example?"));
    assert_eq!(script.lock().unwrap().files.len(), 2, "nothing is removed before the answer");
    click(&mut h, &shapes, "Remove");
    assert_eq!(script.lock().unwrap().asked.last().cloned(), Some((KEYED.to_string(), Some(Admin::Remove { file: "k1".into() }))));
    assert_eq!(script.lock().unwrap().files, ["k2"]);
    assert_eq!(toast(&h), "File k1 was removed from the server");
    let inspect = h.app.inspect();
    assert_eq!(inspect["online"]["serverFiles"]["files"], json!([{"file": "k2", "name": "File k2"}]), "its row goes");
    assert!(!inspect.to_string().contains("ServerKey"), "the key never shows");
}

#[test]
fn server_file_search_filters_locally_and_confirms_the_matching_file() {
    let (mut h, script) = harness(vec![]);
    script.lock().unwrap().files = vec!["k2".into(), "k1".into(), "k3".into()];
    h.app.session.prefs.publish_server = SERVER.into();
    h.app.ui.live.share_key = Some((SERVER.into(), "ServerKey".into()));
    let shapes = open(&mut h);
    let shapes = click(&mut h, &shapes, "Files on a server…");
    let shapes = click(&mut h, &shapes, "Show files");
    let requests = script.lock().unwrap().asked.len();
    let first = |shapes: &[_]| {
        ["File k1", "File k2", "File k3"]
            .into_iter()
            .min_by(|a, b| {
                let y = |name| crate::live_tests::text_center(shapes, name).y;
                y(a).total_cmp(&y(b))
            })
            .unwrap()
    };
    let shapes = click(&mut h, &shapes, "Alphabetical");
    assert_eq!(first(&shapes), "File k1");
    let shapes = click(&mut h, &shapes, "Date created");
    assert_eq!(first(&shapes), "File k3");
    let shapes = click(&mut h, &shapes, "Last modified");
    assert_eq!(first(&shapes), "File k2");
    click(&mut h, &shapes, "Search server files");
    h.frame(vec![egui::Event::Text("absent".into())]);
    assert!(has_text(&h.frames(2), "0 files"));
    h.frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "File k1") && has_text(&shapes, "File k2"));
    h.frame(vec![egui::Event::Text(" K2 ".into())]);
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "File k2") && !has_text(&shapes, "File k1"));
    assert_eq!(script.lock().unwrap().asked.len(), requests);
    let shapes = click(&mut h, &shapes, "Remove from server…");
    assert!(has_text(&shapes, "Remove File k2 from share.example?"));
    assert_eq!(script.lock().unwrap().files.len(), 3);
}
