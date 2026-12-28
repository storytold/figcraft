//! Selection, output scale and save dialog for the shared export action.
use super::{Event, Operation, Phase, finish, set_phase, task_unavailable_reason, tr, worker::launch};
use crate::FigApp;
use egui::{Context, Ui};
use figcraft_engine::cmd::file::{psd, safe_file_name};
use std::path::PathBuf;

pub(crate) fn export_label(scale: f64) -> String {
    format!("PSD @{}x", scale as u32)
}

type ExportOptions = [Result<psd::ExportSelection, psd::Error>; 3];

fn export_options(app: &FigApp, ctx: &Context) -> ExportOptions {
    let Ok(ds) = app.session.ds() else { return std::array::from_fn(|_| Err(psd::Error::NoSelection)) };
    crate::selection_cache::cached(ctx, "psd_export", &ds.doc, &ds.selection, &[], || {
        std::array::from_fn(|index| psd::selection(&app.session, psd::SCALES[index]))
    })
}

pub(crate) fn export_unavailable_reason(app: &FigApp, ctx: &Context, scale: f64) -> Option<&'static str> {
    let options = export_options(app, ctx);
    unavailable_reason(app, &options, scale)
}

fn unavailable_reason(app: &FigApp, options: &ExportOptions, scale: f64) -> Option<&'static str> {
    task_unavailable_reason(app).or_else(|| selection_at_scale(options, scale).err().map(|error| tr(error.message())))
}

fn selection_at_scale(options: &ExportOptions, scale: f64) -> Result<&psd::ExportSelection, psd::Error> {
    let index = psd::SCALES.iter().position(|candidate| *candidate == scale).ok_or(psd::Error::Dimensions)?;
    options[index].as_ref().map_err(|&error| error)
}

fn available_scale(options: &ExportOptions, preferred: f64) -> f64 {
    if psd::SCALES.iter().position(|candidate| *candidate == preferred).is_some_and(|index| options[index].is_ok()) {
        return preferred;
    }
    psd::SCALES
        .iter()
        .copied()
        .filter(|scale| *scale < preferred)
        .rev()
        .find(|scale| psd::SCALES.iter().position(|candidate| candidate == scale).is_some_and(|index| options[index].is_ok()))
        .unwrap_or(preferred)
}

/// Show the scale and output dimensions in the file export dialog.
pub(crate) fn scale_selector(app: &mut FigApp, ui: &mut Ui) -> f64 {
    ui.horizontal(|ui| {
        let (scale, selection) = pick_export_scale(app, ui);
        if let Ok(selection) = selection {
            ui.label(format!("{} × {} px", selection.output_width, selection.output_height));
        }
        scale
    })
    .inner
}

pub(crate) fn pick_export_scale(app: &mut FigApp, ui: &mut Ui) -> (f64, Result<psd::ExportSelection, psd::Error>) {
    let options = export_options(app, ui.ctx());
    let mut scale = available_scale(&options, app.psd_transfer.scale);
    let value = format!("{}x", scale as u32);
    let response = crate::widgets::dropdown(ui, &value, 68.0, None);
    let name = format!("{value} · {}", tr("PSD export scale"));
    crate::a11y::combo(&response, &name, &value, crate::a11y::menu_open(&response));
    crate::right::menu_popup(&response).show(|ui| {
        for candidate in psd::SCALES {
            let reason = unavailable_reason(app, &options, candidate);
            let description = match selection_at_scale(&options, candidate) {
                Ok(selection) => format!("{}x · {} × {}", candidate as u32, selection.output_width, selection.output_height),
                Err(_) => format!("{}x", candidate as u32),
            };
            let item = ui.add_enabled_ui(reason.is_none(), |ui| crate::right::menu_check(ui, candidate == scale, &description, ""));
            if let Some(reason) = reason {
                item.response.on_disabled_hover_text(reason);
            } else if item.inner {
                app.psd_transfer.scale = candidate;
                scale = candidate;
                ui.close();
            }
        }
    });
    (scale, selection_at_scale(&options, scale).cloned())
}

pub(crate) fn choose_export(app: &mut FigApp, scale: f64) {
    if app.control_synthetic || app.pending_dialog.is_some() || app.psd_transfer.phase.blocks_new_task() {
        return;
    }
    let snapshot = match psd::ExportSnapshot::capture(&app.session, scale) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            app.toast(tr(error.message()));
            return;
        }
    };
    let base = safe_file_name(&snapshot.summary.name);
    let base = base[..base.floor_char_boundary(220)].trim_matches([' ', '.']);
    let suggested = if base.is_empty() { "Artwork.psd".to_owned() } else { format!("Artwork-{base}.psd") };
    set_phase(app, app.windows.current, Phase::PickingExport);
    app.pick_save(tr("Export layered PSD"), &suggested, &["psd"], move |app, mut path| {
        if !matches!(app.psd_transfer.phase, Phase::PickingExport) {
            return;
        }
        let operation = Operation::Export(snapshot.summary.clone());
        if let Err(error) = add_extension(&mut path) {
            finish(app, operation, Err(error));
            return;
        }
        launch(app, operation, move |job, progress| psd::export_snapshot(snapshot, &path, job, progress).map(Event::Exported));
    });
}

fn add_extension(path: &mut PathBuf) -> Result<(), psd::Error> {
    if path.extension().is_none_or(std::ffi::OsStr::is_empty) {
        if !path.set_extension("psd") {
            return Err(psd::Error::FileType);
        }
        // The dialog did not confirm replacing the name we derived.
        match path.try_exists() {
            Ok(false) => {}
            Ok(true) => return Err(psd::Error::ConfirmFileName),
            Err(_) => return Err(psd::Error::Write),
        }
    }
    if psd::is_psd(path) { Ok(()) } else { Err(psd::Error::FileType) }
}
