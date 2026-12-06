//! Server addresses (`ws(s)://host[:port][/path][?query]`) read without networking, so the engine
//! checks an address by the same rules the collaboration link connects with. Errors never echo the
//! address.

/// Longest link accepted (anything longer isn't one of ours).
pub const MAX_LINK: usize = 2048;

/// A server address in parts. `host` always has a port (a missing one is the scheme's: 80 or
/// 443); `path` starts with `/`; `query` is undecoded.
pub struct Address<'a> {
    pub secure: bool,
    pub host: String,
    pub path: &'a str,
    pub query: &'a str,
}

impl<'a> Address<'a> {
    /// Read `url` (see [`clean`]), or say what is wrong with it.
    pub fn split(url: &'a str) -> Result<Self, &'static str> {
        const BAD: &str = "that's not a server address: expected ws://host:port/ or wss://host/";
        let url = clean(url);
        if url.len() > MAX_LINK {
            return Err(BAD);
        }
        let (scheme, rest) = url.split_once("://").ok_or(BAD)?;
        let secure = if scheme.eq_ignore_ascii_case("ws") {
            false
        } else if scheme.eq_ignore_ascii_case("wss") {
            true
        } else {
            return Err(BAD);
        };
        let (before_query, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, path) = match before_query.find('/') {
            Some(i) => before_query.split_at(i),
            None => (before_query, "/"),
        };
        let host = with_port(authority, if secure { 443 } else { 80 });
        if !valid_host(&host) {
            return Err("the address's host isn't a host name or IP address with a port (like 192.168.1.20:47900)");
        }
        if !valid_path(path) {
            return Err("the address's path has characters a server path can't have");
        }
        Ok(Self { secure, host, path, query })
    }
}

/// Without surrounding spaces, quotes or angle brackets.
pub fn clean(s: &str) -> &str {
    s.trim().trim_matches(|c| matches!(c, '<' | '>' | '"' | '\''))
}

/// `authority` with `default` as its port when it has none.
fn with_port(authority: &str, default: u16) -> String {
    let has_port = match authority.rsplit_once(':') {
        // `[v6]` alone has colons inside the brackets only.
        Some((h, p)) => (!h.starts_with('[') || h.ends_with(']')) && !p.contains(']'),
        None => false,
    };
    if has_port { authority.to_string() } else { format!("{authority}:{default}") }
}

/// `ip:port`, `[v6]:port` or `name:port` with a non-zero port.
pub fn valid_host(s: &str) -> bool {
    if s.parse::<std::net::SocketAddr>().is_ok_and(|a| a.port() != 0) {
        return true;
    }
    let Some((name, port)) = s.rsplit_once(':') else { return false };
    port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p != 0)
        && (1..=253).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !name.starts_with(['-', '.'])
}

/// A path without `.` or `..` segments, which an allowlist could never match safely.
pub fn safe_path(p: &str) -> bool {
    !p.split('/').any(|part| matches!(part, "." | ".."))
}

/// A path of unreserved characters and slashes, starting with `/`.
fn valid_path(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 256 && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~'))
}
