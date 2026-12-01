//! Off-UI-thread workers for slow control-channel and save operations (`file.save` and `ui.render`).
//!
//! Snapshotting `Arc<Document>` / `PreparedNativeSave` on the UI thread takes microseconds; moving
//! PNG rasterization, base64 encoding, thumbnail rendering, and ZIP compression onto dedicated
//! worker threads keeps the desktop event loop responsive while agents render or save large files.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use base64::Engine as _;
use egui::Context;
use figcraft_doc::{ExportFormat, ExportSize, NodeId};
use figcraft_engine::cmd::file::{CompletedNativeSave, PreparedNativeSave, export_bytes};
use serde_json::{Value, json};

use crate::control::{ControlReply, ControlRequest, in_document};
use crate::{FigApp, i18n};

enum DoneSave {
    Control {
        id: Value,
        reply: Sender<ControlReply>,
        result: Result<CompletedNativeSave, String>,
    },
    Ui(Result<CompletedNativeSave, String>),
}

/// Completion channel for background saves that need a fast UI-thread commit once their disk write
/// finishes.
pub(crate) struct AsyncControl {
    tx: Sender<DoneSave>,
    rx: Receiver<DoneSave>,
    in_flight: usize,
}

impl Default for AsyncControl {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self { tx, rx, in_flight: 0 }
    }
}

impl AsyncControl {
    pub(crate) fn has_in_flight(&self) -> bool {
        self.in_flight > 0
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
    ctx.request_repaint();
}

/// Spawn a background native save for the UI Save action (`Cmd/Ctrl+S`). Returns `true` if handled
/// (either spawned or failed with an error toast), or `false` to fall back to synchronous save /
/// Save As dialog.
pub(crate) fn spawn_ui_save(app: &mut FigApp) -> bool {
    let roots = app.automation_roots.clone();
    let prepared = figcraft_engine::file_access::confined(roots.as_ref(), || PreparedNativeSave::prepare(&mut app.session, &json!({})));
    match prepared {
        Ok(Some(prepared)) => {
            let tx = app.async_control.tx.clone();
            let repaint = app.ui_context.clone();
            let spawned = std::thread::Builder::new()
                .name("figcraft-save".into())
                .stack_size(figcraft_render::RENDER_STACK)
                .spawn(move || {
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
    let requested_ids: Vec<NodeId> = r
        .params
        .get("ids")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(figcraft_engine::params::id_of).collect())
        .unwrap_or_default();

    let snapshot = in_document(app, &r.params, |s| {
        let ds = s.ds().map_err(|e| e.to_string())?;
        let doc = Arc::clone(&ds.doc);
        let ids = if requested_ids.is_empty() {
            doc.get(ds.page).map_err(|e| e.to_string())?.children.clone()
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
    let spawned = std::thread::Builder::new()
        .name("figcraft-mcp-render".into())
        .stack_size(figcraft_render::RENDER_STACK)
        .spawn(move || {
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
            let spawned = std::thread::Builder::new()
                .name("figcraft-mcp-save".into())
                .stack_size(figcraft_render::RENDER_STACK)
                .spawn(move || {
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
