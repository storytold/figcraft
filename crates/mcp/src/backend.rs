//! Where MCP tool calls end up: a control-channel method call, answered either by an in-process
//! engine session ([`crate::Headless`]) or by a running FigCraft app ([`Attached`]).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

/// Whether a failed call could have applied its request.
#[derive(Debug)]
pub enum CallFailure {
    Failed(String),
    OutcomeUnknown(String),
}

impl CallFailure {
    fn app_error(message: String) -> Self {
        // These control protocol replies describe a dispatched request that lost its result.
        let running = message.strip_prefix("the app is still running this request after ").and_then(|rest| {
            rest.strip_suffix(" s: it will take effect when it finishes, but its reply is lost. Check the document before retrying")
        });
        let legacy = message
            .strip_prefix("timeout: no reply in ")
            .and_then(|rest| rest.split_once("s — the command may still be running and may still apply,").map(|(seconds, _)| seconds));
        if running.or(legacy).is_some_and(|seconds| seconds.parse::<u64>().is_ok()) || message == "the FigCraft window closed before answering" {
            Self::OutcomeUnknown(message)
        } else {
            Self::Failed(message)
        }
    }

    fn message(self) -> String {
        match self {
            Self::Failed(message) | Self::OutcomeUnknown(message) => message,
        }
    }
}

/// Something that answers the FigCraft control-channel methods (`engine.execute`,
/// `engine.commands`, `document.inspect`, `node.get`, `ui.pointer`, `ui.key`, `ui.type`,
/// `ui.render`, `ui.screenshot`, `ui.inspect`). See `docs/control-protocol.md`.
pub trait Backend {
    /// Call one method. `Ok` carries the `result`, `Err` the error message.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;

    /// Documents to advertise during MCP discovery. A backend that can start a window must
    /// override this to inspect only an already available session.
    fn list_design_documents(&mut self) -> Result<Vec<crate::DesignDocument>, String> {
        crate::design_documents(self)
    }

    /// Call once, preserving whether the request might have taken effect.
    fn call_with_outcome(&mut self, method: &str, params: Value) -> Result<Value, CallFailure> {
        self.call(method, params).map_err(CallFailure::app_error)
    }

    /// [`Backend::call`], waiting at most `wait` for the answer. The default waits as `call` does:
    /// right for a backend that answers at once.
    fn call_within(&mut self, method: &str, params: Value, _wait: Duration) -> Result<Value, String> {
        self.call(method, params)
    }

    /// True when a real UI window is attached (`ui.screenshot` captures the window).
    fn has_ui(&self) -> bool;

    /// Short human description ("headless", "attached to 127.0.0.1:7979").
    fn describe(&self) -> String;

    /// Whether the automation roots a [`crate::Server`] is given apply to this backend's file
    /// access: true when it runs in this process (the roots confine the calling thread), false
    /// when another process does the work under its own policy (an attached app). A server given
    /// roots over a backend that can't apply them refuses every request instead of promising a
    /// confinement it doesn't have. A backend must opt in after establishing that
    /// the calling thread's roots actually govern its file operations.
    fn applies_roots(&self) -> bool {
        false
    }

    /// PNG bytes of the document: `ids` (in page coordinates, their union) or, when empty, the
    /// current page's content. The default goes through `ui.render`, the PNG coming back as data.
    fn render_png(&mut self, ids: &[u64], scale: f64) -> Result<Vec<u8>, String> {
        let mut params = json!({"scale": scale});
        if !ids.is_empty() {
            params["ids"] = json!(ids);
        } else {
            // `ui.render` without ids exports the selection; pass the page's children instead.
            let kids = page_children(self)?;
            if kids.is_empty() {
                return Err("the current page is empty: nothing to render".into());
            }
            params["ids"] = json!(kids);
        }
        decode_data(&self.call("ui.render", params)?)
    }

    /// PNG bytes of what the user sees: the app window when attached, the current viewport when
    /// headless.
    fn screenshot_png(&mut self) -> Result<Vec<u8>, String> {
        capture(self, json!({}))
    }

    /// PNG bytes of the attached app's window `window` (an id from `window.list`).
    fn window_png(&mut self, window: u64) -> Result<Vec<u8>, String> {
        capture(self, json!({"window": window}))
    }

    /// The folders files may be opened from and saved to (`agent_folders`): `{read_folder,
    /// write_folder, confined}`. The default asks the app (`agent.folders`), which answers for the
    /// folders this connection's requests are confined to.
    fn agent_folders(&mut self) -> Result<Value, String> {
        self.call("agent.folders", json!({}))
    }
}

/// A window capture, the PNG coming back as data (no file: an app confined to automation roots
/// writes none outside them).
fn capture<B: Backend + ?Sized>(b: &mut B, params: Value) -> Result<Vec<u8>, String> {
    decode_data(&b.call("ui.screenshot", params)?)
}

/// The ids of the current page's top-level layers.
pub fn page_children<B: Backend + ?Sized>(b: &mut B) -> Result<Vec<u64>, String> {
    let doc = b.call("document.inspect", json!({"depth": 1}))?;
    let current = doc.get("currentPage").cloned().unwrap_or(Value::Null);
    let pages = doc.get("pages").and_then(Value::as_array).cloned().unwrap_or_default();
    let page = pages.iter().find(|p| p.get("id") == Some(&current)).or_else(|| pages.first());
    Ok(page
        .and_then(|p| p.get("children"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|c| c.get("id").and_then(Value::as_u64)).collect())
        .unwrap_or_default())
}

/// Decode a `data` field (base64, optionally a data: URL) from an export result.
pub fn decode_data(v: &Value) -> Result<Vec<u8>, String> {
    let d = v.get("data").and_then(Value::as_str).ok_or("the export returned no data")?;
    let d = d.split_once(',').map(|(_, b)| b).unwrap_or(d);
    base64::engine::general_purpose::STANDARD.decode(d.trim()).map_err(|e| format!("bad base64 from the app: {e}"))
}

/// The longest reply line we read from the app (512 MiB). The app's window captures alone reach
/// 256 MiB as base64 (192 MiB PNGs); anything longer is refused without reading the rest.
const MAX_REPLY: usize = 512 * 1024 * 1024;

/// Recalculate the time left before every socket operation, including partial reads and writes.
struct ControlSocket {
    stream: TcpStream,
    deadline: Option<Instant>,
}

impl Read for ControlSocket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(deadline) = self.deadline {
            self.stream.set_read_timeout(Some(left(deadline)?))?;
        }
        self.stream.read(buf)
    }
}

impl Write for ControlSocket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(deadline) = self.deadline {
            self.stream.set_write_timeout(Some(left(deadline)?))?;
        }
        self.stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

/// A running FigCraft app, reached through a loopback control port: the one `figcraft --control
/// PORT` opened, where each request carries the app's control token ([`Attached::with_token`],
/// checked on a connection's first request), or the agents channel of the open window
/// ([`Attached::signed_in`]), where each connection signs in with the challenge handshake first.
pub struct Attached {
    addr: String,
    /// `addr` resolved by the first connection; reconnects reuse it, so no lookup outlasts a deadline.
    resolved: Vec<SocketAddr>,
    conn: Option<BufReader<ControlSocket>>,
    next_id: u64,
    /// [`MAX_REPLY`]; smaller in tests.
    max_reply: usize,
    /// How long the app is asked to wait for each request; `None`: its own 60 s.
    timeout: Option<Duration>,
    /// The app's control token, sent with every request (a reconnect starts a new connection).
    token: Option<String>,
    /// The agents channel's token: each new connection proves it holds it without sending it.
    challenge: Option<String>,
    /// The roots `figcraft-cli mcp` was given ([`Attached::within`]), sent with every request.
    within: Option<Value>,
}

impl Attached {
    /// Connect to `addr` (e.g. `127.0.0.1:7979`), failing fast when nothing is listening.
    pub fn connect(addr: &str) -> std::io::Result<Self> {
        let mut r = Self::unconnected(addr);
        r.reconnect(None)?;
        Ok(r)
    }

    fn unconnected(addr: &str) -> Self {
        Self {
            addr: addr.to_string(),
            resolved: Vec::new(),
            conn: None,
            next_id: 1,
            max_reply: MAX_REPLY,
            timeout: None,
            token: None,
            challenge: None,
            within: None,
        }
    }

    /// Connect to the open window's agents channel at `addr` and sign in with `token` (from the
    /// token file its connection file names) by the challenge handshake: the window proves it holds
    /// the token before anything derived from it is sent, and the token itself never crosses the
    /// wire. Every reconnect signs in again.
    pub fn signed_in(addr: &str, token: impl Into<String>) -> std::io::Result<Self> {
        let mut r = Self::unconnected(addr);
        r.challenge = Some(token.into());
        r.reconnect(None)?;
        Ok(r)
    }

    /// Ask the app to wait up to `timeout` for each request instead of its 60 s (it caps this; an
    /// app from before this ignores it and answers within its 60 s), and read its answers as long.
    pub fn with_timeout(mut self, timeout: Duration) -> std::io::Result<Self> {
        self.timeout = Some(timeout);
        self.reconnect(None)?;
        Ok(self)
    }

    /// Send `roots` with every request: the open window runs one only while the folders it confines
    /// it to lie inside them, checked with the roots it then runs under
    /// ([`figcraft_engine::file_access::lies_within`]).
    pub fn within(mut self, roots: &figcraft_engine::file_access::Roots) -> Self {
        self.within = Some(roots.to_json());
        self
    }

    /// Send `token`, the app's control token from the file it wrote, with every request.
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Connect to `127.0.0.1:port`.
    pub fn port(port: u16) -> std::io::Result<Self> {
        Self::connect(&format!("127.0.0.1:{port}"))
    }

    pub fn addr(&self) -> &str {
        &self.addr
    }

    /// How long a reply is read for: the app answers within its timeout; leave headroom.
    fn read_timeout(&self) -> Duration {
        self.timeout.unwrap_or(Duration::from_secs(60)).saturating_add(Duration::from_secs(30))
    }

    /// A new connection, signed in when the channel asks for it; all of it before `deadline`, if any.
    fn reconnect(&mut self, deadline: Option<Instant>) -> std::io::Result<()> {
        self.conn = None;
        let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, format!("cannot resolve {}", self.addr));
        if self.resolved.is_empty() {
            self.resolved = self.addr.to_socket_addrs()?.collect();
        }
        for sa in self.resolved.clone() {
            let connect_for = Duration::from_millis(800);
            match TcpStream::connect_timeout(&sa, deadline.map_or(Ok(connect_for), |d| left(d).map(|l| l.min(connect_for)))?) {
                Ok(s) => {
                    s.set_nodelay(true).ok();
                    s.set_read_timeout(Some(self.read_timeout()))?;
                    self.conn = Some(BufReader::new(ControlSocket { stream: s, deadline }));
                    if let Some(token) = self.challenge.clone() {
                        return self.sign_in(&token).inspect_err(|_| self.conn = None);
                    }
                    return Ok(());
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The challenge handshake on a new connection (see [`Attached::signed_in`]).
    fn sign_in(&mut self, token: &str) -> std::io::Result<()> {
        use craft_automation::security::{AUTH_METHOD, CHALLENGE_METHOD, ProofRole, generate_nonce, handshake_proof, proof_matches};
        let refused = |why: String| std::io::Error::new(std::io::ErrorKind::PermissionDenied, why);
        let ask = |r: &mut Self, method: &str, params: Value| -> std::io::Result<Value> {
            let reply = r.roundtrip(&json!({"id": 0, "method": method, "params": params}).to_string())?;
            serde_json::from_str(reply.trim())
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("bad reply from the app: {e}")))
        };
        let nonce = generate_nonce().map_err(|e| refused(e.to_string()))?;
        let challenge = ask(self, CHALLENGE_METHOD, json!({"clientNonce": nonce}))?;
        let result = &challenge["result"];
        let (server_nonce, server_proof) = (result["serverNonce"].as_str().unwrap_or(""), result["serverProof"].as_str().unwrap_or(""));
        if challenge["ok"] != json!(true) || !proof_matches(token, ProofRole::Server, &nonce, server_nonce, server_proof) {
            return Err(refused(format!(
                "what listens at {} could not prove it is the FigCraft window that wrote the token file; nothing was sent",
                self.addr
            )));
        }
        let proof = handshake_proof(token, ProofRole::Client, &nonce, server_nonce).map_err(|e| refused(e.to_string()))?;
        let signed = ask(self, AUTH_METHOD, json!({"proof": proof}))?;
        if signed["ok"] != json!(true) {
            let why = signed["error"].as_str().unwrap_or("no reason given");
            return Err(refused(format!("the FigCraft window at {} refused the sign-in: {why}", self.addr)));
        }
        Ok(())
    }

    /// The app already closed this connection (it drops ones idle past its socket timeout), or
    /// left bytes on it nobody asked for. Checked before a request is written, when replacing the
    /// connection can't repeat anything.
    fn stale(&mut self) -> bool {
        let Some(reader) = self.conn.as_mut() else { return false };
        let writer = &reader.get_ref().stream;
        if !reader.buffer().is_empty() || writer.set_nonblocking(true).is_err() {
            return true;
        }
        // Nothing to read on a healthy idle connection: the peek would block.
        let idle = matches!(writer.peek(&mut [0]), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock);
        writer.set_nonblocking(false).is_err() || !idle
    }

    fn roundtrip(&mut self, line: &str) -> std::io::Result<String> {
        let max_reply = self.max_reply;
        let Some(reader) = self.conn.as_mut() else {
            return Err(std::io::Error::new(std::io::ErrorKind::NotConnected, "not connected to the app"));
        };
        let writer = reader.get_mut();
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        let mut reply = Vec::new();
        if reader.take((max_reply + 1) as u64).read_until(b'\n', &mut reply)? == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "control channel closed"));
        }
        if reply.last() == Some(&b'\n') {
            reply.pop();
        }
        if reply.len() > max_reply {
            let mib = max_reply / (1024 * 1024);
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("reply larger than {mib} MiB")));
        }
        String::from_utf8(reply).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
}

/// The time left until `deadline`; an error once it passed (a socket refuses a zero timeout).
fn left(deadline: Instant) -> std::io::Result<Duration> {
    match deadline.checked_duration_since(Instant::now()) {
        Some(left) if !left.is_zero() => Ok(left),
        _ => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "no time left to wait for the app")),
    }
}

impl Backend for Attached {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call_with_outcome(method, params).map_err(CallFailure::message)
    }

    fn call_with_outcome(&mut self, method: &str, params: Value) -> Result<Value, CallFailure> {
        self.request(method, params, None)
    }

    fn call_within(&mut self, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
        self.request(method, params, Some(wait)).map_err(CallFailure::message)
    }

    fn has_ui(&self) -> bool {
        true
    }

    fn applies_roots(&self) -> bool {
        false
    }

    fn describe(&self) -> String {
        if self.challenge.is_some() {
            return format!("the open FigCraft window at {}", self.addr);
        }
        format!("attached to the FigCraft app at {}", self.addr)
    }
}

impl Attached {
    /// One request, its answer waited for `wait` at most (the app asked to wait as long), else as
    /// long as the connection does.
    fn request(&mut self, method: &str, params: Value, wait: Option<Duration>) -> Result<Value, CallFailure> {
        // Connecting, signing in and reading the answer all end by then.
        let deadline = wait.map(|w| Instant::now() + w);
        let id = self.next_id;
        self.next_id += 1;
        let params = match &self.within {
            Some(within) => figcraft_engine::file_access::wrap_within(params, within),
            None => params,
        };
        let mut line = json!({"id": id, "method": method, "params": params});
        if let Some(fields) = line.as_object_mut() {
            if let Some(t) = wait.or(self.timeout) {
                fields.insert("timeoutMs".into(), json!(u64::try_from(t.as_millis()).unwrap_or(u64::MAX)));
            }
            if let Some(token) = &self.token {
                fields.insert("token".into(), json!(token));
            }
        }
        let line = line.to_string();
        // The agents channel takes requests up to its limit; a longer one would only be refused.
        let limit = craft_automation::security::MAX_REQUEST_BYTES;
        if self.challenge.is_some() && line.len() >= limit {
            return Err(CallFailure::Failed(format!(
                "the request is {} bytes, more than the {} the open FigCraft window takes from agents (request was not sent): send less at a time, or put large images in a file in the agent folder and open it",
                line.len(),
                limit
            )));
        }
        if self.conn.is_none() || self.stale() {
            let how = if self.challenge.is_some() { "" } else { "; start it with `figcraft --control PORT`" };
            self.reconnect(deadline)
                .map_err(|e| CallFailure::Failed(format!("FigCraft app at {} is not reachable: {e} (request was not sent{how})", self.addr)))?;
        }
        if let Some(reader) = self.conn.as_mut() {
            reader.get_mut().deadline = deadline;
        }
        let read_timeout = self.read_timeout();
        let response = self.roundtrip(&line).and_then(|reply| {
            let value: Value = serde_json::from_str(reply.trim())?;
            // Without its result or error, a reply does not say how the request ended.
            let complete = match value["ok"].as_bool() {
                Some(true) => value.get("result").is_some(),
                Some(false) => value["error"].is_string(),
                None => false,
            };
            if !complete {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad reply from the app: no boolean ok with its result or error"));
            }
            Ok(value)
        });
        let value = response.map_err(|e| {
            self.conn = None;
            CallFailure::OutcomeUnknown(format!(
                "FigCraft control call `{method}` at {} failed: {e}; the operation may have completed. Inspect the document before retrying.",
                self.addr
            ))
        })?;
        if deadline.is_some()
            && let Some(reader) = self.conn.as_mut()
        {
            let socket = reader.get_mut();
            socket.deadline = None;
            if socket.stream.set_read_timeout(Some(read_timeout)).is_err() || socket.stream.set_write_timeout(None).is_err() {
                self.conn = None;
            }
        }
        if value["ok"] == true {
            Ok(value["result"].clone())
        } else {
            Err(CallFailure::app_error(value["error"].as_str().unwrap_or("unknown error").to_string()))
        }
    }
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod tests;
