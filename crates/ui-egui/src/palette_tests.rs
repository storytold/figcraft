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

/// The nested menu breadcrumb is part of the accessible search result, and remains there
/// when the command is listed in Recents. A top-level grouping alone cannot identify its submenu.
#[test]
fn search_and_recent_rows_expose_the_nested_menu_path() {
    let mut u = Ui::new(Session::new());
    crate::menus::record_recent(&mut u.app, "command:edit.copyAsCss");
    crate::menus::set_palette(&mut u.app.ui, true);
    u.app.ui.palette = Some("Copy as CSS".into());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let labels: Vec<_> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    let rows: Vec<_> = labels.iter().filter(|label| label.starts_with("Copy as CSS,")).collect();
    assert!(rows.len() >= 2, "the search and recent rows are both exposed: {labels:?}");
    assert!(rows.iter().all(|label| label.contains("Edit ▸ Copy as")), "both rows name their submenu: {rows:?}");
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

    crate::menus::set_palette(&mut u.app.ui, true);
    u.app.ui.palette = Some("Solar icons — Panel".into());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let labels: Vec<_> = update.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    let rows: Vec<_> = labels.iter().filter(|label| label.starts_with("Solar icons — Panel,")).collect();
    assert!(rows.len() >= 2, "the plugin search and recent rows are both exposed: {labels:?}");
    assert!(rows.iter().all(|label| label.contains("Plugins ▸ Solar icons")), "both rows name their plugin submenu: {rows:?}");
}

/// Single-command plugins, widgets and toolbar-only commands use their real menu locations.
#[test]
fn search_and_recent_rows_expose_only_real_menu_paths() {
    let cases = [
        (
            "plugin:dev.local.solo/run",
            "Solo icons",
            Some("Solo icons, Plugins, Plugin"),
            Some(json!({"id": "dev.local.solo", "name": "Solo icons", "main": "solo.wasm", "api": 4, "commands": [{"id": "run", "label": "Run"}]})),
        ),
        (
            "widget:dev.local.tally",
            "Tally",
            Some("Tally, Plugins ▸ Widgets, Widget"),
            Some(json!({
                "id": "dev.local.tally", "name": "Tally", "version": "1.0.0", "main": "tally.wasm",
                "api": 3, "widget": true, "permissions": {"access": "read"}
            })),
        ),
        ("command:tool.rectangle", "Rectangle", None, None),
    ];
    for (key, query, expected, manifest) in cases {
        let mut u = Ui::new(Session::new());
        if let Some(manifest) = manifest {
            let plugin: figcraft_engine::plugins::InstalledPlugin = serde_json::from_value(json!({"manifest": manifest})).unwrap();
            u.app.session.prefs.plugins.push(plugin);
        }
        crate::menus::record_recent(&mut u.app, key);
        crate::menus::set_palette(&mut u.app.ui, true);
        u.app.ui.palette = Some(query.into());
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
        let prefix = format!("{query},");
        let labels: Vec<_> = update.nodes.iter().filter_map(|(_, n)| n.label()).filter(|label| *label == query || label.starts_with(&prefix)).collect();
        assert!(labels.len() >= 2, "expected search and recent rows for {key}: {labels:?}");
        if let Some(expected) = expected {
            assert!(labels.iter().all(|label| *label == expected), "{labels:?}");
        } else {
            assert!(labels.iter().all(|label| !label.contains("Tools")), "{labels:?}");
        }
    }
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
