//! Archived files of a team (see [`super`]). An archived file is kept and still opens, but leaves
//! the project rows: the app lists it under the team's Archive, from where it is restored. A server
//! older than archived files says so.

use figcraft_collab::message::{Admin, AdminReply};
use serde_json::{Value, json};

use super::JoinedTeam;
use super::projects::file_param;
use crate::cmd::CommandSpec;
use crate::params::get;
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
    vec![spec!(
        "team.setArchived",
        "Archive team file",
        "{team, file (its id, from `team.files`), archived (true: out of the project rows, into the team's Archive; false: restored to its row)} → {team, file, archived}: an archived file is kept and still opens. Needs edit access in the team. A server older than archived files says so",
        false,
        set_archived
    )]
}
