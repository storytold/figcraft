//! The preferences are kept as plugins change, not only when the app quits: a plugin imported
//! (then removed) is still there (gone) when the app is killed and starts again.

use std::sync::{Arc, Mutex};

use figcraft_engine::Session;
use figcraft_ui_egui::FigApp;
use serde_json::json;

use crate::services::Desktop;

const ID: &str = "org.example.tiny";

fn root(name: &str) -> std::path::PathBuf {
    let r = std::env::temp_dir().join(format!("figcraft-prefs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&r);
    std::fs::create_dir_all(&r).unwrap();
    r
}

/// A plugin folder (manifest and module) in `root`.
fn plugin(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join("tiny");
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({"id": ID, "name": "Tiny tool", "version": "1.0.0", "main": "tiny.wasm", "permissions": {"access": "read"}});
    std::fs::write(dir.join("figcraft-plugin.json"), manifest.to_string()).unwrap();
    let wasm =
        wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap();
    std::fs::write(dir.join("tiny.wasm"), wasm).unwrap();
    dir
}

/// The app as it starts with its preferences in `dir`.
fn start(dir: &std::path::Path) -> FigApp {
    let svc = Desktop::load_from(Some(dir.to_path_buf()), Arc::new(Mutex::new(None)));
    let mut s = Session::new();
    if let Some(prefs) = svc.prefs.clone() {
        s.prefs = prefs;
    }
    FigApp::new(s, Box::new(svc))
}

/// Draw two frames (the first only sets the fonts up).
fn frames(fig: &mut FigApp, ctx: &egui::Context) {
    for _ in 0..2 {
        fig.before_input(ctx);
        ctx.run_ui(egui::RawInput::default(), |ui| fig.ui(ui)).textures_delta.clear();
    }
}

#[test]
fn plugins_are_kept_when_the_app_is_killed() {
    let dir = root("killed");
    let folder = plugin(&dir);
    let ctx = figcraft_ui_egui::framework::headless_context();
    let mut fig = start(&dir);
    assert!(fig.run("plugin.import", json!({"path": folder.to_string_lossy()})).is_some());
    frames(&mut fig, &ctx);
    // Killed: no quit, so nothing saves on the way out.
    drop(fig);
    let mut fig = start(&dir);
    assert_eq!(fig.session.prefs.plugins.iter().map(|p| p.manifest.id.as_str()).collect::<Vec<_>>(), [ID], "the plugin is still installed");
    assert!(fig.run("plugin.remove", json!({"id": ID})).is_some());
    frames(&mut fig, &ctx);
    drop(fig);
    assert!(start(&dir).session.prefs.plugins.is_empty(), "the removal was kept too");
    assert!(!dir.join("state.json.tmp").exists(), "no temporary file is left behind");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn preferences_are_readable_by_their_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = root("private");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    // An older world-readable file and a leftover temporary one from a crash.
    for name in ["state.json", "state.json.tmp"] {
        std::fs::write(dir.join(name), "{}").unwrap();
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    crate::services::write_prefs(&dir, &figcraft_engine::Prefs::default()).unwrap();
    assert_eq!(mode(&dir.join("state.json")), 0o600);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A live link that only records the sessions it was told to leave.
struct Leaves(Arc<Mutex<Vec<u64>>>);

impl figcraft_engine::live::LiveLink for Leaves {
    fn host(&mut self, _: u64, _: figcraft_engine::live::HostOptions) -> Result<figcraft_engine::live::SessionInfo, String> {
        Err("not in this test".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn leave(&mut self, session: u64) {
        self.0.lock().unwrap().push(session);
    }
    fn presence(&mut self, _: u64, _: &figcraft_engine::live::Presence) {}
    fn send(&mut self, _: u64, _: figcraft_engine::figcraft_collab::message::ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, figcraft_engine::live::Event)> {
        Vec::new()
    }
}

#[test]
fn quitting_keeps_the_preferences_and_ends_the_live_sessions() {
    let dir = root("shutdown");
    let mut fig = start(&dir);
    let left = Arc::new(Mutex::new(Vec::new()));
    fig.session.live.install(Box::new(Leaves(left.clone())));
    let joined = fig.run("collab.join", json!({"link": "ws://127.0.0.1:9/?file=f1&token=EditSecretEditSecret00"})).unwrap();
    fig.session.prefs.user_name = "Ada".into();
    crate::services::shutdown(&mut fig, Some(&dir), None);
    assert_eq!(*left.lock().unwrap(), [joined["session"].as_u64().unwrap()], "the session was left");
    assert!(!fig.session.live.available(), "nothing is left to send on");
    assert_eq!(start(&dir).session.prefs.user_name, "Ada", "the preferences were kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stand-in OpenAI-compatible model on this machine that answers every request "Done.".
fn stand_in_model() -> String {
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let (mut first, mut length) = (String::new(), 0);
            let _ = reader.read_line(&mut first);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let (kind, reply) = if first.starts_with("GET") {
                ("application/json", json!({"data": []}).to_string())
            } else {
                let done = json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]});
                ("text/event-stream", format!("data: {done}\n\ndata: [DONE]\n\n"))
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
            let _ = stream.flush();
        }
    });
    format!("http://{addr}/v1")
}

/// The system's own Quit reaches the shutdown without the main window's close: an Agent turn that
/// ended while no frame drew its chat still keeps its answer in the file's chat.
#[test]
fn quitting_keeps_an_agent_answer_no_frame_took_in() {
    let dir = root("agent-quit");
    let ctx = figcraft_ui_egui::framework::headless_context();
    let mut fig = start(&dir);
    // The chat's settings and files in this test's folder, with the stand-in model connected.
    let agents = dir.join("agents.json");
    let provider = json!({"name": "Stand-in", "kind": "openAiCompletions", "baseUrl": stand_in_model(), "apiKey": "k", "model": "m"});
    std::fs::write(&agents, json!({"providers": [provider], "active": 0}).to_string()).unwrap();
    fig.chat.ensure_loaded(Some(agents));
    assert!(fig.run("file.saveAs", json!({"path": dir.join("card.figcraft").to_string_lossy()})).is_some());
    frames(&mut fig, &ctx);
    figcraft_ui_egui::chat::ask(&mut fig, Some("Make a pricing card"));
    assert!(fig.chat.running, "the request went");
    // The agent is through with the turn (it keeps the model's context last), and no frame came.
    let chats = dir.join("agent-chats");
    let in_chats = |ext: &str, what: &str| {
        std::fs::read_dir(&chats)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(ext) && std::fs::read_to_string(e.path()).unwrap_or_default().contains(what))
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !in_chats(".context.json", "Done.") && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(in_chats(".context.json", "Done."), "the turn ended");
    assert!(!in_chats(".ui.json", "Done."), "not taken in yet");
    crate::services::shutdown(&mut fig, Some(&dir), None);
    assert!(in_chats(".ui.json", "Done."), "the file's chat keeps the answer");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #3029: two app windows open at once each keep the list they read at start. The one that quits
/// last keeps the other's new recent files, and doesn't bring back one it removed itself.
#[test]
fn a_second_window_quitting_keeps_the_first_ones_recent_files() {
    use crate::services::write_prefs;
    let dir = root("recents");
    // A window's session as it starts, without the interface: quitting only writes its preferences.
    let window = || {
        let mut s = Session::empty();
        s.prefs = Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None))).prefs.unwrap_or_default();
        s
    };
    let (old, new) = ("C:/designs/Old.figcraft".to_string(), "C:/designs/New.figcraft".to_string());
    write_prefs(&dir, &figcraft_engine::Prefs { recent_files: vec![old.clone()], ..Default::default() }).unwrap();

    let (mut a, mut b) = (window(), window());
    a.execute("file.openRecent", &json!({"remove": old})).unwrap();
    b.prefs.recent_files.insert(0, new.clone());
    write_prefs(&dir, &b.prefs).unwrap();
    write_prefs(&dir, &a.prefs).unwrap();
    assert_eq!(window().prefs.recent_files, [new], "the other window's file stays; the removed one stays gone");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two app windows opened before the first plugin rating rate as the installation's one rater id,
/// and neither a window's stale copy of the preferences nor an id it made itself replaces or
/// drops the kept one, so a restart rates as the same rater.
#[test]
fn every_window_rates_plugins_as_the_installations_one_rater() {
    use crate::services::{keep_rater, write_prefs};
    let dir = root("rater");
    write_prefs(&dir, &figcraft_engine::Prefs::default()).unwrap();
    let window = || {
        let mut s = Session::empty();
        s.prefs = Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None))).prefs.unwrap_or_default();
        s
    };
    let (mut a, mut b) = (window(), window());
    let (ida, idb) = ("a".repeat(32), "b".repeat(32));
    // A rates first and keeps its id; B, rating next, gets A's.
    assert_eq!(keep_rater(&dir, &ida).as_deref(), Some(ida.as_str()));
    assert_eq!(keep_rater(&dir, &idb).as_deref(), Some(ida.as_str()), "the second window takes the kept id");
    a.prefs.plugin_rater = Some(ida.clone());
    write_prefs(&dir, &a.prefs).unwrap();
    // B saves its stale copy (no id), then one holding an id it made itself.
    write_prefs(&dir, &b.prefs).unwrap();
    assert_eq!(window().prefs.plugin_rater.as_deref(), Some(ida.as_str()), "a stale window doesn't drop it");
    b.prefs.plugin_rater = Some(idb);
    write_prefs(&dir, &b.prefs).unwrap();
    assert_eq!(window().prefs.plugin_rater.as_deref(), Some(ida.as_str()), "nor replace it");
    // On a first start with no preferences yet, the first rating's id is kept too.
    let fresh = root("rater-fresh");
    assert_eq!(keep_rater(&fresh, &"c".repeat(32)), Some("c".repeat(32)));
    assert_eq!(keep_rater(&fresh, &"d".repeat(32)), Some("c".repeat(32)));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&fresh);
}

/// Two app windows: one that still holds the person's earlier consent to agents doesn't bring it
/// back when it saves after the other took it back, also when that earlier consent was its own
/// change and it saves again and again; a window that changes it again keeps its own.
#[test]
fn a_stale_window_never_restores_agent_consent() {
    use crate::services::write_prefs;
    let dir = root("consent");
    let window = || {
        let mut s = Session::empty();
        s.prefs = Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None))).prefs.unwrap_or_default();
        s
    };
    let saved = || window().prefs.connect_agents;
    // Each change a little later than the one before, as a person's clicks are.
    let pause = || std::thread::sleep(std::time::Duration::from_millis(5));
    let (mut first, never_changed) = (window(), window());
    first.execute("pref.agents", &json!({"connectAgents": true})).unwrap();
    write_prefs(&dir, &first.prefs).unwrap();
    pause();
    let mut other = window();
    other.execute("pref.agents", &json!({"connectAgents": false})).unwrap();
    write_prefs(&dir, &other.prefs).unwrap();
    write_prefs(&dir, &never_changed.prefs).unwrap();
    assert_eq!(saved(), Some(false), "a window that never changed it doesn't undo the refusal");
    write_prefs(&dir, &first.prefs).unwrap();
    write_prefs(&dir, &first.prefs).unwrap();
    assert_eq!(saved(), Some(false), "nor does one whose own earlier consent was saved before");

    pause();
    first.execute("pref.agents", &json!({"connectAgents": false})).unwrap();
    first.execute("pref.agents", &json!({"connectAgents": true})).unwrap();
    write_prefs(&dir, &first.prefs).unwrap();
    assert_eq!(saved(), Some(true), "the window's new change is kept");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Windows that save at the same moment (each app process saves on its own) take turns: one that
/// still holds the earlier consent, saving over and over while the refusal is saved, never writes
/// over the refusal it didn't read.
#[test]
fn saves_at_the_same_time_keep_the_latest_consent() {
    use crate::services::write_prefs;
    let dir = root("consent-race");
    let window = || {
        let mut s = Session::empty();
        s.prefs = Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None))).prefs.unwrap_or_default();
        s
    };
    for _ in 0..5 {
        let mut first = window();
        first.execute("pref.agents", &json!({"connectAgents": true})).unwrap();
        write_prefs(&dir, &first.prefs).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut other = window();
        other.execute("pref.agents", &json!({"connectAgents": false})).unwrap();
        let start = std::sync::Barrier::new(5);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    start.wait();
                    for _ in 0..40 {
                        write_prefs(&dir, &first.prefs).unwrap();
                    }
                });
            }
            start.wait();
            write_prefs(&dir, &other.prefs).unwrap();
        });
        assert_eq!(window().prefs.connect_agents, Some(false), "the refusal stays");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A save that can't take the lock (here a folder stands where the lock file goes) can't know it
/// read the latest consent, nor that nobody writes while it does: it writes nothing.
#[test]
fn a_save_without_the_lock_writes_nothing() {
    use crate::services::write_prefs;
    let dir = root("consent-unlocked");
    let window = || {
        let mut s = Session::empty();
        s.prefs = Desktop::load_from(Some(dir.clone()), Arc::new(Mutex::new(None))).prefs.unwrap_or_default();
        s
    };
    std::fs::create_dir_all(dir.join("state.json.lock")).unwrap();
    let mut granting = window();
    granting.execute("pref.agents", &json!({"connectAgents": true})).unwrap();
    granting.prefs.recent_files = vec!["C:/designs/Poster.figcraft".into()];
    let why = write_prefs(&dir, &granting.prefs).unwrap_err();
    assert!(why.contains("lock"), "{why}");
    assert_ne!(window().prefs.connect_agents, Some(true), "no grant without the lock");
    assert!(window().prefs.recent_files.is_empty(), "nor anything else");

    std::fs::remove_dir(dir.join("state.json.lock")).unwrap();
    write_prefs(&dir, &granting.prefs).unwrap();
    assert_eq!(window().prefs.connect_agents, Some(true), "with the lock the grant is saved");
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mut refusing = window();
    refusing.execute("pref.agents", &json!({"connectAgents": false})).unwrap();
    std::fs::remove_file(dir.join("state.json.lock")).unwrap();
    std::fs::create_dir_all(dir.join("state.json.lock")).unwrap();
    assert!(write_prefs(&dir, &refusing.prefs).is_err());
    assert_eq!(window().prefs.connect_agents, Some(true), "a refusal isn't written without the lock either");
    std::fs::remove_dir(dir.join("state.json.lock")).unwrap();
    write_prefs(&dir, &refusing.prefs).unwrap();
    assert_eq!(window().prefs.connect_agents, Some(false), "with the lock it is");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #1290: the Linux portal opens every dialog where it likes, so the app keeps the folder itself.
#[test]
fn the_next_dialog_starts_in_the_folder_of_the_last_pick() {
    use crate::services::{folder_to_remember, remembering, start_folder};
    use std::path::PathBuf;
    let dir = root("last-folder");
    let file = dir.join("Poster.figcraft");
    assert_eq!(folder_to_remember(&file, false), Some(dir.clone()), "a file: its folder");
    assert_eq!(folder_to_remember(&dir, true), Some(dir.clone()), "a folder pick: the folder itself");
    assert_eq!(folder_to_remember(std::path::Path::new("Poster.figcraft"), false), None, "a bare name has no folder");

    let last = Arc::new(Mutex::new(None::<PathBuf>));
    let mut pick = remembering(last.clone(), Box::pin(std::future::ready(Some(file.clone()))), false);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert_eq!(pick.as_mut().poll(&mut cx), std::task::Poll::Ready(Some(file)));
    assert_eq!(*last.lock().unwrap(), Some(dir.clone()), "a pick is remembered");
    let mut cancelled = remembering(last.clone(), Box::pin(std::future::ready(None)), false);
    assert_eq!(cancelled.as_mut().poll(&mut cx), std::task::Poll::Ready(None));
    assert_eq!(*last.lock().unwrap(), Some(dir.clone()), "a cancelled dialog keeps the folder");

    assert_eq!(start_folder(Some(dir.clone())), Some(dir.clone()));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(start_folder(Some(dir)), None, "a folder deleted since: the system's own");
}

/// The update prompt's What's new and Download, and the About and Credits links, open through
/// `ctx.open_url`. eframe drops those with only a log warning unless it is built with `links`.
#[test]
fn links_in_the_interface_open_in_the_browser() {
    let manifest = include_str!("../Cargo.toml");
    let eframe: Vec<&str> = manifest.lines().filter(|l| l.trim_start().starts_with("eframe =")).collect();
    assert!(!eframe.is_empty(), "the app depends on eframe");
    assert!(eframe.iter().any(|l| l.contains("\"links\"")), "eframe is built with `links`: {eframe:?}");
}
