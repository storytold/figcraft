//! Off-UI-thread workers for slow control-channel and save operations (`file.save` and `ui.render`).
//!
//! Snapshotting `Arc<Document>` / `PreparedNativeSave` on the UI thread takes microseconds; moving
//! PNG rasterization, base64 encoding, thumbnail rendering, and ZIP compression onto dedicated
//! worker threads keeps the desktop event loop responsive while agents render or save large files.

#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use egui::Context;
use figcraft_engine::cmd::animation::GifJob;
use figcraft_engine::cmd::animation::video::Job as VideoJob;
use figcraft_engine::cmd::file::{CompletedNativeSave, PreparedNativeSave, export_ids};
use figcraft_engine::file_access::Roots;
use serde_json::{Value, json};

use crate::FigApp;
use crate::control::{ControlReply, ControlRequest, in_document, render_png, render_request};
use crate::i18n::{tr, trf};

enum DoneSave {
    Control { id: Value, reply: Sender<ControlReply>, ticket: Option<String>, result: Result<CompletedNativeSave, String> },
    Ui(Result<CompletedNativeSave, String>),
}

/// When a ticketed save finished, and its answer.
type Finished = (Instant, Result<Value, String>);

/// Completion channel for background saves that need a fast UI-thread commit once their disk write
/// finishes.
pub(crate) struct AsyncControl {
    tx: Sender<DoneSave>,
    rx: Receiver<DoneSave>,
    in_flight: usize,
    /// The tabs Save was chosen in while a save was being written: each is saved in turn once
    /// that one is committed, whichever tab is in front by then, under the file access roots the
    /// choice was made in (an agent's shortcut keeps its own).
    save_again: Vec<(u64, Option<Arc<Roots>>)>,
    /// The control channel's `file.save` requests that carried a `ticket` and started on a worker:
    /// `None` while being written, then when it finished and its answer, kept [`TICKET_KEEP`]
    /// (`save.status`). A client whose reply came too late learns how its own save ended.
    tickets: Vec<(String, Option<Finished>)>,
    /// The video or GIF File ▸ Export animation as MP4… or as GIF…, File ▸ Export… or the
    /// timeline's Export button is writing, one at a time.
    video: Option<VideoExport>,
}

/// A video or GIF export running on its worker: whether it is a GIF, the frames it has drawn and
/// has in all, the last count shown, and its outcome (the command's result, or why it failed).
struct VideoExport {
    gif: bool,
    progress: Arc<[AtomicU32; 2]>,
    shown: u32,
    done: Receiver<Result<Value, String>>,
}

/// A `motion.export` slow enough to run on a worker: a video (MP4, WebM) or a GIF, read on the UI
/// thread from a snapshot of its document.
enum MotionJob {
    Video(VideoJob),
    Gif(GifJob),
}

impl MotionJob {
    fn is_call(cmd: &str, p: &Value) -> bool {
        VideoJob::is_call(cmd, p) || GifJob::is_call(cmd, p)
    }

    fn prepare(s: &figcraft_engine::Session, p: &Value) -> figcraft_engine::Result<MotionJob> {
        if GifJob::is_call("motion.export", p) { GifJob::prepare(s, p).map(MotionJob::Gif) } else { VideoJob::prepare(s, p).map(MotionJob::Video) }
    }

    fn write_to(self, path: PathBuf) -> MotionJob {
        match self {
            MotionJob::Video(j) => MotionJob::Video(j.write_to(path)),
            MotionJob::Gif(j) => MotionJob::Gif(j.write_to(path)),
        }
    }

    fn run(self, progress: &dyn Fn(u32, u32)) -> figcraft_engine::Result<Value> {
        match self {
            MotionJob::Video(j) => j.run(progress),
            MotionJob::Gif(j) => j.run(progress),
        }
    }
}

impl Default for AsyncControl {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self { tx, rx, in_flight: 0, save_again: Vec::new(), tickets: Vec::new(), video: None }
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
    poll_video(app);
    let completed: Vec<DoneSave> = app.async_control.rx.try_iter().collect();
    if completed.is_empty() {
        return;
    }
    completed.into_iter().for_each(|done| finish(app, done));
    ctx.request_repaint();
}

/// Test hook: wait for the saves in flight and commit them, as the frames that follow would.
#[cfg(test)]
pub(crate) fn finish_saves(app: &mut FigApp) {
    while app.async_control.has_in_flight() {
        let done = app.async_control.rx.recv().expect("a save in flight answers");
        finish(app, done);
    }
}

/// Commit one finished save on the UI thread and answer whoever asked for it.
fn finish(app: &mut FigApp, done: DoneSave) {
    app.async_control.in_flight = app.async_control.in_flight.saturating_sub(1);
    match done {
        DoneSave::Control { id, reply, ticket, result } => {
            let res = result.map(|saved| saved.commit(&mut app.session));
            if let Some(entry) = app.async_control.tickets.iter_mut().find(|(t, _)| Some(t) == ticket.as_ref()) {
                entry.1 = Some((Instant::now(), res.clone()));
            }
            let _ = reply.send(ControlReply { id, result: res });
        }
        DoneSave::Ui(Ok(saved)) => {
            let r = saved.commit(&mut app.session);
            app.toast_saved(&r);
        }
        DoneSave::Ui(Err(err)) => app.show_error(err),
    }
    while !app.async_control.has_in_flight() && !app.async_control.save_again.is_empty() {
        let (uid, roots) = app.async_control.save_again.remove(0);
        let Some(i) = app.session.docs.iter().position(|d| d.uid == uid) else { continue };
        let front = std::mem::replace(&mut app.session.active, i);
        figcraft_engine::file_access::confined(roots.as_ref(), || app.save_in_background());
        if front < app.session.docs.len() {
            app.session.active = front;
        }
    }
}

/// Export the Motion timeline as `params` asks `motion.export` (a video, or a GIF, of the page and
/// rate it names) to `path` on a worker thread, from a snapshot of the document: the window stays
/// responsive, the toast counts the frames drawn, and says where the file went (and what it left
/// out) or why it failed.
pub(crate) fn spawn_motion_export(app: &mut FigApp, path: PathBuf, params: Value) {
    if let Some(v) = &app.async_control.video {
        app.toast(if v.gif { tr("A GIF is already being exported") } else { tr("A video is already being exported") });
        return;
    }
    let gif = GifJob::is_call("motion.export", &params);
    let job = match MotionJob::prepare(&app.session, &params) {
        Ok(job) => job.write_to(path),
        Err(e) => return app.show_error(e.to_string()),
    };
    let roots = figcraft_engine::file_access::current().or_else(|| app.automation_roots.clone());
    let progress: Arc<[AtomicU32; 2]> = Arc::default();
    let (tx, done) = std::sync::mpsc::channel();
    let (counts, repaint) = (Arc::clone(&progress), app.ui_context.clone());
    let spawned = std::thread::Builder::new().name("figcraft-video".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
        let tick = |drawn: u32, all: u32| {
            counts[1].store(all, Ordering::Relaxed);
            counts[0].store(drawn, Ordering::Relaxed);
            if let Some(ctx) = &repaint {
                ctx.request_repaint();
            }
        };
        // A panic is an error, so the export always ends.
        let result = figcraft_engine::file_access::confined(roots.as_ref(), || figcraft_engine::guard::run("motion.export", || job.run(&tick)));
        let _ = tx.send(result.map_err(|e| e.to_string()));
        if let Some(ctx) = &repaint {
            ctx.request_repaint();
        }
    });
    match spawned {
        Ok(_) => {
            app.async_control.video = Some(VideoExport { gif, progress, shown: 0, done });
            app.toast(if gif { tr("Exporting GIF…") } else { tr("Exporting video…") });
        }
        Err(e) => app.show_error(e.to_string()),
    }
}

/// Show the video export's progress, and its outcome once it ends.
fn poll_video(app: &mut FigApp) {
    let Some(v) = app.async_control.video.as_mut() else { return };
    match v.done.try_recv() {
        Ok(result) => {
            app.async_control.video = None;
            match result {
                Ok(r) => crate::dialogs::fig_exported(app, &r),
                Err(e) => app.show_error(e),
            }
        }
        Err(TryRecvError::Disconnected) => {
            let gif = v.gif;
            app.async_control.video = None;
            let why = if gif { tr("The GIF export stopped before it finished") } else { tr("The video export stopped before it finished") };
            app.show_error(why.to_string());
        }
        Err(TryRecvError::Empty) => {
            let (drawn, all) = (v.progress[0].load(Ordering::Relaxed), v.progress[1].load(Ordering::Relaxed));
            if drawn != v.shown && all > 0 {
                v.shown = drawn;
                // Replaces the toast in place: the notifications keep only the start and the end.
                let counts: [(&str, &dyn std::fmt::Display); 2] = [("drawn", &drawn), ("all", &all)];
                let msg = if v.gif {
                    trf("Exporting GIF: frame {drawn} of {all}", &counts)
                } else {
                    trf("Exporting video: frame {drawn} of {all}", &counts)
                };
                app.ui.toast = Some((msg, crate::clock::ToastClock::Raised));
            }
        }
    }
}

/// Test hook: wait for the video export in flight to end and show its outcome.
#[cfg(test)]
pub(crate) fn finish_video(app: &mut FigApp) {
    while app.async_control.video.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(5));
        poll_video(app);
    }
}

fn is_save(r: &ControlRequest) -> bool {
    r.method == "engine.execute" && r.params.get("command").and_then(Value::as_str) == Some("file.save")
}

/// One save at a time: a `file.save` request waits while another save is being written, so the
/// two can't race each other to the file.
pub(crate) fn waits_for_save(app: &FigApp, r: &ControlRequest) -> bool {
    app.async_control.has_in_flight() && is_save(r)
}

/// Write `prepared` (a panic is an error, so the save in flight always ends).
fn write(prepared: PreparedNativeSave, roots: Option<&Arc<Roots>>) -> Result<CompletedNativeSave, String> {
    figcraft_engine::file_access::confined(roots, || figcraft_engine::guard::run("file.save", || prepared.write())).map_err(|e| e.to_string())
}

/// Spawn a background native save for the UI Save action (`Cmd/Ctrl+S`). Returns `true` if handled
/// (either spawned or failed with an error toast), or `false` to fall back to synchronous save /
/// Save As dialog.
pub(crate) fn spawn_ui_save(app: &mut FigApp) -> bool {
    spawn_save(app, false)
}

/// A destructive choice is for the version shown now. Never queue it behind another save.
pub(crate) fn overwrite_conflict(app: &mut FigApp) {
    if app.async_control.has_in_flight() {
        app.toast(tr("Wait for the current save to finish, then choose again."));
    } else if !spawn_save(app, true)
        && let Some(result) = app.run("file.save", json!({"overwrite": true}))
    {
        app.toast_saved(&result);
    }
}

fn spawn_save(app: &mut FigApp, overwrite: bool) -> bool {
    if app.async_control.has_in_flight() {
        if let Ok(uid) = app.session.ds().map(|d| d.uid) {
            let roots = figcraft_engine::file_access::current();
            let same = |(u, r): &(u64, Option<Arc<Roots>>)| *u == uid && r.as_ref().map(Arc::as_ptr) == roots.as_ref().map(Arc::as_ptr);
            if !app.async_control.save_again.iter().any(same) {
                app.async_control.save_again.push((uid, roots));
            }
        }
        return true;
    }
    // The worker writes under the roots this frame runs in (a shortcut an agent sent keeps its own).
    let roots = figcraft_engine::file_access::current().or_else(|| app.automation_roots.clone());
    let params = json!({"overwrite": overwrite});
    let prepared = figcraft_engine::file_access::confined(roots.as_ref(), || PreparedNativeSave::prepare(&mut app.session, &params));
    match prepared {
        Ok(Some(prepared)) => {
            let tx = app.async_control.tx.clone();
            let repaint = app.ui_context.clone();
            let spawned = std::thread::Builder::new().name("figcraft-save".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
                let _ = tx.send(DoneSave::Ui(write(prepared, roots.as_ref())));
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

/// Intercept slow control requests (`ui.render`, native `engine.execute("file.save")` and
/// `engine.execute("motion.export", {format: "mp4" | "webm" | "gif"})`) and run them off the UI thread. Returns
/// `None` when the request was handled or spawned asynchronously, or `Some(r)` to fall through to
/// normal synchronous `control::handle`.
pub(crate) fn try_dispatch(app: &mut FigApp, ctx: &Context, r: ControlRequest) -> Option<ControlRequest> {
    if r.method == "ui.render" {
        dispatch_render(app, ctx, r);
        return None;
    }
    if is_save(&r) {
        return dispatch_save(app, ctx, r);
    }
    if is_video_export(&r) {
        dispatch_video(app, ctx, r);
        return None;
    }
    Some(r)
}

/// [`try_dispatch`] for a `file.save` request alone: any other comes back.
pub(crate) fn try_dispatch_save(app: &mut FigApp, ctx: &Context, r: ControlRequest) -> Option<ControlRequest> {
    if is_save(&r) { dispatch_save(app, ctx, r) } else { Some(r) }
}

/// How long a ticketed save's answer is kept after it finished: longer than a client waits for it.
const TICKET_KEEP: Duration = Duration::from_secs(15 * 60);

/// Whether a ticketed save is still answered for: being written, or finished within [`TICKET_KEEP`].
fn kept(done: Option<&Finished>) -> bool {
    done.is_none_or(|(at, _)| at.elapsed() < TICKET_KEEP)
}

/// Test hook: age the finished saves' answers by `by`, as time passing would.
#[cfg(test)]
pub(crate) fn age_tickets(app: &mut FigApp, by: Duration) {
    for (at, _) in app.async_control.tickets.iter_mut().filter_map(|(_, done)| done.as_mut()) {
        *at = at.checked_sub(by).expect("the clock reaches back that far");
    }
}

/// The `ticket` a `file.save` request carries for `save.status`: its client's own short id.
fn ticket(r: &ControlRequest) -> Option<String> {
    r.params.get("ticket").and_then(Value::as_str).filter(|t| !t.is_empty() && t.len() <= 128).map(str::to_string)
}

/// `save.status {ticket}`: how the save that carried `ticket` stands: `{state: "saving"}`,
/// `{state: "done", ok: true, result}`, `{state: "done", ok: false, error}`, or `{state: "unknown"}`
/// when none with it started on a worker (it never started, or finished too long ago).
pub(crate) fn save_status(app: &FigApp, p: &Value) -> Result<Value, String> {
    let ticket = p.get("ticket").and_then(Value::as_str).ok_or("`ticket` required")?;
    Ok(match app.async_control.tickets.iter().find(|(t, done)| t == ticket && kept(done.as_ref())) {
        None => json!({"state": "unknown"}),
        Some((_, None)) => json!({"state": "saving"}),
        Some((_, Some((_, Ok(result))))) => json!({"state": "done", "ok": true, "result": result}),
        Some((_, Some((_, Err(error))))) => json!({"state": "done", "ok": false, "error": error}),
    })
}

fn is_video_export(r: &ControlRequest) -> bool {
    let cmd = r.params.get("command").and_then(Value::as_str).unwrap_or_default();
    // No params at all is a GIF too.
    r.method == "engine.execute" && MotionJob::is_call(cmd, r.params.get("params").unwrap_or(&json!({})))
}

/// An agent's MP4, WebM or GIF export: read on the UI thread from a snapshot of its document, then
/// rendered, encoded and written on a worker under the request's file access roots; the reply is
/// the command's result.
fn dispatch_video(app: &mut FigApp, ctx: &Context, r: ControlRequest) {
    let params = r.params.get("params").cloned().unwrap_or_else(|| json!({}));
    let job = in_document(app, &r.params, |s| MotionJob::prepare(s, &params).map_err(|e| e.to_string()));
    let job = match job {
        Ok(job) => job,
        Err(err) => {
            let _ = r.reply.send(ControlReply { id: r.id, result: Err(err) });
            return;
        }
    };
    let roots = r.roots.or_else(|| app.automation_roots.clone());
    let (id, reply) = (r.id, r.reply);
    let (id_bg, reply_bg, repaint) = (id.clone(), reply.clone(), ctx.clone());
    let spawned = std::thread::Builder::new().name("figcraft-mcp-video".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
        // A panic is an error, so the caller always hears back.
        let result = figcraft_engine::file_access::confined(roots.as_ref(), || figcraft_engine::guard::run("motion.export", || job.run(&|_, _| {})));
        let _ = reply_bg.send(ControlReply { id: id_bg, result: result.map_err(|e| e.to_string()) });
        repaint.request_repaint();
    });
    if let Err(err) = spawned {
        let _ = reply.send(ControlReply { id, result: Err(format!("couldn't start video worker: {err}")) });
    }
}

fn dispatch_render(app: &mut FigApp, ctx: &Context, r: ControlRequest) {
    let (scale, path, targets) = render_request(&r.params);
    let snapshot = in_document(app, &r.params, |s| {
        let ids = export_ids(s, &targets).map_err(|e| e.to_string())?;
        Ok((Arc::clone(&s.ds().map_err(|e| e.to_string())?.doc), ids))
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
        let result = figcraft_engine::file_access::confined(roots.as_ref(), || render_png(&doc, &ids, scale, path));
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
            let ticket = ticket(&r);
            let id = r.id;
            let reply = r.reply;
            let id_bg = id.clone();
            let reply_bg = reply.clone();
            let ticket_bg = ticket.clone();
            let repaint = ctx.clone();
            let spawned = std::thread::Builder::new().name("figcraft-mcp-save".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
                let _ = tx.send(DoneSave::Control { id: id_bg, reply: reply_bg, ticket: ticket_bg, result: write(prepared, roots.as_ref()) });
                repaint.request_repaint();
            });
            match spawned {
                Ok(_) => {
                    app.async_control.in_flight += 1;
                    if let Some(ticket) = ticket {
                        let tickets = &mut app.async_control.tickets;
                        tickets.retain(|(t, done)| *t != ticket && kept(done.as_ref()));
                        tickets.push((ticket, None));
                    }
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

#[cfg(test)]
mod video_tests {
    use std::path::PathBuf;

    use figcraft_engine::Session;
    use serde_json::json;

    use crate::{DialogFuture, FigApp, Services};

    /// The save dialog answers `self.0`.
    struct SaveTo(PathBuf);

    impl Services for SaveTo {
        fn pick_save(&mut self, _title: &str, _name: &str, _exts: &[&str]) -> DialogFuture {
            Box::pin(std::future::ready(Some(self.0.clone())))
        }
    }

    fn toast(app: &FigApp) -> String {
        app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
    }

    /// Answers the frame rate a video export asks with the rate it offers.
    fn export_at_offered_rate(app: &mut FigApp) {
        let Some(crate::dialogs::MenuInput::VideoExport { doc, page, format, fps, quality, node }) = app.ui.menu_input.take() else {
            panic!("the export asks for the frame rate")
        };
        crate::menus::export_video_at(app, doc, page, format, fps, quality, node);
    }

    /// The desktop video export asks the frame rate, the timeline's to start with: a two-second,
    /// 30 fps timeline exported at 15 fps typed into the dialog's field plays two seconds at 15
    /// frames a second in both formats; reopened, the dialog offers 30 again and exports at it, the
    /// timeline left as it was.
    #[test]
    fn the_desktop_video_export_takes_the_frame_rate_and_quality_chosen() {
        let dir = std::env::temp_dir().join(format!("figcraft-video-rate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
        let fill = json!({"type": "linearGradient", "stops": ["#FF0000", "#00FF88", "#2040FF", "#FFFFFF"]});
        s.execute("node.set", &json!({"ids": [r], "props": {"fills": [fill]}})).unwrap();
        for (time, x) in [(0, 0), (500, 80)] {
            s.execute("motion.keyframe", &json!({"ids": [r], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}})).unwrap();
        }
        s.execute("motion.timeline", &json!({"duration": 2000, "fps": 30})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.ctx.enable_accesskit();
        u.screen = egui::vec2(1600.0, 2400.0);
        let field = "Frames per second";
        for format in ["mp4", "webm"] {
            let mut low_size = None;
            for (typed, rate, quality) in [(Some("15"), 15u32, "10"), (Some("15"), 15, "95"), (None, 30, "80")] {
                let out = dir.join(format!("{rate}-{quality}.{format}"));
                u.app.services = Box::new(SaveTo(out.clone()));
                if format == "mp4" {
                    crate::menus::invoke(&mut u.app, "motion.export");
                } else {
                    crate::menus::invoke(&mut u.app, "file.export");
                    let rows = crate::export_preview_tests::labelled(&mut u);
                    let at = rows.iter().find(|(label, _)| label == "Motion timeline as WebM video").unwrap().1;
                    crate::export_preview_tests::click(&mut u, at);
                }
                // The window is laid out on its first frame and drawn from the next.
                u.frame(vec![]);
                assert_eq!(crate::field_tests::field(&mut u, field).1, "30", "{format}: the timeline's rate to start with");
                if let Some(typed) = typed {
                    crate::field_tests::type_into(&mut u, field, typed, egui::Key::Enter);
                    assert_eq!(crate::field_tests::field(&mut u, field).1, typed, "{format}: the rate typed is kept");
                }
                assert_eq!(crate::field_tests::field(&mut u, "Quality").1, "80");
                if quality != "80" {
                    crate::field_tests::type_into(&mut u, "Quality", quality, egui::Key::Enter);
                }
                crate::missing_fonts_tests::click_button(&mut u, "Export video");
                for _ in 0..3 {
                    u.frame(vec![]);
                }
                super::finish_video(&mut u.app);
                assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
                let bytes = std::fs::read(&out).expect("the video, where the save dialog said");
                if quality == "10" {
                    low_size = Some((bytes.len(), figcraft_format::video::size(&bytes).unwrap()));
                } else if quality == "95" {
                    let (low, size) = low_size.unwrap();
                    assert!(low < bytes.len(), "{format}: low {low}, high {}", bytes.len());
                    assert_eq!(figcraft_format::video::size(&bytes), Some(size));
                }
                let (secs, frame) = figcraft_format::video::Clip::open(std::sync::Arc::new(bytes)).expect("a video the reader plays").timing();
                assert!(
                    (secs - 2.0).abs() < 1e-3 && (frame * f64::from(rate) - 1.0).abs() < 1e-3,
                    "{format} at {rate} fps: {secs} s, {frame} s a frame"
                );
            }
        }
        let ds = u.app.session.ds().unwrap();
        assert_eq!(ds.doc.timelines[&ds.page].fps, 30, "the timeline keeps its own rate");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An agent's `motion.export {format: "mp4" | "webm"}` runs on a worker and answers the command's
    /// result; a request confined to one folder can't write outside it.
    #[test]
    fn an_agents_mp4_export_runs_on_a_worker_within_its_roots() {
        use crate::control::ControlRequest;
        use figcraft_engine::file_access::Roots;
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("figcraft-video-mcp-{}", std::process::id()));
        let inside = dir.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
        for (time, x) in [(0, 0), (500, 80)] {
            s.execute("motion.keyframe", &json!({"ids": [r], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}})).unwrap();
        }
        let mut app = FigApp::new(s, Box::new(crate::NoServices));
        let inside_path = inside.display().to_string();
        let roots = Arc::new(Roots::new(std::slice::from_ref(&inside_path), std::slice::from_ref(&inside_path)).unwrap());
        let mut export = |path: &std::path::Path| {
            let (reply, rx) = std::sync::mpsc::channel();
            let format = path.extension().unwrap_or_default().to_string_lossy();
            let params = json!({"command": "motion.export", "params": {"format": format, "path": path.to_string_lossy()}});
            let r = ControlRequest {
                roots: Some(Arc::clone(&roots)),
                id: json!(1),
                method: "engine.execute".into(),
                params,
                reply,
                state: Default::default(),
            };
            assert!(super::try_dispatch(&mut app, &egui::Context::default(), r).is_none(), "exported on a worker");
            rx.recv().unwrap().result
        };
        let out = inside.join("slide.mp4");
        assert_eq!(export(&out).unwrap()["frames"], 120, "the command's result");
        assert!(figcraft_format::video::size(&std::fs::read(&out).unwrap()).is_some(), "a video the reader plays");
        let outside = dir.join("outside.mp4");
        assert!(export(&outside).is_err(), "outside its roots");
        assert!(!outside.exists());
        // A WebM runs on a worker too.
        let webm = inside.join("slide.webm");
        assert_eq!(export(&webm).unwrap()["format"], "webm", "the command's result");
        assert!(figcraft_format::video::size(&std::fs::read(&webm).unwrap()).is_some(), "a video the reader plays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An agent's `motion.export` GIF (no `format` is a GIF) runs on a worker like a video, and
    /// answers the command's result; a request confined to one folder can't write outside it.
    #[test]
    fn an_agents_gif_export_runs_on_a_worker_within_its_roots() {
        use crate::control::ControlRequest;
        use figcraft_engine::file_access::Roots;
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("figcraft-gif-mcp-{}", std::process::id()));
        let inside = dir.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        let mut s = Session::new();
        let frame = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 40, "height": 20})).unwrap()["id"].clone();
        let r = s.execute("shape.rectangle", &json!({"parent": frame, "x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
        for (time, x) in [(0, 0), (500, 30)] {
            s.execute("motion.keyframe", &json!({"ids": [r], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}})).unwrap();
        }
        s.execute("motion.timeline", &json!({"duration": 500, "fps": 20})).unwrap();
        let mut app = FigApp::new(s, Box::new(crate::NoServices));
        let inside_path = inside.display().to_string();
        let roots = Arc::new(Roots::new(std::slice::from_ref(&inside_path), std::slice::from_ref(&inside_path)).unwrap());
        let mut export = |path: &std::path::Path| {
            let (reply, rx) = std::sync::mpsc::channel();
            let params = json!({"command": "motion.export", "params": {"path": path.to_string_lossy()}});
            let r = ControlRequest {
                roots: Some(Arc::clone(&roots)),
                id: json!(1),
                method: "engine.execute".into(),
                params,
                reply,
                state: Default::default(),
            };
            assert!(super::try_dispatch(&mut app, &egui::Context::default(), r).is_none(), "exported on a worker");
            rx.recv().unwrap().result
        };
        let out = inside.join("slide.gif");
        let r = export(&out).unwrap();
        assert_eq!((r["format"].as_str(), r["frames"].as_u64()), (Some("gif"), Some(10)), "the command's result");
        assert!(std::fs::read(&out).unwrap().starts_with(b"GIF8"), "a GIF");
        let outside = dir.join("outside.gif");
        assert!(export(&outside).is_err(), "outside its roots");
        assert!(!outside.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// File ▸ Export animation as MP4… writes the video on a worker: the menu returns before the
    /// file is there, and the toast says when it is.
    #[test]
    fn the_menu_exports_the_video_off_the_ui_thread() {
        let dir = std::env::temp_dir().join(format!("figcraft-video-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("slide.mp4");
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
        for (time, x) in [(0, 0), (500, 80)] {
            s.execute("motion.keyframe", &json!({"ids": [r], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}})).unwrap();
        }
        let mut app = FigApp::new(s, Box::new(SaveTo(out.clone())));
        crate::menus::invoke(&mut app, "motion.export");
        export_at_offered_rate(&mut app);
        app.poll_dialog(&egui::Context::default());
        assert!(app.async_control.video.is_some(), "running on its worker");
        assert!(toast(&app).starts_with("Exporting video"), "{}", toast(&app));
        // A second export waits for the first.
        super::spawn_motion_export(&mut app, dir.join("other.mp4"), json!({"format": "mp4"}));
        assert_eq!(toast(&app), "A video is already being exported");
        super::finish_video(&mut app);
        assert_eq!(toast(&app), "Exported slide.mp4");
        assert!(figcraft_format::video::size(&std::fs::read(&out).unwrap()).is_some(), "a video the reader plays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// File ▸ Export… › Motion timeline as WebM video writes the video on a worker too, with the
    /// timeline's sound in it and nothing left out.
    #[test]
    fn the_export_dialogs_webm_runs_off_the_ui_thread_with_the_timelines_sound() {
        use base64::Engine as _;
        let dir = std::env::temp_dir().join(format!("figcraft-webm-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("slide.webm");
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
        for (time, x) in [(0, 0), (300, 40)] {
            s.execute("motion.keyframe", &json!({"ids": [r], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}})).unwrap();
        }
        let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(300, 8000));
        s.execute("motion.audio", &json!({"data": wav})).unwrap();
        let mut app = FigApp::new(s, Box::new(SaveTo(out.clone())));
        crate::menus::export_motion(&mut app, "webm", None);
        export_at_offered_rate(&mut app);
        app.poll_dialog(&egui::Context::default());
        assert!(app.async_control.video.is_some(), "running on its worker");
        super::finish_video(&mut app);
        assert_eq!(toast(&app), "Exported slide.webm", "nothing left out");
        let bytes = std::fs::read(&out).unwrap();
        assert!(figcraft_format::video::size(&bytes).is_some(), "a video the reader plays");
        let go = std::sync::atomic::AtomicBool::new(false);
        assert!(figcraft_format::audio::decode(&bytes, usize::MAX, &go).is_ok_and(|s| !s.frames.is_empty()), "with its sound");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// How many pixels of `p` are clearly `want` (`[r, g, b]` each strong or absent).
    fn count(p: &figcraft_format::video::Picture, want: [bool; 3]) -> usize {
        p.rgba.chunks_exact(4).filter(|px| (0..3).all(|c| if want[c] { px[c] > 160 } else { px[c] < 90 })).count()
    }

    /// With the second of two distant animated frames selected, File ▸ Export… › Selected frame as
    /// MP4 / WebM video shows that frame's animation alone, in the frame's designed box at 1×,
    /// upright though the frame is turned on the canvas, even though its square runs past an
    /// unclipped edge and the frame itself grows and slides; the whole-page command still shows
    /// both frames.
    #[test]
    fn a_selected_frames_video_shows_that_frame_alone() {
        use crate::export_preview_tests::{click, labelled};
        use figcraft_format::video::{Clip, Player};
        let dir = std::env::temp_dir().join(format!("figcraft-frame-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new();
        let id = |v: serde_json::Value| figcraft_doc::NodeId(v["id"].as_u64().unwrap());
        let frame = |s: &mut Session, x: i32| id(s.execute("frame.create", &json!({"x": x, "y": 0, "width": 320, "height": 180})).unwrap());
        let square = |s: &mut Session, f: figcraft_doc::NodeId, fill: &str| {
            let r = json!({"parent": f.0, "x": 20, "y": 70, "width": 40, "height": 40, "props": {"fill": fill}});
            id(s.execute("shape.rectangle", &r).unwrap())
        };
        // The first frame: a red square fading in where it stands.
        let first = frame(&mut s, 0);
        let red = square(&mut s, first, "#ff0000");
        for (time, value) in [(0, 0.5), (600, 1.0)] {
            s.execute("motion.keyframe", &json!({"ids": [red.0], "property": "Opacity", "time": time, "value": {"Scalar": value}})).unwrap();
        }
        // The second, far away and not clipping: a blue square sliding out past its right edge.
        let second = frame(&mut s, 2000);
        s.execute("node.set", &json!({"ids": [second.0], "props": {"clipsContent": false}})).unwrap();
        let blue = square(&mut s, second, "#0000ff");
        let at = s.doc().unwrap().node(blue).map(figcraft_doc::anim::motion::eval::base_position).unwrap();
        let (x, y) = (at.x, at.y);
        for (time, dx) in [(0.0, 0.0), (600.0, 400.0)] {
            let value = json!({"Vec2": {"x": x + dx, "y": y}});
            s.execute("motion.keyframe", &json!({"ids": [blue.0], "property": "Position", "time": time, "value": value})).unwrap();
        }
        // The green frame, turned a quarter on the canvas, itself grows from half its size, then
        // slides away: the video stays its designed 320 × 180, upright, throughout.
        s.execute("node.set", &json!({"ids": [second.0], "props": {"fill": "#00ff00", "rotation": 90}})).unwrap();
        for (time, k) in [(0, 0.5), (300, 1.0)] {
            let value = json!({"Vec2": {"x": k, "y": k}});
            s.execute("motion.keyframe", &json!({"ids": [second.0], "property": "Scale", "time": time, "value": value})).unwrap();
        }
        let at = s.doc().unwrap().node(second).map(figcraft_doc::anim::motion::eval::base_position).unwrap();
        for (time, dx) in [(300.0, 0.0), (600.0, 320.0)] {
            let value = json!({"Vec2": {"x": at.x + dx, "y": at.y}});
            s.execute("motion.keyframe", &json!({"ids": [second.0], "property": "Position", "time": time, "value": value})).unwrap();
        }
        s.execute("motion.timeline", &json!({"duration": 600, "fps": 10})).unwrap();
        s.execute("select.set", &json!({"ids": [second.0]})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.screen = egui::vec2(1600.0, 2400.0);
        u.frame(vec![]);
        let export = |u: &mut crate::layers_drag_tests::Ui, label: &str, out: PathBuf| {
            u.app.services = Box::new(SaveTo(out.clone()));
            crate::menus::invoke(&mut u.app, "file.export");
            let rows = labelled(u);
            let at = rows.iter().find(|(l, _)| l == label).map(|r| r.1).unwrap_or_else(|| panic!("no {label} row in {rows:?}"));
            click(u, at);
            export_at_offered_rate(&mut u.app);
            u.app.poll_dialog(&u.ctx.clone());
            super::finish_video(&mut u.app);
            std::fs::read(&out).unwrap_or_else(|e| panic!("{label}: {e}"))
        };
        for (label, ext) in [("Selected frame as MP4 video", "mp4"), ("Selected frame as WebM video", "webm")] {
            let bytes = export(&mut u, label, dir.join(format!("second.{ext}")));
            let mut player =
                Clip::open(std::sync::Arc::new(bytes)).and_then(Player::new).unwrap_or_else(|| panic!("{label}: a video the reader plays"));
            let (total, _) = player.clip().timing();
            let early = player.frame_at(0.0).expect("its first picture");
            let grown = player.frame_at(0.3).expect("the picture once the frame has grown");
            let late = player.frame_at(total * 0.95).expect("a late picture");
            for p in [&early, &grown, &late] {
                assert_eq!((p.width, p.height), (320, 180), "{label}: the frame's designed size at 1×");
            }
            let green = |p| count(p, [false, true, false]);
            assert!(green(&early) * 2 < green(&grown), "{label}: the frame grows from half its size: {} → {}", green(&early), green(&grown));
            assert!(green(&grown) > 320 * 180 * 3 / 4, "{label}: and then fills the video: {}", green(&grown));
            assert!(green(&late) * 2 < green(&grown), "{label}: before it slides out of it: {}", green(&late));
            assert!(count(&early, [false, false, true]) > 100, "{label}: the second frame's blue square shows at the start");
            assert!(count(&late, [false, false, true]) < 20, "{label}: and has slid out past the frame's edge by the end");
            for p in [&early, &grown, &late] {
                assert!(count(p, [true, false, false]) < 20, "{label}: the first frame's red square is not in it");
            }
        }
        // The whole-page command still exports both frames.
        let out = dir.join("page.mp4");
        u.app.services = Box::new(SaveTo(out.clone()));
        crate::menus::invoke(&mut u.app, "motion.export");
        export_at_offered_rate(&mut u.app);
        u.app.poll_dialog(&u.ctx.clone());
        super::finish_video(&mut u.app);
        let (w, _) = figcraft_format::video::size(&std::fs::read(&out).unwrap()).expect("a video the reader plays");
        assert!(w > 2000, "the page's video spans both frames, not {w} pixels");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A save dialog that keeps the name it suggests and is cancelled.
    struct Suggested(std::rc::Rc<std::cell::RefCell<Vec<String>>>);

    impl Services for Suggested {
        fn pick_save(&mut self, _title: &str, name: &str, _exts: &[&str]) -> DialogFuture {
            self.0.borrow_mut().push(name.to_string());
            Box::pin(std::future::ready(None))
        }
    }

    /// A selected frame named with a `/` suggests a name a file can have, in both formats.
    #[test]
    fn a_selected_frames_video_suggests_a_file_name_without_path_separators() {
        let mut s = Session::new();
        let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 320, "height": 180})).unwrap()["id"].clone();
        s.execute("node.set", &json!({"ids": [f], "props": {"name": "Hero / Desktop"}})).unwrap();
        s.execute("motion.keyframe", &json!({"ids": [f], "property": "Opacity", "time": 0, "value": {"Scalar": 0.5}})).unwrap();
        let frame = figcraft_doc::NodeId(f.as_u64().unwrap());
        let names = std::rc::Rc::default();
        let mut app = FigApp::new(s, Box::new(Suggested(std::rc::Rc::clone(&names))));
        for format in ["mp4", "webm"] {
            crate::menus::export_motion(&mut app, format, Some(frame));
            export_at_offered_rate(&mut app);
            app.poll_dialog(&egui::Context::default());
        }
        let names = names.borrow();
        assert_eq!(names.len(), 2, "a save dialog for each format: {names:?}");
        for (name, ext) in names.iter().zip(["mp4", "webm"]) {
            assert!(name.starts_with("Hero") && name.ends_with(&format!(".{ext}")), "named after the frame: {name}");
            assert!(!name.contains(['/', '\\']), "no path separator in {name}");
        }
    }
}
