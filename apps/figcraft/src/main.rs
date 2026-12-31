//! FigCraft desktop app.
//!
//! Usage: `figcraft [--control <port>] [--fresh] [files…] [figcraft://join?…]` (an invite link
//! joins that live session; the app registers itself as the opener of such links:
//! `collab.registerLinks`). The windows and tabs from last time open again (unless Preferences ▸
//! Start on the Home screen; `--fresh`, or Shift held as the app starts, starts without them
//! once), and files and links given here open in front of them.
//!
//! `--control <port>` (or `FIGCRAFT_CONTROL_PORT`) starts a localhost JSON-lines control server:
//! `{"id":1,"method":"engine.execute","params":{"command":"shape.rectangle","params":{"x":0,"y":0,"width":100,"height":100}}}`
//! → `{"id":1,"ok":true,"result":{…}}`. Methods: `figcraft_ui_egui::control`.
//!
//! `--automation-read-root <dir>` / `--automation-write-root <dir>` (each repeatable) confine the
//! files the window and the control channel read and write (`figcraft_engine::file_access`); the
//! app's own folders (settings, recovery copies, installed plugins) and opening the files given on
//! the command line are not. A root that isn't an existing folder stops the app at startup, and so
//! does any flag the app doesn't know (a mistyped root flag must not start the app unconfined).
//! Confined, the app reaches no network, except that `--automation-allow-server <url>`
//! (repeatable) lets live sessions join, publish to and share on a server within that address.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

// A missing Windows GNU flag re-enables the COM error-info lookup that crashes while AccessKit
// reports a removed UI Automation node. Catch build configurations that drop the workaround.
#[cfg(all(target_os = "windows", target_env = "gnu", not(windows_slim_errors)))]
compile_error!("Windows GNU builds must set windows_slim_errors to keep UI Automation responsive");

mod agents;
#[cfg(target_os = "macos")]
mod apple_events;
mod args;
#[cfg(target_os = "macos")]
mod macos_vibrancy;
// The build script includes the same file for the icon and version it embeds.
#[cfg(test)]
mod build_channel;
mod build_flavor;
mod control_server;
mod cursor_theme;
mod file_watch;
mod gamepad;
mod graphics;
mod kept_ports;
mod launch_profile;
mod nightly_session;
mod process_identity;
mod profile_root;
mod projects_store;
mod recovery;
mod services;
mod sound;
mod start_shift;
mod startup;
mod user_name;
mod window_frame;
#[cfg(target_os = "linux")]
mod xwayland_pen;

#[cfg(all(test, target_os = "macos"))]
mod apple_events_tests;
#[cfg(test)]
mod args_tests;
#[cfg(test)]
mod graphics_tests;
#[cfg(test)]
mod projects_store_tests;
#[cfg(test)]
mod recovery_online_tests;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod restore_tests;
#[cfg(test)]
mod services_tests;
#[cfg(test)]
mod settings_dir_tests;
#[cfg(test)]
mod sound_tests;
#[cfg(test)]
mod startup_tests;

use std::sync::{Arc, Mutex};

use figcraft_engine::Session;
use figcraft_ui_egui::windows::with_app;
use figcraft_ui_egui::{ControlRequest, FigApp};
use serde_json::json;

/// The app state lives in [`figcraft_ui_egui::windows`] (other windows draw it too).
struct App {
    queue: Arc<Mutex<Vec<ControlRequest>>>,
    /// The control server `--control PORT` started, stopped when the app closes.
    control: Option<control_server::Running>,
    ctx_slot: Arc<Mutex<Option<egui::Context>>>,
    /// The window title last sent: a viewport command asks for another frame, so it's only sent
    /// when the title changes (sending it every frame kept an idle window redrawing).
    title: String,
    /// Shared with the services, which write the copies after a panic.
    recovery: recovery::Shared,
    files: Option<file_watch::Watch>,
    /// Keeps the custom title bar's undecorated windows borderless (Windows, #1343).
    window_frame: window_frame::WindowFrame,
    /// Documents and quit requests from Finder, the Dock and Open With.
    #[cfg(target_os = "macos")]
    apple_events: fmv_macos_events::Inbox,
    /// Native macOS menu bar (app menu with guarded Quit + Window menu for macOS tiling).
    #[cfg(target_os = "macos")]
    native_menu: Option<craft_menu::NativeMenu>,
    /// Native tab bar vibrancy and its last applied appearance.
    #[cfg(target_os = "macos")]
    vibrancy: Option<macos_vibrancy::Vibrancy>,
    /// The Nightly session record this window owns: finished on the controlled exit, where macOS
    /// ends the process and `run_native` never returns.
    nightly: crate::nightly_session::Shared,
    /// Set once this window drew the interrupted-session notice in a frame.
    nightly_notice: Arc<std::sync::atomic::AtomicBool>,
    /// The interrupted-session notice is queued but no frame has drawn it yet. Until one does, the
    /// earlier session's record stays for the next start to report (a renderer failure before the
    /// first frame must not acknowledge it).
    nightly_notice_pending: bool,
    /// When (app clock) the screens are looked up next.
    monitors_at: f64,
    /// The pen's reader for the main window; `ui` hands its pressure to the canvas.
    tablet: craft_tablet::egui::Tablet,
}

/// How often the screens are looked up, in frames drawn anyway (seconds).
const MONITORS_EVERY: f64 = 2.0;

/// The screens there are, `[x, y, width, height]` in the window's points, and each one's own
/// scale (the system's pixels a point there): restored windows open at their screen's scale.
fn monitors(frame: &eframe::Frame, pixels_per_point: f32) -> (Vec<[f32; 4]>, Vec<f32>) {
    let Some(window) = frame.winit_window().filter(|_| pixels_per_point.is_finite() && pixels_per_point > 0.0) else {
        return (Vec::new(), Vec::new());
    };
    let points = |px: f64| (px / f64::from(pixels_per_point)) as f32;
    window
        .available_monitors()
        .map(|m| {
            let (at, size) = (m.position(), m.size());
            (
                [points(f64::from(at.x)), points(f64::from(at.y)), points(f64::from(size.width)), points(f64::from(size.height))],
                m.scale_factor() as f32,
            )
        })
        .unzip()
}

impl eframe::App for App {
    #[cfg(target_os = "macos")]
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    /// Native eframe logic callback: store the first context, drain control requests, run
    /// guarded background work, poll macOS open events, handle close requests and title
    /// changes, and schedule recovery repaints on the app clock.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        {
            let mut slot = self.ctx_slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if slot.is_none() {
                *slot = Some(ctx.clone());
            }
        }
        let title = with_app(|fig| {
            // Before the first frame draws: restored windows open on the screens there are.
            let now = fig.now_secs();
            if now >= self.monitors_at {
                self.monitors_at = now + MONITORS_EVERY;
                let ppp = ctx.pixels_per_point();
                (fig.monitors, fig.monitor_scales) = monitors(frame, ppp);
                fig.monitors_ppp = Some(ppp);
            }
            control_server::drain_queue(&self.queue, &mut fig.control_queue);
            if let Some(files) = &mut self.files {
                figcraft_ui_egui::windows::guard(fig, ctx, |fig| files.poll(fig, ctx));
            }
            #[cfg(target_os = "macos")]
            if let Some(menu) = self.native_menu.as_mut() {
                let modal = ctx.memory(|m| m.top_modal_layer().is_some());
                menu.set_gate(craft_menu::Gate::default().modal(modal));
                let _ = menu.sync_with(&(), macos_menu_layout);
                for cmd in menu.take_clicks(ctx) {
                    figcraft_ui_egui::windows::guard(fig, ctx, |fig| figcraft_ui_egui::menus::invoke(fig, &cmd.id));
                }
            }
            // Phase-safe background work: control queues, autosave/recovery deadlines, live polling.
            // It runs on logic-only callbacks too, so it never reads UI input.
            figcraft_ui_egui::windows::guard(fig, ctx, |fig| fig.background_tick(ctx));
            #[cfg(target_os = "macos")]
            apple_events::poll(&self.apple_events, fig, ctx);
            fig.title()
        });
        // Window title follows the document.
        if let Some(title) = title
            && title != self.title
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        // Recovery deadlines use the same monotonic clock as the app's background work: a
        // logic-only tick leaves `ctx.input(i.time)` stale.
        if let Some(wait) = with_app(|fig| {
            let now = fig.now_secs();
            recovery::lock(&self.recovery).as_mut().and_then(|r| r.tick(&fig.session, now))
        })
        .flatten()
        {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        // Last: closing the main window asks about unsaved changes (and keeps the app running
        // while other windows are open), through the runtime's close path.
        with_app(|fig| fig.close_path(ctx));
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // First, so the pen's input is in the frame before anything reads or adds to it.
        self.tablet.raw_input_hook(ctx, raw_input);
        // winit gives an undecorated window its caption back when it changes the window's flags
        // (maximize, restore, ...): take it off again before the frame is laid out (#1343).
        self.window_frame.run();
        // A window that went in or out of full screen drops or regains the drop shadow that
        // left a line along the top of the screen (#3769).
        self.window_frame.sync_shadows(ctx, raw_input);
        #[cfg(target_os = "macos")]
        if let Some(menu) = self.native_menu.as_mut() {
            // Key equivalents go back to egui as key presses; clicks wait for `take_clicks` in
            // `logic`, after `set_gate`.
            menu.poll(ctx);
        }
        // Pointer and key events sent over the control channel (`ui.input`), for the window
        // about to draw.
        if let Some(events) = with_app(|fig| {
            fig.before_input_with_system_theme(ctx, raw_input.system_theme);
            #[cfg(target_os = "macos")]
            if let Some(vibrancy) = self.vibrancy.as_mut() {
                vibrancy.update_appearance(fig.is_dark());
            }
            figcraft_ui_egui::windows::take_input(fig, raw_input.viewport_id)
        }) {
            raw_input.events.extend(events);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        figcraft_ui_egui::framework::before_ui(&ctx, &*frame);
        services::parented(frame, || {
            with_app(|fig| {
                // The pen's pressure from craft-tablet's adapter, through the seam the web shell uses.
                fig.canvas.set_pen_pressure(craft_tablet::egui::pen_force(&ctx));
                figcraft_ui_egui::windows::guard(fig, &ctx, |fig| fig.ui(ui))
            })
        });
        // This frame drew the queued interrupted-session notice: the interruption is now reported.
        if self.nightly_notice_pending {
            self.nightly_notice_pending = false;
            self.nightly_notice.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn on_exit(&mut self) {
        // Agents and scripts can't reach a closing app: its connection file goes first.
        with_app(|fig| fig.agents = None);
        if let Some(control) = self.control.take() {
            control.stop();
        }
        // With the app out of reach (busy), its recovery copies stay for the next start.
        let copies = recovery::lock(&self.recovery).take();
        with_app(|fig| {
            services::shutdown(fig, services::config_dir().as_deref(), copies);
            // An update that waits for the app to close installs now: the app lives in a
            // thread-local, and the process can end without dropping it.
            fig.start_pending_update();
        });
        // The controlled exit: on macOS this is the only path that runs (Cmd+Q ends the process
        // inside AppKit after `on_exit`), so the Nightly session record is finished here. The
        // call after `run_native` is the no-op fallback for a start that created no window.
        crate::nightly_session::finish_once(&self.nightly, self.nightly_notice.load(std::sync::atomic::Ordering::Relaxed));
        // Everything is kept: end before the windows' teardown, where AppKit's Touch Bar support
        // throws on the content view AccessKit restores (craft-libs#3, #781).
        #[cfg(target_os = "macos")]
        std::process::exit(0);
    }
}

/// The Windows taskbar identity of the Nightly: distinct from stable's, so both can be open.
const NIGHTLY_WINDOW_ID: &str = "ai.storyteller.figcraft.nightly-v1";

/// The window and Wayland/X11 app id: the Nightly's own, so its window is not the stable app's.
fn window_app_id() -> &'static str {
    if launch_profile::current().is_nightly() { NIGHTLY_WINDOW_ID } else { "ai.storyteller.figcraft" }
}

/// Whether a desktop session can show a dialog (a headless run has no one to ask).
fn desktop_session() -> bool {
    cfg!(windows)
        || cfg!(target_os = "macos")
        || (cfg!(target_os = "linux") && ["DISPLAY", "WAYLAND_DISPLAY"].into_iter().any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty())))
}

fn initialize_nightly_identity() -> Result<(), String> {
    process_identity::initialize(build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1, NIGHTLY_WINDOW_ID)
}

/// Whether a refusal may also open a native message box. Standard error always carries the reason;
/// this only adds a box where one renders without the app's event loop. Never on macOS: rfd's alert
/// there needs the AppKit run loop this start has not reached, so a refused nightly launch hung in
/// an invisible modal instead of exiting (GridCraft Mac smoke, 2026-11-26).
fn refusal_dialog(flavor: build_flavor::BuildFlavor, desktop_session: bool, macos: bool) -> bool {
    build_flavor::needs_native_error(flavor, desktop_session) && !macos
}

/// Say why a launch profile was refused: in a dialog for a Nightly started from a Windows or
/// X11/Wayland desktop (its release build has no console), and on standard error in every case (macOS
/// included: a modal there before the event loop never appears). Always exits 2.
fn report_launch_profile_error(error: &str) -> ! {
    eprintln!("FigCraft launch profile: {error}");
    if refusal_dialog(build_flavor::COMPILED, desktop_session(), cfg!(target_os = "macos")) {
        if let Err(error) = initialize_nightly_identity() {
            eprintln!("FigCraft launch profile: {error}");
        } else {
            let _ = rfd::MessageDialog::new()
                .set_title("FigCraft Nightly")
                .set_description(error)
                .set_level(rfd::MessageLevel::Error)
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
        }
    }
    std::process::exit(2)
}

/// Whether `argv` begins with explicit `--launch-profile`/`--profile-root` flags followed
/// immediately by `--` (which `craft-nightly` strips from `passthrough_args`).
fn has_launcher_delimiter(argv: &[std::ffi::OsString]) -> bool {
    let mut i = 0;
    let mut saw_flag = false;
    while let Some(arg) = argv.get(i).and_then(|a| a.to_str()) {
        if arg == craft_nightly::LAUNCH_PROFILE_FLAG || arg == craft_nightly::PROFILE_ROOT_FLAG {
            saw_flag = true;
            i += 2;
        } else if arg.starts_with("--launch-profile=") || arg.starts_with("--profile-root=") {
            saw_flag = true;
            i += 1;
        } else {
            return saw_flag && arg == "--";
        }
    }
    false
}

/// Select the immutable launch profile before any startup service or side effect, and answer the
/// version query first: `None` means the query did (there is nothing left to start).
///
/// Stable keeps its arguments and its directory policy untouched; a Nightly build self-isolates
/// into `craft_nightly::canonical_profile_root("figcraft")` on direct launch or uses the
/// Launcher's `--launch-profile nightly-v1 --profile-root <dir>` override.
fn prepare_launch() -> Option<Vec<std::ffi::OsString>> {
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    let nightly_build = build_flavor::COMPILED == build_flavor::BuildFlavor::NightlyV1;
    // A bare version query must not resolve HOME or LOCALAPPDATA.
    if nightly_build && matches!(argv.as_slice(), [arg] if arg == "--version" || arg == "-V") {
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), "FigCraft {}", build_flavor::version(build_flavor::COMPILED, env!("FIGCRAFT_BUILT_VERSION")));
        return None;
    }
    let launcher_delimited = nightly_build && has_launcher_delimiter(&argv);
    let early = launch_profile::prepare(build_flavor::COMPILED, argv).unwrap_or_else(|error| report_launch_profile_error(&error.to_string()));
    if nightly_build && early.is_version_query() {
        // Before root validation, logging, the update helper, fonts or any window: a runner reads
        // this line and the process ends. Nothing else may be printed here.
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), "FigCraft {}", build_flavor::version(build_flavor::COMPILED, env!("FIGCRAFT_BUILT_VERSION")));
        return None;
    }
    if let Err(error) = initialize_nightly_identity() {
        report_launch_profile_error(&error);
    }
    if let Some(root) = launch_profile::current().root() {
        // Everything that names or finds the app now names the Nightly, from the first frame on.
        figcraft_ui_egui::channel::install_nightly(env!("FIGCRAFT_BUILT_VERSION"), option_env!("FIGCRAFT_BUILD_SHA"));
        // The suite's font store is shared with the stable app: the Nightly installs and reads its
        // fonts inside its own profile instead.
        figcraft_engine::fonts::download::use_store_dir(root.join("Fonts"));
        figcraft_engine::icons::use_dir(root.join("Icons"));
    }
    let args = if launcher_delimited {
        std::iter::once(std::ffi::OsString::from("--")).chain(early.passthrough_args).collect()
    } else {
        early.passthrough_args
    };
    Some(args)
}

fn open_startup_files(app: &mut FigApp, files: &[String]) {
    for path in files {
        app.run_user("file.open", json!({"path": path}));
    }
}

/// Start the desktop editor with native services, confined file watching and the optional
/// control channel; all document refreshes continue through the engine command interface.
fn main() -> eframe::Result {
    // The launch profile comes before the logger, the update helper, fonts and saved state.
    let Some(arguments) = prepare_launch() else { return Ok(()) };
    let nightly = launch_profile::current().is_nightly();
    // Windows: the update helper is a copy of this program started with `--finish-update`. The
    // Nightly has none: the Launcher owns its version.
    #[cfg(windows)]
    if !nightly
        && let Some(result) = craft_update::self_update::finish(&figcraft_ui_egui::UPDATE_APP, &std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        std::process::exit(i32::from(result.is_err()));
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = if nightly {
        // The launcher hands these over after `--`, which `parse` takes as file names verbatim (that
        // is what keeps a file called `--screenshot` a file). "Open with" and a drop onto the
        // launcher pass `file://` URLs (`%U`), so decode those here as a plain argument would be;
        // every other name stays exactly as given.
        arguments
            .iter()
            .map(|a| {
                let arg = a.to_string_lossy();
                match args::file_url_path(&arg) {
                    Some(path) => path,
                    None => arg.into_owned(),
                }
            })
            .collect()
    } else {
        std::env::args().skip(1).collect()
    };
    // A stable build answers `--version` anywhere, as it always did; the Nightly's forms were
    // answered before any startup effect (`prepare_launch`).
    if !nightly && args.iter().any(|a| a == "--version" || a == "-V") {
        println!(
            "FigCraft {}{}",
            env!("CARGO_PKG_VERSION"),
            option_env!("FIGCRAFT_BUILD_SHA").filter(|s| !s.is_empty()).map(|s| format!(" ({s})")).unwrap_or_default()
        );
        return Ok(());
    }
    let args = args::parse(&args);
    if let Some(flag) = args.unknown.first() {
        eprintln!(
            "FigCraft: unknown option {flag}\nUsage: figcraft [--control PORT] [--automation-read-root DIR]... [--automation-write-root DIR]... [--automation-allow-server URL]... [FILE | figcraft://join?...]..."
        );
        std::process::exit(2);
    }
    let roots = match args.roots() {
        Ok(r) => r.map(Arc::new),
        Err(e) => {
            eprintln!("FigCraft: {e}");
            std::process::exit(2);
        }
    };
    // Shift held as the app starts does what `--fresh` does, read once before any window opens.
    let fresh = start_shift::starts_fresh(args.fresh, start_shift::shift_held);
    // The control channel is the stable app's (agents, automation): a Nightly never opens one,
    // and never inherits the environment variable that would.
    let port = if nightly { None } else { args.control.or_else(|| std::env::var("FIGCRAFT_CONTROL_PORT").ok().and_then(|p| p.parse().ok())) };
    // System fonts: index them in the background, then wake the UI (an idle window draws no frames)
    // to lay text out again with them.
    let ctx_slot: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    // Wakes the window (once it is there) from another thread.
    let wake = |slot: &Arc<Mutex<Option<egui::Context>>>| {
        let slot = slot.clone();
        move || {
            if let Some(c) = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
                c.request_repaint();
            }
        }
    };
    let fonts_wake = wake(&ctx_slot);
    std::thread::spawn(move || {
        figcraft_text::scan_system_fonts();
        fonts_wake();
    });
    let mut session = Session::empty();
    // Live sessions: the network threads wake the window when something arrives.
    session.live.install(Box::new(figcraft_collab_net::NetLink::new(Arc::new(wake(&ctx_slot)))));
    // The preferences first: a file named on the command line opens where it was left and goes to
    // the top of the recent files, and they hold the online files a recovered document may be one of.
    let recovery = recovery::Shared::default();
    // A pen attached at start still opens the window through XWayland (#1180), where craft-tablet's
    // XInput2 reader gives it pressure. craft-tablet's native Wayland reader runs only with
    // `FIGCRAFT_NATIVE_WAYLAND=1` until it has been tried with a pen on GNOME and KDE.
    #[cfg(target_os = "linux")]
    let xwayland = xwayland_pen::opens_through_xwayland();
    #[cfg(not(target_os = "linux"))]
    let xwayland = false;
    let mut svc = services::Desktop::load(recovery.clone(), xwayland);
    svc.follow_system_dark(wake(&ctx_slot));
    if let Some(prefs) = svc.prefs.clone() {
        session.prefs = prefs;
        kept_ports::tell(&mut session);
    }
    session.template_store = svc.template_store();
    // The project library, or on a first run with it the recent design files to start from. It is
    // in place before the files named on the command line open, so they join it.
    session.projects = svc.projects.take().unwrap_or_else(|| projects_store::seeded(&session.prefs.recent_files));
    // Only a run with a settings folder keeps it: the `projects.*` commands refuse elsewhere.
    session.projects.kept = svc.has_settings();
    let projects_notice = svc.projects_notice.take();
    // A desktop run that holds no chosen name signs comments, board stickies and live sessions with
    // the system account's name rather than the default "You" ([`user_name`]). Asked here, where
    // what this run is stays known: whether it has a settings folder to keep a name in, and whether
    // an agent started it. Nothing has been commented or drawn yet, so the name is in place before
    // anything can be signed.
    use_system_user_name(&mut session, asks_for_user_name(svc.has_settings(), port.is_some()), user_name::system);
    if svc.prefs.is_none() {
        // A first start never signed anything as "You", so no "You" message is this profile's.
        session.prefs.was_default_name = false;
    }
    figcraft_engine::keymap::set_custom(&session.prefs.shortcuts);
    let first_run = svc.prefs.is_none() && args.join.is_none();
    // Initialise the interface language before opening files, as startup can now show an import
    // report or retry prompt just like File > Open.
    figcraft_ui_egui::i18n::set(&session.prefs.language, figcraft_ui_egui::Services::system_language(&svc).as_deref());
    let mut fig = FigApp::new(session, Box::new(svc));
    open_startup_files(&mut fig, &args.files);
    let session = &mut fig.session;
    let mut opened: Vec<u64> = session.docs.iter().map(|d| d.uid).collect();
    // Documents a crashed or killed run left unsaved come back; this run keeps its own copies.
    let recovery_root = services::config_dir().map(|d| d.join("Recovery"));
    let recovered = recovery_root.as_deref().map(|r| recovery::recover_all(r, session)).unwrap_or_default();
    let mut copies = recovery_root.as_deref().and_then(recovery::Recovery::start);
    // Copies of online files stay until their files arrive from their servers.
    if let Some(r) = copies.as_mut() {
        r.adopt(recovered.waiting);
    }
    *recovery::lock(&recovery) = copies;
    // Plugins installed from a server's plugin directory live with the user's settings.
    session.plugins.install_dir = services::config_dir().map(|d| d.join("Plugins"));
    // Every window rates plugins as the installation's one rater id, kept with the preferences.
    if let Some(dir) = services::config_dir() {
        session.plugins.rater_store =
            figcraft_engine::plugin_directory::SharedRater(Some(std::sync::Arc::new(move |mine: &str| services::keep_rater(&dir, mine))));
    }
    // Invite links open this app (Windows registers per user at run time; installed builds by
    // default, never a build from source unless asked). Registering is the stable app's, so a
    // Nightly links nothing and never touches the registration.
    if !nightly {
        session.live.links = figcraft_collab_net::links::system();
        session.invite_links_startup();
    }
    let mut failed_open = None;
    // The windows and tabs from last time; preferences kept before windows were have only the
    // open files.
    let saved_main = session.prefs.session.windows.first().cloned();
    let before: Vec<u64> = session.docs.iter().map(|d| d.uid).collect();
    let start = if saved_main.is_some() {
        services::start_session(services::config_dir().as_deref(), session, fresh)
    } else {
        if reopens_files(first_run, session.prefs.start_on_home || fresh) {
            for (path, e) in session.reopen_files() {
                log::error!("{path}: {e}");
                let name = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                failed_open = Some(format!("{name}: {e}"));
            }
        }
        services::Start::Fresh
    };
    // A file named on the command line stays in front.
    if let Some(i) = opened.last().and_then(|uid| session.docs.iter().position(|d| d.uid == *uid)) {
        session.active = i;
    }
    opened.extend(session.docs.iter().map(|d| d.uid).filter(|u| !before.contains(u)));
    // The home screen offers the last session after a run that didn't get through restoring it;
    // a restored online file on its way from its server is this run's file.
    let offered = start == services::Start::Guarded;
    if session.docs.is_empty() && opens_new_file(first_run, port.is_some()) && !offered && session.restore.joining().next().is_none() {
        let _ = session.execute("file.new", &json!({}));
    }
    if nightly {
        // The Launcher keeps the Nightly on the version it installed.
        fig.disable_updates();
    } else {
        fig.set_startup_update_check(true);
    }
    let own_roots = roots.clone();
    let files = file_watch::Watch::start(wake(&ctx_slot), roots.clone());
    fig.automation_roots = roots;
    fig.ui.home = offered;
    // Files named on the command line or reopened are the user's too: their missing fonts are
    // listed.
    fig.ui.font_checks = opened;
    fig.note_recovered(recovered.copies);
    fig.note_projects(projects_notice.as_ref());
    if let Some(message) = failed_open {
        fig.show_error(message);
    }
    if let Some(link) = &args.join {
        figcraft_ui_egui::live::open_invite(&mut fig, link);
    }
    let queue: Arc<Mutex<Vec<ControlRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let mut control = None;
    if let Some(p) = port {
        let (q, slot, events) = (queue.clone(), ctx_slot.clone(), fig.session.events.clone());
        match agents::serve_port(p, graphics::port_wait(), &mut |listener, token, roots| {
            control_server::serve_listener(listener, token, roots, q.clone(), slot.clone(), events.clone())
        }) {
            Ok(running) => {
                eprintln!("FigCraft control server listening on 127.0.0.1:{}", running.port());
                control = Some(running);
            }
            Err(e) => {
                log::error!("control server: {e}");
                eprintln!("FigCraft control server on port {p}: {e}");
            }
        }
    }
    let (agent_queue, agent_slot) = (queue.clone(), ctx_slot.clone());
    // Only a `--control` server that started manages the channel; one that failed leaves the window
    // to the launcher's switch.
    let control_port = control.as_ref().map(control_server::Running::port);
    let icon = services::window_icon();
    // The app id is the Wayland app_id and the X11 window class on Linux: the desktop entry's name
    // and StartupWMClass (FreeBSD's package matches the binary's name instead).
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(figcraft_ui_egui::channel::name())
        .with_app_id(window_app_id())
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([800.0, 500.0])
        .with_drag_and_drop(true)
        .with_transparent(cfg!(target_os = "macos"));
    // The main window opens where it was (the first frame moves it onto a screen if none shows it).
    // One kept with its screen's scale opens neither maximized nor full screen: the restore moves
    // it onto that screen first (the system may open it at another screen's scale), then it takes
    // its state.
    if let Some(w) = saved_main.filter(|_| start == services::Start::Restore) {
        if let Some([x, y, width, height]) = w.rect {
            viewport = viewport.with_position([x, y]).with_inner_size([width, height]);
        }
        if w.scale.is_none() {
            viewport = viewport.with_maximized(w.maximized).with_fullscreen(w.fullscreen);
        }
    }
    // Who draws the window frame is decided once, before the viewport is built, by the shared
    // craft-window crate (the rest of the Craft suite uses it too). On macOS the system frame is
    // kept with FigCraft's inset traffic lights; on Windows it is the system frame; on Linux the
    // decision follows the desktop: a Wayland compositor with server-side decorations (KDE, Sway,
    // Hyprland, COSMIC) or an X11 window manager keeps the native frame, while GNOME's Mutter —
    // which draws no server-side frame — leaves it to the app's own custom title bar. This replaces
    // the old bespoke xdg-decoration probe that always drew FigCraft's custom title bar on KDE.
    let frame = desktop_frame(xwayland);
    fig.ui.title_bar = title_bar_for(&frame);
    fig.ui.captions = captions_for(&frame);
    viewport = window_chrome(viewport, fig.ui.title_bar);
    let custom_titlebar = fig.ui.title_bar == figcraft_ui_egui::TitleBar::Custom;
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Wgpu, ..Default::default() };
    #[cfg(target_os = "linux")]
    if xwayland {
        use winit::platform::x11::EventLoopBuilderExtX11 as _;
        options.event_loop_builder = Some(Box::new(|builder| {
            builder.with_x11();
        }));
    }
    let graphics = graphics::Plan::configure(&mut options.wgpu_options);
    // Counts the frames drawn, which tells a window that failed starting up from one that ran.
    let window = ctx_slot.clone();
    figcraft_ui_egui::windows::install(fig);
    // Nightly session health: written before the window loop and finished on the controlled exit.
    // A secondary window of the same profile records nothing (no document names or diagnostics).
    let (nightly_record, health_warning) = match nightly_session::Session::begin_with_health(
        launch_profile::current().root(),
        env!("FIGCRAFT_BUILT_VERSION"),
        option_env!("FIGCRAFT_BUILD_SHA").filter(|sha| !sha.is_empty()),
    ) {
        Ok(state) => state,
        Err(error) => {
            log::warn!("Nightly session health is unavailable: {error}");
            (None, true)
        }
    };
    let previous_unclean = nightly_record.as_ref().is_some_and(nightly_session::Session::previous_unclean);
    let nightly_notice = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if previous_unclean || health_warning {
        let message = if previous_unclean {
            "The previous FigCraft Nightly session did not finish normally. You can report a problem from About. No diagnostics have been sent."
        } else {
            "FigCraft Nightly could not record its session health in its private profile. You can still edit, but detecting an abnormal exit is unavailable."
        };
        with_app(|fig| fig.toast(message));
    }
    // Acknowledged only when a frame draws the notice (`App::ui`), never by queueing it here.
    let nightly_notice_pending = previous_unclean;
    let nightly_record: nightly_session::Shared = Arc::new(Mutex::new(nightly_record));
    let exit_record = nightly_record.clone();
    let exit_notice = nightly_notice.clone();
    // Registered before the event loop starts, so it catches the Finder event that launched the app
    // as well as later ones. Lives until the event loop returns; the app creator only borrows it.
    #[cfg(target_os = "macos")]
    let apple_events = apple_events::AppleEvents::install();
    #[cfg(target_os = "macos")]
    let apple_events = &apple_events;
    let result = eframe::run_native(
        figcraft_ui_egui::channel::name(),
        options,
        Box::new(|cc| {
            // The UI runtime FigCraft's egui UI is hosted by, before the first pass.
            figcraft_ui_egui::framework::install(&cc.egui_ctx)?;
            if let Some(state) = &cc.wgpu_render_state {
                graphics.opened(&state.adapter.get_info())?;
            }
            with_app(|fig| fig.services.set_egui_context(&cc.egui_ctx));
            // Agents in the open window, through the person's consent in Preferences or, with the
            // suite's AI-MCP flag, the ArtCraft Launcher's switch: not in a Nightly, which never
            // opens the control channel; a window started with `--control` keeps that channel for
            // the whole run and takes no agents through the link.
            if !nightly {
                let ctx = cc.egui_ctx.clone();
                let switch = agents::switch(move || ctx.request_repaint());
                with_app(|fig| {
                    let sink = agents::Sink { queue: agent_queue.clone(), ctx: agent_slot.clone(), events: fig.session.events.clone() };
                    let link = agents::link(services::config_dir(), switch, own_roots.clone(), sink);
                    fig.agents = Some(match control_port {
                        Some(p) => link.launched_with_control(p),
                        None => link,
                    });
                });
            }
            // Install the macOS app and Window menus through craft-menu: Quit (⌘Q) still asks the app
            // before closing (#857), and registering the Window menu lets AppKit attach Move & Resize
            // (Fn+Ctrl+Arrow window tiling) and the live window list.
            #[cfg(target_os = "macos")]
            let native_menu = install_macos_menu(&cc.egui_ctx);
            let tablet = craft_tablet::egui::Tablet::start(&cc.egui_ctx, cc.winit_window().cloned(), craft_tablet::egui::Options::new("figcraft"));
            // Enable native macOS tab bar vibrancy.
            #[cfg(target_os = "macos")]
            let vibrancy = macos_vibrancy::install(cc);
            #[cfg(target_os = "macos")]
            cc.egui_ctx.data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique(figcraft_ui_egui::MACOS_VIBRANCY_ID),
                    vibrancy.is_some(),
                );
            });
            Ok(Box::new(App {
                queue,
                control,
                ctx_slot,
                title: String::new(),
                files,
                recovery,
                nightly: exit_record,
                nightly_notice: exit_notice,
                nightly_notice_pending,
                monitors_at: 0.0,
                tablet,
                // The custom title bar's undecorated window must stay borderless, or its caption
                // and border offset the content and the pointer on some Windows systems (#1343).
                window_frame: window_frame::WindowFrame::new(custom_titlebar),
                #[cfg(target_os = "macos")]
                apple_events: apple_events.connect(&cc.egui_ctx),
                #[cfg(target_os = "macos")]
                native_menu,
                #[cfg(target_os = "macos")]
                vibrancy,
            }))
        }),
    );
    let frames = window.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map_or(0, egui::Context::cumulative_frame_nr);
    // The fallback for a start that never reached `on_exit`; elsewhere the exit hook did it. It runs
    // before the graphics handoff: on Unix the fallback `exec`s the restarted window from inside
    // `graphics.finish`, so a record finished after it would never be written and the restarted
    // window would report an unclean exit (and a Windows restart races the lease instead). A
    // renderer handoff is a controlled completion (`nightly_session::complete`).
    nightly_session::finish_once(&nightly_record, nightly_notice.load(std::sync::atomic::Ordering::Relaxed));
    // Start again on other graphics, or say why instead of quitting silently: release builds on
    // Windows have no console. A handoff start does not reach the window here.
    graphics.finish(result, frames, port.is_some())
}

/// Whether the files open when the app last quit open again: not on a first run (no settings kept
/// yet), nor when the preference asks for the Home screen.
fn reopens_files(first_run: bool, start_on_home: bool) -> bool {
    !first_run && !start_on_home
}

/// With nothing open, whether the window starts in a new file rather than on the home screen: only
/// with a control port open (`--control`), whose callers expect a document to act on. A first run
/// shows the home screen's tips and templates whatever the port.
fn opens_new_file(first_run: bool, control: bool) -> bool {
    !first_run && control
}

/// Whether this start should ask the system for a name to sign work with ([`user_name`]): the run
/// has a settings folder, so a name taken now is kept with the preferences and never asked for
/// again, and it was not started for an agent (`--control`, `FIGCRAFT_CONTROL_PORT`), which has to
/// sign the same way on every machine. A machine that gives the app nowhere to keep anything
/// (`FIGCRAFT_CONFIG_DIR` set empty) asks nothing either. The browser build, `figcraft-cli` and the
/// commands over the control channel never come through here at all.
fn asks_for_user_name(settings: bool, control: bool) -> bool {
    settings && !control
}

/// The system account's name ([`user_name`]) as the name from Preferences, while that is still the
/// default: on a start before the person has named themselves, and on preferences saved back when
/// "You" was the only name there. `ask` is the caller's decision ([`asks_for_user_name`]), so no
/// part of this reads the environment and the tests cover both kinds of run. A name set in
/// Preferences ▸ Your name always wins, and the system is asked only until one is saved.
///
/// A blank stored name counts as that default too, because that is what `pref.userName` keeps:
/// clearing Preferences ▸ Your name puts the default back, there being no empty name to hold. So,
/// unlike WordCraft (#4368, where a name cleared in Options stays empty), a FigCraft name cleared
/// on a desktop start is filled from the account again; the name to keep is one typed there.
///
/// The name goes through `pref.userName`, as one typed in Preferences does, so it is cleaned the
/// same way: trimmed, control characters out, capped at `figcraft_engine::live::MAX_NAME`. That
/// command is not journaled and touches no document, so nothing becomes dirty and no undo step
/// appears, and a live session renames you at once, as typing the name does.
fn use_system_user_name(session: &mut Session, ask: bool, system: impl FnOnce() -> Option<String>) {
    let stored = session.prefs.user_name.trim();
    if !ask || !(stored.is_empty() || stored == figcraft_engine::cmd::comment::DEFAULT_AUTHOR) {
        return;
    }
    if let Some(name) = system()
        && let Err(e) = session.execute("pref.userName", &json!({"name": name}))
    {
        log::debug!("user name: the system's isn't usable: {e}");
    }
}

/// The window frame FigCraft starts with, decided by the shared craft-window crate so every Craft app
/// agrees on who draws the frame per desktop. The override variable is `FIGCRAFT_TITLEBAR`
/// (`app` / `system`). macOS keeps its inset traffic lights unchanged (craft-window returns the
/// desktop frame there); Windows keeps the system frame; on Linux the compositor/window manager
/// decides (KDE/Sway/Hyprland/COSMIC and X11 keep the native frame, GNOME gets the custom one).
/// A window opened through XWayland is an X11 window, which every desktop frames, GNOME's included.
fn desktop_frame(xwayland: bool) -> craft_window::Frame {
    let choice = craft_window::Choice::probe(craft_window::Prefix::new("FIGCRAFT"));
    if xwayland && choice.overridden().is_none() { craft_window::Frame::Desktop } else { choice.into_frame() }
}

/// Map craft-window's [`craft_window::Frame`] onto FigCraft's own [`figcraft_ui_egui::TitleBar`].
///
/// `Frame::App` means the app draws its own frame — FigCraft's custom title bar. `Frame::Desktop`
/// means the desktop draws it, but FigCraft keeps each platform's existing look there:
/// - macOS: the inset title bar with its traffic lights (`TitleBar::Inset`), unchanged.
/// - Windows: FigCraft's own custom title bar (`TitleBar::Custom`), unchanged — Windows never used
///   the plain native frame, and craft-window returning `Desktop` on Windows must not change that.
/// - Linux and the BSDs: the compositor's native frame (`TitleBar::Native`). This is the only
///   behaviour change: KDE and the other server-side-decoration compositors now keep their frame.
fn title_bar_for(frame: &craft_window::Frame) -> figcraft_ui_egui::TitleBar {
    use figcraft_ui_egui::TitleBar;
    match frame {
        craft_window::Frame::Desktop if cfg!(target_os = "macos") => TitleBar::Inset,
        // Windows kept FigCraft's own title bar before this change; keep it.
        craft_window::Frame::Desktop if cfg!(target_os = "windows") => TitleBar::Custom,
        craft_window::Frame::Desktop => TitleBar::Native,
        // The app draws the frame (GNOME's Wayland session, or a `FIGCRAFT_TITLEBAR=app` override).
        craft_window::Frame::App(_) => TitleBar::Custom,
    }
}

/// The window buttons FigCraft's own title bar draws: on Linux and the BSDs, where the app draws the frame only on a
/// desktop that leaves it to the app (GNOME), GNOME's round buttons in the desktop's `button-layout` (#2277);
/// elsewhere the Windows buttons, all three at the right.
fn captions_for(frame: &craft_window::Frame) -> craft_window::policy::Captions {
    use craft_window::policy::{CaptionFamily, Captions};
    match frame.layout() {
        Some(layout) if !cfg!(target_os = "windows") => Captions { family: CaptionFamily::Adwaita, layout: layout.clone() },
        _ => Captions { family: CaptionFamily::Windows, layout: craft_window::Layout::default() },
    }
}

fn window_chrome(viewport: egui::ViewportBuilder, title_bar: figcraft_ui_egui::TitleBar) -> egui::ViewportBuilder {
    use figcraft_ui_egui::TitleBar;
    match title_bar {
        TitleBar::Inset => viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false),
        TitleBar::Native => viewport.with_decorations(true),
        TitleBar::Custom => viewport.with_decorations(false),
    }
}

/// Minimal native macOS menu bar: the FigCraft app menu (About, Services, Hide, guarded Quit)
/// and AppKit's Window menu (Minimize, Zoom, Bring All to Front, plus OS-injected Move & Resize
/// window tiling).
#[cfg(target_os = "macos")]
fn macos_menu_layout() -> craft_menu::Layout {
    // The build channel's name, so the Nightly's menus say "FigCraft Nightly".
    let name = figcraft_ui_egui::channel::name();
    let mut bar = craft_menu::MenuBar::default();
    bar.menus.push(craft_menu::Menu::new(
        name,
        vec![craft_menu::Item::new("help.about", format!("About {name}")).role(craft_menu::ItemRole::About).into()],
    ));
    craft_menu::mac_layout(&bar, &craft_menu::LayoutOptions::new(name))
}

/// Install the native macOS app + Window menu bar, falling back to the app-only menu on failure.
#[cfg(target_os = "macos")]
fn install_macos_menu(ctx: &egui::Context) -> Option<craft_menu::NativeMenu> {
    let layout = macos_menu_layout();
    if let Some(menu) = craft_menu::mac::install(ctx, &layout.bar) {
        return Some(menu);
    }
    log::warn!("macOS menu bar: could not install Window menu; falling back to app menu only");
    if let Err(e) = craft_menu::mac::install_app_menu(ctx, figcraft_ui_egui::channel::name()) {
        log::warn!("app menu: kept winit's Quit, which ends the app without asking: {e}");
    }
    None
}

#[cfg(test)]
mod title_bar_tests {
    use figcraft_ui_egui::TitleBar;

    /// craft-window's app frame (GNOME's Wayland session, or a `FIGCRAFT_TITLEBAR=app` override)
    /// becomes FigCraft's custom title bar on every platform, and `window_chrome` then drops the
    /// decorations so FigCraft draws its own.
    #[test]
    fn the_app_frame_maps_to_the_custom_title_bar() {
        let layout = craft_window::Layout::default();
        let bar = super::title_bar_for(&craft_window::Frame::App(layout));
        assert_eq!(bar, TitleBar::Custom);
        let viewport = super::window_chrome(egui::ViewportBuilder::default(), bar);
        assert_eq!(viewport.decorations, Some(false));
    }

    /// The app frame's window-button layout reaches FigCraft's bar: GNOME's round buttons in the desktop's order on
    /// Linux (#2277), the Windows buttons on Windows; a desktop-drawn frame needs none of FigCraft's.
    #[test]
    fn the_app_frame_keeps_the_desktop_button_layout() {
        use craft_window::policy::CaptionFamily;
        let layout = craft_window::Layout::parse("close:");
        let captions = super::captions_for(&craft_window::Frame::App(layout.clone()));
        if cfg!(target_os = "windows") {
            assert_eq!(captions.family, CaptionFamily::Windows);
        } else {
            assert_eq!(captions.family, CaptionFamily::Adwaita);
            assert_eq!(captions.layout, layout);
        }
    }

    /// craft-window's desktop frame keeps each platform's existing look: macOS its inset traffic
    /// lights, Windows FigCraft's own custom title bar (unchanged), and Linux/BSD the compositor's
    /// native frame. The Linux case is the only behaviour change: KDE and the other
    /// server-side-decoration compositors now keep their native frame.
    #[test]
    fn the_desktop_frame_is_mapped_per_platform() {
        let bar = super::title_bar_for(&craft_window::Frame::Desktop);
        if cfg!(target_os = "macos") {
            assert_eq!(bar, TitleBar::Inset);
        } else if cfg!(target_os = "windows") {
            // Windows kept its own title bar before and must keep it now.
            assert_eq!(bar, TitleBar::Custom);
            let viewport = super::window_chrome(egui::ViewportBuilder::default(), bar);
            assert_eq!(viewport.decorations, Some(false));
        } else {
            assert_eq!(bar, TitleBar::Native);
            let viewport = super::window_chrome(egui::ViewportBuilder::default(), bar);
            assert_eq!(viewport.decorations, Some(true));
        }
    }

    /// macOS is untouched by this change: its inset title bar with the system traffic lights stays,
    /// and `window_chrome` still asks for the full-size content view rather than toggling the
    /// window decorations.
    #[test]
    #[cfg(target_os = "macos")]
    fn macos_keeps_its_inset_title_bar() {
        let bar = super::title_bar_for(&super::desktop_frame(false));
        assert_eq!(bar, TitleBar::Inset);
        let viewport = super::window_chrome(egui::ViewportBuilder::default(), bar);
        assert_eq!(viewport.fullsize_content_view, Some(true));
        assert_eq!(viewport.title_shown, Some(false));
    }
}

#[cfg(test)]
mod start_tests {
    use super::{opens_new_file, reopens_files};

    #[test]
    fn the_last_files_reopen_unless_the_home_preference_asks_or_on_a_first_run() {
        assert!(reopens_files(false, false), "by default");
        assert!(!reopens_files(false, true), "Home when the preference asks");
        assert!(!reopens_files(true, false), "a first run has nothing to reopen");
    }

    #[test]
    fn with_nothing_open_only_control_callers_start_in_a_new_file() {
        assert!(!opens_new_file(false, false), "the home screen, not an empty file");
        assert!(opens_new_file(false, true), "--control starts with a document");
        assert!(!opens_new_file(true, true), "a first run shows the home screen");
    }
}

#[cfg(test)]
mod refusal_dialog_tests {
    use super::refusal_dialog;
    use crate::build_flavor::BuildFlavor;

    #[test]
    fn a_refusal_never_blocks_on_a_modal_before_the_event_loop_on_macos() {
        assert!(refusal_dialog(BuildFlavor::NightlyV1, true, false), "a desktop refusal still shows the box where one renders");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, true, true), "macOS has no run loop yet: the modal would hang");
        assert!(!refusal_dialog(BuildFlavor::NightlyV1, false, false), "a headless session has no box");
        assert!(!refusal_dialog(BuildFlavor::Stable, true, false), "only a nightly refusal explains itself in a box");
    }
}

#[cfg(test)]
mod launcher_delimiter_tests {
    use std::ffi::OsString;

    use super::has_launcher_delimiter;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn recognizes_delimiter_immediately_after_nightly_header_flags() {
        assert!(has_launcher_delimiter(&args(&["--launch-profile", "nightly-v1", "--profile-root", "/tmp/p", "--", "a.figcraft"])));
        assert!(has_launcher_delimiter(&args(&["--launch-profile=nightly-v1", "--profile-root=/tmp/p", "--"])));
        assert!(!has_launcher_delimiter(&args(&["--launch-profile", "nightly-v1", "--profile-root", "/tmp/p", "a.figcraft", "--", "b.figcraft"])));
        assert!(!has_launcher_delimiter(&args(&["--launch-profile", "nightly-v1", "--profile-root", "/tmp/p"])));
        assert!(!has_launcher_delimiter(&args(&["--", "a.figcraft"])));
        assert!(!has_launcher_delimiter(&args(&[])));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_menu_tests {
    use craft_menu::{Builtin, MenuRole, Node, Standard};

    #[test]
    fn macos_menu_includes_app_menu_and_window_menu() {
        let layout = super::macos_menu_layout();
        assert!(layout.clashes.is_empty(), "unexpected shortcut clashes: {:?}", layout.clashes);

        let app_menu = layout.bar.menu(MenuRole::App).expect("macOS menu bar has an App menu");
        assert!(
            app_menu.children.iter().any(|n| matches!(n, Node::Item(it) if Builtin::of(&it.command) == Some(Builtin::Quit))),
            "App menu keeps craft-menu's guarded Quit item"
        );
        assert!(app_menu.children.iter().any(|n| matches!(n, Node::Item(it) if it.command.id == "help.about")), "App menu keeps About FigCraft");

        let window_menu = layout.bar.menu(MenuRole::Window).expect("macOS menu bar registers a Window menu for OS tiling");
        for kind in [Standard::Minimize, Standard::Zoom, Standard::BringAllToFront] {
            assert!(
                window_menu.children.iter().any(|n| matches!(n, Node::Standard { kind: k, .. } if *k == kind)),
                "Window menu missing standard item {kind:?}"
            );
        }
    }
}

#[cfg(test)]
mod system_name_tests {
    use figcraft_engine::Session;
    use serde_json::json;

    use super::{asks_for_user_name, use_system_user_name};

    /// The name comments are signed with until the user sets theirs.
    const DEFAULT: &str = figcraft_engine::cmd::comment::DEFAULT_AUTHOR;

    #[test]
    fn the_system_user_name_replaces_only_the_default() {
        let mut s = Session::new();
        use_system_user_name(&mut s, true, || Some(" Ada\u{7} Lovelace\n".into()));
        assert_eq!(s.prefs.user_name, "Ada Lovelace", "cleaned as a name typed in Preferences is");
        assert_eq!(figcraft_engine::live::display_name(&s.prefs), "Ada Lovelace", "and it names you in a live session");
        // A name chosen since, this run or an earlier one, is never asked over.
        let mut asked = false;
        use_system_user_name(&mut s, true, || {
            asked = true;
            Some("Grace Hopper".into())
        });
        assert!(!asked, "the system isn't asked once a name is there");
        assert_eq!(s.prefs.user_name, "Ada Lovelace");
    }

    #[test]
    fn a_name_from_preferences_wins_and_a_blank_one_counts_as_the_default() {
        let mut s = Session::new();
        s.execute("pref.userName", &json!({"name": "Grace Hopper"})).unwrap();
        let mut asked = false;
        use_system_user_name(&mut s, true, || {
            asked = true;
            Some("Ada Lovelace".into())
        });
        assert!(!asked, "a name the person set asks nothing");
        assert_eq!(s.prefs.user_name, "Grace Hopper");
        // Preferences saved before this change hold the default, and a hand-edited settings file
        // can hold nothing: both are the missing name the system fills.
        for stored in [DEFAULT, "", "   "] {
            let mut s = Session::new();
            s.prefs.user_name = stored.into();
            use_system_user_name(&mut s, true, || Some("Ada Lovelace".into()));
            assert_eq!(s.prefs.user_name, "Ada Lovelace", "{stored:?}");
        }
    }

    #[test]
    fn a_comment_signed_with_the_system_name_is_still_yours() {
        // Which comments are yours is the name in the message against the name in the preferences,
        // so taking the system's name signs and owns them like any other name.
        let mut s = Session::new();
        use_system_user_name(&mut s, true, || Some("Ada Lovelace".into()));
        let c = s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Mine"})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.doc().unwrap().comment(c).unwrap().first.author, "Ada Lovelace");
        s.execute("comment.edit", &json!({"id": c, "text": "Still mine"})).unwrap();
        s.execute("comment.delete", &json!({"id": c})).unwrap();
    }

    #[test]
    fn comments_saved_as_you_stay_mine_after_the_system_name_arrives() {
        // The upgrade regression: a file written under the old default keeps its authors on disk, and
        // its threads stay in the renamed person's Mine. Nothing more: a file can't say which "You"
        // wrote a message, so changing one still takes the name it was signed with.
        let dir = std::env::temp_dir().join(format!("figcraft-system-name-upgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("comments.figcraft").to_string_lossy().into_owned();

        let mut before = Session::new();
        let c = before.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Old note"})).unwrap()["id"].as_u64().unwrap();
        before.execute("comment.reply", &json!({"id": c, "text": "Old reply"})).unwrap();
        before.execute("file.saveAs", &json!({"path": path})).unwrap();

        let mut s = Session::new();
        use_system_user_name(&mut s, true, || Some("Ada Lovelace".into()));
        assert_eq!(s.prefs.user_name, "Ada Lovelace");
        s.execute("file.open", &json!({"path": path})).unwrap();
        let saved = s.doc().unwrap().comment(c).unwrap().clone();
        assert_eq!(saved.first.author, DEFAULT, "opening the file does not rewrite its author");
        assert_eq!(saved.replies[0].author, DEFAULT, "nor its replies");

        let mine = s.execute("comment.list", &json!({"page": "all", "filter": "mine"})).unwrap();
        assert!(mine["comments"].as_array().unwrap().iter().any(|comment| comment["id"] == c), "the old thread is Mine");
        assert!(s.execute("comment.edit", &json!({"id": c, "text": "Updated"})).is_err());
        assert!(s.execute("comment.delete", &json!({"id": c})).is_err());
        s.execute("comment.edit", &json!({"id": c, "text": "Updated", "author": DEFAULT})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_run_with_a_settings_folder_and_no_agent_asks() {
        assert!(asks_for_user_name(true, false), "a desktop run with somewhere to keep the name");
        assert!(!asks_for_user_name(false, false), "nowhere to keep a name");
        assert!(!asks_for_user_name(true, true), "--control: started for an agent");
        assert!(!asks_for_user_name(false, true), "neither a settings folder nor a person");
    }

    #[test]
    fn a_cleared_name_is_the_default_and_is_taken_from_the_account_again() {
        // Clearing Preferences ▸ Your name puts the default back (`pref.userName` has no empty name
        // to hold), so the next desktop start reads it as "no name chosen" and fills the account's.
        // WordCraft (#4368) keeps a cleared name empty; FigCraft has no cleared state to honour, so
        // the name to keep is one typed there.
        let mut s = Session::new();
        s.execute("pref.userName", &json!({"name": "Grace Hopper"})).unwrap();
        s.execute("pref.userName", &json!({"name": " "})).unwrap();
        assert_eq!(s.prefs.user_name, DEFAULT, "cleared: the default, not an empty name");
        use_system_user_name(&mut s, asks_for_user_name(true, false), || Some("Ada Lovelace".into()));
        assert_eq!(s.prefs.user_name, "Ada Lovelace", "the account names the run again");
        use_system_user_name(&mut s, asks_for_user_name(true, false), || Some("Someone Else".into()));
        assert_eq!(s.prefs.user_name, "Ada Lovelace", "and is never asked over a chosen name");
    }

    #[test]
    fn a_run_without_a_settings_folder_or_an_agents_run_never_asks() {
        for (settings, control, why) in [(false, false, "no settings folder"), (true, true, "started for an agent")] {
            let mut asked = false;
            let mut s = Session::new();
            use_system_user_name(&mut s, asks_for_user_name(settings, control), || {
                asked = true;
                Some("Ada Lovelace".into())
            });
            assert!(!asked, "{why}: no lookup at all");
            assert_eq!(s.prefs.user_name, DEFAULT, "{why}: the default signs");
        }
    }

    #[test]
    fn no_usable_system_name_keeps_the_default() {
        for system in [None, Some(String::new()), Some(" \t\n".into()), Some("\u{0}\u{1b}".into())] {
            let mut s = Session::new();
            use_system_user_name(&mut s, true, || system.clone());
            assert_eq!(s.prefs.user_name, DEFAULT, "{system:?}");
        }
    }
}
