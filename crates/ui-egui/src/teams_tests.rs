//! Home ▸ Teams in the window, against scripted team servers (Studio keeps projects, Lab is older
//! than them): the sidebar lists each team with its projects (each team asked once, in the
//! background), No project only while some files are in none, New project… and Join a team…, in a
//! list that scrolls when they don't fit; a team's page narrows to a project, searches, and opens a
//! card's file with the member's key; New design file and New board open a new file at once, in the
//! project whose page shows; New project… asks only a name and shows the new, empty project; a
//! card's menu moves its file to another project and renames it; a project is renamed and, asked
//! first, removed; renaming an open team file renames it on the server; a server older than
//! projects groups by name and offers no project actions; the Members page says who is in the team
//! and what each may do: one click makes and copies an invitation link (the browser's) with the
//! default role, Change… sets its limits, a link made while the form changed isn't shown as the
//! form's, open invitations are revoked (a link shown goes with its invitation), a role dropdown
//! changes a member (the last admin's is locked; lowering your own asks first; removing someone
//! asks first), a search shows for many people, and Use on another device… shows a link to copy;
//! anyone but the last admin leaves; the Join a team dialog, opened from a browser invitation,
//! joins and shows the team, asks no name for a device link, and closed while it joins still keeps
//! the team; renaming an open team file names it as the server does; and the Share popover of a
//! team file copies its link, never the key, and says whom it is for only when the team's list
//! does. A private file's card has a lock and its menu shares it again (another's makes it
//! private); Archive takes a file out of the rows into the team's Archive, whose Restore brings it
//! back.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use egui::accesskit::{Node, Role as A11yRole};
use egui::{Event, Key, PointerButton, Pos2, Shape};
use figcraft_engine::figcraft_collab::message::{
    Access, Admin, AdminReply, ClientMsg, FileInfo, InviteInfo, MemberInfo, Membership, ProjectFile, ProjectInfo, TeamFile, TeamInfo,
};
use figcraft_engine::live::{
    Event as LiveEvent, HostOptions, LiveLink, NetReply, NetRequest, Presence, PublishOptions, Published, Role, SessionInfo,
};
use figcraft_engine::team::{device_web_link, invite_web_link, member_link, parse_invitation, parse_invite};
use serde_json::json;

use crate::live_tests::{Harness, has_text, text_center, texts};

const STUDIO: &str = "wss://studio.example/";
const LAB: &str = "wss://lab.example/";
const WEB: &str = "https://studio.example/app/";
const KEY: &str = "MemberKeyMemberKey0001";
const LAB_KEY: &str = "LabKeyLabKeyLabKey0001";
const CODE: &str = "InviteCodeInviteCode01";
const DEVICE_CODE: &str = "DeviceCodeDeviceCode01";

/// What the scripted servers keep and were asked.
#[derive(Default)]
struct Script {
    /// Each server's files.
    files: Vec<(String, Vec<TeamFile>)>,
    /// Studio's projects and the project of each of its files in one (Lab keeps none).
    projects: Vec<ProjectInfo>,
    placed: BTreeMap<String, String>,
    /// Studio's private files (whom each is private to) and archived files.
    private: BTreeMap<String, String>,
    archived: BTreeSet<String>,
    /// Files put in the team.
    published: Vec<PublishOptions>,
    invites: Vec<InviteInfo>,
    /// Studio's members (you are `m1`).
    members: Vec<MemberInfo>,
    /// Member requests: the server and what was asked.
    asked: Vec<(String, Option<Admin>)>,
    redeemed: Vec<(String, String, String)>,
    joined: Vec<String>,
    copied: Vec<String>,
    answers: Vec<LiveEvent>,
    /// Hold background answers here until the test lets them go.
    hold: bool,
    held: Vec<LiveEvent>,
    events: Vec<LiveEvent>,
    session: u64,
}

type Shared = Arc<Mutex<Script>>;

struct Link(Shared);

fn me(admin: bool) -> MemberInfo {
    MemberInfo { id: "m1".into(), name: "Ada".into(), access: Access::Edit, admin, joined: 1_790_000_000, online: true }
}

fn person(id: &str, name: &str, access: Access, admin: bool) -> MemberInfo {
    MemberInfo { id: id.into(), name: name.into(), access, admin, joined: 1_790_000_000, online: false }
}

fn team_of(server: &str) -> TeamInfo {
    let (name, web, admin) = if server == STUDIO { ("Studio", WEB, true) } else { ("Lab", "", false) };
    TeamInfo { name: name.into(), web: web.into(), me: me(admin) }
}

/// A request about a team's projects.
fn about_projects(r: &Admin) -> bool {
    matches!(
        r,
        Admin::TeamProjects | Admin::CreateProject { .. } | Admin::RenameProject { .. } | Admin::RemoveProject { .. } | Admin::MoveFile { .. }
    )
}

impl Script {
    /// Who you are on `server` now (on Studio, as its member list says).
    fn team_info(&self, server: &str) -> TeamInfo {
        let mut info = team_of(server);
        if server == STUDIO
            && let Some(m) = self.members.iter().find(|m| m.id == "m1")
        {
            info.me = m.clone();
        }
        info
    }

    fn files_of(&self, server: &str) -> Vec<TeamFile> {
        self.files.iter().find(|(s, _)| s == server).map(|(_, f)| f.clone()).unwrap_or_default()
    }

    fn answer(&mut self, server: &str, req: Admin) -> AdminReply {
        match req {
            Admin::Team => AdminReply::Team { web: team_of(server).web, files: self.files_of(server) },
            // Someone else's private files are never listed (you are m1).
            Admin::TeamProjects => AdminReply::TeamProjects {
                web: team_of(server).web,
                files: self
                    .files_of(server)
                    .into_iter()
                    .filter(|f| self.private.get(&f.file.id).is_none_or(|m| m == "m1"))
                    .map(|f| ProjectFile {
                        private_to: self.private.get(&f.file.id).cloned(),
                        archived: self.archived.contains(&f.file.id),
                        project: self.placed.get(&f.file.id).cloned(),
                        team: f,
                    })
                    .collect(),
                projects: self.projects.clone(),
            },
            Admin::SetPrivate { file, member } => {
                match member {
                    Some(m) => self.private.insert(file, m),
                    None => self.private.remove(&file),
                };
                AdminReply::Done
            }
            Admin::SetArchived { file, archived } => {
                if archived {
                    self.archived.insert(file);
                } else {
                    self.archived.remove(&file);
                }
                AdminReply::Done
            }
            Admin::CreateProject { name } if self.projects.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) => {
                AdminReply::Failed { reason: format!("the team already has a project named {name}: choose another name") }
            }
            Admin::CreateProject { name } => {
                let made = ProjectInfo { id: format!("p{}", self.projects.len() + 1), name, created: 1 };
                self.projects.push(made.clone());
                self.projects.sort_by_key(|p| p.name.to_lowercase());
                AdminReply::Project(made)
            }
            Admin::RenameProject { id, name } => {
                self.projects.iter_mut().filter(|p| p.id == id).for_each(|p| p.name.clone_from(&name));
                AdminReply::Done
            }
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
                for (_, list) in &mut self.files {
                    list.iter_mut().filter(|f| f.file.id == file).for_each(|f| f.file.name.clone_from(&name));
                }
                AdminReply::Done
            }
            Admin::Members if server == STUDIO => AdminReply::Members(self.members.clone()),
            Admin::Members => AdminReply::Members(vec![team_of(server).me, person("m2", "Grace", Access::View, false)]),
            Admin::SetMember { id, access, admin } => {
                self.members.iter_mut().filter(|m| m.id == id).for_each(|m| (m.access, m.admin) = (access, admin));
                AdminReply::Done
            }
            // The last admin stays, as the server keeps it (its words).
            Admin::RemoveMember { id }
                if self.members.iter().all(|m| !m.admin || m.id == id) && self.members.iter().any(|m| m.admin && m.id == id) =>
            {
                AdminReply::Failed { reason: "the team's last admin can't leave or stop being an admin: make someone else an admin first".into() }
            }
            Admin::RemoveMember { id } => {
                self.members.retain(|m| m.id != id);
                AdminReply::Done
            }
            // Only for yourself, as the server says it.
            Admin::LinkDevice { member: Some(_), .. } => {
                AdminReply::Failed { reason: "only the server's operator may make a device link for someone else".into() }
            }
            Admin::LinkDevice { member: None, expires } => {
                let whose = "m1".to_string();
                let Some(m) = self.members.iter().find(|m| m.id == whose).cloned() else {
                    return AdminReply::Failed { reason: "the team has no member with that id".into() };
                };
                let made = InviteInfo {
                    id: format!("d{}", self.invites.len() + 1),
                    code: DEVICE_CODE.into(),
                    access: m.access,
                    admin: m.admin,
                    label: format!("Another device for {}", m.name),
                    uses: 0,
                    max_uses: 1,
                    expires: expires.or(Some(1_790_604_800)),
                    created: 1,
                };
                self.invites.push(made.clone());
                AdminReply::Invited(made)
            }
            Admin::Invite { access, admin, label, max_uses, expires } => {
                let id = format!("i{}", self.invites.len() + 1);
                let made = InviteInfo { id, code: CODE.into(), access, admin, label, uses: 0, max_uses, expires, created: 1 };
                self.invites.push(made.clone());
                AdminReply::Invited(made)
            }
            Admin::Invites => AdminReply::Invites(self.invites.iter().map(|i| InviteInfo { code: String::new(), ..i.clone() }).collect()),
            Admin::RevokeInvite { id } => {
                self.invites.retain(|i| i.id != id);
                AdminReply::Done
            }
            _ => AdminReply::Done,
        }
    }
}

impl LiveLink for Link {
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
    fn team(&mut self, server: &str, _: &str, req: Option<Admin>) -> Result<(TeamInfo, Option<AdminReply>), String> {
        let mut s = self.0.lock().unwrap();
        s.asked.push((server.into(), req.clone()));
        // Lab's server is older than projects: it can't read a request about them.
        if server == LAB && req.as_ref().is_some_and(about_projects) {
            return Err("the server refused: that message couldn't be read".into());
        }
        let reply = req.map(|r| s.answer(server, r));
        Ok((s.team_info(server), reply))
    }
    fn redeem(&mut self, server: &str, code: &str, name: &str) -> Result<Membership, String> {
        self.0.lock().unwrap().redeemed.push((server.into(), code.into(), name.into()));
        if name == "Grace" {
            return Err(format!("the server refused: someone in the team already goes by {name}: choose another name"));
        }
        // A device link: the member it was made for, whatever the name.
        if code == DEVICE_CODE {
            return Ok(Membership { key: format!("{KEY}d"), team: team_of(server) });
        }
        Ok(Membership { key: KEY.into(), team: team_of(server) })
    }
    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        // Answered at the next poll, as the network would.
        let reply: NetReply = self.request(req);
        let mut s = self.0.lock().unwrap();
        let answer = LiveEvent::Net { job, reply: Box::new(reply) };
        if s.hold {
            s.held.push(answer)
        } else {
            s.answers.push(answer)
        }
        true
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, LiveEvent)> {
        let mut s = self.0.lock().unwrap();
        let session = s.session;
        let answers: Vec<(u64, LiveEvent)> = std::mem::take(&mut s.answers).into_iter().map(|e| (0, e)).collect();
        answers.into_iter().chain(std::mem::take(&mut s.events).into_iter().map(|e| (session, e))).collect()
    }
}

/// The clipboard, kept where the test can read it.
struct Clipboard(Shared);

impl crate::Services for Clipboard {
    fn clipboard_set_text(&mut self, s: &str) {
        self.0.lock().unwrap().copied.push(s.to_string());
    }
}

fn file(id: &str, name: &str, updated: u64) -> TeamFile {
    TeamFile { file: FileInfo { id: id.into(), name: name.into(), created: 1, updated, seq: 0, bytes: 1, people: 0 }, access: Access::Edit }
}

/// A window on the home screen, a member of the teams `teams` (server and key) as the
/// preferences load them, with the scripted servers.
fn harness(teams: &[(&str, &str)]) -> (Harness, Shared) {
    let (mut h, _) = Harness::new();
    let script = Shared::default();
    let mut sc = script.lock().unwrap();
    sc.files = vec![
        (STUDIO.into(), vec![file("f1", "Trail map", 30), file("f2", "Lodges", 20), file("f3", "Notes", 10)]),
        (LAB.into(), vec![file("g1", "Ideas · Wall", 5)]),
    ];
    // Studio: Hike with two files, Archive with none, Notes in no project.
    sc.projects =
        vec![ProjectInfo { id: "p2".into(), name: "Archive".into(), created: 1 }, ProjectInfo { id: "p1".into(), name: "Hike".into(), created: 1 }];
    sc.placed = [("f1", "p1"), ("f2", "p1")].into_iter().map(|(f, p)| (f.to_string(), p.to_string())).collect();
    let admin = teams.first().is_some_and(|(s, _)| *s == STUDIO);
    sc.members = vec![me(admin), person("m2", "Grace", Access::View, false)];
    drop(sc);
    h.app.session.live.install(Box::new(Link(script.clone())));
    h.app.services = Box::new(Clipboard(script.clone()));
    let records: Vec<_> = teams
        .iter()
        .enumerate()
        .map(|(i, (server, key))| json!({"server": server, "key": key, "team": if *server == STUDIO { "Studio" } else { "Lab" }, "member": "m1", "name": "Ada", "access": "edit", "admin": i == 0 && *server == STUDIO, "web": if *server == STUDIO { WEB } else { "" }}))
        .collect();
    h.app.session.prefs = serde_json::from_value(json!({"teams": records, "user_name": "Ada"})).unwrap();
    h.app.ui.home = true;
    h.frames(8);
    (h, script)
}

fn click(h: &mut Harness, shapes: &[Shape], text: &str) -> Vec<Shape> {
    h.click(text_center(shapes, text));
    h.frames(4)
}

fn asked(script: &Shared, what: fn(&Admin) -> bool) -> Vec<String> {
    script.lock().unwrap().asked.iter().filter(|(_, r)| r.as_ref().is_some_and(what)).map(|(s, _)| s.clone()).collect()
}

fn toast(h: &Harness) -> String {
    h.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
}

fn no_key(h: &Harness) {
    let inspect = h.app.inspect().to_string();
    for key in [KEY, LAB_KEY] {
        assert!(!inspect.contains(key), "ui.inspect carries a key");
    }
}

fn names(shapes: &[Shape]) -> Vec<String> {
    texts(shapes).into_iter().map(|t| t.0).collect()
}

#[test]
fn the_sidebar_lists_each_team_with_its_projects_and_a_teams_page_narrows_and_searches() {
    let (mut h, script) = harness(&[(STUDIO, KEY), (LAB, LAB_KEY)]);
    let shapes = h.frames(2);
    for t in ["Teams", "Studio", "Archive", "Hike", "No project", "New project…", "Lab", "Ideas", "Join a team…"] {
        assert!(has_text(&shapes, t), "the sidebar shows {t:?}: {:?}", names(&shapes));
    }
    assert!(!has_text(&shapes, "Notes"), "a file's name isn't a project");
    let each = |script: &Shared| {
        let mut each = asked(script, |r| matches!(r, Admin::TeamProjects));
        each.sort();
        each
    };
    assert_eq!(each(&script), [LAB.to_string(), STUDIO.to_string()], "each team asked once");
    assert_eq!(asked(&script, |r| matches!(r, Admin::Team)), [LAB.to_string()], "Lab's, older than projects, as before them");
    h.frames(10);
    assert_eq!(each(&script).len(), 2, "and not again while the home screen stays");

    // A project narrows the page to its files.
    let shapes = click(&mut h, &shapes, "Hike");
    assert!(has_text(&shapes, "Trail map") && has_text(&shapes, "Lodges") && !has_text(&shapes, "Notes"));
    assert!(has_text(&shapes, "← All projects"));
    // The team: its projects as rows (an empty one says so), then files in no project.
    let shapes = click(&mut h, &shapes, "Studio");
    for t in ["Archive  ›", "No files yet", "Hike  ›", "No project  ›", "Notes"] {
        assert!(has_text(&shapes, t), "the team's page shows {t:?}: {:?}", names(&shapes));
    }
    let rows = texts(&shapes);
    let at = |t: &str| rows.iter().find(|(s, _, _)| s == t).map(|(_, p, _)| p.y).unwrap();
    assert!(at("Archive  ›") < at("Hike  ›") && at("Hike  ›") < at("No project  ›"), "by name, No project last");
    assert_eq!(h.app.inspect()["teams"]["page"], "files");
    // Search by name.
    h.click(text_center(&shapes, "Search files"));
    h.frame(vec![Event::Text("lodg".into())]);
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "Lodges") && !has_text(&shapes, "Trail map"));
    no_key(&h);
}

/// More projects than the sidebar has room for: its list scrolls, and the next team and Join a
/// team… are reached.
#[test]
fn the_teams_list_scrolls_when_it_doesnt_fit() {
    let (mut h, script) = harness(&[(STUDIO, KEY), (LAB, LAB_KEY)]);
    script.lock().unwrap().projects.extend((0..30).map(|i| ProjectInfo { id: format!("q{i}"), name: format!("Trip {i:02}"), created: 1 }));
    h.app.session.execute("team.files", &json!({"team": STUDIO})).unwrap();
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "Trip 00"));
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, -3000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Default::default(),
    };
    let over = text_center(&shapes, "Trip 00");
    h.frame(vec![Event::PointerMoved(over), wheel]);
    let shapes = h.frames(30);
    assert!(has_text(&shapes, "Join a team…"), "{:?}", names(&shapes));
    click(&mut h, &shapes, "Lab");
    assert_eq!(h.app.ui.teams.team.as_deref(), Some(LAB), "the next team's page");
}

#[test]
fn a_card_opens_its_file_with_the_members_key() {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Studio");
    let shapes = click(&mut h, &shapes, "Trail map");
    assert_eq!(script.lock().unwrap().joined, [member_link(STUDIO, "f1", KEY)]);
    assert!(has_text(&shapes, "Joining…") && h.app.ui.home, "on the home screen while it joins");
    no_key(&h);
}

/// The AccessKit tree a screen reader would get now.
fn a11y_tree(h: &mut Harness) -> Vec<Node> {
    h.ctx.enable_accesskit();
    h.frame(vec![]);
    let out = h.frame_output(vec![]);
    out.platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn named<'a>(nodes: &'a [Node], label: &str) -> &'a Node {
    nodes.iter().find(|n| n.label() == Some(label)).unwrap_or_else(|| panic!("nothing named {label:?}"))
}

/// The middle of the control named `label`.
fn center_of(h: &mut Harness, label: &str) -> Pos2 {
    let b = named(&a11y_tree(h), label).bounds().expect("bounds");
    Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// Studio's Members page, as its admin (or, with `admin` false, as a member who isn't one), with
/// `members` in the team (you are `m1`, Ada).
fn members_page(admin: bool, members: Vec<MemberInfo>) -> (Harness, Shared) {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    script.lock().unwrap().members = members;
    h.app.session.prefs.teams[0].admin = admin;
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Studio");
    click(&mut h, &shapes, "Members");
    h.frames(3);
    (h, script)
}

/// What Studio was asked to make an invitation with last: access, admin, uses and expiry.
fn invited(script: &Shared) -> Option<(Access, bool, u32, Option<u64>)> {
    script.lock().unwrap().asked.iter().rev().find_map(|(_, r)| match r {
        Some(Admin::Invite { access, admin, max_uses, expires, .. }) => Some((*access, *admin, *max_uses, *expires)),
        _ => None,
    })
}

fn copied(script: &Shared) -> String {
    script.lock().unwrap().copied.last().cloned().unwrap_or_default()
}

#[test]
fn one_click_copies_an_invite_link_with_the_default_role_and_change_sets_its_limits() {
    let (mut h, script) = members_page(true, vec![me(true), person("m2", "Grace", Access::View, false)]);
    let shapes = h.frames(1);
    for t in ["Members", "Members: 2 · Admins: 1", "Invite people", "People", "Ada (you)", "Grace", "Leave team…"] {
        assert!(has_text(&shapes, t), "the members page shows {t:?}: {:?}", names(&shapes));
    }
    assert!(has_text(&shapes, "For one person · works for 7 days · "), "the limits, under the button: {:?}", names(&shapes));
    assert!(!has_text(&shapes, "Who may join"), "the choices wait for Change…");
    // One click: made, copied (the browser's link: the team has a browser build) and shown.
    let shapes = click(&mut h, &shapes, "Copy invite link");
    let (access, admin, uses, expires) = invited(&script).expect("an invitation was made");
    assert_eq!((access, admin, uses), (Access::Edit, false, 1), "to edit, for one person, by default");
    assert!(expires.is_some(), "it stops working by default");
    let link = copied(&script);
    assert!(link.starts_with(WEB), "the browser's link: {link}");
    assert_eq!(parse_invite(&link), Ok((STUDIO.to_string(), CODE.to_string())));
    assert!(has_text(&shapes, "✓ Copied") && has_text(&shapes, "Copy a new link"), "{:?}", names(&shapes));
    let field = named(&a11y_tree(&mut h), "Invitation link").clone();
    assert!(field.is_read_only() && field.value() == Some(link.as_str()), "the link to read and copy, not to change");
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Copy app link instead");
    assert!(copied(&script).starts_with("figcraft://team?"), "{}", copied(&script));
    assert!(has_text(&shapes, "Copy browser link instead"));
    // The open invitation, in the summary and its own row.
    assert!(has_text(&shapes, "Members: 2 · Admins: 1 · Open invitations: 1"), "{:?}", names(&shapes));
    assert!(has_text(&shapes, "Can edit · One person"), "{:?}", names(&shapes));

    // Change…: anyone with the link, until revoked; the link shown was for the old limits.
    // (The pointer leaves the link it was on first: its tooltip would take the click.)
    h.frame(vec![Event::PointerMoved(text_center(&shapes, "Change…"))]);
    let shapes = h.frames(2);
    let shapes = click(&mut h, &shapes, "Change…");
    let shapes = click(&mut h, &shapes, "Anyone with the link");
    let shapes = click(&mut h, &shapes, "Until revoked");
    assert!(has_text(&shapes, "For anyone with the link · works until revoked · "), "{:?}", names(&shapes));
    assert!(!has_text(&shapes, "✓ Copied") && has_text(&shapes, "Copy invite link"));
    // Another role from the dropdown.
    let shapes = click(&mut h, &shapes, "Can edit");
    click(&mut h, &shapes, "    Can comment");
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Copy invite link");
    assert_eq!(invited(&script), Some((Access::Comment, false, 0, None)));
    // Revoked from the list.
    assert!(has_text(&shapes, "Can comment · Anyone with the link"), "{:?}", names(&shapes));
    let before = script.lock().unwrap().invites.len();
    click(&mut h, &shapes, "Revoke");
    assert_eq!(script.lock().unwrap().invites.len(), before - 1);
    no_key(&h);
}

/// A link made while the form changed (another role chosen meanwhile) isn't shown or copied as the
/// form's: the toast says so and it is among the open invitations. A link shown goes once its
/// invitation is revoked.
#[test]
fn an_invitation_made_with_other_settings_or_revoked_isnt_shown_as_the_forms() {
    let (mut h, script) = members_page(true, vec![me(true), person("m2", "Grace", Access::View, false)]);
    let shapes = h.frames(1);
    script.lock().unwrap().hold = true;
    let shapes = click(&mut h, &shapes, "Copy invite link");
    let shapes = click(&mut h, &shapes, "Can edit");
    click(&mut h, &shapes, "    Can comment");
    release(&script);
    let shapes = h.frames(4);
    assert!(script.lock().unwrap().copied.is_empty(), "nothing copied");
    assert!(!has_text(&shapes, "✓ Copied") && has_text(&shapes, "Copy invite link"), "{:?}", names(&shapes));
    assert!(toast(&h).contains("settings from before"), "{}", toast(&h));
    assert!(has_text(&shapes, "Can edit · One person"), "among the open invitations: {:?}", names(&shapes));
    // Made and shown, then revoked: the link goes.
    let shapes = click(&mut h, &shapes, "Copy invite link");
    assert!(has_text(&shapes, "✓ Copied") && has_text(&shapes, "Can comment · One person"), "{:?}", names(&shapes));
    let (_, at, size) = texts(&shapes).into_iter().rfind(|(t, _, _)| t == "Revoke").unwrap();
    h.click(at + size / 2.0);
    let shapes = h.frames(4);
    assert!(!has_text(&shapes, "Can comment · One person"), "revoked: {:?}", names(&shapes));
    assert!(!has_text(&shapes, "✓ Copied") && !has_text(&shapes, "Copy again"), "{:?}", names(&shapes));
}

#[test]
fn a_role_dropdown_changes_a_member_removing_asks_first_and_the_last_admin_is_locked() {
    let (mut h, script) = members_page(true, vec![person("m3", "Zoe", Access::Edit, false), person("m2", "Grace", Access::View, false), me(true)]);
    let shapes = h.frames(1);
    let y = |t: &str| text_center(&shapes, t).y;
    assert!(y("Ada (you)") < y("Grace") && y("Grace") < y("Zoe"), "you first, then by name");
    // The team's only admin: locked, saying why.
    let tree = a11y_tree(&mut h);
    let locked = tree.iter().find(|n| n.role() == A11yRole::ComboBox && n.value() == Some("Admin")).expect("your role");
    assert!(locked.is_disabled() && locked.description() == Some("The team needs at least one admin"));
    let shapes = click(&mut h, &shapes, "Admin");
    assert!(!has_text(&shapes, "✓ Admin"), "no menu opens");

    // Grace's role: a choice in place.
    let shapes = click(&mut h, &shapes, "Can view");
    for t in ["✓ Can view", "    Admin", "    Can edit", "    Can comment", "    Remove from team…"] {
        assert!(has_text(&shapes, t), "the role menu has {t:?}: {:?}", names(&shapes));
    }
    let shapes = click(&mut h, &shapes, "    Can comment");
    assert_eq!(asked(&script, |r| matches!(r, Admin::SetMember { id, access: Access::Comment, admin: false } if id == "m2")).len(), 1);
    assert_eq!(toast(&h), "Grace can comment now");
    assert!(has_text(&shapes, "Can comment"), "the row follows: {:?}", names(&shapes));
    // Made an admin: Ada's role unlocks.
    let shapes = click(&mut h, &shapes, "Can comment");
    let shapes = click(&mut h, &shapes, "    Admin");
    assert!(asked(&script, |r| matches!(r, Admin::SetMember { id, access: Access::Edit, admin: true } if id == "m2")).len() == 1);
    let tree = a11y_tree(&mut h);
    assert!(tree.iter().filter(|n| n.role() == A11yRole::ComboBox && n.value() == Some("Admin")).all(|n| !n.is_disabled()));

    // Removing Zoe asks first (her role is the last "Can edit": the invitation's is first).
    h.click(last_text_center(&shapes, "Can edit"));
    let shapes = h.frames(4);
    let shapes = click(&mut h, &shapes, "    Remove from team…");
    assert!(has_text(&shapes, "Remove Zoe from the team?"), "{:?}", names(&shapes));
    assert!(asked(&script, |r| matches!(r, Admin::RemoveMember { .. })).is_empty());
    click(&mut h, &shapes, "Remove");
    let shapes = h.frames(3);
    assert_eq!(asked(&script, |r| matches!(r, Admin::RemoveMember { id } if id == "m3")).len(), 1);
    assert!(!has_text(&shapes, "Zoe"), "{:?}", names(&shapes));
}

#[test]
fn lowering_your_own_role_asks_first() {
    let (mut h, script) = members_page(true, vec![me(true), person("m2", "Grace", Access::Edit, true)]);
    let shapes = h.frames(1);
    // Two admins: yours is a dropdown; Grace's reads Admin too, below yours.
    let (_, at, size) = texts(&shapes).into_iter().find(|(t, _, _)| t == "Admin").unwrap();
    h.click(at + size / 2.0);
    let shapes = h.frames(3);
    assert!(!has_text(&shapes, "    Remove from team…"), "you leave instead: {:?}", names(&shapes));
    let shapes = click(&mut h, &shapes, "    Can edit");
    assert!(has_text(&shapes, "Change your role in Studio to Can edit?"), "{:?}", names(&shapes));
    assert!(asked(&script, |r| matches!(r, Admin::SetMember { .. })).is_empty(), "nothing changed yet");
    assert_eq!(h.app.inspect()["teams"]["membersPage"]["confirmRole"], "edit");
    click(&mut h, &shapes, "Change my role");
    h.frames(3);
    assert_eq!(asked(&script, |r| matches!(r, Admin::SetMember { id, access: Access::Edit, admin: false } if id == "m1")).len(), 1);
    assert!(!h.app.session.teams()[0].admin, "you are no longer an admin here either");
    // Not an admin now: roles read as text, and nobody can be invited from here.
    let shapes = h.frames(2);
    assert!(!has_text(&shapes, "Invite people") && has_text(&shapes, "Can edit"), "{:?}", names(&shapes));
    assert!(a11y_tree(&mut h).iter().all(|n| n.role() != A11yRole::ComboBox), "no dropdowns");
}

#[test]
fn a_search_shows_for_more_than_eight_people() {
    let few = vec![me(true), person("m2", "Grace", Access::View, false)];
    let (mut h, _) = members_page(true, few);
    assert!(!has_text(&h.frames(1), "Search people"));
    let many: Vec<MemberInfo> =
        std::iter::once(me(true)).chain((2..=9).map(|i| person(&format!("m{i}"), &format!("Person {i}"), Access::View, false))).collect();
    let (mut h, _) = members_page(true, many);
    let shapes = h.frames(1);
    assert!(has_text(&shapes, "Search people"));
    h.click(text_center(&shapes, "Search people"));
    h.frame(vec![Event::Text("son 7".into())]);
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "Person 7") && !has_text(&shapes, "Person 8") && !has_text(&shapes, "Ada (you)"), "{:?}", names(&shapes));
}

#[test]
fn use_on_another_device_shows_a_link_to_copy_and_a_device_link_joins_with_no_name() {
    let (mut h, script) = members_page(false, vec![me(false), person("m2", "Grace", Access::View, false)]);
    assert!(!has_text(&h.frames(1), "Invite people"), "not an admin");
    let more = center_of(&mut h, "More for Ada");
    h.click(more);
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "Use on another device…") && has_text(&shapes, "Rename…"), "{:?}", names(&shapes));
    let shapes = click(&mut h, &shapes, "Use on another device…");
    let shapes = h.frames(2).into_iter().chain(shapes).collect::<Vec<_>>();
    assert!(matches!(script.lock().unwrap().asked.last(), Some((_, Some(Admin::LinkDevice { member: None, expires: None })))));
    assert!(has_text(&shapes, "Use on another device"), "{:?}", names(&shapes));
    assert!(
        has_text(&shapes, "Keep it to yourself: whoever opens it first is signed in as you."),
        "it says what the link does: {:?}",
        names(&shapes)
    );
    click(&mut h, &shapes, "Copy link");
    let link = copied(&script);
    assert!(link.starts_with(WEB) && parse_invitation(&link).is_ok_and(|i| i.device), "{link}");
    assert!(has_text(&h.frames(1), "✓ Copied"));
    // Grace's row has no menu for someone who isn't an admin.
    assert!(a11y_tree(&mut h).iter().all(|n| n.label() != Some("More for Grace")));
    key(&mut h, Key::Escape, 1);
    assert!(h.app.inspect()["teams"]["membersPage"]["deviceLink"].is_null());

    // On the other computer: the dialog asks no name, and the device joins as Ada.
    let (mut other, script) = harness(&[]);
    crate::live::open_invite(&mut other.app, &device_web_link(WEB, STUDIO, DEVICE_CODE));
    let shapes = other.frames(2);
    let about = "This link adds this device to the team on studio.example as an existing member: you keep your name and role.";
    assert!(has_text(&shapes, about) && !has_text(&shapes, "Your name in the team"), "{:?}", names(&shapes));
    assert_eq!(other.app.inspect()["teams"]["joinAddsDevice"], true);
    click(&mut other, &shapes, "Add this device");
    other.frames(4);
    assert_eq!(script.lock().unwrap().redeemed.last(), Some(&(STUDIO.to_string(), DEVICE_CODE.to_string(), String::new())));
    assert_eq!(toast(&other), "This device is in Studio now, as Ada");
    assert_eq!(other.app.session.teams().len(), 1);
    no_key(&other);
}

#[test]
fn an_admin_makes_no_device_link_for_someone_else_and_anyone_leaves() {
    let (mut h, script) = members_page(true, vec![me(true), person("m2", "Grace", Access::View, false)]);
    let more = center_of(&mut h, "More for Grace");
    h.click(more);
    let shapes = h.frames(2);
    // An admin renames Grace, but has no link that would sign a device in as her: only the
    // server's operator makes one for someone else.
    assert!(has_text(&shapes, "Rename…"), "{:?}", names(&shapes));
    assert!(!has_text(&shapes, "Link a device for Grace…") && !has_text(&shapes, "Use on another device…"), "{:?}", names(&shapes));
    key(&mut h, Key::Escape, 1);
    let shapes = h.frames(2);
    assert!(script.lock().unwrap().asked.iter().all(|(_, r)| !matches!(r, Some(Admin::LinkDevice { .. }))));

    // The team's last admin can't leave: the server says so, and the team stays.
    let shapes = click(&mut h, &shapes, "Leave team…");
    assert!(has_text(&shapes, "Leave Studio?"));
    click(&mut h, &shapes, "Leave");
    assert!(asked(&script, |r| matches!(r, Admin::RemoveMember { id } if id == "m1")).contains(&STUDIO.to_string()));
    assert_eq!(h.app.session.teams().len(), 1, "still in the team");
    assert!(toast(&h).contains("last admin"), "{}", toast(&h));
    key(&mut h, Key::Escape, 1);
    // With Grace an admin too, leaving asks first, then takes the team out of the sidebar.
    script.lock().unwrap().members[1].admin = true;
    let shapes = h.frames(2);
    let shapes = click(&mut h, &shapes, "Leave team…");
    assert!(has_text(&shapes, "Leave Studio?"));
    let shapes = click(&mut h, &shapes, "Leave");
    assert!(h.app.session.teams().is_empty());
    assert!(!has_text(&shapes, "Studio"));
    assert_eq!(toast(&h), "You left Studio");
}

/// The Join a team dialog closed (Cancel, or Escape) while its join is on its way: the join goes
/// on and the team is kept when the server answers (it took the invitation), without opening its
/// page.
#[test]
fn closing_the_join_dialog_while_it_joins_keeps_the_team() {
    let (mut h, script) = harness(&[]);
    for (server, close) in [(STUDIO, "Cancel"), (LAB, "Escape")] {
        crate::live::open_invite(&mut h.app, &invite_web_link(WEB, server, CODE));
        let shapes = h.frames(2);
        script.lock().unwrap().hold = true;
        join(&mut h, &shapes);
        let shapes = h.frames(1);
        assert!(h.app.session.waiting_for("team.join"), "on its way");
        if close == "Cancel" {
            click(&mut h, &shapes, "Cancel");
        } else {
            for pressed in [true, false] {
                h.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
            }
        }
        assert!(h.app.inspect()["teams"]["joinDialog"] == false, "{close} closed it");
        release(&script);
        h.frames(4);
        assert!(h.app.session.teams().iter().any(|t| t.server == server), "{close}: the team is kept");
        assert!(toast(&h).starts_with("You joined"), "{close}: {}", toast(&h));
        assert_ne!(h.app.inspect()["teams"]["open"], true, "{close}: its page doesn't open");
    }
}

/// The background answers held back go out.
fn release(script: &Shared) {
    let mut sc = script.lock().unwrap();
    sc.hold = false;
    let held = std::mem::take(&mut sc.held);
    sc.answers.extend(held);
}

/// Press the Join a team dialog's Join (the home screen has a Join of its own, for codes, beneath it).
fn join(h: &mut Harness, shapes: &[Shape]) {
    let (_, at, size) = texts(shapes).into_iter().rfind(|(t, _, _)| t == "Join").unwrap();
    h.click(at + size / 2.0);
}

#[test]
fn a_browser_invitation_opens_the_join_dialog_which_joins_and_shows_the_team() {
    let (mut h, script) = harness(&[]);
    let shapes = h.frames(1);
    assert!(has_text(&shapes, "Join a team…"), "joining starts in the sidebar");
    crate::live::open_invite(&mut h.app, &invite_web_link(WEB, STUDIO, CODE));
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "Paste the invitation link you were given."));
    assert!(h.app.inspect()["teams"]["joinDialog"] == true);
    assert_eq!(h.app.ui.teams.join.as_ref().map(|j| j.name.as_str()), Some("Ada"), "the name from Preferences");
    // A name someone in the team goes by already: the dialog stays, saying so, for another name.
    h.app.ui.teams.join.as_mut().unwrap().name = "Grace".into();
    let shapes = h.frames(1);
    join(&mut h, &shapes);
    let shapes = h.frames(2);
    let refused = "couldn't join the team: the server refused: someone in the team already goes by Grace: choose another name";
    assert!(has_text(&shapes, refused), "{:?}", texts(&shapes).iter().map(|t| t.0.clone()).collect::<Vec<_>>());
    assert!(h.app.session.teams().is_empty() && h.app.inspect()["teams"]["joinDialog"] == true);
    h.app.ui.teams.join.as_mut().unwrap().name = "Ada".into();
    let shapes = h.frames(1);
    join(&mut h, &shapes);
    let shapes = h.frames(4);
    assert_eq!(script.lock().unwrap().redeemed.last(), Some(&(STUDIO.to_string(), CODE.to_string(), "Ada".to_string())));
    let shapes = h.frames(4).into_iter().chain(shapes).collect::<Vec<_>>();
    assert_eq!(h.app.session.teams().len(), 1);
    assert_eq!(toast(&h), "You joined Studio");
    assert!(h.app.inspect()["teams"]["joinDialog"] == false);
    assert_eq!(h.app.inspect()["teams"]["open"], true, "its page shows");
    assert!(has_text(&shapes, "Studio"));
    no_key(&h);
    // Escape closes the dialog.
    crate::home::teams::open_join(&mut h.app, "");
    h.frames(1);
    for pressed in [true, false] {
        h.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
    }
    assert!(h.app.inspect()["teams"]["joinDialog"] == false);
}

/// The Share popover of team file `file`, opened as Ada: what it painted.
fn share_popover(h: &mut Harness, script: &Shared, file: &str) -> Vec<Shape> {
    h.app.ui.home = false;
    h.app.session.execute("team.open", &json!({"team": STUDIO, "file": file})).unwrap();
    let info = SessionInfo {
        role: Role::Guest,
        me: 2,
        name: "Ada".into(),
        color: "#14AE5C".into(),
        file_name: "Plans".into(),
        pages: vec![],
        link: member_link(STUDIO, file, KEY),
        url: String::new(),
        address: "studio.example".into(),
        network: true,
        access: Access::Edit,
        view: None,
        comment: None,
    };
    script.lock().unwrap().events.push(LiveEvent::Welcome { info, peers: vec![] });
    let shapes = h.frames(3);
    click(h, &shapes, "Share")
}

/// A team file the team's list doesn't have (not listed yet in this run): the Share popover can't
/// say whom it is for, and says nothing of the whole team.
#[test]
fn the_share_popover_of_a_team_file_not_listed_says_nothing_of_whom_it_is_for() {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let shapes = share_popover(&mut h, &script, "f9");
    assert!(has_text(&shapes, "A file of your team: whoever may open it opens the link with their own access."), "{:?}", names(&shapes));
    assert!(!has_text(&shapes, "A file of your team: everyone in it opens the link with their own access."));
}

#[test]
fn the_share_popover_of_a_team_file_copies_its_link_never_the_key() {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let shapes = share_popover(&mut h, &script, "f1");
    assert!(has_text(&shapes, "A file of your team: everyone in it opens the link with their own access."));
    click(&mut h, &shapes, "Copy link");
    let copied = script.lock().unwrap().copied.last().cloned().unwrap();
    assert!(copied.starts_with(WEB) && copied.contains("#join=") && !copied.contains(KEY), "{copied}");
    no_key(&h);
}

/// The middle of the last text `s` drawn (a menu's row over the sidebar's).
fn last_text_center(shapes: &[Shape], s: &str) -> Pos2 {
    let (_, p, size) = texts(shapes).into_iter().rfind(|(t, _, _)| t == s).unwrap_or_else(|| panic!("no text {s:?}: {:?}", names(shapes)));
    p + size / 2.0
}

fn secondary_click(h: &mut Harness, p: Pos2) -> Vec<Shape> {
    for pressed in [true, false] {
        h.frame(vec![
            Event::PointerMoved(p),
            Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Default::default() },
        ]);
    }
    h.frames(2)
}

fn key(h: &mut Harness, key: Key, times: usize) {
    for _ in 0..times {
        for pressed in [true, false] {
            h.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
        }
    }
}

/// Type `text` into the field with the keyboard and press Enter.
fn type_enter(h: &mut Harness, text: &str) -> Vec<Shape> {
    h.frame(vec![Event::Text(text.into())]);
    key(h, Key::Enter, 1);
    h.frames(4)
}

/// The project the file put in the team last went in (`None`: in none).
fn put_in(script: &Shared) -> Option<String> {
    script.lock().unwrap().published.last().map(|o| o.project.clone()).expect("a file was put in the team")
}

/// Back to the home screen, on the page it showed.
fn home(h: &mut Harness) -> Vec<Shape> {
    h.app.ui.home = true;
    h.frames(3)
}

#[test]
fn the_new_file_buttons_open_a_new_file_at_once_in_the_project_whose_page_shows() {
    let (mut h, script) = harness(&[(STUDIO, KEY), (LAB, LAB_KEY)]);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Studio");
    let docs = h.app.session.docs.len();
    click(&mut h, &shapes, "New design file");
    assert!(!h.app.ui.home, "the new file is in front at once, no dialog first");
    assert_eq!(h.app.session.docs.len(), docs + 1);
    assert_eq!(h.app.session.doc().unwrap().name, "Untitled");
    assert_eq!(put_in(&script), None, "made on the team's page: in no project");
    let opts = script.lock().unwrap().published.last().cloned().unwrap();
    assert!(opts.server == STUDIO && opts.member.is_some(), "put in the team as the member");

    // On Hike's page: a board, in Hike.
    let shapes = home(&mut h);
    let shapes = click(&mut h, &shapes, "Hike");
    click(&mut h, &shapes, "New board");
    assert!(!h.app.ui.home);
    assert_eq!(h.app.session.doc().unwrap().name, "Untitled board");
    assert_eq!(h.app.session.doc().unwrap().kind, figcraft_doc::FileKind::Board);
    assert_eq!(put_in(&script), Some("p1".to_string()));
    // An empty project's page still offers them.
    let shapes = home(&mut h);
    let shapes = click(&mut h, &shapes, "Archive");
    assert!(has_text(&shapes, "No files in this project yet: New design file or New board makes one here."));
    click(&mut h, &shapes, "New design file");
    assert_eq!(put_in(&script), Some("p2".to_string()));
    // No project's page: in none.
    let shapes = home(&mut h);
    let shapes = click(&mut h, &shapes, "No project");
    assert!(has_text(&shapes, "Notes") && !has_text(&shapes, "Trail map"));
    click(&mut h, &shapes, "New design file");
    assert_eq!(put_in(&script), None);
    no_key(&h);
}

#[test]
fn new_project_asks_only_a_name_then_shows_the_new_empty_project() {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "New project…");
    assert!(has_text(&shapes, "Project name"), "{:?}", names(&shapes));
    // A name is needed: Enter in the empty field (it has the keyboard) asks nothing.
    let shapes = type_enter(&mut h, "");
    assert!(asked(&script, |r| matches!(r, Admin::CreateProject { .. })).is_empty() && has_text(&shapes, "Create"));
    // A name the team has (ignoring case): the dialog stays, saying so.
    let shapes = type_enter(&mut h, "hike");
    let taken = "the team already has a project named hike: choose another name";
    assert!(has_text(&shapes, taken), "{:?}", names(&shapes));
    assert!(h.app.inspect()["teams"]["newProject"].is_object());
    key(&mut h, Key::Backspace, 4);
    type_enter(&mut h, "Brand");
    let shapes = h.frames(3);
    assert!(h.app.inspect()["teams"]["newProject"].is_null(), "closed");
    assert_eq!(h.app.inspect()["teams"]["project"], "p3", "the new project's page");
    assert!(has_text(&shapes, "No files in this project yet: New design file or New board makes one here."), "{:?}", names(&shapes));
    assert_eq!(toast(&h), "Made the project Brand");
    click(&mut h, &shapes, "New board");
    assert_eq!(put_in(&script), Some("p3".to_string()), "a new file goes in it");
}

#[test]
fn a_cards_menu_moves_and_renames_its_file_and_no_project_shows_only_while_files_are_in_none() {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Studio");
    let shapes = secondary_click(&mut h, text_center(&shapes, "Notes"));
    for t in ["Open", "Copy link", "Move to", "Rename…"] {
        assert!(has_text(&shapes, t), "the card's menu has {t:?}: {:?}", names(&shapes));
    }
    h.frame(vec![Event::PointerMoved(last_text_center(&shapes, "Move to"))]);
    let shapes = h.frames(3);
    // A check row's text carries its mark: "✓ No project", the file is there now.
    assert!(has_text(&shapes, "✓ No project"), "{:?}", names(&shapes));
    h.click(last_text_center(&shapes, "    Hike"));
    let shapes = h.frames(4);
    let moved = script.lock().unwrap().asked.iter().find_map(|(_, r)| match r {
        Some(Admin::MoveFile { file, project }) => Some((file.clone(), project.clone())),
        _ => None,
    });
    assert_eq!(moved, Some(("f3".to_string(), Some("p1".to_string()))));
    assert_eq!(toast(&h), "Moved Notes to Hike");
    // Nothing is in no project now: it shows nowhere.
    assert!(!has_text(&shapes, "No project") && !has_text(&shapes, "No project  ›"), "{:?}", names(&shapes));

    // Rename… from the menu: its name on the server.
    let shapes = secondary_click(&mut h, text_center(&shapes, "Notes"));
    click(&mut h, &shapes, "Rename…");
    assert!(h.app.inspect()["teams"]["renaming"]["file"] == "f3");
    key(&mut h, Key::Backspace, 5);
    let shapes = type_enter(&mut h, "Minutes");
    let renamed = asked(&script, |r| matches!(r, Admin::Rename { file, name } if file == "f3" && name == "Minutes"));
    assert_eq!(renamed, [STUDIO.to_string()]);
    assert!(has_text(&shapes, "Minutes") && !has_text(&shapes, "Notes"), "the card follows: {:?}", names(&shapes));
}

#[test]
fn a_project_is_renamed_and_after_asking_removed_its_files_staying_in_no_project() {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Hike");
    click(&mut h, &shapes, "Rename…");
    assert!(h.app.inspect()["teams"]["renaming"]["project"] == "p1");
    key(&mut h, Key::Backspace, 4);
    let shapes = type_enter(&mut h, "Hiking");
    assert_eq!(asked(&script, |r| matches!(r, Admin::RenameProject { id, name } if id == "p1" && name == "Hiking")).len(), 1);
    assert!(has_text(&shapes, "Hiking"), "{:?}", names(&shapes));

    let shapes = click(&mut h, &shapes, "Remove project…");
    assert!(has_text(&shapes, "Remove the project Hiking?"), "asks first: {:?}", names(&shapes));
    assert!(asked(&script, |r| matches!(r, Admin::RemoveProject { .. })).is_empty());
    click(&mut h, &shapes, "Remove");
    let shapes = h.frames(3);
    assert_eq!(asked(&script, |r| matches!(r, Admin::RemoveProject { id } if id == "p1")).len(), 1);
    assert_eq!(h.app.inspect()["teams"]["project"], serde_json::Value::Null, "the team's page");
    assert!(!has_text(&shapes, "Hiking"));
    // Its files are in no project now, with Notes.
    let shapes = click(&mut h, &shapes, "No project");
    for t in ["Trail map", "Lodges", "Notes"] {
        assert!(has_text(&shapes, t), "{t:?} in no project: {:?}", names(&shapes));
    }
}

#[test]
fn renaming_an_open_team_file_renames_it_on_the_server() {
    use figcraft_engine::figcraft_collab::message::ServerMsg;
    use figcraft_engine::figcraft_collab::{Client, Limits, Outgoing, Server};
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Studio");
    click(&mut h, &shapes, "New design file");
    // On the server: its id, then the welcome with the file.
    let published = Published {
        server: STUDIO.into(),
        file: "n1".into(),
        name: "Untitled".into(),
        edit: figcraft_engine::team::team_link(STUDIO, "n1"),
        view: String::new(),
        owner: None,
        expires: None,
    };
    let info = SessionInfo {
        role: Role::Guest,
        me: 2,
        name: "Ada".into(),
        color: "#14AE5C".into(),
        file_name: "Untitled".into(),
        pages: vec![],
        link: member_link(STUDIO, "n1", KEY),
        url: String::new(),
        address: "studio.example".into(),
        network: true,
        access: Access::Edit,
        view: None,
        comment: None,
    };
    let mut server = Server::new(h.app.session.doc().unwrap().clone(), "", Limits::default());
    let ClientMsg::Hello(me) = Client::hello("n1", "", "Ada", "") else { panic!("no hello") };
    let (_, outs) = server.join(me).unwrap();
    let welcome = outs.into_iter().find_map(|o| if let Outgoing::To(_, w @ ServerMsg::Welcome { .. }) = o { Some(w) } else { None }).unwrap();
    script.lock().unwrap().events.extend([LiveEvent::Published(published), LiveEvent::Welcome { info, peers: vec![] }, LiveEvent::Sync(welcome)]);
    h.frames(3);
    assert!(h.app.session.live().member.as_ref().is_some_and(|m| m.is(STUDIO, "n1")) && h.app.session.active_read_only().is_none());

    // File ▸ Rename, the name in the left panel's header.
    crate::menus::invoke(&mut h.app, "file.rename");
    type_enter(&mut h, "Logo");
    assert_eq!(h.app.session.doc().unwrap().name, "Logo");
    let renamed = asked(&script, |r| matches!(r, Admin::Rename { file, name } if file == "n1" && name == "Logo"));
    assert_eq!(renamed, [STUDIO.to_string()], "the team's page shows the new name");
    // Named as the server keeps names, here as on the team's page.
    crate::menus::invoke(&mut h.app, "file.rename");
    type_enter(&mut h, " Map\u{202E} ");
    assert_eq!(h.app.session.doc().unwrap().name, "Map");
    assert_eq!(asked(&script, |r| matches!(r, Admin::Rename { name, .. } if name == "Map")).len(), 1);
    no_key(&h);
}

#[test]
fn a_server_older_than_projects_groups_by_name_and_offers_no_project_actions() {
    let (mut h, script) = harness(&[(LAB, LAB_KEY)]);
    let shapes = h.frames(2);
    assert!(has_text(&shapes, "Ideas"), "a project by name: {:?}", names(&shapes));
    assert!(!has_text(&shapes, "New project…") && !has_text(&shapes, "No project"));
    let shapes = click(&mut h, &shapes, "Lab");
    assert!(has_text(&shapes, "Ideas  ›") && has_text(&shapes, "Wall"), "the card's title after \" · \": {:?}", names(&shapes));
    let menu = secondary_click(&mut h, text_center(&shapes, "Wall"));
    assert!(has_text(&menu, "Open") && has_text(&menu, "Rename…") && !has_text(&menu, "Move to"), "{:?}", names(&menu));
    key(&mut h, Key::Escape, 1);
    // New files still go in, in no project, from any of its pages.
    let shapes = h.frames(2);
    click(&mut h, &shapes, "New design file");
    assert!(!h.app.ui.home);
    assert_eq!(put_in(&script), None);
    let shapes = home(&mut h);
    let shapes = click(&mut h, &shapes, "Ideas");
    click(&mut h, &shapes, "New board");
    assert_eq!(put_in(&script), None);
    assert!(asked(&script, |r| matches!(r, Admin::CreateProject { .. } | Admin::MoveFile { .. })).is_empty());
}

/// Studio's page, its project Archive renamed Drafts (the team's Archive is another thing), after
/// `prepare` changed what its server keeps.
fn studio_page(prepare: impl FnOnce(&mut Script)) -> (Harness, Shared, Vec<Shape>) {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    let mut sc = script.lock().unwrap();
    sc.projects[0].name = "Drafts".into();
    prepare(&mut sc);
    drop(sc);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Studio");
    (h, script, shapes)
}

/// The card of the file titled `title` (a screen reader's name for it starts with the title).
fn card_node(h: &mut Harness, title: &str) -> Node {
    let start = format!("{title}, ");
    a11y_tree(h).into_iter().find(|n| n.label().is_some_and(|l| l.starts_with(&start))).unwrap_or_else(|| panic!("no card {title:?}"))
}

/// How often Studio was asked to make `file` private to `member` (`None`: the team's again).
fn set_private(script: &Shared, file: &str, member: Option<&str>) -> usize {
    script
        .lock()
        .unwrap()
        .asked
        .iter()
        .filter(|(_, r)| matches!(r, Some(Admin::SetPrivate { file: f, member: m }) if f == file && m.as_deref() == member))
        .count()
}

#[test]
fn a_private_files_card_has_a_lock_and_its_menu_shares_it_and_makes_others_private() {
    // Notes is private to you; Grace's private Plans never reach the app.
    let (mut h, script, shapes) = studio_page(|sc| {
        sc.private.insert("f3".into(), "m1".into());
        sc.files[0].1.push(file("f4", "Plans", 40));
        sc.private.insert("f4".into(), "m2".into());
    });
    assert!(has_text(&shapes, "Notes") && !has_text(&shapes, "Plans"), "{:?}", names(&shapes));
    assert_eq!(card_node(&mut h, "Notes").description(), Some("Only you see this file"), "a lock that says so");
    assert_eq!(card_node(&mut h, "Trail map").description(), None);
    // Its menu shares it with the team again.
    let shapes = h.frames(1);
    let shapes = secondary_click(&mut h, text_center(&shapes, "Notes"));
    assert!(has_text(&shapes, "Share with the team") && !has_text(&shapes, "Make private") && has_text(&shapes, "Archive"), "{:?}", names(&shapes));
    click(&mut h, &shapes, "Share with the team");
    assert_eq!(set_private(&script, "f3", None), 1);
    assert_eq!(toast(&h), "Shared Notes with the team");
    assert_eq!(card_node(&mut h, "Notes").description(), None, "the lock goes");
    // Another file's menu makes it private to you.
    let shapes = h.frames(1);
    let shapes = secondary_click(&mut h, text_center(&shapes, "Trail map"));
    click(&mut h, &shapes, "Make private");
    assert_eq!(set_private(&script, "f1", Some("m1")), 1);
    assert_eq!(toast(&h), "Only you see Trail map now");
    assert_eq!(card_node(&mut h, "Trail map").description(), Some("Only you see this file"));
    // Someone who only views makes nothing private and archives nothing.
    let team = &mut h.app.session.prefs.teams[0];
    (team.access, team.admin) = (Access::View, false);
    let shapes = h.frames(2);
    let shapes = secondary_click(&mut h, text_center(&shapes, "Lodges"));
    assert!(has_text(&shapes, "Copy link") && !has_text(&shapes, "Make private") && !has_text(&shapes, "Archive"), "{:?}", names(&shapes));
    no_key(&h);
}

/// What Studio was asked to archive (`true`) or restore, file by file.
fn archived(script: &Shared) -> Vec<(String, bool)> {
    script
        .lock()
        .unwrap()
        .asked
        .iter()
        .filter_map(|(_, r)| match r {
            Some(Admin::SetArchived { file, archived }) => Some((file.clone(), *archived)),
            _ => None,
        })
        .collect()
}

#[test]
fn archiving_moves_a_file_from_the_rows_into_the_archive_whose_restore_brings_it_back() {
    let (mut h, script, shapes) = studio_page(|_| {});
    assert!(!has_text(&shapes, "Archive"), "no Archive while nothing is archived: {:?}", names(&shapes));
    let shapes = secondary_click(&mut h, text_center(&shapes, "Lodges"));
    click(&mut h, &shapes, "Archive");
    assert_eq!(archived(&script), [("f2".to_string(), true)]);
    assert_eq!(toast(&h), "Archived Lodges: it is in the team's Archive now");
    let shapes = h.frames(2);
    assert!(!has_text(&shapes, "Lodges") && has_text(&shapes, "Trail map"), "out of Hike's row: {:?}", names(&shapes));
    assert_eq!(h.app.inspect()["teams"]["teams"][0]["archived"], 1);
    // The sidebar's Archive, after the projects: archived files by project, each with Restore.
    let y = |shapes: &[Shape], t: &str| text_center(shapes, t).y;
    assert!(y(&shapes, "Archive") > y(&shapes, "No project"), "after the projects");
    let shapes = click(&mut h, &shapes, "Archive");
    assert_eq!(h.app.inspect()["teams"]["archive"], true);
    assert!(has_text(&shapes, "Lodges") && has_text(&shapes, "Restore") && !has_text(&shapes, "Trail map"), "{:?}", names(&shapes));
    let restore = named(&a11y_tree(&mut h), "Restore Lodges").clone();
    assert_eq!(restore.role(), A11yRole::Button);
    // It still opens.
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Lodges");
    assert_eq!(script.lock().unwrap().joined, [member_link(STUDIO, "f2", KEY)]);
    // Restored: back in Hike's row.
    click(&mut h, &shapes, "Restore");
    assert_eq!(archived(&script).last(), Some(&("f2".to_string(), false)));
    assert_eq!(toast(&h), "Restored Lodges");
    let shapes = h.frames(2);
    assert!(
        has_text(&shapes, "Nothing is archived. Archive in a file's menu takes it out of the project rows and keeps it here."),
        "{:?}",
        names(&shapes)
    );
    let shapes = click(&mut h, &shapes, "← All projects");
    assert!(has_text(&shapes, "Lodges") && !has_text(&shapes, "Archive"), "{:?}", names(&shapes));
    no_key(&h);
}
