//! Team members' keys in the system's keychain (RFC-0025, "Suite accounts and tokens"), through the
//! Craft suite's shared account store (`craft-suite-account`), never in the preferences file beside
//! the settings.
//!
//! Each team this computer is a member of is one suite account: its service is the team server's
//! address in its web form ([`service`]: `wss://host/` is `https://host`, `ws://127.0.0.1:47900/` is
//! `http://127.0.0.1:47900`), its user the member's id, its token the member's key, and it shows as
//! "<member name> in <team name>". The preferences keep the team (its server, the team's and the
//! member's names, the member's id and access) with the account's handle (`account`), and
//! [`TeamKeys::open`] puts each key back as they are read.
//!
//! - Joining keeps the key ([`Store::sign_in`]); joining again, or with a device link for the same
//!   member, replaces it. Joining a team isn't choosing the suite's account: the one that was
//!   current stays so.
//! - Leaving, a device link's membership taking the place of this computer's, and the server saying
//!   the key isn't a member's forget it ([`Store::discard`]: the keychain entry and the account).
//! - A member's key never refreshes, so [`Store::update_token`] has no use here. [`Store::shared`]
//!   answers for the suite's current account only, so a team's key is read by its handle, after
//!   the same checks ([`TeamKeys::read`]).
//! - Keys the preferences still hold (written before this) move into the keychain at the first
//!   start that can write it, and leave the file at once. Where it can't (no keychain, a locked one,
//!   a plain `ws://` server other than this computer, which the suite keeps no keys for), they stay
//!   where they are, working, and the log says so: taking them out would sign the person out of
//!   their teams. That is `craft_suite_account::migrate`'s rule; its `adopt` takes over a session
//!   file of an app's own, not records inside the preferences.
//! - With no keychain, a team joined works for this run only ([`KeyKept::ThisRun`]) and the join
//!   says so: the crate has no encrypted-file fallback at this revision.
//! - A Nightly keeps its account list in its profile, and its keychain entries under handles of its
//!   own ([`Profiled`]): what it forgets is never the stable app's key for the same member.
//! - A team whose key can't be read at start (a locked keychain) isn't opened this run, and its
//!   record stays in the preferences as it was ([`Opened::away`]), so it comes back once the
//!   keychain opens. One whose account is gone (forgotten by another window, deleted in the
//!   keychain's own window, refused by its server) is dropped, and the person is told.

use std::path::{Path, PathBuf};

use craft_suite_account::{Keychain, NewAccount, Secret, Store, TokenStore, accounts, paths};
use figcraft_engine::Prefs;
use figcraft_engine::figcraft_collab::address::Address;
use figcraft_engine::members::{JoinedTeam, KeyKept, KeyStore};
use figcraft_engine::online::same_server;
use serde_json::Value;

/// The suite's account store, for team keys.
pub struct TeamKeys<S: TokenStore = Keychain> {
    store: Store<S>,
    /// The token store the account store writes through, to read a team's key by its handle
    /// (`Keychain` is the platform's; a `Memory` copy shares its entries).
    tokens: S,
}

impl TeamKeys<Profiled<Keychain>> {
    /// The suite folder for this platform and the platform's keychain, as [`Store::open`] has them.
    /// A Nightly keeps its account list in its own profile instead, as it keeps the suite's fonts,
    /// and its keychain entries under handles of its own ([`Profiled`]).
    pub fn system() -> Self {
        let root = crate::launch_profile::current().root();
        let dir = match root {
            Some(root) => Some(root.join(crate::profile_root::ACCOUNTS)),
            None => paths::resolve(&paths::Probe::default()).dir,
        };
        TeamKeys::profiled(dir, Keychain, root)
    }
}

/// A token store whose entries a Nightly profile keeps apart: under the profile's own handles, so
/// a key it forgets (leaving a team, a key its server refuses) is never the stable app's, or another
/// profile's, for the same member. The stable app's are the suite's own handles.
#[derive(Clone, Debug, Default)]
pub struct Profiled<S> {
    tokens: S,
    /// What a handle is prefixed with in `tokens` (empty: the suite's own handles).
    prefix: String,
}

impl<S> Profiled<S> {
    fn entry(&self, handle: &str) -> String {
        format!("{}{handle}", self.prefix)
    }
}

impl<S: TokenStore> TokenStore for Profiled<S> {
    fn available(&self) -> Result<(), String> {
        self.tokens.available()
    }
    fn get(&self, handle: &str) -> Result<Option<Secret>, String> {
        self.tokens.get(&self.entry(handle))
    }
    fn put(&self, handle: &str, token: &Secret) -> Result<(), String> {
        self.tokens.put(&self.entry(handle), token)
    }
    fn remove(&self, handle: &str) -> Result<(), String> {
        self.tokens.remove(&self.entry(handle))
    }
}

/// What the keychain has for a team.
#[derive(Debug)]
enum Found {
    Key(Secret),
    /// No account for it, or one that isn't this team's: its key is gone from this computer.
    Gone,
    /// The keychain (or the suite folder) couldn't be read now, and why.
    Unreadable(String),
}

/// What reading the preferences' teams found ([`TeamKeys::open`]).
#[derive(Debug, Default)]
pub struct Opened {
    /// The teams whose key the keychain gave back or took over, by server, with the handle of the
    /// account it is kept under.
    pub kept: Vec<(String, String)>,
    /// The records of teams whose key the keychain couldn't give back this run, as the preferences
    /// have them: every save writes them back unchanged.
    pub away: Vec<Value>,
    /// How many keys moved from the preferences into the keychain: the preferences are written
    /// again at once, without them.
    pub moved: usize,
    /// What to tell the person, once.
    pub notice: Option<String>,
}

/// The web form of a team server's address, as its account's service: `https://` for `wss://`,
/// `http://` for `ws://`, the host in lower case (an `https` one without its default port) and the
/// path without a closing slash; a certificate pin is left out. `None`: not a server address.
pub fn service(server: &str) -> Option<String> {
    let a = Address::split(server).ok()?;
    let host = a.host.to_ascii_lowercase();
    let (scheme, host) = if a.secure { ("https", host.strip_suffix(":443").map_or_else(|| host.clone(), str::to_string)) } else { ("http", host) };
    Some(format!("{scheme}://{host}{}", a.path.trim_end_matches('/')))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl<S: TokenStore + Clone> TeamKeys<S> {
    /// The account store in the suite folder `dir` (`None`: it keeps nothing), with the token
    /// store `tokens`.
    pub fn at(dir: Option<PathBuf>, tokens: S) -> Self {
        TeamKeys { store: Store::at(dir, tokens.clone()), tokens }
    }

    /// [`at`](Self::at) for the profile at `profile` (a Nightly's root; `None`: the stable app):
    /// a profile's keys are under handles of its own in `tokens` ([`Profiled`]).
    pub fn profiled(dir: Option<PathBuf>, tokens: S, profile: Option<&Path>) -> TeamKeys<Profiled<S>> {
        let prefix = profile.map(|root| format!("figcraft-nightly {}#", root.display())).unwrap_or_default();
        TeamKeys::at(dir, Profiled { tokens, prefix })
    }

    /// Keep `key` as the account of member `member` (going by `display`) on `server`: its handle,
    /// or why the keychain can't keep it.
    fn sign_in(&self, server: &str, member: &str, display: String, key: &str, now: i64) -> Result<String, String> {
        let service = service(server).ok_or("its server's address can't be read")?;
        if !accounts::allowed_service_base(&service) {
            return Err("the keychain keeps keys only for wss:// servers and this computer's own".into());
        }
        self.store.usable().map_err(|e| e.to_string())?;
        let current = self.store.accounts().ok().and_then(|list| list.current().map(|a| a.id.clone()));
        let new = NewAccount { service, user: member.to_string(), display, email: None, linked: false };
        let account = self.store.sign_in(&new, &Secret::new(key), now).map_err(|e| e.to_string())?;
        // A sign-in makes its account the suite's current one: a team isn't that, so the account
        // that was current stays so.
        if let Some(id) = current.filter(|id| *id != account.id)
            && let Err(e) = self.store.set_active(&id)
        {
            log::warn!("team keys: the suite's current account couldn't be kept current: {e}");
        }
        Ok(account.id)
    }

    /// Keep `team`'s key ([`KeyStore::keep`]).
    fn keep_team(&self, team: &JoinedTeam, now: i64) -> Result<String, String> {
        self.sign_in(&team.server, &team.member, display(&team.name, &team.member, &team.team), &team.key, now)
    }

    /// The key kept under `handle` for member `member` on `server`. It comes back only after the
    /// checks [`Store::shared`] makes for the suite's current account, and only when the account is
    /// this team's, so the key only ever goes to the server its account names.
    fn read(&self, handle: &str, server: &str, member: &str) -> Found {
        if let Err(e) = self.store.usable() {
            return Found::Unreadable(e.to_string());
        }
        let list = match self.store.accounts() {
            Ok(list) => list,
            Err(e) => return Found::Unreadable(e.to_string()),
        };
        let Some(account) = list.get(handle) else { return Found::Gone };
        if accounts::validate_target(account).is_err() || service(server).as_deref() != Some(account.service.as_str()) || account.user != member {
            return Found::Gone;
        }
        match self.tokens.get(handle) {
            Ok(Some(key)) => Found::Key(key),
            Ok(None) => Found::Gone,
            Err(why) => Found::Unreadable(why),
        }
    }

    /// Move a key the preferences still hold into the keychain: the account's handle, and the key
    /// the keychain holds for it already when it did (that one stands, as
    /// `craft_suite_account::migrate::adopt` has it: a start that wrote the keychain but not the
    /// preferences). Why not, when it can't.
    fn take_over(&self, server: &str, member: &str, display: String, key: &str, now: i64) -> Result<(String, Option<Secret>), String> {
        if let Some(service) = service(server).filter(|s| accounts::allowed_service_base(s)) {
            let handle = accounts::handle(&service, member);
            if let Found::Key(kept) = self.read(&handle, server, member) {
                return Ok((handle, Some(kept)));
            }
        }
        self.sign_in(server, member, display, key, now).map(|handle| (handle, None))
    }

    /// Put each team's key back in `teams` (the preferences' list, as read), from the keychain, and
    /// move the keys still kept there into it. A team whose account is gone is dropped; one the
    /// keychain can't be read for now is set aside ([`Opened::away`]).
    pub fn open(&self, teams: &mut Value, now: i64) -> Opened {
        let mut opened = Opened::default();
        let Some(list) = teams.as_array_mut() else { return opened };
        let (mut gone, mut away, mut stayed) = (Vec::new(), None, (0, None));
        list.retain_mut(|record| {
            let text = |k: &str| record.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let (server, member, team, name, key) = (text("server"), text("member"), text("team"), text("name"), text("key"));
            if !key.is_empty() {
                match self.take_over(&server, &member, display(&name, &member, &team), &key, now) {
                    Ok((handle, kept)) => {
                        if let Some(kept) = kept {
                            record["key"] = Value::from(kept.expose());
                        }
                        opened.kept.push((server, handle));
                        opened.moved += 1;
                    }
                    Err(why) => stayed = (stayed.0 + 1, Some(why)),
                }
                return true;
            }
            let handle = record.get("account").and_then(Value::as_str).map(str::to_string);
            let Some(handle) = handle.or_else(|| service(&server).map(|s| accounts::handle(&s, &member))) else {
                // Not a team (the preferences skip it).
                return true;
            };
            match self.read(&handle, &server, &member) {
                Found::Key(key) => {
                    record["key"] = Value::from(key.expose());
                    opened.kept.push((server, handle));
                    true
                }
                Found::Gone => {
                    gone.push(if team.is_empty() { figcraft_engine::online::server_host(&server).to_string() } else { team });
                    false
                }
                Found::Unreadable(why) => {
                    opened.away.push(record.clone());
                    away = Some(why);
                    false
                }
            }
        });
        if opened.moved > 0 {
            log::info!("team keys: {} moved from the preferences into the keychain", opened.moved);
        }
        if let (n, Some(why)) = stayed {
            log::warn!("team keys: {n} stay in the preferences, working, as they were: {why}");
        }
        let mut notice = Vec::new();
        if !gone.is_empty() {
            log::warn!("team keys: {} teams dropped: their keys are no longer in the keychain", gone.len());
            notice.push(format!("This computer no longer has your key for {}: join again with a new invitation", gone.join(", ")));
        }
        if let Some(why) = away {
            log::warn!("team keys: {} teams set aside for this run: {why}", opened.away.len());
            let n = opened.away.len();
            notice.push(format!(
                "{n} of your teams can't be opened this run, the keychain couldn't be read ({why}). {} back once it can",
                if n == 1 { "It comes" } else { "They come" }
            ));
        }
        opened.notice = (!notice.is_empty()).then(|| notice.join(". "));
        opened
    }
}

/// How a team's account shows in the suite: "<member name> in <team name>".
fn display(name: &str, member: &str, team: &str) -> String {
    format!("{} in {team}", if name.is_empty() { member } else { name })
}

/// Say where each team's key is kept, as [`TeamKeys::open`] found it: in the keychain for those it
/// gave back or took over, with the preferences for the rest.
pub fn mark(prefs: &mut Prefs, opened: &Opened) {
    for t in &mut prefs.teams {
        if let Some((_, handle)) = opened.kept.iter().find(|(server, _)| same_server(server, &t.server)) {
            t.kept = KeyKept::Keychain(handle.clone());
        }
    }
}

/// The records in `away` ([`Opened::away`]) for servers `prefs` doesn't write a team for itself.
pub fn still_away<'a>(away: &'a [Value], prefs: &'a Prefs) -> impl Iterator<Item = &'a Value> {
    away.iter().filter(|r| {
        let server = r.get("server").and_then(Value::as_str).unwrap_or_default();
        !prefs.teams.iter().any(|t| t.kept != KeyKept::ThisRun && same_server(&t.server, server))
    })
}

impl<S: TokenStore + Clone + Send> KeyStore for TeamKeys<S> {
    fn keep(&mut self, team: &JoinedTeam) -> Result<String, String> {
        self.keep_team(team, now())
    }

    fn forget(&mut self, handle: &str) -> Result<(), String> {
        self.store.discard(handle).map_err(|e| e.to_string())
    }
}
