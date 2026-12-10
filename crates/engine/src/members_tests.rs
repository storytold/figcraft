//! Teams you are a member of, against a scripted team server on the live link: joining with an
//! invitation (both link forms) keeps the member's key with the preferences and nowhere else; junk
//! in the preferences is skipped; the team's files come with their projects and team links, and a
//! server that can't be reached keeps the last list; opening a file (and `collab.join` with a team
//! link) joins with the key while the session hands out only the team link; admins invite, list and
//! revoke invitations, change, rename and remove members; leaving drops the key; putting a file in
//! the team uploads it as the member and syncs it as the team's; requests run in the background.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::{Access, Admin, AdminReply, ClientMsg, FileInfo, InviteInfo, MemberInfo, Membership, TeamFile, TeamInfo};
use serde_json::{Value, json};

use crate::live::{Event, HostOptions, LiveLink, NetRequest, Presence, PublishOptions, Published, Role, Secret, SessionInfo};
use crate::team::{invite_link, invite_web_link, member_link, parse_invite, team_link, team_link_parts};
use crate::{Prefs, Session};

const SERVER: &str = "wss://team.example/";
const ELSEWHERE: &str = "wss://other.example/";
const WEB: &str = "https://team.example/app/";
const KEY: &str = "MemberKeyMemberKey0001";
const CODE: &str = "InviteCodeInviteCode01";

/// What the scripted team server keeps and was asked.
#[derive(Default)]
struct Script {
    /// Members with their keys.
    members: Vec<(MemberInfo, String)>,
    /// Invitations with their codes.
    invites: Vec<InviteInfo>,
    files: Vec<TeamFile>,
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

    fn answer(&mut self, me: &MemberInfo, req: Admin) -> AdminReply {
        let admins_only = || AdminReply::Failed { reason: "team admins only".into() };
        match req {
            Admin::Team => AdminReply::Team { web: WEB.into(), files: self.files.clone() },
            Admin::Members => AdminReply::Members(self.members.iter().map(|(m, _)| m.clone()).collect()),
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
            Admin::Publish { name, .. } => AdminReply::Published {
                file: FileInfo { id: "n1".into(), name, created: 1, updated: 1, seq: 0, bytes: 1, people: 0 },
                edit: new_link("EditTokenEditToken0001"),
                view: new_link("ViewTokenViewToken0001"),
            },
            _ => AdminReply::Failed { reason: "not in this test".into() },
        }
    }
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
        let answer = req.map(|r| s.answer(&me, r));
        // Who you are now (a change to yourself shows at once).
        let me = s.me(key).unwrap_or(me);
        Ok((info(&me), answer))
    }
    fn redeem(&mut self, server: &str, code: &str, name: &str) -> Result<Membership, String> {
        let mut s = self.0.lock().unwrap();
        s.redeemed.push((server.into(), code.into(), name.into()));
        let invite = s.invites.iter().find(|i| i.code == code).cloned().ok_or("the server refused: that invitation doesn't work")?;
        let me = member(&format!("m{}", s.members.len() + 1), name, invite.access, invite.admin);
        let key = format!("{KEY}{}", s.members.len());
        s.members.push((me.clone(), key.clone()));
        Ok(Membership { key, team: info(&me) })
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
    let mut s = Session::new();
    s.live.install(Box::new(Link(script.clone())));
    (s, script)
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

#[test]
fn a_teams_files_come_with_their_projects_and_team_links_and_an_unreachable_server_keeps_the_last_list() {
    let (mut s, script) = member_of(false);
    script.lock().unwrap().files = vec![file("f1", "Hike · Trail map", 20, 2), file("f2", "Notes", 10, 0)];
    let listed = ex(&mut s, "team.files", json!({"team": "wss://TEAM.example:443"}));
    assert_eq!((&listed["state"], &listed["name"], &listed["web"]), (&json!("listed"), &json!("Studio"), &json!(WEB)));
    let f = &listed["files"][0];
    assert_eq!((&f["project"], &f["title"], &f["people"]), (&json!("Hike"), &json!("Trail map"), &json!(2)));
    assert_eq!(f["link"], json!(team_link(SERVER, "f1")));
    let web = f["webLink"].as_str().unwrap();
    assert!(web.starts_with(WEB) && web.contains("#join="), "{web}");
    assert_eq!((&listed["files"][1]["project"], &listed["files"][1]["title"]), (&Value::Null, &json!("Notes")));
    assert_eq!(script.lock().unwrap().asked.last(), Some(&(SERVER.to_string(), Some(Admin::Team))));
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
    let left = ex(&mut s, "team.leave", json!({"team": SERVER}));
    assert_eq!(left["onServer"], false);
    assert!(s.prefs.teams.is_empty());

    // A server that can't be reached: leaving needs `forget`, and says it may still count you.
    let (mut s, script) = member_of(false);
    script.lock().unwrap().offline = true;
    let e = err(&mut s, "team.leave", json!({"team": SERVER}));
    assert!(e.contains("forget"), "{e}");
    assert_eq!(s.prefs.teams.len(), 1, "kept until told to forget it");
    let left = ex(&mut s, "team.leave", json!({"team": SERVER, "forget": true}));
    assert_eq!(left["onServer"], true);
    assert!(s.prefs.teams.is_empty());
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
    assert!(matches!(&req, NetRequest::Team { req: Some(Admin::Team), .. }));
    let reply = Link(script.clone()).request(req);
    script.lock().unwrap().answers.push(Event::Net { job, reply: Box::new(reply) });
    s.live_poll();
    let (cmd, done) = s.take_background_done().unwrap();
    assert_eq!((cmd.as_str(), done.unwrap()["files"][0]["file"].clone()), ("team.files", json!("f1")));
    assert!(!s.waiting_for("team.files"));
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
    let kept: Prefs = serde_json::from_value(json!({"teams": [{"server": pinned, "key": KEY, "member": "m1"}]})).unwrap();
    assert_eq!(kept.teams[0].server, pinned, "a record keeps its pin");
    // Team links name a server and a file; other links aren't team links.
    assert_eq!(team_link_parts(&team_link(SERVER, "f1")).map(|(_, f)| f), Some("f1".into()));
    assert!(team_link_parts(&team_link(SERVER, "f1")).is_some_and(|(s, _)| crate::online::same_server(&s, SERVER)));
    assert_eq!(team_link_parts(&format!("figcraft://join?server={SERVER}&file=f1&token={KEY}")), None);
    assert_eq!(team_link_parts(&app), None);
}
