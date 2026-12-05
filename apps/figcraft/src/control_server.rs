//! Localhost JSON-lines control server: each line `{"id", "method", "params"}` is queued for the UI
//! thread; the reply line `{"id", "ok", "result" | "error"}` is written when the frame handled it.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use figcraft_engine::events::{self, EventLog};
use figcraft_ui_egui::{ControlReply, ControlRequest, RequestGate, RequestState};
use serde_json::{Value, json};

type Queue = Arc<Mutex<Vec<ControlRequest>>>;
type CtxSlot = Arc<Mutex<Option<egui::Context>>>;

const MAX_LINE: usize = 32 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 8;
const MAX_QUEUED_REQUESTS: usize = 8;
const TIMEOUT: Duration = Duration::from_secs(60);
/// The longest a request's `timeoutMs` can make it wait: a client can raise the wait, never lift it.
const MAX_TIMEOUT: Duration = Duration::from_secs(600);
/// How long the accepting thread waits after a failed accept. Accepting can keep failing, for
/// example while the process has no file descriptors left, and retrying at once would keep a
/// core busy until it recovers.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
/// The longest [`ControlHandle::apply`] waits for the previous accepting thread to let go of its
/// socket, so binding the same port again does not fail with "address in use".
const STOP_WAIT: Duration = Duration::from_secs(2);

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

/// Shared handle to the local control server, used by the UI to inspect status and toggle/rebind.
#[derive(Clone, Default)]
pub struct ControlHandle {
    inner: Arc<ControlInner>,
}

#[derive(Default)]
struct ControlInner {
    listening_port: AtomicU16,
    /// Bumped by every [`ControlHandle::apply`]: a connection accepted under an older generation
    /// is revoked, so turning the server off or moving it to another port also ends the
    /// connections it had already accepted.
    generation: AtomicU64,
    /// The connections being served, so [`ControlHandle::apply`] can close them.
    connections: Mutex<Vec<Arc<Connection>>>,
    /// The thread accepting on the current listener; it owns the socket until it ends.
    accepting: Mutex<Option<std::thread::JoinHandle<()>>>,
    last_error: Mutex<Option<String>>,
    deps: Mutex<Option<(Queue, CtxSlot, Arc<EventLog>)>>,
}

impl ControlInner {
    fn connections(&self) -> MutexGuard<'_, Vec<Arc<Connection>>> {
        self.connections.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// End every connection accepted before the current generation: shut its socket, which wakes a
    /// read blocked on it, and cancel the request it queued if the UI has not started it yet. A
    /// connection whose request the UI already started (the `pref.mcp` that turned the server off
    /// or moved it, say) keeps its socket until its worker has written that reply and closes it.
    fn revoke_stale(&self) {
        let current = self.generation.load(Ordering::SeqCst);
        let stale: Vec<Arc<Connection>> = self.connections().iter().filter(|c| c.generation != current).cloned().collect();
        for connection in stale {
            let pending = connection.pending();
            let answering = pending.as_ref().is_some_and(|gate| matches!(gate.cancel_if_open(), RequestState::Running | RequestState::Replied));
            drop(pending);
            if !answering {
                let _ = connection.stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

/// One accepted connection, as the server sees it from outside its worker.
struct Connection {
    /// The server generation that accepted it.
    generation: u64,
    /// A handle on its socket, to shut it when the connection is revoked.
    stream: TcpStream,
    /// The request it has queued and is waiting on, if any. A request is queued while this lock is
    /// held and only after the generation was checked under it, so a revocation either sees the
    /// request here and cancels it, or the worker sees the revocation and queues nothing.
    pending: Mutex<Option<RequestGate>>,
}

impl Connection {
    fn pending(&self) -> MutexGuard<'_, Option<RequestGate>> {
        self.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A connection's registration with its server, for as long as its worker serves it.
struct Lease {
    inner: Arc<ControlInner>,
    connection: Arc<Connection>,
}

impl Lease {
    /// Register `stream`, accepted under `generation`: `None` once that generation has ended. The
    /// generation is checked while the registry is locked, so an [`ControlHandle::apply`] that
    /// bumps it either sees this connection when it revokes the stale ones or is seen here first.
    fn new(inner: Arc<ControlInner>, generation: u64, stream: &TcpStream) -> std::io::Result<Option<Self>> {
        let connection = Arc::new(Connection { generation, stream: stream.try_clone()?, pending: Mutex::new(None) });
        {
            let mut connections = inner.connections();
            if inner.generation.load(Ordering::SeqCst) != generation {
                return Ok(None);
            }
            connections.push(connection.clone());
        }
        Ok(Some(Self { inner, connection }))
    }

    fn revoked(&self) -> bool {
        self.inner.generation.load(Ordering::SeqCst) != self.connection.generation
    }

    /// Admit a request under `gate`: `None` once the connection is revoked. The guard must be held
    /// until the request is in the UI queue.
    fn admit(&self, gate: &RequestGate) -> Option<MutexGuard<'_, Option<RequestGate>>> {
        let mut pending = self.connection.pending();
        if self.revoked() {
            return None;
        }
        *pending = Some(gate.clone());
        Some(pending)
    }

    /// The UI has answered the request, or the wait for it ended: nothing is pending any more.
    fn settle(&self) {
        *self.connection.pending() = None;
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.inner.connections().retain(|c| !Arc::ptr_eq(c, &self.connection));
    }
}

impl ControlHandle {
    /// Create an unstarted `ControlHandle`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach the shared request queue, egui context slot, and session event log before starting.
    pub fn bind_deps(&self, queue: Queue, ctx: CtxSlot, events: Arc<EventLog>) {
        if let Ok(mut d) = self.inner.deps.lock() {
            *d = Some((queue, ctx, events));
        }
    }

    /// Return `(listening_port, active_connections, last_error)`.
    pub fn status(&self) -> (u16, usize, Option<String>) {
        let port = self.inner.listening_port.load(Ordering::Relaxed);
        let active = self.inner.connections().len();
        let err = self.inner.last_error.lock().ok().and_then(|e| e.clone());
        (port, active, err)
    }

    /// Start, rebind, or stop the localhost TCP control listener. The connections the previous
    /// listener accepted end here too: a client connected before the server was turned off or
    /// moved can't go on sending requests. A move to a port that can't be bound keeps the running
    /// server and its connections, and reports the error.
    pub fn apply(&self, enabled: bool, port: u16, busy: Duration) {
        let current = self.inner.listening_port.load(Ordering::SeqCst);
        let moved = if enabled && port != 0 && current != 0 && current != port {
            match bind(port, busy) {
                Ok(listener) => Some(listener),
                Err(e) => return self.bind_failed(port, &e),
            }
        } else {
            None
        };
        let old_port = self.inner.listening_port.swap(0, Ordering::SeqCst);
        let next_gen = self.inner.generation.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        self.inner.revoke_stale();
        if old_port != 0 {
            let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], old_port)), Duration::from_millis(50));
        }
        let old = self.inner.accepting.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some(old) = old {
            let since = std::time::Instant::now();
            while !old.is_finished() && since.elapsed() < STOP_WAIT {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if let Ok(mut err) = self.inner.last_error.lock() {
            *err = None;
        }
        if !enabled || port == 0 {
            return;
        }
        let Some((queue, ctx, events)) = self.inner.deps.lock().ok().and_then(|d| d.clone()) else {
            return;
        };
        let listener = match moved.map_or_else(|| bind(port, busy), Ok) {
            Ok(l) => l,
            Err(e) => return self.bind_failed(port, &e),
        };
        self.inner.listening_port.store(port, Ordering::SeqCst);
        eprintln!("FigCraft control server listening on 127.0.0.1:{port}");
        let inner = self.inner.clone();
        let spawned = std::thread::Builder::new().name("figcraft-control".into()).spawn(move || {
            let mut workers = Vec::new();
            for stream in accepted(listener.incoming(), || std::thread::sleep(ACCEPT_RETRY)) {
                let lease = match Lease::new(inner.clone(), next_gen, &stream) {
                    Ok(Some(lease)) => lease,
                    Ok(None) => break,
                    Err(e) => {
                        log::error!("control connection: {e}");
                        continue;
                    }
                };
                spawn_connection_tracked(stream, queue.clone(), ctx.clone(), events.clone(), Some(lease), &mut workers, TIMEOUT);
            }
        });
        match spawned {
            Ok(thread) => *self.inner.accepting.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(thread),
            Err(e) => {
                log::error!("control server thread: {e}");
                self.inner.listening_port.store(0, Ordering::SeqCst);
                if let Ok(mut err) = self.inner.last_error.lock() {
                    *err = Some(format!("can't start the server thread: {e}"));
                }
            }
        }
    }

    /// Report that `port` couldn't be bound.
    fn bind_failed(&self, port: u16, e: &std::io::Error) {
        let msg = format!("can't bind 127.0.0.1:{port}: {e}");
        log::error!("control server: {msg} (another app may own it; pick another port)");
        eprintln!("FigCraft control server failed to bind port {port}: {e}");
        if let Ok(mut err) = self.inner.last_error.lock() {
            *err = Some(msg);
        }
    }
}

/// The connections `incoming` accepts, calling `wait` after each failed accept.
fn accepted<T>(incoming: impl Iterator<Item = std::io::Result<T>>, mut wait: impl FnMut()) -> impl Iterator<Item = T> {
    incoming.filter_map(move |stream| stream.map_err(|_| wait()).ok())
}

#[cfg(test)]
fn spawn_connection(
    stream: TcpStream,
    queue: Queue,
    ctx: CtxSlot,
    events: Arc<EventLog>,
    workers: &mut Vec<std::thread::JoinHandle<()>>,
    timeout: Duration,
) {
    spawn_connection_tracked(stream, queue, ctx, events, None, workers, timeout);
}

/// Spawn a worker thread for an accepted control connection, registered with its server by `lease`
/// while it is served.
fn spawn_connection_tracked(
    stream: TcpStream,
    queue: Queue,
    ctx: CtxSlot,
    events: Arc<EventLog>,
    lease: Option<Lease>,
    workers: &mut Vec<std::thread::JoinHandle<()>>,
    timeout: Duration,
) {
    workers.retain(|worker| !worker.is_finished());
    if workers.len() >= MAX_CONNECTIONS {
        return;
    }
    match std::thread::Builder::new().name("figcraft-control-conn".into()).spawn(move || {
        let _ = serve_with_events(stream, queue, ctx, events, timeout, lease.as_ref());
    }) {
        Ok(worker) => workers.push(worker),
        Err(e) => log::error!("control connection thread: {e}"),
    }
}

/// Serve one control connection: read bounded JSON lines, reject oversized frames and a
/// full queue, queue one request, wait under its gate, and write one reply. Non-JSON input
/// answers with an error and closes the connection so HTTP body lines cannot become commands.
/// Serve a connection with a private event log (the tests; the app shares its session's log).
#[cfg(test)]
fn serve(out: TcpStream, queue: Queue, ctx: CtxSlot, timeout: Duration) -> std::io::Result<()> {
    serve_with_events(out, queue, ctx, Arc::new(EventLog::default()), timeout, None)
}

/// Message for a request sent on a connection the server has since revoked.
const REVOKED: &str = "the local control server was turned off or moved to another port: reconnect";

fn serve_with_events(
    mut out: TcpStream,
    queue: Queue,
    ctx: CtxSlot,
    events: Arc<EventLog>,
    timeout: Duration,
    lease: Option<&Lease>,
) -> std::io::Result<()> {
    out.set_read_timeout(Some(timeout))?;
    out.set_write_timeout(Some(timeout))?;
    let mut reader = BufReader::new(out.try_clone()?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut reader).take((MAX_LINE + 1) as u64).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.len() > MAX_LINE {
            writeln!(out, "{}", json!({"id": null, "ok": false, "error": "message too large"}))?;
            break;
        }
        let Ok(line) = std::str::from_utf8(&line) else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(v) => {
                let id = v.get("id").cloned().unwrap_or(Value::Null);
                if lease.is_some_and(Lease::revoked) {
                    let _ = writeln!(out, "{}", json!({"id": id, "ok": false, "error": REVOKED}));
                    break;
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
                let (tx, rx) = std::sync::mpsc::channel();
                let gate = RequestGate::new();
                // Checked again with the request: a revocation that lands now cancels it or stops it.
                let admitted = match lease.map(|l| l.admit(&gate)) {
                    Some(None) => {
                        let _ = writeln!(out, "{}", json!({"id": id, "ok": false, "error": REVOKED}));
                        break;
                    }
                    Some(Some(admitted)) => Some(admitted),
                    None => None,
                };
                let mut pending = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                pending.retain(|request| !request.is_cancelled());
                if pending.len() >= MAX_QUEUED_REQUESTS {
                    drop(pending);
                    writeln!(out, "{}", json!({"id": id, "ok": false, "error": "control request queue is full"}))?;
                    continue;
                }
                let needs_frame = matches!(method.as_str(), "ui.screenshot" | "ui.input");
                pending.push(ControlRequest { id: id.clone(), method, params, reply: tx, state: gate.clone() });
                drop(pending);
                drop(admitted);
                if let Some(c) = ctx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
                    c.request_repaint();
                }
                let answer = wait_for_reply(&rx, &gate, waits);
                if let Some(lease) = lease {
                    lease.settle();
                }
                match answer {
                    Ok(r) => match r.result {
                        Ok(res) => json!({"id": r.id, "ok": true, "result": res}),
                        Err(e) => json!({"id": r.id, "ok": false, "error": e}),
                    },
                    Err(failure) => json!({"id": id, "ok": false, "error": timeout_message(&failure, needs_frame, waits)}),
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
        // A request that revoked this connection (or ran while it was revoked) still got its reply.
        if lease.is_some_and(Lease::revoked) {
            break;
        }
    }
    Ok(())
}

/// `events.poll {after?, timeoutMs?, topics?, limit?}`: read the shared log, waiting up to 25 s.
fn event_poll(log: &EventLog, params: &Value) -> Result<Value, String> {
    let after = params.get("after").and_then(Value::as_u64).unwrap_or(0);
    let timeout = params.get("timeoutMs").and_then(Value::as_u64).unwrap_or(20_000).min(25_000);
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100).clamp(1, 1000) as usize;
    let topics = events::topics(params.get("topics"))?;
    let result = log.poll(after, &topics, limit, Duration::from_millis(timeout));
    serde_json::to_value(result).map_err(|e| format!("serialize events: {e}"))
}

#[cfg(test)]
#[path = "control_server_tests.rs"]
mod tests;
