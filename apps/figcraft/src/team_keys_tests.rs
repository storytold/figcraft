//! Team keys in the keychain (RFC-0025), through the suite's in-memory stand-in for it, never the
//! real one: joining keeps the key there and out of the preferences (the suite's current account
//! stays current), and a restart reads it back; leaving, and the server refusing the key, forget
//! it; a device link's membership takes the place of this computer's and of its key; keys the
//! preferences still hold move into the keychain at the first start and leave the file at once;
//! with no keychain they stay where they were and a team joined works for this run only; and a
//! keychain that can't be read at start keeps its teams for a later one.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use craft_suite_account::{Memory, NewAccount, Secret, Store, TokenStore};
use figcraft_engine::Session;
use figcraft_engine::figcraft_collab::message::{Access, Admin, AdminReply, ClientMsg, MemberInfo, Membership, TeamInfo};
use figcraft_engine::live::{Event, HostOptions, LiveLink, Presence, SessionInfo};
use figcraft_engine::members::KeyKept;
use figcraft_engine::team::{device_link, invite_link};
use figcraft_ui_egui::Services;
use serde_json::{Value, json};

use crate::services::Desktop;
use crate::team_keys::TeamKeys;

const SERVER: &str = "wss://team.example/";
const OTHER: &str = "wss://other.example/";
const CODE: &str = "InviteCodeInviteCode01";
/// A key written by the app before keys moved to the keychain.
const OLD_KEY: &str = "MemberKeyMemberKey0001";

/// The scripted team server: its members (id, name, key) and its device links (code, member).
#[derive(Default)]
struct Server {
    members: Vec<(String, String, String)>,
    devices: Vec<(String, String)>,
    offline: bool,
}

struct Link(Arc<Mutex<Server>>);

fn info(id: &str, name: &str) -> TeamInfo {
    TeamInfo {
        name: "Studio".into(),
        web: String::new(),
        me: MemberInfo { id: id.into(), name: name.into(), access: Access::Edit, admin: false, joined: 1, online: false },
    }
}

impl LiveLink for Link {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("not in this test".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        Vec::new()
    }
    fn redeem(&mut self, _: &str, code: &str, name: &str) -> Result<Membership, String> {
        let mut s = self.0.lock().unwrap();
        let key = format!("MemberKeyMemberKey{:04}", s.members.len() + 2);
        let (id, name) = match s.devices.iter().position(|(c, _)| c == code) {
            // A device link: one more key for its member, who keeps their name.
            Some(i) => {
                let (_, id) = s.devices.remove(i);
                let name = s.members.iter().find(|(m, ..)| *m == id).map(|(_, n, _)| n.clone()).unwrap_or_default();
                (id, name)
            }
            None if code == CODE => (format!("m{}", s.members.len() + 1), name.to_string()),
            None => return Err("the server refused: that invitation doesn't work".into()),
        };
        s.members.push((id.clone(), name.clone(), key.clone()));
        Ok(Membership { key, team: info(&id, &name) })
    }
    fn team(&mut self, _: &str, key: &str, req: Option<Admin>) -> Result<(TeamInfo, Option<AdminReply>), String> {
        let mut s = self.0.lock().unwrap();
        if s.offline {
            return Err("no answer from the server (timed out)".into());
        }
        let Some((id, name, _)) = s.members.iter().find(|(.., k)| k == key).cloned() else {
            return Err("the server refused: that key isn't a team member's (you may have been removed from the team)".into());
        };
        let answer = req.map(|req| match req {
            Admin::RemoveMember { id: who } => {
                s.members.retain(|(m, ..)| *m != who);
                AdminReply::Done
            }
            Admin::Members => AdminReply::Members(Vec::new()),
            _ => AdminReply::Failed { reason: "not in this test".into() },
        });
        Ok((info(&id, &name), answer))
    }
}

fn root(name: &str) -> PathBuf {
    let r = std::env::temp_dir().join(format!("figcraft-team-keys-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&r);
    std::fs::create_dir_all(&r).unwrap();
    r
}

/// The app's preferences folder and the suite's folder for one test.
struct Folders {
    prefs: PathBuf,
    suite: PathBuf,
}

impl Folders {
    fn new(name: &str) -> Folders {
        let base = root(name);
        Folders { prefs: base.join("FigCraft"), suite: base.join("ArtCraft") }
    }

    /// The suite's account store over `keychain`, as another app (or the test) sees it.
    fn store(&self, keychain: &Memory) -> Store<Memory> {
        Store::at(Some(self.suite.clone()), keychain.clone())
    }

    /// The preferences file as it is on disk.
    fn on_disk(&self) -> String {
        std::fs::read_to_string(self.prefs.join("state.json")).unwrap_or_default()
    }

    fn teams_on_disk(&self) -> Vec<Value> {
        serde_json::from_str::<Value>(&self.on_disk())
            .ok()
            .and_then(|v| v.pointer("/prefs/teams").cloned())
            .and_then(|t| t.as_array().cloned())
            .unwrap_or_default()
    }

    /// Preferences as the app wrote them before keys moved to the keychain.
    fn write_old(&self, teams: Value) {
        std::fs::create_dir_all(&self.prefs).unwrap();
        std::fs::write(self.prefs.join("state.json"), json!({"prefs": {"theme": "dark", "teams": teams}}).to_string()).unwrap();
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        if let Some(base) = self.prefs.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

/// The window's session and its desktop services, as the app starts with `folders` and the keys
/// in `keychain`, on the scripted team server.
struct App {
    s: Session,
    svc: Desktop,
}

fn start(folders: &Folders, keychain: &Memory, server: &Arc<Mutex<Server>>) -> App {
    start_with(folders, TeamKeys::at(Some(folders.suite.clone()), keychain.clone()), server)
}

/// [`start`] with the keys in `keys`.
fn start_with<S: TokenStore + Clone + Send + 'static>(folders: &Folders, keys: TeamKeys<S>, server: &Arc<Mutex<Server>>) -> App {
    let mut svc = Desktop::load_with(Some(folders.prefs.clone()), Arc::new(Mutex::new(None)), keys);
    let mut s = Session::new();
    if let Some(prefs) = svc.prefs.clone() {
        s.prefs = prefs;
    }
    s.live.install(Box::new(Link(server.clone())));
    s.live.keys = svc.take_team_keys();
    App { s, svc }
}

impl App {
    /// Run `cmd`, then save the preferences when it asks to, as the window does.
    fn run(&mut self, cmd: &str, p: Value) -> Result<Value, String> {
        let out = self.s.execute(cmd, &p).map_err(|e| e.to_string());
        if std::mem::take(&mut self.s.live.unsaved) {
            self.svc.save_prefs(&self.s.prefs);
        }
        out
    }

    fn ok(&mut self, cmd: &str, p: Value) -> Value {
        self.run(cmd, p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
    }

    fn join(&mut self, server: &str, name: &str) -> Value {
        self.ok("team.join", json!({"link": invite_link(server, CODE), "name": name}))
    }
}

fn handle(kept: &KeyKept) -> String {
    match kept {
        KeyKept::Keychain(h) => h.clone(),
        other => panic!("not in the keychain: {other:?}"),
    }
}

#[test]
fn joining_keeps_the_key_in_the_keychain_not_the_preferences_and_a_restart_reads_it_back() {
    let folders = Folders::new("join");
    let (keychain, server) = (Memory::new(), Arc::default());
    // Someone signed in to the suite already: joining a team doesn't change that.
    let cloud = NewAccount { service: "https://cloud.example".into(), user: "u1".into(), display: "Ada".into(), ..NewAccount::default() };
    let cloud = folders.store(&keychain).sign_in(&cloud, &Secret::new("CloudTokenCloudToken01"), 1).unwrap();

    let mut app = start(&folders, &keychain, &server);
    let joined = app.join(SERVER, "Ada");
    assert_eq!((&joined["kept"], &joined["notKept"]), (&json!("keychain"), &Value::Null));
    let key = app.s.prefs.teams[0].key.clone();
    let list = folders.store(&keychain).accounts().unwrap();
    let account = list.accounts.iter().find(|a| a.id != cloud.id).cloned().expect("the team is a suite account");
    assert_eq!(
        (account.service.as_str(), account.user.as_str(), account.display.as_str()),
        ("https://team.example", "m1", "Ada in Studio"),
        "the server's web address, the member's id, and who in which team"
    );
    assert!(keychain.has(&account.id), "the key is in the keychain");
    assert_eq!(list.current().map(|a| a.id.as_str()), Some(cloud.id.as_str()), "the suite's current account stays current");
    // The preferences name the team and its account, never the key; neither does the suite's list.
    let saved = folders.teams_on_disk();
    assert_eq!((&saved[0]["member"], &saved[0]["account"]), (&json!("m1"), &json!(account.id)));
    assert!(saved[0].get("key").is_none() && !folders.on_disk().contains(&key), "{}", folders.on_disk());
    assert!(!std::fs::read_to_string(folders.suite.join("accounts.json")).unwrap().contains(&key));

    // A restart: the key comes back from the keychain and opens the team.
    let mut again = start(&folders, &keychain, &server);
    let [t] = again.s.prefs.teams.as_slice() else { panic!("{} teams", again.s.prefs.teams.len()) };
    assert_eq!((t.key.as_str(), t.kept.clone()), (key.as_str(), KeyKept::Keychain(account.id.clone())));
    assert_eq!(again.ok("team.members", json!({"team": SERVER}))["me"], "m1");
    assert_eq!(again.ok("team.list", json!({}))["teams"][0]["kept"], "keychain");
}

#[test]
fn leaving_or_the_server_refusing_the_key_forgets_it() {
    let folders = Folders::new("leave");
    let (keychain, server) = (Memory::new(), Arc::<Mutex<Server>>::default());
    let mut app = start(&folders, &keychain, &server);
    app.join(SERVER, "Ada");
    let first = handle(&app.s.prefs.teams[0].kept);
    app.ok("team.leave", json!({"team": SERVER}));
    assert!(!keychain.has(&first), "leaving takes the key out of the keychain");
    assert!(folders.store(&keychain).accounts().unwrap().get(&first).is_none(), "and the account off the suite's list");
    assert!(folders.teams_on_disk().is_empty());

    // Joining again keeps the new membership's key.
    app.join(SERVER, "Ada");
    let second = handle(&app.s.prefs.teams[0].kept);
    assert!(keychain.has(&second) && keychain.count() == 1);

    // Taken out of the team: the server no longer knows the key, which is forgotten at once; the
    // team stays listed as taken out until it is left.
    server.lock().unwrap().members.clear();
    assert!(app.run("team.members", json!({"team": SERVER})).is_err());
    assert!(!keychain.has(&second), "a key its server refuses is forgotten");
    assert_eq!(app.ok("team.list", json!({}))["teams"][0]["removed"], true);
    app.svc.save_prefs(&app.s.prefs);
    // The next start finds no key for it: it is dropped, and the person told.
    let mut again = start(&folders, &keychain, &server);
    assert!(again.s.prefs.teams.is_empty());
    let notice = again.svc.take_team_notice().unwrap_or_default();
    assert!(notice.contains("Studio") && notice.contains("join again"), "{notice}");
}

#[test]
fn a_device_link_takes_the_place_of_this_computers_membership_and_its_key() {
    let folders = Folders::new("device");
    let (keychain, server) = (Memory::new(), Arc::<Mutex<Server>>::default());
    server.lock().unwrap().members.push(("a1".into(), "Ada".into(), "AdaKeyAdaKeyAdaKey0001".into()));
    let mut app = start(&folders, &keychain, &server);
    app.join(SERVER, "Grace");
    let grace = handle(&app.s.prefs.teams[0].kept);

    // A device link for Ada: this computer is Ada in the team now, with her key only.
    server.lock().unwrap().devices.push(("DeviceCodeDeviceCode01".into(), "a1".into()));
    app.ok("team.join", json!({"link": device_link(SERVER, "DeviceCodeDeviceCode01")}));
    let ada = handle(&app.s.prefs.teams[0].kept);
    assert_eq!(app.s.prefs.teams[0].member, "a1");
    assert!(!keychain.has(&grace) && keychain.has(&ada) && keychain.count() == 1, "Grace's key went, Ada's came");

    // One more for Ada on this same computer: her account stays, with the new key.
    let before = app.s.prefs.teams[0].key.clone();
    server.lock().unwrap().devices.push(("DeviceCodeDeviceCode02".into(), "a1".into()));
    app.ok("team.join", json!({"link": device_link(SERVER, "DeviceCodeDeviceCode02")}));
    let t = &app.s.prefs.teams[0];
    assert_eq!(handle(&t.kept), ada, "the same member is the same account");
    assert!(t.key != before && keychain.has(&ada), "kept under it, the new key in place of the old");
    let again = start(&folders, &keychain, &server);
    assert_eq!(again.s.prefs.teams[0].key, t.key);
}

#[test]
fn keys_the_preferences_hold_move_into_the_keychain_at_the_first_start() {
    let folders = Folders::new("migrate");
    let (keychain, server) = (Memory::new(), Arc::<Mutex<Server>>::default());
    server.lock().unwrap().members.push(("m1".into(), "Ada".into(), OLD_KEY.into()));
    let old = json!([{"server": SERVER, "key": OLD_KEY, "team": "Studio", "member": "m1", "name": "Ada", "access": "edit", "joined": 7}]);
    folders.write_old(old.clone());

    let mut app = start(&folders, &keychain, &server);
    let t = app.s.prefs.teams[0].clone();
    assert_eq!((t.key.as_str(), t.joined), (OLD_KEY, 7), "the team as it was");
    let id = handle(&t.kept);
    assert!(keychain.has(&id), "its key is in the keychain");
    assert!(!folders.on_disk().contains(OLD_KEY), "and out of the preferences at once, before anything else saves them");
    assert_eq!(app.s.prefs.theme, "dark", "the other preferences stay");
    assert_eq!(app.ok("team.members", json!({"team": SERVER}))["me"], "m1", "the team still opens");

    // The same preferences again (a start that moved the key but couldn't write them): nothing is
    // signed in twice, and the key the keychain holds stands.
    let generation = |k: &Memory| folders.store(k).accounts().unwrap().get(&id).map(|a| a.generation);
    let was = generation(&keychain);
    folders.write_old(old);
    let again = start(&folders, &keychain, &server);
    assert_eq!((again.s.prefs.teams[0].key.as_str(), generation(&keychain)), (OLD_KEY, was));
    assert!(keychain.count() == 1 && !folders.on_disk().contains(OLD_KEY));
}

#[test]
fn with_no_keychain_old_keys_stay_where_they_were_and_a_new_team_works_for_this_run_only() {
    let folders = Folders::new("none");
    let (keychain, server) = (Memory::missing("no Secret Service on this computer"), Arc::<Mutex<Server>>::default());
    server.lock().unwrap().members.push(("m1".into(), "Ada".into(), OLD_KEY.into()));
    folders.write_old(json!([{"server": SERVER, "key": OLD_KEY, "team": "Studio", "member": "m1", "name": "Ada"}]));

    let mut app = start(&folders, &keychain, &server);
    assert_eq!(app.s.prefs.teams[0].kept, KeyKept::WithPrefs, "it can't move");
    assert_eq!(app.ok("team.members", json!({"team": SERVER}))["me"], "m1", "and keeps working");

    // A new team works now, and the join says it won't after a restart.
    let joined = app.join(OTHER, "Ada");
    assert_eq!(joined["kept"], "thisRun");
    assert!(joined["notKept"].as_str().is_some_and(|why| why.contains("Secret Service")), "{joined}");
    assert!(app.s.message.as_deref().is_some_and(|m| m.contains("join again after a restart")), "{:?}", app.s.message);
    let key = app.s.prefs.teams[1].key.clone();
    assert!(app.ok("team.members", json!({"team": OTHER}))["me"].is_string());
    // Its key isn't written anywhere, and neither is the team; the old key stays where it was.
    let disk = folders.on_disk();
    assert!(!disk.contains(&key) && !disk.contains("other.example") && disk.contains(OLD_KEY), "{disk}");
    let again = start(&folders, &keychain, &server);
    assert_eq!(again.s.prefs.teams.len(), 1, "after a restart, the old team only");
}

#[test]
fn a_keychain_that_cant_be_read_at_start_keeps_its_teams_for_a_later_one() {
    let folders = Folders::new("locked");
    let (keychain, server) = (Memory::new(), Arc::<Mutex<Server>>::default());
    let mut app = start(&folders, &keychain, &server);
    app.join(SERVER, "Ada");
    let key = app.s.prefs.teams[0].key.clone();

    let mut locked = start(&folders, &Memory::refusing("the keychain is locked"), &server);
    assert!(locked.s.prefs.teams.is_empty(), "not opened this run");
    let notice = locked.svc.take_team_notice().unwrap_or_default();
    assert!(notice.contains("can't be opened this run") && notice.contains("locked"), "{notice}");
    // Saving meanwhile keeps the team's record as it was.
    locked.s.prefs.theme = "light".into();
    locked.svc.save_prefs(&locked.s.prefs);
    assert_eq!(folders.teams_on_disk().len(), 1);

    let open = start(&folders, &keychain, &server);
    assert_eq!((open.s.prefs.teams.len(), open.s.prefs.theme.as_str()), (1, "light"));
    assert_eq!(open.s.prefs.teams[0].key, key, "back, with its key");
}

/// A keychain that is locked until the test opens it.
#[derive(Clone)]
struct Lockable {
    keys: Memory,
    locked: Arc<std::sync::atomic::AtomicBool>,
}

impl Lockable {
    fn check(&self) -> Result<(), String> {
        if self.locked.load(std::sync::atomic::Ordering::SeqCst) { Err("the keychain is locked".into()) } else { Ok(()) }
    }
}

impl TokenStore for Lockable {
    fn available(&self) -> Result<(), String> {
        self.check()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.check()?;
        self.keys.get(handle)
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.check()?;
        self.keys.put(handle, token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.check()?;
        self.keys.remove(handle)
    }
}

/// A team set aside at start (a locked keychain) that a team joined later on the same server took
/// the place of doesn't come back when that one is left.
#[test]
fn a_team_set_aside_and_replaced_since_doesnt_come_back_when_the_new_one_is_left() {
    let folders = Folders::new("replaced");
    let (keychain, server) = (Memory::new(), Arc::<Mutex<Server>>::default());
    let mut app = start(&folders, &keychain, &server);
    app.join(SERVER, "Ada");
    app.svc.save_prefs(&app.s.prefs);
    // Locked at start: Ada's team is set aside. Opened later, the person joins again as Bo, then
    // leaves.
    let lockable = Lockable { keys: keychain.clone(), locked: Arc::new(true.into()) };
    let mut locked = start_with(&folders, TeamKeys::at(Some(folders.suite.clone()), lockable.clone()), &server);
    assert!(locked.s.prefs.teams.is_empty());
    lockable.locked.store(false, std::sync::atomic::Ordering::SeqCst);
    locked.join(SERVER, "Bo");
    locked.ok("team.leave", json!({"team": SERVER}));
    assert!(folders.teams_on_disk().is_empty(), "{:?}", folders.teams_on_disk());
    assert!(start(&folders, &keychain, &server).s.prefs.teams.is_empty(), "Ada's team doesn't come back");
}

/// Two app processes on the same preferences: each save writes only its own changes, team by team,
/// so neither loses a team the other joined, and a team one of them left stays gone.
#[test]
fn two_app_processes_keep_each_others_teams_and_leaving_stays_left() {
    let folders = Folders::new("two-processes");
    let (keychain, server) = (Memory::new(), Arc::<Mutex<Server>>::default());
    let mut a = start(&folders, &keychain, &server);
    let mut b = start(&folders, &keychain, &server);
    a.join(SERVER, "Ada");
    b.join(OTHER, "Bo");
    let servers = || folders.teams_on_disk().iter().map(|t| t["server"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>();
    assert_eq!(servers().len(), 2, "b's save kept a's team: {:?}", servers());

    // Saving something else from a, which never heard of b's team, keeps it.
    a.s.prefs.theme = "light".into();
    a.svc.save_prefs(&a.s.prefs);
    assert!(servers().contains(&OTHER.to_string()), "{:?}", servers());

    // b leaves its team: a's next save doesn't bring it back, and a's team stays.
    b.ok("team.leave", json!({"team": OTHER}));
    a.svc.save_prefs(&a.s.prefs);
    assert_eq!(servers(), [SERVER.to_string()]);
    let again = start(&folders, &keychain, &server);
    assert_eq!(again.s.prefs.teams.iter().map(|t| t.server.as_str()).collect::<Vec<_>>(), [SERVER]);
}

/// The address forms a team server's account takes: only `https` and this computer's own `http`
/// are ones the suite keeps keys for.
#[test]
fn a_team_servers_account_is_its_web_address() {
    use crate::team_keys::service;
    use craft_suite_account::accounts::allowed_service_base;
    for (server, web) in [
        ("wss://Team.Example:443/", "https://team.example"),
        ("wss://team.example:8443/studio/?cert=abc", "https://team.example:8443/studio"),
        ("ws://127.0.0.1:47900/", "http://127.0.0.1:47900"),
        ("ws://localhost/", "http://localhost:80"),
    ] {
        assert_eq!(service(server).as_deref(), Some(web), "{server}");
        assert!(allowed_service_base(web), "{web}");
    }
    assert!(!allowed_service_base(&service("ws://192.168.1.20:47900/").unwrap()), "a plain ws:// server elsewhere isn't");
    assert_eq!(service("https://team.example/"), None);
}

/// A Nightly signed in as the same member keeps its key apart from the stable app's, in the same
/// keychain: forgetting the team there leaves the stable app's key, and its team, alone.
#[test]
fn a_nightlys_keys_are_its_own_and_forgetting_one_leaves_the_stable_apps_alone() {
    let (stable, nightly) = (Folders::new("stable"), Folders::new("nightly"));
    let (keychain, server) = (Memory::new(), Arc::<Mutex<Server>>::default());
    let mut app = start(&stable, &keychain, &server);
    app.join(SERVER, "Ada");
    app.svc.save_prefs(&app.s.prefs);
    // The same member on a Nightly, with its own profile, by a device link.
    server.lock().unwrap().devices.push(("DeviceCodeDeviceCode01".into(), "m1".into()));
    let keys = TeamKeys::profiled(Some(nightly.suite.clone()), keychain.clone(), Some(&nightly.prefs));
    let mut night = start_with(&nightly, keys, &server);
    night.ok("team.join", json!({"link": device_link(SERVER, "DeviceCodeDeviceCode01")}));
    assert_eq!(keychain.count(), 2, "a key each");
    // The Nightly forgets the team without reaching its server.
    server.lock().unwrap().offline = true;
    night.ok("team.leave", json!({"team": SERVER, "forget": true}));
    let again = start(&stable, &keychain, &server);
    assert_eq!(again.s.prefs.teams.len(), 1, "the stable app's key is still there");
}
