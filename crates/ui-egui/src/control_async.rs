//! Off-UI-thread workers for slow control-channel and save operations (`file.save` and `ui.render`).
//!
//! Snapshotting `Arc<Document>` / `PreparedNativeSave` on the UI thread takes microseconds; moving
//! PNG rasterization, base64 encoding, thumbnail rendering, and ZIP compression onto dedicated
//! worker threads keeps the desktop event loop responsive while agents render or save large files.
//!
//! Invariant: at most one save writes at a time. A save that overlapped another could finish
//! last with the older snapshot, leaving the disk older than the tab marked saved. So while a
//! background save or an auto-save is in flight, a Save (`Cmd/Ctrl+S`) is held until it commits,
//! a control `file.save` waits in the control queue, and auto-save waits its turn
//! ([`saves_busy`]). Each held save then snapshots against the baseline the earlier one committed.
//! A held Save or Save As keeps the document it was asked for and runs for that one (not the tab
//! in front by then), and quitting waits until every accepted save is on disk.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use base64::Engine as _;
use egui::Context;
use figcraft_doc::{ExportFormat, ExportSize, NodeId};
use figcraft_engine::cmd::file::{CompletedNativeSave, PreparedNativeSave, export_bytes};
use serde_json::{Value, json};

use figcraft_engine::file_access::Roots;

use crate::control::{ControlReply, ControlRequest, in_document};
use crate::{FigApp, i18n};

enum DoneSave {
    Control { id: Value, reply: Sender<ControlReply>, result: Result<CompletedNativeSave, String> },
    Ui(Result<CompletedNativeSave, String>),
}

/// Completion channel for background saves that need a fast UI-thread commit once their disk write
/// finishes.
pub(crate) struct AsyncControl {
    tx: Sender<DoneSave>,
    rx: Receiver<DoneSave>,
    in_flight: usize,
    /// Saves held while another save was in flight, oldest first.
    held: Vec<HeldSave>,
    /// The app quits once nothing is writing or held ([`quit_after_saves`]).
    quit_after_saves: bool,
    /// Test hook: the next background Save's worker waits for this before it writes, so a test
    /// can act while that save is surely in flight.
    #[cfg(test)]
    hold_next_write: Option<std::sync::mpsc::Receiver<()>>,
}

/// A Save or Save As held while another save was in flight.
struct HeldSave {
    /// The document it was asked for (the tab in front then), by uid: it runs for that one.
    uid: u64,
    /// `None`: a Save to the file's own path; `Some`: a Save As to this path.
    path: Option<String>,
    /// A Save As whose path the system dialog confirmed (it may replace a file there). A name
    /// typed without an extension was not: if a file appears there while it waits, it is refused.
    confirmed: bool,
    /// The file-access roots it was asked under (an agent's batch confines it as when pressed).
    roots: Option<Arc<Roots>>,
}

impl Default for AsyncControl {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            tx,
            rx,
            in_flight: 0,
            held: Vec::new(),
            quit_after_saves: false,
            #[cfg(test)]
            hold_next_write: None,
        }
    }
}

impl AsyncControl {
    pub(crate) fn has_in_flight(&self) -> bool {
        self.in_flight > 0 || !self.held.is_empty()
    }

    /// Whether a background save is writing now (a held Save is not yet writing).
    pub(crate) fn writing(&self) -> bool {
        self.in_flight > 0
    }
}

/// Whether a save is being written now (in the background, or an auto-save being encoded), so
/// another save to disk must wait for it.
pub(crate) fn saves_busy(app: &FigApp) -> bool {
    app.async_control.in_flight > 0 || !app.ui.auto_saving.is_empty()
}

/// Whether control request `r` writes the document file (`file.save`, or a `file.saveAs` to a
/// path) and must wait for a save in flight: written first, it could be overwritten by that
/// older snapshot.
pub(crate) fn save_must_wait(app: &FigApp, r: &ControlRequest) -> bool {
    let writes = match r.params.get("command").and_then(Value::as_str) {
        Some("file.save") => true,
        Some("file.saveAs") => r.params.get("params").and_then(|p| p.get("path")).is_some_and(|p| !p.is_null()),
        _ => false,
    };
    r.method == "engine.execute" && writes && saves_busy(app)
}

/// Whether a save must wait before writing: one is writing, or saves are held to run first.
pub(crate) fn save_waits(app: &FigApp) -> bool {
    saves_busy(app) || app.async_control.has_in_flight()
}

/// Hold a Save until the save in flight commits. Returns `true` when it was held.
pub(crate) fn hold_ui_save(app: &mut FigApp) -> bool {
    hold(app, None, true)
}

/// Hold a Save As to `path` until the save in flight commits: written now, it could be
/// overwritten by that older snapshot. `confirmed`: the system dialog confirmed the path (see
/// [`HeldSave::confirmed`]). Returns `true` when it was held.
pub(crate) fn hold_save_as(app: &mut FigApp, path: &str, confirmed: bool) -> bool {
    hold(app, Some(path.to_string()), confirmed)
}

fn hold(app: &mut FigApp, path: Option<String>, confirmed: bool) -> bool {
    if !saves_busy(app) {
        return false;
    }
    let Some(uid) = app.session.docs.get(app.session.active).map(|d| d.uid) else { return false };
    let roots = figcraft_engine::file_access::current().or_else(|| app.automation_roots.clone());
    let held = &mut app.async_control.held;
    // Save pressed again for a document already waiting adds nothing: it snapshots when it runs.
    if path.is_none() && held.iter().any(|h| h.uid == uid && h.path.is_none()) {
        return true;
    }
    held.push(HeldSave { uid, path, confirmed, roots });
    true
}

/// Quit once every accepted save is on disk: the process ending would cut off a save still
/// writing, or one held behind it. Returns `true` when the quit waits (it goes on from [`poll`]).
pub(crate) fn quit_after_saves(app: &mut FigApp) -> bool {
    let wait = app.async_control.has_in_flight();
    app.async_control.quit_after_saves |= wait;
    wait
}

/// A save failed while a quit waited for it: stay open so the error is seen and the work kept.
fn cancel_quit(app: &mut FigApp) {
    if std::mem::take(&mut app.async_control.quit_after_saves) {
        app.ui.quit = false;
    }
}

/// Poll completed background saves on the UI thread, committing their saved state and delivering
/// control replies without blocking.
pub(crate) fn poll(app: &mut FigApp, ctx: &Context) {
    let mut completed = Vec::new();
    while let Ok(done) = app.async_control.rx.try_recv() {
        app.async_control.in_flight = app.async_control.in_flight.saturating_sub(1);
        completed.push(done);
    }
    if completed.is_empty() {
        run_held_save(app, ctx);
        return;
    }
    for done in completed {
        match done {
            DoneSave::Control { id, reply, result } => {
                if result.is_err() {
                    cancel_quit(app);
                }
                let res = result.map(|saved| saved.commit(&mut app.session));
                let _ = reply.send(ControlReply { id, result: res });
            }
            DoneSave::Ui(Ok(saved)) => {
                let _ = saved.commit(&mut app.session);
                app.toast(i18n::tr("Saved"));
            }
            DoneSave::Ui(Err(err)) => {
                cancel_quit(app);
                app.show_error(err);
            }
        }
    }
    run_held_save(app, ctx);
    ctx.request_repaint();
}

/// Run the held saves once nothing else is saving, each for its own document and under the
/// roots it was asked with; then quit if a quit waited for them.
fn run_held_save(app: &mut FigApp, ctx: &Context) {
    while !saves_busy(app) && !app.async_control.held.is_empty() {
        let held = app.async_control.held.remove(0);
        // Its document closed meanwhile: nothing is left to save.
        let Some(i) = app.session.docs.iter().position(|d| d.uid == held.uid) else { continue };
        // Saving works on the tab in front: put the held one there for the call (it snapshots
        // synchronously), then give the front back to the tab the user is on.
        let front = app.session.docs.get(app.session.active).map(|d| d.uid);
        app.session.active = i;
        let ok = figcraft_engine::file_access::confined(held.roots.as_ref(), || run_held(app, &held));
        if let Some(j) = front.and_then(|uid| app.session.docs.iter().position(|d| d.uid == uid)) {
            app.session.active = j;
        }
        // A held save that failed (its error is shown) keeps a waiting quit from closing on it.
        if !ok {
            cancel_quit(app);
        }
        ctx.request_repaint();
    }
    if app.async_control.quit_after_saves && !app.async_control.has_in_flight() {
        app.async_control.quit_after_saves = false;
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
    }
}

/// Run one held save for the tab in front. Returns whether it saved or started writing (a
/// background Save that fails later cancels a waiting quit from [`poll`]).
fn run_held(app: &mut FigApp, held: &HeldSave) -> bool {
    let Some(path) = &held.path else { return app.save() };
    // A name typed without an extension was checked for an existing file when it was chosen,
    // not since: check again, as then, before writing.
    if !held.confirmed {
        match std::path::Path::new(path).try_exists() {
            Ok(false) => {}
            Ok(true) => {
                app.toast(crate::i18n::tr("A .figcraft file with this name already exists. Choose its full name to confirm replacement."));
                return false;
            }
            Err(e) => {
                app.toast(e.to_string());
                return false;
            }
        }
    }
    let Some(r) = app.run("file.saveAs", json!({"path": path})) else { return false };
    crate::dialogs::file_saved(app, &r);
    true
}

/// Test hook: poll until no save is writing or held (a background Save commits from [`poll`]).
#[cfg(test)]
pub(crate) fn wait_for_saves(app: &mut FigApp, ctx: &Context) {
    let start = std::time::Instant::now();
    while app.async_control.has_in_flight() {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "the saves finish");
        poll(app, ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Test hook: the next background Save waits to write until the returned sender sends (or drops).
#[cfg(test)]
pub(crate) fn hold_next_write(app: &mut FigApp) -> std::sync::mpsc::Sender<()> {
    let (release, gate) = std::sync::mpsc::channel();
    app.async_control.hold_next_write = Some(gate);
    release
}

/// Test hook: hold a Save of the tab in front as if another save were writing.
#[cfg(test)]
pub(crate) fn hold_for_test(app: &mut FigApp) {
    let uid = app.session.docs[app.session.active].uid;
    app.async_control.held.push(HeldSave { uid, path: None, confirmed: true, roots: None });
}

/// Test hook: background saves writing, and saves held.
#[cfg(test)]
pub(crate) fn counts(app: &FigApp) -> (usize, usize) {
    (app.async_control.in_flight, app.async_control.held.len())
}

/// Spawn a background native save for the UI Save action (`Cmd/Ctrl+S`). Returns `Some(true)`
/// when it started writing, `Some(false)` when it failed (the error is shown), or `None` to fall
/// back to a synchronous save or the Save As dialog.
pub(crate) fn spawn_ui_save(app: &mut FigApp) -> Option<bool> {
    // The scope the Save runs in: the window's automation roots, or the roots of the agent batch
    // that pressed it (the same roots `windows::guard` applies), so the worker's write stays
    // confined as a synchronous save would.
    let roots = figcraft_engine::file_access::current().or_else(|| app.automation_roots.clone());
    let prepared = figcraft_engine::file_access::confined(roots.as_ref(), || PreparedNativeSave::prepare(&mut app.session, &json!({})));
    match prepared {
        Ok(Some(prepared)) => {
            let tx = app.async_control.tx.clone();
            let repaint = app.ui_context.clone();
            #[cfg(test)]
            let gate = app.async_control.hold_next_write.take();
            let spawned = std::thread::Builder::new().name("figcraft-save".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
                #[cfg(test)]
                if let Some(gate) = gate {
                    let _ = gate.recv();
                }
                let result = figcraft_engine::file_access::confined(roots.as_ref(), || prepared.write().map_err(|e| e.to_string()));
                let _ = tx.send(DoneSave::Ui(result));
                if let Some(ctx) = repaint {
                    ctx.request_repaint();
                }
            });
            match spawned {
                Ok(_) => {
                    app.async_control.in_flight += 1;
                    Some(true)
                }
                Err(_) => None,
            }
        }
        Ok(None) => None,
        Err(err) => {
            app.show_error(err.to_string());
            Some(false)
        }
    }
}

/// Intercept slow control requests (`ui.render` and native `engine.execute("file.save")`) and run
/// them off the UI thread. Returns `None` when the request was handled or spawned asynchronously,
/// or `Some(r)` to fall through to normal synchronous `control::handle`.
pub(crate) fn try_dispatch(app: &mut FigApp, ctx: &Context, r: ControlRequest) -> Option<ControlRequest> {
    if r.method == "ui.render" {
        dispatch_render(app, ctx, r);
        return None;
    }
    if r.method == "engine.execute" && r.params.get("command").and_then(Value::as_str) == Some("file.save") {
        return dispatch_save(app, ctx, r);
    }
    Some(r)
}

fn dispatch_render(app: &mut FigApp, ctx: &Context, r: ControlRequest) {
    let scale = r.params.get("scale").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.01, ExportSize::MAX_SCALE);
    let path = r.params.get("path").and_then(Value::as_str).map(str::to_owned);
    let requested_ids: Vec<NodeId> =
        r.params.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(figcraft_engine::params::id_of).collect()).unwrap_or_default();

    let snapshot = in_document(app, &r.params, |s| {
        let ds = s.ds().map_err(|e| e.to_string())?;
        let doc = Arc::clone(&ds.doc);
        // Omitted ids export the selection, else the page, as `file.export` does on the
        // synchronous path.
        let ids = if requested_ids.is_empty() {
            let selection = s.selection();
            if selection.is_empty() { doc.get(ds.page).map_err(|e| e.to_string())?.children.clone() } else { selection }
        } else {
            for &id in &requested_ids {
                let _ = doc.get(id).map_err(|e| e.to_string())?;
            }
            requested_ids
        };
        Ok((doc, ids))
    });

    let (doc, ids) = match snapshot {
        Ok(v) => v,
        Err(err) => {
            let _ = r.reply.send(ControlReply { id: r.id, result: Err(err) });
            return;
        }
    };

    let roots = r.roots.or_else(|| app.automation_roots.clone());
    let id = r.id;
    let reply = r.reply;
    let id_bg = id.clone();
    let reply_bg = reply.clone();
    let repaint = ctx.clone();
    let spawned = std::thread::Builder::new().name("figcraft-mcp-render".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
        let result = figcraft_engine::file_access::confined(roots.as_ref(), || {
            let bytes = export_bytes(&doc, &ids, ExportFormat::Png, scale).map_err(|e| e.to_string())?;
            match path {
                Some(path) => {
                    figcraft_engine::file_access::write(&path, &bytes).map_err(|e| e.to_string())?;
                    Ok(json!({"path": path, "bytes": bytes.len(), "format": "png"}))
                }
                None => Ok(json!({"format": "png", "data": base64::engine::general_purpose::STANDARD.encode(&bytes)})),
            }
        });
        let _ = reply_bg.send(ControlReply { id: id_bg, result });
        repaint.request_repaint();
    });
    if let Err(err) = spawned {
        let _ = reply.send(ControlReply { id, result: Err(format!("couldn't start render worker: {err}")) });
    }
}

fn dispatch_save(app: &mut FigApp, ctx: &Context, r: ControlRequest) -> Option<ControlRequest> {
    let params = r.params.get("params").cloned().unwrap_or_else(|| json!({}));
    let roots = r.roots.clone().or_else(|| app.automation_roots.clone());
    let prepared = figcraft_engine::file_access::confined(roots.as_ref(), || {
        in_document(app, &r.params, |s| PreparedNativeSave::prepare(s, &params).map_err(|e| e.to_string()))
    });
    match prepared {
        Ok(Some(prepared)) => {
            let tx = app.async_control.tx.clone();
            let id = r.id;
            let reply = r.reply;
            let id_bg = id.clone();
            let reply_bg = reply.clone();
            let repaint = ctx.clone();
            let spawned = std::thread::Builder::new().name("figcraft-mcp-save".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
                let result = figcraft_engine::file_access::confined(roots.as_ref(), || prepared.write().map_err(|e| e.to_string()));
                let _ = tx.send(DoneSave::Control { id: id_bg, reply: reply_bg, result });
                repaint.request_repaint();
            });
            match spawned {
                Ok(_) => {
                    app.async_control.in_flight += 1;
                    None
                }
                Err(err) => {
                    let _ = reply.send(ControlReply { id, result: Err(format!("couldn't start save worker: {err}")) });
                    None
                }
            }
        }
        Ok(None) => Some(r),
        Err(err) => {
            let _ = r.reply.send(ControlReply { id: r.id, result: Err(err) });
            None
        }
    }
}
