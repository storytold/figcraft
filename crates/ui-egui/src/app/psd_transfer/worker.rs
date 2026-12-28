//! Background transfer and delivery to the owning window. Only the UI thread commits an import.
use super::{Event, Operation, Phase, Task, finish, repaint, set_phase};
use crate::{FigApp, windows};
use egui::Context;
use figcraft_engine::cmd::file::psd;
use std::{sync::mpsc, time::Duration};

pub(super) fn launch(
    app: &mut FigApp,
    operation: Operation,
    work: impl FnOnce(&psd::Job, &mut dyn FnMut(psd::Progress)) -> Result<Event, psd::Error> + Send + 'static,
) {
    let (send, inbox) = mpsc::channel();
    let job = psd::Job::default();
    let worker_job = job.clone();
    let context = app.ui_context.clone();
    let owner = app.windows.current;
    let view = windows::viewport(owner);
    let error = operation.failed_worker();
    let worker = std::thread::Builder::new().name("psd-transfer".into()).spawn(move || {
        let mut progress = |p| {
            let _ = send.send(Event::Progress(p));
            if let Some(ctx) = &context {
                ctx.request_repaint_of(view);
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&worker_job, &mut progress)))
            .unwrap_or(Err(error))
            .unwrap_or_else(Event::Failed);
        let _ = send.send(result);
        if let Some(ctx) = &context {
            ctx.request_repaint_of(view);
        }
    });
    if worker.is_ok() {
        set_phase(app, owner, Phase::Running(Task { operation, job, inbox, progress: None, is_cancelling: false }));
    } else {
        finish(app, operation, Err(error));
    }
    repaint(app);
}

pub(super) fn poll(app: &mut FigApp, ctx: &Context) {
    if !app.windows.exists(app.psd_transfer.owner) {
        set_phase(app, app.windows.current, Phase::Idle);
        return;
    }
    if app.psd_transfer.owner != app.windows.current {
        return;
    }
    if matches!(app.psd_transfer.phase, Phase::PickingExport) && app.pending_dialog.is_none() {
        set_phase(app, app.windows.current, Phase::Idle);
        return;
    }
    let Phase::Running(task) = &mut app.psd_transfer.phase else { return };
    let event = loop {
        match task.inbox.try_recv() {
            Ok(Event::Progress(progress)) => task.progress = Some(progress),
            Ok(event) => break event,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => break Event::Failed(task.operation.failed_worker()),
        }
    };
    let operation = task.operation.clone();
    let job = task.job.clone();
    let result = match event {
        Event::Imported(prepared) => match &operation {
            Operation::Import(draft) if app.ui.right_tab != crate::RightTab::Inspect => {
                psd::commit_import(&mut app.session, draft.target, prepared, &job)
            }
            _ => Err(psd::Error::ReadOnly),
        },
        Event::Exported(report) => Ok(report),
        Event::Failed(error) => Err(error),
        Event::Progress(_) => return,
    };
    finish(app, operation, result);
}
