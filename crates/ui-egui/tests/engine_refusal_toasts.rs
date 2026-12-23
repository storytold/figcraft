//! The engine's refusals show in the UI language in the app's toasts, by their stable keys, while
//! the last error and the notifications the control channel reports stay the engine's English. Its own test binary,
//! since the UI language is one setting for the whole process.
#![allow(clippy::unwrap_used)]

use figcraft_engine::board::{NEEDS_BOARD, NOT_ON_BOARDS};
use figcraft_engine::{PREVIEW_READ_ONLY, Session};
use figcraft_ui_egui::{FigApp, NoServices, i18n, menus};
use serde_json::json;

fn toast(app: &FigApp) -> String {
    app.ui.toast.as_ref().map(|(t, _)| t.clone()).unwrap_or_default()
}

/// The newest notification as the control channel's `ui.inspect` reports it.
fn newest_notice(app: &FigApp) -> String {
    app.inspect()["notices"]["items"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[test]
fn refusal_toasts_read_in_a_draft_language_and_the_control_channel_in_english() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));

    // English: the toast reads as the engine's error.
    i18n::set("en", None);
    app.run("board.sticky", json!({"x": 0, "y": 0}));
    let english = format!("command `board.sticky` is not available right now: {NEEDS_BOARD}");
    assert_eq!(toast(&app), english);

    // Spanish, a draft: the reason and its frame are translated, the command id is kept.
    i18n::set("es", None);
    assert!(i18n::current().is_some_and(|l| l.code == "es" && l.draft));
    app.run("board.sticky", json!({"x": 0, "y": 0}));
    let shown = toast(&app);
    assert!(shown.contains("`board.sticky`") && !shown.contains(NEEDS_BOARD) && !shown.contains("not available"), "{shown}");
    assert_eq!(app.ui.last_error.as_deref(), Some(english.as_str()), "the control channel's lastError stays English");
    assert_eq!(newest_notice(&app), english, "the notifications the control channel reads stay English");
    let items = app.inspect()["notices"]["items"].as_array().map(Vec::len);
    assert_eq!(items, Some(1), "the refusal shown again in another language is one notification");

    // A refused step of a batch keeps its step number, translated too.
    let batch = json!({"commands": [{"command": "board.sticky", "params": {"x": 0, "y": 0}}]});
    app.run("command.batch", batch);
    let shown = toast(&app);
    assert!(shown.contains("`board.sticky`") && !shown.contains(NEEDS_BOARD) && !shown.contains("step "), "{shown}");
    let notice = newest_notice(&app);
    assert!(notice.contains(NEEDS_BOARD) && notice.contains("step "), "{notice}");

    // On a board, prototyping and Developer Mode refuse in Spanish as well.
    app.run("file.newBoard", json!({}));
    app.run("view.prototype", json!({}));
    let shown = toast(&app);
    assert!(shown.contains("`view.prototype`") && !shown.contains(NOT_ON_BOARDS), "{shown}");

    // Simplify on an earlier version: the read-only reason alone, translated by its key.
    app.run("file.new", json!({}));
    app.run("file.saveVersion", json!({"name": "Before"}));
    app.run("version.preview", json!({"index": 0}));
    menus::invoke(&mut app, "vector.simplify");
    let shown = toast(&app);
    assert!(!shown.is_empty() && shown != PREVIEW_READ_ONLY, "{shown}");
    assert_eq!(shown, i18n::engine_reason(PREVIEW_READ_ONLY));
    assert_eq!(newest_notice(&app), PREVIEW_READ_ONLY, "the notifications the control channel reads stay English");
}
