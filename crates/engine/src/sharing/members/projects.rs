//! A team's projects and new files (see [`super`]): on a server that keeps projects, the team's
//! files are grouped in projects of its own, which its members make, rename and fill, and its
//! admins remove (the files stay, in no project). `team.new` makes a new empty design file or board
//! in the team, in a project or in none, and opens it at once; `team.renameFile` renames a file of
//! the team on its server (the window sends it when you rename a team file you have open).

use figcraft_collab::message::{Admin, AdminReply, MAX_PROJECTS};
use serde_json::{Value, json};

use super::{JoinedTeam, NO_PROJECTS, TeamNow, clean_text, done, may_add, project_name, projects_json};
use crate::cmd::CommandSpec;
use crate::live::start_member_publish;
use crate::online::server_host;
use crate::params::{get, req_string};
use crate::team::valid_id;
use crate::{EngineError, Result, Session, bad, spec};

/// The longest name a file of a team has (characters).
const MAX_FILE_NAME: usize = 256;

/// What the team on `t`'s server said last (nothing yet: empty).
fn now(s: &Session, t: &JoinedTeam) -> TeamNow {
    s.team_now(&t.server).cloned().unwrap_or_default()
}

/// The `project` parameter of `cmd`: a project of team `t` that the app knows from its last listing,
/// or from a new one when that doesn't have it (`None`: omitted or null, no project).
pub(super) fn project_param(s: &mut Session, cmd: &str, t: &JoinedTeam, p: &Value) -> Result<Option<String>> {
    let id = match p.get("project") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(id)) => id.trim().to_string(),
        Some(_) => return Err(bad(cmd, "`project` must be the id of one of the team's projects (`team.projects` lists them), or null for none")),
    };
    let mut known = now(s, t);
    // Not listed here (yet): one made since, here or by another member, is on the server's list.
    if !known.no_projects && known.project(&id).is_none() && valid_id(&id) {
        s.ask_files(t)?.map_err(EngineError::Other)?;
        known = now(s, t);
    }
    if known.no_projects {
        return Err(bad(cmd, format!("{} {NO_PROJECTS} (it is older than this app): leave `project` out", server_host(&t.server))));
    }
    if known.project(&id).is_none() {
        return Err(bad(cmd, "`project` must be the id of one of the team's projects (`team.projects` lists them), or null for none"));
    }
    Ok(Some(id))
}

/// A project's id parameter (`id`) of `cmd`.
fn project_id(cmd: &str, p: &Value) -> Result<String> {
    let id = req_string(cmd, p, "id").map(|i| i.trim().to_string()).unwrap_or_default();
    if valid_id(&id) { Ok(id) } else { Err(bad(cmd, "`id` must be a project's id, as `team.projects` gives it")) }
}

/// The `name` parameter of `cmd`, a project's new name.
fn name_param(cmd: &str, p: &Value) -> Result<String> {
    let name = project_name(&req_string(cmd, p, "name").unwrap_or_default());
    if name.is_empty() {
        return Err(bad(cmd, format!("`name` must be the project's name (1 to {} characters)", super::MAX_PROJECT_NAME)));
    }
    Ok(name)
}

/// A file's id parameter (`file`) of `cmd`.
pub(super) fn file_param(cmd: &str, p: &Value) -> Result<String> {
    let file = req_string(cmd, p, "file").map(|f| f.trim().to_string()).unwrap_or_default();
    if valid_id(&file) { Ok(file) } else { Err(bad(cmd, "`file` must be a file's id, as `team.files` gives it")) }
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.projects";
    let t = s.team_param(CMD, p)?;
    s.ask_files(&t)?.map_err(EngineError::Other)?;
    let now = now(s, &t);
    let projects = projects_json(&now).ok_or_else(|| {
        EngineError::Other(format!(
            "{} {NO_PROJECTS} (it is older than this app): `team.files` groups its files by the part of their names before \" · \"",
            server_host(&t.server)
        ))
    })?;
    let loose = now.loose().count();
    Ok(json!({"team": t.server, "projects": projects, "noProject": loose, "max": MAX_PROJECTS}))
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.createProject";
    let t = s.team_param(CMD, p)?;
    let name = name_param(CMD, p)?;
    let AdminReply::Project(mut made) = s.team_answer(&t, Admin::CreateProject { name })? else {
        return Err(EngineError::Other("the server answered something else".into()));
    };
    made.name = project_name(&made.name);
    if !valid_id(&made.id) || made.name.is_empty() {
        return Err(EngineError::Other("the server answered with something that isn't a project".into()));
    }
    let now = s.team_now_mut(&t.server);
    if let Some(list) = now.projects.as_mut() {
        list.retain(|p| p.id != made.id);
        list.push(made.clone());
    }
    now.sort_projects();
    s.message = Some(format!("Made the project {}", made.name));
    Ok(json!({"team": t.server, "id": made.id, "name": made.name, "created": made.created, "files": 0}))
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.renameProject";
    let t = s.team_param(CMD, p)?;
    let id = project_id(CMD, p)?;
    let name = name_param(CMD, p)?;
    done(s, &t, Admin::RenameProject { id: id.clone(), name: name.clone() })?;
    let now = s.team_now_mut(&t.server);
    if let Some(project) = now.projects.as_mut().and_then(|l| l.iter_mut().find(|p| p.id == id)) {
        project.name.clone_from(&name);
    }
    now.sort_projects();
    Ok(json!({"id": id, "name": name}))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.removeProject";
    let t = s.team_param(CMD, p)?;
    let id = project_id(CMD, p)?;
    done(s, &t, Admin::RemoveProject { id: id.clone() })?;
    let now = s.team_now_mut(&t.server);
    let freed = now.placed.values().filter(|p| **p == id).count();
    if let Some(list) = now.projects.as_mut() {
        list.retain(|p| p.id != id);
    }
    now.placed.retain(|_, p| *p != id);
    Ok(json!({"removed": id, "files": freed}))
}

fn move_file(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.moveFile";
    let t = s.team_param(CMD, p)?;
    let file = file_param(CMD, p)?;
    // Said, null for none: a forgotten one doesn't take a file out of its project.
    if p.get("project").is_none() {
        return Err(bad(CMD, "`project` must be the id of the project it goes in (`team.projects` lists them), or null for none"));
    }
    let project = project_param(s, CMD, &t, p)?;
    done(s, &t, Admin::MoveFile { file: file.clone(), project: project.clone() })?;
    let now = s.team_now_mut(&t.server);
    match &project {
        Some(id) => now.placed.insert(file.clone(), id.clone()),
        None => now.placed.remove(&file),
    };
    let name = project.as_deref().and_then(|id| now.project(id)).map(|p| p.name.clone());
    Ok(json!({"file": file, "project": project, "projectName": name}))
}

fn rename_file(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.renameFile";
    let t = s.team_param(CMD, p)?;
    let file = file_param(CMD, p)?;
    let name = clean_text(&req_string(CMD, p, "name").unwrap_or_default(), MAX_FILE_NAME);
    if name.is_empty() {
        return Err(bad(CMD, format!("`name` must be the file's new name (1 to {MAX_FILE_NAME} characters)")));
    }
    done(s, &t, Admin::Rename { file: file.clone(), name: name.clone() })?;
    if let Some(f) = s.team_now_mut(&t.server).files.as_mut().and_then(|l| l.iter_mut().find(|f| f.file == file)) {
        f.name.clone_from(&name);
    }
    Ok(json!({"file": file, "name": name}))
}

/// `team.new`: a new empty design file or board in the team, opened at once.
fn new(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.new";
    let t = s.team_param(CMD, p)?;
    may_add(CMD, &t)?;
    let board = match get(p, "board") {
        None | Some(Value::Null) => false,
        Some(b) => b.as_bool().ok_or_else(|| bad(CMD, "`board` must be true (a new board) or false (a new design file)"))?,
    };
    let project = project_param(s, CMD, &t, p)?;
    let private = match get(p, "private") {
        None | Some(Value::Null) => false,
        Some(b) => b.as_bool().ok_or_else(|| bad(CMD, "`private` must be true (only you see it) or false (the whole team's)"))?,
    };
    let before = s.active;
    s.execute(if board { "file.newBoard" } else { "file.new" }, &json!({}))?;
    let (document, uid) = (s.active, s.ds()?.uid);
    let name = s.doc()?.name.clone();
    let id = match start_member_publish(s, CMD, &t.server, &t.key, None, project.clone(), private) {
        Ok(id) => id,
        // Nothing was put in the team: the new tab goes again.
        Err(e) => {
            if let Some(i) = s.docs.iter().position(|d| d.uid == uid) {
                s.docs.remove(i);
            }
            s.active = before.min(s.docs.len().saturating_sub(1));
            return Err(e);
        }
    };
    let project_name = project.as_deref().and_then(|id| now(s, &t).project(id).map(|p| p.name.clone()));
    Ok(json!({
        "session": id,
        "status": "connecting",
        "document": document,
        "alreadyOpen": false,
        "file": Value::Null,
        "team": t.server,
        "name": name,
        "board": board,
        "project": project,
        "projectName": project_name,
        "private": private,
    }))
}

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "team.new",
            "New file in team",
            "{team, board? (true: a new board; default false: a new design file), project? (the id of the team's project it goes in, from `team.projects`; omitted or null: in no project), private? (true: private to you as soon as it is on the server, as `team.setPrivate` makes it; default false)} → {session, status: \"connecting\", document (the new tab, now in front), alreadyOpen: false, file (null until it is on the server: `collab.peers` then gives its link), team, name (\"Untitled\" or \"Untitled board\"), board, project, projectName, private}: a new empty file, opened at once and put in the team (on its list for every member, in the project; a private one for you only) without asking anything first; rename it with `file.rename` and `team.renameFile`. Needs edit access in the team",
            false,
            new
        ),
        spec!(
            "team.projects",
            "Team projects",
            "{team} → {team, projects: [{id, name, created (seconds since 1970), files (how many in its row), archived (how many of its files are archived)}] by name, noProject (how many files are in no project, archived ones apart), max}: the team's projects, asked anew. A server older than projects says so (its files are grouped by name in `team.files`)",
            false,
            list
        ),
        spec!(
            "team.createProject",
            "New team project",
            "{team, name (1 to 64 characters, unique in the team ignoring case)} → {team, id, name, created, files: 0}: a new, empty project. Needs edit access in the team",
            false,
            create
        ),
        spec!(
            "team.renameProject",
            "Rename team project",
            "{team, id (the project's, from `team.projects`), name (1 to 64 characters, unique in the team ignoring case)} → {id, name}. Needs edit access in the team",
            false,
            rename
        ),
        spec!(
            "team.removeProject",
            "Remove team project",
            "{team, id (the project's, from `team.projects`)} → {removed, files (how many of its files the last listing here had in it: one put in it since isn't counted)}: the project goes; its files stay in the team, in no project. Team admins only",
            false,
            remove
        ),
        spec!(
            "team.moveFile",
            "Move team file",
            "{team, file (its id, from `team.files`), project (the id of the project it goes in, from `team.projects`, or null: in no project)} → {file, project, projectName}. Needs edit access in the team",
            false,
            move_file
        ),
        spec!(
            "team.renameFile",
            "Rename team file",
            "{team, file (its id, from `team.files`), name (1 to 256 characters)} → {file, name}: its name on the team's page, for every member (the window sends it when you rename a team file you have open; the open file's own name is `file.rename`). Needs edit access in the team",
            false,
            rename_file
        ),
    ]
}
