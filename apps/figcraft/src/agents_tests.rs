#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use figcraft_engine::events::EventLog;
use figcraft_engine::file_access::Access;
use figcraft_ui_egui::ControlRequest;
use serde_json::{Value, json};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-agents-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

type Queue = Arc<Mutex<Vec<ControlRequest>>>;

/// A plain token file: the owner-only writer is craft-control's, tested there (see [`WriteToken`]).
fn plain(_: &auth::App, path: &Path, token: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(
        path,
        format!(
            "{token}
"
        ),
    )
}

/// [`Agents`] in `dir` with `switch`, writing plain token files.
fn agents_in(dir: &Path, switch: AgentSwitch) -> Agents {
    let mut agents = Agents::with_switch(dir.to_path_buf(), switch);
    agents.write_token = plain;
    agents
}

/// The listeners a [`server`] started: set once each is gone.
type Ended = Arc<Mutex<Vec<Arc<AtomicBool>>>>;

/// The real control server over `queue`, with no window to answer; `ended` collects whether each
/// listener it starts is gone.
fn server(queue: &Queue, ended: &Ended) -> impl FnMut(TcpListener, String, Option<Arc<Roots>>) -> std::io::Result<Running> + use<> {
    let (queue, ended) = (queue.clone(), ended.clone());
    move |listener, token, roots| {
        let running =
            crate::control_server::serve_listener(listener, token, roots, queue.clone(), Arc::new(Mutex::new(None)), Arc::new(EventLog::default()))?;
        ended.lock().unwrap().push(running.ended());
        Ok(running)
    }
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

/// Send `line` on a new connection to `port` and read the reply.
fn ask(port: u16, line: &Value) -> Value {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    writeln!(stream, "{line}").unwrap();
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap()
}

/// Wait until the listener whose flag is `ended` is gone. Probing its port instead could reach
/// another test's listener that got the same number.
fn closed(ended: &AtomicBool) -> bool {
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !ended.load(Ordering::SeqCst) {
        if std::time::Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

// The launcher's switch on: the app listens, publishes where, and takes requests that carry the
// token. Off: no listener, no connection file, no token file, without a restart.
#[test]
fn the_launchers_switch_turns_the_listener_and_its_files_on_and_off() {
    let dir = folder("switch");
    let queue: Queue = Arc::new(Mutex::new(Vec::new()));
    let ended: Ended = Arc::default();
    let mut serve = server(&queue, &ended);
    let (flip, switch) = Flip::new(false);
    let mut agents = agents_in(&dir, switch);
    let agent_folder = dir.join("Agents").join("FigCraft");
    agents.folder = Some(agent_folder.clone());

    agents.tick(&mut serve);
    assert!(agents::read_connection(&dir).unwrap().is_none(), "the switch is off: nothing published");
    assert!(agents.listening.is_none());

    flip.set(true);
    agents.tick(&mut serve);
    let connection = agents::read_connection(&dir).unwrap().expect("the connection file");
    assert_eq!(connection.pid, std::process::id());
    let token = std::fs::read_to_string(dir.join(agents::TOKEN_FILE)).unwrap().trim().to_string();
    assert_eq!(connection.token_file, dir.join(agents::TOKEN_FILE));

    let refused = ask(connection.port, &json!({"id": 1, "method": "ui.inspect", "token": "not-the-token"}));
    assert_eq!(refused["ok"], json!(false), "a wrong token is refused: {refused}");
    assert!(queue.lock().unwrap().is_empty(), "nothing is queued for a wrong token");
    // The right token gets the request to the window's queue (no window answers it here).
    let port = connection.port;
    let asking = std::thread::spawn(move || ask(port, &json!({"id": 2, "method": "ui.inspect", "token": token, "timeoutMs": 1})));
    let _ = asking.join().unwrap();
    assert_eq!(queue.lock().unwrap().first().map(|r| r.method.clone()), Some("ui.inspect".into()));
    // The request is confined to the agent folder, made for it.
    let roots = queue.lock().unwrap()[0].roots.clone().expect("an agent's request carries its folder");
    assert!(agent_folder.is_dir());
    assert!(roots.check(&agent_folder.join("a.figcraft"), Access::Write).is_ok());
    assert!(roots.check(&dir.join("a.figcraft"), Access::Write).is_err(), "outside the agent folder is refused");

    flip.set(false);
    agents.tick(&mut serve);
    assert!(agents::read_connection(&dir).unwrap().is_none(), "the connection file is gone");
    assert!(!dir.join(agents::TOKEN_FILE).exists(), "the token file is gone");
    let first = ended.lock().unwrap()[0].clone();
    assert!(closed(&first), "nothing listens once the switch is off");

    // On again: a new listener and a new file.
    flip.set(true);
    agents.tick(&mut serve);
    assert!(agents::read_connection(&dir).unwrap().is_some());
    drop(agents);
    assert!(agents::read_connection(&dir).unwrap().is_none(), "a closing app removes its file");
    let _ = std::fs::remove_dir_all(&dir);
}

// Without the suite's AI-MCP flag the launcher's list means nothing: no listener.
#[test]
fn without_the_flag_nothing_listens() {
    let dir = folder("no-flag");
    let queue: Queue = Arc::new(Mutex::new(Vec::new()));
    let mut agents = agents_in(&dir, AgentSwitch::fixed(false, true));
    agents.tick(&mut server(&queue, &Arc::default()));
    assert!(agents.listening.is_none());
    assert!(agents::read_connection(&dir).unwrap().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// A start that fails isn't tried again every frame, and leaves no token file; once the switch has
// been off, the next on tries again.
#[test]
fn a_failed_start_waits_for_the_switch_to_turn_off_and_on() {
    let dir = folder("failed");
    let tries = AtomicUsize::new(0);
    let mut failing = |_: TcpListener, _: String, _: Option<Arc<Roots>>| -> std::io::Result<Running> {
        tries.fetch_add(1, Ordering::SeqCst);
        Err(std::io::Error::other("no thread"))
    };
    let (flip, switch) = Flip::new(true);
    let mut agents = agents_in(&dir, switch);
    agents.tick(&mut failing);
    agents.tick(&mut failing);
    assert_eq!(tries.load(Ordering::SeqCst), 1, "one try while the switch stays on");
    assert!(!dir.join(agents::TOKEN_FILE).exists(), "a failed start leaves no token file");
    assert!(agents::read_connection(&dir).unwrap().is_none());
    flip.set(false);
    agents.tick(&mut failing);
    flip.set(true);
    agents.tick(&mut failing);
    assert_eq!(tries.load(Ordering::SeqCst), 2, "tried again after off and on");
    let _ = std::fs::remove_dir_all(&dir);
}

fn control_folder() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("figcraft-agents-port-{}", std::process::id())))
}

fn no_env(_: &str) -> Option<OsString> {
    None
}

// `--control PORT` binds before it writes the token file: a second launch on a port the first
// holds fails without replacing the first one's token.
#[test]
fn a_second_launch_on_a_taken_port_keeps_the_first_ones_token() {
    let app = auth::App { name: APP_NAME, data_dir: control_folder, env: no_env, utc, default_port: DEFAULT_PORT };
    let queue: Queue = Arc::new(Mutex::new(Vec::new()));
    let mut serve = server(&queue, &Arc::default());
    let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let first = serve_port_with(&app, plain, port, Duration::ZERO, &mut serve).unwrap();
    let file = app.token_path(port).unwrap();
    let token = std::fs::read_to_string(&file).unwrap();
    assert!(serve_port_with(&app, plain, port, Duration::ZERO, &mut serve).is_err(), "the port is taken");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), token, "the running app's token stays");
    first.stop();
    let _ = std::fs::remove_dir_all(control_folder().unwrap());
}
