//! The Actions palette, driven headless: runs from it record recents (newest first, capped),
//! sections group commands by menu, a search covers every command with the best matches first,
//! Up/Down move the highlight and Enter runs it, gone entries drop out of Recents, a used plugin
//! resolves back to a row, and a press outside the panel closes it.

use egui::{Event, Key, Modifiers, Pos2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

#[test]
fn palette_runs_record_recents_newest_first_and_capped() {
    let mut u = Ui::new(Session::new());
    // Menus, shortcuts and context menus don't touch the palette's Recents.
    crate::menus::invoke(&mut u.app, "view.zoomIn");
    assert!(u.app.session.prefs.recent_actions.is_empty(), "only the palette records recents");
    for id in ["view.zoomIn", "view.zoomOut", "edit.copyAsText", "style.list", "edit.findReplace", "edit.copyAsCss", "view.zoomIn"] {
        crate::menus::run_action(&mut u.app, &format!("command:{id}"));
    }
    let r = &u.app.session.prefs.recent_actions;
    assert_eq!(r.len(), figcraft_engine::MAX_RECENT_ACTIONS, "recents are capped: {r:?}");
    assert_eq!(r[0], "command:view.zoomIn", "a re-run moves to the front: {r:?}");
    assert_eq!(r.iter().filter(|k| k.as_str() == "command:view.zoomIn").count(), 1, "no duplicates: {r:?}");
    assert!(!r.contains(&"command:view.zoomOut".to_string()), "the oldest drops out: {r:?}");
}

#[test]
fn sections_group_by_menu_in_catalog_order() {
    let groups = crate::menus::command_sections("");
    assert!(!groups.is_empty(), "the catalog has commands");
    assert_eq!(groups[0].0, "File", "catalog order starts at File");
    for (group, rows) in &groups {
        assert!(!rows.is_empty(), "{group} has no rows");
        for row in rows {
            assert!(row.key.starts_with("command:"), "unexpected key {}", row.key);
        }
    }
    let names: Vec<&str> = groups.iter().map(|(g, _)| g.as_str()).collect();
    assert!(names.contains(&"File") && names.contains(&"Edit"), "menus group: {names:?}");
    assert!(!names.iter().any(|g| g.starts_with("Plugins")), "plugins have their own tab");
}

#[test]
fn query_filters_to_matches() {
    let groups = crate::menus::command_sections("save");
    let labels: Vec<&str> = groups.iter().flat_map(|(_, rows)| rows.iter().map(|r| r.label.as_str())).collect();
    assert!(!labels.is_empty(), "something matches 'save'");
    assert!(labels.iter().all(|l| l.to_lowercase().contains("save")), "only matches: {labels:?}");
    assert!(crate::menus::command_sections("zzz-no-such-action").iter().all(|(_, r)| r.is_empty()));
}

/// The handoff mode is "Developer Mode", and the name it had before is still a search term: a
/// person who knows "Dev Mode" finds the command, and its row reads the new name.
#[test]
fn the_old_name_still_finds_the_mode() {
    let rows: Vec<(String, String)> =
        crate::menus::command_sections("dev mode").iter().flat_map(|(_, rows)| rows.iter().map(|r| (r.key.clone(), r.label.clone()))).collect();
    assert!(rows.iter().any(|(key, _)| key == "command:view.devMode"), "'dev mode' finds the mode: {rows:?}");
    assert!(
        rows.iter().filter(|(key, _)| key == "command:view.devMode").all(|(_, label)| label == "Developer Mode"),
        "and reads the new name: {rows:?}"
    );
    // Without the alias the words don't match the label or the id.
    assert!(!rows.iter().any(|(key, label)| key != "command:view.devMode" && label.contains("Developer Mode")), "only that row: {rows:?}");
}

#[test]
fn gone_entries_drop_out_of_recents() {
    let u = Ui::new(Session::new());
    assert!(crate::menus::recent_row(&u.app, "command:nope.nope", "").is_none(), "gone commands drop out");
    assert!(crate::menus::recent_row(&u.app, "plugin:nope.nope/nope", "").is_none(), "gone plugins drop out");
    assert!(crate::menus::recent_row(&u.app, "widget:nope", "").is_none(), "gone widgets drop out");
}

/// A used plugin (API 4, several commands) resolves back to a Recents row.
#[test]
fn used_plugin_resolves_to_a_recent_row() {
    let mut u = Ui::new(Session::new());
    let plugin: figcraft_engine::plugins::InstalledPlugin = serde_json::from_value(json!({
        "manifest": {
            "id": "dev.local.solar-icons",
            "name": "Solar icons",
            "main": "solar_icons.wasm",
            "api": 4,
            "commands": [
                {"id": "panel", "label": "Panel"},
                {"id": "grid", "label": "Grid"},
            ],
        },
    }))
    .unwrap();
    u.app.session.prefs.plugins.push(plugin);
    crate::menus::record_recent(&mut u.app, "plugin:dev.local.solar-icons/panel");
    let row = crate::menus::recent_row(&u.app, "plugin:dev.local.solar-icons/panel", "").expect("a used plugin stays in Recents");
    assert_eq!(row.label, "Solar icons — Panel");
    assert!(crate::menus::recent_row(&u.app, "plugin:dev.local.solar-icons/panel", "zzz").is_none(), "the query filters recents");
}

/// A press outside the panel closes it; the opening press is spared once.
#[test]
fn outside_press_closes_the_panel() {
    let mut u = Ui::new(Session::new());
    u.app.ui.palette = Some(String::new());
    u.app.ui.palette_armed = true;
    // The opening press: spared, and disarmed.
    u.button(Pos2::new(720.0, 20.0), true);
    u.button(Pos2::new(720.0, 20.0), false);
    assert!(u.app.ui.palette.is_some(), "the opening press is spared");
    // The next press outside: closed.
    u.button(Pos2::new(720.0, 20.0), true);
    u.button(Pos2::new(720.0, 20.0), false);
    assert!(u.app.ui.palette.is_none(), "an outside press closes the panel");
    // One click is enough: the spare expires on frames without a press.
    u.app.ui.palette = Some(String::new());
    u.app.ui.palette_armed = true;
    u.frame(vec![]);
    u.button(Pos2::new(720.0, 20.0), true);
    u.button(Pos2::new(720.0, 20.0), false);
    assert!(u.app.ui.palette.is_none(), "a single outside press closes the panel");
}

fn rows(groups: &[(String, Vec<crate::menus::ActionRow>)]) -> Vec<&crate::menus::ActionRow> {
    groups.iter().flat_map(|(_, rows)| rows).collect()
}

/// A search reaches commands no menu lists (in an "Other" group), not just menu items.
#[test]
fn search_covers_every_command() {
    let menu = figcraft_engine::catalog::MENU;
    let spec = figcraft_engine::all_commands()
        .iter()
        .find(|c| !menu.iter().any(|m| m.id == c.id) && !figcraft_engine::cmd::needs_params(c.id))
        .expect("a command no menu lists that runs without parameters");
    let groups = crate::menus::command_sections(spec.id);
    let key = format!("command:{}", spec.id);
    let group = groups.iter().find(|(_, rows)| rows.iter().any(|r| r.key == key)).map(|(g, _)| g.as_str());
    assert_eq!(group, Some("Other"), "{} is found: {:?}", spec.id, groups.iter().map(|(g, _)| g).collect::<Vec<_>>());
    // Without a query the palette lists the menus' items only.
    assert!(rows(&crate::menus::command_sections("")).iter().all(|r| r.key != key));
}

/// Labels starting with the query come first, the shortest first; the rest are capped.
#[test]
fn search_ranks_prefix_matches_first() {
    let groups = crate::menus::command_sections("zoom");
    let hits = rows(&groups);
    let first = hits.first().expect("something matches 'zoom'");
    assert!(first.label.to_lowercase().starts_with("zoom"), "a prefix match leads: {}", first.label);
    let shortest = hits.iter().filter(|r| r.label.to_lowercase().starts_with("zoom")).map(|r| r.label.chars().count()).min();
    assert_eq!(Some(first.label.chars().count()), shortest, "the shortest prefix match leads");
    assert!(rows(&crate::menus::command_sections("e")).len() <= 60, "a broad search is capped");
}

fn key(u: &mut Ui, k: Key) {
    u.frame(vec![
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
}

#[test]
fn choosing_version_history_opens_the_panel() {
    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = Ui::new(Session::new());
    u.app.session.execute("file.saveVersion", &json!({"name": "Checkpoint"})).unwrap();
    crate::menus::invoke(&mut u.app, "version.list");
    assert!(!u.app.ui.versions.open, "listing versions is read-only");
    crate::menus::record_recent(&mut u.app, "command:version.list");
    for query in ["version", "list versions"] {
        let groups = crate::menus::palette_sections(&u.app, query, crate::menus::PaletteTab::All);
        assert!(rows(&groups).iter().all(|row| row.key != "command:version.list"), "{query} includes the data-only query");
    }
    crate::shortcuts_tests::press(&mut u, Key::K, Modifiers::COMMAND);
    u.frame(vec![]);
    u.frame(vec![Event::Text("version history".into())]);
    let query = u.app.ui.palette.as_deref().unwrap();
    assert_eq!(query, "version history");
    let groups = crate::menus::palette_sections(&u.app, query, crate::menus::PaletteTab::All);
    assert_eq!(rows(&groups).first().unwrap().key, "command:file.versionHistory");
    assert_eq!(u.app.ui.palette_hi, 0);
    key(&mut u, Key::Enter);
    assert!(u.app.ui.palette.is_none());
    assert!(u.app.ui.versions.open);
}

/// Up and Down move the highlight (it stops at the ends); Enter runs the highlighted row.
#[test]
fn arrows_move_the_highlight_and_enter_runs_it() {
    let mut u = Ui::new(Session::new());
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text("zoom".into())]);
    assert_eq!(u.app.ui.palette.as_deref(), Some("zoom"));
    assert_eq!(u.app.ui.palette_hi, 0, "a search starts at the first row");
    key(&mut u, Key::ArrowUp);
    assert_eq!(u.app.ui.palette_hi, 0, "it stops at the top");
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::ArrowDown);
    key(&mut u, Key::ArrowUp);
    assert_eq!(u.app.ui.palette_hi, 1);
    let want = rows(&crate::menus::palette_sections(&u.app, "zoom", crate::menus::PaletteTab::All)).get(1).map(|r| r.key.clone()).expect("two rows");
    key(&mut u, Key::Enter);
    assert!(u.app.ui.palette.is_none(), "Enter runs a row and closes the palette");
    assert_eq!(u.app.session.prefs.recent_actions.first(), Some(&want), "the highlighted row ran");
}

/// A trackpad tap sends the press and the release in one frame; the press must not close a
/// context menu the release just opened, but a later outside press still does. The runtime ends a
/// pass at its press, so the release, which opens the menu, arrives in the next frame.
#[test]
fn context_menu_survives_a_same_frame_tap() {
    let mut u = Ui::new(Session::new());
    let p = Pos2::new(1000.0, 600.0);
    let b = |pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(p), b(true), b(false)]);
    u.frame(vec![]);
    assert!(u.app.ui.context_menu.is_some(), "the opening tap's press is spared");
    u.frame(vec![]);
    assert!(u.app.ui.context_menu.is_some(), "the menu stays open");
    // A second tap elsewhere while the menu is open replaces it and survives too.
    let q = Pos2::new(600.0, 400.0);
    let b2 = |pressed| Event::PointerButton { pos: q, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(q), b2(true), b2(false)]);
    u.frame(vec![]);
    assert!(u.app.ui.context_menu.is_some(), "a repeat tap keeps the replaced menu open");
    let far = Pos2::new(100.0, 100.0);
    u.button(far, true);
    u.button(far, false);
    assert!(u.app.ui.context_menu.is_none(), "a later outside press closes the menu");
}

/// Every row a search for `q` offers: (key, label).
fn offered(q: &str) -> Vec<(String, String)> {
    crate::menus::command_sections(q).into_iter().flat_map(|(_, rows)| rows.into_iter().map(|r| (r.key, r.label))).collect()
}

#[test]
fn a_search_offers_only_what_runs_and_one_row_per_label() {
    // Place image runs what the menu item does (the file dialog); the command that needs the
    // image's data or path isn't offered on its own (#1574).
    let found = offered("place image");
    assert!(found.iter().any(|(k, _)| k == "command:file.placeImage"), "{found:?}");
    assert!(!found.iter().any(|(k, _)| k == "command:image.place"), "{found:?}");
    // Generally: no row needs parameters a palette run can't give unless a menu item runs it, and
    // a row no menu item gives doesn't read like another row.
    for q in ["place", "image", "comment", "tool", "export", "page", "a"] {
        let found = offered(q);
        let same = |l: &str| l.trim().trim_end_matches(['…', '.']).trim_end().to_lowercase();
        for (key, label) in &found {
            let id = key.trim_start_matches("command:");
            if figcraft_engine::catalog::MENU.iter().any(|m| m.id == id) {
                continue;
            }
            assert!(!figcraft_engine::cmd::needs_params(id), "{q:?} offers {id}, which needs parameters");
            let twins = found.iter().filter(|(_, l)| same(l) == same(label)).count();
            assert_eq!(twins, 1, "{q:?} offers {label:?} twice: {found:?}");
        }
    }
}

/// A layer's id, or its link as Copy link to selection copies it, typed in the palette offers that
/// layer first; Enter selects it, opening its page, and brings it into view. A page's id opens the
/// page; an id no layer has, or a word, offers no layer (#3628).
#[test]
fn a_layer_id_or_link_selects_that_layer() {
    let mut u = Ui::new(Session::new());
    let s = &mut u.app.session;
    let first = s.page().unwrap();
    let second = figcraft_doc::NodeId(s.execute("page.add", &json!({})).unwrap()["id"].as_u64().unwrap());
    let v = s.execute("shape.rectangle", &json!({"x": 5000, "y": 4000, "width": 30, "height": 30})).unwrap();
    let layer = figcraft_doc::NodeId(v["id"].as_u64().unwrap());
    s.execute("page.select", &json!({"id": first.0})).unwrap();
    s.execute("select.set", &json!({"ids": []})).unwrap();
    // An empty page named with a hyphen is a divider: no page to open.
    let divider = figcraft_doc::NodeId(s.execute("page.add", &json!({})).unwrap()["id"].as_u64().unwrap());
    s.execute("page.rename", &json!({"id": divider.0, "name": "-"})).unwrap();
    s.execute("page.select", &json!({"id": first.0})).unwrap();
    // Where the first page was left, which coming back to it restores.
    s.execute("view.set", &json!({"zoom": 0.5, "cx": -321, "cy": 123})).unwrap();
    let left = |u: &Ui| {
        let v = &u.app.session.ds().unwrap().view;
        (v.cx, v.cy, v.zoom)
    };
    let first_view = left(&u);
    let off_view = |u: &Ui| {
        let ds = u.app.session.ds().unwrap();
        let v = &ds.view;
        // The layer's centre lies outside the part of the page the canvas shows.
        (v.cx - 5015.0).abs() > v.vw / (2.0 * v.zoom) || (v.cy - 4015.0).abs() > v.vh / (2.0 * v.zoom)
    };
    assert!(off_view(&u), "the layer starts out of view");

    for q in [layer.0.to_string(), format!("0:{}", layer.0), format!(" {} ", layer.link())] {
        let first_row = rows(&crate::menus::palette_sections(&u.app, &q, crate::menus::PaletteTab::All)).first().map(|r| r.key.clone());
        assert_eq!(first_row, Some(format!("layer:{}", layer.0)), "{q:?} offers the layer first");
    }
    let words = [format!("ratio 16:{}", layer.0), format!("x{}", layer.0), format!("figcraft://node/0:{}", layer.0), divider.0.to_string()];
    for q in ["999999", "figcraft://node/999999", "zoom"].into_iter().map(String::from).chain(words) {
        let keys: Vec<String> =
            rows(&crate::menus::palette_sections(&u.app, &q, crate::menus::PaletteTab::All)).iter().map(|r| r.key.clone()).collect();
        assert!(keys.iter().all(|k| !k.starts_with("layer:")), "{q:?} offers no layer: {keys:?}");
    }

    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text(layer.link())]);
    // A screen reader reads the row as drawn: the layer's name and its id, highlighted.
    u.ctx.enable_accesskit();
    let row = crate::component_swap_default_tests::tree(&mut u)
        .into_iter()
        .find(|n| {
            n.role() == egui::accesskit::Role::ListBoxOption
                && n.label().is_some_and(|l| l.starts_with("Rectangle") && l.ends_with(&format!("Layer {}", layer.0)))
        })
        .expect("the layer's row is named");
    assert_eq!(row.is_selected(), Some(true), "and highlighted");
    key(&mut u, Key::Enter);
    assert!(u.app.ui.palette.is_none(), "Enter runs the row and closes the palette");
    assert_eq!(u.app.session.selection(), [layer], "the layer is selected");
    assert_eq!(u.app.session.page().unwrap(), second, "on its page");
    assert!(!off_view(&u), "and in view");
    assert!(u.app.session.prefs.recent_actions.is_empty(), "a layer of one file is no recent action");

    crate::menus::run_action(&mut u.app, &format!("layer:{}", first.0));
    assert_eq!(u.app.session.page().unwrap(), first, "a page's id opens the page");
    assert_eq!(left(&u), first_view, "where it was left");
}

/// A component of a library enabled for the file is found in the Assets search, under the
/// library's name; Enter places one instance linked to the library, undo takes it away, and once
/// the library is disabled the search no longer offers it.
#[test]
fn the_assets_search_places_an_enabled_librarys_component() {
    use figcraft_doc::NodeKind;
    let mut lib = Session::new();
    lib.execute("file.rename", &json!({"name": "Kit"})).unwrap();
    let f = lib.execute("frame.create", &json!({"x": 0, "y": 0, "width": 60, "height": 60, "name": "Kit card"})).unwrap();
    lib.execute("component.create", &json!({"ids": [f["id"]]})).unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    let path = std::env::temp_dir().join(format!("figcraft-ui-palette-library-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    lib.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

    let mut u = Ui::new(Session::new());
    let added = u.app.session.execute("library.add", &json!({"path": path.to_string_lossy()})).unwrap();
    let found = |u: &Ui| -> Vec<(String, String)> {
        crate::menus::palette_sections(&u.app, "kit card", crate::menus::PaletteTab::Assets)
            .into_iter()
            .flat_map(|(section, rows)| rows.into_iter().map(move |r| (section.clone(), r.key)))
            .collect()
    };
    let hits = found(&u);
    assert_eq!(hits.len(), 1, "the library's component is found: {hits:?}");
    assert_eq!(hits[0].0, "Kit", "under its library's name");
    let instances = |u: &Ui| -> Vec<figcraft_doc::NodeId> {
        let doc = u.app.session.doc().unwrap();
        doc.subtree(u.app.session.page().unwrap())
            .into_iter()
            .filter(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. })))
            .collect()
    };

    crate::menus::set_palette(&mut u.app.ui, true);
    u.app.ui.palette_tab = crate::menus::PaletteTab::Assets;
    u.frame(vec![]);
    u.frame(vec![Event::Text("kit card".into())]);
    key(&mut u, Key::Enter);
    let placed = instances(&u);
    assert_eq!(placed.len(), 1, "Enter places one instance");
    let doc = u.app.session.doc().unwrap();
    let main = doc.node(placed[0]).and_then(|n| match n.kind {
        NodeKind::Instance { component, .. } => Some(component),
        _ => None,
    });
    assert!(main.is_some_and(|c| doc.is_remote(c)), "linked to the library's component");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert!(instances(&u).is_empty(), "undo removes it");

    u.app.session.execute("library.remove", &json!({"id": added["id"]})).unwrap();
    assert!(found(&u).is_empty(), "a disabled library's components aren't offered");
    let _ = std::fs::remove_file(path);
}

/// With one instance selected away from the view's centre, confirming another local component in
/// the Assets search with Option (macOS) or Ctrl held swaps that instance in place: same layer,
/// same place, no new layer, one undo restores it. A plain Enter still inserts a new instance.
#[test]
fn a_modifier_confirm_swaps_the_selected_instance() {
    use figcraft_doc::NodeKind;
    let mut u = Ui::new(Session::new());
    let s = &mut u.app.session;
    let mut component = |name: &str, x: i32| {
        let f = s.execute("frame.create", &json!({"x": x, "y": 0, "width": 40, "height": 40, "name": name})).unwrap();
        s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].as_u64().unwrap()
    };
    let (alpha, beta) = (component("Alpha", 0), component("Beta", 100));
    let inst = figcraft_doc::NodeId(s.execute("instance.place", &json!({"component": alpha, "x": 3000, "y": 3000})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [inst.0]})).unwrap();
    let state = |u: &Ui| {
        let doc = u.app.session.doc().unwrap();
        let n = doc.node(inst).unwrap();
        let main = match n.kind {
            NodeKind::Instance { component, .. } => component.0,
            _ => panic!("not an instance"),
        };
        (main, doc.subtree(u.app.session.page().unwrap()).len(), doc.world_bounds(inst))
    };
    let (main0, count0, at0) = state(&u);
    assert_eq!(main0, alpha);
    let confirm = |u: &mut Ui, modifiers: Modifiers| {
        // Keyboard only: the Actions shortcut opens the palette on All, Tab moves to Assets.
        crate::shortcuts_tests::press(u, Key::K, Modifiers::COMMAND);
        u.frame(vec![]);
        assert!(u.app.ui.palette.is_some() && u.app.ui.palette_tab == crate::menus::PaletteTab::All, "the Actions shortcut opens the palette");
        crate::shortcuts_tests::press(u, Key::Tab, Modifiers::NONE);
        assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::Assets, "Tab moves forward");
        crate::shortcuts_tests::press(u, Key::Tab, Modifiers::SHIFT);
        assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::All, "Shift+Tab moves back");
        // Typed straight after Tab, in the same frame: the search field still has the keys.
        let tab = |pressed| Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        u.frame(vec![tab(true), tab(false), Event::Text("beta".into())]);
        u.frame(vec![]);
        assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::Assets, "Tab moves to the Assets tab");
        assert_eq!(u.app.ui.palette.as_deref(), Some("beta"), "the search field takes what is typed after Tab");
        let k = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers };
        // The modifier is let go later in the same frame: the press's own modifiers count.
        u.frame_with(vec![k(true), k(false), Event::ModifiersChanged(Modifiers::NONE)], modifiers);
        // The closed field lets go of the keyboard over the next two frames, as an idle app repaints.
        u.frame(vec![]);
        u.frame(vec![]);
        assert!(u.app.ui.palette.is_none(), "confirming closes the palette");
    };
    let swap =
        if crate::shortcuts::platform() == figcraft_engine::keymap::Platform::Mac { Modifiers::ALT } else { Modifiers::CTRL | Modifiers::COMMAND };
    confirm(&mut u, swap);
    let (main1, count1, at1) = state(&u);
    assert_eq!(main1, beta, "the selected instance now uses the chosen component");
    assert_eq!(count1, count0, "no layer is added");
    assert_eq!(at1.map(|b| b.origin()), at0.map(|b| b.origin()), "it stays where it was");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(state(&u).0, alpha, "one undo restores the original component");

    confirm(&mut u, Modifiers::NONE);
    let (main2, count2, _) = state(&u);
    assert_eq!(main2, alpha, "a plain Enter leaves the selected instance alone");
    assert!(count2 > count0, "and inserts a new instance");

    // Dev Mode only inspects: the swap is refused with its notice and nothing is inserted instead.
    u.app.session.execute("select.set", &json!({"ids": [inst.0]})).unwrap();
    u.app.ui.right_tab = crate::RightTab::Inspect;
    confirm(&mut u, swap);
    let (main3, count3, _) = state(&u);
    assert_eq!(main3, alpha, "Dev Mode keeps the instance's component");
    assert_eq!(count3, count2, "and adds no layer");
    assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")), "the Dev Mode notice explains why");
}

/// The built-in UI kit is offered by the Assets search only while it is enabled for the file.
#[test]
fn the_assets_search_offers_the_built_in_kit_only_while_enabled() {
    let mut u = Ui::new(Session::new());
    let kit = |u: &Ui| {
        rows(&crate::menus::palette_sections(&u.app, "button", crate::menus::PaletteTab::Assets))
            .iter()
            .any(|r| r.key.starts_with("library:") && r.label == "Button")
    };
    assert!(!kit(&u), "a kit the file hasn't enabled isn't offered");
    let added = u.app.session.execute("library.add", &json!({"path": "builtin:ui-kit"})).unwrap();
    assert!(kit(&u), "the enabled kit's Button is offered");
    u.app.session.execute("library.remove", &json!({"id": added["id"]})).unwrap();
    assert!(!kit(&u), "the disabled kit's Button isn't");
}

/// Searching from Command K on the default All tab finds published components of enabled
/// libraries (by name, library name or description) and Enter places a linked instance without
/// switching to the Assets tab.
#[test]
fn command_k_all_tab_searches_and_places_published_library_components() {
    use figcraft_doc::NodeKind;
    let mut lib = Session::new();
    lib.execute("file.rename", &json!({"name": "Design Kit"})).unwrap();
    let card = lib.execute("frame.create", &json!({"x": 0, "y": 0, "width": 60, "height": 60, "name": "Pricing card"})).unwrap();
    let comp = lib.execute("component.create", &json!({"ids": [card["id"]]})).unwrap();
    lib.execute("node.set", &json!({"ids": [comp["id"]], "props": {"description": "Subscription tier summary"}})).unwrap();
    let hidden = lib.execute("frame.create", &json!({"x": 100, "y": 0, "width": 40, "height": 40, "name": ".Internal badge"})).unwrap();
    lib.execute("component.create", &json!({"ids": [hidden["id"]]})).unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    let path =
        std::env::temp_dir().join(format!("figcraft-ui-palette-all-library-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    lib.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

    let mut u = Ui::new(Session::new());
    let added = u.app.session.execute("library.add", &json!({"path": path.to_string_lossy()})).unwrap();
    let find_all = |u: &Ui, q: &str| -> Vec<(String, String)> {
        crate::menus::palette_sections(&u.app, q, crate::menus::PaletteTab::All)
            .into_iter()
            .flat_map(|(section, rows)| rows.into_iter().filter(|r| r.key.starts_with("library:")).map(move |r| (section.clone(), r.key)))
            .collect()
    };
    for q in ["pricing card", " pricing card ", "subscription tier", "design kit"] {
        let hits = find_all(&u, q);
        assert_eq!(hits.len(), 1, "{q:?} finds the published component on All: {hits:?}");
        assert_eq!(hits[0].0, "Design Kit", "{q:?} groups under the library name");
    }
    assert!(find_all(&u, "internal badge").is_empty(), "unpublished components are not offered");

    // Keyboard flow: Cmd+K opens on All, type query, Enter places the library component.
    crate::shortcuts_tests::press(&mut u, Key::K, Modifiers::COMMAND);
    u.frame(vec![]);
    assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::All);
    u.frame(vec![Event::Text("pricing card".into())]);
    key(&mut u, Key::Enter);
    assert!(u.app.ui.palette.is_none(), "Enter places the component and closes the palette");
    let doc = u.app.session.doc().unwrap();
    let placed: Vec<_> = doc
        .subtree(u.app.session.page().unwrap())
        .into_iter()
        .filter_map(|i| match doc.node(i)?.kind {
            NodeKind::Instance { component, .. } => Some(component),
            _ => None,
        })
        .collect();
    assert_eq!(placed.len(), 1, "one instance placed");
    assert!(doc.is_remote(placed[0]), "linked to the published library component");

    u.app.session.execute("library.remove", &json!({"id": added["id"]})).unwrap();
    assert!(find_all(&u, "pricing card").is_empty(), "removing the library hides its components");
    let _ = std::fs::remove_file(path);
}

/// Published library colour styles and text styles are searchable on the Assets tab (by name,
/// library name, description and kind keywords), unstyled coloured layers are excluded, and
/// applying a library style links it to the selection.
#[test]
fn assets_search_finds_and_applies_published_library_styles() {
    let mut lib = Session::new();
    lib.execute("file.rename", &json!({"name": "Brand Tokens"})).unwrap();
    lib.execute("style.create", &json!({"type": "paint", "name": "Brand/Sunset", "description": "Warm hero accent", "value": "#FF6B35"})).unwrap();
    lib.execute(
        "style.create",
        &json!({"type": "text", "name": "Type/Hero", "description": "Landing headline", "value": {"fontFamily": "Inter", "fontSize": 32}}),
    )
    .unwrap();
    // Unstyled coloured rectangle on the library canvas must never appear as a style.
    lib.execute(
        "shape.rectangle",
        &json!({"x": 0, "y": 0, "width": 40, "height": 40, "props": {"name": "RandomMagenta", "fills": [{"type": "solid", "color": "#FF00FF"}]}}),
    )
    .unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    let path = std::env::temp_dir().join(format!("figcraft-ui-palette-styles-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    lib.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

    let mut u = Ui::new(Session::new());
    u.app.session.execute("library.add", &json!({"path": path.to_string_lossy()})).unwrap();
    // Unstyled coloured layer in the active file must also never appear as a style.
    let rect = u
        .app
        .session
        .execute(
            "shape.rectangle",
            &json!({"x": 0, "y": 0, "width": 60, "height": 60, "props": {"name": "ArbitraryCyan", "fills": [{"type": "solid", "color": "#00FFFF"}]}}),
        )
        .unwrap();
    let rect_id = figcraft_doc::NodeId(rect["id"].as_u64().unwrap());
    let text = u.app.session.execute("text.create", &json!({"x": 0, "y": 80, "text": "Hello"})).unwrap();
    let text_id = figcraft_doc::NodeId(text["id"].as_u64().unwrap());

    let lib_styles = |u: &Ui, q: &str| -> Vec<(String, String)> {
        crate::menus::palette_sections(&u.app, q, crate::menus::PaletteTab::Assets)
            .into_iter()
            .flat_map(|(sec, rows)| rows.into_iter().filter(|r| r.key.starts_with("libstyle:")).map(move |r| (sec.clone(), r.key)))
            .collect()
    };

    for q in ["sunset", "warm hero", "colour", "color"] {
        let hits = lib_styles(&u, q);
        assert!(hits.iter().any(|(sec, _)| sec == "Brand Tokens"), "{q:?} finds the library colour style: {hits:?}");
    }
    for q in ["type/hero", "landing headline", "text", "inter"] {
        let hits = lib_styles(&u, q);
        assert!(hits.iter().any(|(sec, _)| sec == "Brand Tokens"), "{q:?} finds the library text style: {hits:?}");
    }
    for q in ["randommagenta", "arbitrarycyan", "#ff00ff", "#00ffff"] {
        assert!(lib_styles(&u, q).is_empty(), "{q:?} must not list arbitrary unstyled colours");
    }

    // Developer Mode (Inspect tab) refuses both local and published style activation without mutating layers.
    let color_key = lib_styles(&u, "sunset").into_iter().next().unwrap().1;
    let local_style = u.app.session.execute("style.create", &json!({"name": "LocalBrand", "type": "paint", "value": "#112233"})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let local_key = format!("style:{local_style}");
    u.app.session.execute("select.set", &json!({"ids": [rect_id.0]})).unwrap();
    u.app.ui.right_tab = crate::RightTab::Inspect;
    for key in [&color_key, &local_key] {
        u.app.ui.toast = None;
        crate::menus::run_action(&mut u.app, key);
        assert!(u.app.session.doc().unwrap().node(rect_id).unwrap().styles.fill.is_none(), "{key} must not apply in Developer Mode");
        assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")), "{key} shows Dev Mode notice");
    }
    u.app.ui.right_tab = crate::RightTab::Design;

    // Apply the library colour style to the rectangle.
    crate::menus::run_action(&mut u.app, &color_key);
    assert!(u.app.session.doc().unwrap().node(rect_id).unwrap().styles.fill.is_some(), "library colour style applied");

    // Apply the library text style to the text layer.
    let text_key = lib_styles(&u, "type/hero").into_iter().next().unwrap().1;
    u.app.session.execute("select.set", &json!({"ids": [text_id.0]})).unwrap();
    crate::menus::run_action(&mut u.app, &text_key);
    assert!(u.app.session.doc().unwrap().node(text_id).unwrap().styles.text.is_some(), "library text style applied");

    let _ = std::fs::remove_file(path);
}

/// Pressing Option+2 (Alt+2, which emits '™' on macOS) while Cmd+K is open switches to the Assets
/// tab inside the palette, preserves the query and does not type '™'.
#[test]
fn option_2_in_palette_switches_to_assets_without_typing_tm() {
    let mut u = Ui::new(Session::new());
    crate::shortcuts_tests::press(&mut u, Key::K, Modifiers::COMMAND);
    u.frame(vec![]);
    u.frame(vec![Event::Text("btn".into())]);
    assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::All);
    assert_eq!(u.app.ui.palette.as_deref(), Some("btn"));

    u.frame_with(
        vec![
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: true, repeat: false, modifiers: Modifiers::ALT },
            Event::Text("™".into()),
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: false, repeat: false, modifiers: Modifiers::ALT },
        ],
        Modifiers::ALT,
    );
    u.frame(vec![]);
    assert!(u.app.ui.palette.is_some(), "palette stays open");
    assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::Assets, "switches to Assets tab");
    assert_eq!(u.app.ui.palette.as_deref(), Some("btn"), "query preserved without '™'");

    // Unrelated text both before and after Option+2 in the same frame is preserved while only
    // Option+2's own generated '™' is dropped.
    u.app.ui.palette_tab = crate::menus::PaletteTab::All;
    u.frame_with(
        vec![
            Event::Text(" card".into()),
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: true, repeat: false, modifiers: Modifiers::ALT },
            Event::Text("™".into()),
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: false, repeat: false, modifiers: Modifiers::ALT },
            Event::Text(" suffix".into()),
        ],
        Modifiers::ALT,
    );
    assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::Assets, "batched Option+2 still switches to Assets");
    assert_eq!(u.app.ui.palette.as_deref(), Some("btn card suffix"), "preceding and trailing text in same frame are both preserved");

    // An unrelated user-typed/pasted '™' preceding Option+2 is preserved when Option+2 emits no text.
    u.app.ui.palette_tab = crate::menus::PaletteTab::All;
    u.frame_with(
        vec![
            Event::Text("™".into()),
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: true, repeat: false, modifiers: Modifiers::ALT },
            Event::Key { key: Key::Num2, physical_key: Some(Key::Num2), pressed: false, repeat: false, modifiers: Modifiers::ALT },
        ],
        Modifiers::ALT,
    );
    assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::Assets, "Option+2 after unrelated '™' still switches to Assets");
    assert_eq!(u.app.ui.palette.as_deref(), Some("btn card suffix™"), "unrelated preceding '™' is preserved");
}

/// On the default All tab (Variation 1), published library components, colour styles and text
/// styles are found directly without switching tabs, arbitrary unstyled coloured layers are
/// excluded, drawing the rows emits preview shapes for each asset kind without panicking, and
/// confirming with Enter places the component or applies the style.
#[test]
fn all_tab_finds_draws_previews_and_applies_published_library_assets_and_styles() {
    use figcraft_doc::NodeKind;
    let mut lib = Session::new();
    lib.execute("file.rename", &json!({"name": "Brand Kit"})).unwrap();
    let card = lib.execute("frame.create", &json!({"x": 0, "y": 0, "width": 60, "height": 60, "name": "Brand Card"})).unwrap();
    lib.execute("component.create", &json!({"ids": [card["id"]]})).unwrap();
    lib.execute("style.create", &json!({"type": "paint", "name": "Brand/Sunset", "description": "Warm hero accent", "value": "#FF6B35"})).unwrap();
    lib.execute(
        "style.create",
        &json!({"type": "text", "name": "Brand/Hero", "description": "Landing headline", "value": {"fontFamily": "Inter", "fontSize": 32}}),
    )
    .unwrap();
    lib.execute(
        "shape.rectangle",
        &json!({"x": 0, "y": 100, "width": 40, "height": 40, "props": {"name": "UnstyledMagenta", "fills": [{"type": "solid", "color": "#FF00FF"}]}}),
    )
    .unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    let path = std::env::temp_dir().join(format!("figcraft-ui-palette-v1-all-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    lib.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

    let mut u = Ui::new(Session::new());
    u.app.session.execute("library.add", &json!({"path": path.to_string_lossy()})).unwrap();
    let rect = u
        .app
        .session
        .execute(
            "shape.rectangle",
            &json!({"x": 0, "y": 0, "width": 60, "height": 60, "props": {"name": "UnstyledCyan", "fills": [{"type": "solid", "color": "#00FFFF"}]}}),
        )
        .unwrap();
    let rect_id = figcraft_doc::NodeId(rect["id"].as_u64().unwrap());
    let text = u.app.session.execute("text.create", &json!({"x": 0, "y": 80, "text": "Hello"})).unwrap();
    let text_id = figcraft_doc::NodeId(text["id"].as_u64().unwrap());

    let hits = |u: &Ui, q: &str| -> Vec<(String, String)> {
        crate::menus::palette_sections(&u.app, q, crate::menus::PaletteTab::All)
            .into_iter()
            .flat_map(|(sec, rows)| rows.into_iter().map(move |r| (sec.clone(), r.key)))
            .collect()
    };
    let brand = hits(&u, "brand");
    assert!(brand.iter().any(|(sec, k)| sec == "Brand Kit" && k.starts_with("library:")), "component found on All: {brand:?}");
    let style_keys: Vec<_> = brand.iter().filter(|(sec, k)| sec == "Brand Kit" && k.starts_with("libstyle:")).collect();
    assert_eq!(style_keys.len(), 2, "colour and text styles found on All: {brand:?}");
    for q in ["unstyledmagenta", "unstyledcyan", "#ff00ff", "#00ffff"] {
        let found = hits(&u, q);
        assert!(
            found.iter().all(|(_, k)| !k.starts_with("style:") && !k.starts_with("libstyle:")),
            "{q:?} must not return arbitrary unstyled colours on All: {found:?}"
        );
    }

    // Draw the All tab with component, paint style and text style rows visible and check previews.
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text("brand".into())]);
    assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::All);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let label_pos = |label: &str| {
        shapes.iter().find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos),
            _ => None,
        })
    };
    let comp_pos = label_pos("Brand Card").expect("component row label is painted");
    let paint_pos = label_pos("Brand/Sunset").expect("paint style row label is painted");
    let text_pos = label_pos("Brand/Hero").expect("text style row label is painted");
    let has_shape_left_of = |pos: Pos2, pred: &dyn Fn(&egui::Shape) -> bool| {
        shapes.iter().any(|s| {
            let b = s.visual_bounding_rect();
            b.min.x > pos.x - 80.0 && b.max.x <= pos.x && b.height() <= 40.0 && b.min.y < pos.y + 16.0 && b.max.y > pos.y - 4.0 && pred(s)
        })
    };
    let swatch = figcraft_color::Color::from_hex("#FF6B35").unwrap();
    // Compare normalized RGB because egui may fade the palette area in on its first few frames.
    let matches_swatch = |c: egui::Color32| {
        let a = c.a() as f32;
        if a < 32.0 {
            return false;
        }
        let tol = 1.5 / a;
        (c.r() as f32 / a - swatch.r).abs() <= tol && (c.g() as f32 / a - swatch.g).abs() <= tol && (c.b() as f32 / a - swatch.b).abs() <= tol
    };
    assert!(
        has_shape_left_of(paint_pos, &|s| matches!(s, egui::Shape::Rect(r) if matches_swatch(r.fill))),
        "paint style row draws a swatch in the style's colour"
    );
    for (name, pos) in [("component", comp_pos), ("text style", text_pos)] {
        assert!(
            has_shape_left_of(pos, &|s| matches!(s, egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT)),
            "{name} row draws a preview slot"
        );
        assert!(
            has_shape_left_of(pos, &|s| match s {
                egui::Shape::Mesh(_) | egui::Shape::Path(_) | egui::Shape::LineSegment { .. } => true,
                egui::Shape::Rect(r) => r.brush.is_some(),
                _ => false,
            }),
            "{name} row draws a preview texture or fallback icon"
        );
    }

    // Developer Mode (Inspect tab) refuses component placement from the palette without inserting.
    let local_frame = u.app.session.execute("frame.create", &json!({"x": 200, "y": 0, "width": 40, "height": 40, "name": "Local Comp"})).unwrap();
    let local_comp = u.app.session.execute("component.create", &json!({"ids": [local_frame["id"]]})).unwrap()["id"].as_u64().unwrap();
    let lib_comp_key = hits(&u, "brand card").into_iter().find(|(_, k)| k.starts_with("library:")).unwrap().1;
    let count_instances = |u: &Ui| {
        let doc = u.app.session.doc().unwrap();
        doc.subtree(u.app.session.page().unwrap())
            .into_iter()
            .filter(|&id| matches!(doc.node(id).map(|n| &n.kind), Some(NodeKind::Instance { .. })))
            .count()
    };
    let before_instances = count_instances(&u);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    for key in [lib_comp_key, format!("component:{local_comp}")] {
        u.app.ui.toast = None;
        crate::menus::run_action(&mut u.app, &key);
        assert_eq!(count_instances(&u), before_instances, "{key} must not place an instance in Developer Mode");
        assert!(u.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")), "{key} shows Dev Mode notice");
    }
    u.app.ui.right_tab = crate::RightTab::Design;

    // Confirming with Enter on All places the component.
    u.app.ui.palette = Some("brand card".into());
    u.app.ui.palette_hi = 0;
    key(&mut u, Key::Enter);
    assert!(u.app.ui.palette.is_none());
    let placed_remote = {
        let doc = u.app.session.doc().unwrap();
        doc.subtree(u.app.session.page().unwrap())
            .into_iter()
            .filter_map(|id| match doc.node(id)?.kind {
                NodeKind::Instance { component, .. } => Some(component),
                _ => None,
            })
            .any(|c| doc.is_remote(c))
    };
    assert!(placed_remote, "Enter on All places a linked library instance");

    // Confirming with Enter on All applies the library colour style to the selection.
    u.app.session.execute("select.set", &json!({"ids": [rect_id.0]})).unwrap();
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text("brand/sunset".into())]);
    key(&mut u, Key::Enter);
    assert!(u.app.ui.palette.is_none());
    assert!(u.app.session.doc().unwrap().node(rect_id).unwrap().styles.fill.is_some(), "Enter on All applies the library colour style");

    // Confirming with Enter on All applies the library text style to the selection.
    u.app.session.execute("select.set", &json!({"ids": [text_id.0]})).unwrap();
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text("brand/hero".into())]);
    key(&mut u, Key::Enter);
    assert!(u.app.ui.palette.is_none());
    assert!(u.app.session.doc().unwrap().node(text_id).unwrap().styles.text.is_some(), "Enter on All applies the library text style");

    let _ = std::fs::remove_file(path);
}

#[test]
fn compact_labels_match_the_nested_layer_font() {
    fn painted_font(u: &mut Ui, label: &str) -> egui::FontId {
        u.frame(vec![]);
        crate::live_tests::flat(&u.frame_output(vec![]).shapes)
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.galley.job.sections[0].format.font_id.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing painted label {label:?}"))
    }

    let mut s = Session::new();
    // Keep the frame off canvas so its name is painted only in the layer tree.
    let frame = s.execute("frame.create", &json!({"x": -10000, "y": 0, "width": 100, "height": 40, "props": {"name": "Outer layer"}})).unwrap();
    let frame = figcraft_doc::NodeId(frame["id"].as_u64().unwrap());
    crate::layers_wide_names_tests::named(&mut s, "Nested layer", Some(frame));
    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(frame);
    let font = painted_font(&mut u, "Nested layer");
    assert_eq!(painted_font(&mut u, "Outer layer"), font);
    u.app.ui.palette = Some("view.zoomIn".into());
    assert_eq!(painted_font(&mut u, "view.zoomIn"), font);
    assert_eq!(painted_font(&mut u, "Zoom in"), font);
    u.app.ui.palette = None;
    u.app.ui.shortcuts_panel = true;
    u.app.ui.shortcuts_tab = figcraft_engine::keymap::Group::Selection;
    assert_eq!(painted_font(&mut u, "Selection"), font);
}

/// Large libraries are capped per section (tighter in All, broader in Assets) while still
/// ranking exact/prefix matches first so any named component or style remains findable.
#[test]
fn large_library_asset_sections_are_capped_and_exact_matches_still_surface() {
    let mut lib = Session::new();
    lib.execute("file.rename", &json!({"name": "Huge Kit"})).unwrap();
    for i in 0..70 {
        let name = if i == 65 { "Target Button".to_string() } else { format!("Button Item {i:03}") };
        let f = lib.execute("frame.create", &json!({"x": (i % 10) * 50, "y": (i / 10) * 50, "width": 40, "height": 40, "name": name})).unwrap();
        lib.execute("component.create", &json!({"ids": [f["id"]]})).unwrap();
    }
    for i in 0..20 {
        let name = if i == 17 { "Target Accent".to_string() } else { format!("Color Token {i:02}") };
        lib.execute("style.create", &json!({"type": "paint", "name": name, "value": "#3366FF"})).unwrap();
    }
    lib.execute("library.publish", &json!({})).unwrap();
    let path = std::env::temp_dir().join(format!("figcraft-ui-palette-cap-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    lib.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();

    let mut u = Ui::new(Session::new());
    u.app.session.execute("library.add", &json!({"path": path.to_string_lossy()})).unwrap();

    let section_rows = |u: &Ui, tab, section: &str, q: &str| -> Vec<(String, String)> {
        crate::menus::palette_sections(&u.app, q, tab)
            .into_iter()
            .find(|(sec, _)| sec == section)
            .map(|(_, rows)| rows.into_iter().map(|r| (r.key, r.label)).collect())
            .unwrap_or_default()
    };

    // Empty query and broad query are capped in All with a trailing "Show all in Assets" row,
    // while Assets shows every matching item without silently truncating.
    for (q, expected_assets) in [("", 90), ("button", 70)] {
        let all_rows = section_rows(&u, crate::menus::PaletteTab::All, "Huge Kit", q);
        assert_eq!(all_rows.iter().filter(|(k, _)| k != "tab:assets").count(), 8, "{q:?} All caps library section at 8 assets");
        assert_eq!(all_rows.last().map(|(k, l)| (k.as_str(), l.as_str())), Some(("tab:assets", "Show all in Assets")));
        let assets_rows = section_rows(&u, crate::menus::PaletteTab::Assets, "Huge Kit", q);
        assert_eq!(assets_rows.len(), expected_assets, "{q:?} Assets shows every match");
        assert!(assets_rows.iter().all(|(k, _)| k != "tab:assets"), "{q:?} Assets omits Show all in Assets row");
    }

    // Specific queries still surface both components and styles past the cap boundary with no overflow row.
    let target_btn = section_rows(&u, crate::menus::PaletteTab::All, "Huge Kit", "target button");
    assert_eq!(target_btn.first().map(|(_, l)| l.as_str()), Some("Target Button"));
    assert!(target_btn.iter().all(|(k, _)| k != "tab:assets"));
    let target_accent = section_rows(&u, crate::menus::PaletteTab::All, "Huge Kit", "target accent");
    assert_eq!(target_accent.first().map(|(_, l)| l.as_str()), Some("Target Accent"));
    assert!(target_accent.iter().all(|(k, _)| k != "tab:assets"));

    // Exact cap boundary (8 vs 9) on local components.
    for i in 0..8 {
        let f =
            u.app.session.execute("frame.create", &json!({"x": i * 50, "y": 0, "width": 40, "height": 40, "name": format!("Local {i}")})).unwrap();
        u.app.session.execute("component.create", &json!({"ids": [f["id"]]})).unwrap();
    }
    let eight = section_rows(&u, crate::menus::PaletteTab::All, "Components", "local");
    assert_eq!(eight.len(), 8, "8 matches fit without overflow row");
    assert!(eight.iter().all(|(k, _)| k != "tab:assets"));
    let f9 = u.app.session.execute("frame.create", &json!({"x": 450, "y": 0, "width": 40, "height": 40, "name": "Local 8"})).unwrap();
    u.app.session.execute("component.create", &json!({"ids": [f9["id"]]})).unwrap();
    let nine = section_rows(&u, crate::menus::PaletteTab::All, "Components", "local");
    assert_eq!(nine.iter().filter(|(k, _)| k != "tab:assets").count(), 8, "9 matches cap at 8 asset rows");
    assert_eq!(nine.last().map(|(k, l)| (k.as_str(), l.as_str())), Some(("tab:assets", "Show all in Assets")));

    // Drawing several frames and activating "Show all in Assets" with the keyboard switches tabs
    // in place, keeps the query, and resets the highlight to row 0.
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    u.frame(vec![Event::Text("button".into())]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.palette.as_deref(), Some("button"));
    let pivot_idx = crate::menus::palette_sections(&u.app, "button", crate::menus::PaletteTab::All)
        .into_iter()
        .flat_map(|(sec, rows)| rows.into_iter().map(move |r| (sec.clone(), r.key)))
        .position(|(sec, k)| sec == "Huge Kit" && k == "tab:assets")
        .expect("Huge Kit overflow row is present on All");
    for _ in 0..pivot_idx {
        key(&mut u, Key::ArrowDown);
    }
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(u.app.ui.palette.as_deref(), Some("button"), "palette stays open with query preserved");
    assert!(u.app.ui.palette_tab == crate::menus::PaletteTab::Assets, "switches to Assets tab");
    assert_eq!(u.app.ui.palette_hi, 0, "highlight resets to row 0");

    // Rendering the large Assets tab virtualizes to the visible viewport instead of allocating
    // widgets and accessibility nodes for all 70+ rows on every frame, while keeping late matches
    // reachable via keyboard navigation.
    u.ctx.enable_accesskit();
    let out = u.frame_output(vec![]);
    let visible_options = out
        .platform_output
        .accesskit_update
        .expect("AccessKit update")
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::ListBoxOption)
        .count();
    assert!(
        visible_options > 0 && visible_options < 25,
        "Assets tab should allocate only the visible viewport slice, not all 70+ rows (got {visible_options})"
    );
    let total_assets_rows: usize =
        crate::menus::palette_sections(&u.app, "button", crate::menus::PaletteTab::Assets).iter().map(|(_, rows)| rows.len()).sum();
    let target_idx = crate::menus::palette_sections(&u.app, "button", crate::menus::PaletteTab::Assets)
        .into_iter()
        .flat_map(|(_, rows)| rows)
        .position(|r| r.label == "Target Button")
        .expect("Target Button is present in Assets tab");
    assert!(total_assets_rows >= 70);
    for _ in 0..target_idx {
        key(&mut u, Key::ArrowDown);
    }
    assert_eq!(u.app.ui.palette_hi, target_idx);
    key(&mut u, Key::Enter);
    u.frame(vec![]);
    assert!(u.app.ui.palette.is_none(), "activating a deep Assets row closes the palette");
    assert!(u.app.session.ds().unwrap().doc.nodes().any(|n| n.name == "Target Button"), "deep Assets row remains reachable and places its component");

    let _ = std::fs::remove_file(path);
}

#[test]
fn palette_scroll_keeps_row_identities_stable_for_clicks_and_context_menus() {
    use egui::accesskit::Role;

    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();

    let list_options = |u: &mut Ui| -> Vec<(String, egui::Rect)> {
        let bar = crate::toolbar::bar_rect(&u.app, &u.ctx);
        let mut opts: Vec<(String, egui::Rect)> = u
            .frame_output(vec![])
            .platform_output
            .accesskit_update
            .expect("AccessKit update")
            .nodes
            .into_iter()
            .filter(|(_, n)| n.role() == Role::ListBoxOption)
            .filter_map(|(_, n)| {
                let b = n.bounds()?;
                let r = egui::Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32));
                (r.center().x >= bar.min.x && r.center().x <= bar.max.x).then(|| (n.label().unwrap_or_default().to_string(), r))
            })
            .collect();
        opts.sort_by(|a, b| a.1.min.y.total_cmp(&b.1.min.y));
        opts
    };

    let sections = crate::menus::palette_sections(&u.app, "", crate::menus::PaletteTab::All);
    let all_rows = rows(&sections);
    let cmd_a = all_rows[0].key.strip_prefix("command:").expect("row 0 is a command").to_string();
    let label_a = all_rows[0].label.clone();
    let cmd_b = all_rows[1].key.strip_prefix("command:").expect("row 1 is a command").to_string();
    assert_ne!(cmd_a, cmd_b);

    // Part A1: press row 0, wheel-scroll slightly so row 0 remains partially visible while a
    // different row occupies the pointer, then release. Neither row may activate.
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    let initial_opts = list_options(&mut u);
    assert!(initial_opts[0].0.starts_with(&label_a), "row 0 starts at top: {initial_opts:?}");
    let p = initial_opts[0].1.center();
    u.frame(vec![Event::PointerMoved(p)]);
    u.button(p, true);
    u.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        delta: egui::vec2(0.0, -24.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }]);
    u.frame(vec![]);
    let partial_opts = list_options(&mut u);
    assert!(partial_opts.iter().any(|(l, _)| l.starts_with(&label_a)), "row 0 remains partially visible after slight scroll: {partial_opts:?}");
    assert!(
        partial_opts.iter().any(|(l, r)| r.contains(p) && !l.starts_with(&label_a)),
        "expected a different row under pointer after slight scroll: {partial_opts:?}"
    );
    u.button(p, false);
    u.frame(vec![]);
    assert!(u.app.ui.palette.is_some(), "releasing over a different row after slight scroll must not close the palette");
    assert!(u.app.session.prefs.recent_actions.is_empty(), "releasing over a different row after slight scroll must not run any command");

    // Part A2: press row 0, wheel-scroll down so row 0 is completely off-screen and a different row
    // occupies the pointer, then release. Because widget IDs are scroll-invariant, the release
    // must not activate the scrolled-in row.
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    let initial_opts = list_options(&mut u);
    assert!(initial_opts[0].0.starts_with(&label_a), "row 0 starts at top: {initial_opts:?}");
    let p = initial_opts[0].1.center();
    u.frame(vec![Event::PointerMoved(p)]);
    u.button(p, true);
    u.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        delta: egui::vec2(0.0, -140.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }]);
    u.frame(vec![]);
    let shifted_opts = list_options(&mut u);
    assert!(!shifted_opts.iter().any(|(l, _)| l.starts_with(&label_a)), "row 0 should be scrolled off-screen: {shifted_opts:?}");
    assert!(
        shifted_opts.iter().any(|(l, r)| r.contains(p) && !l.starts_with(&label_a)),
        "expected a different row under pointer after scrolling: {shifted_opts:?}"
    );
    u.button(p, false);
    u.frame(vec![]);
    assert!(u.app.ui.palette.is_some(), "releasing over a different scrolled-in row must not close the palette");
    assert!(u.app.session.prefs.recent_actions.is_empty(), "releasing over a different scrolled-in row must not run any command");

    // Part B: open row 0's shortcut menu, wheel-scroll row 0 off-screen, then pick Assign shortcut…
    // The menu must stay open and remain bound to cmd_a rather than moving onto another command.
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    let opts = list_options(&mut u);
    let scroll_point = opts[opts.len() / 2].1.center();
    crate::shortcuts_tests::press(&mut u, Key::F10, Modifiers::SHIFT);
    u.frame(vec![]);
    assert!(egui::Popup::is_any_open(&u.ctx), "Shift+F10 opens row 0's shortcut menu");
    u.frame(vec![Event::PointerMoved(scroll_point)]);
    u.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        delta: egui::vec2(0.0, -140.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }]);
    u.frame(vec![]);
    assert!(!list_options(&mut u).iter().any(|(l, _)| l.starts_with(&label_a)), "row 0 should be scrolled off-screen before picking menu item");
    assert!(egui::Popup::is_any_open(&u.ctx), "shortcut menu stays open when its row scrolls off-screen");
    let assign = crate::plugins_browse_tests::named(&mut u, "Assign shortcut…");
    assert_eq!(assign.len(), 1, "Assign shortcut… action stays visible in the open menu");
    crate::plugins_browse_tests::click(&mut u, crate::plugins_browse_tests::centre(&assign[0]));
    u.frame(vec![]);
    assert_eq!(u.app.ui.shortcut_rebind.as_ref().map(|r| r.id), Some(cmd_a.as_str()), "shortcut menu remains bound to cmd_a after scrolling");
}

#[test]
fn palette_shift_f10_scrolls_offscreen_command_into_view_and_opens_shortcut_menu() {
    use egui::accesskit::Role;

    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();

    let list_options = |u: &mut Ui| -> Vec<(String, egui::Rect)> {
        let bar = crate::toolbar::bar_rect(&u.app, &u.ctx);
        let mut opts: Vec<(String, egui::Rect)> = u
            .frame_output(vec![])
            .platform_output
            .accesskit_update
            .expect("AccessKit update")
            .nodes
            .into_iter()
            .filter(|(_, n)| n.role() == Role::ListBoxOption)
            .filter_map(|(_, n)| {
                let b = n.bounds()?;
                let r = egui::Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32));
                (r.center().x >= bar.min.x && r.center().x <= bar.max.x).then(|| (n.label().unwrap_or_default().to_string(), r))
            })
            .collect();
        opts.sort_by(|a, b| a.1.min.y.total_cmp(&b.1.min.y));
        opts
    };

    let sections = crate::menus::palette_sections(&u.app, "", crate::menus::PaletteTab::All);
    let all_rows = rows(&sections);
    let cmd_0 = all_rows[0].key.strip_prefix("command:").expect("row 0 is a command").to_string();
    let label_0 = all_rows[0].label.clone();
    let (deep_idx, deep_cmd, deep_label) = all_rows
        .iter()
        .enumerate()
        .skip(25)
        .find_map(|(idx, r)| r.key.strip_prefix("command:").map(|id| (idx, id.to_string(), r.label.clone())))
        .expect("a command row at or past index 25");

    // Case 1: row 0 scrolled off-screen above, then Shift+F10 once.
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    let opts = list_options(&mut u);
    let inside = opts[opts.len() / 2].1.center();
    u.frame(vec![Event::PointerMoved(inside)]);
    for _ in 0..2 {
        u.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, -500.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        }]);
        u.frame(vec![]);
    }
    assert!(!list_options(&mut u).iter().any(|(l, _)| l.starts_with(&label_0)), "row 0 should be scrolled out of view before Shift+F10");
    crate::shortcuts_tests::press(&mut u, Key::F10, Modifiers::SHIFT);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(list_options(&mut u).iter().any(|(l, _)| l.starts_with(&label_0)), "Shift+F10 scrolls row 0 back into view");
    assert!(egui::Popup::is_any_open(&u.ctx), "Shift+F10 opens the deferred shortcut menu");
    let assign = crate::plugins_browse_tests::named(&mut u, "Assign shortcut…");
    assert_eq!(assign.len(), 1);
    crate::plugins_browse_tests::click(&mut u, crate::plugins_browse_tests::centre(&assign[0]));
    u.frame(vec![]);
    assert_eq!(u.app.ui.shortcut_rebind.as_ref().map(|r| r.id), Some(cmd_0.as_str()));

    // Case 2: deep command scrolled off-screen below, then Shift+F10 once.
    u.app.ui.shortcuts_panel = false;
    u.app.ui.shortcut_rebind = None;
    crate::menus::set_palette(&mut u.app.ui, true);
    u.frame(vec![]);
    let opts = list_options(&mut u);
    let inside = opts[opts.len() / 2].1.center();
    u.frame(vec![Event::PointerMoved(inside)]);
    u.frame(vec![]);
    u.app.ui.palette_hi = 0;
    for _ in 0..deep_idx {
        key(&mut u, Key::ArrowDown);
    }
    assert_eq!(u.app.ui.palette_hi, deep_idx);
    for _ in 0..3 {
        u.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, 1200.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        }]);
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.palette_hi, deep_idx, "scrolling without moving the pointer keeps deep_idx highlighted");
    assert!(
        !list_options(&mut u).iter().any(|(l, _)| l.starts_with(&deep_label)),
        "deep command should be scrolled out of view below before Shift+F10"
    );
    crate::shortcuts_tests::press(&mut u, Key::F10, Modifiers::SHIFT);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let after_opts = list_options(&mut u);
    assert!(
        after_opts.iter().any(|(l, _)| l.starts_with(&deep_label)),
        "Shift+F10 scrolls deep command ({deep_idx}, {deep_label:?}) back into view (palette={:?}, hi={}, popup={}, opts={after_opts:?})",
        u.app.ui.palette,
        u.app.ui.palette_hi,
        egui::Popup::is_any_open(&u.ctx)
    );
    assert!(egui::Popup::is_any_open(&u.ctx), "Shift+F10 opens the deep command's shortcut menu");
    let assign = crate::plugins_browse_tests::named(&mut u, "Assign shortcut…");
    assert_eq!(assign.len(), 1);
    crate::plugins_browse_tests::click(&mut u, crate::plugins_browse_tests::centre(&assign[0]));
    u.frame(vec![]);
    assert_eq!(u.app.ui.shortcut_rebind.as_ref().map(|r| r.id), Some(deep_cmd.as_str()));
}
