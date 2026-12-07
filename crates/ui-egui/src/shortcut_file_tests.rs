//! Saving and loading shortcuts from the Keyboard shortcuts panel (#3182): Save… writes the user's
//! own keys to the file picked, Load… reads one back and a file that isn't a shortcuts file is
//! refused with nothing changed. The keys in force are the process's, so these tests never load a
//! file that would change them (the engine's `custom_keys_tests` cover the round trip).

use std::path::PathBuf;

use figcraft_engine::Session;

use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::click_button;
use crate::{DialogFuture, FigApp, Services};

/// Every picker answers `self.0`.
struct Picks(PathBuf);

impl Services for Picks {
    fn pick_open(&mut self, _title: &str, _exts: &[&str]) -> DialogFuture {
        Box::pin(std::future::ready(Some(self.0.clone())))
    }
    fn pick_save(&mut self, _title: &str, _name: &str, _exts: &[&str]) -> DialogFuture {
        Box::pin(std::future::ready(Some(self.0.clone())))
    }
}

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-shortcut-file-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn save_writes_the_users_keys_and_load_refuses_a_file_that_isnt_one() {
    let dir = temp("panel");
    let path = dir.join("keys.json");
    let mut u = Ui::new(Session::new());
    u.app = FigApp::new(Session::new(), Box::new(Picks(path.clone())));
    // Kept in the preferences only, so the keys in force stay the defaults for other tests.
    u.app.session.prefs.shortcuts.insert("file.versionHistory".into(), vec!["Alt+Shift+F9".into()]);
    u.app.ui.shortcuts_panel = true;

    click_button(&mut u, "Save…");
    u.app.poll_dialog(&u.ctx.clone());
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).expect("the file was written")).unwrap();
    assert_eq!(saved["shortcuts"]["file.versionHistory"][0], "Alt+Shift+F9");

    std::fs::write(&path, b"{\"not\": \"shortcuts\"}").unwrap();
    let before = u.app.session.prefs.shortcuts.clone();
    click_button(&mut u, "Load…");
    u.app.poll_dialog(&u.ctx.clone());
    assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains("not a shortcuts file")), "{:?}", u.app.ui.last_error);
    assert_eq!(u.app.session.prefs.shortcuts, before, "a refused file changes nothing");
    let _ = std::fs::remove_dir_all(dir);
}

/// Saves by downloads, as the browser build does, and keeps the names it was given.
struct Downloads(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl Services for Downloads {
    fn downloads(&self) -> bool {
        true
    }
    fn download(&mut self, name: &str, _bytes: &[u8]) -> bool {
        self.0.lock().unwrap().push(name.to_string());
        true
    }
}

#[test]
fn a_downloaded_shortcuts_file_is_named_so_a_hosting_page_never_takes_it_for_the_document() {
    let names = std::sync::Arc::default();
    let mut u = Ui::new(Session::new());
    u.app = FigApp::new(Session::new(), Box::new(Downloads(std::sync::Arc::clone(&names))));
    u.app.ui.shortcuts_panel = true;
    click_button(&mut u, "Save…");
    let names = names.lock().unwrap().clone();
    assert_eq!(names.len(), 1, "{names:?}");
    // The suffix the hosting page's rules count as a copy, never as the document's file.
    assert!(names[0].ends_with(".shortcuts.json"), "{names:?}");
}
