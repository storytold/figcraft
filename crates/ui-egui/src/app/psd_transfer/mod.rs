//! Shared PSD task state and entry points used by the desktop host.
mod dialog;
mod export;
mod import;
mod worker;

use crate::i18n::tr;
use crate::{FigApp, windows};
pub(crate) use dialog::{escape, show};
pub(crate) use export::{choose_export, export_label, export_unavailable_reason, scale_selector};
use figcraft_engine::cmd::file::psd;
pub(crate) use import::{offer_file, take_drop};
use std::sync::mpsc;

pub(crate) struct State {
    owner: u64,
    phase: Phase,
    scale: f64,
}

impl Default for State {
    fn default() -> Self {
        Self { owner: 0, phase: Phase::default(), scale: psd::DEFAULT_SCALE }
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Confirm(Draft),
    PickingExport,
    Running(Task),
    Finished(Finished),
}

impl Phase {
    fn blocks_new_task(&self) -> bool {
        matches!(self, Self::Confirm(_) | Self::PickingExport | Self::Running(_))
    }
}

#[derive(Clone)]
struct Draft {
    input: psd::PsdInput,
    target: psd::ImportTarget,
}

#[derive(Clone)]
enum Operation {
    Import(Draft),
    Export(psd::ExportSelection),
}

impl Operation {
    fn title(&self) -> &'static str {
        match self {
            Self::Import(_) => "Import PSD",
            Self::Export(_) => "Export layered PSD",
        }
    }

    fn failed_worker(&self) -> psd::Error {
        match self {
            Self::Import(_) => psd::Error::Read,
            Self::Export(_) => psd::Error::Render,
        }
    }
}

struct Task {
    operation: Operation,
    job: psd::Job,
    inbox: mpsc::Receiver<Event>,
    progress: Option<psd::Progress>,
    is_cancelling: bool,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.job.cancel();
    }
}

enum Event {
    Progress(psd::Progress),
    Imported(psd::PreparedImport),
    Exported(psd::Report),
    Failed(psd::Error),
}

struct Finished {
    operation: Operation,
    result: Result<psd::Report, psd::Error>,
}

fn task_unavailable_reason(app: &FigApp) -> Option<&'static str> {
    if app.psd_transfer.phase.blocks_new_task() {
        return Some(tr("A PSD task is already open"));
    }
    if app.pending_dialog.is_some() {
        return Some(tr(psd::Error::Busy.message()));
    }
    None
}

fn finish(app: &mut FigApp, operation: Operation, result: Result<psd::Report, psd::Error>) {
    set_phase(app, app.windows.current, Phase::Finished(Finished { operation, result }));
    repaint(app);
}

fn set_phase(app: &mut FigApp, owner: u64, phase: Phase) {
    let scale = app.psd_transfer.scale;
    app.psd_transfer = State { owner, phase, scale };
}

fn repaint(app: &FigApp) {
    if let Some(ctx) = &app.ui_context {
        ctx.request_repaint_of(windows::viewport(app.windows.current));
    }
}
