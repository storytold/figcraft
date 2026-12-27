//! Private sessions: the open file hosted from this app for people let in one by one, with no
//! server in between (`collab.share {via: "private"}`). Each person gets an invite of their own
//! that works once (`collab.invite`); whoever uses it waits, seeing nothing of the file, until the
//! person hosting lets them in or turns them away (`collab.admit`, `collab.decline`). The
//! transport holds them (`figcraft-collab-net`'s lobby): the engine keeps what the host decides on.
//! Automation roots keep a confined agent out of all of it ([`hosted`]): an invite and a yes to
//! whoever knocks hand the file to another computer. `collab.peers` doesn't give it the invites or
//! who waits either ([`closed_to_caller`]).
//! There is no join code: a code has no room for the pin of the session's certificate, so a code's
//! join isn't encrypted. Never give a private session one.

use super::host::{access_param, check_options, start_host};
use super::options::Bind;
use super::types::{NO_SESSION, SessionId, Share, Via, WayIn};
use super::{Access, EngineError, Live, Result, Role, Serialize, Session, Status, Value, bad, get, json};

/// Someone waiting to be let into a private session this app hosts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Knock {
    /// The request's number (`collab.admit`, `collab.decline`).
    pub id: u32,
    /// The name they gave: anyone may give any.
    pub name: String,
    pub address: String,
    /// What their invite lets them do.
    pub access: Access,
    /// Their connection's code: theirs shows the same one only if they are who holds it.
    pub code: Option<String>,
    /// Their app shows them the code (one from before private sessions doesn't).
    pub shows_code: bool,
}

/// An invite to a private session, for one person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub id: u32,
    pub access: Access,
    /// It carries the invite's secret.
    pub way: WayIn,
}

impl Invitation {
    fn json(&self) -> Value {
        json!({"id": self.id, "access": self.access.id(), "link": self.way.link, "url": self.way.url})
    }
}

/// A port a router may still have open after it was asked to remove it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The router's own address on the local network: two routers may each have the same port.
    pub router: String,
    /// The outside port.
    pub port: u16,
    pub why: String,
}

/// A private session this app hosts, as the person hosting sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Private {
    /// Who waits to be let in, in the order they came.
    pub waiting: Vec<Knock>,
    /// The invites nobody has used, oldest first.
    pub invites: Vec<Invitation>,
}

impl Private {
    /// What happened in the lobby: who waits now, and invites that let nobody in any more. The
    /// name of someone who wasn't waiting before.
    pub(super) fn update(&mut self, waiting: Vec<Knock>, closed: &[u32]) -> Option<String> {
        let new = waiting.iter().find(|k| self.waiting.iter().all(|o| o.id != k.id)).map(|k| k.name.clone());
        self.waiting = waiting;
        self.invites.retain(|i| !closed.contains(&i.id));
        new
    }

    /// As `collab.peers` gives it. `waiting` and `invites` are null, not empty, for a caller who may
    /// not see them ([`closed_to_caller`]).
    pub(super) fn json(&self) -> Value {
        if closed_to_caller() {
            return json!({"waiting": null, "invites": null});
        }
        let invites: Vec<Value> = self.invites.iter().map(Invitation::json).collect();
        json!({"waiting": self.waiting, "invites": invites})
    }
}

/// Whether automation roots confine the work, so that it gets no way into a private session and
/// isn't told who waits: an unused invite's link is a secret for one person.
fn closed_to_caller() -> bool {
    crate::file_access::current().is_some()
}

/// The link and URL of session `l` ([`Live::invite`]) that `collab.peers` may give the caller.
pub(super) fn way_in(l: &Live) -> (Option<&str>, Option<&str>) {
    if l.private.is_some() && closed_to_caller() { (None, None) } else { l.invite() }
}

/// `collab.share {via: "private"}`: host the open file privately, with a first invite.
pub(super) fn share(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    let access = access_param(cmd, p)?.unwrap_or_default();
    let id = start_host(s, cmd, p, Bind::Lan, super::host::Hosted::Private)?;
    if let Some(live) = s.live.sessions.get_mut(&id) {
        live.share = Some(Share { via: Via::Private, server: String::new(), access, links: None });
        live.private = Some(Private::default());
    }
    // No session nobody can be invited to.
    if let Err(e) = add_invite(s, cmd, id, access) {
        s.live.end(id);
        return Err(e);
    }
    Ok(s.live_summary())
}

/// Make an invite to private session `id`.
fn add_invite(s: &mut Session, cmd: &str, id: SessionId, access: Access) -> Result<Invitation> {
    let link = s.live.link.reach(cmd, None)?;
    let made = link.invite(id, access).map_err(EngineError::Other)?;
    if let Some(p) = s.live.sessions.get_mut(&id).and_then(|l| l.private.as_mut()) {
        p.invites.push(made.clone());
    }
    Ok(made)
}

/// The private session the open file is hosted in, for command `cmd` to change who gets in. Refused
/// while automation roots confine the work, whatever servers they allow: those are leave to reach
/// these servers, not to let people into a file on this computer. Asked before the session is
/// looked at, so a confined caller doesn't learn from the error whether there is one or who waits.
fn hosted<'a>(s: &'a mut Session, cmd: &str) -> Result<(&'a Live, &'a Private)> {
    s.live.link.reach(cmd, None)?;
    let live = s.live();
    let private = live.private.as_ref().filter(|_| live.status == Status::Live && live.role() == Some(Role::Host) && live.id != NO_SESSION);
    private.map(|p| (live, p)).ok_or_else(|| bad(cmd, "the open file isn't in a private session this app hosts (collab.share {via: \"private\"})"))
}

/// `collab.invite`: one more invite to the open file's private session.
pub(super) fn invite(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.invite";
    check_options(CMD, p)?;
    let access = access_param(CMD, p)?.unwrap_or_default();
    let id = hosted(s, CMD)?.0.id;
    let made = add_invite(s, CMD, id, access)?;
    Ok(json!({"invite": made.id, "access": made.access.id(), "link": made.way.link, "url": made.way.url}))
}

pub(super) fn admit(s: &mut Session, p: &Value) -> Result<Value> {
    answer(s, "collab.admit", p, true)
}

pub(super) fn decline(s: &mut Session, p: &Value) -> Result<Value> {
    answer(s, "collab.decline", p, false)
}

/// Let in, or turn away, who waits as `request`.
fn answer(s: &mut Session, cmd: &str, p: &Value, admit: bool) -> Result<Value> {
    let request = get(p, "request").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
    let request =
        request.ok_or_else(|| bad(cmd, "`request` must be the number of someone waiting (collab.peers lists them under private.waiting)"))?;
    let (live, private) = hosted(s, cmd)?;
    let name = private.waiting.iter().find(|k| k.id == request).map(|k| k.name.clone());
    let name = name.ok_or_else(|| bad(cmd, format!("nobody waits as request {request}")))?;
    let id = live.id;
    let link = s.live.link.reach(cmd, None)?;
    link.answer(id, request, admit).map_err(EngineError::Other)?;
    // Answered once: they leave the list now, not when the transport says so.
    if let Some(p) = s.live.sessions.get_mut(&id).and_then(|l| l.private.as_mut()) {
        p.waiting.retain(|k| k.id != request);
    }
    Ok(json!({"request": request, "name": name, "admitted": admit}))
}
