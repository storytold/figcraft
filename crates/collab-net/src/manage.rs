//! Requests to a server outside a live session, each on a connection of its own answered in
//! order: managing its files with the server's key ([`Manage`], [`request`]; the app publishes
//! through it, and the server's command line uses it to reach a running server), and using a
//! file's team library with one of the file's share links ([`OpenLibrary`], [`library`]), and its
//! plugin directory ([`OpenPlugins`], [`plugins`]: anyone browses, the key publishes). A team
//! member asks the team with their key ([`OpenTeam`], [`team`]), and an invitation's code makes
//! someone a member ([`Redeem`], [`redeem`]).

use std::time::Duration;

use figcraft_collab::message::{
    self, Admin, AdminReply, ClientMsg, HostInfo, LibraryReply, LibraryReq, Manage, Membership, OpenHosting, OpenLibrary, OpenPlugins, OpenTeam,
    PROTOCOL, PluginReply, PluginReq, Redeem, ServerMsg, TeamInfo,
};
use figcraft_engine::live::Shared;
use tungstenite::{Bytes, Message, WebSocket};

use crate::invite::{Endpoint, Invite, Lookup};
use crate::join::ask;
use crate::net::{Duplex, NetLimits, config, open};
pub(crate) use crate::requests::REFUSED;
use crate::requests::{
    code_requests, comment_request, directory_error, expiry_error, hosting_error, link_requests, made_comment, made_links, shared, team_error,
};

type Ws = WebSocket<Duplex>;

/// Send `requests` to the server at `server` with its `key`; the replies, in order. Fails when the
/// server can't be reached, refuses the key or closes the connection (a request it can't do is a
/// [`AdminReply::Failed`] reply, not an error). Never echoes the key.
pub fn request(server: &Endpoint, key: &str, requests: Vec<Admin>, limits: &NetLimits, timeout: Duration) -> Result<Vec<AdminReply>, String> {
    let admin = |m: ServerMsg| match m {
        ServerMsg::Admin(r) => Some(r.read()),
        _ => None,
    };
    let manage = Manage { protocol: PROTOCOL, key: key.to_string(), client_version: message::client_version() };
    let mut ws = connect(server, limits, timeout)?;
    send(&mut ws, &ClientMsg::Manage(manage))?;
    match reply(&mut ws, limits, admin)? {
        AdminReply::Ready => {}
        other => return Err(format!("the server answered {other:?} instead of letting this connection manage files")),
    }
    let mut replies = Vec::with_capacity(requests.len());
    for r in requests {
        send(&mut ws, &ClientMsg::Admin(r))?;
        replies.push(reply(&mut ws, limits, admin)?);
    }
    close(ws);
    Ok(replies)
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
    let admin = |m: ServerMsg| match m {
        ServerMsg::Admin(r) => Some(r.read()),
        _ => None,
    };
    let open = OpenHosting { protocol: PROTOCOL, client_version: message::client_version(), file: file.to_string(), owner: owner.to_string() };
    let mut ws = connect(server, limits, timeout)?;
    send(&mut ws, &ClientMsg::OpenHosting(open))?;
    let info = reply(&mut ws, limits, |m| match m {
        ServerMsg::Hosting(i) => Some(*i),
        _ => None,
    })
    .map_err(|e| hosting_error(server, e))?;
    let mut replies = Vec::with_capacity(requests.len());
    for r in requests {
        send(&mut ws, &ClientMsg::Admin(r))?;
        replies.push(reply(&mut ws, limits, admin)?);
    }
    close(ws);
    Ok((info, replies))
}

/// As a member of the team on the server at `server`, with the member's `key`: who the member is
/// there, and the team's replies to `requests`, in order. Fails when the server can't be reached or
/// refuses the key (a request the member may not make is a [`AdminReply::Failed`] reply); a server
/// older than team members can't read the opening. Never echoes the key.
pub fn team(
    server: &Endpoint,
    key: &str,
    requests: Vec<Admin>,
    limits: &NetLimits,
    timeout: Duration,
) -> Result<(TeamInfo, Vec<AdminReply>), String> {
    let open = OpenTeam { protocol: PROTOCOL, client_version: message::client_version(), key: key.to_string() };
    let mut ws = connect_member(server, limits, timeout)?;
    send(&mut ws, &ClientMsg::OpenTeam(open))?;
    let info = reply(&mut ws, limits, |m| match m {
        ServerMsg::TeamReady(i) => Some(*i),
        _ => None,
    })
    .map_err(|e| team_error(server, e))?;
    let mut replies = Vec::with_capacity(requests.len());
    for r in requests {
        send(&mut ws, &ClientMsg::Admin(r))?;
        replies.push(reply(&mut ws, limits, |m| match m {
            ServerMsg::Admin(r) => Some(r.read()),
            _ => None,
        })?);
    }
    close(ws);
    Ok((info, replies))
}

/// Join the team on the server at `server` with an invitation's `code`, going by `name` there: the
/// new member's key (kept by the app) and the team. Fails with the server's own words for a wrong,
/// used-up or expired code (the error starts with [`REFUSED`]); a server older than team members
/// can't read the request. Never echoes the code.
pub fn redeem(server: &Endpoint, code: &str, name: &str, limits: &NetLimits, timeout: Duration) -> Result<Membership, String> {
    let ask = Redeem { protocol: PROTOCOL, client_version: message::client_version(), code: code.to_string(), name: name.to_string() };
    let mut ws = connect_member(server, limits, timeout)?;
    send(&mut ws, &ClientMsg::Redeem(ask))?;
    let joined = reply(&mut ws, limits, |m| match m {
        ServerMsg::Joined(m) => Some(*m),
        _ => None,
    })
    .map_err(|e| team_error(server, e))?;
    close(ws);
    Ok(joined)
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
    match reply(&mut ws, limits, lib)? {
        LibraryReply::Ready { .. } => {}
        other => return Err(format!("the server answered {other:?} instead of opening the library")),
    }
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
    let client_version =
        format!("{} {} {} {}", env!("CARGO_PKG_VERSION"), message::PLUGIN_HOSTS, message::PLUGIN_TEAM_LIBRARIES, message::PLUGIN_RATINGS);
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
    let r = reply(&mut ws, limits, pick)?;
    close(ws);
    Ok(r.plain())
}

/// A WebSocket to `server` that waits for answers up to the request-reply timeout (a large upload
/// takes the server a while to keep).
fn connect(server: &Endpoint, limits: &NetLimits, timeout: Duration) -> Result<Ws, String> {
    let (stream, _, _) = open(server, timeout, limits)?;
    handshake(server, stream, limits)
}

/// [`connect`] for a team member's key, or an invitation's code (whose answer is a key): over
/// plain `ws://` only to an address on this computer or the local network ([`member_over_tls`]),
/// checked on the address connected to, before anything is sent.
fn connect_member(server: &Endpoint, limits: &NetLimits, timeout: Duration) -> Result<Ws, String> {
    let (stream, _, sock) = open(server, timeout, limits)?;
    let peer = sock.peer_addr().map_err(|e| format!("no answer from {} ({e})", server.display()))?;
    member_over_tls(server, peer.ip())?;
    handshake(server, stream, limits)
}

/// Refuse to send a team member's key in the clear across the internet: it opens every file of the
/// team, as that member, for as long as they are in it. Plain `ws://` is for a server on this
/// computer or the local network (loopback, private, link-local, shared and unique local
/// addresses: a team on a trusted network, as the server's guide allows); a server on the internet
/// needs `wss://`.
pub(crate) fn member_over_tls(server: &Endpoint, peer: std::net::IpAddr) -> Result<(), String> {
    if !server.secure && crate::fetch::public(peer) {
        return Err(format!(
            "{} is on the internet and reached over ws://: a team member's key is only sent there over wss:// (a server behind TLS), where nobody on the way can read it",
            server.display()
        ));
    }
    Ok(())
}

/// The WebSocket handshake on `stream`, waiting for answers up to the request-reply timeout.
fn handshake(server: &Endpoint, stream: Duplex, limits: &NetLimits) -> Result<Ws, String> {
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

    /// A member's key goes over plain ws:// to this computer and the local network, never to an
    /// address on the internet; over wss:// anywhere.
    #[test]
    fn a_members_key_crosses_the_internet_only_over_tls() {
        let at = |s: &str| Endpoint::parse(s).unwrap().0;
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        for local in ["127.0.0.1", "::1", "10.0.0.5", "172.16.4.2", "192.168.1.20", "169.254.3.4", "100.64.0.7", "fd00::5", "fe80::1"] {
            assert!(member_over_tls(&at("ws://team.lan:47900/"), ip(local)).is_ok(), "{local}");
        }
        for internet in ["93.184.216.34", "2606:2800:220:1::1", "::ffff:93.184.216.34"] {
            let e = member_over_tls(&at("ws://team.example:47900/"), ip(internet)).unwrap_err();
            assert!(e.contains("wss://"), "{e}");
            assert!(member_over_tls(&at("wss://team.example/"), ip(internet)).is_ok(), "{internet}");
        }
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
