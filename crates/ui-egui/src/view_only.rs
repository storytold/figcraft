//! A window that only presents: the browser build opened from an address that names a prototype
//! file on its own site (`#present=<file>`) shows that file's prototype full-window, with no editor
//! behind it. The file opens as a dropped one does (its card shows while it downloads), then the
//! presenter starts at the frame the address names (else where Present starts). The presenter has
//! no Close, and Escape and Cmd/Ctrl+W do nothing; nothing it offers changes the file (no device or
//! responsive choice, no comments). Until there is something to present the window says why.

use egui::Ui;
use serde_json::json;

use crate::i18n::{tr, trf};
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
    /// The presenter was started.
    presented: bool,
    /// Why there is nothing to present.
    note: Option<String>,
}

impl ViewOnly {
    /// For `ui.inspect`: the file, and why there is nothing to present (`null` while there is).
    pub fn inspect(&self) -> serde_json::Value {
        json!({ "file": self.name, "note": self.note })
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

/// The view-only window's frame: the presenter once the file is open, else why there is none.
pub fn show(app: &mut FigApp, ui: &mut Ui) {
    begin(app);
    if app.ui.present.is_some() {
        crate::present::show(app, ui);
        return;
    }
    let t = Tokens::get(ui.ctx());
    let note = app.ui.view_only.as_ref().and_then(|v| v.note.clone());
    egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.canvas)).show(ui, |ui| {
        if let Some(note) = note {
            ui.centered_and_justified(|ui| ui.label(egui::RichText::new(note).font(regular(14.0)).color(t.text_secondary)));
        }
    });
}

/// Once the file is open: start the presenter (once), or note why it can't be.
fn begin(app: &mut FigApp) {
    let Some(v) = app.ui.view_only.as_ref() else { return };
    if v.note.is_some() || !app.ui.pending_opens.is_empty() || (v.presented && app.ui.present.is_some()) {
        return;
    }
    let note = if v.presented {
        // The presenter stopped: the file has no frame left to show.
        Some(tr("Nothing to present.").to_string())
    } else if app.session.ds().is_err() {
        Some(trf("Couldn't open {name}.", &[("name", &v.name)]))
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
fn present(app: &mut FigApp, start: Option<&str>) -> Result<(), String> {
    let from = start.and_then(|s| figcraft_engine::params::id_of(&json!(s.trim())));
    let started = from.is_some_and(|id| app.session.execute("proto.present", &json!({ "start": id })).is_ok());
    if let Some(start) = start.filter(|_| !started) {
        app.show_error(trf("Frame {start} isn't in this file: presenting from the start.", &[("start", &start)]));
    }
    let result = if started { Ok(()) } else { app.session.execute("proto.present", &json!({})).map(|_| ()) };
    app.handle_ui_requests();
    result.map_err(|e| {
        let why = e.to_string();
        trf("Nothing to present: {why}", &[("why", &why)])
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
