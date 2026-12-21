//! Localhost JSON-lines control server: each line `{"id", "method", "params"}` is queued for the UI
//! thread; the reply line `{"id", "ok", "result" | "error"}` is written when the frame handled it.
//!
//! Every connection's first line carries the launch's token (`"token"`, #480): the app writes it
//! to a file only the user can read, and a client reads it from there (`craft_control::auth`), so
//! other users and web pages can't drive the app.

use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use figcraft_engine::events::{self, EventLog};
use figcraft_engine::file_access::{Access, Roots};
use figcraft_ui_egui::{ControlReply, ControlRequest, RequestGate, RequestState};
use serde_json::{Value, json};

type Queue = Arc<Mutex<Vec<ControlRequest>>>;
/// The gates of one listener's requests still waiting for the UI; [`Running::stop`] cancels them
/// and closes the registry, after which no request is queued.
type Waiting = Arc<Mutex<WaitingGates>>;

#[derive(Default)]
struct WaitingGates {
    closed: bool,
    gates: Vec<RequestGate>,
}
type CtxSlot = Arc<Mutex<Option<egui::Context>>>;

const MAX_LINE: usize = 32 * 1024 * 1024;
/// Bytes of request lines all connections hold at once (#1111): a line is counted as it is read
/// and until its reply is written, so eight clients can't make the app hold eight full lines.
const MAX_IN_FLIGHT: usize = 64 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 8;
const MAX_QUEUED_REQUESTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(60);
/// The longest a request's `timeoutMs` can make it wait: a client can raise the wait, never lift it.
const MAX_TIMEOUT: Duration = Duration::from_secs(600);
/// How long a new connection has to show the token. A client sends it with its first request, so a
/// connection that stays silent this long is no client of ours and gives its slot back. Shorter in
/// tests, so waiting it out holds no test thread for long.
#[cfg(not(test))]
const TOKEN_WAIT: Duration = Duration::from_secs(5);
#[cfg(test)]
const TOKEN_WAIT: Duration = Duration::from_millis(300);
/// How long the accepting thread waits after a failed accept. Accepting can keep failing, for
/// example while the process has no file descriptors left, and retrying at once would keep a
/// core busy until it recovers.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// Why a request's transport wait ended without a control reply.
#[derive(Debug, PartialEq, Eq)]
enum WaitFailure {
    Timeout,
    /// The UI side dropped its sender before replying (the app is closing).
    Disconnected,
    /// The UI started the request before the timeout and is still running it: it takes effect
    /// when it finishes, though nobody waits for its reply (#1673).
    StillRunning,
}

/// Wait for the UI's reply, and settle a timeout under the same gate the UI's final commit uses.
/// A commit that got the gate first has already queued its reply: consume that reply instead of
/// reporting a timeout. If the gate is still open, cancel it so the UI writes nothing.
fn wait_for_reply(rx: &std::sync::mpsc::Receiver<ControlReply>, gate: &RequestGate, timeout: Duration) -> Result<ControlReply, WaitFailure> {
    match rx.recv_timeout(timeout) {
        Ok(reply) => Ok(reply),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => after_timeout(rx, gate),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(WaitFailure::Disconnected),
    }
}

/// The timeout branch of [`wait_for_reply`]. Kept separate so it can be tested deterministically
/// against a gate whose commit already happened.
fn after_timeout(rx: &std::sync::mpsc::Receiver<ControlReply>, gate: &RequestGate) -> Result<ControlReply, WaitFailure> {
    match gate.cancel_if_open() {
        RequestState::Replied => rx.try_recv().map_err(|_| WaitFailure::Disconnected),
        // It may have finished just now: its reply is the truth then.
        RequestState::Running => rx.try_recv().map_err(|_| WaitFailure::StillRunning),
        RequestState::Open | RequestState::Cancelled => Err(WaitFailure::Timeout),
    }
}

/// How long to wait for the reply to request `v`: its `timeoutMs` (a whole number, at most
/// [`MAX_TIMEOUT`]), else `default` (#1696).
fn request_timeout(v: &Value, default: Duration) -> Duration {
    v.get("timeoutMs").and_then(Value::as_u64).map_or(default, |ms| Duration::from_millis(ms).min(MAX_TIMEOUT))
}

/// What a request that got no reply after `waited` is told. Only a request that needs a drawn frame
/// can be held up by the window being out of sight; any other was either never started (the app
/// was busy, so it was dropped and never applied) or is still running and will be applied (#1673).
fn timeout_message(failure: &WaitFailure, needs_frame: bool, waited: Duration) -> String {
    let secs = waited.as_secs_f64().ceil();
    match failure {
        WaitFailure::Disconnected => "the FigCraft window closed before answering".into(),
        WaitFailure::StillRunning => format!(
            "the app is still running this request after {secs} s: it will take effect when it finishes, but its reply is lost. Check the document before retrying"
        ),
        WaitFailure::Timeout if needs_frame => {
            "timed out waiting for the UI: screenshots and input need the FigCraft window on screen (is it minimised or covered?)".into()
        }
        WaitFailure::Timeout => {
            format!("timed out after {secs} s before the app started this request (it was busy, or its window isn't drawing): it was not applied")
        }
    }
}

/// Deferred requests for a hidden window must not make the UI's queue grow without a bound.
pub fn drain_queue(queue: &Queue, target: &mut Vec<ControlRequest>) {
    target.retain(|request| !request.is_cancelled());
    let mut queue = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    queue.retain(|request| !request.is_cancelled());
    let count = queue.len().min(MAX_QUEUED_REQUESTS.saturating_sub(target.len()));
    target.extend(queue.drain(..count));
}

/// Bind `port`, waiting up to `busy` for it while another process holds it: an app started again on
/// other graphics ([`crate::graphics`]) starts beside the one ending, which still holds it.
pub fn bind(port: u16, busy: Duration) -> std::io::Result<TcpListener> {
    let since = std::time::Instant::now();
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && since.elapsed() < busy => std::thread::sleep(Duration::from_millis(50)),
            bound => return bound,
        }
    }
}

/// A control server that is serving: [`Running::stop`] ends it.
pub struct Running {
    port: u16,
    stop: Arc<AtomicBool>,
    /// Set once the accepting thread has dropped the listener and closed every connection.
    ended: Arc<AtomicBool>,
    waiting: Waiting,
}

impl Running {
    /// The loopback port it listens on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Stop accepting and close every connection. Requests still queued are cancelled, so none runs
    /// after the stop (the UI drops cancelled requests); one the UI is running still finishes. The
    /// accepting thread is woken with a connection of its own, which it drops; not once its listener
    /// is gone, when another program may have the port.
    pub fn stop(&self) {
        let mut waiting = self.waiting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Closed under the same lock a connection takes to queue: a request either was noted
        // before (and is cancelled here) or finds the registry closed.
        waiting.closed = true;
        for gate in waiting.gates.drain(..) {
            gate.cancel_if_open();
        }
        drop(waiting);
        if !self.stop.swap(true, Ordering::SeqCst) && !self.ended.load(Ordering::SeqCst) {
            let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(500));
        }
    }

    /// Set once the listener is gone (tests).
    #[cfg(test)]
    pub fn ended(&self) -> Arc<AtomicBool> {
        self.ended.clone()
    }
}

/// Serve `listener` with `token` on a thread of its own. Only a connection whose first line
/// carries `token` gets its requests queued, each confined to `roots` when given (an agent's
/// folders; otherwise the app's own roots apply).
pub fn serve_listener(
    listener: TcpListener,
    token: String,
    roots: Option<Arc<Roots>>,
    queue: Queue,
    ctx: CtxSlot,
    events: Arc<EventLog>,
) -> std::io::Result<Running> {
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let ended = Arc::new(AtomicBool::new(false));
    let done = ended.clone();
    let waiting: Waiting = Arc::default();
    let queued = waiting.clone();
    std::thread::Builder::new().name("figcraft-control".into()).spawn(move || {
        let mut workers = Vec::new();
        let budget = Arc::new(AtomicUsize::new(0));
        let token: Arc<str> = token.into();
        for stream in accepted(listener.incoming(), || std::thread::sleep(ACCEPT_RETRY)) {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            let gates = Gates { token: &token, roots: roots.as_ref(), waiting: &queued };
            spawn_connection(stream, gates, queue.clone(), ctx.clone(), events.clone(), &budget, &mut workers, TIMEOUT);
        }
        drop(listener);
        for worker in workers {
            let _ = worker.stream.shutdown(Shutdown::Both);
        }
        done.store(true, Ordering::SeqCst);
    })?;
    Ok(Running { port, stop, ended, waiting })
}

/// The connections `incoming` accepts, calling `wait` after each failed accept.
fn accepted<T>(incoming: impl Iterator<Item = std::io::Result<T>>, mut wait: impl FnMut()) -> impl Iterator<Item = T> {
    incoming.filter_map(move |stream| stream.map_err(|_| wait()).ok())
}

/// Since when a connection has been waiting for its client (`None` while the UI runs one of its
/// requests).
type Idle = Arc<Mutex<Option<Instant>>>;

/// One connection's thread, a handle on its socket and since when it has been idle.
struct Worker {
    thread: std::thread::JoinHandle<()>,
    stream: TcpStream,
    idle: Idle,
}

/// What a listener asks of its connections: the token, the roots its requests run in, and where
/// it notes the requests still waiting for the UI.
struct Gates<'a> {
    token: &'a Arc<str>,
    roots: Option<&'a Arc<Roots>>,
    waiting: &'a Waiting,
}

fn spawn_connection(
    stream: TcpStream,
    gates: Gates,
    queue: Queue,
    ctx: CtxSlot,
    events: Arc<EventLog>,
    budget: &Arc<AtomicUsize>,
    workers: &mut Vec<Worker>,
    timeout: Duration,
) {
    workers.retain(|worker| !worker.thread.is_finished());
    if workers.len() >= MAX_CONNECTIONS {
        // A client keeping slots it doesn't use can't lock others out (#1110): the connection idle
        // longest (between requests or in `events.poll`; clients reconnect) gives its slot up. One
        // whose request the UI is running keeps it.
        let idle = |w: &Worker| *w.idle.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let longest = workers.iter().enumerate().filter_map(|(i, w)| Some((i, idle(w)?))).min_by_key(|(_, since)| *since);
        let Some((i, _)) = longest else { return };
        let _ = workers.swap_remove(i).stream.shutdown(Shutdown::Both);
    }
    let handle = match stream.try_clone() {
        Ok(handle) => handle,
        Err(error) => {
            log::warn!("control connection: can't keep a handle on the socket: {error}");
            return;
        }
    };
    let idle: Idle = Arc::new(Mutex::new(Some(Instant::now())));
    let (budget, mine, token, roots, waiting) = (budget.clone(), idle.clone(), gates.token.clone(), gates.roots.cloned(), gates.waiting.clone());
    match std::thread::Builder::new().name("figcraft-control-conn".into()).spawn(move || {
        let close = stream.try_clone();
        if let Err(error) = serve_with_events(stream, Some(&token), roots, Some(&waiting), queue, ctx, events, &budget, &mine, timeout) {
            log::debug!("control connection ended: {error}");
        }
        // The worker keeps a handle on the socket until the next connection reaps it: close it now,
        // so a connection that ended (a silent one at the token wait) ends for its client too.
        if let Ok(close) = close {
            let _ = close.shutdown(Shutdown::Both);
        }
    }) {
        Ok(thread) => workers.push(Worker { thread, stream: handle, idle }),
        Err(e) => log::error!("control connection thread: {e}"),
    }
}

/// Bytes of a line reserved from the shared budget, given back when dropped.
struct Held<'a> {
    budget: &'a AtomicUsize,
    bytes: usize,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.budget.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

/// What [`read_line_by`] read.
enum Line<'a> {
    End,
    /// A line, its newline included if it had one; longer than [`MAX_LINE`] when it was too long.
    Read(Held<'a>),
    /// The connections hold [`MAX_IN_FLIGHT`] bytes already.
    Busy,
}

/// [`read_line_by`] with no deadline (the tests).
#[cfg(test)]
fn read_line<'a>(reader: &mut impl BufRead, line: &mut Vec<u8>, budget: &'a AtomicUsize) -> std::io::Result<Line<'a>> {
    read_line_by(reader, line, budget, None)
}

/// Read a line of at most [`MAX_LINE`] bytes plus its newline into `line`, taking its bytes from
/// `budget` as they arrive. With a `deadline` (an instant, and the socket whose read timeout counts
/// down to it) it ends then however the line arrives: a client trickling bytes can't stretch it.
fn read_line_by<'a>(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    budget: &'a AtomicUsize,
    deadline: Option<(Instant, &TcpStream)>,
) -> std::io::Result<Line<'a>> {
    let mut held = Held { budget, bytes: 0 };
    loop {
        // Data already buffered is returned without a read; the timeout only bounds the next one.
        if let Some((at, socket)) = deadline {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the token wait ended"));
            }
            socket.set_read_timeout(Some(left))?;
        }
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(if line.is_empty() { Line::End } else { Line::Read(held) });
        }
        let room = MAX_LINE + 1 - line.len();
        let (take, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) if i < room => (i + 1, true),
            _ => (buf.len().min(room), false),
        };
        if budget.try_update(Ordering::SeqCst, Ordering::SeqCst, |used| used.checked_add(take).filter(|t| *t <= MAX_IN_FLIGHT)).is_err() {
            return Ok(Line::Busy);
        }
        held.bytes += take;
        line.extend_from_slice(&buf[..take]);
        reader.consume(take);
        if done || line.len() > MAX_LINE {
            return Ok(Line::Read(held));
        }
    }
}

/// Serve one control connection: read bounded JSON lines, reject oversized frames and a
/// full queue, queue one request, wait under its gate, and write one reply. Non-JSON input
/// answers with an error and closes the connection so HTTP body lines cannot become commands.
/// Serve a connection that has shown its token already, with a private event log (the tests; the
/// app shares its session's log).
#[cfg(test)]
fn serve(out: TcpStream, queue: Queue, ctx: CtxSlot, timeout: Duration) -> std::io::Result<()> {
    serve_with_events(out, None, None, None, queue, ctx, Arc::new(EventLog::default()), &AtomicUsize::new(0), &Mutex::new(None), timeout)
}

/// [`serve`] for a connection that must show `token` with its first line.
#[cfg(test)]
fn serve_with_token(out: TcpStream, token: &str, queue: Queue, ctx: CtxSlot, timeout: Duration) -> std::io::Result<()> {
    serve_with_events(out, Some(token), None, None, queue, ctx, Arc::new(EventLog::default()), &AtomicUsize::new(0), &Mutex::new(None), timeout)
}

/// `token`: what the first line must carry; `None` only for a connection the tests treat as
/// having shown it. `roots`: what every request is confined to. `waiting`: where queued requests'
/// gates are noted, for [`Running::stop`].
#[allow(clippy::too_many_arguments)]
fn serve_with_events(
    mut out: TcpStream,
    token: Option<&str>,
    roots: Option<Arc<Roots>>,
    waiting: Option<&Waiting>,
    queue: Queue,
    ctx: CtxSlot,
    events: Arc<EventLog>,
    budget: &AtomicUsize,
    idle: &Mutex<Option<Instant>>,
    timeout: Duration,
) -> std::io::Result<()> {
    let mut shown = token.is_none();
    // The token wait is one deadline for the whole first line, however it arrives.
    let token_by = Instant::now() + timeout.min(TOKEN_WAIT);
    out.set_read_timeout(Some(if shown { timeout } else { timeout.min(TOKEN_WAIT) }))?;
    out.set_write_timeout(Some(timeout))?;
    let mut reader = BufReader::new(out.try_clone()?);
    let set_idle = |since: Option<Instant>| *idle.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = since;
    loop {
        set_idle(Some(Instant::now()));
        // A new buffer each time: an idle connection keeps no large line's capacity.
        let mut line = Vec::new();
        let deadline = (!shown).then_some((token_by, &out));
        let _held = match read_line_by(&mut reader, &mut line, budget, deadline)? {
            Line::End => break,
            Line::Read(held) => held,
            Line::Busy => {
                let error = "the control server holds too many large requests: retry when they are answered";
                writeln!(out, "{}", json!({"id": null, "ok": false, "error": error}))?;
                break;
            }
        };
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.len() > MAX_LINE {
            writeln!(out, "{}", json!({"id": null, "ok": false, "error": "message too large"}))?;
            break;
        }
        let line = match std::str::from_utf8(&line) {
            Ok(line) => line,
            Err(error) => {
                log::debug!("control connection: closing on a line that is not UTF-8: {error}");
                break;
            }
        };
        if line.trim().is_empty() {
            // Blank lines can't hold a connection open past the token wait.
            if !shown {
                break;
            }
            continue;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(v) => {
                let id = v.get("id").cloned().unwrap_or(Value::Null);
                if !shown {
                    let carries =
                        v.get("token").and_then(Value::as_str).zip(token).is_some_and(|(given, want)| craft_control::auth::tokens_match(given, want));
                    if !carries {
                        // Nothing is queued before the token: refused, and the connection ends.
                        let error = "this FigCraft control channel needs its token: send `\"token\"` with the first request, read from the token file the app wrote (docs/control-protocol.md)";
                        writeln!(out, "{}", json!({"id": id, "ok": false, "error": error}))?;
                        break;
                    }
                    shown = true;
                    out.set_read_timeout(Some(timeout))?;
                }
                let method = v.get("method").and_then(Value::as_str).unwrap_or("").to_string();
                let params = v.get("params").cloned().unwrap_or(json!({}));
                // A poll waits on the shared log, not on a frame: it needs no UI thread and no
                // request slot, and it works while the window is minimised.
                if method == "events.poll" {
                    let reply = match event_poll(&events, &params) {
                        Ok(result) => json!({"id": id, "ok": true, "result": result}),
                        Err(error) => json!({"id": id, "ok": false, "error": error}),
                    };
                    writeln!(out, "{reply}")?;
                    continue;
                }
                let waits = request_timeout(&v, timeout);
                let ui = Ui { queue: &queue, ctx: &ctx, waiting };
                match ui.run(id, method, params, roots.clone(), waits, &|| set_idle(None)) {
                    Ran::Reply(reply) => reply,
                    Ran::Full(reply) => {
                        writeln!(out, "{reply}")?;
                        continue;
                    }
                    Ran::Stopped(reply) => {
                        writeln!(out, "{reply}")?;
                        break;
                    }
                }
            }
            Err(e) => {
                // A line that isn't JSON ends the connection: a web page can make the browser send
                // an HTTP request here, and its header lines must not let the JSON lines of its body
                // through as commands.
                writeln!(out, "{}", json!({"id": null, "ok": false, "error": format!("bad JSON: {e}")}))?;
                break;
            }
        };
        writeln!(out, "{reply}")?;
    }
    Ok(())
}

/// What became of a request handed to the UI ([`Ui::run`]): each carries the reply line.
enum Ran {
    /// The UI answered, or the wait for it ended.
    Reply(Value),
    /// The UI's queue is full: nothing was queued, and the client may send another.
    Full(Value),
    /// The server has stopped: nothing was queued, and the connection ends.
    Stopped(Value),
}

/// Where requests wait for the UI thread.
struct Ui<'a> {
    queue: &'a Queue,
    ctx: &'a CtxSlot,
    /// Where the request's gate is noted, for [`Running::stop`] (and [`Forwarding`]'s drop).
    waiting: Option<&'a Waiting>,
}

impl Ui<'_> {
    /// Queue one request for the UI, confined to `roots`, and wait up to `waits` for its reply;
    /// `busy` runs once it is queued.
    fn run(&self, id: Value, method: String, params: Value, roots: Option<Arc<Roots>>, waits: Duration, busy: &dyn Fn()) -> Ran {
        let (tx, rx) = std::sync::mpsc::channel();
        let gate = RequestGate::new();
        let mut pending = self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.retain(|request| !request.is_cancelled());
        if pending.len() >= MAX_QUEUED_REQUESTS {
            return Ran::Full(json!({"id": id, "ok": false, "error": "control request queue is full"}));
        }
        let needs_frame = matches!(method.as_str(), "ui.screenshot" | "ui.input");
        if let Some(waiting) = self.waiting {
            let mut waiting = waiting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if waiting.closed {
                return Ran::Stopped(json!({"id": id, "ok": false, "error": "the control server has stopped"}));
            }
            waiting.gates.retain(|g| g.state() == RequestState::Open);
            waiting.gates.push(gate.clone());
        }
        busy();
        pending.push(ControlRequest { id: id.clone(), method, params, reply: tx, state: gate.clone(), roots });
        drop(pending);
        if let Some(c) = self.ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
            c.request_repaint();
        }
        Ran::Reply(match wait_for_reply(&rx, &gate, waits) {
            Ok(r) => match r.result {
                Ok(res) => json!({"id": r.id, "ok": true, "result": res}),
                Err(e) => json!({"id": r.id, "ok": false, "error": e}),
            },
            Err(failure) => json!({"id": id, "ok": false, "error": timeout_message(&failure, needs_frame, waits)}),
        })
    }
}

/// A request of the agents channel: the framework's control server (`AgentLink`) signed its client
/// in with the challenge handshake and hands each request over with where its reply goes.
pub type AgentRequest = craft_automation::control::ControlRequest;

/// The agents channel's requests going to the UI ([`forward_agents`]). Dropping it does what
/// [`Running::stop`] does for `--control`: requests still queued are cancelled, so none runs after
/// the link stopped, and no new one is queued.
pub struct Forwarding {
    waiting: Waiting,
}

impl Drop for Forwarding {
    fn drop(&mut self) {
        let mut waiting = self.waiting.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        waiting.closed = true;
        for gate in waiting.gates.drain(..) {
            gate.cancel_if_open();
        }
    }
}

/// Serve the agents channel's `requests` the way `--control` serves its lines: each on a thread of
/// its own (the framework's server answers each connection in turn, at most eight at once), queued
/// for the UI confined to the folders `roots` gives when it arrives (`None`: the app's own), and
/// answered within the request's deadline; `events.poll` waits on the shared log, without the UI.
pub fn forward_agents(
    requests: std::sync::mpsc::Receiver<AgentRequest>,
    roots: impl Fn() -> Option<Arc<Roots>> + Send + Sync + 'static,
    queue: Queue,
    ctx: CtxSlot,
    events: Arc<EventLog>,
) -> std::io::Result<Forwarding> {
    let waiting: Waiting = Arc::default();
    let gates = waiting.clone();
    let roots = Arc::new(roots);
    std::thread::Builder::new().name("figcraft-agents".into()).spawn(move || {
        for request in requests {
            let (gates, roots, queue, ctx, events) = (gates.clone(), roots.clone(), queue.clone(), ctx.clone(), events.clone());
            let spawned = std::thread::Builder::new().name("figcraft-agents-request".into()).spawn(move || {
                // The server gave up on it while it was on its way: it must not run.
                if !request.dispatch.start() {
                    return;
                }
                let waits = request.deadline.map_or(TIMEOUT, |at| at.saturating_duration_since(Instant::now())).min(MAX_TIMEOUT);
                // Every request `figcraft-cli mcp` sends comes wrapped with its roots, `events.poll` too.
                let (params, within) = figcraft_engine::file_access::unwrap_within(request.params);
                let reply = if request.method == figcraft_engine::file_access::WITHIN_PROBE {
                    json!({"ok": true, "result": {"within": true}})
                } else {
                    // The roots this request runs under, resolved once: a request that names the
                    // roots its sender was given runs only while these lie inside them (rule 18),
                    // `events.poll` too, as the log reports on the window's documents.
                    let roots = roots();
                    match within.map(|within| figcraft_engine::file_access::lies_within(roots.as_deref(), &within)) {
                        Some(Err(error)) => json!({"ok": false, "error": error}),
                        _ if request.method == "events.poll" => match event_poll_scoped(&events, &params, roots.as_deref()) {
                            Ok(result) => json!({"ok": true, "result": result}),
                            Err(error) => json!({"ok": false, "error": error}),
                        },
                        _ => {
                            let ui = Ui { queue: &queue, ctx: &ctx, waiting: Some(&gates) };
                            match ui.run(Value::Null, request.method, params, roots, waits, &|| {}) {
                                Ran::Reply(reply) | Ran::Full(reply) | Ran::Stopped(reply) => reply,
                            }
                        }
                    }
                };
                // The client may have gone meanwhile: nobody to tell.
                let _ = request.reply.send(reply);
            });
            if let Err(e) = spawned {
                log::error!("agents request thread: {e}");
            }
        }
    })?;
    Ok(Forwarding { waiting })
}

/// `events.poll {after?, timeoutMs?, topics?, limit?}`: read the shared log, waiting up to 25 s.
fn event_poll(log: &EventLog, params: &Value) -> Result<Value, String> {
    event_poll_scoped(log, params, None)
}

fn event_poll_scoped(log: &EventLog, params: &Value, roots: Option<&Roots>) -> Result<Value, String> {
    let mut after = params.get("after").and_then(Value::as_u64).unwrap_or(0);
    let timeout = params.get("timeoutMs").and_then(Value::as_u64).unwrap_or(20_000).min(25_000);
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100).clamp(1, 1000) as usize;
    let topics = events::topics(params.get("topics"))?;
    let timeout = Duration::from_millis(timeout);
    let deadline = Instant::now() + timeout;
    let initial_latest = roots.map(|_| log.latest()).unwrap_or(0);
    let mut dropped = 0;
    let result = loop {
        let mut page = log.poll(after, &topics, limit, deadline.saturating_duration_since(Instant::now()));
        let Some(roots) = roots else { break page };
        dropped += page.dropped;
        page.dropped = dropped;
        if page.events.is_empty() {
            break page;
        }
        // Check paths outside the log lock. A page of hidden events must neither consume
        // the caller's limit nor wake a long poll before a readable event arrives. The file the
        // event's document came from is checked, not its path, which a link may lead elsewhere now.
        page.events.retain(|e| e.located.as_deref().is_some_and(|p| roots.check(p, Access::Read).is_ok()));
        if !page.events.is_empty() || (Instant::now() >= deadline && page.cursor >= initial_latest) {
            break page;
        }
        after = page.cursor;
    };
    serde_json::to_value(result).map_err(|e| format!("serialize events: {e}"))
}

#[cfg(test)]
#[path = "control_server_tests.rs"]
mod tests;
