//! The transport and the host end to end over loopback (127.0.0.1, ephemeral ports): joining and
//! refusals, presence relay and throttling, leaving and dropping, limits, malformed frames, and
//! reconnecting. Every test stops its host and closes its sockets.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use figcraft_collab::message::{self, Access, CatchUp, ClientMsg, Hello, Presence, ServerMsg, Signal};
use figcraft_collab::{Client, Limits};
use figcraft_doc::{Document, NodeGuid, NodeId};
use figcraft_engine::live::{Event, PEOPLE, Status, TOO_LARGE_TO_JOIN};
use tungstenite::protocol::WebSocket;
use tungstenite::{Bytes, Message};

use crate::guest::{Guest, GuestConfig};
use crate::host::{ENDED, Host, HostConfig, REMOVED};
use crate::inbox::Inbox;
use crate::invite::Invite;
use crate::net::{Bucket, NetLimits};
use crate::throttle::Throttle;

const TOKEN: &str = "AbCdEfGhIjKlMnOpQrStUv";
const FILE: &str = "0123456789abcdef";
const WAIT: Duration = Duration::from_secs(10);

/// One participant's view: the events its inbox got so far.
pub(crate) struct Probe {
    pub inbox: Inbox,
    pub events: Vec<Event>,
}

impl Probe {
    pub fn new() -> Self {
        Self { inbox: Inbox::new(Arc::new(|| {})), events: Vec::new() }
    }

    /// Wait until `f` holds for the events so far.
    pub fn wait(&mut self, what: &str, f: impl Fn(&[Event]) -> bool) {
        let start = Instant::now();
        loop {
            self.events.extend(self.inbox.drain());
            if f(&self.events) {
                return;
            }
            assert!(start.elapsed() < WAIT, "timed out waiting for {what}: {:#?}", self.events);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The client id this guest was welcomed with (latest welcome).
    pub fn me(&self) -> u32 {
        self.events.iter().rev().find_map(|e| if let Event::Welcome { info, .. } = e { Some(info.me) } else { None }).unwrap()
    }

    pub fn presence_of(&self, id: u32) -> Option<&Presence> {
        self.events.iter().rev().find_map(|e| match e {
            Event::Presence(from, p) if *from == id => Some(p),
            _ => None,
        })
    }

    pub(crate) fn joined(&self) -> Vec<u32> {
        self.events.iter().filter_map(|e| if let Event::PeerJoined(p) = e { Some(p.client_id) } else { None }).collect()
    }

    fn left(&self) -> Vec<u32> {
        self.events.iter().filter_map(|e| if let Event::PeerLeft(id) = e { Some(*id) } else { None }).collect()
    }
}

fn welcomed(e: &[Event]) -> bool {
    e.iter().any(|e| matches!(e, Event::Welcome { .. }))
}

pub(crate) fn fast_limits() -> NetLimits {
    NetLimits { hello_timeout: Duration::from_secs(5), ..NetLimits::default() }
}

/// A host on a free loopback port with these limits, a probe of what it is told, and its invite.
fn start_with(limits: NetLimits, core: Limits) -> (Host, Probe, Invite) {
    host_on_loopback(limits, core, false)
}

/// A host on a free loopback port, serving TLS with its own certificate when `tls` (its invite
/// then pins it), a probe of what it is told, and its invite.
pub(crate) fn host_on_loopback(limits: NetLimits, core: Limits, tls: bool) -> (Host, Probe, Invite) {
    let probe = Probe::new();
    let mut doc = Document::new("Shared file");
    doc.repair();
    let cfg = HostConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        any_port_if_taken: false,
        file: FILE.into(),
        token: TOKEN.into(),
        view_token: None,
        comment_token: None,
        doc,
        name: "Hana".into(),
        limits,
        core,
        tls,
    };
    let host = Host::start(cfg, probe.inbox.clone()).unwrap();
    let invite = Invite { server: host.endpoint(host.addr().to_string()), file: FILE.into(), token: TOKEN.into() };
    (host, probe, invite)
}

pub(crate) fn start() -> (Host, Probe, Invite) {
    start_with(fast_limits(), Limits::default())
}

pub(crate) fn quick(mut c: GuestConfig) -> GuestConfig {
    c.backoff = Duration::from_millis(20);
    c.max_backoff = Duration::from_millis(100);
    c.limits = fast_limits();
    c
}

fn join(invite: &Invite, name: &str) -> (Guest, Probe) {
    let probe = Probe::new();
    let g = Guest::start(quick(GuestConfig::new(invite.clone(), name.into())), probe.inbox.clone()).unwrap();
    (g, probe)
}

fn presence(x: f64, y: f64) -> Presence {
    Presence {
        cursor: Some((NodeId(1), x, y)),
        selection: Some(vec![NodeId(7)]),
        viewport: Some((NodeId(1), 0.0, 0.0, 800.0, 600.0)),
        editing_text: None,
    }
}

/// A bare WebSocket client (sends what it's told, no throttling).
struct Raw(WebSocket<TcpStream>);

impl Raw {
    fn connect(addr: SocketAddr) -> Raw {
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(WAIT)).unwrap();
        let (ws, _) = tungstenite::client::client(format!("ws://{addr}/"), s).unwrap();
        Raw(ws)
    }

    fn send_bytes(&mut self, b: Vec<u8>) -> bool {
        self.0.send(Message::Binary(Bytes::from(b))).is_ok()
    }

    fn send(&mut self, m: &ClientMsg) -> bool {
        self.send_bytes(message::encode(m).unwrap())
    }

    fn hello(addr: SocketAddr, token: &str) -> Raw {
        let mut r = Raw::connect(addr);
        assert!(r.send(&Client::hello(FILE, token, "Raw", "")));
        r
    }

    /// The next server message; `None` once the connection closed.
    fn next(&mut self) -> Option<ServerMsg> {
        loop {
            match self.0.read() {
                Ok(Message::Binary(b)) => return Some(message::decode_server(&b, 64 << 20).unwrap()),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }

    /// Read until the connection ends; the refusal it got, if any.
    fn refusal(&mut self) -> Option<String> {
        let mut why = None;
        while let Some(m) = self.next() {
            if let ServerMsg::Refused { reason } = m {
                why = Some(reason);
            }
        }
        why
    }
}

fn connections_settle(host: &Host, n: usize) {
    let start = Instant::now();
    while host.connections() != n {
        assert!(start.elapsed() < WAIT, "{} connections, expected {n}", host.connections());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn guests_join_and_see_each_other() {
    let (mut host, mut hp, invite) = start();
    let (_a, mut ap) = join(&invite, "Ada");
    ap.wait("Ada's welcome and colour", |e| e.iter().filter(|e| matches!(e, Event::Welcome { .. })).count() >= 2);
    let Some(Event::Welcome { info, peers }) = ap.events.iter().rev().find(|e| matches!(e, Event::Welcome { .. })) else { panic!("no welcome") };
    assert_eq!(info.name, "Ada");
    assert!(
        ap.events.iter().any(|e| matches!(
            e,
            Event::Sync(ServerMsg::Welcome { catch_up: figcraft_collab::CatchUp::Snapshot(snapshot), .. }) if !snapshot.is_empty()
        ) || matches!(
            e,
            Event::Sync(ServerMsg::Welcome { catch_up: figcraft_collab::CatchUp::DeltaSnapshot(bytes), .. }) if !bytes.is_empty()
        )),
        "the welcome carries the document for the sync client"
    );
    assert_eq!(peers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Hana"], "the host is already here");
    assert_eq!(peers[0].color, PEOPLE[0]);
    assert_eq!(info.color, PEOPLE[1], "the host hands out the next free colour");
    let ada = info.me;
    assert_ne!(ada, host.me().client_id);
    hp.wait("the host sees Ada", |_| true);
    hp.wait("the host sees Ada", |e| e.iter().any(|e| matches!(e, Event::PeerJoined(p) if p.client_id == ada && p.name == "Ada")));

    // A guest without a name gets one.
    let (_b, mut bp) = join(&invite, "");
    bp.wait("the second guest's colour", |e| e.iter().filter(|e| matches!(e, Event::Welcome { .. })).count() >= 2);
    let Some(Event::Welcome { info, peers }) = bp.events.iter().rev().find(|e| matches!(e, Event::Welcome { .. })) else { panic!("no welcome") };
    assert_eq!(info.name, "Guest 1");
    assert_eq!(info.color, PEOPLE[2]);
    assert_eq!(peers.len(), 2);
    let b = info.me;
    ap.wait("Ada sees the newcomer", |e| e.iter().any(|e| matches!(e, Event::PeerJoined(p) if p.client_id == b)));
    assert!(!ap.joined().contains(&ada), "nobody is told about themselves as a peer");
    host.stop();
    assert_eq!(host.connections(), 0);
}

/// A guest with the wrong token or for another file is refused, and the secret never shows.
#[test]
fn a_wrong_token_or_file_is_refused() {
    let (mut host, mut hp, invite) = start();
    let (g, mut gp) = join(&Invite { token: "WrongWrongWrongWrong00".into(), ..invite.clone() }, "Eve");
    gp.wait("a refusal", |e| e.iter().any(|e| matches!(e, Event::Status(Status::Failed { reason }) if reason.contains("token"))));
    assert!(!welcomed(&gp.events));
    let (_g2, mut gp2) = join(&Invite { file: "ffffffffffffffff".into(), ..invite.clone() }, "Eve");
    gp2.wait("a refusal", |e| e.iter().any(|e| matches!(e, Event::Status(Status::Failed { reason }) if reason.contains("another file"))));
    // Nobody got in; the refused connections are closed.
    hp.events.extend(hp.inbox.drain());
    assert!(hp.joined().is_empty());
    connections_settle(&host, 0);
    let start = Instant::now();
    while !g.finished() {
        assert!(start.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(5));
    }
    // The secret never shows in what the UI is told.
    assert!(gp.events.iter().all(|e| !format!("{e:?}").contains("WrongWrong")));
    host.stop();
}

/// Join `addr` with `token` over a bare socket and make an edit: what the welcome allowed, and
/// whether the host took the edit (`Changes`) or rejected it (`Reject`).
fn join_and_edit(addr: SocketAddr, token: &str) -> (Access, ServerMsg) {
    join_and_change(addr, token, |doc| {
        doc.add_page("Mine");
    })
}

/// Join `addr` with `token` over a bare socket and change the file with `f`: what the welcome
/// allowed, and whether the host took the change (`Changes`) or rejected it (`Reject`).
fn join_and_change(addr: SocketAddr, token: &str, f: impl FnOnce(&mut Document)) -> (Access, ServerMsg) {
    let mut raw = Raw::hello(addr, token);
    let mut welcome = std::iter::from_fn(|| raw.next()).find(|m| matches!(m, ServerMsg::Welcome { .. })).expect("a welcome");
    message::unpack(&mut welcome, 64 << 20).unwrap();
    let ServerMsg::Welcome { access, .. } = welcome else { panic!("not a welcome: {welcome:?}") };
    let mut client = Client::join(welcome).unwrap();
    let mut doc = client.document().clone();
    f(&mut doc);
    assert!(raw.send(&client.edit(&doc).unwrap().unwrap()));
    let answer = std::iter::from_fn(|| raw.next()).find(|m| matches!(m, ServerMsg::Changes(_) | ServerMsg::Reject { .. })).expect("an answer");
    (access, answer)
}

/// A session hosted with a view token as well (a local network share's view-only code): whoever
/// joins with it is welcomed as a viewer and their edits are rejected, the edit token still edits,
/// any other token is still refused, and a view token equal to the edit token isn't hosted.
#[test]
fn a_view_token_lets_people_look_and_not_edit() {
    const VIEW: &str = "ViewOnlyViewOnlyView00";
    let probe = Probe::new();
    let cfg = |view: &str| {
        let mut doc = Document::new("Shared file");
        doc.repair();
        HostConfig {
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            any_port_if_taken: false,
            file: FILE.into(),
            token: TOKEN.into(),
            view_token: Some(view.into()),
            comment_token: None,
            doc,
            name: "Hana".into(),
            limits: fast_limits(),
            core: Limits::default(),
            tls: false,
        }
    };
    let same = Host::start(cfg(TOKEN), probe.inbox.clone()).err().expect("a view token equal to the edit token is refused");
    assert!(same.to_string().contains("view-only"), "{same}");
    let mut host = Host::start(cfg(VIEW), probe.inbox.clone()).unwrap();
    let (access, answer) = join_and_edit(host.addr(), VIEW);
    assert_eq!(access, Access::View);
    assert!(matches!(&answer, ServerMsg::Reject { reason, .. } if reason.contains("view")), "{answer:?}");
    let (access, answer) = join_and_edit(host.addr(), TOKEN);
    assert_eq!(access, Access::Edit);
    assert!(matches!(answer, ServerMsg::Changes(_)), "{answer:?}");
    let refusal = Raw::hello(host.addr(), "WrongWrongWrongWrong00").refusal();
    assert!(refusal.as_deref().is_some_and(|r| r.contains("token")), "{refusal:?}");
    host.stop();
}

/// A session hosted with a comment token as well (a local network share's comment code): whoever
/// joins with it is welcomed as a commenter, their comment threads are taken and reach the host,
/// their other edits are rejected with the comment-only reason; the edit and view tokens keep what
/// they allow, and a comment token equal to either of them isn't hosted.
#[test]
fn a_comment_token_lets_people_comment_and_not_edit() {
    const VIEW: &str = "ViewOnlyViewOnlyView00";
    const COMMENT: &str = "CommentCommentComment0";
    let mut probe = Probe::new();
    let cfg = |comment: &str| {
        let mut doc = Document::new("Shared file");
        doc.repair();
        HostConfig {
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            any_port_if_taken: false,
            file: FILE.into(),
            token: TOKEN.into(),
            view_token: Some(VIEW.into()),
            comment_token: Some(comment.into()),
            doc,
            name: "Hana".into(),
            limits: fast_limits(),
            core: Limits::default(),
            tls: false,
        }
    };
    for taken in [TOKEN, VIEW] {
        let e = Host::start(cfg(taken), probe.inbox.clone()).err().expect("a comment token equal to another token is refused");
        assert!(e.to_string().contains("comment secret"), "{e}");
    }
    let mut host = Host::start(cfg(COMMENT), probe.inbox.clone()).unwrap();
    let (access, answer) = join_and_edit(host.addr(), COMMENT);
    assert_eq!(access, Access::Comment);
    assert!(matches!(&answer, ServerMsg::Reject { reason, .. } if reason == figcraft_collab::COMMENT_ONLY), "{answer:?}");
    let (access, answer) = join_and_change(host.addr(), COMMENT, |d| {
        let (id, page) = (d.new_comment_id(), d.first_page().unwrap());
        let first = figcraft_doc::Message::new("Cy", "Bigger logo?", 0);
        let c =
            figcraft_doc::Comment { id, page, x: 10.0, y: 20.0, anchor: None, area: None, first, resolved: false, replies: vec![], read_by: None };
        d.comments.push(c);
    });
    assert_eq!(access, Access::Comment);
    assert!(matches!(answer, ServerMsg::Changes(_)), "{answer:?}");
    probe.wait("the host gets the comment", |e| {
        e.iter().any(|e| matches!(e, Event::Sync(ServerMsg::Changes(c)) if format!("{c:?}").contains("Bigger logo?")))
    });
    assert_eq!(join_and_edit(host.addr(), VIEW).0, Access::View);
    assert_eq!(join_and_edit(host.addr(), TOKEN).0, Access::Edit);
    host.stop();
}

/// A file whose review settings are past this build's limits is not hosted: joining clients
/// would refuse the value when it reaches them. The error names the lists and the way out.
#[test]
fn a_file_with_review_settings_past_the_limits_is_not_shared() {
    use figcraft_doc::{DesignReview, MAX_DISABLED, MAX_RADII};

    let probe = Probe::new();
    let mut doc = Document::new("Shared file");
    doc.repair();
    doc.design_review = DesignReview {
        radii: (0..MAX_RADII + 1).map(|i| i as f64).collect(),
        disabled: (0..MAX_DISABLED + 1).map(|i| format!("rule.{i}")).collect(),
        ..Default::default()
    };
    let cfg = HostConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        any_port_if_taken: false,
        file: FILE.into(),
        token: TOKEN.into(),
        view_token: None,
        comment_token: None,
        doc,
        name: "Hana".into(),
        limits: fast_limits(),
        core: Limits::default(),
        tls: false,
    };
    let e = Host::start(cfg, probe.inbox.clone()).err().expect("settings past the limits are refused");
    let text = e.to_string();
    assert!(text.contains("can't be shared"), "{text}");
    assert!(text.contains(&format!("{} corner radii (this build keeps at most {MAX_RADII})", MAX_RADII + 1)), "{text}");
    assert!(text.contains(&format!("{} disabled rules", MAX_DISABLED + 1)), "{text}");
    assert!(text.contains("design.configure"), "{text}");
}

#[test]
fn unreachable_hosts_fail_at_once() {
    // A port nothing listens on.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let (_g, mut gp) = join(&Invite::new(free.to_string(), FILE, TOKEN), "Ada");
    gp.wait("a failure", |e| e.iter().any(|e| matches!(e, Event::Status(Status::Failed { reason }) if reason.starts_with("Couldn't join"))));
    assert!(!gp.events.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { .. }))), "a first join doesn't retry");
}

#[test]
fn presence_is_relayed_both_ways() {
    let (mut host, mut hp, invite) = start();
    let (a, mut ap) = join(&invite, "Ada");
    let (_b, mut bp) = join(&invite, "Bo");
    ap.wait("welcome", welcomed);
    bp.wait("welcome", welcomed);
    let ada = ap.me();
    hp.wait("both joined", |e| e.iter().filter(|e| matches!(e, Event::PeerJoined(_))).count() == 2);
    a.presence(presence(10.0, 20.0));
    hp.wait("Ada's cursor at the host", |e| {
        e.iter().any(|e| matches!(e, Event::Presence(id, p) if *id == ada && p.cursor == Some((NodeId(1), 10.0, 20.0))))
    });
    bp.wait("Ada's cursor at Bo", |e| e.iter().any(|e| matches!(e, Event::Presence(id, p) if *id == ada && p.selection == Some(vec![NodeId(7)]))));
    ap.events.extend(ap.inbox.drain());
    assert!(ap.presence_of(ada).is_none(), "your own presence doesn't come back");
    // The host's own presence reaches the guests.
    let hana = host.me().client_id;
    host.presence(presence(5.0, 6.0));
    ap.wait("the host's cursor", |e| e.iter().any(|e| matches!(e, Event::Presence(id, p) if *id == hana && p.cursor == Some((NodeId(1), 5.0, 6.0)))));
    // Non-finite numbers never travel.
    a.presence(Presence { cursor: Some((NodeId(1), f64::NAN, 1.0)), ..presence(0.0, 0.0) });
    bp.wait("the sanitised cursor", |e| e.iter().any(|e| matches!(e, Event::Presence(id, p) if *id == ada && p.cursor.is_none())));
    host.stop();
}

#[test]
fn a_newcomer_sees_where_everyone_already_is() {
    let (mut host, _hp, invite) = start();
    let (a, mut ap) = join(&invite, "Ada");
    ap.wait("welcome", welcomed);
    let ada = ap.me();
    a.presence(presence(42.0, 43.0));
    host.presence(presence(1.0, 2.0));
    std::thread::sleep(Duration::from_millis(150));
    let (_b, mut bp) = join(&invite, "Bo");
    let hana = host.me().client_id;
    bp.wait("everyone's last presence", |e| {
        let has = |who: u32, x: f64| e.iter().any(|e| matches!(e, Event::Presence(id, p) if *id == who && p.cursor.map(|c| c.1) == Some(x)));
        has(ada, 42.0) && has(hana, 1.0)
    });
    host.stop();
}

#[test]
fn presence_is_throttled_and_the_latest_wins() {
    let (mut host, _hp, invite) = start();
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut watcher = Raw::hello(addr, TOKEN);
    assert!(matches!(watcher.next(), Some(ServerMsg::Welcome { .. })));
    let mut sender = Raw::hello(addr, TOKEN);
    let Some(ServerMsg::Welcome { client_id: from, .. }) = sender.next() else { panic!("no welcome") };
    // 200 updates as fast as the socket takes them.
    let t0 = Instant::now();
    for i in 0..200 {
        assert!(sender.send(&ClientMsg::Presence(presence(f64::from(i), 0.0))));
    }
    let sent_in = t0.elapsed();
    let mut got = Vec::new();
    while got.last() != Some(&199.0) {
        match watcher.next() {
            Some(ServerMsg::Presence { client_id, presence }) if client_id == from => got.push(presence.cursor.unwrap().1),
            Some(_) => {}
            None => panic!("the watcher was disconnected"),
        }
    }
    let span = t0.elapsed().max(sent_in);
    let most = (span.as_secs_f64() / 0.033).ceil() as usize + 2;
    assert!(got.len() <= most, "{} updates relayed in {span:?} (at most {most})", got.len());
    assert!(got.len() < 200, "coalesced");
    assert_eq!(got.last(), Some(&199.0), "the last update always arrives");
    assert!(got.windows(2).all(|w| w[0] < w[1]), "in order");
    host.stop();
}

#[test]
fn leaving_and_dropping_clean_up() {
    let (mut host, mut hp, invite) = start();
    let (mut a, mut ap) = join(&invite, "Ada");
    let (_b, mut bp) = join(&invite, "Bo");
    ap.wait("welcome", welcomed);
    bp.wait("welcome", welcomed);
    let ada = ap.me();
    a.presence(presence(1.0, 1.0));
    hp.wait("Ada's cursor", |e| e.iter().any(|e| matches!(e, Event::Presence(id, _) if *id == ada)));
    connections_settle(&host, 2);
    a.leave();
    hp.wait("Ada left", |e| e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == ada)));
    bp.wait("Bo sees Ada leave", |e| e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == ada)));
    connections_settle(&host, 1);
    // A connection that just vanishes (no close) counts as leaving too.
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut raw = Raw::hello(addr, TOKEN);
    let Some(ServerMsg::Welcome { client_id: rid, .. }) = raw.next() else { panic!("no welcome") };
    drop(raw);
    hp.wait("the dropped one left", |e| e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == rid)));
    connections_settle(&host, 1);
    // A later newcomer doesn't see the leavers.
    let (_c, mut cp) = join(&invite, "Cy");
    cp.wait("welcome", welcomed);
    let Some(Event::Welcome { peers, .. }) = cp.events.iter().find(|e| matches!(e, Event::Welcome { .. })) else { panic!("no welcome") };
    assert_eq!(peers.len(), 2, "the host and Bo: {peers:?}");
    assert!(hp.left().contains(&ada));
    host.stop();
    bp.wait("the end of the session", |e| e.iter().any(|e| matches!(e, Event::Ended { reason } if reason == ENDED)));
    assert_eq!(host.connections(), 0);
}

#[test]
fn a_full_session_refuses_more() {
    let (mut host, _hp, invite) = start_with(fast_limits(), Limits { max_peers: 2, ..Limits::default() });
    let (_a, mut ap) = join(&invite, "Ada");
    ap.wait("welcome", welcomed);
    let (_b, mut bp) = join(&invite, "Bo");
    bp.wait("a refusal", |e| e.iter().any(|e| matches!(e, Event::Status(Status::Failed { reason }) if reason.contains("full"))));
    host.stop();
}

#[test]
fn too_many_connections_are_turned_away() {
    let (mut host, _hp, invite) = start_with(NetLimits { max_connections: 2, ..fast_limits() }, Limits::default());
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut a = Raw::hello(addr, TOKEN);
    let mut b = Raw::hello(addr, TOKEN);
    assert!(a.next().is_some() && b.next().is_some());
    // The third socket is closed before the handshake.
    let s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(WAIT)).unwrap();
    assert!(tungstenite::client::client(format!("ws://{addr}/"), s).is_err());
    host.stop();
}

#[test]
fn oversized_messages_end_the_connection() {
    let (mut host, mut hp, invite) = start_with(NetLimits { max_client_message: 4096, ..fast_limits() }, Limits::default());
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut raw = Raw::hello(addr, TOKEN);
    let Some(ServerMsg::Welcome { client_id, .. }) = raw.next() else { panic!("no welcome") };
    raw.send(&ClientMsg::Presence(Presence { selection: Some((0..5000).map(NodeId).collect()), ..Presence::default() }));
    assert!(raw.refusal().is_some_and(|r| r.starts_with("message too large")));
    hp.wait("it left", |e| e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == client_id)));
    // The host still serves others.
    let (_a, mut ap) = join(&invite, "Ada");
    ap.wait("welcome", welcomed);
    host.stop();
}

#[test]
fn flooding_ends_the_connection() {
    let (mut host, _hp, invite) = start_with(NetLimits { rate: 5.0, burst: 20.0, ..fast_limits() }, Limits::default());
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut raw = Raw::hello(addr, TOKEN);
    assert!(matches!(raw.next(), Some(ServerMsg::Welcome { .. })));
    for _ in 0..100 {
        if !raw.send(&ClientMsg::Ping) {
            break;
        }
    }
    assert_eq!(raw.refusal().as_deref(), Some("too many messages"));
    host.stop();
}

#[test]
fn malformed_frames_are_refused() {
    let (mut host, _hp, invite) = start();
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    // Garbage instead of a hello, a wrong wire version, text, and something other than a hello.
    type Case = (Box<dyn Fn(&mut Raw)>, &'static str);
    let cases: Vec<Case> = vec![
        (Box::new(|r| assert!(r.send_bytes(vec![1, 255, 255, 255, 255, 9]))), "that message couldn't be read"),
        (
            Box::new(|r| {
                let mut b = message::encode(&Client::hello(FILE, TOKEN, "x", "")).unwrap();
                b[0] = 9;
                assert!(r.send_bytes(b));
            }),
            "that message couldn't be read",
        ),
        (Box::new(|r| assert!(r.0.send(Message::Text("hello".into())).is_ok())), "only binary messages are spoken here"),
        (Box::new(|r| assert!(r.send(&ClientMsg::Ping))), "say hello first"),
    ];
    for (send, why) in cases {
        let mut raw = Raw::connect(addr);
        send(&mut raw);
        assert_eq!(raw.refusal().as_deref(), Some(why));
    }
    // After joining, garbage still ends the connection with a refusal.
    let mut raw = Raw::hello(addr, TOKEN);
    assert!(matches!(raw.next(), Some(ServerMsg::Welcome { .. })));
    assert!(raw.send_bytes(vec![1, 2, 200, 200, 200]));
    assert_eq!(raw.refusal().as_deref(), Some("that message couldn't be read"));
    connections_settle(&host, 0);
    host.stop();
}

#[test]
fn random_frames_never_hurt_the_host() {
    use proptest::strategy::{Strategy, ValueTree};
    use proptest::test_runner::TestRunner;
    let (mut host, _hp, invite) = start();
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut runner = TestRunner::deterministic();
    let mut join_first = false;
    let frames = proptest::collection::vec(proptest::collection::vec(proptest::num::u8::ANY, 0..200), 1..6);
    for _ in 0..40 {
        let tree = frames.new_tree(&mut runner).unwrap();
        let mut raw = Raw::connect(addr);
        // Sometimes join first, so the frames reach the session itself.
        join_first = !join_first;
        if join_first {
            raw.send(&Client::hello(FILE, TOKEN, "Fuzz", ""));
        }
        for mut f in tree.current() {
            if let Some(b) = f.first_mut() {
                *b = 1;
            }
            if !raw.send_bytes(f) {
                break;
            }
        }
        drop(raw);
    }
    let (_a, mut ap) = join(&invite, "Ada");
    ap.wait("welcome after the fuzzing", welcomed);
    host.stop();
    assert_eq!(host.connections(), 0);
}

#[test]
fn silent_connections_time_out() {
    let (mut host, _hp, invite) = start_with(NetLimits { hello_timeout: Duration::from_millis(200), ..fast_limits() }, Limits::default());
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(WAIT)).unwrap();
    let t0 = Instant::now();
    let mut buf = [0u8; 64];
    // The host hangs up: end of stream or a reset.
    assert!(!matches!(s.read(&mut buf), Ok(n) if n > 0));
    assert!(t0.elapsed() < Duration::from_secs(5));
    connections_settle(&host, 0);
    host.stop();
}

#[test]
fn connections_without_a_hello_are_told_why_they_end() {
    // A socket's read timeout can end a moment before the hello's deadline; the connection still
    // gets the refusal. Twelve at once, so that happens to some of them.
    let (mut host, _hp, invite) = start_with(NetLimits { hello_timeout: Duration::from_secs(1), ..fast_limits() }, Limits::default());
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    std::thread::scope(|s| {
        let waits: Vec<_> = (0..12).map(|_| s.spawn(move || Raw::connect(addr).refusal())).collect();
        for w in waits {
            assert_eq!(w.join().unwrap().as_deref(), Some("no hello in time"));
        }
    });
    host.stop();
}

#[test]
fn unnamed_guest_can_answer_branch_review_after_resume() {
    use figcraft_collab::message::{BranchEvent, BranchReq};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut host, mut hp, invite) = start();
    let (guest, mut gp) = join(&invite, "");
    let name = "Guest 1";
    gp.wait("assigned name", |events| events.iter().any(|e| matches!(e, Event::Welcome { info, .. } if info.name == name)));
    let client = gp.me();
    host.send(ClientMsg::Branch(Box::new(BranchReq::Create {
        id: "b".into(),
        name: "Draft".into(),
        time: 1,
        base_seq: 0,
        base_diff: vec![],
        head_diff: vec![],
    })));
    let review = |decision| {
        ClientMsg::Branch(Box::new(BranchReq::Review {
            id: "b".into(),
            reviewer: name.into(),
            review: BranchReview { decision, note: String::new() },
        }))
    };
    host.send(review(Decision::Requested));
    gp.wait("invitation", |events| {
        events.iter().any(
            |e| matches!(e, Event::Sync(ServerMsg::Branch(ev)) if matches!(ev.as_ref(), BranchEvent::Reviewed { reviewer, .. } if reviewer == name)),
        )
    });
    gp.events.clear();
    host.cut_connections();
    gp.wait("restored invitation", |events| events.iter().any(|e| matches!(e, Event::Sync(ServerMsg::Branch(ev)) if matches!(ev.as_ref(), BranchEvent::Reviews { reviewers, .. } if reviewers.contains_key(name)))));
    gp.wait("resumed name", |events| events.iter().any(|e| matches!(e, Event::Welcome { info, .. } if info.me == client && info.name == name)));
    guest.send(review(Decision::Approved));
    hp.wait("guest approval", |events| events.iter().any(|e| matches!(e, Event::Sync(ServerMsg::Branch(ev)) if matches!(ev.as_ref(), BranchEvent::Reviewed { author, review, .. } if *author == client && review.decision == Decision::Approved))));
    host.stop();
}

#[test]
fn guests_reconnect_after_a_network_failure() {
    let (mut host, mut hp, invite) = start();
    let (g, mut gp) = join(&invite, "Ada");
    gp.wait("welcome", welcomed);
    let first = gp.me();
    host.cut_connections();
    gp.wait("reconnecting", |e| e.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { attempt: 1 }))));
    gp.wait("welcome again", |e| e.iter().filter(|e| matches!(e, Event::Welcome { .. })).count() >= 3);
    let second = gp.me();
    assert_eq!(first, second, "a reconnect resumes as the same client");
    assert!(
        gp.events.iter().any(|e| matches!(e, Event::Sync(ServerMsg::Welcome { catch_up: figcraft_collab::CatchUp::Delta(_), .. }))),
        "it catches up with what it missed, not the whole file"
    );
    hp.wait("it left and came back", |e| {
        e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == first))
            && e.iter().filter(|e| matches!(e, Event::PeerJoined(p) if p.client_id == second)).count() >= 2
    });
    // Presence flows again on the new connection.
    g.presence(presence(9.0, 9.0));
    hp.wait("the cursor again", |e| e.iter().any(|e| matches!(e, Event::Presence(id, _) if *id == second)));
    host.stop();
    gp.wait("the end", |e| e.iter().any(|e| matches!(e, Event::Ended { .. })));
}

#[test]
fn throttle_and_bucket() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let mut t = Throttle::new(Duration::from_millis(33));
    assert_eq!(t.offer(1, ms(0)), Some(1));
    assert_eq!(t.offer(2, ms(10)), None);
    assert_eq!(t.offer(3, ms(20)), None);
    assert_eq!(t.due(), Some(ms(33)));
    assert_eq!(t.take_due(ms(30)), None);
    assert_eq!(t.take_due(ms(33)), Some(3), "the latest waiting value");
    assert_eq!(t.due(), None);
    assert_eq!(t.offer(4, ms(100)), Some(4));
    let mut b = Bucket::new(10.0, 3.0);
    let now = Instant::now();
    assert!(b.take(now) && b.take(now) && b.take(now));
    assert!(!b.take(now));
    assert!(b.take(now + Duration::from_millis(150)), "refills at the rate");
}

#[test]
fn quiet_guests_stay_and_silent_connections_are_dropped() {
    let limits = NetLimits { idle_timeout: Duration::from_millis(600), keepalive: Duration::from_millis(150), ..fast_limits() };
    let (mut host, mut hp, invite) = start_with(limits, Limits::default());
    let probe = Probe::new();
    let mut cfg = quick(GuestConfig::new(invite.clone(), "Ada".into()));
    // The guest pings as often as the host expects. Its own idle timeout stays long: it also bounds
    // the wait for the welcome, which a loaded machine can take longer than 600 ms to send.
    cfg.limits.keepalive = limits.keepalive;
    let _g = Guest::start(cfg, probe.inbox.clone()).unwrap();
    let mut gp = probe;
    gp.wait("welcome", welcomed);
    // A joined raw client that never says anything again.
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut raw = Raw::hello(addr, TOKEN);
    let Some(ServerMsg::Welcome { client_id: silent, .. }) = raw.next() else { panic!("no welcome") };
    hp.wait("the silent one is dropped", |e| e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == silent)));
    std::thread::sleep(Duration::from_millis(1500));
    gp.events.extend(gp.inbox.drain());
    hp.events.extend(hp.inbox.drain());
    let ada = gp.me();
    assert!(!gp.events.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { .. }))), "pings keep a quiet guest in: {:?}", gp.events);
    assert!(!hp.left().contains(&ada));
    host.stop();
}

/// A relay to `upstream` that holds up what the client sends for `stall` once `after` bytes of it
/// have gone (an uplink busy with them), then passes everything at full speed; what comes back
/// goes at full speed, except that it is held for `hold` once the stall is over (a host slow to
/// take the upload in). Holding the uplink up, rather than trickling it, keeps the client's writer
/// waiting however much the system buffers for it: Linux takes a few MiB before a send blocks.
fn stalled_uplink(upstream: SocketAddr, after: usize, stall: Duration, hold: Duration) -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut client in listener.incoming().flatten() {
            let Ok(mut up) = TcpStream::connect(upstream) else { return };
            let (mut back, mut to) = (up.try_clone().unwrap(), client.try_clone().unwrap());
            let held = Arc::new(Mutex::new(None::<Instant>));
            let until = held.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 64 << 10];
                while let Ok(n @ 1..) = back.read(&mut buf) {
                    if let Some(at) = *until.lock().unwrap() {
                        std::thread::sleep(at.saturating_duration_since(Instant::now()));
                    }
                    if to.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
            std::thread::spawn(move || {
                let (mut buf, mut passed) = (vec![0u8; 64 << 10], 0);
                while let Ok(n @ 1..) = client.read(&mut buf) {
                    if passed < after && passed + n >= after {
                        std::thread::sleep(stall);
                        *held.lock().unwrap() = Some(Instant::now() + hold);
                    }
                    passed += n;
                    if up.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
                let _ = up.shutdown(std::net::Shutdown::Write);
            });
        }
    });
    addr
}

/// A change that takes longer to upload than the idle timeout doesn't drop the connection: the
/// host has nothing to say until it is whole (#1382).
#[test]
fn a_slow_upload_outlasts_the_idle_timeout() {
    upload_keeps_the_connection(Duration::from_secs(1), Duration::from_millis(200), Duration::from_secs(3), Duration::ZERO);
}

/// An upload, even one too short to hold up a ping, leaves the host an idle period after it to
/// take it in and answer, though its silence outlasts the timeout meanwhile (#1382).
#[test]
fn the_host_has_an_idle_period_to_answer_an_upload() {
    upload_keeps_the_connection(Duration::from_secs(3), Duration::from_secs(1), Duration::from_millis(500), Duration::from_secs(3));
}

/// A guest with an `idle` timeout and a `keepalive` interval, whose uplink stalls for `stall`
/// partway through a large change and whose host's answers are then held for `hold`, sends what
/// follows that change and hears the host's answer on the same connection.
fn upload_keeps_the_connection(idle: Duration, keepalive: Duration, stall: Duration, hold: Duration) {
    let (mut host, mut hp, invite) = start();
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let slow = stalled_uplink(addr, 1 << 20, stall, hold);
    let slow = Invite { server: crate::invite::Endpoint::plain(slow.to_string()), ..invite };
    let mut cfg = quick(GuestConfig::new(slow, "Ada".into()));
    cfg.limits.idle_timeout = idle;
    cfg.limits.keepalive = keepalive;
    let probe = Probe::new();
    let g = Guest::start(cfg, probe.inbox.clone()).unwrap();
    let mut gp = probe;
    // Ready: it sends now (a message given while it is still joining is left to the sync client).
    gp.wait("ready", |e| e.iter().any(|e| matches!(e, Event::Signal(_, s) if s.kind == Signal::READY)));
    let ada = gp.me();
    // Larger than what the system buffers, so the writer is still sending it through the stall
    // (the host reads it whole, then drops it as oversized); what follows it on the same
    // connection arrives only if that connection lasted.
    g.send(ClientMsg::Signal(Signal::chat(&"x".repeat(15 << 20))));
    g.send(ClientMsg::Signal(Signal::chat("hi")));
    hp.wait("what followed the upload", |e| e.iter().any(|e| matches!(e, Event::Signal(id, s) if *id == ada && s.text == "hi")));
    host.send(ClientMsg::Signal(Signal::chat("back")));
    gp.wait("the host's answer", |e| e.iter().any(|e| matches!(e, Event::Signal(_, s) if s.text == "back")));
    assert!(!gp.events.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { .. }))), "{:?}", gp.events);
    host.stop();
}

/// The document in a welcome is compressed only for a client whose hello says it reads that; a
/// client from before gets it as it always did (#1665).
#[test]
fn welcomes_are_packed_only_for_clients_that_read_them() {
    // A fixture of this test's own, so the page's minted token is known exactly.
    let mut doc = Document::new("Shared file");
    doc.repair();
    let page = doc.first_page().unwrap();
    let page_guid = doc.node(page).unwrap().guid;
    let probe = Probe::new();
    let cfg = HostConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        any_port_if_taken: false,
        file: FILE.into(),
        token: TOKEN.into(),
        view_token: None,
        comment_token: None,
        doc,
        name: "Hana".into(),
        limits: fast_limits(),
        core: Limits::default(),
        tls: false,
    };
    let mut host = Host::start(cfg, probe.inbox.clone()).unwrap();
    let invite = Invite { server: host.endpoint(host.addr().to_string()), file: FILE.into(), token: TOKEN.into() };
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut old = Raw::connect(addr);
    let ClientMsg::Hello(h) = Client::hello(FILE, TOKEN, "Old", "") else { panic!("not a hello") };
    assert!(old.send(&ClientMsg::Hello(Hello { client_version: "0.12.1 signals hosting comments".into(), ..h.clone() })));
    let Some(ServerMsg::Welcome { catch_up: CatchUp::Snapshot(plain), guid_capable: old_capable, .. }) = old.next() else {
        panic!("no plain welcome")
    };
    assert!(!old_capable, "the legacy welcome carries no token capability");
    // Wire-level, before any replay: the plain snapshot contains no token property at all.
    assert!(
        plain.iter().all(|c| match c {
            figcraft_collab::Change::Create { props, .. } => props.iter().all(|(p, _)| *p != figcraft_collab::Prop::Guid),
            figcraft_collab::Change::Set { prop, .. } => *prop != figcraft_collab::Prop::Guid,
            _ => true,
        }),
        "no Guid property in the legacy snapshot: {plain:?}"
    );
    let mut mid = Raw::connect(addr);
    assert!(mid.send(&ClientMsg::Hello(Hello { client_version: "0.18.1 signals hosting comments packed design-review branches".into(), ..h })));
    let Some(mut packed_welcome @ ServerMsg::Welcome { catch_up: CatchUp::Packed(_), .. }) = mid.next() else { panic!("no packed welcome") };
    message::unpack(&mut packed_welcome, 64 << 20).unwrap();
    assert!(matches!(packed_welcome, ServerMsg::Welcome { catch_up: CatchUp::Snapshot(s), .. } if s == plain), "the same document");
    let mut new = Raw::hello(addr, TOKEN);
    let Some(mut delta_welcome @ ServerMsg::Welcome { catch_up: CatchUp::DeltaSnapshot(_), guid_capable: new_capable, .. }) = new.next() else {
        panic!("no delta snapshot welcome")
    };
    assert!(new_capable, "the capable welcome carries the token capability");
    message::unpack(&mut delta_welcome, 64 << 20).unwrap();
    let delta_doc = Client::join(delta_welcome).unwrap().document().clone();
    let plain_doc = figcraft_collab::Replica::from_snapshot(plain).unwrap().document().clone();
    // The capable peer's delta snapshot carries the layers' tokens whole; the older peer's plain
    // snapshot has them stripped, so its replay derives its own. Strict equality (tokens
    // included) is the capable peer's contract — pinned here against the packed snapshot's
    // stripped form rebuilt tokenlessly — while the legacy peer agrees on the design.
    let tokenless = |doc: &Document| {
        let mut doc = doc.clone();
        for id in doc.ids().collect::<Vec<_>>() {
            if let Some(n) = doc.node_mut(id) {
                n.guid = NodeGuid::ZERO;
            }
        }
        doc
    };
    assert_eq!(delta_doc.node(page).unwrap().guid, page_guid, "the delta snapshot carries the exact minted token, not a derived stand-in");
    assert_eq!(tokenless(&delta_doc), tokenless(&plain_doc), "same design in both welcomes, tokens aside");
    host.stop();
}

#[test]
fn signals_reach_only_clients_that_read_them_and_are_rate_limited() {
    let (mut host, mut hp, invite) = start();
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    hp.wait("the host's own ready", |e| e.iter().any(|e| matches!(e, Event::Signal(_, s) if s.kind == Signal::READY)));
    // A client from before signals: its hello doesn't announce them.
    let mut old = Raw::connect(addr);
    let ClientMsg::Hello(h) = Client::hello(FILE, TOKEN, "Old", "") else { panic!("not a hello") };
    assert!(old.send(&ClientMsg::Hello(Hello { client_version: "0.3.1".into(), ..h })));
    assert!(matches!(old.next(), Some(ServerMsg::Welcome { .. })));
    let mut new = Raw::hello(addr, TOKEN);
    let Some(ServerMsg::Welcome { client_id: me, .. }) = new.next() else { panic!("no welcome") };
    assert_eq!(new.next(), Some(ServerMsg::Signal { client_id: me, signal: Signal::ready() }));
    // The host chats, then moves its pointer: the old client gets the pointer only.
    host.send(ClientMsg::Signal(Signal::chat("hi")));
    host.presence(presence(1.0, 2.0));
    let until_presence = |r: &mut Raw| {
        let mut got = Vec::new();
        loop {
            match r.next() {
                Some(ServerMsg::Presence { .. }) | None => return got,
                Some(m) => got.push(m),
            }
        }
    };
    let old_got = until_presence(&mut old);
    assert!(!old_got.iter().any(|m| matches!(m, ServerMsg::Signal { .. })), "{old_got:?}");
    let new_got = until_presence(&mut new);
    let hana = host.me().client_id;
    assert!(new_got.contains(&ServerMsg::Signal { client_id: hana, signal: Signal::chat("hi") }), "{new_got:?}");
    // A flood of signals: the excess is dropped (the connection stays), the host gets them cleaned.
    for i in 0..200 {
        assert!(new.send(&ClientMsg::Signal(Signal::chat(&format!("{i}\u{7}")))));
    }
    assert!(new.send(&ClientMsg::Presence(presence(3.0, 4.0))));
    hp.wait("the flood's end", |e| e.iter().any(|e| matches!(e, Event::Presence(id, _) if *id == me)));
    let chats: Vec<&Signal> = hp.events.iter().filter_map(|e| if let Event::Signal(id, s) = e { (*id == me).then_some(s) } else { None }).collect();
    assert!(chats.len() >= 40 && chats.len() < 200, "{} of 200 got through", chats.len());
    assert!(chats.iter().all(|s| s.kind == Signal::CHAT && s.text.ends_with(' ')), "cleaned on the way");
    assert!(new.send(&ClientMsg::Ping));
    assert_eq!(until_presence_or_pong(&mut new), Some(ServerMsg::Pong), "still connected");
    host.stop();
}

#[test]
fn emotes_go_round_a_session_and_a_flood_of_them_is_held_back() {
    let (mut host, mut hp, invite) = start();
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    hp.wait("the host's own ready", |e| e.iter().any(|e| matches!(e, Event::Signal(_, s) if s.kind == Signal::READY)));
    let mut ada = Raw::hello(addr, TOKEN);
    let Some(ServerMsg::Welcome { client_id: me, .. }) = ada.next() else { panic!("no welcome") };
    assert_eq!(ada.next(), Some(ServerMsg::Signal { client_id: me, signal: Signal::ready() }));
    // The host's emote reaches Ada as it was sent.
    let page = NodeId(3);
    host.send(ClientMsg::Signal(Signal::emote("heart", page, 10.0, -20.5)));
    let hana = host.me().client_id;
    let got = loop {
        match ada.next() {
            Some(ServerMsg::Signal { client_id, signal }) if client_id == hana => break signal,
            Some(_) => {}
            None => panic!("the emote never came"),
        }
    };
    assert_eq!(got.emote_of(), Some(("heart", page, 10.0, -20.5)));
    // Ada floods: the excess is dropped, the connection stays and what passes reads as emotes.
    for i in 0..200 {
        assert!(ada.send(&ClientMsg::Signal(Signal::emote("clap", page, f64::from(i), 0.0))));
    }
    assert!(ada.send(&ClientMsg::Presence(presence(3.0, 4.0))));
    hp.wait("the flood's end", |e| e.iter().any(|e| matches!(e, Event::Presence(id, _) if *id == me)));
    let emotes: Vec<&Signal> = hp.events.iter().filter_map(|e| if let Event::Signal(id, s) = e { (*id == me).then_some(s) } else { None }).collect();
    assert!(emotes.len() >= 40 && emotes.len() < 200, "{} of 200 got through", emotes.len());
    assert!(emotes.iter().all(|s| s.emote_of().is_some_and(|(kind, p, _, _)| kind == "clap" && p == page)));
    assert!(ada.send(&ClientMsg::Ping));
    assert_eq!(until_presence_or_pong(&mut ada), Some(ServerMsg::Pong), "still connected");
    host.stop();
}

/// The next message that isn't someone's presence or signal.
fn until_presence_or_pong(r: &mut Raw) -> Option<ServerMsg> {
    loop {
        match r.next() {
            Some(ServerMsg::Presence { .. } | ServerMsg::Signal { .. }) => {}
            m => return m,
        }
    }
}

#[test]
fn the_host_removes_someone_and_they_cant_come_back() {
    let (mut host, mut hp, invite) = start();
    let (_a, mut ap) = join(&invite, "Ada");
    let (b, mut bp) = join(&invite, "Bo");
    ap.wait("welcome", welcomed);
    bp.wait("welcome", welcomed);
    let (ada, bo) = (ap.me(), bp.me());
    connections_settle(&host, 2);
    // The host can't remove themselves, nor someone who isn't there: nothing happens.
    host.remove(host.me().client_id);
    host.remove(9999);
    host.remove(ada);
    // Ada is told the session is over for her (no reconnecting); the others see her leave.
    ap.wait("Ada removed", |e| e.iter().any(|e| matches!(e, Event::Ended { reason } if reason == REMOVED)));
    hp.wait("the host sees Ada leave", |e| e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == ada)));
    bp.wait("Bo sees Ada leave", |e| e.iter().any(|e| matches!(e, Event::PeerLeft(id) if *id == ada)));
    connections_settle(&host, 1);
    assert!(!ap.events.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { .. }))), "a removed guest doesn't reconnect");
    assert!(!hp.left().contains(&bo), "only Ada was removed");
    // Her address can't join again with the same invite (every guest here comes from 127.0.0.1).
    let (_again, mut againp) = join(&invite, "Ada");
    againp.wait("a refusal", |e| e.iter().any(|e| matches!(e, Event::Status(Status::Failed { reason }) if reason.contains("removed"))));
    assert!(!welcomed(&againp.events));
    // Bo, already in, stays and can still talk to the host.
    b.presence(presence(3.0, 4.0));
    hp.wait("Bo's cursor", |e| e.iter().any(|e| matches!(e, Event::Presence(id, _) if *id == bo)));
    host.stop();
    assert_eq!(host.connections(), 0);
}

/// A welcome larger than the guest takes says the file is too large to join.
#[test]
fn a_welcome_over_the_size_limit_says_the_file_is_too_large() {
    let mut doc = Document::new("B".repeat(1 << 20));
    doc.repair();
    let probe = Probe::new();
    let cfg = HostConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        any_port_if_taken: false,
        file: FILE.into(),
        token: TOKEN.into(),
        view_token: None,
        comment_token: None,
        doc,
        name: "Hana".into(),
        limits: fast_limits(),
        core: Limits::default(),
        tls: false,
    };
    let mut host = Host::start(cfg, probe.inbox.clone()).unwrap();
    let invite = Invite::new(host.addr().to_string(), FILE, TOKEN);

    let mut guest_cfg = quick(GuestConfig::new(invite, "Ada".into()));
    guest_cfg.limits = NetLimits { max_server_message: 1 << 20, ..fast_limits() };
    let mut gp = Probe::new();
    let _g = Guest::start(guest_cfg, gp.inbox.clone()).unwrap();
    let too_large = TOO_LARGE_TO_JOIN.replace("{mb}", "1");
    gp.wait("the file too large to join", |e| e.iter().any(|ev| matches!(ev, Event::Status(Status::Failed { reason }) if *reason == too_large)));
    assert!(!welcomed(&gp.events));
    host.stop();
}

/// How long a connection that never says hello stays open while `poke` sends it something every
/// 300 ms (told whether it's the first time); `None`: still open after 6 s. A thread of its own
/// reads the socket and notes when the host ends the stream, so pongs queued ahead of the close
/// and a slow poke loop don't delay it.
fn pre_hello_lifetime(mut poke: impl FnMut(&mut Raw, bool) -> bool) -> Option<Duration> {
    let (mut host, _hp, invite) = start_with(NetLimits { hello_timeout: Duration::from_secs(1), ..fast_limits() }, Limits::default());
    let addr: SocketAddr = invite.server.host.parse().unwrap();
    let mut r = Raw::connect(addr);
    let mut watch = r.0.get_ref().try_clone().unwrap();
    let t0 = Instant::now();
    let (ended_tx, ended) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut buf = [0u8; 1024];
        let until = Instant::now() + WAIT;
        loop {
            match watch.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) && Instant::now() < until => {}
                Err(_) => break,
            }
        }
        let _ = ended_tx.send(Instant::now());
    });
    let (mut closed, mut first) = (None, true);
    while t0.elapsed() < Duration::from_secs(6) {
        if !poke(&mut r, std::mem::take(&mut first)) {
            closed = Some(t0.elapsed());
            break;
        }
        if let Ok(at) = ended.recv_timeout(Duration::from_millis(300)) {
            closed = Some(at.saturating_duration_since(t0));
            break;
        }
    }
    host.stop();
    let _ = reader.join();
    closed
}

#[test]
fn pings_do_not_keep_a_connection_without_a_hello_alive() {
    let closed = pre_hello_lifetime(|r, _| r.0.send(Message::Ping(Bytes::new())).is_ok() && r.0.flush().is_ok());
    assert!(closed.is_some_and(|t| t < Duration::from_secs(3)), "pinged pre-hello connection survived: {closed:?}");
}

#[test]
fn a_hello_trickled_in_fragments_does_not_outlast_the_deadline() {
    // A binary message begun and never finished: one masked byte per frame, each in time for the
    // read timeout.
    let closed = pre_hello_lifetime(|r, first| r.0.get_mut().write_all(&[if first { 0x02 } else { 0x00 }, 0x81, 0, 0, 0, 0, b'x']).is_ok());
    assert!(closed.is_some_and(|t| t < Duration::from_secs(3)), "trickled pre-hello connection survived: {closed:?}");
}
