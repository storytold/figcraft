//! The Preferences dialog in sections (#3727): every setting shows once, under the heading of its
//! section, the headings are headings to a screen reader, and each switch still sets its own
//! preference.

use std::sync::{Arc, Mutex};

use egui::accesskit::{Node, Role};
use egui::{Pos2, vec2};
use figcraft_engine::{Prefs, Session};

use crate::layers_drag_tests::Ui;

const SECTIONS: [&str; 5] = ["General", "Appearance", "Canvas", "Collaboration", "Files"];

/// Each switch, its section and the preference it sets.
type Switch = (&'static str, &'static str, fn(&Prefs) -> bool);
const SWITCHES: [Switch; 18] = [
    ("Keep tool selected after use", "General", |p| p.keep_tool),
    ("New shapes use the selected layer's color", "General", |p| p.shape_color_from_selection),
    ("Import SVG assets as groups", "General", |p| p.import_assets_as_groups),
    ("Scale imported assets to the zoom level", "General", |p| p.import_assets_at_zoom),
    ("Show new masks by default", "General", |p| p.show_new_masks),
    ("Rename duplicated layers", "General", |p| p.rename_duplicates),
    ("Use number keys for opacity", "General", |p| p.number_keys_opacity),
    ("Scroll wheel changes number fields", "General", |p| p.wheel_steps_fields),
    ("Start on the Home screen", "General", |p| p.start_on_home),
    ("Reduce motion", "Appearance", |p| p.reduce_motion),
    ("Highlight layers on hover", "Canvas", |p| p.highlight_on_hover),
    ("Show dimensions on objects", "Canvas", |p| p.show_dimensions),
    ("Redraw layers while dragging", "Canvas", |p| p.live_drag),
    ("Scroll wheel zoom", "Canvas", |p| p.scroll_wheel_zoom),
    ("Invert zoom direction", "Canvas", |p| p.invert_zoom),
    ("Follow when someone spotlights", "Collaboration", |p| p.follow_spotlight),
    ("Save files automatically", "Files", |p| p.auto_save),
    ("Keep unsaved files when quitting", "Files", |p| p.keep_unsaved),
];

/// The other settings, by their label, and their section.
const FIELDS: [(&str, &str); 8] = [
    ("Nudge amount", "General"),
    ("Language", "General"),
    ("Theme", "Appearance"),
    ("Accent color", "Appearance"),
    ("Interface size", "Appearance"),
    ("Board grid", "Canvas"),
    ("Your name", "Collaboration"),
    ("Server for online sharing", "Collaboration"),
];

/// Preferences open on a screen tall enough for all of them, with the AccessKit tree's nodes.
fn open() -> (Ui, Vec<Node>) {
    let mut u = Ui::new(Session::new());
    u.screen = vec2(1440.0, 3000.0);
    u.ctx.enable_accesskit();
    u.app.ui.preferences = true;
    let nodes = nodes(&mut u);
    (u, nodes)
}

fn nodes(u: &mut Ui) -> Vec<Node> {
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn top(n: &Node) -> f64 {
    n.bounds().expect("bounds").y0
}

fn center(n: &Node) -> Pos2 {
    let b = n.bounds().expect("bounds");
    Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

fn unique<'a>(nodes: &'a [Node], label: &str, role: Role) -> &'a Node {
    let mut matches = nodes.iter().filter(|n| n.role() == role && (n.label() == Some(label) || n.value() == Some(label)));
    let node = matches.next().unwrap_or_else(|| panic!("missing {label} ({role:?})"));
    assert!(matches.next().is_none(), "{label} appears twice");
    node
}

#[test]
fn every_setting_shows_once_under_its_sections_heading() {
    let (_, nodes) = open();
    let headings = SECTIONS.map(|s| unique(&nodes, s, Role::Heading));
    assert!(headings.windows(2).all(|w| top(w[0]) < top(w[1])));
    let rows = SWITCHES.iter().map(|(l, s, _)| (*l, *s, Role::CheckBox)).chain(FIELDS.iter().map(|(l, s)| (*l, *s, Role::Label)));
    for (label, section, role) in rows {
        let first = top(unique(&nodes, label, role));
        let i = SECTIONS.iter().position(|s| *s == section).unwrap();
        assert!(first > top(headings[i]), "{label} is under {section}");
        assert!(headings.get(i + 1).is_none_or(|next| first < top(next)), "{label} is above the section after {section}");
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn optional_controls_appear_once_with_their_sections() {
    struct Profile;
    impl crate::Services for Profile {
        fn design_image_dir(&self) -> Option<std::path::PathBuf> {
            Some(std::path::PathBuf::from("test-profile"))
        }
    }
    impl figcraft_engine::invite_links::LinkRegistrar for Profile {
        fn installed(&self) -> bool {
            false
        }
        fn registered(&self) -> bool {
            false
        }
        fn set(&mut self, _: bool) -> Result<(), String> {
            Ok(())
        }
    }
    let (mut u, initial) = open();
    assert!(!initial.iter().any(|n| n.label() == Some("Integrations")));
    u.app.services = Box::new(Profile);
    u.app.session.live.links = Some(Box::new(Profile));
    u.app.agents =
        Some(crate::agents::Agents::new(None, "Test".into(), craft_automation::agents::AgentSwitch::fixed(false, false), Box::new(|_, _| None)));
    let nodes = nodes(&mut u);
    let invite = top(unique(&nodes, "Open invite links in FigCraft", Role::CheckBox));
    assert!(top(unique(&nodes, "Collaboration", Role::Heading)) < invite && invite < top(unique(&nodes, "Files", Role::Heading)));
    let integrations = top(unique(&nodes, "Integrations", Role::Heading));
    for label in ["Clipboard images", "AI agents…"] {
        let mut rows = nodes.iter().filter(|n| n.label() == Some(label) || n.value() == Some(label));
        assert!(top(rows.next().expect(label)) > integrations);
        assert!(rows.next().is_none(), "{label} appears twice");
    }
}

#[test]
fn tab_keeps_the_focused_preference_visible_in_a_short_window() {
    use egui::accesskit::{Action, ActionRequest, TreeId};
    use egui::{Event, Key, Modifiers};

    let mut u = Ui::new(Session::new());
    u.screen.y = 600.0;
    u.ctx.enable_accesskit();
    u.app.ui.preferences = true;
    let tree = nodes(&mut u);
    let first = "Keep tool selected after use";
    let last = "Keep unsaved files when quitting";
    assert!(top(unique(&tree, last, Role::CheckBox)) > f64::from(u.screen.y));
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    let start = tree.nodes.iter().find(|(_, n)| n.label() == Some(first)).unwrap().0;
    u.frame(vec![Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: start, data: None })]);

    let press = |u: &mut Ui, key, modifiers| {
        let events = [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        u.frame_with(events.into(), modifiers);
    };
    for (modifiers, destination) in [(Modifiers::NONE, last), (Modifiers::SHIFT, first)] {
        for step in 0..100 {
            press(&mut u, Key::Tab, modifiers);
            // Shift+Tab defers focus a pass, then the scroll area applies the new offset at layout.
            for _ in 0..3 {
                u.frame(vec![]);
            }
            let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
            let id = u.ctx.memory(|m| m.focused()).expect("Tab focuses a control");
            let response = u.ctx.read_response(id).unwrap();
            let label = tree.nodes.iter().find(|(k, _)| *k == id.accesskit_id()).and_then(|(_, n)| n.label());
            assert!(response.interact_rect.contains_rect(response.rect), "{label:?} is clipped: {:?} of {:?}", response.interact_rect, response.rect);
            if label == Some(destination) {
                break;
            }
            assert!(step < 99, "Tab must reach {destination}");
        }
        if destination == last {
            let before = u.app.session.prefs.keep_unsaved;
            press(&mut u, Key::Space, Modifiers::NONE);
            assert_ne!(u.app.session.prefs.keep_unsaved, before);
        }
    }
}

#[test]
fn each_switch_saves_its_own_preference() {
    let (mut u, _) = open();
    struct Saved(Arc<Mutex<Vec<u8>>>);
    impl crate::Services for Saved {
        fn save_prefs(&mut self, prefs: &Prefs) {
            *self.0.lock().unwrap() = serde_json::to_vec(prefs).unwrap();
        }
    }
    let saved = Arc::new(Mutex::new(Vec::new()));
    u.app.services = Box::new(Saved(saved.clone()));
    for (label, _, get) in SWITCHES {
        let before = u.app.session.prefs.clone();
        let nodes = nodes(&mut u);
        let p = center(unique(&nodes, label, Role::CheckBox));
        u.button(p, true);
        u.button(p, false);
        u.app.save_prefs();
        let after = &u.app.session.prefs;
        let restored: Prefs = serde_json::from_slice(&saved.lock().unwrap()).unwrap();
        assert_eq!(&restored, after, "{label} round trips");
        assert_ne!(get(after), get(&before), "{label} switches its preference");
        for (other, _, other_get) in SWITCHES.iter().filter(|(l, _, _)| *l != label) {
            assert_eq!(other_get(after), other_get(&before), "{label} leaves {other} alone");
        }
    }
}
