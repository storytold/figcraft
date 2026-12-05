//! Invite links and server addresses.
//!
//! An app hosting on its local network serves TLS with a certificate of its own (nobody vouches
//! for it), so its links name it: `cert=<SHA-256, URL-safe base64>` beside a `wss://` server
//! (`figcraft://join?server=wss://…&cert=…&file=…&token=…`, `wss://…/?cert=…&file=…&token=…`). A
//! guest then connects only to a host presenting exactly that certificate.
//!
//! An invite (or share) link names a session's endpoint, its file and a token:
//! `figcraft://join?host=<host:port>&file=<id>&token=<secret>` for a plain `ws://` endpoint at `/`
//! (what the desktop app hosts), `figcraft://join?server=<ws(s)://host[:port][/path]>&file=…&token=…`
//! for any endpoint (a `figcraft-server` behind a TLS reverse proxy, under a path), or the same
//! session as a WebSocket URL `ws(s)://host[:port][/path]?file=<id>&token=<secret>`.
//!
//! The token never travels in the WebSocket request (a proxy's logs would keep it): the client
//! connects to the endpoint and sends the token in its `Hello`. A server address for managing
//! files carries the server's key the same way (`ws://host:port/?key=<key>`). Errors never echo a
//! link or an address.
//!
//! A join by code names the server to ask and the code:
//! `figcraft://join?server=<ws(s)://…>&code=<code>` ([`Invite::parse_join`]); the server says which
//! file and token the code stands for.
//!
//! A file of a server's team list is named by the server and the file, without a token:
//! `figcraft://join?server=<ws(s)://…>&file=<id>&team=1` ([`Invite::team_link`]); the server hands
//! out the file's team link to whoever asks, while the file is shared. Such a link carries no
//! secret: whoever can reach the server may join with it.

use base64::Engine as _;

/// Where a session or a server listens: `ws://host:port/path` or `wss://…` (TLS).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// `host:port` (an IP address, `[v6]:port`, or a host name).
    pub host: String,
    /// The path it answers on: `/`, or a reverse proxy's prefix (`/figcraft/`).
    pub path: String,
    /// `wss://`: TLS (a reverse proxy in front of the server, or an app's own certificate).
    pub secure: bool,
    /// The SHA-256 of the one certificate to accept (`cert=`; `wss://` only), in place of
    /// checking it with the authorities this computer trusts.
    pub cert: Option<[u8; 32]>,
}

/// What an invite link names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub server: Endpoint,
    /// The shared file's id.
    pub file: String,
    /// The link's secret.
    pub token: String,
}

/// What to ask an invite's server before joining: its answer gives the file and token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// The file a join code opens.
    Code(String),
    /// The team link of the invite's file (on the server's team list).
    Team,
}

/// Longest link accepted (anything longer isn't one of ours).
const MAX_LINK: usize = 2048;

/// The query key of a certificate pin.
const CERT: &str = "cert";

const NOT: &str = "that's not a live session invite: expected figcraft://join?host=…&file=…&token=… or ws://host:port/?file=…&token=…";

impl Endpoint {
    /// A plain `ws://host/` endpoint.
    pub fn plain(host: impl Into<String>) -> Self {
        Self { host: host.into(), path: "/".into(), secure: false, cert: None }
    }

    /// A `wss://host/` endpoint presenting the certificate `cert` is the SHA-256 of.
    pub fn pinned(host: impl Into<String>, cert: [u8; 32]) -> Self {
        Self { host: host.into(), path: "/".into(), secure: true, cert: Some(cert) }
    }

    /// `cert=…&` for a pinned endpoint (empty otherwise): a link's query starts with it.
    fn cert_pair(&self) -> String {
        self.cert.map(|c| format!("{CERT}={}&", B64.encode(c))).unwrap_or_default()
    }

    /// Take a `cert=` pin out of `query` into this endpoint: a malformed one, one on a `ws://`
    /// address, or one that contradicts a pin already there is an error (never ignored, which
    /// would join without it).
    fn take_cert(&mut self, query: &mut Vec<(String, String)>) -> Result<(), String> {
        let mut found = None;
        for (_, v) in query.extract_if(.., |(k, _)| k == CERT) {
            let pin = read_cert(&v)?;
            if found.is_some_and(|f| f != pin) || self.cert.is_some_and(|c| c != pin) {
                return Err("the link names two different certificates".into());
            }
            found = Some(pin);
        }
        if let Some(pin) = found {
            if !self.secure {
                return Err("the link names a certificate for a ws:// address: a certificate needs wss://".into());
            }
            self.cert = Some(pin);
        }
        Ok(())
    }

    /// `ws://` at `/`: an invite can name it as `host=…`.
    fn is_plain(&self) -> bool {
        !self.secure && self.path == "/"
    }

    /// The WebSocket URL to connect to (no secrets in it, nor the pin).
    pub fn url(&self) -> String {
        format!("{}://{}{}", if self.secure { "wss" } else { "ws" }, self.host, self.path)
    }

    /// How the address is shown: `host:port` for a plain endpoint, else its URL.
    pub fn display(&self) -> String {
        if self.is_plain() { self.host.clone() } else { self.url() }
    }

    /// The host is this machine (a loopback address or `localhost`).
    pub fn loopback(&self) -> bool {
        match self.host.parse::<std::net::SocketAddr>() {
            Ok(a) => a.ip().is_loopback(),
            Err(_) => self.host.rsplit_once(':').is_some_and(|(name, _)| name.eq_ignore_ascii_case("localhost")),
        }
    }

    /// Whether this endpoint is within an explicitly allowed server origin and path prefix.
    pub fn is_within(&self, allowed: &Endpoint) -> bool {
        self.secure == allowed.secure
            // A pin trusts a certificate no authority checked: only the one allowed.
            && self.cert == allowed.cert
            && self.host.eq_ignore_ascii_case(&allowed.host)
            && safe_path(&self.path)
            && safe_path(&allowed.path)
            && (allowed.path == "/" || self.path.starts_with(&allowed.path))
    }

    /// A server confined automation may reach (`--automation-allow-server`), as the allowlist
    /// keeps it: its URL with the scheme's port. `url` is a ws:// or wss:// server address without
    /// a query, so no key or secret ends up in the list. The error follows the flag's name.
    pub fn allowlisted(url: &str) -> Result<String, &'static str> {
        const QUERY: &str = "must not contain a query or key";
        if url.contains('?') {
            return Err(QUERY);
        }
        match Endpoint::parse(url) {
            Ok((endpoint, query)) if query.is_empty() => Ok(endpoint.url()),
            Ok(_) => Err(QUERY),
            Err(_) => Err("must be a ws:// or wss:// server URL"),
        }
    }

    /// Read `ws(s)://host[:port][/path][?query]` (a missing port is the scheme's: 80 or 443): the
    /// endpoint and the query's decoded pairs. Errors say what's wrong without echoing `url`.
    pub fn parse(url: &str) -> Result<(Endpoint, Vec<(String, String)>), String> {
        const BAD: &str = "that's not a server address: expected ws://host:port/ or wss://host/";
        let url = clean(url);
        if url.len() > MAX_LINK {
            return Err(BAD.into());
        }
        let (scheme, rest) = url.split_once("://").ok_or(BAD)?;
        let secure = if scheme.eq_ignore_ascii_case("ws") {
            false
        } else if scheme.eq_ignore_ascii_case("wss") {
            true
        } else {
            return Err(BAD.into());
        };
        let (before_query, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, path) = match before_query.find('/') {
            Some(i) => before_query.split_at(i),
            None => (before_query, "/"),
        };
        let host = with_port(authority, if secure { 443 } else { 80 });
        if !valid_host(&host) {
            return Err("the address's host isn't a host name or IP address with a port (like 192.168.1.20:47900)".into());
        }
        if !valid_path(path) {
            return Err("the address's path has characters a server path can't have".into());
        }
        let mut path = path.to_string();
        if !path.ends_with('/') {
            path.push('/');
        }
        let mut query = pairs(query)?;
        let mut endpoint = Endpoint { host, path, secure, cert: None };
        endpoint.take_cert(&mut query)?;
        Ok((endpoint, query))
    }
}

/// Why a join code isn't a link to a file.
const CODE_LINK: &str = "that names a join code, not a file: join with it first";

impl Invite {
    /// An invite for a plain `ws://host/` endpoint.
    pub fn new(host: impl Into<String>, file: impl Into<String>, token: impl Into<String>) -> Self {
        Self { server: Endpoint::plain(host), file: file.into(), token: token.into() }
    }

    /// The `figcraft://join?…` link.
    pub fn link(&self) -> String {
        if self.server.is_plain() {
            format!("figcraft://join?host={}&file={}&token={}", self.server.host, self.file, self.token)
        } else {
            format!("figcraft://join?server={}&{}file={}&token={}", self.server.url(), self.server.cert_pair(), self.file, self.token)
        }
    }

    /// The `figcraft://join?…&team=1` link to this invite's file on its server's team list (no
    /// token: the server gives the team link to whoever asks).
    pub fn team_link(&self) -> String {
        if self.server.is_plain() {
            format!("figcraft://join?host={}&file={}&team=1", self.server.host, self.file)
        } else {
            format!("figcraft://join?server={}&{}file={}&team=1", self.server.url(), self.server.cert_pair(), self.file)
        }
    }

    /// The same session as a WebSocket URL.
    pub fn url(&self) -> String {
        format!("{}?{}file={}&token={}", self.server.url(), self.server.cert_pair(), self.file, self.token)
    }

    /// What the client connects to (no secrets in it).
    pub fn endpoint(&self) -> String {
        self.server.url()
    }

    /// The host is this machine.
    pub fn loopback(&self) -> bool {
        self.server.loopback()
    }

    /// Read an invite link (any form; surrounding spaces, quotes or angle brackets are fine).
    pub fn parse(link: &str) -> Result<Invite, String> {
        match Self::parse_join(link)? {
            (invite, None) => Ok(invite),
            (_, Some(Lookup::Code(_))) => Err(CODE_LINK.into()),
            (_, Some(Lookup::Team)) => Err("that names a file of a server's team list, not its link: join with it first".into()),
        }
    }

    /// Read a team library's link: a share link, or a file of a server's team list (then `true`:
    /// the server gives its token each time it is asked, so a document keeps no token).
    pub fn parse_library(link: &str) -> Result<(Invite, bool), String> {
        match Self::parse_join(link)? {
            (_, Some(Lookup::Code(_))) => Err(CODE_LINK.into()),
            (invite, team) => Ok((invite, team.is_some())),
        }
    }

    /// This invite to a file of a server's team list, with the token the server answered for it
    /// (`file` must be the one asked about).
    pub fn with_team_token(self, file: &str, token: String) -> Result<Invite, String> {
        if file != self.file || !valid_id(&token, 16, 128) {
            return Err("the server answered about its team list with something that isn't the file's link".into());
        }
        Ok(Invite { token, ..self })
    }

    /// Read what a join starts from: an invite link, a server with a join code to ask it about
    /// (then the invite names only the server, until the server says what the code opens), or a
    /// file of a server's team list (then the invite has no token until the server gives one).
    pub fn parse_join(link: &str) -> Result<(Invite, Option<Lookup>), String> {
        let link = clean(link);
        if link.len() > MAX_LINK {
            return Err(NOT.into());
        }
        let (scheme, rest) = link.split_once("://").ok_or(NOT)?;
        let (server, query) = if scheme.eq_ignore_ascii_case("figcraft") {
            let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
            if !path.trim_end_matches('/').eq_ignore_ascii_case("join") {
                return Err(NOT.into());
            }
            let mut query = pairs(query).map_err(|_| NOT)?;
            let get = |k: &str| query.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            let mut server = match (get("server"), get("host")) {
                (Some(url), _) => Endpoint::parse(&url)
                    .map(|(e, _)| e)
                    .map_err(|e| if e.contains("certificate") { e } else { "the invite link's server isn't a ws:// or wss:// address".into() })?,
                (None, Some(host)) if valid_host(&host) => Endpoint::plain(host),
                _ => return Err("the invite link's host isn't an address with a port (like 192.168.1.20:47900)".into()),
            };
            server.take_cert(&mut query)?;
            (server, query)
        } else if scheme.eq_ignore_ascii_case("ws") || scheme.eq_ignore_ascii_case("wss") {
            Endpoint::parse(link).map_err(|e| if e.contains("host") || e.contains("certificate") { e } else { NOT.into() })?
        } else {
            return Err(NOT.into());
        };
        let get = |k: &str| query.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        if let Some(code) = get("code") {
            let code = figcraft_collab::code::normalize(&code).ok().filter(|c| c.len() == figcraft_collab::code::ONLINE_LEN);
            let code = code.ok_or("the link's join code isn't one")?;
            return Ok((Invite { server, file: String::new(), token: String::new() }, Some(Lookup::Code(code))));
        }
        let file = get("file").filter(|f| valid_id(f, 1, 64)).ok_or("the invite link has no valid file id")?;
        if get("team").is_some() {
            return Ok((Invite { server, file, token: String::new() }, Some(Lookup::Team)));
        }
        let token = get("token").filter(|t| valid_id(t, 16, 128)).ok_or("the invite link has no valid token")?;
        Ok((Invite { server, file, token }, None))
    }
}

/// URL-safe base64 without padding: how a link writes a certificate's SHA-256.
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// A `cert=` value: a SHA-256 in [`B64`] (43 characters). Errors don't echo it.
fn read_cert(v: &str) -> Result<[u8; 32], String> {
    const BAD: &str = "the link's certificate (cert=) isn't a SHA-256 in URL-safe base64";
    if v.len() != 43 {
        return Err(BAD.into());
    }
    let bytes = B64.decode(v).map_err(|_| BAD)?;
    <[u8; 32]>::try_from(bytes).map_err(|_| BAD.into())
}

/// Without surrounding spaces, quotes or angle brackets.
fn clean(s: &str) -> &str {
    s.trim().trim_matches(|c| matches!(c, '<' | '>' | '"' | '\''))
}

/// A query's `key=value` pairs, decoded.
fn pairs(query: &str) -> Result<Vec<(String, String)>, String> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            Ok((k.to_string(), percent_decode(v).ok_or("a broken %-escape")?))
        })
        .collect()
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

/// Ids and tokens are URL-safe base64 / hex characters.
pub(crate) fn valid_id(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `ip:port`, `[v6]:port` or `name:port` with a non-zero port.
fn valid_host(s: &str) -> bool {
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

/// A path of unreserved characters and slashes, starting with `/`.
fn valid_path(p: &str) -> bool {
    p.starts_with('/') && p.len() <= 256 && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~'))
}

fn safe_path(p: &str) -> bool {
    !p.split('/').any(|part| matches!(part, "." | ".."))
}

/// `%XX` escapes decoded (UTF-8); `None` for broken escapes.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(if b == b'+' { b' ' } else { b });
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}
