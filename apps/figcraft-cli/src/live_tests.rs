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

/// The window's token in the tests, and another one.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

/// A FigCraft window's agents channel: a connection signs in with `token` (the framework's
/// handshake, as the app's `AgentLink` server takes it), then every request is answered with
/// `{"from": "window", "method": …}`, while the roots the request carries hold `folder`, which the
/// window confines its requests to, as the app's forwarder checks them; otherwise with its refusal.
fn fake_window(token: &'static str, folder: &Path) -> u16 {
    window_of(token, folder, Probe::Answers, Arc::default())
}

/// How a fake window takes `agent.within`.
#[derive(Clone, Copy, PartialEq)]
enum Probe {
    /// As a window that checks the roots each call carries.
    Answers,
    /// As a window from before that: it doesn't know the request.
    Unknown,
    /// The connection ends before an answer comes.
    HangsUp,
}

/// [`fake_window`], taking `agent.within` as `probe` says; one from before the roots check runs every
/// other request as it comes. The methods it ran go to `ran`.
fn window_of(token: &'static str, folder: &Path, probe: Probe, ran: Arc<Mutex<Vec<String>>>) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = [folder.to_string_lossy().into_owned()];
    let roots = Arc::new(Roots::new(&dir, &dir).unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (roots, ran) = (roots.clone(), ran.clone());
            std::thread::spawn(move || serve(stream, token, roots, probe, &ran));
        }
    });
    port
}

fn serve(stream: TcpStream, token: &str, roots: Arc<Roots>, probe: Probe, ran: &Mutex<Vec<String>>) {
    let checks = probe == Probe::Answers;
    use craft_automation::security::{AuthStep, ServerHandshake};
    let mut out = stream.try_clone().unwrap();
    let mut handshake = ServerHandshake::new();
    let mut signed_in = false;
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        if !signed_in {
            let (reply, step) = handshake.reply(&line, token);
            let _ = writeln!(out, "{reply}");
            match step {
                AuthStep::Authenticated => signed_in = true,
                AuthStep::Challenged => {}
                AuthStep::Rejected => return,
            }
            continue;
        }
        let v: Value = serde_json::from_str(&line).unwrap();
        let reply = if v["method"] == figcraft_engine::file_access::WITHIN_PROBE {
            match probe {
                Probe::Answers => json!({"id": v["id"], "ok": true, "result": {"within": true}}),
                Probe::Unknown => json!({"id": v["id"], "ok": false, "error": "unknown method `agent.within`"}),
                Probe::HangsUp => return,
            }
        } else {
            let (_, within) = figcraft_engine::file_access::unwrap_within(v["params"].clone());
            match within.filter(|_| checks).map(|within| figcraft_engine::file_access::lies_within(Some(&roots), &within)) {
                Some(Err(error)) => json!({"id": v["id"], "ok": false, "error": error}),
                _ => {
                    ran.lock().unwrap().push(v["method"].as_str().unwrap_or_default().to_string());
                    json!({"id": v["id"], "ok": true, "result": {"from": "window", "method": v["method"]}})
                }
            }
        };
        let _ = writeln!(out, "{reply}");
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

/// Options confined to `dir`.
fn options(dir: &Path, allowed: bool) -> Options {
    let root = [dir.to_string_lossy().into_owned()];
    Options {
        config_dir: dir.to_path_buf(),
        roots: Roots::new(&root, &root).unwrap(),
        read_roots: vec![dir.to_path_buf()],
        write_roots: vec![dir.to_path_buf()],
        servers: Vec::new(),
        timeout: None,
        launch: None,
        when_closed: None,
        consent: Box::new(move |_| allowed),
    }
}

#[test]
fn resource_discovery_never_starts_the_app_but_a_tool_can() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = folder("discovery");
    let mut o = options(&dir, true);
    o.when_closed = Some(WhenAppClosed::Launch);
    let starts = Arc::new(AtomicUsize::new(0));
    let count = starts.clone();
    o.launch = Some(Box::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Err("test launcher".into())
    }));
    let mut server = figcraft_mcp::Server::new(Box::new(LiveBackend::new(o)));
    let mut request = |method: &str, params: Value| {
        let reply = server.handle(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).unwrap();
        assert!(reply.get("error").is_none(), "{reply}");
        reply["result"].clone()
    };
    request("initialize", json!({}));
    let list = request("resources/list", json!({}));
    assert!(list["resources"].as_array().unwrap().iter().any(|r| r["uri"] == figcraft_mcp::DOC_URI));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    request("tools/call", json!({"name": "design_documents", "arguments": {}}));
    assert_eq!(starts.load(Ordering::SeqCst), 1);

    // A window can appear while the client stays connected. Discovery sees it immediately.
    let ran = Arc::new(Mutex::new(Vec::new()));
    publish(&dir, window_of(TOKEN, &dir, Probe::Answers, ran.clone()), TOKEN);
    request("resources/list", json!({}));
    assert_eq!(*ran.lock().unwrap(), ["document.inspect"]);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn discovery_uses_an_existing_headless_document_without_starting_one() {
    let dir = folder("headless-discovery");
    let mut o = options(&dir, true);
    o.when_closed = Some(WhenAppClosed::Headless);
    let mut backend = LiveBackend::new(o);
    assert!(backend.list_design_documents().unwrap().is_empty());
    assert!(backend.live.current().is_none(), "listing must not pin the route");
    let layer = json!({"type": "document", "name": "Spacing", "markdown": "8 px steps"});
    backend.call("engine.execute", json!({"command": "node.create", "params": layer})).unwrap();
    let docs = backend.list_design_documents().unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].markdown, "8 px steps");
    let _ = std::fs::remove_dir_all(&dir);
}

// With the launcher's switch on and the app accepting agents, a call goes to the open window, with
// the token from the app's token file.
#[test]
fn a_call_goes_to_the_open_window_with_its_token() {
    let dir = folder("window");
    publish(&dir, fake_window(TOKEN, &dir), TOKEN);
    let mut backend = LiveBackend::new(options(&dir, true));
    assert!(!backend.has_ui(), "nothing resolved yet");
    let reply = backend.call("document.inspect", json!({})).unwrap();
    assert_eq!(reply, json!({"from": "window", "method": "document.inspect"}));
    assert!(backend.has_ui());
    let _ = std::fs::remove_dir_all(&dir);
}

// Rule 18: every window call carries the command's roots, so a window that confines its requests
// to folders outside them (its agent folders, or the roots the app was started with) runs none and
// says why; a window inside them runs it.
#[test]
fn a_window_with_folders_outside_the_roots_gets_no_call() {
    let dir = folder("outside");
    let (inside, outside) = (dir.join("roots"), dir.join("elsewhere"));
    for f in [&inside, &outside] {
        std::fs::create_dir_all(f).unwrap();
    }
    let root = [inside.to_string_lossy().into_owned()];
    let backend = |window: &Path| {
        publish(&dir, fake_window(TOKEN, window), TOKEN);
        let mut o = options(&dir, true);
        o.roots = Roots::new(&root, &root).unwrap();
        LiveBackend::new(o)
    };
    for window in [&outside, &dir] {
        let mut b = backend(window);
        let error = b.list_design_documents().unwrap_err();
        assert!(error.contains("outside the folders `figcraft-cli mcp` was given"), "{error}");
        let error = b.call("document.inspect", json!({})).unwrap_err();
        assert!(error.contains("outside the folders `figcraft-cli mcp` was given"), "{error}");
    }
    let reply = backend(&inside).call("document.inspect", json!({})).unwrap();
    assert_eq!(reply, json!({"from": "window", "method": "document.inspect"}));
    let _ = std::fs::remove_dir_all(&dir);
}

// A window from before the roots check would run a call's wrapped parameters as they are and keep
// nothing inside the roots: it gets no call, and the call says to update FigCraft.
#[test]
fn a_window_that_doesnt_check_the_roots_gets_no_call() {
    let dir = folder("older");
    let ran = Arc::new(Mutex::new(Vec::new()));
    publish(&dir, window_of(TOKEN, &dir, Probe::Unknown, ran.clone()), TOKEN);
    let error = LiveBackend::new(options(&dir, true)).call("document.inspect", json!({})).unwrap_err();
    assert!(error.contains("older than figcraft-cli"), "{error}");
    assert!(ran.lock().unwrap().is_empty(), "the window ran {:?}", ran.lock().unwrap());

    // A window that drops the connection is not called older: the call says it was lost.
    publish(&dir, window_of(TOKEN, &dir, Probe::HangsUp, ran.clone()), TOKEN);
    let error = LiveBackend::new(options(&dir, true)).call("document.inspect", json!({})).unwrap_err();
    assert!(!error.contains("older than"), "{error}");
    assert!(error.contains("can't reach the FigCraft window"), "{error}");
    assert!(ran.lock().unwrap().is_empty(), "the window ran {:?}", ran.lock().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

// A token file that holds another token: what listens can't prove it holds the client's token,
// so the client sends nothing derived from it, and the call says why.
#[test]
fn a_window_that_refuses_the_token_fails_the_call() {
    let dir = folder("wrong-token");
    publish(&dir, fake_window(TOKEN, &dir), OTHER);
    let mut backend = LiveBackend::new(options(&dir, true));
    let error = backend.call("document.inspect", json!({})).unwrap_err();
    assert!(error.contains("could not prove"), "refused before signing in: {error}");
    let _ = std::fs::remove_dir_all(&dir);
}

// `agent_folders` answers for the route the call takes: the window's own answer while it accepts
// agents, otherwise the folders the session without a window is confined to.
#[test]
fn agent_folders_answers_for_the_route_the_call_takes() {
    let dir = folder("folders");
    let mut headless = LiveBackend::new(options(&dir, false));
    let answer = headless.agent_folders().unwrap();
    let written = answer["write_folder"].as_str().map(|f| std::fs::canonicalize(f).unwrap());
    assert_eq!(written, Some(std::fs::canonicalize(&dir).unwrap()), "{answer}");
    assert_eq!(answer["confined"], json!(true));

    publish(&dir, fake_window(TOKEN, &dir), TOKEN);
    let mut window = LiveBackend::new(options(&dir, true));
    assert_eq!(window.agent_folders().unwrap(), json!({"from": "window", "method": "agent.folders"}));
    let _ = std::fs::remove_dir_all(&dir);
}

// What a call does while agents may use FigCraft but it is closed comes from the app's saved
// preferences (Preferences › AI agents), unless `--when-closed` says otherwise.
#[test]
fn the_closed_app_choice_comes_from_the_saved_preferences() {
    let dir = folder("closed");
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let saved = |choice: &str| {
        let prefs = json!({"prefs": {"theme": "dark", "agents": {"whenAppClosed": choice, "readRoot": work, "writeRoot": work}}});
        std::fs::write(dir.join("state.json"), prefs.to_string()).unwrap();
    };
    saved("error");
    let mut backend = LiveBackend::new(options(&dir, true));
    let error = backend.call("engine.commands", json!({})).unwrap_err();
    assert!(error.contains("FigCraft"), "says the app isn't open: {error}");

    // Set to headless: a session without a window in the agent folders Preferences name.
    // (The command's own folders would win: none given.)
    saved("headless");
    let mut o = options(&dir, true);
    o.read_roots.clear();
    o.write_roots.clear();
    let answer = LiveBackend::new(o).agent_folders().unwrap();
    let written = answer["write_folder"].as_str().map(|f| std::fs::canonicalize(f).unwrap());
    assert_eq!(written, Some(std::fs::canonicalize(&work).unwrap()), "{answer}");

    // `--when-closed error` wins over the saved choice.
    let mut o = options(&dir, true);
    o.when_closed = Some(WhenAppClosed::Error);
    assert!(LiveBackend::new(o).call("engine.commands", json!({})).is_err());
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
    publish(&dir, gone, TOKEN);
    let mut backend = LiveBackend::new(options(&dir, false));
    let reply = backend.call("engine.commands", json!({})).unwrap();
    assert_ne!(reply.get("from"), Some(&json!("window")), "{reply}");
    assert!(!backend.has_ui(), "no window behind a stale file");
    let _ = std::fs::remove_dir_all(&dir);
}
