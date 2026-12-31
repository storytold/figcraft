//! Dialogs: About, Preferences, keyboard shortcuts, find & replace, rename layers, variables,
//! export.

use crate::controls::EditorUi as _;
use std::path::Path;

use egui::{Align2, Context, CornerRadius, RichText, Sense, Stroke, vec2};
use figcraft_color::ColorProfile;
use figcraft_doc::{ExportFormat, ExportSetting, ExportSize, NodeId};
use figcraft_engine::cmd::file::{export_jobs, exportable_layers};
use serde_json::{Value, json};

use crate::FigApp;
use crate::export_panel::{export_files, export_layers, save_one, suggested_name};
use crate::i18n::{self, tr, tr_noop, trf, trn};
use crate::theme::{Tokens, regular, semibold};

mod batch_rename;
mod color_profile;
mod export;
#[cfg(not(target_arch = "wasm32"))]
mod watchface_export;
#[cfg(not(target_arch = "wasm32"))]
mod watchface_setup;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use watchface_export::{WatchfaceExportState, poll as poll_watchface};
mod find;
mod menu_input;

pub use batch_rename::BatchRenameUi;
use batch_rename::batch_rename_dialog;
#[cfg(test)]
pub(crate) use batch_rename::batch_rename_params;
pub(crate) use batch_rename::open_batch_rename;
use color_profile::color_profile_dialog;
use export::export_dialog;
pub(crate) use export::{fig_exported, file_saved};
use find::find_dialog;
pub use find::{FindResult, FindUi};
#[cfg(test)]
pub(crate) use find::{replace_picked, search, step_to};
use menu_input::menu_input_dialog;
pub use menu_input::{MenuInput, SIMPLIFY_DEFAULT, simplify_tolerance};
pub mod branch_ui;
pub mod check_designs;
pub mod credits;
pub(crate) mod disk_conflict;
pub mod import_report;
pub mod missing_fonts;
pub mod plugins_ui;
pub mod sampled_color;
pub mod updates_ui;
pub mod variables_panel;
pub mod version_compare;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where a report goes.
const ISSUES: &str = "https://github.com/storytold/figcraft/issues";

/// What the desktop app says when its window couldn't open with `error` (no frame was drawn: the
/// language is the one [`i18n::set`] picked from the preferences). `backend_set`: `WGPU_BACKEND`
/// named the graphics API, so the hint is to unset it rather than to try another one. `tried`: the
/// graphics APIs the app already started again with, so naming another one wouldn't help.
pub fn window_failed(error: &str, backend_set: bool, tried: Option<&str>) -> String {
    let hint = if let Some(apis) = tried {
        trf(
            "FigCraft tried {apis}, then again with lower requirements on the power-saving GPU. Updating the graphics driver often helps.",
            &[("apis", &apis)],
        )
    } else if backend_set {
        tr("WGPU_BACKEND is set and names the graphics API to use; unsetting it lets FigCraft choose.").to_string()
    } else if cfg!(windows) {
        // Direct3D 12 and OpenGL are both offered, but wgpu keeps the Direct3D 12 adapter it picked
        // even when its device then fails, so naming OpenGL alone can still help.
        format!(
            "{}

set WGPU_BACKEND=gl
figcraft.exe",
            tr("Updating the graphics driver often helps. To use OpenGL only, start FigCraft from a Command Prompt with:")
        )
    } else {
        tr("Updating the graphics driver often helps. WGPU_BACKEND (vulkan, gl, metal) names another graphics API to try.").to_string()
    };
    format!(
        "{}

{hint}

{}",
        trf("FigCraft couldn't open its window: {error}", &[("error", &error)]),
        trf("If it keeps happening, please report it at {link} with this message.", &[("link", &ISSUES)])
    )
}

/// A dialog window, centred.
pub(crate) fn window<'a>(title: &'a str, ctx: &Context) -> egui::Window<'a> {
    floating(title, ctx).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
}

/// A window styled like the dialogs that the user can move.
pub(crate) fn floating<'a>(title: &'a str, ctx: &Context) -> egui::Window<'a> {
    let t = Tokens::get(ctx);
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(DIALOG_MARGIN)))
}

/// A dialog's padding on every side, in points.
const DIALOG_MARGIN: i8 = 20;

/// What a dialog needs around its body, side to side: its padding on both sides and a gap to the
/// app window's edges, in points.
const DIALOG_HORIZONTAL_CHROME: f32 = 2.0 * DIALOG_MARGIN as f32 + 2.0 * 16.0;

/// A dialog body's width in the app window: `desired`, shrunk to fit inside the window with its
/// padding and a gap to the window's edges.
pub(crate) fn body_width(ctx: &Context, desired: f32) -> f32 {
    (ctx.content_rect().width() - DIALOG_HORIZONTAL_CHROME).clamp(0.0, desired)
}

/// What a dialog needs around its body, top to bottom: its title row, its padding and a gap to the
/// app window's edges, in points.
const DIALOG_CHROME: f32 = 2.0 * DIALOG_MARGIN as f32 + 36.0 + 2.0 * 16.0;

/// The tallest a dialog's body is drawn in the app window `screen`; the rest scrolls.
fn max_body_height(screen: egui::Rect) -> f32 {
    (screen.height() - DIALOG_CHROME).max(64.0)
}

/// The body of a dialog that can be taller than the app window (Preferences, About): as tall as
/// its content while the window holds it, scrolling once it doesn't. A larger interface size or a
/// short window leaves fewer points; a centred dialog taller than the window grew past both edges,
/// and its title row and close button went off the top (#2339). The minimum is the same as the
/// limit: a scroll area in a window that sizes itself to its content otherwise only gets the
/// height the window had last frame, and the dialog never grew to its content.
pub(crate) fn scrolling_body<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let h = max_body_height(ui.ctx().content_rect());
    egui::ScrollArea::vertical().min_scrolled_height(h).max_height(h).show(ui, add).inner
}

/// The About window's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AboutTab {
    #[default]
    About,
    Contributors,
    Models,
}

impl AboutTab {
    pub const ALL: [AboutTab; 3] = [AboutTab::About, AboutTab::Contributors, AboutTab::Models];

    pub fn label(self) -> &'static str {
        match self {
            AboutTab::About => tr("About"),
            AboutTab::Contributors => tr("Contributors"),
            AboutTab::Models => tr("Models"),
        }
    }
}

/// The About window's width, the same on every tab (the Contributors table needs the room).
pub const ABOUT_WIDTH: f32 = 660.0;

/// A row of tabs (the About window's, the shortcuts panel's): the current one highlighted.
pub(crate) fn tab_strip<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    t: &Tokens,
    tabs: &[T],
    label: fn(T) -> &'static str,
    current: &mut T,
    font: egui::FontId,
) {
    ui.horizontal(|ui| draw_tabs(ui, t, tabs, label, current, font));
}

/// Like [`tab_strip`], wrapping tabs onto additional lines when a narrow window or long translation
/// does not fit them on one row.
pub(crate) fn tab_strip_wrapped<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    t: &Tokens,
    tabs: &[T],
    label: fn(T) -> &'static str,
    current: &mut T,
    font: egui::FontId,
) {
    ui.horizontal_wrapped(|ui| draw_tabs(ui, t, tabs, label, current, font));
}

fn draw_tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, t: &Tokens, tabs: &[T], label: fn(T) -> &'static str, current: &mut T, font: egui::FontId) {
    ui.spacing_mut().item_spacing.x = 2.0;
    for &tab in tabs {
        let label = label(tab);
        let active = *current == tab;
        let galley = ui.painter().layout_no_wrap(label.into(), font.clone(), if active { t.text } else { t.text_secondary });
        let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 24.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
        if active || resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        ui.painter().galley(egui::pos2(r.min.x + 8.0, r.center().y - galley.size().y / 2.0), galley, t.text);
        if resp.clicked() {
            *current = tab;
        }
    }
}

/// About ▸ About: the logo, version, blurb and links.
fn about_body(ui: &mut egui::Ui, t: &Tokens) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
        crate::theme::paint_app_icon(ui, r);
        ui.vertical(|ui| {
            let (wordmark, _) = ui.allocate_exact_size(vec2(130.0, 23.0), Sense::hover());
            crate::theme::paint_wordmark(ui.painter(), egui::pos2(wordmark.min.x, wordmark.center().y), 18.0, t);
            let version = crate::channel::version();
            ui.caption(RichText::new(trf("Version {version}", &[("version", &version)])).color(t.text_secondary));
            // Which channel this is, and where to report a problem with it: a Nightly is not the
            // stable app, and its reports need the commit it was built from.
            if crate::channel::is_nightly() {
                let build = crate::channel::describe();
                ui.caption(RichText::new(build).color(t.text_secondary).font(regular(11.0)));
                ui.web_link("Report a problem", "https://github.com/storytold/figcraft/issues/new/choose");
            }
        });
    });
    ui.add_space(12.0);
    ui.caption(tr(
        "Interface design and prototyping. A free, open-source, clean-room design tool written from scratch in Rust, part of the ArtCraft Crafting Apps.",
    ));
    ui.add_space(8.0);
    ui.web_link("getartcraft.com/apps/figcraft", "https://getartcraft.com/apps/figcraft");
    ui.web_link(tr("Join us on Discord"), "https://discord.gg/artcraft");
    ui.add_space(8.0);
    ui.caption(
        RichText::new(tr("Dual-licensed MIT OR Apache-2.0. Made by the ArtCraft team and community.")).color(t.text_secondary).font(regular(11.0)),
    );
}

/// Escape closes the topmost simple dialog (one without menus of its own), before the canvas's
/// shortcuts see it (it doesn't deselect), like a system dialog: from one of its fields too. A menu
/// open over the dialog (Preferences ▸ Interface size) takes the first Escape and closes alone.
pub fn keys(app: &mut FigApp, ctx: &Context) {
    if app.ui.disk_confirmation.is_some()
        || !app.ui.fig_import_retries.is_empty()
        || egui::Popup::is_any_open(ctx)
        || craft_ui::runtime::overlay::any_open(ctx, craft_ui::runtime::overlay::OpenFilter::Keys)
    {
        return;
    }
    if !open(&app.ui) || !crate::framework::consume_dialog_escape(ctx) {
        return;
    }
    let u = &mut app.ui;
    #[cfg(not(target_arch = "wasm32"))]
    if !u.confirm_close && !matches!(u.close_tab, Some(crate::windows::TabClose::Ask(_))) && std::mem::take(&mut u.watchface_open) {
        return;
    }
    if u.menu_input.take().is_some()
        || u.color_profile.take().is_some()
        || u.find.take().is_some()
        || u.batch_rename.take().is_some()
        || u.import_report.take().is_some()
        || u.missing_fonts.take().is_some()
    {
        return;
    }
    if matches!(u.close_tab, Some(crate::windows::TabClose::Ask(_))) {
        u.close_tab = None;
        return;
    }
    for flag in [&mut u.confirm_close, &mut u.export_preview, &mut u.shortcuts_panel, &mut u.preferences, &mut u.about] {
        if std::mem::take(flag) {
            return;
        }
    }
}

/// Whether one of the dialogs Escape closes ([`keys`]) is open.
pub(crate) fn open(u: &crate::UiState) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if u.watchface_open {
        return true;
    }
    u.color_profile.is_some()
        || u.menu_input.is_some()
        || u.find.is_some()
        || u.batch_rename.is_some()
        || u.import_report.is_some()
        || !u.fig_import_retries.is_empty()
        || u.disk_confirmation.is_some()
        || u.missing_fonts.is_some()
        || u.confirm_close
        || matches!(u.close_tab, Some(crate::windows::TabClose::Ask(_)))
        || u.export_preview
        || u.shortcuts_panel
        || u.preferences
        || u.about
}

/// Draw the app's dialogs and cards: pending opens/imports/missing fonts, About,
/// Preferences, shortcuts, find/replace, batch rename, menu input, variables, dev compare,
/// branch, export preview, colour profile, plugin, live join/publish, online dialogs and
/// close confirmation.
pub fn show(app: &mut FigApp, ctx: &Context) {
    // Dropped files waiting to open: their card, then (once it has shown) the files.
    crate::pending_open::pending_opens(app, ctx);
    crate::import_report::show(app, ctx);
    crate::missing_fonts::show(app, ctx);
    crate::sampled_color::show(app, ctx);
    crate::check_designs::show(app, ctx);
    let t = Tokens::get(ctx);
    if app.ui.about {
        let mut open = true;
        window(tr("About FigCraft"), ctx).open(&mut open).show(ctx, |ui| {
            ui.set_width(body_width(ctx, ABOUT_WIDTH));
            tab_strip_wrapped(ui, &t, &AboutTab::ALL, AboutTab::label, &mut app.ui.about_tab, semibold(11.0));
            ui.add_space(12.0);
            scrolling_body(ui, |ui| match app.ui.about_tab {
                AboutTab::About => about_body(ui, &t),
                AboutTab::Contributors => crate::credits::contributors_ui(ui),
                AboutTab::Models => crate::credits::models_ui(ui),
            });
        });
        if !open {
            app.ui.about = false;
        }
    }
    if app.ui.preferences {
        let mut open = true;
        window(tr("Preferences"), ctx).open(&mut open).show(ctx, |ui| {
            let width = body_width(ctx, 440.0);
            ui.set_width(width);
            scrolling_body(ui, |ui| {
                ui.set_width((width - ui.spacing().scroll.allocated_width()).max(120.0));
                preferences(app, ui, &t);
                if let Some(id) = ui.memory(|m| m.focused().filter(|id| !m.had_focus_last_frame(*id)))
                    && let Some(control) = ctx.read_response(id)
                    && control.layer_id == ui.layer_id()
                    && ui.min_rect().contains(control.rect.center())
                {
                    ui.scroll_to_rect_animation(control.rect, None, egui::style::ScrollAnimation::none());
                }
            })
        });
        if !open {
            app.ui.preferences = false;
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    agent_settings(app, ctx);
    crate::shortcuts_panel::show(app, ctx);
    find_dialog(app, ctx);
    batch_rename_dialog(app, ctx);
    menu_input_dialog(app, ctx);
    crate::variables_panel::show(app, ctx);
    crate::dev_compare::show(app, ctx);
    crate::branch_ui::show(app, ctx);
    crate::version_compare::show(app, ctx);
    if app.ui.export_preview {
        export_dialog(app, ctx);
    }
    #[cfg(not(target_arch = "wasm32"))]
    watchface_export::show(app, ctx);
    color_profile_dialog(app, ctx);
    crate::plugins_ui::show(app, ctx);
    crate::live::join_dialog(app, ctx);
    crate::live::publish_dialog(app, ctx);
    crate::online::dialogs(app, ctx);
    crate::home_projects::dialogs(app, ctx);
    crate::windows::confirm_close(app, ctx);
    crate::windows::confirm_close_tab(app, ctx);
    crate::import_report::show_retry(app, ctx);
    disk_conflict::confirm(app, ctx);
}

/// Preferences, in sections by what they set: General, Appearance, Canvas, Collaboration, then on
/// the desktop Files and Integrations (the browser has no files to save to).
fn preferences(app: &mut FigApp, ui: &mut egui::Ui, t: &Tokens) {
    let prefs = app.session.prefs.clone();
    let desktop = !cfg!(target_arch = "wasm32");
    pref_heading(ui, t, tr("General"), true);
    pref_checks(
        app,
        ui,
        &[
            (tr("Keep tool selected after use"), prefs.keep_tool, "pref.keepTool"),
            (tr("New shapes use the selected layer's color"), prefs.shape_color_from_selection, "pref.shapeColorFromSelection"),
            (tr("Import SVG assets as groups"), prefs.import_assets_as_groups, "pref.importAssetsAsGroups"),
            (tr("Scale imported assets to the zoom level"), prefs.import_assets_at_zoom, "pref.importAssetsAtZoom"),
            (tr("Show new masks by default"), prefs.show_new_masks, "pref.showNewMasks"),
            (tr("Rename duplicated layers"), prefs.rename_duplicates, "pref.renameDuplicates"),
            (tr("Use number keys for opacity"), prefs.number_keys_opacity, "pref.numberKeysOpacity"),
            (tr("Scroll wheel changes number fields"), prefs.wheel_steps_fields, "pref.wheelStepsFields"),
        ],
    );
    if desktop {
        pref_checks(app, ui, &[(tr("Start on the Home screen"), prefs.start_on_home, "pref.startOnHome")]);
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.caption(tr("Nudge amount"));
        let mut small = prefs.nudge_small;
        let mut big = prefs.nudge_big;
        let (a, b) = crate::controls::nudge_amounts(ui, tr("Nudge amount"), &mut small, &mut big);
        if a.changed() || b.changed() {
            app.run("pref.nudge", json!({"small": small, "big": big}));
        }
    });
    ui.add_space(8.0);
    language(app, ui, t);

    pref_heading(ui, t, tr("Appearance"), false);
    ui.horizontal_wrapped(|ui| {
        ui.caption(tr("Theme"));
        for (l, c) in [(tr_noop("Light"), "view.themeLight"), (tr_noop("Dark"), "view.themeDark"), (tr_noop("System"), "view.themeSystem")] {
            if ui.choice(app.session.prefs.theme.eq_ignore_ascii_case(l), tr(l)).clicked() {
                app.run(c, json!({}));
            }
        }
    });
    ui.add_space(8.0);
    accent_color(app, ui);
    ui.add_space(8.0);
    interface_size(app, ui, prefs.ui_scale);
    ui.add_space(4.0);
    pref_checks(app, ui, &[(tr("Reduce motion"), prefs.reduce_motion, "pref.reduceMotion")]);
    if app.services.reduce_motion() {
        crate::widgets::label(ui, tr("Your system asks for reduced motion: animations stay off."), t.text_secondary);
    }

    pref_heading(ui, t, tr("Canvas"), false);
    pref_checks(
        app,
        ui,
        &[
            (tr("Highlight layers on hover"), prefs.highlight_on_hover, "pref.highlightHover"),
            (tr("Show dimensions on objects"), prefs.show_dimensions, "pref.showDimensions"),
            (tr("Redraw layers while dragging"), prefs.live_drag, "pref.liveDrag"),
            (tr("Scroll wheel zoom"), prefs.scroll_wheel_zoom, "pref.scrollWheelZoom"),
            (tr("Invert zoom direction"), prefs.invert_zoom, "pref.invertZoom"),
        ],
    );
    ui.add_space(8.0);
    crate::board_bar::grid_settings(app, ui);

    pref_heading(ui, t, tr("Collaboration"), false);
    let name_w = ui.available_width().min(160.0);
    ui.horizontal_wrapped(|ui| {
        ui.caption(tr("Your name"));
        crate::live::name_field(app, ui, egui::Id::unique("pref_user_name"), name_w);
    });
    ui.add_space(4.0);
    pref_checks(app, ui, &[(tr("Follow when someone spotlights"), prefs.follow_spotlight, "pref.followSpotlight")]);
    // Where the app registers itself as the opener of invite links (Windows).
    if let Some(on) = app.session.invite_links_on() {
        if crate::widgets::checkbox(ui, on, tr("Open invite links in FigCraft")) {
            app.run("collab.registerLinks", json!({"on": !on}));
        }
        crate::widgets::label(ui, tr("figcraft:// links from a browser, chat or email open this app and join the session."), t.text_secondary);
    }
    ui.add_space(8.0);
    let server_w = ui.available_width().min(220.0);
    ui.horizontal_wrapped(|ui| {
        ui.caption(tr("Server for online sharing"));
        // Where Share ▸ Online keeps files and join codes are asked; no key here
        // (preferences are saved as text).
        let name = tr("Server for online sharing");
        if let Some(url) = crate::widgets::text_field_named(ui, egui::Id::unique("pref_publish_server"), &prefs.publish_server, server_w, name) {
            app.run("pref.publishServer", json!({"url": url}));
        }
        let usual = prefs.publish_server == figcraft_engine::live::DEFAULT_SERVER;
        if crate::widgets::button(ui, tr("Reset"), false, !usual).on_hover_text(tr("Back to the FigCraft server")).clicked() {
            app.run("pref.publishServer", json!({}));
        }
    });
    if prefs.publish_server.is_empty() {
        crate::widgets::label(ui, tr("Online sharing is off: files are shared on the local network only."), t.text_secondary);
    }

    if desktop {
        pref_heading(ui, t, tr("Files"), false);
        pref_checks(
            app,
            ui,
            &[
                (tr("Save files automatically"), prefs.auto_save, "pref.autoSave"),
                (tr("Keep unsaved files when quitting"), prefs.keep_unsaved, "pref.keepUnsaved"),
            ],
        );
        if prefs.keep_unsaved {
            let note = if app.services.keeps_unsaved() {
                tr("Quitting doesn't ask to save: files with unsaved changes open again at the next start, still unsaved.")
            } else {
                tr("Unsaved files can't be kept on this computer right now: quitting asks to save them.")
            };
            crate::widgets::label(ui, note, t.text_secondary);
        }
    }

    // Images pasted from other design apps, and whether agents may use the open window (in a
    // window of its own); a heading only when there is either.
    #[cfg(not(target_arch = "wasm32"))]
    if app.services.design_image_dir().is_some() || app.agents.is_some() {
        pref_heading(ui, t, tr("Integrations"), false);
        crate::design_paste::preferences(app, ui);
        if app.agents.is_some() && crate::widgets::button(ui, tr("AI agents…"), false, true).clicked() {
            app.ui.agent_settings = true;
        }
    }
}

fn pref_checks(app: &mut FigApp, ui: &mut egui::Ui, rows: &[(&str, bool, &str)]) {
    for &(label, on, cmd) in rows {
        if crate::widgets::checkbox(ui, on, label) {
            app.run(cmd, json!({}));
        }
    }
}

/// A Preferences section's heading: a rule after the section before it, then its title, which
/// screen readers list as a heading.
fn pref_heading(ui: &mut egui::Ui, t: &Tokens, title: &str, first: bool) {
    if !first {
        ui.add_space(12.0);
        crate::widgets::separator(ui);
        ui.add_space(4.0);
    }
    let resp = ui.caption(RichText::new(title).font(semibold(12.0)).color(t.text));
    crate::a11y::heading(&resp, title);
    ui.add_space(4.0);
}

/// Preferences ▸ Language: each language by its own name; System follows the OS (the browser on
/// the web). A draft translation says so under it.
fn language(app: &mut FigApp, ui: &mut egui::Ui, t: &Tokens) {
    let menu_w = ui.available_width().min(220.0);
    ui.horizontal_wrapped(|ui| {
        ui.caption(tr("Language"));
        let langs = || {
            [("system", tr("System"))].into_iter().chain(i18n::languages().iter().filter(|l| crate::cjk::can_show(l.code)).map(|l| (l.code, l.name)))
        };
        let on = |code: &str| app.session.prefs.language.eq_ignore_ascii_case(code);
        let selected = langs().find(|(code, _)| on(code)).map_or(tr("System"), |(_, name)| name);
        let resp = crate::widgets::dropdown(ui, selected, menu_w, None);
        crate::a11y::combo(&resp, tr("Language"), selected, crate::a11y::menu_open(&resp));
        let mut pick = None;
        // Vertical-only fallback: keep the menu anchored to the dropdown's start edge.
        let alt = if ui.style().right_to_left { &[egui::RectAlign::TOP_END] } else { &[egui::RectAlign::TOP_START] };
        crate::right::menu_popup(&resp).align_alternatives(alt).show(|ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (code, name) in langs() {
                    if crate::right::menu_check(ui, on(code), name, "") {
                        pick = Some(code);
                        ui.close();
                    }
                }
            });
        });
        if let Some(code) = pick {
            app.run("pref.language", json!({"language": code}));
            ui.ctx().request_repaint();
        }
    });
    if let Some(lang) = i18n::current().filter(|l| l.draft) {
        let note = trf("{language}: draft translation, waiting for a native speaker's review.", &[("language", &lang.name)]);
        crate::widgets::label(ui, &note, t.text_secondary);
    }
}

/// Preferences › AI agents…: the shared Agents page over the saved agent settings. Without the
/// suite's `AI-MCP` flag the person's own consent comes first (*Let AI agents use this window*,
/// `connectAgents`, off by default, as PhotoCraft saves it), then the page's Allow Agent Control and
/// Control Port. With the flag the ArtCraft Launcher's switch decides (the page has no switch of
/// its own) and the page adds the folders, When FigCraft is closed and
/// the servers agents can reach. A change runs `pref.agents`, which keeps it in the preferences,
/// where `figcraft-cli mcp` reads it too.
#[cfg(not(target_arch = "wasm32"))]
fn agent_settings(app: &mut FigApp, ctx: &Context) {
    use craft_automation::ui::agents::AgentsPage;
    use craft_ui::patterns::preferences::SettingsDraft;
    const PAGE: &str = "agents";
    let Some((status, mcp_flag)) = app.agents.as_ref().map(|a| (a.status().clone(), a.mcp_flag())) else {
        app.ui.agent_settings = false;
        return;
    };
    if !app.ui.agent_settings {
        return;
    }
    let settings = app.session.prefs.agents.clone();
    let consent = figcraft_engine::agents_consent(app.session.prefs.connect_agents);
    let mut next_consent = None;
    // A list the command refused stays in the field to be corrected, rather than going back to the saved one.
    let refused = egui::Id::unique("agent_servers_refused");
    let servers = ctx.data(|d| d.get_temp::<String>(refused)).unwrap_or_else(|| app.session.prefs.agent_servers.join("\n"));
    let mut next = None;
    let mut next_servers = None;
    let mut open = true;
    window(tr("AI agents"), ctx).open(&mut open).show(ctx, |ui| {
        ui.set_width(body_width(ctx, 420.0));
        let mut draft = SettingsDraft::default();
        if draft.replace(&json!({ PAGE: &settings })).is_err() {
            return;
        }
        if !mcp_flag && crate::widgets::checkbox(ui, consent, tr("Let AI agents use this window")) {
            next_consent = Some(!consent);
        }
        if AgentsPage::new(PAGE, &mut draft, &status).mcp_flag(mcp_flag).show(ui).changed {
            next = draft.get::<figcraft_engine::AgentSettings>(PAGE).filter(|next| *next != settings);
        }
        if !mcp_flag {
            return;
        }
        // The collaboration servers agents may join and publish to, as `--automation-allow-server`
        // gives them to `figcraft-cli mcp`; none unless the person adds them.
        ui.add_space(8.0);
        ui.caption(tr("Servers agents can reach"));
        next_servers = crate::widgets::multiline_field(
            ui,
            egui::Id::unique("agent_servers"),
            &servers,
            tr("One ws:// or wss:// address per line, without a key"),
            3,
        );
        let t = Tokens::get(ui.ctx());
        crate::widgets::label(ui, tr("Agents can join and publish only on these servers. None: agents can't reach any server."), t.text_secondary);
    });
    if let Some(text) = next_servers {
        let list: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let kept = app.run("pref.agents", json!({ "allowedServers": list })).is_some();
        ctx.data_mut(|d| {
            d.remove::<String>(refused);
            if !kept {
                d.insert_temp(refused, text);
            }
        });
    }
    if let Some(connect) = next_consent {
        app.run("pref.agents", json!({ "connectAgents": connect }));
    }
    if let Some(next) = next {
        app.run(
            "pref.agents",
            json!({"allowAgentControl": next.allow_agent_control, "controlPort": next.control_port, "readRoot": next.read_root, "writeRoot": next.write_root, "whenAppClosed": next.when_app_closed}),
        );
    }
    if !open {
        app.ui.agent_settings = false;
        ctx.data_mut(|d| d.remove::<String>(refused));
    }
}

/// Preferences ▸ Accent color: the interface's colour for selection, focus, active tools and
/// primary buttons, and the foreground for Share and active tool buttons.
fn accent_color(app: &mut FigApp, ui: &mut egui::Ui) {
    let saved = &app.session.prefs.accent;
    let current = if saved.is_empty() { figcraft_engine::DEFAULT_ACCENT.to_string() } else { saved.clone() };
    let mut pick = None;
    ui.caption(tr("Accent color"));
    // The presets wrap onto more lines where their names (in a longer language, at a larger
    // interface size) don't fit the dialog's width; each keeps its dot beside its name.
    let max_w = ui.available_width();
    let gap = ui.spacing().item_spacing.x;
    let pad = 2.0 * ui.spacing().button_padding.x;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let presets: Vec<_> = figcraft_engine::ACCENT_PRESETS
        .into_iter()
        .map(|(name, hex)| {
            let label = match name {
                "green" => tr("Green"),
                "blue" => tr("Blue"),
                "purple" => tr("Purple"),
                _ => tr("Orange"),
            };
            let label_w = ui.painter().layout_no_wrap(label.into(), font.clone(), egui::Color32::PLACEHOLDER).size().x;
            let chip_w = (10.0 + gap + label_w + pad).ceil();
            (name, hex, label, chip_w)
        })
        .collect();
    let mut start = 0;
    while start < presets.len() {
        let mut used = presets[start].3;
        let mut end = start + 1;
        while end < presets.len() && used + gap + presets[end].3 <= max_w {
            used += gap + presets[end].3;
            end += 1;
        }
        ui.horizontal(|ui| {
            for &(name, hex, label, _) in &presets[start..end] {
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, crate::theme::accent_color(hex));
                if ui.choice(current == hex, label).clicked() {
                    pick = Some(name.to_string());
                }
            }
        });
        start = end;
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(hex) = theme_color_picker(ui, tr("Accent color"), crate::theme::accent_color(&current)) {
            pick = Some(hex);
        }
        let name = tr("Accent color (hex)");
        ui.caption(name);
        let typed = crate::widgets::text_field_named(ui, egui::Id::unique("pref_accent_color"), &current, 72.0, name);
        // A preset clicked while the field had focus ends the edit in the same frame: the click wins.
        if pick.is_none() {
            pick = typed;
        }
    });
    if let Some(color) = pick {
        app.run("pref.accentColor", json!({"color": color}));
        ui.ctx().request_repaint();
    }
    let t = Tokens::get(ui.ctx());
    let label = tr("Share and tool color");
    ui.horizontal_wrapped(|ui| {
        ui.caption(label);
        let picked = theme_color_picker(ui, label, t.tool_foreground);
        let automatic = ui.choice(app.session.prefs.tool_foreground.is_empty(), tr("Automatic"));
        if let Some(color) = picked.or_else(|| automatic.clicked().then(|| "auto".to_owned())) {
            app.run("pref.toolForeground", json!({"color": color}));
            ui.ctx().request_repaint();
        }
    });
}

fn theme_color_picker(ui: &mut egui::Ui, label: &str, color: egui::Color32) -> Option<String> {
    let original = [color.r(), color.g(), color.b()];
    let mut rgb = original;
    let response = ui.color_edit_button_srgb(&mut rgb);
    let [r, g, b] = rgb;
    let hex = format!("#{r:02X}{g:02X}{b:02X}");
    crate::a11y::color(&response, label, &hex);
    (rgb != original).then_some(hex)
}

/// Preferences ▸ Interface size: a size relative to the system's display scale (100 % is the
/// system's own), as a drop-down that takes effect at once. The browser has its own zoom, so there
/// the row only says so.
fn interface_size(app: &mut FigApp, ui: &mut egui::Ui, chosen: f64) {
    let t = Tokens::get(ui.ctx());
    if cfg!(target_arch = "wasm32") {
        ui.caption(tr("Interface size"));
        crate::widgets::label(ui, tr("Use your browser's zoom to change the interface size."), t.text_secondary);
        return;
    }
    let percent = |size: f64| trf("{percent}%", &[("percent", &crate::ui_scale::percent(size as f32))]);
    let shown = percent(chosen);
    let menu_w = ui.available_width().min(120.0);
    ui.horizontal_wrapped(|ui| {
        ui.caption(tr("Interface size"));
        let resp = crate::widgets::dropdown(ui, &shown, menu_w, None);
        crate::a11y::combo(&resp, tr("Interface size"), &shown, crate::a11y::menu_open(&resp));
        crate::right::menu_popup(&resp).show(|ui| {
            let focused = ui.memory(|memory| memory.focused());
            let step = ui.input(|input| {
                if input.key_pressed(egui::Key::ArrowDown) || (input.key_pressed(egui::Key::Tab) && !input.modifiers.shift) {
                    1
                } else if input.key_pressed(egui::Key::ArrowUp) || (input.key_pressed(egui::Key::Tab) && input.modifiers.shift) {
                    -1
                } else {
                    0
                }
            });
            let mut rows = Vec::with_capacity(crate::ui_scale::SIZES.len());
            for size in crate::ui_scale::SIZES {
                let label = percent(size);
                let selected = (chosen - size).abs() < 1e-6;
                let row = crate::right::menu_row(ui, &format!("{}{label}", if selected { "✓ " } else { "    " }), "", 0.0, |_, _, _| {});
                crate::a11y::menu_item(&row, &label, "", Some(selected));
                if row.has_focus() {
                    ui.memory_mut(|memory| memory.set_focus_lock_filter(row.id, egui::EventFilter { tab: true, ..Default::default() }));
                }
                rows.push(row.id);
                if row.clicked() {
                    app.run("pref.uiScale", json!({"scale": size}));
                    ui.close();
                }
            }
            // Spatial focus can jump to a control behind the popup when the menu overlaps the
            // Preferences window. Once an item is focused, walk the menu's own rows instead.
            if step != 0
                && let Some(index) = rows.iter().position(|id| Some(*id) == focused)
            {
                let next = index.saturating_add_signed(step).min(rows.len() - 1);
                ui.memory_mut(|memory| {
                    memory.request_focus(rows[next]);
                    memory.move_focus(egui::FocusDirection::None);
                });
            }
        });
    });
    crate::widgets::label(
        ui,
        tr("Relative to your system's display scaling (100% is the system's own size). Document zoom is separate."),
        t.text_secondary,
    );
    // Said in words, not only by the menu's value: the window is too small for the size chosen.
    if app.ui.ui_scale.limited {
        let note = trf(
            "The window is too small for {size}%, so the interface is drawn at {drawn}%. Make the window larger to use {size}%.",
            &[("size", &crate::ui_scale::percent(chosen as f32)), ("drawn", &crate::ui_scale::percent(app.ui.ui_scale.zoom))],
        );
        crate::widgets::label(ui, &note, t.text_secondary);
    }
}

#[cfg(test)]
mod find_window_tests {
    use egui::accesskit::Role;
    use egui::pos2;
    use figcraft_doc::NodeId;
    use figcraft_engine::Session;
    use serde_json::json;

    use crate::layers_drag_tests::Ui;

    fn create(s: &mut Session, cmd: &str, p: serde_json::Value) -> NodeId {
        NodeId(s.execute(cmd, &p).unwrap()["id"].as_u64().unwrap())
    }

    /// Clicks the button named `label`, found in the AccessKit tree.
    fn click(u: &mut Ui, label: &str) {
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        let b = nodes.iter().map(|(_, n)| n).find(|n| n.role() == Role::Button && n.label() == Some(label)).and_then(|n| n.bounds()).expect(label);
        let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        u.button(p, true);
        u.button(p, false);
        u.frame(vec![]);
    }

    /// With a frame filter, Replace all renames the frames Find shows and leaves text layers alone.
    #[test]
    fn replace_all_changes_the_filtered_layers_find_shows() {
        let mut s = Session::new();
        let t = create(&mut s, "text.create", json!({"text": "Card", "x": 0, "y": 0}));
        let f = create(&mut s, "frame.create", json!({"x": 0, "y": 80, "width": 50, "height": 50, "name": "Card"}));
        let mut u = Ui::new(s);
        u.app.ui.find = Some(super::FindUi { find: "card".into(), replace: "Tile".into(), kind: "frame", ..Default::default() });
        click(&mut u, "Find");
        assert_eq!(u.app.session.ds().unwrap().selection, vec![f], "Find shows the frame");
        click(&mut u, "Replace all");
        let doc = u.app.session.doc().unwrap();
        assert_eq!(doc.node(f).unwrap().name, "Tile", "Replace all renames what Find showed");
        assert_eq!(doc.node(t).unwrap().kind.text().unwrap().characters, "Card", "the filter keeps text layers out");
    }

    /// With All pages the list holds the matches of every page, and stepping to one goes to its page.
    #[test]
    fn all_pages_results_step_across_pages() {
        let mut s = Session::new();
        let a = create(&mut s, "text.create", json!({"text": "cat", "x": 0, "y": 0}));
        s.execute("page.add", &json!({"name": "Two"})).unwrap();
        let b = create(&mut s, "text.create", json!({"text": "a cat", "x": 0, "y": 0}));
        let mut u = Ui::new(s);
        let mut f = super::FindUi { find: "cat".into(), all_pages: true, ..Default::default() };
        super::search(&mut u.app, &mut f, false);
        assert_eq!(f.results.iter().map(|r| r.id).collect::<Vec<_>>(), vec![a, b]);
        for (k, i) in [a, b].into_iter().enumerate() {
            super::step_to(&mut u.app, &mut f, k);
            assert_eq!(u.app.session.ds().unwrap().selection, vec![i], "step {k} goes to its page and selects it");
            assert_eq!(f.results.len(), 2, "the list outlives the page change");
        }
    }
}
