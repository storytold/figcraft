//! An embed (the browser build at `<web>embed#join=<view link>`): it joins at once, shows the
//! file's canvas with nothing to edit with (no tabs, toolbar or panels, and they can't be brought
//! back), or with `#play` its prototype; and it refuses a link that could change the file.

use figcraft_engine::live::Access;
use serde_json::json;

use crate::live_tests::{Harness, has_text};

const LINK: &str = "figcraft://join?host=127.0.0.1:47900&file=f&token=t";

/// The window embedding the file behind `LINK` with `access`, its prototype if `play`; joined and
/// synced.
fn embedded(access: Access, play: bool) -> Harness {
    let (mut h, _) = Harness::new();
    h.app.session.execute("frame.create", &json!({"x": 400, "y": 0, "width": 200, "height": 200, "name": "Start"})).unwrap();
    h.app.session.execute("select.set", &json!({"ids": []})).unwrap();
    crate::view_only::embed(&mut h.app, LINK, play, None);
    assert!(has_text(&h.frames(2), "Opening the file…"), "until the file is here");
    assert!(h.app.ui.live.join.is_none() && h.app.ui.live.joining.is_none(), "no Join dialog: the link is joined at once");
    h.welcome_as(access);
    h.sync_as(access);
    h.frames(3);
    h
}

fn note(h: &Harness) -> String {
    h.app.inspect()["viewOnly"]["note"].as_str().unwrap_or_default().to_string()
}

#[test]
fn the_canvas_shows_with_nothing_to_edit_with() {
    let mut h = embedded(Access::View, false);
    assert!(note(&h).is_empty(), "{}", note(&h));
    assert!(h.app.session.live_shared(), "the joined file is in front");
    let shapes = h.frames(2);
    assert!(!has_text(&shapes, "Share") && !has_text(&shapes, "Layers"), "no toolbar or panels");
    assert!(h.app.session.ds().unwrap().view.ui_hidden);
    h.app.run("view.toggleUi", json!({}));
    h.frames(2);
    assert!(h.app.session.ds().unwrap().view.ui_hidden, "the interface can't be shown again");
    assert!(h.app.ui.present.is_none());
}

#[test]
fn play_starts_the_prototype() {
    let h = embedded(Access::View, true);
    assert!(note(&h).is_empty(), "{}", note(&h));
    assert!(h.app.ui.present.is_some(), "the presenter plays the joined file");
}

#[test]
fn a_link_that_could_edit_is_left() {
    for access in [Access::Edit, Access::Comment] {
        let h = embedded(access, false);
        assert!(note(&h).contains("Only a view link"), "{access:?}: {}", note(&h));
        assert!(!h.app.session.live_shared(), "{access:?}: the session was left");
    }
}
