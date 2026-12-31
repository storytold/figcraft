use super::watchface_setup::{PreparedWatchface, SuggestionScope, WatchfaceSetup, hint, note};
use crate::{FigApp, i18n::tr};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Spinner, SpinnerSize};
use figcraft_engine::cmd::file::watchface_kit::{WatchfaceKitArchive, build_watchface_kit_bytes};
use figcraft_engine::file_access::{self, Roots};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc,
};

struct ExportStamp {
    token: u64,
    origin: u64,
    uid: u64,
    presentation: u64,
    selection_revision: u64,
}
impl ExportStamp {
    fn scope(&self, windows: &crate::windows::Windows) -> Option<SuggestionScope> {
        (self.origin == windows.focused).then_some(SuggestionScope { modal: self.token, focus: windows.focus_revision })
    }

    fn live(&self, app: &FigApp) -> bool {
        app.windows.exists(self.origin)
            && app.windows.active_doc(&app.session, self.origin) == Some(self.uid)
            && app.windows.last_presented(self.origin) == Some((self.uid, self.presentation))
            && app.windows.selection_revision(&app.session, self.origin) == self.selection_revision
    }
    fn prepared_live(&self, app: &FigApp, prepared: &PreparedWatchface) -> bool {
        self.live(app) && app.session.docs.iter().find(|d| d.uid == self.uid).is_some_and(|d| prepared.recheck(d).is_ok())
    }
}
type WorkerResult = mpsc::Receiver<Result<WatchfaceKitArchive, String>>;
enum Phase {
    Setup(Box<WatchfaceSetup>),
    Running { prepared: Arc<PreparedWatchface>, roots: Option<Arc<Roots>>, result: WorkerResult },
    Ready { prepared: Arc<PreparedWatchface>, roots: Option<Arc<Roots>>, archive: WatchfaceKitArchive },
    Picking { prepared: Arc<PreparedWatchface>, roots: Option<Arc<Roots>>, archive: WatchfaceKitArchive },
    Abandoned { result: WorkerResult },
    Failed(String),
}
pub(crate) struct WatchfaceExportState {
    stamp: ExportStamp,
    phase: Phase,
}
pub(super) fn begin(app: &mut FigApp) -> bool {
    if app.services.downloads() || file_access::automated() {
        app.toast(tr("Watchface resource export requires native user input."));
        return false;
    }
    if app.watchface_export.is_some() || app.pending_dialog.is_some() {
        app.toast(tr("Another watchface export or native dialog is still active."));
        return false;
    }
    let setup = match app.session.ds().ok().map(WatchfaceSetup::capture) {
        Some(Ok(s)) => s,
        Some(Err(e)) => {
            app.toast(e.message());
            return false;
        }
        None => return false,
    };
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let Ok(token) = NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)) else {
        return false;
    };
    let origin = app.windows.current;
    let (uid, presentation) = app.windows.presentation(&app.session, origin);
    let stamp = ExportStamp { token, origin, uid, presentation, selection_revision: app.windows.selection_revision(&app.session, origin) };
    app.watchface_export = Some(WatchfaceExportState { stamp, phase: Phase::Setup(Box::new(setup)) });
    app.ui.watchface_open = true;
    true
}

fn start_worker(app: &mut FigApp, ctx: &egui::Context, prepared: PreparedWatchface) {
    if file_access::automated() || !app.ui.watchface_open {
        return;
    }
    let valid=app.watchface_export.as_ref().is_some_and(|state|state.stamp.origin==app.windows.current && state.stamp.prepared_live(app,&prepared) && matches!(&state.phase,Phase::Setup(setup) if app.session.ds().is_ok_and(|ds|setup.prepare(ds).is_ok_and(|now|prepared.same_request(&now)))));
    if !valid {
        app.toast(tr("The source or watchface configuration changed. Start again."));
        return;
    }
    let Some(state) = app.watchface_export.as_mut() else {
        return;
    };
    // No session/tool/undo changes. Rendering runs entirely against the immutable captured source.
    let prepared = Arc::new(prepared);
    let request = prepared.clone();
    let roots = file_access::current();
    let (tx, result) = mpsc::channel();
    let ctx = ctx.clone();
    let viewport = ctx.viewport_id();
    let worker = std::thread::Builder::new().name("figcraft-watchface-kit".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            build_watchface_kit_bytes(&request.source, &request.source, request.page, "HWHD09", &request.active, &request.aod)
        }));
        let answer = match answer {
            Ok(Ok(bytes)) => Ok(bytes),
            Ok(Err(e)) => Err(format!("{e:?}")),
            Err(_) => Err(tr("Watchface rendering failed").to_string()),
        };
        let _ = tx.send(answer);
        ctx.request_repaint_of(viewport);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    state.phase =
        if worker.is_ok() { Phase::Running { prepared, roots, result } } else { Phase::Failed(tr("Couldn't start watchface rendering").into()) };
}
fn abandon(state: WatchfaceExportState) -> Option<WatchfaceExportState> {
    match state.phase {
        Phase::Running { result, .. } | Phase::Abandoned { result } => {
            Some(WatchfaceExportState { stamp: state.stamp, phase: Phase::Abandoned { result } })
        }
        _ => None,
    }
}
/// Poll without file I/O. An abandoned render cannot start or authorize a second save.
pub(crate) fn poll(app: &mut FigApp) {
    let Some(mut state) = app.watchface_export.take() else {
        return;
    };
    let owner = state.stamp.origin == app.windows.current;
    if !state.stamp.live(app) || (owner && !app.ui.watchface_open) {
        if owner {
            app.ui.watchface_open = false;
        }
        app.watchface_export = abandon(state);
        // Drain even when the originating tab/window no longer exists.
        if app
            .watchface_export
            .as_ref()
            .is_some_and(|s| matches!(&s.phase,Phase::Abandoned{result} if !matches!(result.try_recv(),Err(mpsc::TryRecvError::Empty))))
        {
            app.watchface_export = None;
        }
        return;
    }
    state.phase = match state.phase {
        Phase::Setup(mut setup) => {
            if setup.suggesting() {
                let ds = app.session.docs.iter().find(|d| d.uid == state.stamp.uid);
                setup.poll_suggestion(ds, state.stamp.scope(&app.windows));
            }
            Phase::Setup(setup)
        }
        Phase::Running { prepared, roots, result } => match result.try_recv() {
            Ok(Ok(archive)) if state.stamp.prepared_live(app, &prepared) => Phase::Ready { prepared, roots, archive },
            Ok(Ok(_)) => Phase::Failed(tr("The source changed. Start a new watchface export.").into()),
            Ok(Err(e)) => Phase::Failed(e),
            Err(mpsc::TryRecvError::Empty) => Phase::Running { prepared, roots, result },
            Err(mpsc::TryRecvError::Disconnected) => Phase::Failed(tr("Watchface rendering stopped").into()),
        },
        Phase::Abandoned { result } => match result.try_recv() {
            Err(mpsc::TryRecvError::Empty) => Phase::Abandoned { result },
            _ => return,
        },
        Phase::Ready { prepared, .. } if !state.stamp.prepared_live(app, &prepared) => {
            Phase::Failed(tr("The source changed. Start a new watchface export.").into())
        }
        Phase::Picking { prepared, roots, archive } if app.pending_dialog.is_none() => {
            if state.stamp.prepared_live(app, &prepared) {
                Phase::Ready { prepared, roots, archive }
            } else {
                Phase::Failed(tr("The source changed. Start a new watchface export.").into())
            }
        }
        p => p,
    };
    app.watchface_export = Some(state);
}

fn queue_save(app: &mut FigApp) -> bool {
    if file_access::automated() || app.pending_dialog.is_some() || !app.ui.watchface_open {
        return false;
    }
    let Some(state) = app.watchface_export.take() else {
        return false;
    };
    let WatchfaceExportState { stamp, phase } = state;
    let Phase::Ready { prepared, roots, archive } = phase else {
        app.watchface_export = Some(WatchfaceExportState { stamp, phase });
        return false;
    };
    if stamp.origin != app.windows.current || !stamp.prepared_live(app, &prepared) || file_access::current() != roots {
        app.ui.watchface_open = false;
        app.toast(tr("The source or export permission changed. Start again."));
        return false;
    }
    let token = stamp.token;
    app.watchface_export = Some(WatchfaceExportState { stamp, phase: Phase::Picking { prepared, roots, archive } });
    app.pick_save(tr("Save watchface resource ZIP"), "watchface-resources.zip", &["zip"], move |app, path| {
        let matching = app.watchface_export.as_ref().is_some_and(|s| s.stamp.token == token && matches!(s.phase, Phase::Picking { .. }));
        if !matching {
            return;
        }
        let Some(state) = app.watchface_export.take() else {
            return;
        };
        let WatchfaceExportState { stamp, phase } = state;
        let Phase::Picking { prepared, roots, archive } = phase else {
            return;
        };
        let permitted = app.ui.watchface_open
            && !file_access::automated()
            && file_access::current() == roots
            && stamp.origin == app.windows.current
            && app.dialog_front == Some(stamp.uid)
            && stamp.prepared_live(app, &prepared);
        if !permitted {
            app.ui.watchface_open = false;
            app.toast(tr("The source or export permission changed. No ZIP was saved."));
            return;
        }
        match file_access::write_watchface_zip_new(&path, &archive.bytes, roots.as_ref()) {
            Ok(saved) => {
                app.ui.watchface_open = false;
                app.toast(if saved.cleanup_warning {
                    tr("Watchface resource ZIP saved; staging cleanup could not be confirmed.")
                } else {
                    tr("Watchface resource ZIP saved. This is not a Huawei HWT file.")
                });
            }
            Err(e) => {
                app.toast(format!("{}: {e}", tr("Watchface resource ZIP not saved")));
                app.watchface_export = Some(WatchfaceExportState { stamp, phase: Phase::Ready { prepared, roots, archive } });
            }
        }
    });
    true
}
/// Native-only dialog: all input is explicit, and configuration freezes while rendering.
pub(super) fn show(app: &mut FigApp, ctx: &egui::Context) {
    poll(app);
    let Some(mut state) = app.watchface_export.take() else {
        app.ui.watchface_open = false;
        return;
    };
    if state.stamp.origin != app.windows.current {
        app.ui.watchface_open = false;
        app.watchface_export = Some(state);
        return;
    }
    if matches!(state.phase, Phase::Abandoned { .. }) {
        app.ui.watchface_open = false;
        app.watchface_export = Some(state);
        return;
    }
    if !app.ui.watchface_open {
        app.watchface_export = abandon(state);
        return;
    }
    let mut open = true;
    let mut start = None;
    let mut save = false;
    super::window(tr("Watchface resource ZIP"), ctx).open(&mut open).show(ctx, |ui| {
        super::scrolling_body(ui, |ui| {
            ui.set_width(super::body_width(ctx, 440.0));
            match &mut state.phase {
                Phase::Setup(setup) => {
                    if let Ok(ds) = app.session.ds() {
                        let scope = state.stamp.scope(&app.windows);
                        let prepared = match setup.fields(ui, ds, scope) {
                            Ok(Some(prepared)) => Some(prepared),
                            Ok(None) => return,
                            Err(e) => {
                                note(ui, e.message());
                                None
                            }
                        };
                        if ui
                            .add_enabled(prepared.is_some() && !file_access::automated(), crate::controls::Action::new(tr("Build resource ZIP")))
                            .clicked()
                        {
                            start = prepared;
                        }
                    }
                }
                Phase::Running { .. } => {
                    let message = tr("Rendering both modes for all 1440 clock minutes. This may take several minutes.");
                    note(ui, message);
                    Spinner::new().extent(SpinnerSize::Control).label(message).show(ui);
                    note(ui, tr("Closing this dialog abandons the result; rendering may continue until it completes."));
                }
                Phase::Ready { archive, .. } => {
                    note(ui, tr("Both modes rendered. The verified reference resources are ready to save as a ZIP, not an HWT."));
                    note(ui, format!("{} bytes", archive.bytes.len()));
                    if app.pending_dialog.is_some() {
                        hint(ui, tr("Finish the other native dialog before saving."));
                    }
                    save = ui
                        .add_enabled(!file_access::automated() && app.pending_dialog.is_none(), crate::controls::Action::new(tr("Save resource ZIP")))
                        .clicked();
                }
                Phase::Picking { .. } => {
                    note(ui, tr("Choose a new ZIP filename in the native save dialog."));
                }
                Phase::Failed(e) => {
                    crate::controls::error_notice(ui, &format!("{}: {e}", tr("Watchface export could not complete")));
                }
                Phase::Abandoned { .. } => {}
            }
        })
    });
    if !open {
        app.ui.watchface_open = false;
        app.watchface_export = abandon(state);
        return;
    }
    app.watchface_export = Some(state);
    if let Some(prepared) = start {
        start_worker(app, ctx, prepared);
    }
    if save {
        let _ = queue_save(app);
    }
}
#[cfg(test)]
#[path = "watchface_export_tests.rs"]
mod tests;
