//! FigCraft's tools for a command-line agent (Claude Code, Codex, OpenCode).
//!
//! Those programs run their own loop and reach tools over MCP. This serves the same tool set the
//! in-app loop uses ([`figcraft_mcp::Server`] over the [`Remote`](crate::bridge::Remote) bridge) on
//! a loopback HTTP endpoint for the length of the conversation: one JSON-RPC message per `POST`,
//! answered as `application/json` (MCP's Streamable HTTP transport without server-sent events).
//!
//! Only this app's child processes are meant to call it: it listens on 127.0.0.1 only, refuses a
//! request without the bearer token handed to the child, and refuses browser requests (an `Origin`
//! header, or a `Host` that is not loopback). Tool calls pass the same Ask/Auto gate as the in-app
//! loop, and report to the panel the same way.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde_json::{Value, json};

use crate::bridge::Remote;
use crate::session::ChatEvent;

/// The largest request body accepted (tool arguments are small; an image goes the other way).
const MAX_BODY: usize = 16 * 1024 * 1024;
/// The largest header block accepted.
const MAX_HEADERS: usize = 64 * 1024;

/// Where a tool call reports to the panel, and how much it may do without asking.
#[derive(Clone)]
pub struct Gate {
    /// 0: ask before file and network tools, 1: auto (shared with the panel's toggle).
    pub permission: Arc<AtomicU8>,
    /// The panel's event stream.
    pub sink: Arc<dyn Fn(ChatEvent) + Send + Sync>,
    /// Set by Stop: calls still arriving are refused.
    pub cancel: Arc<AtomicBool>,
    /// Set when a call changed the document, so the turn can end with a look at the canvas.
    pub edited: Arc<AtomicBool>,
    /// The skills `load_skill` answers from (a tool this endpoint adds to FigCraft's own).
    pub skills: crate::skills::SkillBook,
    /// Developer Mode (shared with the panel): only the read-only tools are listed and run
    /// ([`crate::readonly`]).
    pub read_only: Arc<AtomicBool>,
    /// The running turn started in Developer Mode: it stays read-only to its end, whatever the
    /// window does meanwhile.
    pub turn_read_only: Arc<AtomicBool>,
}

impl Gate {
    /// Developer Mode holds for this call: the turn started in it, or the window is in it now.
    fn reading_only(&self) -> bool {
        self.turn_read_only.load(Ordering::Relaxed) || self.read_only.load(Ordering::Relaxed)
    }
}

/// A running endpoint; dropping it stops the listener.
pub struct Endpoint {
    pub url: String,
    pub token: String,
    stop: Arc<AtomicBool>,
    port: u16,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the blocking accept so the thread sees the flag.
        let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(200));
    }
}

/// One JSON-RPC message on its way to the server thread, and where its answer goes.
type Job = (Value, Sender<Option<Value>>);

/// Start serving FigCraft's tools on a free loopback port.
pub fn start(remote: Remote, gate: Gate) -> std::io::Result<Endpoint> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = new_token().map_err(std::io::Error::other)?;
    let stop = Arc::new(AtomicBool::new(false));

    // The MCP server is not `Send` (its backend is a trait object), so it lives on one thread and
    // the connections hand it messages.
    let (jobs, inbox) = channel::<Job>();
    std::thread::Builder::new().name("figcraft-agent-mcp".into()).spawn(move || serve_jobs(remote, gate, inbox))?;

    let accept_stop = stop.clone();
    let accept_token = token.clone();
    std::thread::Builder::new().name("figcraft-agent-mcp-accept".into()).spawn(move || {
        for stream in listener.incoming() {
            if accept_stop.load(Ordering::Relaxed) {
                break;
            }
            let stream = match stream {
                Ok(s) => s,
                Err(e) => {
                    log::debug!("a connection to the MCP endpoint failed: {e}");
                    continue;
                }
            };
            let jobs = jobs.clone();
            let token = accept_token.clone();
            if let Err(e) = std::thread::Builder::new().name("figcraft-agent-mcp-conn".into()).spawn(move || connection(stream, &token, &jobs)) {
                log::warn!("can't start a connection thread: {e}");
            }
        }
    })?;
    Ok(Endpoint { url: format!("http://127.0.0.1:{port}/mcp"), token, stop, port })
}

fn serve_jobs(remote: Remote, gate: Gate, inbox: Receiver<Job>) {
    let mut own = remote.clone();
    let mut server = figcraft_mcp::Server::new(Box::new(remote));
    while let Ok((msg, reply)) = inbox.recv() {
        let answer = handle_gated(&mut server, &mut own, &gate, msg);
        let _ = reply.send(answer);
    }
}

/// Run one message, with `tools/call` going through the Ask/Auto gate and reported to the panel.
fn handle_gated(server: &mut figcraft_mcp::Server, own: &mut Remote, gate: &Gate, msg: Value) -> Option<Value> {
    match msg.get("method").and_then(Value::as_str) {
        Some("tools/call") => {}
        Some("tools/list") => {
            let mut answer = server.handle(msg)?;
            if let Some(tools) = answer.pointer_mut("/result/tools").and_then(Value::as_array_mut) {
                tools.push(crate::skills::tool_definition());
                tools.push(crate::brief::tool_definition());
                if gate.reading_only() {
                    *tools = crate::readonly::tool_definitions(tools);
                }
            }
            return Some(answer);
        }
        _ => return server.handle(msg),
    }
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let name = params.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let call_id = id.to_string();
    let refuse = |text: String| Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": true}}));

    (gate.sink)(ChatEvent::ToolStart { id: call_id.clone(), name: name.clone(), args: args.clone() });
    // A call that arrives after Stop runs nothing, FigCraft's own tools included.
    if gate.cancel.load(Ordering::Relaxed) {
        (gate.sink)(ChatEvent::ToolEnd { id: call_id, name: name.clone(), ok: false, title: name, text: "Stopped by the user".into() });
        return refuse("Not run: the user stopped the agent".into());
    }
    if gate.reading_only()
        && let Some(reason) = crate::readonly::refusal(&name, &args)
    {
        (gate.sink)(ChatEvent::ToolEnd {
            id: call_id,
            name: name.clone(),
            ok: false,
            title: crate::session::tool_title(&name, &args),
            text: crate::session::summarize(&reason),
        });
        return refuse(format!("Not run: {reason}"));
    }
    if name == crate::readonly::READ_TOOL || name == crate::readonly::OFFER_TOOL {
        let (result, offer) = if name == crate::readonly::OFFER_TOOL {
            crate::readonly::offer(own, &args)
        } else {
            (crate::readonly::read(own, &args), Default::default())
        };
        (gate.sink)(ChatEvent::ToolEnd {
            id: call_id,
            name: name.clone(),
            ok: !result.is_error,
            title: crate::session::tool_title(&name, &args),
            text: crate::session::summarize(result.first_text()),
        });
        if !offer.assets.is_empty() {
            (gate.sink)(ChatEvent::ExportOffer(offer));
        }
        if let Some((language, code)) = crate::readonly::shown_code(&name, &args, &result) {
            (gate.sink)(ChatEvent::Code { language, code });
        }
        return Some(json!({"jsonrpc": "2.0", "id": id, "result": result.to_value()}));
    }
    if name == crate::brief::TOOL_NAME {
        let (text, ok) = crate::brief::call(own, &args);
        if ok && (args.get("spec").is_some() || args.get("brief").is_some()) {
            gate.edited.store(true, Ordering::Relaxed);
        }
        (gate.sink)(ChatEvent::ToolEnd {
            id: call_id,
            name: name.clone(),
            ok,
            title: crate::session::tool_title(&name, &args),
            text: crate::session::summarize(&text),
        });
        return Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": !ok}}));
    }
    if name == crate::skills::TOOL_NAME {
        let (text, ok) = crate::skills::call(&gate.skills, &args);
        (gate.sink)(ChatEvent::ToolEnd {
            id: call_id,
            name: name.clone(),
            ok,
            title: crate::session::tool_title(&name, &args),
            text: crate::session::summarize(&text),
        });
        return Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": !ok}}));
    }
    if let Some(reason) = crate::session::approval(&name, &args)
        && gate.permission.load(Ordering::Relaxed) == 0
    {
        let (tx, rx) = channel();
        (gate.sink)(ChatEvent::Permission { id: call_id.clone(), name: name.clone(), args: args.clone(), reason: reason.clone(), reply: tx });
        let allowed = rx.recv_timeout(Duration::from_secs(600)).unwrap_or_else(|e| {
            log::warn!("no answer to the permission request: {e}");
            false
        });
        if !allowed {
            (gate.sink)(ChatEvent::ToolEnd { id: call_id, name: name.clone(), ok: false, title: name, text: "Denied by the user".into() });
            return refuse(format!("Not run: the user denied this action ({reason})"));
        }
        // Stop may have come while the Allow was waiting.
        if gate.cancel.load(Ordering::Relaxed) {
            (gate.sink)(ChatEvent::ToolEnd { id: call_id, name: name.clone(), ok: false, title: name, text: "Stopped by the user".into() });
            return refuse("Not run: the user stopped the agent".into());
        }
    }
    let answer = server.handle(msg);
    let result = answer.as_ref().and_then(|a| a.get("result"));
    let ok = result.is_some_and(|r| !r.get("isError").and_then(Value::as_bool).unwrap_or(false));
    if ok && crate::session::mutating(&name, &args) {
        gate.edited.store(true, Ordering::Relaxed);
    }
    let text = result
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
        .and_then(|c| c.iter().find_map(|b| b.get("text").and_then(Value::as_str)))
        .map(str::to_string)
        .or_else(|| answer.as_ref().and_then(|a| a.pointer("/error/message")).and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    (gate.sink)(ChatEvent::ToolEnd {
        id: call_id,
        name: name.clone(),
        ok,
        title: crate::session::tool_title(&name, &args),
        text: crate::session::summarize(&text),
    });
    answer
}

/// Serve one keep-alive connection until it closes or sends something unreadable.
fn connection(stream: TcpStream, token: &str, jobs: &Sender<Job>) {
    if let Err(e) = stream.set_read_timeout(Some(Duration::from_secs(900))) {
        log::warn!("can't set the read timeout: {e}");
    }
    let mut out = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            log::warn!("can't clone the connection: {e}");
            return;
        }
    };
    let mut reader = BufReader::new(stream);
    loop {
        let request = match read_request(&mut reader) {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(status) => {
                if let Err(e) = write_response(&mut out, &Response::status(status)) {
                    log::warn!("can't answer an unreadable request: {e}");
                }
                return;
            }
        };
        let close = request.header("connection").is_some_and(|v| v.eq_ignore_ascii_case("close"));
        let response = respond(&request, token, &mut |msg| {
            let (tx, rx) = channel();
            if jobs.send((msg, tx)).is_err() {
                return None;
            }
            match rx.recv() {
                Ok(reply) => reply,
                Err(e) => {
                    log::warn!("the agent dropped a request: {e}");
                    None
                }
            }
        });
        if write_response(&mut out, &response).is_err() || close {
            return;
        }
    }
}

/// One HTTP request as read off the socket.
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    fn status(status: u16) -> Self {
        Self { status, body: Vec::new() }
    }
}

/// Answer one request: the checks, then the JSON-RPC message (or batch) through `forward`.
pub fn respond(req: &Request, token: &str, forward: &mut dyn FnMut(Value) -> Option<Value>) -> Response {
    if req.header("origin").is_some() {
        return Response::status(403);
    }
    let host = req.header("host").unwrap_or("");
    let host_name = host.rsplit_once(':').map_or(host, |(h, _)| h);
    if !matches!(host_name, "127.0.0.1" | "localhost" | "[::1]") {
        return Response::status(403);
    }
    let authorized = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|t| same(t.trim(), token));
    if !authorized {
        return Response::status(401);
    }
    if req.path.split('?').next() != Some("/mcp") {
        return Response::status(404);
    }
    match req.method.as_str() {
        "POST" => {}
        // No server-initiated stream and no sessions to end.
        _ => return Response::status(405),
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&req.body) else {
        let body = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}});
        return Response { status: 400, body: body.to_string().into_bytes() };
    };
    let answer = match msg {
        Value::Array(batch) => {
            let answers: Vec<Value> = batch.into_iter().filter_map(&mut *forward).collect();
            if answers.is_empty() { None } else { Some(Value::Array(answers)) }
        }
        one => forward(one),
    };
    match answer {
        Some(a) => Response { status: 200, body: a.to_string().into_bytes() },
        // A notification or a client's response: accepted, nothing to say.
        None => Response::status(202),
    }
}

/// Compare without stopping at the first different byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Read one request; `Ok(None)` when the peer closed the connection between requests, `Err` with
/// the status to answer for a request this server will not read.
fn read_request(reader: &mut impl BufRead) -> Result<Option<Request>, u16> {
    let line = match read_line_limited(reader, MAX_HEADERS) {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(None),
        Err(LineError::TooLong) => return Err(431),
        Err(LineError::Io) => return Ok(None),
    };
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else { return Err(400) };
    let (method, path) = (method.to_string(), path.to_string());
    let mut headers = Vec::new();
    let mut size = line.len();
    loop {
        let h = match read_line_limited(reader, MAX_HEADERS.saturating_sub(size)) {
            Ok(Some(h)) => h,
            Ok(None) | Err(LineError::Io) => return Err(400),
            Err(LineError::TooLong) => return Err(431),
        };
        size += h.len();
        if size > MAX_HEADERS {
            return Err(431);
        }
        let h = h.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let req = Request { method, path, headers, body: Vec::new() };
    if req.header("transfer-encoding").is_some() {
        return Err(411);
    }
    let length = match req.header("content-length") {
        Some(v) => v.parse::<usize>().map_err(|_| 400u16)?,
        None => 0,
    };
    if length > MAX_BODY {
        return Err(413);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(|_| 400u16)?;
    Ok(Some(Request { body, ..req }))
}

enum LineError {
    TooLong,
    Io,
}

/// One line of at most `limit` bytes, read without keeping more than that; `None` at the end.
fn read_line_limited(reader: &mut impl BufRead, limit: usize) -> Result<Option<String>, LineError> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    let read = reader.by_ref().take(limit as u64 + 1).read_until(b'\n', &mut bytes).map_err(|_| LineError::Io)?;
    if read == 0 {
        return Ok(None);
    }
    if bytes.len() > limit {
        return Err(LineError::TooLong);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn write_response(out: &mut impl Write, r: &Response) -> std::io::Result<()> {
    let reason = match r.status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\n", r.status, r.body.len());
    if !r.body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    if r.status == 405 {
        head.push_str("Allow: POST\r\n");
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(&r.body)?;
    out.flush()
}

/// 128 random bits as hex, from the operating system's secure random number generator.
fn new_token() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("no secure random numbers: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(headers: &[(&str, &str)], body: &str) -> Request {
        Request {
            method: "POST".into(),
            path: "/mcp".into(),
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn echo(msg: Value) -> Option<Value> {
        msg.get("id").map(|id| json!({"jsonrpc": "2.0", "id": id, "result": {}}))
    }

    #[test]
    fn only_the_child_with_the_token_reaches_the_tools() {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let ok = respond(&request(&[("Host", "127.0.0.1:5"), ("Authorization", "Bearer secret")], body), "secret", &mut echo);
        assert_eq!(ok.status, 200);
        let none = respond(&request(&[("Host", "127.0.0.1:5")], body), "secret", &mut echo);
        assert_eq!(none.status, 401);
        let wrong = respond(&request(&[("Host", "127.0.0.1:5"), ("Authorization", "Bearer secreT")], body), "secret", &mut echo);
        assert_eq!(wrong.status, 401);
        let browser = respond(
            &request(&[("Host", "127.0.0.1:5"), ("Origin", "https://x.test"), ("Authorization", "Bearer secret")], body),
            "secret",
            &mut echo,
        );
        assert_eq!(browser.status, 403, "a page in a browser is refused even with the token");
        let rebound = respond(&request(&[("Host", "evil.test:5"), ("Authorization", "Bearer secret")], body), "secret", &mut echo);
        assert_eq!(rebound.status, 403, "a rebound host name is refused");
    }

    #[test]
    fn a_notification_is_accepted_without_a_body() {
        let r = respond(
            &request(&[("Host", "localhost:1"), ("Authorization", "Bearer t")], r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            "t",
            &mut echo,
        );
        assert_eq!(r.status, 202);
        assert!(r.body.is_empty());
    }

    #[test]
    fn a_request_is_read_with_its_body_and_the_next_one_waits() {
        let raw = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}POST";
        let mut reader = BufReader::new(raw.as_bytes());
        let r = read_request(&mut reader).ok().flatten().expect("a request");
        assert_eq!(r.body, b"{}");
        assert!(read_request(&mut reader).is_err(), "a cut-off request is refused, not waited on forever");
    }

    #[test]
    fn an_endless_header_is_refused_before_it_is_all_read() {
        let raw = format!("POST /mcp HTTP/1.1\r\nX-Long: {}", "a".repeat(MAX_HEADERS * 2));
        let mut reader = BufReader::new(raw.as_bytes());
        assert_eq!(read_request(&mut reader).err(), Some(431));
    }

    fn gate(live: bool, turn: bool) -> Gate {
        Gate {
            permission: Arc::new(AtomicU8::new(1)),
            sink: Arc::new(|_| {}),
            cancel: Arc::new(AtomicBool::new(false)),
            edited: Arc::new(AtomicBool::new(false)),
            skills: Arc::new(std::sync::RwLock::new(Vec::new())),
            read_only: Arc::new(AtomicBool::new(live)),
            turn_read_only: Arc::new(AtomicBool::new(turn)),
        }
    }

    #[test]
    fn a_command_line_turn_reads_only_when_it_started_in_developer_mode_or_the_window_is_in_it() {
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        drop(bridge);
        let mut own = remote.clone();
        let mut server = figcraft_mcp::Server::new(Box::new(remote));
        let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let create = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "create_node", "arguments": {"type": "frame"}}});
        let names = |answer: Option<Value>| -> Vec<String> {
            answer
                .and_then(|a| a.pointer("/result/tools").and_then(Value::as_array).cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        };
        // Started in Developer Mode and the window left it since; or entered it during the turn.
        for (live, turn) in [(false, true), (true, false)] {
            let g = gate(live, turn);
            let tools = names(handle_gated(&mut server, &mut own, &g, list.clone()));
            assert!(tools.iter().any(|t| t == crate::readonly::READ_TOOL) && !tools.iter().any(|t| t == "create_node"), "{live} {turn}: {tools:?}");
            let answer = handle_gated(&mut server, &mut own, &g, create.clone()).unwrap_or_default();
            assert_eq!(answer.pointer("/result/isError"), Some(&json!(true)), "{answer}");
            assert!(answer.to_string().contains("Developer Mode only inspects"), "{answer}");
        }
        let tools = names(handle_gated(&mut server, &mut own, &gate(false, false), list));
        assert!(tools.iter().any(|t| t == "create_node"), "outside it every tool is listed: {tools:?}");
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(new_token(), new_token());
        assert_eq!(new_token().map(|t| t.len()), Ok(32));
    }
}
