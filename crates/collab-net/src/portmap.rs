//! Opening one TCP port on the home router while a private session is shared with people on other
//! networks: UPnP IGD, found by SSDP and asked with SOAP. [`Forward`] runs it on a thread of its
//! own, keeps the mapping going, and removes it when it is dropped (Stop sharing).
//!
//! Adapted from `veil-portmap` (Veil, MIT OR Apache-2.0, same author), which maps UDP for calls.
//!
//! Invariants:
//! - One port, TCP only, to this machine's own address on the local network. Only ever asked for
//!   by the person hosting (`collab.outside`), never by sharing alone.
//! - An answer to the search is trusted only from a local address, and only if the description it
//!   names is on that very address ([`text::RouterUrl`]): another device can't send us elsewhere.
//!   One that lies about the outside address gains nothing: the invite pins our certificate, and
//!   a guest sends no secret before it has seen that certificate.
//! - HTTP goes to that address only: no redirects, no proxy, at most [`MAX_BODY`] bytes, and
//!   [`HTTP_TIMEOUT`] per request.
//! - A router whose own outside address isn't public sits behind another one (often the
//!   provider's): its mapping lets nobody in, so it is removed and reported.
//! - Mappings last [`LIFETIME`] and are renewed, so a crash leaves one that ends by itself.
//! - One [`Forward`] at a time talks to the router about a port: the next one for that port,
//!   from this session or a later one, starts only once the one before it has finished there
//!   ([`queue`]), so a late removal never takes the new mapping away. One that is still not done
//!   after [`SETTLE`] makes the next fail: it asks the router for nothing.
//! - A mapping is removed only while the router says it leads to this machine ([`owner`]): a
//!   port that went to another device since is left alone, and so is one the router gives no
//!   readable word on (it is reported instead).
//! - An address is advertised only while the router confirms both the mapping and a public
//!   address ([`Lease::good`]); a mapping the router didn't remove is reported ([`Report::Kept`]).
//!
//! No child process ever runs here (a hidden one to read the routing table looks like malware).
//!
//! shortcut: UPnP only. PCP and NAT-PMP need the default gateway's address, which the standard
//! library can't read; add them when a shared crate reads it natively.
//! shortcut: a router that allows permanent mappings only (error 725) gets one, removed when
//! sharing stops; after a crash it stays until someone removes the "FigCraft" entry. Nothing
//! listens behind it then. Remove it at the next start if that turns out to matter.

mod queue;
mod text;

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use queue::{Leaving, turn};
use text::RouterUrl;

/// The lease asked for, renewed at half of it.
const LIFETIME: Duration = Duration::from_secs(20 * 60);
/// How long to wait after a renewal that failed, while the lease still runs.
const RETRY: Duration = Duration::from_secs(60);
/// How long Stop sharing waits for the mapping to be removed.
const CLOSE_LIMIT: Duration = Duration::from_millis(800);
/// The longest a new [`Forward`] waits for those before it to finish with the router (each of their
/// requests ends within [`HTTP_TIMEOUT`], so they do end). Past it the new one fails ([`turn`]).
const SETTLE: Duration = Duration::from_secs(30);
/// How long to listen for routers after asking.
const SEARCH_TIME: Duration = Duration::from_millis(1500);
const HTTP_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_BODY: u64 = 64 * 1024;
const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
const SEARCH_TARGETS: [&str; 2] = ["urn:schemas-upnp-org:device:InternetGatewayDevice:1", "urn:schemas-upnp-org:device:InternetGatewayDevice:2"];

/// UPnP error codes acted on.
const CONFLICT: u16 = 718;
/// The router has no mapping for the port asked about.
const NO_ENTRY: u16 = 714;
const ONLY_PERMANENT: u16 = 725;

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
}

impl Failed {
    fn new(text: impl Into<String>) -> Self {
        Self { code: None, text: text.into() }
    }
}

/// What a [`Forward`] tells whoever started it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Report {
    /// The port is open at this address outside, on `router` (told again when the address changes).
    Open { at: SocketAddrV4, router: Ipv4Addr },
    /// It isn't open, or no longer: why. Only [`Report::Kept`] may follow.
    Failed(String),
    /// Asked to remove the mapping of `port`, `router` didn't, or it gave no word on whether it
    /// made one or whose it is now: the port may still be open. Why.
    Kept { router: Ipv4Addr, port: u16, why: String },
}

/// A port held open on the router until this is dropped or retired.
pub(crate) struct Forward {
    /// Where people outside reach the port, once it is open.
    address: Arc<Mutex<Option<SocketAddrV4>>>,
    /// Dropped to end the thread.
    stop: Option<Sender<()>>,
    /// Hears from the thread when it has finished with the router.
    done: Option<Receiver<()>>,
    /// The local port it is for, and its place among the forwards ([`Leaving::enter`]).
    port: u16,
    place: u64,
    /// Where it is left for the next one to wait for, when it stops before it has finished.
    leaving: Arc<Leaving>,
}

impl Forward {
    /// Ask the router for `local`'s port, once every forward for that port stopped before has
    /// finished there. `report` gets the outside address once it is open (again if it changes), or
    /// why it isn't.
    pub(crate) fn start(local: SocketAddrV4, report: impl Fn(Report) + Send + 'static) -> std::io::Result<Self> {
        Self::with(local, Leaving::shared(), move || discover(*local.ip()), report)
    }

    fn with(
        local: SocketAddrV4,
        leaving: Arc<Leaving>,
        find: impl FnOnce() -> Result<Router, String> + Send + 'static,
        report: impl Fn(Report) + Send + 'static,
    ) -> std::io::Result<Self> {
        let address: Arc<Mutex<Option<SocketAddrV4>>> = Arc::default();
        let (stop, stopped) = channel();
        let (finished, done) = channel();
        let (at, stopped_before) = (address.clone(), leaving.clone());
        let place = leaving.enter();
        std::thread::Builder::new().name("port-forward".into()).spawn(move || {
            // Taken on this thread: when it can't be started, nothing is taken and the next one
            // still waits for them. Only those ahead of it: stopped before it first runs, its own
            // end is in that list too.
            let before = stopped_before.take(place, local.port());
            let busy = || report(Report::Failed("the router is still busy with the last request: try again in a moment".into()));
            if turn(&before, SETTLE, busy) {
                hold(local, find, &stopped, |r| {
                    *at.lock().unwrap_or_else(PoisonError::into_inner) = if let Report::Open { at, .. } = &r { Some(*at) } else { None };
                    report(r);
                });
            }
            let _ = finished.send(());
        })?;
        Ok(Self { address, stop: Some(stop), done: Some(done), port: local.port(), place, leaving })
    }

    pub(crate) fn address(&self) -> Option<SocketAddrV4> {
        *self.address.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stop it without waiting: its thread removes the mapping by itself, and the next forward for
    /// the same port waits for that ([`start`](Self::start)).
    pub(crate) fn retire(mut self) {
        self.stop = None;
        if let Some(done) = self.done.take() {
            self.leaving.add(self.place, self.port, done);
        }
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.stop = None;
        // Long enough for a router that answers; its thread goes on after that by itself, and the
        // next forward for the port, in this session or another, waits for it.
        if let Some(done) = self.done.take()
            && done.recv_timeout(CLOSE_LIMIT) == Err(RecvTimeoutError::Timeout)
        {
            self.leaving.add(self.place, self.port, done);
        }
    }
}

/// The thread of a [`Forward`]: open, renew until `stopped`, remove.
fn hold(local: SocketAddrV4, find: impl FnOnce() -> Result<Router, String>, stopped: &Receiver<()>, report: impl Fn(Report)) {
    let over = || !matches!(stopped.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
    // Stopped while it waited its turn: nothing is searched for.
    if over() {
        return;
    }
    let found = find();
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
    let mut lease = match ip.map_err(Unopened::from).and_then(|ip| Lease::open(router, ip, local, &over)) {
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
    let mut wait = LIFETIME / 2;
    while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
        let before = lease.outside;
        match lease.renew() {
            Ok(()) => {
                wait = LIFETIME / 2;
                if lease.outside != before {
                    report(Report::Open { at: lease.outside, router: home });
                }
            }
            Err(_) if lease.good.elapsed() + RETRY < LIFETIME => wait = RETRY,
            Err(why) => {
                report(Report::Failed(format!("the router stopped letting people in: {why}")));
                break;
            }
        }
    }
    let port = lease.outside.port();
    if let Err(why) = lease.close() {
        log::warn!("private session: the router kept the port open: {why}");
        report(Report::Kept { router: home, port, why });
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
}

impl Lease {
    /// Map a port on `router`, whose outside address is `ip`, to `local`. Once `over` says the
    /// forward was stopped, the router is asked for nothing more: no other port, and no mapping
    /// without an end.
    fn open(router: Router, ip: Ipv4Addr, local: SocketAddrV4, over: &dyn Fn() -> bool) -> Result<Self, Unopened> {
        let stopped = || Unopened::from("sharing with other networks was turned off".to_string());
        let mut last = String::new();
        // The same port outside, or a spare one when another device has it.
        for port in [local.port(), spare_port(), spare_port()] {
            if over() {
                return Err(stopped());
            }
            let mut made = add(&router, port, local, LIFETIME);
            let permanent = made.as_ref().is_err_and(|e| e.code == Some(ONLY_PERMANENT));
            if permanent {
                if over() {
                    return Err(stopped());
                }
                made = add(&router, port, local, Duration::ZERO);
            }
            match made {
                Ok(()) => return Ok(Self { router, local, outside: SocketAddrV4::new(ip, port), permanent, good: Instant::now() }),
                Err(e) if e.code == Some(CONFLICT) => last = e.text,
                // No word from the router (no answer, or one that can't be read): it may have
                // made the mapping all the same, and nothing would ever remove it.
                Err(e) if e.code.is_none() => return Err(Unopened { kept: undo(&router, port, local).map(|why| (port, why)), why: e.text }),
                Err(e) => return Err(e.text.into()),
            }
        }
        Err(last.into())
    }

    /// Ask for the mapping again, and where it is now (a provider may change the address).
    fn renew(&mut self) -> Result<(), String> {
        let lease = if self.permanent { Duration::ZERO } else { LIFETIME };
        add(&self.router, self.outside.port(), self.local, lease).map_err(|e| e.text)?;
        self.outside.set_ip(public_ip(&self.router)?);
        self.good = Instant::now();
        Ok(())
    }

    /// Remove the mapping while it is still this machine's; why the router kept it, when it did.
    fn close(self) -> Result<(), String> {
        let port = self.outside.port();
        match owner(&self.router, port, self.local) {
            Ok(Owner::Us) => remove(&self.router, port),
            // Gone already, or another device's since (the lease ran out, the router started
            // again): not ours to remove.
            Ok(Owner::Nobody | Owner::Other) => Ok(()),
            // No word on whose it is now. An earlier answer doesn't settle it (the router may
            // have started again since), so nothing is removed on a guess: it is told.
            Err(why) => Err(format!("it didn't say whose port {port} is now ({why})")),
        }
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
    let client = text::element(&entry, "NewInternalClient").and_then(|c| c.parse::<Ipv4Addr>().ok());
    let inside = text::element(&entry, "NewInternalPort").and_then(|p| p.parse::<u16>().ok());
    match (client, inside) {
        (Some(client), Some(inside)) if SocketAddrV4::new(client, inside) == local => Ok(Owner::Us),
        (Some(_), Some(_)) => Ok(Owner::Other),
        _ => Err("its answer about the port can't be read".into()),
    }
}

/// Remove the mapping of TCP `port`; why the router kept it, when it did.
fn remove(router: &Router, port: u16) -> Result<(), String> {
    let port = port.to_string();
    let args = [("NewRemoteHost", ""), ("NewExternalPort", port.as_str()), ("NewProtocol", "TCP")];
    call(router, "DeletePortMapping", &args).map(drop).map_err(|e| e.text)
}

/// After a request for `port` the router gave no word on: remove the mapping when the router has
/// it and it leads to `local` (another device's is left alone). Why it may still be there: the
/// router keeps it, or it didn't say whether it has it or where it leads. Nothing only when the
/// router says there is none, or names another device.
fn undo(router: &Router, port: u16, local: SocketAddrV4) -> Option<String> {
    match owner(router, port, local) {
        Ok(Owner::Us) => remove(router, port).err(),
        Ok(Owner::Nobody | Owner::Other) => None,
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
    let body = call(router, "GetExternalIPAddress", &[]).map_err(|e| e.text)?;
    let ip = text::element(&body, "NewExternalIPAddress").and_then(|ip| ip.parse().ok());
    let ip: Ipv4Addr = ip.ok_or("the router gave no outside address")?;
    match is_public(ip) {
        true => Ok(ip),
        false => Err("your internet provider shares one address between customers, so people outside can't reach this computer".into()),
    }
}

/// Search the network `local` is on for a router that maps ports.
fn discover(local: Ipv4Addr) -> Result<Router, String> {
    if !is_local(local) {
        return Err("this computer isn't behind a home router on that network".into());
    }
    let cant = |e: std::io::Error| format!("can't search the network: {e}");
    let socket = UdpSocket::bind(SocketAddr::new(local.into(), 0)).map_err(cant)?;
    for target in SEARCH_TARGETS {
        let search = format!("M-SEARCH * HTTP/1.1\r\nHOST: {SSDP}\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {target}\r\n\r\n");
        socket.send_to(search.as_bytes(), SSDP).map_err(cant)?;
    }
    let deadline = Instant::now() + SEARCH_TIME;
    let mut buf = [0u8; 2048];
    let mut tried: Vec<RouterUrl> = Vec::new();
    let mut last = "no router on this network opens ports for apps (UPnP may be off in its settings)".to_string();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(last);
        }
        socket.set_read_timeout(Some(left)).map_err(cant)?;
        let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buf) else { continue };
        let Some(url) = buf.get(..n).and_then(|d| trusted_location(d, *from.ip())) else { continue };
        // A device that answers over and over can't keep us here.
        if tried.contains(&url) || tried.len() >= 4 {
            continue;
        }
        tried.push(url.clone());
        match describe(&url) {
            Ok(router) => return Ok(router),
            Err(e) => last = e,
        }
    }
}

/// The description URL in a search answer from `from`, if it may be trusted.
fn trusted_location(data: &[u8], from: Ipv4Addr) -> Option<RouterUrl> {
    let url = RouterUrl::parse(text::ssdp_location(std::str::from_utf8(data).ok()?)?)?;
    (is_local(from) && url.host == from).then_some(url)
}

/// Read the device description at `url` and find its WAN connection service.
fn describe(url: &RouterUrl) -> Result<Router, String> {
    let mut response = agent().get(url.to_string()).call().map_err(|e| format!("can't read the router's description: {e}"))?;
    if response.status().as_u16() != 200 {
        return Err(format!("the router answered {}", response.status().as_u16()));
    }
    let (service, control) = text::wan_service(&read(&mut response)?).ok_or("the router offers no port mapping")?;
    let control = url.join(&control).ok_or("the router's control address isn't on the router")?;
    Ok(Router { control, service })
}

fn call(router: &Router, action: &str, args: &[(&str, &str)]) -> Result<String, Failed> {
    let sent = agent()
        .post(router.control.to_string())
        .header("SOAPAction", format!("\"{}#{action}\"", router.service))
        .content_type("text/xml; charset=\"utf-8\"")
        .send(text::soap(&router.service, action, args));
    let mut response = sent.map_err(|e| Failed::new(format!("can't reach the router: {e}")))?;
    let status = response.status().as_u16();
    let body = read(&mut response).map_err(Failed::new)?;
    if status == 200 {
        return Ok(body);
    }
    let code = text::error_code(&body);
    let text = match code {
        Some(CONFLICT) => "the port is already open for another device".into(),
        Some(606) => "the router doesn't let apps open ports (it is turned off in its settings)".into(),
        Some(c) => format!("the router refused ({c})"),
        None => format!("the router answered {status}"),
    };
    Err(Failed { code, text })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(HTTP_TIMEOUT)).http_status_as_error(false).max_redirects(0).proxy(None).build().new_agent()
}

fn read(response: &mut ureq::http::Response<ureq::Body>) -> Result<String, String> {
    response.body_mut().with_config().limit(MAX_BODY).read_to_string().map_err(|e| format!("can't read the router's answer: {e}"))
}

/// An address anyone on the internet can send to.
fn is_public(ip: Ipv4Addr) -> bool {
    let [a, ..] = ip.octets();
    !(a == 0 || a >= 224 || ip.is_loopback() || is_local(ip) || ip.is_documentation())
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
mod tests;
