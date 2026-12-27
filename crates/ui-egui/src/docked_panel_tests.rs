//! Plugin panels docked in the sidebar (#2752): a panel asking for `"placement": "sidebar"` opens
//! the left sidebar's Plugins tab instead of a window, its controls call the plugin back, its close
//! button ends the session and the tab goes with it; a floating panel still opens as a window.

use base64::Engine as _;
use egui::Pos2;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::LeftTab;
use crate::layers_drag_tests::Ui;
use crate::plugin_panel_tests::module_showing;

const ID: &str = "org.test.docked";

/// A session running a plugin whose panel shows with `placement` (none: the default).
fn session(placement: Option<&str>) -> Session {
    let mut spec = json!({"title": "Icon browser", "controls": [
        {"type": "text", "name": "query", "label": "Search"},
        {"type": "button", "name": "place", "label": "Place"}
    ]});
    if let Some(p) = placement {
        spec["placement"] = json!(p);
    }
    let wasm = base64::engine::general_purpose::STANDARD.encode(module_showing(&spec));
    let manifest = json!({"id": ID, "name": "Docked test", "main": "p.wasm", "api": 2, "permissions": {"access": "write"}});
    let mut s = Session::new();
    s.execute("plugin.import", &json!({"manifest": manifest, "wasm": wasm})).unwrap();
    s.execute("plugin.run", &json!({"id": ID})).unwrap();
    s
}

/// The accessibility tree's node named `label`: its centre, if drawn.
fn find(u: &mut Ui, label: &str) -> Option<Pos2> {
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let b = tree.into_iter().map(|(_, n)| n).find(|n| n.label() == Some(label))?.bounds()?;
    Some(Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
}

fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

fn press(u: &mut Ui, key: egui::Key, modifiers: egui::Modifiers) {
    let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    u.frame(vec![event(true), event(false)]);
    u.frame(vec![]);
}

#[test]
fn closing_a_pinned_plugin_leaves_a_launcher_until_it_is_unpinned() {
    let mut u = Ui::new(session(Some("sidebar")));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let pin = find(&mut u, "Pin Docked test for this session").expect("pin the panel");
    click(&mut u, pin);
    let launcher = "Docked test — open pinned plugin";
    assert!(find(&mut u, launcher).is_none(), "no launch while running");
    let close = find(&mut u, "Close Icon browser").unwrap();
    click(&mut u, close);
    assert!(u.app.session.plugins.panel(ID).is_none());
    let launch = find(&mut u, launcher).expect("still on the rail");
    assert!(launch.x < u.app.canvas.rect.min.x);
    press(&mut u, egui::Key::F6, egui::Modifiers::SHIFT);
    for _ in 0..50 {
        if crate::a11y::focused_name(&u.ctx) == launcher {
            break;
        }
        press(&mut u, egui::Key::Tab, egui::Modifiers::NONE);
    }
    assert_eq!(crate::a11y::focused_name(&u.ctx), launcher);
    press(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(u.app.session.plugins.panel(ID).is_some());
    let unpin = find(&mut u, "Unpin Docked test").unwrap();
    click(&mut u, unpin);
    let close = find(&mut u, "Close Icon browser").unwrap();
    click(&mut u, close);
    assert!(find(&mut u, launcher).is_none());
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn a_pin_keeps_the_last_rail_tab_reachable_in_a_short_window() {
    let mut u = Ui::new(session(Some("sidebar")));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let pin = find(&mut u, "Pin Docked test for this session").unwrap();
    click(&mut u, pin);
    let close = find(&mut u, "Close Icon browser").unwrap();
    click(&mut u, close);
    u.screen.y = 410.0;
    u.frame(vec![]);
    press(&mut u, egui::Key::F6, egui::Modifiers::SHIFT);
    for _ in 0..50 {
        if crate::a11y::focused_name(&u.ctx) == "Variables" {
            break;
        }
        press(&mut u, egui::Key::Tab, egui::Modifiers::NONE);
    }
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Variables");
    for _ in 0..24 {
        u.frame(vec![]);
    }
    let at = find(&mut u, "Variables").expect("the bottom control");
    assert!(at.y < u.screen.y, "focused control at {at:?} should be on screen");
    click(&mut u, at);
    assert!(u.app.ui.variables.is_some());
}

#[test]
fn a_docked_panel_opens_the_plugins_tab_in_the_sidebar() {
    let mut u = Ui::new(session(Some("sidebar")));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    assert_eq!(u.app.ui.left_tab, LeftTab::Plugins, "the newly docked panel shows its tab");
    assert!(!u.app.ui.left_collapsed);
    assert_eq!(u.app.session.execute("plugin.ui", &json!({"id": ID})).unwrap()["placement"], "sidebar");
    let place = find(&mut u, "Place").expect("the panel's button in the sidebar");
    assert!(place.x < u.app.canvas.rect.min.x, "drawn in the sidebar, left of the canvas, not in a window over it");
    assert!(find(&mut u, "Search").is_some());

    // Its button calls the plugin back, as a window's does.
    let before = u.app.session.ds().unwrap().history.undo.len();
    click(&mut u, place);
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), before + 1, "the plugin drew");

    // Another tab, then the rail's Plugins item brings it back.
    u.app.ui.left_tab = LeftTab::File;
    u.frame(vec![]);
    assert_eq!(u.app.ui.left_tab, LeftTab::File, "only a newly docked panel switches the tab");
    let rail = find(&mut u, "Plugins").expect("a Plugins tab on the rail");
    click(&mut u, rail);
    assert_eq!(u.app.ui.left_tab, LeftTab::Plugins);

    // Its close button ends the session; the tab goes back to File.
    let close = find(&mut u, "Close Icon browser").expect("a close button named for the panel");
    click(&mut u, close);
    u.frame(vec![]);
    assert_eq!(u.app.session.execute("plugin.ui", &json!({"id": ID})).unwrap(), Value::Null);
    assert_eq!(u.app.ui.left_tab, LeftTab::File);
    assert!(find(&mut u, "Plugins").is_none(), "no Plugins tab without a docked panel");
}

#[test]
fn a_floating_panel_stays_a_window() {
    let mut u = Ui::new(session(None));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    assert_eq!(u.app.ui.left_tab, LeftTab::File);
    assert_eq!(u.app.session.execute("plugin.ui", &json!({"id": ID})).unwrap()["placement"], "floating");
    let place = find(&mut u, "Place").expect("the panel's button");
    assert!(place.x > u.app.canvas.rect.min.x, "in its window over the canvas, not the sidebar");
    assert!(find(&mut u, "Plugins").is_none());
}

/// A panel asking for a placement there is no such thing as isn't shown (the plugin hears why).
#[test]
fn an_unknown_placement_shows_no_panel() {
    let wasm = base64::engine::general_purpose::STANDARD.encode(module_showing(&json!({"placement": "toolbar", "controls": []})));
    let manifest = json!({"id": ID, "name": "Docked test", "main": "p.wasm", "api": 2, "permissions": {"access": "write"}});
    let mut s = Session::new();
    s.execute("plugin.import", &json!({"manifest": manifest, "wasm": wasm})).unwrap();
    assert!(s.execute("plugin.run", &json!({"id": ID})).is_err(), "this plugin fails when its panel is refused");
    assert!(s.plugins.panels.is_empty());
}
