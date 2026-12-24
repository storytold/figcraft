//! Agents in the open window (#2963): agents reach this window through `figcraft-cli mcp` while the
//! person lets them in. Without the suite's `AI-MCP` flag that is their own choice in Preferences ›
//! AI agents (`connectAgents`, `figcraft_engine::agents_consent`, as in PhotoCraft); with the flag,
//! the ArtCraft Launcher's *Let AI agents use Craft apps* naming FigCraft. Allow Agent Control off
//! refuses agents either way.
//!
//! The switch, the control server, its token, the challenge handshake and the connection file the
//! CLI finds the window by are the framework's (`craft_automation::agents::AgentSwitch` and
//! `AgentLink`). FigCraft supplies its agent settings (`Prefs::agents`, `pref.agents`, the Agents
//! section of Preferences), runs the requests that arrive with its own control methods (the app's
//! forwarder, [`Forward`]), and confines every one of them to the agent folders: the folders set in
//! Preferences, or `Documents/ArtCraft/Agents/FigCraft` for an empty one. The only collaboration
//! servers they reach are the ones allowed there (`Prefs::agent_servers`; none by default).

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};

use craft_automation::agents::{AgentLink, AgentLinkStatus, AgentSettings, AgentSwitch, LinkProblem};
use craft_automation::control::ControlRequest;
use craft_ui::runtime::windows::WindowHost;
use figcraft_engine::file_access::Roots;

/// FigCraft's id in the ArtCraft Launcher's catalog and app list.
pub const LAUNCHER_APP_ID: &str = "figcraft";
/// The app's name in its default agent folder.
const APP_NAME: &str = "FigCraft";

/// The folders agent requests may use now, read by the forwarder for each request.
pub type Folders = Arc<Mutex<Arc<Roots>>>;

/// Hands the requests of a control server the link started to FigCraft's control methods, each
/// confined to the folders [`Folders`] holds when it arrives. What it returns lives while that
/// server runs: dropping it cancels the requests still waiting for the UI.
pub type Forward = Box<dyn FnMut(Receiver<ControlRequest>, Folders) -> Option<Box<dyn Any>>>;

/// Roots that let a request open and save nothing.
fn no_folders() -> Arc<Roots> {
    Arc::new(Roots::none())
}

/// The agents link of the open window.
pub struct Agents {
    /// The link; `None` while the launch options (`--control`) manage the control channel.
    link: Option<AgentLink>,
    /// The status shown while the launch options manage the control channel.
    launch: AgentLinkStatus,
    switch: AgentSwitch,
    forward: Forward,
    /// What [`Self::forward`] returned for the server that runs.
    forwarding: Option<Box<dyn Any>>,
    folders: Folders,
    default_folder: Option<PathBuf>,
    /// The allowed servers the folders were last opened with.
    servers: Vec<String>,
}

impl Agents {
    /// The link for the window, keeping its token and connection file in `settings_dir` and naming
    /// `app` (the version string) in the connection file, following `switch`; `forward` takes the
    /// requests of each server it starts.
    pub fn new(settings_dir: Option<PathBuf>, app: String, switch: AgentSwitch, forward: Forward) -> Self {
        Self {
            link: Some(AgentLink::new(settings_dir, app)),
            launch: AgentLinkStatus::default(),
            switch,
            forward,
            forwarding: None,
            folders: Arc::new(Mutex::new(no_folders())),
            default_folder: app_default_folder(),
            servers: Vec::new(),
        }
    }

    /// The window was started with `--control port`: that channel stays as it is for the whole run
    /// and the Agents section says the launch options manage it.
    pub fn launched_with_control(mut self, port: u16) -> Self {
        self.link = None;
        self.launch.port = Some(port);
        self.launch.launch_flags = true;
        self
    }

    /// `default` replaces the default agent folder (tests).
    pub fn with_default_folder(mut self, default: Option<PathBuf>) -> Self {
        self.default_folder = default;
        self
    }

    /// Where the link stands, for the Agents section and `ui.inspect`.
    pub fn status(&self) -> &AgentLinkStatus {
        self.link.as_ref().map_or(&self.launch, AgentLink::status)
    }

    /// The suite's `AI-MCP` flag: the launcher's switch decides, and the Agents section shows.
    pub fn mcp_flag(&self) -> bool {
        self.switch.mcp_flag()
    }

    /// Whether agents may use FigCraft now: with the suite's `AI-MCP` flag the launcher's switch,
    /// without it the person's own `consent` ([`figcraft_engine::agents_consent`]).
    pub fn allowed(&self, consent: bool) -> bool {
        self.switch.allows(consent)
    }

    /// Brings the link in line with the person's `consent` ([`Self::allowed`]), `settings` and the allowed `servers`: the control
    /// server starts, moves or stops, and the agent folders are opened again when they changed.
    /// Cheap while nothing changed (the link compares the settings), so it runs every frame.
    pub fn sync(&mut self, settings: &AgentSettings, consent: bool, servers: &[String], host: &WindowHost) {
        let allowed = self.allowed(consent);
        let Some(link) = self.link.as_mut() else { return };
        let update = link.sync(allowed.then_some(settings), host);
        if update.stopped {
            self.forwarding = None;
        }
        if update.changed || update.requests.is_some() || servers != self.servers {
            self.servers = servers.to_vec();
            // Before the requests are handed on, so the first one already has its folders.
            let roots = if link.status().port.is_none() {
                no_folders()
            } else {
                match folder_roots(settings, self.default_folder.as_deref(), &self.servers) {
                    Ok(roots) => Arc::new(roots),
                    Err(e) => {
                        link.note(LinkProblem::App(format!("Agents can't open or save files: {e}")));
                        no_folders()
                    }
                }
            };
            *self.folders.lock().unwrap_or_else(PoisonError::into_inner) = roots;
        }
        if let Some(requests) = update.requests {
            self.forwarding = None;
            self.forwarding = (self.forward)(requests, self.folders.clone());
        }
    }

    /// The folders agent requests may open from and save to now.
    pub fn folders(&self) -> Arc<Roots> {
        self.folders.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The folder agents use when the settings name none.
    pub fn default_folder(&self) -> Option<&Path> {
        self.default_folder.as_deref()
    }
}

/// FigCraft's default agent folder, `Documents/ArtCraft/Agents/FigCraft`.
pub fn app_default_folder() -> Option<PathBuf> {
    craft_control::agents::default_folder(APP_NAME)
}

/// The agent folders as roots: the folders `settings` name, `default` for an empty one, reaching
/// only the collaboration `servers` allowed.
fn folder_roots(settings: &AgentSettings, default: Option<&Path>, servers: &[String]) -> Result<Roots, String> {
    let folders = settings.folders_with(default);
    let text = |p: &Option<PathBuf>| p.iter().map(|p| p.display().to_string()).collect::<Vec<_>>();
    Ok(Roots::new(&text(&folders.read), &text(&folders.write))?.with_allowed_servers(servers.to_vec()))
}

/// The folders the Agent tab's own agent is confined to while the window has no automation roots
/// of its own (#3866): the same agent folders an outside agent gets, whether or not agents may
/// connect, in Ask and in Auto mode.
#[derive(Default)]
pub struct InAppFolders {
    /// The settings and servers [`Self::roots`] was made from.
    made_from: Option<(AgentSettings, Vec<String>, Option<PathBuf>)>,
    roots: Option<Arc<Roots>>,
}

impl InAppFolders {
    /// The roots for `settings`, `default` and `servers`, made again only when they changed or the
    /// last try failed. Folders that can't be opened leave the agent no files at all, never every
    /// file.
    pub fn roots(&mut self, settings: &AgentSettings, default: Option<&Path>, servers: &[String]) -> Arc<Roots> {
        let key = (settings.clone(), servers.to_vec(), default.map(Path::to_path_buf));
        if self.made_from.as_ref() != Some(&key) || self.roots.is_none() {
            match folder_roots(settings, default, servers) {
                Ok(roots) => {
                    self.roots = Some(Arc::new(roots));
                    self.made_from = Some(key);
                }
                // Not kept: the next waiting call tries again, so a folder that appears is used.
                Err(e) => {
                    log::warn!("the Agent tab's agent can't open or save files: {e}");
                    self.roots = None;
                    self.made_from = None;
                }
            }
        }
        self.roots.clone().unwrap_or_else(no_folders)
    }
}
