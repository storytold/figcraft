//! Plugin panels docked in the sidebar (#2752): a panel asking for `"placement": "sidebar"` opens
//! its own tab in the left sidebar instead of a window, its controls call the plugin back, its close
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

    // Another tab, then the plugin's rail tab brings it back.
    u.app.ui.left_tab = LeftTab::File;
    u.frame(vec![]);
    assert_eq!(u.app.ui.left_tab, LeftTab::File, "only a newly docked panel switches the tab");
    let rail = find(&mut u, "Docked test").expect("a named plugin tab on the rail");
    click(&mut u, rail);
    assert_eq!(u.app.ui.left_tab, LeftTab::Plugins);

    // Its close button ends the session; the tab goes back to File.
    let close = find(&mut u, "Close Icon browser").expect("a close button named for the panel");
    click(&mut u, close);
    u.frame(vec![]);
    assert_eq!(u.app.session.execute("plugin.ui", &json!({"id": ID})).unwrap(), Value::Null);
    assert_eq!(u.app.ui.left_tab, LeftTab::File);
    assert!(find(&mut u, "Docked test").is_none());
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
    assert!(find(&mut u, "Docked test").is_none());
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

#[test]
fn docked_plugins_switch_without_replaying_and_closing_one_restores_the_other() {
    let mut u = Ui::new(session(Some("sidebar")));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let wasm = module_showing(&json!({"placement":"sidebar","title":"Inspector","controls":[
        {"type":"button","name":"read","label":"Read selection"}
    ]}));
    let second = "org.test.reader";
    let manifest = json!({"id":second,"name":"Reader","main":"p.wasm","api":2,"permissions":{"access":"write"}});
    u.app.session.execute("plugin.import", &json!({"manifest":manifest,"wasm":base64::engine::general_purpose::STANDARD.encode(wasm)})).unwrap();
    u.app.session.execute("plugin.run", &json!({"id":second})).unwrap();
    u.frame(vec![]);
    u.frame(vec![]);
    let before = u.app.session.ds().unwrap().history.undo.len();
    let tab = |u: &mut Ui, label: &str, selected: bool| {
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
        let n = nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == egui::accesskit::Role::Tab && n.label() == Some(label))
            .unwrap_or_else(|| panic!("missing tab {label}"));
        assert_eq!(n.is_selected(), Some(selected));
        let b = n.bounds().unwrap();
        Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    };
    tab(&mut u, "Reader", true);
    assert!(find(&mut u, "Read selection").is_some() && find(&mut u, "Place").is_none());
    let first = tab(&mut u, "Docked test", false);
    click(&mut u, first);
    tab(&mut u, "Docked test", true);
    assert!(find(&mut u, "Place").is_some() && find(&mut u, "Read selection").is_none());
    click(&mut u, first);
    assert!(u.app.ui.left_collapsed);
    click(&mut u, first);
    assert!(!u.app.ui.left_collapsed);
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), before);
    crate::control::handle(&mut u.app, &u.ctx, "ui.set", &json!({"dockedPlugin":second})).unwrap();
    tab(&mut u, "Reader", true);
    assert_eq!(u.app.inspect()["dockedPlugin"], second);
    crate::control::handle(&mut u.app, &u.ctx, "ui.set", &json!({"dockedPlugin":ID})).unwrap();
    let at = find(&mut u, "Close Icon browser").unwrap();
    click(&mut u, at);
    u.frame(vec![]);
    tab(&mut u, "Reader", true);
    assert!(find(&mut u, "Read selection").is_some());
    assert_eq!(u.app.session.execute("plugin.ui", &json!({"id":ID})).unwrap(), Value::Null);
}
