//! What the page keeps across reloads, in the browser's local storage: your name (Preferences ▸
//! Your name), so a reload or a later visit joins live sessions and comments as you, the keys you
//! chose in the Keyboard shortcuts panel, your board timer music (which loop, how loud, muted), and
//! the teams this browser is a member of, with their keys (Home ▸ Teams), so it stays a member
//! after a reload.

use figcraft_engine::online::same_server;
use figcraft_engine::timer_music::TimerMusic;
use figcraft_engine::{Prefs, Session};
use serde_json::{Value, json};

/// Put back the name the page kept, checked as one typed in Preferences: the page's
/// storage is anyone's to change.
pub fn restore_name(session: &mut Session, kept: Option<String>) {
    if let Some(name) = kept
        && let Err(e) = session.execute("pref.userName", &json!({"name": name}))
    {
        log::warn!("the kept name wasn't used: {e}");
    }
}

/// The timer music settings as the page keeps them.
pub fn timer_music(m: &TimerMusic) -> String {
    json!({"track": m.track.id(), "volume": m.volume, "muted": m.muted}).to_string()
}

/// Put back the timer music the page kept, checked as `board.timerMusic` checks it; anything it
/// refuses leaves the default.
pub fn restore_timer_music(session: &mut Session, kept: Option<String>) {
    let Some(kept) = kept.and_then(|k| serde_json::from_str::<Value>(&k).ok()).filter(Value::is_object) else { return };
    let before = session.prefs_unsaved;
    if let Err(e) = session.execute("board.timerMusic", &kept) {
        log::warn!("the kept timer music wasn't used: {e}");
    }
    // Read back, not changed: nothing new to keep.
    session.prefs_unsaved = before;
}

/// The timer music this page last read from the storage or wrote to it. A save writes it only
/// when it changed here, so a page left open since before another tab muted the music doesn't
/// turn it back on when it keeps some other preference.
pub struct KeptTimerMusic {
    last: String,
}

impl KeptTimerMusic {
    /// What the page has once it put back the kept music.
    pub fn new(prefs: &Prefs) -> Self {
        Self { last: timer_music(&prefs.timer_music) }
    }

    /// What to write now: `None` when nothing changed here.
    pub fn changed(&self, prefs: &Prefs) -> Option<String> {
        let now = timer_music(&prefs.timer_music);
        (now != self.last).then_some(now)
    }

    /// The storage holds `kept` now.
    pub fn written(&mut self, kept: String) {
        self.last = kept;
    }
}

/// Your own keys as the page keeps them: a shortcuts file, as Save… writes it. `None`: every
/// command has its default keys, so nothing is kept (the stored copy goes).
pub fn shortcuts(prefs: &Prefs) -> Option<String> {
    (!prefs.shortcuts.is_empty()).then(|| figcraft_engine::keymap::shortcuts_file(&prefs.shortcuts).to_string())
}

/// Put back the keys the page kept, checked as Load… checks a file (the page's storage is anyone's
/// to change): what this version can't use is left out, and the answer says each entry left out
/// and why. The keys are taken as they were kept, no key moving between commands, so a command
/// reset to a default key another command has stays as it was. Called before the app is made, so
/// its first frame already has the keys.
pub fn restore_shortcuts(session: &mut Session, kept: Option<String>) -> Vec<String> {
    let Some(text) = kept else { return Vec::new() };
    match figcraft_engine::keymap::read_kept_shortcuts(&text) {
        Ok((keys, left_out)) => {
            session.prefs.shortcuts = keys;
            figcraft_engine::keymap::set_custom(&session.prefs.shortcuts);
            left_out
        }
        Err(e) => {
            log::warn!("the kept shortcuts weren't used: {e}");
            Vec::new()
        }
    }
}

/// The teams this browser is a member of, as the page keeps them (JSON, as the preferences keep
/// them, keys included: the page installs no key store, so each key is kept with them,
/// `KeyKept::WithPrefs`; a browser has no keychain, RFC-0025 §6). `None`: no team, so nothing is
/// kept (the stored copy goes).
pub fn teams(prefs: &Prefs) -> Option<String> {
    (!prefs.teams.is_empty()).then(|| serde_json::to_string(&prefs.teams).unwrap_or_default())
}

/// Put back the teams the page kept, checked as the preferences are read (the page's storage is
/// anyone's to change): whatever isn't a usable record is left out.
pub fn restore_teams(session: &mut Session, kept: Option<String>) {
    let Some(v) = kept.and_then(|k| serde_json::from_str::<serde_json::Value>(&k).ok()) else { return };
    session.prefs.teams = figcraft_engine::members::read_value(&v);
}

/// The teams this page last read from the storage or wrote to it: a save writes only what changed
/// here, team by team, into what the storage holds then, so a page left open since before another
/// tab joined or left a team keeps that tab's change (and its key) when it saves its own.
pub struct KeptTeams {
    last: Option<String>,
}

/// The records of a kept list (none for anything else).
fn records(list: Option<&str>) -> Vec<Value> {
    list.and_then(|l| serde_json::from_str::<Value>(l).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// The server a kept record names.
fn server(record: &Value) -> &str {
    record.get("server").and_then(Value::as_str).unwrap_or_default()
}

impl KeptTeams {
    /// What the page has once it put back the kept teams.
    pub fn new(prefs: &Prefs) -> Self {
        Self { last: teams(prefs) }
    }

    /// What the storage entry should become now that it holds `stored` (another tab may have
    /// changed it): `None`, nothing to write (no change here); `Some(None)`, remove it;
    /// `Some(Some(list))`, write the list. This page's changes go into `stored` team by team: a
    /// team joined or changed here takes the place of the one on its server, one left here goes,
    /// and the rest stay as stored.
    pub fn changed(&self, prefs: &Prefs, stored: Option<&str>) -> Option<Option<String>> {
        let now = teams(prefs);
        if now == self.last {
            return None;
        }
        let (before, after) = (records(self.last.as_deref()), records(now.as_deref()));
        let mut kept = records(stored);
        for gone in before.iter().filter(|b| !after.iter().any(|a| same_server(server(a), server(b)))) {
            kept.retain(|k| !same_server(server(k), server(gone)));
        }
        for team in after.iter().filter(|a| !before.contains(a)) {
            match kept.iter_mut().find(|k| same_server(server(k), server(team))) {
                Some(k) => *k = team.clone(),
                None => kept.push(team.clone()),
            }
        }
        Some((!kept.is_empty()).then(|| Value::Array(kept).to_string()))
    }

    /// This page's changes are in the storage now.
    pub fn written(&mut self, prefs: &Prefs) {
        self.last = teams(prefs);
    }
}

/// The shortcuts this page last read from the storage or wrote to it. A save writes them only
/// when they changed here, so a page left open since before another tab changed the keys doesn't
/// put its own back when it keeps some other preference.
pub struct KeptShortcuts {
    last: Option<String>,
}

impl KeptShortcuts {
    /// What the page has once it put back the kept keys.
    pub fn new(prefs: &Prefs) -> Self {
        Self { last: shortcuts(prefs) }
    }

    /// What the storage entry should become now: `None`, nothing to write (no change here);
    /// `Some(None)`, remove it; `Some(Some(file))`, write the file.
    pub fn changed(&self, prefs: &Prefs) -> Option<Option<String>> {
        let now = shortcuts(prefs);
        (now != self.last).then_some(now)
    }

    /// The storage holds `kept` now.
    pub fn written(&mut self, kept: Option<String>) {
        self.last = kept;
    }
}

#[cfg(test)]
mod tests {
    use figcraft_engine::timer_music::TimerMusic;
    use figcraft_engine::{Session, keymap};
    use serde_json::json;

    use super::{
        KeptShortcuts, KeptTeams, KeptTimerMusic, restore_name, restore_shortcuts, restore_teams, restore_timer_music, shortcuts,
        teams, timer_music,
    };

    /// The keymap's own keys are one table for the whole process here: tests that change them take
    /// turns.
    fn keymap_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A mute kept by one page is there on the next; junk in the storage leaves the default.
    #[test]
    fn the_timer_music_survives_a_reload() {
        let mut before = Session::new();
        before.execute("board.timerMusic", &json!({"track": "upbeat", "volume": 0.3, "muted": true})).unwrap();
        let mut after = Session::new();
        restore_timer_music(&mut after, Some(timer_music(&before.prefs.timer_music)));
        assert_eq!(after.prefs.timer_music, before.prefs.timer_music);
        for junk in ["", "loud", "[1]", r#"{"track": "polka", "muted": true}"#] {
            let mut fresh = Session::new();
            restore_timer_music(&mut fresh, Some(junk.into()));
            assert_eq!(fresh.prefs.timer_music, TimerMusic::default(), "{junk}");
        }
    }

    /// A page saves its timer music only when it changed there: keeping another preference from a
    /// page opened before another tab muted the music leaves the mute in the storage.
    #[test]
    fn a_stale_page_leaves_another_tabs_mute_alone() {
        // A page opened before another tab muted the music keeps your name: the music isn't written.
        let mut stale = Session::new();
        let mut kept = KeptTimerMusic::new(&stale.prefs);
        let mut other = Session::new();
        let other_kept = KeptTimerMusic::new(&other.prefs);
        other.execute("board.timerMusic", &json!({"muted": true})).unwrap();
        assert!(other_kept.changed(&other.prefs).is_some(), "the other tab writes its mute");
        stale.execute("pref.userName", &json!({"name": "Alice"})).unwrap();
        assert_eq!(kept.changed(&stale.prefs), None, "only the name changed");

        // A change of its own is written once.
        stale.execute("board.timerMusic", &json!({"volume": 0.2})).unwrap();
        let mine = kept.changed(&stale.prefs).expect("the volume changed here");
        kept.written(mine);
        assert_eq!(kept.changed(&stale.prefs), None, "written once");
    }

    /// What one page kept, the next one restores; junk in the storage is cleaned like typing.
    #[test]
    fn the_name_survives_a_reload() {
        let mut before = Session::new();
        before.execute("pref.userName", &json!({"name": "  Alice "})).unwrap();
        let kept = before.prefs.user_name.clone();
        let mut after = Session::new();
        restore_name(&mut after, Some(kept));
        assert_eq!(after.prefs.user_name, "Alice");
        let mut fresh = Session::new();
        restore_name(&mut fresh, None);
        assert_eq!(fresh.prefs.user_name, Session::new().prefs.user_name, "nothing kept: the default");
        restore_name(&mut fresh, Some(format!("Bob\u{7}{}", "x".repeat(500))));
        assert!(fresh.prefs.user_name.starts_with("Bobx") && fresh.prefs.user_name.chars().count() == 64);
    }

    /// A key recorded, a key reset to its default and Reset all in one page are what the next page
    /// has; entries this version can't use are left out and counted.
    #[test]
    fn the_shortcuts_survive_a_reload() {
        let _turn = keymap_lock();
        keymap::set_custom(&Default::default());
        let reload = |before: &Session| {
            keymap::set_custom(&Default::default());
            let mut after = Session::new();
            let left_out = restore_shortcuts(&mut after, shortcuts(&before.prefs));
            (after, left_out)
        };
        let mut before = Session::new();
        before.execute("pref.shortcut", &json!({"id": "file.versionHistory", "keys": ["Alt+Shift+F9"]})).unwrap();
        before.execute("pref.shortcut", &json!({"id": "view.rulers", "keys": []})).unwrap();
        let (after, left_out) = reload(&before);
        assert_eq!(after.prefs.shortcuts, before.prefs.shortcuts);
        assert!(left_out.is_empty(), "{left_out:?}");
        assert!(keymap::is_custom("file.versionHistory") && keymap::is_custom("view.rulers"), "the keymap has them at once");

        // Back to its default: no longer kept, the other one still is.
        before.execute("pref.shortcut", &json!({"id": "view.rulers", "reset": true})).unwrap();
        let (after, _) = reload(&before);
        assert!(!after.prefs.shortcuts.contains_key("view.rulers") && after.prefs.shortcuts.contains_key("file.versionHistory"));
        assert!(!keymap::is_custom("view.rulers"));

        // Reset all: nothing kept, and the next page has every default.
        before.execute("pref.shortcutsReset", &json!({})).unwrap();
        assert_eq!(shortcuts(&before.prefs), None);
        let (after, _) = reload(&before);
        assert!(after.prefs.shortcuts.is_empty() && keymap::custom().is_empty());

        // Storage changed by hand: an unknown command and a junk key are left out and counted, the rest is used.
        let mut after = Session::new();
        let edited = r#"{"format": "figcraft.shortcuts", "version": 1, "shortcuts": {"no.such": ["Alt+Shift+F8"], "file.versionHistory": ["not a key", "Alt+Shift+F7"]}}"#;
        let left_out = restore_shortcuts(&mut after, Some(edited.to_string()));
        assert_eq!(left_out.len(), 2, "{left_out:?}");
        assert_eq!(after.prefs.shortcuts.keys().collect::<Vec<_>>(), ["file.versionHistory"]);
        // Not a shortcuts file at all: nothing changes.
        let mut fresh = Session::new();
        assert!(restore_shortcuts(&mut fresh, Some("{oops".into())).is_empty());
        assert!(fresh.prefs.shortcuts.is_empty());
    }

    /// A command whose default key went to another command, then reset to that key, is still
    /// reset after a reload: the kept keys are put back as they were, no key moving again.
    #[test]
    fn a_reset_after_giving_its_key_away_survives_a_reload() {
        let _turn = keymap_lock();
        keymap::set_custom(&Default::default());
        let mut before = Session::new();
        let default = before.execute("pref.shortcut", &json!({"id": "view.rulers"})).unwrap()["default"][0].as_str().unwrap().to_string();
        before.execute("pref.shortcut", &json!({"id": "file.versionHistory", "keys": [default], "replace": true})).unwrap();
        assert!(before.prefs.shortcuts.contains_key("view.rulers"), "the key was taken from it");
        before.execute("pref.shortcut", &json!({"id": "view.rulers", "reset": true})).unwrap();
        keymap::set_custom(&Default::default());
        let mut after = Session::new();
        assert!(restore_shortcuts(&mut after, shortcuts(&before.prefs)).is_empty());
        assert_eq!(after.prefs.shortcuts, before.prefs.shortcuts);
        assert!(!keymap::is_custom("view.rulers"));
    }

    /// A command that gave one of its default keys away keeps the others after a reload, a
    /// default the canvas otherwise keeps (Shift+0 of Zoom to 100%) among them.
    #[test]
    fn a_reserved_default_left_behind_survives_a_reload() {
        let _turn = keymap_lock();
        keymap::set_custom(&Default::default());
        let mut before = Session::new();
        let defaults = before.execute("pref.shortcut", &json!({"id": "view.zoom100"})).unwrap()["default"].clone();
        let taken = defaults.as_array().unwrap().iter().filter_map(|k| k.as_str()).find(|k| !keymap::reserved(k)).unwrap().to_string();
        before.execute("pref.shortcut", &json!({"id": "file.versionHistory", "keys": [taken], "replace": true})).unwrap();
        let left = before.prefs.shortcuts["view.zoom100"].clone();
        assert!(left.iter().any(|k| keymap::reserved(k)), "a reserved default is what it has left: {left:?}");
        keymap::set_custom(&Default::default());
        let mut after = Session::new();
        let left_out = restore_shortcuts(&mut after, shortcuts(&before.prefs));
        assert!(left_out.is_empty(), "{left_out:?}");
        assert_eq!(after.prefs.shortcuts, before.prefs.shortcuts);
        // A reserved key that isn't the command's own default is still left out.
        let mut fresh = Session::new();
        let file = r#"{"format": "figcraft.shortcuts", "version": 1, "shortcuts": {"file.versionHistory": ["Shift+0"]}}"#;
        assert_eq!(restore_shortcuts(&mut fresh, Some(file.to_string())).len(), 1);
        assert!(fresh.prefs.shortcuts.is_empty());
    }

    /// A page saves its shortcuts only when they changed there: keeping another preference from a
    /// page opened before another tab chose keys leaves that tab's keys in the storage.
    #[test]
    fn a_stale_page_leaves_another_tabs_shortcuts_alone() {
        let _turn = keymap_lock();
        keymap::set_custom(&Default::default());
        let mut stale = Session::new();
        let mut kept = KeptShortcuts::new(&stale.prefs);
        stale.execute("pref.userName", &json!({"name": "Alice"})).unwrap();
        assert_eq!(kept.changed(&stale.prefs), None, "only the name changed");

        stale.execute("pref.shortcut", &json!({"id": "file.versionHistory", "keys": ["Alt+Shift+F9"]})).unwrap();
        let file = kept.changed(&stale.prefs).expect("a key changed here").expect("there are keys to keep");
        kept.written(Some(file));
        assert_eq!(kept.changed(&stale.prefs), None, "written once");

        stale.execute("pref.shortcutsReset", &json!({})).unwrap();
        assert_eq!(kept.changed(&stale.prefs), Some(None), "Reset all removes the entry");
    }

    /// The teams a page joined (with their keys) are what the next page has, junk in the storage
    /// left out; a page writes them only when they changed there, and removes the entry when it
    /// left the last one.
    #[test]
    fn the_teams_survive_a_reload() {
        let record = json!({"server": "wss://team.example/", "key": "MemberKeyMemberKey0001", "team": "Studio", "member": "m1", "name": "Ada"});
        let mut before = Session::new();
        before.prefs.teams = figcraft_engine::members::read_value(&json!([record]));
        let mut kept = KeptTeams::new(&Session::new().prefs);
        let list = kept.changed(&before.prefs, None).expect("joined here").expect("a team to keep");
        kept.written(&before.prefs);
        assert_eq!(kept.changed(&before.prefs, Some(&list)), None, "written once");
        let mut after = Session::new();
        restore_teams(&mut after, Some(list.clone()));
        assert_eq!(after.prefs.teams, before.prefs.teams);
        assert_eq!(after.prefs.teams[0].key, "MemberKeyMemberKey0001", "the key stays with the page");
        let mut junk = Session::new();
        restore_teams(&mut junk, Some(r#"[{"server": "http://x/", "key": "k"}, 7]"#.into()));
        restore_teams(&mut junk, Some("not json".into()));
        assert!(junk.prefs.teams.is_empty());
        before.prefs.teams.clear();
        assert_eq!(teams(&before.prefs), None);
        assert_eq!(kept.changed(&before.prefs, Some(&list)), Some(None), "leaving the last team removes the entry");
    }

    /// Two pages that loaded the same team each join another: the second one's save keeps the team
    /// (and key) the first one joined, and a team left in one page goes from the storage without
    /// taking the other page's.
    #[test]
    fn two_pages_keep_each_others_teams() {
        let record = |server: &str, key: &str| json!({"server": server, "key": key, "team": "Studio", "member": "m1", "name": "Ada"});
        let a = record("wss://a.example/", "MemberKeyMemberKeyAAAA");
        let b = record("wss://b.example/", "MemberKeyMemberKeyBBBB");
        let c = record("wss://c.example/", "MemberKeyMemberKeyCCCC");
        let page = |records: &[&serde_json::Value]| {
            let mut s = Session::new();
            s.prefs.teams = figcraft_engine::members::read_value(&json!(records));
            s
        };
        let loaded = page(&[&a]);
        let stored = teams(&loaded.prefs);
        let (mut first, mut second) = (KeptTeams::new(&loaded.prefs), KeptTeams::new(&loaded.prefs));
        let joined_b = page(&[&a, &b]);
        let stored = first.changed(&joined_b.prefs, stored.as_deref()).unwrap();
        first.written(&joined_b.prefs);
        let joined_c = page(&[&a, &c]);
        let stored = second.changed(&joined_c.prefs, stored.as_deref()).unwrap();
        second.written(&joined_c.prefs);
        let mut reloaded = Session::new();
        restore_teams(&mut reloaded, stored.clone());
        let keys: Vec<&str> = reloaded.prefs.teams.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["MemberKeyMemberKeyAAAA", "MemberKeyMemberKeyBBBB", "MemberKeyMemberKeyCCCC"]);
        // The first page leaves A: B and C stay.
        let left_a = page(&[&b]);
        let stored = first.changed(&left_a.prefs, stored.as_deref()).unwrap();
        let mut reloaded = Session::new();
        restore_teams(&mut reloaded, stored);
        let keys: Vec<&str> = reloaded.prefs.teams.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["MemberKeyMemberKeyBBBB", "MemberKeyMemberKeyCCCC"]);
    }
}
