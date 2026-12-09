//! What the page keeps across reloads, in the browser's local storage: your name (Preferences ▸
//! Your name), so a reload or a later visit joins live sessions and comments as you, and the keys
//! you chose in the Keyboard shortcuts panel.

use figcraft_engine::{Prefs, Session};
use serde_json::json;

/// Put back the name the page kept, checked as one typed in Preferences: the page's
/// storage is anyone's to change.
pub fn restore_name(session: &mut Session, kept: Option<String>) {
    if let Some(name) = kept
        && let Err(e) = session.execute("pref.userName", &json!({"name": name}))
    {
        log::warn!("the kept name wasn't used: {e}");
    }
}

/// Your own keys as the page keeps them: a shortcuts file, as Save… writes it. `None`: every
/// command has its default keys, so nothing is kept (the stored copy goes).
pub fn shortcuts(prefs: &Prefs) -> Option<String> {
    (!prefs.shortcuts.is_empty()).then(|| figcraft_engine::keymap::shortcuts_file(&prefs.shortcuts).to_string())
}

/// Put back the keys the page kept, read as Load… reads a file (the page's storage is anyone's to
/// change): what this version can't use is left out, and the answer says each entry left out and
/// why. Called before the app is made, so its first frame already has the keys.
pub fn restore_shortcuts(session: &mut Session, kept: Option<String>) -> Vec<String> {
    let Some(text) = kept else { return Vec::new() };
    match session.execute("pref.shortcutsImport", &json!({"shortcuts": text})) {
        Ok(r) => r["warnings"].as_array().map(|w| w.iter().filter_map(|w| w.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        Err(e) => {
            log::warn!("the kept shortcuts weren't used: {e}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use figcraft_engine::{Session, keymap};
    use serde_json::json;

    use super::{restore_name, restore_shortcuts, shortcuts};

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
}
