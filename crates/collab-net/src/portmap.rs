//! Opening one TCP port on the home router while a private session is shared with people on other
//! networks: UPnP IGD, found by SSDP and asked with SOAP. [`Forward`] runs it on a thread of its
//! own, keeps the mapping going, and removes it when it is dropped (Stop sharing). Dropping one
//! doesn't wait for the router; quitting does, for a limited time ([`finish`]).
//!
//! Adapted from `veil-portmap` (Veil, MIT OR Apache-2.0, same author), which maps UDP for calls.
//!
//! Invariants:
//! - One port, TCP only, to this machine's own address on the local network. Only ever asked for
//!   by the person hosting (`collab.outside`), never by sharing alone.
//! - An answer to the search is trusted only from a local address, and only if the description it
//!   names is on that very address ([`text::RouterUrl`]): another device can't send us elsewhere.
//!   Devices that disagree on the outside address are asked for nothing ([`search`]). One that
//!   lies about it all the same reads nothing: the invite pins our certificate, and a guest sends
//!   no secret before it has seen that certificate.
//! - HTTP goes to that address only: no redirects, no proxy, at most [`MAX_BODY`] bytes, both as sent
//!   and once decompressed ([`read`]), and [`HTTP_TIMEOUT`] per request.
//! - A router whose own outside address isn't public sits behind another one (often the
//!   provider's): its mapping lets nobody in, so it is removed and reported.
//! - Mappings last [`LIFETIME`] and are renewed, so a crash leaves one that ends by itself.
//! - Quitting waits for every forward that was dropped, just now or before ([`finish`]): the
//!   process must not end between the question whose the port is and its removal. The wait is
//!   longer than the requests a forward can still make, and has an end. A port that may still be
//!   open when it ends is given back, for the next start to tell.
//! - One [`Forward`] at a time talks to the router about a port: the next one for that port,
//!   from this session or another, starts only once the one before it has finished there, stopped or
//!   not ([`queue`]), so a late removal never takes the new mapping away. One that is still not done
//!   after [`SETTLE`] makes the next fail: it asks the router for nothing.
//! - The router did what it was asked only when it says so in a whole answer to that request
//!   ([`soap::response`]), whatever its HTTP status. An opening without that word is undone and
//!   never advertised; a removal without it is reported, unless the router then says the mapping
//!   is gone or another device's ([`remove`]).
//! - A port is asked for only once the router says nobody has it, and renewed only while nobody else
//!   does: a router may let a device's new mapping replace one it had, for another program or made
//!   by hand. One that leads to this very port already isn't known to be ours either: left alone.
//! - A mapping is removed only while the router says it leads to this machine ([`owner`]): a
//!   port that went to another device since is left alone, and so is one the router gives no
//!   readable word on (it is reported instead).
//! - An address is advertised only while the router confirms both the mapping and a public
//!   address ([`Lease::good`]), and no longer once it says the mapping is gone and doesn't make it
//!   again ([`Lease::lost`]). It is withdrawn before the router is asked to clean up, which may
//!   take a while ([`Report::Withdrawn`]). A mapping the router didn't remove is reported
//!   ([`Report::Kept`]).
//!
//! No child process ever runs here (a hidden one to read the routing table looks like malware).
//!
//! shortcut: UPnP removes a mapping by its outside port alone, so one that something else puts there
//! between the answer on whose it is and the removal right after goes instead. The protocol has no
//! removal that names the owner; PCP does.
//! shortcut: UPnP only. PCP and NAT-PMP need the default gateway's address, which the standard
//! library can't read; add them when a shared crate reads it natively.
//! shortcut: a router that allows permanent mappings only (error 725) gets one, removed when
//! sharing stops; after a crash it stays until someone removes the "FigCraft" entry. Nothing
//! listens behind it then. Remove it at the next start if that turns out to matter.

mod queue;
mod search;
mod soap;
mod text;

use std::io::Read;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::ops::RangeInclusive;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use figcraft_engine::live::Kept;
use queue::Leaving;
use text::RouterUrl;

/// The lease asked for, renewed at half of it.
const LIFETIME: Duration = Duration::from_secs(20 * 60);
/// How long to wait after a renewal that failed, while the lease still runs.
const RETRY: Duration = Duration::from_secs(60);
/// The longest quitting waits for the router. A dropped forward has at most four requests left,
/// each within [`HTTP_TIMEOUT`]: the one under way, whose the port is, its removal, and whether that
/// worked. Only a router that has stopped answering takes that long.
const EXIT_LIMIT: Duration = Duration::from_millis(4 * HTTP_TIMEOUT.as_millis() as u64 + 500);
/// The longest a new [`Forward`] waits for those before it to finish with the router (each of their
/// requests ends within [`HTTP_TIMEOUT`], so they do end). Past it the new one fails ([`Leaving::turn`]).
const SETTLE: Duration = Duration::from_secs(30);
const HTTP_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_BODY: u64 = 64 * 1024;

/// UPnP error codes acted on.
const CONFLICT: u16 = 718;
/// The router has no mapping for the port asked about.
const NO_ENTRY: u16 = 714;
const ONLY_PERMANENT: u16 = 725;

const TAKEN: &str = "the port is already open for another device";

/// A router's WAN connection service.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Router {
    control: RouterUrl,
    service: String,
}

/// A failed request: the UPnP error code when the router gave one.
#[derive(Debug)]
struct Failed {
    code: Option<u16>,
    text: String,
    /// It never answered, so it may still do what it was asked.
    silent: bool,
}

/// What a [`Forward`] tells whoever started it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Report {
    /// The port is open at this address outside, on `router` (told again when the address changes).
    Open { at: SocketAddrV4, router: Ipv4Addr },
    /// The address leads nobody here any more, and is no longer to be given out. The router is still
    /// asked to close the port: [`Report::Failed`] follows once that is done.
    Withdrawn,
    /// It isn't open, or no longer: why. The forward asks nothing more of the router, and
    /// only [`Report::Kept`] may follow.
    Failed(String),
    /// Asked to remove the mapping of `port`, `router` didn't, or it gave no word on whether it
    /// made one or whose it is now: the port may still be open. Why.
    Kept { router: Ipv4Addr, port: u16, why: String },
}

/// The local ports a router is ever asked to lead people outside to. A session others on the
/// network reach never listens on one, private or not, except a private one while the person
/// hosting lets people on other networks in ([`crate::host::Host::outside`]).
///
/// A mapping can outlive its session, the app and a crash, and another window may have made it.
/// Nothing can tell for certain that it is gone, so the ports are told apart for good instead of
/// remembered: one left open leads to nobody, or to a session that is open to other networks anyway.
/// Changing the range, or asking for a port outside it, breaks that for the mappings earlier versions
/// left.
pub(crate) const PORTS: RangeInclusive<u16> = 47901..=47916;

/// A port held open on the router until this is dropped.
pub(crate) struct Forward {
    /// Where people outside reach the port, once it is open.
    address: Arc<Mutex<Option<SocketAddrV4>>>,
    /// Dropped to end the thread.
    stop: Option<Sender<()>>,
    /// Its place among the forwards, and the line the next one for its port waits in.
    place: u64,
    leaving: Arc<Leaving>,
}

impl Forward {
    /// Ask the router for `local`'s port, once every forward for that port made before has finished
    /// there. `report` gets the outside address once it is open (again if it changes), or
    /// why it isn't.
    pub(crate) fn start(local: SocketAddrV4, report: impl Fn(Report) + Send + 'static) -> std::io::Result<Self> {
        Self::with(local, Leaving::shared(), move |over| search::discover(*local.ip(), over), report)
    }

    fn with(
        local: SocketAddrV4,
        leaving: Arc<Leaving>,
        find: impl FnOnce(&dyn Fn() -> bool) -> Result<Router, String> + Send + 'static,
        report: impl Fn(Report) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::renewing(local, leaving, find, report, LIFETIME / 2)
    }

    /// The same, with its mapping renewed every `renew`.
    fn renewing(
        local: SocketAddrV4,
        leaving: Arc<Leaving>,
        find: impl FnOnce(&dyn Fn() -> bool) -> Result<Router, String> + Send + 'static,
        report: impl Fn(Report) + Send + 'static,
        renew: Duration,
    ) -> std::io::Result<Self> {
        let address: Arc<Mutex<Option<SocketAddrV4>>> = Arc::default();
        let (stop, stopped) = channel();
        let (finished, done) = channel();
        let (at, line) = (address.clone(), leaving.clone());
        let place = leaving.enter(local.port(), done);
        std::thread::Builder::new().name("port-forward".into()).spawn(move || {
            if line.turn(place, local.port(), SETTLE) {
                hold(local, find, renew, &stopped, &|router, port| line.may_have(place, router, port), |r| {
                    *at.lock().unwrap_or_else(PoisonError::into_inner) = if let Report::Open { at, .. } = &r { Some(*at) } else { None };
                    report(r);
                });
            } else {
                report(Report::Failed("the router is still busy with the last request: try again in a moment".into()));
            }
            // After its last report, so a quit that stops waiting now has one word of the port or
            // the other.
            line.has_none(place);
            let _ = finished.send(());
        })?;
        Ok(Self { address, stop: Some(stop), place, leaving })
    }

    pub(crate) fn address(&self) -> Option<SocketAddrV4> {
        *self.address.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Forward {
    /// Stops it without waiting: its thread removes the mapping by itself. The next forward for the
    /// same port waits for that ([`start`](Self::start)), and so does quitting ([`finish`]). A
    /// wait here would hold up the window for as long as a slow router takes.
    fn drop(&mut self) {
        self.stop = None;
        self.leaving.stop(self.place);
    }
}

/// Whether a forward that wasn't stopped is for local `port`: another one for it would wait for that
/// one, and fail.
pub(crate) fn in_use(port: u16) -> bool {
    Leaving::shared().in_use(port)
}

/// The app is quitting, and every forward was dropped: wait until they have finished with the
/// router, so none leaves its port open because the process ended first. At most [`EXIT_LIMIT`].
/// Gives back the ports that may still be open then: nothing hears of them any more once the
/// process has ended.
pub(crate) fn finish() -> Vec<Kept> {
    unfinished(&Leaving::shared(), EXIT_LIMIT)
}

/// Wait for the forwards in `leaving`, at most `limit`: the ports of those that haven't finished, or
/// whose thread ended before it had closed its port.
fn unfinished(leaving: &Leaving, limit: Duration) -> Vec<Kept> {
    let why = match leaving.settle(limit) {
        true => "FigCraft failed before it closed the port",
        false => "it didn't answer before FigCraft quit",
    };
    let open = leaving.may_be_open();
    if !open.is_empty() {
        log::warn!("private session: a port may still be open on the router: {why}");
    }
    open.into_iter().map(|(router, port)| Kept { router: router.to_string(), port, why: why.into() }).collect()
}

/// The thread of a [`Forward`]: open, renew every `renew` until `stopped`, remove. `asking` hears of
/// each port before the router is asked to open it.
fn hold(
    local: SocketAddrV4,
    find: impl FnOnce(&dyn Fn() -> bool) -> Result<Router, String>,
    renew: Duration,
    stopped: &Receiver<()>,
    asking: &dyn Fn(Ipv4Addr, u16),
    report: impl Fn(Report),
) {
    let over = || !matches!(stopped.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
    // Stopped while it waited its turn: nothing is searched for.
    if over() {
        return;
    }
    let found = find(&over);
    // Stopped while searching: nothing is asked for.
    if over() {
        return;
    }
    let router = match found {
        Ok(router) => router,
        Err(why) => return report(Report::Failed(why)),
    };
    let home = router.control.host;
    let ip = public_ip(&router);
    // Stopped while the router was asked where it is: no mapping is asked for.
    if over() {
        return;
    }
    let mut lease = match ip.map_err(Unopened::from).and_then(|ip| Lease::open(router, ip, local, &over, &|port| asking(home, port))) {
        Ok(l) => l,
        Err(e) => {
            // Stopped meanwhile: nobody waits to hear why. A port it may have left is still told.
            if !over() {
                report(Report::Failed(e.why));
            }
            return e.kept.map(|(port, why)| Report::Kept { router: home, port, why }).map_or((), report);
        }
    };
    if !over() {
        report(Report::Open { at: lease.outside, router: home });
    }
    let mut wait = renew;
    while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
        let before = lease.outside;
        match lease.renew(&over) {
            Ok(()) => {
                wait = renew;
                if lease.outside != before && !over() {
                    report(Report::Open { at: lease.outside, router: home });
                }
            }
            // Stopped meanwhile: it is over, not failed.
            Err(_) if over() => break,
            Err(_) if !lease.lost && lease.good.elapsed() + RETRY < LIFETIME => wait = RETRY,
            Err(why) => return end(lease, home, Some(format!("the router stopped letting people in: {why}")), report),
        }
    }
    end(lease, home, None, report);
}

/// Remove the mapping of `lease` on `router`, and report how it ended: `failed` when it wasn't
/// stopped but failed, and a mapping the router kept.
///
/// The address is withdrawn at once, and the rest reported only when this is done with the router: at
/// [`Report::Failed`] the local port is given up, another session may take it and have the same port
/// mapped, and a removal still to come would take that mapping away.
fn end(lease: Lease, router: Ipv4Addr, failed: Option<String>, report: impl Fn(Report)) {
    let port = lease.outside.port();
    if failed.is_some() {
        report(Report::Withdrawn);
    }
    let closed = lease.close();
    if let Some(why) = failed {
        report(Report::Failed(why));
    }
    if let Err(why) = closed {
        log::warn!("private session: the router kept the port open: {why}");
        report(Report::Kept { router, port, why });
    }
}

/// Why no mapping was opened, and why one may be on the router all the same.
#[derive(Debug)]
struct Unopened {
    why: String,
    /// The router gave no word on a request for this port, and the mapping may be there: it made
    /// one and didn't remove it when asked, or it couldn't be asked. Why.
    kept: Option<(u16, String)>,
}

impl From<String> for Unopened {
    fn from(why: String) -> Self {
        Self { why, kept: None }
    }
}

/// One mapping on the router.
struct Lease {
    router: Router,
    local: SocketAddrV4,
    outside: SocketAddrV4,
    permanent: bool,
    /// When the router last confirmed both the mapping and a public address. A renewal that gets
    /// the mapping and no public address doesn't count: the address given out may be dead.
    good: Instant,
    /// A renewal got no answer and none after it worked, so the router may still act on it.
    silent: bool,
    /// The router said the port leads elsewhere now, or that the mapping is gone, and it didn't make
    /// it again: there is nothing left to renew, and the address leads nobody here.
    lost: bool,
}

impl Lease {
    /// Map a port on `router`, whose outside address is `ip`, to `local`. Once `over` says the
    /// forward was stopped, the router is asked for nothing more: no other port, and no mapping
    /// without an end. `asking` hears of each port before it is asked for.
    fn open(router: Router, ip: Ipv4Addr, local: SocketAddrV4, over: &dyn Fn() -> bool, asking: &dyn Fn(u16)) -> Result<Self, Unopened> {
        let stopped = || Unopened::from("sharing with other networks was turned off".to_string());
        let mut last = String::new();
        // The same port outside, or a spare one when another device has it.
        for port in [local.port(), spare_port(), spare_port()] {
            if over() {
                return Err(stopped());
            }
            // Asked first: some routers let a device's new mapping replace one it already had, for
            // another program. One that leads here may have been made by hand, and closing would
            // remove it. A router that can't say whose the port is couldn't be asked to close it.
            match owner(&router, port, local) {
                Ok(Owner::Nobody) => {}
                Ok(Owner::Us | Owner::Other) => {
                    last = TAKEN.into();
                    continue;
                }
                Err(why) => return Err(format!("the router doesn't say whether port {port} is free ({why})").into()),
            }
            if over() {
                return Err(stopped());
            }
            asking(port);
            let mut made = add(&router, port, local, LIFETIME);
            let permanent = made.as_ref().is_err_and(|e| e.code == Some(ONLY_PERMANENT));
            if permanent {
                if over() {
                    return Err(stopped());
                }
                made = add(&router, port, local, Duration::ZERO);
            }
            match made {
                Ok(()) => {
                    return Ok(Self {
                        router,
                        local,
                        outside: SocketAddrV4::new(ip, port),
                        permanent,
                        good: Instant::now(),
                        silent: false,
                        lost: false,
                    });
                }
                Err(e) if e.code == Some(CONFLICT) => last = e.text,
                // No word from the router (no answer, or one that can't be read): it may have
                // made the mapping all the same, and nothing would ever remove it.
                Err(e) if e.code.is_none() => {
                    return Err(Unopened { kept: undo(&router, port, local, e.silent).map(|why| (port, why)), why: e.text });
                }
                Err(e) => return Err(e.text.into()),
            }
        }
        Err(last.into())
    }

    /// Ask for the mapping again, unless the port went to something else, and where it is now (a
    /// provider may change the address). Once `over` says the forward was stopped, nothing more is
    /// asked for.
    fn renew(&mut self, over: &dyn Fn() -> bool) -> Result<(), String> {
        let port = self.outside.port();
        let go_on = || if over() { Err("sharing with other networks was turned off".to_string()) } else { Ok(()) };
        let gone = match owner(&self.router, port, self.local) {
            Ok(Owner::Us) => false,
            // The router started again, or the lease ran out.
            Ok(Owner::Nobody) => true,
            Ok(Owner::Other) => {
                self.lost = true;
                return Err(TAKEN.into());
            }
            Err(why) => return Err(format!("it didn't say whose port {port} is now ({why})")),
        };
        go_on()?;
        let made = add(&self.router, port, self.local, if self.permanent { Duration::ZERO } else { LIFETIME });
        // A refusal settles only the request it answers, not an earlier one without an answer.
        self.silent = made.as_ref().is_err_and(|e| self.silent || e.silent);
        self.lost = gone && made.is_err();
        made.map_err(|e| e.text)?;
        go_on()?;
        self.outside.set_ip(public_ip(&self.router)?);
        self.good = Instant::now();
        Ok(())
    }

    /// Remove the mapping while it is still this machine's; why the router kept it, when it did.
    fn close(self) -> Result<(), String> {
        let port = self.outside.port();
        match owner(&self.router, port, self.local) {
            Ok(Owner::Us) => remove(&self.router, port, self.local)?,
            // Gone already (the lease ran out, the router started again).
            Ok(Owner::Nobody) => {}
            // Another device's since: not ours to remove.
            Ok(Owner::Other) => {}
            // No word on whose it is now. An earlier answer doesn't settle it (the router may
            // have started again since), so nothing is removed on a guess: it is told.
            Err(why) => return Err(format!("it didn't say whose port {port} is now ({why})")),
        }
        if self.silent { Err(may_yet_open(port)) } else { Ok(()) }
    }
}

/// Whose a mapping on the router is.
#[derive(Debug, PartialEq, Eq)]
enum Owner {
    /// It leads to this machine's address and port.
    Us,
    /// It leads somewhere else.
    Other,
    /// The router has no mapping there.
    Nobody,
}

/// Whose the mapping of TCP `port` is, seen from `local`. An error when the router gave no answer
/// that settles it: none at all, or one whose address or port can't be read (empty, or not an
/// IPv4 address and a port number). Such an answer is never taken for another device's.
fn owner(router: &Router, port: u16, local: SocketAddrV4) -> Result<Owner, String> {
    let outside = port.to_string();
    let args = [("NewRemoteHost", ""), ("NewExternalPort", outside.as_str()), ("NewProtocol", "TCP")];
    let entry = match call(router, "GetSpecificPortMappingEntry", &args) {
        Ok(entry) => entry,
        Err(e) if e.code == Some(NO_ENTRY) => return Ok(Owner::Nobody),
        Err(e) => return Err(e.text),
    };
    let client = entry.get("NewInternalClient").and_then(|c| c.parse::<Ipv4Addr>().ok());
    let inside = entry.get("NewInternalPort").and_then(|p| p.parse::<u16>().ok());
    match (client, inside) {
        (Some(client), Some(inside)) if SocketAddrV4::new(client, inside) == local => Ok(Owner::Us),
        (Some(_), Some(_)) => Ok(Owner::Other),
        _ => Err("its answer about the port can't be read".into()),
    }
}

/// Remove the mapping of TCP `port` to `local`; why it may still be there. Unless the router says
/// that it did, it is asked whose the port is now: gone, or another device's, is as good.
fn remove(router: &Router, port: u16, local: SocketAddrV4) -> Result<(), String> {
    let outside = port.to_string();
    let args = [("NewRemoteHost", ""), ("NewExternalPort", outside.as_str()), ("NewProtocol", "TCP")];
    let Err(e) = call(router, "DeletePortMapping", &args) else { return Ok(()) };
    match owner(router, port, local) {
        Ok(Owner::Nobody | Owner::Other) => Ok(()),
        Ok(Owner::Us) | Err(_) => Err(e.text),
    }
}

/// Why `port` may open though our mapping isn't there: the router never answered a request for one.
fn may_yet_open(port: u16) -> String {
    format!("it didn't answer the last request to open port {port}, and may still open it")
}

/// After a request for `port` the router gave no word on: remove the mapping when the router has
/// it and it leads to `local` (another device's is left alone). Why it may still be there: the
/// router keeps it, or it didn't say whether it has it or where it leads, or it doesn't have it and
/// was `silent` when asked for it. (When it has it, that request was carried out: the port was
/// nobody's before.) Nothing only when it is removed, or the router answered and doesn't have it.
fn undo(router: &Router, port: u16, local: SocketAddrV4, silent: bool) -> Option<String> {
    match owner(router, port, local) {
        Ok(Owner::Us) => remove(router, port, local).err(),
        Ok(Owner::Nobody | Owner::Other) => silent.then(|| may_yet_open(port)),
        Err(why) => Some(format!("it may have opened port {port} and didn't say ({why})")),
    }
}

/// Map TCP `port` on the router to `local` for `lease` (zero is permanent).
fn add(router: &Router, port: u16, local: SocketAddrV4, lease: Duration) -> Result<(), Failed> {
    let (port, inside) = (port.to_string(), local.port().to_string());
    let (client, lease) = (local.ip().to_string(), lease.as_secs().to_string());
    let args = [
        ("NewRemoteHost", ""),
        ("NewExternalPort", port.as_str()),
        ("NewProtocol", "TCP"),
        ("NewInternalPort", inside.as_str()),
        ("NewInternalClient", client.as_str()),
        ("NewEnabled", "1"),
        ("NewPortMappingDescription", "FigCraft"),
        ("NewLeaseDuration", lease.as_str()),
    ];
    call(router, "AddPortMapping", &args).map(drop)
}

/// The router's outside address, when people outside can reach it.
fn public_ip(router: &Router) -> Result<Ipv4Addr, String> {
    let said = call(router, "GetExternalIPAddress", &[]).map_err(|e| e.text)?;
    let ip = said.get("NewExternalIPAddress").and_then(|ip| ip.parse().ok());
    let ip: Ipv4Addr = ip.ok_or("the router gave no outside address")?;
    match is_public(ip) {
        true => Ok(ip),
        false => Err("your internet provider shares one address between customers, so people outside can't reach this computer".into()),
    }
}

/// Ask the router for `action`: what it says in its answer. An answer that doesn't say it did what it
/// was asked is a failure, whatever its HTTP status: with a code only when it is a whole fault that
/// names one, and without for anything else (a web page, half a reply).
fn call(router: &Router, action: &str, args: &[(&str, &str)]) -> Result<soap::Values, Failed> {
    let sent = agent()
        .post(router.control.to_string())
        .header("SOAPAction", format!("\"{}#{action}\"", router.service))
        .content_type("text/xml; charset=\"utf-8\"")
        .send(soap::request(&router.service, action, args));
    let mut response = sent.map_err(|e| Failed { code: None, text: format!("can't reach the router: {e}"), silent: true })?;
    let status = response.status().as_u16();
    // (An answer that never came to its end isn't the router's word that it is done.)
    let body = read(&mut response).map_err(|text| Failed { code: None, text, silent: true })?;
    if let Some(said) = soap::response(&body, &router.service, action).filter(|_| status == 200) {
        return Ok(said);
    }
    let code = soap::error_code(&body);
    let text = match code {
        Some(CONFLICT) => TAKEN.into(),
        Some(606) => "the router doesn't let apps open ports (it is turned off in its settings)".into(),
        Some(c) => format!("the router refused ({c})"),
        None if status == 200 => "the router's answer can't be read".into(),
        None => format!("the router answered {status}"),
    };
    Err(Failed { code, text, silent: false })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(HTTP_TIMEOUT)).http_status_as_error(false).max_redirects(0).proxy(None).build().new_agent()
}

/// The body of an answer. `limit` counts what is sent, before it is decompressed, so what comes out
/// has a limit of its own.
fn read(response: &mut ureq::http::Response<ureq::Body>) -> Result<String, String> {
    let mut body = String::new();
    let sent = response.body_mut().with_config().limit(MAX_BODY).reader();
    sent.take(MAX_BODY + 1).read_to_string(&mut body).map_err(|e| format!("can't read the router's answer: {e}"))?;
    if body.len() as u64 > MAX_BODY {
        return Err("the router's answer is too long".into());
    }
    Ok(body)
}

/// An address anyone on the internet can send to. Two that aren't, whatever they look like: those
/// kept for protocols (`192.0.0.0/24`, which some providers give a router that shares an address;
/// two of them are reachable) and for benchmarks (`198.18.0.0/15`).
fn is_public(ip: Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    let protocols = [a, b, c] == [192, 0, 0] && !matches!(d, 9 | 10);
    let benchmarks = a == 198 && matches!(b, 18 | 19);
    !(a == 0 || a >= 224 || ip.is_loopback() || is_local(ip) || ip.is_documentation() || protocols || benchmarks)
}

/// An address on a local network: private, link-local, or shared by a provider (RFC 6598).
fn is_local(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
}

/// A random port in the dynamic range.
fn spare_port() -> u16 {
    let mut b = [0u8; 2];
    let _ = getrandom::fill(&mut b);
    49152 + u16::from_be_bytes(b) % 16384
}

#[cfg(test)]
mod door_tests;
#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod reply_tests;
#[cfg(test)]
mod tests;
