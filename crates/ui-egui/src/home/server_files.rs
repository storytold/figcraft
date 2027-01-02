//! Home ▸ Online ▸ Files on a server… (#2496): with the key of a server you run, every file it
//! keeps (`collab.serverFiles`), those published with the key included, each with Remove from
//! server…, which asks first in the section's own confirmation and then deletes the file as the
//! server's operator (`collab.manageFile` with the key). The key stays in this window only: it is
//! never saved, and goes nowhere but its server.

use crate::controls::EditorUi as _;
use egui::{Id, Ui};
use figcraft_engine::live::with_key;
use serde_json::{Value, json};

use super::home_recents::SortKey;
use crate::FigApp;
use crate::a11y;
use crate::i18n::{tr, trn};
use crate::theme::{Tokens, semibold};
use crate::widgets;

const LIST: &str = "collab.serverFiles";

/// The window's width.
const W: f32 = 420.0;

/// The Files on a server window (open when `Some`).
#[derive(Default)]
pub struct ServerFiles {
    pub server: String,
    key: String,
    active_only: bool,
    /// What the server listed (`collab.serverFiles`' files), once asked.
    files: Option<Vec<Value>>,
    query: String,
    /// None until the operator changes the default order (most recently modified first).
    sort: Option<SortKey>,
    /// The keyboard goes to the address field on the next frame.
    focus: bool,
}

fn sort_files(files: &mut [Value], key: SortKey) {
    match key {
        SortKey::Name => files.sort_by_cached_key(|f| f["name"].as_str().unwrap_or_default().to_lowercase()),
        SortKey::Created => files.sort_by_key(|f| std::cmp::Reverse(f["created"].as_u64())),
        SortKey::Modified => files.sort_by_key(|f| std::cmp::Reverse(f["updated"].as_u64())),
    }
}

/// Open the window on the server in Preferences, with the key entered for it in Share, if any.
pub fn open(app: &mut FigApp) {
    let server = app.session.prefs.publish_server.trim().to_string();
    let key = app.ui.live.share_key.as_ref().filter(|(at, _)| *at == server).map(|(_, k)| k.clone()).unwrap_or_default();
    app.ui.online.server_files = Some(ServerFiles { server, key, focus: true, ..Default::default() });
}

/// File `file` was removed from the server: its row goes.
pub fn removed(app: &mut FigApp, file: &str) {
    if let Some(files) = app.ui.online.server_files.as_mut().and_then(|w| w.files.as_mut()) {
        files.retain(|f| f["file"] != file);
    }
}

/// What the user did in the window this frame.
#[derive(Default)]
struct Acts {
    list: bool,
    target_changed: bool,
    /// Remove from server… on this file: (id, name).
    remove: Option<(String, String)>,
}

pub fn dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut w) = app.ui.online.server_files.take() else { return };
    let t = Tokens::get(ctx);
    let asking = app.session.waiting_for(LIST);
    let mut open = true;
    let mut acts = Acts::default();
    crate::dialogs::window(tr("Files on a server"), ctx).id(Id::unique("Files on a server")).open(&mut open).show(ctx, |ui| {
        acts = body(ui, &t, &mut w, asking);
    });
    // Escape closes it, unless the removal it asked about is in front.
    open &= app.ui.online.remove.is_some() || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let (server, key) = (w.server.trim().to_string(), w.key.trim().to_string());
    if let Some((file, name)) = acts.remove {
        let listing = w.files.as_deref().unwrap_or_default().iter().find(|f| f["file"] == file);
        if let Some(f) = listing {
            app.ui.online.remove = Some(super::online::Removal::new(with_key(&server, &key), file, name, removal_details(f)));
        }
    }
    if open {
        app.ui.online.server_files = Some(w);
    }
    if !open || acts.target_changed {
        app.cancel_background(LIST);
    }
    if acts.list && !server.is_empty() && !key.is_empty() {
        let done: crate::Done = Box::new(|app, _, v| {
            if let Some(w) = app.ui.online.server_files.as_mut() {
                w.query.clear();
                let mut files = v["files"].as_array().cloned().unwrap_or_default();
                sort_files(&mut files, w.sort.unwrap_or(SortKey::Modified));
                w.files = Some(files);
            }
        });
        app.run_background(ctx, LIST, json!({"server": server, "key": key}), done);
    }
}

/// Only the metadata the server supplied. In particular a missing date is not 1970.
fn removal_details(f: &Value) -> Vec<String> {
    use crate::i18n::trf;
    use figcraft_engine::live::utc_date;
    let mut details = Vec::new();
    if let Some(created) = f["created"].as_u64() {
        details.push(trf("Created {when}", &[("when", &utc_date(created))]));
    }
    if let Some(updated) = f["updated"].as_u64() {
        details.push(trf("Changed {date}", &[("date", &utc_date(updated))]));
    }
    if let Some(bytes) = f["bytes"].as_u64() {
        details.push(crate::dialogs::plugins_ui::size(bytes));
    }
    details
}

fn body(ui: &mut Ui, t: &Tokens, w: &mut ServerFiles, asking: bool) -> Acts {
    let mut acts = Acts::default();
    ui.set_width(W);
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    widgets::label(
        ui,
        tr(
            "With the key of a server you run, see every file on it, those published with the key included. Stop sharing keeps a file on the server; Remove from server deletes it for everyone.",
        ),
        t.text_secondary,
    );
    widgets::label(ui, tr("Server address"), t.text_secondary);
    let resp = widgets::text_input(ui, Id::unique("server_files_server"), &mut w.server, W, "wss://server/");
    // The address may carry the key: it isn't read out.
    a11y::text(&resp, tr("Server address"), "");
    acts.target_changed = resp.changed();
    if std::mem::take(&mut w.focus) {
        resp.request_focus();
    }
    widgets::label(ui, tr("Server key"), t.text_secondary);
    if let Some(key) = widgets::secret_field_named(ui, Id::unique("server_files_key"), &w.key, W, tr("Server key")) {
        acts.target_changed |= key != w.key;
        w.key = key;
        acts.list = ui.input(|i| i.key_pressed(egui::Key::Enter));
    }
    // A removal can only refer to the listing for the address and key still displayed.
    if acts.target_changed {
        w.files = None;
    }
    let ready = !w.server.trim().is_empty() && !w.key.trim().is_empty() && !asking;
    acts.list = (acts.list || widgets::button(ui, tr("Show files"), true, ready).clicked()) && ready;
    if let Some(files) = w.files.as_deref().filter(|files| !files.is_empty()) {
        activity(ui, t, files, &mut w.active_only);
    }
    if asking {
        widgets::label(ui, tr("Asking the server…"), t.text_secondary);
    }
    match &mut w.files {
        Some(files) if files.is_empty() => widgets::label(ui, tr("No files on this server"), t.text_secondary),
        Some(files) => {
            let label = tr("Search server files");
            let search = widgets::text_input(ui, Id::unique("server_files_search"), &mut w.query, W, label);
            if !w.query.is_empty()
                && (search.has_focus() || search.lost_focus())
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                w.query.clear();
                search.request_focus();
            }
            a11y::text(&search, label, &w.query);
            let labels = SortKey::ALL.map(|k| tr(k.label()));
            let active = SortKey::ALL.iter().position(|k| *k == w.sort.unwrap_or(SortKey::Modified)).unwrap_or_default();
            if let Some(key) = widgets::start_segmented_text(ui, &labels, active).and_then(|i| SortKey::ALL.get(i).copied()) {
                sort_files(files, key);
                w.sort = Some(key);
            }
            let query = w.query.trim().to_lowercase();
            let filtered;
            let files = if query.is_empty() {
                files.as_slice()
            } else {
                filtered =
                    files.iter().filter(|f| f["name"].as_str().is_some_and(|s| s.to_lowercase().contains(&query))).cloned().collect::<Vec<_>>();
                let count = trn("{n} files", filtered.len(), &[]);
                a11y::announce(&ui.label(egui::RichText::new(&count).color(t.text_secondary)), &count);
                filtered.as_slice()
            };
            egui::ScrollArea::vertical().id_salt("server_files").max_height(280.0).show(ui, |ui| {
                for f in files {
                    if w.active_only && connections(f) == 0 {
                        continue;
                    }
                    acts.remove = row(ui, t, f).or(acts.remove.take());
                }
            });
        }
        None => {}
    }
    acts
}

fn connections(file: &Value) -> u64 {
    file["people"].as_u64().unwrap_or_default()
}

/// A file is active while at least one client is in it. The same person can be in several
/// files, so count connections, not distinct people.
fn counts(files: &[Value]) -> (usize, u64) {
    files.iter().map(connections).filter(|n| *n != 0).fold((0, 0), |(active, total), n| (active + 1, total.saturating_add(n)))
}

fn activity(ui: &mut Ui, t: &Tokens, files: &[Value], active_only: &mut bool) {
    use crate::i18n::trf;
    let (active, total) = counts(files);
    let status =
        trf("Last check · Active files {active}/{files} · Connections {total}", &[("active", &active), ("files", &files.len()), ("total", &total)]);
    a11y::announce(&ui.caption(egui::RichText::new(&status).color(t.text_secondary)), &status);
    if widgets::checkbox(ui, *active_only, tr("Active sessions only")) {
        *active_only = !*active_only;
    }
    if *active_only && active == 0 {
        widgets::label(ui, tr("No active sessions"), t.text_secondary);
    }
}

/// One file: its name, who is in it and when it changed, and Remove from server… (clicked: its
/// id and name).
fn row(ui: &mut Ui, t: &Tokens, f: &Value) -> Option<(String, String)> {
    let (file, name) = (f["file"].as_str().unwrap_or_default(), f["name"].as_str().unwrap_or_default());
    let detail = crate::home::online::activity(f["updated"].as_u64().unwrap_or_default(), f["people"].as_u64().unwrap_or_default());
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.caption(egui::RichText::new(name).font(semibold(12.0)).color(t.text));
            widgets::label(ui, &detail, t.text_secondary);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            widgets::button(ui, tr("Remove from server…"), false, true).clicked().then(|| (file.to_string(), name.to_string()))
        })
        .inner
    })
    .inner
}

/// The window's state for `ui.inspect`: never the key.
pub fn inspect(app: &FigApp) -> Value {
    app.ui.online.server_files.as_ref().map_or(Value::Null, |w| {
        let mut state = json!({
            "server": figcraft_engine::online::server_host(&w.server),
            "hasKey": !w.key.trim().is_empty(),
            "files": w.files.as_ref().map(|f| f.iter().map(|f| json!({"file": f["file"], "name": f["name"]})).collect::<Vec<_>>()),
            "asking": app.session.waiting_for(LIST),
        });
        if let Some(files) = &w.files {
            let (active, total) = counts(files);
            state["activity"] = json!({"activeFiles":active,"connections":total,"activeOnly":w.active_only});
        }
        state
    })
}
