//! The craft-ui runtime, hosted from FigCraft's own eframe `App` (craft-libs docs/craft-framework.md, section 2.2).
//! The desktop app calls [`install`] once, [`FigApp::before_input`] in `raw_input_hook`, [`FigApp::close_path`] last
//! in `logic`, and [`before_ui`] first in `ui`; the browser build and tests install with [`install_headless`]. The
//! framework dialogs (the update dialogs) run on [`FigApp::framework_dialogs`] after FigCraft's own UI.
//!
//! The runtime takes Escape, Tab and the clipboard events for the whole window unless one of FigCraft's own egui
//! widgets has the keyboard. [`return_window_escape`] puts the window's Escape back into egui's input at the start of
//! each window's frame, so FigCraft's dialogs, menus, tools and shortcuts read it from egui as they read every other
//! key. The canvas is declared to the runtime with [`host_canvas`], which keeps the edit chords, the clipboard
//! events and FigCraft's Alt+digit panel keys in egui's input for its shortcuts while nothing has the keyboard; the
//! focused canvas keeps Tab and Escape too.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use craft_host::target::ShellInfo;
use craft_host::{AppInfo, Host};
use craft_keymap::{Chord, Mods, Overrides};
use craft_ui::fonts::{I18nScripts, SystemFonts, UiFonts};
use craft_ui::runtime::commands::{CommandInput, CommandSet as _, NavCommand, QuitCommand};
use craft_ui::runtime::env::Scale;
use craft_ui::runtime::focus::{EditSet, KeepKeys, KeyUse};
use craft_ui::runtime::frame::{FrameInput, FrameOutput};
use craft_ui::runtime::keys::{Intent, with_window_intents};
use craft_ui::runtime::overlay::{self, OpenFilter};
use craft_ui::shell::embed;
use craft_window::system::WindowSystem;
use figcraft_engine::keymap::{self, Binding, Platform};

use crate::FigApp;

mod canvas_paste;
pub(crate) use canvas_paste::full_canvas_event;
mod host_files;
pub(crate) use host_files::HostFiles;

/// Each pass of the root window, first in `App::ui`: hands the runtime the native window it answers the hit test of
/// (Windows) and fits the window to its monitor once.
#[cfg(not(target_arch = "wasm32"))]
pub use craft_ui::shell::embed::before_ui;

/// The id every OS window of the app carries, as the main window's builder sets it.
const APP_ID: &str = "ai.storyteller.figcraft";

/// The scripts of the interface languages, for the font stack.
static SCRIPTS: I18nScripts = I18nScripts;

/// The runtime's first font stack: egui's bundled faces and no installed system fonts. FigCraft's own definitions
/// ([`crate::theme::install_fonts`]) replace it before anything is drawn.
fn ui_fonts() -> UiFonts<'static> {
    UiFonts::new(&SCRIPTS).system_fonts(SystemFonts::Off)
}

fn install_with(ctx: &egui::Context, shell: ShellInfo, windows: Arc<dyn WindowSystem>) -> Result<(), String> {
    // The canvas imports SVG and CSS documents larger than a text field can accept.
    ctx.add_plugin(canvas_paste::CanvasPaste::default());
    let spec = craft_ui::InstallSpec::new(shell, windows).app_id(APP_ID);
    embed::install(ctx, spec, &ui_fonts()).map(drop).map_err(|error| format!("the UI runtime could not be installed: {error}"))
}

/// Installs the runtime on the desktop window's context, once, before the first pass. FigCraft draws its own title
/// bar where it has one (`TitleBar::Custom` and `TitleBar::Inset`), so no frame decision is handed over and the
/// runtime answers no hit test of the window.
#[cfg(not(target_arch = "wasm32"))]
pub fn install(ctx: &egui::Context) -> Result<(), String> {
    let shell = ShellInfo::default().backend(craft_host::target::Backend::from_env());
    install_with(ctx, shell, Arc::new(craft_window::system::SystemWindows))
}

/// Installs the runtime on a context with no native window of its own: the browser build's canvas and test windows.
pub fn install_headless(ctx: &egui::Context) {
    if let Err(error) = install_with(ctx, ShellInfo::default(), Arc::new(craft_window::system::NoWindows)) {
        log::warn!("{error}");
    }
}

/// A context with the runtime installed and no native window, for the test windows that draw FigCraft's UI.
pub fn headless_context() -> egui::Context {
    let ctx = egui::Context::default();
    install_headless(&ctx);
    ctx
}

/// Who FigCraft is to the framework's dialogs (the update dialogs show its name and icon), and the file service
/// their Browse… buttons pick through.
pub(crate) fn host(files: Arc<HostFiles>) -> Arc<Host> {
    let builder = Host::builder(AppInfo { id: "figcraft", name: "FigCraft", version: env!("CARGO_PKG_VERSION") }).files(files);
    #[cfg(not(target_arch = "wasm32"))]
    let builder =
        builder.app_icon(craft_host::AppIconSource::new(include_bytes!("../../../assets/app-icon/hicolor/128x128/apps/ai.storyteller.figcraft.png")));
    Arc::new(builder.build())
}

/// F6 and Shift+F6 are FigCraft's own region moves (`view.nextRegion`, `view.previousRegion`), so the framework's pane
/// moves are unbound. So is the framework's Quit, which asks the main window to close: FigCraft's Ctrl+Q closes the
/// window it is pressed in ([`crate::windows::quit_key`]). Overrides are keyed by command id, which the command set
/// gives.
fn command_overrides() -> Arc<Overrides> {
    static OVERRIDES: OnceLock<Arc<Overrides>> = OnceLock::new();
    OVERRIDES
        .get_or_init(|| {
            let mut overrides = Overrides::new();
            overrides.insert(NavCommand::NextPane.id(), Vec::new());
            overrides.insert(NavCommand::PreviousPane.id(), Vec::new());
            overrides.insert(QuitCommand::Quit.id(), Vec::new());
            Arc::new(overrides)
        })
        .clone()
}

/// The Alt+digit chords the keymap in force binds: the default panel keys (Alt+1 Layers and the rest) the user left
/// alone and any they gave a command themselves. On Windows and Linux the runtime's Alt+numpad code entry takes every
/// Alt+digit a canvas does not claim. Worked out again only when the user's keys change: their bindings are interned
/// by the keymap, so the same list of pointers means the same keys.
pub(crate) fn alt_digit_claims() -> &'static [Chord] {
    static LAST: Mutex<Option<(Vec<&'static Binding>, &'static [Chord])>> = Mutex::new(None);
    let custom = keymap::custom();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((seen, claims)) = last.as_ref()
        && seen.iter().map(|b| std::ptr::from_ref(*b)).eq(custom.iter().map(|b| std::ptr::from_ref(*b)))
    {
        return claims;
    }
    let mut claims: Vec<Chord> = keymap::active()
        .flat_map(|binding| binding.keys(Platform::Mac).iter().chain(binding.keys(Platform::Other)))
        .filter_map(|spec| Chord::parse(spec).ok())
        .filter(|chord| chord.mods == Mods::ALT && chord.key.is_digit())
        .collect();
    claims.sort();
    claims.dedup();
    let claims = intern_claims(claims);
    *last = Some((custom, claims));
    claims
}

/// One allocation per distinct set of claims, as the runtime keeps a canvas's claims as a `'static` slice.
// shortcut: each distinct set stays allocated for the process's life (a few bytes, at most one per set of Alt+digit
// keys the user tries); move to owned claims if the runtime ever takes them.
fn intern_claims(claims: Vec<Chord>) -> &'static [Chord] {
    static MADE: Mutex<Vec<&'static [Chord]>> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = made.iter().find(|m| **m == claims.as_slice()) {
        return found;
    }
    let leaked: &'static [Chord] = Box::leak(claims.into_boxed_slice());
    made.push(leaked);
    leaked
}

impl FigApp {
    /// The framework's part of `App::raw_input_hook`, once per frame before the first pass: takes what the runtime
    /// gathered since the last frame and gives the coming passes the root values (theme mode, interface scale and
    /// direction). Call [`Self::before_input_with_system_theme`] from `raw_input_hook` so `raw_input.system_theme`
    /// applies in the same frame before egui ingests it.
    pub fn before_input(&mut self, ctx: &egui::Context) {
        self.before_input_with_system_theme(ctx, None);
    }

    /// Like [`Self::before_input`], preferring `system_theme` (from `raw_input.system_theme`) so system theme
    /// changes and dark-mode startup reach shared Craft controls on the very same frame.
    pub fn before_input_with_system_theme(&mut self, ctx: &egui::Context, system_theme: Option<egui::Theme>) {
        embed::before_input(ctx, |output| self.frame_input(ctx, system_theme, output));
    }

    /// Returns whether the resolved interface appearance is dark.
    pub fn is_dark(&self) -> bool {
        self.ui.dark
    }

    /// The root values of this frame. FigCraft registers no commands with the runtime and lets it toggle no chrome, so
    /// the output carries nothing it acts on. The interface scale is the main window's plan
    /// ([`crate::ui_scale::plan`], recorded by its last pass): the runtime is the one writer of egui's zoom factor. A
    /// Ctrl+wheel stays a wheel event: FigCraft's canvas reads it itself (Preferences ▸ Scroll wheel zoom swaps it with
    /// the plain wheel).
    fn frame_input(&mut self, ctx: &egui::Context, system_theme: Option<egui::Theme>, _output: FrameOutput) -> FrameInput {
        self.ui.dark = self.resolve_dark_for(ctx, system_theme);
        let direction = if self.ui.mirrored { craft_i18n::Direction::Rtl } else { craft_i18n::Direction::Ltr };
        let root = crate::controls::palette::environment(ctx, self.ui.dark, crate::theme::accent_color(&self.session.prefs.accent))
            .scale(Scale::new(self.ui.ui_scale.zoom))
            .direction(direction)
            .pointer_scoped_field_wheel(true)
            .ctrl_wheel_pinch(false);
        FrameInput::new(root).commands(CommandInput::new().overrides(command_overrides())).host(Arc::clone(&self.framework_host))
    }

    /// Resolves dark mode before egui applies `raw_input.system_theme`, preferring `system_theme` over the previous
    /// frame's `ctx.system_theme()` when the theme preference follows the system.
    fn resolve_dark_for(&self, ctx: &egui::Context, system_theme: Option<egui::Theme>) -> bool {
        match self.session.prefs.theme.as_str() {
            "dark" => true,
            "system" => {
                system_theme.or_else(|| ctx.system_theme()).map(|t| t == egui::Theme::Dark).or_else(|| self.services.system_dark()).unwrap_or(false)
            }
            _ => false,
        }
    }

    /// The framework's part of `App::logic`, last, after FigCraft's own logic: the main window's close path, decided
    /// by [`crate::windows::close_decision`].
    pub fn close_path(&mut self, ctx: &egui::Context) {
        embed::logic(ctx, || crate::windows::close_decision(self, ctx));
    }
}

/// Declares the canvas `id`, drawn in this pass, as its window's document canvas. With nothing focused it is the
/// window's key target: the edit chords, the clipboard events and the Alt+digit panel keys stay in egui's input for
/// FigCraft's shortcuts, as do the arrows, Enter and the page keys; a Tab moves the focus into the window. The focused
/// canvas has the same keys and Escape, and with `keeps_tab` Tab and Shift+Tab; without it they move the focus on.
pub(crate) fn host_canvas(ctx: &egui::Context, id: egui::Id, keeps_tab: bool) {
    let keys = KeyUse::CANVAS.with_edits(EditSet::ALL).with_claims(alt_digit_claims());
    let keys = if keeps_tab { keys.with_keep(KeepKeys::Tab) } else { keys };
    craft_ui::runtime::focus::host_canvas(ctx, id, keys);
}

/// Declares the Keyboard shortcuts panel's row `id`, recording in this pass, as a shortcut recorder: every Alt+digit is
/// a key to record, not the start of an Alt+numpad code, and the clipboard events the desktop shell sends for some
/// chords (Cmd/Ctrl+X) reach it.
pub(crate) fn host_recorder(ctx: &egui::Context, id: egui::Id) {
    static ALT_DIGITS: OnceLock<Vec<Chord>> = OnceLock::new();
    let claims = ALT_DIGITS.get_or_init(|| (0..10).filter_map(|digit| Chord::parse(&format!("Alt+{digit}")).ok()).collect());
    craft_ui::runtime::focus::host_canvas(ctx, id, KeyUse::RECORDER.with_edits(EditSet::ALL).with_claims(claims));
}

/// Declares a host search field `id` as claiming `Alt+2` so Windows and Linux's Alt+numpad code
/// entry does not consume `Alt+2` while the search field has keyboard focus.
pub(crate) fn host_alt_2_field(ctx: &egui::Context, id: egui::Id, keeps_tab: bool) {
    static ALT_2: OnceLock<Vec<Chord>> = OnceLock::new();
    let claims = ALT_2.get_or_init(|| Chord::parse("Alt+2").into_iter().collect());
    let keys = if keeps_tab { KeyUse::TEXT_MULTILINE.with_keep(KeepKeys::Tab) } else { KeyUse::TEXT_MULTILINE };
    craft_ui::runtime::focus::host_canvas(ctx, id, keys.with_claims(claims));
}

/// Puts the window's Escape (an Escape while none of FigCraft's widgets and no framework component has the keyboard,
/// which the runtime routes to the window as its cancel) back into egui's input as a key press, first in the window's
/// frame, so FigCraft's dialogs, menus, tools and shortcuts read it from egui as they read every other key. While a
/// modal framework dialog is open the Escape is the dialog's, which reads it when it runs, after FigCraft's UI.
pub(crate) fn return_window_escape(ctx: &egui::Context) {
    if overlay::any_open(ctx, OpenFilter::Modal) {
        return;
    }
    let mut taken = false;
    with_window_intents(ctx, false, |intents| {
        taken = intents.take(Intent::Cancel);
        taken
    });
    if taken {
        ctx.input_mut(|i| {
            let modifiers = i.modifiers;
            let key = egui::Key::Escape;
            i.events.insert(0, egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers });
        });
    }
}

/// Consumes a plain Escape press for a FigCraft dialog, including when focus is in a Craft text or
/// number field inside the dialog (where `with_window_intents` leaves `Cancel` on the focused field
/// rather than lending it to the window).
pub(crate) fn consume_dialog_escape(ctx: &egui::Context) -> bool {
    if egui::Popup::is_any_open(ctx) || overlay::any_open(ctx, OpenFilter::Keys) {
        return false;
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return true;
    }
    let Some(rec) = craft_ui::runtime::focus::focused_rec(ctx) else {
        return false;
    };
    if rec.stop.host || !craft_ui::runtime::focus::takes_letters(&rec.stop.keys) {
        return false;
    }
    if craft_ui::runtime::keys::escape_places(ctx).is_empty() || craft_ui::runtime::keys::escape_mods(ctx) != Some(Mods::NONE) {
        return false;
    }
    let id = egui::Id::unique("figcraft.dialog_escape_consumed");
    let frame = ctx.cumulative_frame_nr();
    if ctx.data(|d| d.get_temp::<u64>(id)) == Some(frame) {
        return false;
    }
    ctx.data_mut(|d| d.insert_temp(id, frame));
    true
}
