//! `figcraft-cli mcp` while the person lets agents use FigCraft (#2740, #2963): without the suite's
//! `AI-MCP` flag their own choice in FigCraft's Preferences › AI agents (*Let AI agents use this
//! window*), with it the ArtCraft Launcher's agents switch ([`allowed`]). Each tool call
//! goes to the open FigCraft window, found through the connection file it publishes and signed in
//! with the challenge handshake, and otherwise follows *When FigCraft is closed* (start it, a
//! session without a window, or an error; [`craft_control::agents::Live`] decides, before every
//! call). The MCP client's configuration holds no port and no token, and the app may start, quit or
//! move to another port while the client stays connected. The command needs both automation roots,
//! as every route does (rule 18): a session without a window is confined to them, and a call goes
//! to the window only while the agent folders it confines agents to
//! (`Documents/ArtCraft/Agents/FigCraft` unless the person picked their own in Preferences) lie
//! inside them ([`window_inside`]).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use craft_control::agents::{self, AgentSettings, Consent, HeadlessFolders, Live, LiveConfig, Route, WhenAppClosed, Window};
use craft_control::auth;
use figcraft_engine::file_access::{Access, Roots, confined};
use figcraft_mcp::{Attached, Backend, Headless};
use serde_json::Value;

/// FigCraft's id in the ArtCraft Launcher's app list.
pub const LAUNCHER_APP_ID: &str = "figcraft";
/// The app's name in messages and its agent folder's name.
const APP_NAME: &str = "FigCraft";
/// The settings folder's name in the platform folder, as the app has it (`services::APP_ID`).
const SETTINGS_ID: &str = "FigCraft";

/// The stable app's settings folder, resolved as the app does (`apps/figcraft/src/services.rs`):
/// `FIGCRAFT_CONFIG_DIR`, a `portable` marker beside the executable, else `FigCraft` in the
/// platform folder. A Nightly keeps its own profile and never accepts agents.
pub fn settings_dir() -> Option<PathBuf> {
    use craft_settings::{Location, Portable, Rule};
    let probe = craft_settings::Probe { platform_config_dir: platform_dir(), ..Default::default() };
    let resolved = craft_settings::paths::resolve(SETTINGS_ID, &Portable::DEFAULT, &Location::Auto, &probe);
    if resolved.rule == Rule::Fallback {
        return None;
    }
    resolved.dir
}

/// The platform's config folder, read from the environment as the app reads it.
fn platform_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base
}

/// The app's token files, as the app describes them (`apps/figcraft/src/agents.rs`), for
/// `mcp --attach PORT`.
pub fn control_app() -> auth::App {
    auth::App { name: APP_NAME, data_dir: settings_dir, env, utc, default_port: 7979 }
}

fn env(name: &str) -> Option<OsString> {
    std::env::var_os(format!("FIGCRAFT_{name}"))
}

fn utc(secs: u64) -> String {
    format!("{secs} s after 1970")
}

/// The file the app keeps its preferences in, in its settings folder (`apps/figcraft/src/services.rs`).
const STATE_FILE: &str = "state.json";

/// What the app saved in `dir`, read once: the person's own consent (`prefs.connectAgents`, read
/// with [`figcraft_engine::agents_consent`]: off unless saved as true) and the agent settings
/// (`prefs.agents`, set in Preferences). Off and the defaults when nothing is saved or the file
/// can't be read: the CLI doesn't fail over the app's settings.
pub fn saved(dir: &Path) -> (bool, AgentSettings) {
    let prefs = std::fs::read_to_string(dir.join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|mut state| state.get_mut("prefs").map(Value::take))
        .unwrap_or(Value::Null);
    let consent = figcraft_engine::agents_consent(prefs.get("connectAgents").and_then(Value::as_bool));
    let settings = prefs.get("agents").and_then(|a| serde_json::from_value(a.clone()).ok()).unwrap_or_default();
    (consent, settings)
}

/// Whether agents may use FigCraft now, given the person's own `consent` saved in the app
/// ([`saved`]): with the suite's `AI-MCP` flag the launcher's switch decides, without it that
/// consent, the same rule the window follows.
pub fn allows(consent: bool) -> bool {
    agents::agents_allowed(agents::mcp_flag(), agents::launcher_allows(LAUNCHER_APP_ID), consent)
}

/// [`allows`] with the consent saved in the settings folder `dir`.
pub fn allowed(dir: &Path) -> bool {
    allows(saved(dir).0)
}

type WindowRoute = Arc<Mutex<Attached>>;

/// A session without a window and the folders it is confined to.
#[derive(Clone)]
pub struct Session(Arc<Mutex<Headless>>, Arc<Roots>);

/// The folders a session without a window may use: `folders`, with the collaboration servers
/// `servers` allowed. The shared client knows one write folder; when it is the command's first
/// write root, the command's other write roots (`more_write`) count too. The default agent folder
/// is made when it is missing.
fn session(folders: &HeadlessFolders, more_write: &[PathBuf], servers: &[String], default_folder: Option<&Path>) -> Result<Session, String> {
    if let Some(default) = default_folder
        && (folders.write.as_deref() == Some(default) || folders.read.iter().any(|f| f == default))
    {
        std::fs::create_dir_all(default).map_err(|e| format!("can't make the agent folder {}: {e}", default.display()))?;
    }
    let text = |p: &PathBuf| p.display().to_string();
    let read: Vec<String> = folders.read.iter().map(text).collect();
    let commands = folders.write.is_some() && folders.write.as_ref() == more_write.first();
    let write: Vec<String> = if commands { more_write.iter().map(text).collect() } else { folders.write.iter().map(text).collect() };
    let roots = Roots::new(&read, &write)?.with_allowed_servers(servers.to_vec());
    Ok(Session(Arc::new(Mutex::new(Headless::new())), Arc::new(roots)))
}

/// What `figcraft-cli mcp` was given.
pub struct Options {
    /// The app's settings folder, where its connection file is.
    pub config_dir: PathBuf,
    /// The automation roots the command was given, checked: a window call goes ahead only while
    /// the window's agent folders lie inside them ([`window_inside`]).
    pub roots: Roots,
    /// `--automation-read-root`.
    pub read_roots: Vec<PathBuf>,
    /// `--automation-write-root`.
    pub write_roots: Vec<PathBuf>,
    /// `--automation-allow-server`, checked.
    pub servers: Vec<String>,
    /// How long the window may take over each request.
    pub timeout: Option<std::time::Duration>,
    /// Starts the app when a call finds it closed; `None` where this install can't.
    pub launch: Option<agents::LaunchFn>,
    /// `--when-closed`: what a call does while agents may use FigCraft but it is closed; `None`:
    /// the app's *When FigCraft is closed* setting.
    pub when_closed: Option<WhenAppClosed>,
    /// What the person allows, given their own consent saved in the app ([`saved`], read before
    /// every call together with the agent settings).
    pub consent: Box<dyn Fn(bool) -> bool + Send + Sync>,
}

/// The MCP backend that routes each call ([`Options`]).
pub struct LiveBackend {
    live: Live<WindowRoute, Session>,
    config_dir: PathBuf,
    roots: Roots,
    default_folder: Option<PathBuf>,
}

/// Whether the open window's agent folders saved in `dir` (the default agent folder `default` for
/// an empty setting), which the window confines agents to, lie inside `roots`; otherwise what the
/// call answers. A window call outside the command's roots would break rule 18.
pub(crate) fn window_inside(dir: &Path, roots: &Roots, default: Option<&Path>) -> Result<(), String> {
    let folders = saved(dir).1.folders_with(default);
    let inside = |f: &Option<PathBuf>, access| f.as_deref().is_some_and(|f| roots.check(f, access).is_ok());
    if inside(&folders.read, Access::Read) && inside(&folders.write, Access::Write) {
        return Ok(());
    }
    let shown = |f: &Option<PathBuf>| f.as_deref().map_or_else(|| "none".into(), |f| f.display().to_string());
    Err(format!(
        "{APP_NAME}'s agent folders (open from {}, save to {}) aren't inside the folders this command was given ({}):          give `figcraft-cli mcp` automation roots that hold them, or pick agent folders inside those roots in {APP_NAME}'s Preferences › AI agents",
        shown(&folders.read),
        shown(&folders.write),
        roots.to_json(),
    ))
}

impl LiveBackend {
    pub fn new(o: Options) -> Self {
        let Options { config_dir, roots, read_roots, write_roots, servers, timeout, launch, when_closed, consent } = o;
        let backend_dir = config_dir.clone();
        let write_root = write_roots.first().cloned();
        let default_folder = agents::default_folder(APP_NAME);
        let headless_default = default_folder.clone();
        let mut cfg = LiveConfig::new(
            APP_NAME,
            config_dir,
            move |dir: &Path| {
                let (saved_consent, settings) = saved(dir);
                Consent::new(consent(saved_consent), settings)
            },
            move |w: &Window| {
                let a =
                    Attached::signed_in(&w.addr(), w.token.clone()).map_err(|e| format!("can't reach the FigCraft window at {}: {e}", w.addr()))?;
                let a = match timeout {
                    Some(t) => a.with_timeout(t).map_err(|e| format!("can't reach the FigCraft window at {}: {e}", w.addr()))?,
                    None => a,
                };
                Ok(Arc::new(Mutex::new(a)))
            },
            move |folders: &HeadlessFolders| session(folders, &write_roots, &servers, headless_default.as_deref()),
        );
        cfg.read_roots = read_roots;
        cfg.write_root = write_root;
        cfg.default_folder = default_folder.clone();
        cfg.launch = launch;
        cfg.when_closed = when_closed;
        Self { live: Live::new(cfg), config_dir: backend_dir, roots, default_folder }
    }

    /// Run `window` or `headless` on the route the next call takes.
    fn route<R>(
        &self,
        window: impl FnOnce(&mut Attached) -> Result<R, String>,
        headless: impl FnOnce(&mut Headless) -> Result<R, String>,
    ) -> Result<R, String> {
        match self.live.resolve()? {
            Route::Window(w) => {
                window_inside(&self.config_dir, &self.roots, self.default_folder.as_deref())?;
                window(&mut w.lock().unwrap_or_else(PoisonError::into_inner))
            }
            Route::Headless(Session(h, roots)) => confined(Some(&roots), || headless(&mut h.lock().unwrap_or_else(PoisonError::into_inner))),
        }
    }
}

impl Backend for LiveBackend {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let p = params.clone();
        self.route(|w| w.call(method, params), |h| h.call(method, p))
    }

    fn has_ui(&self) -> bool {
        matches!(self.live.current(), Some(Route::Window(_)))
    }

    fn describe(&self) -> String {
        "the open FigCraft window while agents may use it, otherwise headless".into()
    }

    fn render_png(&mut self, ids: &[u64], scale: f64) -> Result<Vec<u8>, String> {
        self.route(|w| w.render_png(ids, scale), |h| h.render_png(ids, scale))
    }

    fn screenshot_png(&mut self) -> Result<Vec<u8>, String> {
        self.route(Backend::screenshot_png, Backend::screenshot_png)
    }

    fn window_png(&mut self, window: u64) -> Result<Vec<u8>, String> {
        self.route(|w| w.window_png(window), |h| h.window_png(window))
    }

    fn agent_folders(&mut self) -> Result<Value, String> {
        self.route(Backend::agent_folders, Backend::agent_folders)
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
