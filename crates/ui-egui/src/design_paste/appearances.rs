//! Optional user-provided source-rendered pixels. The ordinary paste does no SVG matching: it
//! looks up only the seven-slider keys present in the current design clipboard.
use super::desktop::{CACHE, cache_space};
use super::{FigApp, STANDARD, tr, trf};
use crate::controls::EditorUi as _;
use base64::Engine as _;
use figcraft_color::ImageFilters;
use figcraft_engine::cmd::edit::{design_images, source_renditions};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

// Previous cache entries were selected by sampled similarity alone.
const FOLDER: &str = "renditions-v3";
pub(super) fn folder(dir: &Path) -> PathBuf {
    dir.join(CACHE).join(FOLDER)
}

fn safe_folder(dir: &Path) -> bool {
    [dir.to_owned(), dir.join(CACHE), folder(dir)].iter().all(|p| match std::fs::symlink_metadata(p) {
        Ok(m) => m.file_type().is_dir(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    })
}

// Publish immutable cache entries only once. A reader never sees a partially written PNG,
// and another desktop window saving the same key cannot overwrite different source pixels.
fn store_new(root: &Path, path: &Path, bytes: &[u8]) -> bool {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temp = root.join(format!(".pending-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let Ok(mut file) = options.open(&temp) else {
        return false;
    };
    let complete = file.write_all(bytes).and_then(|_| file.sync_all()).is_ok();
    drop(file);
    let published = complete && std::fs::hard_link(&temp, path).is_ok();
    let _ = std::fs::remove_file(temp);
    published
}

pub(super) fn read(dir: Option<&Path>, doc: &figcraft_doc::Document) -> Value {
    let Some(root) = dir.filter(|d| safe_folder(d)).map(folder).filter(|f| f.is_dir()) else {
        return Value::Null;
    };
    let mut rows = Vec::new();
    let mut budget = design_images::MAX_TOTAL;
    let mut pixels = design_images::MAX_RENDITION_PIXELS;
    for (key, filters) in source_renditions::requested(doc) {
        if rows.len() >= design_images::MAX_COUNT || budget == 0 {
            break;
        }
        let Some(name) = source_renditions::cache_name(&key, filters) else {
            continue;
        };
        let path = root.join(name);
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
            continue;
        }
        let Ok(bytes) = figcraft_engine::file_access::read_capped(path, budget.min(design_images::MAX_BYTES) as u64) else { continue };
        budget -= bytes.len();
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            && let Some(count) = design_images::rendition_pixels(&bytes).filter(|count| *count <= pixels)
            && design_images::readable(&bytes)
        {
            pixels -= count;
            rows.push(json!({"imageRef":key,"filters":filters,"data":STANDARD.encode(bytes)}));
        }
    }
    Value::Array(rows)
}

pub(super) fn save(dir: &Path, rows: &[Value]) -> usize {
    let root = folder(dir);
    let mut dirs = std::fs::DirBuilder::new();
    dirs.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dirs.mode(0o700);
    }
    if !safe_folder(dir) || dirs.create(&root).is_err() {
        return 0;
    }
    let _guard = super::desktop::CACHE_WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut capacity = cache_space(&root);
    let mut saved = 0;
    for r in rows {
        let Some((name, data)) = r["imageRef"]
            .as_str()
            .and_then(|k| {
                let filters: ImageFilters = serde_json::from_value(r["filters"].clone()).ok()?;
                source_renditions::cache_name(k, filters)
            })
            .zip(r["data"].as_str())
        else {
            continue;
        };
        let Ok(bytes) = STANDARD.decode(data) else {
            continue;
        };
        let path = root.join(name);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_file()) {
            continue;
        }
        if let Ok(old) = figcraft_engine::file_access::read_capped(&path, design_images::MAX_BYTES as u64) {
            if old == bytes {
                saved += 1;
            }
            continue;
        }
        if bytes.len() <= capacity && store_new(&root, &path, &bytes) {
            capacity -= bytes.len();
            saved += 1;
        }
    }
    saved
}

struct MatchedAppearances {
    rows: Vec<Value>,
    saved: usize,
    skipped: usize,
    notes: Vec<String>,
}

pub(super) struct Pending {
    window: u64,
    uid: u64,
    revision: u64,
    result: Receiver<Result<MatchedAppearances, String>>,
}

fn start(app: &mut FigApp, file: Value) {
    if app.control_synthetic || crate::menus::dev_mode_refuses(app, "file.import") {
        return;
    }
    if app.design_paste.appearances.is_some() {
        app.toast_tr(|| tr("A source SVG is already being matched."));
        return;
    }
    let Ok(ds) = app.session.ds() else {
        return;
    };
    let doc = ds.doc.clone();
    let (uid, revision, window) = (ds.uid, ds.revision, app.windows.current);
    let dir = app.services.design_image_dir();
    let (tx, result) = std::sync::mpsc::channel();
    let ctx = app.ui_context.clone();
    let spawned = std::thread::Builder::new().name("source-image-appearances".into()).spawn(move || {
        let task = (|| {
            let limit = figcraft_engine::svg_input_byte_limit();
            let bytes = if let Some(path) = file["path"].as_str() {
                figcraft_engine::file_access::read_capped(path, limit as u64)
                    .map_err(|_| crate::i18n::tr_noop("The source SVG could not be read."))?
            } else if let Some(data) = file["data"].as_str().filter(|d| d.len() <= limit.div_ceil(3) * 4) {
                STANDARD.decode(data).map_err(|_| crate::i18n::tr_noop("The source SVG could not be decoded."))?
            } else {
                return Err(crate::i18n::tr_noop("The source SVG exceeds the import limit.").to_owned());
            };
            let source_renditions::MatchedRows { rows, unmatched: skipped, notes } = source_renditions::match_rows(&doc, &bytes, None)?;
            let saved = dir.as_deref().map_or(0, |dir| save(dir, &rows));
            Ok(MatchedAppearances { rows, saved, skipped, notes })
        })();
        let _ = tx.send(task);
        if let Some(ctx) = ctx {
            ctx.request_repaint_of(crate::windows::viewport(window));
        }
    });
    if spawned.is_err() {
        app.toast_tr(|| tr("The source SVG matcher could not start."));
        return;
    }
    app.design_paste.appearances = Some(Pending { window, uid, revision, result });
    app.toast_tr(|| tr("Matching source image appearances…"));
}

pub(super) fn poll(app: &mut FigApp) {
    let Some(p) = &app.design_paste.appearances else {
        return;
    };
    if !app.windows.exists(p.window) {
        app.design_paste.appearances = None;
        return;
    }
    if p.window != app.windows.current || app.control_synthetic || app.session.ds().is_ok_and(|d| d.interaction.is_some() || d.text_preview.is_some())
    {
        return;
    }
    let result = match p.result.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(crate::i18n::tr_noop("The source SVG matcher stopped unexpectedly.").into()),
    };
    let Some(p) = app.design_paste.appearances.take() else {
        return;
    };
    match result {
        Ok(MatchedAppearances { rows, saved, skipped, notes }) => {
            let with_notes = |message: String| {
                if notes.is_empty() { message } else { format!("{message} {}", notes.join(" · ")) }
            };
            if rows.is_empty() {
                app.toast_tr(|| {
                    with_notes(
                        tr("No matching adjusted image fills were found. Paste the original design layers first, then choose their source SVG.")
                            .to_string(),
                    )
                });
                return;
            }
            let n = rows.len();
            if !app.session.ds().is_ok_and(|d| d.uid == p.uid && d.revision == p.revision) || crate::menus::dev_mode_refuses(app, "file.import") {
                app.toast_tr(|| trf("The destination changed. Saved {n} appearances for subsequent pastes.", &[("n", &saved.to_string())]));
                return;
            }
            if let Some(r) = app.run_user("image.applySourceRenditions", json!({"imageRenditions":rows})) {
                let applied = r["applied"].as_u64().unwrap_or(0);
                app.toast_tr(|| {
                    with_notes(trf(
                        "Matched {n} appearances across {applied} paints. Saved {saved} for future pastes. Unmatched SVG images: {skipped}.",
                        &[("n", &n.to_string()), ("applied", &applied.to_string()), ("saved", &saved.to_string()), ("skipped", &skipped.to_string())],
                    ))
                });
            }
        }
        Err(e) => {
            app.toast_translated(tr(&e).to_string(), e.clone());
            app.ui.last_error = Some(e);
        }
    }
}

pub(super) fn controls(app: &mut FigApp, ui: &mut egui::Ui) {
    if ui
        .add_enabled(
            !app.control_synthetic && app.design_paste.appearances.is_none(),
            crate::controls::Action::new(tr("Import source SVG appearances…")),
        )
        .clicked()
    {
        app.pick_file(tr("Choose source SVG appearances"), &["svg"], true, start);
    }
    ui.caption(tr(
        "After pasting design layers, choose their exported SVG to match adjusted image pixels. Matching appearances are also used on future pastes.",
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_appearance_is_private_immutable_and_reusable() {
        let profile = std::env::temp_dir().join(format!(
            "figcraft-appearance-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let key = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";
        let filters = ImageFilters { contrast: 0.2, ..ImageFilters::NONE };
        let row = |bytes: &[u8]| json!({"imageRef":key,"filters":filters,"data":STANDARD.encode(bytes)});
        // This storage helper receives the matcher’s already validated bytes.
        assert_eq!(save(&profile, &[row(b"source artwork")]), 1);
        assert_eq!(save(&profile, &[row(b"source artwork")]), 1);
        assert_eq!(save(&profile, &[row(b"different artwork")]), 0);
        let path = folder(&profile).join(source_renditions::cache_name(key, filters).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"source artwork");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(folder(&profile)).unwrap().permissions().mode() & 0o777, 0o700);
        }
        std::fs::remove_dir_all(profile).unwrap();
    }
}
