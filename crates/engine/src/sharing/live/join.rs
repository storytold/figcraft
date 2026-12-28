use super::host::{
    host, hosting_request, manage_file, publish, report, server_files, server_info, share, share_answer, share_request, shared_now, unavailable,
};
use super::types::{Published, Role, SessionId, Share, Shared, Status, join_target};
use super::{
    Admin, AdminReply, CommandSpec, EngineError, LibraryMain, Live, NodeId, Result, Resume, Session, Value, bad, display_name, get, json, num,
    req_string, spec, string,
};

fn join(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.join";
    let typed = match string(p, "code") {
        Some(code) => code,
        None => req_string(CMD, p, "link").map_err(|_| bad(CMD, "give the join `code` you were told, or the invite `link`"))?,
    };
    let (typed, layer) = link_and_layer(&typed);
    join_on(s, typed, layer, None)
}

/// Go to main component on an instance from a team library: join the library's file with its
/// `link` and open on its main `main`; once it is selected there, Return to instance goes back to
/// `instance` in the tab with uid `from`. Not run as `collab.join`, so the link, which holds the
/// library's token, stays out of the command journal; the same server checks apply.
pub(crate) fn join_library_main(s: &mut Session, link: &str, main: NodeId, from: u64, instance: NodeId, name: &str) -> Result<Value> {
    join_on(s, link, Some(main), Some(LibraryMain { from, instance, name: name.to_string() }))
}

fn join_on(s: &mut Session, typed: &str, layer: Option<NodeId>, library_main: Option<LibraryMain>) -> Result<Value> {
    const CMD: &str = "collab.join";
    let link = join_target(&s.prefs.publish_server, typed).map_err(|e| bad(CMD, e))?;
    let id = start_join(s, CMD, &link, None, None, None)?;
    if let Some(live) = s.live.sessions.get_mut(&id) {
        live.open_on = layer;
        live.library_main = library_main;
    }
    Ok(s.live.get(id).map_or(Value::Null, |l| s.summary(l)))
}

/// A join link or code may end with the layer to open on, `<link>&node=<layer id>` (the id the CLI
/// and the JSON export give, `0:12`, or a layer's link): the link without it, which is all the
/// server sees, and the layer when the id reads as one (one that doesn't is dropped, and the file
/// opens as usual). Only a last `&node=` is the layer: one with other parameters after it is part
/// of the link, as before, and goes to the server whole.
fn link_and_layer(typed: &str) -> (&str, Option<NodeId>) {
    match typed.rsplit_once("&node=").filter(|(_, layer)| !layer.contains('&')) {
        Some((link, layer)) => (link, layer.parse().ok()),
        None => (typed, None),
    }
}

/// Start joining the session behind `link` for command `cmd`: the new session. `published` and
/// `share`: the file is yours on a server (`collab.openFile`), with what others join it with;
/// `resume`: as the client you were there.
pub(crate) fn start_join(
    s: &mut Session,
    cmd: &str,
    link: &str,
    published: Option<Published>,
    share: Option<Share>,
    resume: Option<Resume>,
) -> Result<SessionId> {
    let (name, tab) = (display_name(&s.prefs), s.tab());
    let (id, ()) = s.live.start(cmd, Some(link), |l, id| l.join_resuming(id, link, &name, resume).map_err(|e| bad(cmd, e)))?;
    let server = share.as_ref().map(|s| s.server.clone()).unwrap_or_default();
    // The session's file opens in a tab of its own; until then the join shows on this one.
    s.live.open(Live { id, status: Status::Connecting, tab, server, published, share, ..Live::default() });
    Ok(id)
}

fn leave(s: &mut Session, p: &Value) -> Result<Value> {
    // A join on its way is called off by its id, whichever tab is in front (the Join dialog's
    // Cancel); one that already ended is no error.
    let id = match get(p, "session") {
        Some(v) => Some(v.as_u64().ok_or_else(|| bad("collab.leave", "`session` must be a session id (`collab.peers` lists them)"))?),
        None => s.live.shown(s.tab()),
    };
    let ended = id.and_then(|id| s.live.end(id));
    if let Some(l) = ended.as_ref().filter(|l| l.syncing() && l.role() == Some(Role::Guest)) {
        // What was still on its way may be held back for what's before it (an undo waits for its edit).
        s.message = Some(if l.client().is_some_and(|c| c.pending() > 0) {
            "You left before your last changes were confirmed: others may not see them all, and your copy stays open here".into()
        } else {
            "You left the session; your copy stays open here".into()
        });
    }
    Ok(json!({"ended": ended.is_some_and(|l| l.status.active())}))
}

/// Back into the open file's session now: a reconnect that is waiting tries at once, and a session
/// that couldn't go on is joined again in its tab.
fn reconnect(s: &mut Session, _: &Value) -> Result<Value> {
    const CMD: &str = "collab.reconnect";
    let live = s.live();
    let (id, reconnecting, rejoinable) = (live.id, matches!(live.status, Status::Reconnecting { .. }), live.rejoinable());
    if reconnecting {
        let link = live.info.as_ref().map(|i| i.link.clone());
        s.live.link.reach(CMD, link.as_deref())?.retry(id);
    } else if rejoinable {
        s.live_rejoin(CMD, id)?;
    } else {
        return Err(bad(CMD, "this file has no lost live session to reconnect"));
    }
    Ok(json!({"status": s.live().status.id()}))
}

fn stop(s: &mut Session, p: &Value) -> Result<Value> {
    // A file shared online stays its owner's on the server: stopping takes the others' links (and
    // their codes) away, which disconnects whoever joined with them, and the owner stays in the
    // file. Anything else (a session this app hosts, one it joined, a file not shared now) ends.
    let shared = s.live().share.as_ref().and_then(|sh| sh.links.as_ref());
    let ids: Vec<String> = shared.into_iter().flat_map(Shared::all).map(|l| l.id.clone()).collect();
    let Some(req) = share_request(s, ids, false, None).filter(|_| shared.is_some()) else { return leave(s, p) };
    share_answer(s, req).map_err(|e| EngineError::Other(format!("couldn't stop sharing (the others can still get in): {e}")))?;
    shared_now(s, None);
    s.message = Some("Sharing stopped: the file stays on the server, open only to you".into());
    Ok(json!({"ended": false, "shared": false}))
}

fn follow(s: &mut Session, p: &Value) -> Result<Value> {
    match get(p, "client") {
        None => {
            s.live_unfollow();
        }
        Some(v) => {
            let id = v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad("collab.follow", "`client` must be a client id"))?;
            s.live_follow(id)?;
        }
    }
    Ok(json!({"follow": s.live().follow}))
}

/// Remove someone from the open file's session: in a session this app hosts, the hub drops them;
/// in a file of yours on a server, the server does (with the file's owner token). They are told
/// the session is over for them, keep their copy, and can't join again from their address while
/// the session (or the server) runs.
fn remove_person(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.removePerson";
    let client =
        get(p, "client").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad(CMD, "`client` must be a client id"))?;
    let live = s.live();
    if live.status != Status::Live {
        return Err(bad(CMD, "the open file isn't in a live session"));
    }
    let name =
        live.peers.get(&client).map(|p| p.name.clone()).ok_or_else(|| bad(CMD, format!("nobody with client id {client} is in the session")))?;
    let (id, role, server_file) = (live.id, live.role(), live.server_file());
    match (role, server_file) {
        (Some(Role::Host), _) => {
            // It takes access away and opens no way in, so automation roots don't stop it (as they
            // don't stop `collab.stop`).
            let link = s.live.link.unchecked().ok_or_else(|| unavailable(CMD))?;
            link.remove(id, client).map_err(EngineError::Other)?;
        }
        (Some(Role::Guest), Some((server, file))) => {
            let owner =
                s.live().published.as_ref().and_then(|p| p.owner.clone()).or_else(|| s.online_owner(&server, &file)).filter(|o| !o.is_empty());
            let owner = owner.ok_or_else(|| bad(CMD, "only the file's owner can remove people from it"))?;
            let req = Some(Admin::RemovePeer { file: file.clone(), client });
            match hosting_request(s, CMD, &server, &file, &owner, req) {
                Ok((_, Some(AdminReply::Done))) => {}
                Ok(_) => return Err(EngineError::Other(format!("couldn't remove {name}: the server answered something else"))),
                // A server older than this request can't read it.
                Err(e) => return Err(EngineError::Other(format!("couldn't remove {name}: {e} (the server may be older than removing people)"))),
            }
        }
        _ => return Err(bad(CMD, "only the person hosting the session, or the file's owner, can remove people")),
    }
    s.message = Some(format!("{name} was removed from the session"));
    Ok(json!({"removed": client, "name": name}))
}

/// You may remove others from the open file's session: you host it, or it is your file on a
/// server.
pub fn can_remove_people(s: &Session) -> bool {
    let live = s.live();
    live.status == Status::Live
        && match live.role() {
            Some(Role::Host) => true,
            Some(Role::Guest) => live.server_file().is_some_and(|(server, file)| {
                live.published.as_ref().and_then(|p| p.owner.as_deref()).is_some_and(|o| !o.is_empty())
                    || s.online_owner(&server, &file).is_some_and(|o| !o.is_empty())
            }),
            None => false,
        }
}

fn cursor(s: &mut Session, p: &Value) -> Result<Value> {
    let at = match (num(p, "x"), num(p, "y")) {
        (Some(x), Some(y)) => Some((x, y)),
        (None, None) => None,
        _ => return Err(bad("collab.cursor", "give both `x` and `y` (page coordinates), or neither to hide the cursor")),
    };
    if s.branch_pointer(at, true) {
        s.live_sync();
        return Ok(json!({"cursor": at}));
    }
    if let Some(l) = s.live_mut() {
        l.cursor = at;
    }
    s.live_sync();
    Ok(json!({"cursor": s.live().cursor.map(|(x, y)| [x, y])}))
}

fn cursor_chat(s: &mut Session, p: &Value) -> Result<Value> {
    let Some(v) = get(p, "text") else {
        // The app's chat box (programmatic calls never open dialogs).
        let open = s.signal_blocker().is_none();
        if open {
            s.request_ui("dialog.cursorChat", json!({}));
        }
        return Ok(json!({"open": open, "chat": s.live().chat}));
    };
    let text = v.as_str().ok_or_else(|| bad("collab.cursorChat", "`text` must be a string (empty closes the chat)"))?;
    Ok(json!({"chat": s.live_chat(text)?}))
}

fn spotlight(s: &mut Session, p: &Value) -> Result<Value> {
    let on = match get(p, "on") {
        None => !s.live().spotlighting,
        Some(v) => v.as_bool().ok_or_else(|| bad("collab.spotlight", "`on` must be true or false"))?,
    };
    s.live_spotlight(on)?;
    Ok(json!({"spotlighting": s.live().spotlighting}))
}

/// The live session commands (`collab.*`).
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "collab.host",
            "Start live session",
            "{port? (default 47900, else any free port), bind?: \"local\" (this machine, default) | \"lan\" (the local network) | an IP address} → the open file's session: {session, link, url (invites: they carry the secret token), address, …}; sessions are per file, so other files' sessions go on (a session this file was in ends)",
            false,
            host
        ),
        spec!(
            "collab.share",
            "Share with a join code",
            "{via?: \"online\" (default: the open file is kept on the server in Preferences, `pref.publishServer`, and the server hands out the codes) | \"local\" (this app hosts it for people on the same network; no server) | \"private\" (this app hosts it, always encrypted, for people you invite and let in one by one; no server, no join code: see `collab.invite`), access?: \"edit\" (default) | \"comment\" (view and comment threads, not edit: their other edits are refused) | \"view\" (look only: their edits are refused): which code `code` is, server? (online: another server's address, with ?key=… when it needs its key), key? (online: the server's key, when the address has none; Stop sharing and sharing again in this session use it too, since such a file has no owner token), name? (online: the file's name there), expires? (online: when the links and codes made for others stop opening, in seconds since 1970 (UTC), later than now; joining with them is refused after it, with a reason; default: they never do; links given already keep theirs, so set it when sharing or sharing again), port?, bind?: \"lan\" (default) | \"local\" (this machine only) | an IP address (local and private: refused when the file would be shared online, so give `via` with them)} →the open file's session as `collab.peers` gives it: `code` is what others type to join (`collab.join {code}`, the Join field), `link` the invite link to give with it and `url` its WebSocket URL (local: the ones that go with `code`, so a view-only code's link and URL let people look only, and a comment code's look and comment; online: your own link to the file, which edits: `share` has the link that goes with each code). Local: at once, the code carries the host's IPv4 address, port and secret (K7M2Q-…, 20 symbols), and `share` is {via, access, shared, editCode, viewCode, commentCode, editLink, viewLink, commentLink}: the edit, view-only and comment ways in, each with its own secret. Online: status \"connecting\" first; once live `code` is the server's (K7M-2QX-9TD) and `share` is {via, access, shared, editCode, viewCode, commentCode, editLink, viewLink, commentLink, expires (when they stop opening, or null)}: links made for others (commentCode and commentLink null from a server older than comment links) (the file's own links in `published` stay yours); `code` stays null when the server is older than join codes (give `share.editLink` / `share.viewLink` instead). Called again while shared: only switches which code `code` is (`access`). Called after `collab.stop` on a file that is still on the server: new links and codes for that same file (nothing is published twice). `collab.stop` stops sharing",
            false,
            share
        ),
        spec!(
            "collab.invite",
            "Invite to private session",
            "{access?: \"edit\" (default) | \"comment\" | \"view\"} → {invite, access, link, url, near? ({link, url}: the same invite for someone on your own network, while other networks can join too)}: one more invite to the open file's private session (`collab.share {via: \"private\"}` makes the session and its first invite). Each is for one person and works once: it carries a secret, so send it to them alone. They join with it as with any invite link (FigCraft 0.19.0 or later, `collab.join`), and wait until you let them in: `collab.peers` lists who waits under `private.waiting`. Refused while automation roots confine the app",
            false,
            super::private::invite
        ),
        spec!(
            "collab.outside",
            "Let people on other networks join",
            "{on?: true (default) | false} → the open file's session as `collab.peers` gives it: ask the home router (UPnP) to let people on other networks reach the open file's private session, or stop. Off until asked for. The answer comes in a moment, under `private.outside`: {status: off|asking|open|failed|kept, address? (open: where they reach it), reason? (failed; kept: turned off, and the router didn't remove the port)}. While open, the router accepts connections from the internet on that port, the invites nobody has used name that address (copy them again), and people still wait to be let in. Turned off, or closed by the router, it turns away whoever came that way and still waits; people already let in stay. A request that is refused (an `on` that isn't true or false, no private session) changes nothing: what was open stays open. An attempt to open that fails leaves it closed, also if it was open before (`failed`, or `kept` when the router still has a port of an earlier one). To be sure it is closed, send {on: false} and read `collab.peers`: `off` and `failed` are closed; `kept` lets nobody in here, but the router may still have that port open, and it can follow a moment after `off`. `collab.stop` closes it too. Refused while automation roots confine the app",
            false,
            super::private::outside
        ),
        spec!(
            "collab.admit",
            "Let in",
            "{request (someone waiting: an id in `collab.peers`'s `private.waiting`)} → {request, name, admitted: true}: they get the file. It fails, and says why, when they didn't get in (they stopped waiting, someone at their address was removed, the session is full). Their name is whatever they typed: compare `code` with the one their app shows them first (`showsCode` false: an app too old to show it). Refused while automation roots confine the app",
            false,
            super::private::admit
        ),
        spec!(
            "collab.decline",
            "Turn away",
            "{request (an id in `collab.peers`'s `private.waiting`)} → {request, name, admitted: false}: they are refused and their invite stops working. Refused while automation roots confine the app",
            false,
            super::private::decline
        ),
        spec!(
            "collab.stop",
            "Stop live session",
            "{} → {ended}: the open file's session ends (a session this app hosts stops for everyone; a joined one is left). A file shared online with `collab.share` is different: its sharing stops → {ended: false, shared: false}: the links and codes others got are revoked on the server, whoever joined with them is disconnected at once (they keep their copy), and you stay in the file, which stays on the server, open only to you (`collab.share` shares it again with new codes; `collab.leave` leaves it there; `collab.manageFile {action: \"remove\"}` with its owner token takes it off the server)",
            false,
            stop
        ),
        spec!(
            "collab.join",
            "Join live session",
            "{code | link (a join code: K7M-2QX-9TD from a server, asked at the server in Preferences; a longer one for the local network; spaces, dashes and case don't matter, O reads as 0 and I or L as 1; or an invite link: figcraft://join?host=…&file=…&token=…, figcraft://join?server=ws(s)://…&file=…&token=… or ws(s)://host:port/?file=…&token=…, from a session an app hosts or a server's share link; either key takes either; either may end with `&node=<layer id>`, never sent to the server: once the file is ready it opens on that layer's page, the layer selected and zoomed to, or on that page for a page's id; an id that isn't there or doesn't read as one opens the file as usual)} → the new session: {session, status: \"connecting\", …}; its file opens in a tab of its own (other files' sessions go on) and `collab.peers` tells when it's live (`sessions` lists it until then, and if it fails)",
            false,
            join
        ),
        spec!(
            "collab.reconnect",
            "Reconnect live session",
            "{} → {status}: for the open file's session when it is disconnected: a reconnect that is waiting tries now, and a session that couldn't go on (`failed`, the file open in its tab) is joined again there, what you changed since going on top (your whole version opening beside it when some of it can't). Refused when nothing was lost",
            false,
            reconnect
        ),
        spec!(
            "collab.leave",
            "Leave live session",
            "{session? (a session's id from `collab.peers`'s `sessions`, e.g. a join still on its way; default: the open file's session)} → {ended}: the synced file stays open as a local copy (also how a tab stops showing a session that couldn't go on)",
            false,
            leave
        ),
        spec!(
            "collab.publish",
            "Publish to server",
            "{server: ws://host:port/?key=… or wss://host/path/?key=… (the server's address with its key; `figcraft-server key` prints it; without a key on a server open to the public), key? (when the address has none), name? (default: the file's name)} → status \"connecting\": the open file is uploaded as a new file and this tab syncs through the server; `collab.peers` then has `published: {server, file, name, edit, view, owner (published without a key: the owner token, shown once), expires (seconds since 1970, or null)}` and `hosting` (the server's operator, terms and idle expiry)",
            false,
            publish
        ),
        spec!(
            "collab.serverInfo",
            "Server info",
            "{server: ws://host:port/ or wss://host/path/} → {open (anyone may publish without the key), operator, terms (a web address), idleDays (files published without the key are deleted after this many days unopened; null: kept), maxFileMb, expires}",
            false,
            server_info
        ),
        spec!(
            "collab.embedCode",
            "Copy embed code",
            "{target?: file (default: the file, on the page it opens on) | frame (the layer `id`, default the one selected, zoomed to) | prototype (played from frame `id`, default where Present starts), id?} → {code (an `<iframe>` to paste into another page), url}: for a file shared online (`collab.share`) or published; the iframe shows the server's browser build (its `web_url`, asked of the server) with the file's view link, read-only and following every edit, and nothing to edit with. Refused when the file has no view link on a server, the server names no browser build, or is older than embed codes",
            false,
            super::embed::embed_code
        ),
        spec!(
            "collab.manageFile",
            "Manage published file",
            "{file (its id), server?, owner? (the server's address and the owner token you got when you published the file without the key; each defaults to what is recorded for one of your online files, see `collab.files`), key? (instead of `owner`: the server's key, also taken from ?key=… in `server`; manages any file on that server, such as one published with the key), action: links | createLink | revoke | share (others get new links and join codes) | unshare (the links and codes others got are revoked; the file stays yours on the server) | rename | remove (the file is deleted from the server and leaves your online files), access? (createLink: view (default) | comment | edit), label? (createLink), expires? (createLink, share: when the new links stop opening, in seconds since 1970 (UTC), later than now; joining with them is refused after it; default: never; a server older than link expiry refuses it), link? (revoke: a link's id), name? (rename)} → {links: [{id, access, label, created, expires (or null)}]} | {id, access, link (a new share link, shown once), expires} | {shared, code, viewCode, commentCode, editLink, viewLink, commentLink, expires} | {done}",
            false,
            manage_file
        ),
        spec!(
            "collab.serverFiles",
            "Files on server",
            "{server: ws://host:port/ or wss://host/path/, key? (the server's key, when the address has none; `figcraft-server key` prints it)} → {files: [{file (its id, for collab.manageFile with the same server and key), name, created, updated (seconds since 1970), people (in it now), bytes}]}: every file the server keeps, those published with its key included",
            false,
            server_files
        ),
        spec!(
            "collab.report",
            "Report file to server operator",
            "{reason (a few words, at most 500 characters)} → {sent}: the file you joined on a server is reported to its operator; the session's message says when the server kept it (servers older than this app don't take reports)",
            false,
            report
        ),
        spec!(
            "collab.peers",
            "People in this file",
            "{} → the open file's session (each open file has its own or none): {available, canHost (false in the browser: it can only join), session (its id; null: this file isn't in a session), status: off|connecting|live|reconnecting|failed, reason?, role, me, name, color, fileName, pages, link, url, address, network, access: edit|view|comment (view: a view link or code, a server's or a local network share's, edits are refused; comment: a comment link or code, a server's or a local network share's, edits other than to comment threads are refused), readOnly (the open file can't be edited now: view only, comment only, or being published), published (a file you published: {server, file, name, edit, view}), code (the join code to give others, when the file was shared with `collab.share`; null otherwise or while it is on its way), share ({via: online|local|private, access, shared (false: a file of yours on a server that nobody else gets into now), editCode, viewCode, commentCode, editLink, viewLink, commentLink (what others join with; null when not shared, and in a private session)} or null), private (a private session you host: {waiting: [{id, name, address, access, code, showsCode}], invites: [{id, access, link, url}] (not used yet), outside: {status: off|asking|open|failed|kept, address?, reason?} (`collab.outside`)} or null; while automation roots confine the app, `waiting`, `invites` and that session's `link` and `url` are null), sessionCode (joining: your connection's code, to read to a host who lets people in one by one; null otherwise), follow, syncing, upload (where your changes stand on their way to the server: {stage: preparing} getting a file ready to publish, {stage: uploading, sent, total} bytes written to the connection (the browser can't measure them and says waiting), {stage: waiting, changes} sent and not yet confirmed by the server, {stage: saved} the server confirmed everything, {stage: retrying, attempt, changes} the connection dropped, {stage: failed, reason}; null: nothing of yours goes to a server: no session, one this app hosts, or view only), confirmedAt (when the server last confirmed everything you did, seconds since 1970; null: not yet), document (index of the synced open document), editing (the text layer you type in: {node, layer, caret, selection}), highFives (the host takes high-fives), highFive (your raised hand: {to, clapped}, or null), peers: [{id, name, color, editing (theirs, same shape, or null), highFive (their raised hand, same shape), presence: {cursor: [page, x, y], selection, viewport: [page, x, y, w, h], editing_text}}], sessions: [{session, document (index of its open document; null for a join on its way), status, reason, role, fileName, link, peers (how many others), upload, sessionCode (as above, for that session)}] (every session of the app)}",
            false,
            |s, _| Ok(s.people_summary())
        ),
        spec!("collab.follow", "Follow", "{client? (a peer's id; omit to stop following)} → {follow}", false, follow),
        spec!(
            "collab.removePerson",
            "Remove from session",
            "{client (a peer's id)} → {removed, name}: they are disconnected (they keep their copy) and can't join again from their address while the session runs; only the person hosting, or the owner of a file on a server, can do it",
            false,
            remove_person
        ),
        spec!(
            "collab.cursor",
            "Show cursor at",
            "{x?, y? (page coordinates on the current page; omit both to hide)} → {cursor} (agents; in the app the pointer drives it): your pointer in the open file's session (null when the file isn't in one)",
            false,
            cursor
        ),
        spec!(
            "collab.cursorChat",
            "Cursor chat",
            "{text? (shown next to your cursor for everyone, at most 100 characters; empty closes it; omit to open the chat box in the app)} → {chat} (or {open}); others see it fade after 5 s without changes",
            false,
            cursor_chat
        ),
        spec!(
            "collab.emote",
            "Emote",
            "{kind: heart|thumbsUp|laugh|fire|clap, x?, y? (page coordinates on the current page; omit both for your pointer in the session)} → {kind, x, y, shared, played (false within 0.15 s of your last one: nothing plays), retryIn? (then: seconds until one would)}: a reaction that floats up and fades there for about 1.5 s, for you and everyone in the open file's live session, design files and boards alike; never in the file or the undo history. Needs a live session whose host reads signals",
            false,
            crate::board::session_emote_cmd
        ),
        spec!(
            "collab.highFive",
            "High-five",
            "{peer (a client id from `collab.peers`)} → {peer, name, answers}: raises your hand at your cursor to them, for everyone in the session to see; `answers`: theirs is up for you here, so yours answers it. The host decides on its clock whether the two met within 4 s and tells everyone: then both cursors play a high-five (`highFive.clapped` in `collab.peers`); otherwise yours waits 4 s for theirs, then fades. At most one a second; never in the file or the undo history. Needs a live session whose host takes high-fives (`highFives` in `collab.peers`)",
            false,
            super::high_five::high_five_cmd
        ),
        spec!(
            "collab.spotlight",
            "Spotlight me",
            "{on? (default: toggle)} → {spotlighting}: asks everyone in the session to follow your view and page; those who follow spotlights (pref.followSpotlight, on by default) do until they move theirs, the others can follow by hand",
            false,
            spotlight
        ),
    ]
}
