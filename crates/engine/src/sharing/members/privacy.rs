//! Private and archived files of a team (see [`super`]). A file private to a member is on the team's
//! list for them alone: only they see and open it, and the server ends the others' connections into
//! it when it becomes private. Its member (or a team admin) shares it with the team again. An
//! archived file is kept and still opens, but leaves the project rows: the app lists it under the
//! team's Archive, from where it is restored. A server older than either says so.

use figcraft_collab::message::{Admin, AdminReply};
use serde_json::{Value, json};

use super::JoinedTeam;
use super::projects::file_param;
use crate::cmd::CommandSpec;
use crate::online::same_server;
use crate::params::get;
use crate::team::valid_id;
use crate::{EngineError, Result, Session, bad, spec};

/// A required true-or-false parameter `key` of `cmd`, with what each means.
fn flag(cmd: &str, p: &Value, key: &str, means: &str) -> Result<bool> {
    get(p, key).and_then(Value::as_bool).ok_or_else(|| bad(cmd, format!("`{key}` must be {means}")))
}

/// Ask team `t` for `req`, answered `Done`; why not, said as what couldn't be done (`what`).
fn asked(s: &mut Session, t: &JoinedTeam, req: Admin, what: &str) -> Result<()> {
    match s.team_request(t, req)? {
        Ok(AdminReply::Done) => Ok(()),
        Ok(_) => Err(EngineError::Other(format!("couldn't {what}: the server answered something else"))),
        Err(why) => Err(EngineError::Other(format!("couldn't {what}: {why}"))),
    }
}

impl Session {
    /// The open file `file` of the team on `server` was put there to be private: make it private to
    /// the member now that it has an id (in the background where the window runs; a failure is
    /// said like any command's).
    pub(crate) fn make_private(&mut self, server: &str, file: &str) {
        let params = json!({"team": server, "file": file, "private": true});
        if let Err(e) = self.start_background("team.setPrivate", params) {
            self.message = Some(format!("The new file is in the team for everyone: {e}"));
        }
    }

    /// File `file` of the team on `server` closed because it became private to someone else: it
    /// is no longer on the team's list here.
    pub(crate) fn team_file_gone(&mut self, server: &str, file: &str) {
        if self.prefs.teams.iter().any(|t| same_server(&t.server, server)) {
            self.team_now_mut(server).forget_file(file);
        }
    }
}

/// `team.setPrivate {team, file, private, member?}`.
fn set_private(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.setPrivate";
    let t = s.team_param(CMD, p)?;
    let file = file_param(CMD, p)?;
    let private = flag(CMD, p, "private", "true (only one member sees and opens it) or false (the whole team's again)")?;
    let member = match get(p, "member") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if valid_id(id.trim()) => Some(id.trim().to_string()),
        Some(_) => return Err(bad(CMD, "`member` must be a member's id, as `team.members` gives it (omitted: yourself)")),
    };
    if !private && member.is_some() {
        return Err(bad(CMD, "`member` goes with private: true (whom the file is private to); private: false shares it with the team"));
    }
    let to = private.then(|| member.unwrap_or_else(|| t.member.clone()));
    let what = if private { "make the file private" } else { "share the file with the team" };
    asked(s, &t, Admin::SetPrivate { file: file.clone(), member: to.clone() }, what)?;
    let mine = to.as_deref() == Some(t.member.as_str());
    let now = s.team_now_mut(&t.server);
    match &to {
        // Someone else's now: the server lists it to them alone.
        Some(_) if !mine => now.forget_file(&file),
        Some(m) => {
            now.private.insert(file.clone(), m.clone());
        }
        None => {
            now.private.remove(&file);
        }
    }
    let name = to.as_deref().and_then(|m| if mine { Some(t.name.clone()) } else { s.team_now(&t.server)?.member_name(m).map(str::to_string) });
    s.message = Some(match (&to, &name) {
        (None, _) => "Shared the file with the team".to_string(),
        (Some(_), _) if mine => "Only you see the file now".to_string(),
        (Some(_), Some(n)) => format!("Only {n} sees the file now"),
        (Some(m), None) => format!("Only member {m} sees the file now"),
    });
    Ok(
        json!({"team": t.server, "file": file, "private": private, "privateTo": to, "privateToName": name, "mine": mine, "listed": to.is_none() || mine}),
    )
}

/// `team.setArchived {team, file, archived}`.
fn set_archived(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.setArchived";
    let t = s.team_param(CMD, p)?;
    let file = file_param(CMD, p)?;
    let archived = flag(CMD, p, "archived", "true (out of the project rows, into the team's Archive) or false (back in its row)")?;
    asked(s, &t, Admin::SetArchived { file: file.clone(), archived }, if archived { "archive the file" } else { "restore the file" })?;
    let now = s.team_now_mut(&t.server);
    if archived {
        now.archived.insert(file.clone());
    } else {
        now.archived.remove(&file);
    }
    s.message = Some(if archived { "Archived the file".to_string() } else { "Restored the file".to_string() });
    Ok(json!({"team": t.server, "file": file, "archived": archived}))
}

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "team.setPrivate",
            "Make team file private",
            "{team, file (its id, from `team.files`), private (true: only one member sees and opens it; false: the whole team's again), member? (with private: true, the member it is private to, from `team.members`; team admins only; omitted: yourself)} → {team, file, private, privateTo, privateToName, mine, listed (it is still on the team's list for you: false once it is private to someone else)}: the others in the file are disconnected when it becomes private (for good: their copies stay open). You make a file you put in the team private to yourself, with edit access (the server refuses a file someone else put there), and share your own private file again at any access; a team admin may do either for any file, and is never shown someone else's private files. A server older than private files says so",
            false,
            set_private
        ),
        spec!(
            "team.setArchived",
            "Archive team file",
            "{team, file (its id, from `team.files`), archived (true: out of the project rows, into the team's Archive; false: restored to its row)} → {team, file, archived}: an archived file is kept and still opens. Needs edit access in the team (a private file: its member). A server older than archived files says so",
            false,
            set_archived
        ),
    ]
}
