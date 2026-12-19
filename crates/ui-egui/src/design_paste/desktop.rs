use super::{FigApp, STANDARD, Value, finish, tr};
use base64::Engine as _;
use figcraft_doc::NodeId;
use figcraft_engine::{
    cmd::edit::design_images::{self, MAX_BYTES, MAX_COUNT, MAX_TOTAL},
    file_access,
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, channel},
};

const TOKEN: &str = "clipboard-image-access";
pub(super) static CACHE_WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub(super) const CACHE: &str = "clipboard-images";
const SETUP: &str = "To download missing fills, enter a read-only access token under Preferences → Clipboard images.";

#[derive(Default)]
pub(crate) struct State {
    draft: String,
    pending: Option<Pending>,
    pub(super) appearances: Option<super::appearances::Pending>,
}

struct Pending {
    uid: u64,
    revision: u64,
    page: NodeId,
    selection: Vec<NodeId>,
    clipboard_generation: u64,
    window: u64,
    params: Value,
    text: String,
    result: Receiver<Fetch>,
}

type Fetch = (Value, Value, Option<&'static str>);

pub(super) fn start(
    app: &mut FigApp,
    dir: Option<PathBuf>,
    source: figcraft_engine::cmd::edit::DesignClipboardMetadata,
    bytes: Vec<u8>,
    params: Value,
    text: String,
) {
    // A brand-new profile needs neither preflight nor a worker for ordinary vector-only paste.
    if source.images.is_empty()
        && dir
            .as_ref()
            .is_none_or(|d| !d.join(CACHE).join(&source.file).is_dir() && !d.join(TOKEN).is_file() && !super::appearances::folder(d).is_dir())
    {
        return finish(app, params, text, Some(SETUP));
    }
    if app.design_paste.pending.is_some() {
        app.toast(tr("A design paste is still loading images."));
        return;
    }
    let Ok(doc) = app.session.ds() else { return finish(app, params, text, None) };
    let window = app.windows.current;
    let (send, result) = channel();
    let pending = Pending {
        uid: doc.uid,
        revision: doc.revision,
        page: doc.page,
        selection: doc.selection.clone(),
        clipboard_generation: app.session.clipboard.layers_generation,
        window,
        params,
        text,
        result,
    };
    let ctx = app.ui_context.clone();
    let started = std::thread::Builder::new().name("clipboard-images".into()).spawn(move || {
        let result = read_fills(dir.as_deref(), &source, &bytes);
        let _ = send.send(result);
        if let Some(ctx) = ctx {
            ctx.request_repaint_of(crate::windows::viewport(window));
        }
    });
    if started.is_err() {
        return finish(app, pending.params, pending.text, Some("The image loader could not start."));
    }
    app.design_paste.pending = Some(pending);
    app.toast(tr("Loading images for pasted layers…"));
}

pub(crate) fn poll(app: &mut FigApp) {
    let Some(p) = &app.design_paste.pending else {
        super::appearances::poll(app);
        return;
    };
    if !app.windows.exists(p.window) || !app.session.docs.iter().any(|d| d.uid == p.uid) {
        app.design_paste.pending = None;
        return super::appearances::poll(app);
    }
    if app.windows.current != p.window {
        return super::appearances::poll(app);
    }
    if app.control_synthetic || app.session.ds().is_ok_and(|d| d.interaction.is_some() || d.text_preview.is_some()) {
        return;
    }
    let result = match p.result.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => (Value::Null, Value::Null, Some("The image loader stopped unexpectedly.")),
    };
    let Some(mut p) = app.design_paste.pending.take() else { return };
    // Never insert late layers into a different file, selection, page, or undo history. The
    // completed paste goes through the normal engine command once, pixels included in its undo.
    if !app.session.ds().is_ok_and(|d| (d.uid, d.revision, d.page, &d.selection) == (p.uid, p.revision, p.page, &p.selection))
        || p.clipboard_generation != app.session.clipboard.layers_generation
        || app.ui.home
    {
        app.toast(tr("The paste destination changed while loading images. Paste again in the intended file."));
        return;
    }
    if crate::menus::dev_mode_refuses(app, "edit.paste") {
        return;
    }
    if result.0.is_object() {
        p.params["imageData"] = result.0;
    }
    if result.1.as_array().is_some_and(|a| !a.is_empty()) {
        p.params["imageRenditions"] = result.1;
    }
    finish(app, p.params, p.text, result.2);
}

/// The source reference must match the actual encoded bytes of a local cache entry. Remote
/// responses come from the authenticated reference map; only byte-identical originals are cached.
fn read_fills(dir: Option<&Path>, source: &figcraft_engine::cmd::edit::DesignClipboardMetadata, bytes: &[u8]) -> Fetch {
    let Some(Ok((mut doc, _))) = figcraft_format::fig::try_import_pasted(bytes, "Clipboard") else {
        return (Value::Null, Value::Null, None); // The normal paste command presents the importer's error.
    };
    let mut missing = doc
        .images
        .iter()
        .filter(|(key, v)| design_images::valid_reference(key) && figcraft_format::rest::is_missing_image(v))
        .map(|(key, _)| key.to_owned());
    let refs: Vec<_> = missing.by_ref().take(MAX_COUNT).collect();
    let mut problem = missing.next().map(|_| "The paste reached its image count limit.");
    let mut renditions = super::appearances::read(dir, &doc);
    let cache = dir.map(|d| d.join(CACHE).join(&source.file));
    let mut map = serde_json::Map::new();
    let mut absent = Vec::new();
    let mut budget = design_images::RecoveryBudget::new(MAX_TOTAL);
    let mut disk_left = MAX_TOTAL;
    for key in refs {
        if let Some(bytes) = cache.as_ref().and_then(|c| file_access::read_capped(c.join(&key), disk_left.min(MAX_BYTES) as u64).ok()) {
            disk_left -= bytes.len();
            if figcraft_format::fig::image_reference(&bytes) == key {
                // Downloading the same bytes cannot fix a decode failure or a full budget.
                match budget.accept_cached_original(&bytes) {
                    Ok(()) => {
                        map.insert(key, Value::String(STANDARD.encode(bytes)));
                    }
                    Err(why) => {
                        problem.get_or_insert(why);
                    }
                }
                continue;
            }
        }
        absent.push(key);
    }
    let mut accept = |images: std::collections::BTreeMap<String, Vec<u8>>| {
        if let Some(cache) = &cache
            && !images.is_empty()
        {
            let _guard = CACHE_WRITES.lock().unwrap_or_else(|e| e.into_inner());
            let mut room = cache_space(cache);
            for (key, bytes) in &images {
                if bytes.len() <= room
                    && figcraft_format::fig::image_reference(bytes) == *key
                    && figcraft_agent::config::write_private(&cache.join(key), bytes).is_ok()
                {
                    room -= bytes.len();
                }
            }
        }
        for (key, bytes) in images {
            map.insert(key, Value::String(STANDARD.encode(bytes)));
        }
    };
    let (direct, direct_issue) = design_images::fetch_signed(&source.images, &absent, &mut budget);
    absent.retain(|k| !direct.contains_key(k));
    accept(direct);
    let token = dir.and_then(|d| file_access::read_capped(d.join(TOKEN), 2048).ok()).and_then(|b| String::from_utf8(b).ok());
    let token = token.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if !absent.is_empty() && budget.exhausted() {
        problem = problem.or(Some("The paste reached its download limit."));
    } else if !absent.is_empty() {
        if let Some(t) = token {
            let (images, note) = design_images::fetch(&source.file, &absent, t, &mut budget);
            problem = problem.or(note);
            accept(images);
        } else {
            problem.get_or_insert(unauthenticated_note(direct_issue));
        }
    }
    if let (Some(dir), Some(token)) = (dir, token) {
        super::remote_appearances::complete(dir, source, token, &mut doc, &map, &mut renditions, &mut budget);
    }
    (Value::Object(map), renditions, problem)
}

fn unauthenticated_note(issue: Option<&'static str>) -> &'static str {
    match issue {
        None | Some(design_images::SIGNED_ACCESS_DENIED) => SETUP,
        Some(other) => other,
    }
}

/// Stop adding cache files at 512 MiB. The paste itself still receives all of its images.
pub(super) fn cache_space(file_folder: &Path) -> usize {
    let mut room = 512 * 1024 * 1024_usize;
    let Some(root) = file_folder.parent() else { return 0 };
    let folders = match std::fs::read_dir(root) {
        Ok(folders) => folders,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return room,
        Err(_) => return 0,
    };
    let mut inspected = 0;
    for folder in folders {
        let Ok(folder) = folder else { return 0 };
        let Ok(kind) = folder.file_type() else { return 0 };
        if !kind.is_dir() {
            if kind.is_symlink() {
                return 0;
            }
            continue;
        }
        let Ok(files) = std::fs::read_dir(folder.path()) else { return 0 };
        for file in files {
            let Ok(file) = file else { return 0 };
            inspected += 1;
            if inspected >= 16384 {
                return 0;
            }
            let Ok(meta) = file.metadata() else { return 0 };
            room = room.saturating_sub(usize::try_from(meta.len()).unwrap_or(usize::MAX));
        }
    }
    room
}

pub(crate) fn preferences(app: &mut FigApp, ui: &mut egui::Ui) {
    let Some(dir) = app.services.design_image_dir() else { return };
    let path = dir.join(TOKEN);
    ui.collapsing(tr("Clipboard images"), |ui| {
        super::appearances::controls(app, ui);
        let saved = path.is_file();
        ui.label(tr("Pasted layers normally include links to their images. A Figma personal access token with file_content:read permission can recover expired links and fetch source-rendered appearances for adjusted image fills. FigCraft stores the token in your private settings folder."));
        if ui.button(tr("Access token instructions")).clicked() {
            app.services.open_url("https://developers.figma.com/docs/rest-api/authentication/#personal-access-tokens");
        }
        let label = tr("Read-only access token");
        let label_id = ui.label(label).id;
        // The saved credential is never loaded into the widget or exposed to the control channel.
        let field = egui::TextEdit::singleline(&mut app.design_paste.draft).password(true).char_limit(2048);
        ui.add_enabled(!app.control_synthetic, field).labelled_by(label_id);
        ui.horizontal(|ui| {
            if ui.add_enabled(!app.control_synthetic && !app.design_paste.draft.trim().is_empty(), egui::Button::new(tr("Save token"))).clicked() {
                let token = app.design_paste.draft.trim();
                if token.bytes().any(|b| !b.is_ascii_graphic()) {
                    app.toast(tr("The access token contains invalid characters."));
                } else if figcraft_agent::config::write_private(&path, token.as_bytes()).is_ok() {
                    app.design_paste.draft.clear();
                    app.toast(tr("Clipboard image access saved."));
                } else {
                    app.toast(tr("The access token could not be saved in the settings folder."));
                }
            }
            if saved && ui.add_enabled(!app.control_synthetic, egui::Button::new(tr("Remove token"))).clicked() {
                if std::fs::remove_file(&path).is_ok() {
                    app.design_paste.draft.clear();
                    app.toast(tr("Clipboard image access removed."));
                } else {
                    app.toast(tr("The saved token could not be removed."));
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_engine::Session;
    use serde_json::json;

    #[test]
    fn expired_links_offer_setup_but_preserve_unrelated_failures() {
        assert_eq!(unauthenticated_note(Some(design_images::SIGNED_ACCESS_DENIED)), SETUP);
        assert_eq!(unauthenticated_note(Some("rate limit")), "rate limit");
    }

    #[test]
    fn only_a_missing_cache_gets_an_unchecked_allowance() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(cache_space(&exe.join("file")), 0);
        let missing = std::env::temp_dir().join(format!("figcraft-missing-cache-{}", std::process::id()));
        assert_eq!(cache_space(&missing.join("file")), 512 * 1024 * 1024);
    }

    #[test]
    fn completion_pastes_in_one_step_and_never_targets_a_changed_document() {
        // An original clipboard archive, generated through the same commands as a user file.
        let mut source = Session::new();
        source.execute("shape.rectangle", &json!({"width": 12, "height": 23})).unwrap();
        let archive = source.execute("file.export", &json!({"format":"fig"})).unwrap()["data"].clone();
        for (change, gesture) in [(false, false), (true, false), (false, true)] {
            let mut app = FigApp::new(Session::new(), Box::new(crate::services::NoServices));
            app.ui.home = false;
            let doc = app.session.ds().unwrap();
            let (send, result) = channel();
            app.design_paste.pending = Some(Pending {
                uid: doc.uid,
                revision: doc.revision,
                page: doc.page,
                selection: doc.selection.clone(),
                window: 0,
                clipboard_generation: app.session.clipboard.layers_generation,
                params: json!({"data":archive}),
                text: String::new(),
                result,
            });
            if change {
                app.session.execute("shape.ellipse", &json!({"width":30,"height":30})).unwrap();
                app.session.execute("edit.undo", &json!({})).unwrap();
            }
            if !change && !gesture {
                let window = crate::windows::push(&mut app, Default::default(), Default::default());
                app.design_paste.pending.as_mut().unwrap().window = window;
                app.design_paste.appearances = Some(super::super::appearances::completed_for_test());
                poll(&mut app);
                assert!(app.design_paste.appearances.is_none());
                app.design_paste.pending.as_mut().unwrap().window = 0;
            }
            let count = app.session.doc().unwrap().nodes().count();
            send.send((Value::Null, Value::Null, None)).unwrap();
            if gesture {
                app.session.begin_interaction("Resize").unwrap();
                poll(&mut app);
                assert!(app.design_paste.pending.is_some());
                assert_eq!(app.session.doc().unwrap().nodes().count(), count);
                app.session.commit_interaction().unwrap();
            }
            poll(&mut app);
            if change || gesture {
                assert_eq!(app.session.doc().unwrap().nodes().count(), count, "a changed destination must cancel the late paste");
                assert!(app.design_paste.pending.is_none());
            } else {
                assert!(app.session.doc().unwrap().nodes().count() > count);
                app.session.execute("edit.undo", &json!({})).unwrap();
                assert_eq!(app.session.doc().unwrap().nodes().count(), count);
            }
        }
    }
}
