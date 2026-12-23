use super::{
    Arc, BatchScope, BatchStep, DocState, Document, EngineError, HistoryEntry, Interaction, NodeId, PREVIEW_READ_ONLY, Result, Session, UiRequest,
    Value, cmd, components, figcraft_collab, json, normalize, textpreview,
};

/// Why undo and redo of a live session's file are refused inside a batch.
const LIVE_HISTORY_IN_GROUP: &str = "in a live session, undo and redo reach collaborators at once: run them on their own, not in a batch";

struct GroupDocCheckpoint {
    uid: u64,
    doc: Arc<Document>,
    selection: Vec<NodeId>,
    page: NodeId,
    undo_len: usize,
    /// An undo inside pops undo steps; a failed group has to bring them back.
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    limit: usize,
    group_step: Option<usize>,
    /// A rolled-back `image.syncEdits` must leave its saves to be taken in again.
    image_edits: Vec<cmd::image::ImageEdit>,
}

struct GroupCheckpoint {
    docs: Vec<GroupDocCheckpoint>,
    active: usize,
    journal_len: usize,
    /// Live events buffered before the group: a failed one drops only its own.
    pending_events: usize,
    ui_requests: usize,
    document_selection_revision: u64,
    last_command: Option<(String, Value)>,
    /// Widget timers pending at the start: a failed group brings back the ones it fired or
    /// cancelled and drops the ones it asked for (an undo of the user's never does).
    widget_timers: Vec<crate::widgets::PendingTimer>,
    /// Which files' changes each open plugin panel, by its serial, may only read (an undo or a
    /// remote change marks them): a failed group's history steps never happened.
    read_only_files: Vec<(u64, std::collections::HashSet<u64>)>,
    /// Closed tabs the group reopened (or closed) come back off (or on) the list on failure.
    closed_tabs: Vec<String>,
    /// The way back to an instance: a failed group, its selection and page undone, keeps it.
    return_point: Option<cmd::component::ReturnPoint>,
    /// Tab groups go back with the tab order.
    tab_groups: crate::tab_groups::TabGroups,
    /// And the groups online files still reconnecting go in (an ungroup clears theirs).
    pending_groups: Vec<(u64, Option<crate::tab_groups::TabGroup>)>,
}

impl Session {
    /// How many undo and redo steps the active document has (the user's own in a live session).
    pub fn undo_depth(&self) -> (usize, usize) {
        match self.ds() {
            Ok(ds) if self.live_doc(ds.uid) => self.live().client().map_or((0, 0), figcraft_collab::Client::history_len),
            Ok(ds) => (ds.history.undo.len(), ds.history.redo.len()),
            Err(_) => (0, 0),
        }
    }

    /// The labels of the active document's last `n` undo steps, the next one first.
    pub fn undo_labels(&self, n: usize) -> Vec<String> {
        match self.ds() {
            Ok(ds) if self.live_doc(ds.uid) => {
                self.live().client().map(|c| c.undo_labels().rev().take(n).map(str::to_string).collect()).unwrap_or_default()
            }
            Ok(ds) => ds.history.undo.iter().rev().take(n).map(|h| h.label.clone()).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Start a gesture: later [`preview`](Self::preview) calls re-apply edits to this snapshot.
    pub fn begin_interaction(&mut self, label: &str) -> Result<()> {
        // A waiting click's edit (vector edit mode) is kept, not joined.
        self.settle_click()?;
        textpreview::end(self);
        if let Some(why) = self.active_read_only() {
            return Err(EngineError::Disabled(label.to_string(), why.into()));
        }
        let ds = self.ds_mut()?;
        if ds.preview.is_some() {
            return Err(EngineError::Disabled(label.to_string(), PREVIEW_READ_ONLY.into()));
        }
        if ds.interaction.is_none() {
            ds.interaction = Some(Interaction {
                label: label.to_string(),
                doc: ds.doc.clone(),
                selection: ds.selection.clone(),
                moved_by: None,
                settles: false,
                control_click: None,
            });
        }
        Ok(())
    }

    /// Start or continue a control's tentative click without taking over another gesture.
    pub fn begin_control_click(&mut self, label: &str, id: u64) -> Result<bool> {
        self.settle_click()?;
        if let Some(edit) = &self.ds()?.interaction {
            return Ok(edit.control_click.as_ref().is_some_and(|click| click.id == id));
        }
        self.begin_interaction(label)?;
        let previous_command = self.last_command.clone();
        if let Some(edit) = &mut self.ds_mut()?.interaction {
            edit.control_click = Some(crate::doc_state::ControlClick { id, released: false, previous_command });
        }
        Ok(true)
    }

    /// [`begin_interaction`](Self::begin_interaction) for a gesture that steps aside for another
    /// command's edit ([`Interaction::settles`]), and so makes its edits again each time it goes
    /// on, with [`execute_in_gesture`](Self::execute_in_gesture).
    pub fn begin_settling_interaction(&mut self, label: &str) -> Result<()> {
        self.begin_interaction(label)?;
        if let Some(it) = &mut self.ds_mut()?.interaction {
            it.settles = true;
        }
        Ok(())
    }

    /// Step a settling gesture of the document shown aside for an edit of another's (a command or
    /// a group, outside the gesture's own): the document goes back to where the gesture began, so
    /// that edit is made there and recorded as a step of its own. What to [`resume`](Self::resume_gesture).
    pub(crate) fn set_gesture_aside(&mut self) -> Option<(u64, String)> {
        if self.in_gesture || self.group_depth > 0 {
            return None;
        }
        let ds = self.ds_mut().ok()?;
        let it = ds.interaction.take_if(|it| it.settles)?;
        (ds.doc, ds.selection) = (it.doc, it.selection);
        ds.revision += 1;
        Some((ds.uid, it.label))
    }

    /// Start a gesture [set aside](Self::set_gesture_aside) again, from the document as the edit
    /// left it, while its document is still the one shown.
    pub(crate) fn resume_gesture(&mut self, aside: Option<(u64, String)>) {
        if let Some((uid, label)) = aside
            && self.ds().is_ok_and(|d| d.uid == uid)
        {
            let _ = self.begin_settling_interaction(&label);
        }
    }

    /// Run a command as part of the open gesture: it does not end a settling one.
    pub fn execute_in_gesture(&mut self, id: &str, params: &Value) -> Result<Value> {
        let outer = std::mem::replace(&mut self.in_gesture, true);
        let r = self.execute(id, params);
        self.in_gesture = outer;
        r
    }

    /// Replace the document with `f(snapshot)` for a live preview during a gesture.
    pub fn preview(&mut self, f: impl FnOnce(&mut Document, &mut Vec<NodeId>) -> Result<()>) -> Result<()> {
        self.preview_with(f, None)
    }

    /// A [`preview`](Self::preview) that sets `node.set` properties `props` on layer `id` (a
    /// handle drag): what they are tells the other variants which edit it is.
    pub fn preview_props(&mut self, id: NodeId, props: &serde_json::Map<String, Value>) -> Result<()> {
        self.preview_with(|doc, _| cmd::props::apply("node.set", doc, id, props), Some(props))
    }

    fn preview_with(
        &mut self,
        f: impl FnOnce(&mut Document, &mut Vec<NodeId>) -> Result<()>,
        props: Option<&serde_json::Map<String, Value>>,
    ) -> Result<()> {
        let ds = self.ds_mut()?;
        let Some(it) = ds.interaction.clone() else { return Err(EngineError::NoGesture) };
        let mut doc = (*it.doc).clone();
        let mut sel = it.selection.clone();
        // What the gesture changes on the selected layers is an explicit edit.
        let before = cmd::styles::bound_before(&doc, &it.selection);
        let res = f(&mut doc, &mut sel);
        if res.is_ok() {
            cmd::styles::detach_edited(&mut doc, &before);
            if ds.view.variant_multi_edit {
                let edit = components::VariantEdit { paths: ds.vector_edit.is_some(), props, ..Default::default() };
                components::mirror_variant_edits(&mut doc, &it.doc, edit);
            }
            normalize(&mut doc, &it.doc);
            // The same preview again (a handle held still) keeps the document: a new one would
            // re-render the canvas for nothing.
            if doc == *ds.doc && sel == ds.selection {
                return res;
            }
            ds.doc = Arc::new(doc);
            ds.selection = sel;
            ds.clean_selection();
            ds.revision += 1;
        }
        res
    }

    /// Finish a gesture as one undo step (no step if nothing changed).
    pub fn commit_interaction(&mut self) -> Result<()> {
        let uid = self.ds()?.uid;
        self.commit_interaction_in(uid)
    }

    /// [`commit_interaction`](Self::commit_interaction) for edits made with `page` shown, the page
    /// shown now being the one they landed on (as a command that deleted the page it ran on).
    pub fn commit_interaction_made_on(&mut self, page: NodeId) -> Result<()> {
        let uid = self.ds()?.uid;
        self.commit_gesture(uid, Some(page))
    }

    /// Finish the gesture of document `uid` (open or not, shown or not) as one undo step.
    pub(crate) fn commit_interaction_in(&mut self, uid: u64) -> Result<()> {
        self.commit_gesture(uid, None)
    }

    /// Finish the gesture of document `uid` as one undo step made on page `made_on` (`None`: the
    /// page shown).
    fn commit_gesture(&mut self, uid: u64, made_on: Option<NodeId>) -> Result<()> {
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) else { return Ok(()) };
        let Some(it) = ds.interaction.take() else { return Ok(()) };
        let (uid, page) = (ds.uid, made_on.unwrap_or(ds.page));
        ds.revision += 1;
        if !Arc::ptr_eq(&it.doc, &ds.doc) && *it.doc != *ds.doc {
            self.record(uid, Some(&it.label), it.doc, it.selection, page);
        } else {
            ds.doc = it.doc;
        }
        Ok(())
    }

    /// Abandon a gesture, restoring the document.
    pub fn cancel_interaction(&mut self) -> Result<()> {
        let ds = self.ds_mut()?;
        if let Some(it) = ds.interaction.take() {
            ds.doc = it.doc;
            ds.selection = it.selection;
            ds.revision += 1;
            if let Some(click) = it.control_click {
                self.last_command = click.previous_command;
            }
        }
        Ok(())
    }

    /// Undo the file's last step, on whichever page it was made (and go there).
    pub fn undo(&mut self) -> Result<bool> {
        self.travel_file(true)
    }

    /// Redo the file's next step, on whichever page it was made (and go there).
    pub fn redo(&mut self) -> Result<bool> {
        self.travel_file(false)
    }

    fn travel_file(&mut self, back: bool) -> Result<bool> {
        let changed = self.travel(back, false)?;
        if changed {
            crate::plugins::settle_panel_history(self);
            if self.at_outermost() {
                self.plugins.prune_panels(&self.docs);
            }
        }
        Ok(changed)
    }

    /// Undo; with `page_only` the newest step of the page shown, staying on that page (#3421).
    pub(crate) fn undo_scoped(&mut self, page_only: bool) -> Result<bool> {
        self.travel(true, page_only)
    }

    /// Redo; with `page_only` the next step of the page shown, staying on that page (#3421).
    pub(crate) fn redo_scoped(&mut self, page_only: bool) -> Result<bool> {
        self.travel(false, page_only)
    }

    /// Undo (`back`) or redo. With `page_only` the step is the newest one that belongs to the
    /// page shown ([`Footprint::belongs_to`]), taken back on its own when steps of other pages
    /// came after it, and the page stays shown; otherwise it is the file's next step and its page
    /// is shown.
    fn travel(&mut self, back: bool, page_only: bool) -> Result<bool> {
        // A waiting click's point (vector edit mode) is the step to undo.
        self.settle_click()?;
        textpreview::end(self);
        // A strip of tape being dragged out ends first: its strip goes, edits made meanwhile are
        // a step of their own, and undo goes back from there.
        self.tape_before_history()?;
        // While the pen draws, undo works on the anchors of its path (#1745).
        if self.ds().is_ok_and(|d| d.preview.is_none()) && if back { self.pen_undo()? } else { self.pen_redo()? } {
            return Ok(true);
        }
        let live = self.ds().is_ok_and(|d| self.live_doc(d.uid));
        let id = if back { "edit.undo" } else { "edit.redo" };
        // A live session's undo goes out to collaborators at once, which a failed group can't take back.
        if live && self.group_depth > 0 {
            return Err(EngineError::Disabled(id.into(), LIVE_HISTORY_IN_GROUP.into()));
        }
        let ds = self.ds_mut()?;
        if ds.preview.is_some() {
            return Err(EngineError::Disabled(id.into(), PREVIEW_READ_ONLY.into()));
        }
        if let Some(it) = ds.interaction.take()
            && live
        {
            // The gesture in progress is dropped (it was never synced).
            ds.doc = it.doc;
        }
        ds.text_edit = None;
        if live {
            let changed = self.live_travel_page(back, page_only);
            if changed && let Some(ve) = &mut self.ds_mut()?.vector_edit {
                ve.box_angle = 0.0;
            }
            return Ok(changed);
        }
        let stack = if back { &ds.history.undo } else { &ds.history.redo };
        let at = if page_only {
            match pick_local(stack, ds.page, &ds.doc) {
                PagePick::Step(i) => i,
                _ => return Ok(false),
            }
        } else {
            match stack.len().checked_sub(1) {
                Some(i) => i,
                None => return Ok(false),
            }
        };
        if let Some(ve) = &mut ds.vector_edit {
            ve.box_angle = 0.0;
        }
        let stack = if back { &mut ds.history.undo } else { &mut ds.history.redo };
        let e = stack.remove(at);
        let before = ds.doc.clone();
        if at == stack.len() {
            ds.doc = e.doc;
        } else {
            // Steps of other pages came after it: only what it changed goes back, and the copies
            // the later steps keep lose it too, so that taking them back keeps it as it is now.
            let mut doc = (*ds.doc).clone();
            e.footprint.take_from(&mut doc, &e.doc);
            ds.doc = Arc::new(doc);
            for later in &mut stack[at..] {
                e.footprint.take_from(Arc::make_mut(&mut later.doc), &e.doc);
            }
        }
        cmd::facilitate::keep(&before, &mut ds.doc);
        let step = e.footprint.clone();
        let other = HistoryEntry { label: e.label, doc: before, selection: ds.selection.clone(), page: ds.page, footprint: e.footprint };
        if back {
            ds.history.redo.push(other);
        } else {
            ds.history.undo.push(other);
        }
        ds.selection = e.selection;
        ds.page = page_after_travel(&ds.doc, ds.page, e.page, page_only);
        ds.clean_selection();
        ds.revision += 1;
        let (uid, doc) = (ds.uid, ds.doc.clone());
        if back && self.clipboard.source_doc == uid {
            self.clipboard.copied_components.retain(|id| {
                doc.node(*id)
                    .is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Component { .. } | figcraft_doc::NodeKind::ComponentSet { .. }))
            });
            // A cut undone left its mains in their library: pasting them is no longer a move.
            if self.clipboard.undone_cut.is_none() && self.clipboard.moved_components.iter().any(|m| doc.contains(m.root)) {
                self.clipboard.undone_cut = Some(step);
            }
        } else if !back && self.clipboard.source_doc == uid && self.clipboard.undone_cut.as_ref().is_some_and(|cut| Arc::ptr_eq(cut, &step)) {
            self.clipboard.undone_cut = None;
        }
        Ok(true)
    }

    /// Why undo (`redo`: redo) of the page shown has nothing to take back while the file has
    /// steps: `(page, false)`, none belongs to it and the file's next one is on `page`;
    /// `(page, true)`, its own step changed what a later step on `page` changed again, which
    /// goes first.
    pub fn page_history_refusal(&self, redo: bool) -> Option<(NodeId, bool)> {
        let ds = self.ds().ok()?;
        let pick = if self.live_doc(ds.uid) {
            self.live_pick(!redo)?
        } else {
            pick_local(if redo { &ds.history.redo } else { &ds.history.undo }, ds.page, &ds.doc)
        };
        match pick {
            PagePick::Elsewhere(p) => Some((p, false)),
            PagePick::After(p) => Some((p, true)),
            PagePick::Step(_) | PagePick::Nothing => None,
        }
    }

    /// Queue a UI request (dialogs etc.).
    pub fn request_ui(&mut self, kind: &str, data: Value) {
        self.ui_requests.push(UiRequest { kind: kind.to_string(), data });
    }

    /// Run several commands as one undo step. A param value `{"$step": n}` is replaced by the `id`
    /// in the result of the earlier step `n`, and `{"$ref": "name"}` by the `id` in the result of
    /// the earlier step whose `as` is `name`; either takes a `field`, a key or slash path (`ids/0`)
    /// into that result. So a step can target a layer that an earlier step of the same batch
    /// created. Any object with a `$step` or `$ref` key in a step's params is such a reference,
    /// except inside a nested `command.batch` step: its references are to its own steps.
    pub fn batch(&mut self, label: &str, steps: &[BatchStep]) -> Result<Vec<Value>> {
        let mut scope = BatchScope::new(steps)?;
        self.clear_caught_warnings();
        let caught_before = self.caught_warnings.len();
        // What the files held at the start, to tell the saves it makes from earlier ones.
        let saved_before: Vec<_> = self.docs.iter().chain(&self.closed_in_group).map(|d| d.saved_doc.clone()).collect();
        let outcome = self.grouped(label, |s| {
            for step in steps {
                let ran = s.batch_step(&mut scope, &step.command, &step.params);
                if ran.is_err() {
                    // A failed nested batch's are further along; otherwise as the step left them.
                    if s.aborted_docs.is_empty() {
                        s.aborted_docs = s.reported_docs();
                    }
                    // The rollback takes back its tabs (and drops those it opened), not the files it wrote;
                    // a failed nested batch's saves are in already.
                    let earlier: Vec<_> = saved_before.iter().chain(s.aborted_saves.iter().map(|(_, doc)| doc)).cloned().collect();
                    let tabs = s.docs.iter().chain(&s.closed_in_group);
                    let saves: Vec<_> = tabs
                        .filter(|d| !earlier.iter().any(|b| Arc::ptr_eq(b, &d.saved_doc)))
                        .filter_map(|d| Some((d.path.clone()?, d.saved_doc.clone())))
                        .collect();
                    s.aborted_saves.extend(saves);
                }
                ran?;
            }
            Ok(scope.reported())
        });
        let reported = match outcome {
            Ok(reported) => reported,
            Err(e) => {
                // Only the warnings stay, not the results (an export's bytes): the finished steps' with
                // those of the batches they caught, then a failed nested batch's own.
                let failed_batch = steps.get(scope.next_step()).is_some_and(|step| step.command == "command.batch");
                let nested = if failed_batch { std::mem::take(&mut self.aborted_warnings) } else { Vec::new() };
                let inner = self.caught_warnings.split_off(caught_before.min(self.caught_warnings.len()));
                let ran = Value::Array(scope.into_results());
                let (mut entries, mut found) = (inner.iter(), Vec::new());
                warnings_in(&ran, &mut entries, &mut found);
                found.extend(entries.flatten().map(String::as_str));
                self.aborted_warnings = found.into_iter().map(str::to_string).chain(nested).collect();
                return Err(e);
            }
        };
        let results = scope.into_results();
        self.plugins.reported = Some(crate::plugins::Reported::Steps(reported));
        Ok(results)
    }

    /// Run every step, rolling back failed steps and returning each outcome, still as one undo step.
    pub(crate) fn batch_continue(&mut self, label: &str, steps: &[BatchStep]) -> Result<Vec<Value>> {
        let mut scope = BatchScope::new(steps)?;
        self.clear_caught_warnings();
        let (outcomes, reported) = self.grouped(label, |s| {
            let mut outcomes = Vec::with_capacity(steps.len());
            for (i, step) in steps.iter().enumerate() {
                let outcome = match s.checkpointed(None, |s| s.execute_batch_step(&scope, &step.command, &step.params)) {
                    Ok(v) => {
                        let reported = s.plugins.reported.take();
                        scope.push_reporting(v.clone(), reported);
                        json!({"step": i, "command": step.command, "ok": true, "result": v})
                    }
                    Err(EngineError::Waiting) => return Err(EngineError::Waiting),
                    Err(e) => {
                        scope.push_failed();
                        // A failed batch's finished steps warned before the rollback; its outcome stays as
                        // it is, and its warnings (with those of the batches it caught) are one entry.
                        if step.command == "command.batch" {
                            let found = std::mem::take(&mut s.aborted_warnings);
                            s.caught_warnings.push(found);
                            let saves = std::mem::take(&mut s.aborted_saves);
                            s.caught_saves.extend(saves);
                        }
                        json!({"step": i, "command": step.command, "ok": false, "error": e.to_string()})
                    }
                };
                outcomes.push(outcome);
            }
            Ok((outcomes, scope.reported()))
        })?;
        self.plugins.reported = Some(crate::plugins::Reported::Outcomes(reported));
        Ok(outcomes)
    }

    /// The next step of a batch: the references in `params` resolve against `scope` (the steps
    /// before it), the command runs and its result joins `scope`. [`Session::batch`] runs a list
    /// of these as one undo step; a caller with its own list — the CLI's script runner — uses this
    /// so its steps resolve references the same way, inside its own [`Session::grouped`].
    pub fn batch_step(&mut self, scope: &mut BatchScope, cmd: &str, params: &Value) -> Result<()> {
        let v = self.execute_batch_step(scope, cmd, params)?;
        let reported = self.plugins.reported.take();
        scope.push_reporting(v, reported);
        Ok(())
    }

    /// The results of the steps a caller ran with [`Session::batch_step`] inside its own group,
    /// once that group has ended: each plugin panel a step reports stays as the step left it,
    /// unless the group's end closed that very panel (its widget is gone, say), which reports
    /// `null`, as in `command.batch`'s results. Takes the scope, so the results are settled where
    /// they are rather than copied.
    pub fn batch_results(&self, scope: BatchScope) -> Vec<Value> {
        let reported = crate::plugins::Reported::Steps(scope.reported());
        let mut results = Value::Array(scope.into_results());
        crate::plugins::settle_reported(&mut results, &reported, &self.plugins.pruned);
        match results {
            Value::Array(results) => results,
            _ => Vec::new(),
        }
    }

    /// A batch outside any group starts [`Session::caught_warnings`] afresh: only a caller that
    /// groups its own steps (the CLI's script runner) takes them, so nobody took the last ones.
    fn clear_caught_warnings(&mut self) {
        if self.group_depth == 0 {
            self.caught_warnings.clear();
            self.caught_saves.clear();
        }
    }

    fn execute_batch_step(&mut self, scope: &BatchScope, cmd: &str, params: &Value) -> Result<Value> {
        // Only this step's batch may fill it, also when its params are refused before it runs.
        self.aborted_warnings.clear();
        self.aborted_docs.clear();
        self.aborted_saves.clear();
        let p = if cmd == "command.batch" { params.clone() } else { scope.resolve(params)? };
        // Say which step failed; a nested batch names its own steps.
        self.execute(cmd, &p).map_err(|e| if cmd == "command.batch" { e } else { e.at_step(scope.next_step()) })
    }

    /// Take the tabs `pred` matches out of `docs`; inside a group they are kept so that a failed
    /// group can reopen them.
    pub(crate) fn remove_tabs(&mut self, mut pred: impl FnMut(&DocState) -> bool) {
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.docs).into_iter().partition(|d| pred(d));
        self.docs = keep;
        if self.group_depth > 0 {
            self.closed_in_group.extend(gone);
        } else if self.at_outermost() && !gone.is_empty() {
            self.plugins.prune_panels(&self.docs);
        }
    }

    /// The documents a caller reports on, each with its file: the open tabs, then those closed in
    /// the open group (the last closed first), then the files a caught batch wrote that no tab
    /// holds now (the last written first). A tab whose file still holds what a caught batch wrote
    /// there is that file's content: the rollback took the tab back, not the file. What the tab holds
    /// apart from it (edits made since the rollback) follows with no file, without the text layers
    /// the two share.
    pub fn reported_docs(&self) -> Vec<(Option<String>, Arc<Document>)> {
        let mut caught: Vec<_> = self.caught_saves.iter().map(Some).collect();
        let tabs = self.docs.iter().chain(self.closed_in_group.iter().rev());
        let mut docs: Vec<_> = tabs
            .flat_map(|d| {
                let save = caught.iter_mut().find(|c| c.is_some_and(|(_, saved)| Arc::ptr_eq(saved, &d.saved_doc)));
                match save.and_then(Option::take) {
                    Some((_, saved)) if Arc::ptr_eq(saved, &d.doc) => vec![(d.path.clone(), saved.clone())],
                    Some((_, saved)) => vec![(d.path.clone(), saved.clone()), (None, Arc::new(text_apart(&d.doc, saved)))],
                    None => vec![(d.path.clone(), d.doc.clone())],
                }
            })
            .collect();
        docs.extend(caught.into_iter().rev().flatten().map(|(path, saved)| (Some(path.clone()), saved.clone())));
        docs
    }

    /// Run `f` as one undo step called `label`: the commands it executes push no steps of their
    /// own, and when it fails or panics the documents stay at their group-start state (a panic
    /// then carries on unwinding).
    pub fn grouped<T>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.ds()?;
        // A group of another's (`command.batch`) is a step of its own, apart from a settling gesture.
        let aside = self.set_gesture_aside();
        let result = self.checkpointed(Some(label), f);
        self.resume_gesture(aside);
        result
    }

    /// Without a label, only roll back failures: leave successful steps' history to the outer group.
    /// A checkpoint also works between closing the last tab and opening another one.
    fn checkpointed<T>(&mut self, label: Option<&str>, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let before = self.group_checkpoint(label.is_some());
        let stand_ins_mark = crate::fonts::stand_ins_mark(self);
        let recents = crate::board::sticker_recents_mark(self);
        // A panic in `f` ends the group like a failure, then goes on to the caller's guard (#1085);
        // the stand-in error only drives the rollback and is never returned.
        let (result, panic) = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self))) {
            Ok(result) => (result, None),
            Err(payload) => (Err(EngineError::Other("the group panicked".into())), Some(payload)),
        };
        self.group_depth -= 1;
        let at_root = self.group_depth == 0;
        for ds in &before.docs {
            self.live_hold(ds.uid, false);
        }

        if result.is_err() {
            self.restore_group_checkpoint(before, label.is_none());
        } else {
            let mut changed = Vec::new();
            let stand_ins = crate::fonts::changed_stand_ins(self);
            for saved in &before.docs {
                let Some(ds) = self.docs.iter_mut().find(|ds| ds.uid == saved.uid) else { continue };
                ds.history.limit = saved.limit;
                if label.is_some() {
                    ds.history.group_step = saved.group_step;
                    if !Arc::ptr_eq(&saved.doc, &ds.doc) && ds.interaction.is_none() {
                        let doc = crate::fonts::fitted(&saved.doc, &stand_ins);
                        // Text refit to a changed stand-in alone is no edit: no step of its own.
                        if stand_ins.is_empty() || *doc != *ds.doc {
                            changed.push((saved.uid, doc, saved.selection.clone(), saved.page));
                        }
                    }
                    ds.history.undo.truncate(saved.undo_len);
                }
            }
            if let Some(label) = label {
                for (uid, doc, selection, page) in changed {
                    self.record(uid, Some(label), doc, selection, page);
                }
            }
        }
        if at_root {
            // Tabs opened inside the group have no checkpoint to restore theirs from.
            for ds in &mut self.docs {
                ds.history.group_step = None;
            }
            // A rollback can also drop tabs opened inside the group, so check every panel's owner.
            if self.at_outermost() {
                self.plugins.prune_panels(&self.docs);
            }
            self.closed_in_group.clear();
            self.flush_pending_events();
        }
        // Stand-ins its commands changed go back with its documents when it failed; the outermost
        // one refits text in them once its step is recorded.
        crate::fonts::settle_stand_ins(self, stand_ins_mark, result.is_ok());
        crate::board::settle_sticker_recents(self, recents, result.is_ok());
        if let Some(payload) = panic {
            std::panic::resume_unwind(payload);
        }
        result
    }

    /// `own_step`: the group becomes an undo step of its own (it has a label), so its edits don't
    /// add to the step of a group around it.
    fn group_checkpoint(&mut self, own_step: bool) -> GroupCheckpoint {
        let docs = self
            .docs
            .iter()
            .map(|ds| GroupDocCheckpoint {
                uid: ds.uid,
                doc: ds.doc.clone(),
                selection: ds.selection.clone(),
                page: ds.page,
                undo_len: ds.history.undo.len(),
                undo: ds.history.undo.clone(),
                // An edit inside clears redo; a failed group has to bring it back.
                redo: ds.history.redo.clone(),
                limit: ds.history.limit,
                group_step: ds.history.group_step,
                image_edits: ds.image_edits.clone(),
            })
            .collect();
        let before = GroupCheckpoint {
            docs,
            active: self.active,
            journal_len: self.journal.len(),
            pending_events: self.pending_events.len(),
            ui_requests: self.ui_requests.len(),
            document_selection_revision: self.document_selection_revision,
            last_command: self.last_command.clone(),
            widget_timers: self.plugins.timers.clone(),
            read_only_files: self.plugins.panels.iter().map(|p| (p.serial, p.read_only_files.clone())).collect(),
            closed_tabs: self.closed_tabs.clone(),
            return_point: self.return_point.clone(),
            tab_groups: self.tab_groups.clone(),
            pending_groups: self.restore.pending_groups(),
        };
        // The steps inside are dropped again below, so they mustn't push the oldest ones out.
        for ds in &mut self.docs {
            ds.history.limit = usize::MAX;
            if own_step {
                ds.history.group_step = None;
            }
        }
        for ds in &before.docs {
            self.live_hold(ds.uid, true);
        }
        self.group_depth += 1;
        before
    }

    fn restore_group_checkpoint(&mut self, before: GroupCheckpoint, restore_last_command: bool) {
        // Tabs the group closed come back from the stash, and the group-start order returns.
        let mut current = std::mem::take(&mut self.docs);
        for saved in &before.docs {
            let tab = match current.iter().position(|d| d.uid == saved.uid) {
                Some(i) => Some(current.swap_remove(i)),
                None => self.closed_in_group.iter().position(|d| d.uid == saved.uid).map(|i| self.closed_in_group.swap_remove(i)),
            };
            self.docs.extend(tab);
        }
        for saved in before.docs {
            if let Some(ds) = self.docs.iter_mut().find(|ds| ds.uid == saved.uid) {
                ds.history.redo = saved.redo;
                ds.doc = saved.doc;
                ds.selection = saved.selection;
                ds.page = saved.page;
                ds.history.undo = saved.undo;
                ds.history.limit = saved.limit;
                ds.history.group_step = saved.group_step;
                ds.image_edits = saved.image_edits;
                cmd::image::forget_own_writes(ds);
            }
        }
        self.active = before.active;
        self.journal.truncate(before.journal_len);
        self.pending_events.truncate(before.pending_events);
        // UI requests are deferred group effects, just like collaboration events.
        self.ui_requests.truncate(before.ui_requests);
        self.document_selection_revision = before.document_selection_revision;
        self.closed_tabs = before.closed_tabs;
        self.return_point = before.return_point;
        self.tab_groups = before.tab_groups;
        self.restore.put_back_groups(before.pending_groups);
        if restore_last_command {
            self.last_command = before.last_command;
        }
        crate::widgets::restore_timers(self, before.widget_timers);
        // A panel the group opened (a plugin's panel opened again too) had seen none of its
        // history steps either.
        let mut saved = before.read_only_files;
        for panel in &mut self.plugins.panels {
            let at = saved.iter().position(|(serial, _)| *serial == panel.serial);
            panel.read_only_files = at.map(|at| saved.swap_remove(at).1).unwrap_or_default();
        }
    }
}

/// The step undo or redo of one page takes (see [`pick_for_page`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PagePick {
    /// The step at this index, oldest first.
    Step(usize),
    /// No step at all.
    Nothing,
    /// None belongs to the page; the file's next one is on this page.
    Elsewhere(NodeId),
    /// The page's step changed what a later step, on this page, changed again.
    After(NodeId),
}

/// Of `n` steps (oldest first), the newest that belongs to `page` (`owners(i)`: the pages step
/// `i` belongs to, `None` for every page), when each later step is `independent(i, j)` of it.
pub(crate) fn pick_for_page(
    n: usize,
    page: NodeId,
    owners: impl Fn(usize) -> Option<Vec<NodeId>>,
    independent: impl Fn(usize, usize) -> bool,
) -> PagePick {
    let first = |i: usize| owners(i).and_then(|o| o.first().copied());
    let Some(i) = (0..n).rev().find(|&i| owners(i).is_none_or(|o| o.contains(&page))) else {
        return n.checked_sub(1).and_then(first).map_or(PagePick::Nothing, PagePick::Elsewhere);
    };
    match (i + 1..n).rev().find(|&j| !independent(i, j)) {
        Some(j) => first(j).map_or(PagePick::Nothing, PagePick::After),
        None => PagePick::Step(i),
    }
}

/// The warnings in batch results `v`, in the order their steps ran: each result's own, those of the
/// results inside it (a frame's created children, exported files) and those of the batches in it.
/// `caught` holds the [`Session::caught_warnings`] entries those steps added, one for each failed
/// `command.batch` outcome in `v`, in the same order.
pub fn warnings_in<'a>(v: &'a Value, caught: &mut impl Iterator<Item = &'a Vec<String>>, out: &mut Vec<&'a str>) {
    match v {
        Value::Array(items) => items.iter().for_each(|item| warnings_in(item, caught, out)),
        Value::Object(o) if o.get("ok") == Some(&Value::Bool(false)) && o.get("command").and_then(Value::as_str) == Some("command.batch") => {
            out.extend(caught.next().into_iter().flatten().map(String::as_str));
        }
        Value::Object(o) => {
            out.extend(o.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str));
            o.iter().filter(|(k, _)| *k != "warnings").for_each(|(_, item)| warnings_in(item, caught, out));
        }
        _ => {}
    }
}

/// `doc` with the fonts of its text layers that `other` holds too in the same families, moved or
/// renamed or not, taken off those layers, so the two together count each text layer once per
/// family: a shared layer keeps only the families `other`'s copy doesn't use (the others are
/// blanked, so no font scan counts the layer for them). The styles they were set in stay as text
/// styles, which a font scan names with no layer, so each style's fallback is still listed. A layer
/// is the same one by its id and generation token (an id alone could be one reused after a
/// rollback); without a token, only when it is identical.
fn text_apart(doc: &Document, other: &Document) -> Document {
    use figcraft_doc::{NodeKind, Style, StyleKind, TextData};
    let family = |s: &figcraft_doc::TextStyle| s.font_family.trim().to_lowercase();
    let mut apart = doc.clone();
    let mut kept = Vec::new();
    for n in doc.nodes() {
        let Some(o) = other.node(n.id).filter(|o| *o == n || (!n.guid.is_zero() && o.guid == n.guid)) else { continue };
        let NodeKind::Text(ot) = &o.kind else { continue };
        // As a font scan names them: the layer's own style and its ranges' styles.
        let shared: std::collections::BTreeSet<String> =
            std::iter::once(&ot.style).chain(ot.spans().into_iter().map(|(_, _, style)| style)).map(family).collect();
        let Some(NodeKind::Text(t)) = apart.node_mut(n.id).map(|n| &mut n.kind) else { continue };
        let TextData { style, runs, .. } = &mut **t;
        for style in std::iter::once(style).chain(runs.iter_mut().map(|r| &mut r.style)) {
            if shared.contains(&family(style)) {
                kept.push(style.clone());
                style.font_family.clear();
            }
        }
    }
    let as_style = |style| Style {
        id: String::new(),
        name: String::new(),
        description: String::new(),
        kind: StyleKind::Text { style, paragraph: Default::default() },
        bound: Default::default(),
    };
    apart.styles.extend(kept.into_iter().map(as_style));
    apart
}

/// [`pick_for_page`] over a document's own undo or redo steps.
fn pick_local(steps: &[HistoryEntry], page: NodeId, doc: &Document) -> PagePick {
    pick_for_page(steps.len(), page, |i| steps[i].footprint.owners(doc), |i, j| steps[i].footprint.independent_of(&steps[j].footprint))
}

/// The page to show after undoing or redoing a step made on `step_page`: the file's history goes
/// to the step's page, the page's own history stays on `shown`; when that page is gone or became
/// a divider, the other one, else the first page that opens.
fn page_after_travel(doc: &Document, shown: NodeId, step_page: NodeId, page_only: bool) -> NodeId {
    let open = |p: &NodeId| doc.pages.contains(p) && !doc.is_divider(*p);
    let order = if page_only { [shown, step_page] } else { [step_page, shown] };
    order.into_iter().find(open).or_else(|| doc.first_open_page()).unwrap_or(shown)
}
