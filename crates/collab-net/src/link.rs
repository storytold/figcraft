//! [`NetLink`]: the engine's [`LiveLink`] over the network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use figcraft_collab::code;
use figcraft_collab::message::{Access, Admin, AdminReply, ClientMsg, LibraryReply, LibraryReq, PluginReply, PluginReq};
use figcraft_engine::live::{
    Bind, Event, HostInfo, HostOptions, HttpResponse, Invitation, LiveLink, NO_SESSION, NetReply, NetRequest, PageInfo, Presence, PublishOptions,
    Published, Resume, Role, SessionId, SessionInfo, Shared, WayIn, WebPage,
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
    Host(Box<Host>),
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
    /// Wakes the UI: also once background library requests are done, so what waited for them
    /// (fetches a library notice asked for) goes at once, though the last request said nothing.
    wake: Waker,
    /// What ended sessions left to do on a router was waited for ([`LiveLink::finish`]).
    finished: bool,
}

/// Most connections one address may hold to a private session hosted for other machines, and how
/// many of all connections only sessions may take. A private session can be opened to the internet
/// (`collab.outside`), where one address could otherwise hold every connection, reopening each as
/// its hello times out, and keep the people invited out.
/// shortcut: people behind one shared address (an office) count as one address, so at most this
/// many of them join from there; raise it, or count per invite, if that turns out to matter.
const PRIVATE_PER_ADDRESS: usize = 4;
const PRIVATE_RESERVE: usize = 8;

/// The limits a private session listening on `ip` is hosted with: `base`, with a share per address
/// where `base` has none. One on this computer only is reached by nobody else, and keeps `base`.
pub(crate) fn private_limits(base: NetLimits, ip: IpAddr) -> NetLimits {
    if ip.is_loopback() {
        return base;
    }
    let max_per_address = if base.max_per_address == 0 { PRIVATE_PER_ADDRESS } else { base.max_per_address };
    NetLimits { max_per_address, reserve_for_sessions: base.reserve_for_sessions.max(PRIVATE_RESERVE), ..base }
}

impl NetLink {
    /// `wake` is called (from network threads) whenever something arrives for the UI.
    pub fn new(wake: Waker) -> Self {
        let libraries = Inbox::new(wake.clone());
        Self {
            limits: NetLimits::default(),
            sessions: Sessions::new(wake.clone()),
            guest: |c| c,
            libraries,
            fetching: Arc::default(),
            wake,
            finished: false,
        }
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

    #[cfg(test)]
    pub(crate) fn host_handle_mut(&mut self, session: SessionId) -> Option<&mut Host> {
        match self.sessions.get_mut(session) {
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

/// Another secret (`what`: view-only, comment) for a session whose secrets so far are `taken`: of
/// the same kind, never one of them.
fn other_secret(short: bool, taken: &[&str], what: &str) -> Result<String, String> {
    for _ in 0..3 {
        let other = session_secret(short)?;
        if !taken.contains(&other.as_str()) {
            return Ok(other);
        }
    }
    Err(format!("couldn't make a {what} secret"))
}

/// This machine's address on the local network: the interface the default route leaves by (no
/// packet is sent).
pub fn lan_ip() -> Option<IpAddr> {
    // Documentation and private ranges: only the route matters.
    route_ip(Ipv4Addr::UNSPECIFIED.into(), &["192.0.2.1:9", "10.255.255.255:9"])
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
        // Documentation and unique local ranges, as for IPv4.
        IpAddr::V6(_) => route_ip(Ipv6Addr::UNSPECIFIED.into(), &["[2001:db8::1]:9", "[fd00::1]:9"]).unwrap_or(Ipv6Addr::LOCALHOST.into()),
    };
    SocketAddr::new(ip, addr.port())
}

/// Where `invite` to private session `h` sends people: its address outside while the router lets
/// people in, and then its own address too, for someone on the same network (many routers don't
/// lead people inside back in through the address outside); else its own address only.
fn ways_in(h: &Host, invite: &Invite) -> (WayIn, Option<WayIn>) {
    let at = |at: SocketAddr| {
        let i = Invite { server: h.endpoint(at.to_string()), ..invite.clone() };
        WayIn { link: i.link(), url: i.url() }
    };
    match h.outside_address() {
        Some(outside) => (at(outside), Some(at(h.near_address()))),
        None => (at(h.near_address()), None),
    }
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
    /// view-only secret with its invite link when `o.view`, and a comment secret with its own when
    /// `o.comment`.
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
        let view_token = o.view.then(|| other_secret(o.short, &[&token], "view-only")).transpose()?;
        // A way in for looking and commenting: a third, never either of the others.
        let taken: Vec<&str> = std::iter::once(token.as_str()).chain(view_token.as_deref()).collect();
        let comment_token = o.comment.then(|| other_secret(o.short, &taken, "comment")).transpose()?;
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
            comment_token: comment_token.clone(),
            doc,
            name: o.name,
            limits: if o.private { private_limits(self.limits, ip) } else { self.limits },
            core: figcraft_collab::Limits::default(),
            // Reachable from other machines: the token mustn't cross the network in the clear, so
            // the session serves TLS to its own certificate, which its links pin. A session with a
            // join code stays plain: a code has no room for the pin, and the code's joiners would
            // fail against TLS (and share the token with the link's).
            tls: !ip.is_loopback() && !o.short,
            private: o.private,
        };
        let mut host = Host::start(cfg, inbox.clone()).map_err(|e| format!("can't listen on {ip}: {e}"))?;
        // What outlives sessions hears of a port the router keeps after this one is stopped.
        host.outlasting(self.libraries.clone());
        // Listening on every interface (`0.0.0.0`, `::`), the links name an address others reach.
        let at = reachable(host.addr()).to_string();
        let server = host.endpoint(at.clone());
        let way_in = |token: String| {
            let i = Invite { server: server.clone(), file: file.clone(), token };
            WayIn { link: i.link(), url: i.url() }
        };
        let (view, comment) = (view_token.map(way_in), comment_token.map(way_in));
        let invite = Invite { server, file, token };
        // A private session has no link of its own: each person gets an invite (`invite`).
        let (link, url) = if o.private { (String::new(), String::new()) } else { (invite.link(), invite.url()) };
        let info = SessionInfo {
            role: Role::Host,
            me: host.me().client_id,
            name: host.me().name.clone(),
            color: host.me().color.clone(),
            file_name,
            pages,
            link,
            url,
            address: at,
            network: !ip.is_loopback(),
            access: Access::Edit,
            view,
            comment,
        };
        self.started(session, Active::Host(Box::new(host)), inbox);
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
        let job = Publish { server, key, name: o.name, doc: o.doc, share: o.share, expires: o.expires };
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

    fn share(
        &mut self,
        server: &str,
        file: &str,
        owner: &str,
        revoke: &[String],
        create: bool,
        expires: Option<u64>,
    ) -> Result<Option<Shared>, String> {
        share(server, file, owner, revoke, create, expires, &self.limits)
    }

    fn web(&mut self, url: &str) -> Result<WebPage, String> {
        crate::fetch::web(url)
    }

    fn http(&mut self, url: &str, method: &str, headers: &[(String, String)], body: &[u8]) -> Result<HttpResponse, String> {
        crate::fetch::http(url, method, headers, body)
    }

    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        let (inbox, limits) = (self.libraries.clone(), self.limits);
        let (failed, failure) = (inbox.clone(), req.failure());
        let spawned = std::thread::Builder::new().name("server-request".into()).spawn(move || {
            let reply = match req {
                NetRequest::Plugins { server, req } => NetReply::Plugins(plugins(&server, req, &limits)),
                NetRequest::Library { link, req } => NetReply::Library(manage::library(&link, req, &limits, CONNECT)),
                NetRequest::Upload(o) => NetReply::Upload(upload(o, &limits)),
                NetRequest::Hosting { server, file, owner, req } => NetReply::Hosting(hosting(&server, &file, &owner, req, &limits)),
                NetRequest::Share { server, file, owner, revoke, create, expires } => {
                    NetReply::Share(share(&server, &file, &owner, &revoke, create, expires, &limits))
                }
                NetRequest::Web { url } => NetReply::Web(crate::fetch::web(&url)),
                NetRequest::Http { url, method, headers, body } => NetReply::Http(crate::fetch::http(&url, &method, &headers, &body)),
            };
            inbox.push(Event::Net { job, reply: Box::new(reply) });
        });
        if let Err(e) = spawned {
            failed.push(Event::Net { job, reply: Box::new(failure(format!("can't start a thread for the request: {e}"))) });
        }
        true
    }

    fn library_background(&mut self, jobs: Vec<(String, LibraryReq)>) -> bool {
        if jobs.is_empty() {
            return true;
        }
        if self.fetching.swap(true, Ordering::SeqCst) {
            return false;
        }
        let non_reports: Vec<String> = jobs.iter().filter(|(_, req)| !is_library_report(req)).map(|(link, _)| link.clone()).collect();
        let (inbox, fetching, limits, wake) = (self.libraries.clone(), self.fetching.clone(), self.limits, self.wake.clone());
        let spawned = std::thread::Builder::new().name("library-fetch".into()).spawn(move || {
            run_library_jobs(jobs, &inbox, &fetching, &wake, |link, req| manage::library(link, req, &limits, CONNECT));
        });
        if let Err(e) = spawned {
            log::warn!("team libraries: can't start a thread: {e}");
            fail_library_jobs(&self.libraries, &self.fetching, &self.wake, non_reports, &e);
        }
        true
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

    fn invite(&mut self, session: SessionId, access: Access) -> Result<Invitation, String> {
        let Some(Active::Host(h)) = self.sessions.get(session) else { return Err("this app doesn't host this session".into()) };
        let (id, token) = h.invite(access)?;
        let invite = Invite { server: h.endpoint(h.near_address().to_string()), file: h.file().to_string(), token };
        let (way, near) = ways_in(h, &invite);
        Ok(Invitation { id, access, way, near })
    }

    fn outside(&mut self, session: SessionId, open: bool) -> Result<u32, String> {
        let Some(Active::Host(h)) = self.sessions.get_mut(session) else { return Err("this app doesn't host this session".into()) };
        h.outside(open)
    }

    fn readdress(&mut self, session: SessionId, link: &str) -> Option<(WayIn, Option<WayIn>)> {
        let Some(Active::Host(h)) = self.sessions.get(session) else { return None };
        Some(ways_in(h, &Invite::parse(link).ok()?))
    }

    fn answer(&mut self, session: SessionId, request: u32, admit: bool) -> Result<(), String> {
        let Some(Active::Host(h)) = self.sessions.get(session) else { return Err("this app doesn't host this session".into()) };
        h.answer(request, admit)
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

    fn finish(&mut self) {
        for id in self.sessions.ids() {
            self.leave(id);
        }
        // Once: a router that didn't answer in time isn't waited for again as this is dropped.
        if !std::mem::replace(&mut self.finished, true) {
            for kept in crate::portmap::finish() {
                self.libraries.push(Event::OutsideKept { attempt: 0, kept });
            }
        }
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
fn share(
    server: &str,
    file: &str,
    owner: &str,
    revoke: &[String],
    create: bool,
    expires: Option<u64>,
    limits: &NetLimits,
) -> Result<Option<Shared>, String> {
    let (endpoint, query) = Endpoint::parse(server)?;
    let key = requests::server_key(None, query);
    requests::key_over_tls(&endpoint, key.as_deref())?;
    manage::share(&endpoint, key.as_deref(), file, owner, revoke, create, expires, limits, CONNECT)
}

/// One request to the plugin directory at `server` (its key in the address's query, if any).
fn plugins(server: &str, req: PluginReq, limits: &NetLimits) -> Result<PluginReply, String> {
    let (server, query) = Endpoint::parse(server)?;
    let key = query.into_iter().find(|(k, _)| k == "key").map(|(_, v)| v).unwrap_or_default();
    requests::key_over_tls(&server, Some(&key))?;
    manage::plugins(&server, key.trim(), req, limits, CONNECT)
}

fn is_library_report(req: &LibraryReq) -> bool {
    matches!(req, LibraryReq::ReportDetached(_) | LibraryReq::ReportInserted(_) | LibraryReq::ReportAssets(_) | LibraryReq::ReportAssetActions(_))
}

fn run_library_jobs(
    jobs: Vec<(String, LibraryReq)>,
    inbox: &Inbox,
    fetching: &AtomicBool,
    wake: &Waker,
    mut run: impl FnMut(&str, LibraryReq) -> Result<LibraryReply, String>,
) {
    struct Reset<'a> {
        fetching: &'a AtomicBool,
        wake: &'a Waker,
    }
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            // Done: the UI's next frame may send what waited (the last request may have been a
            // report, whose answer wakes nothing).
            self.fetching.store(false, Ordering::SeqCst);
            (self.wake)();
        }
    }
    let _reset = Reset { fetching, wake };
    for (link, req) in jobs {
        // A report's answer says nothing about the library (and an older server refuses it).
        let report = is_library_report(&req);
        let reply = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&link, req))) {
            Ok(r) => r,
            Err(_) => Err("library request failed unexpectedly".into()),
        };
        if !report {
            inbox.push(Event::Library { link, reply });
        }
    }
}

fn fail_library_jobs(inbox: &Inbox, fetching: &AtomicBool, wake: &Waker, non_reports: Vec<String>, err: impl std::fmt::Display) {
    let reason = format!("can't start a thread for the request: {err}");
    for link in non_reports {
        inbox.push(Event::Library { link, reply: Err(reason.clone()) });
    }
    fetching.store(false, Ordering::SeqCst);
    wake();
}

impl Drop for NetLink {
    /// The process may end next, so what is left to do on the router is waited for here too
    /// (the headless server has no other end).
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn failed_spawn_and_panicking_worker_deliver_errors_and_clear_fetching() {
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = wakes.clone();
        let wake: Waker = Arc::new(move || {
            wakes_cb.fetch_add(1, Ordering::SeqCst);
        });
        let inbox = Inbox::new(wake.clone());
        let fetching = AtomicBool::new(true);

        fail_library_jobs(&inbox, &fetching, &wake, vec!["figcraft://a".into()], "os thread limit");
        assert!(!fetching.load(Ordering::SeqCst));
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        let events = inbox.drain();
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], Event::Library { link, reply: Err(msg) } if link == "figcraft://a" && msg.contains("os thread limit")));

        fetching.store(true, Ordering::SeqCst);
        let jobs = vec![
            ("figcraft://boom".into(), LibraryReq::Fetch { have: None, usage: None }),
            ("figcraft://report".into(), LibraryReq::ReportDetached(figcraft_collab::message::Detached { file: "f".into(), components: Vec::new() })),
            ("figcraft://ok".into(), LibraryReq::Fetch { have: None, usage: None }),
        ];
        run_library_jobs(jobs, &inbox, &fetching, &wake, |link, _| {
            if link.ends_with("boom") {
                panic!("boom");
            }
            Ok(LibraryReply::Empty)
        });
        assert!(!fetching.load(Ordering::SeqCst));
        let events = inbox.drain();
        assert_eq!(events.len(), 2, "non-report jobs both produce replies while report job is silent");
        assert!(matches!(&events[0], Event::Library { link, reply: Err(_) } if link == "figcraft://boom"));
        assert!(matches!(&events[1], Event::Library { link, reply: Ok(LibraryReply::Empty) } if link == "figcraft://ok"));
    }
}
