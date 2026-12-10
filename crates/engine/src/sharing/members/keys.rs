//! Where a member's key is kept between runs (RFC-0025, "Suite accounts and tokens").
//!
//! With the preferences unless the app keeps keys elsewhere: the browser keeps its teams, keys and
//! all, in the page's storage, since a browser has no keychain (RFC-0025 §6 leaves web builds out).
//! The desktop app installs a [`KeyStore`] ([`Lives::keys`](crate::live::Lives::keys)): the
//! system's keychain, through the Craft suite's shared account store. A team's record in the
//! preferences then holds no key, only the handle of the account the key is kept under
//! (`account`), and the app puts the key back when it reads them.
//!
//! The store hears of each key as it comes and goes: joining keeps one (a device link's membership
//! taking the place of the one this computer had forgets that one first), and leaving forgets it,
//! as does the server saying it isn't a member's. A key the store can't keep (no keychain, a locked
//! one, a server it keeps no keys for) works for this run only: the join says so, and the team isn't
//! written to the preferences at all, so the key never lands there either.

use figcraft_collab::message::Access;
use serde::{Serialize, Serializer};

use super::JoinedTeam;
use crate::Session;
use crate::online::same_server;

/// Where a team's key is kept between runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum KeyKept {
    /// With the preferences (the browser's page storage; the desktop app's preferences file
    /// before its keys moved to the keychain, and while they can't).
    #[default]
    WithPrefs,
    /// In the app's key store (the system's keychain), under this account handle: the preferences
    /// name the team and the handle, not the key.
    Keychain(String),
    /// Nowhere: the store couldn't keep it, so it works for this run only and the team isn't
    /// written to the preferences.
    ThisRun,
}

impl KeyKept {
    /// As `team.list` and `team.join` say it.
    pub fn id(&self) -> &'static str {
        match self {
            KeyKept::WithPrefs => "preferences",
            KeyKept::Keychain(_) => "keychain",
            KeyKept::ThisRun => "thisRun",
        }
    }
}

/// Keeps the members' keys apart from the preferences: the desktop app's keychain. The engine tells
/// it each change the moment it happens.
pub trait KeyStore: Send {
    /// Keep `team`'s key: the handle it is kept under, or why it can't be (it then works for this
    /// run only). Keeping a key for an account the store holds already replaces that one's.
    fn keep(&mut self, team: &JoinedTeam) -> std::result::Result<String, String>;
    /// Forget the key kept under `handle` (gone already is done), or say why it couldn't be.
    fn forget(&mut self, handle: &str) -> std::result::Result<(), String>;
}

/// A team's record as the preferences keep it: the key only when it is kept with them, the
/// account's handle when it is in the keychain.
#[derive(Serialize)]
struct Stored<'a> {
    server: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<&'a str>,
    team: &'a str,
    member: &'a str,
    name: &'a str,
    web: &'a str,
    access: Access,
    admin: bool,
    joined: u64,
}

impl Serialize for JoinedTeam {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let (key, account) = match &self.kept {
            KeyKept::WithPrefs => (Some(self.key.as_str()), None),
            KeyKept::Keychain(handle) => (None, Some(handle.as_str())),
            KeyKept::ThisRun => (None, None),
        };
        Stored {
            server: &self.server,
            key,
            account,
            team: &self.team,
            member: &self.member,
            name: &self.name,
            web: &self.web,
            access: self.access,
            admin: self.admin,
            joined: self.joined,
        }
        .serialize(s)
    }
}

/// Writes the teams as the preferences keep them: one whose key is kept for this run only is left
/// out.
pub(crate) fn write<S: Serializer>(teams: &[JoinedTeam], s: S) -> std::result::Result<S::Ok, S::Error> {
    s.collect_seq(teams.iter().filter(|t| t.kept != KeyKept::ThisRun))
}

impl Session {
    /// Keep `team`'s key with the app's store when it has one (`team.kept` says where it went):
    /// why it works for this run only, when it does.
    pub(super) fn keep_key(&mut self, team: &mut JoinedTeam) -> Option<String> {
        let Some(store) = self.live.keys.as_mut() else {
            team.kept = KeyKept::WithPrefs;
            return None;
        };
        match store.keep(team) {
            Ok(handle) => {
                team.kept = KeyKept::Keychain(handle);
                None
            }
            Err(why) => {
                team.kept = KeyKept::ThisRun;
                Some(why)
            }
        }
    }

    /// Forget the key `kept` says is in the app's store: why it couldn't be, if it couldn't.
    pub(super) fn forget_key(&mut self, kept: &KeyKept) -> Option<String> {
        let (KeyKept::Keychain(handle), Some(store)) = (kept, self.live.keys.as_mut()) else { return None };
        store.forget(handle).err()
    }

    /// The server said team `server`'s key isn't a member's any more: the store forgets it, and one
    /// kept with the preferences is no longer written there. The team stays listed, taken out,
    /// until `team.leave`; the next start finds no key for it.
    pub(super) fn key_refused(&mut self, server: &str) {
        let Some(team) = self.prefs.teams.iter_mut().find(|t| same_server(&t.server, server)) else { return };
        if team.kept == KeyKept::WithPrefs {
            team.kept = KeyKept::ThisRun;
            self.live.unsaved = true;
            return;
        }
        let kept = team.kept.clone();
        if let Some(why) = self.forget_key(&kept) {
            log::warn!("team keys: a key its server no longer takes couldn't be taken out of the keychain: {why}");
        }
    }
}
