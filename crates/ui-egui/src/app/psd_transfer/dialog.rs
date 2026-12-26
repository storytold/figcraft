//! Import confirmation, progress, cancellation and results for the active task.
use super::{Draft, Finished, Operation, Phase, Task, import::launch_import, repaint, set_phase, tr, worker::poll};
use crate::{
    FigApp,
    theme::{Tokens, semibold},
};
use egui::{Context, Ui};
use figcraft_engine::cmd::file::psd;

enum Action {
    Import,
    Cancel,
    Retry,
    Close,
}

pub(crate) fn show(app: &mut FigApp, ctx: &Context) {
    poll(app, ctx);
    if app.psd_transfer.owner != app.windows.current {
        return;
    }
    let phase = &app.psd_transfer.phase;
    let title = match phase {
        Phase::Confirm(_) => "Import PSD",
        Phase::Running(task) => task.operation.title(),
        Phase::Finished(done) => done.operation.title(),
        Phase::Idle | Phase::PickingExport => return,
    };
    let mut is_open = true;
    let mut action = None;
    crate::dialogs::window(tr(title), ctx).id(egui::Id::unique("psd_task")).open(&mut is_open).show(ctx, |ui| {
        ui.set_width(350.0);
        action = match phase {
            Phase::Confirm(draft) => confirmation(ui, draft),
            Phase::Running(task) => task_view(ui, task),
            Phase::Finished(done) => result_view(ui, done),
            _ => None,
        };
    });
    if !is_open {
        act(app, Action::Close);
    } else if let Some(action) = action {
        act(app, action);
    }
}

pub(crate) fn escape(app: &mut FigApp, ctx: &Context) -> bool {
    if app.psd_transfer.owner != app.windows.current
        || matches!(app.psd_transfer.phase, Phase::Idle | Phase::PickingExport)
        || !ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        return false;
    }
    let action = if matches!(app.psd_transfer.phase, Phase::Running(_)) { Action::Cancel } else { Action::Close };
    act(app, action);
    true
}

fn act(app: &mut FigApp, action: Action) {
    match action {
        Action::Import => {
            if let Phase::Confirm(draft) = &app.psd_transfer.phase {
                launch_import(app, draft.clone());
            }
        }
        Action::Retry => {
            if let Phase::Finished(Finished { operation: Operation::Import(draft), result: Err(_) }) = &app.psd_transfer.phase {
                app.psd_transfer.phase = Phase::Confirm(draft.clone());
            }
        }
        Action::Cancel => {
            if let Phase::Running(task) = &mut app.psd_transfer.phase {
                task.is_cancelling = true;
                task.job.cancel();
            }
        }
        Action::Close => set_phase(app, app.windows.current, Phase::Idle),
    }
    repaint(app);
}

fn confirmation(ui: &mut Ui, draft: &Draft) -> Option<Action> {
    let theme = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(&draft.input.name).font(semibold(14.0)).color(theme.text));
    ui.label(file_size(draft.input.bytes));
    ui.label(crate::i18n::trf(
        "RGB 8-bit PSD · up to {size} MiB, {dimension} px per side, {area} MP and {layers} layers",
        &[
            ("size", &psd::FILE_MIB),
            ("dimension", &psd::MAX_DIMENSION),
            ("area", &(psd::MAX_CANVAS_PIXELS / 1_000_000)),
            ("layers", &psd::MAX_LAYERS),
        ],
    ));
    ui.horizontal(|ui| {
        let start = crate::widgets::button(ui, tr("Start PSD import"), true, true).clicked();
        let cancel = crate::widgets::button(ui, tr("Cancel"), false, true).clicked();
        if start { Some(Action::Import) } else { cancel.then_some(Action::Close) }
    })
    .inner
}

fn task_view(ui: &mut Ui, task: &Task) -> Option<Action> {
    let theme = Tokens::get(ui.ctx());
    match &task.operation {
        Operation::Import(draft) => {
            ui.label(&draft.input.name);
        }
        Operation::Export(frame) => {
            ui.label(&frame.name);
            ui.label(crate::i18n::trf(
                "Output at {scale}× · {width} × {height} px",
                &[("scale", &(frame.scale as u32)), ("width", &frame.output_width), ("height", &frame.output_height)],
            ));
        }
    }
    let stage = if task.is_cancelling {
        "Cancelling PSD task"
    } else {
        match task.progress.map(|progress| progress.stage) {
            Some(psd::Stage::Read) => "Reading PSD",
            Some(psd::Stage::Parse) => "Parsing PSD",
            Some(psd::Stage::Fonts) => "Scanning local fonts",
            Some(psd::Stage::ImportLayers) => "Preparing layers",
            Some(psd::Stage::RenderLayers) => "Rendering layers",
            Some(psd::Stage::Encode) => "Encoding PSD",
            Some(psd::Stage::Save) => "Saving PSD",
            None => "Preparing PSD task",
        }
    };
    status(ui, tr(stage), theme.text);
    if let Some(p) = task.progress.filter(|p| p.total != 0) {
        ui.add(egui::ProgressBar::new((p.done as f32 / p.total as f32).clamp(0.0, 1.0)).show_percentage().fill(theme.accent));
    } else {
        ui.spinner();
    }
    crate::widgets::button(ui, tr("Cancel"), false, !task.is_cancelling).clicked().then_some(Action::Cancel)
}

fn result_view(ui: &mut Ui, done: &Finished) -> Option<Action> {
    let theme = Tokens::get(ui.ctx());
    match &done.result {
        Ok(report) => {
            let key = match done.operation {
                Operation::Import(_) => "PSD imported",
                Operation::Export(_) => "PSD saved",
            };
            status(ui, tr(key), theme.success);
            ui.label(&report.name);
            let summary = match &done.operation {
                Operation::Export(frame) => crate::i18n::trf(
                    "Output at {scale}× · {width} × {height} px · {layers} layers · {size}",
                    &[
                        ("scale", &(frame.scale as u32)),
                        ("width", &report.width),
                        ("height", &report.height),
                        ("layers", &report.layers),
                        ("size", &file_size(report.bytes)),
                    ],
                ),
                Operation::Import(_) => crate::i18n::trf(
                    "{width} × {height} px · {layers} layers · {size}",
                    &[("width", &report.width), ("height", &report.height), ("layers", &report.layers), ("size", &file_size(report.bytes))],
                ),
            };
            ui.label(summary);
            if !report.warnings.is_empty() {
                let label = crate::i18n::trf("PSD transfer notes ({count})", &[("count", &report.warnings.len())]);
                ui.collapsing(label, |ui| {
                    egui::ScrollArea::vertical().max_height(186.0).show(ui, |ui| {
                        for note in &report.warnings {
                            let label =
                                if note.layer.is_empty() { tr(note.reason).to_string() } else { format!("{} · {}", note.layer, tr(note.reason)) };
                            ui.label(label);
                        }
                    });
                });
            }
        }
        Err(error) => {
            let color = if *error == psd::Error::Cancelled { theme.text_secondary } else { theme.danger };
            status(ui, tr(error.message()), color);
        }
    }
    ui.horizontal(|ui| {
        let retry =
            matches!(done.operation, Operation::Import(_)) && done.result.is_err() && crate::widgets::button(ui, tr("Retry"), true, true).clicked();
        let close = crate::widgets::button(ui, tr("Close"), false, true).clicked();
        if retry { Some(Action::Retry) } else { close.then_some(Action::Close) }
    })
    .inner
}

fn status(ui: &mut Ui, text: &str, color: egui::Color32) {
    let resp = ui.label(egui::RichText::new(text).strong().color(color));
    crate::a11y::status(&resp, text, text);
    resp.ctx.accesskit_node_builder(resp.id, |node| node.set_live(egui::accesskit::Live::Polite));
}

fn file_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 { format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0)) } else { format!("{:.1} KiB", bytes as f64 / 1024.0) }
}
