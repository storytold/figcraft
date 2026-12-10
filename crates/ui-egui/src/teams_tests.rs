//! Home ▸ Teams in the window, against a scripted team server: the sidebar lists each team with its
//! projects (each team asked once, in the background) and Join a team…; a team's page narrows to a
//! project, searches, and opens a card's file with the member's key; the members page lets an admin
//! make an invitation link (the browser's), copy and revoke it, and anyone leave; the Join a team
//! dialog, opened from a browser invitation, joins and shows the team; and the Share popover of a
//! team file copies its link, never the key.

use std::sync::{Arc, Mutex};

use egui::{Event, Key, Shape};
use figcraft_engine::figcraft_collab::message::{
    Access, Admin, AdminReply, ClientMsg, FileInfo, InviteInfo, MemberInfo, Membership, TeamFile, TeamInfo,
};
use figcraft_engine::live::{Event as LiveEvent, HostOptions, LiveLink, NetReply, NetRequest, Presence, Role, SessionInfo};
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

impl Script {
    fn answer(&mut self, server: &str, req: Admin) -> AdminReply {
        match req {
            Admin::Team => {
                let files = self.files.iter().find(|(s, _)| s == server).map(|(_, f)| f.clone()).unwrap_or_default();
                AdminReply::Team { web: team_of(server).web, files }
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
    fn team(&mut self, server: &str, _: &str, req: Option<Admin>) -> Result<(TeamInfo, Option<AdminReply>), String> {
        let mut s = self.0.lock().unwrap();
        s.asked.push((server.into(), req.clone()));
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
    script.lock().unwrap().files = vec![
        (STUDIO.into(), vec![file("f1", "Hike · Trail map", 30), file("f2", "Hike · Lodges", 20), file("f3", "Notes", 10)]),
        (LAB.into(), vec![file("g1", "Ideas · Wall", 5)]),
    ];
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

#[test]
fn the_sidebar_lists_each_team_with_its_projects_and_a_teams_page_narrows_and_searches() {
    let (mut h, script) = harness(&[(STUDIO, KEY), (LAB, LAB_KEY)]);
    let shapes = h.frames(2);
    for t in ["Teams", "Studio", "Lab", "Hike", "Ideas", "Join a team…"] {
        assert!(has_text(&shapes, t), "the sidebar shows {t:?}: {:?}", texts(&shapes).iter().map(|t| t.0.clone()).collect::<Vec<_>>());
    }
    assert!(!has_text(&shapes, "Notes"), "a file's name isn't a project");
    let mut each = asked(&script, |r| matches!(r, Admin::Team));
    each.sort();
    assert_eq!(each, [LAB.to_string(), STUDIO.to_string()], "each team asked once");
    h.frames(10);
    assert_eq!(asked(&script, |r| matches!(r, Admin::Team)).len(), 2, "and not again while the home screen stays");

    // A project narrows the page to its files.
    let shapes = click(&mut h, &shapes, "Hike");
    assert!(has_text(&shapes, "Trail map") && has_text(&shapes, "Lodges") && !has_text(&shapes, "Notes"));
    assert!(has_text(&shapes, "← All projects"));
    // The team: its projects as rows, then files without one.
    let shapes = click(&mut h, &shapes, "Studio");
    assert!(has_text(&shapes, "Hike  ›") && has_text(&shapes, "No project  ›") && has_text(&shapes, "Notes"));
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
