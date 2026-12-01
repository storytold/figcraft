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
    /// A Save held while another save was in flight, with the file-access roots it was asked
    /// under (an agent's batch confines it as when it was pressed).
    held_save: Option<Option<Arc<Roots>>>,
}

impl Default for AsyncControl {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self { tx, rx, in_flight: 0, held_save: None }
    }
}

impl AsyncControl {
    pub(crate) fn has_in_flight(&self) -> bool {
        self.in_flight > 0 || self.held_save.is_some()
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

/// Whether control request `r` is a `file.save` that must wait for a save in flight.
pub(crate) fn save_must_wait(app: &FigApp, r: &ControlRequest) -> bool {
    r.method == "engine.execute" && r.params.get("command").and_then(Value::as_str) == Some("file.save") && saves_busy(app)
}

/// Hold a Save until the save in flight commits. Returns `true` when it was held.
pub(crate) fn hold_ui_save(app: &mut FigApp) -> bool {
    if !saves_busy(app) {
        return false;
    }
    app.async_control.held_save = Some(figcraft_engine::file_access::current().or_else(|| app.automation_roots.clone()));
    true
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
                let res = result.map(|saved| saved.commit(&mut app.session));
                let _ = reply.send(ControlReply { id, result: res });
            }
            DoneSave::Ui(Ok(saved)) => {
                let _ = saved.commit(&mut app.session);
                app.toast(i18n::tr("Saved"));
            }
            DoneSave::Ui(Err(err)) => {
                app.show_error(err);
            }
        }
    }
    run_held_save(app, ctx);
    ctx.request_repaint();
}

/// Run the held Save once nothing else is saving, under the roots it was asked with.
fn run_held_save(app: &mut FigApp, ctx: &Context) {
    if saves_busy(app) {
        return;
    }
    if let Some(roots) = app.async_control.held_save.take() {
        figcraft_engine::file_access::confined(roots.as_ref(), || app.save());
        ctx.request_repaint();
    }
}

/// Spawn a background native save for the UI Save action (`Cmd/Ctrl+S`). Returns `true` if handled
/// (either spawned or failed with an error toast), or `false` to fall back to synchronous save /
/// Save As dialog.
pub(crate) fn spawn_ui_save(app: &mut FigApp) -> bool {
    // The scope the Save runs in: the window's automation roots, or the roots of the agent batch
    // that pressed it (the same roots `windows::guard` applies), so the worker's write stays
    // confined as a synchronous save would.
    let roots = figcraft_engine::file_access::current().or_else(|| app.automation_roots.clone());
    let prepared = figcraft_engine::file_access::confined(roots.as_ref(), || PreparedNativeSave::prepare(&mut app.session, &json!({})));
    match prepared {
        Ok(Some(prepared)) => {
            let tx = app.async_control.tx.clone();
            let repaint = app.ui_context.clone();
            let spawned = std::thread::Builder::new().name("figcraft-save".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
                let result = figcraft_engine::file_access::confined(roots.as_ref(), || prepared.write().map_err(|e| e.to_string()));
                let _ = tx.send(DoneSave::Ui(result));
                if let Some(ctx) = repaint {
                    ctx.request_repaint();
                }
            });
            match spawned {
                Ok(_) => {
                    app.async_control.in_flight += 1;
                    true
                }
                Err(_) => false,
            }
        }
        Ok(None) => false,
        Err(err) => {
            app.show_error(err.to_string());
            true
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
