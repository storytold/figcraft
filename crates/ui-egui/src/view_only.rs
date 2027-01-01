//! A window that only presents: the browser build opened from an address that names a prototype
//! file on its own site (`#present=<file>`) shows that file's prototype full-window, with no editor
//! behind it. The file opens as a dropped one does (its card shows while it downloads), then the
//! presenter starts at the frame the address names (else where Present starts). The presenter has
//! no Close, and Escape and Cmd/Ctrl+W do nothing; nothing it offers changes the file (no device or
//! responsive choice, no comments). Until there is something to present the window says why.
//!
//! An embed ([`embed`]: the browser build at `<web>embed#join=<view link>`, framed by another
//! page) joins the file behind a view link instead, and refuses any other link. It shows the
//! file's canvas with no tabs, toolbar or panels (on the layer the link names, unselected), or
//! with `#play` its prototype, as above. Either follows every edit made in the file.

use crate::controls::EditorUi as _;
use egui::Ui;
use figcraft_engine::live::{Access, SessionId, Status};
use serde_json::json;

use crate::i18n::{in_english, tr, trf};
use crate::pending_open::PendingOpen;
use crate::theme::{Tokens, regular};
use crate::{FigApp, ReadFuture};

/// The view-only window's state (the window only presents while `FigApp::ui.view_only` is set).
#[derive(Debug, Default)]
pub struct ViewOnly {
    /// The file's name.
    name: String,
    /// The frame the address names to start at, as given.
    start: Option<String>,
    /// The presenter was started (an embed's canvas: shown).
    presented: bool,
    /// Why there is nothing to present.
    note: Option<Note>,
    /// An embed: the file comes from a join, not a download.
    embed: Option<Embed>,
}

/// A text the window shows, with the English the control channel reads.
#[derive(Debug, Clone)]
struct Note {
    shown: String,
    english: String,
}

impl Note {
    fn new<S: Into<String>>(text: impl Fn() -> S) -> Self {
        Self { shown: text().into(), english: in_english(|| text().into()) }
    }
}

/// An embed's join, and what it shows.
#[derive(Debug)]
struct Embed {
    session: SessionId,
    /// The file's canvas (else its prototype).
    canvas: bool,
    /// The layer the link selected to zoom to was let go, once the canvas was fitted to it.
    settled: bool,
}

impl ViewOnly {
    /// For `ui.inspect`: the file, and why there is nothing to present (`null` while there is).
    pub fn inspect(&self) -> serde_json::Value {
        json!({ "file": self.name, "note": self.note.as_ref().map(|n| &n.english) })
    }
}

/// Make the window view only and open the file `name`, whose contents `read` brings, to present
/// it from frame `start` (a layer id; `None`: where Present starts).
pub fn open(app: &mut FigApp, name: &str, read: ReadFuture, start: Option<String>) {
    app.ui.home = false;
    app.ui.present_view = crate::present::PresentView::default();
    app.ui.pending_opens.push(PendingOpen {
        label: name.to_string(),
        params: json!({ "name": name }),
        command: "file.open",
        target: None,
        read: Some(read),
        opened: None,
    });
    app.ui.view_only = Some(ViewOnly { name: name.to_string(), start: start.filter(|s| !s.trim().is_empty()), ..ViewOnly::default() });
}

/// Make the window an embed of the file behind the view link `link`: its canvas, or with `play`
/// its prototype from frame `start` (a layer id; `None`: where Present starts). The link is joined
/// at once, without the Join dialog: the page that framed this one chose it, and only a view link
/// is kept (see [`begin`]). Without a link the window only says so: an embed never becomes the
/// editor.
pub fn embed(app: &mut FigApp, link: Option<&str>, play: bool, start: Option<String>) {
    app.ui.home = false;
    app.ui.present_view = crate::present::PresentView::default();
    let link = link.map(str::trim).filter(|l| !l.is_empty());
    let session = link.and_then(|link| app.run("collab.join", json!({ "link": link }))).and_then(|j| j["session"].as_u64());
    let note = match (link, session) {
        (None, _) => Some(Note::new(|| tr("This address names no file to show."))),
        // `collab.join` said why it can't (shown as an error too).
        (Some(_), None) => Some(Note::new(|| tr("Couldn't open the embedded file."))),
        _ => None,
    };
    app.ui.view_only = Some(ViewOnly {
        start: start.filter(|s| !s.trim().is_empty()),
        note,
        embed: session.map(|session| Embed { session, canvas: !play, settled: false }),
        ..ViewOnly::default()
    });
}

/// An embed showing its file's canvas: once the file is in front, the editor draws it with its
/// interface hidden (it can't be shown again), no tabs, and only looking around on the canvas
/// ([`crate::canvas`]). Lets go of the layer the link selected once the canvas, sized, was fitted
/// to it.
pub fn canvas(app: &mut FigApp) -> bool {
    begin(app);
    let Some(ViewOnly { presented: true, note: None, embed: Some(e), .. }) = app.ui.view_only.as_ref() else { return false };
    let (session, settled) = (e.session, e.settled);
    let in_front = e.canvas && app.session.ds().is_ok_and(|d| app.session.live.get(session).is_some_and(|l| l.doc_uid == Some(d.uid)));
    if !in_front {
        return false;
    }
    // Nothing but the canvas: no presenter started from the keyboard either.
    app.ui.present = None;
    if let Ok(ds) = app.session.ds_mut() {
        ds.view.ui_hidden = true;
        // The canvas's first sizing zooms to the selection the link made (and clears this flag).
        if settled || ds.fit_selection_when_sized {
            return true;
        }
        ds.selection.clear();
    }
    if let Some(e) = app.ui.view_only.as_mut().and_then(|v| v.embed.as_mut()) {
        e.settled = true;
    }
    true
}

/// Where an embed's join is: `Ok(true)` once its file is here with a view link, `Ok(false)` on
/// its way, else why it shows nothing. A link that could change the file is left at once: a page
/// that frames this one must not get a way to edit.
fn joined(app: &mut FigApp, session: SessionId) -> Result<bool, Note> {
    let Some(live) = app.session.live.get(session) else { return Err(Note::new(|| tr("The embedded file isn't open any more."))) };
    if let Status::Failed { reason } = &live.status {
        return Err(Note::new(|| crate::live::failure_text(reason)));
    }
    if !live.syncing() {
        return Ok(false);
    }
    if live.info.as_ref().map(|i| i.access) != Some(Access::View) {
        app.run("collab.leave", json!({ "session": session }));
        return Err(Note::new(|| tr("Only a view link can be embedded: this link could change the file.")));
    }
    Ok(true)
}

/// The view-only window's frame: the presenter once the file is open, else why there is none.
pub fn show(app: &mut FigApp, ui: &mut Ui) {
    begin(app);
    // Why there is nothing to show comes first: a session that ended stops what it played.
    if app.ui.view_only.as_ref().is_some_and(|v| v.note.is_some()) {
        app.ui.present = None;
    }
    if app.ui.present.is_some() {
        crate::present::show(app, ui);
        return;
    }
    let t = Tokens::get(ui.ctx());
    let note = app.ui.view_only.as_ref().and_then(|v| {
        v.note.as_ref().map(|n| n.shown.clone()).or_else(|| v.embed.as_ref().filter(|_| !v.presented).map(|_| tr("Opening the file…").to_string()))
    });
    egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
        if let Some(note) = note {
            ui.centered_and_justified(|ui| ui.caption(egui::RichText::new(note).font(regular(14.0)).color(t.text_secondary)));
        }
    });
}

/// Once the file is open: start the presenter (once; an embed's canvas: show it), or note why it
/// can't be. An embed notes too when its session ends.
fn begin(app: &mut FigApp) {
    let Some(v) = app.ui.view_only.as_ref() else { return };
    if v.note.is_some() || !app.ui.pending_opens.is_empty() {
        return;
    }
    let canvas = v.embed.as_ref().is_some_and(|e| e.canvas);
    if let Some(session) = v.embed.as_ref().map(|e| e.session) {
        match joined(app, session) {
            Ok(true) => {}
            Ok(false) => return,
            Err(note) => {
                if let Some(v) = app.ui.view_only.as_mut() {
                    v.note = Some(note);
                }
                return;
            }
        }
    }
    let Some(v) = app.ui.view_only.as_ref() else { return };
    if v.presented && (canvas || app.ui.present.is_some()) {
        return;
    }
    let note = if v.presented {
        // The presenter stopped: the file has no frame left to show.
        Some(Note::new(|| tr("Nothing to present.")))
    } else if app.session.ds().is_err() {
        Some(Note::new(|| trf("Couldn't open {name}.", &[("name", &v.name)])))
    } else if canvas {
        None
    } else {
        let start = v.start.clone();
        present(app, start.as_deref()).err()
    };
    if let Some(v) = app.ui.view_only.as_mut() {
        v.presented = true;
        v.note = note;
    }
}

/// Present the open file from frame `start`, else (none given, or not a frame of the file) from
/// where Present starts; why it can't be presented at all.
fn present(app: &mut FigApp, start: Option<&str>) -> Result<(), Note> {
    let from = start.and_then(|s| figcraft_engine::params::id_of(&json!(s.trim())));
    let started = from.is_some_and(|id| app.session.execute("proto.present", &json!({ "start": id })).is_ok());
    if let Some(start) = start.filter(|_| !started) {
        app.show_error_tr(|| trf("Frame {start} isn't in this file: presenting from the start.", &[("start", &start)]));
    }
    let result = if started { Ok(()) } else { app.session.execute("proto.present", &json!({})).map(|_| ()) };
    app.handle_ui_requests();
    result.map_err(|e| {
        let why = e.to_string();
        Note::new(|| trf("Nothing to present: {why}", &[("why", &why)]))
    })
}

/// Why the file `file` (as the address gives it) isn't opened: it isn't on this site.
pub fn elsewhere(file: &str) -> String {
    trf("Only a file on this site can be presented: {file}", &[("file", &file)])
}

/// Why the file `name` didn't arrive: `why` (the site's answer, or the browser's error).
pub fn not_downloaded(name: &str, why: &str) -> String {
    trf("Couldn't download {name}: {why}", &[("name", &name), ("why", &why)])
}
