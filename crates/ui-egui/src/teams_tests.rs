//! Home ▸ Teams in the window, against scripted team servers (Studio keeps projects, Lab is older
//! than them): the sidebar lists each team with its projects (each team asked once, in the
//! background), No project only while some files are in none, New project… and Join a team…; a
//! team's page narrows to a project, searches, and opens a card's file with the member's key; New
//! design file and New board open a new file at once, in the project whose page shows; New project…
//! asks only a name and shows the new, empty project; a card's menu moves its file to another
//! project and renames it; a project is renamed and, asked first, removed; renaming an open team
//! file renames it on the server; a server older than projects groups by name and offers no project
//! actions; the members page lets an admin make an invitation link (the browser's), copy and revoke
//! it, and anyone leave; the Join a team dialog, opened from a browser invitation, joins and shows
//! the team; and the Share popover of a team file copies its link, never the key.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use egui::{Event, Key, PointerButton, Pos2, Shape};
use figcraft_engine::figcraft_collab::message::{
    Access, Admin, AdminReply, ClientMsg, FileInfo, InviteInfo, MemberInfo, Membership, ProjectFile, ProjectInfo, TeamFile, TeamInfo,
};
use figcraft_engine::live::{
    Event as LiveEvent, HostOptions, LiveLink, NetReply, NetRequest, Presence, PublishOptions, Published, Role, SessionInfo,
};
use figcraft_engine::team::{invite_web_link, member_link, parse_invite};
use serde_json::json;

use crate::live_tests::{Harness, has_text, text_center, texts};

const STUDIO: &str = "wss://studio.example/";
const LAB: &str = "wss://lab.example/";
const WEB: &str = "https://studio.example/app/";
const KEY: &str = "MemberKeyMemberKey0001";
const LAB_KEY: &str = "LabKeyLabKeyLabKey0001";
const CODE: &str = "InviteCodeInviteCode01";

/// What the scripted servers keep and were asked.
#[derive(Default)]
struct Script {
    /// Each server's files.
    files: Vec<(String, Vec<TeamFile>)>,
    /// Studio's projects and the project of each of its files in one (Lab keeps none).
    projects: Vec<ProjectInfo>,
    placed: BTreeMap<String, String>,
    /// Files put in the team.
    published: Vec<PublishOptions>,
    invites: Vec<InviteInfo>,
    /// Member requests: the server and what was asked.
    asked: Vec<(String, Option<Admin>)>,
    redeemed: Vec<(String, String, String)>,
    joined: Vec<String>,
    copied: Vec<String>,
    answers: Vec<LiveEvent>,
    events: Vec<LiveEvent>,
    session: u64,
}

type Shared = Arc<Mutex<Script>>;

struct Link(Shared);

fn me(admin: bool) -> MemberInfo {
    MemberInfo { id: "m1".into(), name: "Ada".into(), access: Access::Edit, admin, joined: 1_790_000_000, online: true }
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
    fn files_of(&self, server: &str) -> Vec<TeamFile> {
        self.files.iter().find(|(s, _)| s == server).map(|(_, f)| f.clone()).unwrap_or_default()
    }

    fn answer(&mut self, server: &str, req: Admin) -> AdminReply {
        match req {
            Admin::Team => AdminReply::Team { web: team_of(server).web, files: self.files_of(server) },
            Admin::TeamProjects => AdminReply::TeamProjects {
                web: team_of(server).web,
                files: self.files_of(server).into_iter().map(|f| ProjectFile { project: self.placed.get(&f.file.id).cloned(), team: f }).collect(),
                projects: self.projects.clone(),
            },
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
            Admin::Members => AdminReply::Members(vec![
                team_of(server).me,
                MemberInfo { id: "m2".into(), name: "Grace".into(), access: Access::View, admin: false, joined: 1_790_000_000, online: false },
            ]),
            Admin::Invite { access, admin, label, max_uses, expires } => {
                let made = InviteInfo { id: "i1".into(), code: CODE.into(), access, admin, label, uses: 0, max_uses, expires, created: 1 };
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
        Ok((team_of(server), reply))
    }
    fn redeem(&mut self, server: &str, code: &str, name: &str) -> Result<Membership, String> {
        self.0.lock().unwrap().redeemed.push((server.into(), code.into(), name.into()));
        if name == "Grace" {
            return Err(format!("the server refused: someone in the team already goes by {name}: choose another name"));
        }
        Ok(Membership { key: KEY.into(), team: team_of(server) })
    }
    fn background(&mut self, job: u64, req: NetRequest) -> bool {
        // Answered at the next poll, as the network would.
        let reply: NetReply = self.request(req);
        self.0.lock().unwrap().answers.push(LiveEvent::Net { job, reply: Box::new(reply) });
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

#[test]
fn an_admin_makes_copies_and_revokes_an_invitation_and_anyone_leaves() {
    let (mut h, script) = harness(&[(STUDIO, KEY), (LAB, LAB_KEY)]);
    let shapes = h.frames(1);
    let shapes = click(&mut h, &shapes, "Studio");
    let shapes = click(&mut h, &shapes, "Members");
    for t in ["Members of Studio", "Ada (you)", "Grace", "Invite people", "Open invitations", "Leave team…"] {
        assert!(has_text(&shapes, t), "the members page shows {t:?}");
    }
    assert_eq!(asked(&script, |r| matches!(r, Admin::Members)), [STUDIO.to_string()]);
    let shapes = click(&mut h, &shapes, "Make invitation link");
    let invited =
        script.lock().unwrap().asked.iter().find_map(|(_, r)| {
            if let Some(Admin::Invite { access, max_uses, expires, .. }) = r { Some((*access, *max_uses, *expires)) } else { None }
        });
    let (access, max_uses, expires) = invited.unwrap();
    assert_eq!((access, max_uses), (Access::Edit, 1), "one person to edit, by default");
    assert!(expires.is_some(), "an invitation stops working by default");
    let shapes = click(&mut h, &shapes, "Copy link");
    let copied = script.lock().unwrap().copied.last().cloned().unwrap();
    assert!(copied.starts_with(WEB), "the browser's link, since the team has one: {copied}");
    assert_eq!(parse_invite(&copied), Ok((STUDIO.to_string(), CODE.to_string())));
    assert_eq!(toast(&h), "Invitation link copied");
    // The open invitation, revoked.
    assert!(has_text(&shapes, "Revoke"));
    let shapes = click(&mut h, &shapes, "Revoke");
    assert!(script.lock().unwrap().invites.is_empty());
    assert!(!has_text(&h.frames(2), "Revoke"));

    // Leaving asks first, then takes the team out of the sidebar.
    let shapes = click(&mut h, &shapes, "Leave team…");
    assert!(has_text(&shapes, "Leave Studio?"));
    let shapes = click(&mut h, &shapes, "Leave");
    assert!(asked(&script, |r| matches!(r, Admin::RemoveMember { id } if id == "m1")).contains(&STUDIO.to_string()));
    assert_eq!(h.app.session.teams().len(), 1);
    assert!(!has_text(&shapes, "Studio") && has_text(&shapes, "Lab"));
    assert_eq!(toast(&h), "You left Studio");

    // A member who isn't an admin invites nobody.
    let shapes = click(&mut h, &shapes, "Lab");
    let shapes = click(&mut h, &shapes, "Members");
    assert!(has_text(&shapes, "Members of Lab") && !has_text(&shapes, "Invite people"));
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

#[test]
fn the_share_popover_of_a_team_file_copies_its_link_never_the_key() {
    let (mut h, script) = harness(&[(STUDIO, KEY)]);
    h.app.ui.home = false;
    h.app.session.execute("team.open", &json!({"team": STUDIO, "file": "f1"})).unwrap();
    let info = SessionInfo {
        role: Role::Guest,
        me: 2,
        name: "Ada".into(),
        color: "#14AE5C".into(),
        file_name: "Hike · Trail map".into(),
        pages: vec![],
        link: member_link(STUDIO, "f1", KEY),
        url: String::new(),
        address: "studio.example".into(),
        network: true,
        access: Access::Edit,
        view: None,
        comment: None,
    };
    script.lock().unwrap().events.push(LiveEvent::Welcome { info, peers: vec![] });
    let shapes = h.frames(3);
    let shapes = click(&mut h, &shapes, "Share");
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
