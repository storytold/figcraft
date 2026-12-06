//! [`NetLink`]: the engine's [`LiveLink`] over the network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use figcraft_collab::code;
use figcraft_collab::message::{Access, Admin, AdminReply, ClientMsg, LibraryReply, LibraryReq, PluginReply, PluginReq};
use figcraft_engine::live::{
    Bind, Event, HostInfo, HostOptions, HttpResponse, LiveLink, NO_SESSION, NetReply, NetRequest, PageInfo, Presence, PublishOptions, Published,
    Reach, Resume, Role, SessionId, SessionInfo, Shared, WayIn, WebPage,
};

use crate::guest::{Guest, GuestConfig, Publish, upload_file};
use crate::host::{Host, HostConfig};
use crate::inbox::{Inbox, Waker};
use crate::invite::{Endpoint, Invite, Lookup};
use crate::manage;
use crate::net::NetLimits;
use crate::requests;
use crate::sessions::Sessions;
use crate::token;

/// The port a hosted session tries first.
pub const DEFAULT_PORT: u16 = 47900;

/// How long a request to a server (outside a session) waits for its connection.
const CONNECT: Duration = Duration::from_secs(5);

enum Active {
    Host(Host),
    Guest(Guest),
}

impl Active {
    /// Stop hosting, or leave.
    fn end(self) {
        match self {
            Active::Host(mut h) => h.stop(),
            Active::Guest(mut g) => g.leave(),
        }
    }
}

/// [`probe`] each of `links` at once, each on a thread of its own: as long as the slowest one,
/// not all of them together. A link whose thread can't start can't be told.
fn probe_all(links: &[String], limits: &NetLimits) -> Vec<Option<Reach>> {
    std::thread::scope(|scope| {
        let checks: Vec<_> =
            links.iter().map(|link| std::thread::Builder::new().name("probe".into()).spawn_scoped(scope, || probe(link, limits)).ok()).collect();
        checks.into_iter().map(|check| check?.join().ok()).collect()
    })
}

/// Whether the server of invite link `link` can be reached: it answers `/healthz` with `200` (a
/// proxy in front of a server that's down says otherwise). When it doesn't, whether this computer has a
/// network tells a server that is down from being offline, without asking anyone else.
fn probe(link: &str, limits: &NetLimits) -> Reach {
    let invite = crate::invite::Invite::parse(link).ok();
    if invite.as_ref().is_some_and(|invite| healthy(&invite.server, limits)) {
        Reach::Online
    } else {
        let server = invite.as_ref().and_then(|i| route_to(&i.server.host));
        unanswered(&[server, lan_ip(), lan_ip6()], invite.is_some_and(|i| i.loopback()))
    }
}

/// The address the route to any of `host`'s (`host:port`) addresses leaves by, if this computer
/// has one: a network with no default route still reaches a server on it.
fn route_to(host: &str) -> Option<IpAddr> {
    std::net::ToSocketAddrs::to_socket_addrs(host).ok()?.find_map(|addr| {
        let any = if addr.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
        route_ip(any, &[&addr.to_string()])
    })
}

/// A server that didn't answer: down when this computer has a route (`routes`: to the server, or
/// of either family) or the server is on this computer (`loopback`), else this computer is offline.
fn unanswered(routes: &[Option<IpAddr>], loopback: bool) -> Reach {
    if loopback || routes.iter().any(Option::is_some) { Reach::ServerDown } else { Reach::NoNetwork }
}

/// Read the start of an answer into `head`, however the network splits it: until `head` is full,
/// the status line has ended or the other end closes. How many bytes it read.
fn read_status(rd: &mut impl std::io::Read, head: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < head.len() && !head[..n].contains(&b'\n') {
        match rd.read(&mut head[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

/// `server` answers a health check.
fn healthy(server: &crate::invite::Endpoint, limits: &NetLimits) -> bool {
    use std::io::Write;
    let Ok((mut rd, mut wr, sock)) = crate::net::open(server, CONNECT, limits) else { return false };
    let request = format!("GET {}healthz HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", server.path, server.host);
    // One deadline for all of it: a server that sends a byte now and then doesn't hold up the others.
    rd.read_until(Some(std::time::Instant::now() + CONNECT));
    let mut head = [0u8; 16];
    let read = wr.write_all(request.as_bytes()).and_then(|()| wr.flush()).and_then(|()| read_status(&mut rd, &mut head));
    crate::net::shutdown(&sock);
    let Ok(n) = read else { return false };
    let status = String::from_utf8_lossy(&head[..n]);
    status.starts_with("HTTP/") && status.split_whitespace().nth(1) == Some("200")
}

/// Hosts and joins sessions, any number at once (one per open document).
pub struct NetLink {
    limits: NetLimits,
    sessions: Sessions<Active>,
    /// Tweaks for joining (tests shorten the reconnect pauses).
    guest: fn(GuestConfig) -> GuestConfig,
    /// Answers to requests sent in the background (outlives sessions).
    libraries: Inbox,
    /// Background library requests are out.
    fetching: Arc<AtomicBool>,
}

impl NetLink {
    /// `wake` is called (from network threads) whenever something arrives for the UI.
    pub fn new(wake: Waker) -> Self {
        let libraries = Inbox::new(wake.clone());
        Self { limits: NetLimits::default(), sessions: Sessions::new(wake), guest: |c| c, libraries, fetching: Arc::default() }
    }

    /// With other transport limits.
    pub fn with_limits(mut self, limits: NetLimits) -> Self {
        self.limits = limits;
        self
    }

    /// With joins configured by `f` (reconnect pauses, attempts).
    pub fn with_guest_config(mut self, f: fn(GuestConfig) -> GuestConfig) -> Self {
        self.guest = f;
        self
    }

    /// How this link joins `invite` (after asking its server about `lookup`, if there is one).
    fn guest_config(&self, invite: Invite, lookup: Option<Lookup>, name: &str) -> GuestConfig {
        let mut cfg = (self.guest)(GuestConfig { lookup, ..GuestConfig::new(invite, name.to_string()) });
        cfg.limits = self.limits;
        cfg
    }

    /// The running host of session `session`, if it is hosted here.
    pub fn host_handle(&self, session: SessionId) -> Option<&Host> {
        match self.sessions.get(session) {
            Some(Active::Host(h)) => Some(h),
            _ => None,
        }
    }

    /// Session `session` started (one that had the id ends).
    fn started(&mut self, session: SessionId, active: Active, inbox: Inbox) {
        if let Some(old) = self.sessions.insert(session, active, inbox) {
            old.end();
        }
    }
}

/// A new secret for a hosted session: one a join code can carry (`short`: 44 bits, see
/// `figcraft_collab::code`), else a full one.
fn session_secret(short: bool) -> Result<String, String> {
    match short {
        true => Ok(code::Local::new(Ipv4Addr::UNSPECIFIED, 0, token::random()?).token()),
        false => token::secret(),
    }
}

/// A view-only secret for a session whose edit secret is `edit`: of the same kind, never the same.
fn view_secret(short: bool, edit: &str) -> Result<String, String> {
    for _ in 0..3 {
        let view = session_secret(short)?;
        if view != edit {
            return Ok(view);
        }
    }
    Err("couldn't make a view-only secret".into())
}

/// This machine's address on the local network: the interface the default route leaves by (no
/// packet is sent).
pub fn lan_ip() -> Option<IpAddr> {
    // Documentation and private ranges: only the route matters.
    route_ip(Ipv4Addr::UNSPECIFIED.into(), &["192.0.2.1:9", "10.255.255.255:9"])
}

/// [`lan_ip`] for IPv6.
fn lan_ip6() -> Option<IpAddr> {
    // Documentation and unique local ranges, as for IPv4.
    route_ip(Ipv6Addr::UNSPECIFIED.into(), &["[2001:db8::1]:9", "[fd00::1]:9"])
}

/// The address of `any`'s family that the route to the first of `probes` that has one leaves by
/// (no packet is sent): never a loopback, unspecified or IPv6 link-local one, which others can't
/// reach this machine at.
fn route_ip(any: IpAddr, probes: &[&str]) -> Option<IpAddr> {
    let sock = UdpSocket::bind(SocketAddr::new(any, 0)).ok()?;
    probes.iter().find_map(|probe| {
        sock.connect(probe).ok()?;
        let ip = sock.local_addr().ok()?.ip();
        let link_local = matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local());
        (!ip.is_loopback() && !ip.is_unspecified() && !link_local).then_some(ip)
    })
}

/// Where others reach a session listening on `addr`: `addr` itself, or for a listener on every
/// interface (`0.0.0.0`, `::`) this machine's local network address of the same family (its
/// loopback without one), on the same port. Links name it; the listener keeps every interface.
pub(crate) fn reachable(addr: SocketAddr) -> SocketAddr {
    let ip = match addr.ip() {
        ip if !ip.is_unspecified() => ip,
        IpAddr::V4(_) => lan_ip().unwrap_or(Ipv4Addr::LOCALHOST.into()),
        IpAddr::V6(_) => lan_ip6().unwrap_or(Ipv6Addr::LOCALHOST.into()),
    };
    SocketAddr::new(ip, addr.port())
}

/// `server` is within one of the automation allowlist's servers (each without a query or key).
fn allowed(server: &Endpoint, allowed_servers: &[String]) -> bool {
    allowed_servers.iter().any(|allowed| Endpoint::parse(allowed).is_ok_and(|(endpoint, query)| query.is_empty() && server.is_within(&endpoint)))
}

impl LiveLink for NetLink {
    fn automation_join_allowed(&self, link: &str, allowed_servers: &[String]) -> bool {
        Invite::parse_join(link).is_ok_and(|(invite, _)| allowed(&invite.server, allowed_servers))
    }

    fn automation_server_allowed(&self, server: &str, allowed_servers: &[String]) -> bool {
        Endpoint::parse(server).is_ok_and(|(endpoint, _)| allowed(&endpoint, allowed_servers))
    }

    /// Host the open file on `o.bind`: a join code's short secret when `o.short`, and a second,
    /// view-only secret with its invite link when `o.view`.
    fn host(&mut self, session: SessionId, o: HostOptions) -> Result<SessionInfo, String> {
        let ip = match o.bind {
            Bind::Local => IpAddr::V4(Ipv4Addr::LOCALHOST),
            Bind::Lan => lan_ip().ok_or("this machine has no local network address (connect to a network, or share on this machine only)")?,
            Bind::Addr(ip) => ip,
        };
        // A session shared with a join code: its secret is short enough to be typed with the
        // address (see `figcraft_collab::code`); the code and the invite link name the same session.
        let file = if o.short { code::LOCAL_FILE.to_string() } else { token::file_id()? };
        let token = session_secret(o.short)?;
        // A way in for looking only: a second secret of the same kind, never the edit one.
        let view_token = o.view.then(|| view_secret(o.short, &token)).transpose()?;
        let inbox = self.sessions.inbox();
        let doc = (*o.doc).clone();
        let pages = doc.pages.iter().map(|p| PageInfo { id: p.0, name: doc.node(*p).map(|n| n.name.clone()).unwrap_or_default() }).collect();
        let file_name = doc.name.clone();
        let cfg = HostConfig {
            addr: SocketAddr::new(ip, o.port.unwrap_or(DEFAULT_PORT)),
            any_port_if_taken: o.port.is_none(),
            file: file.clone(),
            token: token.clone(),
            view_token: view_token.clone(),
            doc,
            name: o.name,
            limits: self.limits,
            core: figcraft_collab::Limits::default(),
            // Reachable from other machines: the token mustn't cross the network in the clear, so
            // the session serves TLS to its own certificate, which its links pin. A session with a
            // join code stays plain: a code has no room for the pin, and the code's joiners would
            // fail against TLS (and share the token with the link's).
            tls: !ip.is_loopback() && !o.short,
        };
        let host = Host::start(cfg, inbox.clone()).map_err(|e| format!("can't listen on {ip}: {e}"))?;
        // Listening on every interface (`0.0.0.0`, `::`), the links name an address others reach.
        let at = reachable(host.addr()).to_string();
        let server = host.endpoint(at.clone());
        let view =
            view_token.map(|v| Invite { server: server.clone(), file: file.clone(), token: v }).map(|v| WayIn { link: v.link(), url: v.url() });
        let invite = Invite { server, file, token };
        let info = SessionInfo {
            role: Role::Host,
            me: host.me().client_id,
            name: host.me().name.clone(),
            color: host.me().color.clone(),
            file_name,
            pages,
            link: invite.link(),
            url: invite.url(),
            address: at,
            network: !ip.is_loopback(),
            access: Access::Edit,
            view,
        };
        self.started(session, Active::Host(host), inbox);
        Ok(info)
    }

    fn join(&mut self, session: SessionId, link: &str, name: &str) -> Result<(), String> {
        self.join_resuming(session, link, name, None)
    }

    fn join_resuming(&mut self, session: SessionId, link: &str, name: &str, resume: Option<Resume>) -> Result<(), String> {
        let (invite, lookup) = Invite::parse_join(link)?;
        let cfg = GuestConfig { resume, ..self.guest_config(invite, lookup, name) };
        let inbox = self.sessions.inbox();
        let guest = Guest::start(cfg, inbox.clone()).map_err(|e| format!("can't start the connection: {e}"))?;
        self.started(session, Active::Guest(guest), inbox);
        Ok(())
    }

    fn publish(&mut self, session: SessionId, o: PublishOptions) -> Result<(), String> {
        let (server, query) = Endpoint::parse(&o.server)?;
        // Without a key: as anyone may, when the server is open to the public (it says if not).
        let key = requests::server_key(o.key, query);
        requests::key_over_tls(&server, key.as_deref())?;
        // Until the upload is done the invite names only the server.
        let cfg = self.guest_config(Invite { server: server.clone(), file: String::new(), token: String::new() }, None, &o.me);
        let inbox = self.sessions.inbox();
        let job = Publish { server, key, name: o.name, doc: o.doc, share: o.share };
        let guest = Guest::publish(job, cfg, inbox.clone()).map_err(|e| format!("can't start the connection: {e}"))?;
        self.started(session, Active::Guest(guest), inbox);
        Ok(())
    }

    fn upload(&mut self, o: PublishOptions) -> Result<Published, String> {
        upload(o, &self.limits)
    }

    fn library(&mut self, link: &str, req: LibraryReq) -> Result<LibraryReply, String> {
        manage::library(link, req, &self.limits, CONNECT)
    }

    fn plugins(&mut self, server: &str, req: PluginReq) -> Result<PluginReply, String> {
        plugins(server, req, &self.limits)
    }

    fn hosting(&mut self, server: &str, file: &str, owner: &str, req: Option<Admin>) -> Result<(HostInfo, Option<AdminReply>), String> {
        hosting(server, file, owner, req, &self.limits)
    }

    fn share(&mut self, server: &str, file: &str, owner: &str, revoke: &[String], create: bool) -> Result<Option<Shared>, String> {
        share(server, file, owner, revoke, create, &self.limits)
    }

    fn web(&mut self, url: &str) -> Result<WebPage, String> {
        crate::fetch::web(url)
    }

    fn http(&mut self, url: &str, method: &str) -> Result<HttpResponse, String> {
        crate::fetch::http(url, method)
    }

    fn probe(&mut self, links: &[String]) -> Vec<Option<Reach>> {
        probe_all(links, &self.limits)
    }

    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        let (inbox, limits) = (self.libraries.clone(), self.limits);
        let (failed, failure) = (inbox.clone(), req.failure());
        let spawned = std::thread::Builder::new().name("server-request".into()).spawn(move || {
            let reply = match req {
                NetRequest::Probe { links } => NetReply::Probe(probe_all(&links, &limits)),
                NetRequest::Plugins { server, req } => NetReply::Plugins(plugins(&server, req, &limits)),
                NetRequest::Library { link, req } => NetReply::Library(manage::library(&link, req, &limits, CONNECT)),
                NetRequest::Upload(o) => NetReply::Upload(upload(o, &limits)),
                NetRequest::Hosting { server, file, owner, req } => NetReply::Hosting(hosting(&server, &file, &owner, req, &limits)),
                NetRequest::Share { server, file, owner, revoke, create } => NetReply::Share(share(&server, &file, &owner, &revoke, create, &limits)),
                NetRequest::Web { url } => NetReply::Web(crate::fetch::web(&url)),
                NetRequest::Http { url, method } => NetReply::Http(crate::fetch::http(&url, &method)),
            };
            inbox.push(Event::Net { job, reply: Box::new(reply) });
        });
        if let Err(e) = spawned {
            failed.push(Event::Net { job, reply: Box::new(failure(format!("can't start a thread for the request: {e}"))) });
        }
        true
    }

    fn library_background(&mut self, jobs: Vec<(String, LibraryReq)>) {
        if jobs.is_empty() || self.fetching.swap(true, Ordering::SeqCst) {
            return;
        }
        let (inbox, fetching, limits) = (self.libraries.clone(), self.fetching.clone(), self.limits);
        let spawned = std::thread::Builder::new().name("library-fetch".into()).spawn(move || {
            for (link, req) in jobs {
                // A report's answer says nothing about the library (and an older server refuses it).
                let report = matches!(
                    req,
                    LibraryReq::ReportDetached(_) | LibraryReq::ReportInserted(_) | LibraryReq::ReportAssets(_) | LibraryReq::ReportAssetActions(_)
                );
                let reply = manage::library(&link, req, &limits, CONNECT);
                if !report {
                    inbox.push(Event::Library { link, reply });
                }
            }
            fetching.store(false, Ordering::SeqCst);
        });
        if let Err(e) = spawned {
            log::warn!("team libraries: can't start a thread: {e}");
            self.fetching.store(false, Ordering::SeqCst);
        }
    }

    fn remove(&mut self, session: SessionId, client: u32) -> Result<(), String> {
        match self.sessions.get(session) {
            Some(Active::Host(h)) if h.me().client_id == client => Err("you can't remove yourself: stop the session instead".into()),
            Some(Active::Host(h)) => {
                h.remove(client);
                Ok(())
            }
            Some(Active::Guest(_)) => Err("only the person hosting can remove people from this session".into()),
            None => Err("this session is over".into()),
        }
    }

    fn leave(&mut self, session: SessionId) {
        if let Some(active) = self.sessions.remove(session) {
            active.end();
        }
    }

    fn retry(&mut self, session: SessionId) {
        if let Some(Active::Guest(g)) = self.sessions.get(session) {
            g.retry();
        }
    }

    fn presence(&mut self, session: SessionId, p: &Presence) {
        match self.sessions.get(session) {
            Some(Active::Host(h)) => h.presence(p.clone()),
            Some(Active::Guest(g)) => g.presence(p.clone()),
            None => {}
        }
    }

    fn send(&mut self, session: SessionId, msg: ClientMsg) {
        match self.sessions.get(session) {
            Some(Active::Host(h)) => h.send(msg),
            Some(Active::Guest(g)) => g.send(msg),
            None => {}
        }
    }

    fn poll(&mut self) -> Vec<(SessionId, Event)> {
        let mut out: Vec<(SessionId, Event)> = self.libraries.drain().into_iter().map(|e| (NO_SESSION, e)).collect();
        out.extend(self.sessions.poll());
        out
    }
}

/// Keep `o.doc` on a server as a new file (see [`LiveLink::upload`]).
fn upload(o: PublishOptions, limits: &NetLimits) -> Result<Published, String> {
    let (server, query) = Endpoint::parse(&o.server)?;
    let key = requests::server_key(o.key, query)
        .ok_or("the server address needs the server's key (ws://host:port/?key=…; `figcraft-server key` prints it)")?;
    requests::key_over_tls(&server, Some(&key))?;
    upload_file(&server, Some(&key), &o.name, &o.doc, limits, CONNECT).map(|(_, published, _)| published)
}

/// What the server at `server` says about its hosting, and its answer to `req` about `file` with
/// its owner token (see [`LiveLink::hosting`]). A new link comes back whole, in place of its token.
/// A request without an owner token whose address carries the server's key goes as the server's
/// operator instead, on a connection that says nothing about the hosting.
fn hosting(server: &str, file: &str, owner: &str, req: Option<Admin>, limits: &NetLimits) -> Result<(HostInfo, Option<AdminReply>), String> {
    let (endpoint, query) = Endpoint::parse(server)?;
    if let Some(key) = requests::operator_key(owner, req.as_ref(), query) {
        requests::key_over_tls(&endpoint, Some(&key))?;
        let replies = manage::request(&endpoint, &key, req.into_iter().collect(), limits, CONNECT)?;
        return Ok((HostInfo::default(), requests::hosted(&endpoint, replies.into_iter().next())));
    }
    let (info, replies) = manage::hosting(&endpoint, file, owner, req.into_iter().collect(), limits, CONNECT)?;
    Ok((info, requests::hosted(&endpoint, replies.into_iter().next())))
}

/// See [`LiveLink::share`]: as the server's operator when the address carries its key, else as
/// the file's owner.
fn share(server: &str, file: &str, owner: &str, revoke: &[String], create: bool, limits: &NetLimits) -> Result<Option<Shared>, String> {
    let (endpoint, query) = Endpoint::parse(server)?;
    let key = requests::server_key(None, query);
    requests::key_over_tls(&endpoint, key.as_deref())?;
    manage::share(&endpoint, key.as_deref(), file, owner, revoke, create, limits, CONNECT)
}

/// One request to the plugin directory at `server` (its key in the address's query, if any).
fn plugins(server: &str, req: PluginReq, limits: &NetLimits) -> Result<PluginReply, String> {
    let (server, query) = Endpoint::parse(server)?;
    let key = query.into_iter().find(|(k, _)| k == "key").map(|(_, v)| v).unwrap_or_default();
    requests::key_over_tls(&server, Some(&key))?;
    manage::plugins(&server, key.trim(), req, limits, CONNECT)
}

impl Drop for NetLink {
    fn drop(&mut self) {
        for id in self.sessions.ids() {
            self.leave(id);
        }
    }
}

#[cfg(test)]
mod probe_tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// An address that answers every connection with `answer`, and the request it got.
    fn answering(answer: &'static str) -> (std::net::SocketAddr, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 512];
            let n = s.read(&mut buf).unwrap();
            s.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        (addr, t)
    }

    fn link(addr: std::net::SocketAddr) -> String {
        format!("figcraft://join?host={addr}&file=f&token=secret0123456789ab")
    }

    #[test]
    fn a_server_that_answers_is_online_and_never_gets_the_token() {
        let (addr, t) = answering("HTTP/1.1 200 OK\r\n\r\nok");
        assert_eq!(probe(&link(addr), &NetLimits::default()), Reach::Online);
        let asked = t.join().unwrap();
        assert!(asked.starts_with("GET /healthz HTTP/1.1"), "{asked}");
        assert!(!asked.contains("secret"), "{asked}");
    }

    #[test]
    fn an_answer_split_by_the_network_is_read_whole() {
        struct Pieces(Vec<&'static [u8]>);
        impl Read for Pieces {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let Some(piece) = self.0.pop() else { return Ok(0) };
                let n = piece.len().min(buf.len());
                buf[..n].copy_from_slice(&piece[..n]);
                Ok(n)
            }
        }
        let mut head = [0u8; 16];
        let n = read_status(&mut Pieces(vec![b"1 200 OK\r\n", b"TP/1.", b"HT"]), &mut head).unwrap();
        assert_eq!(&head[..n], b"HTTP/1.1 200 OK\r");
        let n = read_status(&mut Pieces(vec![b"HT"]), &mut head).unwrap();
        assert_eq!(n, 2, "the other end closed");
    }

    #[test]
    fn a_proxy_saying_its_server_is_down_counts_as_down() {
        for answer in ["HTTP/1.1 502 Bad Gateway\r\n\r\n", "HTTP/1.1 503 Unavailable\r\n\r\n", "HTTP/1.1 404 Not Found\r\n\r\n"] {
            let (addr, t) = answering(answer);
            assert_eq!(probe(&link(addr), &NetLimits::default()), Reach::ServerDown, "{answer}");
            t.join().unwrap();
        }
    }

    #[test]
    fn a_network_of_either_family_makes_a_silent_server_down_not_offline() {
        let v6: IpAddr = "2001:db8::5".parse().unwrap();
        assert_eq!(unanswered(&[None, Some(v6)], false), Reach::ServerDown, "IPv6 only");
        assert_eq!(unanswered(&[Some(Ipv4Addr::new(192, 168, 1, 5).into()), None], false), Reach::ServerDown);
        assert_eq!(unanswered(&[None, None], false), Reach::NoNetwork);
        assert_eq!(unanswered(&[None, None], true), Reach::ServerDown, "on this computer");
    }

    /// An agent's `collab.joinedFiles {refresh}` runs without the UI's background thread: it still
    /// asks the server.
    #[test]
    fn a_refresh_outside_the_ui_asks_the_server_too() {
        let (addr, t) = answering("HTTP/1.1 200 OK\r\n\r\nok");
        let mut s = figcraft_engine::Session::new();
        s.live.install(Box::new(NetLink::new(std::sync::Arc::new(|| {}))));
        s.prefs.joined_files =
            vec![figcraft_engine::joined::JoinedFile { address: addr.to_string(), file: "f".into(), link: link(addr), ..Default::default() }];
        let listed = s.execute("collab.joinedFiles", &serde_json::json!({"refresh": true})).unwrap();
        assert_eq!(listed["files"][0]["reach"], "online", "{listed}");
        t.join().unwrap();
    }

    /// A refresh doesn't wait for one server before asking the next: these answer only once all
    /// of them have been asked, so checked in turn the first would time out.
    #[test]
    fn servers_are_checked_at_once() {
        let all_asked = std::sync::Arc::new(std::sync::Barrier::new(3));
        let links: Vec<String> = (0..3)
            .map(|_| {
                let l = TcpListener::bind("127.0.0.1:0").unwrap();
                let addr = l.local_addr().unwrap();
                let all_asked = all_asked.clone();
                std::thread::spawn(move || {
                    let (mut s, _) = l.accept().unwrap();
                    let _ = s.read(&mut [0u8; 512]);
                    all_asked.wait();
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK

ok",
                    );
                });
                link(addr)
            })
            .collect();
        assert_eq!(probe_all(&links, &NetLimits::default()), vec![Some(Reach::Online); 3]);
    }

    #[test]
    fn nothing_listening_on_this_machine_is_a_server_down_with_or_without_a_network() {
        let addr = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert_eq!(probe(&link(addr), &NetLimits::default()), Reach::ServerDown);
    }
}
