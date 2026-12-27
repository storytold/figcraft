//! Home ▸ Online ▸ Files on a server… (#2496): with the key of a server you run, every file it
//! keeps (`collab.serverFiles`), those published with the key included, each with Remove from
//! server…, which asks first in the section's own confirmation and then deletes the file as the
//! server's operator (`collab.manageFile` with the key). The key stays in this window only: it is
//! never saved, and goes nowhere but its server.

use egui::{Id, Ui};
use figcraft_engine::live::with_key;
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::i18n::tr;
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
    /// What the server listed (`collab.serverFiles`' files), once asked.
    files: Option<Vec<Value>>,
    /// The keyboard goes to the address field on the next frame.
    focus: bool,
}

/// Open the window on the server in Preferences, with the key entered for it in Share, if any.
pub fn open(app: &mut FigApp) {
    let server = app.session.prefs.publish_server.trim().to_string();
    let key = app.ui.live.share_key.as_ref().filter(|(at, _)| *at == server).map(|(_, k)| k.clone()).unwrap_or_default();
    app.ui.online.server_files = Some(ServerFiles { server, key, files: None, focus: true });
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
    if open {
        app.ui.online.server_files = Some(w);
    } else {
        app.cancel_background(LIST);
    }
    if acts.list && !server.is_empty() && !key.is_empty() {
        let done: crate::Done = Box::new(|app, _, v| {
            if let Some(w) = app.ui.online.server_files.as_mut() {
                w.files = Some(v["files"].as_array().cloned().unwrap_or_default());
            }
        });
        app.run_background(ctx, LIST, json!({"server": server, "key": key}), done);
    }
    if let Some((file, name)) = acts.remove {
        app.ui.online.remove = Some((with_key(&server, &key), file, name));
    }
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
    if std::mem::take(&mut w.focus) {
        resp.request_focus();
    }
    widgets::label(ui, tr("Server key"), t.text_secondary);
    if let Some(key) = widgets::secret_field_named(ui, Id::unique("server_files_key"), &w.key, W, tr("Server key")) {
        w.key = key;
        acts.list = ui.input(|i| i.key_pressed(egui::Key::Enter));
    }
    let ready = !w.server.trim().is_empty() && !w.key.trim().is_empty() && !asking;
    acts.list = (acts.list || widgets::button(ui, tr("Show files"), true, ready).clicked()) && ready;
    if asking {
        widgets::label(ui, tr("Asking the server…"), t.text_secondary);
    }
    match &w.files {
        Some(files) if files.is_empty() => widgets::label(ui, tr("No files on this server"), t.text_secondary),
        Some(files) => {
            egui::ScrollArea::vertical().id_salt("server_files").max_height(280.0).show(ui, |ui| {
                let names = super::online::FileNames::new(files.iter().map(name_and_id));
                for f in files {
                    acts.remove = row(ui, t, f, &names).or(acts.remove.take());
                }
            });
        }
        None => {}
    }
    acts
}

fn name_and_id(f: &Value) -> (&str, &str) {
    (f["name"].as_str().unwrap_or_default(), f["file"].as_str().unwrap_or_default())
}

/// One file: its name, who is in it and when it changed, and Remove from server… (clicked: its
/// id and name).
fn row(ui: &mut Ui, t: &Tokens, f: &Value, names: &super::online::FileNames<'_>) -> Option<(String, String)> {
    let (name, file) = name_and_id(f);
    let identity = names.identity(name, file, f["created"].as_u64().unwrap_or_default(), f["bytes"].as_u64().unwrap_or_default());
    let detail = crate::home::online::activity(f["updated"].as_u64().unwrap_or_default(), f["people"].as_u64().unwrap_or_default());
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width(W * 0.58);
            ui.label(egui::RichText::new(name).font(semibold(12.0)).color(t.text));
            if let Some(id) = &identity {
                widgets::label(ui, id, t.text_secondary);
            }
            widgets::label(ui, &detail, t.text_secondary);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = tr("Remove from server…");
            let remove = widgets::button(ui, label, false, true);
            if let Some(id) = &identity {
                a11y::named_button(&remove, &format!("{label} {name}, {id}"));
            }
            remove.clicked().then(|| (file.to_string(), name.to_string()))
        })
        .inner
    })
    .inner
}

/// The window's state for `ui.inspect`: never the key.
pub fn inspect(app: &FigApp) -> Value {
    app.ui.online.server_files.as_ref().map_or(Value::Null, |w| {
        json!({
            "server": figcraft_engine::online::server_host(&w.server),
            "hasKey": !w.key.trim().is_empty(),
            "files": w.files.as_ref().map(|f| f.iter().map(|f| json!({"file": f["file"], "name": f["name"]})).collect::<Vec<_>>()),
            "asking": app.session.waiting_for(LIST),
        })
    })
}

#[test]
fn duplicate_names_are_distinct_before_removal_and_confirmation_shows_the_full_id() {
    use crate::live_tests::has_text;
    use crate::online_tests::{SERVER, click, harness, open};

    let (mut h, _) = harness(vec![]);
    h.app.session.prefs.publish_server = SERVER.into();
    open(&mut h);
    self::open(&mut h.app);
    let list = h.app.ui.online.server_files.as_mut().unwrap();
    list.files = Some(
        ["one23456long", "two23456long"]
            .map(|file| {
                json!({
                    "name":"Poster", "file":file, "created":1_791_800_000, "updated":1_791_800_000, "bytes":900, "people":0
                })
            })
            .into(),
    );
    let shapes = h.frames(3);
    let labels = crate::live_tests::texts(&shapes);
    for prefix in ["one23456", "two23456"] {
        assert!(labels.iter().any(|(t, _, _)| t.contains(prefix) && t.contains("Created 2026-10-12") && t.contains("900 B")));
    }
    let shapes = click(&mut h, &shapes, "Remove from server…");
    assert!(has_text(&shapes, "File ID: one23456long"));
}
