//! A conflict belongs to a tab. Only a pending choice belongs to the window.

use crate::controls::EditorUi as _;
use crate::i18n::{tr, trf};
use crate::{FigApp, a11y, theme::Tokens, widgets};
use egui::{Context, Id, Ui};
use figcraft_engine::{branches, file_access::Stamp};
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Reload,
    Overwrite,
}

impl Action {
    fn stamp(self, app: &FigApp) -> Option<&Stamp> {
        let ds = app.session.ds().ok()?;
        match self {
            Self::Reload => ds.reload_stamp(&app.session),
            Self::Overwrite => ds.disk_conflict(&app.session),
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Reload => "file.revert",
            Self::Overwrite => "file.save",
        }
    }
}

/// Neither the file nor the edits the user was warned about may change under the question.
pub(crate) struct Confirmation {
    uid: u64,
    stamp: Stamp,
    revisions: Vec<(u64, u64, u64)>,
    action: Action,
    first_frame: bool,
}

// Reverting also replaces the open branches, which may have changed via automation
// while their main tab stayed in front.
fn revisions(app: &FigApp, uid: u64) -> impl Iterator<Item = (u64, u64, u64)> + '_ {
    app.session
        .docs
        .iter()
        .filter(move |tab| tab.uid == uid || tab.branch_of.as_ref().is_some_and(|(main, _)| *main == uid))
        .map(|tab| (tab.uid, tab.source_revision(), tab.history_revision()))
}

fn ask(app: &mut FigApp, action: Action) -> bool {
    let Ok(ds) = app.session.ds() else { return false };
    let Some(stamp) = action.stamp(app).cloned() else { return false };
    let uid = ds.uid;
    let revisions = revisions(app, uid).collect();
    app.ui.disk_confirmation = Some(Confirmation { uid, stamp, revisions, action, first_frame: true });
    true
}

/// Revert to saved makes the same destructive choice as Reload in the warning.
pub(crate) fn ask_to_reload(app: &mut FigApp) -> bool {
    let Ok(ds) = app.session.ds() else { return false };
    if ds.path.is_none() || !branches::needs_copy(&app.session, ds) {
        return false;
    }
    if ds.disk_conflict(&app.session).is_some() {
        return ask(app, Action::Reload);
    }
    // Revert can arrive before the first watcher notification. Only a verified match
    // permits an immediate revert. The refresh result may include failures in other tabs.
    let changed = ds.file_changed_on_disk();
    if changed == Some(false) {
        return false;
    }
    if changed == Some(true) && (app.run("file.refresh", json!({"automatic": true})).is_none() || ask(app, Action::Reload)) {
        return true;
    }
    // Refresh can itself reload an unedited document after undo.
    if app.session.ds().is_ok_and(|ds| branches::needs_copy(&app.session, ds)) {
        app.toast(tr("Couldn't check the file on disk. Your edits are still open. Use Save as to keep a copy."));
    }
    true
}

pub(crate) fn bar(app: &mut FigApp, ui: &mut Ui, restore: Option<(u64, Action)>) {
    let Ok(ds) = app.session.ds() else { return };
    if app.ui.view_only.is_some() || ds.view.ui_hidden || ds.preview.is_some() || ds.disk_conflict(&app.session).is_none() {
        return;
    }
    let uid = ds.uid;
    let t = Tokens::get(ui.ctx());
    let frame = egui::Frame::NONE.fill(t.panel).inner_margin(egui::Margin::symmetric(12, 6));
    egui::Panel::top("disk_conflict").resizable(false).frame(frame).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let text = tr("This file changed on disk. Save under another name to keep both versions.");
            let label = ui.caption(egui::RichText::new(text).color(t.text));
            a11y::announce(&label, text);
            if widgets::button(ui, tr("Save as…"), true, true).clicked() {
                app.save_as_dialog();
            }
            for (name, action) in [(tr("Reload from disk…"), Action::Reload), (tr("Overwrite…"), Action::Overwrite)] {
                let enabled = app.ui.right_tab != crate::RightTab::Inspect || figcraft_engine::devinspect::dev_mode_allows(action.command());
                let button = widgets::button(ui, name, false, enabled);
                if !enabled {
                    a11y::disabled(&button);
                    button.on_hover_text(tr("Switch to Design to reload this file."));
                    continue;
                }
                if button.clicked() {
                    ask(app, action);
                }
                // egui still excludes background controls while registering them on the
                // first pass after a modal. Request focus on the live button afterwards.
                if restore == Some((uid, action)) && !a11y::blocked(app) && !super::open(&app.ui) {
                    button.request_focus();
                    app.ui.nav.keyboard = true;
                    a11y::named_button(&button, name);
                }
            }
        });
    });
}

fn return_focus(app: &mut FigApp, ctx: &Context, pending: &Confirmation) {
    // The menu or palette that invoked Revert has closed. Return to the same choice
    // in the warning if it is still available in this tab on the next pass.
    app.ui.disk_focus = Some((pending.uid, pending.action));
    ctx.request_repaint();
}

// Refresh can be followed by another write before even the first frame of the
// question. Check on entry and on confirmation, without polling on every frame.
fn check_disk(app: &mut FigApp, ctx: &Context, pending: &Confirmation) -> bool {
    let path = app.session.ds().ok().and_then(|ds| ds.path.as_deref());
    if path.and_then(|path| figcraft_engine::file_access::stamp(path).ok()).as_ref() == Some(&pending.stamp) {
        return true;
    }
    app.run("file.refresh", json!({}));
    app.toast(tr("The file on disk changed again or is unavailable. Check it before choosing again."));
    return_focus(app, ctx, pending);
    false
}

pub(crate) fn confirm(app: &mut FigApp, ctx: &Context) {
    let Some(mut pending) = app.ui.disk_confirmation.take() else { return };
    if app.ui.home || app.ui.present.is_some() || app.ui.view_only.is_some() || !app.session.ds().is_ok_and(|ds| ds.uid == pending.uid) {
        app.toast(tr("The choice was cancelled because you switched files or left the editor."));
        return;
    }
    if crate::menus::dev_mode_refuses(app, pending.action.command()) {
        return_focus(app, ctx, &pending);
        return;
    }
    let changed = tr("The file on disk changed again or is unavailable. Check it before choosing again.");
    let disk_changed = pending.action.stamp(app) != Some(&pending.stamp);
    if disk_changed || !revisions(app, pending.uid).eq(pending.revisions.iter().copied()) {
        app.toast(if disk_changed { changed } else { tr("The current document changed. Choose again.") });
        return_focus(app, ctx, &pending);
        return;
    }
    if pending.first_frame && !check_disk(app, ctx, &pending) {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let (title, warning, action) = match pending.action {
        Action::Reload => (
            trf("Reload {name} from disk?", &[("name", &ds.document_itself().name)]),
            tr("You will lose your unsaved changes in this file and its open branches."),
            tr("Discard and reload"),
        ),
        Action::Overwrite => (
            trf("Overwrite {name} on disk?", &[("name", &ds.document_itself().name)]),
            tr("Your changes will replace the version on disk. You will lose the changes saved by the other app."),
            tr("Overwrite file"),
        ),
    };
    let modal = egui::Modal::new(Id::unique("confirm_disk_conflict")).show(ctx, |ui| {
        ui.set_width((ctx.content_rect().width() - 32.0).clamp(0.0, 420.0));
        a11y::container(ui, egui::accesskit::Role::Dialog, &title);
        ctx.accesskit_node_builder(ui.unique_id(), |n| {
            n.set_modal();
            n.set_description(warning);
        });
        let heading = ui.caption(egui::RichText::new(&title).heading());
        a11y::heading(&heading, &title);
        ui.caption(warning);
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let cancel = widgets::button(ui, tr("Cancel"), false, true);
            if pending.first_frame && ui.is_visible() {
                pending.first_frame = false;
                app.ui.nav.keyboard = true;
                cancel.request_focus();
                a11y::named_button(&cancel, tr("Cancel"));
            }
            let proceed = widgets::button(ui, action, true, true);
            (cancel.clicked(), proceed.clicked())
        })
        .inner
    });
    let (cancel, proceed) = modal.inner;
    if cancel || modal.should_close() {
        return_focus(app, ctx, &pending);
    } else if proceed {
        if !check_disk(app, ctx, &pending) {
            return;
        }
        match pending.action {
            Action::Reload => {
                app.run("file.revert", json!({}));
            }
            Action::Overwrite => {
                #[cfg(not(target_arch = "wasm32"))]
                crate::control_async::overwrite_conflict(app);
            }
        }
    } else {
        app.ui.disk_confirmation = Some(pending);
    }
}
