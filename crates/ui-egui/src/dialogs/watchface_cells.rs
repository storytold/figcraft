//! Native-only review transaction. The worker owns no UI, picker or document write access.
use super::{
    DocState, PreparedWatchface, RawCells, SampleMode, SetupError, SuggestionScope, WatchfaceKitFace, WatchfaceSetup, busy, hint, note, recheck,
};
use crate::controls::EditorUi as _;
use crate::i18n::tr;
use figcraft_engine::cmd::file::watchface_kit::{
    WatchfaceKitError,
    suggestion::{Padding, Pending, Requests},
};
use figcraft_engine::file_access;
use std::sync::mpsc;

const PADDING: Padding = Padding::None;

struct Draft {
    pending: Pending,
    cells: RawCells,
}

impl Draft {
    fn validate(&self) -> Result<(), SetupError> {
        for mode in [SampleMode::Active, SampleMode::Aod] {
            WatchfaceSetup::slots(&self.cells, mode)?;
        }
        Ok(())
    }
}

// A replacement drops the old owner and its receiver together, even for identical inputs.
pub(super) struct Suggestion {
    scope: SuggestionScope,
    input_revision: (u64, u64),
    generation: u64,
    requests: Requests,
    result: mpsc::Receiver<Result<Pending, WatchfaceKitError>>,
    draft: Option<Draft>,
}

impl Suggestion {
    fn receive(&mut self, ds: &DocState, specs: &[WatchfaceKitFace; 2]) -> Result<(), &'static str> {
        if self.draft.is_some() {
            return Ok(());
        }
        let pending = match self.result.try_recv() {
            Ok(result) => result.map_err(refusal)?,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => return Err(tr("Cell suggestions stopped. Try again.")),
        };
        let slots = self.requests.preview(&pending, ds, specs, PADDING).map_err(refusal)?;
        let cells = slots.map(|face| {
            face.map(|slot| {
                let c = slot.cell;
                [c.x, c.y, c.width, c.height].map(|n| n.to_string())
            })
        });
        self.draft = Some(Draft { pending, cells });
        Ok(())
    }
}

fn refusal(error: WatchfaceKitError) -> &'static str {
    match error {
        WatchfaceKitError::Font => tr("Check the exact clock fonts and try again."),
        WatchfaceKitError::StaleSource => tr("The selection or source changed. Request new cells."),
        _ => tr("Could not suggest cells for this layout. Check both clock layers or enter the cells manually."),
    }
}

impl WatchfaceSetup {
    pub(in crate::dialogs) fn suggesting(&self) -> bool {
        self.suggestion.is_some()
    }

    pub(super) fn cancel_suggestion(&mut self) {
        self.suggestion = None;
        self.notice = None;
    }

    fn empty(&self) -> bool {
        self.cells.iter().flatten().flatten().all(String::is_empty)
    }

    fn assignments(&self, ds: &DocState) -> Result<[WatchfaceKitFace; 2], WatchfaceKitError> {
        let current = self.candidates.map(|c| c.root.id);
        if !self.empty() || ds.selection.as_slice() != current || recheck(ds, &self.source, self.uid, self.page, self.source_revision).is_err() {
            return Err(WatchfaceKitError::StaleSource);
        }
        let active = self.active.ok_or(WatchfaceKitError::Mode)?;
        let pair = |mode, index: usize| {
            let f = self.candidates[index];
            WatchfaceKitFace { mode, root: f.root, text: f.text, slots: Vec::new() }
        };
        Ok([pair(SampleMode::Active, active), pair(SampleMode::Aod, 1 - active)])
    }

    pub(in crate::dialogs) fn start_suggestion(&mut self, ctx: &egui::Context, ds: &DocState, scope: SuggestionScope) -> Result<(), &'static str> {
        if file_access::automated() {
            return Err(tr("Watchface resource export requires native user input."));
        }
        self.cancel_suggestion();
        let mut requests = Requests::default();
        let generation = figcraft_text::layout_generation();
        let job = requests.capture(ds, &self.assignments(ds).map_err(refusal)?, PADDING).map_err(refusal)?;
        let (send, result) = mpsc::channel();
        let ctx = ctx.clone();
        let viewport = ctx.viewport_id();
        std::thread::Builder::new()
            .name("figcraft-watchface-cells".into())
            .stack_size(figcraft_render::RENDER_STACK)
            .spawn(move || {
                let _ = send.send(job.run());
                ctx.request_repaint_of(viewport);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            })
            .map_err(|_| tr("Could not start cell suggestions."))?;
        self.edit_epoch = self.edit_epoch.wrapping_add(1);
        let input_revision = ds.source_and_selection_revision();
        self.suggestion = Some(Box::new(Suggestion { scope, input_revision, generation, requests, result, draft: None }));
        Ok(())
    }

    pub(in crate::dialogs) fn poll_suggestion(&mut self, ds: Option<&DocState>, scope: Option<SuggestionScope>) {
        let Some(task) = self.suggestion.take() else { return };
        let Some(ds) = ds.filter(|ds| Some(task.scope) == scope && task.input_revision == ds.source_and_selection_revision()) else { return };
        if task.generation != figcraft_text::layout_generation() {
            self.notice = Some(refusal(WatchfaceKitError::Font));
            return;
        }
        if self.assignments(ds).is_ok() {
            self.suggestion = Some(task);
        }
    }

    // Non-UI polling must not switch the active editor before queued native input runs.
    fn receive_suggestion(&mut self, ui: &egui::Ui, ds: &DocState, scope: Option<SuggestionScope>) {
        self.poll_suggestion(Some(ds), scope);
        let Some(mut task) = self.suggestion.take() else { return };
        let Ok(specs) = self.assignments(ds) else { return };
        if let Err(message) = task.receive(ds, &specs) {
            self.notice = Some(message);
            ui.ctx().request_repaint();
            return;
        }
        if task.draft.is_some() {
            ui.ctx().request_repaint();
        }
        self.suggestion = Some(task);
    }

    #[cfg(test)]
    pub(in crate::dialogs) fn hold_ready_suggestion_for_test(&mut self) -> Box<dyn FnOnce()> {
        let task = self.suggestion.as_mut().expect("suggestion started");
        let result = task.result.recv_timeout(std::time::Duration::from_secs(60)).expect("worker timeout");
        assert!(result.is_ok(), "worker must produce a real result");
        let (send, receiver) = mpsc::channel();
        task.result = receiver;
        Box::new(move || assert!(send.send(result).is_ok()))
    }

    /// Enter the waiting state without a worker or exact font faces. The test owns the only sender.
    #[cfg(test)]
    pub(in crate::dialogs) fn wait_for_suggestion_for_test(
        &mut self,
        ds: &DocState,
        scope: SuggestionScope,
    ) -> mpsc::Sender<Result<Pending, WatchfaceKitError>> {
        self.cancel_suggestion();
        self.assignments(ds).expect("valid suggestion input");
        let (send, result) = mpsc::channel();
        self.edit_epoch = self.edit_epoch.wrapping_add(1);
        self.suggestion = Some(Box::new(Suggestion {
            scope,
            input_revision: ds.source_and_selection_revision(),
            generation: figcraft_text::layout_generation(),
            requests: Requests::default(),
            result,
            draft: None,
        }));
        send
    }

    #[cfg(test)]
    pub(in crate::dialogs) fn first_manual_x_for_test(&self) -> &str {
        &self.cells[0][0][0]
    }

    fn apply(&mut self, ds: &DocState, scope: Option<SuggestionScope>) -> Result<(), SetupError> {
        if file_access::automated() {
            return Err(SetupError::Stale);
        }
        self.poll_suggestion(Some(ds), scope);
        let task = self.suggestion.as_ref().ok_or(SetupError::Stale)?;
        let draft = task.draft.as_ref().ok_or(SetupError::Stale)?;
        draft.validate()?;
        let mut task = self.suggestion.take().ok_or(SetupError::Stale)?;
        let draft = task.draft.take().ok_or(SetupError::Stale)?;
        let specs = self.assignments(ds).map_err(|_| SetupError::Stale)?;
        task.requests.take(draft.pending, ds, &specs, PADDING).map_err(|_| SetupError::Stale)?;
        self.cells = draft.cells;
        Ok(())
    }

    pub(super) fn cell_fields(
        &mut self,
        ui: &mut egui::Ui,
        ds: &DocState,
        scope: Option<SuggestionScope>,
    ) -> Result<Option<PreparedWatchface>, SetupError> {
        let blurred = ui.input(|i| i.viewport().focused == Some(false) || i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))));
        if blurred {
            self.cancel_suggestion();
        }
        let enabled = scope.is_some() && !blurred && !file_access::automated();
        let grid_id = egui::Id::unique(("watchface_fields", scope.map(|s| (s.modal, s.focus)), self.edit_epoch));
        if let Some(draft) = self.suggestion.as_mut().and_then(|s| s.draft.as_mut()) {
            let message = tr("Review all ten cells. Edit any value before applying. Building the ZIP is a separate step.");
            crate::a11y::announce(&note(ui, message), message);
            // A press or editor undo history from another request must never carry over.
            let (apply, discard) = ui
                .push_id((grid_id, "draft"), |ui| {
                    let buttons = ui
                        .horizontal(|ui| {
                            let valid = draft.validate().is_ok();
                            (
                                ui.add_enabled(enabled && valid, crate::controls::Action::new(tr("Apply suggested cells"))).clicked(),
                                ui.action(tr("Discard suggestion")).clicked(),
                            )
                        })
                        .inner;
                    Self::grid(ui, &mut draft.cells, grid_id.with("draft"));
                    buttons
                })
                .inner;
            if discard {
                self.cancel_suggestion();
            } else if apply {
                self.apply(ds, scope)?;
            } else if draft.validate().is_err() {
                let message = SetupError::Cells.message();
                crate::a11y::announce(&note(ui, message), message);
            }
            return Ok(None);
        }
        if self.suggesting() {
            ui.horizontal(|ui| {
                let message = tr("Checking all 1,440 minutes in both modes…");
                busy(ui, message);
                crate::a11y::announce(&note(ui, message), message);
                if ui.action(tr("Cancel suggestion")).clicked() {
                    self.cancel_suggestion();
                }
            });
        } else {
            if ui.add_enabled(enabled && self.empty(), crate::controls::Action::new(tr("Suggest cells"))).clicked()
                && let Some(scope) = scope
            {
                self.notice = self.start_suggestion(ui.ctx(), ds, scope).err();
            }
            if let Some(message) = self.notice {
                crate::a11y::announce(&note(ui, message), message);
            }
            if !self.empty() {
                hint(ui, tr("Suggestions require empty fields. Changing ACTIVE clears both tables."));
            }
        }
        let manual = grid_id.with("manual");
        if ui.push_id((grid_id, "manual"), |ui| Self::grid(ui, &mut self.cells, manual)).inner {
            self.cancel_suggestion();
        } else if self.suggesting()
            && !ui.memory(|m| {
                let focused = m.focused();
                (0..2usize).any(|i| (0..5usize).any(|j| (0..4usize).any(|k| focused == Some(manual.with((i, j, k))))))
            })
        {
            // A focused empty editor can still receive Text/Paste in the next frame.
            self.receive_suggestion(ui, ds, scope);
        }
        if self.suggesting() { Ok(None) } else { self.prepare(ds).map(Some) }
    }
}
