//! The team list of the server in Preferences (milestone M9): the files shared from it now, which
//! everyone who reaches the server may open, when its operator turned the list on (`team_files`).
//! `collab.files {refresh: true}` asks for it beside your own files, and Home ▸ Online shows it.
//!
//! A file of the list opens by its team list link, `figcraft://join?server=…&file=…&team=1`: the
//! server hands out the file's team link while the file is shared, so the link carries no secret
//! and can go anywhere people who reach the server read (a ticket, a chat). With the address the
//! server gives for its browser build, the same file opens in a browser: `<web>#join=<link>`.
//!
//! On a server whose operator keeps team members ([`crate::members`]), the same link opens the
//! file for a member with their own key ([`member_link`]), and an invitation to the team is
//! `figcraft://team?server=…&invite=<code>` ([`invite_link`]), in a browser
//! `<web>#team=<that link>` ([`invite_web_link`]). The same link with `&device=1` ([`device_link`])
//! adds one more device to an existing member.

use figcraft_collab::message::{Access, Admin, AdminReply, MAX_TEAM};
use serde_json::{Value, json};

use crate::live::{DEFAULT_SERVER, NetReply, NetRequest};
use crate::online::{plain_server, same_server, server_host};
use crate::{Result, Session};

/// A file of a team list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamFile {
    /// Its id on the server, and its name there.
    pub file: String,
    pub name: String,
    /// When it last changed (seconds since 1970) and how many people are in it now.
    pub updated: u64,
    pub people: u32,
    /// What its team link lets people do.
    pub access: Access,
}

/// What a server said about its team list at the last refresh (this run only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamList {
    /// The files shared now, most recently changed first, and where the server's browser build is
    /// (empty: it didn't say).
    Files { web: String, files: Vec<TeamFile> },
    /// The server keeps no team list (or is older than team lists).
    None,
    /// It couldn't be reached, or refused (why).
    Offline(String),
}

/// The team list of the server at `server`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Team {
    pub server: String,
    pub list: TeamList,
}

/// The link that opens `file` of the team list on `server` (no secret in it).
pub fn team_link(server: &str, file: &str) -> String {
    let (plain, cert) = link_parts(server);
    format!("figcraft://join?server={plain}&{cert}file={file}&team=1")
}

/// The certificate pin in a server address's query (`cert=<SHA-256, URL-safe base64>`), when it
/// is one.
fn pin_of(query: &str) -> Option<&str> {
    query
        .split('&')
        .find_map(|p| p.strip_prefix("cert="))
        .filter(|c| c.len() == 43 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

/// A server address as a team's is kept: without its query, but with the one certificate a
/// `wss://` server's links pin, when they do (`wss://host/?cert=…`). Never a key.
pub(crate) fn kept_server(server: &str) -> String {
    let plain = plain_server(server);
    let query = server.trim().split_once('?').map_or("", |(_, q)| q);
    match pin_of(query) {
        Some(pin) if plain.starts_with("wss://") => format!("{plain}?cert={pin}"),
        _ => plain,
    }
}

/// The certificate a server address pins (`wss://host/?cert=…`), if it pins one.
pub(crate) fn pinned(server: &str) -> Option<&str> {
    pin_of(server.trim().split_once('?').map_or("", |(_, q)| q))
}

/// `server` without its query, and `cert=…&` when it pins a certificate: a link's query starts
/// with it.
fn link_parts(server: &str) -> (String, String) {
    let query = server.trim().split_once('?').map_or("", |(_, q)| q);
    (plain_server(server), pin_of(query).map(|c| format!("cert={c}&")).unwrap_or_default())
}

/// `s` with every byte but the unreserved ones `%XX`-escaped (a link put in an address).
pub(crate) fn escaped(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `%XX` escapes decoded (UTF-8); `None` for a broken one.
fn unescaped(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok().filter(|_| hex.bytes().all(|h| h.is_ascii_hexdigit()))?);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The same file in the server's browser build at `web`: the link rides in the address's fragment,
/// which the browser never sends to the web server.
pub fn web_link(web: &str, server: &str, file: &str) -> String {
    format!("{web}#join={}", escaped(&team_link(server, file)))
}

/// The link that joins the team on `server` with an invitation's `code` (a secret until it is used
/// up or expires: hand it only to the people invited).
pub fn invite_link(server: &str, code: &str) -> String {
    let (plain, cert) = link_parts(server);
    format!("figcraft://team?server={plain}&{cert}invite={code}")
}

/// The same invitation in the server's browser build at `web`, in the address's fragment (never
/// sent to the web server).
pub fn invite_web_link(web: &str, server: &str, code: &str) -> String {
    format!("{web}#team={}", escaped(&invite_link(server, code)))
}

/// The link that adds one more device to a member of the team on `server`: the invitation the
/// server made for that member (`Admin::LinkDevice`) with its `code`, marked `&device=1`. Joining
/// with it gives the same member one more key of their own and asks no name. A secret until it is
/// used or expires: it signs a device in as that member.
pub fn device_link(server: &str, code: &str) -> String {
    format!("{}&device=1", invite_link(server, code))
}

/// The same device link in the server's browser build at `web`, in the address's fragment.
pub fn device_web_link(web: &str, server: &str, code: &str) -> String {
    format!("{web}#team={}", escaped(&device_link(server, code)))
}

/// What an invitation link names: the team's server, the invitation's code, and whether it adds a
/// device to an existing member ([`device_link`]) rather than a new member.
#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    pub server: String,
    /// A secret: never logged or shown.
    pub code: String,
    pub device: bool,
}

impl std::fmt::Debug for Invitation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invitation").field("server", &self.server).field("device", &self.device).finish_non_exhaustive()
    }
}

/// What isn't an invitation link says.
const NOT_INVITE: &str = "that's not an invitation to a team: expected figcraft://team?server=…&invite=… (or a browser link with #team=…)";

/// The team's server and the invitation's code an invitation link names ([`parse_invitation`]).
pub fn parse_invite(link: &str) -> std::result::Result<(String, String), String> {
    parse_invitation(link).map(|i| (i.server, i.code))
}

/// What an invitation link names: the app's link ([`invite_link`], [`device_link`]) or the
/// browser's ([`invite_web_link`], [`device_web_link`]), with spaces, quotes or angle brackets
/// around it. A server whose links pin its certificate (`&cert=…`) comes with the pin
/// (`wss://host/?cert=…`, as [`kept_server`] keeps it). Errors never echo the link (it carries the
/// code).
pub fn parse_invitation(link: &str) -> std::result::Result<Invitation, String> {
    let link = figcraft_collab::address::clean(link);
    if link.len() > 3 * figcraft_collab::address::MAX_LINK {
        return Err(NOT_INVITE.into());
    }
    // A browser link: the app's link, escaped, in the fragment.
    let link = match link.split_once('#') {
        Some((_, fragment)) => {
            let value = fragment.split('&').find_map(|e| e.strip_prefix("team=")).ok_or(NOT_INVITE)?;
            unescaped(value).ok_or(NOT_INVITE)?
        }
        None => link.to_string(),
    };
    let (scheme, rest) = link.split_once("://").ok_or(NOT_INVITE)?;
    let (path, query) = rest.split_once('?').ok_or(NOT_INVITE)?;
    if !scheme.eq_ignore_ascii_case("figcraft") || !path.trim_end_matches('/').eq_ignore_ascii_case("team") || link.len() > 2048 {
        return Err(NOT_INVITE.into());
    }
    let raw = |key: &str| query.split('&').find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='));
    let value = |key: &str| raw(key).and_then(unescaped);
    let server = value("server").map(|s| plain_server(&s)).ok_or("the invitation has no server")?;
    if !(server.starts_with("ws://") || server.starts_with("wss://")) || figcraft_collab::address::Address::split(&server).is_err() {
        return Err("the invitation's server isn't a ws:// or wss:// address".into());
    }
    // A server with a certificate of its own: its links name it, and only it is trusted. A pin
    // that is there but doesn't read is refused, never dropped.
    let server = match raw("cert").map(unescaped) {
        None => server,
        Some(Some(pin)) if server.starts_with("wss://") && pin_of(&format!("cert={pin}")).is_some() => format!("{server}?cert={pin}"),
        Some(_) => return Err("the invitation's certificate (cert=) isn't a SHA-256 for a wss:// server".into()),
    };
    let code = value("invite").filter(|c| valid_secret(c)).ok_or("the invitation has no valid code")?;
    let device = value("device").is_some_and(|d| d == "1" || d.eq_ignore_ascii_case("true"));
    Ok(Invitation { server, code, device })
}

/// A key or code as servers make them (URL-safe base64 or hex: 16 to 128 characters).
pub(crate) fn valid_secret(s: &str) -> bool {
    (16..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The server and file a team list link names (`figcraft://join?…&file=<id>&team=1`, or the same
/// as a `ws(s)://` URL; the server with its certificate pin, if the link names one); `None` for any
/// other link.
pub fn team_link_parts(link: &str) -> Option<(String, String)> {
    let link = figcraft_collab::address::clean(link);
    let query = link.split_once('?')?.1;
    if !query.split('&').any(|pair| pair == "team" || pair.starts_with("team=")) {
        return None;
    }
    let named = figcraft_collab::address::team_library(link).ok()?;
    Some((named.server, named.file?))
}

/// The link a member of the team on `server` joins `file` of it with: an invite whose token is
/// the member's `key` (never shown: it is only handed to the networking).
pub fn member_link(server: &str, file: &str, key: &str) -> String {
    let (plain, cert) = link_parts(server);
    format!("figcraft://join?server={plain}&{cert}file={file}&token={key}")
}

/// A file id as servers make them (and nothing a link could be bent with).
pub(crate) fn valid_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A browser build's address as the server gave it, when it is one.
pub(crate) fn valid_web(s: &str) -> bool {
    (s.starts_with("https://") || s.starts_with("http://"))
        && s.len() <= 500
        && !s.contains(|c: char| c.is_whitespace() || c.is_control() || c == '#')
}

/// The files of a team list in a server's answer, made safe to show (anything may arrive).
pub(crate) fn clean_files(files: Vec<figcraft_collab::message::TeamFile>) -> Vec<TeamFile> {
    files
        .into_iter()
        .filter(|f| valid_id(&f.file.id))
        .take(MAX_TEAM)
        .map(|f| TeamFile {
            name: f.file.name.trim().chars().filter(|c| !c.is_control()).take(256).collect(),
            file: f.file.id,
            updated: f.file.updated,
            people: f.file.people,
            access: f.access,
        })
        .collect()
}

/// The team list in a server's answer, made safe to show.
fn listed(web: String, files: Vec<figcraft_collab::message::TeamFile>) -> TeamList {
    TeamList::Files { web: if valid_web(&web) { web } else { String::new() }, files: clean_files(files) }
}

impl Session {
    /// Ask the server in Preferences for its team list (none asked when online sharing is off,
    /// without the network, or of the public server FigCraft ships with: it keeps none).
    pub(crate) fn team_refresh(&mut self) -> Result<()> {
        let server = plain_server(&self.prefs.publish_server);
        let public = option_env!("FIGCRAFT_DEFAULT_SERVER").is_none() && same_server(&server, DEFAULT_SERVER);
        if server.is_empty() || public || self.live.link().is_none() || crate::file_access::network_refused().is_some() {
            self.live.team = None;
            return Ok(());
        }
        let req = NetRequest::Hosting { server: server.clone(), file: String::new(), owner: String::new(), req: Some(Admin::Team) };
        let list = match self.net(req)?.0 {
            NetReply::Hosting(Ok((_, Some(AdminReply::Team { web, files })))) => listed(web, files),
            // No team list there; a server older than team lists can't read the question.
            NetReply::Hosting(Ok((_, Some(AdminReply::Failed { .. })))) => TeamList::None,
            NetReply::Hosting(Err(why)) if why.contains("couldn't be read") => TeamList::None,
            NetReply::Hosting(Err(why)) => TeamList::Offline(why),
            _ => TeamList::None,
        };
        self.live.team = Some(Team { server, list });
        Ok(())
    }

    /// The team list of the server in Preferences, as asked last: `None` when it wasn't asked (or
    /// Preferences name another server now).
    pub fn team(&self) -> Option<&Team> {
        self.live.team.as_ref().filter(|t| same_server(&t.server, &self.prefs.publish_server))
    }

    /// The team list as `collab.files` gives it.
    pub(crate) fn team_json(&self) -> Value {
        let Some(t) = self.team() else { return Value::Null };
        let (state, reason, web, files) = match &t.list {
            TeamList::Files { web, files } => ("listed", None, Some(web.as_str()).filter(|w| !w.is_empty()), files.as_slice()),
            TeamList::None => ("none", None, None, &[][..]),
            TeamList::Offline(why) => ("offline", Some(why.as_str()), None, &[][..]),
        };
        let files: Vec<Value> = files
            .iter()
            .map(|f| {
                json!({
                    "file": f.file,
                    "name": f.name,
                    "updated": f.updated,
                    "people": f.people,
                    "access": f.access.id(),
                    "link": team_link(&t.server, &f.file),
                    "webLink": web.map(|w| web_link(w, &t.server, &f.file)),
                })
            })
            .collect();
        json!({"server": t.server, "host": server_host(&t.server), "state": state, "reason": reason, "web": web, "files": files})
    }
}
