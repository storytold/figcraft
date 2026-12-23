//! The session host the app embeds: the shared [hub](crate::hub) serving one file, the one the
//! app shares, with the session's edit token and, for a share that has them, its view and comment
//! tokens. The person hosting is in it without a socket: their presence goes in with
//! [`Host::presence`], their edits with [`Host::send`], what others do comes out through their
//! [`Inbox`]. When the host stops, the session ends for everyone.

use std::io;
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use figcraft_collab::message::{Access, ClientMsg, Hello, PROTOCOL, Peer, Presence, ServerMsg};
use figcraft_collab::{Outgoing, Server, same_secret};
use figcraft_doc::Document;
use figcraft_engine::live::{Event, Kept, Opened, PEOPLE};

pub use crate::hub::REMOVED;
use crate::hub::{Admission, Backend, Closing, Hosting, Local, clean_name, to_local};
use crate::inbox::Inbox;
use crate::invite::Endpoint;
pub use crate::join::ENDED;
use crate::net::NetLimits;
use crate::portmap::{Forward, PORTS, Report};

/// How often the system is asked for a free port before hosting fails.
const ANY_PORT_TRIES: usize = 16;

/// What a hosted session needs.
pub struct HostConfig {
    /// The address to listen on (port 0: any free port).
    pub addr: SocketAddr,
    /// When `addr`'s port is taken, take any free one instead.
    pub any_port_if_taken: bool,
    /// The file's session id and secret (both in the invite).
    pub file: String,
    pub token: String,
    /// A second secret that lets its holders look and not edit (`None`: everyone who gets in
    /// edits). It must differ from `token`.
    pub view_token: Option<String>,
    /// A third secret that lets its holders look and comment, not edit (`None`: there is no way
    /// in for commenting). It must differ from `token` and `view_token`.
    pub comment_token: Option<String>,
    /// The shared document (the session's authoritative copy starts from it).
    pub doc: Document,
    /// The host's own name (empty: "Host").
    pub name: String,
    pub limits: NetLimits,
    pub core: figcraft_collab::Limits,
    /// Serve TLS with a certificate made for this session ([`crate::cert`]): every guest must
    /// connect over it, to exactly that certificate ([`Host::cert_sha256`] for their links). For
    /// a host others reach over a network, where the token would otherwise travel in the clear.
    pub tls: bool,
    /// A private session: nobody gets in with `token`; each person joins with an invite of their
    /// own ([`Host::invite`]), once, and waits until the person hosting lets them in
    /// ([`Host::answer`]). Always over TLS.
    pub private: bool,
}

/// A running session host. Dropping it stops it.
pub struct Host {
    hosting: Hosting,
    me: Peer,
    cert_sha256: Option<[u8; 32]>,
    file: String,
    private: bool,
    /// The last invite's number.
    invites: AtomicU32,
    /// Where the port is open to people on other networks, while the person hosting wants it.
    outside: Option<Forward>,
    /// The number of the last time the router was asked ([`Event::Outside`] names it).
    attempt: u32,
    inbox: Inbox,
    /// Hears of a port the router kept once the session is over, when nobody reads `inbox` any
    /// more ([`outlasting`](Self::outlasting)).
    after: Option<Inbox>,
    /// Stopped: what the router still says goes to `after`. Held while router news is handed on
    /// ([`reporter`]), so none lands in `inbox` once [`stop`](Self::stop) has emptied it of that.
    over: Arc<Mutex<bool>>,
}

/// The app's one file and its tokens: whoever has the edit token edits, whoever has the view
/// token only looks (the server refuses their changes), whoever has the comment token looks and
/// comments (the server refuses their other changes).
struct OneFile {
    file: String,
    token: String,
    view: Option<String>,
    comment: Option<String>,
    /// A private session: the lobby decides who gets in, never a token on its own (a team library
    /// connection or the like gets nothing).
    private: bool,
}

impl Backend for OneFile {
    /// Let in a hello for `file` with `token`, with what its token allows.
    fn admit(&mut self, file: &str, token: &str) -> Result<Admission, String> {
        if self.private {
            return Err("this session is private: join it with its invite link".into());
        }
        if file != self.file {
            return Err("this invite is for another file or an earlier session".into());
        }
        // Every token is compared, whichever matches, so the time taken doesn't tell them apart.
        let edit = same_secret(token, &self.token);
        let view = self.view.as_deref().is_some_and(|v| same_secret(token, v));
        let comment = self.comment.as_deref().is_some_and(|c| same_secret(token, c));
        match (edit, view, comment) {
            (true, _, _) => Ok(Admission { access: Access::Edit, link: None }),
            (false, true, _) => Ok(Admission { access: Access::View, link: None }),
            (false, false, true) => Ok(Admission { access: Access::Comment, link: None }),
            (false, false, false) => Err("wrong session token".into()),
        }
    }

    fn open(&mut self, _: &str) -> Result<Server, String> {
        Err("this invite is for another file or an earlier session".into())
    }

    fn closing(&self) -> Closing {
        Closing::Ended
    }
}

impl Host {
    /// Listen and start the hub; the host joins its own session as the first person.
    pub fn start(cfg: HostConfig, inbox: Inbox) -> io::Result<Host> {
        // A view token equal to the edit token would let its holders edit: nobody gets in with it.
        if cfg.view_token.as_deref().is_some_and(|v| same_secret(v, &cfg.token)) {
            return Err(io::Error::other("the view-only secret is the same as the edit secret"));
        }
        // Nor may the comment token be either of the others: its holders would get more or less.
        let taken = |c: &str| same_secret(c, &cfg.token) || cfg.view_token.as_deref().is_some_and(|v| same_secret(c, v));
        if cfg.comment_token.as_deref().is_some_and(taken) {
            return Err(io::Error::other("the comment secret is the same as another of the session's secrets"));
        }
        // The file's review settings stay inside the limits this build keeps: clients apply every
        // arriving value against them, so a file past them (written by an older or looser build)
        // would break everyone who joins. The host trims them first (`design.configure`).
        let over = cfg.doc.design_review.over_limits();
        if !over.is_empty() {
            let list = over.iter().map(|(what, have, max)| format!("{have} {what} (this build keeps at most {max})")).collect::<Vec<_>>().join(", ");
            return Err(io::Error::other(format!(
                "this file can't be shared: its design review settings hold {list}; trim them with design.configure (or reset the settings), then share again"
            )));
        }
        // A new certificate each session: an old invite's pin never matches a later session.
        let (tls, cert_sha256) = match cfg.tls || cfg.private {
            true => {
                let cert = crate::cert::generate().map_err(io::Error::other)?;
                (Some(crate::cert::server_config(&cert).map_err(io::Error::other)?), Some(cert.sha256))
            }
            false => (None, None),
        };
        let listener = listen(&cfg)?;
        // The hub checks the token; the session itself keeps none.
        let mut server = Server::new(cfg.doc, "", cfg.core);
        let name = match clean_name(&cfg.name) {
            n if n.is_empty() => "Host".to_string(),
            n => n,
        };
        let hello = Hello {
            protocol: PROTOCOL,
            file: cfg.file.clone(),
            token: String::new(),
            name,
            color: PEOPLE[0].to_string(),
            client_version: figcraft_collab::message::client_version(),
            resume: None,
        };
        let (me, outs) = server.join(hello).map_err(|r| io::Error::other(format!("{r:?}")))?;
        // The host's window syncs through its own client too: its welcome carries the document.
        for o in outs {
            match o {
                Outgoing::To(id, w @ ServerMsg::Welcome { .. }) if id == me => inbox.push(Event::Sync(w)),
                Outgoing::To(id, b @ ServerMsg::Branches(_)) if id == me => inbox.push(Event::Sync(b)),
                Outgoing::To(id, v @ ServerMsg::BranchVersion(_)) if id == me => inbox.push(Event::Sync(v)),
                Outgoing::To(id, ref m @ ServerMsg::Signal { .. }) if id == me => to_local(&inbox, me, m),
                _ => {}
            }
        }
        let me = server.peers().find(|p| p.client_id == me).cloned().ok_or_else(|| io::Error::other("the host didn't join its own session"))?;
        let backend = OneFile { file: cfg.file.clone(), token: cfg.token, view: cfg.view_token, comment: cfg.comment_token, private: cfg.private };
        let local = Local { file: cfg.file.clone(), server, id: me.client_id, inbox: inbox.clone(), lobby: cfg.private };
        let hosting = Hosting::start(listener, backend, cfg.limits, Some(local), tls)?;
        Ok(Host {
            hosting,
            me,
            cert_sha256,
            file: cfg.file,
            private: cfg.private,
            invites: AtomicU32::new(0),
            outside: None,
            attempt: 0,
            inbox,
            after: None,
            over: Arc::default(),
        })
    }

    /// Where it listens.
    pub fn addr(&self) -> SocketAddr {
        self.hosting.addr()
    }

    /// The SHA-256 of the certificate it serves TLS with (`None`: plain `ws://`).
    pub fn cert_sha256(&self) -> Option<[u8; 32]> {
        self.cert_sha256
    }

    /// Where others connect to, at `host` (`host:port`): `wss://` to its certificate when it has
    /// one, else plain `ws://`.
    pub fn endpoint(&self, host: impl Into<String>) -> Endpoint {
        match self.cert_sha256 {
            Some(c) => Endpoint::pinned(host, c),
            None => Endpoint::plain(host),
        }
    }

    /// The host as the others see them.
    pub fn me(&self) -> &Peer {
        &self.me
    }

    /// Open connections (joined or not).
    pub fn connections(&self) -> usize {
        self.hosting.connections()
    }

    /// The host's own presence.
    pub fn presence(&self, p: Presence) {
        self.hosting.presence(p);
    }

    /// A message from the host's own sync client (its edits).
    pub fn send(&self, msg: ClientMsg) {
        self.hosting.send(msg);
    }

    /// Remove client `id` from the session: they are disconnected and can't join again from
    /// their address while it runs. The host can't remove themselves.
    pub fn remove(&self, id: u32) {
        self.hosting.remove(id);
    }

    /// A new invite to a private session, for one person, with `access`: its number and secret.
    pub fn invite(&self, access: Access) -> Result<(u32, String), String> {
        if !self.private {
            return Err("this session isn't private: its own link is its invite".into());
        }
        let token = crate::token::secret()?;
        let id = self.invites.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        match self.hosting.invite(id, token.clone(), access) {
            Ok(true) => Ok((id, token)),
            Ok(false) => Err("this session has made all the invites it can: stop sharing and share again for more".into()),
            Err(why) => Err(why.to_string()),
        }
    }

    /// Let in, or turn away, who waits as `request`. An error says why someone who was to be let
    /// in didn't get in (they stopped waiting, their address was removed, the session is full), or
    /// that nothing was done: they had stopped waiting before they were turned away (their invite
    /// stays), or the session didn't answer in time. One that isn't answered in time never happens
    /// later either.
    pub fn answer(&self, request: u32, admit: bool) -> Result<(), String> {
        self.hosting.answer(request, admit)
    }

    /// Open the session's port on the home router for people on other networks, or close it. Only
    /// a private session, where an invite alone lets nobody in. Returns at once, with the number
    /// of this attempt: what the router says arrives as [`Event::Outside`] with that number, so
    /// news of an earlier attempt can be told apart; a mapping the router didn't remove as
    /// [`Event::OutsideKept`].
    pub fn outside(&mut self, open: bool) -> Result<u32, String> {
        if !self.private {
            return Err("only a private session can be opened to other networks".into());
        }
        if open && !PORTS.contains(&self.addr().port()) {
            let (first, last) = (PORTS.start(), PORTS.end());
            return Err(format!(
                "only ports {first} to {last} can be opened to other networks: stop sharing, then share again without choosing a port, or with one of these"
            ));
        }
        // Closes one that is open, or on its way, without waiting for the router: the next one
        // for this port waits for it instead, in this session or a later one, so its late removal
        // can't take the new mapping away.
        self.outside = None;
        if !open {
            return Ok(self.attempt);
        }
        // The address others reach, when it listens on every interface.
        let SocketAddr::V4(at) = crate::link::reachable(self.addr()) else { return Err("the router opens ports for IPv4 addresses only".into()) };
        if at.ip().is_loopback() {
            return Err("this session is shared on this computer only".into());
        }
        self.attempt = self.attempt.saturating_add(1);
        let attempt = self.attempt;
        self.outside = Some(Forward::start(at, self.reporter(attempt)).map_err(|e| format!("can't ask the router: {e}"))?);
        Ok(attempt)
    }

    /// Where attempt `attempt`'s router news goes (see [`reporter`]).
    pub(crate) fn reporter(&self, attempt: u32) -> impl Fn(Report) + Send + 'static {
        reporter(attempt, self.inbox.clone(), self.after.clone(), self.over.clone())
    }

    /// An inbox that is still read once this session is over: a port the router keeps after Stop
    /// sharing is told there ([`Event::OutsideKept`]), since the session's own inbox is gone then.
    pub fn outlasting(&mut self, inbox: Inbox) {
        self.after = Some(inbox);
    }

    /// Where people outside reach the session, once its port is open to them.
    pub fn outside_address(&self) -> Option<SocketAddr> {
        self.outside.as_ref().and_then(Forward::address).map(SocketAddr::V4)
    }

    /// Its address on the network it listens on, where people there reach it, also while
    /// [`outside_address`](Self::outside_address) is somewhere else.
    pub(crate) fn near_address(&self) -> SocketAddr {
        crate::link::reachable(self.addr())
    }

    /// The session's file id (in its invites).
    pub fn file(&self) -> &str {
        &self.file
    }

    /// Cut every connection as a network failure would (no close frame).
    #[cfg(test)]
    pub(crate) fn cut_connections(&self) {
        self.hosting.cut_connections();
    }

    /// Keep the hub from doing anything until the sender given back is dropped.
    #[cfg(test)]
    pub(crate) fn hold_hub(&self) -> std::sync::mpsc::Sender<()> {
        self.hosting.hold()
    }

    /// The port is held open by `f`, as if [`outside`](Self::outside) had asked for it.
    #[cfg(test)]
    pub(crate) fn opened_by(&mut self, f: Forward) {
        (self.outside, self.attempt) = (Some(f), 1);
    }

    /// End the session: everyone is told and disconnected, the port is released.
    pub fn stop(&mut self) {
        {
            let mut over = self.over.lock().unwrap_or_else(PoisonError::into_inner);
            *over = true;
            // Nobody reads the session's inbox from here on: a kept port that waits there is told
            // where someone still listens. Under the lock, so a report on its way lands on one
            // side of this or the other, never in an inbox that was emptied already.
            if let Some(after) = &self.after {
                for kept in self.inbox.take(|e| matches!(e, Event::OutsideKept { .. })) {
                    after.push(kept);
                }
            }
        }
        self.outside = None;
        self.hosting.stop();
    }
}

/// Listen where `cfg` says. A session others reach that isn't private never takes one of [`PORTS`],
/// chosen or by chance: a router may lead people outside there, whoever asked it and whenever. It
/// has no lobby, and with a join code no encryption either, and whoever hosts it chose the local
/// network only. This computer's own address is no way in from the router, and a private session
/// holds whoever comes in its lobby: it takes any of [`PORTS`] that is free before another port,
/// which can't be opened to other networks ([`Host::outside`]).
fn listen(cfg: &HostConfig) -> io::Result<TcpListener> {
    let kept = |port| !cfg.private && !cfg.addr.ip().is_loopback() && PORTS.contains(&port);
    let refused = |port| {
        let (first, last) = (PORTS.start(), PORTS.end());
        let why = format!("port {port} is kept for private sessions, which a router may open to the internet: choose one outside {first} to {last}");
        io::Error::new(io::ErrorKind::AddrInUse, why)
    };
    let bind = |port: u16| {
        // Before it is opened at all, when it is known.
        if kept(port) {
            return Err(refused(port));
        }
        let l = TcpListener::bind(SocketAddr::new(cfg.addr.ip(), port))?;
        let got = l.local_addr()?.port();
        if kept(got) { Err(refused(got)) } else { Ok(l) }
    };
    let mut listener = bind(cfg.addr.port());
    if !cfg.any_port_if_taken {
        return listener;
    }
    // Port 0 is any free one: the system could pick one that is kept, and is asked again then.
    let others = PORTS.filter(|_| cfg.private).chain(std::iter::repeat_n(0, ANY_PORT_TRIES));
    for port in others {
        if !listener.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::AddrInUse) {
            break;
        }
        listener = bind(port);
    }
    listener
}

/// Where attempt `attempt`'s router news goes: the session's `inbox` while it runs. Once it is
/// `over` nobody reads that, so a port the router kept is told to `after`; the rest is about a
/// session that is gone. `over` stays locked until the news is handed on ([`Host::stop`]).
fn reporter(attempt: u32, inbox: Inbox, after: Option<Inbox>, over: Arc<Mutex<bool>>) -> impl Fn(Report) + Send + 'static {
    move |r: Report| {
        let over = over.lock().unwrap_or_else(PoisonError::into_inner);
        let ended = *over;
        match r {
            Report::Kept { router, port, why } => {
                let kept = Kept { router: router.to_string(), port, why };
                after.as_ref().filter(|_| ended).unwrap_or(&inbox).push(Event::OutsideKept { attempt, kept });
            }
            _ if ended => {}
            Report::Open { at, router } => {
                inbox.push(Event::Outside { attempt, result: Ok(Opened { address: at.to_string(), router: router.to_string() }) });
            }
            Report::Failed(why) => inbox.push(Event::Outside { attempt, result: Err(why) }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After Stop sharing nobody reads the session's inbox: a port the router kept is told where
    /// someone still listens, and the rest of that session's router news is dropped.
    #[test]
    fn a_port_kept_after_the_session_is_over_is_still_told() {
        let (inbox, after) = (Inbox::new(Arc::new(|| {})), Inbox::new(Arc::new(|| {})));
        let over = Arc::new(Mutex::new(false));
        let report = reporter(3, inbox.clone(), Some(after.clone()), over.clone());
        let kept = || Report::Kept { router: [192, 168, 1, 1].into(), port: 47900, why: "refused".into() };
        report(kept());
        assert_eq!(inbox.drain().len(), 1, "while it runs, the session hears it");
        *over.lock().unwrap() = true;
        report(Report::Failed("late".into()));
        report(kept());
        assert!(inbox.drain().is_empty());
        assert!(matches!(after.drain().as_slice(), [Event::OutsideKept { attempt: 3, .. }]));
    }
}
