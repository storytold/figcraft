//! Requests to a server outside a live session, each on a connection of its own answered in
//! order: managing its files with the server's key ([`Manage`], [`request`]; the app publishes
//! through it, and the server's command line uses it to reach a running server), and using a
//! file's team library with one of the file's share links ([`OpenLibrary`], [`library`]), and its
//! plugin directory ([`OpenPlugins`], [`plugins`]: anyone browses, the key publishes).

use std::time::Duration;

use figcraft_collab::message::{
    self, Admin, AdminReply, ClientMsg, HostInfo, LibraryReply, LibraryReq, Manage, OpenHosting, OpenLibrary, OpenPlugins, PROTOCOL, PluginReply,
    PluginReq, ServerMsg, ServerReads,
};
use figcraft_engine::live::Shared;
use tungstenite::{Bytes, Message, WebSocket};

use crate::invite::{Endpoint, Invite, Lookup};
use crate::join::ask;
use crate::net::{Duplex, NetLimits, config, open};
pub(crate) use crate::requests::REFUSED;
use crate::requests::{
    code_requests, comment_request, directory_error, expiry_error, hosting_error, link_requests, made_comment, made_links, shared,
};

type Ws = WebSocket<Duplex>;

/// Send `requests` to the server at `server` with its `key`; the replies, in order. Fails when the
/// server can't be reached, refuses the key or closes the connection (a request it can't do is a
/// [`AdminReply::Failed`] reply, not an error). Never echoes the key.
pub fn request(server: &Endpoint, key: &str, requests: Vec<Admin>, limits: &NetLimits, timeout: Duration) -> Result<Vec<AdminReply>, String> {
    request_capable(server, key, |_| Ok(requests), limits, timeout).map(|(replies, _)| replies)
}

/// Like [`request`], but the requests are built only once the server let this connection in —
/// with what it reads beyond the protocol (layer tokens: its `ReadyGuid` answer, or
/// `ReadyWith` naming them and repeats, instead of plain `Ready`, which an older server sends):
/// a publish upload can then carry those exactly when the server that receives it can decode
/// them. Returns the replies and that capability.
pub fn request_capable(
    server: &Endpoint,
    key: &str,
    make_requests: impl FnOnce(ServerReads) -> Result<Vec<Admin>, String>,
    limits: &NetLimits,
    timeout: Duration,
) -> Result<(Vec<AdminReply>, ServerReads), String> {
    let admin = |m: ServerMsg| match m {
        ServerMsg::Admin(r) => Some(r.read()),
        _ => None,
    };
    let manage = Manage { protocol: PROTOCOL, key: key.to_string(), client_version: message::client_version() };
    let mut ws = connect(server, limits, timeout)?;
    send(&mut ws, &ClientMsg::Manage(manage))?;
    // Read the ready answer raw (before `read()` folds ReadyGuid and ReadyWith into Ready) to
    // learn what this server reads.
    let reads = match reply(&mut ws, limits, |m| match m {
        ServerMsg::Admin(r) => Some(*r),
        _ => None,
    })? {
        AdminReply::Ready => ServerReads::default(),
        AdminReply::ReadyGuid => ServerReads { node_guid: true, repeat: false },
        AdminReply::ReadyWith(words) => ServerReads::of(&words),
        other => return Err(format!("the server answered {other:?} instead of letting this connection manage files")),
    };
    let requests = make_requests(reads)?;
    let mut replies = Vec::with_capacity(requests.len());
    for r in requests {
        send(&mut ws, &ClientMsg::Admin(r))?;
        replies.push(reply(&mut ws, limits, admin)?);
    }
    close(ws);
    Ok((replies, reads))
}

/// Ask the server at `server` about its hosting, with a file's owner token when `file` and `owner`
/// aren't empty; what it says, and its replies to `requests` (publishing without the key, managing
/// that file), in order. Fails when the server can't be reached or refuses (a wrong owner token, a
/// blocked address); a server older than open hosting can't read the request, and is reported as
/// taking files only with its key. Never echoes the token.
pub fn hosting(
    server: &Endpoint,
    file: &str,
    owner: &str,
    requests: Vec<Admin>,
    limits: &NetLimits,
    timeout: Duration,
) -> Result<(HostInfo, Vec<AdminReply>), String> {
    hosting_capable(server, file, owner, |_| Ok(requests), limits, timeout).map(|(info, replies, _)| (info, replies))
}

/// Like [`hosting`], but the requests are built only once the server's hosting answer is known —
/// with what it reads beyond the protocol (its `HostingGuid` or `HostingWith` answer instead of
/// plain `Hosting`, which an older server also sends): a publish upload can then carry those
/// exactly when the server that receives it can decode them. Returns the hosting info, the
/// replies, and that capability.
pub(crate) fn hosting_capable(
    server: &Endpoint,
    file: &str,
    owner: &str,
    make_requests: impl FnOnce(ServerReads) -> Result<Vec<Admin>, String>,
    limits: &NetLimits,
    timeout: Duration,
) -> Result<(HostInfo, Vec<AdminReply>, ServerReads), String> {
    let admin = |m: ServerMsg| match m {
        ServerMsg::Admin(r) => Some(r.read()),
        _ => None,
    };
    let open = OpenHosting { protocol: PROTOCOL, client_version: message::client_version(), file: file.to_string(), owner: owner.to_string() };
    let mut ws = connect(server, limits, timeout)?;
    send(&mut ws, &ClientMsg::OpenHosting(open))?;
    let (info, reads) = reply(&mut ws, limits, |m| match m {
        ServerMsg::Hosting(i) => Some((*i, ServerReads::default())),
        ServerMsg::HostingGuid(i) => Some((*i, ServerReads { node_guid: true, repeat: false })),
        ServerMsg::HostingWith(i, words) => Some((*i, ServerReads::of(&words))),
        _ => None,
    })
    .map_err(|e| hosting_error(server, e))?;
    let requests = make_requests(reads)?;
    let mut replies = Vec::with_capacity(requests.len());
    for r in requests {
        if matches!(&r, Admin::Publish { .. }) {
            let size = send_publish(&mut ws, r, info.max_file_mb)?;
            replies.push(reply(&mut ws, limits, admin).map_err(|e| publish_error(&e, size, info.max_file_mb))?);
        } else {
            send(&mut ws, &ClientMsg::Admin(r))?;
            replies.push(reply(&mut ws, limits, admin)?);
        }
    }
    close(ws);
    Ok((info, replies, reads))
}

/// Ask `invite`'s server what `lookup` stands for: which file a join code opens, or the team link
/// of `invite.file`; the file's id and the link's token. Fails with the server's own words when it
/// knows no such code or keeps no such file on its team list (or the address tried too many: the
/// error starts with [`REFUSED`]); a server older than join codes (or team lists) can't read the
/// question ("couldn't be read").
pub fn resolve(invite: &Invite, lookup: &Lookup, limits: &NetLimits, timeout: Duration) -> Result<(String, String), String> {
    let ask = ask(invite, lookup);
    let mut ws = connect(&invite.server, limits, timeout)?;
    send(&mut ws, &ask)?;
    let answer = reply(&mut ws, limits, |m| match m {
        ServerMsg::Resolved { file, token } => Some((file, token)),
        _ => None,
    })?;
    close(ws);
    Ok(answer)
}

/// Change who else gets into `file`, as whoever manages it (with the server's `key`, else with the
/// file's `owner` token): revoke the links with the ids in `revoke` (whoever joined with them is
/// disconnected, and their join codes stop working; one already gone is fine), then, to `create`,
/// make a new edit link, a new view link and a new comment link and ask for their join codes: what
/// others join with. A server older than join codes makes the links without codes, and one older
/// than comment links makes no comment link. The new links stop opening at `expires` (`None`:
/// never), which a server older than link expiry refuses.
pub fn share(
    server: &Endpoint,
    key: Option<&str>,
    file: &str,
    owner: &str,
    revoke: &[String],
    create: bool,
    expires: Option<u64>,
    limits: &NetLimits,
    timeout: Duration,
) -> Result<Option<Shared>, String> {
    let ask = |requests: Vec<Admin>| match key {
        Some(key) => request(server, key, requests, limits, timeout),
        None => hosting(server, file, owner, requests, limits, timeout).map(|(_, replies)| replies),
    };
    let made = ask(link_requests(file, revoke, create, expires)).map_err(|e| expiry_error(expires, e))?;
    let Some(mut links) = made_links(made, create)? else { return Ok(None) };
    // The comment link on a connection of its own: a server from before comment links can't read
    // the request and closes it (the file is shared without one then).
    let comment = ask(comment_request(file, expires)).map_err(|e| log::info!("live session: no comment link from {}: {e}", server.display()));
    links.comment = made_comment(comment.unwrap_or_default());
    // Their codes, on a connection of its own: a server from before join codes can't read the
    // request and closes it (the links are shared without codes then).
    let codes =
        ask(code_requests(file, &links)).map_err(|e| log::info!("live session: no join codes from {}: {e}", server.display())).unwrap_or_default();
    Ok(Some(shared(server, file, links, codes)))
}

/// Send one library request about the file behind share link `link` (or a file of a server's team
/// list: the server is asked for its link first); the reply. Fails when the link isn't one, the
/// server can't be reached or refuses the link (a request it can't do is a
/// [`LibraryReply::Failed`] reply). Never echoes the link.
pub fn library(link: &str, req: LibraryReq, limits: &NetLimits, timeout: Duration) -> Result<LibraryReply, String> {
    let lib = |m: ServerMsg| match m {
        ServerMsg::Library(r) => Some(*r),
        _ => None,
    };
    let (mut invite, team) = Invite::parse_library(link)?;
    if team {
        let (file, token) = resolve(&invite, &Lookup::Team, limits, timeout)?;
        invite = invite.with_team_token(&file, token)?;
    }
    let open = OpenLibrary { protocol: PROTOCOL, file: invite.file, token: invite.token, client_version: message::client_version() };
    let mut ws = connect(&invite.server, limits, timeout)?;
    send(&mut ws, &ClientMsg::OpenLibrary(open))?;
    let req = match reply(&mut ws, limits, lib)? {
        LibraryReply::Ready { .. } => req.without_variants(),
        LibraryReply::ReadyWithVariants { .. } => req,
        other => return Err(format!("the server answered {other:?} instead of opening the library")),
    };
    send(&mut ws, &ClientMsg::Library(req))?;
    let r = reply(&mut ws, limits, lib)?;
    close(ws);
    Ok(r)
}

/// Send one request to the plugin directory of the server at `server`, with its `key` (empty: only
/// browsing); the reply. Fails when the server can't be reached, refuses the key or has no
/// directory (an older server); a request it can't do is a [`PluginReply::Failed`] reply. Never
/// echoes the key.
pub fn plugins(server: &Endpoint, key: &str, req: PluginReq, limits: &NetLimits, timeout: Duration) -> Result<PluginReply, String> {
    let pick = |m: ServerMsg| match m {
        ServerMsg::Plugins(r) => Some(*r),
        _ => None,
    };
    let client_version = format!(
        "{} {} {} {} {}",
        env!("CARGO_PKG_VERSION"),
        message::PLUGIN_HOSTS,
        message::PLUGIN_TEAM_LIBRARIES,
        message::PLUGIN_RATINGS,
        message::PLUGIN_INSTALLS
    );
    let open = OpenPlugins { protocol: PROTOCOL, key: key.to_string(), client_version };
    let mut ws = connect(server, limits, timeout)?;
    send(&mut ws, &ClientMsg::OpenPlugins(open))?;
    let lists = match reply(&mut ws, limits, pick) {
        Ok(r) => match r.lists() {
            Some(lists) => lists,
            None => return Err(format!("the server answered {r:?} instead of opening its plugin directory")),
        },
        // An older server can't read the request at all.
        Err(e) => return Err(directory_error(server, e)),
    };
    // A plugin that reads from the web or enables team libraries isn't published where those
    // couldn't be shown, and an older server can't read a rating.
    if let Some(why) = req.unshown_by(lists) {
        close(ws);
        return Ok(PluginReply::Failed { reason: why.into() });
    }
    send(&mut ws, &ClientMsg::Plugins(req))?;
    let mut r = reply(&mut ws, limits, pick)?;
    // A bundle from a server that counts installs: say it arrived in full, which counts it, and
    // take the count the server then gives. The download is done either way, so a failure here
    // leaves the count the bundle came with.
    if let PluginReply::BundleWithInstalls { entry, installs, .. } = &mut r
        && send(&mut ws, &ClientMsg::Plugins(PluginReq::Received { id: entry.id.clone() })).is_ok()
        && let Ok(PluginReply::Noted { installs: Some(n) }) = reply(&mut ws, limits, pick)
    {
        *installs = n;
    }
    close(ws);
    Ok(r.plain())
}

/// A WebSocket to `server` that waits for answers up to the request-reply timeout (a large upload
/// takes the server a while to keep).
fn connect(server: &Endpoint, limits: &NetLimits, timeout: Duration) -> Result<Ws, String> {
    let (stream, _, _) = open(server, timeout, limits)?;
    let (ws, _) = tungstenite::client::client_with_config(server.url(), stream, Some(config(limits.max_server_message)))
        .map_err(|e| format!("{} doesn't answer as a FigCraft server: {e}", server.display()))?;
    // A publish uploads a whole file; a large project on a slow link can take several minutes to
    // receive and answer. The wait uses `request_reply_timeout`, not the session `idle_timeout`.
    ws.get_ref().set_read_timeout(Some(limits.request_reply_timeout)).map_err(|e| e.to_string())?;
    Ok(ws)
}

/// How long `close` waits for the server's close.
const CLOSE_DRAIN: Duration = Duration::from_secs(2);

/// Close politely: read until the server's close arrives (or the socket ends), so it isn't lost,
/// but no longer than [`CLOSE_DRAIN`] (a server that keeps pinging, or goes quiet, would pin the
/// loop).
fn close(mut ws: Ws) {
    let _ = ws.close(None);
    ws.get_mut().read_until(Some(std::time::Instant::now() + CLOSE_DRAIN));
    while ws.read().is_ok() {}
}

fn send(ws: &mut Ws, msg: &ClientMsg) -> Result<(), String> {
    let bytes = message::encode(msg).map_err(|e| e.to_string())?;
    crate::net::queued(bytes.len());
    ws.send(Message::Binary(Bytes::from(bytes))).map_err(|e| format!("the connection to the server dropped ({e})"))
}

/// A public server can close the connection while an oversized publish is still being written
/// (#3654). Try to recover its reason; the advertised file limit is also useful if the close
/// cannot be read. Count the encoded message once, as in `send`.
fn send_publish(ws: &mut Ws, request: Admin, max_file_mb: u64) -> Result<usize, String> {
    let bytes = message::encode(&ClientMsg::Admin(request)).map_err(|e| e.to_string())?;
    let size = bytes.len();
    crate::net::queued(size);
    if let Err(e) = ws.send(Message::Binary(Bytes::from(bytes))) {
        let reason = publish_close_reason(ws).unwrap_or_else(|| format!("the connection to the server dropped ({e})"));
        return Err(publish_error(&reason, size, max_file_mb));
    }
    Ok(size)
}

/// Best effort: a failed write may leave no readable close frame. Reuse the close-drain read
/// deadline, rather than waiting the full request-reply timeout.
fn publish_close_reason(ws: &mut Ws) -> Option<String> {
    let until = std::time::Instant::now() + CLOSE_DRAIN;
    ws.get_mut().read_until(Some(until));
    while std::time::Instant::now() < until {
        match ws.read() {
            Ok(Message::Close(frame)) => return frame.map(|f| f.reason.to_string()).filter(|r| !r.is_empty()),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    None
}

/// The wire message and the stored snapshot differ in size, and the server may allow a larger
/// message than its file limit. Only give size as context for a failure, never refuse an upload
/// on this comparison alone.
fn publish_error(reason: &str, size: usize, max_file_mb: u64) -> String {
    const MIB: u64 = 1 << 20;
    if max_file_mb != 0 && size as u64 > max_file_mb.saturating_mul(MIB) {
        format!(
            "{reason}; the upload is {:.2} MiB and this server keeps files up to {max_file_mb} MiB. Try removing content or using another server",
            size as f64 / MIB as f64
        )
    } else {
        reason.to_string()
    }
}

/// The next answer `pick` takes, or why there is none.
fn reply<T>(ws: &mut Ws, limits: &NetLimits, pick: impl Fn(ServerMsg) -> Option<T>) -> Result<T, String> {
    // One deadline for the whole answer: pings, pongs and a message trickling in each renew the
    // read timeout, so without it a server could keep a request (and the refresh permit the
    // caller holds) waiting for as long as it liked.
    // The request-reply bound, not the session idle one: a publish uploads a whole file and can
    // legitimately take minutes to be answered (see `connect`).
    let until = std::time::Instant::now() + limits.request_reply_timeout;
    ws.get_mut().read_until(Some(until));
    loop {
        if std::time::Instant::now() >= until {
            return Err("no answer from the server (it took too long)".into());
        }
        return match ws.read() {
            Ok(Message::Binary(b)) => match message::decode::<ServerMsg>(&b, limits.max_server_message) {
                Ok(ServerMsg::Refused { reason }) => Err(format!("{REFUSED}{reason}")),
                Ok(ServerMsg::Pong) => continue,
                Ok(m) => pick(m).ok_or_else(|| "the server sent something other than an answer".into()),
                Err(e) => Err(format!("the server sent a message this version can't read ({e})")),
            },
            Ok(Message::Close(f)) => Err(match f.map(|f| f.reason.to_string()).filter(|r| !r.is_empty()) {
                Some(r) => format!("the server closed the connection: {r}"),
                None => "the server closed the connection".into(),
            }),
            Ok(Message::Text(_)) => Err("the server sent a text message".into()),
            Ok(_) => continue,
            Err(e) => Err(format!("no answer from the server ({e})")),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_large_publish_reports_the_advertised_file_limit() {
        let reason = "the connection to the server dropped (broken pipe)";
        let error = publish_error(reason, 9_801_656, 8);
        assert!(error.contains(reason));
        assert!(error.contains("9.35 MiB"));
        assert!(error.contains("up to 8 MiB"));
        assert_eq!(publish_error(reason, 8 << 20, 8), reason);
        assert_eq!(publish_error(reason, 9 << 20, 0), reason);
    }

    /// Exercise the actual WebSocket send failure, not just its error formatter. Shutting down
    /// the client's write half after the handshake forces the next socket write to fail without
    /// depending on the kernel's send-buffer size or on a racing server close.
    #[test]
    fn failed_publish_socket_write_reports_the_advertised_file_limit() {
        use std::net::{Shutdown, TcpListener, TcpStream};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            // The half-closed client cannot send a complete publish or a Close frame.
            assert!(ws.read().is_err());
        });
        let stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        let (transport, _, socket) = Duplex::split(stream, None).unwrap();
        let (mut ws, _) = tungstenite::client(format!("ws://{addr}/"), transport).unwrap();
        socket.shutdown(Shutdown::Write).unwrap();

        let request = Admin::Publish { name: "x".repeat(1 << 20), snapshot: Vec::new() };
        let result = send_publish(&mut ws, request, 1);
        drop(ws);
        server.join().unwrap();

        let error = result.unwrap_err();
        assert!(error.contains("the connection to the server dropped"), "{error}");
        assert!(error.contains("up to 1 MiB"), "{error}");
    }

    /// A loopback server advertising 1 MiB receives a publish larger than that and answers
    /// however the test asks. The client must not reject it on the wire size alone.
    fn large_publish(serve: impl FnOnce(WebSocket<std::net::TcpStream>) + Send + 'static) -> Result<(HostInfo, Vec<AdminReply>), String> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut ws = tungstenite::accept(s).unwrap();
            assert!(matches!(ws.read().unwrap(), Message::Binary(_)));
            let info = HostInfo { open: true, max_file_mb: 1, ..HostInfo::default() };
            let bytes = message::encode(&ServerMsg::Hosting(Box::new(info))).unwrap();
            ws.send(Message::Binary(Bytes::from(bytes))).unwrap();
            let Message::Binary(bytes) = ws.read().unwrap() else { panic!("expected a publish") };
            assert!(bytes.len() > 1 << 20);
            assert!(matches!(message::decode::<ClientMsg>(&bytes, 4 << 20).unwrap(), ClientMsg::Admin(Admin::Publish { .. })));
            serve(ws);
        });
        let server = Endpoint { host: addr.to_string(), path: "/".into(), secure: false, cert: None };
        let limits = NetLimits { request_reply_timeout: Duration::from_secs(5), ..NetLimits::default() };
        let request = Admin::Publish { name: "x".repeat(1 << 20), snapshot: Vec::new() };
        let result = hosting(&server, "", "", vec![request], &limits, Duration::from_secs(2));
        thread.join().unwrap();
        result
    }

    #[test]
    fn large_publish_that_loses_its_reply_includes_the_file_limit() {
        let error = large_publish(|mut ws| {
            use tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};
            ws.close(Some(CloseFrame { code: CloseCode::Size, reason: "message too large".into() })).unwrap();
        })
        .unwrap_err();
        assert!(error.contains("message too large"), "{error}");
        assert!(error.contains("up to 1 MiB"), "{error}");
    }

    #[test]
    fn a_large_publish_still_gets_the_servers_admin_reply() {
        let (_, replies) = large_publish(|mut ws| {
            let bytes = message::encode(&ServerMsg::Admin(Box::new(AdminReply::Done))).unwrap();
            ws.send(Message::Binary(Bytes::from(bytes))).unwrap();
            let _close = ws.read();
        })
        .unwrap();
        assert_eq!(replies, vec![AdminReply::Done]);
    }

    /// Whether `close` returns within 3 s against a server that never answers the close and does
    /// `serve` instead, with reads waiting up to `idle`.
    fn closes_in_time(idle: Duration, serve: impl FnOnce(WebSocket<std::net::TcpStream>) + Send + 'static) -> bool {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            if let Ok(ws) = tungstenite::accept(s) {
                serve(ws);
            }
        });
        let limits = NetLimits { idle_timeout: idle, ..NetLimits::default() };
        let server = Endpoint { host: addr.to_string(), path: "/".into(), secure: false, cert: None };
        let ws = connect(&server, &limits, Duration::from_secs(2)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            close(ws);
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(3)).is_ok()
    }

    /// A server that keeps pinging and never answers ends the wait at the request-reply bound.
    #[test]
    fn reply_gives_up_at_the_request_reply_deadline_against_a_pinging_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            if let Ok(mut ws) = tungstenite::accept(s) {
                while ws.send(Message::Ping(Bytes::new())).is_ok() {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        });
        let limits = NetLimits { request_reply_timeout: Duration::from_millis(400), ..NetLimits::default() };
        let server = Endpoint { host: addr.to_string(), path: "/".into(), secure: false, cert: None };
        let mut ws = connect(&server, &limits, Duration::from_secs(2)).unwrap();
        let started = std::time::Instant::now();
        assert!(reply::<()>(&mut ws, &limits, |_| None).is_err());
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    }

    /// A server that keeps pinging and never answers the close must not pin `close` forever.
    #[test]
    fn close_returns_against_a_server_that_keeps_pinging() {
        let pinging = closes_in_time(Duration::from_millis(300), |mut ws| {
            while ws.send(Message::Ping(Bytes::new())).is_ok() {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        assert!(pinging, "close() kept draining a pinging server");
    }

    /// Nor one that goes quiet, however long the idle timeout.
    #[test]
    fn close_returns_against_a_silent_server() {
        let silent = closes_in_time(Duration::from_secs(10), |ws| {
            std::thread::sleep(Duration::from_secs(5));
            drop(ws);
        });
        assert!(silent, "close() waited out the idle timeout");
    }
}
