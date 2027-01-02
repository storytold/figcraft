use super::{
    Arc, CommandSpec, Document, ENDS_PREVIEW, EngineError, Node, NodeId, PREVIEW_READ_ONLY, Result, Session, Value, bad, board, branches, cmd,
    components, events, find_command, guard, library, normalize, params, textpreview,
};

/// A rolled-back import has no success response to carry the repair limit.
fn with_import_warning(id: &str, output: &Value, mut error: EngineError) -> EngineError {
    if id == "file.import"
        && let EngineError::Disabled(_, reason) = &mut error
        && let Some(note) = output
            .get("warnings")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .rev()
            .filter_map(Value::as_str)
            .find(|s| s.starts_with("component loops remain: only the first ") || s.starts_with("component loop check stopped after "))
    {
        reason.push_str(". ");
        reason.push_str(note);
    }
    error
}

#[cfg(test)]
#[test]
fn import_failure_includes_the_repair_limit() {
    let note = "component loops remain: only the first 30 were broken";
    let out = serde_json::json!({"warnings": ["another repair", note]});
    for (cmd, expected) in [("file.import", true), ("edit.paste", false)] {
        let e = with_import_warning(cmd, &out, EngineError::Disabled(cmd.to_string(), "cycle".into()));
        assert!(matches!(e, EngineError::Disabled(_, reason) if reason.starts_with("cycle") && reason.contains(note) == expected));
    }
}

/// Repeat retains the copied design buffer and source identity. Never retain signed image
/// locations from clipboard metadata, including in a recorded batch of commands.
fn remove_clipboard_urls(id: &str, saved: &mut Value) {
    if id == "edit.pasteDesignLayers" {
        if let Some(html) = saved.as_object_mut().and_then(|o| o.remove("html"))
            && let Some(html) = html.as_str()
            && let Some((_, tail)) = html.split_once(cmd::edit::CLIP_OPEN)
            && let Some((data, _)) = tail.split_once(cmd::edit::CLIP_CLOSE)
        {
            saved["data"] = Value::String(data.to_owned());
            if let Some(key) = cmd::edit::design_clipboard_file(html) {
                saved["fileKey"] = Value::String(key);
            }
        }
    } else if id == "command.batch"
        && let Some(steps) = saved.get_mut("commands").and_then(Value::as_array_mut)
    {
        for step in steps {
            if let Some(id) = step.get("command").and_then(Value::as_str).map(str::to_owned)
                && let Some(p) = step.get_mut("params")
            {
                remove_clipboard_urls(&id, p);
            }
        }
    }
}

/// Whether a command, or a batch wrapping one, passes a file as Base64 `data`: an import, or a
/// capture to compare with the design.
fn command_carries_import_bytes(id: &str, params: &Value) -> bool {
    match id {
        "edit.pasteDesignLayers" | "edit.pasteCss" | "image.applySourceRenditions" => true,
        "image.matchSourceRenditions" => params::get(params, "data").is_some(),
        "file.import" if params.get("files").is_some() => {
            params["files"].as_array().is_some_and(|files| files.iter().any(|f| params::get(f, "data").is_some()))
        }
        "file.import" | "image.replace" | "inspect.compare" => params::get(params, "data").is_some(),
        "command.batch" => params.get("commands").and_then(Value::as_array).is_some_and(|commands| {
            commands.iter().any(|c| {
                c.get("command").and_then(Value::as_str).zip(c.get("params")).is_some_and(|(id, params)| command_carries_import_bytes(id, params))
            })
        }),
        _ => false,
    }
}

/// The layers `check_finite_geometry` looks at: only those the command added or changed. The diff
/// skips what the two versions share, so the check costs about the size of the edit, not of the
/// document (#1672).
pub(crate) fn finite_check_candidates(doc: &Document, before: &Document) -> Vec<NodeId> {
    doc.changed_ids(before, usize::MAX).unwrap_or_default()
}

/// Why an edit from `before` to `doc` loses repeat copies without a word, if it does: it leaves a
/// repeat it touches past `MAX_REPEAT_LOAD` copies with the repeats around it (one capped before
/// stays as it was), or puts a copy beyond the number range. Commands ([`Session::execute`]) and
/// canvas drops refuse such an edit.
pub(crate) fn repeat_refusal(doc: &Document, before: &Document) -> Option<String> {
    let candidates = finite_check_candidates(doc, before);
    let repeated =
        |d: &Document, i: NodeId| std::iter::successors(d.node(i), |n| n.parent.and_then(|p| d.node(p))).any(|n| n.repeat_shown().is_some());
    let capped = |d: &Document, i: NodeId| d.node(i).is_some_and(|n| n.repeat_shown().is_some() && d.shown_repeat(n).is_none());
    // Only a layer under (or with) a repeat, before or after the edit, can change what a repeat in
    // its subtree draws (clearing an outer repeat frees the inner ones).
    let newly = candidates
        .iter()
        .filter(|i| repeated(doc, **i) || repeated(before, **i))
        .flat_map(|i| doc.subtree(*i))
        .find(|i| capped(doc, *i) && !capped(before, *i));
    if newly.is_some() {
        return Some(format!("repeat: repeats inside repeats draw at most {} copies together", figcraft_doc::MAX_REPEAT_LOAD));
    }
    // A finite gap or size can still put a later copy beyond the number range (its place is the
    // gap times its index, and a copy inside a copy multiplies both): refuse a repeat, or a box,
    // that would, as for a layer's own place. Checked on the boxes as normalising left them, from
    // the outermost repeat around the edit down through every layer inside it, and from the
    // repeats inside a layer the edit moved (its layers move on the page with it). Each outermost
    // repeat is checked once per version, however many of its layers the edit changed.
    let mut checked: std::collections::HashMap<(bool, NodeId), bool> = std::collections::HashMap::new();
    let mut overflows = |after: bool, g: NodeId| {
        let d = if after { doc } else { before };
        let outermost = std::iter::successors(d.node(g), |n| n.parent.and_then(|p| d.node(p))).filter(|n| n.repeat_shown().is_some()).last();
        outermost.is_some_and(|n| *checked.entry((after, n.id)).or_insert_with(|| copies_overflow(d, n.id)))
    };
    let moved = candidates.iter().filter(|i| match (doc.node(**i), before.node(**i)) {
        (Some(n), Some(b)) => n.transform != b.transform || n.parent != b.parent,
        _ => false,
    });
    let mut seen = std::collections::HashSet::new();
    let mut below = Vec::new();
    for m in moved {
        // A layer inside another moved one was walked with it.
        if doc.ancestors(*m).iter().any(|a| seen.contains(a)) || !seen.insert(*m) {
            continue;
        }
        below.extend(doc.subtree(*m).into_iter().filter(|i| doc.node(*i).is_some_and(|n| n.repeat_shown().is_some())));
    }
    let groups = candidates.iter().flat_map(|i| [Some(*i), doc.node(*i).and_then(|n| n.parent)]).flatten().chain(below);
    for g in groups.filter_map(|g| doc.node(g)) {
        if overflows(true, g.id) && !overflows(false, g.id) {
            return Some(format!("repeat: the copies of \"{}\" would reach beyond the number range", g.name));
        }
    }
    None
}

/// Whether a copy of a layer in `top` lands beyond the number range: in `top`'s own space, where
/// the renderer measures the copies' bounds, or on the page, where it draws them.
fn copies_overflow(d: &Document, top: NodeId) -> bool {
    copies_overflow_from(d, top, figcraft_geom::Affine::IDENTITY) || copies_overflow_from(d, top, d.world_transform(top))
}

/// [`copies_overflow`] from `top` placed by `start`: each layer placed through each drawn repeat
/// (copies of copies multiplying) and the layers further in. The copies drawn together stay under
/// `MAX_REPEAT_LOAD`. Walked with a stack of its own, one layer and copy at a time, so neither the
/// depth nor the number of layers side by side times their copies piles up.
fn copies_overflow_from(d: &Document, top: NodeId, start: figcraft_geom::Affine) -> bool {
    let finite = |t: &figcraft_geom::Affine| t.as_coeffs().iter().all(|c| c.is_finite());
    // Where a layer's copies are, or `None` past the range.
    let placed = |n: &figcraft_doc::Node, at: figcraft_geom::Affine| -> Option<Vec<figcraft_geom::Affine>> {
        let placed: Vec<figcraft_geom::Affine> = match d.shown_repeat(n) {
            Some(r) => r.copies(n.width, n.height).map(|t| at * t).collect(),
            None => vec![at],
        };
        placed.iter().all(finite).then_some(placed)
    };
    let Some(top) = d.node(top) else { return false };
    let Some(first) = placed(top, start) else { return true };
    // Each layer on the way down: its copies' places and the next of its layers and copies to visit.
    let mut stack = vec![(top, first, 0, 0)];
    while let Some((n, copies, child, copy)) = stack.last_mut() {
        let Some(c) = n.children.get(*child).and_then(|c| d.node(*c)) else {
            if *child >= n.children.len() {
                stack.pop();
            } else {
                *child += 1;
            }
            continue;
        };
        let Some(p) = copies.get(*copy) else {
            stack.pop();
            continue;
        };
        let inner = *p * c.transform;
        *copy += 1;
        if *copy == copies.len() {
            (*child, *copy) = (*child + 1, 0);
        }
        if !finite(&inner) {
            return true;
        }
        if !c.children.is_empty() {
            let Some(next) = placed(c, inner) else { return true };
            stack.push((c, next, 0, 0));
        }
    }
    false
}

/// Why a repeat edit is refused in a live session whose server is older than repeats.
const LIVE_NO_REPEATS: &str = "this file's server is older than repeats and couldn't keep them: update the server to repeat groups in this file";

/// Commands that put back a document the file had (or run steps checked on their own), which the
/// repeat checks don't refuse: a refusal would roll the document back, but not the history or
/// version state they moved.
const REINSTATES: &[&str] = &["edit.undo", "edit.redo", "command.batch", "version.preview", "version.exitPreview", "version.restore"];

/// Whether command `id` (`history`: it edits the document) keeps a waiting vector edit click's
/// point first (`Session::settle_click`): an edit, a file command, a version command (a preview
/// shows another document and drops the open edit) or a change of edit mode. Queries and view
/// changes leave the click waiting, so a double-click there can still select the island. An
/// automatic checkpoint waits for the click instead (`version.autosave` defers itself).
fn settles_click(history: bool, id: &str) -> bool {
    const QUERIES: &[&str] = &["vector.edit.state", "vector.edit.bounds", "version.list", "version.compare", "version.autosave"];
    !QUERIES.contains(&id) && (history || ["file.", "version.", "vector.edit."].iter().any(|p| id.starts_with(p)))
}

/// `path` with its links resolved while it still leads to the file the document was read from or
/// saved to (`on_disk`, by file identity), else `None`: such an event reaches no confined agent, as
/// a link changed since the load could point the path into a folder the document didn't come from.
fn located(path: &str, on_disk: Option<&crate::library::Stamp>) -> Option<std::path::PathBuf> {
    let resolved = crate::file_access::resolved(path).ok()?;
    let now = crate::library::stat(resolved.to_str()?).ok()?;
    (now.identity.is_some() && now.identity == on_disk?.identity).then_some(resolved)
}

impl Session {
    /// Append a live event with the active document's identity (nothing without one). Inside a
    /// [`Session::grouped`] call the event is buffered and committed only when the group succeeds.
    fn record_event(&mut self, kind: &str, data: Value) {
        let (document, path, located) = match self.ds() {
            Ok(d) => (d.doc.name.clone(), d.path.clone(), d.path.as_deref().and_then(|p| located(p, d.on_disk.as_ref()))),
            Err(_) => (String::new(), None, None),
        };
        if self.group_depth > 0 {
            self.pending_events.push((kind.to_string(), document, path, located, data));
        } else {
            self.events.push_located(kind, &document, path.as_deref(), located, data);
        }
    }

    /// Restore the batch context an inner command had at entry when it panicked.
    pub(crate) fn restore_after_internal_error(&mut self, group_depth: usize, pending_events: usize) {
        self.group_depth = group_depth;
        self.pending_events.truncate(pending_events);
    }

    /// Commit events buffered by a successful group.
    pub(super) fn flush_pending_events(&mut self) {
        let pending = std::mem::take(&mut self.pending_events);
        for (kind, document, path, located, data) in pending {
            self.events.push_located(&kind, &document, path.as_deref(), located, data);
        }
    }

    /// [`Session::execute`] for an AI agent named `agent` (the client's name; empty when it gave
    /// none), or for the user (`None`): the comments it makes are signed with the agent's name and
    /// marked as an agent's, and the app shows where it works ([`Session::agent_presence_at`]).
    pub fn execute_as(&mut self, agent: Option<&str>, id: &str, params: &Value) -> Result<Value> {
        // A view moved, or an agent gone, since the last command ends following it.
        self.agent_follow_check(web_time::Instant::now());
        let was = std::mem::replace(&mut self.agent, agent.map(cmd::comment::agent_author));
        let before = agent.and_then(|_| self.agent_before());
        let r = self.execute(id, params);
        if agent.is_some() {
            self.note_agent(before);
        }
        self.agent = was;
        r
    }

    /// Run a command by id. Mutations become one undo step; a failure or panic leaves the document
    /// as it was.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value> {
        let mark = crate::fonts::stand_ins_mark(self);
        let recents = board::sticker_recents_mark(self);
        let file = self.docs.get(self.active).map(|d| d.uid);
        if self.at_outermost() {
            self.plugins.pruned.clear();
        }
        // Set by the command if its result reports plugin panels.
        self.plugins.reported = None;
        self.exec_depth += 1;
        let mut result = self.execute_one(id, params);
        self.exec_depth -= 1;
        crate::fonts::settle_stand_ins(self, mark, result.is_ok());
        board::settle_sticker_recents(self, recents, result.is_ok());
        if self.at_outermost() {
            self.plugins.prune_panels(&self.docs);
            // A callback whose widget is gone (it deleted it) reports its panel closed. Inside a
            // caller's own group, the caller settles the results ([`Session::batch_results`]).
            if let (Ok(out), Some(reported)) = (result.as_mut(), self.plugins.reported.take()) {
                crate::plugins::settle_reported(out, &reported, &self.plugins.pruned);
            }
            // Leaving a tab yourself (a panel's button too) ends what a change callback's own
            // switch to it hid.
            let now = self.docs.get(self.active).map(|d| d.uid);
            let automatic = id == "plugin.event" && params["changes"] == true;
            if let Some(left) = file.filter(|_| !automatic && now != file) {
                self.plugins.expire_switches(left);
            }
        }
        if id == "plugin.event"
            && params["changes"] == true
            && let Some(plugin) = params["id"].as_str()
        {
            crate::plugins::settle_panel_event(self, plugin);
        } else if matches!(id, "edit.undo" | "edit.redo") && result.as_ref().is_ok_and(|v| v["undone"] == true || v["redone"] == true) {
            crate::plugins::settle_panel_history(self);
        }
        result
    }

    /// No command or group is running around the one that just ended: session settings that
    /// commands change settle now ([`crate::fonts::settle_stand_ins`]).
    pub(crate) fn at_outermost(&self) -> bool {
        self.exec_depth == 0 && self.group_depth == 0
    }

    fn execute_one(&mut self, id: &str, params: &Value) -> Result<Value> {
        let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
        crate::cmd::refuse_unknown_params(id, params)?;
        crate::params::refuse_guessed_refs(id, params)?;
        // Polling for panel changes must not commit a gesture or dismiss a temporary preview.
        if id == "plugin.event" && params["changes"] == true && self.ds().is_ok_and(crate::plugins::defer_panel_events) {
            return Ok(Value::Null);
        }
        // A disk refresh manages its own saved baselines and skips busy/live documents. Running
        // edit bookkeeping here would end previews, normalise replacements and mark them dirty.
        if id == "file.refresh" {
            return guard::run(id, || (spec.run)(self, params));
        }
        if settles_click(spec.history, id) {
            self.settle_click()?;
        }
        // An edit of another's during a settling gesture is made on the document as the gesture
        // found it and kept as an undo step of its own; the gesture starts again after it. (A
        // group such as `command.batch` does the same as it begins: [`Session::grouped`].)
        let aside = if spec.history && self.exec_depth == 1 { self.set_gesture_aside() } else { None };
        let result = self.execute_edit(spec, id, params);
        self.resume_gesture(aside);
        result
    }

    fn execute_edit(&mut self, spec: &CommandSpec, id: &str, params: &Value) -> Result<Value> {
        board::refuse_on_board(self, id)?;
        // Revert replaces the document's uid: refuse before ending previews or syncing branches.
        if id == "file.revert" && self.live().doc_uid.is_some() {
            return Err(EngineError::Disabled(id.into(), "leave the live session before reverting to the saved file".into()));
        }
        branches::sync(self);
        self.apply_view_prefs();
        if textpreview::COMMANDS.contains(&id) {
            // A live preview is no edit: no undo step, normalisation or rollback here.
            let r = guard::run(id, || (spec.run)(self, params));
            if r.is_err() {
                textpreview::end(self);
            }
            return r;
        }
        // Every other command acts on the document itself, not on a live text preview.
        textpreview::end(self);
        if ENDS_PREVIEW.contains(&id)
            && (!matches!(id, "file.save" | "file.saveAs") || cmd::file::save_ends_preview(self, id, params))
            && let Ok(ds) = self.ds_mut()
        {
            ds.end_preview();
        }
        let before = self.ds().ok().map(|d| (d.doc.clone(), d.selection.clone(), d.page, d.uid));
        // Cut and copy write the clipboard before a later check can refuse the command.
        let clipboard_before = self.clipboard.clone();
        // A failed command must not count a document selection made by a nested batch.
        let selection_revision_before = self.document_selection_revision;
        // An inner command of a batch can panic while the outer group is still open; remember the
        // context so the panic does not clear the group's buffered events.
        let group_depth_before = self.group_depth;
        let pending_events_before = self.pending_events.len();
        let result = guard::run(id, || (spec.run)(self, params))
            // Before the checks, so the variants the edit reached are checked too.
            .and_then(|v| {
                guard::run(id, || {
                    self.mirror_variant_edits(spec, params, &v, &before)?;
                    Ok(v)
                })
            })
            .and_then(|v| {
                self.check_instance_structure(id, &before).map_err(|e| with_import_warning(id, &v, e))?;
                Ok(v)
            })
            .and_then(|v| self.check_preview(id, &before).map(|()| v))
            .and_then(|v| self.check_live_access(id, &before).map(|()| v))
            .and_then(|v| self.check_finite_geometry(id, &before).map(|()| v))
            // Normalising is part of the command: a panic in it rolls the edit back too (#1085).
            .and_then(|mut v| {
                guard::run(id, || {
                    self.normalize_edit(spec, &before, &mut v);
                    Ok(v)
                })
            })
            // After normalising, which refits boxes and carries main components to their instances.
            .and_then(|v| self.check_repeats(id, &before).map(|()| v));
        match &result {
            Ok(_) => {
                let tab_before = before.as_ref().map(|b| b.3);
                self.after_command(spec, before);
                self.apply_view_prefs();
                // A deleted widget or a closed file takes its timers with it.
                crate::widgets::prune_timers(self);
                // A command that selected something else or went elsewhere ends the way back.
                self.drop_stale_return_point(tab_before);
                // A save brought in from another app (`image.syncEdits`) is no command of the user's to repeat.
                if spec.history && id != "edit.repeat" && id != "image.syncEdits" {
                    let mut saved = params.clone();
                    remove_clipboard_urls(id, &mut saved);
                    self.last_command = Some((id.to_string(), saved));
                }
                // Imported bytes already live in the document, and a capture is only read: a
                // Base64 copy in the log would stay for the whole session.
                if !command_carries_import_bytes(id, params) {
                    self.journal.push((id.to_string(), params.clone()));
                    if self.journal.len() > 5000 {
                        self.journal.drain(..1000);
                    }
                }
            }
            Err(_) => {
                // Roll back any partial edit — also during an interaction, where `before` is the
                // interaction's last valid preview: restore it and leave the gesture itself (its
                // own snapshot) alone.
                if let Some((doc, sel, page, uid)) = before
                    && let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid)
                {
                    ds.doc = doc;
                    ds.selection = sel;
                    ds.page = page;
                }
                self.clipboard = clipboard_before;
                self.document_selection_revision = selection_revision_before;
            }
        }
        self.after_comment_command(id, params, &result, group_depth_before, pending_events_before);
        result
    }

    /// Record the live event a successful mutating `comment.*` command makes. A panic caught by the
    /// guard can leave a group's event buffer open: restore the depth and buffer it had when the
    /// command started (`group_depth`, `pending_events`), not the whole session's.
    fn after_comment_command(&mut self, id: &str, params: &Value, result: &Result<Value>, group_depth: usize, pending_events: usize) {
        match result {
            Ok(v) => {
                if let Some(kind) = events::comment_event_kind(id) {
                    let comment_id = v.get("id").and_then(Value::as_u64).or_else(|| params.get("id").and_then(params::id_of).map(|n| n.0));
                    self.record_event(
                        kind,
                        serde_json::json!({"command": id, "commentId": comment_id, "reply": v.get("reply").cloned().unwrap_or(Value::Null)}),
                    );
                }
            }
            Err(EngineError::Internal { .. }) => self.restore_after_internal_error(group_depth, pending_events),
            Err(_) => {}
        }
    }

    /// The checks a command's edit of the active file goes through, for an edit a command makes in
    /// an undo group of its own: run inside the group, a refusal rolls the group back before it
    /// records anything. `before` is the file before the edit.
    pub(crate) fn check_grouped_edit(&self, id: &str, before: Arc<Document>) -> Result<()> {
        let ds = self.ds()?;
        let before = Some((before, ds.selection.clone(), ds.page, ds.uid));
        self.check_instance_structure(id, &before)
            .and_then(|()| self.check_preview(id, &before))
            .and_then(|()| self.check_live_access(id, &before))
            .and_then(|()| self.check_finite_geometry(id, &before))
    }

    /// A version shown in place of the document is read-only: refuse an edit (it is rolled back).
    fn check_preview(&self, id: &str, before: &Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>) -> Result<()> {
        let Some((bdoc, _, _, uid)) = before else { return Ok(()) };
        let Some(ds) = self.docs.iter().find(|d| d.uid == *uid) else { return Ok(()) };
        if ds.preview.is_none() || Arc::ptr_eq(&ds.doc, bdoc) || id == "version.preview" {
            return Ok(());
        }
        Err(EngineError::Disabled(id.to_string(), PREVIEW_READ_ONLY.into()))
    }

    /// A layer's position and size stay finite: infinity and NaN are written as `null`, so a file
    /// holding them saves but can't be reopened. Refuse such an edit (it is rolled back).
    fn check_finite_geometry(&self, id: &str, before: &Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>) -> Result<()> {
        let Some((bdoc, _, _, uid)) = before else { return Ok(()) };
        let Some(ds) = self.docs.iter().find(|d| d.uid == *uid) else { return Ok(()) };
        if Arc::ptr_eq(&ds.doc, bdoc) {
            return Ok(());
        }
        let broken = |n: &Node| !(n.transform.as_coeffs().iter().all(|c| c.is_finite()) && n.width.is_finite() && n.height.is_finite());
        let untouched = |n: &Node| bdoc.node_arc(n.id).zip(ds.doc.node_arc(n.id)).is_some_and(|(a, b)| Arc::ptr_eq(a, b));
        match finite_check_candidates(&ds.doc, bdoc).iter().filter_map(|i| ds.doc.node(*i)).find(|n| broken(n) && !untouched(n)) {
            Some(n) => Err(bad(id, format!("\"{}\" would get a position or size beyond the number range", n.name))),
            None => Ok(()),
        }
    }

    /// Repeats inside repeats draw at most `MAX_REPEAT_LOAD` copies together: refuse an edit (a new
    /// repeat, a move into a repeated group, …) that would leave a repeat it touches past that, so
    /// no copy goes missing without a word. One capped before stays as it was.
    fn check_repeats(&self, id: &str, before: &Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>) -> Result<()> {
        let Some((bdoc, _, _, uid)) = before else { return Ok(()) };
        let Some(ds) = self.docs.iter().find(|d| d.uid == *uid) else { return Ok(()) };
        let effective = match (&self.last_command, id) {
            (Some((last, _)), "edit.repeat") => last.as_str(),
            _ => id,
        };
        // Undo, Redo and the versions bring back a state the document had (and move the history or
        // the preview, which a refusal would not put back). A batch's steps were each checked as
        // they ran, so the batch adds nothing of its own to check.
        if Arc::ptr_eq(&ds.doc, bdoc) || REINSTATES.contains(&effective) {
            return Ok(());
        }
        // A server older than repeats couldn't decode one, so the edit would never reach the
        // others (or the server's copy of the file): refuse it rather than show what isn't shared.
        // A branch tab syncs through its main document's session.
        let session_uid = ds.branch_of.as_ref().map_or(*uid, |(main, _)| *main);
        if self.live_drops_repeats(session_uid) && ds.doc.nodes().any(|n| n.repeat.is_some() && bdoc.get(n.id).map_or(true, |b| b.repeat != n.repeat))
        {
            return Err(EngineError::Disabled(id.to_string(), LIVE_NO_REPEATS.into()));
        }
        if effective == "object.applyRepeat" {
            cmd::structure::repeat::check_cells(id, bdoc, &ds.doc)?;
        }
        match repeat_refusal(&ds.doc, bdoc) {
            Some(why) => Err(bad(id, why)),
            None => Ok(()),
        }
    }

    /// A live session's document you may only view (or that is on its way to a server) is
    /// read-only: refuse an edit (it is rolled back). With a comment link, one that changes only
    /// comment threads goes through.
    fn check_live_access(&self, id: &str, before: &Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>) -> Result<()> {
        let Some((bdoc, _, _, uid)) = before else { return Ok(()) };
        let Some(ds) = self.docs.iter().find(|d| d.uid == *uid) else { return Ok(()) };
        match self.live_read_only(*uid) {
            Some(why) if !Arc::ptr_eq(&ds.doc, bdoc) && !self.live_comment_edit(*uid, &ds.doc) => {
                Err(EngineError::Disabled(id.to_string(), why.into()))
            }
            _ => Ok(()),
        }
    }

    /// Instances can't gain, lose or reorder layers, nor move, resize or re-constrain the layers in
    /// them, slots take only the content their settings allow, library copies are read-only and
    /// components can't contain their own instances: refuse
    /// such an edit (it is rolled back).
    pub(crate) fn check_instance_structure(&self, id: &str, before: &Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>) -> Result<()> {
        let Some((bdoc, _, _, uid)) = before else { return Ok(()) };
        let Some(ds) = self.docs.iter().find(|d| d.uid == *uid) else { return Ok(()) };
        if Arc::ptr_eq(&ds.doc, bdoc) {
            return Ok(());
        }
        // "Repeat" runs the repeated command.
        let effective = match (&self.last_command, id) {
            (Some((last, _)), "edit.repeat") => last.as_str(),
            _ => id,
        };
        library::check_read_only(effective, bdoc, &ds.doc)
            .and_then(|()| components::check_structure_edit(bdoc, &ds.doc))
            .and_then(|()| components::check_override_edit(bdoc, &ds.doc))
            .and_then(|()| components::check_slot_edit(bdoc, &ds.doc))
            .and_then(|()| components::check_component_cycles(bdoc, &ds.doc))
            .map_err(|m| EngineError::Disabled(id.to_string(), m))
    }

    /// With "Edit matching layers in all variants" on in the file the command edited, carry its
    /// edits inside variants to the set's other variants ([`components::mirror_variant_edits`]), in
    /// the same undo step. Undoable edits only: file, version, branch, live-session and library
    /// commands put back or bring in documents rather than edit layers; applying a library's style
    /// or variable to layers is an edit of them.
    fn mirror_variant_edits(
        &mut self,
        spec: &CommandSpec,
        params: &Value,
        result: &Value,
        before: &Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>,
    ) -> Result<()> {
        const NOT_EDITS: &[&str] = &["file.", "version.", "branch.", "collab.", "library."];
        const LIBRARY_EDITS: &[&str] = &["library.applyStyle", "library.bindVariable"];
        let Some((bdoc, _, _, uid)) = before else { return Ok(()) };
        // "Repeat" runs the repeated command with its parameters.
        let (id, params) = match &self.last_command {
            Some((last, p)) if spec.id == "edit.repeat" => (last.clone(), p.clone()),
            _ => (spec.id.to_string(), params.clone()),
        };
        let id = id.as_str();
        if !spec.history || (NOT_EDITS.iter().any(|p| id.starts_with(p)) && !LIBRARY_EDITS.contains(&id)) {
            return Ok(());
        }
        // Scaling carries its own edit over, as it has to know how all the variants' patterns grow.
        if id == "transform.scale" {
            return Ok(());
        }
        let Some(ds) = self.docs.iter().find(|d| d.uid == *uid) else { return Ok(()) };
        if !ds.view.variant_multi_edit || Arc::ptr_eq(&ds.doc, bdoc) {
            return Ok(());
        }
        // Path commands and vector edit mode edit points: a vector's box follows from them.
        let paths = ds.vector_edit.is_some() || id.starts_with("vector.");
        // `node.set` edits the layers it names, with its properties under `props` or flat beside
        // the ids; other commands' `props` make new layers.
        let props = match params.get("props") {
            Some(Value::Object(m)) if id == "node.set" => Some(m),
            _ if id == "node.set" => params.as_object(),
            _ => None,
        };
        // Arguments are read as the commands read them (`params::string`, `node.set`'s style values).
        let field_param = if matches!(id, "variable.bind" | "library.bindVariable") { params::string(&params, "field") } else { None };
        let bind = field_param.as_deref();
        // A style applied (by id or name); the library's is the copy the command brought in.
        let applied_style = match id {
            "style.apply" => params::string(&params, "style"),
            "library.applyStyle" => params::string(result, "style"),
            _ => None,
        }
        .and_then(|s| ds.doc.style(&s))
        .and_then(|st| {
            let field = match &st.kind {
                figcraft_doc::StyleKind::Paint { .. } if params::string(&params, "target").as_deref() == Some("stroke") => "strokeStyle",
                figcraft_doc::StyleKind::Paint { .. } => "fillStyle",
                figcraft_doc::StyleKind::Effect { .. } => "effectStyle",
                figcraft_doc::StyleKind::Grid { .. } => "gridStyle",
                figcraft_doc::StyleKind::Text { .. } => "textStyle",
                _ => return None,
            };
            Some((field, st.id.clone()))
        });
        let applied = applied_style.is_some();
        // The style fields `node.set` links (or unlinks) in the property editor's order.
        const STYLE_FIELDS: [&str; 5] = ["fillStyle", "strokeStyle", "effectStyle", "gridStyle", "textStyle"];
        let owned: Vec<(&str, Option<String>)> = match (&applied_style, props) {
            (Some((f, s)), _) => vec![(*f, Some(s.clone()))],
            (None, Some(p)) => {
                p.iter().filter(|(k, _)| STYLE_FIELDS.contains(&k.as_str())).map(|(k, v)| (k.as_str(), cmd::props::string_val(v))).collect()
            }
            _ => Vec::new(),
        };
        let links: Vec<(&str, Option<&str>)> = owned.iter().map(|(f, s)| (*f, s.as_deref())).collect();
        let targets = match applied_style.as_ref().map(|(f, _)| *f) {
            // A text style goes on the chars the command styled. Styling chars is no edit of the
            // layer: it stays in its variant, whatever it did to the layer's paragraphs.
            Some("textStyle") => {
                let targets = crate::cmd::styles::text_targets(id, self, &params, bdoc).unwrap_or_default();
                if targets.iter().any(|(_, range)| range.is_some()) {
                    return Ok(());
                }
                targets.into_iter().map(|(i, _)| i).filter(|i| ds.doc.node(*i).is_some_and(|n| n.kind.text().is_some())).collect()
            }
            _ if bind.is_some() || !links.is_empty() || props.is_some() => super::params::req_targets(id, self, &params).unwrap_or_default(),
            _ => Vec::new(),
        };
        // Styling a text's chars or paragraphs: a range given, the selected chars of the text being
        // edited (even all of them), or, while editing, the paragraphs a list, direction or wrap
        // command acts on.
        const RANGE_COMMANDS: &[&str] = &["text.style", "style.apply", "style.detach"];
        const PARAGRAPH_COMMANDS: &[&str] = &[
            "text.bulletList",
            "text.numberList",
            "text.listStyle",
            "text.listIndent",
            "text.listOutdent",
            "text.wrapStyle",
            "text.direction",
            "text.directionAuto",
            "text.directionLtr",
            "text.directionRtl",
        ];
        let has_range = |m: &serde_json::Map<String, Value>| m.contains_key("start") || m.contains_key("end");
        let ranged = (RANGE_COMMANDS.contains(&id) && params.as_object().is_some_and(has_range))
            || props.is_some_and(has_range)
            || crate::textedit::selected_range(self).is_some_and(|(_, a, b)| a < b || PARAGRAPH_COMMANDS.contains(&id));
        // Typing through the text editing commands goes over as typing on the canvas does: only the
        // typed text, of the text being edited. One that ended the editing went over as it ended.
        let text = match id.starts_with("text.edit.") {
            true => match crate::textedit::selected_range(self) {
                Some((t, _, _)) => Some(t),
                None => return Ok(()),
            },
            false => None,
        };
        let edit = components::VariantEdit { text, paths, props, bind, styles: &links, applied, targets: &targets, ranged };
        let mirror = |s: &mut Session| {
            if let Some(ds) = s.docs.iter_mut().find(|d| d.uid == *uid) {
                components::mirror_variant_edits(ds.doc_mut(), bdoc, edit);
            }
            Ok(())
        };
        // The library styles and variables the other variants take (or, unbinding, let go of)
        // count there too, as the command counts them.
        let detach = id == "variable.bind" && params::string(&params, "variable").is_none();
        if bind.is_some() || applied { library::counting_links(self, detach, mirror) } else { mirror(self) }
    }

    /// Normalise what a command changed in the document it ran on (text boxes, groups, instances,
    /// auto layout…).
    fn normalize_edit(&mut self, spec: &CommandSpec, before: &Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>, result: &mut Value) {
        let Some((bdoc, _, _, uid)) = before else { return };
        let effective = match (&self.last_command, spec.id) {
            (Some((last, _)), "edit.repeat") => last.as_str(),
            _ => spec.id,
        };
        let deletes = effective == "edit.delete";
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == *uid) else { return };
        // Saving may adopt the chosen filename as the document title, and version/history
        // reinstatements (plus `command.batch`, whose steps were already normalised) put back an
        // already-normalised document; normalising again would diff the restored state against the
        // replaced document or detach a saved baseline.
        if !Arc::ptr_eq(&ds.doc, bdoc) && !REINSTATES.contains(&effective) && !matches!(effective, "file.save" | "file.saveAs") {
            normalize(ds.doc_mut(), bdoc);
            if deletes {
                cmd::edit::report_orphaned_instances(result, bdoc, &ds.doc);
            }
        }
    }

    /// Bookkeeping after a successful command (normalised already): push undo, bump revision.
    fn after_command(&mut self, spec: &CommandSpec, before: Option<(Arc<Document>, Vec<NodeId>, NodeId, u64)>) {
        // A tape drag in a document this command took away from the screen ends there.
        self.tape_follow_document();
        // Count executed commands, including nested ones; scanning input JSON cannot account for failures.
        if Self::command_shows_document(spec.id) {
            self.document_selection_revision = self.document_selection_revision.wrapping_add(1);
        }
        let Some((bdoc, bsel, bpage, uid)) = before else {
            if let Ok(ds) = self.ds_mut() {
                ds.revision += 1;
            }
            return;
        };
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) else { return };
        if !Arc::ptr_eq(&ds.doc, &bdoc) || ds.page != bpage {
            ds.note_source_change();
        }
        ds.clean_selection();
        // A command that left the text being edited (deleted it, went to another page): the typing
        // is a step of its own before this one. A group ends it once, at its end.
        let ended = if self.group_depth == 0 { self.end_left_text_session(uid, &bdoc, bpage) } else { None };
        let bdoc = ended.unwrap_or(bdoc);
        // An agent's edit while the text goes on being typed is a step of its own beside it.
        let beside = spec.history && self.agent.is_some() && self.exec_depth == 1 && self.group_depth == 0 && !spec.id.starts_with("text.edit.");
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) else { return };
        let edit = !Arc::ptr_eq(&ds.doc, &bdoc) && ds.interaction.is_none();
        ds.revision += 1;
        // Some commands assign layers directly instead of calling set_selection.
        if ds.selection != bsel {
            ds.note_layer_selection_change();
            self.tool.table_pick = Default::default();
        }
        if edit {
            self.record(uid, spec.history.then_some(spec.label), bdoc, bsel, bpage);
        } else if beside {
            self.record_beside_typing(uid, Some(spec.label), &bdoc, bpage);
        }
    }

    /// Record an edit of document `uid` (it was `before`, shown with `selection` on `page`) as one
    /// undo step called `label` (`None`: not undoable). On a live session's document the edit is
    /// synced and the step is the user's own ([`live`]); otherwise it is a snapshot of `before`.
    pub(crate) fn record(&mut self, uid: u64, label: Option<&str>, before: Arc<Document>, selection: Vec<NodeId>, page: NodeId) {
        if self.live_doc(uid) {
            self.live_edit(uid, label);
            if label.is_some() {
                self.live_note_step_page(uid, page);
            }
            return;
        }
        let grouped = self.group_depth > 0;
        if let (Some(label), Some(ds)) = (label, self.docs.iter_mut().find(|d| d.uid == uid)) {
            // A group becomes one step at its end: its edits add to the step it already pushed,
            // so a long batch keeps one snapshot, not one per edit (#1099).
            if grouped && ds.history.group_step == Some(ds.history.undo.len()) {
                ds.history.redo.clear();
                return;
            }
            ds.push_undo(label, before, selection, page);
            if grouped {
                ds.history.group_step = Some(ds.history.undo.len());
            }
        }
    }
}

#[cfg(test)]
mod repeat_depth_tests {
    use figcraft_doc::{Document, NodeKind, Repeat, RepeatKind};

    /// A repeat above a long chain of frames is checked down to its last layer without running out
    /// of stack.
    #[test]
    fn a_repeat_above_deeply_nested_frames_is_checked() {
        let mut before = Document::new("deep");
        let page = before.first_page().unwrap();
        let g = before.create(page, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
        let mut at = g;
        for _ in 0..100_000 {
            at = before.create(at, NodeKind::Frame, "Inner", 0.0, 0.0, 10.0, 10.0).unwrap();
        }
        let mut doc = before.clone();
        doc.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 2, offset: 4.0 }));
        assert_eq!(super::repeat_refusal(&doc, &before), None);
        doc.get_mut(at).unwrap().transform = figcraft_geom::Affine::translate((1e308, 0.0));
        doc.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 2, offset: 1e308 }));
        assert!(super::repeat_refusal(&doc, &before).is_some(), "the last layer's copy is past the range");
    }
}
