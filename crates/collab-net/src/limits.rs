//! Transport limits, shared by the native transport and the browser client.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

/// Transport limits (the collaboration core has its own: [`figcraft_collab::Limits`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetLimits {
    /// Sockets a host keeps open at once, joined or not.
    pub max_connections: usize,
    /// Largest message a client may send once it has joined (a batch can carry images), and
    /// before: its hello.
    pub max_client_message: usize,
    pub max_hello: usize,
    /// Largest message a client accepts from the host (a welcome carries the whole document): 1 GiB,
    /// room for any file up to 1023 MiB and well past the servers' defaults, while a hostile server
    /// (any link can name one) can't make the app or a browser tab buffer more than that.
    pub max_server_message: usize,
    /// Messages a client may send per second on average, and in a burst; beyond that it is
    /// disconnected.
    pub rate: f64,
    pub burst: f64,
    /// A new connection must finish the WebSocket handshake and say hello within this.
    pub hello_timeout: Duration,
    /// A connection with no traffic for this long is dead.
    pub idle_timeout: Duration,
    /// How long a one-shot request connection (hosting, a library, a plugin directory — and, most
    /// importantly, publishing a file) waits for the server's reply before giving up. Publishing
    /// uploads a whole file and a large one on a slow link takes the server a while to receive and
    /// answer, so this is longer than `idle_timeout` (a large project on a slow connection can
    /// easily need several minutes).
    pub request_reply_timeout: Duration,
    /// A client pings this often, whatever else it sends (keeps it under `idle_timeout`).
    pub keepalive: Duration,
    /// Messages queued for one client before it counts as stuck and is disconnected.
    pub queue: usize,
    /// How long a write may block.
    pub write_timeout: Duration,
    /// Most connections from one address at once (an IPv6 address counts by its /64; 0: no cap).
    pub max_per_address: usize,
    /// The reverse proxy in front of a host, whose `X-Forwarded-For` names the client: only
    /// connections from this address, or this range of addresses, are believed (the header is
    /// anyone's to forge).
    pub trusted_proxy: Option<ProxyRange>,
    /// Bytes queued for one client before it counts as stuck (one message always fits an empty
    /// queue), for one block of addresses (an IPv4 address, an IPv6 /48), and for every client
    /// together (a broadcast counted once; past it the biggest consumer is dropped).
    pub max_queued_bytes: usize,
    pub max_queued_block: usize,
    pub max_queued_total: usize,
    /// Bytes being read into messages (not whole yet) for one block, and for every connection:
    /// past them the biggest readers are dropped.
    pub max_reading_block: usize,
    pub max_reading_total: usize,
    /// Bytes of messages handed to the hub and not handled yet, all connections together: past it
    /// a connection is dropped as busy instead of piling more on.
    pub max_in_flight: usize,
    /// Largest message on a connection that only asks small things (browsing a plugin directory).
    pub max_request: usize,
    /// Connections only sessions (`Hello`) and the operator may take: one-shot requests leave them.
    pub reserve_for_sessions: usize,
    /// A one-shot request connection (hosting, a library, a plugin directory) with no traffic for
    /// this long is dropped.
    pub request_idle: Duration,
}

impl Default for NetLimits {
    fn default() -> Self {
        Self {
            max_connections: 64,
            max_client_message: figcraft_collab::Limits::default().max_message_bytes,
            max_hello: 64 << 10,
            max_server_message: 1 << 30,
            rate: 100.0,
            burst: 400.0,
            hello_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(45),
            request_reply_timeout: Duration::from_secs(300),
            keepalive: Duration::from_secs(15),
            queue: 1024,
            write_timeout: Duration::from_secs(10),
            max_per_address: 0,
            trusted_proxy: None,
            max_queued_bytes: 160 << 20,
            max_queued_block: usize::MAX,
            max_queued_total: usize::MAX,
            max_reading_block: usize::MAX,
            max_reading_total: usize::MAX,
            max_in_flight: usize::MAX,
            max_request: 64 << 10,
            reserve_for_sessions: 0,
            request_idle: Duration::from_secs(45),
        }
    }
}

/// The addresses a host believes `X-Forwarded-For` from: one address (`127.0.0.1`), or a range of
/// them (`10.0.0.0/8`) for a proxy whose own address isn't fixed (one in a container network).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProxyRange {
    /// The range's first address (IPv4-mapped IPv6 as IPv4), and how many of its leading bits count.
    net: IpAddr,
    prefix: u8,
}

impl ProxyRange {
    /// `127.0.0.1`, `::1`, `10.0.0.0/8` or `fd00::/8`; bits past the prefix are ignored
    /// (`10.1.2.3/8` is `10.0.0.0/8`). `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let (addr, prefix) = match text.trim().split_once('/') {
            Some((a, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (a.parse::<IpAddr>().ok()?, Some(p.parse::<u8>().ok()?)),
            Some(_) => return None,
            None => (text.trim().parse::<IpAddr>().ok()?, None),
        };
        let (addr, prefix) = match addr {
            IpAddr::V4(_) => (addr, prefix.unwrap_or(32)),
            IpAddr::V6(v6) => match (v6.to_ipv4_mapped(), prefix) {
                (Some(v4), None) => (IpAddr::V4(v4), 32),
                (Some(v4), Some(p)) if p >= 96 => (IpAddr::V4(v4), p - 96),
                _ => (addr, prefix.unwrap_or(128)),
            },
        };
        let net = match addr {
            IpAddr::V4(v4) if prefix <= 32 => IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask32(prefix))),
            IpAddr::V6(v6) if prefix <= 128 => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask128(prefix))),
            _ => return None,
        };
        Some(Self { net, prefix })
    }

    /// Whether `ip` (IPv4-mapped IPv6 counting as IPv4) is in the range. An IPv6 range holds an
    /// IPv4 address when it holds its mapped form (`::/0` holds every address).
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.net, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => u32::from(ip) & mask32(self.prefix) == u32::from(net),
            (IpAddr::V6(net), IpAddr::V6(ip)) => u128::from(ip) & mask128(self.prefix) == u128::from(net),
            (IpAddr::V6(net), IpAddr::V4(ip)) => u128::from(ip.to_ipv6_mapped()) & mask128(self.prefix) == u128::from(net),
            (IpAddr::V4(_), IpAddr::V6(_)) => false,
        }
    }
}

/// The leading `prefix` bits set (at most 32).
fn mask32(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix.min(32))).unwrap_or(0)
}

/// The leading `prefix` bits set (at most 128).
fn mask128(prefix: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(prefix.min(128))).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_reply_wait_is_longer_than_idle() {
        let d = NetLimits::default();
        // Publishing uploads a whole file; a slow link must not cut it off at the session idle
        // timeout. Keep the reply wait comfortably above it.
        assert!(d.request_reply_timeout > d.idle_timeout);
    }

    #[test]
    fn a_proxy_is_one_address_or_a_range() {
        let one = ProxyRange::parse("127.0.0.1").unwrap();
        assert!(one.contains("127.0.0.1".parse().unwrap()));
        assert!(one.contains("::ffff:127.0.0.1".parse().unwrap()), "IPv4-mapped counts as IPv4");
        assert!(!one.contains("127.0.0.2".parse().unwrap()));
        let net = ProxyRange::parse(" 10.0.0.0/8 ").unwrap();
        assert!(net.contains("10.0.1.5".parse().unwrap()) && net.contains("10.255.255.255".parse().unwrap()));
        assert!(!net.contains("11.0.0.1".parse().unwrap()) && !net.contains("192.168.0.1".parse().unwrap()));
        assert_eq!(ProxyRange::parse("10.1.2.3/8"), Some(net), "bits past the prefix are ignored");
        assert_eq!(ProxyRange::parse("::ffff:10.0.0.0/104"), Some(net), "an IPv4-mapped range is IPv4");
        let v6 = ProxyRange::parse("fd00::/8").unwrap();
        assert!(v6.contains("fd12:3456::1".parse().unwrap()) && !v6.contains("fe80::1".parse().unwrap()));
        assert!(!v6.contains("10.0.0.1".parse().unwrap()), "an IPv4 address outside the range");
        assert!(!net.contains("fd00::1".parse().unwrap()), "an IPv4 range holds no IPv6 address");
        // An IPv6 range wider than the mapped addresses' /96 holds IPv4 peers through their mapped form.
        let mapped = ProxyRange::parse("::ffff:10.0.0.1/95").unwrap();
        assert!(mapped.contains("10.0.0.1".parse().unwrap()) && mapped.contains("::ffff:203.0.113.1".parse().unwrap()));
        assert!(ProxyRange::parse("::/0").unwrap().contains("203.0.113.1".parse().unwrap()));
        assert!(ProxyRange::parse("::1").unwrap().contains("::1".parse().unwrap()));
        assert!(ProxyRange::parse("0.0.0.0/0").unwrap().contains("203.0.113.1".parse().unwrap()));
        for bad in ["", "localhost", "10.0.0.0/33", "fd00::/129", "10.0.0.0/", "10.0.0.0/-1", "10.0.0.0/8/8", "10.0.0.0/+8"] {
            assert_eq!(ProxyRange::parse(bad), None, "{bad:?}");
        }
    }
}
