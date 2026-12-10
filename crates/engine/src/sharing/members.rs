//! Teams you are a member of (storytold/figcraft#742): on a `figcraft-server` whose operator keeps
//! team members, each person has a key of their own. Joining with an invitation link
//! (`figcraft://team?server=…&invite=<code>`, [`crate::team::invite_link`]) gives the app its
//! member's key, which it never shows: no command result, summary or `Debug` output carries it. The
//! team is kept with the preferences ([`Prefs::teams`](crate::Prefs::teams)); its key with them too
//! in the browser, and in the system's keychain in the desktop app ([`keys`], RFC-0025).
//!
//! With the key the app opens a member connection to the team (`OpenTeam`) for each request: the
//! team's files with the member's own access, its members, and, for the team's admins, its
//! invitations and changes to members. A file of the team opens with a hello whose token is the
//! key ([`crate::team::member_link`]), so the session goes on as any join, and hands out the
//! file's team link, never the key ([`crate::live::MemberFile`]); `collab.join` with a team link of
//! a server you are a member of does the same. A file put in the team (`team.publish`) is uploaded
//! on a member connection, then its tab syncs through the server as a file of the team.
//!
//! One person may use the team on several devices as one member: `team.linkDevice` asks the server
//! for a device link ([`crate::team::device_link`]), and `team.join` with it gives that member one
//! more key, on the other computer or in the browser, with no name asked. A member's role
//! ([`MemberRole`]) is what `team.setRole` sets.
//!
//! A server that keeps projects groups the team's files in them ([`projects`]): `team.files` lists
//! each file with its project, `team.new` makes a new design file or board in the team (in a project,
//! or in none) and opens it at once, and the team's members make, rename, remove and fill projects.
//! A server older than projects lists the files without; then a file's project is the part of its
//! name before " · " ([`project_of`]), as before.
//!
//! A file of the team may be private to one member, so only they see and open it, and it may be
//! archived: kept and still openable, but out of the project rows ([`privacy`]). `team.files` says
//! which, `team.setPrivate` and `team.setArchived` change them, and `team.new` can make a new file
//! private to you as soon as it is on the server.
//!
//! What the servers said last is kept for this run only ([`TeamNow`]); the `team` parameter of
//! every command is the team's server address, as `team.list` gives it. Requests go through the
//! live link like every server request ([`Session::net`]), so the window sends them in the
//! background.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_collab::message::{
    Access, Admin, AdminReply, InviteInfo, MAX_INVITES, MAX_MEMBERS, MAX_PROJECTS, MemberInfo, Membership as ServerMembership, ProjectFile,
    ProjectInfo, TeamInfo,
};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::live::{NetReply, NetRequest, Secret, display_name, start_member_join, start_member_publish};
use crate::online::{plain_server, same_server, server_host};
use crate::params::{boolean, get, req_string, string};
use crate::team::{
    Invitation, TeamFile, clean_files, device_link, device_web_link, invite_link, invite_web_link, kept_server, parse_invitation, team_link,
    valid_id, valid_secret, valid_web, web_link,
};
use crate::{EngineError, Result, Session, bad, spec};

/// The most teams this computer is a member of.
pub const MAX_TEAMS: usize = 50;
/// The longest name a member goes by (characters).
pub const MAX_MEMBER_NAME: usize = 64;
/// The longest label of an invitation (characters).
pub const MAX_LABEL: usize = 100;
/// The longest an invitation may work for (days).
pub const MAX_INVITE_DAYS: u64 = 365;
/// The longest name a project of a team has (characters).
pub const MAX_PROJECT_NAME: usize = 64;

mod keys;
mod privacy;
mod projects;

pub(crate) use keys::write;
pub use keys::{KeyKept, KeyStore};

/// A team this computer is a member of, as kept with the preferences (its key with them only when
/// [`kept`](Self::kept) says so: [`keys`]).
#[derive(Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct JoinedTeam {
    /// The team's server (`wss://host/`, with the certificate its links pin when they do:
    /// `wss://host/?cert=…`; never a key).
    pub server: String,
    /// The member's key: a password. Never logged or put in a command's result.
    pub key: String,
    /// The team's name, the member's id and the name they go by there, as the server said last.
    pub team: String,
    pub member: String,
    pub name: String,
    /// Where the server's browser build is (empty: it didn't say).
    pub web: String,
    /// What the member may do with the team's files, and whether they are one of its admins, as
    /// the server said last (the server decides each request).
    pub access: Access,
    pub admin: bool,
    /// When this computer joined (seconds since 1970).
    pub joined: u64,
    /// Where the key is kept between runs: the app sets it as it reads the preferences, and the
    /// key store ([`KeyStore`]) as a team is joined. Never read from the preferences themselves.
    #[serde(skip)]
    pub kept: KeyKept,
}

impl Default for JoinedTeam {
    fn default() -> Self {
        JoinedTeam {
            server: String::new(),
            key: String::new(),
            team: String::new(),
            member: String::new(),
            name: String::new(),
            web: String::new(),
            // Until a server says more: the least.
            access: Access::View,
            admin: false,
            joined: 0,
            kept: KeyKept::WithPrefs,
        }
    }
}

impl std::fmt::Debug for JoinedTeam {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinedTeam")
            .field("server", &self.server)
            .field("team", &self.team)
            .field("member", &self.member)
            .field("name", &self.name)
            .field("access", &self.access)
            .field("admin", &self.admin)
            .field("kept", &self.kept.id())
            .finish_non_exhaustive()
    }
}

/// What a member may do in a team, as one choice: an admin (who edits, invites people and changes
/// members), or someone who edits, comments or views. `team.setRole` sets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemberRole {
    View,
    Comment,
    Edit,
    Admin,
}

impl MemberRole {
    /// Every role, the most a member may do first.
    pub const ALL: [MemberRole; 4] = [MemberRole::Admin, MemberRole::Edit, MemberRole::Comment, MemberRole::View];

    /// The role of a member with `access` who is (or isn't) an admin.
    pub fn of(access: Access, admin: bool) -> MemberRole {
        match access {
            _ if admin => MemberRole::Admin,
            Access::Edit => MemberRole::Edit,
            Access::Comment => MemberRole::Comment,
            Access::View => MemberRole::View,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            MemberRole::Admin => "admin",
            MemberRole::Edit => "edit",
            MemberRole::Comment => "comment",
            MemberRole::View => "view",
        }
    }

    pub fn parse(s: &str) -> Option<MemberRole> {
        MemberRole::ALL.into_iter().find(|r| r.id().eq_ignore_ascii_case(s.trim()))
    }

    /// What the role may do with the team's files (an admin edits) and whether it is an admin.
    pub fn access(self) -> (Access, bool) {
        match self {
            MemberRole::Admin => (Access::Edit, true),
            MemberRole::Edit => (Access::Edit, false),
            MemberRole::Comment => (Access::Comment, false),
            MemberRole::View => (Access::View, false),
        }
    }
}

/// Text as shown: no control or bidirectional format characters (as team servers keep names),
/// trimmed, at most `max` characters.
fn clean_text(s: &str, max: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control() && !is_bidi_control(*c)).take(max).collect::<String>().trim().to_string()
}

/// A bidirectional format character, which could reorder how a name reads (team servers take
/// them out of names).
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{61C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// A team file's name as its server keeps it: no control or bidirectional format characters,
/// trimmed, at most 256 characters (empty: no name). The window renames an open team file to it.
pub fn team_file_name(name: &str) -> String {
    clean_text(name, 256)
}

impl JoinedTeam {
    /// The record made safe to use, or `None` when it can't be one (anything may be in a
    /// preferences file or the page's storage).
    fn clean(mut self) -> Option<JoinedTeam> {
        self.server = kept_server(&self.server);
        let server = (self.server.starts_with("ws://") || self.server.starts_with("wss://"))
            && self.server.len() <= 512
            && figcraft_collab::address::Address::split(&self.server).is_ok();
        if !(server && valid_secret(&self.key) && valid_id(&self.member)) {
            return None;
        }
        self.team = clean_text(&self.team, 256);
        if self.team.is_empty() {
            self.team = server_host(&self.server).to_string();
        }
        self.name = clean_text(&self.name, MAX_MEMBER_NAME);
        if !valid_web(&self.web) {
            self.web.clear();
        }
        Some(self)
    }

    /// The server said who the member is now (each member connection says so).
    fn take(&mut self, info: &TeamInfo) -> bool {
        let before = self.clone();
        let team = clean_text(&info.name, 256);
        if !team.is_empty() {
            self.team = team;
        }
        let name = clean_text(&info.me.name, MAX_MEMBER_NAME);
        if !name.is_empty() {
            self.name = name;
        }
        self.web = if valid_web(&info.web) { info.web.clone() } else { String::new() };
        self.access = info.me.access;
        self.admin = info.me.admin;
        *self != before
    }
}

/// Reads the teams from the preferences: whatever isn't a usable record is skipped, so junk there
/// never costs the other preferences.
pub(crate) fn read<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<JoinedTeam>, D::Error> {
    let v = Value::deserialize(d).unwrap_or(Value::Null);
    Ok(read_value(&v))
}

/// The usable records in `v` (a list as the preferences keep it), one per server, at most
/// [`MAX_TEAMS`].
pub fn read_value(v: &Value) -> Vec<JoinedTeam> {
    let mut out: Vec<JoinedTeam> = Vec::new();
    for t in v.as_array().map(Vec::as_slice).unwrap_or_default().iter().take(4 * MAX_TEAMS) {
        let Some(t) = serde_json::from_value::<JoinedTeam>(t.clone()).ok().and_then(JoinedTeam::clean) else { continue };
        if out.len() < MAX_TEAMS && !out.iter().any(|o| same_server(&o.server, &t.server)) {
            out.push(t);
        }
    }
    out
}

/// What the team on one server said at its last requests (this run only).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TeamNow {
    /// The team's files with your access, most recently changed first (`None`: not asked yet).
    pub files: Option<Vec<TeamFile>>,
    /// The team's projects by name, when its server keeps them (`None`: not asked yet, or its
    /// server is older than projects: [`no_projects`](Self::no_projects)).
    pub projects: Option<Vec<ProjectInfo>>,
    /// The project each of [`files`](Self::files) is in (file id → project id); a file that isn't
    /// here is in no project.
    pub placed: BTreeMap<String, String>,
    /// The team's server keeps no projects (it is older than them): its files are listed without,
    /// and a file's project is the part of its name before " · " ([`project_of`]).
    pub no_projects: bool,
    /// Whom each of [`files`](Self::files) that is private is private to (file id → member id):
    /// only they see and open it. A server sends a member only their own private files.
    pub private: BTreeMap<String, String>,
    /// The archived ones among [`files`](Self::files): kept and still openable, but out of the
    /// project rows (the team's Archive lists them).
    pub archived: BTreeSet<String>,
    /// Its members, admins first (`None`: not asked yet).
    pub members: Option<Vec<MemberInfo>>,
    /// The invitations that still work, without their codes (`None`: not asked yet; admins only).
    pub invites: Option<Vec<InviteInfo>>,
    /// Why the last request couldn't reach the team, or what the server refused it with.
    pub problem: Option<String>,
    /// The server said the key isn't a member's at the last request: the member was removed from
    /// the team (or the server forgot its members). `team.leave` forgets it here.
    pub removed: bool,
}

/// How a server that keeps team members refuses a key that isn't a member's.
pub const NOT_MEMBER: &str = "isn't a team member's";

/// How the app (and a server that knows the requests but not the projects) says a team's server
/// keeps no projects.
pub const NO_PROJECTS: &str = "keeps no projects";

/// How the app (and a server that knows the requests but keeps neither) says a team's server keeps
/// no private or archived files.
pub const NO_PRIVACY: &str = "keeps no private or archived files";

/// How a server ends the connections into a file that became private to someone else.
pub const MADE_PRIVATE: &str = "made private";

impl TeamNow {
    /// The project file `file` is in, on a server that keeps projects.
    pub fn file_project(&self, file: &str) -> Option<&ProjectInfo> {
        let id = self.placed.get(file)?;
        self.projects.as_ref()?.iter().find(|p| &p.id == id)
    }

    /// The project with id `id`, on a server that keeps projects.
    pub fn project(&self, id: &str) -> Option<&ProjectInfo> {
        self.projects.as_ref()?.iter().find(|p| p.id == id)
    }

    /// The files in no project, on a server that keeps projects (on one that doesn't: the files
    /// whose names say none), archived ones apart.
    pub fn loose(&self) -> impl Iterator<Item = &TeamFile> {
        let kept = self.projects.is_some();
        self.current().filter(move |f| if kept { self.file_project(&f.file).is_none() } else { project_of(&f.name).0.is_none() })
    }

    /// The member file `file` is private to (`None`: the whole team's).
    pub fn private_to(&self, file: &str) -> Option<&str> {
        self.private.get(file).map(String::as_str)
    }

    /// File `file` is archived.
    pub fn is_archived(&self, file: &str) -> bool {
        self.archived.contains(file)
    }

    /// The files the project rows show: all but the archived ones.
    pub fn current(&self) -> impl Iterator<Item = &TeamFile> {
        self.files.iter().flatten().filter(|f| !self.is_archived(&f.file))
    }

    /// The archived files (the team's Archive).
    pub fn archive(&self) -> impl Iterator<Item = &TeamFile> {
        self.files.iter().flatten().filter(|f| self.is_archived(&f.file))
    }

    /// The name of member `id`, as the team's member list said it last.
    pub fn member_name(&self, id: &str) -> Option<&str> {
        self.members.as_ref()?.iter().find(|m| m.id == id).map(|m| m.name.as_str())
    }

    /// File `file` is no longer on the team's list here (it became private to someone else).
    pub(crate) fn forget_file(&mut self, file: &str) {
        if let Some(list) = self.files.as_mut() {
            list.retain(|f| f.file != file);
        }
        self.placed.remove(file);
        self.private.remove(file);
        self.archived.remove(file);
    }

    /// The projects in name order, ignoring case, as the server keeps them.
    fn sort_projects(&mut self) {
        if let Some(list) = self.projects.as_mut() {
            list.sort_by_cached_key(|p| (p.name.to_lowercase(), p.id.clone()));
        }
    }
}

/// A request about a team's projects (a server older than them can't read it).
fn about_projects(req: &Admin) -> bool {
    matches!(
        req,
        Admin::TeamProjects
            | Admin::CreateProject { .. }
            | Admin::RenameProject { .. }
            | Admin::RemoveProject { .. }
            | Admin::MoveFile { .. }
            | Admin::PublishInto { .. }
    )
}

/// A request about private or archived files (a server older than them can't read it).
fn about_privacy(req: &Admin) -> bool {
    matches!(req, Admin::SetPrivate { .. } | Admin::SetArchived { .. })
}

/// Whether a server ended a member's connection with `reason` because they are no longer in the
/// team (removed, or a key it doesn't know).
pub(crate) fn removed_by(reason: &str) -> bool {
    reason.contains("removed from the team") || reason.contains(NOT_MEMBER)
}

/// A file's project and title: the part of its name before " · ", and the rest (no project: the
/// whole name).
pub fn project_of(name: &str) -> (Option<&str>, &str) {
    match name.split_once(" · ") {
        Some((project, title)) if !project.trim().is_empty() && !title.trim().is_empty() => (Some(project.trim()), title.trim()),
        _ => (None, name.trim()),
    }
}

fn now() -> u64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The members in a server's answer, made safe to show (anything may arrive).
fn clean_members(members: Vec<MemberInfo>) -> Vec<MemberInfo> {
    members
        .into_iter()
        .filter(|m| valid_id(&m.id))
        .take(MAX_MEMBERS)
        .map(|mut m| {
            m.name = clean_text(&m.name, MAX_MEMBER_NAME);
            m
        })
        .collect()
}

/// A project's name as kept: no control characters, trimmed, at most [`MAX_PROJECT_NAME`]
/// characters.
fn project_name(name: &str) -> String {
    clean_text(name, MAX_PROJECT_NAME)
}

/// The projects in a server's answer, made safe to show (anything may arrive).
fn clean_projects(projects: Vec<ProjectInfo>) -> Vec<ProjectInfo> {
    projects
        .into_iter()
        .filter(|p| valid_id(&p.id))
        .take(MAX_PROJECTS)
        .map(|mut p| {
            p.name = project_name(&p.name);
            p
        })
        .filter(|p| !p.name.is_empty())
        .collect()
}

/// The invitations in a server's answer, made safe to show, without codes.
fn clean_invites(invites: Vec<InviteInfo>) -> Vec<InviteInfo> {
    invites
        .into_iter()
        .filter(|i| valid_id(&i.id))
        .take(MAX_INVITES)
        .map(|mut i| {
            i.code.clear();
            i.label = clean_text(&i.label, MAX_LABEL);
            i
        })
        .collect()
}

fn member_json(m: &MemberInfo, me: &str) -> Value {
    json!({
        "id": m.id,
        "name": m.name,
        "role": MemberRole::of(m.access, m.admin).id(),
        "access": m.access.id(),
        "admin": m.admin,
        "joined": m.joined,
        "online": m.online,
        "me": m.id == me,
    })
}

fn invite_json(i: &InviteInfo) -> Value {
    json!({
        "id": i.id,
        "access": i.access.id(),
        "admin": i.admin,
        "label": i.label,
        "uses": i.uses,
        "maxUses": i.max_uses,
        "expires": i.expires,
        "created": i.created,
    })
}

impl Session {
    /// The teams this computer is a member of, joined first first.
    pub fn teams(&self) -> &[JoinedTeam] {
        &self.prefs.teams
    }

    /// What the team on `server` said at its last requests.
    pub fn team_now(&self, server: &str) -> Option<&TeamNow> {
        self.live.teams.iter().find(|(s, _)| same_server(s, server)).map(|(_, t)| t)
    }

    fn team_now_mut(&mut self, server: &str) -> &mut TeamNow {
        let key = self.live.teams.keys().find(|s| same_server(s, server)).cloned().unwrap_or_else(|| plain_server(server));
        self.live.teams.entry(key).or_default()
    }

    /// The team on `server` took member `member` out (a file of it closed saying so): when that is
    /// still the membership this computer has there, its key is forgotten. One a device link put in
    /// its place since is another's, and stays.
    pub(crate) fn team_removed(&mut self, server: &str, member: &str) {
        if self.prefs.teams.iter().any(|t| same_server(&t.server, server) && t.member == member)
            && !std::mem::replace(&mut self.team_now_mut(server).removed, true)
        {
            self.key_refused(server);
        }
    }

    /// The member whose key is `key` (their id in the team; empty: none here has it).
    pub(crate) fn member_with(&self, key: &str) -> String {
        self.prefs.teams.iter().find(|t| t.key == key).map(|t| t.member.clone()).unwrap_or_default()
    }

    /// The team on `server` this computer is a member of: its server as recorded and the member's
    /// key (to join one of its files with).
    pub(crate) fn member_key(&self, server: &str) -> Option<(String, String)> {
        self.prefs.teams.iter().find(|t| same_server(&t.server, server)).map(|t| (t.server.clone(), t.key.clone()))
    }

    /// The team command `cmd`'s `team` parameter names.
    fn team_param(&self, cmd: &str, p: &Value) -> Result<JoinedTeam> {
        let server = req_string(cmd, p, "team").map_err(|_| bad(cmd, "`team` must be the team's server address, as `team.list` gives it"))?;
        self.prefs
            .teams
            .iter()
            .find(|t| same_server(&t.server, server.trim()))
            .cloned()
            .ok_or_else(|| bad(cmd, "this computer isn't a member of a team on that server (`team.list` lists its teams)"))
    }

    /// The teams changed: the app saves the preferences at once (a crash must not lose a key).
    fn teams_changed(&mut self) {
        self.prefs.teams.truncate(MAX_TEAMS);
        self.live.unsaved = true;
    }

    /// The record of the team on `server`, to change.
    fn joined_mut(&mut self, server: &str) -> Option<&mut JoinedTeam> {
        self.prefs.teams.iter_mut().find(|t| same_server(&t.server, server))
    }

    /// One request to team `t` on a member connection: its answer, or why the team couldn't be
    /// reached or refused it (the outer error: why it couldn't be sent from here). Who the member
    /// is there is taken over into the record.
    fn team_request(&mut self, t: &JoinedTeam, req: Admin) -> Result<std::result::Result<AdminReply, String>> {
        let projects = about_projects(&req);
        let device = matches!(req, Admin::LinkDevice { .. });
        let privacy = about_privacy(&req);
        let ask = NetRequest::Team { server: t.server.clone(), key: Secret(t.key.clone()), req: Some(req) };
        let (reply, _) = self.net(ask)?;
        let answer = match reply {
            NetReply::Team(Ok((info, answer))) => {
                if self.joined_mut(&t.server).is_some_and(|r| r.take(&info)) {
                    self.teams_changed();
                }
                let now = self.team_now_mut(&t.server);
                (now.problem, now.removed) = (None, false);
                answer
            }
            // The connection opened, then the server couldn't read the request: one about
            // projects from a server that keeps members but is older than projects.
            NetReply::Team(Err(why)) if projects && why.contains("couldn't be read") => {
                return Ok(Err(self.no_projects(&t.server, None)));
            }
            // Likewise a server older than linking devices, or than private and archived files:
            // the team itself is fine.
            NetReply::Team(Err(why)) if device && why.contains("couldn't be read") => {
                return Ok(Err(format!("{} can't link another device to a member yet (it is older than this app)", server_host(&t.server))));
            }
            NetReply::Team(Err(why)) if privacy && why.contains("couldn't be read") => {
                return Ok(Err(format!("{} {NO_PRIVACY} (it is older than this app)", server_host(&t.server))));
            }
            NetReply::Team(Err(why)) => {
                let why = if why.contains("couldn't be read") {
                    format!("{} keeps no team members (it is older than this app)", server_host(&t.server))
                } else {
                    why
                };
                let now = self.team_now_mut(&t.server);
                let was = std::mem::replace(&mut now.removed, removed_by(&why));
                now.problem = Some(why.clone());
                // The key no longer opens the team: it is forgotten (once).
                if now.removed && !was {
                    self.key_refused(&t.server);
                }
                return Ok(Err(why));
            }
            _ => return Ok(Err("the server answered something else".into())),
        };
        Ok(match answer {
            Some(AdminReply::Failed { reason }) if projects && reason.contains(NO_PROJECTS) => Err(self.no_projects(&t.server, Some(reason))),
            Some(AdminReply::Failed { reason }) => Err(reason),
            Some(r) => Ok(r),
            None => Err("the server didn't answer".into()),
        })
    }

    /// The team on `server` keeps no projects (its server said so with `why`, or couldn't read the
    /// request): its files are listed without from now on. Why, as the app says it.
    fn no_projects(&mut self, server: &str, why: Option<String>) -> String {
        let now = self.team_now_mut(server);
        (now.no_projects, now.projects) = (true, None);
        now.placed.clear();
        now.private.clear();
        now.archived.clear();
        why.unwrap_or_else(|| format!("{} {NO_PROJECTS} (it is older than this app)", server_host(server)))
    }

    /// [`team_request`](Self::team_request), whatever kept it from an answer an error.
    fn team_answer(&mut self, t: &JoinedTeam, req: Admin) -> Result<AdminReply> {
        self.team_request(t, req)?.map_err(EngineError::Other)
    }

    /// Team `t` as `team.list` and `team.join` give it: no key.
    fn joined_json(&self, t: &JoinedTeam) -> Value {
        let now = self.team_now(&t.server);
        json!({
            "team": t.server,
            "host": server_host(&t.server),
            "name": t.team,
            "member": t.member,
            "me": t.name,
            "access": t.access.id(),
            "admin": t.admin,
            "web": Some(t.web.as_str()).filter(|w| !w.is_empty()),
            "joined": t.joined,
            "files": now.and_then(|n| n.files.as_ref()).map(Vec::len),
            "problem": now.and_then(|n| n.problem.as_deref()),
            "removed": now.is_some_and(|n| n.removed),
            "kept": t.kept.id(),
        })
    }
}

/// `team.join {link, name?}`: join a team with an invitation. A device link (`&device=1`) adds this
/// device to the member it was made for: it asks no name, the member keeps theirs, and it takes the
/// place of a membership this device had on that server.
fn join(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.join";
    let link = req_string(CMD, p, "link").map_err(|_| bad(CMD, "`link` must be the invitation link you were given"))?;
    let Invitation { server, code, device } = parse_invitation(&link).map_err(|e| bad(CMD, e))?;
    let had = s.prefs.teams.iter().find(|t| same_server(&t.server, &server));
    if let Some(t) = had.filter(|_| !device) {
        return Err(bad(
            CMD,
            format!("this computer is a member of the team on that server already, as {}: `team.leave` first to join again", t.name),
        ));
    }
    if had.is_none() && s.prefs.teams.len() >= MAX_TEAMS {
        return Err(bad(CMD, format!("this computer is a member of {MAX_TEAMS} teams already: leave one first")));
    }
    // A device joins as the member it was made for: the server keeps their name.
    let name = if device { String::new() } else { clean_text(&string(p, "name").unwrap_or_else(|| display_name(&s.prefs)), MAX_MEMBER_NAME) };
    if name.is_empty() && !device {
        return Err(bad(CMD, "`name` must be the name you go by in the team (1 to 64 characters)"));
    }
    let (reply, _) = s.net(NetRequest::Redeem { server: server.clone(), code: Secret(code), name: name.clone() })?;
    let ServerMembership { key, team } = match reply {
        NetReply::Redeem(Ok(m)) => m,
        NetReply::Redeem(Err(why)) if why.contains("couldn't be read") => {
            return Err(EngineError::Other(format!("{} keeps no team members (it is older than this app)", server_host(&server))));
        }
        NetReply::Redeem(Err(why)) => return Err(EngineError::Other(format!("couldn't join the team: {why}"))),
        _ => return Err(EngineError::Other("the server answered something else".into())),
    };
    let mut record = JoinedTeam { server: server.clone(), key, member: team.me.id.clone(), name, joined: now(), ..JoinedTeam::default() };
    record.take(&team);
    let mut record =
        record.clean().ok_or_else(|| EngineError::Other("the server answered the invitation with something that isn't a membership".into()))?;
    // One membership per server: a device link's takes the place of the one this device had, whose
    // key is forgotten first (a link for the same member keeps its key under the same account).
    let had = s.prefs.teams.iter().position(|t| same_server(&t.server, &server));
    if let Some(old) = had.map(|i| s.prefs.teams[i].kept.clone())
        && let Some(why) = s.forget_key(&old)
    {
        log::warn!("team keys: the key a device link replaced couldn't be taken out of the keychain: {why}");
    }
    let not_kept = s.keep_key(&mut record);
    let joined = if device { format!("This device is in {} now, as {}", record.team, record.name) } else { format!("You joined {}", record.team) };
    s.message = Some(match &not_kept {
        None => joined,
        Some(why) => format!("{joined}. This computer can't keep your key ({why}): you'll need to join again after a restart"),
    });
    // What the team said to the membership this one replaces is that one's: gone before it shows.
    s.live.teams.retain(|k, _| !same_server(k, &server));
    let mut result = s.joined_json(&record);
    result["device"] = json!(device);
    result["notKept"] = json!(not_kept);
    match had {
        Some(i) => s.prefs.teams[i] = record,
        None => s.prefs.teams.push(record),
    }
    s.teams_changed();
    Ok(result)
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let teams: Vec<Value> = s.prefs.teams.iter().map(|t| s.joined_json(t)).collect();
    Ok(json!({"teams": teams, "max": MAX_TEAMS}))
}

/// The name of member `id` of team `t`: yours, or as its member list said it last.
fn name_of(t: &JoinedTeam, now: &TeamNow, id: &str) -> Option<String> {
    if id == t.member { Some(t.name.clone()) } else { now.member_name(id).map(str::to_string) }
}

/// The team's files as `team.files` gives them: each with its project (on a server older than
/// projects, the part of its name before " · "), whom it is private to and whether it is archived.
fn files_json(t: &JoinedTeam, now: &TeamNow) -> Vec<Value> {
    now.files
        .iter()
        .flatten()
        .map(|f| {
            let (project, project_name, title) = match &now.projects {
                Some(_) => {
                    let p = now.file_project(&f.file);
                    (p.map(|p| p.id.as_str()), p.map(|p| p.name.as_str()), f.name.as_str())
                }
                None => {
                    let (project, title) = project_of(&f.name);
                    (None, project, title)
                }
            };
            let private = now.private_to(&f.file);
            json!({
                "file": f.file,
                "name": f.name,
                "project": project,
                "projectName": project_name,
                "title": title,
                "updated": f.updated,
                "people": f.people,
                "access": f.access.id(),
                "privateTo": private,
                "privateToName": private.and_then(|m| name_of(t, now, m)),
                "mine": private == Some(t.member.as_str()),
                "archived": now.is_archived(&f.file),
                "link": team_link(&t.server, &f.file),
                "webLink": Some(t.web.as_str()).filter(|w| !w.is_empty()).map(|w| web_link(w, &t.server, &f.file)),
            })
        })
        .collect()
}

/// The team's projects as `team.files` and `team.projects` give them, with how many files each
/// has in its row and how many archived (`None`: the server keeps none).
fn projects_json(now: &TeamNow) -> Option<Vec<Value>> {
    let projects = now.projects.as_ref()?;
    let count = |id: &str, archived: bool| now.placed.iter().filter(|(f, p)| p.as_str() == id && now.is_archived(f) == archived).count();
    Some(
        projects
            .iter()
            .map(|p| json!({"id": p.id, "name": p.name, "created": p.created, "files": count(&p.id, false), "archived": count(&p.id, true)}))
            .collect(),
    )
}

impl Session {
    /// The server listed the team's files with their projects, whom they are private to and which
    /// are archived: keep them.
    fn take_projects(&mut self, server: &str, files: Vec<ProjectFile>, projects: Vec<ProjectInfo>) {
        let projects = clean_projects(projects);
        let (mut placed, mut private, mut archived) = (BTreeMap::new(), BTreeMap::new(), BTreeSet::new());
        let mut list = Vec::with_capacity(files.len());
        for f in files {
            let id = f.team.file.id.clone();
            if let Some(p) = f.project.filter(|p| projects.iter().any(|q| &q.id == p)) {
                placed.insert(id.clone(), p);
            }
            if let Some(m) = f.private_to.filter(|m| valid_id(m)) {
                private.insert(id.clone(), m);
            }
            if f.archived {
                archived.insert(id);
            }
            list.push(f.team);
        }
        let list = clean_files(list);
        let listed = |file: &String| list.iter().any(|f| &f.file == file);
        placed.retain(|file, _| listed(file));
        private.retain(|file, _| listed(file));
        archived.retain(listed);
        let now = self.team_now_mut(server);
        (now.files, now.projects, now.placed, now.no_projects) = (Some(list), Some(projects), placed, false);
        (now.private, now.archived) = (private, archived);
        now.sort_projects();
    }

    /// Ask team `t` for its files: with their projects, or, from a server older than projects,
    /// without. Why it couldn't, if it couldn't (what was heard last stays).
    fn ask_files(&mut self, t: &JoinedTeam) -> Result<std::result::Result<(), String>> {
        let with_projects = !self.team_now(&t.server).is_some_and(|n| n.no_projects);
        match self.team_request(t, if with_projects { Admin::TeamProjects } else { Admin::Team })? {
            Ok(AdminReply::TeamProjects { files, projects, .. }) => self.take_projects(&t.server, files, projects),
            Ok(AdminReply::Team { files, .. }) => {
                let now = self.team_now_mut(&t.server);
                (now.files, now.projects) = (Some(clean_files(files)), None);
                now.placed.clear();
                now.private.clear();
                now.archived.clear();
            }
            Ok(_) => return Ok(Err("the server answered something else".into())),
            // Older than projects (it is marked so now): as before them.
            Err(_) if with_projects && self.team_now(&t.server).is_some_and(|n| n.no_projects) => return self.ask_files(t),
            Err(why) => return Ok(Err(why)),
        }
        Ok(Ok(()))
    }
}

fn files(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.files";
    let t = s.team_param(CMD, p)?;
    let state = match s.ask_files(&t)? {
        Ok(()) => "listed",
        // The server couldn't be reached, or refused: what was heard last stays, with why.
        Err(why) => {
            s.team_now_mut(&t.server).problem = Some(why);
            "offline"
        }
    };
    let t = s.prefs.teams.iter().find(|r| same_server(&r.server, &t.server)).cloned().unwrap_or(t);
    let now = s.team_now(&t.server).cloned().unwrap_or_default();
    Ok(json!({
        "team": t.server,
        "name": t.team,
        "access": t.access.id(),
        "admin": t.admin,
        "web": Some(t.web.as_str()).filter(|w| !w.is_empty()),
        "state": state,
        "reason": now.problem,
        "removed": now.removed,
        "files": files_json(&t, &now),
        "projects": projects_json(&now),
    }))
}

fn open(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.open";
    let t = s.team_param(CMD, p)?;
    let file = req_string(CMD, p, "file").map(|f| f.trim().to_string())?;
    if !valid_id(&file) {
        return Err(bad(CMD, "`file` must be a file's id, as `team.files` gives it"));
    }
    let brief = |session: u64, status: &str, document: Option<usize>, open: bool| json!({"session": session, "status": status, "document": document, "alreadyOpen": open, "file": file, "team": t.server});
    // Open already: its tab comes to the front.
    let open = s.live.iter().find(|l| l.status.active() && l.member.as_ref().is_some_and(|m| m.is(&t.server, &file)));
    if let Some((id, status, uid)) = open.map(|l| (l.id, l.status.id(), l.doc_uid)) {
        let document = uid.and_then(|u| s.docs.iter().position(|d| d.uid == u));
        if let Some(d) = document {
            s.active = d;
        }
        return Ok(brief(id, status, document, true));
    }
    let id = start_member_join(s, CMD, &t.server, &file, &t.key)?;
    Ok(brief(id, "connecting", None, false))
}

/// The member may put files in team `t` (they edit, or are one of its admins).
fn may_add(cmd: &str, t: &JoinedTeam) -> Result<()> {
    if t.access != Access::Edit && !t.admin {
        return Err(bad(cmd, format!("you may only {} in {}: putting files in it needs edit access", t.access.id(), t.team)));
    }
    Ok(())
}

fn publish(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.publish";
    let t = s.team_param(CMD, p)?;
    may_add(CMD, &t)?;
    let project = projects::project_param(s, CMD, &t, p)?;
    let name = string(p, "name").map(|n| clean_text(&n, 256)).filter(|n| !n.is_empty());
    let before = s.active;
    let made = match get(p, "board").map(|b| b.as_bool().ok_or_else(|| bad(CMD, "`board` must be true (a new board) or false (a new design file)"))) {
        None => None,
        Some(board) => {
            let new = if board? { "file.newBoard" } else { "file.new" };
            s.execute(new, &json!({"name": name.clone().unwrap_or_else(|| "Untitled".into())}))?;
            Some(s.ds()?.uid)
        }
    };
    let id = match start_member_publish(s, CMD, &t.server, &t.key, name, project, false) {
        Ok(id) => id,
        // Nothing was put in the team: a tab this made goes again.
        Err(e) => {
            if let Some(i) = made.and_then(|uid| s.docs.iter().position(|d| d.uid == uid)) {
                s.docs.remove(i);
                s.active = before.min(s.docs.len().saturating_sub(1));
            }
            return Err(e);
        }
    };
    Ok(s.live.get(id).map_or(Value::Null, |l| s.summary(l)))
}

fn members(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.members";
    let t = s.team_param(CMD, p)?;
    let AdminReply::Members(list) = s.team_answer(&t, Admin::Members)? else {
        return Err(EngineError::Other("the server answered something else".into()));
    };
    let list = clean_members(list);
    let out: Vec<Value> = list.iter().map(|m| member_json(m, &t.member)).collect();
    s.team_now_mut(&t.server).members = Some(list);
    let admin = s.prefs.teams.iter().find(|r| same_server(&r.server, &t.server)).is_some_and(|r| r.admin);
    Ok(json!({"team": t.server, "me": t.member, "admin": admin, "members": out, "max": MAX_MEMBERS}))
}

/// An access level parameter.
fn access_param(cmd: &str, p: &Value, key: &str) -> Result<Access> {
    let a = req_string(cmd, p, key).map_err(|_| bad(cmd, format!("`{key}` must be \"edit\", \"comment\" or \"view\"")))?;
    Access::parse(a.trim()).ok_or_else(|| bad(cmd, format!("`{key}` must be \"edit\", \"comment\" or \"view\"")))
}

/// A whole number parameter, at most `max`.
fn count_param(cmd: &str, p: &Value, key: &str, max: u64) -> Result<Option<u64>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().filter(|n| *n <= max).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number from 0 to {max}"))),
    }
}

/// An id parameter (a member's or an invitation's).
fn id_param(cmd: &str, p: &Value) -> Result<String> {
    let id =
        req_string(cmd, p, "id").map(|i| i.trim().to_string()).map_err(|_| bad(cmd, "`id` must be the id `team.members` or `team.invites` gives"))?;
    if valid_id(&id) { Ok(id) } else { Err(bad(cmd, "`id` must be the id `team.members` or `team.invites` gives")) }
}

fn invite(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.invite";
    let t = s.team_param(CMD, p)?;
    let access = access_param(CMD, p, "access")?;
    let admin = boolean(p, "admin").unwrap_or(false);
    let label = clean_text(&string(p, "label").unwrap_or_default(), MAX_LABEL);
    let max_uses = count_param(CMD, p, "maxUses", u64::from(u32::MAX))?.and_then(|n| u32::try_from(n).ok()).unwrap_or(1);
    let expires = count_param(CMD, p, "days", MAX_INVITE_DAYS)?.filter(|d| *d > 0).map(|d| now() + d * 86_400);
    let AdminReply::Invited(made) = s.team_answer(&t, Admin::Invite { access, admin, label, max_uses, expires })? else {
        return Err(EngineError::Other("the server answered something else".into()));
    };
    if !valid_secret(&made.code) || !valid_id(&made.id) {
        return Err(EngineError::Other("the server answered with something that isn't an invitation".into()));
    }
    let t = s.prefs.teams.iter().find(|r| same_server(&r.server, &t.server)).cloned().unwrap_or(t);
    let link = invite_link(&t.server, &made.code);
    let web = Some(t.web.as_str()).filter(|w| !w.is_empty()).map(|w| invite_web_link(w, &t.server, &made.code));
    let mut result = invite_json(&made);
    result["link"] = json!(link);
    result["web"] = json!(web);
    if let Some(list) = s.team_now_mut(&t.server).invites.as_mut() {
        list.extend(clean_invites(vec![made]));
    }
    Ok(result)
}

fn invites(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.invites";
    let t = s.team_param(CMD, p)?;
    let AdminReply::Invites(list) = s.team_answer(&t, Admin::Invites)? else {
        return Err(EngineError::Other("the server answered something else".into()));
    };
    let list = clean_invites(list);
    let out: Vec<Value> = list.iter().map(invite_json).collect();
    s.team_now_mut(&t.server).invites = Some(list);
    Ok(json!({"team": t.server, "invites": out, "max": MAX_INVITES}))
}

/// A request that is answered `Done`.
fn done(s: &mut Session, t: &JoinedTeam, req: Admin) -> Result<()> {
    match s.team_answer(t, req)? {
        AdminReply::Done => Ok(()),
        _ => Err(EngineError::Other("the server answered something else".into())),
    }
}

fn revoke_invite(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.revokeInvite";
    let t = s.team_param(CMD, p)?;
    let id = id_param(CMD, p)?;
    done(s, &t, Admin::RevokeInvite { id: id.clone() })?;
    if let Some(list) = s.team_now_mut(&t.server).invites.as_mut() {
        list.retain(|i| i.id != id);
    }
    Ok(json!({"revoked": id}))
}

fn set_member(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.setMember";
    let t = s.team_param(CMD, p)?;
    let id = id_param(CMD, p)?;
    let access = access_param(CMD, p, "access")?;
    let admin = get(p, "admin").map(|v| v.as_bool().ok_or_else(|| bad(CMD, "`admin` must be true or false"))).transpose()?;
    // Unsaid: as the member is now.
    let admin = match admin {
        Some(a) => a,
        None => s
            .team_now(&t.server)
            .and_then(|n| n.members.as_ref())
            .and_then(|l| l.iter().find(|m| m.id == id))
            .map(|m| m.admin)
            .ok_or_else(|| bad(CMD, "`admin` must be true or false (or list the members first with `team.members`, so it can stay as it is)"))?,
    };
    change_member(s, &t, &id, access, admin)?;
    Ok(json!({"id": id, "access": access.id(), "admin": admin}))
}

/// Ask the server to give member `id` of team `t` `access` (and make them an admin or not), then
/// keep what changed here: their row, and your own record when it is you.
fn change_member(s: &mut Session, t: &JoinedTeam, id: &str, access: Access, admin: bool) -> Result<()> {
    done(s, t, Admin::SetMember { id: id.to_string(), access, admin })?;
    if let Some(m) = s.team_now_mut(&t.server).members.as_mut().and_then(|l| l.iter_mut().find(|m| m.id == id)) {
        m.access = access;
        m.admin = admin;
    }
    if id == t.member
        && let Some(r) = s.joined_mut(&t.server)
    {
        r.access = access;
        r.admin = admin;
        s.teams_changed();
    }
    Ok(())
}

/// `team.setRole {team, id, role}`: [`set_member`] by one choice.
fn set_role(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.setRole";
    const ROLES: &str = "`role` must be \"admin\", \"edit\", \"comment\" or \"view\"";
    let t = s.team_param(CMD, p)?;
    let id = id_param(CMD, p)?;
    let role = req_string(CMD, p, "role").ok().and_then(|r| MemberRole::parse(&r)).ok_or_else(|| bad(CMD, ROLES))?;
    let (access, admin) = role.access();
    change_member(s, &t, &id, access, admin)?;
    Ok(json!({"id": id, "role": role.id(), "access": access.id(), "admin": admin}))
}

/// The longest a device link may work for (days).
pub const MAX_DEVICE_DAYS: u64 = 30;

/// `team.linkDevice {team, days?}`: a link that signs one more device in as yourself. Only the
/// server's operator makes one for someone else (`figcraft-server members device-link`): whoever
/// opens it is signed in as its member.
fn link_device(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.linkDevice";
    let t = s.team_param(CMD, p)?;
    let days = match count_param(CMD, p, "days", MAX_DEVICE_DAYS)? {
        Some(0) => return Err(bad(CMD, format!("`days` must be a whole number from 1 to {MAX_DEVICE_DAYS}"))),
        d => d,
    };
    let expires = days.map(|d| now() + d * 86_400);
    let reply = match s.team_answer(&t, Admin::LinkDevice { member: None, expires }) {
        // A server that keeps members but not their devices yet takes it for an operator's request.
        Err(EngineError::Other(why)) if why.contains("needs the server key") => {
            return Err(EngineError::Other(format!(
                "{} can't link another device to a member yet (it is older than this app)",
                server_host(&t.server)
            )));
        }
        r => r?,
    };
    let AdminReply::Invited(made) = reply else {
        return Err(EngineError::Other("the server answered something else".into()));
    };
    if !valid_secret(&made.code) || !valid_id(&made.id) {
        return Err(EngineError::Other("the server answered with something that isn't a device link".into()));
    }
    let t = s.prefs.teams.iter().find(|r| same_server(&r.server, &t.server)).cloned().unwrap_or(t);
    let link = device_link(&t.server, &made.code);
    let web = Some(t.web.as_str()).filter(|w| !w.is_empty()).map(|w| device_web_link(w, &t.server, &made.code));
    let result = json!({
        "id": made.id,
        "link": link,
        "web": web,
        "member": t.member,
        "name": t.name,
        "you": true,
        "expires": made.expires,
    });
    // The link made for you before stops working: invitations kept here are asked for anew (not
    // known now: asked for when next shown).
    if s.team_now(&t.server).is_some_and(|n| n.invites.is_some()) {
        let now = match s.team_request(&t, Admin::Invites) {
            Err(e @ EngineError::Waiting) => return Err(e),
            Ok(Ok(AdminReply::Invites(list))) => Some(clean_invites(list)),
            _ => None,
        };
        s.team_now_mut(&t.server).invites = now;
    }
    Ok(result)
}

fn remove_member(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.removeMember";
    let t = s.team_param(CMD, p)?;
    let id = id_param(CMD, p)?;
    if id == t.member {
        return Err(bad(CMD, "that is you: `team.leave` leaves the team"));
    }
    done(s, &t, Admin::RemoveMember { id: id.clone() })?;
    if let Some(list) = s.team_now_mut(&t.server).members.as_mut() {
        list.retain(|m| m.id != id);
    }
    Ok(json!({"removed": id}))
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.rename";
    let t = s.team_param(CMD, p)?;
    let id = if get(p, "id").is_some() { id_param(CMD, p)? } else { t.member.clone() };
    let name = clean_text(&req_string(CMD, p, "name").unwrap_or_default(), MAX_MEMBER_NAME);
    if name.is_empty() {
        return Err(bad(CMD, "`name` must be the name the member goes by (1 to 64 characters)"));
    }
    done(s, &t, Admin::RenameMember { id: id.clone(), name: name.clone() })?;
    if let Some(m) = s.team_now_mut(&t.server).members.as_mut().and_then(|l| l.iter_mut().find(|m| m.id == id)) {
        m.name.clone_from(&name);
    }
    if id == t.member
        && let Some(r) = s.joined_mut(&t.server)
    {
        r.name.clone_from(&name);
        s.teams_changed();
    }
    Ok(json!({"id": id, "name": name}))
}

fn leave(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "team.leave";
    let t = s.team_param(CMD, p)?;
    let forget = boolean(p, "forget").unwrap_or(false);
    let on_server = match s.team_request(&t, Admin::RemoveMember { id: t.member.clone() }) {
        Err(e @ EngineError::Waiting) => return Err(e),
        Ok(Ok(AdminReply::Done)) => false,
        // The key no longer opens the team: out of it already.
        Ok(Err(why)) if why.contains(NOT_MEMBER) => false,
        _ if forget => true,
        Ok(Ok(_)) => return Err(EngineError::Other("couldn't leave the team on its server: it answered something else".into())),
        Ok(Err(why)) => return Err(not_left(&why)),
        Err(e) => return Err(not_left(&e.to_string())),
    };
    s.prefs.teams.retain(|r| !same_server(&r.server, &t.server));
    let remains = s.forget_key(&t.kept);
    s.teams_changed();
    s.live.teams.retain(|k, _| !same_server(k, &t.server));
    // The team's files open here stop syncing with its key; their copies stay open.
    let open: Vec<u64> = s.live.iter().filter(|l| l.member.as_ref().is_some_and(|m| same_server(&m.server, &t.server))).map(|l| l.id).collect();
    for id in open {
        s.live.end(id);
    }
    s.message = Some(match &remains {
        None => format!("You left {}", t.team),
        Some(why) => format!("You left {}, but its key couldn't be taken out of the keychain ({why})", t.team),
    });
    Ok(json!({"left": true, "team": t.server, "onServer": on_server, "keyRemains": remains}))
}

/// Why leaving a team failed: `why`, and the way to drop it here anyway.
fn not_left(why: &str) -> EngineError {
    EngineError::Other(format!("couldn't leave the team on its server ({why}): `team.leave {{forget: true}}` drops it from this computer only"))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "team.join",
            "Join a team",
            "{link (the invitation link: figcraft://team?server=…&invite=…, or the browser's …#team=…), name? (the name you go by in the team, 1 to 64 characters; default: your name in Preferences)} → the team as `team.list` gives it, with device and notKept: you are a member now, and this computer keeps your key (never shown, in no result): in the system's keychain in the desktop app (kept: keychain), with the page in the browser (kept: preferences). Where the keychain can't keep it (none, or a locked one), it works for this run only (kept: thisRun, notKept says why): join again after a restart. One membership per server. A device link (…&device=1, from `team.linkDevice`) adds this device to the member it was made for: no name is asked, they keep their name and access, and it takes the place of a membership this device had on that server (device: true)",
            false,
            join
        ),
        spec!(
            "team.list",
            "Your teams",
            "{} → {teams: [{team (its server address: the `team` the other team commands take), host, name, member (your id there), me (the name you go by), access: edit | comment | view, admin, web (where its browser build is, or null), joined, files (how many files it listed last, or null), problem (why its last request failed, or null), removed (its server said your key isn't a member's: you were taken out of the team, and this computer forgot the key; `team.leave` forgets the team here), kept (where your key is kept between runs: keychain | preferences | thisRun)}], max}: the teams this computer is a member of, as last heard (no network)",
            false,
            list
        ),
        spec!(
            "team.files",
            "Team files",
            "{team} → {team, name, access, admin, web, state: listed | offline (the server couldn't be reached or refused: `reason` says why, and the files are those listed last), reason, removed (the server said your key isn't a member's), files: [{file (its id), name, project (the id of its project, or null: in no project), projectName (its project's name; on a server older than projects, the part of its name before \" · \"; null: in no project), title (the name to show: on a server older than projects, the part after \" · \"), updated (seconds since 1970), people (in it now), access (yours), privateTo (the id of the member it is private to: only they see and open it; null: the whole team's), privateToName (their name, when known), mine (private to you), archived (kept and still opens, but out of the project rows), link (figcraft://join?…&team=1: no secret in it; whoever is a member opens it with their own key), webLink (the same in the browser, or null)}], projects: [{id, name, created, files (in its row), archived (its archived files)}] by name (null: the server keeps no projects: it is older than them)}: the team's files, most recently changed first, archived ones too. The server lists no one else's private files",
            false,
            files
        ),
        spec!(
            "team.open",
            "Open team file",
            "{team, file (its id, from `team.files`)} → {session, status: \"connecting\", document, alreadyOpen, file, team}: joins the file with your own key in a tab of its own (`collab.peers` tells when it's live; its `link` is the file's team link, never your key); a file that is open already comes to the front (alreadyOpen: true)",
            false,
            open
        ),
        spec!(
            "team.publish",
            "Put file in team",
            "{team, name? (its name in the team; default: the file's name), board? (true: a new empty board, false: a new empty design file, made first and named `name`; omitted: the open file), project? (the id of the team's project it goes in, from `team.projects`; omitted or null: in no project)} → the session as `collab.peers` gives it, status \"connecting\": the file is uploaded as a file of the team (on its list for every member at once) and this tab syncs through the server. Needs edit access in the team (`team.new` makes a new file and opens it in one step)",
            false,
            publish
        ),
        spec!(
            "team.members",
            "Team members",
            "{team} → {team, me (your id), admin (you are one of its admins), members: [{id, name, role: admin | edit | comment | view (admin: edits too, invites people and changes members), access: edit | comment | view, admin, joined (seconds since 1970), online (in a file of the team, or connected to it, now, on any of their devices), me}], max}: everyone in the team, admins first",
            false,
            members
        ),
        spec!(
            "team.invite",
            "Invite to team",
            "{team, access: edit | comment | view (what the people who join with it may do), admin? (they are admins too; default false), label? (a note for the admins, at most 100 characters), maxUses? (how many people may join with it; default 1, one person; 0: any number), days? (it stops working after this many days, at most 365; 0 or omitted: never)} → {id, link (figcraft://team?server=…&invite=…: it carries the invitation's code, shown this once; hand it only to the people invited), web (the same for the browser, when the team has a browser build, else null), access, admin, label, uses, maxUses, expires, created}. Team admins only",
            false,
            invite
        ),
        spec!(
            "team.invites",
            "Team invitations",
            "{team} → {team, invites: [{id, access, admin, label, uses, maxUses, expires (seconds since 1970, or null: never), created}], max}: the invitations that still work, without their codes. Team admins only",
            false,
            invites
        ),
        spec!(
            "team.revokeInvite",
            "Revoke team invitation",
            "{team, id (the invitation's, from `team.invites`)} → {revoked}: nobody joins with it any more; who joined with it stays. Team admins only",
            false,
            revoke_invite
        ),
        spec!(
            "team.setMember",
            "Change team member",
            "{team, id (the member's, from `team.members`), access: edit | comment | view, admin? (default: as they are)} → {id, access, admin}: their open files close and they join again with the new access; the last admin stays one. Team admins only (`team.setRole` does the same by one choice)",
            false,
            set_member
        ),
        spec!(
            "team.setRole",
            "Change team member's role",
            "{team, id (the member's, from `team.members`), role: admin (edits too, invites people and changes members) | edit | comment | view} → {id, role, access, admin}: `team.setMember` by one choice; their open files close and they join again as they may now. The team keeps at least one admin (its server refuses to make the last one anything else). Team admins only",
            false,
            set_role
        ),
        spec!(
            "team.linkDevice",
            "Use team on another device",
            "{team, days? (it stops working after this many days, 1 to 30; default 7)} → {id, link (figcraft://team?…&invite=…&device=1: it carries a code, shown this once), web (the same for the browser, when the team has a browser build, else null), member (your id), name (yours), you (true), expires}: a link that signs one more computer or browser in as you (your name and access; `team.join` with it asks no name). It works once, and takes the place of the device link made for you before; it shows with the team's open invitations until then, and removing you from the team ends every device's key. Only for yourself: a link for someone else is made by the server's operator (`figcraft-server members device-link`)",
            false,
            link_device
        ),
        spec!(
            "team.removeMember",
            "Remove team member",
            "{team, id (the member's, from `team.members`)} → {removed}: their key stops working and their open files close (they keep their copies); the last admin can't be removed. Team admins only (`team.leave` takes yourself out)",
            false,
            remove_member
        ),
        spec!(
            "team.rename",
            "Rename team member",
            "{team, id? (a member's, from `team.members`; default: you), name (1 to 64 characters)} → {id, name}: the name everyone sees on the member's cursor and comments. Yourself, or anyone for a team admin",
            false,
            rename
        ),
        spec!(
            "team.leave",
            "Leave team",
            "{team, forget? (true: drop the team from this computer even when its server can't be reached or refuses)} → {left, team, onServer (you may still be a member on the server: it couldn't be told), keyRemains (why the key couldn't be taken out of the keychain, or null)}: you are taken out of the team on its server, then this computer forgets it and your key (a key the server no longer knows, after you were removed, is forgotten without `forget`); the team's files open here stop syncing with it, and their copies stay open. Joining again needs a new invitation; the team's last admin can't leave",
            false,
            leave
        ),
    ]
    .into_iter()
    .chain(projects::specs())
    .chain(privacy::specs())
    .collect()
}
