//! Plugins: WebAssembly modules that act on the document through the same commands as the menus,
//! CLI and MCP server, inside the sandbox of `figcraft-plugin`. This module is the policy: which
//! commands a plugin may call (its manifest's permissions, and never files, other documents, the
//! undo history, dialogs or plugins), one undo step per run or panel callback, the panels plugins
//! keep open, their settings and the installed-plugin list kept in the preferences. Widgets (plugin
//! layers on the canvas) are in [`crate::widgets`], installing from a server's plugin directory in
//! [`crate::plugin_directory`]. See `docs/plugins.md`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use figcraft_plugin::{Instance, Limits, PluginError, RunOutput, UiChange};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::cmd::{CommandSpec, find_command};
use crate::params::{get, num, string};
use crate::{EngineError, Result, Session, bad, spec};

use figcraft_plugin::{CONSOLE_LINES, bounded_text};

pub use figcraft_plugin::{Access, MANIFEST_FILE, Manifest, Panel, Param, ParamKind, Placement};

/// What one plugin may keep in its settings (keys and JSON values, in bytes), and its longest key.
const MAX_SETTINGS_BYTES: usize = 64 * 1024;
const MAX_SETTING_KEY: usize = 128;

/// An installed plugin (in the preferences).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub manifest: Manifest,
    /// Its manifest file; `None` when it was imported without one (its module then lives in this
    /// session only and isn't saved with the preferences).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The plugin directory it was installed from (`ws://host:port/`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Saves only the plugins imported from a manifest file (the others can't be loaded again).
pub(crate) fn persisted<S: Serializer>(list: &[InstalledPlugin], s: S) -> std::result::Result<S::Ok, S::Error> {
    s.collect_seq(list.iter().filter(|p| p.path.is_some()))
}

/// One entry in the session's plugin console, in insertion order.
#[derive(Debug, Serialize)]
pub struct ConsoleLine {
    #[serde(skip)]
    pub sequence: u64,
    pub time: String,
    pub plugin: String,
    pub error: bool,
    pub message: String,
}

/// Per-session plugin state.
#[derive(Debug, Default)]
pub struct Runtime {
    pub console: VecDeque<ConsoleLine>,
    sequence: u64,
    /// How many times the console was cleared ([`Runtime::console_revision`]).
    clears: u64,
    /// Modules of plugins imported without a manifest file, by plugin id.
    pub(crate) modules: HashMap<String, Arc<Vec<u8>>>,
    /// The last run (plugin id, command id, params): "Run last plugin".
    pub last: Option<(String, String, Value)>,
    /// The open plugin panels, one per plugin, in the order they opened.
    pub panels: Vec<OpenPanel>,
    /// Editor state at the start of an automatic callback, kept through outer command validation.
    delivering: Option<PanelContext>,
    /// A widget panel's change callback is running: it must stay in the widget's file, and the
    /// branch commands whose effects a rolled-back group can't undo are refused.
    pinned: bool,
    /// A read-only callback for a history or remote change is running: it must stay in its tab
    /// too, since its group can't undo what a visit to another tab leaves (the recent files, the
    /// other tab's view).
    observing: bool,
    /// Panels opened this session: each one's [`OpenPanel::serial`].
    opened: u64,
    /// The panels the last command's result reports (a batch's: its steps'), kept beside the
    /// result rather than in it, so settling can tell which of them closed ([`settle_reported`]).
    pub(crate) reported: Option<Reported>,
    /// Serials of the panels [`Runtime::prune_panels`] closed since the outermost command began.
    pub(crate) pruned: Vec<u64>,
    /// Where plugins installed from a directory are kept (the app sets a folder of the user's;
    /// without one, such plugins last for the session only).
    pub install_dir: Option<std::path::PathBuf>,
    /// The plugin directory listed last (Plugins ▸ Manage plugins ▸ Browse shows it).
    pub directory: Option<crate::plugin_directory::Listing>,
    /// Newer versions of installed plugins that the last update check found in the directories
    /// they came from (`plugin.directory.updates`; Manage plugins offers them).
    pub updates: Vec<crate::plugin_directory::Update>,
    /// The installed plugins or their settings changed since the app last saved the preferences
    /// (it saves them at once, so a crash keeps them).
    pub unsaved: bool,
    /// Plugins installed or replaced this session: what was drawn from a plugin's files (its icon)
    /// is drawn again when it changes.
    pub installs: u64,
    /// Which install of each plugin is the current one: `installs` when it was last installed or
    /// replaced (none: it was installed when the session started). A widget timer belongs to the
    /// install that asked for it and never calls back another one.
    pub(crate) generations: HashMap<String, u64>,
    /// Widget timers waiting to fire (API 13), in every open file.
    pub(crate) timers: Vec<crate::widgets::PendingTimer>,
    /// Where the installation's plugin rater id is kept across the app's windows (the desktop app
    /// sets it; see [`crate::plugin_directory::RaterStore`]).
    pub rater_store: crate::plugin_directory::SharedRater,
}

impl Runtime {
    fn record(&mut self, plugin: &str, error: bool, message: &str) {
        self.push(ConsoleLine {
            sequence: 0,
            time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            plugin: bounded_text(plugin, 256),
            error,
            message: bounded_text(message, figcraft_plugin::CONSOLE_MESSAGE_BYTES),
        });
    }

    fn push(&mut self, mut line: ConsoleLine) {
        if self.console.len() == CONSOLE_LINES {
            self.console.pop_front();
        }
        self.sequence += 1;
        line.sequence = self.sequence;
        self.console.push_back(line);
    }

    /// Changes whenever a line is added or the console is cleared: a UI showing it redraws then.
    pub fn console_revision(&self) -> u64 {
        self.sequence + self.clears
    }

    /// Take `other`'s console lines (a scratch session's, in order) as this console's newest.
    pub(crate) fn adopt_console(&mut self, other: &mut Runtime) {
        for line in std::mem::take(&mut other.console) {
            self.push(line);
        }
    }

    /// Close API 16 panels whose opening tab, or the widget in it that opened them, is gone, once
    /// a command or group has settled.
    pub(crate) fn prune_panels(&mut self, docs: &[crate::DocState]) {
        let is_open = |uid| docs.iter().any(|d| d.uid == uid);
        let pruned = &mut self.pruned;
        self.panels.retain_mut(|p| {
            p.read_only_files.retain(|uid| is_open(*uid));
            let keep = p.opening_file.is_none_or(|uid| {
                let tab = docs.iter().find(|d| d.uid == uid);
                tab.is_some_and(|d| p.widget.is_none_or(|w| d.document_itself().node(w).is_some()))
            });
            if !keep {
                pruned.push(p.serial);
            }
            keep
        });
    }

    /// Forget that change callbacks switched to tab `left`: the user navigated away from it.
    /// Navigation between other tabs (another window's, say) keeps what it hid.
    pub fn expire_switches(&mut self, left: u64) {
        for p in &mut self.panels {
            if p.switched_to.as_ref().is_some_and(|to| to.file == left) {
                p.switched_to = None;
            }
        }
    }

    /// The running callback that may not leave its tab, if one is running: what to call it in a refusal.
    fn kept_in_tab(&self) -> Option<&'static str> {
        if self.pinned {
            Some("a widget's change callback")
        } else if self.observing {
            Some("a history or remote change notification")
        } else {
            None
        }
    }

    /// Plugin `id`'s open panel.
    pub fn panel(&self, id: &str) -> Option<&OpenPanel> {
        self.panels.iter().find(|o| o.manifest.id == id)
    }
}

/// A plugin's open panel: the running module (its memory lasts from one callback to the next),
/// the panel it showed and the values entered.
#[derive(Debug)]
pub struct OpenPanel {
    pub manifest: Manifest,
    /// The command that opened it, its parameters and its undo step's name.
    pub command: String,
    params: Value,
    label: String,
    pub panel: Panel,
    pub values: Map<String, Value>,
    instance: Instance,
    /// The file whose window owns this API 16 panel.
    pub opening_file: Option<u64>,
    observed: Option<PanelContext>,
    /// The tab a change callback switched to, as it was then: seen too, so a switch made by a
    /// callback wakes no panel that had caught up with the tab it left.
    switched_to: Option<PanelContext>,
    /// Files with a history or remote change pending, including tabs the panel hasn't seen yet.
    pub(crate) read_only_files: HashSet<u64>,
    /// The panel has changed editor state from an automatic callback.
    edited_on_change: bool,
    /// API 5: the widget whose callback opened the panel; its callbacks can redraw it.
    pub widget: Option<figcraft_doc::NodeId>,
    /// Which panel this is: a plugin's next panel (it opens one again) has another.
    pub(crate) serial: u64,
}

/// State last seen by an API 16 panel. The weak reference identifies the copy-on-write
/// document across edits and undo without keeping old documents alive.
#[derive(Clone, Debug)]
struct PanelContext {
    file: u64,
    page: figcraft_doc::NodeId,
    selection: Vec<figcraft_doc::NodeId>,
    doc: std::sync::Weak<figcraft_doc::Document>,
}

impl PanelContext {
    fn new(ds: &crate::DocState) -> Self {
        Self { file: ds.uid, page: ds.page, selection: ds.selection.clone(), doc: Arc::downgrade(&ds.doc) }
    }

    fn same_as(&self, other: &Self) -> bool {
        self.file == other.file && self.page == other.page && self.doc.ptr_eq(&other.doc) && self.selection == other.selection
    }

    fn changes(&self, ds: &crate::DocState) -> impl Iterator<Item = &'static str> {
        let switched = self.file != ds.uid;
        [
            (switched || self.selection != ds.selection, "selection"),
            (switched || self.page != ds.page, "page"),
            (switched || self.doc.as_ptr() != Arc::as_ptr(&ds.doc), "document"),
        ]
        .into_iter()
        .filter_map(|(changed, kind)| changed.then_some(kind))
    }
}

pub(crate) fn defer_panel_events(ds: &crate::DocState) -> bool {
    ds.interaction.is_some() || ds.preview.is_some() || ds.text_preview.is_some()
}

/// Panels with editor changes waiting. A gesture's intermediate states settle together.
pub fn pending_panel_events(s: &Session) -> Vec<String> {
    s.plugins.panels.iter().filter(|p| p.has_pending_event(s)).map(|p| p.manifest.id.clone()).collect()
}

/// Show `panel` as plugin `m`'s one open panel (replacing any it has), keeping `instance` loaded
/// for its callbacks. `opener` is the command that opened it, its parameters and its undo step's name;
/// `widget` the file and id of the widget that opened it.
pub(crate) fn open_panel(
    s: &mut Session,
    m: &Manifest,
    opener: (&str, Value, String),
    panel: Panel,
    instance: Instance,
    widget: Option<(u64, figcraft_doc::NodeId)>,
) {
    let (command, params, label) = opener;
    let values = panel.values(&Map::new());
    close_panel(s, &m.id);
    // A widget's panel belongs to the widget's file, even if its callback switched tabs first.
    let file = match widget {
        Some((file, _)) => s.docs.iter().find(|d| d.uid == file),
        None => s.ds().ok(),
    };
    let observed = file.filter(|_| m.api >= 16).map(PanelContext::new);
    let widget = widget.map(|(_, w)| w);
    s.plugins.panels.push(OpenPanel {
        manifest: m.clone(),
        command: command.into(),
        params,
        label,
        panel,
        values,
        instance,
        opening_file: observed.as_ref().map(|seen| seen.file),
        observed,
        switched_to: None,
        read_only_files: HashSet::new(),
        edited_on_change: false,
        widget,
        serial: {
            s.plugins.opened += 1;
            s.plugins.opened
        },
    });
}

impl OpenPanel {
    pub fn has_pending_event(&self, s: &Session) -> bool {
        s.ds().is_ok_and(|ds| self.has_pending_event_in(ds))
    }

    /// Whether open file `ds` has changes waiting for this panel, active or not.
    pub fn has_pending_event_in(&self, ds: &crate::DocState) -> bool {
        !defer_panel_events(ds) && self.changes(ds).next().is_some()
    }

    /// Whether the panel can be used while open file `uid` is active: an API 16 widget's panel
    /// only in the widget's own file.
    pub fn shows_in(&self, uid: u64) -> bool {
        self.widget.is_none() || self.opening_file.is_none_or(|opening| opening == uid)
    }

    fn observes_file(&self, uid: u64) -> bool {
        // A widget's node id is local to its file.
        self.opening_file.is_some_and(|opening| self.widget.is_none() || opening == uid)
    }

    fn changes(&self, ds: &crate::DocState) -> impl Iterator<Item = &'static str> {
        let arrived = self.switched_to.as_ref().is_some_and(|to| to.changes(ds).next().is_none());
        self.observed.iter().filter(move |_| !arrived && self.observes_file(ds.uid)).flat_map(move |seen| seen.changes(ds))
    }

    fn observe_restored(&mut self, ds: &crate::DocState) {
        if self.changes(ds).next().is_some() {
            self.read_only_files.insert(ds.uid);
        } else {
            self.read_only_files.remove(&ds.uid);
        }
    }

    /// The panel's title: its own, else the plugin's name.
    pub fn title(&self) -> &str {
        if self.panel.title.is_empty() { &self.manifest.name } else { &self.panel.title }
    }

    fn describe(&self) -> Value {
        let p = &self.panel;
        json!({"plugin": self.manifest.id, "command": self.command, "title": self.title(), "placement": p.placement, "controls": p.controls, "values": self.values})
    }
}

/// Command prefixes no plugin may call, whatever its permissions: files and the app (plugins get
/// no file system), other documents, version history, the undo history, plugins themselves and
/// nested batches (a run already is one undo step), widgets (only a click calls one back).
const DENIED: &[&str] = &[
    "widget.",
    "file.",
    "doc.",
    "version.",
    "app.",
    "pref.",
    "help.",
    "plugin.",
    "plugins.",
    "libraries.",
    "library.add",
    // Contacts the servers a file names, and remembers them as yours (#1097): only the team
    // libraries a manifest names ([`team_checks`]).
    "library.check",
    // Uploads the open document to a server.
    "library.publishToServer",
    "edit.undo",
    "edit.redo",
    "edit.repeat",
    "command.batch",
    // Runs other commands inside (duplicate, edit, export), past this policy, like a batch.
    "data.fill",
    // Network sessions, online files and their recovery copies on disk.
    "collab.",
    // Opens files in new windows.
    "window.",
    "view.theme",
];
/// Read-only exceptions to [`DENIED`].
const ALLOWED: &[&str] = &["doc.list", "version.list"];

/// Whether `command` with `params` would bring another tab to the front: going to a main in a
/// library file, or returning to an instance in another file.
fn leaves_tab(s: &Session, command: &str, params: &Value) -> bool {
    let Ok(ds) = s.ds() else { return false };
    match command {
        "component.goToMain" => crate::params::targets(s, params).first().is_some_and(|&id| {
            let main = crate::components::owning_instance(&ds.doc, id).and_then(|i| match ds.doc.node(i).map(|n| &n.kind) {
                Some(figcraft_doc::NodeKind::Instance { component, .. }) => Some(*component),
                _ => None,
            });
            main.is_some_and(|c| crate::library::library_source(&ds.doc, c).is_some())
        }),
        "component.returnToInstance" => s.return_to_instance_target().is_some_and(|tab| tab != ds.uid),
        _ => false,
    }
}

/// Commands that change a file's branches.
const BRANCH_EDITS: [&str; 4] = ["branch.create", "branch.updateFromMain", "branch.merge", "branch.archive"];

/// Why a plugin may not call `command` with `params` (before running it), if it may not. A plugin
/// with `permissions.libraries` or `permissions.teamLibraries` may call `library.add`, whose `path`
/// [`library_to_add`] checks; one with `permissions.teamLibraries` may call `library.check`, whose
/// libraries [`team_checks`] limits.
fn refusal(m: &Manifest, command: &str, params: &Value) -> Option<String> {
    let p = &m.permissions;
    let library_permission = match command {
        "library.add" => !(p.libraries.is_empty() && p.team_libraries.is_empty()),
        "library.check" => !p.team_libraries.is_empty(),
        _ => false,
    };
    if DENIED.iter().any(|p| command.starts_with(p)) && !ALLOWED.contains(&command) && !library_permission {
        return Some(format!("`{command}` isn't available to plugins"));
    }
    // A preview runs its inner command, which the plugin's permissions and the denied list must cover too.
    // An inner command that can't be previewed (a nested preview) is refused by the preview itself,
    // before it runs: descending into its parameters first would only rescan them.
    if command == "text.preview"
        && let Some(inner) = get(params, "command").and_then(Value::as_str)
        && crate::textpreview::PREVIEWABLE.contains(&inner)
        && let Some(why) = refusal(m, inner, get(params, "params").unwrap_or(&Value::Null))
    {
        return Some(why);
    }
    // A widget's own data is FigCraft's to write, so no plugin can forge or retarget a widget.
    if writes_widget_data(params, 0) {
        return Some(format!("plugins can't write `{}…` layer data", crate::widgets::DATA_PREFIX));
    }
    if command == "image.place" && get(params, "path").is_some() {
        return Some("plugins can't read files: pass the image as `data`".into());
    }
    if command == "text.loadFont" && get(params, "path").is_some() {
        return Some("plugins can't read files: pass the font as `data`".into());
    }
    // `path` here is a file on disk (elsewhere it is a vector path or an action's place).
    if matches!(command, "variable.export" | "codeConnect.export" | "component.playground" | "motion.export") && get(params, "path").is_some() {
        return Some("plugins can't write files: leave out `path` to get the result back".into());
    }
    if command == "codeConnect.import" && get(params, "path").is_some() {
        return Some("plugins can't read files: pass the connections as `json`".into());
    }
    // Variables JSON may be given as a path: only objects and JSON text for plugins.
    if command == "variable.import" && get(params, "variables").and_then(Value::as_str).is_some_and(|t| !t.trim_start().starts_with('{')) {
        return Some("plugins can't read files: pass the variables JSON itself".into());
    }
    if command == "inspect.code" && string(params, "language").is_some_and(|l| crate::codegen::CodeLang::from_id(&l).is_none()) {
        return Some("plugins cannot invoke another code generator".into());
    }
    // A saved version is the file's history, which plugins can't read (`version.` is denied).
    if command == "version.list" && get(params, "layer").is_some() {
        return Some("plugins cannot inspect layer history".into());
    }
    if command == "dev.compare" && get(params, "version").is_some_and(|v| !v.is_null()) {
        return Some("plugins can't read saved versions: leave out `version`".into());
    }
    if !m.permissions.allows(command) && !library_permission {
        return Some(format!("`{command}` isn't in the commands {} asked permission for", m.name));
    }
    if m.permissions.access == Access::Read && find_command(command).is_some_and(|c| c.history) {
        return Some(format!("`{command}` edits the document, and {} may only read it", m.name));
    }
    // Branches live beside the document (not in its undo history or its `Arc`), so the write
    // checks below don't see them change.
    if m.permissions.access == Access::Read && BRANCH_EDITS.contains(&command) {
        return Some(format!("`{command}` changes the file's branches, and {} may only read it", m.name));
    }
    None
}

/// What a plugin's `library.add` enables.
enum Adding {
    /// One of the library files it ships ([`shipped_library`]): the parameters naming that file,
    /// and whether it is in the app's own install folder.
    Shipped(Value, bool),
    /// A team library, by a share link its manifest's `permissions.teamLibraries` admits.
    Team(Value),
}

/// `library.add`'s parameters for a plugin: a team library's share link, kept as it is, or else
/// one of the library files it ships.
fn library_to_add(s: &mut Session, m: &Manifest, params: &Value) -> std::result::Result<Adding, String> {
    let path = string(params, "path").unwrap_or_default();
    if !crate::library_server::is_server_link(&path) {
        return shipped_library(s, m, path.trim()).map(|(params, own)| Adding::Shipped(params, own));
    }
    if let Some(why) = crate::plugin_team::refusal(m, &path) {
        return Err(why);
    }
    // Sessions that reach no server say why, before anything is asked (automation roots; the
    // browser build without a server, or the CLI, have no network link).
    if let Some(why) = crate::file_access::network_refused() {
        return Err(why);
    }
    if s.live.link().is_none() {
        return Err(crate::live::NO_TEAM_LIBRARIES.into());
    }
    Ok(Adding::Team(json!({"path": path.trim()})))
}

/// The share links a plugin's `library.check {library?}` checks: the enabled team library it names,
/// refused unless [`crate::plugin_team::refusal`] admits it as one `m` could enable, or else every
/// enabled team library it admits (none is an empty check).
fn team_checks(s: &Session, m: &Manifest, params: &Value) -> std::result::Result<Vec<String>, String> {
    // As `execute` would: a misspelt `library` mustn't become a check of every library.
    crate::cmd::refuse_unknown_params("library.check", params).map_err(|e| e.to_string())?;
    let mut links = crate::cmd::library::check_targets(s.doc().map_err(|e| e.to_string())?, params).map_err(|e| e.to_string())?;
    if string(params, "library").is_some() {
        if let Some(why) = links.first().and_then(|l| crate::plugin_team::refusal(m, l)) {
            return Err(why);
        }
    } else {
        links.retain(|l| crate::plugin_team::refusal(m, l).is_none());
    }
    Ok(links)
}

/// A shipped library for `library.add`: `name` must name one of the libraries its manifest
/// declares, and becomes that file in the plugin's own `assets` folder (never any other file, nor
/// one a link there points at). Also whether the file is in the app's own install folder, which is
/// read past automation roots as the plugin's module is.
fn shipped_library(s: &Session, m: &Manifest, name: &str) -> std::result::Result<(Value, bool), String> {
    if !m.permissions.libraries.iter().any(|l| l == name) {
        return Err(format!("`{name}` isn't one of the libraries {} asked permission to enable (`permissions.libraries`)", m.name));
    }
    let (file, own) = own_asset(s, m, name)?;
    Ok((json!({"path": file.to_string_lossy()}), own))
}

/// File `name` in the `assets` folder of installed plugin `m` (never one a link there points at),
/// and whether it is in the app's own install folder.
fn own_asset(s: &Session, m: &Manifest, name: &str) -> std::result::Result<(std::path::PathBuf, bool), String> {
    let installed = s.prefs.plugins.iter().find(|p| p.manifest.id == m.id);
    let Some((p, folder)) = installed.and_then(|p| Some((p, std::path::Path::new(p.path.as_deref()?).parent()?))) else {
        return Err(format!("{} was imported without its folder, so it has no assets", m.name));
    };
    let assets = folder.join(crate::plugin_directory::ASSETS);
    let file = assets.join(name);
    let own = app_installed(s.plugins.install_dir.as_deref(), p, &file);
    let linked = |path: &std::path::Path| crate::file_access::link_metadata(path).is_ok_and(|m| m.is_symlink());
    if as_app(own, || linked(&assets) || linked(&file)) {
        return Err(format!("`{name}` is a link: {} can only use files in its own folder", m.name));
    }
    Ok((file, own))
}

/// A plugin's icon, ready to draw.
pub enum PluginIcon {
    /// An SVG, imported alone into a document of its own: the document and its layer.
    Vector(Box<figcraft_doc::Document>, figcraft_doc::NodeId),
    /// A PNG file's bytes.
    Picture(Vec<u8>),
}

/// The icon of installed plugin `id` (its manifest's `icon`), or `None` when it has none or it
/// can't be read (missing, a link, too large, not a picture).
pub fn icon(s: &Session, id: &str) -> Option<PluginIcon> {
    let m = &s.prefs.plugins.iter().find(|p| p.manifest.id == id)?.manifest;
    let name = m.icon.as_deref()?;
    let (file, own) = own_asset(s, m, name).ok()?;
    let bytes = as_app(own, || crate::file_access::read_capped(&file, figcraft_plugin::bundle::MAX_ICON_BYTES as u64)).ok()?;
    if !name.to_ascii_lowercase().ends_with(".svg") {
        return Some(PluginIcon::Picture(bytes));
    }
    let mut doc = figcraft_doc::Document::new(&m.name);
    let page = doc.current_page?;
    let layer = figcraft_svg::import_svg(&mut doc, &bytes, page, 0.0, 0.0, &m.name).ok()?;
    Some(PluginIcon::Vector(Box::new(doc), layer))
}

/// Whether `file` of plugin `p` lies in the app's own install folder (a plugin installed from a
/// directory), not among the files automation roots confine.
fn app_installed(install_dir: Option<&std::path::Path>, p: &InstalledPlugin, file: &std::path::Path) -> bool {
    p.source.is_some() && install_dir.is_some_and(|d| crate::file_access::within_app_folder(file, d))
}

/// Run `f` past automation roots when `own` (the app's own files), else confined as usual.
fn as_app<R>(own: bool, f: impl FnOnce() -> R) -> R {
    if own { crate::file_access::app_owned(f) } else { f() }
}

/// Whether `params` set layer data (`pluginData`, anywhere in them) under a widget's own keys.
fn writes_widget_data(params: &Value, depth: usize) -> bool {
    let own = |data: &Value| data.as_object().is_some_and(|m| m.keys().any(|k| k.starts_with(crate::widgets::DATA_PREFIX)));
    // serde_json refuses nesting past 128, so nothing deeper can reach here.
    depth < 128
        && match params {
            Value::Object(m) => m.iter().any(|(k, v)| (k == "pluginData" && own(v)) || writes_widget_data(v, depth + 1)),
            Value::Array(a) => a.iter().any(|v| writes_widget_data(v, depth + 1)),
            _ => false,
        }
}

/// `params` of a document plugin data command, aimed at plugin `m`'s own data: a plugin can't name
/// another's.
fn own_data(m: &Manifest, mut params: Value) -> std::result::Result<Value, String> {
    let Some(p) = params.as_object_mut() else { return Err("params must be an object".into()) };
    if p.get("plugin").is_some_and(|id| !id.is_null() && id.as_str() != Some(m.id.as_str())) {
        return Err(format!("{} can only reach its own document data: leave out `plugin`", m.name));
    }
    p.insert("plugin".into(), json!(m.id));
    Ok(params)
}

/// The sandbox's view of the session: commands go through [`refusal`] and run as nested groups,
/// so a refused one leaves nothing behind.
struct EngineHost<'s> {
    s: &'s mut Session,
    manifest: &'s Manifest,
    /// Files offered for saving in this call.
    saves: u32,
    /// Web requests made in this call.
    requests: u32,
}

/// Longest file name a plugin may suggest, in characters.
const MAX_SAVE_NAME: usize = 128;
/// Longest MIME type a plugin may name, in bytes.
const MAX_SAVE_MIME: usize = 100;
/// Largest file a plugin may offer for saving, in bytes (the sandbox's message limit).
const MAX_SAVE_BYTES: usize = 16 * 1024 * 1024;
/// Files a plugin may offer per call.
const MAX_SAVES: u32 = 1;
/// Web requests a plugin may make per call.
// shortcut: each request waits (the app too, 10 s at most each); run them in the background if
// plugins need more or slower ones.
const MAX_REQUESTS: u32 = 8;

/// A file name a plugin suggested, cleaned up: a bare name without folders, drive letters, `..` or
/// characters no file system takes. `None` when nothing usable is left.
pub(crate) fn sanitize_save_name(name: &str) -> Option<String> {
    let name = name.trim();
    let bad = name.is_empty()
        || name.chars().count() > MAX_SAVE_NAME
        || name == "."
        || name.contains("..")
        || name.chars().any(|c| c.is_control() || crate::cmd::file::FORBIDDEN_FILE_NAME_CHARS.contains(c));
    if bad { None } else { Some(name.to_string()) }
}

/// `mime` when it looks like `type/subtype` in ASCII, else the generic binary type.
fn sanitize_mime(mime: &str) -> String {
    let mime = mime.trim();
    let token = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'));
    match mime.split_once('/') {
        Some((a, b)) if mime.len() <= MAX_SAVE_MIME && token(a) && token(b) => mime.to_ascii_lowercase(),
        _ => "application/octet-stream".into(),
    }
}

impl figcraft_plugin::Host for EngineHost<'_> {
    fn call(&mut self, command: &str, params: &str) -> std::result::Result<String, String> {
        let params: Value = serde_json::from_str(params).map_err(|e| format!("params for `{command}` aren't JSON: {e}"))?;
        if let Some(why) = refusal(self.manifest, command, &params) {
            return Err(why);
        }
        if self.s.plugins.pinned && BRANCH_EDITS.contains(&command) {
            return Err(format!("`{command}` changes the file's branches, which a widget's change callback can't do"));
        }
        let kept_in_tab = self.s.plugins.kept_in_tab();
        if let Some(callback) = kept_in_tab {
            // Even a switch there and back would let a widget's callback edit another file.
            if command == "branch.open" {
                return Err(format!("`branch.open` switches tabs, which {callback} can't do"));
            }
            // Before it opens, fits or lists anything in the other file.
            if leaves_tab(self.s, command, &params) {
                return Err(format!("`{command}` would switch tabs here, which {callback} can't do"));
            }
        }
        // An image (up to 256 MB) whose reply couldn't fit is refused before it is loaded or encoded.
        if command == "image.data" {
            let key = crate::cmd::image::data_key(self.s, &params).map_err(|e| e.to_string())?;
            // A key the file doesn't hold is the command's to refuse.
            if let Some(image) = self.s.doc().ok().and_then(|d| d.images.get(&key)) {
                let len = usize::try_from(image.byte_len()).unwrap_or(usize::MAX);
                // The reply without its data (with a longest format name: "webp" and "tiff" are
                // both 4 bytes), then the data's base64, which JSON never escapes.
                let shell = crate::cmd::image::data_reply(&key, "webp", image, len, String::new()).to_string().len();
                let max = Limits::default().max_message;
                if shell.saturating_add(len.div_ceil(3).saturating_mul(4)) > max {
                    return Err(format!("the image is {len} bytes, too large for a reply of at most {max} bytes once encoded"));
                }
            }
        }
        let (params, own, team) = match command {
            "library.add" => match library_to_add(self.s, self.manifest, &params)? {
                Adding::Shipped(params, own) => (params, own, false),
                Adding::Team(params) => (params, false, true),
            },
            crate::plugin_store::READ | crate::plugin_store::WRITE => (own_data(self.manifest, params)?, false, false),
            _ => (params, false, false),
        };
        let checks = if command == "library.check" { Some(team_checks(self.s, self.manifest, &params)?) } else { None };
        let read_only = self.manifest.permissions.access == Access::Read;
        let ui_before = self.s.ui_requests.len();
        let r = as_app(own, || {
            self.s.grouped(command, |s| {
                let doc = s.ds()?.doc.clone();
                let tab = s.ds()?.uid;
                let v = match &checks {
                    Some(links) => crate::cmd::library::check_links(s, links, true)?,
                    None => s.execute(command, &params)?,
                };
                let opened_ui = s.ui_requests.len() > ui_before;
                s.ui_requests.truncate(ui_before);
                if opened_ui {
                    return Err(EngineError::Disabled(command.into(), "it opens a dialog or panel, which plugins can't".into()));
                }
                // Not even for a visit (to a library's main, say): it could edit the file there.
                if let Some(callback) = kept_in_tab
                    && s.ds()?.uid != tab
                {
                    return Err(EngineError::Disabled(command.into(), format!("it switches tabs, which {callback} can't do")));
                }
                if read_only && !Arc::ptr_eq(&doc, &s.ds()?.doc) {
                    return Err(EngineError::Disabled(command.into(), "it changed the document, and this plugin may only read it".into()));
                }
                Ok(v)
            })
        });
        r.map(|mut v| {
            // A plugin gets the open files' and libraries' names, not where they are on disk or
            // the share links (with their tokens) that reach them (#1117).
            if command == "library.add"
                && let Some(lib) = v.as_object_mut()
            {
                lib.remove("path");
            }
            if matches!(command, "doc.list" | "library.list" | "library.updates") {
                // `doc.list` is a list; `library.list` keeps its list under `libraries`, and
                // `library.updates` its failures under `errors`.
                let list = match command {
                    "library.list" => v.get_mut("libraries"),
                    "library.updates" => v.get_mut("errors"),
                    _ => Some(&mut v),
                };
                for e in list.and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
                    e.remove("path");
                    // A failure's text may quote the path, a token or another form of it: the
                    // plugin gets a fixed message.
                    if let Some(err) = e.get_mut("error").filter(|v| v.is_string()) {
                        *err = json!("the library could not be read");
                    }
                }
            }
            v.to_string()
        })
        // A failure's text may quote the file's path in the plugin's folder: a fixed message instead.
        .map_err(|e| {
            // A server's reason may quote the link and its token.
            if team {
                "the team library could not be enabled: its server can't be reached, or the link holds no published library".into()
            } else if command == "library.add" {
                "the library could not be enabled: it is missing or isn't a published library".into()
            } else {
                e.to_string()
            }
        })
    }

    fn selection(&mut self) -> String {
        json!(self.s.selection()).to_string()
    }

    fn notify(&mut self, message: &str) {
        self.s.message = Some(message.to_string());
    }

    fn log(&mut self, line: &str) {
        log::info!("plugin {}: {line}", self.manifest.id);
        self.s.plugins.record(&self.manifest.name, false, line);
    }

    fn error(&mut self, message: &str) {
        self.s.plugins.record(&self.manifest.name, true, message);
    }

    fn setting(&mut self, key: &str) -> Option<String> {
        Some(self.s.prefs.plugin_settings.get(&self.manifest.id)?.get(key)?.to_string())
    }

    fn set_setting(&mut self, key: &str, value: Option<&str>) -> std::result::Result<(), String> {
        let (all, id) = (&mut self.s.prefs.plugin_settings, &self.manifest.id);
        let Some(text) = value else {
            if let Some(mine) = all.get_mut(id)
                && mine.remove(key).is_some()
            {
                if mine.is_empty() {
                    all.remove(id);
                }
                self.s.plugins.unsaved = true;
            }
            return Ok(());
        };
        if key.is_empty() || key.chars().count() > MAX_SETTING_KEY || key.chars().any(char::is_control) {
            return Err(format!("a setting's key must be 1–{MAX_SETTING_KEY} characters without control characters"));
        }
        let too_big = || format!("a plugin's settings are limited to {} KB", MAX_SETTINGS_BYTES / 1024);
        if key.len() + text.len() > MAX_SETTINGS_BYTES {
            return Err(too_big());
        }
        let v: Value = serde_json::from_str(text).map_err(|e| format!("a setting must be JSON: {e}"))?;
        let others: usize =
            all.get(id).map_or(0, |mine| mine.iter().filter(|(k, _)| k.as_str() != key).map(|(k, v)| k.len() + v.to_string().len()).sum());
        if others + key.len() + v.to_string().len() > MAX_SETTINGS_BYTES {
            return Err(too_big());
        }
        if all.entry(id.clone()).or_default().insert(key.to_string(), v.clone()).as_ref() != Some(&v) {
            self.s.plugins.unsaved = true;
        }
        Ok(())
    }

    fn save_file(&mut self, name: &str, mime: &str, data: &[u8]) -> std::result::Result<(), String> {
        if !self.manifest.permissions.save_file {
            return Err(format!("{} didn't ask permission to save files (`permissions.saveFile`)", self.manifest.name));
        }
        let name = sanitize_save_name(name).ok_or_else(|| {
            format!("not a usable file name: use a plain name of 1–{MAX_SAVE_NAME} characters without folders or `/ \\ : .. < > \" | ? *`")
        })?;
        if data.len() > MAX_SAVE_BYTES {
            return Err(format!("a file to save is limited to {} MB", MAX_SAVE_BYTES / (1024 * 1024)));
        }
        if self.saves >= MAX_SAVES {
            return Err("a plugin can offer one file per run".into());
        }
        self.saves += 1;
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(data);
        // The app asks the user where it goes; programmatic callers drop the request.
        self.s.request_ui("dialog.pluginSave", json!({"plugin": self.manifest.id, "name": name, "mime": sanitize_mime(mime), "data": data}));
        Ok(())
    }

    fn http(&mut self, request: &str) -> std::result::Result<String, String> {
        let m = self.manifest;
        let Some(net) = &m.permissions.network else {
            return Err(format!("{} didn't ask permission to reach the network (`permissions.network`)", m.name));
        };
        let req: Value = serde_json::from_str(request).map_err(|e| format!("a request must be JSON: {e}"))?;
        let url = string(&req, "url").ok_or("a request needs a `url`")?;
        let method = string(&req, "method").unwrap_or_else(|| "GET".into()).to_ascii_uppercase();
        // Headers and a body of its own from API 12; an older plugin's requests stay as they were.
        let (headers, body) = if m.api >= 12 { request_payload(&req)? } else { Default::default() };
        if let Some(why) = net.refusal(&method, &url, &headers, &body) {
            return Err(why);
        }
        if self.requests >= MAX_REQUESTS {
            return Err(format!("a plugin can make {MAX_REQUESTS} web requests per run"));
        }
        self.requests += 1;
        let r = match self.s.net(crate::live::NetRequest::Http { url: url.clone(), method, headers, body }) {
            Ok((crate::live::NetReply::Http(r), _)) => r?,
            Ok(_) => return Err("the request got another answer".into()),
            Err(e) => return Err(e.to_string()),
        };
        let mut out = json!({"status": r.status, "url": url, "contentType": r.content_type});
        if !r.location.is_empty() {
            out["location"] = json!(r.location);
        }
        match String::from_utf8(r.body) {
            Ok(text) => out["body"] = json!(text),
            Err(e) => {
                use base64::Engine as _;
                out["bodyBase64"] = json!(base64::engine::general_purpose::STANDARD.encode(e.as_bytes()));
            }
        }
        Ok(out.to_string())
    }
}

/// A web request's headers: (name, value).
type Headers = Vec<(String, String)>;

/// A plugin request's own `headers` (`{name: text}`) and its `body` (text) or `bodyBase64`, as
/// given; [`figcraft_plugin::Network::refusal`] checks them.
fn request_payload(req: &Value) -> std::result::Result<(Headers, Vec<u8>), String> {
    let headers = match req.get("headers") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(h)) => h
            .iter()
            .map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())).ok_or_else(|| format!("the `{k}` header must be text")))
            .collect::<std::result::Result<_, _>>()?,
        Some(_) => return Err("a request's `headers` must be an object of texts".into()),
    };
    use base64::Engine as _;
    let body = match (req.get("body"), req.get("bodyBase64")) {
        (Some(_), Some(_)) => return Err("a request has `body` or `bodyBase64`, not both".into()),
        (Some(Value::String(text)), None) => text.clone().into_bytes(),
        (None, Some(Value::String(b64))) => base64::engine::general_purpose::STANDARD.decode(b64).map_err(|_| "`bodyBase64` isn't base64")?,
        (None, None) => Vec::new(),
        _ => return Err("a request's `body` must be text (`bodyBase64` for bytes)".into()),
    };
    Ok((headers, body))
}

/// The installed plugin `id`.
pub(crate) fn installed<'a>(s: &'a Session, cmd: &str, id: &str) -> Result<&'a InstalledPlugin> {
    s.prefs.plugins.iter().find(|p| p.manifest.id == id).ok_or_else(|| bad(cmd, format!("no plugin `{id}` is installed")))
}

/// Recheck persisted manifests before loading a module. Preferences can be edited by hand.
pub(crate) fn validated_install(s: &Session, cmd: &str, id: &str) -> Result<InstalledPlugin> {
    let mut p = installed(s, cmd, id)?.clone();
    p.manifest = Manifest::from_value(&json!(p.manifest)).map_err(|e| bad(cmd, e))?;
    Ok(p)
}

/// Read a file of at most `max` bytes.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_file(path: &std::path::Path, max: usize) -> Result<Vec<u8>> {
    crate::file_access::read_capped(path, max as u64)
}

/// The manifest at `path` (the file, or the folder holding `figcraft-plugin.json`), its absolute
/// path and its module.
#[cfg(not(target_arch = "wasm32"))]
fn load_from_disk(cmd: &str, path: &str) -> Result<(Manifest, String, Vec<u8>)> {
    let mut file = std::path::PathBuf::from(crate::library::absolute_path(path.trim()));
    if crate::file_access::is_dir(&file) {
        file.push(MANIFEST_FILE);
    }
    let text = read_file(&file, figcraft_plugin::manifest::MAX_MANIFEST_BYTES)?;
    let text = String::from_utf8(text).map_err(|_| bad(cmd, "the manifest isn't UTF-8 text"))?;
    let manifest = Manifest::parse(&text).map_err(|e| bad(cmd, e))?;
    let wasm = module_file(&file, &manifest)?;
    Ok((manifest, file.to_string_lossy().into_owned(), wasm))
}

#[cfg(target_arch = "wasm32")]
fn load_from_disk(cmd: &str, _path: &str) -> Result<(Manifest, String, Vec<u8>)> {
    Err(bad(cmd, "there are no files in the browser: pass `manifest` and `wasm` (base64)"))
}

/// The module a manifest at `manifest_file` names.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn module_file(manifest_file: &std::path::Path, m: &Manifest) -> Result<Vec<u8>> {
    let dir = manifest_file.parent().unwrap_or(std::path::Path::new("."));
    read_file(&dir.join(&m.main), Limits::default().module_bytes)
}

/// The module of an installed plugin: from the session, else read again from disk (so a rebuilt
/// development plugin runs its new code).
pub(crate) fn module_of(s: &Session, p: &InstalledPlugin) -> Result<Arc<Vec<u8>>> {
    load_module(s.plugins.modules.get(&p.manifest.id).cloned(), s.plugins.install_dir.as_deref(), p)
}

/// Load from a snapshot of the install, including when a generator runs on a worker.
pub(crate) fn load_module(memory: Option<Arc<Vec<u8>>>, install_dir: Option<&std::path::Path>, p: &InstalledPlugin) -> Result<Arc<Vec<u8>>> {
    if let Some(m) = memory {
        return Ok(m);
    }
    let Some(path) = &p.path else {
        return Err(EngineError::Other(format!("{} was imported without a manifest file: import it again", p.manifest.name)));
    };
    module_from_disk(install_dir, p, path)
}

#[cfg(not(target_arch = "wasm32"))]
fn module_from_disk(install_dir: Option<&std::path::Path>, p: &InstalledPlugin, path: &str) -> Result<Arc<Vec<u8>>> {
    let file = std::path::Path::new(path);
    as_app(app_installed(install_dir, p, file), || module_file(file, &p.manifest).map(Arc::new))
}

#[cfg(target_arch = "wasm32")]
fn module_from_disk(_: Option<&std::path::Path>, _: &InstalledPlugin, path: &str) -> Result<Arc<Vec<u8>>> {
    Err(EngineError::Other(format!("{path}: there are no files in the browser")))
}

/// The sandbox limits for a run, with `fuel` lowering the instruction budget.
pub(crate) fn limits(fuel: Option<f64>) -> Limits {
    let mut limits = Limits::default();
    if let Some(f) = fuel.filter(|f| f.is_finite()) {
        limits.fuel = (f.max(1000.0) as u64).min(limits.fuel);
    }
    limits
}

pub(crate) fn plugin_error(s: &mut Session, name: &str, e: PluginError) -> EngineError {
    s.plugins.record(name, true, &e.to_string());
    plugin_failure(name, e)
}

/// Plugin `name`'s failure `e` as an engine error, for a job that runs away from the session and
/// so has no console to record it in.
pub(crate) fn plugin_failure(name: &str, e: PluginError) -> EngineError {
    EngineError::Other(format!("{name}: {e}"))
}

/// Record `e`, the engine refusing what plugin `name` handed back after it returned, in the console.
pub(crate) fn output_error(s: &mut Session, name: &str, e: EngineError) -> EngineError {
    s.plugins.record(name, true, &e.to_string());
    e
}

/// A plugin as `plugin.list` reports it.
fn describe(s: &Session, p: &InstalledPlugin) -> Value {
    let mut v = serde_json::to_value(&p.manifest).unwrap_or_else(|_| json!({"id": p.manifest.id}));
    v["path"] = json!(p.path);
    v["source"] = json!(p.source);
    v["loaded"] = json!(p.path.is_some() || s.plugins.modules.contains_key(&p.manifest.id));
    v
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let plugins: Vec<Value> = s.prefs.plugins.iter().map(|p| describe(s, p)).collect();
    let last = s.plugins.last.as_ref().map(|(id, command, _)| json!({"id": id, "command": command}));
    Ok(json!({"plugins": plugins, "last": last}))
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plugin.import";
    let (manifest, path, wasm) = match (string(p, "path"), get(p, "manifest")) {
        (Some(path), _) => {
            let (m, path, wasm) = load_from_disk(cmd, &path)?;
            (m, Some(path), wasm)
        }
        (None, Some(m)) => {
            let m = match m {
                Value::String(text) => Manifest::parse(text),
                other => Manifest::from_value(other),
            }
            .map_err(|e| bad(cmd, e))?;
            use base64::Engine as _;
            let b64 = string(p, "wasm").ok_or_else(|| bad(cmd, "pass the module as `wasm` (base64) with `manifest`"))?;
            if b64.len() > Limits::default().module_bytes / 3 * 4 + 4 {
                return Err(bad(cmd, "the module is too large"));
            }
            let wasm = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| bad(cmd, format!("`wasm`: {e}")))?;
            (m, None, wasm)
        }
        (None, None) => return Err(bad(cmd, "pass `path` (a figcraft-plugin.json or its folder), or `manifest` and `wasm`")),
    };
    figcraft_plugin::check_module(&wasm, &Limits::default()).map_err(|e| plugin_error(s, &manifest.name, e))?;
    crate::plugin_team::check_manifest(&manifest).map_err(|e| bad(cmd, format!("manifest: {e}")))?;
    let mut out = describe(s, &InstalledPlugin { manifest: manifest.clone(), path: path.clone(), source: None });
    if let Some(shown) = approval(&manifest) {
        out["approval"] = shown;
    }
    if get(p, "check") == Some(&Value::Bool(true)) {
        out["loaded"] = json!(false);
        out["imported"] = json!(false);
        return Ok(out);
    }
    if let Some(asked) = approval(&manifest) {
        // `true`, or what was shown: a manifest changed since then asks again.
        let confirmed = match get(p, "confirm") {
            Some(Value::Bool(true)) => true,
            Some(shown @ Value::Object(_)) => &asked == shown,
            _ => false,
        };
        if !confirmed {
            return Err(bad(cmd, format!("{} asks to {}: check that (`check: true`) and pass `confirm: true`", manifest.name, asks(&manifest))));
        }
    }
    out["replaced"] = json!(register(s, InstalledPlugin { manifest, path, source: None }, wasm));
    out["loaded"] = json!(true);
    Ok(out)
}

/// What the user approves before plugin `m` is installed, as `plugin.import` takes it back in
/// `confirm`: its `permissions.network` when that is all, else `{network?, teamLibraries}` (links
/// as they are shown, without their tokens). `None` when it needs no approval.
pub fn approval(m: &Manifest) -> Option<Value> {
    let p = &m.permissions;
    match (&p.network, p.team_libraries.is_empty()) {
        (None, true) => None,
        (Some(net), true) => serde_json::to_value(net).ok(),
        (net, false) => {
            let teams: Vec<String> = p.team_libraries.iter().map(|l| crate::library_server::shown_path(l)).collect();
            let mut v = json!({"teamLibraries": teams});
            if let Some(net) = net {
                v["network"] = serde_json::to_value(net).ok()?;
            }
            Some(v)
        }
    }
}

/// What plugin `m` asks to reach, for a refusal: "reach hosts (methods)", "enable team libraries …".
fn asks(m: &Manifest) -> String {
    let p = &m.permissions;
    let mut parts = Vec::new();
    if let Some(net) = &p.network {
        parts.push(format!("reach {} ({})", net.allowed_domains.join(", "), net.methods.join(", ")));
    }
    if !p.team_libraries.is_empty() {
        let shown: Vec<String> = p.team_libraries.iter().map(|l| crate::library_server::shown_path(l)).collect();
        parts.push(format!("enable team libraries from {}", shown.join(", ")));
    }
    parts.join(" and ")
}

/// Install `entry` (its module `wasm` is kept in the session when it has no manifest file),
/// replacing a plugin with the same id (whose panel closes); whether one was replaced.
pub(crate) fn register(s: &mut Session, entry: InstalledPlugin, wasm: Vec<u8>) -> bool {
    let id = entry.manifest.id.clone();
    if entry.path.is_none() {
        s.plugins.modules.insert(id.clone(), Arc::new(wasm));
    } else {
        s.plugins.modules.remove(&id);
    }
    close_panel(s, &id);
    crate::widgets::drop_timers(s, &id);
    s.plugins.unsaved = true;
    s.plugins.installs += 1;
    s.plugins.generations.insert(id.clone(), s.plugins.installs);
    let list = &mut s.prefs.plugins;
    match list.iter_mut().find(|x| x.manifest.id == id) {
        Some(slot) => {
            *slot = entry;
            s.prefs.plugin_settings.remove(&id);
            true
        }
        None => {
            list.push(entry);
            false
        }
    }
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plugin.remove";
    let id = string(p, "id").ok_or_else(|| bad(cmd, "`id` required"))?;
    let p = installed(s, cmd, &id)?.clone();
    crate::plugin_directory::delete_installed(s, &p);
    s.prefs.plugins.retain(|x| x.manifest.id != id);
    s.prefs.plugin_settings.remove(&id);
    s.plugins.unsaved = true;
    s.plugins.modules.remove(&id);
    close_panel(s, &id);
    crate::widgets::drop_timers(s, &id);
    if s.plugins.last.as_ref().is_some_and(|(last, ..)| *last == id) {
        s.plugins.last = None;
    }
    Ok(json!({"removed": id}))
}

/// Run plugin `id`'s `command` with `params` as one undo step.
pub fn run(s: &mut Session, id: &str, command: Option<&str>, params: &Value, fuel: Option<f64>) -> Result<Value> {
    let cmd = "plugin.run";
    let p = validated_install(s, cmd, id)?;
    let m = &p.manifest;
    let c = m.command(command).ok_or_else(|| bad(cmd, format!("{} has no command `{}`", m.name, command.unwrap_or_default())))?;
    let params = c.resolve_params(params).map_err(|e| bad(cmd, e))?;
    let wasm = module_of(s, &p)?;
    let limits = limits(fuel);
    // The API the plugin was written for: a v1 plugin gets the input it always got.
    let input = with_clock(m.api, json!({"api": m.api, "command": c.id, "params": params, "selection": s.selection()})).to_string();
    s.plugins.last = Some((m.id.clone(), c.id.clone(), params.clone()));
    let label = if m.commands.len() > 1 { format!("{}: {}", m.name, c.label.trim_end_matches(['…', '.'])) } else { m.name.clone() };
    let mut instance = Instance::new(&wasm, &limits).map_err(|e| plugin_error(s, &m.name, e))?;
    let mut out = call_plugin(s, m, &label, &mut instance, &input).map_err(|(e, _)| e)?;
    match out.ui.take() {
        Some(UiChange::Show(panel)) => open_panel(s, m, (&c.id, params, label), panel, instance, None),
        Some(UiChange::Close) => close_panel(s, &m.id),
        None => {}
    }
    Ok(report(s, &m.id, &c.id, out))
}

/// From plugin API 7 the input carries the time of the call, which the sandbox has no clock to read:
/// `nowMs` (Unix milliseconds, UTC) and `utcOffsetMin` (minutes east of UTC in the user's zone then).
pub(crate) fn with_clock(api: u32, mut input: Value) -> Value {
    if api >= 7
        && let Some(o) = input.as_object_mut()
    {
        let now = chrono::Local::now();
        o.insert("nowMs".into(), json!(now.timestamp_millis()));
        o.insert("utcOffsetMin".into(), json!(now.offset().local_minus_utc() / 60));
    }
    input
}

/// Call the plugin with `input` as one undo step (none when it changed nothing), rolled back when
/// it fails. On failure, also whether the module is still fit for more calls: it returned an
/// error itself rather than trapping or running out of fuel or memory.
pub(crate) fn call_plugin(
    s: &mut Session,
    m: &Manifest,
    label: &str,
    instance: &mut Instance,
    input: &str,
) -> std::result::Result<RunOutput, (EngineError, bool)> {
    let mut usable = false;
    let ui_before = s.ui_requests.len();
    let r = s
        .grouped(label, |s| {
            let mut host = EngineHost { s, manifest: m, saves: 0, requests: 0 };
            instance.call(input, &mut host).map_err(|e| {
                usable = matches!(e, PluginError::Failed(_));
                plugin_error(s, &m.name, e)
            })
        })
        .map_err(|e| (e, usable));
    // A failed run opens no dialog (a file it offered to save is dropped with it).
    if r.is_err() {
        s.ui_requests.truncate(ui_before);
    }
    r
}

/// What `plugin.run` and `plugin.event` return.
fn report(s: &mut Session, id: &str, command: &str, mut out: RunOutput) -> Value {
    // Only a widget's callback can be called back later.
    if !out.timers.is_empty() {
        out.logs.push("widget_timer: ignored, only a widget's callback can ask for a timer".into());
    }
    let output = serde_json::from_str::<Value>(&out.output).unwrap_or(Value::String(out.output));
    let open = s.plugins.panel(id);
    let panel = open.map(OpenPanel::describe);
    s.plugins.reported = open.map(|p| Reported::Panel(p.serial));
    json!({"plugin": id, "command": command, "output": output, "logs": out.logs, "calls": out.calls, "fuel": out.fuel, "panel": panel})
}

/// Which panels a command's result reports, by [`OpenPanel::serial`]: a plugin callback's one
/// panel, or a batch's steps' (`None`: a step that reports none).
#[derive(Clone, Debug, PartialEq)]
pub enum Reported {
    Panel(u64),
    /// `command.batch`: one per step.
    Steps(Vec<Option<Reported>>),
    /// `command.batch` with `onError: "continue"`: one per step, whose outcome holds the result.
    Outcomes(Vec<Option<Reported>>),
}

/// In `out`, a result that reports the panels `reported`: each panel stays as it was then,
/// unless settling closed that very panel (one of `closed`: say its widget is gone), which then
/// reports as `null`.
pub(crate) fn settle_reported(out: &mut Value, reported: &Reported, closed: &[u64]) {
    match reported {
        Reported::Panel(serial) => {
            if closed.contains(serial)
                && let Some(panel) = out.get_mut("panel")
            {
                *panel = Value::Null;
            }
        }
        Reported::Steps(steps) | Reported::Outcomes(steps) => {
            let outcomes = matches!(reported, Reported::Outcomes(_));
            for (result, step) in out.as_array_mut().into_iter().flatten().zip(steps) {
                let result = if outcomes { result.get_mut("result") } else { Some(result) };
                if let (Some(result), Some(step)) = (result, step) {
                    settle_reported(result, step, closed);
                }
            }
        }
    }
}

/// Close plugin `id`'s panel, if it has one open.
pub(crate) fn close_panel(s: &mut Session, id: &str) {
    s.plugins.panels.retain(|o| o.manifest.id != id);
}

fn ui(s: &mut Session, p: &Value) -> Result<Value> {
    let open = match string(p, "id") {
        Some(id) => s.plugins.panel(&id),
        None => s.plugins.panels.last(),
    };
    Ok(open.map_or(Value::Null, OpenPanel::describe))
}

/// Deliver a panel control interaction or pending editor changes, with every field's value.
fn event(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plugin.event";
    let id = string(p, "id").ok_or_else(|| bad(cmd, "`id` required (the plugin whose panel is open)"))?;
    let at = s.plugins.panels.iter().position(|o| o.manifest.id == id).ok_or_else(|| bad(cmd, format!("`{id}` has no panel open")))?;
    let open = s.plugins.panels.get(at).ok_or_else(|| bad(cmd, "no panel is open"))?;
    if p.get("changes") == Some(&Value::Bool(true)) {
        if open.manifest.api < 16 {
            return Err(bad(cmd, "editor changes need plugin API 16"));
        }
        let ds = s.ds()?;
        let changes: Vec<_> = open.changes(ds).collect();
        if changes.is_empty() {
            return Ok(Value::Null);
        }
        s.plugins.delivering = Some(PanelContext::new(ds));
        let open = s.plugins.panels.remove(at);
        return panel_callback(s, at, open, json!({"changes": changes}));
    }
    let control = string(p, "control").ok_or_else(|| bad(cmd, "`control` required (a control's name)"))?;
    let c = open
        .panel
        .control(&control)
        .filter(|c| c.is_field() || c.is_pressable(open.manifest.api))
        .ok_or_else(|| bad(cmd, format!("the panel has no control `{control}`")))?;
    // A widget's id is local to its file: a branch's tab can hold a copy with the same one.
    if !open.shows_in(s.ds()?.uid) {
        return Err(bad(cmd, "the panel's widget is in another tab: go back to it first"));
    }
    let field = c.is_field();
    let value = if field { c.coerce(get(p, "value").unwrap_or(&Value::Null)).map_err(|e| bad(cmd, e))? } else { Value::Null };
    let mut open = s.plugins.panels.remove(at);
    if field {
        open.values.insert(control.clone(), value.clone());
    }
    panel_callback(s, at, open, json!({"control": control, "value": value}))
}

fn panel_callback(s: &mut Session, at: usize, mut open: OpenPanel, event: Value) -> Result<Value> {
    let id = open.manifest.id.clone();
    let command = open.command.clone();
    let input = with_clock(
        open.manifest.api,
        json!({"api": open.manifest.api, "command": open.command, "params": open.params, "selection": s.selection(), "event": event, "values": open.values}),
    );
    let automatic = event.get("changes").is_some();
    let observe_only = automatic && open.read_only_files.remove(&s.ds()?.uid);
    let mut manifest = std::borrow::Cow::Borrowed(&open.manifest);
    if observe_only && manifest.permissions.access != Access::Read {
        manifest.to_mut().permissions.access = Access::Read;
    }
    let invoke = |s: &mut Session| match open.widget {
        Some(w) => crate::widgets::panel_callback(s, &manifest, &open.label, &mut open.instance, input, w),
        None => call_plugin(s, &manifest, &open.label, &mut open.instance, &input.to_string()),
    };
    // A widget's redraw and timers apply to the active tab: a change callback may not leave the
    // widget's file first (its branch can hold a widget with the same id).
    let stays = automatic && open.widget.is_some();
    let called = if observe_only || stays {
        // Hold live sync and history until both host commands and any widget redraw have finished.
        let requests = s.ui_requests.len();
        let mut usable = true;
        let result = s.grouped(&open.label, |s| {
            let before = PanelContext::new(s.ds()?);
            // A widget timer would call back later with the installed manifest's permissions.
            let timers = s.plugins.timers.clone();
            let pinned = std::mem::replace(&mut s.plugins.pinned, stays);
            let observing = std::mem::replace(&mut s.plugins.observing, observe_only);
            let out = invoke(s);
            s.plugins.pinned = pinned;
            s.plugins.observing = observing;
            let out = out.map_err(|(error, keep)| {
                usable = keep;
                error
            })?;
            if observe_only && (before.changes(s.ds()?).next().is_some() || s.plugins.timers != timers) {
                return Err(bad("plugin.event", "history and remote change notifications are read-only"));
            }
            if s.ds()?.uid != before.file {
                return Err(bad("plugin.event", "a widget's change callback cannot switch tabs"));
            }
            Ok(out)
        });
        if result.is_err() {
            s.ui_requests.truncate(requests);
        }
        result.map_err(|error| (error, usable))
    } else {
        invoke(s)
    };
    let mut out = match called {
        Ok(out) => out,
        Err((e, usable)) => {
            // A plugin that returned an error keeps its panel; one that crashed loses it.
            if usable {
                keep(s, at, open);
            }
            return Err(e);
        }
    };
    match out.ui.take() {
        Some(UiChange::Show(panel)) => {
            open.values = panel.values(&open.values);
            open.panel = panel;
            keep(s, at, open);
        }
        Some(UiChange::Close) => {}
        None => keep(s, at, open),
    }
    Ok(report(s, &id, &command, out))
}

/// Consume the attempt after normalization or rollback. A handler that edits must not wake
/// another editing handler that already caught up. Panels still owed an event keep it.
pub(crate) fn settle_panel_event(s: &mut Session, id: &str) {
    let Some(before) = s.plugins.delivering.take() else { return };
    // Settle against the file the event was delivered for, even if the callback switched tabs.
    let Some(ds) = s.docs.iter().find(|d| d.uid == before.file).or_else(|| s.docs.get(s.active)) else { return };
    let edited = before.changes(ds).next().is_some();
    let switched = s.docs.get(s.active).filter(|d| d.uid != before.file).map(PanelContext::new);
    for panel in &mut s.plugins.panels {
        let caught_up = [&panel.observed, &panel.switched_to].into_iter().flatten().any(|seen| seen.same_as(&before));
        if panel.manifest.id == id {
            panel.edited_on_change |= edited;
            panel.observed = Some(PanelContext::new(ds));
            panel.switched_to = switched.clone();
        } else {
            if edited && panel.edited_on_change && caught_up {
                panel.observed = Some(PanelContext::new(ds));
            }
            if caught_up && switched.is_some() {
                panel.switched_to = switched.clone();
            }
        }
    }
}

/// Deliver the restored state to every observing panel with a read-only callback.
pub(crate) fn settle_panel_history(s: &mut Session) {
    let Some(ds) = s.docs.get(s.active) else { return };
    for panel in &mut s.plugins.panels {
        panel.observe_restored(ds);
    }
}

/// Preserve pending local changes across an equivalent server acknowledgement. Changed remote
/// content may refresh panels but cannot start a chain of edits between collaborators.
pub(crate) fn remote_panel_events(panels: &mut [OpenPanel], ds: &crate::DocState, old: &Arc<figcraft_doc::Document>) {
    let mut equal = None;
    for panel in panels.iter_mut().filter(|p| p.observes_file(ds.uid)) {
        if *equal.get_or_insert_with(|| old == &ds.doc) {
            for seen in [&mut panel.observed, &mut panel.switched_to].into_iter().flatten() {
                if seen.file == ds.uid && seen.doc.as_ptr() == Arc::as_ptr(old) {
                    seen.doc = Arc::downgrade(&ds.doc);
                }
            }
        } else {
            panel.observe_restored(ds);
        }
    }
}

/// Put a panel taken out for a callback back in its place among the open ones.
fn keep(s: &mut Session, at: usize, open: OpenPanel) {
    let at = at.min(s.plugins.panels.len());
    s.plugins.panels.insert(at, open);
}

fn close(s: &mut Session, p: &Value) -> Result<Value> {
    let id = string(p, "id").ok_or_else(|| bad("plugin.close", "`id` required"))?;
    let closed = s.plugins.panel(&id).is_some();
    close_panel(s, &id);
    Ok(json!({"closed": closed}))
}

fn run_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let id = string(p, "id").ok_or_else(|| bad("plugin.run", "`id` required (see plugin.list)"))?;
    let command = string(p, "command");
    run(s, &id, command.as_deref(), get(p, "params").unwrap_or(&Value::Null), num(p, "fuel"))
}

fn run_last(s: &mut Session, _p: &Value) -> Result<Value> {
    let Some((id, command, params)) = s.plugins.last.clone() else {
        return Err(EngineError::Disabled("plugins.runLast".into(), "no plugin has run yet".into()));
    };
    run(s, &id, Some(&command), &params, None)
}

fn manage(s: &mut Session, p: &Value) -> Result<Value> {
    s.request_ui("dialog.plugins", json!({}));
    list(s, p)
}

fn console(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({"lines": s.plugins.console}))
}

fn clear_console(s: &mut Session, _: &Value) -> Result<Value> {
    s.plugins.console.clear();
    s.plugins.clears += 1;
    Ok(Value::Null)
}

fn open_console(s: &mut Session, _: &Value) -> Result<Value> {
    s.request_ui("dialog.pluginConsole", Value::Null);
    Ok(Value::Null)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "plugin.list",
            "List plugins",
            "{} → {plugins: [{id, name, version, main, permissions, commands, icon, color, path, loaded}], last}",
            false,
            list
        ),
        spec!(
            "plugin.import",
            "Import plugin from manifest…",
            "{path (figcraft-plugin.json or its folder) | manifest (object or JSON text), wasm (base64), check? (true: only report what it asks for), confirm? (true, or the `approval` that `check: true` reported: required when it asks for network access or team libraries)} replaces a plugin with the same id",
            false,
            import
        ),
        spec!("plugin.remove", "Remove plugin", "{id}", false, remove),
        spec!(
            "plugin.run",
            "Run plugin",
            "{id, command? (default: the first), params? (the command's parameters), fuel? (lower instruction budget)} one undo step → {output, logs, calls, fuel, panel}",
            false,
            run_cmd
        ),
        spec!(
            "plugin.ui",
            "Plugin panel",
            "{id?} → plugin id's open panel (without id: the one opened last) {plugin, command, title, controls, values}, or null",
            false,
            ui
        ),
        spec!(
            "plugin.event",
            "Use plugin panel control",
            "{id, control?, value?, changes?} presses a control, sets a field or delivers pending editor changes (changes: true, API 16) as one undo step → like plugin.run",
            false,
            event
        ),
        spec!("plugin.close", "Close plugin panel", "{id} → {closed}", false, close),
        spec!("plugins.runLast", "Run last plugin", "{}", false, run_last),
        spec!("plugin.console", "Read plugin console", "{} → {lines: [{time, plugin, error, message}]}", false, console),
        spec!("plugin.console.clear", "Clear plugin console", "{}", false, clear_console),
        spec!("plugins.console", "Plugin console", "{}  opens the plugin console", false, open_console),
        spec!("plugins.manage", "Manage plugins…", "{}  opens the plugins window; returns the list like `plugin.list`", false, manage),
    ]
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use figcraft_plugin::Host;

    #[test]
    fn read_only_plugin_cannot_publish_to_server() {
        let m = Manifest::parse(r#"{"id":"x.y","name":"X","main":"plugin.wasm"}"#).unwrap();
        let r = refusal(&m, "library.publishToServer", &json!({}));
        assert!(r.is_some(), "library.publishToServer uploads the document and must be refused");
    }

    /// A network link that records the team libraries asked in the background and reaches none.
    struct Asked(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    impl crate::live::LiveLink for Asked {
        fn host(&mut self, _: u64, _: crate::live::HostOptions) -> std::result::Result<crate::live::SessionInfo, String> {
            Err("no".into())
        }
        fn join(&mut self, _: u64, _: &str, _: &str) -> std::result::Result<(), String> {
            Err("no".into())
        }
        fn leave(&mut self, _: u64) {}
        fn presence(&mut self, _: u64, _: &crate::live::Presence) {}
        fn send(&mut self, _: u64, _: figcraft_collab::message::ClientMsg) {}
        fn poll(&mut self) -> Vec<(u64, crate::live::Event)> {
            Vec::new()
        }
        fn library_background(&mut self, jobs: Vec<(String, figcraft_collab::message::LibraryReq)>) -> bool {
            let mut asked = self.0.lock().unwrap();
            for (link, req) in jobs {
                if matches!(req, figcraft_collab::message::LibraryReq::Fetch { .. }) {
                    asked.push(link);
                }
            }
            true
        }
    }

    /// A plugin checks only the enabled team libraries its `permissions.teamLibraries` names, and a
    /// read-only one may check them but not accept their updates.
    #[test]
    fn a_plugin_checks_only_the_team_libraries_it_names() {
        let mine = "figcraft://join?host=127.0.0.1:7878&file=f1&token=0123456789abcdef";
        let other = "figcraft://join?host=127.0.0.1:7878&file=f2&token=0123456789abcdef";
        let third = "figcraft://join?host=127.0.0.1:7878&file=f3&token=0123456789abcdef";
        let mut s = Session::new();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        s.live.install(Box::new(Asked(asked.clone())));
        for (id, path) in [("a", mine), ("b", other), ("c", third)] {
            let link = figcraft_doc::LibraryLink { id: id.into(), name: id.to_uppercase(), path: path.into(), ..Default::default() };
            s.doc_mut().unwrap().libraries_mut().enabled.push(link);
        }
        // The user checked this one before: a plugin's check still doesn't ask it.
        s.allow_library(third);
        let team = |entries: Value| {
            Manifest::from_value(&json!({"id": "x.y", "name": "X", "main": "plugin.wasm", "api": 11, "permissions": {"teamLibraries": entries}}))
                .unwrap()
        };
        let m = team(json!(["figcraft://join?host=127.0.0.1:7878&file=f1&team=1"]));
        let mut host = EngineHost { s: &mut s, manifest: &m, saves: 0, requests: 0 };
        let why = host.call("library.check", r#"{"library":"B"}"#).unwrap_err();
        assert!(why.contains("permissions.teamLibraries") && !why.contains("0123456789abcdef"), "{why}");
        // A misspelt `library` is refused, not read as "all of them".
        let why = host.call("library.check", r#"{"libary":"A"}"#).unwrap_err();
        assert!(why.contains("libary"), "{why}");
        assert!(!host.s.library_allowed(other) && !host.s.library_allowed(mine), "refused before anything is remembered");
        assert!(asked.lock().unwrap().is_empty(), "nothing was asked: {:?}", asked.lock().unwrap());
        for p in [r#"{"library":"A"}"#, "{}"] {
            let r: Value = serde_json::from_str(&host.call("library.check", p).unwrap()).unwrap();
            assert_eq!(r["checking"], 1, "{p}");
        }
        assert!(host.s.library_allowed(mine) && !host.s.library_allowed(other), "all of them means all it names");
        assert_eq!(*asked.lock().unwrap(), [mine, mine], "only its own library was asked, once per check");
        for edits in ["library.acceptUpdates", "library.add"] {
            assert!(host.call(edits, &json!({"path": mine}).to_string()).is_err_and(|why| why.contains("may only read")), "{edits}");
        }
        // Without team libraries of its own, checking stays closed.
        let none = team(json!([]));
        let mut host = EngineHost { s: &mut s, manifest: &none, saves: 0, requests: 0 };
        assert!(host.call("library.check", "{}").is_err_and(|why| why.contains("isn't available to plugins")));
    }

    #[test]
    fn read_only_plugin_cannot_change_branches() {
        let m = Manifest::parse(r#"{"id":"x.y","name":"X","main":"plugin.wasm"}"#).unwrap();
        for cmd in ["branch.archive", "branch.updateFromMain", "branch.merge", "branch.create"] {
            assert!(refusal(&m, cmd, &json!({})).is_some(), "{cmd} changes persisted branch state");
        }
        assert!(refusal(&m, "branch.list", &json!({})).is_none());
    }

    #[test]
    fn read_only_plugin_can_read_image_bytes() {
        let m = Manifest::parse(r#"{"id":"x.y","name":"X","main":"plugin.wasm"}"#).unwrap();
        assert!(refusal(&m, "image.data", &json!({"image": "k"})).is_none());
    }

    #[test]
    fn plugins_cannot_compare_against_a_saved_version() {
        let m = Manifest::parse(r#"{"id":"x.y","name":"X","main":"plugin.wasm","permissions":{"access":"write"}}"#).unwrap();
        assert!(refusal(&m, "version.list", &json!({"layer": 1})).is_some());
        assert!(refusal(&m, "dev.compare", &json!({"version": "v1"})).is_some());
        assert!(refusal(&m, "dev.compare", &json!({"version": null})).is_none());
        assert!(refusal(&m, "dev.compare", &json!({})).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_console_evicts_old_entries_and_bounds_utf8_text() {
        let mut runtime = Runtime::default();
        let long = "界".repeat(8192);
        runtime.record("first", false, "old");
        for _ in 0..CONSOLE_LINES {
            runtime.record(&long, true, &long);
        }
        assert_eq!(runtime.console.len(), CONSOLE_LINES);
        assert!(runtime.console.iter().all(|line| line.error && line.plugin.len() <= 256 && line.message.len() <= 8192));
        assert!(runtime.console.back().unwrap().message.ends_with('…'));
    }

    #[test]
    fn widget_data_is_found_at_any_depth_serde_accepts() {
        let depth = 100;
        let text = format!("{}{{\"pluginData\":{{\"{}x\":1}}}}{}", "{\"a\":".repeat(depth), crate::widgets::DATA_PREFIX, "}".repeat(depth));
        let v: Value = serde_json::from_str(&text).unwrap();
        assert!(writes_widget_data(&v, 0));
    }

    #[test]
    fn an_image_too_large_for_a_reply_is_refused_before_it_is_encoded() {
        use figcraft_plugin::Host as _;
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let image = |signature: &[u8], len: usize| {
            let mut b = signature.to_vec();
            b.resize(len, 0);
            figcraft_doc::ImageData::new(Arc::new(b), 1, 1)
        };
        let (png, tiff) = (|len| image(b"\x89PNG\r\n\x1a\n", len), |len| image(b"II*\0", len));
        /// A store that fails the test if anything loads from it.
        #[derive(Debug)]
        struct NeverLoad;
        impl figcraft_doc::ImageLoader for NeverLoad {
            fn store_id(&self) -> u64 {
                1
            }
            fn load(&self, _: &str) -> Option<Arc<Vec<u8>>> {
                panic!("an oversized image was loaded")
            }
            fn stream_to(&self, _: &str, _: &mut dyn std::io::Write) -> std::io::Result<bool> {
                panic!("an oversized image was loaded")
            }
        }
        let max = Limits::default().max_message;
        // The largest TIFF (the longest format name, with webp) whose whole reply fits.
        let reply = |len: usize| {
            r#"{"bytes":,"data":"","format":"tiff","height":1,"image":"t","width":1}"#.len() + len.to_string().len() + len.div_ceil(3) * 4
        };
        let fits = (0..=max / 4 * 3).rev().find(|&len| reply(len) <= max).unwrap();
        let images = &mut s.doc_mut().unwrap().images;
        images.insert("t".into(), tiff(fits));
        images.insert("t+".into(), tiff(fits + 3));
        // Its base64 alone is the whole limit, so the reply's other fields pass it.
        images.insert("at".into(), png(max / 4 * 3));
        let huge = figcraft_doc::ImageData::MAX_BYTES;
        images.insert("lazy".into(), figcraft_doc::ImageData::lazy("lazy".into(), huge, 1, 1, Arc::new(NeverLoad)));
        let m = Manifest::parse(r#"{"id":"x.y","name":"X","main":"plugin.wasm"}"#).unwrap();
        let mut host = EngineHost { s: &mut s, manifest: &m, saves: 0, requests: 0 };
        let fitted = host.call("image.data", r#"{"image":"t"}"#).unwrap();
        assert!(fitted.contains(r#""format":"tiff""#) && fitted.len() <= max, "fits, fields and all");
        for key in ["t+", "at", "lazy"] {
            let refused = host.call("image.data", &json!({"image": key}).to_string());
            assert!(refused.is_err_and(|why| why.contains("too large")), "{key}");
        }
    }
}
