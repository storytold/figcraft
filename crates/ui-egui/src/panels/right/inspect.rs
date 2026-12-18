use std::borrow::Cow;
use std::sync::Arc;

use super::menu::{menu_item, menu_popup, row};
use super::{
    Align2, Color32, CornerRadius, Document, ExportFormat, ExportSetting, FigApp, Icon, Id, NodeId, PAD, Paint, Rect, Sense, Stroke, Tip, Tokens, Ui,
    a11y, icons, pos2, regular, semibold, tr, trf, vec2, widgets,
};

/// Limit layout work while keeping the original text available to copy.
fn snippet_preview(text: &str, max_bytes: usize) -> Cow<'_, str> {
    if text.len() <= max_bytes {
        return Cow::Borrowed(text);
    }
    Cow::Owned(format!("{}…", &text[..text.floor_char_boundary(max_bytes)]))
}

/// One group of inspected properties: label, value (with a swatch for colours) and the style or
/// variable it comes from. Clicking a row copies its value.
pub(crate) fn inspect_section(app: &mut FigApp, ui: &mut Ui, s: &figcraft_engine::devinspect::Section) {
    let t = Tokens::get(ui.ctx());
    widgets::separator(ui);
    let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let rtl = widgets::rtl(ui);
    let align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    ui.painter().text(pos2(widgets::flip_x(rtl, hr, hr.min.x + PAD), hr.center().y), align, tr(s.title), semibold(11.0), t.text);
    for p in &s.rows {
        prop_row(app, ui, p);
    }
    ui.add_space(4.0);
}

/// An inspected property row: label, value (with a swatch for colours) and the style or variable
/// it comes from as a chip. Clicking it copies the value.
pub(crate) fn prop_row(app: &mut FigApp, ui: &mut Ui, p: &figcraft_engine::devinspect::Prop) {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    let resp = resp.tip(trf("Copy {value}", &[("value", &p.value)]));
    if resp.hovered() {
        ui.painter().rect_filled(r.shrink2(vec2(8.0, 0.0)), CornerRadius::same(5), t.hover);
    }
    let painter = ui.painter();
    // The engine's property labels ("Width") are keys of their own.
    let label = tr(&p.label);
    // Elided before the value column (some languages' labels run longer).
    painter.text(
        pos2(r.min.x + PAD, r.center().y),
        Align2::LEFT_CENTER,
        widgets::elide(ui, label, 96.0 - PAD - 6.0),
        regular(11.0),
        t.text_secondary,
    );
    // The style or variable, right-aligned as a chip.
    let mut right = r.max.x - widgets::PAD_RIGHT;
    if let Some(token) = &p.token {
        let galley = painter.layout_no_wrap(token.clone(), regular(10.0), t.text_secondary);
        let chip =
            Rect::from_min_max(pos2((right - galley.size().x - 12.0).max(r.min.x + 196.0), r.center().y - 9.0), pos2(right, r.center().y + 9.0));
        painter.rect_filled(chip, CornerRadius::same(4), t.field);
        painter.with_clip_rect(chip.shrink2(vec2(6.0, 0.0))).galley(
            pos2(chip.min.x + 6.0, chip.center().y - galley.size().y / 2.0),
            galley,
            t.text_secondary,
        );
        right = chip.min.x - 6.0;
    }
    let mut x = r.min.x + 96.0;
    if let Some(c) = p.color.as_deref().and_then(figcraft_color::Color::from_hex) {
        let sw = Rect::from_min_size(pos2(x, r.center().y - 6.0), vec2(12.0, 12.0));
        widgets::paint_swatch(painter, sw, &Paint::solid(c));
        x += 18.0;
    }
    let value_r = Rect::from_min_max(pos2(x, r.min.y), pos2(right.max(x + 10.0), r.max.y));
    // Numbers read with the UI language's decimal separator; names and text are shown as written,
    // and a click copies the value as the engine gives it.
    let shown =
        if matches!(p.label.as_str(), "Font" | "Style" | "Font style" | "Content") { p.value.clone() } else { crate::i18n::local_numbers(&p.value) };
    painter.with_clip_rect(value_r).text(pos2(x, r.center().y), Align2::LEFT_CENTER, shown, regular(11.0), t.text);
    if resp.clicked() {
        app.clipboard_set_text(&p.value);
        app.toast(trf("Copied {value}", &[("value", &label.to_lowercase())]));
    }
}

/// The thumbnails and chosen export formats of the Inspect tab's assets, kept between frames: the
/// thumbnails until the document changes, the formats for the session.
#[derive(Clone, Default)]
struct AssetUi {
    revision: u64,
    thumbs: std::collections::HashMap<NodeId, Option<egui::TextureHandle>>,
    formats: std::collections::HashMap<NodeId, usize>,
}

/// An asset row's height and its preview's side.
const ASSET_ROW_H: f32 = 56.0;

const ASSET_THUMB: f32 = 40.0;

/// The selection's assets (layers with export settings, icons, images) as a list of a preview, a
/// name and a format: click one to export it in that format, or export them all with their own
/// export settings.
fn inspect_assets(app: &mut FigApp, ui: &mut Ui, doc: &Document, assets: &[figcraft_engine::devinspect::Asset]) {
    let t = Tokens::get(ui.ctx());
    widgets::separator(ui);
    let export_all = [(Icon::Export, tr("Export all"))];
    let all = widgets::section_header(ui, tr("Assets"), if assets.is_empty() { &[] } else { &export_all }, false).is_some();
    if assets.is_empty() {
        widgets::note(ui, tr("No assets: no export settings, icons or images. Export the layer below."), t.text_secondary);
        return;
    }
    let mut export_all_ids: Option<Vec<NodeId>> = all.then(|| assets.iter().map(|a| a.id).collect());
    let mut export_one: Option<(NodeId, ExportSetting, String)> = None;
    let revision = app.session.ds().map(|d| d.revision).unwrap_or(0);
    let cache_id = Id::unique("inspect_asset_ui");
    let mut state: AssetUi = ui.data(|d| d.get_temp(cache_id)).unwrap_or_default();
    if state.revision != revision {
        state.revision = revision;
        state.thumbs.clear();
    }
    let px = ASSET_THUMB * ui.ctx().pixels_per_point();
    for a in assets {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ASSET_ROW_H), Sense::click());
        let resp = resp.tip(trf("Export {name}", &[("name", &a.name)]));
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(8.0, 1.0)), CornerRadius::same(6), t.hover);
            icons::paint(
                ui.painter(),
                Rect::from_center_size(pos2(r.max.x - widgets::PAD_RIGHT - 6.0, r.center().y), vec2(12.0, 12.0)),
                Icon::Export,
                t.icon,
            );
        }
        // The preview, as exporting it paints it (a slice shows the page under it). Rows scrolled
        // out of view draw nothing, so they don't pay for a thumbnail either.
        let thumb = Rect::from_min_size(pos2(r.min.x + PAD, r.center().y - ASSET_THUMB / 2.0), vec2(ASSET_THUMB, ASSET_THUMB));
        ui.painter().rect_filled(thumb, CornerRadius::same(4), t.field);
        let tex = if ui.is_rect_visible(r) {
            state.thumbs.entry(a.id).or_insert_with(|| crate::assets_panel::thumbnail(ui.ctx(), doc, a.id, px)).clone()
        } else {
            None
        };
        if let Some(tex) = tex {
            let size = tex.size_vec2();
            let inner = thumb.shrink(3.0);
            // Never past 1:1 physical pixels, so small assets stay crisp.
            let k = (inner.width() / size.x).min(inner.height() / size.y).min(1.0 / ui.ctx().pixels_per_point()).max(0.0);
            let img = Rect::from_center_size(thumb.center(), size * k);
            ui.painter().with_clip_rect(inner).image(tex.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        ui.painter().rect_stroke(thumb, CornerRadius::same(4), Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
        // The name, and the format to export it as (its first export setting's, until chosen).
        let x = thumb.max.x + 10.0;
        let name_r = Rect::from_min_max(pos2(x, r.min.y + 5.0), pos2(r.max.x - widgets::PAD_RIGHT, r.min.y + 27.0));
        let name = widgets::elide(ui, &a.name, name_r.width());
        ui.painter().with_clip_rect(name_r).text(pos2(name_r.min.x, name_r.center().y), Align2::LEFT_CENTER, &name, regular(11.0), t.text);
        let idx = state
            .formats
            .get(&a.id)
            .copied()
            .filter(|i| *i < ExportFormat::ALL.len())
            .unwrap_or_else(|| ExportFormat::ALL.iter().position(|f| Some(*f) == a.settings.first().map(|s| s.format)).unwrap_or(0));
        let fmt = ExportFormat::ALL[idx];
        let btn = Rect::from_min_size(pos2(x, r.min.y + 31.0), vec2(74.0, 20.0));
        let btn_resp = ui.interact(btn, Id::unique(("inspect_asset_format", a.id)), Sense::click());
        a11y::combo(&btn_resp, tr("Format"), fmt.label(), a11y::menu_open(&btn_resp));
        if btn_resp.hovered() {
            ui.painter().rect_filled(btn, CornerRadius::same(5), t.field);
            ui.painter().rect_stroke(btn, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), egui::StrokeKind::Inside);
        } else {
            ui.painter().rect_filled(btn, CornerRadius::same(5), t.field);
        }
        ui.painter().text(pos2(btn.min.x + 8.0, btn.center().y), Align2::LEFT_CENTER, fmt.label(), regular(11.0), t.text);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(btn.max.x - 9.0, btn.center().y), vec2(10.0, 10.0)), Icon::Chevron, t.icon_secondary);
        menu_popup(&btn_resp).show(|ui| {
            for (i, f) in ExportFormat::ALL.iter().enumerate() {
                if menu_item(ui, f.label(), "") {
                    state.formats.insert(a.id, i);
                    ui.close();
                }
            }
        });
        if resp.clicked() && !btn_resp.hovered() {
            let mut setting = a.settings.first().cloned().unwrap_or_default();
            setting.format = fmt;
            let file = format!("{}{}.{}", a.name.rsplit('/').next().unwrap_or(&a.name), setting.file_suffix(), fmt.ext());
            export_one = Some((a.id, setting, file));
        }
    }
    ui.data_mut(|d| d.insert_temp(cache_id, state));
    if let Some(ids) = export_all_ids.take() {
        crate::export_panel::export_layers(app, &ids, true);
    } else if let Some((id, setting, file)) = export_one {
        crate::export_panel::save_one(app, &[id], &setting, &file);
    }
    ui.add_space(4.0);
}

/// The Inspect tab's one-off export settings by document (its `uid`) and layer, kept while the
/// document is open and never written into it.
#[derive(Clone, Default)]
struct OneOffExports(std::collections::HashMap<(u64, NodeId), Vec<ExportSetting>>);

/// The Export section: settings to export the selection `sel` with now, whether or not its layers
/// have export settings of their own. They are kept with the first layer of document `uid`; the
/// file keeps its own settings, and these go when it closes.
fn inspect_export(app: &mut FigApp, ui: &mut Ui, doc: &Document, uid: u64, sel: &[NodeId]) {
    let Some(&first) = sel.first() else { return };
    let t = Tokens::get(ui.ctx());
    widgets::separator(ui);
    let store = Id::unique("inspect_one_off_exports");
    // Taken out while drawing and put back after, not copied each frame.
    let mut all: OneOffExports = ui.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<OneOffExports>(store)));
    let list = all.0.entry((uid, first)).or_default();
    if widgets::section_header(ui, tr("Export"), &[(Icon::Plus, tr("Add export setting"))], list.is_empty()).is_some() {
        // A scale step up from the last, as in the Design tab; the file name says the scale itself.
        list.push(ExportSetting { suffix: String::new(), ..ExportSetting::next_after(list.last()) });
    }
    if list.is_empty() {
        widgets::note(ui, tr("Add a setting to export this layer. It isn't saved to the file."), t.text_secondary);
    }
    let mut remove = None;
    for (i, e) in list.iter_mut().enumerate() {
        if one_off_row(ui, i, e) {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        list.remove(i);
    }
    let label = match (sel.len(), doc.node(first)) {
        (1, Some(n)) => trf("Export {name}", &[("name", &n.name)]),
        (k, _) => crate::i18n::trn("Export {n} layers", k, &[]),
    };
    let export = (!list.is_empty() && crate::export_panel::wide_button(ui, &label)).then(|| list.clone());
    // A closed document's settings go with it (a reopened one has a new uid).
    all.0.retain(|(u, _), v| !v.is_empty() && app.session.docs.iter().any(|d| d.uid == *u));
    ui.data_mut(|d| d.insert_temp(store, all));
    if let Some(settings) = export {
        export_one_off(app, sel, &settings, MAX_ZIP_BYTES);
    }
}

/// The most a browser export's files may add up to: they, the zip and its download copy are in
/// memory together. The same budget as the engine's zipped layer exports.
const MAX_ZIP_BYTES: usize = 256 << 20;

/// One one-off export setting: its size (raster formats only), format and remove. Returns whether
/// remove was clicked.
fn one_off_row(ui: &mut Ui, i: usize, e: &mut ExportSetting) -> bool {
    let mut remove = false;
    row(ui, 32.0, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (size_w, button, gap) = (64.0, 22.0, ui.spacing().item_spacing.x);
        let raster = e.format.is_raster();
        let format_w = (ui.available_width() - if raster { size_w + gap } else { 0.0 } - button - gap).max(54.0);
        if raster
            && let Some(size) = widgets::named_combo_field(
                ui,
                Id::unique(("inspect_export_size", i)),
                tr("Size"),
                &e.size.label(),
                size_w,
                &crate::export_panel::size_presets(),
            )
            .and_then(|s| figcraft_doc::ExportSize::parse(&s))
        {
            e.size = size;
        }
        let mut resp = widgets::dropdown(ui, e.format.label(), format_w, None);
        a11y::combo(&resp, tr("Format"), e.format.label(), a11y::menu_open(&resp));
        if let Some(tip) = crate::export_panel::format_tip(e.format) {
            resp = resp.on_hover_text(tip);
        }
        menu_popup(&resp).show(|ui| {
            for f in ExportFormat::ALL {
                if menu_item(ui, f.label(), "") {
                    e.format = f;
                    ui.close();
                }
            }
        });
        remove = icons::button(ui, Icon::Minus, button, false, tr("Remove export setting")).clicked();
    });
    remove
}

/// Export each layer of `ids` once per setting in `settings` through `file.export`, leaving their
/// own export settings as they are: one file through a save dialog, several into a folder the user
/// picks (in the browser, which has no folders, as one zip download). Says what an export changed
/// or left out (Android Vector Drawables), as exporting layers does. A batch past the engine's file
/// limit, or a zip past `zip_limit` bytes, is refused with how to split it.
fn export_one_off(app: &mut FigApp, ids: &[NodeId], settings: &[ExportSetting], zip_limit: usize) {
    let Ok(doc) = app.session.doc() else { return };
    let zip_name = match ids {
        [id] => doc.node(*id).map_or("Export", |n| n.name.as_str()),
        _ => doc.name.as_str(),
    };
    // Made safe before the extension, which a long name would otherwise lose.
    let zip_name = format!("{}.zip", figcraft_engine::cmd::file::safe_file_name(zip_name));
    // Named as exporting layers names them: unique, and a layer name's slashes make folders.
    let mut jobs: Vec<(NodeId, ExportSetting, String)> = figcraft_engine::cmd::file::jobs_for(ids.iter().map(|i| (*i, settings.to_vec())), doc)
        .into_iter()
        .map(|j| (j.id, j.setting, j.file))
        .collect();
    clear_of_folders(jobs.iter_mut().map(|(_, _, file)| file));
    // The engine's file limit stops short of what was asked for: nothing is written.
    if jobs.len() < ids.iter().filter(|i| doc.node(**i).is_some()).count() * settings.len() {
        app.toast(tr("Too many files for one export: select fewer layers or remove settings"));
        return;
    }
    if jobs.len() < 2 {
        if let Some((id, setting, file)) = jobs.first() {
            crate::export_panel::save_one(app, &[*id], setting, file.rsplit('/').next().unwrap_or(file));
        }
        return;
    }
    // One file's bytes from `file.export`, and what its export changed or left out (a failed
    // export says why itself).
    let render = |app: &mut FigApp, id: NodeId, setting: &ExportSetting| -> Option<(Vec<u8>, serde_json::Value)> {
        use base64::Engine as _;
        let mut p = crate::export_panel::setting_params(setting);
        p["ids"] = serde_json::json!([id]);
        let r = app.run("file.export", p)?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str()?).ok()?;
        Some((bytes, serde_json::json!({ "warnings": r["warnings"] })))
    };
    // The files written, each with what its export changed or left out, for the toast.
    let report = |app: &mut FigApp, files: Vec<serde_json::Value>| {
        crate::export_panel::exported_toast(app, &serde_json::json!({ "files": files }), false);
    };
    let taken_toast = |app: &mut FigApp, n: usize| {
        app.toast(crate::i18n::trn("{n} files with these names are already in that folder: pick another folder", n, &[]));
    };
    if app.services.downloads() {
        let (mut members, mut files, mut total) = (Vec::new(), Vec::new(), 0usize);
        for (id, setting, file) in &jobs {
            let Some((bytes, warnings)) = render(app, *id, setting) else { return };
            // Checked as each file arrives, before the zip is built.
            total = total.saturating_add(bytes.len());
            if total > zip_limit {
                return app.toast(tr("The files are too large for one zip: select fewer layers or remove settings"));
            }
            members.push((file.as_str(), bytes));
            files.push(warnings);
        }
        match figcraft_format::zip_files(members.iter().map(|(n, b)| (*n, b.as_slice()))) {
            Ok(zip) => {
                use base64::Engine as _;
                if app.download(&zip_name, &serde_json::json!({"data": base64::engine::general_purpose::STANDARD.encode(&zip)})) {
                    report(app, files);
                }
            }
            Err(e) => app.toast(e.to_string()),
        }
        return;
    }
    app.pick_folder(tr("Export"), move |app, dir| {
        // Files already there are kept: a first look says so before anything is written, and each
        // file is then only ever created, never written over (one that appeared since is kept too).
        let taken = jobs.iter().filter(|(_, _, file)| std::fs::symlink_metadata(dir.join(file)).is_ok()).count();
        if taken > 0 {
            return taken_toast(app, taken);
        }
        let (mut files, mut failed, mut taken) = (Vec::new(), false, 0);
        for (id, setting, file) in &jobs {
            let Some((bytes, warnings)) = render(app, *id, setting) else {
                failed = true;
                continue;
            };
            let path = dir.join(file);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match write_new(&path, &bytes) {
                Ok(()) => files.push(warnings),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => taken += 1,
                Err(e) => {
                    app.show_error(format!("{}: {e}", path.display()));
                    failed = true;
                }
            }
        }
        // A failure's error stays on screen; files kept say so.
        if taken > 0 {
            taken_toast(app, taken);
        } else if !failed {
            report(app, files);
        }
    });
}

/// Write `bytes` as a new file at `path`, whole or not at all: they go into a hidden staging file
/// beside it (a short random name, whatever the length of `path`'s), which is then renamed to
/// `path` in one step that fails (`AlreadyExists`) when a file is already there, so that file is
/// kept. The rename works on file systems without hard links too (FAT32, exFAT). Only the staging
/// file is ever removed.
#[cfg(not(target_arch = "wasm32"))]
fn write_new(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let name = path.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?;
    // The folder's full form (`\\?\…` on Windows): the rename below hands paths to the system as
    // they are, and only that form reaches past the 260-character limit there.
    let dir = std::fs::canonicalize(dir)?;
    // Removed when dropped, on every early return below and when publishing fails.
    let mut staging = tempfile::Builder::new().prefix(".figcraft-").suffix(".part").tempfile_in(&dir)?;
    staging.write_all(bytes)?;
    staging.as_file().sync_all()?;
    staging.persist_noclobber(dir.join(name)).map(drop).map_err(|e| e.error)
}

/// The browser has no folders to write to (its exports download).
#[cfg(target_arch = "wasm32")]
fn write_new(_: &std::path::Path, _: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no file system in the browser"))
}

/// Rename the `files` (paths in one folder) that would stand where another one's folder goes
/// ("a.png" beside "a.png/b.png"), as repeats are: " 2", " 3"… before the extension.
fn clear_of_folders<'a>(files: impl Iterator<Item = &'a mut String>) {
    let mut files: Vec<&mut String> = files.collect();
    let folders: std::collections::BTreeSet<String> =
        files.iter().flat_map(|f| f.match_indices('/').map(|(i, _)| f[..i].to_lowercase()).collect::<Vec<_>>()).collect();
    let mut used: std::collections::BTreeSet<String> = files.iter().map(|f| f.to_lowercase()).collect();
    for f in files.iter_mut().filter(|f| folders.contains(&f.to_lowercase())) {
        let (stem, ext) = f.rsplit_once('.').map_or((f.to_string(), String::new()), |(s, e)| (s.to_string(), format!(".{e}")));
        let free = (2..).map(|k| format!("{stem} {k}{ext}")).find(|c| !folders.contains(&c.to_lowercase()) && !used.contains(&c.to_lowercase()));
        if let Some(free) = free {
            used.insert(free.to_lowercase());
            **f = free;
        }
    }
}

/// The Inspect tab (Dev Mode): the handoff status, annotations, properties, assets and code of
/// the selected layer, or the list of what's ready for dev.
/// Write layer `id`'s Uno code and the PNG assets it refers to into a folder the user picks
/// (`inspect.exportUno`); in the browser, which has no folders, as one zip download.
pub(crate) fn export_uno(app: &mut FigApp, id: NodeId) {
    let done = |app: &mut FigApp, r: &serde_json::Value| {
        let files = r["files"].as_array().map_or(0, Vec::len);
        let skipped = r["skipped"].as_array().map_or(0, Vec::len);
        app.toast(if skipped > 0 {
            crate::i18n::trn("{n} assets couldn't be exported", skipped, &[])
        } else {
            crate::i18n::trn("Exported {n} files", files, &[])
        });
    };
    if app.services.downloads() {
        let name = format!("{}.zip", app.session.doc().ok().and_then(|d| d.node(id)).map_or("Uno", |n| n.name.as_str()));
        let name = figcraft_engine::cmd::file::safe_file_name(&name);
        if let Some(r) = app.run("inspect.exportUno", serde_json::json!({"id": id, "zip": true}))
            && app.download(&name, &r)
        {
            done(app, &r);
        }
        return;
    }
    app.pick_folder(tr("Export to folder…"), move |app, dir| {
        if let Some(r) = app.run("inspect.exportUno", serde_json::json!({"id": id, "dir": dir.to_string_lossy()})) {
            done(app, &r);
        }
    });
}

pub(super) fn inspect(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let Ok(ds) = app.session.ds() else { return };
    let doc = ds.doc.clone();
    let sel = ds.selection.clone();
    let uid = ds.uid;
    let Some(first) = sel.first().copied() else {
        widgets::section_header(ui, tr("Inspect"), &[], false);
        widgets::note(ui, tr("Select a layer to see its properties and code"), t.text_secondary);
        widgets::note(ui, tr("Hover other layers to measure the distance"), t.text_secondary);
        crate::dev_mode::ready_list(app, ui);
        crate::dev_mode::categories_section(app, ui);
        crate::dev_mode::measurements_section(app, ui, &doc, &sel);
        crate::dev_mode::plugins_section(app, ui);
        return;
    };
    // The layer's name on one line: a long one ends with an ellipsis and shows in full on hover (#1650).
    // Its button copies the layer's link (`figcraft://node/<id>`), which an agent takes as its id.
    let name = doc.node(first).map(|n| n.name.replace(['\r', '\n'], " ")).unwrap_or_default();
    let copy_link = crate::i18n::command("edit.copyLink", "Copy link to selection");
    let shown = widgets::elide_font(ui, &name, ui.available_width() - PAD - widgets::PAD_RIGHT - 28.0, semibold(11.0));
    let (clicked, header) = widgets::section_header_resp(ui, &shown, &[(Icon::Link, &copy_link)], false);
    if shown != name {
        header.on_hover_text(name);
    }
    if clicked.is_some() {
        crate::menus::copy_link(app, first);
    }
    crate::dev_mode::status(app, ui, &doc, &sel);
    crate::dev_mode::annotations_section(app, ui, &doc, first);
    crate::dev_mode::responsive_section(app, ui, &doc, first);
    // A component's (or an instance's main component's) description and documentation link.
    let (description, url) = figcraft_engine::components::component_docs(&doc, first);
    if !(description.is_empty() && url.is_empty()) {
        widgets::separator(ui);
        widgets::section_header(ui, tr("Component documentation"), &[], false);
        crate::component_panel::docs_ui(app, ui, &description, &url);
    }
    crate::dev_mode::dev_resources_section(app, ui, &doc, first);
    crate::dev_mode::measurements_section(app, ui, &doc, &sel);
    use figcraft_engine::devinspect::ColorFormat;
    let fmt_id = Id::unique("inspect_color_format");
    let fmt = ui.data(|d| d.get_temp::<usize>(fmt_id)).and_then(|i| ColorFormat::ALL.get(i).copied()).unwrap_or_default();
    row(ui, 32.0, |ui| {
        widgets::label(ui, tr("Color format"), t.text_secondary);
        let resp = widgets::dropdown(ui, fmt.label(), 72.0, None);
        menu_popup(&resp).show(|ui| {
            for (i, f) in ColorFormat::ALL.iter().enumerate() {
                if menu_item(ui, f.label(), "") {
                    ui.data_mut(|d| d.insert_temp(fmt_id, i));
                    ui.close();
                }
            }
        });
    });
    for s in figcraft_engine::devinspect::properties_with(&doc, first, fmt) {
        inspect_section(app, ui, &s);
    }
    inspect_assets(app, ui, &doc, &figcraft_engine::devinspect::assets(&doc, &sel));
    inspect_export(app, ui, &doc, uid, &sel);
    use figcraft_engine::codegen::CodeLang;
    let lang_id = Id::unique("inspect_lang");
    let lang = ui.data(|d| d.get_temp::<usize>(lang_id)).and_then(|i| CodeLang::ALL.get(i).copied()).unwrap_or_default();
    let plugin = app.ui.dev.code_plugin.as_ref().and_then(|selected| {
        figcraft_engine::codegen::plugin_languages(&app.session)
            .find(|(id, _)| *id == selected.as_str())
            .map(|(id, g)| (id.to_owned(), g.language.clone()))
    });
    let label = plugin.as_ref().map_or(lang.label(), |(_, label)| label.as_str());
    let played = if plugin.is_none() { crate::dev_mode::playground_section(app, ui, &doc, first, lang) } else { None };
    let generated = plugin.as_ref().and_then(|(id, _)| crate::dev_mode::plugin_code(app, ui.ctx(), first, id));
    widgets::separator(ui);
    let actions = [(Icon::Export, tr("Copy"))];
    let copy =
        widgets::section_header(ui, tr("Code"), if plugin.is_none() || matches!(generated, Some(Ok(_))) { &actions } else { &[] }, false).is_some();
    // Pixels or rem (of a 16 px root) for the web languages.
    let rem_id = Id::unique("inspect_rem");
    let web = plugin.is_none() && lang.is_web();
    let rem = web && ui.data(|d| d.get_temp::<bool>(rem_id)).unwrap_or(false);
    row(ui, 32.0, |ui| {
        let resp = widgets::dropdown(ui, label, 120.0, Some(Icon::Code));
        menu_popup(&resp).show(|ui| {
            for (i, l) in CodeLang::ALL.iter().enumerate() {
                if menu_item(ui, l.label(), "") {
                    app.ui.dev.code_plugin = None;
                    ui.data_mut(|d| d.insert_temp(lang_id, i));
                    ui.close();
                }
            }
            for (id, g) in figcraft_engine::codegen::plugin_languages(&app.session) {
                if menu_item(ui, &g.language, id) {
                    app.ui.dev.code_plugin = Some(id.to_owned());
                    ui.close();
                }
            }
        });
        if web {
            let resp = widgets::dropdown(ui, if rem { "rem" } else { "px" }, 56.0, None);
            menu_popup(&resp).show(|ui| {
                for (on, label) in [(false, "px"), (true, "rem")] {
                    if menu_item(ui, label, "") {
                        ui.data_mut(|d| d.insert_temp(rem_id, on));
                        ui.close();
                    }
                }
            });
        }
    });
    // A component tried with other values isn't what the folder export writes.
    let exportable = plugin.is_none() && lang == CodeLang::Uno && played.is_none();
    let code = match generated {
        Some(Ok(code)) => code,
        None if plugin.is_none() => {
            let code = played.unwrap_or_else(|| crate::dev_mode::code(app, ui, first, lang));
            Arc::new(if rem { figcraft_engine::codegen::px_to_rem(&code, 16.0) } else { code })
        }
        pending_or_failed => {
            let error = pending_or_failed.and_then(Result::err);
            let message = error.as_ref().map_or(tr("Generating code…"), |message| message.as_str());
            let message = snippet_preview(message, 1024);
            // Keep one live region across pending and failure, including repaints of the cached error.
            let region = egui::UiBuilder::new().scope_id(ui.make_persistent_id("inspect_codegen_status"));
            let status = ui
                .scope_builder(region, |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(PAD as i8, 6))
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(message.as_ref()).font(regular(11.0)).color(t.text)).wrap().selectable(false))
                        })
                        .inner
                })
                .inner;
            a11y::status(&status, &message, "");
            ui.ctx().accesskit_node_builder(status.id, |n| n.set_live(egui::accesskit::Live::Polite));
            crate::dev_mode::plugins_section(app, ui);
            return;
        }
    };
    let preview = if plugin.is_some() { snippet_preview(&code, 8192) } else { Cow::Borrowed(code.as_str()) };
    egui::Frame::NONE
        .fill(t.field)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(10))
        .outer_margin(egui::Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(preview.as_ref()).monospace().color(t.text));
        });
    ui.add_space(8.0);
    let mut copy_clicked = copy;
    let mut export_clicked = false;
    row(ui, 32.0, |ui| {
        copy_clicked |= ui.button(trf("Copy {value}", &[("value", &label)])).clicked();
        // Uno code refers to PNG assets: the folder export writes them beside it.
        if exportable {
            export_clicked = ui.button(tr("Export to folder…")).clicked();
        }
    });
    if copy_clicked {
        app.clipboard_set_text(&code);
        app.toast(trf("Copied {value}", &[("value", &label)]));
    }
    if export_clicked {
        export_uno(app, first);
    }
    if plugin.is_none() {
        crate::dev_mode::connect_section(app, ui, &doc, first, lang);
    }
    crate::dev_mode::plugins_section(app, ui);
}

#[cfg(test)]
#[path = "inspect_export_tests.rs"]
mod export_tests;
