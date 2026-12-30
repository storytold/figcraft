use super::options::{Bind, HostOptions, PublishOptions};
use super::types::{NetReply, NetRequest, ONLINE_OFF, Role, SessionId, Share, Shared, SharedLink, Status, Via};
use super::{
    Access, Admin, AdminReply, ClientMsg, EngineError, HostInfo, IpAddr, Live, Result, Session, Value, bad, code, display_name, get, json,
    req_string, string,
};

/// What a server says about its hosting, made safe to show: no control characters, short, and a
/// terms address only when it is a web page (`http(s)://`).
pub(super) fn clean_hosting(mut info: HostInfo) -> HostInfo {
    let clean = |s: &str, n: usize| s.trim().chars().filter(|c| !c.is_control()).take(n).collect::<String>();
    info.operator = clean(&info.operator, 120);
    info.terms = clean(&info.terms, 500);
    let web = info.terms.starts_with("https://") || info.terms.starts_with("http://");
    if !web || info.terms.contains(char::is_whitespace) {
        info.terms.clear();
    }
    info
}

/// A server's hosting as JSON (`collab.peers`, `collab.serverInfo`).
pub fn hosting_json(h: &HostInfo) -> Value {
    json!({
        "open": h.open,
        "operator": h.operator,
        "terms": h.terms,
        "idleDays": (h.idle_secs > 0).then(|| (h.idle_secs as f64 / 86_400.0 * 100.0).round() / 100.0),
        "maxFileMb": h.max_file_mb,
        "expires": h.expires,
    })
}

pub(super) fn unavailable(cmd: &str) -> EngineError {
    EngineError::Disabled(
        cmd.to_string(),
        "live sessions aren't available here (the desktop app and the MCP server host and join them; the web build joins)".into(),
    )
}

/// A file whose review settings are past this build's limits can't be shared or published:
/// every joining client applies arriving values against the limits it was built with, so a file
/// written by an older or looser build would break them (and no build silently trims what the
/// file's author set). The error names the lists and the way out.
fn check_sharable(cmd: &str, doc: &figcraft_doc::Document) -> Result<()> {
    let over = doc.design_review.over_limits();
    if over.is_empty() {
        return Ok(());
    }
    let list = over.iter().map(|(what, have, max)| format!("{have} {what} (this build keeps at most {max})")).collect::<Vec<_>>().join(", ");
    Err(bad(
        cmd,
        format!(
            "this file can't be shared: its design review settings hold {list}; trim them with design.configure (or reset the settings), then share again"
        ),
    ))
}

/// Refuse `p` when it isn't an object of options, or gives an option of command `cmd` as null, a
/// list or an object. [`get`] and [`string`] read those as left out, and what is left out of a
/// command that shares takes a default that gives more away than whoever wrote it may have meant:
/// `via` goes to a server, `server` is the one in Preferences (and gets the `key` meant for
/// another), `bind` is the local network, `access` lets people edit, `on` opens a port, `expires`
/// never comes. No option of these commands is a list or an object. Anything but an object (a list,
/// `false`, null) reads as one with every option left out, so it is refused for the same reason. Every command that opens a way into a file starts with this, so it holds for
/// options added later too.
pub(super) fn check_options(cmd: &str, p: &Value) -> Result<()> {
    let options = p.as_object().ok_or_else(|| bad(cmd, "the parameters must be an object of options ({} for the defaults)"))?;
    for (option, v) in options {
        let what = match v {
            Value::Null => "null",
            Value::Array(_) => "a list",
            Value::Object(_) => "an object",
            _ => continue,
        };
        return Err(bad(cmd, format!("`{option}` can't be {what}: give it a single value, or leave it out for its default")));
    }
    Ok(())
}

/// `collab.host`: host the open file (on this machine unless `p` says where) with an invite link.
pub(super) fn host(s: &mut Session, p: &Value) -> Result<Value> {
    check_options("collab.host", p)?;
    start_host(s, "collab.host", p, Bind::Local, Hosted::Link)?;
    Ok(s.live_summary())
}

/// How others get into a file this app hosts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hosted {
    /// With the session's link.
    Link,
    /// With join codes: secrets a code can carry, and besides the edit one a secret for looking only
    /// and one for looking and commenting.
    Codes,
    /// With invites of their own, let in one by one ([`super::private`]).
    Private,
}

/// Start hosting the open file for command `cmd` (on `bind` unless `p` says where): the new
/// session.
pub(super) fn start_host(s: &mut Session, cmd: &str, p: &Value, bind: Bind, how: Hosted) -> Result<SessionId> {
    let port = match get(p, "port") {
        None => None,
        Some(v) => Some(v.as_u64().and_then(|n| u16::try_from(n).ok()).ok_or_else(|| bad(cmd, "`port` must be a whole number from 0 to 65535"))?),
    };
    let bind = match string(p, "bind").as_deref().map(str::trim) {
        None => bind,
        Some("local") => Bind::Local,
        Some("lan") => Bind::Lan,
        Some(other) => other.parse::<IpAddr>().map(Bind::Addr).map_err(|_| bad(cmd, "`bind` must be \"local\", \"lan\" or an IP address"))?,
    };
    let (doc, uid) = s.ds().map(|ds| (ds.doc.clone(), ds.uid))?;
    check_sharable(cmd, &doc)?;
    let opts = HostOptions {
        port,
        bind,
        name: display_name(&s.prefs),
        doc,
        short: how == Hosted::Codes,
        view: how == Hosted::Codes,
        comment: how == Hosted::Codes,
        private: how == Hosted::Private,
    };
    let (id, info) =
        s.live.start(cmd, None, |l, id| l.host(id, opts).map_err(|e| EngineError::Other(format!("couldn't start the live session: {e}"))))?;
    s.live.open(Live { id, status: Status::Live, info: Some(info), doc_uid: Some(uid), tab: Some(uid), ..Live::default() });
    Ok(id)
}

pub(super) fn publish(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.publish";
    check_options(CMD, p)?;
    let server = req_string(CMD, p, "server")?;
    start_publish(s, CMD, &server, p, false, None)?;
    Ok(s.live_summary())
}

/// Start publishing the open file to `server` for command `cmd` (`share`: with links and join
/// codes for others too, which stop opening at `expires`): the new session.
fn start_publish(s: &mut Session, cmd: &str, server: &str, p: &Value, share: bool, expires: Option<u64>) -> Result<SessionId> {
    let key = string(p, "key").map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    let (doc, uid) = s.ds().map(|ds| (ds.doc.clone(), ds.uid))?;
    check_sharable(cmd, &doc)?;
    let name = string(p, "name").map(|n| n.trim().chars().filter(|c| !c.is_control()).take(256).collect::<String>()).filter(|n| !n.is_empty());
    let me = display_name(&s.prefs);
    let opts = PublishOptions { server: server.trim().to_string(), key, name: name.unwrap_or_else(|| doc.name.clone()), me, doc, share, expires };
    let (id, ()) = s.live.start(cmd, Some(server), |l, id| l.publish(id, opts).map_err(|e| bad(cmd, e)))?;
    // This tab becomes the server file's synced document once it is there.
    s.live.open(Live { id, status: Status::Connecting, doc_uid: Some(uid), tab: Some(uid), server: server.trim().to_string(), ..Live::default() });
    Ok(id)
}

/// Why a share has no comment code.
const NO_COMMENT_LINK: &str =
    "this share has no comment code (its server is older than comment links, or it was shared before them): stop sharing and share again";

/// The `expires` parameter of `cmd`, if given: when new links stop opening (seconds since 1970,
/// UTC), which must be later than now.
pub(crate) fn expires_param(cmd: &str, p: &Value) -> Result<Option<u64>> {
    let Some(v) = get(p, "expires") else { return Ok(None) };
    let at = v
        .as_u64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .ok_or_else(|| bad(cmd, "`expires` must be a time in whole seconds since 1970 (UTC)"))?;
    if at <= crate::cmd::comment::now_secs() {
        return Err(bad(cmd, "`expires` is in the past: links must stop opening later than now"));
    }
    Ok(Some(at))
}

/// The `access` parameter of `cmd`, if given.
pub(super) fn access_param(cmd: &str, p: &Value) -> Result<Option<Access>> {
    // Anything given that isn't one of the three is refused, a list or an object too: left out by
    // mistake it would fall back to edit, more than was asked for.
    match get(p, "access") {
        None => Ok(None),
        Some(v) => v.as_str().and_then(Access::parse).map(Some).ok_or_else(|| bad(cmd, "`access` must be \"edit\", \"comment\" or \"view\"")),
    }
}

/// `collab.share`: share the open file with join codes, online or on the local network, or (shared
/// already) switch which code shows.
pub(super) fn share(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.share";
    check_options(CMD, p)?;
    // Anything given that isn't one of the three is refused, a list or an object too: read as left
    // out, a mistyped "private" would send the file to a server.
    let via = match get(p, "via").map(|v| v.as_str().map(str::trim)) {
        None | Some(Some("online")) => Via::Online,
        Some(Some("local")) => Via::Local,
        Some(Some("private")) => Via::Private,
        Some(_) => return Err(bad(CMD, "`via` must be \"online\", \"local\" or \"private\"")),
    };
    let access = access_param(CMD, p)?;
    let expires = expires_param(CMD, p)?;
    if expires.is_some() && via != Via::Online {
        return Err(bad(CMD, "`expires` is for sharing online: what this app hosts ends when its session does"));
    }
    let shared = s.live().share.as_ref().filter(|_| s.live().status.active()).map(|sh| sh.via);
    // Where a session listens says nothing of a server: whoever gave it meant to host the file from
    // here, and it would go online instead.
    if via == Via::Online
        && shared.is_none_or(|v| v == Via::Online)
        && let Some(option) = ["bind", "port"].into_iter().find(|o| get(p, o).is_some())
    {
        return Err(bad(
            CMD,
            format!(
                "`{option}` is for a file this app hosts, and this would share it online: add via: \"local\" (people on your network, with a code) or via: \"private\" (people you let in one by one), or leave `{option}` out"
            ),
        ));
    }
    // A share of this file is there already: only which code is shown changes, or (the file is
    // on the server, not shared at the moment) it gets new links and codes. Nothing is published
    // twice.
    if let Some(shared) = shared {
        if get(p, "via").is_some() && shared != via {
            return Err(bad(
                CMD,
                "this file is shared the other way already: stop sharing it first (collab.stop), or leave its session (collab.leave)",
            ));
        }
        if shared == Via::Private {
            return match access {
                Some(_) => Err(bad(CMD, "each person has an invite of their own in a private session: make another (collab.invite)")),
                None => Ok(s.live_summary()),
            };
        }
        let unshared = s.live().share.as_ref().is_some_and(|sh| sh.via == Via::Online && sh.links.is_none());
        if expires.is_some() && !unshared {
            return Err(bad(CMD, "this file is shared already and its links keep their expiry: stop sharing, then share again with `expires`"));
        }
        if let Some(req) = share_request(s, Vec::new(), true, expires).filter(|_| unshared) {
            let links = share_answer(s, req)?.ok_or_else(|| EngineError::Other("the server made no links".into()))?;
            shared_now(s, Some(clean_shared(links)));
        }
        if let (Some(a), Some(sh)) = (access, s.live_mut().and_then(|l| l.share.as_mut())) {
            if sh.links.as_ref().is_some_and(|l| l.of(a).is_none()) {
                return Err(bad(CMD, NO_COMMENT_LINK));
            }
            sh.access = a;
        }
        return Ok(s.live_summary());
    }
    if via == Via::Private {
        return super::private::share(s, CMD, p);
    }
    let access = access.unwrap_or_default();
    let mut server = String::new();
    let id = match via {
        Via::Local => start_host(s, CMD, p, Bind::Lan, Hosted::Codes)?,
        // (A private session started above.)
        Via::Online | Via::Private => {
            server = string(p, "server").unwrap_or_else(|| s.prefs.publish_server.clone()).trim().to_string();
            if server.is_empty() {
                return Err(EngineError::Disabled(CMD.into(), ONLINE_OFF.into()));
            }
            let id = start_publish(s, CMD, &server, p, true, expires)?;
            // A file published with the key has no owner token: stopping and sharing again go as
            // the server's operator, with the key in the address as `collab.share {server}` takes it.
            if let Some(key) = string(p, "key").map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) {
                server = with_key(&server, &key);
            }
            id
        }
    };
    if let Some(live) = s.live.sessions.get_mut(&id) {
        // On the local network the session's own links are what others join with (its view link
        // only lets them look, its comment link look and comment), and each code says what its
        // link says: where the session is and that link's secret. (Online they arrive with the
        // file.)
        let links = live.info.as_ref().filter(|_| via == Via::Local).map(|i| Shared {
            edit: local_link(&i.link),
            view: i.view.as_ref().map(|v| local_link(&v.link)),
            comment: i.comment.as_ref().map(|c| local_link(&c.link)),
            expires: None,
        });
        live.share = Some(Share { via, server, access, links });
    }
    Ok(s.live_summary())
}

/// `server` with `key` in its query (`?key=…`), escaped so any key reads back the same. It replaces
/// a key the address carries: the one given is the one the file was published with.
pub fn with_key(server: &str, key: &str) -> String {
    let escaped: String = key
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect();
    let (base, query) = server.split_once('?').unwrap_or((server, ""));
    let mut pairs: Vec<&str> = query.split('&').filter(|p| !p.is_empty() && p.split('=').next() != Some("key")).collect();
    let key = format!("key={escaped}");
    pairs.push(&key);
    format!("{base}?{}", pairs.join("&"))
}

/// A way into a session this app hosts: its invite link and the join code that stands for it
/// (none when the link can't be put in one: a host without an IPv4 address).
fn local_link(link: &str) -> SharedLink {
    SharedLink { id: String::new(), link: link.to_string(), code: code::Local::from_link(link).map(|l| l.code()) }
}

/// What others join the open file's server file with changed: in its session and its record.
pub(super) fn shared_now(s: &mut Session, links: Option<Shared>) {
    if let Some((server, file)) = s.live().server_file() {
        s.online_shared(&server, &file, links);
    }
}

/// Links and codes as a server gave them, with only codes that are codes (nine symbols).
pub(crate) fn clean_shared(mut links: Shared) -> Shared {
    let clean = |l: &mut SharedLink| l.code = l.code.take().and_then(|c| code::normalize(&c).ok()).filter(|c| c.len() == code::ONLINE_LEN);
    clean(&mut links.edit);
    links.view.as_mut().map(clean);
    links.comment.as_mut().map(clean);
    links
}

/// The request that changes who else gets into the server file the open file's session is its
/// owner's session of (`None`: it isn't one, or the file isn't there yet); new links stop opening
/// at `expires`.
pub(super) fn share_request(s: &Session, revoke: Vec<String>, create: bool, expires: Option<u64>) -> Option<NetRequest> {
    let live = s.live();
    let (share, published) = (live.share.as_ref().filter(|s| s.via == Via::Online)?, live.published.as_ref()?);
    if live.status != Status::Live {
        return None;
    }
    // The token this session got when it published the file, else the recorded one.
    let owner = published.owner.clone().or_else(|| s.online_owner(&share.server, &published.file)).unwrap_or_default();
    Some(NetRequest::Share { server: share.server.clone(), file: published.file.clone(), owner, revoke, create, expires })
}

/// Send `req` ([`NetRequest::Share`]): the new links, if it made any.
pub(crate) fn share_answer(s: &mut Session, req: NetRequest) -> Result<Option<Shared>> {
    match s.net(req)?.0 {
        NetReply::Share(Ok(links)) => Ok(links),
        NetReply::Share(Err(why)) => Err(EngineError::Other(why)),
        _ => Err(EngineError::Other("the server answered something else".into())),
    }
}

/// What the server at `server` says about its hosting, and its answer to `req` about `file` with
/// its owner token (`collab.serverInfo`, `collab.manageFile`).
pub(super) fn hosting_request(
    s: &mut Session,
    cmd: &str,
    server: &str,
    file: &str,
    owner: &str,
    req: Option<Admin>,
) -> Result<(HostInfo, Option<AdminReply>)> {
    let req = NetRequest::Hosting { server: server.to_string(), file: file.to_string(), owner: owner.to_string(), req };
    match s.net(req)?.0 {
        // The server's refusals say why themselves.
        NetReply::Hosting(Ok((_, Some(AdminReply::Failed { reason })))) | NetReply::Hosting(Err(reason)) => Err(EngineError::Other(reason)),
        NetReply::Hosting(Ok((info, reply))) => Ok((clean_hosting(info), reply)),
        _ => Err(EngineError::Other(format!("{cmd}: the server answered something else"))),
    }
}

pub(super) fn server_info(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.serverInfo";
    let server = req_string(CMD, p, "server")?;
    let (info, _) = hosting_request(s, CMD, server.trim(), "", "", None)?;
    Ok(hosting_json(&info))
}

/// The `server` of `p` with the server's key (in `key`, or in the address itself), if it has one.
fn keyed_server(p: &Value) -> Option<String> {
    let server = string(p, "server")?.trim().to_string();
    match string(p, "key").map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) {
        Some(key) => Some(with_key(&server, &key)),
        None => carries_key(&server).then_some(server),
    }
}

/// `server` carries a server key (`?key=…`).
fn carries_key(server: &str) -> bool {
    server.split_once('?').is_some_and(|(_, q)| q.split('&').any(|kv| kv.strip_prefix("key=").is_some_and(|k| !k.trim().is_empty())))
}

/// `collab.serverFiles`: every file the server keeps, asked with its key.
pub(super) fn server_files(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.serverFiles";
    req_string(CMD, p, "server")?;
    let server =
        keyed_server(p).ok_or_else(|| bad(CMD, "the server's key is needed (`key`, or ?key=… in `server`; `figcraft-server key` prints it)"))?;
    match hosting_request(s, CMD, &server, "", "", Some(Admin::Files))?.1 {
        Some(AdminReply::Files(files)) => Ok(json!({"files": files.iter().map(|f| json!({
            "file": f.id, "name": f.name, "created": f.created, "updated": f.updated, "people": f.people, "bytes": f.bytes
        })).collect::<Vec<_>>()})),
        _ => Err(bad(CMD, "the server answered something else")),
    }
}

pub(super) fn manage_file(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.manageFile";
    let file = req_string(CMD, p, "file")?.trim().to_string();
    // With the server's key and no owner token: as the server's operator, any file on it.
    let (server, owner) = match keyed_server(p).filter(|_| string(p, "owner").is_none()) {
        Some(server) => (server, String::new()),
        None => crate::online::manager(s, CMD, p, &file)?,
    };
    let action = req_string(CMD, p, "action")?;
    let mut renamed = None;
    let req = match action.trim() {
        "share" => return crate::online::set_shared(s, CMD, &server, &file, &owner, true, expires_param(CMD, p)?),
        "unshare" => return crate::online::set_shared(s, CMD, &server, &file, &owner, false, None),
        "links" => Admin::Links { file: file.clone() },
        "createLink" => {
            let access = access_param(CMD, p)?.unwrap_or(Access::View);
            Admin::create_link(&file, access, string(p, "label").unwrap_or_default(), expires_param(CMD, p)?)
        }
        "revoke" => Admin::Revoke { file: file.clone(), link: req_string(CMD, p, "link")?.trim().to_string() },
        "rename" => {
            let name = req_string(CMD, p, "name")?;
            renamed = Some(name.clone());
            Admin::Rename { file: file.clone(), name }
        }
        "remove" => Admin::Remove { file: file.clone() },
        _ => return Err(bad(CMD, "`action` must be links, createLink, revoke, share, unshare, rename or remove")),
    };
    let changes = matches!(req, Admin::Rename { .. } | Admin::Remove { .. });
    let reply = hosting_request(s, CMD, &server, &file, &owner, Some(req))?.1;
    // The record follows what the server did.
    if changes && reply == Some(AdminReply::Done) {
        crate::online::managed(s, &server, &file, renamed.as_deref());
        if renamed.is_none() {
            crate::online::removed(s, &server, &file);
        }
    }
    match reply {
        Some(AdminReply::Links(links)) => Ok(json!({"links": links.iter().map(|l| json!({
            "id": l.id, "access": l.access.id(), "label": l.label, "created": l.created, "expires": l.expires
        })).collect::<Vec<_>>()})),
        // The link layer gives the new link whole in place of its token.
        Some(AdminReply::Link(l)) => Ok(json!({"id": l.link.id, "access": l.link.access.id(), "link": l.token, "expires": l.link.expires})),
        Some(AdminReply::Done) => Ok(json!({"done": true})),
        _ => Err(bad(CMD, "the server answered something else")),
    }
}

pub(super) fn report(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.report";
    let reason: String = req_string(CMD, p, "reason")?.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_REPORT).collect();
    if reason.is_empty() {
        return Err(bad(CMD, "say in a few words what is wrong with the file (`reason`)"));
    }
    let live = s.live();
    if live.status != Status::Live || live.role() != Some(Role::Guest) {
        return Err(bad(CMD, "join a file on a FigCraft server first: reports go to that server's operator"));
    }
    if live.hosting.is_none() {
        return Err(bad(CMD, "this server doesn't take reports (it is older than this app); contact its operator another way"));
    }
    let id = live.id;
    s.live.send(id, [ClientMsg::Report { reason }]);
    Ok(json!({"sent": true}))
}

/// Longest report sent (characters).
pub const MAX_REPORT: usize = 500;
