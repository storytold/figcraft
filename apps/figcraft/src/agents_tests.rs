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

// Rule 18: a request that carries the roots `figcraft-cli mcp` was given runs only while the folders
// the forwarder confines it to lie inside them, checked with the very roots it then runs under; it
// reaches the window with its own parameters.
#[test]
fn a_request_runs_only_inside_the_roots_its_sender_was_given() {
    use figcraft_engine::file_access::wrap_within;
    let dir = folder("within");
    let (inside, outside) = (dir.join("in"), dir.join("out"));
    for f in [&inside, &outside] {
        std::fs::create_dir_all(f).unwrap();
    }
    let at = |f: &Path| [f.display().to_string()];
    let queue: Queue = Arc::default();
    let agent = Arc::new(Roots::new(&at(&inside), &at(&inside)).unwrap());
    let (requests, from_link) = mpsc::channel();
    let _forwarding = control_server::forward_agents(
        from_link,
        move || Some(agent.clone()),
        queue.clone(),
        Arc::new(Mutex::new(None)),
        Arc::new(EventLog::default()),
    )
    .unwrap();
    let send = |given: &Path| {
        let roots = Roots::new(&at(given), &at(given)).unwrap();
        let (request, reply) = control_server::AgentRequest::new("ui.inspect", wrap_within(json!({"x": 1}), &roots.to_json()));
        requests.send(request.with_deadline()).unwrap();
        reply
    };

    let refused = send(&outside).recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(queue.lock().unwrap().is_empty(), "nothing reached the window");

    // The folders that come with a request are taken by name, never looked up: `in/..` names `dir`
    // only through the disk, so it is refused.
    let dotted = inside.join("..").display().to_string();
    let named = json!({"read": [dotted], "write": [dotted]});
    let (request, reply) = control_server::AgentRequest::new("ui.inspect", wrap_within(json!({"x": 1}), &named));
    requests.send(request.with_deadline()).unwrap();
    let refused = reply.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(queue.lock().unwrap().is_empty(), "nothing reached the window");

    let reply = send(&dir);
    let asked = queued(&queue);
    assert_eq!(asked.params, json!({"x": 1}), "the request's own parameters");
    asked.reply.send(ControlReply { id: asked.id.clone(), result: Ok(json!({"from": "window"})) }).unwrap();
    assert_eq!(reply.recv_timeout(Duration::from_secs(10)).unwrap()["result"]["from"], "window");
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

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}

// `wait_for_changes` (`events.poll`) comes wrapped with the CLI's roots like every other call: it
// is answered only while the window's agent folders lie inside them (rule 18), as the log names the
// window's documents, and the forwarder reads its own parameters from inside, so an unknown topic is
// still refused.
#[test]
fn a_wrapped_event_poll_runs_only_inside_its_roots_and_keeps_its_parameters() {
    use figcraft_engine::file_access::wrap_within;
    let dir = folder("poll");
    let (inside, outside) = (dir.join("in"), dir.join("out"));
    for f in [&inside, &outside] {
        std::fs::create_dir_all(f).unwrap();
    }
    let at = |f: &Path| [f.display().to_string()];
    let events = Arc::new(EventLog::default());
    let located = |p: &Path| Some(figcraft_engine::file_access::resolved(p).unwrap());
    let (other, shared, later) = (outside.join("other.figcraft"), inside.join("shared.figcraft"), outside.join("later"));
    events.push_located("comment.added", "Elsewhere", other.to_str(), located(&other), json!({"commentId": 7}));
    // Its path leads inside now (a link moved since), but the document came from outside.
    events.push_located("comment.added", "Moved", shared.to_str(), located(&other), json!({"commentId": 6}));
    // The file it came from is outside, though a link made there since leads inside.
    let relinked = later.join("shared.figcraft");
    events.push_located("comment.added", "Relinked", relinked.to_str(), located(&relinked), json!({"commentId": 5}));
    if !symlink_dir(&inside, &later) {
        eprintln!("skipped the relinked case: this system doesn't let tests make symbolic links");
    }
    events.push("comment.added", "Unsaved", None, json!({}));
    events.push_located("comment.added", "Shared", shared.to_str(), located(&shared), json!({"commentId": 8}));
    let agent = Arc::new(Roots::new(&at(&inside), &at(&inside)).unwrap());
    let (requests, from_link) = mpsc::channel();
    let _forwarding =
        control_server::forward_agents(from_link, move || Some(agent.clone()), Arc::default(), Arc::new(Mutex::new(None)), events).unwrap();
    let poll = |given: &Path, topics: serde_json::Value, limit: usize| {
        let roots = Roots::new(&at(given), &at(given)).unwrap();
        let params = wrap_within(json!({"topics": topics, "timeoutMs": 0, "limit": limit}), &roots.to_json());
        let (request, reply) = control_server::AgentRequest::new("events.poll", params);
        requests.send(request.with_deadline()).unwrap();
        reply.recv_timeout(Duration::from_secs(10)).unwrap()
    };

    let refused = poll(&outside, json!([]), 10);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(!refused.to_string().contains("Elsewhere"), "no event reaches it: {refused}");
    assert_eq!(poll(&dir, json!(["nope"]), 10)["ok"], false, "the topics inside the wrapping were read");
    for (given, limit) in [(&inside, 10), (&dir, 1)] {
        let answered = poll(given, json!([]), limit);
        let returned = answered["result"]["events"].as_array().unwrap();
        assert_eq!(returned.len(), 1, "{answered}");
        assert_eq!(returned[0]["document"], "Shared", "{answered}");
        assert_eq!(answered["result"]["cursor"], returned[0]["seq"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
