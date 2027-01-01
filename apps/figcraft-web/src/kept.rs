//! What the page keeps across reloads, in the browser's local storage: your name (Preferences ▸
//! Your name), so a reload or a later visit joins live sessions and comments as you, the keys you
//! chose in the Keyboard shortcuts panel, your board timer music (which loop, how loud, muted), the
//! board stickers you used last, whether a spotlight takes your view along, whether new masks stay visible, and whether SVG artwork imports as groups.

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

/// The stickers used last as the page keeps them: a JSON list, newest first.
pub fn sticker_recents(prefs: &Prefs) -> String {
    json!(prefs.sticker_recents).to_string()
}

/// Put back the stickers used last the page kept, read as the preferences file reads them (the
/// page's storage is anyone's to change): unreadable entries are left out, and at most eight kept.
/// A library sticker shows in Recents again once its library is enabled.
pub fn restore_sticker_recents(session: &mut Session, kept: Option<String>) {
    let Some(list) = kept.and_then(|k| serde_json::from_str::<Value>(&k).ok()) else { return };
    match serde_json::from_value::<Prefs>(json!({"sticker_recents": list})) {
        Ok(read) => session.prefs.sticker_recents = read.sticker_recents,
        Err(e) => log::warn!("the kept stickers weren't used: {e}"),
    }
}

/// The stickers used last that this page last read from the storage or wrote to it. A save writes
/// them only when they changed here, so a page left open since another tab placed a sticker
/// doesn't put its older list back when it keeps some other preference.
pub struct KeptStickerRecents {
    last: String,
}

impl KeptStickerRecents {
    /// What the page has once it put back the kept stickers.
    pub fn new(prefs: &Prefs) -> Self {
        Self { last: sticker_recents(prefs) }
    }

    /// What to write now: `None` when nothing changed here.
    pub fn changed(&self, prefs: &Prefs) -> Option<String> {
        let now = sticker_recents(prefs);
        (now != self.last).then_some(now)
    }

    /// The storage holds `kept` now.
    pub fn written(&mut self, kept: String) {
        self.last = kept;
    }
}

const FOLLOW_SPOTLIGHT_KEY: &str = "figcraft.followSpotlight";
const SHOW_NEW_MASKS_KEY: &str = "figcraft.showNewMasks";
const IMPORT_AS_GROUPS_KEY: &str = "figcraft.importAssetsAsGroups";
const IMPORT_AT_ZOOM_KEY: &str = "figcraft.importAssetsAtZoom";

/// The last values read or written by this tab. Saving an unrelated preference must
/// preserve changes made by another tab.
pub struct KeptBools {
    follow_spotlight: bool,
    show_new_masks: bool,
    import_assets_as_groups: bool,
    import_assets_at_zoom: bool,
}

impl KeptBools {
    pub fn restore(prefs: &mut Prefs, mut get: impl FnMut(&str) -> Option<String>) -> Self {
        restore_bool(&mut prefs.follow_spotlight, get(FOLLOW_SPOTLIGHT_KEY));
        restore_bool(&mut prefs.show_new_masks, get(SHOW_NEW_MASKS_KEY));
        restore_bool(&mut prefs.import_assets_as_groups, get(IMPORT_AS_GROUPS_KEY));
        restore_bool(&mut prefs.import_assets_at_zoom, get(IMPORT_AT_ZOOM_KEY));
        Self {
            follow_spotlight: prefs.follow_spotlight,
            show_new_masks: prefs.show_new_masks,
            import_assets_as_groups: prefs.import_assets_as_groups,
            import_assets_at_zoom: prefs.import_assets_at_zoom,
        }
    }

    pub fn save<E: std::fmt::Debug>(&mut self, prefs: &Prefs, mut set: impl FnMut(&str, &str) -> Result<(), E>) {
        for (key, last, value) in [
            (FOLLOW_SPOTLIGHT_KEY, &mut self.follow_spotlight, prefs.follow_spotlight),
            (SHOW_NEW_MASKS_KEY, &mut self.show_new_masks, prefs.show_new_masks),
            (IMPORT_AS_GROUPS_KEY, &mut self.import_assets_as_groups, prefs.import_assets_as_groups),
            (IMPORT_AT_ZOOM_KEY, &mut self.import_assets_at_zoom, prefs.import_assets_at_zoom),
        ] {
            if *last != value {
                match set(key, &value.to_string()) {
                    Ok(()) => *last = value,
                    Err(e) => log::warn!("couldn't keep {key}: {e:?}"),
                }
            }
        }
    }
}

/// Read a boolean preference from local storage. Missing or invalid text keeps its default.
pub fn restore_bool(value: &mut bool, kept: Option<String>) {
    if let Some(on) = kept.and_then(|k| k.parse::<bool>().ok()) {
        *value = on;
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
        KeptShortcuts, KeptStickerRecents, KeptTimerMusic, restore_bool, restore_name, restore_shortcuts, restore_sticker_recents,
        restore_timer_music, shortcuts, timer_music,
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

    /// The stickers used last, kept by one page, are the next page's. A library one comes back
    /// too and shows in Recents once its library is enabled; junk in the storage is left out.
    #[test]
    fn the_stickers_used_last_survive_a_reload() {
        let mut before = Session::new();
        before.execute("file.newBoard", &json!({})).unwrap();
        before.execute("board.sticker", &json!({"name": "sun"})).unwrap();
        before.execute("board.sticker", &json!({"name": "rocket"})).unwrap();
        let mut kept = KeptStickerRecents::new(&Session::new().prefs);
        let written = kept.changed(&before.prefs).expect("placing them changed the list");
        kept.written(written.clone());
        assert_eq!(kept.changed(&before.prefs), None, "written once");
        let mut after = Session::new();
        restore_sticker_recents(&mut after, Some(written));
        assert_eq!(after.prefs.sticker_recents, before.prefs.sticker_recents);
        assert!(!after.prefs_unsaved, "read back, nothing new to keep");
        assert_eq!(KeptStickerRecents::new(&after.prefs).changed(&after.prefs), None);
        // A library sticker whose library isn't enabled stays kept, and isn't offered.
        let mut fresh = Session::new();
        restore_sticker_recents(&mut fresh, Some(json!([{"library": "gone", "component": 7}]).to_string()));
        assert_eq!(fresh.prefs.sticker_recents.len(), 1);
        fresh.execute("file.newBoard", &json!({})).unwrap();
        assert_eq!(fresh.execute("board.stickers", &json!({"recents": true})).unwrap(), json!([]));
        let many: Vec<_> = (0..20).map(|i| json!({"library": "x", "component": i})).collect();
        let mut long = Session::new();
        restore_sticker_recents(&mut long, Some(json!(many).to_string()));
        assert_eq!(long.prefs.sticker_recents.len(), figcraft_engine::board::MAX_RECENT_STICKERS);
        for junk in ["", "loud", "{}", "[1, \"sun\", {\"sticker\": \"skull\"}]"] {
            let mut fresh = Session::new();
            restore_sticker_recents(&mut fresh, Some(junk.into()));
            assert!(fresh.prefs.sticker_recents.is_empty(), "{junk}");
        }
    }

    /// Not following spotlights, kept by one page, is there on the next; junk leaves the default.
    #[test]
    fn not_following_spotlights_survives_a_reload() {
        let mut before = Session::new();
        before.execute("pref.followSpotlight", &json!({"on": false})).unwrap();
        let mut after = Session::new();
        restore_bool(&mut after.prefs.follow_spotlight, Some(before.prefs.follow_spotlight.to_string()));
        assert!(!after.prefs.follow_spotlight);
        for junk in [None, Some(""), Some("off"), Some("0")] {
            let mut fresh = Session::new();
            restore_bool(&mut fresh.prefs.follow_spotlight, junk.map(String::from));
            assert!(fresh.prefs.follow_spotlight, "{junk:?}");
        }
    }

    #[test]
    fn svg_import_container_survives_a_reload() {
        use base64::Engine as _;

        let mut storage = std::collections::HashMap::new();
        let mut page = Session::new();
        let mut kept = super::KeptBools::restore(&mut page.prefs, |_| None);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="10" height="10"/></svg>"#;
        let import = json!({"name": "mark.svg", "data": base64::engine::general_purpose::STANDARD.encode(svg)});
        for on in [true, false] {
            page.execute("pref.importAssetsAsGroups", &json!({"on": on})).unwrap();
            assert!(page.prefs_unsaved, "the checkbox change requests a save before reload");
            kept.save(&page.prefs, |key, value| {
                storage.insert(key.to_owned(), value.to_owned());
                Ok::<_, ()>(())
            });

            page = Session::new();
            kept = super::KeptBools::restore(&mut page.prefs, |key| storage.get(key).cloned());
            assert_eq!(page.prefs.import_assets_as_groups, on);
            page.execute("file.import", &import).unwrap();
            let root = page.doc().unwrap().get(page.selection()[0]).unwrap();
            assert_eq!(root.kind.type_name(), if on { "GROUP" } else { "FRAME" });
        }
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
}
