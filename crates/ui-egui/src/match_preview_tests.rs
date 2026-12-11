//! Holding Shift on Select matching previews its layers: the canvas outlines the set the command
//! then selects, and the preview goes when Shift is released.

use egui::{Event, Modifiers};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

fn rect(s: &mut Session, name: &str, x: i32) -> NodeId {
    let v = s.execute("node.create", &json!({"type": "rectangle", "x": x, "y": 0, "width": 40, "height": 20, "name": name})).unwrap();
    NodeId(v["id"].as_u64().unwrap())
}

#[test]
fn shift_on_the_pending_action_previews_what_it_selects() {
    let mut s = Session::new();
    let a = rect(&mut s, "Card", 0);
    let b = rect(&mut s, "Card", 100);
    let other = rect(&mut s, "Other", 200);
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    let previewed = {
        let ds = u.app.session.ds().unwrap();
        figcraft_engine::cmd::edit::matching_layers(&ds.doc, ds.page, &ds.selection)
    };
    assert!(previewed.contains(&b) && !previewed.contains(&other), "the preview holds the matches only: {previewed:?}");

    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text("Select matching".into())]);
    let q = u.app.ui.palette.clone().unwrap();
    let rows = crate::menus::palette_sections(&u.app, &q, crate::menus::PaletteTab::All);
    let first = rows.iter().flat_map(|(_, r)| r).next().map(|r| r.key.clone());
    assert_eq!(first.as_deref(), Some("command:select.matching"), "the search puts the action first");

    u.frame(vec![]);
    assert!(!u.app.ui.match_preview, "no preview without Shift");
    u.frame_with(vec![], Modifiers::SHIFT);
    assert!(u.app.ui.match_preview, "Shift on the pending action previews it");
    u.frame(vec![]);
    assert!(!u.app.ui.match_preview, "releasing Shift ends the preview");

    // Another pending action previews nothing.
    u.app.ui.palette = Some("zoom in".into());
    u.frame(vec![]);
    u.frame_with(vec![], Modifiers::SHIFT);
    assert!(!u.app.ui.match_preview, "only Select matching previews");

    u.app.session.execute("select.matching", &json!({})).unwrap();
    assert_eq!(u.app.session.selection(), previewed, "the command selects exactly the previewed set");
}
