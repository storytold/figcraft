//! The Local MCP Server window and the Plugins window's MCP and Development tabs, driven headless
//! through egui at both desktop (1440×900) and narrow (340×600) viewports: every control stays
//! inside the dialog without horizontal overflow, toggling the server applies and saves preferences
//! at once, and the Plugin Dev Console displays and clears execution history.

use std::sync::{Arc, Mutex};

use egui::accesskit::Node;
use egui::{Id, Pos2, RawInput, Rect, vec2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::plugins_ui::PluginsTab;

#[derive(Default)]
struct McpLog {
    applied: Vec<(bool, u16)>,
    saved: Vec<figcraft_engine::Prefs>,
    /// The port the server listens on (0: stopped); `None` is the default 47800.
    listening: Option<u16>,
    /// A port another program holds: binding it fails.
    occupied: Option<u16>,
    error: Option<String>,
}

struct MockMcpServices(Arc<Mutex<McpLog>>);

impl crate::Services for MockMcpServices {
    fn mcp_server_status(&self) -> Option<(u16, usize, Option<String>)> {
        let log = self.0.lock().unwrap();
        Some((log.listening.unwrap_or(47800), 1, log.error.clone()))
    }

    fn mcp_server_apply(&mut self, enabled: bool, port: u16) {
        let mut log = self.0.lock().unwrap();
        log.applied.push((enabled, port));
        let bound = enabled && log.occupied != Some(port);
        // As the real server: a move that can't bind keeps a running server where it is.
        let running = log.listening.unwrap_or(47800);
        log.listening = Some(if bound {
            port
        } else if enabled {
            running
        } else {
            0
        });
        log.error = (enabled && !bound).then(|| format!("can't bind 127.0.0.1:{port}: address in use"));
    }

    fn save_prefs(&mut self, prefs: &figcraft_engine::Prefs) {
        self.0.lock().unwrap().saved.push(prefs.clone());
    }
}

/// Returns the center position of an AccessKit node's bounding box.
fn centre(n: &Node) -> Pos2 {
    let b = n.bounds().unwrap();
    Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// Runs one egui frame at `screen` resolution and collects all AccessKit nodes.
fn nodes_at(u: &mut Ui, screen: egui::Vec2) -> Vec<Node> {
    let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)), ..Default::default() };
    let app = &mut u.app;
    let mut out = u.ctx.run_ui(raw, |ui| app.ui(ui));
    out.textures_delta.clear();
    out.platform_output.accesskit_update.unwrap().nodes.into_iter().map(|(_, n)| n).collect()
}

/// Finds all AccessKit nodes whose label equals `label` at 1440×900.
fn named(u: &mut Ui, label: &str) -> Vec<Node> {
    nodes_at(u, vec2(1440.0, 900.0)).into_iter().filter(|n| n.label() == Some(label)).collect()
}

/// Returns whether any AccessKit node label or value contains `text` at 1440×900.
fn shows(u: &mut Ui, text: &str) -> bool {
    nodes_at(u, vec2(1440.0, 900.0)).iter().any(|n| n.label().or(n.value()).is_some_and(|l| l.contains(text)))
}

/// Simulates a primary mouse press and release at `at`.
fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
}

/// Verifies that the MCP tab and standalone MCP dialog fit within both standard and narrow viewports.
#[test]
fn mcp_tab_and_window_fit_standard_and_narrow_viewports() {
    for screen in [vec2(1440.0, 900.0), vec2(340.0, 600.0)] {
        let mut u = Ui::new(Session::new());
        u.ctx.enable_accesskit();
        u.app.ui.plugins_window = true;
        u.app.ui.plugins_manage.tab = PluginsTab::Mcp;
        for _ in 0..3 {
            let _ = nodes_at(&mut u, screen);
        }
        let nodes = nodes_at(&mut u, screen);
        let win = u.ctx.memory(|m| m.area_rect(Id::unique("Plugins"))).expect("Plugins window rect");
        assert!(win.min.x >= -1.0 && win.max.x <= screen.x + 1.0, "Plugins window {win:?} stays inside screen {screen:?}");

        for label in [
            "Enable local MCP control server",
            "Copy Command",
            "Configure All",
            "Copy Config",
            "Antigravity",
            "Claude Code",
            "Claude Desktop",
            "Codex",
        ] {
            let matching: Vec<&Node> = nodes.iter().filter(|n| n.label().or(n.value()) == Some(label) && n.bounds().is_some()).collect();
            assert!(!matching.is_empty(), "{label} is rendered on {screen:?}");
            for n in matching {
                let b = n.bounds().unwrap();
                assert!(
                    b.x0 as f32 >= win.min.x - 2.0 && b.x1 as f32 <= win.max.x + 2.0,
                    "{label} bounds {b:?} overflow window {win:?} on screen {screen:?}"
                );
            }
        }

        // Also verify the standalone Local MCP Server dialog on the same viewport.
        u.app.ui.plugins_window = false;
        u.app.ui.mcp_window = true;
        for _ in 0..3 {
            let _ = nodes_at(&mut u, screen);
        }
        let mcp_nodes = nodes_at(&mut u, screen);
        let mcp_win = u.ctx.memory(|m| m.area_rect(Id::unique("Local MCP Server"))).expect("Local MCP Server window rect");
        assert!(mcp_win.min.x >= -1.0 && mcp_win.max.x <= screen.x + 1.0, "Local MCP Server window {mcp_win:?} stays inside screen {screen:?}");
        for label in ["Copy Command", "Configure All", "Copy Config"] {
            let matching: Vec<&Node> = mcp_nodes.iter().filter(|n| n.label().or(n.value()) == Some(label) && n.bounds().is_some()).collect();
            assert!(!matching.is_empty(), "{label} is rendered in standalone dialog on {screen:?}");
            for n in matching {
                let b = n.bounds().unwrap();
                assert!(
                    b.x0 as f32 >= mcp_win.min.x - 2.0 && b.x1 as f32 <= mcp_win.max.x + 2.0,
                    "{label} bounds {b:?} overflow standalone window {mcp_win:?} on screen {screen:?}"
                );
            }
        }
    }
}

/// Verifies toggling the MCP server, resetting the port, and copying the CLI command from the MCP tab.
#[test]
fn mcp_tab_toggles_server_resets_port_and_copies_command() {
    let log = Arc::new(Mutex::new(McpLog::default()));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Installed;
    u.ctx.enable_accesskit();
    u.frame(vec![]);

    // Switch to the MCP tab via the tab strip.
    let mcp_tab = centre(&named(&mut u, "MCP")[0]);
    click(&mut u, mcp_tab);
    assert_eq!(u.app.ui.plugins_manage.tab, PluginsTab::Mcp);
    assert!(shows(&mut u, "Listening on 127.0.0.1:47800"));

    // Toggle the local MCP server on (from its opt-in `false` default) and verify Services::mcp_server_apply and save_prefs run.
    assert!(!u.app.session.prefs.mcp_enabled);
    let toggle = centre(&named(&mut u, "Enable local MCP control server")[0]);
    click(&mut u, toggle);
    assert!(u.app.session.prefs.mcp_enabled);
    assert_eq!(log.lock().unwrap().applied.last(), Some(&(true, 47800)));
    assert_eq!(log.lock().unwrap().saved.last().map(|p| p.mcp_enabled), Some(true));

    // Change the port, then click Reset to restore 47800.
    u.app.run("pref.mcp", json!({"port": 47911}));
    u.frame(vec![]);
    assert_eq!(u.app.session.prefs.mcp_port, 47911);
    let reset = centre(&named(&mut u, "Reset")[0]);
    click(&mut u, reset);
    assert_eq!(u.app.session.prefs.mcp_port, figcraft_engine::DEFAULT_MCP_PORT);

    // Click Copy Command and verify the toast confirmation.
    let copy_cmd = centre(&named(&mut u, "Copy Command")[0]);
    click(&mut u, copy_cmd);
    assert!(u.app.ui.toast.as_ref().is_some_and(|(t, _)| t.contains("Copied MCP command")), "{:?}", u.app.ui.toast);
}

/// Verifies that the Development tab displays and clears plugin execution console logs.
#[test]
fn development_tab_shows_and_clears_plugin_console_logs() {
    use base64::Engine as _;
    let mut s = Session::new();
    let wasm = wat::parse_str(
        r#"(module
            (import "figcraft" "log" (func $log (param i32 i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "hello from dev console")
            (func (export "figcraft_run") (param i32) (result i32)
                i32.const 0
                i32.const 22
                call $log
                i32.const 0))"#,
    )
    .unwrap();
    let manifest = json!({
        "id": "org.example.logger",
        "name": "Logger",
        "version": "1.0.0",
        "main": "l.wasm"
    });
    s.execute(
        "plugin.import",
        &json!({
            "manifest": manifest,
            "wasm": base64::engine::general_purpose::STANDARD.encode(&wasm),
        }),
    )
    .unwrap();
    s.execute("plugin.run", &json!({"id": "org.example.logger"})).unwrap();
    assert_eq!(s.plugins.history.len(), 1);

    let mut u = Ui::new(s);
    u.app.ui.plugins_window = true;
    u.app.ui.plugins_manage.tab = PluginsTab::Development;
    u.ctx.enable_accesskit();
    u.frame(vec![]);

    assert!(shows(&mut u, "hello from dev console"));
    let clear = centre(&named(&mut u, "Clear")[0]);
    click(&mut u, clear);
    assert!(u.app.session.plugins.history.is_empty());
}

/// First run: the server is off by default, so configuring a client turns it on (started and saved)
/// on the port the client was pointed at; when it's already on, nothing is restarted.
#[test]
fn configuring_a_client_turns_the_server_on() {
    let log = Arc::new(Mutex::new(McpLog { listening: Some(0), ..McpLog::default() }));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    assert!(!u.app.session.prefs.mcp_enabled);
    crate::dialogs::mcp_ui::serve_configured(&mut u.app, figcraft_engine::DEFAULT_MCP_PORT);
    assert!(u.app.session.prefs.mcp_enabled);
    assert_eq!(log.lock().unwrap().applied, vec![(true, figcraft_engine::DEFAULT_MCP_PORT)]);
    assert_eq!(log.lock().unwrap().saved.last().map(|p| p.mcp_enabled), Some(true));
    crate::dialogs::mcp_ui::serve_configured(&mut u.app, figcraft_engine::DEFAULT_MCP_PORT);
    assert_eq!(log.lock().unwrap().applied.len(), 1);
}

/// Started with `--control 7979` and the setting off, the dialog configures clients for 7979:
/// configuring one keeps that listener running (no rebind) and saves the server as on at 7979, so
/// the app listens there again after a restart without `--control`.
#[test]
fn configuring_a_client_keeps_the_control_port_it_was_pointed_at() {
    let log = Arc::new(Mutex::new(McpLog { listening: Some(7979), ..McpLog::default() }));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    crate::dialogs::mcp_ui::serve_configured(&mut u.app, 7979);
    assert!(log.lock().unwrap().applied.is_empty(), "the --control listener is left as it is");
    assert_eq!((u.app.session.prefs.mcp_enabled, u.app.session.prefs.mcp_port), (true, 7979));
    // A restart reads the saved preferences: they start the server on the client's port.
    let saved = log.lock().unwrap().saved.last().cloned().expect("the setting is saved");
    let restarted: figcraft_engine::Prefs = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    assert_eq!((restarted.mcp_enabled, restarted.mcp_port), (true, 7979));
    // Configuring again changes nothing.
    let saves = log.lock().unwrap().saved.len();
    crate::dialogs::mcp_ui::serve_configured(&mut u.app, 7979);
    let log = log.lock().unwrap();
    assert_eq!((log.applied.len(), log.saved.len()), (0, saves));
}

/// The setting is on at the port but the listener isn't running (its bind failed): configuring a
/// client starts it again instead of reporting a server nothing listens on.
#[test]
fn configuring_a_client_restarts_a_listener_that_failed_to_bind() {
    let log = Arc::new(Mutex::new(McpLog { listening: Some(0), ..McpLog::default() }));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    u.app.session.execute("pref.mcp", &serde_json::json!({"enabled": true, "port": 7979})).unwrap();
    assert!(crate::dialogs::mcp_ui::serve_configured(&mut u.app, 7979));
    assert_eq!(log.lock().unwrap().applied, vec![(true, 7979)]);
}

/// A `--control` listener on a port the setting can't hold: the failure is shown and reported, so
/// the dialog doesn't announce a client configured for a server that won't start next time.
#[test]
fn configuring_a_client_reports_a_port_that_cannot_be_saved() {
    let log = Arc::new(Mutex::new(McpLog { listening: Some(80), ..McpLog::default() }));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    assert!(!crate::dialogs::mcp_ui::serve_configured(&mut u.app, 80));
    assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains("1024")), "{:?}", u.app.ui.last_error);
    assert!(!u.app.session.prefs.mcp_enabled);
    let log = log.lock().unwrap();
    assert_eq!((log.applied.len(), log.saved.len()), (0, 0));
}

/// The port is taken by another program: the bind error is shown and the client isn't reported as
/// served. The setting stays on, so the next start tries the port again.
#[test]
fn configuring_a_client_reports_a_port_that_is_in_use() {
    let log = Arc::new(Mutex::new(McpLog { listening: Some(0), occupied: Some(7979), ..McpLog::default() }));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    assert!(!crate::dialogs::mcp_ui::serve_configured(&mut u.app, 7979));
    assert_eq!(log.lock().unwrap().applied, vec![(true, 7979)]);
    assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains("can't bind 127.0.0.1:7979")), "{:?}", u.app.ui.last_error);
}

/// `pref.mcp` sent through the control channel (the path the CLI bridge and an attached MCP client
/// take) moves the running listener and saves the setting, as the window's controls do.
#[test]
fn pref_mcp_over_the_control_channel_applies_to_the_running_server() {
    let log = Arc::new(Mutex::new(McpLog::default()));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    let ctx = egui::Context::default();
    let params = json!({"command": "pref.mcp", "params": {"enabled": true, "port": 47912}});
    crate::control::handle(&mut u.app, &ctx, "engine.execute", &params).unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.applied, vec![(true, 47912)]);
    assert_eq!(log.saved.last().map(|p| (p.mcp_enabled, p.mcp_port)), Some((true, 47912)));
}

/// Turning a stopped server on at a port another program holds fails the command, through the
/// control channel and the app alike. The setting is saved as asked, so the next start retries.
#[test]
fn a_failed_first_start_reports_the_bind_error() {
    let log = Arc::new(Mutex::new(McpLog { listening: Some(0), occupied: Some(7979), ..McpLog::default() }));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    let ctx = egui::Context::default();
    let params = json!({"command": "pref.mcp", "params": {"enabled": true, "port": 7979}});
    let err = crate::control::handle(&mut u.app, &ctx, "engine.execute", &params).unwrap_err();
    assert!(err.contains("can't bind 127.0.0.1:7979"), "{err}");
    assert_eq!(log.lock().unwrap().saved.last().map(|p| (p.mcp_enabled, p.mcp_port)), Some((true, 7979)));

    u.app.ui.last_error = None;
    assert!(u.app.run("pref.mcp", json!({"enabled": true, "port": 7979})).is_none());
    assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains("can't bind 127.0.0.1:7979")), "{:?}", u.app.ui.last_error);
    assert_eq!(u.app.session.prefs.mcp_port, 7979);
}

/// A move to a port another program holds keeps the server on its old port, and the saved setting
/// stays on that port too, so the next start doesn't lose the working server.
#[test]
fn a_failed_port_move_keeps_the_saved_port_on_the_running_server() {
    let log = Arc::new(Mutex::new(McpLog { occupied: Some(7979), ..McpLog::default() }));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(MockMcpServices(log.clone()));
    u.app.session.prefs.mcp_enabled = true;
    let ctx = egui::Context::default();
    let params = json!({"command": "pref.mcp", "params": {"enabled": true, "port": 7979}});
    let err = crate::control::handle(&mut u.app, &ctx, "engine.execute", &params).unwrap_err();
    assert!(err.contains("can't bind 127.0.0.1:7979"), "{err}");
    assert_eq!(u.app.session.prefs.mcp_port, 47800);
    assert_eq!(log.lock().unwrap().saved.last().map(|p| p.mcp_port), Some(47800));

    assert!(u.app.run("pref.mcp", json!({"port": 7979})).is_none());
    assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains("7979")), "{:?}", u.app.ui.last_error);
    assert_eq!(u.app.session.prefs.mcp_port, 47800);
}
