//! The macOS menu bar: the main menu's catalog (`figcraft_engine::catalog::MENU`) as craft-menu's
//! model, with the labels, shortcuts, states, recent files and plugins the in-window main menu
//! shows (`figcraft_ui_egui::menus`), so the system bar and the window's menu list the same commands.

use std::cell::RefCell;

use craft_menu::{Chord, CommandRef, Item, ItemRole, Layout, LayoutOptions, Menu, MenuBar, MenuRole, NativeMenu, Node};
use figcraft_engine::catalog::{MENU, SEP};
use figcraft_ui_egui::FigApp;
use figcraft_ui_egui::i18n::{self, tr};
use figcraft_ui_egui::menus;
use figcraft_ui_egui::shortcuts::{hidden_by_home, text_takes_key};
use serde_json::{Value, json};

/// The id of an installed plugin's command item; its params are `{"plugin", "command"}`.
const PLUGIN: &str = "ui.pluginCommand";

thread_local! {
    /// The installed bar, on the main thread that runs every window: another window's frame hands it
    /// its gate ([`publish_gate`]).
    static BAR: RefCell<Option<NativeMenu>> = const { RefCell::new(None) };
}

/// Keep `menu` as the bar, and have the focused window hand it its gate at the end of each frame.
pub fn install(menu: NativeMenu) {
    BAR.with(|bar| *bar.borrow_mut() = Some(menu));
    figcraft_ui_egui::on_keys_held(publish_gate);
}

/// Run `f` with the bar, if one is installed (and not already in use).
pub fn with<R>(f: impl FnOnce(&mut NativeMenu) -> R) -> Option<R> {
    BAR.with(|bar| bar.try_borrow_mut().ok()?.as_mut().map(f))
}

/// The gate of `app`'s focused window, set as its frame ends: AppKit sorts a key or click by the
/// gate set last, and the main window's logic, which sets it too, may only run after that event.
fn publish_gate(app: &FigApp) {
    let _ = with(|menu| menu.set_gate(gate(app)));
}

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
    let mut layout = craft_menu::mac_layout(bar, &LayoutOptions::new(figcraft_ui_egui::channel::name()).label(label));
    for menu in &mut layout.bar.menus {
        keymap_keys_only(&mut menu.children);
    }
    layout
}

/// The layout gives Settings… ⌘, when nothing holds it, also when the person removed that key
/// from Preferences…: one of FigCraft's own commands keeps only the keys its keymap gives it.
/// The system's items (Hide, Quit, Minimize) keep theirs.
fn keymap_keys_only(nodes: &mut [Node]) {
    for node in nodes {
        match node {
            Node::Item(it) if it.layout_shortcut && craft_menu::Builtin::of(&it.command).is_none() => {
                it.shortcut = None;
                it.layout_shortcut = false;
            }
            Node::Submenu { children, .. } => keymap_keys_only(children),
            _ => {}
        }
    }
}

/// What the menus may do now, for `app` as the focused window: with a dialog up only the system's
/// items; while a shortcut is recorded every key goes to the recorder; while a text field of the
/// window or a text layer on the canvas is edited, the text-editing keys go to the text.
pub fn gate(app: &FigApp) -> craft_menu::Gate {
    let held = app.ui.keys_held;
    craft_menu::Gate::default().modal(held.dialog).recording_shortcut(held.recording).text_editing(editing(app))
}

/// Also a text edit a command of the bar started since the window's last frame.
fn editing(app: &FigApp) -> bool {
    app.ui.keys_held.text || app.session.ds().is_ok_and(|d| d.text_edit.is_some())
}

/// The key a text being edited does each of Edit's text commands with.
fn text_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "edit.undo" => "Cmd+Z",
        "edit.redo" => "Shift+Cmd+Z",
        "edit.cut" => "Cmd+X",
        "edit.copy" => "Cmd+C",
        "edit.paste" => "Cmd+V",
        "select.all" => "Cmd+A",
        _ => return None,
    })
}

/// Whether `it` is greyed while text is edited: craft-menu sends a click on one of Edit's text
/// commands to the text as a press of its key, so it does what it says only with its own text key
/// ([`text_key`]). With none, the click would act on the document; with another (Cut given ⌘Z), the
/// text would do another thing.
fn greyed_while_editing(it: &Item) -> bool {
    text_key(&it.command.id).is_some_and(|key| it.shortcut != Chord::parse(key).ok())
}

/// `it` while text is edited. Edit's text commands are greyed without their own text key
/// ([`greyed_while_editing`]). Any other item loses a key a text field reads (Save given ⌘A):
/// craft-menu would send a click on it to the text as that key, so Save would select the text;
/// without it the click runs the item, and the key, no longer the item's, goes to the field. So
/// does one the edited text layer takes for another command (`text_takes_key`: ⌘] indents a list),
/// which craft-menu would run the item for.
fn while_editing(it: Item, text_takes_key: bool) -> Item {
    if greyed_while_editing(&it) {
        return it.enabled(false);
    }
    let mut it = it;
    if text_takes_key || (text_key(&it.command.id).is_none() && it.shortcut.as_ref().is_some_and(text_editing_chord)) {
        it.shortcut = None;
    }
    it
}

/// A key a text field reads itself (⌘A, ⌘Z, ⌘C, ⌘←, …), which craft-menu gives the field while it is edited.
fn text_editing_chord(chord: &Chord) -> bool {
    craft_keymap::text_editing_chords(craft_keymap::Platform::Mac).contains(chord)
}

/// Run a chosen item.
pub fn run(app: &mut FigApp, ctx: &egui::Context, command: &CommandRef) {
    // Chosen before the bar greyed it, as the home screen came to the front.
    if hidden_by_home(app, &command.id) {
        return;
    }
    let text = |key: &str| command.params.get(key).and_then(Value::as_str);
    match command.id.as_str() {
        // At the window's next frame, so a panel field commits its draft before the file is saved;
        // running the command now would save the value from before the edit.
        id @ ("file.save" | "file.saveAs") => figcraft_ui_egui::shortcuts::save_from_outside(app, ctx, id),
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
    // Only ⌘ and ⌃ chords show and act in the bar (craft-menu); a bare key (a tool's letter) shows in the window's menu.
    if let Some(chord) = figcraft_ui_egui::shortcuts::shortcut(id).and_then(|spec| Chord::parse(spec).ok()) {
        it = it.shortcut(chord);
    }
    let editing = editing(app);
    if editing {
        it = while_editing(it, text_takes_key(app, id));
    }
    // Edit's text commands go to the text being edited, a field of the home screen's too.
    if hidden_by_home(app, id) && !(editing && text_key(id).is_some()) {
        it = it.enabled(false);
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
    // Not `recent_files`: the bar is rebuilt every frame, and a file on a slow or gone volume would stall it.
    let files = menus::known_recent_files(app);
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
        Node::Item(Item::new(CommandRef::with_params(PLUGIN, json!({"plugin": plugin, "command": id})), label).enabled(!hidden_by_home(app, PLUGIN)))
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
        .map(|p| {
            let insert = CommandRef::with_params("widget.insert", json!({"plugin": p.manifest.id}));
            Item::new(insert, p.manifest.name.clone()).enabled(!hidden_by_home(app, "widget.insert")).into()
        })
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

    /// While text is edited, Edit's text commands stay available only with a key a text field reads,
    /// which craft-menu sends to the text; without one a click would act on the document.
    #[test]
    fn edit_text_commands_without_their_text_key_are_greyed_while_editing() {
        use craft_menu::{Chord, Item};
        let cut = |key: Option<&str>| {
            let it = Item::new("edit.cut", "Cut");
            super::greyed_while_editing(&match key.map(|k| Chord::parse(k).expect("a chord")) {
                Some(c) => it.shortcut(c),
                None => it,
            })
        };
        assert!(!cut(Some("Cmd+X")), "⌘X cuts the text");
        assert!(cut(None), "no key: greyed");
        assert!(cut(Some("Cmd+U")), "a key a text field doesn't read: greyed");
        assert!(cut(Some("Cmd+Z")), "another text command's key would undo: greyed");
        assert!(!super::greyed_while_editing(&Item::new("edit.duplicate", "Duplicate")), "not a text command");
    }

    /// While text is edited, a click on an item bound to a key a text field reads (Save given ⌘A)
    /// runs the item, through craft-menu's dispatch, instead of pressing that key in the field.
    /// Edit's own text commands still go to the field as their key.
    #[test]
    fn a_click_runs_an_item_bound_to_a_text_key_while_editing() {
        use craft_menu::{Backend, Chord, Dispatch, Event, Gate, Item, NativeMenu};
        #[derive(Default)]
        struct Fake(std::rc::Rc<std::cell::RefCell<Option<Dispatch>>>);
        impl Backend for Fake {
            fn sync(&mut self, _: &MenuBar) {}
            fn drain(&mut self) -> Vec<Event> {
                Vec::new()
            }
            fn attach(&mut self, dispatch: Dispatch) {
                *self.0.borrow_mut() = Some(dispatch);
            }
        }
        let fake = Fake::default();
        let dispatch = fake.0.clone();
        let mut menu = NativeMenu::new(Box::new(fake));
        menu.set_gate(Gate::default().text_editing(true));
        let dispatch = dispatch.borrow().clone().expect("attached");
        let click = |id: &str, key: &str| {
            let it = super::while_editing(Item::new(id, id).shortcut(Chord::parse(key).expect("a chord")), false);
            dispatch.chosen(&it.command, it.shortcut.as_ref(), it.layout_shortcut, false, craft_keymap::Mods::default(), None)
        };
        for key in ["Cmd+A", "Cmd+Z", "Cmd+C", "Cmd+Left"] {
            assert!(matches!(click("file.save", key), Event::Click(c) if c.id == "file.save"), "Save on {key} saves");
        }
        assert!(matches!(click("file.save", "Cmd+S"), Event::Click(_)), "Save on its own key saves");
        assert!(matches!(click("select.all", "Cmd+A"), Event::Tap(_)), "Select All selects the field's text");
    }

    /// The bar's item for `id`.
    fn bar_item(app: &figcraft_ui_egui::FigApp, id: &str) -> craft_menu::Item {
        fn find(nodes: &[Node], id: &str) -> Option<craft_menu::Item> {
            nodes.iter().find_map(|n| match n {
                Node::Item(it) => (it.command.id == id).then(|| it.clone()),
                Node::Submenu { children, .. } => find(children, id),
                _ => None,
            })
        }
        super::bar(app).menus.iter().find_map(|m| find(&m.children, id)).expect("an item")
    }

    /// While a text layer is edited, ⌘] and ⌘[ indent and outdent its list: Bring forward and Send
    /// backward leave them to the text, or craft-menu would reorder the layer. A click still does.
    #[test]
    fn arrange_items_leave_the_list_indent_keys_to_the_text_being_edited() {
        let mut app = app();
        let made = app.session.execute("text.create", &serde_json::json!({"text": "One", "x": 0, "y": 0})).expect("a text layer");
        assert!(bar_item(&app, "arrange.forward").shortcut.is_some(), "⌘] on the canvas");
        app.session.execute("text.edit.begin", &serde_json::json!({"id": made["id"]})).expect("editing");
        for id in ["arrange.forward", "arrange.backward"] {
            let it = bar_item(&app, id);
            assert!(it.shortcut.is_none() && it.enabled, "{id} by click only");
        }
        assert!(bar_item(&app, "arrange.front").shortcut.is_some(), "a key text has no use for stays");
    }

    /// On the home screen the bar doesn't act on the open file hidden behind it: Delete is greyed,
    /// and does nothing when it was chosen just before. New design file and New board still work and
    /// show the new file.
    #[test]
    fn the_home_screen_keeps_the_bar_off_the_hidden_file() {
        let mut app = app();
        let ctx = egui::Context::default();
        let run = |app: &mut figcraft_ui_egui::FigApp, id: &str| super::run(app, &ctx, &craft_menu::CommandRef::new(id));
        let made =
            app.session.execute("node.create", &serde_json::json!({"type": "rectangle", "x": 0, "y": 0, "width": 9, "height": 9})).expect("a layer");
        app.session.execute("select.set", &serde_json::json!({"ids": [made["id"]]})).expect("selected");
        let layers = |app: &figcraft_ui_egui::FigApp| app.session.docs[0].doc.node_count();
        let before = layers(&app);
        app.ui.home = true;
        assert!(!bar_item(&app, "edit.delete").enabled, "greyed on the home screen");
        run(&mut app, "edit.delete");
        assert_eq!(layers(&app), before, "the hidden file keeps its layer");
        // A field of the home screen being edited still gets Edit's text commands.
        app.ui.keys_held.text = true;
        assert!(bar_item(&app, "edit.copy").enabled && !bar_item(&app, "edit.delete").enabled);
        app.ui.keys_held.text = false;
        for id in ["file.new", "file.newBoard"] {
            app.ui.home = true;
            assert!(bar_item(&app, id).enabled, "{id} on the home screen");
            let open = app.session.docs.len();
            run(&mut app, id);
            assert_eq!(app.session.docs.len(), open + 1);
            assert!(!app.ui.home, "{id} shows the new file");
        }
        app.session.execute("doc.switch", &serde_json::json!({"index": 0})).expect("the first file");
        assert!(bar_item(&app, "edit.delete").enabled);
        run(&mut app, "edit.delete");
        assert!(layers(&app) < before, "Delete works again with the file in front");
    }

    /// Preferences… shows ⌘, while the keymap gives it that key, and no key once the person removed it:
    /// the layout's own ⌘, for Settings would otherwise run it from a key the person took away.
    #[test]
    fn settings_keeps_only_the_key_the_keymap_gives_it() {
        let mut bar = super::bar(&app());
        let settings = |layout: &craft_menu::Layout| {
            let menu = layout.bar.menu(MenuRole::App).expect("an app menu");
            menu.children.iter().find_map(|n| match n {
                Node::Item(it) if it.command.id == "app.preferences" => Some(it.shortcut),
                _ => None,
            })
        };
        let bound = settings(&super::mac_layout_for(&bar, &english)).expect("Settings in the app menu");
        assert!(bound.is_some(), "the keymap's ⌘, shows");
        for menu in &mut bar.menus {
            for n in &mut menu.children {
                if let Node::Item(it) = n
                    && it.command.id == "app.preferences"
                {
                    it.shortcut = None;
                }
            }
        }
        assert_eq!(settings(&super::mac_layout_for(&bar, &english)), Some(None), "no key once the keymap gives it none");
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
