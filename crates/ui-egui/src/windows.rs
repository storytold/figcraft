//! Several windows (desktop app): File ▸ New window, a tab's "Open in new window" or a tab dragged
//! off the tab strip opens files in another OS window with its own tabs, panels and canvas. The
//! session (open files, preferences, libraries, the clipboard) is shared: a window is a set of tabs
//! plus the UI state it swaps into the app while it draws. The main window shows every open file no
//! other window holds. The browser has one window.
//!
//! Other windows are egui deferred viewports: each draws only when it needs to. Their draw
//! callbacks run on the main thread but must be `Send`, so the desktop app keeps its [`FigApp`] in
//! a thread-local ([`install`], [`with_app`]).

use std::cell::RefCell;

use craft_ui::shell::embed::CloseDecision;
use egui::{Context, Key, KeyboardShortcut, Modifiers, Pos2, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use figcraft_engine::branches::needs_copy;
use figcraft_engine::{DocState, Session};
use serde_json::{Value, json};

use crate::canvas::CanvasState;
use crate::i18n::{tr, trf};
use crate::render_worker::Worker;
use crate::restore::Geometry;
use crate::{FigApp, TitleBar, UiState};

/// Another window: its tabs and the UI state it swaps into the app while it draws.
pub struct Window {
    pub id: u64,
    /// Its open files (document uids; the tabs keep the session's order).
    pub docs: Vec<u64>,
    /// The file it shows.
    pub(crate) active: Option<u64>,
    pub(crate) pane: Pane,
    /// Where it opens, then where it is.
    pub(crate) geo: Geometry,
    /// Where it was opened: the only place and size its viewport asks for ([`show`]). Never the
    /// tracked `geo`, which is a frame old and in the points of the screen it was on: egui turns a
    /// change there into a move and resize, which fought a drag, and between screens of different
    /// scales threw the window back onto the screen it left, over and over (#1318).
    place: Geometry,
    /// Which window of the restored session it is: online files still on their way open in it
    /// (and keep it open until they arrive, or can't).
    pub(crate) restored: Option<usize>,
}

/// A window's own UI state.
#[derive(Default)]
pub(crate) struct Pane {
    pub(crate) ui: UiState,
    canvas: CanvasState,
    worker: Option<Worker>,
    field_focus: bool,
    control_input: Vec<egui::Event>,
    /// The document the queued synthetic batch was injected for (dropped if it changed).
    control_input_doc: Option<u64>,
    /// The roots of the agent request that queued the batch (#2740).
    control_input_roots: Option<std::sync::Arc<figcraft_engine::file_access::Roots>>,
}

/// The app's other windows.
#[derive(Default)]
pub struct Windows {
    pub list: Vec<Window>,
    /// The window drawing now (0: the main window).
    pub current: u64,
    /// The window last in front: control requests without a `window` go to it.
    pub focused: u64,
    /// A switch away and back still invalidates a modal operation. Drawing a background viewport does not.
    pub(crate) focus_revision: u64,
    /// Where the main window is.
    pub(crate) main: Geometry,
    /// The main window's file while another window draws.
    main_active: Option<u64>,
    /// Windows to close (their files close with them), at the main window's next frame.
    closing: Vec<u64>,
    last_id: u64,
    /// The file each window last presented and the monotonic generation it defines. A switch to
    /// another file (and back) is a new generation, so a screenshot admitted under the old file
    /// can never accept pixels from the new one.
    presented: std::collections::HashMap<u64, (u64, u64)>,
    presentation_generation: u64,
    /// Explicit selections from the shared session belong only to the window that ran them.
    selection_revisions: std::collections::HashMap<u64, u64>,
    selection_baseline: u64,
}

impl Windows {
    pub(crate) fn set_focused(&mut self, id: u64) {
        if self.focused != id {
            self.focused = id;
            self.focus_revision = self.focus_revision.wrapping_add(1);
        }
    }

    /// The window holding open file `uid` (0: the main window).
    pub fn of(&self, uid: u64) -> u64 {
        self.list.iter().find(|w| w.docs.contains(&uid)).map_or(0, |w| w.id)
    }

    /// The window that is window `k` of the restored session (the main window when it is gone,
    /// or never opened).
    pub(crate) fn restored(&self, k: usize) -> u64 {
        self.list.iter().find(|w| w.restored == Some(k)).map_or(0, |w| w.id)
    }

    pub fn exists(&self, id: u64) -> bool {
        id == 0 || self.list.iter().any(|w| w.id == id)
    }

    /// The document window `id` shows now (`None`: no file): the window drawing now has the
    /// session's active file, the main window between frames its own, every other window its own.
    pub(crate) fn active_doc(&self, session: &Session, id: u64) -> Option<u64> {
        if id == self.current {
            session.docs.get(session.active).map(|d| d.uid)
        } else if id == 0 {
            self.main_active
        } else {
            self.list.iter().find(|w| w.id == id).and_then(|w| w.active)
        }
    }

    /// The file window `id` shows now and a monotonic generation for that presentation.
    ///
    /// The generation changes whenever the observed file changes, including a switch back to the
    /// file shown before (A→B→A): the final UID alone is not enough to identify a capture.
    pub(crate) fn presentation(&mut self, session: &Session, id: u64) -> (u64, u64) {
        let document = self.active_doc(session, id).unwrap_or(0);
        if let Some(&(observed, generation)) = self.presented.get(&id)
            && observed == document
        {
            return (document, generation);
        }
        self.presentation_generation = self.presentation_generation.wrapping_add(1);
        self.presented.insert(id, (document, self.presentation_generation));
        (document, self.presentation_generation)
    }

    /// Commit the current pane's explicit selection count before swapping to another pane.
    fn settle_selection_revision(&mut self, session: &Session) {
        let now = session.document_selection_revision();
        let delta = now.wrapping_sub(self.selection_baseline);
        let revision = self.selection_revisions.entry(self.current).or_default();
        *revision = revision.wrapping_add(delta);
        self.selection_baseline = now;
    }

    /// Includes uncommitted selections only for the pane currently drawing. Detects an
    /// A→B→A command sequence even before the next presentation observation.
    pub(crate) fn selection_revision(&self, session: &Session, id: u64) -> u64 {
        let revision = self.selection_revisions.get(&id).copied().unwrap_or(0);
        if id == self.current { revision.wrapping_add(session.document_selection_revision().wrapping_sub(self.selection_baseline)) } else { revision }
    }

    /// What window `id` last presented: its file and generation (see [`Self::presentation`]).
    pub(crate) fn last_presented(&self, id: u64) -> Option<(u64, u64)> {
        self.presented.get(&id).copied()
    }

    /// Put back what window `id` presented before a command that only passed through another
    /// file (a callback whose file opened in another window): it never stopped showing it.
    pub(crate) fn restore_presented(&mut self, id: u64, before: (u64, u64)) {
        self.presented.insert(id, before);
    }
}

/// Window `id`'s egui viewport.
pub fn viewport(id: u64) -> ViewportId {
    if id == 0 { ViewportId::ROOT } else { ViewportId::from_hash_of(("figcraft_window", id)) }
}

thread_local! {
    static APP: RefCell<Option<FigApp>> = const { RefCell::new(None) };
}

/// Keep the app where other windows' draw callbacks find it (the desktop app, once, on the main
/// thread).
pub fn install(app: FigApp) {
    APP.with(|a| *a.borrow_mut() = Some(app));
}

/// Run `f` on the installed app (`None` before [`install`]).
pub fn with_app<R>(f: impl FnOnce(&mut FigApp) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Last-resort guard around a frame: a panic becomes a message and recovery copies of unsaved
/// files, not a lost document. (In the browser a panic can't be caught: the page's panic hook
/// keeps the copies instead, `apps/figcraft-web/src/recovery.rs`.)
pub fn guard(app: &mut FigApp, ctx: &Context, f: impl FnOnce(&mut FigApp)) {
    // Started with automation roots, everything the window and the control channel do is confined;
    // a frame applying an agent's queued input is confined to that agent's roots.
    let roots = app.automation_roots.clone().or_else(|| app.applied_frame.and(app.applied_roots.clone()));
    // A frame applying control-channel input (`ui.input`) is automation too, roots or none, and so
    // are this viewport's frames that may still finish its click: a synthetic click on Preferences
    // can't grant agents anything only the person may. Any other frame is the person's own, also
    // in a window started with automation roots: they still change the agent settings there.
    let synthetic = app.applied_frame.is_some() || app.synthetic_tails.iter().any(|(viewport, _)| *viewport == ctx.viewport_id());
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        figcraft_engine::file_access::confined(roots.as_ref(), || {
            if synthetic {
                figcraft_engine::file_access::from_automation(|| f(&mut *app))
            } else {
                figcraft_engine::file_access::by_person(|| f(&mut *app))
            }
        })
    }));
    if let Err(e) = res {
        let msg = e.downcast_ref::<&str>().map(ToString::to_string).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into());
        log::error!("UI panic: {msg}");
        app.toast(format!("Internal error (please report): {msg}"));
        // A pass that panicked never reached `end_input_frame`: its batch's replies say so, and
        // neither the control queue nor the clipboard fence waits for it.
        app.applied_roots = None;
        if app.applied_frame.take().is_some() {
            for ack in app.applied_acks.drain(..) {
                let _ = ack.tx.send(crate::ControlReply { id: ack.reply.id, result: Err(format!("the frame applying the input failed: {msg}")) });
            }
            app.applied_input = None;
            app.control_synthetic = false;
        }
        ctx.request_repaint();
        app.services.emergency_save(&app.session);
    }
}

/// Control-channel input events (`ui.input`) for the window `viewport` draws next. A batch queued
/// for another document is dropped rather than replayed into the new one.
pub fn take_input(app: &mut FigApp, viewport_id: ViewportId) -> Vec<egui::Event> {
    // Each window's batch carries its own roots: one window's frame never takes another's.
    let (events, tagged, current, roots) = match app.windows.list.iter_mut().find(|w| viewport(w.id) == viewport_id) {
        Some(w) => {
            let events = std::mem::take(&mut w.pane.control_input);
            (events, w.pane.control_input_doc.take(), w.active, w.pane.control_input_roots.take())
        }
        None if viewport_id == ViewportId::ROOT => {
            let events = std::mem::take(&mut app.control_input);
            let tagged = app.control_input_doc.take();
            let current = app.session.docs.get(app.session.active).map(|d| d.uid);
            (events, tagged, current, app.control_input_roots.take())
        }
        None => return Vec::new(),
    };
    // A frame with no batch of its own says nothing about the document: never treat "nothing
    // queued" as a dropped batch (that used to error another window's acknowledgement).
    if !events.is_empty() && tagged != current {
        // The file changed before the batch reached a frame: say so once instead of replaying it
        // into the new document. Only this window's own acknowledgements belong to the batch.
        fail_input_acks(app, viewport_id);
        return Vec::new();
    }
    if !events.is_empty() {
        // The frame that applies these must not read or replace the user's system clipboard.
        app.control_synthetic = true;
        let acks = app.take_input_acks(viewport_id);
        app.applied_acks.extend(acks);
        app.applied_input = Some(events.clone());
        app.applied_frame = Some(viewport_id);
        app.applied_roots = roots;
    }
    events
}

/// Error, once, the `ui.input` acknowledgements waiting for `viewport`'s batch: its file changed
/// before a frame could apply it. Other windows' acknowledgements are left alone.
pub(crate) fn fail_input_acks(app: &mut FigApp, viewport: ViewportId) {
    let mut kept = Vec::new();
    for ack in app.input_acks.drain(..) {
        if ack.viewport == viewport {
            let _ =
                ack.tx.send(crate::ControlReply { id: ack.reply.id, result: Err("the document changed before the input could be applied".into()) });
        } else {
            kept.push(ack);
        }
    }
    app.input_acks = kept;
}

fn title_of(ds: Option<&DocState>) -> String {
    // The Nightly names itself in the caption and the taskbar, so two windows of the same file are
    // never mistaken for each other (see `channel`).
    let app = crate::channel::name();
    match ds {
        Some(ds) => format!("{}{} – {app}", ds.doc.name, if ds.is_dirty() { " •" } else { "" }),
        None => app.into(),
    }
}

impl FigApp {
    /// The window drawing now shows this open file as a tab.
    pub fn shows(&self, uid: u64) -> bool {
        self.windows.of(uid) == self.windows.current
    }

    /// The window drawing now has tabs (else it shows Home).
    pub fn has_files(&self) -> bool {
        self.session.docs.iter().any(|d| self.shows(d.uid))
    }

    /// The window title: the file it shows and whether it has unsaved changes.
    pub fn title(&self) -> String {
        title_of(self.session.ds().ok().filter(|d| self.shows(d.uid)))
    }

    /// Files in this window with unsaved changes. A branch tab's edits count as its file's, from
    /// the tab itself: they reach the file only when the next command runs, and closing the window
    /// may come first.
    fn unsaved_files(&self) -> impl Iterator<Item = &DocState> {
        self.session.docs.iter().filter(|d| self.shows(d.uid) && needs_copy(&self.session, d))
    }

    /// Whether this quit may go without asking about unsaved changes: Preferences ▸ Keep unsaved
    /// files when quitting is on and every unsaved file's recovery copy was just written, so they
    /// open again at the next start. Marks the quit ([`UiState::kept_unsaved`](crate::UiState)) so
    /// the desktop app keeps the copies instead of removing them. A copy that can't be written
    /// answers `false`: the quit asks, and nothing is lost without the person's answer.
    pub fn quit_keeps_unsaved(&mut self) -> bool {
        let kept = self.session.prefs.keep_unsaved && self.services.copy_unsaved(&self.session);
        self.ui.kept_unsaved = kept;
        kept
    }

    /// The names of [`Self::unsaved_files`].
    fn unsaved(&self) -> Vec<String> {
        self.unsaved_files().map(|d| d.doc.name.clone()).collect()
    }
}

/// Make the session's active file one the window drawing now shows: `want`, else the one active
/// now, else its first.
fn show_own(app: &mut FigApp, want: Option<u64>) {
    let mine = |d: &DocState| app.shows(d.uid);
    let pick = want
        .and_then(|u| app.session.docs.iter().position(|d| d.uid == u && mine(d)))
        .or_else(|| app.session.ds().ok().filter(|d| mine(d)).map(|_| app.session.active))
        .or_else(|| app.session.docs.iter().position(mine));
    if let Some(i) = pick {
        app.session.active = i;
    }
}

/// Swap a window's UI state with the app's; what the app shares between windows stays.
fn exchange(app: &mut FigApp, p: &mut Pane) {
    std::mem::swap(&mut app.ui, &mut p.ui);
    std::mem::swap(&mut app.ui.last_copy, &mut p.ui.last_copy);
    std::mem::swap(&mut app.ui.last_copy_generation, &mut p.ui.last_copy_generation);
    // A paint or effect copied from its row is on the one clipboard every window pastes from.
    std::mem::swap(&mut app.ui.property_copy, &mut p.ui.property_copy);
    std::mem::swap(&mut app.ui.quit, &mut p.ui.quit);
    std::mem::swap(&mut app.ui.dark, &mut p.ui.dark);
    // The UI language is the app's: every window, a new one too, mirrors while it reads right to
    // left, and all of them follow a change of language made in any one.
    std::mem::swap(&mut app.ui.mirrored, &mut p.ui.mirrored);
    std::mem::swap(&mut app.canvas, &mut p.canvas);
    std::mem::swap(&mut app.worker, &mut p.worker);
    std::mem::swap(&mut app.field_focus, &mut p.field_focus);
    std::mem::swap(&mut app.control_input, &mut p.control_input);
    std::mem::swap(&mut app.control_input_doc, &mut p.control_input_doc);
    std::mem::swap(&mut app.control_input_roots, &mut p.control_input_roots);
}

/// Open a window (`window.new`) with open file `index` moved into it, the file at `path`, or a new
/// file, at screen point `at` (else beside this window). Returns its id. With one window (the
/// browser) a file opens as a tab here instead (and the error says so). Every window publishes its
/// own screen-reader tree, so a screen reader running changes nothing.
pub fn open(app: &mut FigApp, ctx: &Context, index: Option<usize>, path: Option<&str>, at: Option<Pos2>) -> Result<u64, String> {
    let one = ctx.embed_viewports().then_some("This build has one window: files open as tabs");
    let uid = match (index, path) {
        (Some(i), _) => match (app.session.docs.get(i), one) {
            (Some(_), Some(why)) => return Err(why.into()),
            (Some(d), None) => d.uid,
            (None, _) => return Err(format!("no open file {i}")),
        },
        (None, path) => {
            let opened = match path {
                Some(p) => app.run("file.open", json!({"path": p})),
                None => app.run("file.new", json!({})),
            };
            let uid = opened.and_then(|_| app.session.ds().ok().map(|d| d.uid));
            app.ui.home = false;
            uid.ok_or_else(|| app.ui.last_error.clone().unwrap_or_else(|| "no file opened".into()))?
        }
    };
    if let Some(why) = one {
        return Err(why.into());
    }
    // A tab group is a window's: an open file moved to a new window (by its index, or by the path
    // of a file already open) leaves its group behind.
    if app.session.tab_groups.of(uid).is_some()
        && let Some(i) = app.session.docs.iter().position(|d| d.uid == uid)
    {
        app.run("tabGroup.remove", json!({"tabs": [i]}));
    }
    let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
    // A new window opens like the one it comes from: the same tabs, panel widths and pages list
    // height.
    let ui = UiState {
        title_bar: app.ui.title_bar,
        captions: app.ui.captions.clone(),
        right_tab: app.ui.right_tab,
        left_tab: app.ui.left_tab,
        left_width: app.ui.left_width,
        right_width: app.ui.right_width,
        pages_height: app.ui.pages_height,
        ..UiState::default()
    };
    let geo = Geometry {
        pos: at.or_else(|| outer.map(|r| r.min + Vec2::splat(32.0))),
        size: inner.map_or(Geometry::default().size, |r| r.size()),
        ..Geometry::default()
    };
    let id = push(app, ui, geo);
    take_tabs(app, id, &[uid], Some(uid));
    app.windows.set_focused(id);
    ctx.request_repaint_of(ViewportId::ROOT);
    Ok(id)
}

/// A new window with its panels as in `ui`, at `geo`, without files yet ([`take_tabs`]). Returns
/// its id.
pub(crate) fn push(app: &mut FigApp, ui: UiState, geo: Geometry) -> u64 {
    app.windows.last_id += 1;
    let id = app.windows.last_id;
    app.windows.list.push(Window { id, docs: Vec::new(), active: None, pane: Pane { ui, ..Pane::default() }, geo, place: geo, restored: None });
    id
}

/// Open files `docs` become tabs of window `id` (0: the main window), which shows `front`.
pub(crate) fn take_tabs(app: &mut FigApp, id: u64, docs: &[u64], front: Option<u64>) {
    for w in &mut app.windows.list {
        w.docs.retain(|u| !docs.contains(u));
        if w.id == id {
            w.docs.extend(docs);
            w.active = front.or(w.active);
        }
    }
    // The main window draws now: it shows the session's file.
    if let Some(i) = front.filter(|_| id == 0).and_then(|u| app.session.docs.iter().position(|d| d.uid == u)) {
        app.session.active = i;
    }
}

/// Bring window `id` to the front; control requests go to it from now on.
pub fn focus(app: &mut FigApp, ctx: &Context, id: u64) -> Result<Value, String> {
    if !app.windows.exists(id) {
        return Err(format!("no window {id}"));
    }
    app.windows.set_focused(id);
    ctx.send_viewport_cmd_to(viewport(id), ViewportCommand::Focus);
    Ok(json!({"focused": id}))
}

/// Switch to open document `uid`: in this window when it owns the tab, else activate `uid` in its
/// owning window and bring that window to the front.
pub fn focus_doc(app: &mut FigApp, ctx: &Context, uid: u64) {
    let win = app.windows.of(uid);
    if win == app.windows.current {
        if let Some(index) = app.session.docs.iter().position(|d| d.uid == uid) {
            app.run("doc.switch", json!({"index": index}));
        }
        return;
    }
    // Leaving that window's tab is your navigation there, as `doc.switch` is in this one.
    let left = if win == 0 { app.windows.main_active } else { app.windows.list.iter().find(|w| w.id == win).and_then(|w| w.active) };
    if let Some(left) = left.filter(|left| *left != uid) {
        app.session.plugins.expire_switches(left);
        // Explicit navigation of an inactive pane can switch away and back before it draws.
        let revision = app.windows.selection_revisions.entry(win).or_default();
        *revision = revision.wrapping_add(1);
    }
    reveal_doc(app, ctx, uid);
}

/// Show open document `uid` in the other window that owns it and bring that window to the front
/// ([`focus_doc`] without its navigation bookkeeping: a plugin's change callback opened it).
pub(crate) fn reveal_doc(app: &mut FigApp, ctx: &Context, uid: u64) {
    let win = app.windows.of(uid);
    if win == 0 {
        app.windows.main_active = Some(uid);
    } else if let Some(w) = app.windows.list.iter_mut().find(|w| w.id == win) {
        w.active = Some(uid);
    }
    let _ = focus(app, ctx, win);
    ctx.request_repaint_of(viewport(win));
}

/// Act on `window.new` / `window.focus` asked for by commands (menus, the Actions palette,
/// `engine.execute`).
pub(crate) fn requests(app: &mut FigApp, ctx: &Context) {
    for r in std::mem::take(&mut app.window_requests) {
        let n = |k: &str| r.data.get(k).and_then(Value::as_u64);
        if r.kind == "window.fullscreen" {
            let to = n("window").map_or_else(|| ctx.viewport_id(), viewport);
            let full = ctx.input_for(to, |i| i.viewport().fullscreen.unwrap_or(false));
            let on = r.data.get("on").and_then(Value::as_bool).unwrap_or(!full);
            ctx.send_viewport_cmd_to(to, ViewportCommand::Fullscreen(on));
            continue;
        }
        // The main window places restored windows when its frame begins.
        if r.kind == "session.restore" {
            ctx.request_repaint_of(ViewportId::ROOT);
            continue;
        }
        let res = if r.kind == "window.new" {
            open(app, ctx, n("index").map(|i| i as usize), r.data.get("path").and_then(Value::as_str), None).map(|_| ())
        } else {
            focus(app, ctx, n("id").unwrap_or(u64::MAX)).map(|_| ())
        };
        if let Err(e) = res {
            app.toast(e);
        }
    }
}

/// Every window: id, title, its files and the one it shows, where it is on screen (`rect`:
/// `[x, y, width, height]` while neither maximized nor full screen) and the screen it is on
/// (`window.list`).
pub fn list(app: &FigApp) -> Value {
    let active_of = |id: u64| -> Option<u64> {
        if id == app.windows.current {
            app.session.ds().ok().map(|d| d.uid)
        } else if id == 0 {
            app.windows.main_active
        } else {
            app.windows.list.iter().find(|w| w.id == id).and_then(|w| w.active)
        }
    };
    let ids = std::iter::once(0).chain(app.windows.list.iter().map(|w| w.id));
    Value::Array(
        ids.map(|id| {
            let mine = |d: &&DocState| app.windows.of(d.uid) == id;
            let shown = app.session.docs.iter().filter(mine).find(|d| Some(d.uid) == active_of(id));
            let geo = app.windows.list.iter().find(|w| w.id == id).map_or(&app.windows.main, |w| &w.geo);
            let mut out = json!({
                "id": id,
                "main": id == 0,
                "title": title_of(shown),
                "files": app.session.docs.iter().filter(mine).map(|d| d.doc.name.as_str()).collect::<Vec<_>>(),
                "active": shown.map(|d| d.doc.name.as_str()),
                "focused": id == app.windows.focused,
            });
            if let (Some(out), Value::Object(geo)) = (out.as_object_mut(), geo.json(&app.monitors, &app.restore.screens)) {
                out.extend(geo);
            }
            out
        })
        .collect(),
    )
}

/// Ctrl+Q asks the window it is pressed in to close, as its close button does: only that window's
/// files are asked about and close. Last in the window's frame, so its widgets and shortcuts read
/// the key first. (On macOS Cmd+Q is the app menu's Quit, which asks the main window to close.)
pub(crate) fn quit_key(ctx: &Context) {
    const QUIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Q);
    if ctx.input_mut(|i| i.consume_shortcut(&QUIT)) {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

/// Another window drawing now was asked to close (its close button, Ctrl+Q, the system's): its
/// files close with it, after asking when one has unsaved changes. The main window's close goes
/// through the runtime's close path ([`close_decision`]).
pub fn on_close_request(app: &mut FigApp, ctx: &Context) {
    if app.ui.quit || !ctx.input(|i| i.viewport().close_requested()) {
        return;
    }
    request_close(app, ctx);
}

/// The main window was asked to close (its close button, the system's, a quit): its files close
/// with it, after asking when one has unsaved changes. The main window closes last: while other
/// windows are open it takes over one of them, and the window stays open. Runs in the runtime's
/// close path ([`FigApp::close_path`]), from the main window's `logic`, which runs even while the
/// window is minimised.
pub(crate) fn close_decision(app: &mut FigApp, ctx: &Context) -> CloseDecision {
    if app.ui.quit {
        return CloseDecision::Close;
    }
    let hold = !app.unsaved().is_empty() || !app.windows.list.is_empty();
    request_close(app, ctx);
    // The project library couldn't be kept: asked first ([`FigApp::projects_kept_for_quit`]).
    if hold || app.ui.home_view.projects.quit_unsaved.is_some() { CloseDecision::Hold } else { CloseDecision::Close }
}

/// The custom title bar's Close button uses the same unsaved-file check as a system close event.
/// Closing the last window quits without asking when quitting keeps the unsaved files
/// ([`FigApp::quit_keeps_unsaved`]).
pub(crate) fn request_close(app: &mut FigApp, ctx: &Context) {
    let quits = app.windows.current == 0 && app.windows.list.is_empty();
    let unsaved = !app.unsaved().is_empty();
    let keeps = unsaved && quits && app.quit_keeps_unsaved();
    if unsaved && !keeps {
        app.ui.confirm_close = true;
        ctx.request_repaint();
    } else {
        close_current(app, ctx);
    }
}

fn close_current(app: &mut FigApp, ctx: &Context) {
    // Quitting: the project library's changes are kept first, or the person is asked.
    if app.windows.current == 0 && app.windows.list.is_empty() && !app.projects_kept_for_quit() {
        ctx.request_repaint();
        return;
    }
    // Once only: a second close of the same window before [`begin`] runs (two quits while the
    // main window is hidden, when only the app's logic runs) would act on the window that took its
    // place, without asking about that window's files.
    if !app.windows.closing.contains(&app.windows.current) {
        app.windows.closing.push(app.windows.current);
    }
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Quit without the project library's changes, which couldn't be kept (the person chose to).
pub(crate) fn quit_now(app: &mut FigApp, ctx: &Context) {
    app.ui.home_view.projects.quit_anyway = true;
    close_current(app, ctx);
}

/// What the unsaved-changes question was answered with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseAnswer {
    /// Save every file with unsaved changes, then close (Save as for a file without a path).
    Save,
    /// Close and lose the changes.
    DontSave,
    /// Keep the window open.
    Cancel,
}

/// The unsaved-changes question when a window closes: Don't Save / Cancel / Save, as the other
/// Craft apps ask it.
pub(crate) fn confirm_close(app: &mut FigApp, ctx: &Context) {
    if std::mem::take(&mut app.ui.save_on_close) {
        save_then_close(app, ctx);
        return;
    }
    // A Save as this question started: once its dialog is answered, closing goes on if the file
    // was saved; cancelled or failed, the window stays open.
    if let Some(uid) = app.ui.close_after_save_as {
        if app.pending_dialog.is_some() {
            return;
        }
        app.ui.close_after_save_as = None;
        // Saved: go on with the other files, then close.
        if app.session.docs.iter().find(|d| d.uid == uid).is_none_or(|d| !needs_copy(&app.session, d)) {
            save_then_close(app, ctx);
        }
        return;
    }
    if !app.ui.confirm_close {
        return;
    }
    let names = app.unsaved();
    if names.is_empty() {
        app.ui.confirm_close = false;
        return;
    }
    if let Some(a) = unsaved_question(ctx, &names) {
        answer_close(app, ctx, a);
    }
}

/// The unsaved-changes question about files `names` (Don't Save / Cancel / Save, as the other
/// Craft apps ask it; Enter answers Save, the dialog's close button Cancel): `None` while it is
/// unanswered.
fn unsaved_question(ctx: &Context, names: &[String]) -> Option<CloseAnswer> {
    let t = crate::theme::Tokens::get(ctx);
    let mut open = true;
    let mut answer = None;
    crate::dialogs::window(tr("Unsaved changes"), ctx).order(egui::Order::Foreground).open(&mut open).show(ctx, |ui| {
        ui.set_width(crate::dialogs::body_width(ctx, 340.0));
        crate::widgets::label(ui, &trf("Unsaved changes in {names}. Save them before closing?", &[("names", &names.join(", "))]), t.text);
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if crate::widgets::button(ui, tr("Don't Save"), false, true).clicked() {
                answer = Some(CloseAnswer::DontSave);
            }
            if crate::widgets::button(ui, tr("Cancel"), false, true).clicked() {
                answer = Some(CloseAnswer::Cancel);
            }
            if crate::widgets::button(ui, tr("Save"), true, true).clicked() {
                answer = Some(CloseAnswer::Save);
            }
        });
        // Save is the default: Enter answers it when no button has the keyboard.
        if answer.is_none() && !crate::a11y::field_focused(ui.ctx()) && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            answer = Some(CloseAnswer::Save);
        }
    });
    if !open {
        answer = Some(CloseAnswer::Cancel);
    }
    answer
}

/// Where closing a tab whose file has unsaved changes is (each step names the file's uid).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabClose {
    /// The unsaved-changes question shows for it.
    Ask(u64),
    /// Save was answered: it saves next frame, once a panel field the click took the keyboard
    /// from has committed what was typed, then the tab closes.
    Save(u64),
    /// Its Save as dialog (a file without a path, or a .fig) is open: the tab closes once the file
    /// is saved, and stays open if the dialog is cancelled or the save fails.
    AfterSaveAs(u64),
}

/// Close tab `i` (its X, a middle click, File ▸ Close tab): at once when its file has no unsaved
/// changes (a branch tab's edits are in its main file already), else after the unsaved-changes
/// question ([`confirm_close_tab`]).
pub(crate) fn ask_close_tab(app: &mut FigApp, i: usize) {
    let Some(d) = app.session.docs.get(i) else { return };
    if d.is_dirty() && d.branch_of.is_none() && !d.hosted {
        app.ui.find = None;
        app.ui.close_tab = Some(TabClose::Ask(d.uid));
    } else {
        app.run("file.close", json!({"index": i}));
    }
}

/// Act on the unsaved-changes question's answer for the tab it asks about: Cancel keeps the tab,
/// Don't Save closes it and drops the changes, Save saves the file next frame, then closes it.
pub(crate) fn answer_close_tab(app: &mut FigApp, ctx: &Context, answer: CloseAnswer) {
    let Some(TabClose::Ask(uid)) = app.ui.close_tab else { return };
    app.ui.close_tab = None;
    match answer {
        CloseAnswer::Cancel => {}
        CloseAnswer::DontSave => {
            if let Some(i) = tab_of(app, uid) {
                app.run("file.close", json!({"index": i, "force": true}));
            }
        }
        CloseAnswer::Save => {
            app.ui.close_tab = Some(TabClose::Save(uid));
            ctx.request_repaint();
        }
    }
}

/// Tab `i` of the session whose file has uid `uid`, if it is still open.
fn tab_of(app: &FigApp, uid: u64) -> Option<usize> {
    app.session.docs.iter().position(|d| d.uid == uid)
}

/// The unsaved-changes question for a closing tab and what its answer starts: Don't Save closes
/// the tab and drops the changes, Cancel keeps it, Save saves the file (Save as for one without a
/// path or saved as .fig) and closes the tab once it is saved.
pub(crate) fn confirm_close_tab(app: &mut FigApp, ctx: &Context) {
    let Some(step) = app.ui.close_tab else { return };
    let (TabClose::Ask(uid) | TabClose::Save(uid) | TabClose::AfterSaveAs(uid)) = step;
    let Some(i) = tab_of(app, uid) else {
        app.ui.close_tab = None;
        return;
    };
    let dirty = app.session.docs.get(i).is_some_and(DocState::is_dirty);
    match step {
        TabClose::Ask(_) if !dirty => {
            // Saved meanwhile: nothing is lost by closing.
            app.ui.close_tab = None;
            app.run("file.close", json!({"index": i}));
        }
        TabClose::Ask(_) => {
            let names: Vec<String> = app.session.docs.get(i).map(|d| d.doc.name.clone()).into_iter().collect();
            if let Some(a) = unsaved_question(ctx, &names) {
                answer_close_tab(app, ctx, a);
            }
        }
        TabClose::Save(_) => {
            app.ui.close_tab = None;
            // Saving acts on the file shown.
            app.session.active = i;
            let native = app.session.docs.get(i).and_then(|d| d.path.as_deref()).is_some_and(|p| {
                !std::path::Path::new(p).extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("fig"))
            });
            if !native {
                app.ui.close_tab = Some(TabClose::AfterSaveAs(uid));
                app.save_as_dialog();
                if app.pending_dialog.is_none() {
                    // No dialog could start: the tab stays open.
                    app.ui.close_tab = None;
                }
                ctx.request_repaint();
                return;
            }
            if app.run("file.save", json!({})).is_some()
                && let Some(i) = tab_of(app, uid)
            {
                app.run("file.close", json!({"index": i}));
            }
        }
        TabClose::AfterSaveAs(_) => {
            if app.pending_dialog.is_some() {
                return;
            }
            app.ui.close_tab = None;
            if !dirty {
                app.run("file.close", json!({"index": i}));
            }
        }
    }
}

/// Act on the unsaved-changes question's answer.
pub(crate) fn answer_close(app: &mut FigApp, ctx: &Context, answer: CloseAnswer) {
    app.ui.confirm_close = false;
    match answer {
        CloseAnswer::Cancel => {}
        CloseAnswer::DontSave => close_current(app, ctx),
        CloseAnswer::Save => {
            app.ui.save_on_close = true;
            ctx.request_repaint();
        }
    }
}

/// Save each file of this window with unsaved changes, then close it. A file without a path (or
/// one saved as .fig, which is never overwritten silently) asks where with Save as, and closing goes
/// on when that dialog saved it ([`confirm_close`]). A save that fails shows why and keeps the
/// window open.
fn save_then_close(app: &mut FigApp, ctx: &Context) {
    let files: Vec<u64> = app.unsaved_files().map(|d| d.uid).collect();
    for uid in files {
        let Some(i) = app.session.docs.iter().position(|d| d.uid == uid) else { continue };
        app.session.active = i;
        let native =
            app.session.docs.get(i).and_then(|d| d.path.as_deref()).is_some_and(|p| {
                !std::path::Path::new(p).extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("fig"))
            });
        if !native {
            app.ui.close_after_save_as = Some(uid);
            app.save_as_dialog();
            if app.pending_dialog.is_none() {
                // No dialog could start: stay open.
                app.ui.close_after_save_as = None;
            }
            ctx.request_repaint();
            return;
        }
        if app.run("file.save", json!({})).is_none() {
            return;
        }
    }
    close_current(app, ctx);
}

/// Before the main window draws: windows asked to close close, closed files leave their windows
/// (a window left with none closes) and the main window shows one of its own files.
pub(crate) fn begin(app: &mut FigApp, ctx: &Context) {
    app.windows.current = 0;
    app.windows.main.track(ctx);
    crate::restore::begin(app, ctx);
    for id in std::mem::take(&mut app.windows.closing) {
        if id == 0 && app.windows.list.is_empty() {
            app.ui.quit = true;
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
            continue;
        }
        let files: Vec<u64> = app.session.docs.iter().filter(|d| app.windows.of(d.uid) == id).map(|d| d.uid).collect();
        for uid in files {
            if let Some(i) = app.session.docs.iter().position(|d| d.uid == uid) {
                let _ = app.session.execute("file.close", &json!({"index": i, "force": true}));
            }
        }
        if id != 0 {
            app.ime.end_viewport(viewport(id));
            app.windows.list.retain(|w| w.id != id);
            continue;
        }
        // The main window takes over another window: its files, panels and place on screen.
        let mut w = app.windows.list.remove(0);
        exchange(app, &mut w.pane);
        if let Some(p) = w.geo.pos {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::OuterPosition(p));
        }
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::InnerSize(w.geo.size));
        app.windows.set_focused(0);
        show_own(app, w.active);
    }
    let open: Vec<u64> = app.session.docs.iter().map(|d| d.uid).collect();
    for w in &mut app.windows.list {
        w.docs.retain(|u| open.contains(u));
    }
    let closed: Vec<u64> = app.windows.list.iter().map(|w| w.id).collect();
    // A restored window whose online files are still on their way waits for them.
    let waiting: Vec<usize> = app.session.restore.joining().map(|(k, _)| k).collect();
    app.windows.list.retain(|w| !w.docs.is_empty() || w.restored.is_some_and(|k| waiting.contains(&k)));
    let list = &app.windows.list;
    app.windows.selection_revisions.retain(|id, _| *id == 0 || list.iter().any(|w| w.id == *id));
    for id in closed {
        if !app.windows.exists(id) {
            // A window left without files is closed: forget its IME context so a later window
            // reusing the viewport identity starts a fresh generation.
            app.ime.end_viewport(viewport(id));
        }
    }
    if !app.windows.exists(app.windows.focused) {
        app.windows.set_focused(0);
    }
    if ctx.input(|i| i.viewport().focused == Some(true)) {
        app.windows.set_focused(0);
    }
    show_own(app, None);
    // What the main window actually presents this frame: a capture identity for the control channel.
    app.observe_presentation();
}

/// After a window drew: when a command showed another window's file (Ctrl+Tab, opening a file
/// open there), that window comes to the front with it. Not when files closed: the session's
/// fallback file isn't a choice.
pub(crate) fn settle(app: &mut FigApp, ctx: &Context, files_before: usize) {
    let Some(uid) = app.session.ds().ok().map(|d| d.uid) else { return };
    let owner = app.windows.of(uid);
    if owner == app.windows.current || app.session.docs.len() < files_before {
        return;
    }
    if owner == 0 {
        app.windows.main_active = Some(uid);
    } else if let Some(w) = app.windows.list.iter_mut().find(|w| w.id == owner) {
        w.active = Some(uid);
    }
    app.windows.set_focused(owner);
    ctx.send_viewport_cmd_to(viewport(owner), ViewportCommand::Focus);
    ctx.request_repaint_of(viewport(owner));
}

/// Something every window shows changed (the preferences, the theme): the others draw again.
pub(crate) fn repaint_others(app: &FigApp, ctx: &Context) {
    for id in std::iter::once(0).chain(app.windows.list.iter().map(|w| w.id)).filter(|id| *id != app.windows.current) {
        ctx.request_repaint_of(viewport(id));
    }
}

/// Keep the other windows open (each draws itself when it needs to). Each asks for the place it
/// was opened at: unchanged, so egui moves and resizes an open window never; the person (or a
/// viewport command) does.
pub(crate) fn show(app: &FigApp, ctx: &Context) {
    for w in &app.windows.list {
        let title = title_of(app.session.docs.iter().find(|d| Some(d.uid) == w.active));
        let mut b = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(w.place.size)
            .with_min_inner_size([800.0, 500.0])
            .with_maximized(w.place.maximized)
            .with_fullscreen(w.place.fullscreen)
            .with_drag_and_drop(true);
        if let Some(p) = w.place.pos {
            b = b.with_position(p);
        }
        b = match w.pane.ui.title_bar {
            TitleBar::Custom => b.with_decorations(false),
            TitleBar::Inset => b.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false),
            TitleBar::Native => b,
        };
        let id = w.id;
        ctx.show_viewport_deferred(viewport(id), b, move |ui, _| {
            let ctx = ui.ctx().clone();
            if with_app(|app| guard(app, &ctx, |app| draw(app, id, ui))).is_none() {
                log::warn!("window {id}: the app is busy or not installed");
            }
        });
    }
}

/// A window's state swapped into the app ([`enter`]) until [`leave`] swaps it back out.
struct Entered {
    id: u64,
    pane: Pane,
    /// The newest open file before: files opened after it are the window's own.
    newest: u64,
}

/// Swap window `id`'s state into the app and show its file; `None` when there is no such window.
fn enter(app: &mut FigApp, id: u64) -> Option<Entered> {
    let k = app.windows.list.iter().position(|w| w.id == id)?;
    app.windows.settle_selection_revision(&app.session);
    let main_active = app.session.ds().ok().map(|d| d.uid);
    let newest = app.session.docs.iter().map(|d| d.uid).max().unwrap_or(0);
    let w = app.windows.list.get_mut(k)?;
    let want = w.active;
    let mut pane = std::mem::take(&mut w.pane);
    exchange(app, &mut pane);
    app.windows.current = id;
    app.windows.main_active = main_active;
    show_own(app, want);
    app.observe_presentation();
    Some(Entered { id, pane, newest })
}

/// Files the entered window opened are its own.
fn adopt(app: &mut FigApp, e: &Entered) {
    let new: Vec<u64> = app.session.docs.iter().map(|d| d.uid).filter(|u| *u > e.newest && app.windows.of(*u) == 0).collect();
    if let Some(w) = app.windows.list.iter_mut().find(|w| w.id == e.id) {
        w.docs.extend(new);
    }
}

/// Swap the entered window's state back out (with where it is on screen, when it drew: `ctx`) and
/// the main window's back in.
fn leave(app: &mut FigApp, mut e: Entered, ctx: Option<&Context>) {
    app.windows.settle_selection_revision(&app.session);
    let shown = app.session.ds().ok().map(|d| d.uid).filter(|u| app.windows.of(*u) == e.id);
    exchange(app, &mut e.pane);
    if let Some(w) = app.windows.list.iter_mut().find(|w| w.id == e.id) {
        w.active = shown.or(w.active);
        if let Some(ctx) = ctx {
            w.geo.track(ctx);
            w.geo.settle(ctx);
        }
        w.pane = e.pane;
    }
    app.windows.current = 0;
    let main_active = app.windows.main_active.take();
    show_own(app, main_active);
    app.observe_presentation();
}

impl Windows {
    /// Windows whose pane holds synthetic input not yet taken by a frame (hidden windows still
    /// need a forced paint for it).
    pub(crate) fn pending_input_viewports(&self) -> Vec<ViewportId> {
        self.list.iter().filter(|w| !w.pane.control_input.is_empty()).map(|w| viewport(w.id)).collect()
    }
}

/// Run `f` as window `id` (0: the main window) outside its frame, with its state swapped in as
/// while it draws; `None` when there is no such window. For a window that draws nothing now
/// (minimized, or occluded: behind other windows or on another Space).
pub(crate) fn as_window<R>(app: &mut FigApp, id: u64, f: impl FnOnce(&mut FigApp) -> R) -> Option<R> {
    if id == 0 {
        // Between frames the app holds the main window's state.
        return Some(f(app));
    }
    let e = enter(app, id)?;
    let r = f(app);
    adopt(app, &e);
    leave(app, e, None);
    Some(r)
}

/// Run `f` as the window that last had the focus, outside its frame: what a menu outside the
/// windows (the macOS menu bar) acts on and shows. A file of another window it shows comes to the
/// front in that window, as after a frame.
pub fn as_focused<R>(app: &mut FigApp, ctx: &Context, f: impl FnOnce(&mut FigApp) -> R) -> Option<R> {
    let id = if app.windows.exists(app.windows.focused) { app.windows.focused } else { 0 };
    let files_before = app.session.docs.len();
    if id == 0 {
        let before = app.session.ds().ok().map(|d| d.uid);
        let r = f(app);
        settle(app, ctx, files_before);
        // Another window's file went to that window: the main window keeps the tab it showed.
        if !app.session.ds().is_ok_and(|d| app.shows(d.uid)) {
            show_own(app, before);
            app.observe_presentation();
        }
        return Some(r);
    }
    let e = enter(app, id)?;
    let r = f(app);
    adopt(app, &e);
    settle(app, ctx, files_before);
    leave(app, e, None);
    Some(r)
}

/// One frame of window `id`, with its state swapped in.
pub(crate) fn draw(app: &mut FigApp, id: u64, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let files_before = app.session.docs.len();
    let prefs = app.session.prefs.clone();
    let Some(e) = enter(app, id) else { return };
    if ctx.input(|i| i.viewport().focused == Some(true)) {
        app.windows.set_focused(id);
    }
    on_close_request(app, &ctx);
    // The root window's `App::logic` owns app-global background work (control queues, autosave,
    // live, background completions); a child must not repeat that once per visible window. But the
    // UI setup a frame needs (theme and `ui.dark`, language, fonts, zoom plan, render worker) is
    // per viewport: `App::ui` only runs for the root, so the child does it here.
    // Within the swap, so a panic leaves every window its own state.
    guard(app, &ctx, |app| {
        app.viewport_setup(&ctx);
        app.frame(ui)
    });
    quit_key(&ctx);
    app.end_input_frame(&ctx);
    adopt(app, &e);
    settle(app, &ctx, files_before);
    if app.session.prefs != prefs {
        // This window too (see the root's frame): the next frame applies the preference.
        ctx.request_repaint();
        repaint_others(app, &ctx);
    }
    leave(app, e, Some(&ctx));
    app.wake_for_widget_timers(&ctx);
}
