//! Import target checks for the file picker and canvas drop.
use super::{Draft, Event, Operation, Phase, finish, repaint, set_phase, task_unavailable_reason, tr, worker::launch};
use crate::FigApp;
use egui::{Context, LayerId, Pos2};
use figcraft_engine::cmd::file::psd;
use std::path::Path;

/// Offer a native PSD path from the general Import picker or an uncovered canvas drop.
/// Other input formats continue through the ordinary importer.
pub(crate) fn offer_file(app: &mut FigApp, path: &Path, at: Option<(f64, f64)>) -> bool {
    if !psd::is_psd(path) {
        return false;
    }
    if app.control_synthetic {
        return true;
    }
    match import_target(app, at) {
        Ok(target) => offer_import(app, path, target),
        Err(reason) => app.toast(reason),
    }
    true
}

pub(crate) fn import_target(app: &FigApp, at: Option<(f64, f64)>) -> Result<psd::ImportTarget, &'static str> {
    if let Some(reason) = task_unavailable_reason(app) {
        return Err(reason);
    }
    if app.ui.right_tab == crate::RightTab::Inspect && !figcraft_engine::devinspect::dev_mode_allows("file.import") {
        return Err(crate::i18n::tr("Developer Mode only inspects: switch to Design (Shift+D) to edit"));
    }
    psd::import_target_at(&app.session, at).map_err(|error| tr(error.message()))
}

pub(crate) fn offer_import(app: &mut FigApp, path: &Path, target: psd::ImportTarget) {
    if let Some(reason) = task_unavailable_reason(app) {
        app.toast(reason);
        return;
    }
    let result = psd::check_import_target(&app.session, target).and_then(|()| psd::PsdInput::choose(path).map(|input| Draft { input, target }));
    match result {
        Ok(draft) => {
            set_phase(app, app.windows.current, Phase::Confirm(draft));
            repaint(app);
        }
        Err(error) => app.toast(tr(error.message())),
    }
}

/// Consume PSD drops before the regular drop handler. With no pointer (a quick native macOS
/// drop), use the viewport centre as the normal importer does.
pub(crate) fn take_drop(app: &mut FigApp, ctx: &Context, hover: Option<Pos2>, canvas_layer: LayerId) {
    if !ctx.input(|i| i.raw.dropped_files.iter().any(|file| psd::is_psd(file.path()))) {
        return;
    }
    let (count, psds) = ctx.input_mut(|i| {
        let files = &mut i.raw.dropped_files;
        let count = files.len();
        let mut psds = Vec::new();
        files.retain(|file| {
            if psd::is_psd(file.path()) {
                psds.push(file.path().to_owned());
                false
            } else {
                true
            }
        });
        (count, psds)
    });
    let point = hover.unwrap_or_else(|| app.canvas.rect.center());
    if app.control_synthetic || !app.canvas.rect.contains(point) || ctx.layer_id_at(point).is_some_and(|layer| layer != canvas_layer) {
        return;
    }
    if count != 1 {
        app.toast(tr(psd::Error::FileType.message()));
        return;
    }
    if let Some(file) = psds.first() {
        let p = app.to_page(point);
        offer_file(app, file, Some((p.x, p.y)));
    }
}

pub(super) fn launch_import(app: &mut FigApp, draft: Draft) {
    let operation = Operation::Import(draft.clone());
    if crate::menus::dev_mode_refuses(app, "file.import") {
        finish(app, operation, Err(psd::Error::ReadOnly));
        return;
    }
    if let Err(error) = psd::check_import_target(&app.session, draft.target) {
        finish(app, operation, Err(error));
        return;
    }
    launch(app, operation, move |job, progress| psd::prepare_import(draft.input, job, progress).map(Event::Imported));
}
