//! The user's own shortcuts (`pref.shortcut`, #2036): a command takes new keys (one without a
//! default too), the keymap answers with them everywhere, a key another command has is refused
//! unless it's taken from that command, and the preferences keep them.

use serde_json::{Value, json};

use crate::keymap::{self, Context, Mods, Platform, canonical, lookup, lookup_in, primary, reserved};
use crate::{Prefs, Session};

fn set(s: &mut Session, p: Value) -> Value {
    s.execute("pref.shortcut", &p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute("pref.shortcut", &p).map(|v| panic!("{p} ran: {v}")).unwrap_err().to_string()
}

/// The command `spec` runs on the canvas on this platform.
fn runs(spec: &str) -> Option<&'static str> {
    let p = Platform::current();
    let (m, key) = keymap::parse(spec).unwrap();
    let held = if p == Platform::Mac { m } else { Mods { cmd: m.cmd || m.ctrl, ctrl: false, ..m } };
    lookup(p, Context::Canvas, key, held).map(|b| b.id)
}

#[test]
fn keys_are_written_one_way_and_the_canvas_keeps_its_own() {
    assert_eq!(canonical("Cmd+Shift+k"), canonical("Shift+Cmd+K"), "modifier order and letter case don't matter");
    assert_eq!(canonical("?"), canonical("Shift+/"), "a shifted symbol is its key with Shift");
    assert_eq!(canonical("Questionmark"), canonical("Shift+/"), "the toolkit's key names read too");
    assert!(canonical("Cmd+Nope").is_none() && canonical("").is_none());
    for kept in ["ArrowLeft", "Shift+ArrowUp", "Space", "Enter", "5", "Escape", "Cmd+Tab"] {
        assert!(reserved(&canonical(kept).unwrap()), "{kept}");
    }
    for free in ["Alt+ArrowLeft", "Cmd+5", "Shift+Cmd+Enter", "F9", "Shift+K"] {
        assert!(!reserved(&canonical(free).unwrap()), "{free}");
    }
}

#[test]
fn a_command_without_a_default_gets_a_key_and_loses_it_again() {
    let mut s = Session::new();
    assert_eq!(primary("file.versionHistory", Platform::current()), None, "no default key");
    let v = set(&mut s, json!({"id": "file.versionHistory", "keys": ["Alt+Shift+F9"]}));
    assert_eq!(v["custom"], true);
    assert_eq!(runs("Alt+Shift+F9"), Some("file.versionHistory"));
    assert!(primary("file.versionHistory", Platform::current()).is_some(), "menus and the palette show it");
    assert!(crate::catalog::shortcut("file.versionHistory").is_some(), "agents' command list shows it");
    assert!(s.prefs.shortcuts.contains_key("file.versionHistory") && s.prefs_unsaved, "kept in the preferences");

    // Taken by another command that has none.
    let e = refused(&mut s, json!({"id": "file.revert", "keys": ["Alt+Shift+F9"]}));
    assert!(e.contains("version history") && e.contains("replace"), "{e}");
    assert_eq!(runs("Alt+Shift+F9"), Some("file.versionHistory"), "a refusal changes nothing");
    set(&mut s, json!({"id": "file.revert", "keys": ["Alt+Shift+F9"], "replace": true}));
    assert_eq!(runs("Alt+Shift+F9"), Some("file.revert"));
    assert_eq!(primary("file.versionHistory", Platform::current()), None, "the key left the command it was taken from");

    let v = set(&mut s, json!({"id": "file.revert", "reset": true}));
    assert_eq!(v["custom"], false);
    assert_eq!(runs("Alt+Shift+F9"), None);
}

#[test]
fn a_default_key_moves_and_comes_back() {
    let mut s = Session::new();
    let old = keymap::bindings("view.rulers", Platform::current()).next().unwrap();
    assert_eq!(runs(old), Some("view.rulers"));
    // Another command's default key is refused unless taken.
    let e = refused(&mut s, json!({"id": "view.rulers", "keys": ["Cmd+K"]}));
    assert!(e.contains("Cmd+K"), "{e}");
    set(&mut s, json!({"id": "view.rulers", "keys": ["Alt+Shift+F10"]}));
    assert_eq!(runs("Alt+Shift+F10"), Some("view.rulers"));
    assert_eq!(runs(old), None, "the old key is free");

    // Its own defaults again: nothing left to keep.
    set(&mut s, json!({"id": "view.rulers", "keys": [old]}));
    assert!(!s.prefs.shortcuts.contains_key("view.rulers"));

    set(&mut s, json!({"id": "view.rulers", "keys": []}));
    assert_eq!(runs(old), None, "no shortcut at all");
    set(&mut s, json!({"id": "view.outlines", "keys": [old], "replace": true}));
    let v = s.execute("pref.shortcutsReset", &json!({})).unwrap();
    assert_eq!(v["reset"], 2);
    assert!(s.prefs.shortcuts.is_empty());
    assert_eq!(runs(old), Some("view.rulers"), "every default is back");
}

#[test]
fn bad_requests_are_refused() {
    let mut s = Session::new();
    for (p, says) in [
        (json!({"id": "no.such", "keys": ["F9"]}), "not a command"),
        (json!({"id": "edit.copyLink", "keys": ["Cmd+Nope"]}), "not a key"),
        (json!({"id": "edit.copyLink", "keys": ["ArrowLeft"]}), "stays with the canvas"),
        (json!({"id": "edit.copyLink", "keys": "F9"}), "must be a list"),
        (json!({"id": "edit.copyLink", "keys": ["F1", "F2", "F3", "F4", "F5"]}), "at most"),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(says), "{p}: {e}");
    }
    assert!(s.prefs.shortcuts.is_empty() && !s.prefs_unsaved);
    assert_eq!(set(&mut s, json!({"id": "edit.copyLink"}))["custom"], false, "without keys or reset: just read");
}

#[test]
fn the_preferences_keep_them_and_a_damaged_entry_costs_nothing_else() {
    let mut s = Session::new();
    set(&mut s, json!({"id": "edit.copyLink", "keys": ["Alt+Shift+F9"]}));
    let saved = serde_json::to_value(&s.prefs).unwrap();
    keymap::set_custom(&Default::default());
    assert_eq!(runs("Alt+Shift+F9"), None);
    let loaded: Prefs = serde_json::from_value(saved).unwrap();
    keymap::set_custom(&loaded.shortcuts);
    assert_eq!(runs("Alt+Shift+F9"), Some("edit.copyLink"), "a restart uses them again");

    let damaged: Prefs =
        serde_json::from_value(json!({"nudge_small": 2, "shortcuts": {"view.rulers": 5, "edit.copyLink": ["Alt+Shift+F9"]}})).unwrap();
    assert_eq!(damaged.nudge_small, 2.0, "the other preferences load");
    assert_eq!(damaged.shortcuts.keys().collect::<Vec<_>>(), ["edit.copyLink"]);
    let junk: Prefs = serde_json::from_value(json!({"shortcuts": "junk"})).unwrap();
    assert!(junk.shortcuts.is_empty());
    // Entries a later version may know stay in the preferences without changing anything here.
    let later = [("no.such".to_string(), vec!["F9".to_string()]), ("view.rulers".into(), vec!["Hyper+Q".into()])].into_iter().collect();
    keymap::set_custom(&later);
    assert!(keymap::custom().is_empty());
}

#[test]
fn saved_shortcuts_load_back_in_place_of_the_ones_in_use() {
    let mut s = Session::new();
    let old = keymap::bindings("view.rulers", Platform::current()).next().unwrap();
    set(&mut s, json!({"id": "view.rulers", "keys": ["Alt+Shift+F10"]}));
    set(&mut s, json!({"id": "file.versionHistory", "keys": ["Alt+Shift+F9"]}));
    let dir = std::env::temp_dir().join(format!("figcraft-shortcuts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shortcuts.json");
    let v = s.execute("pref.shortcutsExport", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(v["shortcuts"], 2);

    // Other keys meanwhile, then the saved ones again.
    s.execute("pref.shortcutsReset", &json!({})).unwrap();
    set(&mut s, json!({"id": "edit.copyLink", "keys": ["Alt+Shift+F8"]}));
    s.prefs_unsaved = false;
    let v = s.execute("pref.shortcutsImport", &json!({"path": path.to_string_lossy()})).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(v["shortcuts"], 2);
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(runs("Alt+Shift+F10"), Some("view.rulers"));
    assert_eq!(runs("Alt+Shift+F9"), Some("file.versionHistory"));
    assert_eq!(runs(old), None, "the saved file had taken its default key away");
    assert_eq!(runs("Alt+Shift+F8"), None, "a key the file doesn't name goes");
    assert!(s.prefs_unsaved && !s.prefs.shortcuts.contains_key("edit.copyLink"), "kept in the preferences");

    // Without a path the file comes back as text, and that text loads too.
    let text = s.execute("pref.shortcutsExport", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("pref.shortcutsReset", &json!({})).unwrap();
    s.execute("pref.shortcutsImport", &json!({"shortcuts": text})).unwrap();
    assert_eq!(runs("Alt+Shift+F10"), Some("view.rulers"));
}

#[test]
fn a_loaded_key_another_command_has_by_default_moves_to_the_file_s_command() {
    let mut s = Session::new();
    let rulers = keymap::bindings("view.rulers", Platform::current()).next().unwrap();
    let file = json!({"format": "figcraft.shortcuts", "version": 1, "shortcuts": {"view.outlines": [rulers]}});
    s.execute("pref.shortcutsImport", &json!({"shortcuts": file})).unwrap();
    assert_eq!(runs(rulers), Some("view.outlines"));
    assert_eq!(primary("view.rulers", Platform::current()), None, "the command that had it lost it");
}

#[test]
fn a_damaged_shortcuts_file_is_refused_or_loads_what_it_can() {
    let mut s = Session::new();
    set(&mut s, json!({"id": "edit.copyLink", "keys": ["Alt+Shift+F9"]}));
    for (p, says) in [
        (json!({}), "pass `path`"),
        (json!({"shortcuts": "{not json"}), "not a shortcuts file"),
        (json!({"shortcuts": 5}), "must be the shortcuts file"),
        (json!({"shortcuts": {"shortcuts": {}}}), "format"),
        (json!({"shortcuts": {"format": "figcraft.shortcuts", "shortcuts": {}}}), "version"),
        (json!({"shortcuts": {"format": "figcraft.shortcuts", "version": 99, "shortcuts": {}}}), "version 99"),
        (json!({"shortcuts": {"format": "figcraft.shortcuts", "version": 1, "shortcuts": []}}), "map command ids"),
    ] {
        let e = s.execute("pref.shortcutsImport", &p).map(|v| panic!("{p} ran: {v}")).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
    }
    assert_eq!(runs("Alt+Shift+F9"), Some("edit.copyLink"), "a refused file changes nothing");

    let file = json!({"format": "figcraft.shortcuts", "version": 1, "shortcuts": {
        "no.such": ["F9"],
        "view.rulers": "F9",
        "file.revert": ["Cmd+Nope", "ArrowLeft", "Alt+Shift+F7"],
        "file.versionHistory": ["Alt+Shift+F7"],
        "edit.copyLink": ["F1", "F2", "F3", "F4", "F5"],
    }});
    let v = s.execute("pref.shortcutsImport", &json!({"shortcuts": file})).unwrap();
    let warnings: Vec<&str> = v["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    for says in ["no.such", "must be a list", "not a key", "stays with the canvas", "already", "at most"] {
        assert!(warnings.iter().any(|w| w.contains(says)), "{says}: {warnings:?}");
    }
    assert!(keymap::bindings("view.rulers", Platform::current()).next().is_some(), "a broken entry keeps its defaults");
    assert_eq!(runs("Alt+Shift+F7"), Some("file.revert"), "a key two commands share stays with the first");
    assert_eq!(keymap::bindings("edit.copyLink", Platform::current()).count(), keymap::MAX_KEYS);
}

#[test]
fn a_shortcuts_file_larger_than_the_limit_is_refused_however_it_comes() {
    let mut s = Session::new();
    set(&mut s, json!({"id": "edit.copyLink", "keys": ["Alt+Shift+F9"]}));
    let before = s.prefs.shortcuts.clone();
    // Valid shortcuts, padded past the limit with an entry the file may carry.
    let pad = "x".repeat(keymap::MAX_SHORTCUTS_FILE as usize);
    let file = json!({"format": "figcraft.shortcuts", "version": 1, "shortcuts": {"view.rulers": ["Alt+Shift+F10"]}, "note": pad});
    for p in [json!({"shortcuts": file.to_string()}), json!({"shortcuts": file})] {
        let e = s.execute("pref.shortcutsImport", &p).map(|v| panic!("ran: {v}")).unwrap_err().to_string();
        assert!(e.contains("at most"), "{e}");
    }
    assert_eq!(s.prefs.shortcuts, before, "nothing changed");
    assert_eq!(runs("Alt+Shift+F9"), Some("edit.copyLink"));
    assert_eq!(runs("Alt+Shift+F10"), None);
}

/// The command `spec` runs on the canvas of a board (`board`) or a design file.
fn runs_in(board: bool, spec: &str) -> Option<&'static str> {
    let p = Platform::current();
    let (m, key) = keymap::parse(spec).unwrap();
    let held = if p == Platform::Mac { m } else { Mods { cmd: m.cmd || m.ctrl, ctrl: false, ..m } };
    lookup_in(p, Context::Canvas, board, key, held).map(|b| b.id)
}

#[test]
fn q_is_the_stickys_on_boards_and_selects_matching_variants_in_design_files_whatever_either_is_rebound_to() {
    let mut s = Session::new();
    assert_eq!((runs_in(true, "Q"), runs_in(false, "Q")), (Some("tool.sticky"), Some("select.matchingVariants")));
    // A board's key and a design file's are no clash.
    set(&mut s, json!({"id": "tool.sticky", "keys": ["Shift+Q"]}));
    assert_eq!(runs_in(true, "Shift+Q"), Some("tool.sticky"));
    assert_eq!(runs_in(false, "Shift+Q"), None, "the sticky's new key does nothing in a design file");
    assert_eq!(runs_in(false, "Q"), Some("select.matchingVariants"), "Q still selects matching layers there");
    assert_eq!(runs_in(true, "Q"), None, "and the board's Q went with the sticky");
    set(&mut s, json!({"id": "tool.sticky", "keys": []}));
    assert_eq!(runs_in(false, "Q"), Some("select.matchingVariants"), "nor does clearing the sticky's key reach it");
    set(&mut s, json!({"id": "tool.sticky", "keys": ["Q"]}));
    set(&mut s, json!({"id": "select.matchingVariants", "keys": ["Alt+Q"]}));
    assert_eq!((runs_in(true, "Q"), runs_in(false, "Q"), runs_in(false, "Alt+Q")), (Some("tool.sticky"), None, Some("select.matchingVariants")));
}

#[test]
fn a_key_a_board_command_and_a_design_file_command_share_survives_saving_and_loading() {
    let mut s = Session::new();
    set(&mut s, json!({"id": "tool.sticky", "keys": ["Alt+Q"]}));
    set(&mut s, json!({"id": "select.matchingVariants", "keys": ["Alt+Q"]}));
    assert_eq!((runs_in(true, "Alt+Q"), runs_in(false, "Alt+Q")), (Some("tool.sticky"), Some("select.matchingVariants")));
    let text = s.execute("pref.shortcutsExport", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    s.execute("pref.shortcutsReset", &json!({})).unwrap();
    let v = s.execute("pref.shortcutsImport", &json!({"shortcuts": text})).unwrap();
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!((runs_in(true, "Alt+Q"), runs_in(false, "Alt+Q")), (Some("tool.sticky"), Some("select.matchingVariants")));
    assert_eq!((runs_in(true, "Q"), runs_in(false, "Q")), (None, None), "neither fell back to its default");
}
