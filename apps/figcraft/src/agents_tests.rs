#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use std::sync::mpsc;

use figcraft_engine::file_access::Access;
use figcraft_ui_egui::ControlReply;
use figcraft_ui_egui::agents::Folders;
use serde_json::json;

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
    std::fs::write(path, format!("{token}\n"))
}

/// The real `--control` server over `queue`, with no window to answer.
fn server(queue: &Queue) -> impl FnMut(TcpListener, String, Option<Arc<Roots>>) -> std::io::Result<Running> + use<> {
    let queue = queue.clone();
    move |listener, token, roots| {
        crate::control_server::serve_listener(listener, token, roots, queue.clone(), Arc::new(Mutex::new(None)), Arc::new(EventLog::default()))
    }
}

/// An agents channel request as the framework's server hands it over, with its deadline.
fn agent_request(method: &str) -> (control_server::AgentRequest, mpsc::Receiver<serde_json::Value>) {
    let (request, reply) = control_server::AgentRequest::new(method, json!({}));
    (request.with_deadline(), reply)
}

/// The next request the agents channel queued for the UI.
fn queued(queue: &Queue) -> ControlRequest {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(request) = queue.lock().unwrap().pop() {
            return request;
        }
        assert!(std::time::Instant::now() < until, "no request reached the window");
        std::thread::sleep(Duration::from_millis(5));
    }
}

// The agents channel's requests reach FigCraft's control queue confined to the agent folders the
// link holds when each arrives, and the window's answer goes back. Once the link stops (the
// forwarding is dropped), a request still waiting for the window never runs.
#[test]
fn agent_requests_reach_the_window_confined_to_the_agent_folders() {
    let dir = folder("forward");
    let queue: Queue = Arc::default();
    let agent_folder = [dir.display().to_string()];
    let folders: Folders = Arc::new(Mutex::new(Arc::new(Roots::new(&agent_folder, &agent_folder).unwrap())));
    let (requests, from_link) = mpsc::channel();
    let link_folders = folders.clone();
    let roots = move || Some(link_folders.lock().unwrap().clone());
    let forwarding =
        control_server::forward_agents(from_link, roots, queue.clone(), Arc::new(Mutex::new(None)), Arc::new(EventLog::default())).unwrap();

    let (request, reply) = agent_request("ui.inspect");
    requests.send(request).unwrap();
    let asked = queued(&queue);
    assert_eq!(asked.method, "ui.inspect");
    let roots = asked.roots.clone().expect("an agent's request carries its folders");
    assert!(roots.check(&dir.join("a.figcraft"), Access::Write).is_ok());
    assert!(roots.check(&std::env::temp_dir().join("elsewhere.figcraft"), Access::Write).is_err(), "outside them is refused");
    asked.reply.send(ControlReply { id: asked.id.clone(), result: Ok(json!({"from": "window"})) }).unwrap();
    let answer = reply.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(answer["result"]["from"], "window", "{answer}");

    // Folders changed in Preferences apply to the next request.
    *folders.lock().unwrap() = Arc::new(Roots::none());
    let (request, _reply) = agent_request("ui.inspect");
    requests.send(request).unwrap();
    let waiting = queued(&queue);
    assert!(waiting.roots.as_ref().unwrap().check(&dir.join("a.figcraft"), Access::Write).is_err(), "now nothing may be written");
    drop(forwarding);
    assert!(waiting.is_cancelled(), "the stopped link cancels what was waiting");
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
    let mut serve = server(&queue);
    let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let first = serve_port_with(&app, plain, port, Duration::ZERO, &mut serve).unwrap();
    let file = app.token_path(port).unwrap();
    let token = std::fs::read_to_string(&file).unwrap();
    assert!(serve_port_with(&app, plain, port, Duration::ZERO, &mut serve).is_err(), "the port is taken");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), token, "the running app's token stays");
    first.stop();
    let _ = std::fs::remove_dir_all(control_folder().unwrap());
}
