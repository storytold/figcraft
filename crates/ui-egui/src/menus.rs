//! The main menu (from the engine's menu catalog), the canvas/layer context menu and the
//! Actions palette (⌘K / ⌘/).

use egui::{Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::catalog::{MENU, SEP};
use figcraft_engine::cmd::file::{clipboard_selection_name, copy_svg};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::i18n::{self, tr, tr_noop};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular};
use crate::toolbar::pretty_shortcut;

mod clipboard;
mod palette;
mod select_layer;
mod tree;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use clipboard::decode_pasted_image;
pub use clipboard::paste;
pub(crate) use clipboard::paste_event;
#[cfg(test)]
pub(crate) use clipboard::paste_from_menu;
use clipboard::text_layers_text;
pub(crate) use clipboard::{paste_mind_image, paste_mind_list, paste_mind_topics};
use palette::palette;
#[cfg(test)]
pub(crate) use palette::{ActionRow, ShortcutAction, command_sections, palette_sections, recent_row, run_action, shortcut_action};
pub use palette::{PaletteTab, set_palette, toggle_palette};
pub use select_layer::open_select_layer;
use select_layer::{SELECT_LAYER, select_layer_ask_id, select_layer_menu};
#[cfg(test)]
pub(crate) use tree::{AIM_REST, HOVER_DELAY, heading_for, in_triangle};
use tree::{At, SubmenuOptions, item_row, menu_frame, plain_row_hover, set_open, submenu_at};
pub(crate) use tree::{forget_tree, item, popup_submenu, separator, submenu};

/// Commands the UI layer implements itself (dialogs and platform actions).
pub const UI_COMMANDS: &[&str] = &[
    "plugin.import",
    "file.open",
    "file.import",
    "file.placeImage",
    "file.save",
    "file.saveAs",
    "file.export",
    "file.exportSvg",
    "edit.copyAsText",
    "edit.copyAsCss",
    "edit.copyAsSwiftUi",
    "edit.copyAsCompose",
    "edit.copyAsSvg",
    "edit.copyAsPng",
    "edit.copyLink",
    "file.copyId",
    // `motion.export {format: "gif"}` through a save dialog (and a frame rate, when asked).
    "motion.exportGif",
];

/// Engine commands that need parameters whose values [`invoke`] asks for in a dialog, so the
/// Actions palette offers them though no menu lists them.
pub const ASKED_IN_UI: &[&str] = &["motion.fromStates", "vector.generate", "board.saveTemplate"];

/// Dev Mode (the Inspect tab) refuses command `id` from the menus, shortcuts, clipboard, the
/// Pages list, the layers panel, files dropped on the canvas and the Assets panel: it edits the
/// design ([`figcraft_engine::devinspect::dev_mode_allows`]). Says so when it does.
pub fn dev_mode_refuses(app: &mut FigApp, id: &str) -> bool {
    let refused = app.ui.right_tab == crate::RightTab::Inspect && !figcraft_engine::devinspect::dev_mode_allows(id);
    if refused {
        app.toast(tr("Developer Mode only inspects: switch to Design (Shift+D) to edit"));
    }
    refused
}

/// Remember an action run from the palette for its Recents (newest first, capped).
pub fn record_recent(app: &mut FigApp, key: &str) {
    let r = &mut app.session.prefs.recent_actions;
    if r.first().is_some_and(|f| f == key) {
        return;
    }
    r.retain(|k| k != key);
    r.insert(0, key.to_string());
    r.truncate(figcraft_engine::MAX_RECENT_ACTIONS);
}

/// Put `id`'s link ([`figcraft_doc::NodeId::link`]) on the clipboard and say so. It goes through the
/// control-channel fence (`clipboard_set_text`): a synthetic gesture never replaces the user's
/// clipboard.
pub(crate) fn copy_link(app: &mut FigApp, id: figcraft_doc::NodeId) {
    app.clipboard_set_text(&id.link());
    app.toast(tr("Link copied"));
}

/// Put open file `uid`'s link ([`figcraft_engine::Session::file_link`]), which an agent's call
/// takes as its `document`, on the clipboard and say so (File ▸ Copy file ID, a file tab's menu).
pub(crate) fn copy_file_id(app: &mut FigApp, uid: u64) {
    app.clipboard_set_text(&figcraft_engine::Session::file_link(uid));
    app.toast(tr("File ID copied"));
}

/// Run a menu, shortcut or palette action by id: actions that need the UI (dialogs, panels, the
/// clipboard) are handled here, the rest go to the engine.
pub fn invoke(app: &mut FigApp, id: &str) {
    if dev_mode_refuses(app, id) {
        return;
    }
    match id {
        // Edit ▸ Delete (and the Delete binding) with an interaction open in the Prototype tab
        // removes that interaction, not the layer (#767).
        "edit.delete" if app.ui_context.clone().is_some_and(|ctx| crate::proto_panel::delete_selected_interaction(app, &ctx)) => {}
        // With rings of the smart selection marked, only those layers go and the rest close up.
        "edit.delete" if app.ui_context.clone().is_some_and(|ctx| crate::selection_spacing::delete_marked(app, &ctx)) => {}
        // After a click in the Pages list, while the list is on screen and its file open, with no
        // layers selected, it deletes the current page (#859).
        "edit.delete" if crate::layers::pages_have_keyboard(app) && app.session.selection().is_empty() => {
            if let Ok(page) = app.session.page() {
                crate::layers::delete_page(app, page);
            }
        }
        // Otherwise the list gives up the keyboard: once Delete has taken layers selected since the
        // click (Select all, say), a second Delete must not take the page.
        "edit.delete" if app.ui.pages_focus.is_some() => {
            app.ui.pages_focus = None;
            app.run(id, json!({}));
        }
        // Layers marked on their smart-selection rings duplicate in line, making room in the row.
        "edit.duplicate" if app.ui_context.clone().is_some_and(|ctx| crate::selection_spacing::duplicate_marked(app, &ctx)) => {}
        "library.acceptUpdates" => crate::assets_panel::open_update_review(app),
        "file.open" => app.open_dialog(),
        // From the keyboard, a menu or the Actions palette, typing goes on in what was made.
        "board.nextSticky" | "board.mindMapAdd" | "board.mindMap" | "board.codeBlock" => {
            app.run(id, json!({"edit": true}));
        }
        "help.checkForUpdates" | "app.checkForUpdates" => crate::updates_ui::check(app),
        "plugin.import" => crate::plugins_ui::import_dialog(app),
        "file.import" => app.import_dialog(false),
        "file.placeImage" => app.import_dialog(true),
        "file.save" => app.save_in_background(),
        "file.saveAs" => app.save_as_dialog(),
        "file.openRecent" => {
            app.ui.home = true;
            app.ui.home_view.section = crate::home::Section::Recents;
        }
        // From the home screen too: the new or reopened file comes to the front.
        "file.new" | "file.newBoard" | "file.reopenClosed" => {
            if app.run_user(id, json!({})).is_some() {
                crate::tabs::pause_present(app);
                app.ui.home = false;
            }
        }
        "file.saveVersion" => crate::versions::start_save(app),
        "branch.create" => crate::versions::start_branch(app),
        "file.export" | "file.exportSvg" => app.ui.export_preview = true,
        "file.exportFramesPdf" => export_page_file(app, id, "pdf", json!({})),
        "file.exportPrototypeHtml" => export_page_file(app, id, "html", json!({})),
        #[cfg(not(target_arch = "wasm32"))]
        "motion.export" => export_motion(app, "mp4", None),
        // The open page's animation as a GIF, like the timeline's Export button.
        "motion.exportGif" => {
            let page = app.session.page().ok();
            export_motion_gif(app, page);
        }
        "file.exportMarkdown" => {
            let sel = app.session.selection();
            let doc = app.session.doc().ok();
            if matches!((doc, &sel[..]), (Some(d), [i]) if figcraft_engine::markdown_doc::document_of(d, *i).is_some()) {
                export_page_file(app, id, "md", json!({}));
            } else {
                app.toast(tr("Select a document to export it as Markdown"));
            }
        }
        // The first selected layer's code, as Developer Mode shows it in that language.
        "edit.copyAsCss" | "edit.copyAsSwiftUi" | "edit.copyAsCompose" => {
            use figcraft_engine::codegen::CodeLang;
            let (lang, done) = match id {
                "edit.copyAsSwiftUi" => (CodeLang::SwiftUi, tr("Copied as SwiftUI")),
                "edit.copyAsCompose" => (CodeLang::Compose, tr("Copied as Compose")),
                _ => (CodeLang::Css, tr("Copied as CSS")),
            };
            let ids = app.session.selection();
            if let (Some(first), Ok(doc)) = (ids.first(), app.session.doc()) {
                let code = figcraft_engine::codegen::code_for(doc, *first, lang);
                app.clipboard_set_text(&code);
                app.toast(done);
            }
        }
        "edit.copyAsSvg" => {
            let ids = app.session.selection();
            if let Ok(doc) = app.session.doc()
                && let Some(svg) = copy_svg(doc, &ids)
            {
                let name = clipboard_selection_name(doc, &ids).to_owned();
                app.clipboard_set_svg(&svg, &name);
                app.toast(tr("Copied as SVG"));
            }
        }
        "edit.copyAsPng" => {
            let ids = app.session.selection();
            if let Some((mut pix, profile)) =
                app.session.doc().ok().and_then(|d| Some((figcraft_engine::cmd::file::copy_png(d, &ids)?, d.color_profile)))
            {
                // Clipboard images are read as sRGB.
                figcraft_render::to_srgb(&mut pix, profile);
                let rgba = figcraft_render::to_rgba8(&pix);
                app.clipboard_set_png(pix.width(), pix.height(), &rgba);
                app.toast(tr("Copied as PNG"));
            }
        }
        "edit.copyAsText" => {
            let doc = app.session.doc().ok();
            let text: Vec<String> = app
                .session
                .selection()
                .iter()
                .filter_map(|i| doc.and_then(|d| d.node(*i)).and_then(|n| n.kind.text().map(|t| t.characters.clone())))
                .collect();
            app.clipboard_set_text(&text.join("\n"));
            app.toast(tr("Copied as text"));
        }
        "edit.copyLink" => {
            // The selected layer's link, else the page's (#2507).
            if let Some(id) = app.session.selection().first().copied().or_else(|| app.session.page().ok()) {
                copy_link(app, id);
            }
        }
        // The file in front, from the menu or the Actions palette: the keyboard's way to it.
        "file.copyId" => {
            if let Ok(uid) = app.session.ds().map(|d| d.uid) {
                copy_file_id(app, uid);
            }
        }
        "edit.findReplace" => app.ui.find = Some(Default::default()),
        // The Actions palette invokes commands without parameters. These values are edited in
        // Preferences; sending an empty object would either fail or silently reset a preference.
        "pref.language" | "pref.userName" | "pref.publishServer" | "pref.nudge" | "pref.accentColor" | "pref.toolForeground" => {
            app.run("app.preferences", json!({}));
        }
        // The file name in the left panel's header turns into its editor, the name selected.
        "file.rename" if app.session.front_is_hosted() => {
            app.run_user(id, json!({"name": ""}));
        }
        "file.rename" => {
            app.ui.left_tab = crate::LeftTab::File;
            app.ui.open_left_panel();
            app.ui.rename_file = true;
        }
        "text.link" => app.ui.menu_input = Some(crate::dialogs::MenuInput::Link(String::new())),
        "vector.offset" => app.ui.menu_input = Some(crate::dialogs::MenuInput::Offset(0.0)),
        "vector.simplify" => {
            if app.simplify_refused() {
                return;
            }
            let amount = crate::dialogs::SIMPLIFY_DEFAULT;
            app.ui.menu_input = Some(crate::dialogs::MenuInput::Simplify { amount, preview: amount });
        }
        "object.moveToPage" => app.ui.menu_input = Some(crate::dialogs::MenuInput::MoveToPage),
        "board.saveTemplate" => app.ui.menu_input = Some(crate::dialogs::MenuInput::SaveTemplate { name: String::new(), confirm: false }),
        "motion.fromStates" => app.ui.menu_input = Some(crate::dialogs::MenuInput::MotionFromStates),
        // The description is typed in the Agent tab's composer.
        #[cfg(not(target_arch = "wasm32"))]
        "vector.generate" => crate::chat::describe_vector(app),
        "object.batchRename" => {
            let ids = app.session.selection();
            if !ids.is_empty() {
                crate::dialogs::open_batch_rename(app, &ids);
            }
        }
        "tool.set" => app.ui.tool_flyout = Some("move"),
        "page.select" => {
            app.ui.left_tab = crate::LeftTab::File;
            app.ui.open_left_panel();
            app.ui.pages_open = true;
        }
        // From a menu the link is pasted into the Join dialog (`collab.join {link}` joins directly).
        "collab.join" => crate::live::open_join(app, ""),
        // So is the server address for publishing (it carries the server key).
        "collab.publish" => crate::live::open_publish(app),
        "edit.copyProperties" => {
            if app.run(id, json!({})).is_some() {
                app.toast(tr("Properties copied"));
            }
        }
        // A fill, stroke or effect row highlighted in the Design panel: that paint or effect.
        "edit.copy" if crate::property_rows::current(app).is_some() => {
            crate::property_rows::copy_highlighted(app);
        }
        "edit.copy" | "edit.cut" => {
            let ids = app.session.selection();
            // For other apps: text layers' text, other layers as SVG; taken before a cut removes them.
            let doc = app.session.doc().ok();
            // Points or segments selected in vector edit mode copy just those: the whole vector's
            // SVG would misdescribe them.
            let partial = app
                .session
                .ds()
                .ok()
                .and_then(|d| d.vector_edit.as_ref())
                .is_some_and(|ve| ve.parts().iter().any(|p| !p.vertices.is_empty() || !p.segments.is_empty()));
            let rich = doc.filter(|_| !partial).and_then(|d| figcraft_engine::textedit::layers_rich_text(d, &ids));
            let plain = doc.filter(|_| !partial).and_then(|d| text_layers_text(d, &ids));
            let name = doc.map_or("Selection", |d| clipboard_selection_name(d, &ids)).to_owned();
            let svg = doc.filter(|_| !partial && plain.is_none()).and_then(|d| copy_svg(d, &ids));
            let native_cut_only = id == "edit.cut" && !app.control_synthetic && !partial && !ids.is_empty() && plain.is_none() && svg.is_none();
            let ran = app.run(id, json!({}));
            if native_cut_only && ran.is_some() {
                app.toast(tr("Cut to FigCraft’s clipboard. This selection could not be exported as SVG."));
            }
            // A partial copy put temporary layers on the engine clipboard; mirror their SVG.
            let refused = partial && ran.is_none();
            let svg = if partial { ran.and_then(|_| figcraft_engine::cmd::edit::clipboard_svg(&app.session)) } else { svg };
            // Mirror to the system clipboard (text or SVG, else a marker) and remember it, so a
            // later paste knows whether the clipboard still holds our layers. Control-channel
            // gestures keep the engine's copy but never replace the user's clipboard; `run` then
            // invalidates the old mirror because it no longer describes the engine clipboard.
            if !app.control_synthetic && !refused {
                let text = if let Some(svg) = svg {
                    app.clipboard_set_svg(&svg, &name);
                    svg
                } else {
                    let text = plain.unwrap_or_else(|| format!("figcraft://clipboard/{}", ids.len()));
                    app.clipboard_set_text(&text);
                    text
                };
                app.ui.last_copy = Some(text);
                app.ui.last_copy_generation = app.session.clipboard.layers_generation;
                app.ui.text_copy = rich;
            }
        }
        "edit.paste" => clipboard::paste_from_menu(app, None),
        "edit.pasteReplace" => clipboard::paste_replace(app),
        "file.close" if app.session.ds().is_ok_and(|d| d.is_dirty() && d.branch_of.is_none() && !d.hosted) => {
            crate::windows::ask_close_tab(app, app.session.active);
        }
        _ => {
            app.run(id, json!({}));
        }
    }
}

/// The Motion timeline of `page` (else the open page) of the file in front as an animated GIF.
/// A dialog asks first ([`crate::dialogs::MenuInput::GifExport`]) whether the GIF repeats, which
/// frame, when more than one visible frame is animated, and a lower rate, when the timeline is
/// faster than a GIF plays.
pub(crate) fn export_motion_gif(app: &mut FigApp, page: Option<figcraft_doc::NodeId>) {
    let Some(page) = page.or_else(|| app.session.page().ok()) else { return };
    let Ok(ds) = app.session.ds() else { return };
    let timeline = ds.doc.timelines.get(&page).copied().unwrap_or_default().sanitized();
    let (doc, fps, looping) = (ds.uid, timeline.fps, timeline.looping);
    let frames = figcraft_engine::cmd::animation::gif_frames(&ds.doc, page);
    if frames.is_empty() {
        // Nothing to choose: the command says why it can't export.
        export_motion_gif_at(app, doc, page, None, None, looping);
        return;
    }
    app.ui.menu_input = Some(crate::dialogs::MenuInput::GifExport { doc, page, fps, frames, node: None, looping });
}

/// `page`'s Motion timeline in the file `doc` (a document uid) as an animated GIF of `node` (else
/// the page's first animated frame) at `fps` (else the timeline's rate), repeating forever when
/// `looping` and playing once otherwise: through a save dialog,
/// drawn and encoded off the UI thread as a video is, or as a browser download made a step a frame
/// ([`poll_gif_export`]). The file and page are fixed when the export starts, so they are the ones
/// exported whichever is open when the dialog answers; a file closed meanwhile exports nothing.
pub(crate) fn export_motion_gif_at(
    app: &mut FigApp,
    doc: u64,
    page: figcraft_doc::NodeId,
    node: Option<figcraft_doc::NodeId>,
    fps: Option<u32>,
    looping: bool,
) {
    let mut params = json!({"format": "gif", "page": page.0, "loop": looping});
    if let Some(node) = node {
        params["node"] = json!(node.0);
    }
    if let Some(fps) = fps {
        params["fps"] = json!(fps);
    }
    // The file the export started in, in front while its dialog opens (the dialog keeps it).
    let Ok(forward) = app.session.bring_forward(&json!(doc)) else {
        app.toast(tr("The file to export was closed"));
        return;
    };
    let name = app.session.doc().map(|d| d.name.clone()).unwrap_or_else(|_| "Untitled".into());
    let file = format!("{name}.gif");
    #[cfg(not(target_arch = "wasm32"))]
    if !app.services.downloads() {
        save_motion_export(app, doc, &file, "gif", params);
        app.session.put_back(forward);
        return;
    }
    start_gif_download(app, file, &params);
    app.session.put_back(forward);
}

/// A GIF export a browser download takes, made a step a frame so the editor keeps answering.
pub struct GifDownload {
    run: figcraft_engine::cmd::animation::GifRun,
    /// The download's file name, and the last progress shown.
    name: String,
    shown: u32,
}

/// Start the GIF `params` asks for as a download ([`poll_gif_export`] makes it).
fn start_gif_download(app: &mut FigApp, name: String, params: &serde_json::Value) {
    if app.ui.gif_export.is_some() {
        app.toast(tr("A GIF is already being exported"));
        return;
    }
    match figcraft_engine::cmd::animation::GifJob::prepare(&app.session, params) {
        Ok(job) => {
            app.ui.gif_export = Some(GifDownload { run: job.start(), name, shown: 0 });
            app.toast(tr("Exporting GIF…"));
            if let Some(ctx) = &app.ui_context {
                ctx.request_repaint();
            }
        }
        Err(e) => app.show_error(e.to_string()),
    }
}

/// Each frame: one step of the GIF download under way, its progress in the toast, and once it is
/// done the download and what it left out (or why it failed).
pub(crate) fn poll_gif_export(app: &mut FigApp) {
    let Some(mut g) = app.ui.gif_export.take() else { return };
    match g.run.step() {
        Some(Ok(mut r)) => {
            if app.download(&g.name, &r) {
                r["name"] = json!(g.name);
                crate::dialogs::fig_exported(app, &r);
            }
        }
        Some(Err(e)) => app.show_error(e.to_string()),
        None => {
            let (done, all) = g.run.progress();
            // Frames drawn so far, of the frames in all: each is measured, then drawn.
            let (drawn, frames) = (done.saturating_sub(all / 2), all / 2);
            if drawn != g.shown && drawn > 0 {
                g.shown = drawn;
                // Replaces the toast in place: the notifications keep only the start and the end.
                let msg = crate::i18n::trf("Exporting GIF: frame {drawn} of {all}", &[("drawn", &drawn), ("all", &frames)]);
                app.ui.toast = Some((msg, crate::clock::ToastClock::Raised));
            }
            if let Some(ctx) = &app.ui_context {
                ctx.request_repaint();
            }
            app.ui.gif_export = Some(g);
        }
    }
}

/// The page's Motion timeline in `format`: JSON at once, a video (`mp4`, `webm`) after a dialog
/// asks its quality and frame rate ([`crate::dialogs::MenuInput::VideoExport`], the timeline's to start with).
/// A video of `node` (a top-level frame) shows that frame alone, at its own size.
pub(crate) fn export_motion(app: &mut FigApp, format: &'static str, node: Option<figcraft_doc::NodeId>) {
    #[cfg(not(target_arch = "wasm32"))]
    if format != "json" {
        let Ok(page) = app.session.page() else { return };
        let Ok(ds) = app.session.ds() else { return };
        let fps = ds.doc.timelines.get(&page).copied().unwrap_or_default().sanitized().fps;
        app.ui.menu_input =
            Some(crate::dialogs::MenuInput::VideoExport { doc: ds.uid, page, format, fps, quality: figcraft_format::video::DEFAULT_QUALITY, node });
        return;
    }
    // The browser version exports no video, so there is no frame to scope.
    #[cfg(target_arch = "wasm32")]
    let _ = node;
    export_page_file(app, "motion.export", format, json!({"format": format}));
}

/// `page`'s Motion timeline in the file `doc` (a document uid) as a `format` video at `fps`
/// frames a second, leaving the timeline's own rate as it is: through a save dialog, rendered and
/// encoded off the UI thread, since a long animation would freeze the window. The file and page
/// are fixed when the export starts, as [`export_motion_gif_at`] fixes them. With `node` (a
/// top-level frame) the video is that frame alone, in its box as designed, and named after it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn export_video_at(
    app: &mut FigApp,
    doc: u64,
    page: figcraft_doc::NodeId,
    format: &'static str,
    fps: u32,
    quality: u8,
    node: Option<figcraft_doc::NodeId>,
) {
    let Ok(forward) = app.session.bring_forward(&json!(doc)) else {
        app.toast(tr("The file to export was closed"));
        return;
    };
    let file = app.session.doc().ok();
    let name = node.and_then(|n| file?.node(n)).map(|n| n.name.clone());
    let name = name.or_else(|| file.map(|d| d.name.clone())).unwrap_or_else(|| "Untitled".into());
    let mut params = json!({"format": format, "page": page.0, "fps": fps, "quality": quality});
    if let Some(node) = node {
        // The frame's box as designed, held still, not what it and its content cover over the timeline.
        params["node"] = json!(node.0);
        params["nodeBox"] = json!(true);
    }
    // A layer's name may hold `/` or other characters a file name can't.
    let name = figcraft_engine::cmd::file::safe_file_name(&name);
    save_motion_export(app, doc, &format!("{name}.{format}"), format, params);
    app.session.put_back(forward);
}

/// `motion.export` with `params` of the file `doc`, saved as `file` (an `ext` file) where a save
/// dialog says and drawn off the UI thread.
#[cfg(not(target_arch = "wasm32"))]
fn save_motion_export(app: &mut FigApp, doc: u64, file: &str, ext: &'static str, params: Value) {
    app.pick_save(tr("Export"), file, &[ext], move |app, path| {
        // The dialog brings the file back in front only in a window that shows it: its tab
        // may have moved to another window meanwhile, so it is found again here.
        let Ok(forward) = app.session.bring_forward(&json!(doc)) else {
            app.toast(tr("The file to export was closed"));
            return;
        };
        crate::control_async::spawn_motion_export(app, path, params);
        app.session.put_back(forward);
    });
}

/// Every visible top-level frame of the page in one file (`id` writes it with `params`, `ext` names
/// it), through a save dialog or a browser download: a PDF page each, or the prototype as HTML; the
/// selected document's Markdown, or the page's Motion timeline as JSON or a GIF. `params` is fixed
/// when the export starts: a page given there is the one exported, whichever page is open when the
/// save dialog answers. The toast counts what was left out.
pub(crate) fn export_page_file(app: &mut FigApp, id: &str, ext: &str, params: Value) {
    let name = app.session.doc().map(|d| d.name.clone()).unwrap_or_else(|_| "Untitled".into());
    let file = format!("{name}.{ext}");
    if app.services.downloads() {
        if let Some(mut r) = app.run(id, params)
            && app.download(&file, &r)
        {
            r["name"] = json!(file);
            crate::dialogs::fig_exported(app, &r);
        }
        return;
    }
    let id = id.to_string();
    app.pick_save(tr("Export"), &file, &[ext], move |app, p| {
        let mut params = params;
        params["path"] = json!(p.to_string_lossy());
        if let Some(r) = app.run(&id, params) {
            crate::dialogs::fig_exported(app, &r);
        }
    });
}

/// Whether a menu id is available (registered in the engine or handled by the UI).
pub fn available(id: &str) -> bool {
    !id.is_empty()
        && (figcraft_engine::find_command(id).is_some() || UI_COMMANDS.contains(&id))
        && (PLUGINS_RUN || !is_plugin_command(id))
        && !platform_hides(id)
}

/// Command `id` can't be used on the file in front, as its page keeps and names it.
pub(crate) fn hosted_refuses(app: &FigApp, id: &str) -> bool {
    match id {
        "file.close" => app.session.ds().is_ok_and(|d| d.hosted),
        "file.rename" => app.session.front_is_hosted(),
        _ => false,
    }
}

/// Commands this platform can't run, left out of its menus: the browser can neither start another
/// app nor see the file it saves, has no video encoder, and has no Agent tab to draw a vector with.
fn platform_hides(id: &str) -> bool {
    cfg!(target_arch = "wasm32") && matches!(id, "image.editInPhotoCraft" | "motion.export" | "vector.generate")
}

/// Whether this build runs plugins. The browser version has no plugin runtime (#2720): its main
/// menu has no Plugins menu and the plugin commands are unavailable everywhere else.
pub const PLUGINS_RUN: bool = !cfg!(target_arch = "wasm32");

/// A command of the Plugins menu (running, managing or importing plugins).
fn is_plugin_command(id: &str) -> bool {
    id.starts_with("plugins.") || id.starts_with("plugin.")
}

/// Command `id`'s row is highlighted: with Shift held on Select matching, the canvas outlines the
/// layers it would select.
fn preview_matching(app: &mut FigApp, ctx: &egui::Context, id: &str) {
    if id == "select.matching" && ctx.input(|i| i.modifiers.shift) {
        app.ui.match_preview = true;
    }
}

/// Draw one level of the main menu:`prefix` is the menu path ("File", "Edit/Copy as").
fn menu_level(app: &mut FigApp, ui: &mut Ui, prefix: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    // The installed plugins head the Plugins menu.
    if prefix == "Plugins" && crate::plugins_ui::menu(app, ui, &t) {
        return true;
    }
    let mut clicked = None;
    let mut subs: Vec<String> = Vec::new();
    let mut last_sep = true;
    for m in MENU.iter() {
        if m.menu == prefix {
            if m.label == SEP {
                if !last_sep {
                    separator(ui);
                    last_sep = true;
                }
                continue;
            }
            if platform_hides(m.id) {
                continue;
            }
            last_sep = false;
            if m.id == "file.openRecent" {
                if recent_menu(app, ui, prefix, m.label, &i18n::menu_item(m.id, m.label), &t) {
                    return true;
                }
                continue;
            }
            // One window in the browser.
            let enabled = available(m.id) && !hosted_refuses(app, m.id) && !(m.id == "window.new" && ui.ctx().embed_viewports());
            let checked = figcraft_engine::cmd::view::checked(&app.session, m.id).unwrap_or(false);
            let (hit, highlighted) =
                item_row(ui, &i18n::menu_item(m.id, m.label), crate::shortcuts::shortcut(m.id).unwrap_or(""), enabled, checked, &t);
            if hit && enabled {
                clicked = Some(m.id);
            }
            if highlighted {
                preview_matching(app, ui.ctx(), m.id);
            }
        } else if let Some(rest) = m.menu.strip_prefix(prefix).and_then(|r| r.strip_prefix('/')) {
            let sub = rest.split('/').next().unwrap_or(rest).to_string();
            if !subs.contains(&sub) {
                subs.push(sub.clone());
                last_sep = false;
                let full = format!("{prefix}/{sub}");
                if submenu(ui, &full, tr(&sub), &t, |ui| menu_level(app, ui, &full).then_some(())).is_some() {
                    return true;
                }
            }
        }
    }
    if let Some(id) = clicked {
        invoke(app, id);
        return true;
    }
    false
}

/// File ▸ Open recent: the recent files (greyed when the file is gone) and Clear recent. `key` is
/// the menu's English label, `label` the one shown. Returns whether an item ran.
fn recent_menu(app: &mut FigApp, ui: &mut Ui, prefix: &str, key: &str, label: &str, t: &Tokens) -> bool {
    let picked = submenu(ui, &format!("{prefix}/{key}"), label, t, |ui| {
        let recents = recent_files(app);
        let mut picked = None;
        for r in &recents {
            if item(ui, &r.name, "", r.exists, false, t) && r.exists {
                picked = Some(json!({"path": r.path}));
            }
        }
        if !recents.is_empty() {
            separator(ui);
        }
        if item(ui, tr("Clear recent"), "", !recents.is_empty(), false, t) && !recents.is_empty() {
            picked = Some(json!({"clear": true}));
        }
        picked
    });
    let Some(params) = picked else { return false };
    open_recent(app, params);
    true
}

/// A file of File ▸ Open recent.
pub struct RecentFile {
    pub path: String,
    /// Its file name, as the menu shows it.
    pub name: String,
    /// Whether it is still there: a gone file is greyed.
    pub exists: bool,
}

/// The files File ▸ Open recent lists, most recent first.
pub fn recent_files(app: &FigApp) -> Vec<RecentFile> {
    crate::home_recents::listed(&app.session.prefs.recent_files)
        .map(|p| {
            let path = std::path::Path::new(p);
            let name = path.file_name().map_or_else(|| p.clone(), |f| f.to_string_lossy().into_owned());
            RecentFile { path: p.clone(), name, exists: path.exists() }
        })
        .collect()
}

/// [`recent_files`] without touching the disk, for a menu rebuilt every frame (the macOS menu
/// bar): the files as the recent files' reader last listed them ([`poll_recent_files`],
/// [`read_recent_files`]), and whether
/// each is there as the Home screen's reader last found it, a file it hasn't looked at yet counting
/// as there.
pub fn known_recent_files(app: &FigApp) -> Vec<RecentFile> {
    let recents = &app.ui.home_view.recents;
    recents
        .menu_files
        .1
        .iter()
        .map(|p| {
            let path = std::path::Path::new(p);
            let name = path.file_name().map_or_else(|| p.clone(), |f| f.to_string_lossy().into_owned());
            RecentFile { path: p.clone(), name, exists: recents.exists(p).unwrap_or(true) }
        })
        .collect()
}

/// Have the Home screen's reader list the recent files again now and look at each, on its own
/// thread: checking them against the file roots can reach the disk too.
pub fn read_recent_files(app: &mut FigApp, ctx: &egui::Context) {
    let recents = &mut app.ui.home_view.recents;
    recents.list(ctx, &app.session.prefs.recent_files);
    recents.ask_again();
    let time = ctx.input(|i| i.time);
    // Until the list is the one refreshed: a list the refresh takes in has its new files asked about.
    loop {
        let paths = recents.menu_files.1.clone();
        recents.refresh(ctx, &paths, time);
        if paths == recents.menu_files.1 {
            break;
        }
    }
}

/// Take in what the recent files' reader found since ([`read_recent_files`]), and have it list the
/// recent files again when they changed.
pub fn poll_recent_files(app: &mut FigApp, ctx: &egui::Context) {
    if app.ui.home_view.recents.menu_files.0 != app.session.prefs.recent_files {
        app.ui.home_view.recents.list(ctx, &app.session.prefs.recent_files);
    }
    let time = ctx.input(|i| i.time);
    app.ui.home_view.recents.poll(ctx, time);
}

/// Run an Open recent item: `{"path"}` opens that file, `{"clear": true}` clears the list.
pub fn open_recent(app: &mut FigApp, params: Value) {
    // Through the user path, so an import report shows; `file.openRecent` also drops a file that is gone.
    if app.run_user("file.openRecent", params).is_some_and(|r| r.get("index").is_some()) {
        app.ui.home = false;
    }
}

/// Open the main menu at top-level menu `top` (control channel).
pub fn open_main_menu(ctx: &egui::Context, top: &str) {
    set_open(ctx, main_menu_id(), "", Some(top));
}

/// The context menu's area (and menu tree).
fn ctx_menu_id() -> Id {
    Id::unique("ctx_menu")
}

/// The main menu's area.
pub fn main_menu_id() -> Id {
    Id::unique("main_menu")
}

/// Whether the pointer is over a menu (any foreground area).
fn over_menu(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.pointer.interact_pos()).and_then(|p| ctx.layer_id_at(p)).is_some_and(|l| l.order == egui::Order::Foreground)
}

/// The main menu's top-level menus, in order (the catalog's other paths, such as Tools, are not shown).
pub const TOP_MENUS: &[&str] = &[
    tr_noop("File"),
    tr_noop("Edit"),
    tr_noop("View"),
    tr_noop("Object"),
    tr_noop("Text"),
    tr_noop("Arrange"),
    tr_noop("Vector"),
    tr_noop("Plugins"),
    tr_noop("Preferences"),
    tr_noop("Libraries"),
    tr_noop("Help"),
];

/// Draw the main and context menu trees: forget closed/stale submenu state, apply
/// control-channel Select-layer open/close, close on outside click or Escape, then draw the
/// colour picker and palette popups.
pub fn popups(app: &mut FigApp, ctx: &egui::Context) {
    let t = Tokens::get(ctx);
    // Set again below while Shift is held on Select matching; the canvas drew before the menus,
    // so a change repaints it.
    let previewed = std::mem::take(&mut app.ui.match_preview);
    // A closed menu forgets its open submenus (and a context menu opened somewhere else starts
    // afresh), so neither reopens with a stale submenu showing.
    if !app.ui.main_menu {
        forget_tree(ctx, main_menu_id());
    }
    let ctx_at = app.ui.context_menu.as_ref().map(|(p, _)| *p);
    let ctx_seen = Id::unique("ctx_menu_at");
    if ctx.data(|d| d.get_temp::<Option<egui::Pos2>>(ctx_seen)) != Some(ctx_at) {
        ctx.data_mut(|d| d.insert_temp(ctx_seen, ctx_at));
        forget_tree(ctx, ctx_menu_id());
    }
    // Select layer opened or closed from the control channel.
    if let Some(open) = ctx.data_mut(|d| d.remove_temp::<bool>(select_layer_ask_id())) {
        set_open(ctx, ctx_menu_id(), "", open.then_some(SELECT_LAYER));
    }
    // Main menu.
    if app.ui.main_menu {
        let mut close = false;
        let area = egui::Area::new(main_menu_id())
            .fixed_pos(pos2(8.0, crate::tabs::HEIGHT + 48.0))
            .order(egui::Order::Foreground)
            .constrain_to(tree::vertical_bounds(ctx))
            .show(ctx, |ui| {
                menu_frame(ui, &t, At { root: main_menu_id(), path: String::new() }, false, |ui| {
                    // Quick actions search row.
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                    plain_row_hover(ui, &resp);
                    a11y::menu_item(&resp, tr("Actions…"), crate::shortcuts::shortcut("app.actions").unwrap_or(""), None);
                    ui.painter().rect_filled(r.shrink(2.0), CornerRadius::same(5), Color32::from_white_alpha(18));
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(pos2(r.min.x + 16.0, r.center().y), vec2(14.0, 14.0)),
                        Icon::Search,
                        t.menu_dim,
                    );
                    ui.painter().text(pos2(r.min.x + 32.0, r.center().y), Align2::LEFT_CENTER, tr("Actions…"), regular(12.0), t.menu_dim);
                    ui.painter().text(
                        pos2(r.max.x - 10.0, r.center().y),
                        Align2::RIGHT_CENTER,
                        pretty_shortcut(crate::shortcuts::shortcut("app.actions").unwrap_or("")),
                        regular(12.0),
                        t.menu_dim,
                    );
                    if resp.clicked() {
                        set_palette(&mut app.ui, true);
                        close = true;
                    }
                    ui.add_space(6.0);
                    for top in TOP_MENUS.iter().filter(|top| PLUGINS_RUN || **top != "Plugins") {
                        if submenu_at(
                            ui,
                            SubmenuOptions {
                                area: Id::unique(("menu", *top)),
                                key: top,
                                label: tr(top),
                                gap: 12.0,
                                constrain: false,
                                tokens: &t,
                                themed: false,
                            },
                            |ui| menu_level(app, ui, top).then_some(()),
                        )
                        .is_some()
                        {
                            close = true;
                        }
                    }
                });
            });
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed()) && !over_menu(ctx) || ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if close || (clicked_outside && !area.response.hovered()) {
            app.ui.main_menu = false;
            forget_tree(ctx, main_menu_id());
        }
    }
    // Context menu (from the keyboard: at the focused layer row or the canvas selection, taking the
    // keyboard from the control with it).
    if std::mem::take(&mut app.ui.key_menu) {
        a11y::context_menu(app, ctx);
    }
    if let Some((pos, ids)) = app.ui.context_menu.clone() {
        if let Some(f) = ctx.memory(|m| m.focused()) {
            a11y::popup(&mut app.ui.nav, f, Id::unique("ctx_menu"));
        }
        let mut close = false;
        let area = egui::Area::new(ctx_menu_id()).fixed_pos(pos).order(egui::Order::Foreground).constrain(true).show(ctx, |ui| {
            menu_frame(ui, &t, At { root: ctx_menu_id(), path: String::new() }, false, |ui| {
                if select_layer_menu(app, ui, pos, &t) {
                    close = true;
                }
                let has_sel = !ids.is_empty();
                // The agent, first for a selection: ask about it, or one of the quick requests.
                #[cfg(not(target_arch = "wasm32"))]
                if has_sel && crate::chat::context_menu(app, ui, &t, &ids) {
                    close = true;
                }
                // Sections in the selection add a contents toggle naming what it will do.
                let section_toggle = app.session.doc().ok().and_then(|doc| {
                    let secs: Vec<bool> = ids
                        .iter()
                        .filter_map(|i| doc.node(*i))
                        .filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Section { .. }))
                        .map(|n| n.hides_contents())
                        .collect();
                    (!secs.is_empty()).then(|| if secs.iter().all(|h| *h) { tr("Show section contents") } else { tr("Hide section contents") })
                });
                // Frames on the page (or in a section) convert to sections, and sections to frames.
                let convert = app.session.doc().ok().and_then(|doc| {
                    let nodes: Vec<_> = ids.iter().filter_map(|i| doc.node(*i)).collect();
                    let on_board = |n: &figcraft_doc::Node| {
                        n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.is_page() || matches!(p.kind, figcraft_doc::NodeKind::Section { .. }))
                    };
                    if nodes.is_empty() {
                        None
                    } else if nodes.iter().all(|n| matches!(n.kind, figcraft_doc::NodeKind::Section { .. })) {
                        Some((tr("Convert to frame"), "object.convertToFrame"))
                    } else if nodes.iter().all(|n| matches!(n.kind, figcraft_doc::NodeKind::Frame) && on_board(n)) {
                        Some((tr("Convert to section"), "object.convertToSection"))
                    } else {
                        None
                    }
                });
                // Two or more main components combine into a component set. Judged on the selection
                // the command acts on: a layer row right-clicked in a multi-selection passes only itself.
                let combine = app
                    .session
                    .doc()
                    .ok()
                    .filter(|doc| figcraft_engine::cmd::component::can_combine_variants(doc, &app.session.selection()))
                    .map(|_| i18n::command("component.combineVariants", "Combine as variants"));
                // Layers with an image fill can be vectorized, and one of them cropped (judged on the
                // selection, as above).
                let sel = app.session.selection();
                let images = app.session.doc().ok().is_some_and(|doc| {
                    !sel.is_empty() && sel.iter().all(|id| doc.node(*id).and_then(figcraft_engine::cmd::image::top_image_fill).is_some())
                });
                let crop = images && sel.len() == 1;
                // Instances of one main offer the components related to it to swap to.
                let related = app
                    .session
                    .ds()
                    .ok()
                    .and_then(|ds| {
                        let doc = &ds.doc;
                        let main = shared_main(doc, &ids)?;
                        Some(crate::selection_cache::cached(ui.ctx(), "canvas_swap_choices", doc, &ids, &[], || {
                            let mut related = related_components(doc, main, &crate::component_panel::local_components(app, ui, doc));
                            let mut allowed = figcraft_engine::components::swap_cycle_filter(doc, &ids);
                            related.retain(|(c, _)| allowed(*c));
                            std::sync::Arc::new(related)
                        }))
                    })
                    .unwrap_or_default();
                let swap = i18n::command("instance.swap", "Swap instance");
                let copy_link = i18n::command("edit.copyLink", "Copy link to selection");
                let mut entries: Vec<(&str, &str)> = if has_sel {
                    vec![
                        (tr("Copy"), "edit.copy"),
                        (tr("Paste here"), "edit.paste"),
                        (tr("Paste to replace"), "edit.pasteReplace"),
                        (tr("Copy as"), COPY_AS),
                        ("-", ""),
                        (tr("Bring to front"), "arrange.front"),
                        (tr("Bring forward"), "arrange.forward"),
                        (tr("Send backward"), "arrange.backward"),
                        (tr("Send to back"), "arrange.back"),
                        ("-", ""),
                        (tr("Group selection"), "object.group"),
                        (tr("Frame selection"), "object.frameSelection"),
                        (tr("Wrap in new section"), "object.wrapInSection"),
                        (tr("Ungroup"), "object.ungroup"),
                        (tr("Flatten"), "vector.flatten"),
                        (tr("Outline stroke"), "vector.outlineStroke"),
                        (tr("Split vector"), "vector.split"),
                        (tr("Use as mask"), "object.mask"),
                        ("-", ""),
                        (tr("Add auto layout"), "layout.add"),
                        (tr("Remove all auto layout"), "layout.removeAll"),
                        (tr("Create component"), "component.create"),
                        (tr("Detach instance"), "component.detach"),
                        ("-", ""),
                        (tr("Show/Hide"), "object.toggleVisible"),
                        (tr("Lock/Unlock"), "object.toggleLock"),
                        ("-", ""),
                        (tr("Flip horizontal"), "object.flipH"),
                        (tr("Flip vertical"), "object.flipV"),
                        ("-", ""),
                        (tr("Delete"), "edit.delete"),
                    ]
                } else {
                    vec![
                        (tr("Paste here"), "edit.paste"),
                        ("-", ""),
                        (tr("Select all"), "select.all"),
                        (tr("Unlock all"), "object.unlockAll"),
                        ("-", ""),
                        (tr("Show/Hide UI"), "view.toggleUi"),
                        (tr("Zoom to fit"), "view.zoomFit"),
                        (tr("Rulers"), "view.rulers"),
                        (tr("Pixel grid"), "view.pixelGrid"),
                    ]
                };
                let restore;
                if let [id] = ids.as_slice()
                    && app.session.doc().is_ok_and(|doc| figcraft_engine::cmd::file::is_chosen_cover(doc, *id))
                {
                    restore = i18n::command("object.restoreThumbnail", "Restore default thumbnail");
                    entries.insert(0, (&restore, "object.restoreThumbnail"));
                }
                if let Some(label) = section_toggle
                    && let Some(at) = entries.iter().position(|e| e.1 == "object.toggleLock")
                {
                    entries.insert(at + 1, (label, "section.toggleContents"));
                }
                if let Some(entry) = convert
                    && let Some(at) = entries.iter().position(|e| e.1 == "object.wrapInSection")
                {
                    entries.insert(at + 1, entry);
                }
                // Board objects can be kept as your own template.
                if has_sel
                    && app.session.doc().is_ok_and(figcraft_engine::board::is_board)
                    && let Some(at) = entries.iter().position(|e| e.1 == "object.wrapInSection")
                {
                    entries.insert(at + 1, (tr("Save as template…"), "board.saveTemplate"));
                }
                if let Some(label) = &combine
                    && let Some(at) = entries.iter().position(|e| e.1 == "component.create")
                {
                    entries.insert(at + 1, (label, "component.combineVariants"));
                }
                if images && let Some(at) = entries.iter().position(|e| e.1 == "object.mask") {
                    if crop && available("image.editInPhotoCraft") {
                        entries.insert(at + 1, (tr("Edit in PhotoCraft"), "image.editInPhotoCraft"));
                    }
                    entries.insert(at + 1, (tr("Vectorize"), "image.vectorize"));
                    if crop {
                        entries.insert(at + 1, (tr("Crop image"), "image.crop"));
                    }
                }
                // An instance's actions reach its main component: replace "Create component" with
                // "Go to main component" (as in Figma's context menu).
                if app
                    .session
                    .doc()
                    .ok()
                    .is_some_and(|doc| ids.iter().all(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Instance { .. }))))
                    && let Some(at) = entries.iter().position(|e| e.1 == "component.create")
                {
                    entries[at] = (tr("Go to main component"), "component.goToMain");
                    if !related.is_empty() {
                        entries.insert(at + 1, (&*swap, SWAP_RELATED));
                    }
                }
                // A component or component set has nothing to create (#892).
                if app.session.doc().ok().is_some_and(|doc| !figcraft_engine::cmd::component::can_create(doc, &ids)) {
                    entries.retain(|e| e.1 != "component.create");
                }
                // A right-clicked ruler guide (selected, with no layers) can be removed.
                if !has_sel && app.session.ds().is_ok_and(|d| d.selected_guide().is_some()) {
                    entries.splice(0..0, [(tr("Remove guide"), "guide.remove"), ("-", "")]);
                }
                for (label, id) in &entries {
                    if *label == "-" {
                        separator(ui);
                        continue;
                    }
                    if *id == COPY_AS {
                        let copy_items = [
                            (tr("Copy as CSS"), "edit.copyAsCss"),
                            (tr("Copy as SwiftUI"), "edit.copyAsSwiftUi"),
                            (tr("Copy as Compose"), "edit.copyAsCompose"),
                            (tr("Copy as SVG"), "edit.copyAsSvg"),
                            (tr("Copy as PNG"), "edit.copyAsPng"),
                            (&*copy_link, "edit.copyLink"),
                        ];
                        // The selection now, not when the menu opened: a collaborator may have deleted
                        // it meanwhile. Copy link falls back to the page.
                        let selected = !app.session.selection().is_empty();
                        let picked = submenu(ui, COPY_AS, label, &t, |ui| {
                            let mut picked = None;
                            for (label, id) in copy_items {
                                let sc = crate::shortcuts::shortcut(id).unwrap_or("");
                                let enabled = available(id) && (selected || id == "edit.copyLink");
                                if item(ui, label, sc, enabled, false, &t) {
                                    picked = Some(id);
                                }
                            }
                            picked
                        });
                        if let Some(id) = picked {
                            invoke(app, id);
                            close = true;
                        }
                        continue;
                    }
                    if *id == SWAP_RELATED {
                        let picked = submenu(ui, SWAP_RELATED, label, &t, |ui| {
                            let mut picked = None;
                            for (c, name) in related.iter() {
                                if item(ui, name, "", true, false, &t) {
                                    picked = Some(*c);
                                }
                            }
                            picked
                        });
                        if let Some(c) = picked {
                            if !dev_mode_refuses(app, "instance.swap") {
                                app.run("instance.swap", json!({"ids": ids, "component": c.0}));
                            }
                            close = true;
                        }
                        continue;
                    }
                    let sc = crate::shortcuts::shortcut(id).unwrap_or("");
                    if item(ui, label, sc, available(id), false, &t) {
                        if *id == "edit.paste" {
                            let p = app.to_page(pos);
                            clipboard::paste_from_menu(app, Some((p.x, p.y)));
                        } else {
                            invoke(app, id);
                        }
                        close = true;
                    }
                }
            });
        });
        // The press of a tap that opened the menu (press and release in one frame) is spared.
        let fresh = !std::mem::replace(&mut app.ui.context_menu_shown, true);
        let clicked_outside = !fresh && ctx.input(|i| i.pointer.any_pressed()) && !area.response.hovered() && !over_menu(ctx);
        if close || clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            app.ui.context_menu = None;
            forget_tree(ctx, ctx_menu_id());
        }
    } else {
        app.ui.context_menu_shown = false;
    }
    crate::colorpicker::show(app, ctx);
    palette(app, ctx);
    if app.ui.match_preview != previewed {
        ctx.request_repaint();
    }
}

/// The context menu's Copy as submenu: its key in the tree, and the marker row in the entries.
const COPY_AS: &str = "Copy as";

/// The context menu's submenu of components related to an instance's main: its key in the tree,
/// and the marker row in the entries.
const SWAP_RELATED: &str = "Swap related";

/// The main component the instances `ids` share (a variant's is its set, as in the swap menus), if
/// they are all instances of one main that is in the file.
fn shared_main(doc: &figcraft_doc::Document, ids: &[figcraft_doc::NodeId]) -> Option<figcraft_doc::NodeId> {
    let main_of = |i: &figcraft_doc::NodeId| match doc.node(*i).map(|n| &n.kind) {
        Some(figcraft_doc::NodeKind::Instance { component, .. }) => {
            Some(figcraft_engine::components::variant_set(doc, *component).unwrap_or(*component))
        }
        _ => None,
    };
    let main = ids.first().and_then(main_of)?;
    (doc.contains(main) && ids.iter().all(|i| main_of(i) == Some(main))).then_some(main)
}

/// The components of `comps` related to `main`, not `main` itself: those in the same nearest
/// enclosing frame (groups and sections between don't count, and a main with no frame around it
/// has none), or named under the same slash folders ("Icons/…"), each segment trimmed as in the
/// Assets panel.
fn related_components(
    doc: &figcraft_doc::Document,
    main: figcraft_doc::NodeId,
    comps: &[(figcraft_doc::NodeId, String)],
) -> Vec<(figcraft_doc::NodeId, String)> {
    let frame = |id| doc.ancestors(id).into_iter().find(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Frame)));
    fn folders(name: &str) -> Vec<&str> {
        let mut parts: Vec<&str> = name.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
        parts.pop();
        parts
    }
    let (main_frame, main_folders) = (frame(main), doc.node(main).map(|m| folders(&m.name)).unwrap_or_default());
    comps
        .iter()
        .filter(|(c, name)| {
            *c != main && ((main_frame.is_some() && frame(*c) == main_frame) || (!main_folders.is_empty() && folders(name) == main_folders))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod plugin_gate_tests {
    //! The browser version has no plugin runtime (#2720); natively the Plugins menu and its
    //! commands stay.
    use super::*;

    #[test]
    fn plugin_commands_are_told_apart() {
        for id in ["plugins.manage", "plugins.runLast", "plugin.import", "plugin.run"] {
            assert!(is_plugin_command(id), "{id}");
        }
        for id in ["file.open", "file.import", "pluginsx", "view.plugins"] {
            assert!(!is_plugin_command(id), "{id}");
        }
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn native_builds_keep_the_plugins_menu() {
        const { assert!(PLUGINS_RUN) };
        assert!(TOP_MENUS.contains(&"Plugins"));
        assert!(available("plugins.manage"));
        assert!(available("plugin.import"));
    }
}
