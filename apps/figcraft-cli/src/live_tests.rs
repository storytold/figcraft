#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

use craft_control::agents::Connection;
use serde_json::json;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-cli-live-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A FigCraft window that takes connections whose first request carries `token`, answers every
/// request with `{"from": "window", "method": …}`, and refuses others as the app does.
fn fake_window(token: &'static str) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || serve(stream, token));
        }
    });
    port
}

fn serve(stream: TcpStream, token: &str) {
    let mut out = stream.try_clone().unwrap();
    let mut shown = false;
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let v: Value = serde_json::from_str(&line).unwrap();
        if !shown && v["token"].as_str() != Some(token) {
            let _ = writeln!(out, "{}", json!({"id": v["id"], "ok": false, "error": "this FigCraft control channel needs its token"}));
            return;
        }
        shown = true;
        let _ = writeln!(out, "{}", json!({"id": v["id"], "ok": true, "result": {"from": "window", "method": v["method"]}}));
    }
}

/// Publish a window on `port` in `dir` as the app does, its token file holding `token`.
fn publish(dir: &Path, port: u16, token: &str) {
    let file = dir.join(agents::TOKEN_FILE);
    std::fs::write(&file, format!("{token}\n")).unwrap();
    // Owner-only like the app's own token file: the client refuses one others can read (Unix).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    agents::write_connection(dir, &Connection::new(port, file, "FigCraft")).unwrap();
}

fn options(dir: &Path, allowed: bool) -> Options {
    Options {
        config_dir: dir.to_path_buf(),
        read_roots: vec![dir.to_path_buf()],
        write_roots: vec![dir.to_path_buf()],
        servers: Vec::new(),
        timeout: None,
        launch: None,
        consent: Box::new(move || allowed),
    }
}

// With the launcher's switch on and the app accepting agents, a call goes to the open window, with
// the token from the app's token file.
#[test]
fn a_call_goes_to_the_open_window_with_its_token() {
    let dir = folder("window");
    publish(&dir, fake_window("the-token"), "the-token");
    let mut backend = LiveBackend::new(options(&dir, true));
    assert!(!backend.has_ui(), "nothing resolved yet");
    let reply = backend.call("document.inspect", json!({})).unwrap();
    assert_eq!(reply, json!({"from": "window", "method": "document.inspect"}));
    assert!(backend.has_ui());
    let _ = std::fs::remove_dir_all(&dir);
}

// A token file that holds another token: the window refuses, and the call says why.
#[test]
fn a_window_that_refuses_the_token_fails_the_call() {
    let dir = folder("wrong-token");
    publish(&dir, fake_window("the-token"), "stale-token");
    let mut backend = LiveBackend::new(options(&dir, true));
    let error = backend.call("document.inspect", json!({})).unwrap_err();
    assert!(error.contains("needs its token"), "the window's own refusal: {error}");
    let _ = std::fs::remove_dir_all(&dir);
}

// The launcher's switch off: the app publishes no window (it removes its file then), and the call
// runs headless in the folders given to the command.
#[test]
fn with_the_switch_off_a_call_runs_without_a_window() {
    let dir = folder("off");
    let mut backend = LiveBackend::new(options(&dir, false));
    let reply = backend.call("engine.commands", json!({})).unwrap();
    assert_ne!(reply.get("from"), Some(&json!("window")), "{reply}");
    assert!(!backend.has_ui());
    let _ = std::fs::remove_dir_all(&dir);
}

// Every write root given to the command counts, not only the first the shared client knows.
#[test]
fn a_headless_session_keeps_every_write_root() {
    let dir = folder("roots");
    let (one, two) = (dir.join("one"), dir.join("two"));
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let mut o = options(&dir, false);
    o.write_roots = vec![one.clone(), two.clone()];
    let mut backend = LiveBackend::new(o);
    for folder in [&one, &two] {
        let path = folder.join("x.figcraft");
        backend.call("engine.execute", json!({"command": "file.saveAs", "params": {"path": path.display().to_string()}})).unwrap();
        assert!(path.exists(), "{}", path.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// A headless session is confined to its folders: a file outside them is refused.
#[test]
fn a_headless_session_is_confined_to_its_folders() {
    let dir = folder("confined");
    let outside = folder("confined-outside");
    let mut backend = LiveBackend::new(options(&dir, false));
    let path = outside.join("x.figcraft");
    let error = backend.call("engine.execute", json!({"command": "file.saveAs", "params": {"path": path.display().to_string()}})).unwrap_err();
    assert!(error.contains("automation path rejected"), "{error}");
    assert!(!path.exists(), "nothing written outside the folders");
    let inside = dir.join("x.figcraft");
    backend.call("engine.execute", json!({"command": "file.saveAs", "params": {"path": inside.display().to_string()}})).unwrap();
    assert!(inside.exists(), "saved inside the folders");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&outside);
}

// #2740: a connection file a crashed app left behind (nothing listens on its port any more) is not
// used: the call doesn't go there, and runs without a window in the command's folders.
#[test]
fn a_stale_connection_file_is_not_used() {
    let dir = folder("stale");
    let gone = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    publish(&dir, gone, "the-token");
    let mut backend = LiveBackend::new(options(&dir, false));
    let reply = backend.call("engine.commands", json!({})).unwrap();
    assert_ne!(reply.get("from"), Some(&json!("window")), "{reply}");
    assert!(!backend.has_ui(), "no window behind a stale file");
    let _ = std::fs::remove_dir_all(&dir);
}
