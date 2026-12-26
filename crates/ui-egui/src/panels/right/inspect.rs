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
    // Laid out left to right, mirrored inside the row in a right-to-left window.
    let rtl = widgets::rtl(ui);
    let (fx, flip) = (|x: f32| widgets::flip_x(rtl, r, x), |rect: Rect| widgets::flip_rect(rtl, r, rect));
    // The engine's property labels ("Width") are keys of their own.
    let label = tr(&p.label);
    // Elided before the value column (some languages' labels run longer).
    painter.text(
        pos2(fx(r.min.x + PAD), r.center().y),
        widgets::start_align(rtl),
        widgets::elide(ui, label, 96.0 - PAD - 6.0),
        regular(11.0),
        t.text_secondary,
    );
    // The style or variable, at the row's end as a chip.
    let mut right = r.max.x - widgets::PAD_RIGHT;
    if let Some(token) = &p.token {
        let galley = painter.layout_no_wrap(token.clone(), regular(10.0), t.text_secondary);
        let chip_ltr =
            Rect::from_min_max(pos2((right - galley.size().x - 12.0).max(r.min.x + 196.0), r.center().y - 9.0), pos2(right, r.center().y + 9.0));
        let chip = flip(chip_ltr);
        painter.rect_filled(chip, CornerRadius::same(4), t.field);
        painter.with_clip_rect(chip.shrink2(vec2(6.0, 0.0))).galley(
            pos2(chip.min.x + 6.0, chip.center().y - galley.size().y / 2.0),
            galley,
            t.text_secondary,
        );
        right = chip_ltr.min.x - 6.0;
    }
    let mut x = r.min.x + 96.0;
    if let Some(c) = p.color.as_deref().and_then(figcraft_color::Color::from_hex) {
        let sw = Rect::from_min_size(pos2(x, r.center().y - 6.0), vec2(12.0, 12.0));
        widgets::paint_swatch(painter, flip(sw), &Paint::solid(c));
        x += 18.0;
    }
    let value_r = flip(Rect::from_min_max(pos2(x, r.min.y), pos2(right.max(x + 10.0), r.max.y)));
    // Numbers read with the UI language's decimal separator; names and text are shown as written,
    // and a click copies the value as the engine gives it.
    let shown =
        if matches!(p.label.as_str(), "Font" | "Style" | "Font style" | "Content") { p.value.clone() } else { crate::i18n::local_numbers(&p.value) };
    painter.with_clip_rect(value_r).text(pos2(fx(x), r.center().y), widgets::start_align(rtl), shown, regular(11.0), t.text);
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
        widgets::note(ui, tr("No assets: no export settings, icons or images. Add export settings in the Design tab."), t.text_secondary);
        return;
    }
    let mut export_all_ids: Option<Vec<NodeId>> = all.then(|| assets.iter().map(|a| a.id).collect());
    let mut export_one: Option<AssetExport> = None;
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
        // Laid out left to right, mirrored inside the row in a right-to-left window.
        let rtl = widgets::rtl(ui);
        let flip = |rect: Rect| widgets::flip_rect(rtl, r, rect);
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(8.0, 1.0)), CornerRadius::same(6), t.hover);
            icons::paint(
                ui.painter(),
                flip(Rect::from_center_size(pos2(r.max.x - widgets::PAD_RIGHT - 6.0, r.center().y), vec2(12.0, 12.0))),
                Icon::Export,
                t.icon,
            );
        }
        // The preview, as exporting it paints it (a slice shows the page under it). Rows scrolled
        // out of view draw nothing, so they don't pay for a thumbnail either.
        let thumb = flip(Rect::from_min_size(pos2(r.min.x + PAD, r.center().y - ASSET_THUMB / 2.0), vec2(ASSET_THUMB, ASSET_THUMB)));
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
        let x = r.min.x + PAD + ASSET_THUMB + 10.0;
        let name_r = flip(Rect::from_min_max(pos2(x, r.min.y + 5.0), pos2(r.max.x - widgets::PAD_RIGHT, r.min.y + 27.0)));
        let name = widgets::elide(ui, &a.name, name_r.width());
        let name_at = pos2(if rtl { name_r.max.x } else { name_r.min.x }, name_r.center().y);
        ui.painter().with_clip_rect(name_r).text(name_at, widgets::start_align(rtl), &name, regular(11.0), t.text);
        // A layer showing an image also offers the file the image was imported from.
        let image_fill = doc.node(a.id).and_then(figcraft_engine::cmd::image::top_image_fill);
        let idx = state
            .formats
            .get(&a.id)
            .copied()
            .filter(|i| *i < ExportFormat::ALL.len() || (*i == ORIGINAL && image_fill.is_some()))
            .unwrap_or_else(|| ExportFormat::ALL.iter().position(|f| Some(*f) == a.settings.first().map(|s| s.format)).unwrap_or(0));
        let fmt = ExportFormat::ALL.get(idx).copied();
        let fmt_label = fmt.map_or_else(|| tr("Original"), ExportFormat::label);
        let btn = flip(Rect::from_min_size(pos2(x, r.min.y + 31.0), vec2(74.0, 20.0)));
        let btn_resp = ui.interact(btn, Id::unique(("inspect_asset_format", a.id)), Sense::click());
        a11y::combo(&btn_resp, tr("Format"), fmt_label, a11y::menu_open(&btn_resp));
        if btn_resp.hovered() {
            ui.painter().rect_filled(btn, CornerRadius::same(5), t.field);
            ui.painter().rect_stroke(btn, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), egui::StrokeKind::Inside);
        } else {
            ui.painter().rect_filled(btn, CornerRadius::same(5), t.field);
        }
        // The format at the button's start, its chevron at the end.
        let bx = |x: f32| widgets::flip_x(rtl, btn, x);
        let text_w = btn.width() - 26.0;
        ui.painter().text(
            pos2(bx(btn.min.x + 8.0), btn.center().y),
            widgets::start_align(rtl),
            widgets::elide(ui, fmt_label, text_w),
            regular(11.0),
            t.text,
        );
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(bx(btn.max.x - 9.0), btn.center().y), vec2(10.0, 10.0)),
            Icon::Chevron,
            t.icon_secondary,
        );
        menu_popup(&btn_resp).show(|ui| {
            let original = image_fill.map(|_| (ORIGINAL, tr("Original")));
            for (i, label) in original.into_iter().chain(ExportFormat::ALL.iter().enumerate().map(|(i, f)| (i, f.label()))) {
                if menu_item(ui, label, "") {
                    state.formats.insert(a.id, i);
                    ui.close();
                }
            }
        });
        if resp.clicked() && !btn_resp.hovered() {
            let stem = a.name.rsplit('/').next().unwrap_or(&a.name);
            export_one = Some(match (fmt, image_fill) {
                (None, Some(index)) => AssetExport::Original(a.id, index, stem.to_string()),
                _ => {
                    let mut setting = a.settings.first().cloned().unwrap_or_default();
                    if let Some(fmt) = fmt {
                        setting.format = fmt;
                    }
                    let file = format!("{stem}{}.{}", setting.file_suffix(), setting.format.ext());
                    AssetExport::Render(a.id, setting, file)
                }
            });
        }
    }
    ui.data_mut(|d| d.insert_temp(cache_id, state));
    if let Some(ids) = export_all_ids.take() {
        crate::export_panel::export_layers(app, &ids, true);
    } else if let Some(one) = export_one {
        match one {
            AssetExport::Render(id, setting, file) => crate::export_panel::save_one(app, &[id], &setting, &file),
            AssetExport::Original(id, index, stem) => save_original(app, id, index, &stem),
        }
    }
    ui.add_space(4.0);
}

/// The chosen-format index of an image's original file in the Inspect tab: one past the export formats.
const ORIGINAL: usize = ExportFormat::ALL.len();

/// What a click on an asset row saves.
enum AssetExport {
    /// The layer rendered by an export setting, to a file of this name.
    Render(NodeId, ExportSetting, String),
    /// The original file behind the layer's image fill at this index, named after this stem.
    Original(NodeId, usize, String),
}

/// Save the file layer `id`'s image fill `index` was imported from, byte for byte, as `stem` with
/// the image's own extension (`file.exportImage`); in the browser, a download of its `image.data`.
fn save_original(app: &mut FigApp, id: NodeId, index: usize, stem: &str) {
    let Some(ext) = app.session.doc().ok().and_then(|d| figcraft_engine::asset_handoff::original_ext(d, id, index)) else {
        app.toast(tr("The file doesn't hold this image's original"));
        return;
    };
    let file = format!("{stem}.{ext}");
    let mut params = serde_json::json!({"ids": [id], "index": index});
    if app.services.downloads() {
        if let Some(r) = app.run("image.data", params)
            && app.download(&file, &r)
        {
            app.toast(trf("Exported {name}", &[("name", &file)]));
        }
        return;
    }
    app.pick_save(tr("Export"), &file, &[ext], move |app, p| {
        params["path"] = serde_json::json!(p.to_string_lossy());
        if app.run("file.exportImage", params).is_some() {
            let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            app.toast(trf("Exported {name}", &[("name", &name)]));
        }
    });
}

/// The Inspect tab (Dev Mode): the handoff status, annotations, properties, assets and code of
/// the selected layer, or the list of what's ready for dev.
/// Write layer `id`'s Uno code and the PNG assets it refers to into a folder the user picks
/// (`inspect.exportUno`); in the browser, which has no folders, as one zip download.
pub(crate) fn export_uno(app: &mut FigApp, id: NodeId) {
    let include = app.ui.dev.include_annotations;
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
        if let Some(r) = app.run("inspect.exportUno", serde_json::json!({"id": id, "zip": true, "includeAnnotations": include}))
            && app.download(&name, &r)
        {
            done(app, &r);
        }
        return;
    }
    app.pick_folder(tr("Export to folder…"), move |app, dir| {
        if let Some(r) = app.run("inspect.exportUno", serde_json::json!({"id": id, "dir": dir.to_string_lossy(), "includeAnnotations": include})) {
            done(app, &r);
        }
    });
}

pub(super) fn inspect(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let Ok(ds) = app.session.ds() else { return };
    let doc = ds.doc.clone();
    let revision = (ds.uid, ds.revision);
    let sel = ds.selection.clone();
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
    let (description, url) = crate::component_panel::localized_component_docs(&doc, first);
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
    let can_annotate = plugin.is_none() && lang != CodeLang::Raw;
    if can_annotate {
        row(ui, 32.0, |ui| {
            if widgets::checkbox(ui, app.ui.dev.include_annotations, tr("Include annotations")) {
                app.ui.dev.include_annotations = !app.ui.dev.include_annotations;
            }
        });
    }
    // A component tried with other values isn't what the folder export writes.
    let exportable = plugin.is_none() && lang == CodeLang::Uno && played.is_none();
    let code = match generated {
        Some(Ok(code)) => code,
        None if plugin.is_none() => {
            let code = played.unwrap_or_else(|| crate::dev_mode::code(app, ui, first, lang));
            let code = if rem { figcraft_engine::codegen::px_to_rem(&code, 16.0) } else { code };
            Arc::new(if can_annotate && app.ui.dev.include_annotations {
                let key = (revision.0, revision.1, first, lang);
                let cache = &mut app.ui.dev.comments;
                if cache.as_ref().is_some_and(|(k, _)| *k != key) {
                    *cache = None;
                }
                let (_, comments) = cache.get_or_insert_with(|| (key, figcraft_engine::codegen::CodeComments::new(&doc, first, lang)));
                comments.insert(code)
            } else {
                code
            })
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
mod tests {
    use base64::Engine as _;
    use figcraft_engine::Session;
    use serde_json::json;

    use crate::component_swap_default_tests::{centre, click, tree};
    use crate::layers_drag_tests::Ui;

    #[test]
    fn inspect_downloads_the_original_and_the_chosen_crop_after_reopen() {
        struct Picker(std::path::PathBuf);
        impl crate::Services for Picker {
            fn pick_save(&mut self, _: &str, name: &str, _: &[&str]) -> crate::DialogFuture {
                Box::pin(std::future::ready(Some(self.0.join(name))))
            }
        }

        let dir = std::env::temp_dir().join(format!("figcraft-inspect-crop-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut jpeg = Vec::new();
        // Only the off-center 120 x 120 region has these two colors.
        let source = image::RgbImage::from_fn(1200, 800, |x, y| {
            image::Rgb(if (900..1020).contains(&x) && (200..320).contains(&y) {
                if y < 260 { [255, 0, 0] } else { [0, 255, 0] }
            } else {
                [0, 0, 255]
            })
        });
        source.write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
        let mut s = Session::new();
        let data = base64::engine::general_purpose::STANDARD.encode(&jpeg);
        let id = crate::present_tests::id(&s.execute("image.place", &json!({"data": data})).unwrap());
        let mut fills = s.doc().unwrap().get(id).unwrap().fills.clone();
        let figcraft_color::PaintKind::Image(image) = &mut fills[0].kind else { panic!("placed image") };
        image.scale_mode = figcraft_color::ImageScaleMode::Crop;
        image.crop = Some([0.1, 0.0, 0.0, 0.15, 0.75, 0.25]);
        s.execute("node.set", &json!({"id": id, "props": {"name": "Photo", "width": 120, "height": 120, "fills": fills}})).unwrap();
        let path = dir.join("crop.figcraft");
        s.execute("file.save", &json!({"path": path})).unwrap();

        let mut s = Session::empty();
        s.execute("file.open", &json!({"path": path})).unwrap();
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        u.app.services = Box::new(Picker(dir.clone()));
        u.app.ui.right_tab = crate::RightTab::Inspect;
        u.screen.y = 1600.0;
        u.ctx.enable_accesskit();
        for format in ["Original", "PNG"] {
            for label in ["Format", format, "Export Photo"] {
                let node = tree(&mut u).into_iter().find(|n| n.label() == Some(label)).unwrap_or_else(|| panic!("missing {label}"));
                click(&mut u, centre(&node));
            }
            u.frame(vec![]);
        }
        assert_eq!(std::fs::read(dir.join("Photo.jpg")).unwrap(), jpeg);
        let rendered = image::open(dir.join("Photo.png")).unwrap().into_rgba8();
        assert_eq!(rendered.dimensions(), (120, 120));
        for (x, y, expected) in [(15, 15, [255, 0, 0, 255]), (100, 100, [0, 255, 0, 255])] {
            assert!(rendered.get_pixel(x, y).0.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 8));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
