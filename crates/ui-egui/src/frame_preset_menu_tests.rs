//! The Design panel header's frame preset menu (#3851): it is there for several frames too and
//! resizes them all, and its search finds presets by name or by their numbers.

use egui::accesskit::{Action, ActionRequest, HasPopup, Live, Role, TreeId};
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
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let (header, button) = nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some("Frames")).expect("frame preset button");
    assert_eq!(button.has_popup(), Some(HasPopup::Menu));
    assert_eq!(button.is_expanded(), Some(false));
    u.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: *header,
        data: None,
    })]);
    assert!(at(&mut u, "iPhone 17").is_some(), "the menu lists the presets");
    assert!(tree(&mut u).iter().any(|n| n.label() == Some("Frames") && n.is_expanded() == Some(true)));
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

#[test]
fn frame_header_resize_actions_require_a_single_frame() {
    for single in [true, false] {
        let mut s = Session::new();
        let parent = id(s.execute("frame.create", &json!({})).unwrap());
        let child = id(s.execute("frame.create", &json!({"parent": parent})).unwrap());
        let selection = if single { vec![parent] } else { vec![child, parent] };
        s.execute("select.set", &json!({"ids": selection})).unwrap();
        let mut u = Ui::new(s);
        u.ctx.enable_accesskit();
        let nodes = tree(&mut u);
        let header = if single { "Frame" } else { "Frames" };
        assert!(nodes.iter().any(|n| n.label() == Some(header) && n.has_popup() == Some(HasPopup::Menu)));
        for action in ["Swap orientation", "Fit to contents"] {
            assert_eq!(nodes.iter().any(|n| n.role() == Role::Button && n.label() == Some(action)), single, "{action}");
        }
    }
}

#[test]
fn a_slide_preset_preserves_a_rotated_childs_constrained_left_edge() {
    for child_first in [true, false] {
        let mut s = Session::new();
        let parent = id(s.execute("frame.create", &json!({"width": 1280, "height": 720})).unwrap());
        let child = id(s.execute("frame.create", &json!({"parent": parent, "x": 100, "width": 640, "height": 440})).unwrap());
        s.execute("node.set", &json!({"id": child, "props": {"rotation": -90, "constraints": {"horizontal": "leftRight"}}})).unwrap();
        let left = s.doc().unwrap().world_bounds(child).unwrap().x0;
        let selection = if child_first { [child, parent] } else { [parent, child] };
        s.execute("select.set", &json!({"ids": selection})).unwrap();
        let mut u = Ui::new(s);
        let header = at(&mut u, "Frames").unwrap();
        click(&mut u, header);
        u.frame(vec![egui::Event::Text("1920x1080".into())]);
        let slide = at(&mut u, "Slide 16:9").unwrap();
        click(&mut u, slide);
        let doc = u.app.session.doc().unwrap();
        for f in selection {
            let n = doc.node(f).unwrap();
            assert_eq!((n.width, n.height), (1920.0, 1080.0));
        }
        let after = doc.world_bounds(child).unwrap().x0;
        assert!((after - left).abs() < 1e-9, "left edge moved from {left} to {after}");
    }
}

#[test]
fn a_slide_preset_keeps_a_frame_in_a_scaling_group_at_the_groups_scaled_origin() {
    for inner_first in [true, false] {
        let mut s = Session::new();
        let parent = id(s.execute("frame.create", &json!({"width": 960, "height": 540})).unwrap());
        let inner = id(s.execute("frame.create", &json!({"parent": parent, "width": 960, "height": 540})).unwrap());
        let group = id(s.execute("object.group", &json!({"ids": [inner]})).unwrap());
        s.execute("node.set", &json!({"id": group, "props": {"constraints": {"horizontal": "scale", "vertical": "scale"}}})).unwrap();
        let origin = s.doc().unwrap().world_bounds(inner).unwrap().origin();
        let selection = if inner_first { [inner, parent] } else { [parent, inner] };
        s.execute("select.set", &json!({"ids": selection})).unwrap();
        let mut u = Ui::new(s);
        let header = at(&mut u, "Frames").unwrap();
        click(&mut u, header);
        u.frame(vec![egui::Event::Text("1920x1080".into())]);
        let slide = at(&mut u, "Slide 16:9").unwrap();
        click(&mut u, slide);
        let doc = u.app.session.doc().unwrap();
        for f in selection {
            let n = doc.node(f).unwrap();
            assert_eq!((n.width, n.height), (1920.0, 1080.0));
        }
        let after = doc.world_bounds(inner).unwrap().origin();
        assert!((after - origin).hypot() < 1e-9, "inner frame moved from {origin:?} to {after:?}");
    }
}

#[test]
fn a_preset_resizes_nested_frames_in_either_selection_order_as_one_edit() {
    for child_first in [true, false] {
        let mut s = Session::new();
        let parent = id(s.execute("frame.create", &json!({"width": 1920, "height": 1080})).unwrap());
        let child = id(s.execute("frame.create", &json!({"parent": parent, "y": 400, "width": 640, "height": 720})).unwrap());
        s.execute("node.set", &json!({"id": child, "props": {"constraints": {"horizontal": "leftRight", "vertical": "bottom"}}})).unwrap();
        let v = id(s.execute("vector.create", &json!({"parent": child, "points": [[0, 0], [60, 0], [20, 30]], "closed": true})).unwrap());
        s.execute("node.set", &json!({"id": v, "props": {"constraints": {"horizontal": "scale"}}})).unwrap();
        let selection = if child_first { [child, parent] } else { [parent, child] };
        s.execute("select.set", &json!({"ids": selection})).unwrap();
        let mut u = Ui::new(s);
        let header = at(&mut u, "Frames").unwrap();
        click(&mut u, header);
        assert!(at(&mut u, "iPhone 17").is_some());
        u.frame(vec![egui::Event::Text("1280x720".into())]);
        let tv = at(&mut u, "TV").unwrap();
        click(&mut u, tv);
        let sizes = |u: &Ui| {
            [parent, child].map(|id| {
                let n = u.app.session.doc().unwrap().node(id).unwrap();
                (n.width, n.height)
            })
        };
        assert_eq!(sizes(&u), [(1280.0, 720.0); 2]);
        let doc = u.app.session.doc().unwrap();
        assert_eq!(doc.node(child).unwrap().transform.as_coeffs()[5], 40.0);
        let network = figcraft_engine::vectoredit::network(doc, v).unwrap();
        let points: Vec<_> = network.vertices.iter().map(|v| (v.point().x, v.point().y)).collect();
        assert_eq!(points, [(0.0, 0.0), (120.0, 0.0), (40.0, 30.0)]);
        u.app.session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(sizes(&u), [(1920.0, 1080.0), (640.0, 720.0)]);
    }
}
