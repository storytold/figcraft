//! Server addresses (`ws(s)://host[:port][/path][?query]`) read without networking, so the engine
//! checks an address by the same rules the collaboration link connects with. Errors never echo the
//! address. Team library share links are read here too ([`team_library`]), so a plugin directory
//! lists the libraries a plugin enables as the app then admits them.

use serde::{Deserialize, Serialize};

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

/// What a team library's share link or a server address names: the server (its WebSocket URL,
/// `ws(s)://host:port/path/`, with `?cert=…` when it pins a certificate) and, for a link, the
/// file (`None`: any library on that server). A link's token is never part of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamLibrary {
    pub server: String,
    pub file: Option<String>,
}

const NOT_A_TEAM_LINK: &str =
    "isn't a team library's share link (figcraft://join?…&file=…, ws://host:port/?file=…) or a server address (host:port, ws://…, wss://…)";

/// Read `entry`: a share link (`figcraft://join?host=…|server=…&file=…`, `ws(s)://…?file=…`, a
/// team-list link) or a server address alone (`host:port`, `ws(s)://host[:port][/path]`). Anything
/// that could be read two ways (escapes, a key given twice, user info, a fragment) is refused.
pub fn team_library(entry: &str) -> Result<TeamLibrary, &'static str> {
    let entry = entry.trim();
    if entry.is_empty() || entry.len() > MAX_LINK || !entry.bytes().all(|b| b.is_ascii_graphic()) || entry.contains(['%', '#', '@', '\\']) {
        return Err(NOT_A_TEAM_LINK);
    }
    let Some((scheme, rest)) = entry.split_once("://") else {
        // A server's `host:port` alone.
        return if valid_host(entry) {
            Ok(TeamLibrary { server: format!("ws://{}/", entry.to_ascii_lowercase()), file: None })
        } else {
            Err(NOT_A_TEAM_LINK)
        };
    };
    let (server, pairs) = if scheme.eq_ignore_ascii_case("figcraft") {
        let (path, query) = rest.split_once('?').ok_or(NOT_A_TEAM_LINK)?;
        if !path.trim_end_matches('/').eq_ignore_ascii_case("join") {
            return Err(NOT_A_TEAM_LINK);
        }
        let pairs = query_pairs(query)?;
        let server = match (pair(&pairs, "server"), pair(&pairs, "host")) {
            (Some(url), None) if !url.contains('?') => endpoint(&Address::split(url).map_err(|_| NOT_A_TEAM_LINK)?)?,
            (None, Some(host)) if valid_host(host) => format!("ws://{}/", host.to_ascii_lowercase()),
            _ => return Err(NOT_A_TEAM_LINK),
        };
        (server, pairs)
    } else {
        let a = Address::split(entry).map_err(|_| NOT_A_TEAM_LINK)?;
        (endpoint(&a)?, query_pairs(a.query)?)
    };
    if pair(&pairs, "code").is_some() || pair(&pairs, "key").is_some() {
        return Err(NOT_A_TEAM_LINK);
    }
    // A pinned certificate is part of which server is trusted.
    let server = match pair(&pairs, "cert") {
        Some(cert) if server.starts_with("wss://") && cert.len() == 43 && id_chars(cert) => format!("{server}?cert={cert}"),
        Some(_) => return Err(NOT_A_TEAM_LINK),
        None => server,
    };
    let file = match pair(&pairs, "file") {
        Some(f) if (1..=64).contains(&f.len()) && id_chars(f) => Some(f.to_string()),
        Some(_) => return Err(NOT_A_TEAM_LINK),
        None if pairs.iter().all(|(k, _)| *k == "cert") => None,
        None => return Err(NOT_A_TEAM_LINK),
    };
    Ok(TeamLibrary { server, file })
}

/// Keys a team library link may have that name no credential: the server, the file, a pinned
/// certificate and the team-list flag.
const PUBLIC_LINK_KEYS: [&str; 5] = ["host", "server", "file", "cert", "team"];

/// Why an entry that [`carries_credential`] isn't published (it follows the entry's place).
pub const PUBLISHED_CREDENTIAL: &str = "carries a token (or another key a share link may hold): a plugin directory gives the whole plugin to anyone who can reach it, so name the library without it, by its team-list link (figcraft://join?…&team=1) or as ws://host:port/?file=…";

/// Whether `entry` (a share link or server address) carries more than which server and file it
/// names: a `token`, or any other key a link may hold. Such an entry mustn't be published where
/// anyone can read it, as in a plugin directory's bundles.
pub fn carries_credential(entry: &str) -> bool {
    let Some((_, query)) = entry.trim().split_once('?') else { return false };
    query.split('&').filter(|p| !p.is_empty()).any(|p| !PUBLIC_LINK_KEYS.contains(&p.split_once('=').map_or(p, |(k, _)| k)))
}

/// `ws(s)://host:port/path/` of an address (the host's name in lower case); a path with `.` or
/// `..` segments isn't one.
fn endpoint(a: &Address) -> Result<String, &'static str> {
    if !safe_path(a.path) {
        return Err(NOT_A_TEAM_LINK);
    }
    let path = if a.path.ends_with('/') { a.path.to_string() } else { format!("{}/", a.path) };
    Ok(format!("{}://{}{path}", if a.secure { "wss" } else { "ws" }, a.host.to_ascii_lowercase()))
}

fn id_chars(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A query's `key=value` pairs; a key given twice is refused, so no reader takes the other one.
fn query_pairs(query: &str) -> Result<Vec<(&str, &str)>, &'static str> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for p in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        if out.iter().any(|(seen, _)| *seen == k) {
            return Err(NOT_A_TEAM_LINK);
        }
        out.push((k, v));
    }
    Ok(out)
}

fn pair<'a>(pairs: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}
