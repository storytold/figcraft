//! Agents in the open window (#2963): the framework's `AgentLink` follows the ArtCraft Launcher's
//! switch. Here, not in the library's tests: on Windows the link's token-file check starts a system
//! tool, which disturbs the sockets of tests running beside it in the same process.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft_automation::agents::{AgentSettings, AgentSwitch, read_connection};
use craft_automation::client::ControlClient;
use craft_automation::control::ControlRequest;
use craft_ui::runtime::windows::WindowHost;
use figcraft_engine::file_access::Access;
use figcraft_ui_egui::agents::{Agents, Folders};
use serde_json::json;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-ui-agents-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A switch the test flips: `set` changes what the launcher's list says, and returns once the
/// watch has seen it.
struct Flip {
    launcher: Arc<AtomicBool>,
    tick: mpsc::Sender<()>,
    woken: mpsc::Receiver<()>,
}

impl Flip {
    fn new(on: bool) -> (Self, AgentSwitch) {
        let launcher = Arc::new(AtomicBool::new(on));
        let (tick, ticks) = mpsc::channel::<()>();
        let (wake, woken) = mpsc::channel::<()>();
        let probe = launcher.clone();
        let switch = AgentSwitch::watch_with(
            true,
            move || probe.load(Ordering::SeqCst),
            move || ticks.recv().is_ok(),
            move || {
                let _ = wake.send(());
            },
        );
        (Self { launcher, tick, woken }, switch)
    }

    fn set(&self, on: bool) {
        self.launcher.store(on, Ordering::SeqCst);
        self.tick.send(()).unwrap();
        self.woken.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}

/// What the link handed to the app: each server's requests with their folders, and whether the
/// forwarding of the server that ran was dropped (the app then cancels what still waits).
#[derive(Default)]
struct Handed {
    servers: Mutex<Vec<(Receiver<ControlRequest>, Folders)>>,
    dropped: AtomicBool,
}

struct Forwarding(Arc<Handed>);

impl Drop for Forwarding {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::SeqCst);
    }
}

// The launcher's switch on: the window serves an agents channel, publishes where, takes only a
// client signed in with its token, and hands its requests to the app with the agent folder. Off:
// nothing published, the forwarding dropped, no restart.
#[test]
fn the_launchers_switch_turns_the_agents_channel_on_and_off() {
    let dir = folder("switch");
    let agent_folder = dir.join("Agents").join("FigCraft");
    let handed = Arc::new(Handed::default());
    let to_app = handed.clone();
    let forward = Box::new(move |requests, folders| -> Option<Box<dyn std::any::Any>> {
        to_app.servers.lock().unwrap().push((requests, folders));
        to_app.dropped.store(false, Ordering::SeqCst);
        Some(Box::new(Forwarding(to_app.clone())))
    });
    let (flip, switch) = Flip::new(false);
    let mut agents = Agents::new(Some(dir.clone()), "FigCraft test".into(), switch, forward).with_default_folder(Some(agent_folder.clone()));
    let ctx = egui::Context::default();
    let host = WindowHost::of(&ctx);
    let settings = AgentSettings::default();

    agents.sync(&settings, false, &[], &host);
    assert!(read_connection(&dir).unwrap().is_none(), "the switch is off: nothing published");

    flip.set(true);
    agents.sync(&settings, false, &[], &host);
    let connection = read_connection(&dir).unwrap().expect("the connection file");
    assert_eq!(connection.pid, std::process::id());
    assert_eq!(agents.status().port, Some(connection.port));
    let addr = SocketAddr::from(([127, 0, 0, 1], connection.port));
    let token = std::fs::read_to_string(&connection.token_file).unwrap().trim().to_string();
    assert!(ControlClient::connect(addr, &"0".repeat(64)).is_err(), "a wrong token is refused");

    // The right token gets the request to the app, with the agent folder to confine it to.
    let mut client = ControlClient::connect(addr, &token).unwrap();
    let asking = std::thread::spawn(move || client.call("ui.inspect", json!({})));
    let (requests, folders) = handed.servers.lock().unwrap().pop().expect("the server's requests");
    let request = requests.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(request.method, "ui.inspect");
    let roots = folders.lock().unwrap().clone();
    assert!(agent_folder.is_dir(), "the agent folder is made for it");
    assert!(roots.check(&agent_folder.join("a.figcraft"), Access::Write).is_ok());
    assert!(roots.check(&dir.join("a.figcraft"), Access::Write).is_err(), "outside the agent folder is refused");
    request.reply.send(json!({"ok": true, "result": {"from": "window"}})).unwrap();
    assert_eq!(asking.join().unwrap().unwrap()["from"], "window");

    // No server is reachable until the person allows one; then the next request may reach it.
    assert!(roots.allowed_servers().is_empty(), "no servers by default");
    let team = ["wss://figcraft.example.com/".to_string()];
    agents.sync(&settings, false, &team, &host);
    assert_eq!(folders.lock().unwrap().allowed_servers(), team, "allowed without a restart");
    assert!(folders.lock().unwrap().check(&agent_folder.join("a.figcraft"), Access::Write).is_ok(), "still the agent folder");
    agents.sync(&settings, false, &[], &host);
    assert!(folders.lock().unwrap().allowed_servers().is_empty(), "and taken back");

    flip.set(false);
    agents.sync(&settings, false, &[], &host);
    assert!(read_connection(&dir).unwrap().is_none(), "the connection file is gone");
    assert!(handed.dropped.load(Ordering::SeqCst), "the stopped link drops the forwarding");
    assert_eq!(agents.status().port, None);

    // On again: a new channel and a new file; a closing window removes it.
    flip.set(true);
    agents.sync(&settings, false, &[], &host);
    assert!(read_connection(&dir).unwrap().is_some());
    drop(agents);
    assert!(read_connection(&dir).unwrap().is_none(), "a closing app removes its file");
    let _ = std::fs::remove_dir_all(&dir);
}

// Without the suite's AI-MCP flag the launcher's list means nothing: no channel.
#[test]
fn without_the_flag_nothing_listens() {
    let dir = folder("no-flag");
    let forward = Box::new(|_, _| -> Option<Box<dyn std::any::Any>> { None });
    let mut agents = Agents::new(Some(dir.clone()), "FigCraft test".into(), AgentSwitch::fixed(false, true), forward);
    let ctx = egui::Context::default();
    agents.sync(&AgentSettings::default(), false, &[], &WindowHost::of(&ctx));
    assert!(agents.status().port.is_none());
    assert!(read_connection(&dir).unwrap().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// Without the suite's AI-MCP flag the person's own consent lets agents in, as in PhotoCraft
// (`connectAgents`): the window opens the same channel the launcher's switch would, on any free
// port, published in the same connection file, whatever the launcher's list says. Allow Agent
// Control off, or the consent taken back, stops it again without a restart.
#[test]
fn without_the_flag_the_persons_consent_lets_agents_in() {
    let dir = folder("no-flag-consent");
    let forward = Box::new(|_, _| -> Option<Box<dyn std::any::Any>> { None });
    let mut agents = Agents::new(Some(dir.clone()), "FigCraft test".into(), AgentSwitch::fixed(false, false), forward);
    let ctx = egui::Context::default();
    let host = WindowHost::of(&ctx);
    let settings = AgentSettings::default();

    agents.sync(&settings, true, &[], &host);
    let Some(connection) = read_connection(&dir).unwrap() else { panic!("no connection file to find the window by: {:?}", agents.status()) };
    assert_eq!(connection.pid, std::process::id());
    assert_eq!(agents.status().port, Some(connection.port), "the window listens where the file says");
    assert!(ControlClient::connect(SocketAddr::from(([127, 0, 0, 1], connection.port)), &"0".repeat(64)).is_err(), "only with its token");

    let mut refused = settings.clone();
    refused.allow_agent_control = false;
    agents.sync(&refused, true, &[], &host);
    assert!(read_connection(&dir).unwrap().is_none(), "Allow Agent Control off: nothing published");
    assert_eq!(agents.status().port, None);

    agents.sync(&settings, true, &[], &host);
    assert!(read_connection(&dir).unwrap().is_some(), "on again without a restart: {:?}", agents.status());
    agents.sync(&settings, false, &[], &host);
    assert!(read_connection(&dir).unwrap().is_none(), "the consent taken back");
    let _ = std::fs::remove_dir_all(&dir);
}

// With the flag the launcher's switch alone decides: the app's own consent lets nothing in while
// the launcher's list leaves FigCraft out.
#[test]
fn with_the_flag_the_apps_own_consent_lets_nothing_in() {
    let dir = folder("flag-consent");
    let forward = Box::new(|_, _| -> Option<Box<dyn std::any::Any>> { None });
    let mut agents = Agents::new(Some(dir.clone()), "FigCraft test".into(), AgentSwitch::fixed(true, false), forward);
    let ctx = egui::Context::default();
    agents.sync(&AgentSettings::default(), true, &[], &WindowHost::of(&ctx));
    assert!(agents.status().port.is_none());
    assert!(read_connection(&dir).unwrap().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
