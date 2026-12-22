//! The Design panel header's frame preset menu (#3851): it is there for several frames too and
//! resizes them all, and its search finds presets by name or by their numbers.

use egui::accesskit::{Live, Role};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::component_swap_default_tests::tree;
use crate::export_preview_tests::{click, labelled};
use crate::frame_presets::preset_matches;
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn at(u: &mut Ui, text: &str) -> Option<egui::Pos2> {
    labelled(u).into_iter().find(|(t, _)| t == text).map(|(_, p)| p)
}

/// The presets the search `query` finds, by name.
fn found(query: &str) -> Vec<&'static str> {
    figcraft_engine::cmd::create::FRAME_PRESETS.iter().filter(|(c, n, w, h)| preset_matches(query, c, n, *w, *h)).map(|p| p.1).collect()
}

#[test]
fn the_search_finds_presets_by_name_or_by_their_numbers() {
    assert_eq!(found("").len(), figcraft_engine::cmd::create::FRAME_PRESETS.len(), "no search: every preset");
    assert!(found("IPHONE 16 pro").contains(&"iPhone 16 Pro Max"), "by name, in any case");
    let tall = found("1920");
    assert!(tall.contains(&"Slide 16:9") && tall.contains(&"Instagram story"), "either side's number: {tall:?}");
    for typed in ["1920x1080", "1920 × 1080", "1920 1080"] {
        assert_eq!(found(typed), ["Slide 16:9"], "width then height, typed as {typed:?}");
    }
    assert!(!found("x post").contains(&"Desktop"), "an x in a name is not a size");
    assert!(found("nothing like this").is_empty());
}

#[test]
fn several_frames_keep_the_preset_menu_and_a_search_picks_one_for_all() {
    let mut s = Session::new();
    let a = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let b = id(s.execute("frame.create", &json!({"x": 200, "y": 0, "width": 50, "height": 80})).unwrap());
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let header = at(&mut u, "Frames").expect("the header names the frames");
    click(&mut u, header);
    assert!(at(&mut u, "iPhone 17").is_some(), "the menu lists the presets");
    // The search field has the keyboard as the menu opens.
    u.frame(vec![egui::Event::Text("1920x1080".into())]);
    assert!(at(&mut u, "iPhone 17").is_none(), "the search hides other presets");
    let slide = at(&mut u, "Slide 16:9").expect("the search finds the preset");
    click(&mut u, slide);
    let doc = u.app.session.doc().unwrap();
    for f in [a, b] {
        let n = doc.node(f).unwrap();
        assert_eq!((n.width, n.height), (1920.0, 1080.0), "every selected frame takes the preset's size");
    }
    let header = at(&mut u, "Frames").unwrap();
    click(&mut u, header);
    assert!(at(&mut u, "iPhone 17").is_some(), "reopening clears the search");
    u.frame(vec![egui::Event::Text("absent preset".into())]);
    let nodes = tree(&mut u);
    assert!(nodes.iter().any(|n| n.role() == Role::TextInput && n.label() == Some("Search presets") && n.value() == Some("absent preset")));
    assert!(nodes.iter().any(|n| n.role() == Role::Status && n.live() == Some(Live::Polite) && n.label() == Some("No matching presets")));
}
