//! The macOS menu bar: the main menu's catalog (`figcraft_engine::catalog::MENU`) as craft-menu's
//! model, with the labels, shortcuts, states, recent files and plugins the in-window main menu
//! shows (`figcraft_ui_egui::menus`), so the system bar and the window's menu list the same commands.

use craft_menu::{Chord, CommandRef, Item, ItemRole, Layout, LayoutOptions, Menu, MenuBar, MenuRole, Node};
use figcraft_engine::catalog::{MENU, SEP};
use figcraft_ui_egui::FigApp;
use figcraft_ui_egui::i18n::{self, tr};
use figcraft_ui_egui::menus;
use serde_json::{Value, json};

/// The id of an installed plugin's command item; its params are `{"plugin", "command"}`.
const PLUGIN: &str = "ui.pluginCommand";

/// The menus as they are now: rebuilt each frame, laid out again only when this changes.
pub fn bar(app: &FigApp) -> MenuBar {
    let menus = menus::TOP_MENUS
        .iter()
        .filter(|top| menus::PLUGINS_RUN || **top != "Plugins")
        .map(|&top| {
            let mut children = if top == "Plugins" { plugins(app) } else { Vec::new() };
            children.extend(level(app, top));
            Menu::new(tr(top), children).english(top).role(role(top))
        })
        .collect();
    MenuBar::new(menus)
}

/// The menus laid out the macOS way: About and Settings… in the app menu, a Window menu, and the
/// system's items (Services, Hide, Quit, Close Window, …) where macOS puts them.
pub fn layout(bar: &MenuBar) -> Layout {
    let label = |english: &'static str| tr(english).to_owned();
    mac_layout_for(bar, &label)
}

fn mac_layout_for(bar: &MenuBar, label: &dyn Fn(&'static str) -> String) -> Layout {
    // The build channel's name, so the Nightly's menus say "FigCraft Nightly".
    craft_menu::mac_layout(bar, &LayoutOptions::new(figcraft_ui_egui::channel::name()).label(label))
}

/// Run a chosen item.
pub fn run(app: &mut FigApp, command: &CommandRef) {
    let text = |key: &str| command.params.get(key).and_then(Value::as_str);
    match command.id.as_str() {
        PLUGIN => {
            if let (Some(plugin), Some(id)) = (text("plugin"), text("command")) {
                figcraft_ui_egui::dialogs::plugins_ui::start(app, plugin, id);
            }
        }
        "file.openRecent" if !command.params.is_null() => menus::open_recent(app, command.params.clone()),
        "widget.insert" => {
            app.run("widget.insert", command.params.clone());
        }
        id => menus::invoke(app, id),
    }
}

/// The places macOS gives File, Edit, View and Help.
fn role(top: &str) -> MenuRole {
    match top {
        "File" => MenuRole::File,
        "Edit" => MenuRole::Edit,
        "View" => MenuRole::View,
        "Help" => MenuRole::Help,
        _ => MenuRole::Other,
    }
}

/// One level of the catalog under `prefix` ("File", "Edit/Copy as"), each submenu where its first
/// item is, as the in-window menu draws it. craft-menu drops doubled and dangling separators.
fn level(app: &FigApp, prefix: &str) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut subs: Vec<&str> = Vec::new();
    for m in MENU {
        if m.menu == prefix {
            nodes.push(match (m.label, m.id) {
                (SEP, _) => Node::Separator,
                (_, "file.openRecent") => Node::submenu(i18n::menu_item(m.id, m.label), recents(app)).english(m.label),
                _ => Node::Item(item(app, m.id, m.label)),
            });
        } else if let Some(rest) = m.menu.strip_prefix(prefix).and_then(|r| r.strip_prefix('/')) {
            let sub = rest.split('/').next().unwrap_or(rest);
            if !subs.contains(&sub) {
                subs.push(sub);
                nodes.push(Node::submenu(tr(sub), level(app, &format!("{prefix}/{sub}"))).english(sub));
            }
        }
    }
    nodes
}

fn item(app: &FigApp, id: &str, english: &str) -> Item {
    let mut it = Item::new(id, i18n::menu_item(id, english)).english(english).enabled(menus::available(id));
    // A bare key (a tool's letter) shows beside the label; craft-menu makes only ⌘ and ⌃ chords key equivalents.
    if let Some(chord) = figcraft_ui_egui::shortcuts::shortcut(id).and_then(|spec| Chord::parse(spec).ok()) {
        it = it.shortcut(chord);
    }
    if let Some(on) = figcraft_engine::cmd::view::checked(&app.session, id) {
        it = it.check(on);
    }
    match id {
        "help.about" => it.role(ItemRole::About),
        "app.preferences" => it.role(ItemRole::Settings),
        _ => it,
    }
}

/// File ▸ Open recent: the recent files (greyed when gone), then Clear recent.
fn recents(app: &FigApp) -> Vec<Node> {
    let files = menus::recent_files(app);
    let mut nodes: Vec<Node> = files
        .iter()
        .map(|f| Item::new(CommandRef::with_params("file.openRecent", json!({"path": f.path})), f.name.clone()).enabled(f.exists).into())
        .collect();
    nodes.push(Node::Separator);
    let clear = Item::new(CommandRef::with_params("file.openRecent", json!({"clear": true})), tr("Clear recent")).english("Clear recent");
    nodes.push(clear.enabled(!files.is_empty()).into());
    nodes
}

/// The installed plugins heading the Plugins menu: a plugin with one command is an item, one with
/// several a submenu, and the widgets a submenu of their own.
fn plugins(app: &FigApp) -> Vec<Node> {
    let installed = &app.session.prefs.plugins;
    let command = |plugin: &str, id: &str, label: String| {
        Node::Item(Item::new(CommandRef::with_params(PLUGIN, json!({"plugin": plugin, "command": id})), label))
    };
    let mut nodes: Vec<Node> = installed
        .iter()
        .filter_map(|p| {
            let m = &p.manifest;
            match m.commands.as_slice() {
                [] => None,
                // An ellipsis: it asks for parameters first.
                [only] => Some(command(&m.id, &only.id, if only.params.is_empty() { m.name.clone() } else { format!("{}…", m.name) })),
                commands => Some(Node::submenu(m.name.clone(), commands.iter().map(|c| command(&m.id, &c.id, c.label.clone())).collect())),
            }
        })
        .collect();
    let widgets: Vec<Node> = installed
        .iter()
        .filter(|p| p.manifest.widget)
        .map(|p| Item::new(CommandRef::with_params("widget.insert", json!({"plugin": p.manifest.id})), p.manifest.name.clone()).into())
        .collect();
    if !widgets.is_empty() {
        nodes.push(Node::submenu(tr("Widgets"), widgets).english("Widgets"));
    }
    nodes.push(Node::Separator);
    nodes
}

#[cfg(test)]
mod tests {
    use craft_menu::{Builtin, MenuBar, MenuRole, Node, Standard};
    use figcraft_engine::catalog::{MENU, SEP};

    fn english(s: &'static str) -> String {
        s.to_owned()
    }

    fn app() -> figcraft_ui_egui::FigApp {
        figcraft_ui_egui::FigApp::new(figcraft_engine::Session::new(), Box::new(figcraft_ui_egui::NoServices))
    }

    fn ids(nodes: &[Node], out: &mut Vec<String>) {
        for n in nodes {
            match n {
                Node::Item(it) => out.push(it.command.id.clone()),
                Node::Submenu { children, .. } => ids(children, out),
                _ => {}
            }
        }
    }

    fn all_ids(bar: &MenuBar) -> Vec<String> {
        let mut out = Vec::new();
        for m in &bar.menus {
            ids(&m.children, &mut out);
        }
        out
    }

    /// Every command of the in-window main menu is in the system bar, and nothing of the
    /// catalog's hidden paths (Tools) is.
    #[test]
    fn the_bar_lists_every_command_of_the_main_menu() {
        let app = app();
        let laid_out = super::mac_layout_for(&super::bar(&app), &english);
        let shown = all_ids(&laid_out.bar);
        for m in MENU.iter().filter(|m| m.label != SEP && !m.id.is_empty()) {
            let top = m.menu.split('/').next().unwrap_or(m.menu);
            let in_main_menu = figcraft_ui_egui::menus::TOP_MENUS.contains(&top) && (figcraft_ui_egui::menus::PLUGINS_RUN || top != "Plugins");
            assert_eq!(shown.iter().any(|id| id == m.id), in_main_menu, "{} ({}) in the system bar", m.id, m.menu);
        }
    }

    /// About and Settings… go to the app menu, which keeps craft-menu's Quit that asks about
    /// unsaved files, a Window menu is there for the system's window tiling, and no other system
    /// key is taken than the one FigCraft means to.
    #[test]
    fn the_app_and_window_menus_are_where_macos_puts_them() {
        let app = app();
        let layout = super::mac_layout_for(&super::bar(&app), &english);
        // The one system key FigCraft takes: ⌘W closes the tab, not the window.
        let clashes: Vec<(String, &str)> = layout.clashes.iter().map(|c| (c.shortcut.portable(), c.command.id.as_str())).collect();
        assert_eq!(clashes, [("Cmd+W".to_owned(), "file.close")], "unexpected shortcut clashes: {:?}", layout.clashes);
        let app_menu = layout.bar.menu(MenuRole::App).expect("an app menu");
        let mut in_app = Vec::new();
        ids(&app_menu.children, &mut in_app);
        assert!(in_app.iter().any(|id| id == "help.about") && in_app.iter().any(|id| id == "app.preferences"));
        assert!(app_menu.children.iter().any(|n| matches!(n, Node::Item(it) if Builtin::of(&it.command) == Some(Builtin::Quit))));
        let help = layout.bar.menu(MenuRole::Help).expect("a Help menu");
        assert!(!help.children.iter().any(|n| matches!(n, Node::Item(it) if it.command.id == "help.about")), "About moved out of Help");
        let window_menu = layout.bar.menu(MenuRole::Window).expect("a Window menu for the system's tiling");
        for kind in [Standard::Minimize, Standard::Zoom, Standard::BringAllToFront] {
            assert!(window_menu.children.iter().any(|n| matches!(n, Node::Standard { kind: k, .. } if *k == kind)), "Window menu lacks {kind:?}");
        }
    }
}
