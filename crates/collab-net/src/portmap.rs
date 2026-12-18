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
//! - One [`Forward`] at a time talks to the router about a port: a replacement is given the one
//!   before it and starts only once that one has removed its mapping ([`Forward::retire`]), so a
//!   late removal never takes the new mapping away. One that is still not done after [`SETTLE`]
//!   makes the replacement fail: it asks the router for nothing.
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

mod text;

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use text::RouterUrl;

/// The lease asked for, renewed at half of it.
const LIFETIME: Duration = Duration::from_secs(20 * 60);
/// How long to wait after a renewal that failed, while the lease still runs.
const RETRY: Duration = Duration::from_secs(60);
/// How long Stop sharing waits for the mapping to be removed.
const CLOSE_LIMIT: Duration = Duration::from_millis(800);
/// The longest a new [`Forward`] waits for the one before it to finish with the router (each of its
/// requests ends within [`HTTP_TIMEOUT`], so it does end). Past it the new one fails ([`turn`]).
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
    /// The port is open at this address outside (told again when the address changes).
    Open(SocketAddrV4),
    /// It isn't open, or no longer: why. Only [`Report::Kept`] may follow.
    Failed(String),
    /// Asked to remove the mapping of `port`, the router didn't, or it gave no word on whether it
    /// made one: the port may still be open. Why.
    Kept { port: u16, why: String },
}

/// A port held open on the router until this is dropped or retired.
pub(crate) struct Forward {
    /// Where people outside reach the port, once it is open.
    address: Arc<Mutex<Option<SocketAddrV4>>>,
    /// Dropped to end the thread.
    stop: Option<Sender<()>>,
    /// Hears from the thread when it has finished with the router.
    done: Option<Receiver<()>>,
}

impl Forward {
    /// Ask the router for `local`'s port, once the forward `after` came from has finished
    /// ([`retire`](Self::retire)). `report` gets the outside address once it is open (again if it
    /// changes), or why it isn't.
    pub(crate) fn start(local: SocketAddrV4, after: Option<Receiver<()>>, report: impl Fn(Report) + Send + 'static) -> std::io::Result<Self> {
        Self::with(local, after, move || discover(*local.ip()), report)
    }

    fn with(
        local: SocketAddrV4,
        after: Option<Receiver<()>>,
        find: impl FnOnce() -> Result<Router, String> + Send + 'static,
        report: impl Fn(Report) + Send + 'static,
    ) -> std::io::Result<Self> {
        let address: Arc<Mutex<Option<SocketAddrV4>>> = Arc::default();
        let (stop, stopped) = channel();
        let (finished, done) = channel();
        let at = address.clone();
        std::thread::Builder::new().name("port-forward".into()).spawn(move || {
            if after.is_none_or(|before| turn(&before, SETTLE, &report)) {
                hold(local, find, &stopped, |r| {
                    *at.lock().unwrap_or_else(PoisonError::into_inner) = if let Report::Open(a) = &r { Some(*a) } else { None };
                    report(r);
                });
            }
            let _ = finished.send(());
        })?;
        Ok(Self { address, stop: Some(stop), done: Some(done) })
    }

    pub(crate) fn address(&self) -> Option<SocketAddrV4> {
        *self.address.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stop it without waiting: its thread removes the mapping by itself. What the next forward
    /// for the same port waits on ([`start`](Self::start)).
    pub(crate) fn retire(mut self) -> Option<Receiver<()>> {
        self.stop = None;
        self.done.take()
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.stop = None;
        // Long enough for a router that answers; its thread goes on after that by itself.
        if let Some(done) = self.done.take() {
            let _ = done.recv_timeout(CLOSE_LIMIT);
        }
    }
}

/// Wait for the forward `before` this one to finish with the router: its thread's end (the sender
/// dropped) is as good as its word. False when it hasn't within `limit`: asking now, its late
/// removal could take the new mapping away, so the failure is reported and nothing is asked for.
/// It returns only once the one before has finished, so whatever comes next still waits for it.
fn turn(before: &Receiver<()>, limit: Duration, report: &impl Fn(Report)) -> bool {
    if before.recv_timeout(limit) != Err(RecvTimeoutError::Timeout) {
        return true;
    }
    report(Report::Failed("the router is still busy with the last request: try again in a moment".into()));
    let _ = before.recv();
    false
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
    let mut lease = match found.map_err(Unopened::from).and_then(|router| Lease::open(router, local)) {
        Ok(l) => l,
        Err(e) => {
            report(Report::Failed(e.why));
            return e.kept.map(|(port, why)| Report::Kept { port, why }).map_or((), report);
        }
    };
    if !over() {
        report(Report::Open(lease.outside));
    }
    let mut wait = LIFETIME / 2;
    while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
        let before = lease.outside;
        match lease.renew() {
            Ok(()) => {
                wait = LIFETIME / 2;
                if lease.outside != before {
                    report(Report::Open(lease.outside));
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
        report(Report::Kept { port, why });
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
    fn open(router: Router, local: SocketAddrV4) -> Result<Self, Unopened> {
        let ip = public_ip(&router)?;
        let mut last = String::new();
        // The same port outside, or a spare one when another device has it.
        for port in [local.port(), spare_port(), spare_port()] {
            let mut made = add(&router, port, local, LIFETIME);
            let permanent = made.as_ref().is_err_and(|e| e.code == Some(ONLY_PERMANENT));
            if permanent {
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

    /// Remove the mapping; why the router kept it, when it did.
    fn close(self) -> Result<(), String> {
        remove(&self.router, self.outside.port())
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
    let outside = port.to_string();
    let args = [("NewRemoteHost", ""), ("NewExternalPort", outside.as_str()), ("NewProtocol", "TCP")];
    let unknown = |why: &str| Some(format!("it may have opened port {port} and didn't say ({why})"));
    let entry = match call(router, "GetSpecificPortMappingEntry", &args) {
        Ok(entry) => entry,
        Err(e) if e.code == Some(NO_ENTRY) => return None,
        Err(e) => return unknown(&e.text),
    };
    let (Some(client), Some(inside)) = (text::element(&entry, "NewInternalClient"), text::element(&entry, "NewInternalPort")) else {
        return unknown("its answer about the port can't be read");
    };
    let ours = client == local.ip().to_string() && inside == local.port().to_string();
    ours.then(|| remove(router, port).err()).flatten()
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
