//! A presentation in an OS window of its own beside the editor: `proto.present {window: true}`
//! or the presenter's Options ▸ Open in new window opens it, it follows edits made in the editor,
//! closing it ends it, and a one-window build presents in a tab instead.
//!
//! The headless context has no renderer for other windows, so egui draws the window inside the
//! main one with the main window's input: these tests drive the editor through its commands.

use egui::{Pos2, Shape};
use serde_json::{Value, json};

use crate::present_tab_tests::{click, presenting};
use crate::present_tests::{Ui, setup};

fn window(u: &Ui) -> Value {
    u.app.inspect()["presentWindow"].clone()
}

/// The middle of the text `label` painted on screen (found without the AccessKit tree, which
/// counts as a screen reader running and keeps the presentation in the main window).
fn painted(u: &mut Ui, label: &str) -> Pos2 {
    fn find(shape: &Shape, label: &str) -> Option<Pos2> {
        match shape {
            // Menu items pad their text where a check mark would go.
            Shape::Text(t) if t.galley.text().trim() == label => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
            Shape::Vec(v) => v.iter().find_map(|s| find(s, label)),
            _ => None,
        }
    }
    let out = u.frame_output(vec![]);
    out.shapes.iter().rev().find_map(|c| find(&c.shape, label)).unwrap_or_else(|| panic!("no {label:?} painted"))
}

#[test]
fn the_prototype_plays_in_its_own_window_while_the_editor_stays_usable() {
    let (mut u, a, b, card) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.present", json!({"window": true}));
    assert_eq!(window(&u)["current"], json!(a), "the selected layer's frame plays in the window");
    assert!(!presenting(&u), "the main window keeps the editor");
    assert_eq!(u.app.inspect()["presentTabs"], json!([]));
    // The editor still edits, and the window shows the edits.
    u.run("node.set", json!({"id": a, "props": {"name": "Home"}}));
    assert_eq!(window(&u)["name"], "Home");
    let before = u.app.session.doc().unwrap().world_bounds(card).unwrap();
    u.run("node.set", json!({"id": card, "props": {"x": before.x0 + 10.0}}));
    assert!(u.app.session.doc().unwrap().world_bounds(card).unwrap().x0 > before.x0, "the editor moved the layer");
    u.run("select.set", json!({"ids": [b]}));
    assert_eq!(window(&u)["current"], json!(a), "selecting in the editor leaves the presentation where it is");
    // Closing the window ends the presentation.
    crate::control::handle(&mut u.app, &u.ctx, "ui.set", &json!({"presentWindow": false})).unwrap();
    u.frames(2, Vec::new);
    assert!(window(&u).is_null());
    assert!(!presenting(&u));
}

#[test]
fn a_presentation_tab_moves_into_a_window_from_its_options() {
    let (mut u, _, b, _) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.present", json!({"start": b}));
    assert!(presenting(&u));
    let options = painted(&mut u, "Options");
    click(&mut u, options);
    let item = painted(&mut u, "Open in new window");
    click(&mut u, item);
    assert!(!presenting(&u), "the tab closed back to the editor");
    assert_eq!(u.app.inspect()["presentTabs"], json!([]));
    assert_eq!(window(&u)["current"], json!(b), "the same prototype plays on in the window");
}

#[test]
fn closing_its_file_ends_the_presentation_in_a_window() {
    let (mut u, ..) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.present", json!({"window": true}));
    assert!(!window(&u).is_null());
    u.app.session.execute("file.new", &json!({})).unwrap();
    u.app.handle_ui_requests();
    u.frame(vec![]);
    assert!(!window(&u).is_null(), "another file in front leaves it playing");
    u.app.session.execute("file.close", &json!({"index": 0, "force": true})).unwrap();
    u.app.handle_ui_requests();
    u.frame(vec![]);
    assert!(window(&u).is_null());
}

#[test]
fn a_one_window_build_presents_in_a_tab_and_says_so() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"window": true}));
    assert!(window(&u).is_null());
    assert!(presenting(&u), "a presentation tab instead");
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(a));
    assert!(u.app.ui.toast.as_ref().is_some_and(|t| !t.0.is_empty()), "a message says why");
}
