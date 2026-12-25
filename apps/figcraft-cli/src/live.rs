//! `figcraft-cli mcp` while the person lets agents use FigCraft (#2740, #2963): without the suite's
//! `AI-MCP` flag their own choice in FigCraft's Preferences › AI agents (*Let AI agents use this
//! window*), with it the ArtCraft Launcher's agents switch ([`allowed`]). Each tool call
//! goes to the open FigCraft window, found through the connection file it publishes and signed in
//! with the challenge handshake, and otherwise follows *When FigCraft is closed* (start it, a
//! session without a window, or an error; [`craft_control::agents::Live`] decides, before every
//! call). The MCP client's configuration holds no port and no token, and the app may start, quit or
//! move to another port while the client stays connected. The command needs both automation roots,
//! as every route does (rule 18): a session without a window is confined to them, and a call goes
//! to the window only while the folders it confines this connection to lie inside them: the agent
//! folders (`Documents/ArtCraft/Agents/FigCraft` unless the person picked their own in
//! Preferences), or the roots the app was started with. Every call carries the command's roots
//! ([`Attached::within`]) and the window checks them with the roots it then runs that call under
//! (`figcraft_engine::file_access::lies_within`), so nothing changes between the check and the run.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use craft_control::agents::{self, AgentSettings, Consent, HeadlessFolders, Live, LiveConfig, Route, WhenAppClosed, Window};
use craft_control::auth;
use figcraft_engine::file_access::{Roots, confined};
use figcraft_mcp::{Attached, Backend, CallFailure, DesignDocument, Headless};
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
    /// The automation roots the command was given, checked: every window call carries them, and the
    /// window runs it only while the folders it confines it to lie inside them ([`Attached::within`]).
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

/// Whether the window `a` signed in to checks the roots each call carries
/// (`figcraft_engine::file_access::WITHIN_PROBE`); a window from before that gets no call.
fn checks_within(a: &mut Attached) -> Result<(), String> {
    let older = || {
        format!(
            "the open {APP_NAME} window is older than figcraft-cli and can't keep calls inside the automation roots; update {APP_NAME}, or start `mcp` with --headless"
        )
    };
    match a.call(figcraft_engine::file_access::WITHIN_PROBE, serde_json::json!({})) {
        Ok(answer) if answer["within"] == true => Ok(()),
        Ok(_) => Err(older()),
        // What an app from before the request answers (`control.rs`); anything else is the
        // connection's own failure, said as it is.
        Err(e) if e.starts_with("unknown method") => Err(older()),
        Err(e) => Err(format!("can't reach the {APP_NAME} window: {e}")),
    }
}

/// Both discovery and ordinary calls must sign in and enforce the same automation roots.
fn attach(w: &Window, roots: &Roots, timeout: Option<std::time::Duration>) -> Result<Attached, String> {
    let mut a = Attached::signed_in(&w.addr(), w.token.clone()).map_err(|e| format!("can't reach the FigCraft window at {}: {e}", w.addr()))?;
    checks_within(&mut a)?;
    let a = a.within(roots);
    match timeout {
        Some(t) => a.with_timeout(t).map_err(|e| format!("can't reach the FigCraft window at {}: {e}", w.addr())),
        None => Ok(a),
    }
}

/// The MCP backend that routes each call ([`Options`]).
pub struct LiveBackend {
    live: Live<WindowRoute, Session>,
    config_dir: PathBuf,
    roots: Roots,
    timeout: Option<std::time::Duration>,
}

impl LiveBackend {
    pub fn new(o: Options) -> Self {
        let Options { config_dir, roots, read_roots, write_roots, servers, timeout, launch, when_closed, consent } = o;
        let write_root = write_roots.first().cloned();
        let default_folder = agents::default_folder(APP_NAME);
        let headless_default = default_folder.clone();
        let window_roots = roots.clone();
        let mut cfg = LiveConfig::new(
            APP_NAME,
            config_dir.clone(),
            move |dir: &Path| {
                let (saved_consent, settings) = saved(dir);
                Consent::new(consent(saved_consent), settings)
            },
            move |w: &Window| Ok(Arc::new(Mutex::new(attach(w, &window_roots, timeout)?))),
            move |folders: &HeadlessFolders| session(folders, &write_roots, &servers, headless_default.as_deref()),
        );
        cfg.read_roots = read_roots;
        cfg.write_root = write_root;
        cfg.default_folder = default_folder;
        cfg.launch = launch;
        cfg.when_closed = when_closed;
        Self { live: Live::new(cfg), config_dir, roots, timeout }
    }

    /// Run `window` or `headless` on the route the next call takes.
    fn route<R>(
        &self,
        window: impl FnOnce(&mut Attached) -> Result<R, String>,
        headless: impl FnOnce(&mut Headless) -> Result<R, String>,
    ) -> Result<R, String> {
        Self::on(self.live.resolve()?, window, headless)
    }

    /// Run `window` or `headless` on `route`.
    fn on<R, E>(
        route: Route<WindowRoute, Session>,
        window: impl FnOnce(&mut Attached) -> Result<R, E>,
        headless: impl FnOnce(&mut Headless) -> Result<R, E>,
    ) -> Result<R, E> {
        match route {
            Route::Window(w) => window(&mut w.lock().unwrap_or_else(PoisonError::into_inner)),
            Route::Headless(Session(h, roots)) => confined(Some(&roots), || headless(&mut h.lock().unwrap_or_else(PoisonError::into_inner))),
        }
    }
}

impl Backend for LiveBackend {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let p = params.clone();
        self.route(|w| w.call(method, params), |h| h.call(method, p))
    }

    fn list_design_documents(&mut self) -> Result<Vec<DesignDocument>, String> {
        // An established headless session stays headless. Let the router recheck consent
        // and confine the walk to the current session’s roots.
        if matches!(self.live.current(), Some(Route::Headless(_))) {
            return self.route(figcraft_mcp::design_documents, figcraft_mcp::design_documents);
        }
        // Otherwise resolving could start the app or pin a new headless session. Attach only
        // to an open window and keep the whole walk, including deeper layers, on that connection.
        let Some(window) = agents::find_window(&self.config_dir, APP_NAME)? else { return Ok(Vec::new()) };
        figcraft_mcp::design_documents(&mut attach(&window, &self.roots, self.timeout)?)
    }

    fn call_with_outcome(&mut self, method: &str, params: Value) -> Result<Value, CallFailure> {
        let route = self.live.resolve().map_err(CallFailure::Failed)?;
        let p = params.clone();
        Self::on(route, |w| w.call_with_outcome(method, params), |h| h.call_with_outcome(method, p))
    }

    /// On the route the last call took, as it is: asking that app about its own work (#3926) neither
    /// looks for another window nor launches one, which could outlast `wait`.
    fn call_within(&mut self, method: &str, params: Value, wait: std::time::Duration) -> Result<Value, String> {
        let route = self.live.current().ok_or("no FigCraft window or headless session is in use")?;
        let p = params.clone();
        Self::on(route, |w| w.call_within(method, params, wait), |h| h.call_within(method, p, wait))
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
