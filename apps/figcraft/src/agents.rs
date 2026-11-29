//! AI agents in the open window, through the ArtCraft Launcher's switch (#2740): while the
//! launcher's *Let AI agents use Craft apps* names FigCraft (with the suite's `AI-MCP` flag), the
//! app serves its control channel on a free loopback port with a token in an owner-only file and
//! publishes `agent-connection.json` in its settings folder, where `figcraft-cli mcp` finds it.
//! When the switch turns off, the listener stops and the file goes, with no restart. FigCraft has
//! no agents switch of its own: the launcher's is the person's consent for every Craft app.
//!
//! `--control PORT` still opens the channel on that port for scripts ([`serve_port`]), with a token
//! too.

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use craft_control::agents::{self, AgentSwitch, Connection};
use craft_control::auth;

use crate::control_server::Running;

/// FigCraft's id in the ArtCraft Launcher's catalog and app list.
pub const LAUNCHER_APP_ID: &str = "figcraft";
/// The app's name in the connection file and in messages.
const APP_NAME: &str = "FigCraft";
/// The port in messages about `--control`; agents get any free port, named in the connection file.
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

/// What serves a bound listener with a token (the app's control server; a fake in tests).
pub type Serve<'a> = &'a mut dyn FnMut(TcpListener, String) -> std::io::Result<Running>;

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
    let listener = crate::control_server::bind(port, busy).map_err(|e| format!("can't bind 127.0.0.1:{port}: {e} (another app may own it; pick another port)"))?;
    let token = launch_token(app).ok_or("no random token could be made, so the channel stays off")?;
    let file = app.token_path(port).ok_or("no settings folder for the token file, so the channel stays off")?;
    write_token(app, &file, &token).map_err(|e| format!("can't write the token file {}: {e}, so the channel stays off", file.display()))?;
    serve(listener, token).map_err(|e| format!("can't start the control server: {e}"))
}

/// The listener the launcher's switch turns on and off.
struct Listening {
    running: Running,
    token_file: PathBuf,
    token: String,
}

/// The launcher's switch for FigCraft and the listener it governs.
pub struct Agents {
    switch: AgentSwitch,
    /// The settings folder: connection file and token file.
    dir: PathBuf,
    listening: Option<Listening>,
    /// The last start failed: tried again only after the switch has been off.
    failed: bool,
    write_token: WriteToken,
}

impl Agents {
    /// Watch the launcher's switch, removing a connection file a crashed launch left in `dir`;
    /// `wake` asks the window for a frame, where [`Self::tick`] sees the change.
    pub fn watch(dir: PathBuf, wake: impl Fn() + Send + 'static) -> Self {
        agents::remove_stale_connection(&dir);
        Self::with_switch(dir, AgentSwitch::watch(LAUNCHER_APP_ID, wake))
    }

    fn with_switch(dir: PathBuf, switch: AgentSwitch) -> Self {
        Self { switch, dir, listening: None, failed: false, write_token: owner_only }
    }

    /// Follow the switch: start listening when it allows agents, stop when it doesn't. Cheap
    /// enough for every frame (one atomic read while nothing changes).
    pub fn tick(&mut self, serve: Serve) {
        let allowed = self.switch.allows(false);
        if !allowed {
            self.failed = false;
            self.stop();
        } else if self.listening.is_none() && !self.failed {
            match self.start(serve) {
                Ok(l) => {
                    log::info!("agents: listening on 127.0.0.1:{} for the ArtCraft Launcher's agents", l.running.port());
                    self.listening = Some(l);
                }
                Err(e) => {
                    log::error!("agents: {e}");
                    self.failed = true;
                }
            }
        }
    }

    fn start(&self, serve: Serve) -> Result<Listening, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("can't listen on loopback: {e}"))?;
        let port = listener.local_addr().map_err(|e| format!("the listener has no port: {e}"))?.port();
        let app = control_app();
        let token = launch_token(&app).ok_or("no random token could be made")?;
        let token_file = self.dir.join(agents::TOKEN_FILE);
        (self.write_token)(&app, &token_file, &token).map_err(|e| format!("can't write the token file {}: {e}", token_file.display()))?;
        let running = match serve(listener, token.clone()) {
            Ok(r) => r,
            Err(e) => {
                auth::remove_token_file(&token_file, &token);
                return Err(format!("can't start the control server: {e}"));
            }
        };
        if let Err(e) = agents::write_connection(&self.dir, &Connection::new(port, token_file.clone(), APP_NAME)) {
            running.stop();
            auth::remove_token_file(&token_file, &token);
            return Err(format!("can't write {}: {e}", self.dir.join(agents::CONNECTION_FILE).display()));
        }
        Ok(Listening { running, token_file, token })
    }

    /// Stop listening and remove this launch's connection file and token file.
    pub fn stop(&mut self) {
        if let Some(l) = self.listening.take() {
            l.running.stop();
            agents::remove_connection(&self.dir, std::process::id());
            auth::remove_token_file(&l.token_file, &l.token);
            log::info!("agents: stopped listening");
        }
    }
}

impl Drop for Agents {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
#[path = "agents_tests.rs"]
mod tests;
