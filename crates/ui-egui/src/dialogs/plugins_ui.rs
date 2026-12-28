//! Plugins in the UI: the installed plugins in the Plugins menu (widgets in Plugins ▸ Widgets), the
//! parameters form a command with parameters asks for before it runs, the panels running plugins
//! show, and the Manage plugins window (installed plugins with the updates found for them, and a
//! server's plugin directory to browse, install from and update from). Everything runs through the
//! engine's `plugin.*`, `plugin.directory.*` and `widget.*` commands.

use egui::{Align2, Context, Id, RichText, Ui};
use figcraft_engine::plugin_directory::{PluginEntry, PluginRating, installed_version, newer_version, pending_updates, team_libraries_change};
use figcraft_engine::plugins::{Access, InstalledPlugin, OpenPanel, Param, ParamKind, Placement};
use serde_json::{Map, Value, json};

use crate::FigApp;
use crate::colorpicker::PickerTarget;
use crate::dialogs::{floating, tab_strip, window};
use crate::i18n::{tr, trf, trn};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::plugin_tile::{TILE, plugin_tile};
use crate::widgets::{self, FieldEdit, Lead};

/// The parameters form of a plugin command, with the values entered so far.
#[derive(Clone, Debug, PartialEq)]
pub struct PluginForm {
    pub id: String,
    pub command: String,
    pub values: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleWindow {
    focus: bool,
    /// Earlier errors are readable history when the window opens.
    opened_after: u64,
    /// Navigation keys [`console_keys`] took for the history ahead of the editor's shortcuts.
    scroll: Vec<egui::Key>,
}

/// The console's focusable log history.
const HISTORY: &str = "plugin_console_history";

pub(crate) fn open_console(app: &mut FigApp) {
    let opened_after = app.session.plugins.console.back().map_or(0, |line| line.sequence);
    app.ui.plugin_console = Some(ConsoleWindow { focus: true, opened_after, scroll: Vec::new() });
}

fn console_window(app: &mut FigApp, ctx: &Context) {
    let Some(state) = &mut app.ui.plugin_console else { return };
    let mut open = true;
    let mut close = false;
    let mut clear = false;
    let lines = &app.session.plugins.console;
    floating(tr("Plugin console"), ctx).id(Id::unique("plugin_console")).open(&mut open).show(ctx, |ui| {
        ui.set_width(420.0_f32.min(ctx.content_rect().width() * 0.8));
        let history_id = Id::unique(HISTORY);
        let history = egui::ScrollArea::vertical().max_height(300.0).animated(false).stick_to_bottom(true).show_viewport(ui, |ui, viewport| {
            if lines.is_empty() {
                ui.label(tr("No plugin messages yet"));
            }
            for line in lines {
                let row_id = history_id.with(line.sequence);
                ui.scope_builder(egui::UiBuilder::new().scope_id(row_id), |ui| {
                    let level = if line.error { tr("Error") } else { tr("Log") };
                    let text = format!("{}  {}  {level}\n{}", line.time, line.plugin, line.message);
                    let response = ui.add(egui::Label::new(&text).wrap());
                    if line.error && line.sequence > state.opened_after {
                        crate::a11y::announce(&response, &text);
                    }
                });
            }
            scroll_history(ui, viewport, &std::mem::take(&mut state.scroll));
        });
        let target = ui.interact(history.inner_rect, history_id, egui::Sense::focusable_noninteractive());
        crate::a11y::scroll_view(&target, tr("Plugin log history"));
        if std::mem::take(&mut state.focus) {
            target.request_focus();
        }
        if target.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(history_id, egui::EventFilter { vertical_arrows: true, ..Default::default() }));
        }
        ui.horizontal(|ui| {
            let dismiss = widgets::button(ui, tr("Close"), false, true);
            close = dismiss.clicked();
            clear = widgets::button(ui, tr("Clear"), false, !lines.is_empty()).clicked();
        });
    });
    if clear {
        app.run("plugin.console.clear", json!({}));
    }
    if close || !open {
        app.ui.plugin_console = None;
    }
}

fn scroll_history(ui: &Ui, viewport: egui::Rect, keys: &[egui::Key]) {
    use egui::Key;
    let row = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
    let end = (ui.min_size().y - viewport.max.y).max(0.0);
    let steps = [
        (Key::ArrowUp, row),
        (Key::ArrowDown, -row),
        (Key::PageUp, viewport.height()),
        (Key::PageDown, -viewport.height()),
        (Key::Home, viewport.min.y),
        (Key::End, -end),
    ];
    for (key, delta) in steps {
        if keys.contains(&key) {
            ui.scroll_with_delta(egui::vec2(0.0, delta));
        }
    }
}

/// Before the editor's shortcuts: while the history has focus its navigation keys scroll it, and
/// never nudge the selection or pan the canvas.
pub(crate) fn console_keys(app: &mut FigApp, ctx: &Context) {
    let Some(state) = &mut app.ui.plugin_console else { return };
    if !ctx.memory(|m| m.has_focus(Id::unique(HISTORY))) {
        return;
    }
    use egui::Key;
    for key in [Key::ArrowUp, Key::ArrowDown, Key::PageUp, Key::PageDown, Key::Home, Key::End] {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
            state.scroll.push(key);
        }
    }
}

/// The Manage plugins window's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginsTab {
    #[default]
    Installed,
    Browse,
}

impl PluginsTab {
    pub const ALL: [PluginsTab; 2] = [PluginsTab::Installed, PluginsTab::Browse];

    fn label(self) -> &'static str {
        match self {
            PluginsTab::Installed => tr("Installed"),
            PluginsTab::Browse => tr("Browse"),
        }
    }
}

/// The Manage plugins window's state: its tab, the Browse tab's fields, the plugin waiting for the
/// user to confirm its install (by id) and the imported one that asks for network access or team
/// libraries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginsWindow {
    pub tab: PluginsTab,
    /// The server address typed (`None`: the one browsed last).
    pub server: Option<String>,
    pub query: String,
    pub confirm: Option<String>,
    /// The confirmation is for an update the background check found (in the directory the plugin
    /// came from), not for the directory listed in Browse.
    pub confirm_update: bool,
    /// The installed plugin whose update is downloading (removing it cancels the download).
    pub updating: Option<String>,
    /// When (monotonic [`FrameClock`](crate::FrameClock), seconds) the directories installed plugins
    /// came from are next checked for newer versions (`None`: at the next chance).
    pub next_update_check: Option<f64>,
    /// A manifest picked to import whose network access the user hasn't approved yet (checked, not
    /// installed).
    pub import: Option<InstalledPlugin>,
    /// The Browse row whose stars to rate it with are shown (a plugin id).
    pub rating: Option<String>,
}

/// Width of the plugin windows' fields.
const FIELD_W: f32 = 220.0;
/// Tallest a panel image is drawn, and the largest picture a panel shows (pixels on a side).
const IMAGE_MAX_H: f32 = 240.0;
const IMAGE_MAX_SIDE: u32 = 4096;
/// The value field beside a slider.
const SLIDER_VALUE_W: f32 = 56.0;
/// How far apart plugin panels open, side by side (a panel and a gap).
const PANEL_STEP: f32 = 372.0;

/// What the user did to a parameter or panel control.
enum Used {
    /// Changed a field to a value, or pressed a button (null).
    Set(String, Value),
    /// Asked for the colour picker for a colour field.
    Pick(String),
}

/// The value of colour field `control` of plugin `plugin`'s parameters form (when it's open) or
/// panel, as hex.
pub(crate) fn field_value(app: &FigApp, plugin: &str, control: &str) -> Option<String> {
    let values = match &app.ui.plugin_form {
        Some(f) if f.id == plugin => &f.values,
        _ => &app.session.plugins.panel(plugin)?.values,
    };
    values.get(control)?.as_str().map(str::to_string)
}

/// Where the window holding plugin `plugin`'s colour fields is (its parameters form when it's
/// open, else its panel), as last drawn.
pub(crate) fn field_window(app: &FigApp, ctx: &Context, plugin: &str) -> Option<egui::Rect> {
    let id = match &app.ui.plugin_form {
        Some(f) if f.id == plugin => Id::unique("plugin_form"),
        _ => Id::unique(("plugin_panel", plugin)),
    };
    ctx.memory(|m| m.area_rect(id))
}

/// Set colour field `control` of plugin `plugin`'s parameters form (when it's open), or of its
/// panel (calling the plugin back), to `hex`.
pub(crate) fn set_field(app: &mut FigApp, plugin: &str, control: &str, hex: &str) {
    match &mut app.ui.plugin_form {
        Some(f) if f.id == plugin => {
            f.values.insert(control.to_string(), json!(hex));
        }
        _ => run(app, "plugin.event", json!({"id": plugin, "control": control, "value": hex})),
    }
}

/// Start plugin `id`'s `command` (empty: its first): ask for its parameters first when it has any.
pub fn start(app: &mut FigApp, id: &str, command: &str) {
    let found = app.session.prefs.plugins.iter().find(|p| p.manifest.id == id).and_then(|p| p.manifest.command(Some(command)));
    match found {
        Some(c) if !c.params.is_empty() => {
            let values = c.params.iter().map(|p| (p.name.clone(), p.default_value())).collect();
            app.ui.plugin_form = Some(PluginForm { id: id.to_string(), command: c.id.clone(), values });
        }
        _ => run(app, "plugin.run", json!({"id": id, "command": command})),
    }
}

/// A plugin offered a file to save (`dialog.pluginSave`: `name`, `data` as base64): the user picks
/// where it goes in FigCraft's own save dialog, or the browser downloads it. The plugin never learns
/// the path.
pub(crate) fn save_file(app: &mut FigApp, data: &Value) {
    use base64::Engine as _;
    let name = data["name"].as_str().unwrap_or_default().to_string();
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data["data"].as_str().unwrap_or_default()) else {
        app.toast(tr("Couldn't save the file"));
        return;
    };
    if app.services.downloads() {
        if app.services.download(&name, &bytes) {
            app.toast(trf("Saved {name}", &[("name", &name)]));
        } else {
            app.toast(tr("Couldn't save the file"));
        }
        return;
    }
    let ext = std::path::Path::new(&name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_string();
    let exts: Vec<&str> = if ext.is_empty() { Vec::new() } else { vec![ext.as_str()] };
    let shown = name.clone();
    app.pick_save(tr("Save file"), &name, &exts, move |app, path| {
        let file = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or(shown);
        match figcraft_engine::file_access::write(&path, &bytes) {
            Ok(()) => app.toast(trf("Saved {name}", &[("name", &file)])),
            Err(_) => app.toast(tr("Couldn't save the file")),
        }
    });
}

/// Run `plugin.run` or `plugin.event`; a text output is shown as a toast unless the plugin showed
/// a message.
fn run(app: &mut FigApp, cmd: &str, params: Value) {
    let toast = app.ui.toast.clone();
    let Some(out) = app.run(cmd, params) else { return };
    if app.ui.toast == toast
        && let Some(text) = out["output"].as_str().filter(|t| !t.trim().is_empty())
    {
        app.toast(text.chars().take(200).collect::<String>());
    }
}

/// Plugins ▸ Development ▸ Import plugin from manifest…: pick a `figcraft-plugin.json`. One that
/// asks for network access or team libraries is checked first and waits for the user's approval.
pub fn import_dialog(app: &mut FigApp) {
    app.pick_open(tr("Import plugin from manifest"), &["json"], |app, p| picked(app, p.to_string_lossy().into_owned()));
}

/// The manifest at `path` was picked: import it, or ask first when it reads the web.
pub(crate) fn picked(app: &mut FigApp, path: String) {
    let Some(v) = app.run("plugin.import", json!({"path": path, "check": true})) else { return };
    match serde_json::from_value::<figcraft_engine::plugins::Manifest>(v) {
        Ok(manifest) if manifest.permissions.needs_approval() => {
            app.ui.plugins_manage.import = Some(InstalledPlugin { manifest, path: Some(path), source: None });
        }
        _ => import(app, &path, Value::Bool(false)),
    }
}

/// Import the plugin whose manifest is at `path`; `confirm` is the access the user approved (the
/// engine refuses a manifest that now asks for other access).
fn import(app: &mut FigApp, path: &str, confirm: Value) {
    if let Some(v) = app.run("plugin.import", json!({"path": path, "confirm": confirm})) {
        app.toast(trf("Imported {name}", &[("name", &v["name"].as_str().unwrap_or(tr("the plugin")))]));
    }
}

/// The approval an imported plugin that asks for network access or team libraries needs: the hosts
/// it may read from, the team libraries it may enable and its other permissions, then Import or
/// Cancel.
fn import_confirm_window(app: &mut FigApp, ctx: &Context) {
    let Some(p) = app.ui.plugins_manage.import.clone() else { return };
    let Some(approval) = figcraft_engine::plugins::approval(&p.manifest) else { return };
    let perms = &p.manifest.permissions;
    let t = Tokens::get(ctx);
    let (mut open, mut import_it, mut cancel) = (true, false, false);
    window(tr("Import plugin"), ctx).id(Id::unique("plugin_import_confirm")).open(&mut open).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(RichText::new(&p.manifest.name).font(semibold(13.0)).color(t.text));
        widgets::label(ui, &summary(&p), t.text_secondary);
        let item = |ui: &mut Ui, text: String| {
            ui.add(egui::Label::new(RichText::new(format!("•  {text}")).font(regular(11.0)).color(t.text)).wrap());
        };
        if let Some(net) = &perms.network {
            ui.add_space(10.0);
            let methods = net.methods.join(", ");
            let (heading, note) = if net.sends() {
                (
                    tr("It asks permission to send data to and read from the web:"),
                    trf("FigCraft makes each request for it ({methods}), without your cookies or sign-ins, and follows no redirects. It can send what is in your document to these hosts, and what it reads can reach your document. Import only plugins you trust.", &[("methods", &methods)]),
                )
            } else {
                (
                    tr("It asks permission to read from the web:"),
                    trf("FigCraft makes each request for it ({methods}), without your cookies or sign-ins, and follows no redirects. What it reads can reach your document. Import only plugins you trust.", &[("methods", &methods)]),
                )
            };
            ui.label(RichText::new(heading).font(semibold(11.0)).color(t.text));
            for host in &net.allowed_domains {
                item(ui, format!("https://{host}"));
            }
            ui.add_space(8.0);
            widgets::label(ui, &note, t.text_secondary);
        }
        if !perms.team_libraries.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new(tr("It asks permission to enable team libraries from:")).font(semibold(11.0)).color(t.text));
            for link in &perms.team_libraries {
                item(ui, figcraft_engine::library_server::shown_path(link));
            }
            ui.add_space(8.0);
            widgets::label(
                ui,
                tr("A server address alone lets it enable any library on that server. FigCraft connects to the server for it, and the library's components, styles and variables can reach your document. Import only plugins you trust."),
                t.text_secondary,
            );
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            import_it = widgets::button(ui, tr("Import"), true, true).clicked();
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    if !open || cancel || import_it {
        app.ui.plugins_manage.import = None;
    }
    if import_it && let Some(path) = &p.path {
        import(app, path, approval);
    }
}

/// The installed plugins at the top of the Plugins menu: a plugin with one command is an item, one
/// with several a submenu. True when one was clicked.
pub fn menu(app: &mut FigApp, ui: &mut Ui, t: &Tokens) -> bool {
    if app.session.prefs.plugins.is_empty() {
        return false;
    }
    let mut chosen: Option<(String, String)> = None;
    for p in &app.session.prefs.plugins {
        let m = &p.manifest;
        match m.commands.as_slice() {
            // A widget may have no commands: it's in Widgets.
            [] => {}
            [only] => {
                // An ellipsis: it asks for parameters first.
                let label = if only.params.is_empty() { m.name.clone() } else { format!("{}…", m.name) };
                if crate::menus::item(ui, &label, "", true, false, t) {
                    chosen = Some((m.id.clone(), only.id.clone()));
                }
            }
            commands => {
                let picked = crate::menus::submenu(ui, &format!("Plugins/plugin:{}", m.id), &m.name, t, |ui| {
                    commands.iter().find(|c| crate::menus::item(ui, &c.label, "", true, false, t)).map(|c| c.id.clone())
                });
                if let Some(c) = picked {
                    chosen = Some((m.id.clone(), c));
                }
            }
        }
    }
    let widgets: Vec<(&str, &str)> =
        app.session.prefs.plugins.iter().filter(|p| p.manifest.widget).map(|p| (p.manifest.id.as_str(), p.manifest.name.as_str())).collect();
    let widget = (!widgets.is_empty())
        .then(|| {
            crate::menus::submenu(ui, "Plugins/widgets", tr("Widgets"), t, |ui| {
                widgets.iter().find(|(_, name)| crate::menus::item(ui, name, "", true, false, t)).map(|(id, _)| id.to_string())
            })
        })
        .flatten();
    crate::menus::separator(ui);
    if let Some(plugin) = widget {
        app.run("widget.insert", json!({"plugin": plugin}));
        return true;
    }
    let Some((id, command)) = chosen else { return false };
    start(app, &id, &command);
    true
}

/// The plugin windows (Manage plugins, a command's parameters, the plugins' panels).
pub fn show(app: &mut FigApp, ctx: &Context) {
    console_window(app, ctx);
    if app.ui.plugins_window {
        manage_window(app, ctx);
    }
    if app.ui.plugin_form.is_some() {
        form_window(app, ctx);
    }
    if app.ui.plugins_manage.import.is_some() {
        import_confirm_window(app, ctx);
    }
    if !ctx.input(|i| i.pointer.any_down()) {
        let pending: Vec<_> = window_panels(app).filter(|p| p.has_pending_event(&app.session)).map(|p| p.manifest.id.clone()).collect();
        // A callback that switches this window's tab ends this frame's deliveries.
        let file = app.session.ds().map(|ds| ds.uid).ok();
        for id in pending {
            if app.session.ds().map(|ds| ds.uid).ok() != file {
                break;
            }
            // An earlier callback may have closed this panel (deleting its widget) or caught it up.
            if !app.session.plugins.panel(&id).is_some_and(|p| p.has_pending_event(&app.session)) {
                continue;
            }
            let open_before: Vec<u64> = app.session.docs.iter().map(|d| d.uid).collect();
            let presented = app.windows.last_presented(app.windows.current);
            app.run("plugin.event", json!({"id": id, "changes": true}));
            ctx.request_repaint();
            // A file another window owns opens there; this window keeps the tab it showed. A tab
            // the callback created is this window's own once the frame ends (`windows::adopt`).
            let now = app.session.ds().map(|ds| ds.uid).ok();
            if let (Some(source), Some(opened)) = (file, now)
                && opened != source
                && open_before.contains(&opened)
                && !app.shows(opened)
                && let Some(i) = app.session.docs.iter().position(|d| d.uid == source)
            {
                app.session.active = i;
                // `run` recorded the other window's file as this one's presentation.
                if let Some(before) = presented.filter(|(shown, _)| *shown == source) {
                    app.windows.restore_presented(app.windows.current, before);
                } else {
                    app.observe_presentation();
                }
                crate::windows::reveal_doc(app, ctx, opened);
            }
        }
    }
    show_docked_tab(app);
    if window_panels(app).any(|p| !is_docked(p)) {
        panel_windows(app, ctx);
    }
}

fn window_panels(app: &FigApp) -> impl Iterator<Item = &OpenPanel> {
    // A tab shortcut changes the active file before the destination window takes over the frame.
    let active = app.session.ds().ok().map(|ds| ds.uid).filter(|&uid| app.shows(uid));
    // A widget's panel shows only with the widget's own file: a branch can hold a copy of it.
    app.session.plugins.panels.iter().filter(move |p| p.opening_file.is_none_or(|uid| active.is_some_and(|a| app.shows(uid) && p.shows_in(a))))
}

/// Each open API 16 panel and the window that owns it.
pub fn panel_windows_now(app: &FigApp) -> Vec<(String, u64)> {
    app.session.plugins.panels.iter().filter_map(|p| Some((p.manifest.id.clone(), app.windows.of(p.opening_file?)))).collect()
}

/// Wake the detached windows whose shown file has changes waiting for one of their panels, or
/// that had a panel of `before` ([`panel_windows_now`]) that is now closed: a window delivers
/// and draws its panels only when it draws, and a change from elsewhere (a collaborator's edit)
/// does not repaint it.
pub fn wake_detached_panels(app: &FigApp, ctx: &Context, before: &[(String, u64)]) {
    let s = &app.session;
    for (id, win) in before {
        if *win != 0 && s.plugins.panel(id).is_none() {
            ctx.request_repaint_of(crate::windows::viewport(*win));
        }
    }
    for w in &app.windows.list {
        let Some(ds) = w.active.and_then(|uid| s.docs.iter().find(|d| d.uid == uid)) else { continue };
        let pending = s.plugins.panels.iter().any(|p| p.opening_file.is_some_and(|uid| app.windows.of(uid) == w.id) && p.has_pending_event_in(ds));
        if pending {
            ctx.request_repaint_of(crate::windows::viewport(w.id));
        }
    }
}

fn is_docked(p: &OpenPanel) -> bool {
    p.panel.placement == Placement::Sidebar
}

/// Some plugin's panel is docked in the sidebar: the rail shows the Plugins tab.
pub fn any_docked(app: &FigApp) -> bool {
    window_panels(app).any(is_docked)
}

/// A panel newly docked in the sidebar shows its tab; the tab gives way to File once none is.
fn show_docked_tab(app: &mut FigApp) {
    let docked: Vec<String> = window_panels(app).filter(|p| is_docked(p)).map(|p| p.manifest.id.clone()).collect();
    if docked.iter().any(|id| !app.ui.docked_plugins.contains(id)) {
        app.ui.left_tab = crate::LeftTab::Plugins;
        app.ui.versions = Default::default();
        app.ui.open_left_panel();
    } else if docked.is_empty() && app.ui.left_tab == crate::LeftTab::Plugins {
        app.ui.left_tab = crate::LeftTab::File;
    }
    app.ui.docked_plugins = docked;
}

/// The panels running plugins show as windows, at first beside the properties panel and each
/// other (they can be moved): a pressed button or a changed value calls its plugin back
/// (`plugin.event`); closing one ends its plugin's session.
fn panel_windows(app: &mut FigApp, ctx: &Context) {
    let t = Tokens::get(ctx);
    let right = ctx.content_rect().right() - 252.0;
    // (plugin, what was used, in order; None: closed)
    let mut actions: Vec<(String, Option<Used>)> = Vec::new();
    for (i, open) in window_panels(app).filter(|p| !is_docked(p)).enumerate() {
        let id = open.manifest.id.as_str();
        let mut keep = true;
        let mut used = Vec::new();
        // Side by side leftwards from the properties panel, three to a row.
        let at = egui::pos2(right - PANEL_STEP * (i % 3) as f32, 52.0 + 28.0 * (i / 3) as f32);
        floating(open.title(), ctx).id(Id::unique(("plugin_panel", id))).pivot(Align2::RIGHT_TOP).default_pos(at).open(&mut keep).show(ctx, |ui| {
            ui.set_width(320.0);
            used = controls(ui, id, &open.panel.controls, &open.values, open.manifest.api, &t, FIELD_W);
        });
        if !keep {
            actions.push((id.to_string(), None));
        } else {
            actions.extend(used.into_iter().map(|u| (id.to_string(), Some(u))));
        }
    }
    apply(app, actions);
}

/// The sidebar's Plugins tab: each docked panel under its title, with a button that closes it
/// (ending its plugin's session); its controls call the plugin back as a window's do.
pub fn docked(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let mut actions: Vec<(String, Option<Used>)> = Vec::new();
    egui::ScrollArea::vertical().id_salt("plugin_docked").auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
            // The fields take what the captions leave, up to a window's width.
            let field_w = (ui.available_width() * 0.6).clamp(100.0, FIELD_W);
            for open in window_panels(app).filter(|p| is_docked(p)) {
                let id = open.manifest.id.as_str();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(open.title()).font(semibold(12.0)).color(t.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close = trf("Close {name}", &[("name", &open.title())]);
                        if widgets::icon_button(ui, crate::icons::Icon::Close, &close) {
                            actions.push((id.to_string(), None));
                        }
                    });
                });
                ui.add_space(6.0);
                let used = controls(ui, id, &open.panel.controls, &open.values, open.manifest.api, &t, field_w);
                actions.extend(used.into_iter().map(|u| (id.to_string(), Some(u))));
                ui.add_space(16.0);
            }
        });
    });
    apply(app, actions);
}

/// Carry out what was done to plugin panels: close one (`None`), call its plugin back, or open the
/// colour picker for a colour field.
fn apply(app: &mut FigApp, actions: Vec<(String, Option<Used>)>) {
    for (id, used) in actions {
        match used {
            None => {
                app.run("plugin.close", json!({"id": id}));
            }
            Some(Used::Set(control, value)) => run(app, "plugin.event", json!({"id": id, "control": control, "value": value})),
            Some(Used::Pick(control)) => app.open_picker(PickerTarget::PluginField { plugin: id, control, pending: None }, None),
        }
    }
}

/// What the Manage plugins window asks for.
enum Manage {
    Remove(String),
    Import,
    Browse(String),
    Confirm(String),
    /// Update an installed plugin to the newer version the background check found.
    Update(String),
    /// Stop waiting for the directory's listing.
    StopBrowsing,
    /// Show or hide the stars to rate a plugin with.
    ShowRating(String),
    /// Rate a plugin this many stars in the directory listed when the star was picked.
    Rate {
        id: String,
        stars: u8,
        server: String,
    },
}

/// The directory requests the window sends without waiting (the server answers later).
const LIST: &str = "plugin.directory.list";
const INSTALL: &str = "plugin.directory.install";
const UPDATES: &str = "plugin.directory.updates";
const RATE: &str = "plugin.directory.rate";

/// How often the directories installed plugins came from are checked for newer versions (seconds).
pub(crate) const UPDATE_CHECK_SECS: f64 = 60.0 * 60.0;

/// At startup and every [`UPDATE_CHECK_SECS`], look for newer versions of the installed plugins in
/// the directories they came from, without waiting for the servers. Only those servers are asked,
/// and only when some plugin came from one; what's found shows in Manage plugins.
pub(crate) fn check_updates(app: &mut FigApp, ctx: &Context) {
    if !app.session.prefs.plugins.iter().any(|p| p.source.is_some()) {
        return;
    }
    let now = app.now_secs();
    if let Some(at) = app.ui.plugins_manage.next_update_check
        && now < at
    {
        crate::clock::repaint_in(ctx, at - now);
        return;
    }
    app.ui.plugins_manage.next_update_check = Some(now + UPDATE_CHECK_SECS);
    crate::clock::repaint_in(ctx, UPDATE_CHECK_SECS);
    if !app.session.waiting_for(UPDATES) {
        // A server that can't be reached is part of the result, not an error: nothing to show.
        app.run_background(ctx, UPDATES, json!({}), Box::new(|_, _, _| {}));
    }
}

/// Update plugin `id` to the version the background check found: at once when it asks for the same
/// permissions, else after the confirmation shows them. The engine refuses an update whose
/// permissions turn out to differ, and the next try asks first.
fn update(app: &mut FigApp, ctx: &Context, id: &str) {
    let Some(u) = pending_updates(&app.session).find(|u| u.entry.id == id).cloned() else { return };
    if u.permissions_changed {
        app.ui.plugins_manage.confirm = Some(u.entry.id);
        app.ui.plugins_manage.confirm_update = true;
        return;
    }
    let params = json!({
        "id": u.entry.id,
        "version": u.entry.version,
        "sha256": u.entry.sha256,
        "server": u.server,
        "confirm": true,
        "samePermissions": true,
    });
    app.ui.plugins_manage.updating = Some(id.to_string());
    app.run_background(ctx, INSTALL, params, Box::new(updated));
}

/// An update was installed: say so.
fn updated(app: &mut FigApp, _: &Context, v: Value) {
    app.ui.plugins_manage.updating = None;
    let name = v["name"].as_str().unwrap_or(tr("the plugin")).to_string();
    app.toast(trf("Updated {name}", &[("name", &name)]));
}

/// Width of the Manage plugins window, and of a plugin's text beside its button.
const MANAGE_W: f32 = 400.0;
const ROW_TEXT_W: f32 = 300.0;

/// Draw the Plugins window with installed and browse tabs, dispatching remove, import,
/// browse, confirm and stop actions; closing the window cancels its directory requests and
/// clears confirmation.
fn manage_window(app: &mut FigApp, ctx: &Context) {
    let t = Tokens::get(ctx);
    let mut open = true;
    let mut asked = None;
    let mut tab = app.ui.plugins_manage.tab;
    window(tr("Plugins"), ctx).id(Id::unique("Plugins")).open(&mut open).show(ctx, |ui| {
        ui.set_width(MANAGE_W);
        tab_strip(ui, &t, &PluginsTab::ALL, PluginsTab::label, &mut tab, semibold(11.0));
        ui.add_space(12.0);
        asked = match tab {
            PluginsTab::Installed => installed_tab(app, ui, &t),
            PluginsTab::Browse => browse_tab(app, ui, &t),
        };
    });
    app.ui.plugins_manage.tab = tab;
    app.ui.plugins_window = open;
    match asked {
        Some(Manage::Remove(id)) => {
            // An update of it on its way would put it back: stop waiting for it.
            if app.ui.plugins_manage.updating.as_deref() == Some(id.as_str()) && app.session.waiting_for(INSTALL) {
                app.cancel_background(INSTALL);
                app.ui.plugins_manage.updating = None;
                app.ui.plugins_manage.confirm = None;
            }
            app.run("plugin.remove", json!({"id": id}));
        }
        Some(Manage::Import) => import_dialog(app),
        Some(Manage::Browse(server)) => {
            app.ui.plugins_manage.confirm = None;
            app.cancel_background(INSTALL);
            app.run_background(ctx, LIST, json!({"server": server}), Box::new(|_, _, _| {}));
        }
        Some(Manage::Confirm(id)) => {
            app.ui.plugins_manage.confirm = Some(id);
            app.ui.plugins_manage.confirm_update = false;
        }
        Some(Manage::Update(id)) => update(app, ctx, &id),
        Some(Manage::StopBrowsing) => app.cancel_background(LIST),
        Some(Manage::ShowRating(id)) => {
            let m = &mut app.ui.plugins_manage;
            m.rating = if m.rating.as_deref() == Some(id.as_str()) { None } else { Some(id) };
        }
        Some(Manage::Rate { id, stars, server }) => {
            app.ui.plugins_manage.rating = None;
            // The directory is named, not left to "the one browsed last": browsing another while
            // the rating is on its way must not send it there.
            app.run_background(ctx, RATE, json!({"plugin": id, "stars": stars, "server": server}), Box::new(rated));
        }
        None => {}
    }
    if !open {
        // Closing the window stops waiting for its server.
        app.cancel_background(LIST);
        app.cancel_background(INSTALL);
        app.ui.plugins_manage.confirm = None;
        app.ui.plugins_manage.rating = None;
    }
    if app.ui.plugins_manage.confirm.is_some() {
        confirm_window(app, ctx, &t);
    }
}

fn installed_tab(app: &FigApp, ui: &mut Ui, t: &Tokens) -> Option<Manage> {
    let mut asked = None;
    let plugins = &app.session.prefs.plugins;
    if plugins.is_empty() {
        widgets::label(ui, tr("No plugins yet. Import a development plugin from its figcraft-plugin.json."), t.text_secondary);
    }
    // One install at a time: the Update buttons wait for it.
    let installing = app.session.waiting_for(INSTALL);
    for (i, p) in plugins.iter().enumerate() {
        if i > 0 {
            ui.add_space(8.0);
        }
        let update = pending_updates(&app.session).find(|u| u.entry.id == p.manifest.id);
        ui.horizontal(|ui| {
            let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(TILE), egui::Sense::hover());
            plugin_tile(ui, t, &app.session, &p.manifest, tile);
            ui.vertical(|ui| {
                ui.set_width(ROW_TEXT_W - TILE - ui.spacing().item_spacing.x);
                ui.label(RichText::new(&p.manifest.name).font(semibold(12.0)).color(t.text));
                widgets::label(ui, &summary(p), t.text_secondary);
                if let Some(u) = update {
                    let notice = if team_libraries_change(&p.manifest, &u.entry) {
                        trf("Version {version} is available. It enables other team libraries.", &[("version", &u.entry.version)])
                    } else if u.permissions_changed {
                        trf("Version {version} is available. It asks for other permissions.", &[("version", &u.entry.version)])
                    } else {
                        trf("Version {version} is available.", &[("version", &u.entry.version)])
                    };
                    ui.add(egui::Label::new(RichText::new(notice).font(semibold(11.0)).color(t.text)).wrap());
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if widgets::button(ui, tr("Remove"), false, true).clicked() {
                    asked = Some(Manage::Remove(p.manifest.id.clone()));
                }
                if update.is_some() && widgets::button(ui, tr("Update"), true, !installing).clicked() {
                    asked = Some(Manage::Update(p.manifest.id.clone()));
                }
            });
        });
    }
    ui.add_space(12.0);
    if widgets::button(ui, tr("Import plugin from manifest…"), true, true).clicked() {
        asked = Some(Manage::Import);
    }
    asked
}

/// A server's plugin directory: its address, a search, and its plugins with Install, Update or
/// Remove. Nothing is fetched until Browse is pressed.
fn browse_tab(app: &mut FigApp, ui: &mut Ui, t: &Tokens) -> Option<Manage> {
    let mut asked = None;
    let mut server = app.ui.plugins_manage.server.clone().or_else(|| app.session.prefs.plugin_directory.clone()).unwrap_or_default();
    let loading = app.session.waiting_for(LIST);
    ui.horizontal(|ui| {
        // The field commits on Enter (which also browses) or when Browse takes the focus.
        let mut enter = false;
        if let Some(s) =
            widgets::text_field(ui, Id::unique("plugin_directory_server"), &server, MANAGE_W - 90.0, tr("Server address (ws://host:47900/)"))
        {
            enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            server = s.clone();
            app.ui.plugins_manage.server = Some(s);
        }
        if loading {
            if widgets::button(ui, tr("Cancel"), false, true).clicked() {
                asked = Some(Manage::StopBrowsing);
            }
        } else if (widgets::button(ui, tr("Browse"), true, true).clicked() || enter) && !server.trim().is_empty() {
            asked = Some(Manage::Browse(server.trim().to_string()));
        }
    });
    if loading {
        ui.add_space(8.0);
        widgets::label(ui, tr("Fetching from the server…"), t.text_secondary);
        return asked;
    }
    let Some(listing) = app.session.plugins.directory.as_ref() else {
        ui.add_space(8.0);
        widgets::label(ui, tr("Enter the address of a figcraft-server and press Browse to see the plugins it offers."), t.text_secondary);
        return asked;
    };
    ui.add_space(8.0);
    if let Some(q) = widgets::text_field(ui, Id::unique("plugin_directory_query"), &app.ui.plugins_manage.query, MANAGE_W, tr("Search plugins")) {
        app.ui.plugins_manage.query = q;
    }
    ui.add_space(8.0);
    let q = app.ui.plugins_manage.query.trim().to_lowercase();
    let shown: Vec<&PluginEntry> = listing
        .entries
        .iter()
        .filter(|e| q.is_empty() || [&e.name, &e.description, &e.author, &e.id].iter().any(|f| f.to_lowercase().contains(&q)))
        .collect();
    if shown.is_empty() {
        widgets::label(ui, &trf("No plugins on {server}.", &[("server", &listing.server)]), t.text_secondary);
    }
    if !listing.ratings() {
        widgets::label(ui, tr("Ratings aren't available: this server is older than this app."), t.text_secondary);
        ui.add_space(8.0);
    }
    // One install at a time: the rows wait for it.
    let installing = app.session.waiting_for(INSTALL);
    let rating_now = app.session.waiting_for(RATE);
    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        for (i, e) in shown.iter().enumerate() {
            if i > 0 {
                ui.add_space(10.0);
            }
            // An installed plugin is rated in the directory it came from: this one, here.
            let rateable =
                app.session.prefs.plugins.iter().any(|p| p.manifest.id == e.id && p.source.as_deref().is_none_or(|src| src == listing.server));
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ROW_TEXT_W);
                    ui.label(RichText::new(&e.name).font(semibold(12.0)).color(t.text));
                    widgets::label(ui, &entry_summary(e), t.text_secondary);
                    if let Some(r) = e.rating {
                        ui.horizontal(|ui| {
                            rating_stars(ui, t, &r);
                            if rateable && widgets::button(ui, tr("Rate"), false, !rating_now).clicked() {
                                asked = Some(Manage::ShowRating(e.id.clone()));
                            }
                        });
                        if rateable
                            && app.ui.plugins_manage.rating.as_deref() == Some(e.id.as_str())
                            && let Some(stars) = star_picker(ui, t)
                        {
                            asked = Some(Manage::Rate { id: e.id.clone(), stars, server: listing.server.clone() });
                        }
                    }
                    if !e.description.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&e.description).font(regular(11.0)).color(t.text)).wrap());
                    }
                });
                let (label, primary, ask): (&str, bool, fn(String) -> Manage) = match installed_version(&app.session, &e.id) {
                    None => (tr("Install"), true, Manage::Confirm),
                    Some(have) if newer_version(&e.version, have) => (tr("Update"), true, Manage::Confirm),
                    Some(_) => (tr("Remove"), false, Manage::Remove),
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if widgets::button(ui, label, primary, !installing).clicked() {
                        asked = Some(ask(e.id.clone()));
                    }
                });
            });
        }
    });
    asked
}

/// A plugin was rated: say so (the listing shows its ratings now).
fn rated(app: &mut FigApp, _: &Context, v: Value) {
    let id = v["plugin"].as_str().unwrap_or_default();
    let name = app.session.prefs.plugins.iter().find(|p| p.manifest.id == id).map_or(id, |p| p.manifest.name.as_str()).to_string();
    let stars = v["stars"].as_u64().unwrap_or_default() as usize;
    app.toast(trn("Rated {name} {n} stars", stars, &[("name", &name)]));
}

/// Side of a star in a plugin's ratings, and of the stars to rate it with.
const STAR: f32 = 12.0;
const PICK_STAR: f32 = 18.0;

/// A five-pointed star filling `rect`: filled, or outlined.
fn paint_star(painter: &egui::Painter, rect: egui::Rect, filled: bool, color: egui::Color32) {
    let (c, outer) = (rect.center() + egui::vec2(0.0, rect.height() * 0.04), rect.width().min(rect.height()) * 0.5);
    let points: Vec<egui::Pos2> = (0..10)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 5.0;
            let r = if i % 2 == 0 { outer } else { outer * 0.45 };
            c + egui::vec2(a.cos(), a.sin()) * r
        })
        .collect();
    if filled {
        // A star isn't convex: a fan of triangles from its centre fills it.
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(c, color);
        for p in &points {
            mesh.colored_vertex(*p, color);
        }
        for i in 0..10u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % 10);
        }
        painter.add(egui::Shape::mesh(mesh));
    } else {
        painter.add(egui::Shape::closed_line(points, egui::Stroke::new(1.0, color)));
    }
}

/// A plugin's ratings in its Browse row: five stars filled to its average (rounded), then the
/// average and how many rated it, or that nobody has yet.
fn rating_stars(ui: &mut Ui, t: &Tokens, r: &PluginRating) {
    let Some(average) = r.average() else {
        widgets::label(ui, tr("No ratings yet"), t.text_secondary);
        return;
    };
    let full = average.round() as usize;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(STAR * 5.0 + 4.0 * 2.0, STAR), egui::Sense::hover());
    for i in 0..5 {
        let star = egui::Rect::from_min_size(rect.min + egui::vec2(i as f32 * (STAR + 2.0), 0.0), egui::Vec2::splat(STAR));
        paint_star(ui.painter(), star, i < full, if i < full { t.text } else { t.text_secondary });
    }
    let average = format!("{average:.1}");
    let said = trf("Rated {average} out of 5", &[("average", &average)]);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
    let count = usize::try_from(r.count).unwrap_or(usize::MAX);
    widgets::label(ui, &trn("{average} ({n} ratings)", count, &[("average", &average)]), t.text_secondary);
}

/// The stars to rate a plugin with, filled up to the one hovered; the stars clicked.
fn star_picker(ui: &mut Ui, t: &Tokens) -> Option<u8> {
    let mut picked = None;
    ui.horizontal(|ui| {
        widgets::label(ui, tr("Your rating:"), t.text_secondary);
        let rects: Vec<(egui::Rect, egui::Response)> = (1..=5usize)
            .map(|n| {
                let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(PICK_STAR), egui::Sense::click());
                let label = trn("Rate {n} stars", n, &[]);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
                (rect, resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label))
            })
            .collect();
        let hovered = rects.iter().rposition(|(_, r)| r.hovered()).map(|i| i + 1);
        for (i, (rect, resp)) in rects.iter().enumerate() {
            let on = hovered.is_some_and(|h| i < h);
            paint_star(ui.painter(), *rect, on, if on { t.text } else { t.text_secondary });
            if resp.clicked() {
                picked = Some(i as u8 + 1);
            }
        }
    });
    picked
}

/// "1.2.0 · by Ada · 12 installs · 54 KB · can edit the document · reads from the web:
/// api.example.org" under a directory plugin's name (the installs only from a server that counts
/// them).
fn entry_summary(e: &PluginEntry) -> String {
    let mut parts = vec![e.version.clone()];
    if !e.author.is_empty() {
        parts.push(trf("by {author}", &[("author", &e.author)]));
    }
    if let Some(n) = e.installs {
        parts.push(trn("{n} installs", usize::try_from(n).unwrap_or(usize::MAX), &[]));
    }
    parts.push(size(e.bytes));
    parts.push(access_text(&e.access).to_string());
    if !e.hosts.is_empty() {
        parts.push(trf("reads from the web: {hosts}", &[("hosts", &e.hosts.join(", "))]));
    }
    if !e.team_libraries.is_empty() {
        let shown: Vec<String> = e.team_libraries.iter().map(team_library_text).collect();
        parts.push(trf("can enable team libraries: {libraries}", &[("libraries", &shown.join("; "))]));
    }
    parts.join(" · ")
}

/// A team library a directory plugin may enable, as its entry names it: "ws://host:47900/, file
/// 7f3c9a1e", or "any library on ws://host:47900/" for a server alone.
fn team_library_text(t: &figcraft_engine::figcraft_collab::address::TeamLibrary) -> String {
    match &t.file {
        Some(file) => trf("{server}, file {file}", &[("server", &t.server), ("file", file)]),
        None => trf("any library on {server}", &[("server", &t.server)]),
    }
}

fn access_text(access: &str) -> &'static str {
    if access == "write" { tr("can edit the document") } else { tr("reads the document") }
}

/// `bytes` for people to read: "512 B", "12 KB", "3.4 MB".
pub(crate) fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1 << 20)),
        b if b >= 1 << 10 => format!("{} KB", b.div_ceil(1 << 10)),
        b => format!("{b} B"),
    }
}

/// Installing runs a plugin's code: this window shows what it asks permission for, where it comes
/// from and its SHA-256, and installs only when Install is pressed.
fn confirm_window(app: &mut FigApp, ctx: &Context, t: &Tokens) {
    let id = app.ui.plugins_manage.confirm.clone().unwrap_or_default();
    let found = if app.ui.plugins_manage.confirm_update {
        pending_updates(&app.session).find(|u| u.entry.id == id).map(|u| (u.server.clone(), u.entry.clone()))
    } else {
        app.session.plugins.directory.as_ref().and_then(|l| Some((l.server.clone(), l.entries.iter().find(|e| e.id == id)?.clone())))
    };
    let Some((server, e)) = found else {
        app.ui.plugins_manage.confirm = None;
        return;
    };
    let update = installed_version(&app.session, &e.id).is_some();
    let installing = app.session.waiting_for(INSTALL);
    let title = if update { tr("Update plugin") } else { tr("Install plugin") };
    let (mut open, mut install, mut cancel) = (true, false, false);
    window(title, ctx).id(Id::unique("plugin_install_confirm")).open(&mut open).show(ctx, |ui| {
        // Up to 16 long hosts can make it taller than the app window: it scrolls, so the
        // permissions and the buttons stay reachable.
        super::scrolling_body(ui, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new(format!("{} {}", e.name, e.version)).font(semibold(13.0)).color(t.text));
            widgets::label(ui, &trf("From {server}", &[("server", &server)]), t.text_secondary);
            ui.add_space(10.0);
            ui.label(RichText::new(tr("It asks permission to:")).font(semibold(11.0)).color(t.text));
            let mut asks = vec![if e.access == "write" { tr("read and edit the document") } else { tr("read the document") }.to_string()];
            asks.push(if e.commands.is_empty() {
                tr("call any command its access allows").to_string()
            } else {
                trf("call only: {commands}", &[("commands", &e.commands.join(", "))])
            });
            if e.widget {
                asks.push(tr("put a widget on the canvas").to_string());
            }
            // shortcut: a directory entry doesn't say whether the manifest asks for `saveFile` (a new
            // field would break the entries' postcard wire format), so every API 4 plugin says it may;
            // carry the permission in the entry once the directory protocol negotiates new fields.
            if e.api >= 4 {
                asks.push(tr("offer files to save if it asks to (you choose where each one goes)").to_string());
            }
            // shortcut: the same holds for `permissions.libraries` (API 8, write access only): every
            // such plugin says it may enable the libraries it comes with.
            if e.api >= 8 && e.access == "write" {
                asks.push(tr("enable libraries that come with it in your files, if it asks to").to_string());
            }
            for a in asks {
                ui.add(egui::Label::new(RichText::new(format!("•  {a}")).font(regular(11.0)).color(t.text)).wrap());
            }
            // The hosts it reads from the web, approved as an imported plugin's are.
            if !e.hosts.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(tr("It asks permission to read from the web:")).font(semibold(11.0)).color(t.text));
                for host in &e.hosts {
                    ui.add(egui::Label::new(RichText::new(format!("•  https://{host}")).font(regular(11.0)).color(t.text)).wrap());
                }
            }
            // The team libraries it may enable, approved the same way.
            if !e.team_libraries.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(tr("It asks permission to enable team libraries from:")).font(semibold(11.0)).color(t.text));
                for lib in &e.team_libraries {
                    ui.add(egui::Label::new(RichText::new(format!("•  {}", team_library_text(lib))).font(regular(11.0)).color(t.text)).wrap());
                }
                if update && let Some(have) = app.session.prefs.plugins.iter().find(|p| p.manifest.id == e.id)
                    && team_libraries_change(&have.manifest, &e)
                {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(RichText::new(tr("This version enables other team libraries than the one installed.")).font(semibold(11.0)).color(t.text))
                            .wrap(),
                    );
                }
            }
            ui.add_space(8.0);
            if !e.hosts.is_empty() {
                widgets::label(
                    ui,
                    tr(
                        "FigCraft makes each request for it, without your cookies or sign-ins, and follows no redirects. What it reads can reach your document. Install only plugins you trust.",
                    ),
                    t.text_secondary,
                );
            }
            if !e.team_libraries.is_empty() {
                widgets::label(
                    ui,
                    tr("FigCraft connects to these servers for it, and the libraries' components, styles and variables can reach your document. Install only plugins you trust."),
                    t.text_secondary,
                );
            }
            if e.hosts.is_empty() && e.team_libraries.is_empty() {
                widgets::label(ui, tr("Plugins run in FigCraft's sandbox, without files, network or clock. Install only plugins you trust."), t.text_secondary);
            }
            ui.add_space(4.0);
            widgets::label(ui, &trf("SHA-256: {sha}…", &[("sha", &e.sha256.get(..16).unwrap_or_default())]), t.text_secondary);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if installing {
                    widgets::label(ui, tr("Installing…"), t.text_secondary);
                } else {
                    install = widgets::button(ui, if update { tr("Update") } else { tr("Install") }, true, true).clicked();
                }
                cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
            });
        });
    });
    if !open || cancel {
        app.cancel_background(INSTALL);
        app.ui.plugins_manage.confirm = None;
    }
    if install {
        // The window stays open (Installing…) until the download is in; an error leaves it open.
        let params = json!({
            "id": e.id,
            "version": e.version,
            "sha256": e.sha256,
            "hosts": e.hosts,
            "teamLibraries": e.team_libraries,
            "server": server,
            "confirm": true,
        });
        app.ui.plugins_manage.updating = app.ui.plugins_manage.confirm_update.then(|| e.id.clone());
        app.run_background(
            ctx,
            INSTALL,
            params,
            Box::new(move |app, _, v| {
                app.ui.plugins_manage.confirm = None;
                app.ui.plugins_manage.updating = None;
                let name = v["name"].as_str().unwrap_or(tr("the plugin")).to_string();
                let args: &[(&str, &dyn std::fmt::Display)] = &[("name", &name)];
                app.toast(if update { trf("Updated {name}", args) } else { trf("Installed {name}", args) });
            }),
        );
    }
}

/// "1.0 · can edit · development: <path>" under a plugin's name.
fn summary(p: &InstalledPlugin) -> String {
    let m = &p.manifest;
    let access = match m.permissions.access {
        Access::Read => tr("reads the document"),
        Access::Write => tr("can edit the document"),
    };
    let mut parts: Vec<String> = Vec::new();
    if !m.version.is_empty() {
        parts.push(m.version.clone());
    }
    parts.push(access.to_string());
    if m.permissions.save_file {
        parts.push(tr("can save files").to_string());
    }
    if !m.permissions.libraries.is_empty() {
        parts.push(trf("can enable its libraries: {libraries}", &[("libraries", &m.permissions.libraries.join(", "))]));
    }
    if let Some(net) = &m.permissions.network {
        let hosts = net.allowed_domains.join(", ");
        parts.push(if net.sends() {
            trf("sends to and reads from the web ({methods}): {hosts}", &[("methods", &net.methods.join(", ")), ("hosts", &hosts)])
        } else {
            trf("reads from the web: {hosts}", &[("hosts", &hosts)])
        });
    }
    if !m.permissions.team_libraries.is_empty() {
        let shown: Vec<String> = m.permissions.team_libraries.iter().map(|l| figcraft_engine::library_server::shown_path(l)).collect();
        parts.push(trf("can enable team libraries: {libraries}", &[("libraries", &shown.join(", "))]));
    }
    parts.push(match (&p.source, &p.path) {
        (Some(server), _) => trf("from {server}", &[("server", server)]),
        (None, Some(path)) => trf("development: {path}", &[("path", path)]),
        (None, None) => tr("this session only").into(),
    });
    parts.join(" · ")
}

/// Draw a plugin command's parameter form: close it when the plugin or command disappeared,
/// edit values and colour picks, run `plugin.run` on Run, and close on Cancel.
fn form_window(app: &mut FigApp, ctx: &Context) {
    let Some(mut form) = app.ui.plugin_form.clone() else { return };
    let Some((name, api, command)) = app
        .session
        .prefs
        .plugins
        .iter()
        .find(|p| p.manifest.id == form.id)
        .and_then(|p| Some((p.manifest.name.clone(), p.manifest.api, p.manifest.command(Some(&form.command))?.clone())))
    else {
        app.ui.plugin_form = None;
        return;
    };
    let t = Tokens::get(ctx);
    let mut open = true;
    let mut submit = false;
    let mut cancel = false;
    let mut pick = None;
    let label = command.label.trim_end_matches(['…', '.']).trim();
    let title = if label.contains(name.as_str()) { label.to_string() } else { format!("{name}: {label}") };
    window(&title, ctx).id(Id::unique("plugin_form")).open(&mut open).show(ctx, |ui| {
        ui.set_width(320.0);
        for used in controls(ui, &format!("{}/{}", form.id, form.command), &command.params, &form.values, api, &t, FIELD_W) {
            match used {
                Used::Set(name, v) => {
                    form.values.insert(name, v);
                }
                Used::Pick(control) => pick = Some(control),
            }
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            submit = widgets::button(ui, tr("Run"), true, true).clicked();
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    app.ui.plugin_form = (open && !submit && !cancel).then_some(form.clone());
    if let Some(control) = pick {
        app.open_picker(PickerTarget::PluginField { plugin: form.id.clone(), control, pending: None }, None);
    }
    if submit {
        run(app, "plugin.run", json!({"id": form.id, "command": form.command, "params": form.values}));
    }
}

/// Parameters or panel controls in two columns (label, field `field_w` wide); buttons in a row share
/// one line, the first button filled; with plugin API `api` 10 a named image is pressed like a
/// button. Returns what the user did to which control.
fn controls(ui: &mut Ui, salt: &str, params: &[Param], values: &Map<String, Value>, api: u32, t: &Tokens, field_w: f32) -> Vec<Used> {
    // A tap can commit a field and press a button in one frame. Apply the field change before
    // delivering the button event, regardless of the controls' visual order.
    let mut used = Vec::new();
    let mut button_hits = Vec::new();
    let mut first_button = true;
    egui::Grid::new(("plugin_controls", salt)).num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        for row in params.chunk_by(|a, b| a.kind == ParamKind::Button && b.kind == ParamKind::Button) {
            let Some(p) = row.first() else { continue };
            // Checkboxes and buttons carry their own label; a list's sits by its first item.
            let caption = if matches!(p.kind, ParamKind::Boolean | ParamKind::Button | ParamKind::Note | ParamKind::Image) { "" } else { p.title() };
            // Unwrapped: the column is as wide as its widest caption ("Palette" wrapped otherwise).
            let caption = egui::Label::new(RichText::new(caption).font(regular(11.0)).color(t.text_secondary)).extend();
            if p.kind == ParamKind::List {
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| ui.add(caption));
            } else {
                ui.add(caption);
            }
            let hit = match p.kind {
                ParamKind::Note => {
                    ui.vertical(|ui| {
                        ui.set_max_width(field_w);
                        ui.add(egui::Label::new(RichText::new(&p.label).font(regular(11.0)).color(t.text)).wrap());
                    });
                    None
                }
                ParamKind::Image => {
                    if image(ui, p, p.is_pressable(api), t, field_w) {
                        button_hits.push(Used::Set(p.name.clone(), Value::Null));
                    }
                    None
                }
                ParamKind::Button => {
                    let button = ui
                        .horizontal(|ui| {
                            let pressed = row.iter().filter(|b| widgets::button(ui, b.title(), std::mem::take(&mut first_button), true).clicked());
                            pressed.last().map(|b| Used::Set(b.name.clone(), Value::Null))
                        })
                        .inner;
                    button_hits.extend(button);
                    None
                }
                _ => {
                    let current = values.get(&p.name).cloned().unwrap_or_else(|| p.default_value());
                    field(ui, Id::unique(("plugin_control", salt, &p.name)), p, &current, field_w)
                }
            };
            used.extend(hit);
            ui.end_row();
        }
    });
    used.extend(button_hits);
    used
}

/// Panel images decoded lately, by their `data` (None: it couldn't be shown); the oldest go past
/// [`IMAGE_CACHE`], so a plugin that keeps changing its pictures doesn't keep every texture.
type ImageCache = Vec<(Id, Option<egui::TextureHandle>)>;
const IMAGE_CACHE: usize = 32;

/// A panel's picture, at most as wide as a field and [`IMAGE_MAX_H`] tall (never scaled up), named
/// for screen readers by its label; its label (or "Image") as text when it can't be shown. A
/// `pressable` one is a button (a click, or Enter or Space with the keyboard on it, which Tab
/// reaches): whether it was pressed.
fn image(ui: &mut Ui, p: &Param, pressable: bool, t: &Tokens, field_w: f32) -> bool {
    let (cache, key) = (Id::unique("plugin_images"), Id::unique(&p.data));
    let cached = ui.data(|d| d.get_temp::<ImageCache>(cache).and_then(|c| c.into_iter().find(|(k, _)| *k == key)));
    let tex = match cached {
        Some((_, tex)) => tex,
        None => {
            let tex = decode_image(ui.ctx(), &p.data);
            ui.data_mut(|d| {
                let c = d.get_temp_mut_or_default::<ImageCache>(cache);
                c.push((key, tex.clone()));
                let over = c.len().saturating_sub(IMAGE_CACHE);
                c.drain(..over);
            });
            tex
        }
    };
    let sense = if pressable { egui::Sense::click() } else { egui::Sense::hover() };
    let resp = match tex {
        Some(tex) => {
            let size = tex.size_vec2();
            let size = size * (field_w / size.x).min(IMAGE_MAX_H / size.y).min(1.0);
            ui.add(egui::Image::new(&tex).fit_to_exact_size(size).sense(sense))
        }
        None => {
            let text: &str = if p.label.is_empty() { tr("Image") } else { &p.label };
            let color = if pressable { t.text } else { t.text_secondary };
            let resp = ui.add(egui::Label::new(RichText::new(text).font(regular(11.0)).color(color)).sense(sense));
            if !pressable {
                return false;
            }
            resp
        }
    };
    if !pressable {
        crate::a11y::image(&resp, &p.label);
        return false;
    }
    crate::a11y::named_button(&resp, p.title());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand(1.0), egui::CornerRadius::same(3), egui::Stroke::new(2.0, t.focus), egui::StrokeKind::Outside);
    }
    resp.clicked()
}

/// A panel image's texture: its base64 decoded, then the picture (at most [`IMAGE_MAX_SIDE`]
/// pixels on a side, checked before it is decoded), scaled to twice the field's width.
fn decode_image(ctx: &Context, data: &str) -> Option<egui::TextureHandle> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    let (w, h) = figcraft_render::images::dimensions(&bytes)?;
    if w > IMAGE_MAX_SIDE || h > IMAGE_MAX_SIDE {
        return None;
    }
    let pic = figcraft_format::thumbnail::decode_thumbnail(&bytes, (FIELD_W * 2.0) as u32)?;
    let image = egui::ColorImage::from_rgba_unmultiplied([pic.width as usize, pic.height as usize], &pic.rgba);
    Some(ctx.load_texture("plugin-panel-image", image, egui::TextureOptions::LINEAR))
}

/// One parameter's field, named for screen readers: its new value when it changed.
fn field(ui: &mut Ui, id: Id, p: &Param, current: &Value, field_w: f32) -> Option<Used> {
    let name = p.title();
    let v = match p.kind {
        ParamKind::Text => widgets::text_field_named(ui, id, current.as_str().unwrap_or_default(), field_w, name).map(Value::String),
        ParamKind::Number => match widgets::number_field(ui, id, Lead::Named(name), current.as_f64(), "", field_w, 1.0)? {
            FieldEdit::Set(v) | FieldEdit::Scrub(v, true) => p.coerce(&json!(v)).ok(),
            FieldEdit::Scrub(_, false) => None,
        },
        // A slider and its value: dragging shows the value live and calls the plugin back once,
        // when let go (each call is an undo step).
        ParamKind::Slider => {
            let (min, max) = (p.min.unwrap_or(0.0), p.max.unwrap_or(1.0));
            let live = id.with("live");
            let shown = ui.data(|d| d.get_temp::<f64>(live)).or(current.as_f64());
            let (slid, typed) = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let slid = widgets::slider(ui, id.with("slider"), min..=max, None, shown, field_w - SLIDER_VALUE_W - 6.0, name);
                    (slid, widgets::number_field(ui, id, Lead::Named(name), shown, "", SLIDER_VALUE_W, (max - min) / 100.0))
                })
                .inner;
            let done = match (slid, typed) {
                (Some((Some(v), false)), _) => {
                    ui.data_mut(|d| d.insert_temp(live, v));
                    None
                }
                (Some((v, true)), _) => Some(v.map_or_else(|| p.default_value(), |v| json!(v))),
                (_, Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true))) => Some(json!(v)),
                _ => None,
            };
            if done.is_some() {
                ui.data_mut(|d| d.remove::<f64>(live));
            }
            done.and_then(|v| p.coerce(&v).ok())
        }
        ParamKind::Boolean => {
            let on = current.as_bool().unwrap_or(false);
            widgets::checkbox(ui, on, name).then_some(Value::Bool(!on))
        }
        ParamKind::Select => {
            let value = current.as_str().unwrap_or_default();
            let resp = widgets::dropdown(ui, value, field_w, None);
            crate::a11y::combo(&resp, name, value, crate::a11y::menu_open(&resp));
            let mut picked = None;
            crate::right::menu_popup(&resp).show(|ui| {
                for o in &p.options {
                    if crate::right::menu_item(ui, o, "") {
                        picked = Some(Value::String(o.clone()));
                        ui.close();
                    }
                }
            });
            picked
        }
        ParamKind::List => {
            let value = current.as_str();
            ui.vertical(|ui| {
                p.options
                    .iter()
                    .filter(|o| widgets::radio(ui, value == Some(o.as_str()), o) && value != Some(o.as_str()))
                    .last()
                    .map(|o| Value::String(o.clone()))
            })
            .inner
        }
        // A swatch that opens the colour picker, and the hex.
        ParamKind::Color => {
            let hex = current.as_str().unwrap_or_default();
            let (picked, typed) = ui
                .horizontal(|ui| {
                    let color = figcraft_color::Color::from_hex(hex).unwrap_or(figcraft_color::Color::BLACK);
                    let label = format!("{name} {}", tr("Color"));
                    let picked = widgets::swatch_named(ui, &figcraft_color::Paint::solid(color), widgets::FIELD_H, &label).clicked();
                    (picked, widgets::text_field_named(ui, id, hex, field_w - widgets::FIELD_H - 8.0, name).and_then(|s| p.coerce(&json!(s)).ok()))
                })
                .inner;
            if picked {
                return Some(Used::Pick(p.name.clone()));
            }
            typed
        }
        ParamKind::Button | ParamKind::Note | ParamKind::Image => None,
    };
    v.map(|v| Used::Set(p.name.clone(), v))
}
