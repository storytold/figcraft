//! Finding the home router: ask the local network who maps ports (SSDP), and settle on one answer.
//!
//! Any device on the network can answer, so an answer is only a claim. Invariants:
//! - Every answer that comes in time is heard before one is used: the first isn't taken because it
//!   was quick.
//! - One is trusted only from a local address, and only for a description on that very address
//!   ([`trusted_location`]).
//! - Two that claim different public addresses can't both be the way in. Nothing here tells which
//!   one lies, so neither is asked for a port, and the person hosting is told which devices they
//!   are ([`choose`]).
//!
//! shortcut: a false router that is the only one to answer (UPnP is off in the real one), or that
//! repeats the real one's address, isn't told apart. Its address would have to be compared with
//! the default gateway's, which the standard library can't read; do that when a shared crate reads
//! it natively. Such a device can keep people out. It can't read the session or pass for this
//! computer: invites pin the certificate.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use super::text::{self, RouterUrl};
use super::{Router, agent, is_local, public_ip, read};

/// How long to listen for routers after asking.
const SEARCH_TIME: Duration = Duration::from_millis(1500);
/// How often a search looks whether it was stopped.
const LOOK: Duration = Duration::from_millis(100);
/// Most devices heard, and most descriptions of one: a device that answers over and over can't
/// keep the search busy, or keep another's answer out.
const MAX_DEVICES: usize = 4;
const MAX_PER_DEVICE: usize = 2;
const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
const SEARCH_TARGETS: [&str; 2] = ["urn:schemas-upnp-org:device:InternetGatewayDevice:1", "urn:schemas-upnp-org:device:InternetGatewayDevice:2"];

/// Search the network `local` is on for a router that maps ports. Once `over` says the forward
/// was stopped it ends soon, so quitting doesn't wait for a search nobody needs.
pub(super) fn discover(local: Ipv4Addr, over: &dyn Fn() -> bool) -> Result<Router, String> {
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
    let mut heard: Vec<RouterUrl> = Vec::new();
    while !over() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        socket.set_read_timeout(Some(left.min(LOOK))).map_err(cant)?;
        let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buf) else { continue };
        if let Some(url) = buf.get(..n).and_then(|d| trusted_location(d, *from.ip())) {
            hear(&mut heard, url);
        }
    }
    choose(&heard, over)
}

/// Keep `url`, unless it is there already, or its device or the network has said enough.
fn hear(heard: &mut Vec<RouterUrl>, url: RouterUrl) {
    let of_device = heard.iter().filter(|u| u.host == url.host).count();
    let mut devices: Vec<Ipv4Addr> = heard.iter().map(|u| u.host).collect();
    devices.sort_unstable();
    devices.dedup();
    let room = if of_device == 0 { devices.len() < MAX_DEVICES } else { of_device < MAX_PER_DEVICE };
    if room && !heard.contains(&url) {
        heard.push(url);
    }
}

/// The router among those described at `heard`: the first that maps ports and has a public
/// address, unless another claims a different one.
pub(super) fn choose(heard: &[RouterUrl], over: &dyn Fn() -> bool) -> Result<Router, String> {
    let mut found: Vec<(Router, Ipv4Addr)> = Vec::new();
    let mut last = "no router on this network opens ports for apps (UPnP may be off in its settings)".to_string();
    for url in heard {
        if over() {
            return Err("sharing with other networks was turned off".into());
        }
        match describe(url).and_then(|r| public_ip(&r).map(|ip| (r, ip))) {
            Ok(claim) => found.push(claim),
            Err(why) => last = why,
        }
    }
    let Some((router, ip)) = found.first() else { return Err(last) };
    if let Some((other, elsewhere)) = found.iter().find(|(_, other)| other != ip) {
        let (a, b) = (router.control.host, other.control.host);
        return Err(format!(
            "two devices on this network say they are its router, and name different addresses outside ({a} says {ip}, {b} says {elsewhere}): \
             neither was asked to open a port; turn off the one that isn't your router, or its UPnP"
        ));
    }
    Ok(router.clone())
}

/// The description URL in a search answer from `from`, if it may be trusted.
pub(super) fn trusted_location(data: &[u8], from: Ipv4Addr) -> Option<RouterUrl> {
    let url = RouterUrl::parse(text::ssdp_location(std::str::from_utf8(data).ok()?)?)?;
    (is_local(from) && url.host == from).then_some(url)
}

/// Read the device description at `url` and find its WAN connection service.
fn describe(url: &RouterUrl) -> Result<Router, String> {
    let mut response = agent().get(url.to_string()).call().map_err(|e| format!("can't read the router's description: {e}"))?;
    if response.status().as_u16() != 200 {
        return Err(format!("the router answered {}", response.status().as_u16()));
    }
    let description = text::plain(&read(&mut response)?);
    let (service, control) = text::wan_service(&description).ok_or("the router offers no port mapping")?;
    let control = url.join(text::url_base(&description).as_deref(), &control).ok_or("the router's control address isn't on the router")?;
    Ok(Router { control, service })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_device_cant_keep_the_others_unheard() {
        let url = |host: u8, port: u16| RouterUrl { host: Ipv4Addr::new(192, 168, 1, host), port, path: "/".into() };
        let mut heard = Vec::new();
        for port in 1..100 {
            hear(&mut heard, url(66, port));
        }
        hear(&mut heard, url(1, 80));
        hear(&mut heard, url(1, 80));
        assert_eq!(heard, [url(66, 1), url(66, 2), url(1, 80)]);
        for host in 100..200 {
            hear(&mut heard, url(host, 80));
        }
        assert_eq!(heard.iter().filter(|u| u.port == 80).count(), 3, "and the search ends");
    }
}
