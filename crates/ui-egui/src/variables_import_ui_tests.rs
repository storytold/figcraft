//! Local variables ▸ Import… on the desktop, which picks a path, and in the browser, which picks a
//! file's contents: both import the variables JSON (or design tokens) and say how many were added
//! and updated; a file the browser can't read says why and changes nothing.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::click_button;
use crate::services::{ContentsFuture, DialogFuture};
use crate::variables_panel::import_params;

/// What the platform's picker does with Import…, counting the times it is asked.
struct Picker {
    asked: Arc<AtomicUsize>,
    /// The desktop: a path to the file. The browser: its name and contents, or why it can't be read.
    file: Result<PathBuf, Result<(String, Vec<u8>), String>>,
}

impl crate::Services for Picker {
    fn pick_open(&mut self, _title: &str, exts: &[&str]) -> DialogFuture {
        let Ok(path) = &self.file else { panic!("a platform that picks contents is never asked for a path") };
        assert!(exts.contains(&"json"), "{exts:?}");
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Some(path.clone())))
    }

    fn pick_open_contents(&mut self, _title: &str, exts: &[&str]) -> Option<ContentsFuture> {
        let Err(file) = &self.file else { return None };
        assert!(exts.contains(&"json"), "{exts:?}");
        self.asked.fetch_add(1, Ordering::SeqCst);
        Some(Box::pin(std::future::ready(Some(file.clone()))))
    }
}

/// A variables JSON as Export… writes it: a Theme collection with two variables.
fn exported() -> String {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Theme", "modes": ["Light", "Dark"]})).unwrap();
    s.execute(
        "variable.create",
        &json!({"collection": "Theme", "name": "color/primary", "type": "color", "values": {"Light": "#0000ff", "Dark": "#ffffff"}}),
    )
    .unwrap();
    s.execute("variable.create", &json!({"collection": "Theme", "name": "radius", "type": "number", "value": 4})).unwrap();
    s.execute("variable.export", &json!({"format": "json"})).unwrap()["text"].as_str().unwrap().to_string()
}

/// The Local variables window open on a new file, with `file` behind its picker; returns how
/// many times the picker has been asked.
fn window(file: Result<PathBuf, Result<(String, Vec<u8>), String>>) -> (Ui, Arc<AtomicUsize>) {
    let mut u = Ui::new(Session::new());
    let asked = Arc::new(AtomicUsize::new(0));
    u.app.services = Box::new(Picker { asked: asked.clone(), file });
    let ctx = u.ctx.clone();
    crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"variables": true})).unwrap();
    u.frame(vec![]);
    (u, asked)
}

fn import(u: &mut Ui) {
    click_button(u, "Import…");
    u.app.poll_dialog(&u.ctx.clone());
}

fn names(u: &Ui) -> Vec<String> {
    let mut names: Vec<String> = u.app.session.doc().unwrap().variables.variables.iter().map(|v| v.name.clone()).collect();
    names.sort();
    names
}

fn toast(u: &Ui) -> String {
    u.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
}

#[test]
fn import_reads_the_picked_contents_in_the_browser() {
    let (mut u, asked) = window(Err(Ok(("Theme.variables.json".into(), exported().into_bytes()))));
    import(&mut u);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the picker is asked once");
    assert_eq!(names(&u), ["color/primary", "radius"]);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    assert_eq!(toast(&u), "Imported 2 new variables, updated 0");
    // The same file again updates them.
    import(&mut u);
    assert_eq!(names(&u), ["color/primary", "radius"]);
    assert_eq!(toast(&u), "Imported 0 new variables, updated 2");
}

#[test]
fn import_reads_the_picked_path_on_the_desktop() {
    let dir = std::env::temp_dir().join(format!("figcraft-variables-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Theme.variables.json");
    std::fs::write(&path, exported()).unwrap();
    let (mut u, asked) = window(Ok(path));
    import(&mut u);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(names(&u), ["color/primary", "radius"]);
    assert_eq!(toast(&u), "Imported 2 new variables, updated 0");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn design_tokens_picked_in_the_browser_are_imported_with_their_warnings_counted() {
    // A byte order mark and a composite token, which is skipped with a warning.
    let tokens = "\u{feff}\n{\"Brand\": {\"primary\": {\"$type\": \"color\", \"$value\": \"#ff0000\"}, \"gap\": {\"$type\": \"dimension\", \"$value\": \"8px\"}, \"shadow\": {\"$type\": \"shadow\", \"$value\": {\"color\": \"#000000\", \"offsetX\": \"0px\", \"offsetY\": \"1px\", \"blur\": \"2px\", \"spread\": \"0px\"}}}}";
    let (mut u, _) = window(Err(Ok(("brand.tokens.json".into(), tokens.as_bytes().to_vec()))));
    import(&mut u);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    assert_eq!(names(&u), ["gap", "primary"]);
    let said = toast(&u);
    assert!(said.starts_with("Imported 2 new variables, updated 0 ("), "{said}");
}

#[test]
fn a_picked_file_the_browser_cannot_read_says_why_and_imports_nothing() {
    let why = crate::browser_can_read("Huge.variables.json", 600.0 * 1024.0 * 1024.0).unwrap_err();
    let (mut u, _) = window(Err(Err(why.clone())));
    let steps = u.app.session.undo_depth();
    import(&mut u);
    assert_eq!(u.app.ui.last_error.as_deref(), Some(why.as_str()));
    assert!(names(&u).is_empty());
    assert_eq!(u.app.session.undo_depth(), steps);
}

#[test]
fn picked_contents_that_are_not_a_json_object_are_refused_by_name() {
    for bytes in [b"not json".to_vec(), vec![0xff, 0xfe, 0x00], b"[]".to_vec()] {
        let (mut u, _) = window(Err(Ok(("notes.json".into(), bytes.clone()))));
        import(&mut u);
        let e = u.app.ui.last_error.clone().unwrap_or_default();
        assert!(e.contains("notes.json"), "{bytes:?}: {e}");
        assert!(names(&u).is_empty());
    }
}

#[test]
fn picked_contents_over_256_mib_are_refused_before_they_are_decoded() {
    // As the browser hands them over: base64 four characters for every three bytes.
    let over = "A".repeat(((256usize << 20) / 3 + 2) * 4);
    let e = import_params(&json!({"name": "huge.json", "data": over})).unwrap_err();
    assert!(e.contains("huge.json") && e.contains("too large"), "{e}");
    let small = json!({"name": "v.json", "data": base64::engine::general_purpose::STANDARD.encode(b"  {}")});
    assert_eq!(import_params(&small).unwrap(), json!({"variables": "{}"}));
    assert_eq!(import_params(&json!({"path": "/a/v.json"})).unwrap(), json!({"variables": "/a/v.json"}));
}
