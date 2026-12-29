//! The control channel's tokens, and agents in the open window (#2963).
//!
//! While the person lets agents use FigCraft (without the suite's `AI-MCP` flag: *Let AI agents use
//! this window* in Preferences › AI agents, `connectAgents` as in PhotoCraft; with the flag: the
//! ArtCraft Launcher's *Let AI agents use Craft apps* naming FigCraft), the framework's link
//! (`figcraft_ui_egui::agents`, over `craft_automation::agents::AgentLink`) serves an agents channel on loopback with a token, the challenge handshake and
//! `agent-connection.json` in the settings folder, where `figcraft-cli mcp` finds it; it stops, and
//! the file goes, when that consent ends. FigCraft only forwards its requests to its own control
//! methods ([`link`]), each confined to the agent folders (`Documents/ArtCraft/Agents/FigCraft`
//! unless Preferences name others), or to the app's own automation roots when it was started with
//! some. With the flag FigCraft has no agents switch of its own: the launcher's is the person's
//! consent for every Craft app.
//!
//! `--control PORT` still opens FigCraft's own channel on that port for scripts ([`serve_port`]),
//! with a token too; such a window takes no agents through the switch.

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use craft_control::agents::AgentSwitch;
use craft_control::auth;
use figcraft_engine::events::EventLog;
use figcraft_engine::file_access::Roots;
use figcraft_ui_egui::ControlRequest;
use figcraft_ui_egui::agents::{Agents, Folders, LAUNCHER_APP_ID};

use crate::control_server::{self, Running};

/// The app's name in messages.
const APP_NAME: &str = "FigCraft";
/// The port in messages about `--control`; agents get the port Preferences name (any free one by
/// default), written in the connection file.
const DEFAULT_PORT: u16 = 7979;

/// Where FigCraft's token files live and which environment it reads (`FIGCRAFT_CONTROL_DIR`,
/// `FIGCRAFT_CONTROL_TOKEN`). `figcraft-cli` describes the same app.
pub fn control_app() -> auth::App {
    auth::App { name: APP_NAME, data_dir: crate::services::config_dir, env, utc, default_port: DEFAULT_PORT }
}

fn env(name: &str) -> Option<OsString> {
    std::env::var_os(format!("FIGCRAFT_{name}"))
}

fn utc(secs: u64) -> String {
    i64::try_from(secs)
        .ok()
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .map_or_else(|| format!("{secs} s after 1970"), |t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string())
}

/// The token this launch serves with: the one set on purpose in `FIGCRAFT_CONTROL_TOKEN`, else a
/// new random one.
fn launch_token(app: &auth::App) -> Option<String> {
    app.env_token().or_else(craft_control::server::new_token)
}

/// What serves a bound listener with a token, its requests confined to the roots given (the app's
/// control server; a fake in tests).
pub type Serve<'a> = &'a mut dyn FnMut(TcpListener, String, Option<Arc<Roots>>) -> std::io::Result<Running>;

/// Writes a token file readable only by the user ([`auth::App::write_token_file`]). On Windows that
/// starts a system tool, which in a test binary disturbs the sockets of tests running beside it,
/// so the tests write a plain file instead.
type WriteToken = fn(&auth::App, &Path, &str) -> std::io::Result<()>;

fn owner_only(app: &auth::App, path: &Path, token: &str) -> std::io::Result<()> {
    app.write_token_file(path, token)
}

/// `--control PORT`: bind the port (waiting up to `busy` while an ending launch still holds it),
/// then write this launch's token file and serve. Binding first means a second launch on a taken
/// port never replaces the running app's token. A token that can't be written leaves the channel
/// off.
pub fn serve_port(port: u16, busy: Duration, serve: Serve) -> Result<Running, String> {
    serve_port_with(&control_app(), owner_only, port, busy, serve)
}

/// [`serve_port`] for `app`'s token files, written with `write_token`.
fn serve_port_with(app: &auth::App, write_token: WriteToken, port: u16, busy: Duration, serve: Serve) -> Result<Running, String> {
    let listener = crate::control_server::bind(port, busy)
        .map_err(|e| format!("can't bind 127.0.0.1:{port}: {e} (another app may own it; pick another port)"))?;
    let token = launch_token(app).ok_or("no random token could be made, so the channel stays off")?;
    let file = app.token_path(port).ok_or("no settings folder for the token file, so the channel stays off")?;
    write_token(app, &file, &token).map_err(|e| format!("can't write the token file {}: {e}, so the channel stays off", file.display()))?;
    // The app's own roots, if it was started with any, confine `--control` as before.
    serve(listener, token, None).map_err(|e| format!("can't start the control server: {e}"))
}

/// Where agent requests go in this app: the UI's control queue, woken through `ctx`, with the
/// session's event log for `events.poll`.
pub struct Sink {
    pub queue: Arc<Mutex<Vec<ControlRequest>>>,
    pub ctx: Arc<Mutex<Option<egui::Context>>>,
    pub events: Arc<EventLog>,
}

/// The window's agents link: it keeps its token and connection file in `settings_dir`, follows
/// `switch`, and hands the requests of each server it starts to [`control_server::forward_agents`].
/// Each request runs confined to the agent folders, or to `own_roots`, the roots the app was
/// started with, when it was started with any, as before; the forwarder knows which, so it checks
/// them against the roots `figcraft-cli mcp` sends.
pub fn link(settings_dir: Option<PathBuf>, switch: AgentSwitch, own_roots: Option<Arc<Roots>>, sink: Sink) -> Agents {
    let version = format!("{APP_NAME} {}", env!("CARGO_PKG_VERSION"));
    let forward = move |requests, folders: Folders| -> Option<Box<dyn std::any::Any>> {
        let own_roots = own_roots.clone();
        let roots = move || Some(own_roots.clone().unwrap_or_else(|| folders.lock().unwrap_or_else(PoisonError::into_inner).clone()));
        match control_server::forward_agents(requests, roots, sink.queue.clone(), sink.ctx.clone(), sink.events.clone()) {
            Ok(forwarding) => Some(Box::new(forwarding)),
            Err(e) => {
                log::error!("agents: can't forward the agents channel's requests: {e}");
                None
            }
        }
    };
    Agents::new(settings_dir, version, switch, Box::new(forward))
}

/// The launcher's switch for FigCraft (it decides only with the suite's `AI-MCP` flag; without it the
/// person's consent in Preferences does); `wake` asks the window for a frame when it changes.
pub fn switch(wake: impl Fn() + Send + 'static) -> AgentSwitch {
    AgentSwitch::watch(LAUNCHER_APP_ID, wake)
}

#[cfg(test)]
#[path = "agents_tests.rs"]
mod tests;
