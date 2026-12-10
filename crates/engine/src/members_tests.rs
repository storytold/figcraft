//! Teams you are a member of, against a scripted team server on the live link: joining with an
//! invitation (both link forms) keeps the member's key with the preferences and nowhere else; junk
//! in the preferences is skipped; the team's files come with their projects and team links, and a
//! server that can't be reached keeps the last list; opening a file (and `collab.join` with a team
//! link) joins with the key while the session hands out only the team link; admins invite, list and
//! revoke invitations, change, rename and remove members; leaving drops the key; putting a file in
//! the team uploads it as the member and syncs it as the team's; requests run in the background.
//! A server that keeps projects lists each file with its project; members make, rename and fill
//! projects, admins remove them (their files stay, in no project); a new file opens at once and goes
//! in the team, in a project or in none; a file is renamed on the server; and a server older than
//! projects is listed as before, by name. A file private to you is listed as yours (another
//! member's never is); making a file private, sharing it again, archiving and restoring it go to the
//! server and show in the list at once; a new file made private is made so once it is on the
//! server; an open file made private to someone else closes with the server's reason; a file
//! private to someone tells its team libraries nothing about how it uses them; and a server older
//! than private files says so.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use figcraft_collab::message::{
    Access, Admin, AdminReply, ClientMsg, FileInfo, InviteInfo, LibraryReq, MemberInfo, Membership, ProjectFile, ProjectInfo, TeamFile, TeamInfo,
};
use figcraft_doc::{DetachCount, LibraryLink, NodeId};
use serde_json::{Value, json};

use crate::live::{Event, HostOptions, LiveLink, NetRequest, Presence, PublishOptions, Published, Role, Secret, SessionInfo};
use crate::team::{
    device_link, device_web_link, invite_link, invite_web_link, member_link, parse_invitation, parse_invite, team_link, team_link_parts,
};
use crate::{Prefs, Session};

const SERVER: &str = "wss://team.example/";
const ELSEWHERE: &str = "wss://other.example/";
const WEB: &str = "https://team.example/app/";
const KEY: &str = "MemberKeyMemberKey0001";
const CODE: &str = "InviteCodeInviteCode01";
const DEVICE_CODE: &str = "DeviceCodeDeviceCode01";

/// What the scripted team server keeps and was asked.
#[derive(Default)]
struct Script {
    /// Members with their keys.
    members: Vec<(MemberInfo, String)>,
    /// Invitations with their codes.
    invites: Vec<InviteInfo>,
    files: Vec<TeamFile>,
    /// The team's projects, and the project of each file that is in one.
    projects: Vec<ProjectInfo>,
    placed: BTreeMap<String, String>,
    /// Device links (their codes) and the member each was made for.
    devices: BTreeMap<String, String>,
    /// Whom each private file is private to, and the archived files.
    private: BTreeMap<String, String>,
    archived: BTreeSet<String>,
    /// A server that reads the requests about private and archived files but keeps neither.
    no_privacy: bool,
    /// A server that keeps team members but is older than projects (and linking devices): it can't
    /// read a request about them.
    older: bool,
    /// A server that keeps members but not their devices: it takes a device link for an
    /// operator's request.
    no_devices: bool,
    offline: bool,
    /// Requests on member connections (the server and what was asked), and invitations redeemed.
    asked: Vec<(String, Option<Admin>)>,
    redeemed: Vec<(String, String, String)>,
    joined: Vec<String>,
    published: Vec<PublishOptions>,
    events: Vec<Event>,
    session: u64,
    /// Hold background requests until the test answers them.
    background: bool,
    out: Vec<(u64, NetRequest)>,
    answers: Vec<Event>,
    /// Requests about team libraries sent in the background (the library's link and the request).
    libraries: Vec<(String, LibraryReq)>,
    /// An earlier library check is still out: library requests wait.
    library_busy: bool,
}

struct Link(Arc<Mutex<Script>>);

fn member(id: &str, name: &str, access: Access, admin: bool) -> MemberInfo {
    MemberInfo { id: id.into(), name: name.into(), access, admin, joined: 1_790_000_000, online: false }
}

fn info(me: &MemberInfo) -> TeamInfo {
    TeamInfo { name: "Studio".into(), web: WEB.into(), me: me.clone() }
}

impl Script {
    fn me(&self, key: &str) -> Option<MemberInfo> {
        self.members.iter().find(|(_, k)| k == key).map(|(m, _)| m.clone())
    }

    fn me_by_id(&self, id: &str) -> Option<MemberInfo> {
        self.members.iter().find(|(m, _)| m.id == id).map(|(m, _)| m.clone())
    }

    /// The keys of member `id` (one per device).
    fn keys(&self, id: &str) -> usize {
        self.members.iter().filter(|(m, _)| m.id == id).count()
    }

    fn answer(&mut self, me: &MemberInfo, req: Admin) -> AdminReply {
        let admins_only = || AdminReply::Failed { reason: "team admins only".into() };
        // The real server's words.
        let editors_only = || AdminReply::Failed { reason: "that needs edit access to the team's files".into() };
        let taken = |s: &Script, name: &str, id: &str| s.projects.iter().any(|p| p.id != id && p.name.eq_ignore_ascii_case(name));
        match req {
            Admin::Team => AdminReply::Team { web: WEB.into(), files: self.files.clone() },
            // Another member's private files are never listed.
            Admin::TeamProjects => AdminReply::TeamProjects {
                web: WEB.into(),
                files: self
                    .files
                    .iter()
                    .filter(|f| self.private.get(&f.file.id).is_none_or(|m| *m == me.id))
                    .map(|f| ProjectFile {
                        private_to: self.private.get(&f.file.id).cloned(),
                        archived: self.archived.contains(&f.file.id),
                        team: f.clone(),
                        project: self.placed.get(&f.file.id).cloned(),
                    })
                    .collect(),
                projects: self.projects.clone(),
            },
            Admin::SetPrivate { .. } | Admin::SetArchived { .. } if self.no_privacy => {
                AdminReply::Failed { reason: "this server keeps no private or archived files".into() }
            }
            // The server's rules and words: another's private file isn't one of yours to see; you
            // make a file private to yourself with edit access (the server also checks you put it
            // in the team, which this script doesn't keep) and give your own back at any access;
            // an admin does anything.
            Admin::SetPrivate { file, .. } | Admin::SetArchived { file, .. }
                if !me.admin && self.private.get(file.as_str()).is_some_and(|m| *m != me.id) =>
            {
                AdminReply::Failed { reason: "that file isn't one of the team's files".into() }
            }
            Admin::SetPrivate { member: Some(m), .. } if !me.admin && *m != me.id => admins_only(),
            Admin::SetPrivate { member: Some(_), .. } if !me.admin && me.access != Access::Edit => editors_only(),
            Admin::SetPrivate { file, member } => {
                match member {
                    Some(m) => self.private.insert(file, m),
                    None => self.private.remove(&file),
                };
                AdminReply::Done
            }
            Admin::SetArchived { .. } if me.access != Access::Edit => editors_only(),
            Admin::SetArchived { file, archived } => {
                if archived {
                    self.archived.insert(file);
                } else {
                    self.archived.remove(&file);
                }
                AdminReply::Done
            }
            Admin::CreateProject { .. } | Admin::RenameProject { .. } | Admin::MoveFile { .. } | Admin::Rename { .. }
                if me.access != Access::Edit =>
            {
                editors_only()
            }
            Admin::CreateProject { name } | Admin::RenameProject { name, .. } if taken(self, &name, req_id(&req)) => {
                AdminReply::Failed { reason: format!("the team already has a project named {name}: choose another name") }
            }
            Admin::CreateProject { name } => {
                let made = ProjectInfo { id: format!("p{}", self.projects.len() + 1), name, created: 1_790_000_000 };
                self.projects.push(made.clone());
                AdminReply::Project(made)
            }
            Admin::RenameProject { id, name } => {
                self.projects.iter_mut().filter(|p| p.id == id).for_each(|p| p.name.clone_from(&name));
                AdminReply::Done
            }
            Admin::RemoveProject { .. } if !me.admin => AdminReply::Failed { reason: "only the team's admins may do that".into() },
            Admin::RemoveProject { id } => {
                self.projects.retain(|p| p.id != id);
                self.placed.retain(|_, p| *p != id);
                AdminReply::Done
            }
            Admin::MoveFile { file, project } => {
                match project {
                    Some(p) => self.placed.insert(file, p),
                    None => self.placed.remove(&file),
                };
                AdminReply::Done
            }
            Admin::Rename { file, name } => {
                self.files.iter_mut().filter(|f| f.file.id == file).for_each(|f| f.file.name.clone_from(&name));
                AdminReply::Done
            }
            // Each member once, whatever devices they have.
            Admin::Members => {
                let mut list: Vec<MemberInfo> = Vec::new();
                for (m, _) in &self.members {
                    if !list.iter().any(|l| l.id == m.id) {
                        list.push(m.clone());
                    }
                }
                AdminReply::Members(list)
            }
            Admin::Invite { .. } | Admin::Invites | Admin::RevokeInvite { .. } | Admin::SetMember { .. } if !me.admin => admins_only(),
            Admin::Invite { access, admin, label, max_uses, expires } => {
                let made = InviteInfo {
                    id: format!("i{}", self.invites.len() + 1),
                    code: CODE.into(),
                    access,
                    admin,
                    label,
                    uses: 0,
                    max_uses,
                    expires,
                    created: 1_790_000_000,
                };
                self.invites.push(made.clone());
                AdminReply::Invited(made)
            }
            Admin::Invites => AdminReply::Invites(self.invites.iter().map(|i| InviteInfo { code: String::new(), ..i.clone() }).collect()),
            Admin::RevokeInvite { id } => {
                self.invites.retain(|i| i.id != id);
                AdminReply::Done
            }
            Admin::SetMember { id, access, admin } => {
                for (m, _) in self.members.iter_mut().filter(|(m, _)| m.id == id) {
                    (m.access, m.admin) = (access, admin);
                }
                AdminReply::Done
            }
            Admin::RemoveMember { id } if me.admin || me.id == id => {
                self.members.retain(|(m, _)| m.id != id);
                AdminReply::Done
            }
            Admin::RenameMember { id, name } if me.admin || me.id == id => {
                for (m, _) in self.members.iter_mut().filter(|(m, _)| m.id == id) {
                    m.name.clone_from(&name);
                }
                AdminReply::Done
            }
            Admin::LinkDevice { .. } if self.no_devices => AdminReply::Failed { reason: "that needs the server key".into() },
            // Someone else's device: the server key's alone, as the server says it.
            Admin::LinkDevice { member: Some(id), .. } if id != me.id => {
                AdminReply::Failed { reason: "only the server's operator may make a device link for someone else".into() }
            }
            Admin::LinkDevice { member, expires } => {
                let whose = member.unwrap_or_else(|| me.id.clone());
                let Some((m, _)) = self.members.iter().find(|(m, _)| m.id == whose).cloned() else {
                    return AdminReply::Failed { reason: "no such member".into() };
                };
                // It takes the place of the one made for them before.
                self.invites.retain(|i| i.label != format!("Another device for {}", m.name));
                let made = InviteInfo {
                    id: format!("d{}", self.invites.len() + 1),
                    code: DEVICE_CODE.into(),
                    access: m.access,
                    admin: m.admin,
                    label: format!("Another device for {}", m.name),
                    uses: 0,
                    max_uses: 1,
                    expires: expires.or(Some(1_790_000_000 + 7 * 86_400)),
                    created: 1_790_000_000,
                };
                self.invites.push(made.clone());
                self.devices.insert(DEVICE_CODE.into(), whose);
                AdminReply::Invited(made)
            }
            Admin::Publish { name, .. } => AdminReply::Published {
                file: FileInfo { id: "n1".into(), name, created: 1, updated: 1, seq: 0, bytes: 1, people: 0 },
                edit: new_link("EditTokenEditToken0001"),
                view: new_link("ViewTokenViewToken0001"),
            },
            _ => AdminReply::Failed { reason: "not in this test".into() },
        }
    }
}

/// The project a rename is of (none for a new one).
fn req_id(req: &Admin) -> &str {
    if let Admin::RenameProject { id, .. } = req { id } else { "" }
}

fn new_link(token: &str) -> figcraft_collab::message::NewLink {
    figcraft_collab::message::NewLink {
        link: figcraft_collab::message::LinkInfo {
            id: "l".into(),
            file: "n1".into(),
            access: Access::Edit,
            label: String::new(),
            created: 0,
            expires: None,
        },
        token: token.into(),
    }
}

impl LiveLink for Link {
    fn automation_server_allowed(&self, server: &str, allowed: &[String]) -> bool {
        allowed.iter().any(|a| crate::online::same_server(a, server))
    }
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("not in this test".into())
    }
    fn join(&mut self, session: u64, link: &str, _: &str) -> Result<(), String> {
        let mut s = self.0.lock().unwrap();
        s.session = session;
        s.joined.push(link.into());
        Ok(())
    }
    fn publish(&mut self, session: u64, opts: PublishOptions) -> Result<(), String> {
        let mut s = self.0.lock().unwrap();
        s.session = session;
        s.published.push(opts);
        Ok(())
    }
    fn team(&mut self, server: &str, key: &str, req: Option<Admin>) -> Result<(TeamInfo, Option<AdminReply>), String> {
        let mut s = self.0.lock().unwrap();
        s.asked.push((server.into(), req.clone()));
        if s.offline {
            return Err("no answer from the server (timed out)".into());
        }
        let me = s.me(key).ok_or("the server refused: that key isn't a team member's (you may have been removed from the team)")?;
        let about_projects = |r: &Admin| {
            matches!(
                r,
                Admin::TeamProjects
                    | Admin::CreateProject { .. }
                    | Admin::RenameProject { .. }
                    | Admin::RemoveProject { .. }
                    | Admin::MoveFile { .. }
                    | Admin::LinkDevice { .. }
                    | Admin::SetPrivate { .. }
                    | Admin::SetArchived { .. }
            )
        };
        if s.older && req.as_ref().is_some_and(about_projects) {
            return Err("the server refused: that message couldn't be read".into());
        }
        let answer = req.map(|r| s.answer(&me, r));
        // Who you are now (a change to yourself shows at once).
        let me = s.me(key).unwrap_or(me);
        Ok((info(&me), answer))
    }
    fn redeem(&mut self, server: &str, code: &str, name: &str) -> Result<Membership, String> {
        let mut s = self.0.lock().unwrap();
        s.redeemed.push((server.into(), code.into(), name.into()));
        // A device link: one more key for its member, whose name stays; it works once.
        if let Some(whose) = s.devices.remove(code) {
            s.invites.retain(|i| i.code != code);
            let me = s.me_by_id(&whose).ok_or("the server refused: that link was for someone who is no longer in the team")?;
            let key = format!("{KEY}d{}", s.members.len());
            s.members.push((me.clone(), key.clone()));
            return Ok(Membership { key, team: info(&me) });
        }
        let invite = s.invites.iter().find(|i| i.code == code).cloned().ok_or("the server refused: that invitation doesn't work")?;
        let me = member(&format!("m{}", s.members.len() + 1), name, invite.access, invite.admin);
        let key = format!("{KEY}{}", s.members.len());
        s.members.push((me.clone(), key.clone()));
        Ok(Membership { key, team: info(&me) })
    }
    fn library_background(&mut self, jobs: Vec<(String, LibraryReq)>) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.library_busy {
            return false;
        }
        s.libraries.extend(jobs);
        true
    }
    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.background {
            s.out.push((job, req));
        }
        s.background
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        let mut s = self.0.lock().unwrap();
        let session = s.session;
        let answers: Vec<(u64, Event)> = std::mem::take(&mut s.answers).into_iter().map(|e| (0, e)).collect();
        answers.into_iter().chain(std::mem::take(&mut s.events).into_iter().map(|e| (session, e))).collect()
    }
}

fn session() -> (Session, Arc<Mutex<Script>>) {
    let script = Arc::new(Mutex::new(Script::default()));
    (session_on(&script), script)
}

/// Another computer, on the same scripted server.
fn session_on(script: &Arc<Mutex<Script>>) -> Session {
    let mut s = Session::new();
    s.live.install(Box::new(Link(script.clone())));
    s
}

/// A session that is member `m1` of the team on [`SERVER`] with [`KEY`] (`admin`: one of its
/// admins), as loaded from the preferences, with a second member `m2`.
fn member_of(admin: bool) -> (Session, Arc<Mutex<Script>>) {
    let (mut s, script) = session();
    s.prefs = serde_json::from_value(
        json!({"teams": [{"server": SERVER, "key": KEY, "team": "Studio", "member": "m1", "name": "Ada", "access": "edit", "admin": admin}]}),
    )
    .unwrap();
    let mut sc = script.lock().unwrap();
    sc.members.push((member("m1", "Ada", Access::Edit, admin), KEY.into()));
    sc.members.push((member("m2", "Grace", Access::View, false), "OtherKeyOtherKeyOther2".into()));
    drop(sc);
    (s, script)
}

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn err(s: &mut Session, cmd: &str, p: Value) -> String {
    s.execute(cmd, &p).unwrap_err().to_string()
}

/// No key or invitation code in `text`.
fn no_secrets(what: &str, text: &str, keys: &[&str]) {
    for secret in keys.iter().chain([&KEY, &CODE]) {
        assert!(!text.contains(secret), "{what} carries a secret: {text}");
    }
}

fn file(id: &str, name: &str, updated: u64, people: u32) -> TeamFile {
    TeamFile { file: FileInfo { id: id.into(), name: name.into(), created: 1, updated, seq: 0, bytes: 1, people }, access: Access::Edit }
}

#[test]
fn joining_with_an_invitation_keeps_the_key_with_the_preferences_and_shows_it_nowhere() {
    let (mut s, script) = session();
    script.lock().unwrap().invites.push(InviteInfo {
        id: "i1".into(),
        code: CODE.into(),
        access: Access::Comment,
        admin: false,
        label: String::new(),
        uses: 0,
        max_uses: 0,
        expires: None,
        created: 1,
    });
    let joined = ex(&mut s, "team.join", json!({"link": format!("  <{}>", invite_link(SERVER, CODE)), "name": " Ada "}));
    assert_eq!(script.lock().unwrap().redeemed, [(SERVER.to_string(), CODE.to_string(), "Ada".to_string())], "the code and the name, trimmed");
    assert_eq!(
        (&joined["team"], &joined["name"], &joined["me"], &joined["access"], &joined["web"]),
        (&json!(SERVER), &json!("Studio"), &json!("Ada"), &json!("comment"), &json!(WEB))
    );
    assert!(std::mem::take(&mut s.live.unsaved), "the app saves the preferences at once");
    let key = s.prefs.teams[0].key.clone();
    assert!(key.starts_with(KEY), "the server's key is kept");
    let list = ex(&mut s, "team.list", json!({}));
    assert_eq!(list["teams"].as_array().map(Vec::len), Some(1));
    for (what, text) in [
        ("team.join", joined.to_string()),
        ("team.list", list.to_string()),
        ("the preferences' debug output", format!("{:?}", s.prefs)),
        ("a request's debug output", format!("{:?}", NetRequest::Team { server: SERVER.into(), key: Secret(key.clone()), req: None })),
        (
            "an invitation's debug output",
            format!("{:?}", NetRequest::Redeem { server: SERVER.into(), code: Secret(CODE.into()), name: "Ada".into() }),
        ),
    ] {
        no_secrets(what, &text, &[&key]);
    }
    // A restart: the key is on this computer, with the preferences.
    let saved = serde_json::to_value(&s.prefs).unwrap();
    assert_eq!(saved["teams"][0]["key"], json!(key));
    let loaded: Prefs = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded.teams, s.prefs.teams);
    // One membership per server.
    let e = err(&mut s, "team.join", json!({"link": invite_link(SERVER, CODE)}));
    assert!(e.contains("already") && e.contains("team.leave"), "{e}");
    assert_eq!(script.lock().unwrap().redeemed.len(), 1, "nothing asked again");

    // The browser's form of the link joins too; a code the server doesn't know is its refusal.
    let (mut b, script) = session();
    script.lock().unwrap().invites = vec![InviteInfo {
        id: "i".into(),
        code: CODE.into(),
        access: Access::Edit,
        admin: true,
        label: String::new(),
        uses: 0,
        max_uses: 1,
        expires: None,
        created: 1,
    }];
    let joined = ex(&mut b, "team.join", json!({"link": invite_web_link(WEB, SERVER, CODE), "name": "Bo"}));
    assert_eq!((&joined["team"], &joined["admin"]), (&json!(SERVER), &json!(true)));
    let e = err(&mut b, "team.join", json!({"link": invite_link(ELSEWHERE, "WrongCodeWrongCode0001"), "name": "Bo"}));
    assert!(e.contains("doesn't work") && !e.contains("WrongCode"), "{e}");
    assert_eq!(b.prefs.teams.len(), 1, "a refused invitation records nothing");
}

#[test]
fn junk_in_the_preferences_never_costs_the_rest() {
    let good = json!({"server": SERVER, "key": KEY, "team": "Studio", "member": "m1", "name": "Ada\u{7}", "web": "javascript:alert(1)"});
    for junk in [
        json!(7),
        json!("teams"),
        json!([{"server": "http://x/", "key": KEY, "member": "m"}]),
        json!([{"server": SERVER, "key": "short", "member": "m"}]),
    ] {
        let p: Prefs = serde_json::from_value(json!({"theme": "dark", "teams": junk})).unwrap();
        assert!(p.theme == "dark" && p.teams.is_empty(), "{junk}");
    }
    let p: Prefs =
        serde_json::from_value(json!({"teams": [good.clone(), {"server": "wss://team.example:443", "key": KEY, "member": "m9"}, {"junk": true}]}))
            .unwrap();
    let [t] = p.teams.as_slice() else { panic!("{} kept", p.teams.len()) };
    assert_eq!((t.name.as_str(), t.web.as_str(), t.access), ("Ada", "", Access::View), "cleaned; the least access until the server says more");
}

fn project(id: &str, name: &str) -> ProjectInfo {
    ProjectInfo { id: id.into(), name: name.into(), created: 1_790_000_000 }
}

#[test]
fn a_teams_files_come_with_their_projects_and_team_links_and_an_unreachable_server_keeps_the_last_list() {
    let (mut s, script) = member_of(false);
    let mut sc = script.lock().unwrap();
    sc.files = vec![file("f1", "Trail map", 20, 2), file("f2", "Notes", 10, 0)];
    sc.projects = vec![project("p1", "Hike"), project("p2", "Archive")];
    sc.placed.insert("f1".into(), "p1".into());
    drop(sc);
    let listed = ex(&mut s, "team.files", json!({"team": "wss://TEAM.example:443"}));
    assert_eq!((&listed["state"], &listed["name"], &listed["web"]), (&json!("listed"), &json!("Studio"), &json!(WEB)));
    let f = &listed["files"][0];
    assert_eq!((&f["project"], &f["projectName"], &f["title"], &f["people"]), (&json!("p1"), &json!("Hike"), &json!("Trail map"), &json!(2)));
    assert_eq!(f["link"], json!(team_link(SERVER, "f1")));
    let web = f["webLink"].as_str().unwrap();
    assert!(web.starts_with(WEB) && web.contains("#join="), "{web}");
    assert_eq!((&listed["files"][1]["project"], &listed["files"][1]["title"]), (&Value::Null, &json!("Notes")), "in no project");
    // The projects by name, with how many files each has; an empty one too.
    let projects: Vec<(Value, Value)> = listed["projects"].as_array().unwrap().iter().map(|p| (p["name"].clone(), p["files"].clone())).collect();
    assert_eq!(projects, [(json!("Archive"), json!(0)), (json!("Hike"), json!(1))]);
    assert_eq!(script.lock().unwrap().asked.last(), Some(&(SERVER.to_string(), Some(Admin::TeamProjects))));
    no_secrets("team.files", &listed.to_string(), &[]);

    script.lock().unwrap().offline = true;
    let offline = ex(&mut s, "team.files", json!({"team": SERVER}));
    assert_eq!(offline["state"], "offline");
    assert!(offline["reason"].as_str().is_some_and(|r| r.contains("no answer")));
    assert_eq!(offline["files"].as_array().map(Vec::len), Some(2), "the last list stays");
    assert!(ex(&mut s, "team.list", json!({}))["teams"][0]["problem"].is_string());

    let e = err(&mut s, "team.files", json!({"team": ELSEWHERE}));
    assert!(e.contains("isn't a member"), "{e}");
}

#[test]
fn opening_a_team_file_joins_with_the_members_key_and_hands_out_only_its_team_link() {
    let (mut s, script) = member_of(false);
    let opened = ex(&mut s, "team.open", json!({"team": SERVER, "file": "f1"}));
    assert_eq!((&opened["status"], &opened["alreadyOpen"]), (&json!("connecting"), &json!(false)));
    let joined_with = script.lock().unwrap().joined.last().cloned().unwrap();
    assert_eq!(joined_with, member_link(SERVER, "f1", KEY), "a hello whose token is the key");
    // The networking says who you are with the link it joined with: the session hands out the
    // file's team link instead.
    let welcome = SessionInfo {
        role: Role::Guest,
        me: 1,
        name: "Ada".into(),
        color: "#0D99FF".into(),
        file_name: "Trail map".into(),
        pages: vec![],
        link: joined_with.clone(),
        url: format!("{SERVER}?file=f1&token={KEY}"),
        address: SERVER.into(),
        network: true,
        access: Access::Edit,
        view: None,
        comment: None,
    };
    script.lock().unwrap().events.push(Event::Welcome { info: welcome, peers: vec![] });
    s.live_poll();
    let peers = ex(&mut s, "collab.peers", json!({}));
    assert_eq!((&peers["status"], &peers["link"], &peers["url"]), (&json!("live"), &json!(team_link(SERVER, "f1")), &Value::Null));
    no_secrets("collab.peers", &peers.to_string(), &[]);
    // Again: the same session, nothing joined twice.
    let again = ex(&mut s, "team.open", json!({"team": SERVER, "file": "f1"}));
    assert_eq!(again["alreadyOpen"], true);
    assert_eq!(script.lock().unwrap().joined.len(), 1);

    // A team link of the server you are a member of joins with your key; any other goes as before.
    ex(&mut s, "collab.join", json!({"link": team_link(SERVER, "f2")}));
    assert_eq!(script.lock().unwrap().joined.last(), Some(&member_link(SERVER, "f2", KEY)));
    ex(&mut s, "collab.join", json!({"link": team_link(ELSEWHERE, "f3")}));
    assert_eq!(script.lock().unwrap().joined.last(), Some(&team_link(ELSEWHERE, "f3")));
    // A link pinning a certificate your membership doesn't: refused, never joined without its pin.
    let joined = script.lock().unwrap().joined.len();
    let pinned = format!("{SERVER}?cert=PinPinPinPinPinPinPinPinPinPinPinPinPinPin0");
    let e = err(&mut s, "collab.join", json!({"link": team_link(&pinned, "f2")}));
    assert!(e.contains("certificate"), "{e}");
    no_secrets("the refusal", &e, &[]);
    assert_eq!(script.lock().unwrap().joined.len(), joined, "nothing joined");
    // Taken out of the team: the file closes saying so, and the team shows it.
    let refused = crate::live::Status::Failed { reason: "The host refused: you were removed from the team".into() };
    let mut sc = script.lock().unwrap();
    sc.session = opened["session"].as_u64().unwrap();
    sc.events.push(Event::Status(refused));
    drop(sc);
    s.live_poll();
    assert!(s.team_now(SERVER).is_some_and(|n| n.removed));
    // An invitation isn't a file.
    let e = err(&mut s, "collab.join", json!({"link": invite_link(SERVER, CODE)}));
    assert!(e.contains("team.join") && !e.contains(CODE), "{e}");
}

#[test]
fn admins_invite_list_and_revoke_and_the_links_read_back() {
    let (mut s, script) = member_of(true);
    let before = crate::cmd::comment::now_secs();
    let made = ex(&mut s, "team.invite", json!({"team": SERVER, "access": "comment", "maxUses": 3, "days": 7, "label": "Designers"}));
    let asked = script.lock().unwrap().asked.last().cloned().unwrap();
    let Some(Admin::Invite { access, admin, label, max_uses, expires }) = asked.1 else { panic!("asked {asked:?}") };
    assert_eq!((access, admin, label.as_str(), max_uses), (Access::Comment, false, "Designers", 3));
    let expires = expires.unwrap();
    assert!(expires > before + 6 * 86_400 && expires <= crate::cmd::comment::now_secs() + 7 * 86_400, "a week from now");
    assert_eq!(parse_invite(made["link"].as_str().unwrap()), Ok((SERVER.to_string(), CODE.to_string())));
    assert_eq!(parse_invite(made["web"].as_str().unwrap()), Ok((SERVER.to_string(), CODE.to_string())), "the browser's link names the same");
    assert!(made["web"].as_str().unwrap().starts_with(WEB));

    let listed = ex(&mut s, "team.invites", json!({"team": SERVER}));
    assert_eq!((&listed["invites"][0]["id"], &listed["invites"][0]["maxUses"]), (&made["id"], &json!(3)));
    no_secrets("team.invites", &listed.to_string(), &[]);
    ex(&mut s, "team.revokeInvite", json!({"team": SERVER, "id": made["id"]}));
    assert!(script.lock().unwrap().invites.is_empty());
    assert!(s.team_now(SERVER).and_then(|n| n.invites.as_ref()).is_some_and(Vec::is_empty), "the list follows");

    // A member who isn't an admin: the server's refusal.
    let (mut m, _) = member_of(false);
    let e = err(&mut m, "team.invite", json!({"team": SERVER, "access": "edit"}));
    assert!(e.contains("admins only"), "{e}");
    let e = err(&mut m, "team.invite", json!({"team": SERVER, "access": "owner"}));
    assert!(e.contains("`access`"), "{e}");
}

#[test]
fn admins_change_rename_and_remove_members_and_you_rename_yourself() {
    let (mut s, script) = member_of(true);
    let listed = ex(&mut s, "team.members", json!({"team": SERVER}));
    assert_eq!((&listed["me"], &listed["admin"]), (&json!("m1"), &json!(true)));
    let me = listed["members"].as_array().unwrap().iter().find(|m| m["me"] == true).cloned().unwrap();
    assert_eq!(me["name"], "Ada");

    ex(&mut s, "team.setMember", json!({"team": SERVER, "id": "m2", "access": "edit"}));
    let grace = script.lock().unwrap().members.iter().find(|(m, _)| m.id == "m2").map(|(m, _)| m.clone()).unwrap();
    assert_eq!((grace.access, grace.admin), (Access::Edit, false), "admin stays as it was");
    ex(&mut s, "team.rename", json!({"team": SERVER, "id": "m2", "name": "Grace H."}));
    assert_eq!(
        s.team_now(SERVER).and_then(|n| n.members.as_ref()).and_then(|l| l.iter().find(|m| m.id == "m2")).map(|m| m.name.as_str()),
        Some("Grace H.")
    );
    ex(&mut s, "team.removeMember", json!({"team": SERVER, "id": "m2"}));
    assert!(!script.lock().unwrap().members.iter().any(|(m, _)| m.id == "m2"));

    // Yourself: a new name is kept here too; removing yourself is leaving.
    s.live.unsaved = false;
    ex(&mut s, "team.rename", json!({"team": SERVER, "name": "Ada L."}));
    assert_eq!(s.prefs.teams[0].name, "Ada L.");
    assert!(s.live.unsaved);
    let asked = script.lock().unwrap().asked.len();
    let e = err(&mut s, "team.removeMember", json!({"team": SERVER, "id": "m1"}));
    assert!(e.contains("team.leave"), "{e}");
    assert_eq!(script.lock().unwrap().asked.len(), asked, "nothing asked");
}

#[test]
fn leaving_takes_you_out_on_the_server_then_forgets_the_key() {
    let (mut s, script) = member_of(false);
    let left = ex(&mut s, "team.leave", json!({"team": SERVER}));
    assert_eq!((&left["left"], &left["onServer"]), (&json!(true), &json!(false)));
    assert!(!script.lock().unwrap().members.iter().any(|(m, _)| m.id == "m1"), "out on the server");
    assert!(s.prefs.teams.is_empty() && s.live.unsaved);

    // Removed meanwhile: the server no longer knows the key, which says so; leaving forgets it.
    let (mut s, script) = member_of(false);
    script.lock().unwrap().members.clear();
    let files = ex(&mut s, "team.files", json!({"team": SERVER}));
    assert_eq!((&files["state"], &files["removed"]), (&json!("offline"), &json!(true)));
    assert_eq!(ex(&mut s, "team.list", json!({}))["teams"][0]["removed"], true);
    // A key kept with the preferences that the server refuses isn't written there again.
    assert!(s.live.unsaved && !serde_json::to_string(&s.prefs).unwrap().contains(KEY), "the refused key stays out of the preferences");
    let left = ex(&mut s, "team.leave", json!({"team": SERVER}));
    assert_eq!(left["onServer"], false);
    assert!(s.prefs.teams.is_empty());

    // A server that can't be reached: leaving needs `forget`, and says it may still count you.
    let (mut s, script) = member_of(false);
    ex(&mut s, "team.new", json!({"team": SERVER}));
    let (session, docs) = (s.live().id, s.docs.len());
    script.lock().unwrap().offline = true;
    let e = err(&mut s, "team.leave", json!({"team": SERVER}));
    assert!(e.contains("forget"), "{e}");
    assert_eq!(s.prefs.teams.len(), 1, "kept until told to forget it");
    let left = ex(&mut s, "team.leave", json!({"team": SERVER, "forget": true}));
    assert_eq!(left["onServer"], true);
    assert!(s.prefs.teams.is_empty());
    // The team's file open here no longer syncs with the key; its copy stays open.
    assert!(s.live.get(session).is_none(), "its session ended");
    assert_eq!(s.docs.len(), docs);
}

#[test]
fn putting_a_file_in_the_team_uploads_it_as_the_member_and_syncs_it_as_the_teams() {
    let (mut s, script) = member_of(false);
    ex(&mut s, "team.publish", json!({"team": SERVER, "name": "Hike · Trail map"}));
    let opts = script.lock().unwrap().published.last().cloned().unwrap();
    assert_eq!(
        (opts.server.as_str(), opts.key.as_deref(), opts.member.as_ref().map(|k| k.0.as_str()), opts.name.as_str()),
        (SERVER, None, Some(KEY), "Hike · Trail map")
    );
    assert!(!opts.share, "a file of the team needs no codes");
    let published = Published {
        server: SERVER.into(),
        file: "n1".into(),
        name: "Hike · Trail map".into(),
        edit: team_link(SERVER, "n1"),
        view: String::new(),
        owner: Some("OwnerTokenOwnerToken01".into()),
        expires: None,
    };
    script.lock().unwrap().events.push(Event::Published(published));
    s.live_poll();
    assert!(s.prefs.online_files.is_empty(), "the team's file, not one of yours with an owner token");
    let peers = ex(&mut s, "collab.peers", json!({}));
    assert_eq!(peers["link"], json!(team_link(SERVER, "n1")));
    no_secrets("collab.peers", &peers.to_string(), &["OwnerTokenOwnerToken01"]);

    // A new board first.
    let docs = s.docs.len();
    ex(&mut s, "team.publish", json!({"team": SERVER, "name": "Ideas", "board": true}));
    assert_eq!(s.docs.len(), docs + 1);
    assert_eq!(s.doc().map(|d| d.name.clone()).ok(), Some("Ideas".to_string()));
    assert_eq!(script.lock().unwrap().published.last().map(|o| o.name.clone()), Some("Ideas".into()));

    // Viewing members put nothing in the team.
    let (mut v, script) = member_of(false);
    v.prefs.teams[0].access = Access::View;
    let e = err(&mut v, "team.publish", json!({"team": SERVER}));
    assert!(e.contains("edit access"), "{e}");
    assert!(script.lock().unwrap().published.is_empty());
}

#[test]
fn team_requests_run_in_the_background_and_answer_later() {
    let (mut s, script) = member_of(false);
    script.lock().unwrap().background = true;
    script.lock().unwrap().files = vec![file("f1", "Hike · Trail map", 20, 0)];
    assert_eq!(s.start_background("team.files", json!({"team": SERVER})).unwrap(), None, "nothing waited for");
    assert!(s.waiting_for("team.files"));
    let (job, req) = script.lock().unwrap().out.pop().unwrap();
    assert!(matches!(&req, NetRequest::Team { req: Some(Admin::TeamProjects), .. }));
    let reply = Link(script.clone()).request(req);
    script.lock().unwrap().answers.push(Event::Net { job, reply: Box::new(reply) });
    s.live_poll();
    let (cmd, done) = s.take_background_done().unwrap();
    assert_eq!((cmd.as_str(), done.unwrap()["files"][0]["file"].clone()), ("team.files", json!("f1")));
    assert!(!s.waiting_for("team.files"));

    // A server older than projects: the command asks again without them, then answers.
    let (mut s, script) = member_of(false);
    let mut sc = script.lock().unwrap();
    (sc.background, sc.older) = (true, true);
    sc.files = vec![file("f1", "Hike · Trail map", 20, 0)];
    drop(sc);
    assert_eq!(s.start_background("team.files", json!({"team": SERVER})).unwrap(), None);
    let mut done = None;
    for _ in 0..3 {
        let Some((job, req)) = script.lock().unwrap().out.pop() else { break };
        let reply = Link(script.clone()).request(req);
        script.lock().unwrap().answers.push(Event::Net { job, reply: Box::new(reply) });
        s.live_poll();
        done = done.or_else(|| s.take_background_done());
    }
    let (_, done) = done.expect("answered");
    let done = done.unwrap();
    assert_eq!((&done["state"], &done["projects"], &done["files"][0]["projectName"]), (&json!("listed"), &Value::Null, &json!("Hike")));
    let asked: Vec<bool> = script.lock().unwrap().asked.iter().map(|(_, r)| matches!(r, Some(Admin::TeamProjects))).collect();
    assert_eq!(asked, [true, false], "with projects first, then as before them");
}

/// A request out under one key answers nothing for the membership a device link put in its place
/// meanwhile: the command asks again with the new key.
#[test]
fn an_answer_to_a_key_a_device_link_replaced_stands_for_nothing() {
    let (mut s, script) = member_of(false);
    script.lock().unwrap().background = true;
    assert_eq!(s.start_background("team.files", json!({"team": SERVER})).unwrap(), None);
    let (job, asked) = script.lock().unwrap().out.pop().unwrap();
    // Meanwhile the operator's device link for Grace takes this device's place in the team.
    script.lock().unwrap().devices.insert(DEVICE_CODE.into(), "m2".into());
    ex(&mut s, "team.join", json!({"link": device_link(SERVER, DEVICE_CODE)}));
    let key = s.prefs.teams[0].key.clone();
    assert_ne!(key, KEY);
    // The old key is refused by the time it is answered.
    script.lock().unwrap().members.retain(|(_, k)| k != KEY);
    let reply = Link(script.clone()).request(asked);
    script.lock().unwrap().answers.push(Event::Net { job, reply: Box::new(reply) });
    s.live_poll();
    assert!(!s.team_now(SERVER).is_some_and(|n| n.removed), "the new membership isn't taken out");
    let again = script.lock().unwrap().out.pop();
    assert!(matches!(&again, Some((_, NetRequest::Team { key: k, .. })) if k.0 == key), "asked again with the new key: {again:?}");
}

/// A device link's membership starts fresh: what the server said to the one it replaced, and a
/// file of that one closing on its removal, take nothing from it.
#[test]
fn a_device_links_membership_starts_fresh_and_the_old_ones_removal_leaves_it_alone() {
    let (mut s, script) = member_of(false);
    let opened = ex(&mut s, "team.open", json!({"team": SERVER, "file": "f1"}));
    script.lock().unwrap().members.retain(|(_, k)| k != KEY);
    assert_eq!(ex(&mut s, "team.files", json!({"team": SERVER}))["removed"], true, "taken out");
    // The operator's device link for Grace takes this device's place.
    script.lock().unwrap().devices.insert(DEVICE_CODE.into(), "m2".into());
    let joined = ex(&mut s, "team.join", json!({"link": device_link(SERVER, DEVICE_CODE)}));
    assert_eq!((&joined["removed"], &joined["problem"]), (&json!(false), &Value::Null), "{joined}");
    // The old membership's file closes on its removal now.
    let mut sc = script.lock().unwrap();
    sc.session = opened["session"].as_u64().unwrap();
    sc.events.push(Event::Status(crate::live::Status::Failed { reason: "The host refused: you were removed from the team".into() }));
    drop(sc);
    s.live_poll();
    assert_eq!(ex(&mut s, "team.list", json!({}))["teams"][0]["removed"], false, "the new membership stays in");
}

#[test]
fn invitation_links_read_back_in_both_forms_and_anything_else_is_refused() {
    let app = invite_link(SERVER, CODE);
    assert!(app.starts_with("figcraft://team?"));
    assert_eq!(parse_invite(&app), Ok((SERVER.into(), CODE.into())));
    assert_eq!(parse_invite(&format!(" \"{app}\" ")), Ok((SERVER.into(), CODE.into())), "quoted, with spaces");
    let web = invite_web_link(WEB, SERVER, CODE);
    assert!(web.starts_with(WEB) && !web[WEB.len()..].contains("://"), "the app link escaped in the fragment: {web}");
    assert_eq!(parse_invite(&web), Ok((SERVER.into(), CODE.into())));
    let escaped = format!("figcraft://team?server=wss%3A%2F%2Fteam.example%2F&invite={CODE}");
    assert_eq!(parse_invite(&escaped), Ok((SERVER.into(), CODE.into())), "an escaped server reads the same");
    for bad in [
        format!("figcraft://join?server={SERVER}&invite={CODE}"),
        format!("https://team.example/?invite={CODE}"),
        format!("figcraft://team?server=https://team.example/&invite={CODE}"),
        format!("figcraft://team?server={SERVER}&invite=short"),
        format!("figcraft://team?server={SERVER}&invite={CODE}%zz"),
        format!("figcraft://team?invite={CODE}"),
        format!("{WEB}#join=x"),
        String::new(),
    ] {
        let e = parse_invite(&bad).unwrap_err();
        assert!(!e.contains(CODE), "the error echoes the code: {e}");
    }
    // A server whose links pin its own certificate: the pin comes along, into every link made for
    // it, and only on wss://.
    let pin = "PinPinPinPinPinPinPinPinPinPinPinPinPinPin0";
    let (pinned, code) = parse_invite(&format!("figcraft://team?server=wss://team.example:443/&cert={pin}&invite={CODE}")).unwrap();
    assert_eq!((pinned.as_str(), code.as_str()), ("wss://team.example:443/?cert=PinPinPinPinPinPinPinPinPinPinPinPinPinPin0", CODE));
    assert_eq!(parse_invite(&invite_link(&pinned, CODE)), Ok((pinned.clone(), CODE.into())));
    for link in [team_link(&pinned, "f1"), member_link(&pinned, "f1", KEY)] {
        assert!(link.contains(&format!("&cert={pin}&")) && !link.contains("/?cert"), "{link}");
    }
    assert!(parse_invite(&format!("figcraft://team?server=ws://team.example:9/&cert={pin}&invite={CODE}")).is_err());
    assert!(parse_invite(&format!("figcraft://team?server={SERVER}&cert=short&invite={CODE}")).is_err());
    // A pin that is there but whose escapes don't read is refused, never dropped.
    assert!(parse_invite(&format!("figcraft://team?server={SERVER}&cert=%ZZ{}&invite={CODE}", &pin[3..])).is_err());
    let kept: Prefs = serde_json::from_value(json!({"teams": [{"server": pinned, "key": KEY, "member": "m1"}]})).unwrap();
    assert_eq!(kept.teams[0].server, pinned, "a record keeps its pin");
    // Team links name a server and a file; other links aren't team links.
    assert_eq!(team_link_parts(&team_link(SERVER, "f1")).map(|(_, f)| f), Some("f1".into()));
    assert!(team_link_parts(&team_link(SERVER, "f1")).is_some_and(|(s, _)| crate::online::same_server(&s, SERVER)));
    assert_eq!(team_link_parts(&format!("figcraft://join?server={SERVER}&file=f1&token={KEY}")), None);
    assert_eq!(team_link_parts(&app), None);
}

/// A member of the team on [`SERVER`] (`admin`: one of its admins) whose server keeps the projects
/// Hike (with Trail map in it) and Archive (empty), with Notes in no project; listed once.
fn with_projects(admin: bool) -> (Session, Arc<Mutex<Script>>) {
    let (mut s, script) = member_of(admin);
    let mut sc = script.lock().unwrap();
    sc.files = vec![file("f1", "Trail map", 20, 0), file("f2", "Notes", 10, 0)];
    sc.projects = vec![project("p1", "Hike"), project("p2", "Archive")];
    sc.placed.insert("f1".into(), "p1".into());
    drop(sc);
    ex(&mut s, "team.files", json!({"team": SERVER}));
    (s, script)
}

/// The project of `file` as `team.files` says it now (the server is asked again).
fn project_now(s: &mut Session, file: &str) -> Value {
    let listed = ex(s, "team.files", json!({"team": SERVER}));
    listed["files"].as_array().unwrap().iter().find(|f| f["file"] == file).map(|f| f["projectName"].clone()).unwrap()
}

#[test]
fn members_make_rename_and_fill_projects_and_admins_remove_them_leaving_their_files_in_no_project() {
    let (mut s, script) = with_projects(true);
    let listed = ex(&mut s, "team.projects", json!({"team": SERVER}));
    let names: Vec<&str> = listed["projects"].as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
    assert_eq!(names, ["Archive", "Hike"], "by name");
    assert_eq!(listed["noProject"], 1);

    // A new project: kept here at once, in name order.
    let made = ex(&mut s, "team.createProject", json!({"team": SERVER, "name": "  Brand  "}));
    assert_eq!((&made["name"], &made["files"]), (&json!("Brand"), &json!(0)), "trimmed, empty");
    let kept: Vec<String> = s.team_now(SERVER).and_then(|n| n.projects.clone()).unwrap().into_iter().map(|p| p.name).collect();
    assert_eq!(kept, ["Archive", "Brand", "Hike"]);
    let e = err(&mut s, "team.createProject", json!({"team": SERVER, "name": "hike"}));
    assert!(e.contains("already"), "names are unique ignoring case: {e}");
    assert!(err(&mut s, "team.createProject", json!({"team": SERVER, "name": " \u{7} "})).contains("`name`"));

    // A file moved into it, then out again.
    let id = made["id"].as_str().unwrap().to_string();
    let moved = ex(&mut s, "team.moveFile", json!({"team": SERVER, "file": "f2", "project": id}));
    assert_eq!(moved["projectName"], "Brand");
    assert_eq!(project_now(&mut s, "f2"), json!("Brand"), "on the server too");
    ex(&mut s, "team.moveFile", json!({"team": SERVER, "file": "f2", "project": null}));
    assert_eq!(project_now(&mut s, "f2"), Value::Null);
    let e = err(&mut s, "team.moveFile", json!({"team": SERVER, "file": "f2"}));
    assert!(e.contains("`project`"), "where it goes must be said, null for none: {e}");
    let e = err(&mut s, "team.moveFile", json!({"team": SERVER, "file": "f2", "project": "nope"}));
    assert!(e.contains("team.projects"), "{e}");

    // Renamed; then the project with a file in it removed: the file stays, in no project.
    ex(&mut s, "team.renameProject", json!({"team": SERVER, "id": "p1", "name": "Hiking"}));
    assert_eq!(project_now(&mut s, "f1"), json!("Hiking"));
    let removed = ex(&mut s, "team.removeProject", json!({"team": SERVER, "id": "p1"}));
    assert_eq!(removed["files"], 1);
    let listed = ex(&mut s, "team.files", json!({"team": SERVER}));
    assert!(listed["files"].as_array().unwrap().iter().any(|f| f["file"] == "f1" && f["project"].is_null()), "{listed}");
    assert!(!script.lock().unwrap().projects.iter().any(|p| p.id == "p1"));

    // A member who isn't an admin removes no project; one who only views makes none.
    let (mut m, script) = with_projects(false);
    assert!(err(&mut m, "team.removeProject", json!({"team": SERVER, "id": "p2"})).contains("admins"));
    assert!(m.team_now(SERVER).and_then(|n| n.project("p2")).is_some(), "still listed here");
    script.lock().unwrap().members[0].0.access = Access::View;
    assert!(err(&mut m, "team.createProject", json!({"team": SERVER, "name": "Mine"})).contains("edit access"));
}

#[test]
fn a_new_file_opens_at_once_and_goes_in_the_team_in_its_project_or_in_none() {
    let (mut s, script) = with_projects(false);
    let docs = s.docs.len();
    let made = ex(&mut s, "team.new", json!({"team": SERVER}));
    assert_eq!(s.docs.len(), docs + 1, "a new tab");
    assert_eq!(made["document"], json!(s.active), "in front");
    assert_eq!((&made["name"], &made["status"], &made["project"]), (&json!("Untitled"), &json!("connecting"), &Value::Null));
    let opts = script.lock().unwrap().published.last().cloned().unwrap();
    assert_eq!((opts.name.as_str(), opts.member.as_ref().map(|k| k.0.as_str()), opts.project.as_deref()), ("Untitled", Some(KEY), None));
    assert_eq!(s.live().member.as_ref().map(|m| m.server.as_str()), Some(SERVER), "this tab syncs as the team's file");

    // A board, in a project.
    let made = ex(&mut s, "team.new", json!({"team": SERVER, "board": true, "project": "p1"}));
    assert_eq!((&made["name"], &made["projectName"]), (&json!("Untitled board"), &json!("Hike")));
    assert_eq!(s.doc().unwrap().kind, figcraft_doc::FileKind::Board);
    assert_eq!(script.lock().unwrap().published.last().and_then(|o| o.project.clone()), Some("p1".into()));
    let published = Published {
        server: SERVER.into(),
        file: "n1".into(),
        name: "Untitled board".into(),
        edit: team_link(SERVER, "n1"),
        view: String::new(),
        owner: None,
        expires: None,
    };
    script.lock().unwrap().events.push(Event::Published(published));
    s.live_poll();
    assert!(s.live().member.as_ref().is_some_and(|m| m.is(SERVER, "n1")), "its team file, once it is there");

    // A project the team doesn't have, or a member who only views: nothing made, nothing left open.
    let (docs, sent) = (s.docs.len(), script.lock().unwrap().published.len());
    assert!(err(&mut s, "team.new", json!({"team": SERVER, "project": "gone"})).contains("team.projects"));
    s.prefs.teams[0].access = Access::View;
    assert!(err(&mut s, "team.new", json!({"team": SERVER, "board": true})).contains("edit access"));
    assert_eq!((s.docs.len(), script.lock().unwrap().published.len()), (docs, sent));
}

/// Confined to automation roots, a new team file goes to a server they allow, and a new file that
/// can't go anywhere leaves no tab behind.
#[test]
fn confined_a_new_team_file_goes_only_to_an_allowed_server_and_leaves_no_tab_when_it_cant() {
    let dir = std::env::temp_dir().join(format!("figcraft-team-new-allow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let roots = |server: &str| {
        Arc::new(crate::file_access::Roots::new(&[], &[dir.to_string_lossy().into_owned()]).unwrap().with_allowed_servers(vec![server.into()]))
    };
    let (allowed, other) = (roots(SERVER), roots(ELSEWHERE));
    let (mut s, script) = member_of(false);
    let docs = s.docs.len();
    for (cmd, p) in [("team.new", json!({"team": SERVER})), ("team.publish", json!({"team": SERVER, "board": true}))] {
        crate::file_access::confined(Some(&other), || assert!(s.execute(cmd, &p).is_err(), "{cmd}"));
        assert_eq!(s.docs.len(), docs, "{cmd} left no tab behind");
    }
    assert!(script.lock().unwrap().published.is_empty());
    crate::file_access::confined(Some(&allowed), || ex(&mut s, "team.new", json!({"team": SERVER})));
    assert_eq!(script.lock().unwrap().published.len(), 1, "an allowed server gets it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project the last listing here doesn't have (made before the team's files were listed, or by
/// another member since) is asked for before it is refused.
#[test]
fn a_project_not_listed_here_yet_is_asked_for_before_it_is_refused() {
    let (mut s, script) = member_of(false);
    script.lock().unwrap().files = vec![file("f1", "Trail map", 20, 0)];
    let made = ex(&mut s, "team.createProject", json!({"team": SERVER, "name": "Hike"}));
    let moved = ex(&mut s, "team.moveFile", json!({"team": SERVER, "file": "f1", "project": made["id"]}));
    assert_eq!(moved["projectName"], "Hike");
    assert_eq!(script.lock().unwrap().placed.get("f1").map(String::as_str), made["id"].as_str());
}

#[test]
fn renaming_a_team_file_renames_it_on_the_server_and_in_the_list() {
    let (mut s, script) = with_projects(false);
    let renamed = ex(&mut s, "team.renameFile", json!({"team": SERVER, "file": "f2", "name": " Meeting notes "}));
    assert_eq!(renamed["name"], "Meeting notes");
    let asked = script.lock().unwrap().asked.last().cloned();
    assert!(matches!(&asked, Some((_, Some(Admin::Rename { file, name }))) if file == "f2" && name == "Meeting notes"), "{asked:?}");
    let listed = s.team_now(SERVER).and_then(|n| n.files.clone()).unwrap();
    assert!(listed.iter().any(|f| f.file == "f2" && f.name == "Meeting notes"), "the list follows");
    assert!(err(&mut s, "team.renameFile", json!({"team": SERVER, "file": "f2", "name": "  "})).contains("`name`"));
    // Bidirectional format characters go, as the server takes them out: the name kept is its own.
    let renamed = ex(&mut s, "team.renameFile", json!({"team": SERVER, "file": "f2", "name": "Notes\u{202E}txt"}));
    assert_eq!(renamed["name"], "Notestxt");
    let made = ex(&mut s, "team.createProject", json!({"team": SERVER, "name": "\u{2067}Brand"}));
    assert_eq!(made["name"], "Brand");
    assert!(err(&mut s, "team.renameFile", json!({"team": SERVER, "file": "../f2", "name": "x"})).contains("`file`"));
}

#[test]
fn a_server_older_than_projects_lists_files_by_name_and_new_files_still_go_in() {
    let (mut s, script) = member_of(false);
    let mut sc = script.lock().unwrap();
    sc.older = true;
    sc.files = vec![file("f1", "Hike · Trail map", 20, 2), file("f2", "Notes", 10, 0)];
    drop(sc);
    let listed = ex(&mut s, "team.files", json!({"team": SERVER}));
    assert_eq!((&listed["state"], &listed["reason"], &listed["projects"]), (&json!("listed"), &Value::Null, &Value::Null));
    let f = &listed["files"][0];
    assert_eq!(
        (&f["project"], &f["projectName"], &f["title"]),
        (&Value::Null, &json!("Hike"), &json!("Trail map")),
        "by the name's part before \" · \""
    );
    // Asked again: as before projects at once.
    let before = script.lock().unwrap().asked.len();
    ex(&mut s, "team.files", json!({"team": SERVER}));
    assert!(matches!(&script.lock().unwrap().asked[before..], [(_, Some(Admin::Team))]));

    let e = err(&mut s, "team.projects", json!({"team": SERVER}));
    assert!(e.contains("keeps no projects"), "{e}");
    let e = err(&mut s, "team.createProject", json!({"team": SERVER, "name": "Hike"}));
    assert!(e.contains("keeps no projects"), "{e}");
    assert_eq!(ex(&mut s, "team.list", json!({}))["teams"][0]["problem"], Value::Null, "the team itself is fine");
    let e = err(&mut s, "team.new", json!({"team": SERVER, "project": "p1"}));
    assert!(e.contains("keeps no projects"), "{e}");
    // New files still go in the team, in no project.
    ex(&mut s, "team.new", json!({"team": SERVER, "board": true}));
    assert_eq!(script.lock().unwrap().published.last().map(|o| o.project.clone()), Some(None));
}

#[test]
fn a_device_link_signs_another_device_in_as_the_same_member_with_no_name_asked() {
    let (mut s, script) = member_of(false);
    let made = ex(&mut s, "team.linkDevice", json!({"team": SERVER}));
    let asked = script.lock().unwrap().asked.last().cloned().unwrap();
    assert!(matches!(asked.1, Some(Admin::LinkDevice { member: None, expires: None })), "yourself, for the server's 7 days: {asked:?}");
    assert_eq!((&made["member"], &made["name"], &made["you"]), (&json!("m1"), &json!("Ada"), &json!(true)));
    assert!(made["expires"].as_u64().is_some());
    let link = made["link"].as_str().unwrap();
    assert_eq!(link, device_link(SERVER, DEVICE_CODE));
    let read = parse_invitation(link).unwrap();
    assert!(read.device && read.server == SERVER && read.code == DEVICE_CODE);
    let web = made["web"].as_str().unwrap();
    assert!(web.starts_with(WEB) && parse_invitation(web).is_ok_and(|i| i.device), "the browser's link is a device link too: {web}");
    // A plain invitation isn't one.
    assert!(!parse_invitation(&invite_link(SERVER, CODE)).unwrap().device);
    assert!(!format!("{read:?}").contains(DEVICE_CODE), "the code stays out of debug output");

    // The other computer: no name asked or sent; the same member, with one more key.
    let mut other = session_on(&script);
    let joined = ex(&mut other, "team.join", json!({"link": device_web_link(WEB, SERVER, DEVICE_CODE)}));
    assert_eq!(script.lock().unwrap().redeemed.last().map(|r| r.2.as_str()), Some(""), "no name sent");
    assert_eq!((&joined["member"], &joined["me"], &joined["access"], &joined["device"]), (&json!("m1"), &json!("Ada"), &json!("edit"), &json!(true)));
    assert_eq!(other.message.as_deref(), Some("This device is in Studio now, as Ada"));
    let sc = script.lock().unwrap();
    assert_eq!(sc.keys("m1"), 2, "one member, two keys");
    drop(sc);
    let listed = ex(&mut other, "team.members", json!({"team": SERVER}));
    let named: Vec<&str> = listed["members"].as_array().unwrap().iter().filter_map(|m| m["name"].as_str()).collect();
    assert_eq!(named, ["Ada", "Grace"], "the team shows Ada once");
    no_secrets("team.join", &joined.to_string(), &[&other.prefs.teams[0].key]);
    // A computer in the team already (as Grace): the link's membership takes the place of the one
    // it had, so the team still shows once there.
    let mut shared = session_on(&script);
    let grace = json!({"teams": [{"server": SERVER, "key": "OtherKeyOtherKeyOther2", "team": "Studio", "member": "m2", "name": "Grace"}]});
    shared.prefs = serde_json::from_value(grace).unwrap();
    ex(&mut s, "team.linkDevice", json!({"team": SERVER}));
    ex(&mut shared, "team.join", json!({"link": device_link(SERVER, DEVICE_CODE)}));
    let [t] = shared.prefs.teams.as_slice() else { panic!("{} memberships", shared.prefs.teams.len()) };
    assert_eq!((t.member.as_str(), t.name.as_str()), ("m1", "Ada"));
    assert_ne!(t.key, "OtherKeyOtherKeyOther2");
    // A plain invitation there is still refused: one membership per server.
    let e = err(&mut shared, "team.join", json!({"link": invite_link(SERVER, CODE), "name": "Bo"}));
    assert!(e.contains("already") && e.contains("team.leave"), "{e}");
}

/// A device link signs whoever opens it in as its member: the app asks only for your own, an
/// admin's too (the server's operator makes one for someone else).
#[test]
fn a_device_link_is_only_for_yourself_and_says_for_how_long() {
    let (mut s, script) = member_of(true);
    ex(&mut s, "team.members", json!({"team": SERVER}));
    let before = crate::cmd::comment::now_secs();
    let made = ex(&mut s, "team.linkDevice", json!({"team": SERVER, "days": 3}));
    let asked = script.lock().unwrap().asked.last().cloned().unwrap();
    let Some(Admin::LinkDevice { member: None, expires: Some(expires) }) = asked.1 else { panic!("asked {asked:?}") };
    assert!(expires > before + 2 * 86_400 && expires <= crate::cmd::comment::now_secs() + 3 * 86_400, "three days from now");
    assert_eq!((&made["member"], &made["name"], &made["you"]), (&json!("m1"), &json!("Ada"), &json!(true)));
    // Naming a member, even yourself, is refused before anything is asked.
    let asked = script.lock().unwrap().asked.len();
    for bad in [json!({"days": 0}), json!({"days": 31}), json!({"member": "m2"}), json!({"member": "m1"})] {
        let mut p = json!({"team": SERVER});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let e = err(&mut s, "team.linkDevice", p);
        assert!(e.contains("`days`") || e.contains("unknown parameter `member`"), "{e}");
    }
    assert_eq!(script.lock().unwrap().asked.len(), asked);
    // A new one takes the place of the one before: the invitations kept here show only it.
    ex(&mut s, "team.invites", json!({"team": SERVER}));
    let again = ex(&mut s, "team.linkDevice", json!({"team": SERVER}));
    let kept: Vec<String> = s.team_now(SERVER).and_then(|n| n.invites.clone()).unwrap().into_iter().map(|i| i.id).collect();
    assert_eq!(kept, [again["id"].as_str().unwrap().to_string()]);

    // A server older than device links: it says so, and the team is fine.
    let (mut o, script) = member_of(false);
    script.lock().unwrap().older = true;
    let e = err(&mut o, "team.linkDevice", json!({"team": SERVER}));
    assert!(e.contains("can't link another device"), "{e}");
    assert_eq!(ex(&mut o, "team.list", json!({}))["teams"][0]["problem"], Value::Null);
    // One that reads it but keeps no devices: the same, not "the server key".
    let (mut o, script) = member_of(false);
    script.lock().unwrap().no_devices = true;
    let e = err(&mut o, "team.linkDevice", json!({"team": SERVER}));
    assert!(e.contains("can't link another device") && !e.contains("server key"), "{e}");
}

#[test]
fn a_role_is_one_choice_that_sets_access_and_admin_together() {
    let (mut s, script) = member_of(true);
    let listed = ex(&mut s, "team.members", json!({"team": SERVER}));
    let roles: Vec<&str> = listed["members"].as_array().unwrap().iter().filter_map(|m| m["role"].as_str()).collect();
    assert_eq!(roles, ["admin", "view"]);
    let grace = |script: &Arc<Mutex<Script>>| script.lock().unwrap().me_by_id("m2").map(|m| (m.access, m.admin)).unwrap();
    let set = ex(&mut s, "team.setRole", json!({"team": SERVER, "id": "m2", "role": "admin"}));
    assert_eq!((&set["access"], &set["admin"]), (&json!("edit"), &json!(true)), "an admin edits");
    assert_eq!(grace(&script), (Access::Edit, true));
    ex(&mut s, "team.setRole", json!({"team": SERVER, "id": "m2", "role": "comment"}));
    assert_eq!(grace(&script), (Access::Comment, false), "no longer an admin");
    let kept = s.team_now(SERVER).and_then(|n| n.members.as_ref()).and_then(|l| l.iter().find(|m| m.id == "m2")).map(|m| (m.access, m.admin));
    assert_eq!(kept, Some((Access::Comment, false)), "the list follows");
    let e = err(&mut s, "team.setRole", json!({"team": SERVER, "id": "m2", "role": "owner"}));
    assert!(e.contains("`role`"), "{e}");
    // Your own: kept with the preferences too.
    s.live.unsaved = false;
    ex(&mut s, "team.setRole", json!({"team": SERVER, "id": "m1", "role": "edit"}));
    assert!(!s.prefs.teams[0].admin && s.live.unsaved);
}

/// [`with_projects`], with Lodges (in Hike) archived, Sketch (in no project) private to you, and
/// Plans private to Grace.
fn with_private_and_archived(admin: bool) -> (Session, Arc<Mutex<Script>>) {
    let (mut s, script) = with_projects(admin);
    let mut sc = script.lock().unwrap();
    sc.files.extend([file("f3", "Lodges", 15, 0), file("f4", "Sketch", 5, 0), file("f5", "Plans", 3, 0)]);
    sc.placed.insert("f3".into(), "p1".into());
    sc.archived.insert("f3".into());
    sc.private.insert("f4".into(), "m1".into());
    sc.private.insert("f5".into(), "m2".into());
    drop(sc);
    ex(&mut s, "team.files", json!({"team": SERVER}));
    (s, script)
}

/// File `file` as `team.files` lists it now (the server is asked again), if it does.
fn listed(s: &mut Session, file: &str) -> Option<Value> {
    let listed = ex(s, "team.files", json!({"team": SERVER}));
    listed["files"].as_array().unwrap().iter().find(|f| f["file"] == file).cloned()
}

#[test]
fn a_teams_files_say_whom_they_are_private_to_and_archived_ones_leave_the_rows() {
    let (mut s, _) = with_private_and_archived(false);
    let sketch = listed(&mut s, "f4").expect("your private file is listed");
    assert_eq!((&sketch["privateTo"], &sketch["privateToName"], &sketch["mine"]), (&json!("m1"), &json!("Ada"), &json!(true)));
    assert!(listed(&mut s, "f5").is_none(), "another member's private file is never listed");
    let notes = listed(&mut s, "f2").unwrap();
    assert_eq!((&notes["privateTo"], &notes["mine"], &notes["archived"]), (&Value::Null, &json!(false), &json!(false)));
    let lodges = listed(&mut s, "f3").unwrap();
    assert_eq!((&lodges["archived"], &lodges["projectName"]), (&json!(true), &json!("Hike")), "listed, archived, still in its project");
    // The rows leave it out: Hike counts one file in its row and one archived.
    let projects = ex(&mut s, "team.projects", json!({"team": SERVER}));
    let hike = projects["projects"].as_array().unwrap().iter().find(|p| p["id"] == "p1").cloned().unwrap();
    assert_eq!((&hike["files"], &hike["archived"]), (&json!(1), &json!(1)));
    let now = s.team_now(SERVER).unwrap();
    let rows: Vec<&str> = now.current().map(|f| f.file.as_str()).collect();
    let archive: Vec<&str> = now.archive().map(|f| f.file.as_str()).collect();
    assert!(!rows.contains(&"f3") && archive == ["f3"], "rows {rows:?}, archive {archive:?}");
    assert!(now.loose().all(|f| f.file != "f3"));
    assert_eq!(projects["noProject"], 2, "Notes and Sketch");
}

#[test]
fn a_file_made_private_is_yours_alone_until_you_share_it_with_the_team_again() {
    let (mut s, script) = with_private_and_archived(false);
    let made = ex(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "f2", "private": true}));
    assert!(matches!(script.lock().unwrap().asked.last(), Some((_, Some(Admin::SetPrivate { file, member: Some(m) }))) if file == "f2" && m == "m1"));
    assert_eq!((&made["mine"], &made["listed"], &made["privateToName"]), (&json!(true), &json!(true), &json!("Ada")));
    assert_eq!(s.team_now(SERVER).and_then(|n| n.private_to("f2")), Some("m1"), "kept here at once");
    assert_eq!(listed(&mut s, "f2").unwrap()["mine"], true, "and on the server");
    // Shared again.
    ex(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "f2", "private": false}));
    assert!(matches!(script.lock().unwrap().asked.last(), Some((_, Some(Admin::SetPrivate { member: None, .. })))));
    assert_eq!(s.team_now(SERVER).and_then(|n| n.private_to("f2")), None);
    assert_eq!(listed(&mut s, "f2").unwrap()["privateTo"], Value::Null);
    // Private to someone else is for admins: the server's refusal, and nothing changes here.
    let e = err(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "f2", "private": true, "member": "m2"}));
    assert!(e.starts_with("couldn't make the file private") && e.contains("admins only"), "{e}");
    assert!(listed(&mut s, "f2").is_some());
    // Someone who only views makes nothing private, but gives their own private file back.
    script.lock().unwrap().members[0].0.access = Access::View;
    let e = err(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "f2", "private": true}));
    assert!(e.contains("edit access"), "{e}");
    ex(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "f4", "private": false}));
    assert_eq!(listed(&mut s, "f4").unwrap()["privateTo"], Value::Null);
    script.lock().unwrap().members[0].0.access = Access::Edit;
    for bad in [
        json!({"file": "f2"}),
        json!({"file": "f2", "private": "yes"}),
        json!({"file": "f2", "private": false, "member": "m2"}),
        json!({"file": "f2", "private": true, "member": "../m2"}),
        json!({"file": "../f2", "private": true}),
    ] {
        let mut p = json!({"team": SERVER});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let e = err(&mut s, "team.setPrivate", p);
        assert!(e.contains("`private`") || e.contains("`member`") || e.contains("`file`"), "{e}");
    }

    // An admin makes it private to Grace: it leaves this list at once, as it does the server's.
    let (mut a, script) = with_private_and_archived(true);
    ex(&mut a, "team.members", json!({"team": SERVER}));
    let made = ex(&mut a, "team.setPrivate", json!({"team": SERVER, "file": "f1", "private": true, "member": "m2"}));
    assert_eq!((&made["mine"], &made["listed"], &made["privateToName"]), (&json!(false), &json!(false), &json!("Grace")));
    assert_eq!(script.lock().unwrap().private.get("f1").map(String::as_str), Some("m2"));
    assert!(a.team_now(SERVER).is_some_and(|n| n.files.as_ref().is_some_and(|l| l.iter().all(|f| f.file != "f1"))));
    assert!(listed(&mut a, "f1").is_none());
}

#[test]
fn archiving_takes_a_file_out_of_the_rows_and_restoring_brings_it_back() {
    let (mut s, script) = with_private_and_archived(false);
    let done = ex(&mut s, "team.setArchived", json!({"team": SERVER, "file": "f1", "archived": true}));
    assert_eq!(done["archived"], true);
    assert!(matches!(script.lock().unwrap().asked.last(), Some((_, Some(Admin::SetArchived { file, archived: true }))) if file == "f1"));
    let now = s.team_now(SERVER).unwrap();
    assert!(now.is_archived("f1") && now.current().all(|f| f.file != "f1"), "out of the rows at once");
    assert_eq!(listed(&mut s, "f1").unwrap()["archived"], true, "and on the server");
    ex(&mut s, "team.setArchived", json!({"team": SERVER, "file": "f1", "archived": false}));
    assert!(s.team_now(SERVER).is_some_and(|n| n.current().any(|f| f.file == "f1")), "back in its row");
    assert_eq!(listed(&mut s, "f1").unwrap()["archived"], false);
    assert!(err(&mut s, "team.setArchived", json!({"team": SERVER, "file": "f1"})).contains("`archived`"));
    // Someone who only views: the server's refusal.
    script.lock().unwrap().members[0].0.access = Access::View;
    assert!(err(&mut s, "team.setArchived", json!({"team": SERVER, "file": "f1", "archived": true})).contains("edit access"));
    assert!(!s.team_now(SERVER).unwrap().is_archived("f1"));
}

#[test]
fn a_new_private_file_is_made_private_to_you_once_it_is_on_the_server() {
    let (mut s, script) = with_projects(false);
    let made = ex(&mut s, "team.new", json!({"team": SERVER, "private": true, "project": "p1"}));
    assert_eq!(made["private"], true);
    let asked_private = |script: &Arc<Mutex<Script>>| {
        script
            .lock()
            .unwrap()
            .asked
            .iter()
            .filter_map(|(_, r)| if let Some(Admin::SetPrivate { file, member }) = r { Some((file.clone(), member.clone())) } else { None })
            .collect::<Vec<_>>()
    };
    assert!(asked_private(&script).is_empty(), "it has no id before it is there");
    let published = Published {
        server: SERVER.into(),
        file: "n1".into(),
        name: "Untitled".into(),
        edit: team_link(SERVER, "n1"),
        view: String::new(),
        owner: None,
        expires: None,
    };
    script.lock().unwrap().events.push(Event::Published(published.clone()));
    s.live_poll();
    assert_eq!(asked_private(&script), [("n1".to_string(), Some("m1".to_string()))]);
    assert_eq!(script.lock().unwrap().private.get("n1").map(String::as_str), Some("m1"));
    // Once: another word about it asks nothing more; a plain new file is the team's.
    script.lock().unwrap().events.push(Event::Published(published));
    s.live_poll();
    ex(&mut s, "team.new", json!({"team": SERVER}));
    let published = Published {
        server: SERVER.into(),
        file: "n2".into(),
        name: "Untitled".into(),
        edit: team_link(SERVER, "n2"),
        view: String::new(),
        owner: None,
        expires: None,
    };
    script.lock().unwrap().events.push(Event::Published(published));
    s.live_poll();
    assert_eq!(asked_private(&script).len(), 1);
    assert!(err(&mut s, "team.new", json!({"team": SERVER, "private": "yes"})).contains("`private`"));
}

/// A team file private to someone tells its team libraries nothing: the usage report and the
/// insertion and detach counts go with the file's name, which everyone who opens the library's
/// usage sees. Shared with the whole team, it tells them as any file does.
#[test]
fn a_private_team_file_tells_its_team_libraries_nothing() {
    const KIT: &str = "figcraft://join?host=team.example:443&file=kit&token=KitViewTokenKitView01";
    let (mut s, script) = with_projects(false);
    ex(&mut s, "team.new", json!({"team": SERVER, "private": true}));
    // The new file uses a team library checked here, and placed and detached its components.
    let libraries = s.doc_mut().unwrap().libraries_mut();
    libraries.enabled.push(LibraryLink { id: "kit".into(), name: "Kit".into(), path: KIT.into(), version: 1, ..Default::default() });
    libraries.inserted.push(DetachCount { library: "kit".into(), key: NodeId(7), count: 3 });
    libraries.detached.push(DetachCount { library: "kit".into(), key: NodeId(7), count: 1 });
    s.allow_library(KIT);
    let name = s.doc().unwrap().name.clone();
    // What the Assets panel's checks and a library's notice of a new version send now.
    let sent = |s: &mut Session| {
        script.lock().unwrap().libraries.clear();
        s.refresh_server_libraries();
        let session = s.live().id;
        s.library_published(session, "kit", 9);
        let sent: Vec<LibraryReq> = script.lock().unwrap().libraries.drain(..).map(|(_, r)| r).collect();
        assert!(sent.iter().filter(|r| matches!(r, LibraryReq::Fetch { .. })).count() == 2, "{sent:?}");
        sent
    };
    let tells_nothing = |sent: &[LibraryReq]| sent.iter().all(|r| matches!(r, LibraryReq::Fetch { usage: None, .. }));
    // On its way to the server, to be private: nothing.
    assert!(tells_nothing(&sent(&mut s)));
    // On the server and private to you (as the team's list says): nothing.
    let published = Published {
        server: SERVER.into(),
        file: "n1".into(),
        name: name.clone(),
        edit: team_link(SERVER, "n1"),
        view: String::new(),
        owner: None,
        expires: None,
    };
    script.lock().unwrap().events.push(Event::Published(published));
    s.live_poll();
    script.lock().unwrap().files.push(file("n1", &name, 30, 1));
    assert_eq!(listed(&mut s, "n1").map(|f| f["mine"].clone()), Some(json!(true)));
    assert!(tells_nothing(&sent(&mut s)));
    // The whole team's again: its usage, insertions and detachments, under its name.
    ex(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "n1", "private": false}));
    let told = sent(&mut s);
    let usage = told.iter().filter_map(|r| if let LibraryReq::Fetch { usage: Some(u), .. } = r { Some(u.file.as_str()) } else { None });
    assert_eq!(usage.collect::<Vec<_>>(), [name.as_str(), name.as_str()]);
    assert!(told.iter().any(|r| matches!(r, LibraryReq::ReportInserted(d) if d.file == name)), "{told:?}");
    assert!(told.iter().any(|r| matches!(r, LibraryReq::ReportDetached(d) if d.file == name)), "{told:?}");
    // Private again, then left: the copy that stays open here still tells them nothing.
    ex(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "n1", "private": true}));
    ex(&mut s, "collab.leave", json!({}));
    assert!(s.live().member.is_none(), "no session now");
    script.lock().unwrap().libraries.clear();
    s.refresh_server_libraries();
    let left: Vec<LibraryReq> = script.lock().unwrap().libraries.drain(..).map(|(_, r)| r).collect();
    assert!(!left.is_empty() && tells_nothing(&left), "{left:?}");
}

/// A fetch a library's notice asked for that waits for an earlier check goes without the file's
/// usage once the file became private meanwhile.
#[test]
fn a_waiting_library_notice_tells_nothing_once_its_file_is_private() {
    const KIT: &str = "figcraft://join?host=team.example:443&file=kit&token=KitViewTokenKitView01";
    let (mut s, script) = with_projects(false);
    ex(&mut s, "team.new", json!({"team": SERVER}));
    let libraries = s.doc_mut().unwrap().libraries_mut();
    libraries.enabled.push(LibraryLink { id: "kit".into(), name: "Kit".into(), path: KIT.into(), version: 1, ..Default::default() });
    s.allow_library(KIT);
    let name = s.doc().unwrap().name.clone();
    let published = Published {
        server: SERVER.into(),
        file: "n1".into(),
        name: name.clone(),
        edit: team_link(SERVER, "n1"),
        view: String::new(),
        owner: None,
        expires: None,
    };
    script.lock().unwrap().events.push(Event::Published(published));
    s.live_poll();
    script.lock().unwrap().files.push(file("n1", &name, 30, 1));
    assert_eq!(listed(&mut s, "n1").map(|f| f["privateTo"].clone()), Some(Value::Null), "the whole team's");
    // A notice of a new version waits for an earlier check still out, while the file is made
    // private.
    script.lock().unwrap().library_busy = true;
    let session = s.live().id;
    s.library_published(session, "kit", 9);
    ex(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "n1", "private": true}));
    script.lock().unwrap().library_busy = false;
    s.library_notices_due();
    let sent: Vec<LibraryReq> = script.lock().unwrap().libraries.drain(..).map(|(_, r)| r).collect();
    assert!(matches!(sent.as_slice(), [LibraryReq::Fetch { usage: None, .. }]), "{sent:?}");
}

#[test]
fn an_open_file_made_private_to_someone_else_closes_with_the_servers_reason() {
    let (mut s, script) = with_projects(false);
    let opened = ex(&mut s, "team.open", json!({"team": SERVER, "file": "f1"}));
    let refused = crate::live::Status::Failed { reason: "The host refused: this file was made private".into() };
    let mut sc = script.lock().unwrap();
    sc.session = opened["session"].as_u64().unwrap();
    sc.events.push(Event::Status(refused));
    drop(sc);
    s.live_poll();
    let id = opened["session"].as_u64().unwrap();
    let status = s.live.get(id).map(|l| l.status.clone());
    assert!(matches!(&status, Some(crate::live::Status::Failed { reason }) if reason.contains("made private")), "{status:?}");
    assert!(s.message.as_deref().is_some_and(|m| m.contains("made private")), "said: {:?}", s.message);
    let now = s.team_now(SERVER).unwrap();
    assert!(now.files.as_ref().is_some_and(|l| l.iter().all(|f| f.file != "f1")), "off the team's list here");
    assert!(!now.removed, "you are still in the team");
}

#[test]
fn a_server_older_than_private_files_says_so_and_the_team_is_fine() {
    let (mut s, script) = member_of(false);
    script.lock().unwrap().older = true;
    let e = err(&mut s, "team.setPrivate", json!({"team": SERVER, "file": "f1", "private": true}));
    assert!(e.contains("keeps no private or archived files"), "{e}");
    let e = err(&mut s, "team.setArchived", json!({"team": SERVER, "file": "f1", "archived": true}));
    assert!(e.contains("keeps no private or archived files"), "{e}");
    assert_eq!(ex(&mut s, "team.list", json!({}))["teams"][0]["problem"], Value::Null);
    // One that reads them but keeps neither: its words.
    let (mut s, script) = member_of(false);
    script.lock().unwrap().no_privacy = true;
    let e = err(&mut s, "team.setArchived", json!({"team": SERVER, "file": "f1", "archived": true}));
    assert!(e.contains("keeps no private or archived files"), "{e}");
}
