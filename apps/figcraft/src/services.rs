//! Desktop services: native file dialogs, clipboard, URLs, persisted preferences.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use figcraft_engine::{Prefs, Session};
use figcraft_ui_egui::{DialogFuture, FigApp, Services};
use serde_json::{Value, json};

#[cfg(target_os = "macos")]
mod svg_clipboard;

pub struct Desktop {
    clipboard: Option<arboard::Clipboard>,
    #[cfg(test)]
    clipboard_files: Option<Vec<PathBuf>>,
    egui_ctx: Option<egui::Context>,
    /// Where the preferences live ([`config_dir`]).
    dir: Option<PathBuf>,
    pub prefs: Option<Prefs>,
    /// The project library read at startup (`None`: none yet), what to tell about it, why it
    /// must not be saved (its file is there but couldn't be read), and its file as last read or
    /// written ([`crate::projects_store::Baseline`]).
    pub projects: Option<figcraft_engine::projects::Projects>,
    pub projects_notice: Option<figcraft_ui_egui::ProjectsNotice>,
    projects_blocked: Option<String>,
    projects_baseline: crate::projects_store::Baseline,
    /// The system's reduce-motion setting (read in the background at startup).
    reduce_motion: Arc<AtomicBool>,
    /// The system's colour scheme ([`watch_system_dark`]): 0 unknown, 1 dark, 2 light.
    dark: Arc<AtomicU8>,
    /// The system's interface language (read at startup).
    language: Option<String>,
    /// Recovery copies of unsaved files (written at once after a panic).
    recovery: crate::recovery::Shared,
    /// The folder of the last file or folder a dialog picked, where the next one starts.
    last_folder: Arc<Mutex<Option<PathBuf>>>,
    /// Wayland can't bring a hidden pointer back ([`crate::cursor_theme::missing`]); an X11 window
    /// (XWayland included) can.
    no_cursor_theme: bool,
    /// Why the last save didn't keep the preferences ([`Services::prefs_not_saved`]).
    prefs_not_saved: Option<String>,
    /// The board timer's music ([`Services::loop_play`]).
    sound: crate::sound::Sound,
}

/// The settings folder's name in the platform folder, as it always was (the suite keeps existing
/// folder names), and craft-settings' app id: `FIGCRAFT_CONFIG_DIR` names another folder.
const APP_ID: &str = "FigCraft";

/// Where the preferences, recovery copies and installed plugins live ([`settings_dir`]), or the
/// Nightly's private profile.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_for(crate::launch_profile::current(), &craft_settings::Probe { platform_config_dir: platform_dir(), ..Default::default() })
}

/// The data root this launch uses: every piece of user state (the preferences and recent files,
/// the recovery copies, the installed plugins) hangs off it, so a Nightly build keeps all of it in
/// the profile the Launcher handed it and the stable app's folder is never read or written.
/// Stable resolves the folder exactly as it always did.
pub(crate) fn config_dir_for(profile: &crate::launch_profile::Profile, probe: &craft_settings::Probe) -> Option<PathBuf> {
    profile.root().map(Path::to_path_buf).or_else(|| settings_dir(probe))
}

/// The platform's config folder, read from the environment as before: `%APPDATA%` on Windows,
/// so a test's own `APPDATA` keeps the app away from the user's settings.
fn platform_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base
}

/// The settings folder by the suite's rules (craft-settings), from what `probe` sees:
/// `FIGCRAFT_CONFIG_DIR` (set but empty: none, nothing read or written); a `portable` file next
/// to the executable (next to the `.app` on macOS), which puts them in `config/` beside it; else
/// `FigCraft` in the platform folder, where they always were. A portable folder without
/// preferences yet starts with a copy of the platform folder's, so an existing copy that becomes
/// portable keeps its settings; the original stays for an installed app. No platform folder: none.
pub(crate) fn settings_dir(probe: &craft_settings::Probe) -> Option<PathBuf> {
    use craft_settings::{Location, Portable, Rule};
    let resolved = craft_settings::paths::resolve(APP_ID, &Portable::DEFAULT, &Location::Auto, probe);
    match (&resolved.rule, &resolved.dir, &probe.platform_config_dir) {
        (Rule::Portable, Some(dir), Some(platform)) => seed(dir, &platform.join(APP_ID)),
        // The current directory instead: settings would follow wherever the app was started.
        (Rule::Fallback, ..) => return None,
        _ => {}
    }
    resolved.dir
}

/// Copy `from`'s preferences into the folder `to` when it has none (owner-only, as written).
fn seed(to: &Path, from: &Path) {
    let (target, source) = (to.join(STATE), from.join(STATE));
    if target.exists() || !source.is_file() {
        return;
    }
    let copied = std::fs::read(&source).and_then(|bytes| std::fs::create_dir_all(to).and_then(|()| write_private(&target, &bytes)));
    match copied {
        Ok(()) => log::info!("preferences: copied {} into the portable folder {}", source.display(), to.display()),
        Err(e) => log::warn!("preferences: couldn't copy them into the portable folder {}: {e}", to.display()),
    }
}

impl Desktop {
    /// `x11_window`: the window opens through X11 even on a Wayland session (the pen, #1180).
    pub fn load(recovery: crate::recovery::Shared, x11_window: bool) -> Self {
        #[cfg(target_os = "macos")]
        svg_clipboard::prune_old_copies();
        let mut svc = Self::load_from(config_dir(), recovery);
        svc.no_cursor_theme = !x11_window && crate::cursor_theme::missing();
        svc
    }

    /// With the preferences kept in `dir`.
    pub fn load_from(dir: Option<PathBuf>, recovery: crate::recovery::Shared) -> Self {
        let state = dir.as_deref().map_or_else(|| json!({}), read_state);
        let prefs = state.get("prefs").and_then(|p| serde_json::from_value::<Prefs>(p.clone()).ok()).map(|mut p| {
            // Recent files lived next to the preferences before they moved into them.
            if p.recent_files.is_empty()
                && let Some(old) = state.get("recents").and_then(Value::as_array)
            {
                p.recent_files = old.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
            }
            p.recent_files.truncate(figcraft_engine::cmd::file::MAX_RECENT);
            p
        });
        let loaded = dir.as_deref().map(crate::projects_store::read).unwrap_or_default();
        let reduce_motion = Arc::new(AtomicBool::new(false));
        let flag = reduce_motion.clone();
        std::thread::spawn(move || flag.store(system_reduce_motion(), Ordering::Relaxed));
        let dark = Arc::new(AtomicU8::new(DARK_UNKNOWN));
        Self {
            clipboard: arboard::Clipboard::new().ok(),
            #[cfg(test)]
            clipboard_files: None,
            egui_ctx: None,
            dir,
            prefs,
            projects: loaded.projects,
            projects_notice: loaded.notice,
            projects_blocked: loaded.blocked,
            projects_baseline: loaded.baseline,
            reduce_motion,
            dark,
            language: system_language(),
            recovery,
            last_folder: Arc::default(),
            no_cursor_theme: false,
            prefs_not_saved: None,
            sound: Default::default(),
        }
    }

    /// Whether this run has a settings folder to read preferences from and keep them in
    /// ([`config_dir`]; they may not be there yet, on a first start).
    pub fn has_settings(&self) -> bool {
        self.dir.is_some()
    }

    /// Where your board templates are kept: the settings folder's preferences, if there is one
    /// ([`change_templates`]).
    pub fn template_store(&self) -> Option<figcraft_engine::board_own_templates::Store> {
        let dir = self.dir.clone()?;
        Some(std::sync::Arc::new(move |change: &mut dyn FnMut(Vec<Value>) -> figcraft_engine::Result<Vec<Value>>| change_templates(&dir, change)))
    }

    /// winit reports no system theme on Linux and the BSDs: there the freedesktop colour scheme
    /// answers instead, read once and then watched in the background, calling `wake` when it
    /// changes (an idle window draws no frames). Elsewhere this does nothing.
    pub fn follow_system_dark(&self, wake: impl Fn() + Send + 'static) {
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Err(e) = std::thread::Builder::new().name("figcraft-theme".into()).spawn({
            let dark = self.dark.clone();
            move || watch_system_dark(&dark, &wake)
        }) {
            log::info!("colour scheme: can't start the watcher: {e}");
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let _ = wake;
    }
}

/// The system's preferred interface languages, most preferred first, comma-separated
/// ("nl-NL,de-DE,en-US"): Windows' language list, macOS's AppleLanguages, `LANGUAGE` and the
/// locale variables elsewhere. The UI shows the first language in the list that has a catalog.
/// Windows keeps only its first preferred language (and English when it has no catalog): that
/// list is also the input-language list, so a language added for a keyboard (Deutsch on a Polish
/// system) must not decide the interface language.
fn system_language() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        windows::System::UserProfile::GlobalizationPreferences::Languages()
            .and_then(|l| l.GetAt(0))
            .map(|s| s.to_string())
            .inspect_err(|e| log::info!("language: can't read the system languages: {e}"))
            .ok()
    }
    // `defaults` prints a list: ( "es-ES", en ).
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("defaults").args(["read", "-g", "AppleLanguages"]).output().ok()?;
        let list: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .split(['(', ',', ')'])
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Some(list.join(","))
    }
    // gettext's `LANGUAGE` priority list ("fr:de"), then the locale ("fr_FR.UTF-8").
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty() && v != "C" && v != "POSIX");
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(var);
        let list: Vec<String> = var("LANGUAGE").map(|l| l.replace(':', ",")).into_iter().chain(locale).collect();
        (!list.is_empty()).then(|| list.join(","))
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

/// Whether the system's accessibility settings ask for reduced motion: Windows' animation
/// effects (`UISettings.AnimationsEnabled`), macOS's Reduce motion, GNOME's animations.
fn system_reduce_motion() -> bool {
    #[cfg(target_os = "windows")]
    {
        match windows::UI::ViewManagement::UISettings::new().and_then(|s| s.AnimationsEnabled()) {
            Ok(on) => !on,
            Err(e) => {
                log::info!("reduce motion: can't read the animation setting: {e}");
                false
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        command_says("defaults", &["read", "com.apple.universalaccess", "reduceMotion"], "1")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        command_says("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"], "false")
    }
    #[cfg(not(any(windows, unix)))]
    {
        false
    }
}

/// Whether `program args` runs and prints `want` (trimmed).
#[cfg(unix)]
fn command_says(program: &str, args: &[&str], want: &str) -> bool {
    std::process::Command::new(program)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == want)
}

/// [`Desktop::dark`]: the colour scheme is unknown, dark, or light.
const DARK_UNKNOWN: u8 = 0;
const DARK_DARK: u8 = 1;
const DARK_LIGHT: u8 = 2;

#[cfg(all(unix, not(target_os = "macos")))]
const PORTAL: &str = "org.freedesktop.portal.Desktop";
#[cfg(all(unix, not(target_os = "macos")))]
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// The desktop's colour scheme through the freedesktop settings portal
/// (`org.freedesktop.appearance` / `color-scheme`: 1 dark, 2 light, 0 no preference, which is
/// light), read once and then watched for changes, each one calling `wake`. Without a session bus
/// or a portal the scheme stays unknown and the UI keeps its light fallback.
#[cfg(all(unix, not(target_os = "macos")))]
fn watch_system_dark(dark: &AtomicU8, wake: &dyn Fn()) {
    use zbus::zvariant::Value;
    const SETTINGS: &str = "org.freedesktop.portal.Settings";
    const APPEARANCE: &str = "org.freedesktop.appearance";
    // `Read` (portals before 1.17, which lack `ReadOne`) wraps the value in one more variant.
    let scheme = |v: &Value| match v {
        Value::U32(x) => *x,
        Value::Value(inner) => match **inner {
            Value::U32(x) => x,
            _ => 0,
        },
        _ => 0,
    };
    let store = |v: u32| {
        let new = match v {
            1 => DARK_DARK,
            2 => DARK_LIGHT,
            _ => DARK_UNKNOWN,
        };
        if dark.swap(new, Ordering::Relaxed) != new {
            wake();
        }
    };
    let Ok(conn) = zbus::blocking::connection::Builder::session().and_then(|b| b.build()) else {
        log::info!("colour scheme: no session bus: the system theme isn't followed");
        return;
    };
    let read = |method: &str| -> zbus::Result<u32> {
        let reply = conn.call_method(Some(PORTAL), PORTAL_PATH, Some(SETTINGS), method, &(APPEARANCE, "color-scheme"))?;
        let body = reply.body();
        Ok(scheme(&body.deserialize::<Value>()?))
    };
    match read("ReadOne").or_else(|_| read("Read")) {
        Ok(v) => store(v),
        Err(e) => log::info!("colour scheme: can't read the system setting: {e}"),
    }
    let watch = || -> zbus::Result<()> {
        let rule =
            zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(PORTAL)?.interface(SETTINGS)?.member("SettingChanged")?.build();
        for msg in zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(8))? {
            let msg = msg?;
            let body = msg.body();
            let (namespace, key, value) = match body.deserialize::<(String, String, Value<'_>)>() {
                Ok(signal) => signal,
                Err(e) => {
                    log::debug!("colour scheme: ignoring a setting change that doesn't parse: {e}");
                    continue;
                }
            };
            if namespace == APPEARANCE && key == "color-scheme" {
                store(scheme(&value));
            }
        }
        Ok(())
    };
    if let Err(e) = watch() {
        log::info!("colour scheme: can't watch the system setting: {e}");
    }
}

/// The command that opens `file` in PhotoCraft: the program `CRAFT_PHOTOCRAFT_BIN` names (the
/// suite's override), else the one its installer registered (Windows), its app bundle (macOS) or
/// `photocraft` on the `PATH`. `None` when it isn't installed.
fn photocraft_command(file: &Path) -> Option<std::process::Command> {
    let program = match std::env::var_os("CRAFT_PHOTOCRAFT_BIN") {
        Some(bin) => PathBuf::from(bin),
        #[cfg(windows)]
        None => {
            use winsafe::{HKEY, RegistryValue, co};
            let key = r"Applications\photocraft.exe\shell\open\command";
            let RegistryValue::Sz(open) = HKEY::CLASSES_ROOT.RegGetValue(Some(key), None, co::RRF::RT_REG_SZ).ok()? else { return None };
            PathBuf::from(registered_program(&open)?)
        }
        #[cfg(target_os = "macos")]
        None => {
            let home = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications"));
            let app = [Some(PathBuf::from("/Applications")), home].into_iter().flatten().map(|d| d.join("PhotoCraft.app")).find(|a| a.is_dir())?;
            let mut c = std::process::Command::new("open");
            c.arg("-a").arg(app).arg(file);
            return Some(c);
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        None => PathBuf::from("photocraft"),
    };
    let mut c = std::process::Command::new(program);
    c.arg(file);
    Some(c)
}

/// The program of a registered open command (`"C:\…\photocraft.exe" "%1"`).
#[cfg(any(test, windows))]
fn registered_program(command: &str) -> Option<&str> {
    let command = command.trim_start();
    let program = match command.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => command.split_whitespace().next()?,
    };
    (!program.is_empty()).then_some(program)
}

/// Show `path` in the file manager, off this thread: the desktop may be slow to answer and the
/// file manager keeps running.
fn reveal(path: &Path) -> std::io::Result<()> {
    let path = path.to_path_buf();
    let show = move || {
        if let Err(e) = show_in_file_manager(&path) {
            log::warn!("show in folder: {}: {e}", path.display());
        }
    };
    std::thread::Builder::new().name("figcraft-reveal".into()).spawn(show).map(|_| ())
}

/// `path` selected in Finder and Explorer, and through the desktop portal where there is one;
/// otherwise its folder. A sandboxed app has to ask the portal: a file picked there lives at
/// `/run/user/…/doc/<id>/<name>`, and opening that folder opens the document itself, in whatever
/// app takes its type (#1701).
fn show_in_file_manager(path: &Path) -> std::io::Result<()> {
    #[cfg(all(unix, not(target_os = "macos")))]
    if shown_by_portal(path, open_directory) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    };
    #[cfg(windows)]
    let mut command = {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        let mut c = std::process::Command::new("explorer");
        c.arg(arg);
        c
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let mut command = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };
    // Waited for so it leaves no zombie.
    command.spawn()?.wait().map(|_| ())
}

/// Whether `portal`, handed `path` itself opened (not its folder), took it.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn shown_by_portal(path: &Path, portal: impl FnOnce(&std::fs::File) -> Result<(), String>) -> bool {
    let shown = std::fs::File::open(path).map_err(|e| e.to_string()).and_then(|f| portal(&f));
    if let Err(e) = &shown {
        log::info!("show in folder: the portal didn't take it ({e}); opening the folder");
    }
    shown.is_ok()
}

/// The portal's `OpenDirectory` (version 3 of `org.freedesktop.portal.OpenURI`): the file manager
/// opens on the folder holding `file`, with it selected.
#[cfg(all(unix, not(target_os = "macos")))]
fn open_directory(file: &std::fs::File) -> Result<(), String> {
    use zbus::zvariant::{Fd, Value};
    const OPEN_URI: &str = "org.freedesktop.portal.OpenURI";
    let conn = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    let body = ("", Fd::from(file), std::collections::HashMap::<&str, Value<'_>>::new());
    conn.call_method(Some(PORTAL), PORTAL_PATH, Some(OPEN_URI), "OpenDirectory", &body).map(|_| ()).map_err(|e| e.to_string())
}

/// The preferences' file in the config folder, and the most it holds.
const STATE: &str = "state.json";
const MAX_STATE: u64 = 64 << 20;

/// What `dir`'s preferences file holds, or an empty object. A file this large isn't one the app
/// wrote: nothing waits on it.
fn read_state(dir: &Path) -> Value {
    try_read_state(dir).unwrap_or_else(|why| {
        log::warn!("preferences: {why}");
        json!({})
    })
}

/// What `dir`'s preferences file holds, an empty object when there is none, or why it can't be read.
fn try_read_state(dir: &Path) -> Result<Value, String> {
    let path = dir.join(STATE);
    let len = match std::fs::metadata(&path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(format!("can't stat the file: {:?}", e.kind())),
    };
    if len > MAX_STATE {
        return Err(format!("the file takes {} MB, more than the {} MB that can be read", len >> 20, MAX_STATE >> 20));
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(format!("can't read the file: {:?}", e.kind())),
    };
    serde_json::from_str(&text).map_err(|e| format!("the file isn't valid JSON: {e}"))
}

/// This run's recent files, then the ones another app window kept in `on_disk` since this run read
/// it, except those this run removed (#3029): each window keeps the list it read at start.
fn merged_recents(prefs: &Prefs, on_disk: &Value) -> Vec<String> {
    let mut recents = prefs.recent_files.clone();
    let theirs = on_disk.pointer("/prefs/recent_files").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    for path in theirs {
        if !recents.iter().any(|r| r == path) && !prefs.forgotten_recents.iter().any(|r| r == path) {
            recents.push(path.to_string());
        }
    }
    recents.truncate(figcraft_engine::cmd::file::MAX_RECENT);
    recents
}

/// The mark kept in the config folder while the last session is being restored: one left behind
/// means the run that wrote it never got through restoring (it crashed, or was killed).
const RESTORING: &str = "restoring";

/// Put up or take down the restoring mark in `dir`.
pub fn mark_restoring(dir: &Path, on: bool) {
    let mark = dir.join(RESTORING);
    let done = if on { std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&mark, b"")) } else { std::fs::remove_file(&mark) };
    if let Err(e) = done
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("session restore: couldn't update {}: {e}", mark.display());
    }
}

/// How this run starts.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    /// The windows and tabs from last time open again.
    Restore,
    /// Without them: Preferences ▸ Start on the Home screen, `--fresh`, or there were none.
    Fresh,
    /// Without them, on the home screen, which offers them: the last run didn't get through
    /// restoring.
    Guarded,
}

/// Decide how to start and get the session ready for it: the last run's windows and tabs open
/// again (`session.restore`, with the restoring mark up until the interface says it settled),
/// or stay on offer (`session.restore` later, the home screen's button) when this run starts
/// without them. A mark left by the last run means it never got through: this run doesn't try
/// again by itself.
pub fn start_session(dir: Option<&Path>, session: &mut Session, fresh: bool) -> Start {
    let crashed = dir.is_some_and(|d| d.join(RESTORING).exists());
    if let Some(d) = dir.filter(|_| crashed) {
        mark_restoring(d, false);
    }
    let saved = session.prefs.session.clone();
    if saved.windows.is_empty() {
        return Start::Fresh;
    }
    if crashed || fresh || session.prefs.start_on_home {
        session.restore.last = Some(saved);
        return if crashed { Start::Guarded } else { Start::Fresh };
    }
    if let Some(d) = dir {
        mark_restoring(d, true);
    }
    if let Err(e) = session.execute("session.restore", &json!({})) {
        log::error!("session restore: {e}");
    }
    Start::Restore
}

/// Everything quitting keeps, all done when it returns (macOS then ends the process): the
/// preferences in `dir` with the files open now, which the next start reopens, and where each was
/// left, this run's recovery copies ([`Recovery::quit`](crate::recovery::Recovery::quit))
/// and the live sessions' ends (one this app hosts tells everyone and stops; a joined one leaves).
pub fn shutdown(app: &mut FigApp, dir: Option<&Path>, recovery: Option<crate::recovery::Recovery>) {
    app.session.remember_open_files();
    app.session.remember_views();
    // A quit that keeps this run's copies ([`Recovery::quit`](crate::recovery::Recovery::quit))
    // keeps their tabs too, in their places: the next start reopens them where they were.
    let discard_copies = app.ui.quit && !app.ui.kept_unsaved;
    // Hold the run lock until the preferences that name its copies are on disk.
    let copies = recovery.and_then(|r| r.quit(&app.session, discard_copies));
    if let Some((r, kept)) = &copies
        && let Some(run) = r.run_name()
    {
        let s = &app.session;
        let deferred = s.restore.last.as_ref().filter(|last| {
            s.docs.iter().all(|d| {
                d.recovered_from.as_ref().is_some_and(|key| {
                    last.windows.iter().flat_map(|w| &w.tabs).any(|tab| match &d.path {
                        Some(path) => tab.path.as_ref() == Some(path),
                        None => kept.contains(&d.uid) && tab.recovery.as_ref() == Some(key),
                    })
                })
            })
        });
        app.session.prefs.session = if let Some(mut last) = deferred.cloned() {
            // Only the offer's recovered documents are open. Keep its layout and point every
            // tab of each copied document (including its branches) at this run's copy.
            for key in last.windows.iter_mut().flat_map(|w| &mut w.tabs).filter_map(|tab| tab.recovery.as_mut()) {
                if let Some(d) = s.docs.iter().find(|d| d.recovered_from.as_ref() == Some(key) && kept.contains(&d.uid)) {
                    *key = figcraft_engine::restore::recovery_key(run, d.uid);
                }
            }
            last
        } else {
            figcraft_ui_egui::restore::snapshot(app, Some((run, kept)))
        };
    }
    if let Some(dir) = dir {
        // Quitting: nobody is left to tell, the log has it.
        let _ = write_prefs(dir, &app.session.prefs);
        // A normal quit: whatever was being restored, this run got through it.
        mark_restoring(dir, false);
    }
    // The library is kept as it changes; whatever is left unsaved is kept now. Closing the last
    // window asked first when it couldn't be (`FigApp::projects_kept_for_quit`).
    if app.session.projects.unsaved {
        match app.services.save_projects(&app.session.projects, false) {
            Ok(()) => app.session.projects.unsaved = false,
            Err(e) => log::warn!("projects: not kept when quitting: {e:?}"),
        }
    }
    drop(std::mem::take(&mut app.session.live));
}

/// Write `prefs` to `dir` atomically (a temporary file renamed over the old one: a crash leaves
/// either version whole). They hold online owner tokens, so on Unix only the owner can read them.
/// The recent files are merged with the ones on disk ([`merged_recents`]), and the agent consent
/// saved there stays unless `prefs` holds a newer change of it ([`Prefs::connect_agents_at`]):
/// another app window's older copy never brings back consent the person took back, however often
/// that window saves. Your board templates stay as the file holds them ([`change_templates`] keeps
/// them). Reading, merging and writing hold a lock on
/// `state.json.lock`, so saves from several app processes at once take turns and none writes over a
/// change it didn't read. A save that can't take the lock, finds a file it can't read, or that would
/// be too large to read back, writes nothing. Each failure is logged and returned.
pub(crate) fn write_prefs(dir: &Path, prefs: &Prefs) -> Result<(), String> {
    let lock = lock_state(dir).map_err(|e| {
        let why = format!("couldn't lock them in {} for saving: {e}", dir.display());
        log::warn!("preferences: {why}");
        why
    })?;
    let tmp = dir.join("state.json.tmp");
    // Preferences that can't be read stay as they are: this window's copy never replaces them.
    let on_disk = try_read_state(dir).map_err(|why| {
        let why = format!("not saved over a file that can't be read: {why}");
        log::warn!("preferences: {why}");
        why
    })?;
    let mut kept = json!(prefs);
    kept["recent_files"] = json!(merged_recents(prefs, &on_disk));
    // The installation's plugin rater id, once kept, stays: a window that read the preferences
    // before it was made (or made its own meanwhile) never replaces or drops it ([`keep_rater`]).
    if let Some(id) = kept_rater(&on_disk) {
        kept["plugin_rater"] = json!(id);
    }
    let saved_at = on_disk.pointer("/prefs/connectAgentsAt").and_then(Value::as_u64);
    if prefs.connect_agents_at <= saved_at
        && let Some(kept) = kept.as_object_mut()
    {
        for key in ["connectAgents", "connectAgentsAt"] {
            match on_disk.pointer(&format!("/prefs/{key}")) {
                Some(saved) => kept.insert(key.into(), saved.clone()),
                None => kept.remove(key),
            };
        }
    }
    // Your board templates as kept now: each save and delete wrote its own change ([`change_templates`]),
    // and this window's list may be older.
    if let Some(saved) = on_disk.get("prefs").filter(|p| p.is_object()) {
        kept["board_templates"] = saved.get("board_templates").cloned().unwrap_or_else(|| json!([]));
    }
    let text = json!({"prefs": kept}).to_string();
    // A file the next start couldn't read would lose every preference: the last one stays instead.
    if text.len() as u64 > MAX_STATE {
        drop(lock);
        let why = format!("they take {} MB, more than the {} MB that can be read back", text.len() >> 20, MAX_STATE >> 20);
        log::warn!("preferences: {why}");
        return Err(why);
    }
    let written =
        std::fs::create_dir_all(dir).and_then(|()| write_private(&tmp, text.as_bytes())).and_then(|()| std::fs::rename(&tmp, dir.join(STATE)));
    drop(lock);
    written.map_err(|e| {
        let why = format!("couldn't write them in {}: {e}", dir.display());
        log::warn!("preferences: {why}");
        why
    })
}

/// Your board templates' [`figcraft_engine::board_own_templates::Store`] in `dir`: `change` runs on
/// the templates the preferences file holds now and what it returns is written there, holding the
/// lock [`write_prefs`] holds, so a save from another app window since this one read them is seen.
/// A change refused, a lock not taken or a file too large to read back writes nothing.
pub(crate) fn change_templates(
    dir: &Path,
    change: &mut dyn FnMut(Vec<Value>) -> figcraft_engine::Result<Vec<Value>>,
) -> figcraft_engine::Result<Vec<Value>> {
    let fail = |why: String| {
        log::warn!("preferences: {why}");
        figcraft_engine::EngineError::Other(format!("your templates weren't saved: {why}"))
    };
    let lock = lock_state(dir).map_err(|e| fail(format!("couldn't lock the preferences in {}: {e}", dir.display())))?;
    // Preferences that can't be read stay as they are: a list of templates never replaces them.
    let mut state = try_read_state(dir).map_err(fail)?;
    if !state.get("prefs").is_some_and(Value::is_object) {
        state = json!({"prefs": {}});
    }
    let theirs = state["prefs"].get("board_templates").and_then(Value::as_array).cloned().unwrap_or_default();
    let list = change(theirs)?;
    state["prefs"]["board_templates"] = json!(list);
    let text = state.to_string();
    if text.len() as u64 > MAX_STATE {
        return Err(fail(format!("the preferences would take {} MB, more than the {} MB that can be read back", text.len() >> 20, MAX_STATE >> 20)));
    }
    let tmp = dir.join("state.json.tmp");
    write_private(&tmp, text.as_bytes())
        .and_then(|()| std::fs::rename(&tmp, dir.join(STATE)))
        .map_err(|e| fail(format!("couldn't write them in {}: {e}", dir.display())))?;
    drop(lock);
    Ok(list)
}

/// The plugin rater id kept in the preferences file `on_disk`, if a valid one is.
fn kept_rater(on_disk: &Value) -> Option<String> {
    on_disk.pointer("/prefs/plugin_rater").and_then(Value::as_str).filter(|r| figcraft_engine::plugin_directory::valid_rater(r)).map(str::to_string)
}

/// The installation's one plugin rater id, shared by every app window
/// ([`figcraft_engine::plugin_directory::RaterStore`]): the one kept in `dir`'s preferences, or
/// else `mine`, which is kept there now. Holds the same lock as [`write_prefs`], so two windows
/// rating for the first time at once still end with one id. `None` when it can't be kept.
pub(crate) fn keep_rater(dir: &Path, mine: &str) -> Option<String> {
    let lock = lock_state(dir).map_err(|e| log::warn!("preferences: couldn't lock them in {} for the rater id: {e}", dir.display())).ok()?;
    let mut state =
        try_read_state(dir).map_err(|why| log::warn!("preferences: the rater id isn't kept over a file that can't be read: {why}")).ok()?;
    if let Some(id) = kept_rater(&state) {
        return Some(id);
    }
    if !state.get("prefs").is_some_and(Value::is_object) {
        state = json!({"prefs": {}});
    }
    state["prefs"]["plugin_rater"] = json!(mine);
    let tmp = dir.join("state.json.tmp");
    let written = write_private(&tmp, state.to_string().as_bytes()).and_then(|()| std::fs::rename(&tmp, dir.join(STATE)));
    drop(lock);
    match written {
        Ok(()) => Some(mine.to_string()),
        Err(e) => {
            log::warn!("preferences: couldn't keep the rater id in {}: {e}", dir.display());
            None
        }
    }
}

/// The lock every preferences save holds while it reads, merges and writes `state.json`
/// ([`write_prefs`]), across app processes; released when the file is dropped.
fn lock_state(dir: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(dir.join("state.json.lock"))?;
    file.lock()?;
    Ok(file)
}

/// `path` opened empty for writing, owner read/write only on Unix from before the first byte (a
/// leftover file from a crash is narrowed too: the mode given at open only applies to new files).
pub(crate) fn open_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = o.open(path)?;
    #[cfg(unix)]
    f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(f)
}

/// Owner read/write only on Unix (a copy keeps its source's mode); nothing elsewhere.
pub(crate) fn narrow_to_owner(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Write `bytes` to `path` with [`open_private`].
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    open_private(path)?.write_all(bytes)
}

thread_local! {
    /// While the main window draws: a dialog parented to it, so a dialog opened from it stays in
    /// front of it (a sheet on macOS). eframe gives other windows no handle: theirs have no parent.
    static PARENT: RefCell<Option<rfd::AsyncFileDialog>> = const { RefCell::new(None) };
}

/// Run the main window's frame `f` with the dialogs it opens parented to `frame`'s window.
pub fn parented<R>(frame: &eframe::Frame, f: impl FnOnce() -> R) -> R {
    PARENT.with(|p| p.replace(Some(rfd::AsyncFileDialog::new().set_parent(frame))));
    let r = f();
    PARENT.with(|p| p.replace(None));
    r
}

/// A dialog with `title`, parented to the main window while it draws.
fn dialog(title: &str) -> rfd::AsyncFileDialog {
    PARENT.with(|p| p.borrow().clone()).unwrap_or_default().set_title(title)
}

/// The dialog opens now; its future gives the path picked.
fn picked(pick: impl Future<Output = Option<rfd::FileHandle>> + 'static) -> DialogFuture {
    Box::pin(async move { pick.await.map(|f| f.path().to_path_buf()) })
}

#[cfg(target_os = "macos")]
const MACOS_PASTEBOARD_PNG: &str = "public.png";

/// How long a clipboard read may wait on the app that copied (Linux and the BSDs).
#[cfg(all(unix, not(target_os = "macos")))]
const CLIPBOARD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// Read the clipboard. On Linux and the BSDs the read runs on a helper thread with its own handle
/// and gives up after [`CLIPBOARD_TIMEOUT`]: a Wayland read waits on the app that copied with no
/// timeout of its own, so an app that hangs must not hang the window too.
#[cfg(all(unix, not(target_os = "macos")))]
fn read_clipboard<T: Send + 'static>(_: &mut arboard::Clipboard, read: fn(&mut arboard::Clipboard) -> Option<T>) -> Option<T> {
    match read_on_helper(read, None).recv_timeout(CLIPBOARD_TIMEOUT) {
        Ok(value) => value,
        Err(e) => {
            log::warn!("clipboard: no answer from the helper thread: {e}");
            None
        }
    }
}

/// Read the clipboard on a helper thread with its own handle; `ctx` repaints once it's read.
#[cfg(all(unix, not(target_os = "macos")))]
fn read_on_helper<T: Send + 'static>(
    read: fn(&mut arboard::Clipboard) -> Option<T>,
    ctx: Option<egui::Context>,
) -> std::sync::mpsc::Receiver<Option<T>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(arboard::Clipboard::new().ok().and_then(|mut c| read(&mut c)));
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    });
    rx
}

/// Read the clipboard (the system's own reads don't wait on the app that copied).
#[cfg(not(all(unix, not(target_os = "macos"))))]
fn read_clipboard<T>(c: &mut arboard::Clipboard, read: fn(&mut arboard::Clipboard) -> Option<T>) -> Option<T> {
    read(c)
}

/// The one copied file, when it is an image this build can read.
fn single_image_file(files: Vec<PathBuf>) -> Option<PathBuf> {
    let [path] = <[PathBuf; 1]>::try_from(files).ok()?;
    image::ImageFormat::from_path(&path).ok()?.reading_enabled().then_some(path)
}

/// The clipboard's text as Paste to replace takes it: `Ok(None)` when it holds no text, `Err` when
/// it couldn't be read, so that our older copy doesn't stand in for what the user copied.
fn clipboard_text(read: Result<String, arboard::Error>) -> Result<Option<String>, ()> {
    match read {
        Ok(text) => Ok(Some(text)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(_) => Err(()),
    }
}

/// Native Save as filters; other callers keep their existing combined filter.
fn save_filters<'a>(exts: &'a [&'a str]) -> Vec<(&'static str, &'a [&'a str])> {
    if exts == ["figcraft", "fig"] {
        vec![("FigCraft (.figcraft)", &exts[..1]), (figcraft_ui_egui::i18n::tr(".fig (experimental)"), &exts[1..])]
    } else {
        vec![("File", exts)]
    }
}

/// The folder to start the next dialog in once `path` was picked: the file's folder, or the folder
/// picked itself.
pub(crate) fn folder_to_remember(path: &Path, is_folder: bool) -> Option<PathBuf> {
    let folder = if is_folder { Some(path) } else { path.parent() };
    folder.filter(|f| !f.as_os_str().is_empty()).map(Path::to_path_buf)
}

/// The remembered folder, unless it is gone since: then the system's own choice.
pub(crate) fn start_folder(last: Option<PathBuf>) -> Option<PathBuf> {
    last.filter(|f| f.is_dir())
}

impl Desktop {
    fn clipboard_file_list(&mut self) -> Option<Vec<PathBuf>> {
        #[cfg(test)]
        if let Some(files) = &self.clipboard_files {
            return Some(files.clone());
        }
        read_clipboard(self.clipboard.as_mut()?, |c| c.get().file_list().ok())
    }

    /// A dialog that starts in the last folder used. The Linux portal does not remember it between
    /// dialogs as macOS and Windows do.
    fn dialog_in_last_folder(&self, title: &str) -> rfd::AsyncFileDialog {
        let dialog = dialog(title);
        match start_folder(self.last_folder.lock().ok().and_then(|l| l.clone())) {
            Some(folder) => dialog.set_directory(folder),
            None => dialog,
        }
    }
}

/// `pick`, with the folder of what it picks kept in `last` for the next dialog.
pub(crate) fn remembering(last: Arc<Mutex<Option<PathBuf>>>, pick: DialogFuture, is_folder: bool) -> DialogFuture {
    Box::pin(async move {
        let path = pick.await?;
        if let (Some(folder), Ok(mut last)) = (folder_to_remember(&path, is_folder), last.lock()) {
            *last = Some(folder);
        }
        Some(path)
    })
}

impl Services for Desktop {
    fn design_image_dir(&self) -> Option<PathBuf> {
        self.dir.clone()
    }

    fn agent_config_path(&self) -> Option<std::path::PathBuf> {
        crate::services::config_dir().map(|d| d.join("agents.json"))
    }

    fn pick_open(&mut self, title: &str, exts: &[&str]) -> DialogFuture {
        let pick = picked(self.dialog_in_last_folder(title).add_filter("Supported files", exts).pick_file());
        remembering(self.last_folder.clone(), pick, false)
    }
    fn pick_open_many(&mut self, title: &str, exts: &[&str]) -> figcraft_ui_egui::ManyFuture {
        let pick = self.dialog_in_last_folder(title).add_filter("Supported files", exts).pick_files();
        let last = self.last_folder.clone();
        Box::pin(async move {
            let paths: Vec<PathBuf> = pick.await?.iter().map(|f| f.path().to_path_buf()).collect();
            if let (Some(folder), Ok(mut last)) = (paths.first().and_then(|p| folder_to_remember(p, false)), last.lock()) {
                *last = Some(folder);
            }
            (!paths.is_empty()).then_some(paths)
        })
    }
    fn pick_save(&mut self, title: &str, name: &str, exts: &[&str]) -> DialogFuture {
        let mut dialog = self.dialog_in_last_folder(title).set_file_name(name);
        for (label, extensions) in save_filters(exts) {
            dialog = dialog.add_filter(label, extensions);
        }
        let pick = picked(dialog.save_file());
        remembering(self.last_folder.clone(), pick, false)
    }
    fn pick_folder(&mut self, title: &str) -> DialogFuture {
        let pick = picked(self.dialog_in_last_folder(title).pick_folder());
        remembering(self.last_folder.clone(), pick, true)
    }
    fn clipboard_set_text(&mut self, s: &str) {
        if let Some(ctx) = &self.egui_ctx {
            ctx.copy_text(s.to_string());
        }
    }
    #[cfg(target_os = "macos")]
    fn clipboard_set_svg(&mut self, svg: &str, name: &str) {
        if !svg_clipboard::publish(svg, name) {
            self.clipboard_set_text(svg);
        }
    }
    fn set_egui_context(&mut self, ctx: &egui::Context) {
        self.egui_ctx = Some(ctx.clone());
    }
    fn clipboard_get_text(&mut self) -> Option<String> {
        read_clipboard(self.clipboard.as_mut()?, |c| c.get_text().ok())
    }
    /// On Linux and the BSDs the window keeps running while the helper reads: when this app
    /// copied, only it can hand the text over, and a wait here would hold it up for the whole
    /// timeout (#2021).
    #[cfg(all(unix, not(target_os = "macos")))]
    fn clipboard_read_text(&mut self) -> figcraft_ui_egui::TextFuture {
        use std::sync::mpsc::TryRecvError;
        use std::task::Poll;
        let rx = read_on_helper(|c| Some(clipboard_text(c.get_text())), self.egui_ctx.clone());
        // A read that never answers gives up as `read_clipboard` does: a frame comes then to say so.
        let until = std::time::Instant::now() + CLIPBOARD_TIMEOUT;
        if let Some(ctx) = &self.egui_ctx {
            ctx.request_repaint_after(CLIPBOARD_TIMEOUT);
        }
        Box::pin(std::future::poll_fn(move |_| match rx.try_recv() {
            // `None`: the helper couldn't open the clipboard.
            Ok(read) => Poll::Ready(read.unwrap_or(Err(()))),
            Err(TryRecvError::Empty) if std::time::Instant::now() < until => Poll::Pending,
            Err(_) => Poll::Ready(Err(())),
        }))
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    fn clipboard_read_text(&mut self) -> figcraft_ui_egui::TextFuture {
        Box::pin(std::future::ready(self.clipboard.as_mut().ok_or(()).and_then(|c| clipboard_text(c.get_text()))))
    }
    #[cfg(target_os = "macos")]
    fn clipboard_get_svg(&mut self, prefix: Option<&str>) -> Option<String> {
        let board = objc2_app_kit::NSPasteboard::generalPasteboard();
        // The UTF-8 flavor can contain the full source even if the event carried a preview.
        // egui-winit normalizes CRLF in the paste event; compare like with like.
        let plain_text = prefix.map(|_| "public.utf8-plain-text");
        std::iter::once("public.svg-image").chain(plain_text).find_map(|ty| {
            let data = board.dataForType(&objc2_foundation::NSString::from_str(ty))?;
            if data.len() > figcraft_engine::svg_input_byte_limit() {
                return None;
            }
            let mut text = String::from_utf8(data.to_vec()).ok()?;
            if !figcraft_engine::looks_like_svg(&text) {
                return None;
            }
            if let Some(prefix) = prefix {
                if !text.starts_with(prefix) && text.contains("\r\n") {
                    text = text.replace("\r\n", "\n");
                }
                if text.len() <= prefix.len() || !text.starts_with(prefix) {
                    return None;
                }
            }
            Some(text)
        })
    }
    fn clipboard_get_html(&mut self) -> Option<String> {
        read_clipboard(self.clipboard.as_mut()?, |c| c.get().html().ok())
    }
    fn clipboard_set_png(&mut self, w: u32, h: u32, rgba: &[u8]) {
        if let Some(c) = self.clipboard.as_mut() {
            let _ = c.set_image(arboard::ImageData { width: w as usize, height: h as usize, bytes: std::borrow::Cow::Borrowed(rgba) });
        }
    }
    fn clipboard_get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        let img = read_clipboard(self.clipboard.as_mut()?, |c| c.get_image().ok())?;
        let (w, h) = (u32::try_from(img.width).ok()?, u32::try_from(img.height).ok()?);
        // Refuse absurd sizes (and mismatched buffers) rather than allocate.
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 100_000_000 || img.bytes.len() != (w as usize) * (h as usize) * 4 {
            return None;
        }
        Some((w, h, img.bytes.into_owned()))
    }
    /// A file manager's copy (Finder, Explorer, GNOME Files' `text/uri-list`) also offers the path
    /// as text: without this the paste would make a text layer of the path.
    fn clipboard_image_file(&mut self) -> Option<PathBuf> {
        single_image_file(self.clipboard_file_list()?)
    }
    #[cfg(target_os = "macos")]
    fn clipboard_get_png(&mut self) -> Option<Vec<u8>> {
        let board = objc2_app_kit::NSPasteboard::generalPasteboard();
        let png = board.dataForType(&objc2_foundation::NSString::from_str(MACOS_PASTEBOARD_PNG))?;
        (png.len() <= figcraft_ui_egui::MAX_CLIPBOARD_PNG_BYTES).then(|| png.to_vec())
    }
    fn open_url(&mut self, url: &str) {
        let _ = webbrowser::open(url);
    }
    fn open_in_photocraft(&mut self, path: &Path) -> bool {
        let Some(mut command) = photocraft_command(path) else { return false };
        match command.spawn() {
            // Waited for off this thread so it leaves no zombie; PhotoCraft keeps running. A failure
            // after the start (macOS `open` refusing the bundle) can only be logged: the bundle was
            // found, so it is rare.
            Ok(mut child) => std::thread::Builder::new()
                .name("figcraft-photocraft".into())
                .spawn(move || match child.wait() {
                    Ok(status) if !status.success() => log::warn!("edit in PhotoCraft: the launcher ended with {status}"),
                    Err(e) => log::warn!("edit in PhotoCraft: {e}"),
                    Ok(_) => {}
                })
                .is_ok(),
            Err(e) => {
                log::info!("edit in PhotoCraft: can't start it: {e}");
                false
            }
        }
    }
    fn reveal_path(&mut self, path: &Path) {
        if let Err(e) = reveal(path) {
            log::warn!("show in folder: {}: {e}", path.display());
        }
    }
    fn save_prefs(&mut self, prefs: &Prefs) {
        if let Some(dir) = &self.dir {
            self.prefs_not_saved = write_prefs(dir, prefs).err();
        }
    }
    fn prefs_not_saved(&mut self) -> Option<String> {
        self.prefs_not_saved.take()
    }
    fn restoring(&mut self, on: bool) {
        if let Some(dir) = &self.dir {
            mark_restoring(dir, on);
        }
    }
    fn save_projects(&mut self, projects: &figcraft_engine::projects::Projects, overwrite: bool) -> Result<(), figcraft_ui_egui::ProjectsNotSaved> {
        if let Some(why) = &self.projects_blocked {
            return Err(figcraft_ui_egui::ProjectsNotSaved::Failed(why.clone()));
        }
        match &self.dir {
            Some(dir) => crate::projects_store::write(dir, projects, &mut self.projects_baseline, overwrite),
            None => Ok(()),
        }
    }
    fn reload_projects(&mut self) -> Result<figcraft_engine::projects::Projects, String> {
        if let Some(why) = &self.projects_blocked {
            return Err(why.clone());
        }
        match &self.dir {
            Some(dir) => crate::projects_store::reload(dir, &mut self.projects_baseline),
            None => Err("no settings folder keeps the library".into()),
        }
    }
    fn emergency_save(&mut self, session: &Session) {
        if let Some(r) = crate::recovery::lock(&self.recovery).as_mut() {
            r.write(session, true);
            // Earlier runs' copies now covered go, so the next start doesn't open them twice.
            r.settle(session);
        }
    }
    fn keeps_unsaved(&self) -> bool {
        crate::recovery::lock(&self.recovery).is_some()
    }
    fn copy_unsaved(&mut self, session: &Session) -> bool {
        crate::recovery::lock(&self.recovery).as_mut().is_some_and(|r| r.keep_all(session))
    }
    fn reduce_motion(&self) -> bool {
        self.reduce_motion.load(Ordering::Relaxed)
    }
    fn can_hide_pointer(&self) -> bool {
        !self.no_cursor_theme
    }
    fn system_dark(&self) -> Option<bool> {
        match self.dark.load(Ordering::Relaxed) {
            DARK_DARK => Some(true),
            DARK_LIGHT => Some(false),
            _ => None,
        }
    }
    fn gamepad_held(&mut self) -> u32 {
        crate::gamepad::held()
    }
    fn system_language(&self) -> Option<String> {
        self.language.clone()
    }
    fn sound(&self) -> bool {
        true
    }
    fn loop_play(&mut self, pcm: Arc<[f32]>, rate: u32, volume: f32) -> bool {
        // An output that fails later wakes the window, so the music settings can say so.
        let ctx = self.egui_ctx.clone();
        let wake: crate::sound::Wake = Arc::new(move || {
            if let Some(ctx) = &ctx {
                ctx.request_repaint();
            }
        });
        self.sound.play(pcm, rate, volume, wake)
    }
    fn loop_volume(&mut self, volume: f32) {
        self.sound.set_volume(volume);
    }
    fn loop_failed(&mut self) -> bool {
        self.sound.failed()
    }
    fn loop_stop(&mut self) {
        self.sound.stop();
    }
}

/// The window icon from the bundled app icon (if present).
pub fn window_icon() -> Option<egui::IconData> {
    // macOS wants Apple's padded grid; the other platforms the rounded tile edge to edge.
    #[cfg(target_os = "macos")]
    let bytes = include_bytes!("../../../assets/app-icon/figcraft-256.png");
    #[cfg(not(target_os = "macos"))]
    let bytes = include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/ai.storyteller.figcraft.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData { rgba: img.into_raw(), width: w, height: h })
}

#[cfg(test)]
mod reveal_tests {
    use std::cell::Cell;
    use std::io::Read;

    use super::{registered_program, shown_by_portal};

    /// Edit in PhotoCraft starts the program its installer registered to open files.
    #[test]
    fn the_registered_open_command_names_its_program() {
        assert_eq!(
            registered_program(r#""C:\Program Files\ArtCraft\PhotoCraft\photocraft.exe" "%1""#),
            Some(r"C:\Program Files\ArtCraft\PhotoCraft\photocraft.exe")
        );
        assert_eq!(registered_program(r"C:\Tools\photocraft.exe %1"), Some(r"C:\Tools\photocraft.exe"));
        assert_eq!(registered_program(r#""" "%1""#), None);
        assert_eq!(registered_program("  "), None);
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("figcraft-reveal-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The portal is handed the file itself: from a sandbox, its folder reads as the document
    /// and the desktop offers to open that instead of showing it (#1701).
    #[test]
    fn the_portal_is_handed_the_file_not_its_folder() {
        let dir = folder("file");
        let path = dir.join("Travel Anxiety App.fig");
        std::fs::write(&path, b"the file").unwrap();
        let portal = |mut file: &std::fs::File| {
            let mut read = String::new();
            file.read_to_string(&mut read).map_err(|e| e.to_string())?;
            assert_eq!(read, "the file");
            Ok(())
        };
        assert!(shown_by_portal(&path, portal));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_a_portal_or_the_file_the_folder_opens_instead() {
        let dir = folder("fallback");
        let path = dir.join("a.fig");
        std::fs::write(&path, b"x").unwrap();
        assert!(!shown_by_portal(&path, |_| Err("no such method".into())), "an older portal");
        // A file that's gone never reaches the portal.
        let asked = Cell::new(false);
        let portal = |_: &std::fs::File| {
            asked.set(true);
            Ok(())
        };
        assert!(!shown_by_portal(&dir.join("gone.fig"), portal));
        assert!(!asked.get());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An empty path opens nothing: no file for the portal, and `xdg-open ""` only prints its usage.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn revealing_runs_off_this_thread_and_falls_back_to_the_folder() {
        let _ = super::show_in_file_manager(std::path::Path::new(""));
        assert!(super::reveal(std::path::Path::new("")).is_ok());
    }
}

#[cfg(test)]
mod clipboard_text_tests {
    use super::clipboard_text;

    /// Only a clipboard with no text pastes our copy instead; one that can't be read pastes nothing.
    #[test]
    fn a_clipboard_that_cant_be_read_is_not_an_empty_one() {
        assert_eq!(clipboard_text(Err(arboard::Error::ContentNotAvailable)), Ok(None));
        for failed in [arboard::Error::ClipboardOccupied, arboard::Error::ClipboardNotSupported] {
            assert_eq!(clipboard_text(Err(failed)), Err(()));
        }
    }
}

#[cfg(test)]
mod image_file_tests {
    use super::single_image_file;
    use std::path::PathBuf;

    #[test]
    fn desktop_paste_imports_the_copied_file_with_or_without_path_text() {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/app-icon/figcraft-48.png");
        let bytes = std::fs::read(&file).unwrap();
        // egui-winit delivers Ctrl+V as an empty paste event for a file-list-only clipboard.
        for text in [file.to_string_lossy().into_owned(), String::new()] {
            let mut desktop = super::Desktop::load_from(None, Default::default());
            desktop.clipboard = None;
            desktop.clipboard_files = Some(vec![file.clone()]);
            let mut app = figcraft_ui_egui::FigApp::new(figcraft_engine::Session::new(), Box::new(desktop));
            let ctx = figcraft_ui_egui::framework::headless_context();
            let before = app.session.doc().unwrap().node_count();
            for events in [vec![], vec![egui::Event::Paste(text)], vec![]] {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
                    events,
                    ..Default::default()
                };
                app.before_input(&ctx);
                ctx.run_ui(input, |ui| app.ui(ui)).textures_delta.clear();
            }
            let doc = app.session.doc().unwrap();
            assert_eq!(doc.node_count(), before + 1);
            assert_eq!(doc.nodes().filter(|n| n.name == "Pasted image").count(), 1);
            assert_eq!(doc.images.values().next().unwrap().bytes().as_deref().map(Vec::as_slice), Some(bytes.as_slice()));
        }
    }

    /// One copied image file pastes as the image; anything else falls back to the clipboard's text.
    #[test]
    fn only_one_copied_image_file_pastes_as_an_image() {
        let photo = PathBuf::from("/home/me/Pictures/photo.JPG");
        assert_eq!(single_image_file(vec![photo.clone()]), Some(photo.clone()));
        assert_eq!(single_image_file(vec![]), None);
        assert_eq!(single_image_file(vec![photo.clone(), PathBuf::from("/home/me/b.png")]), None);
        assert_eq!(single_image_file(vec![PathBuf::from("/home/me/notes.txt")]), None);
    }
}

#[cfg(test)]
mod save_filter_tests {
    use super::save_filters;

    #[test]
    fn native_and_fig_save_filters_are_separate_with_native_first() {
        let extensions = ["figcraft", "fig"];
        assert_eq!(
            save_filters(&extensions),
            vec![("FigCraft (.figcraft)", &extensions[..1]), (figcraft_ui_egui::i18n::tr(".fig (experimental)"), &extensions[1..])]
        );
    }

    #[test]
    fn other_save_filters_keep_one_combined_group() {
        for extensions in [&["figcraft"][..], &["fig"][..], &["png"][..], &["png", "jpg", "webp"][..], &[][..]] {
            assert_eq!(save_filters(extensions), vec![("File", extensions)]);
        }
    }
}
