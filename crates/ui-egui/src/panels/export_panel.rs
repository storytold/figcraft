//! Exporting: the Design panel's Export section (a row per export setting with size, suffix,
//! format and its advanced options, PDF print settings, a preview, and "Export N layers"), the
//! page's Export button, and the export actions and print options the Export dialog shares. Every
//! change runs an `export.*` or `file.export*` command.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_doc::color::ColorProfile;
use figcraft_doc::{
    Document, ExportColorProfile, ExportFormat, ExportSetting, ExportSize, NodeId, NodeKind, PdfImageQuality, PrintSettings, VdCompat,
};
use figcraft_engine::cmd::file::export_jobs;
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::right::{common, menu_popup, menu_row, row};
use crate::theme::{Tokens, regular};
use crate::widgets::{self, FIELD_H, FieldEdit, Lead};

/// Re-render the preview at most this often (seconds) while the document changes.
const PREVIEW_REFRESH: f64 = 0.3;
/// Height of the preview box.
const PREVIEW_H: f32 = 160.0;

/// The Export section for the selected layers.
/// What the Export section shows of the selection, kept while the document and the selection
/// stay the same ([`crate::selection_cache`]).
#[derive(Clone)]
struct Exports {
    /// The settings every selected layer has (none when they differ: `mixed`).
    list: Vec<ExportSetting>,
    mixed: bool,
    /// Every selected layer is a text layer.
    text: bool,
    /// The layers an export writes, the first one's preview (one selected layer only), and the
    /// button's label.
    layers: BTreeSet<NodeId>,
    first: Option<NodeId>,
    name: Option<String>,
}

fn exports(doc: &Document, sel: &[NodeId]) -> Exports {
    let shared = common(doc, sel, |n| n.exports.clone());
    let jobs = export_jobs(doc, sel);
    let layers: BTreeSet<NodeId> = jobs.iter().map(|j| j.id).collect();
    Exports {
        mixed: shared.is_none() && sel.len() > 1,
        list: shared.unwrap_or_default(),
        text: sel.iter().all(|i| matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Text(_)))),
        first: jobs.first().map(|j| j.id),
        name: layers.first().and_then(|i| doc.node(*i)).map(|n| n.name.clone()),
        layers,
    }
}

pub fn section(app: &mut FigApp, ui: &mut Ui, doc: &Arc<Document>, sel: &[NodeId]) {
    let t = Tokens::get(ui.ctx());
    let ids = sel.to_vec();
    let Exports { list, mixed, text, layers, first, name } = crate::selection_cache::cached(ui.ctx(), "exports", doc, sel, &[], || exports(doc, sel));
    let tip = if mixed { tr("Replace mixed export settings") } else { tr("Add export setting") };
    // An app project layout picks its own scales and formats: the settings and their preview
    // don't apply while one is chosen, so they are shown disabled, and so is adding one.
    let own_settings = app.ui.export_layout.is_none();
    if widgets::section_header_enabled(ui, tr("Export"), &[(Icon::Plus, tip)], list.is_empty(), own_settings).is_some() {
        if mixed {
            app.set_props(&ids, json!({"exports": [ExportSetting::default()]}));
        } else {
            app.run("export.add", json!({"ids": ids}));
        }
    }
    if mixed {
        widgets::note(ui, tr("Click + to replace mixed content"), t.text_secondary);
    }
    let preview_idx_id = Id::unique("export_preview_index");
    let mut preview_idx: usize = ui.data(|d| d.get_temp(preview_idx_id)).unwrap_or(0);
    ui.add_enabled_ui(own_settings, |ui| {
        for (i, e) in list.iter().enumerate() {
            if setting_row(app, ui, &ids, i, e, text, doc.color_profile) {
                preview_idx = i;
            }
        }
        // The preview and the layers' own export need settings; an app project layout doesn't.
        if let Some(first) = first {
            // The preview is of one asset: a multi-selection still exports, without one.
            if sel.len() == 1 {
                preview(app, ui, doc, first, &list, &mut preview_idx);
            }
            ui.data_mut(|d| d.insert_temp(preview_idx_id, preview_idx));
        }
    });
    if sel.is_empty() {
        return;
    }
    let layout = layout_row(app, ui);
    if layout.is_some() && !list.is_empty() {
        widgets::note(ui, tr("The layout sets the scales and formats: the export settings above don't apply"), t.text_secondary);
    }
    if layout.is_none() && first.is_none() {
        return;
    }
    let label = match (layout, layers.len(), name) {
        // A layout writes every selected layer, with or without settings.
        (Some(_), ..) => trn("Export {n} layers", sel.len(), &[]),
        (None, 1, Some(name)) => trf("Export {name}", &[("name", &name)]),
        (None, k, _) => trn("Export {n} layers", k, &[]),
    };
    if wide_button(ui, &label) {
        match layout {
            Some(layout) => {
                let params = layout_params(app, sel, layout);
                export_files(app, params);
            }
            None => export_layers(app, sel, false),
        }
    }
}

/// The app project layouts (`file.exportLayers {layout}`, #1689): `layout`, its name and the files
/// it writes. The Export section and the Export dialog offer them.
pub(crate) const APP_LAYOUTS: [(&str, &str, &str); 3] = [
    ("flutter", tr_noop("Flutter: 1x, 2x and 3x"), tr_noop("name.png, 2.0x/name.png and 3.0x/name.png")),
    ("ios", tr_noop("iOS image set: 1x, 2x and 3x"), tr_noop("name.imageset/ with name.png, name@2x.png, name@3x.png and Contents.json")),
    (
        "android",
        tr_noop("Android: mdpi to xxxhdpi"),
        tr_noop("drawable-mdpi/ to drawable-xxxhdpi/, at 1x, 1.5x, 2x, 3x and 4x; a layer of vector shapes only as drawable/name.xml"),
    ),
];

/// `file.exportLayers` params writing `ids` in app `layout`; Android takes the Vector Drawable choice.
pub(crate) fn layout_params(app: &FigApp, ids: &[NodeId], layout: &str) -> Value {
    let mut params = json!({"ids": ids, "layout": layout});
    if layout == "android" {
        params["vectorDrawables"] = json!(app.ui.export_vector_drawables);
    }
    params
}

/// An Android layout export waiting for an answer: the folder already holds the other form of
/// resources it writes (`drawable/name.xml`, or density PNGs), which Android could keep using.
#[derive(Clone, Debug)]
pub struct ExportReplace {
    /// The `file.exportLayers` params, `dir` included.
    pub(crate) params: Value,
    /// The files it would remove, relative to `dir`.
    pub(crate) files: BTreeMap<String, String>,
    /// The uid of the file it exports from: answered while another file is open, it is cancelled.
    pub(crate) doc: u64,
    /// The files it writes, relative to `dir`, as they were when it was asked: when a layer was
    /// renamed, added or redrawn meanwhile, it is cancelled rather than writing files nobody saw.
    pub(crate) plan: Vec<String>,
}

/// The uid of the file open in the window.
fn open_file(app: &FigApp) -> Option<u64> {
    app.session.ds().ok().map(|d| d.uid)
}

/// An export started from file `doc` whose answer came while another file is open (its ids and
/// names would be another file's): it is cancelled, writing and removing nothing.
fn moved_on(app: &mut FigApp, doc: u64) -> bool {
    let moved = open_file(app) != Some(doc);
    if moved {
        app.toast(tr("Export cancelled: another file is open now"));
    }
    moved
}

/// The files `params` (an Android layout export into `dir`) would replace: none for other exports.
fn replaced_files(app: &mut FigApp, params: &Value) -> Option<BTreeMap<String, String>> {
    let (Some("android"), Some(dir)) = (params["layout"].as_str(), params["dir"].as_str()) else { return Some(BTreeMap::new()) };
    let ids: Vec<NodeId> = serde_json::from_value(params["ids"].clone()).unwrap_or_default();
    let drawables = params["vectorDrawables"].as_bool().unwrap_or(true);
    match app.session.doc().and_then(|doc| figcraft_engine::cmd::file::android_conflicts(doc, &ids, drawables, dir)) {
        Ok(files) => Some(files),
        Err(e) => {
            app.toast(e.to_string());
            None
        }
    }
}

/// The files an Android layout export with `params` writes, relative to its folder.
fn planned_files(app: &FigApp, params: &Value) -> Vec<String> {
    let ids: Vec<NodeId> = serde_json::from_value(params["ids"].clone()).unwrap_or_default();
    let drawables = params["vectorDrawables"].as_bool().unwrap_or(true);
    app.session.doc().map(|doc| figcraft_engine::cmd::file::android_files(doc, &ids, drawables)).unwrap_or_default()
}

/// Act on the replace question: Replace exports and removes the files listed, Cancel writes and
/// removes nothing. When the files it writes changed while it was asked (a layer was renamed,
/// say), it is cancelled; when only the files to replace changed (the folder changed), it is
/// asked again with the files found now. The engine is only allowed to remove the files listed,
/// and refuses the export if it finds another.
pub(crate) fn answer_replace(app: &mut FigApp, replace: bool) {
    let Some(ExportReplace { mut params, files, doc, plan }) = app.ui.export_replace.take() else { return };
    if !replace || moved_on(app, doc) {
        return;
    }
    if planned_files(app, &params) != plan {
        app.toast(tr("Export cancelled: the layers changed while it was asked"));
        return;
    }
    let Some(now) = replaced_files(app, &params) else { return };
    if now != files {
        if now.is_empty() {
            // Nothing to replace any more: the export needs no answer.
            if let Some(r) = app.run("file.exportLayers", params) {
                exported_toast(app, &r, true);
            }
        } else {
            app.ui.export_replace = Some(ExportReplace { params, files: now, doc, plan });
        }
        return;
    }
    params["replace"] = json!(files.keys().collect::<Vec<_>>());
    params["replaceStamps"] = json!(files);
    if let Some(r) = app.run("file.exportLayers", params) {
        exported_toast(app, &r, true);
    }
}

/// The question before an Android layout export replaces files already in the folder, listing
/// them (Cancel is the default: Escape and the close button answer it).
pub(crate) fn replace_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some((files, doc)) = app.ui.export_replace.as_ref().map(|q| (q.files.clone(), q.doc)) else { return };
    // Another file was opened or picked meanwhile: the question isn't about it.
    if moved_on(app, doc) {
        app.ui.export_replace = None;
        return;
    }
    let t = Tokens::get(ctx);
    let mut open = true;
    let mut answer = None;
    crate::dialogs::window(tr("Replace files?"), ctx).order(egui::Order::Foreground).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        let text = trn(
            "This folder already has {n} files of these resources in their other form. Android could keep using them instead of the new files. Replace removes them.",
            files.len(),
            &[],
        );
        widgets::label(ui, &text, t.text);
        ui.add_space(8.0);
        egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
            for f in files.keys() {
                widgets::label(ui, f, t.text_secondary);
            }
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, tr("Cancel"), false, true).clicked() {
                answer = Some(false);
            }
            if widgets::button(ui, tr("Replace"), true, true).clicked() {
                answer = Some(true);
            }
        });
    });
    if !open {
        answer = Some(false);
    }
    if let Some(replace) = answer {
        answer_replace(app, replace);
    }
}

/// Android's choice for layers drawn only by vector shapes: one Vector Drawable, or density PNGs.
pub(crate) fn vector_drawables_option(app: &mut FigApp, ui: &mut Ui, label: &str) {
    if widgets::checkbox(ui, app.ui.export_vector_drawables, label) {
        app.ui.export_vector_drawables = !app.ui.export_vector_drawables;
    }
}

/// The Export section's layout: each layer's own settings, or an app project's folders (with
/// Android's Vector Drawable choice under it). Returns the app layout picked.
fn layout_row(app: &mut FigApp, ui: &mut Ui) -> Option<&'static str> {
    let t = Tokens::get(ui.ctx());
    let own = tr("Each layer's own settings");
    let shown = APP_LAYOUTS.iter().find(|(l, ..)| app.ui.export_layout == Some(*l)).map_or(own, |(_, name, _)| tr(name));
    let mut picked = None;
    row(ui, 32.0, |ui| {
        widgets::label(ui, tr("Layout"), t.text_secondary);
        let w = (ui.available_width() - 4.0).max(48.0);
        let resp = widgets::dropdown(ui, shown, w, None);
        // Named after its visible label, the layout picked as its value.
        crate::a11y::combo(&resp, tr("Layout"), shown, crate::a11y::menu_open(&resp));
        menu_popup(&resp).show(|ui| {
            if menu_row(ui, own, "", 0.0, |_, _, _| {}).clicked() {
                picked = Some(None);
                ui.close();
            }
            for (layout, name, tip) in APP_LAYOUTS {
                if menu_row(ui, tr(name), "", 0.0, |_, _, _| {}).on_hover_text(tr(tip)).clicked() {
                    picked = Some(Some(layout));
                    ui.close();
                }
            }
        });
    });
    if let Some(layout) = picked {
        app.ui.export_layout = layout;
    }
    if app.ui.export_layout == Some("android") {
        row(ui, 28.0, |ui| vector_drawables_option(app, ui, tr("Vector layers as drawable/name.xml")));
    }
    app.ui.export_layout
}

/// One export setting: size (typed or picked; images only, SVG and PDF are vector), suffix,
/// format, advanced options and remove; a PDF's print settings or a JPG's quality under it. `text`: every layer in
/// `ids` is a text layer; `file`: the document's color profile. Returns whether the user
/// interacted with this row (to focus its preview).
fn setting_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], i: usize, e: &ExportSetting, text: bool, file: ColorProfile) -> bool {
    let mut active = false;
    row(ui, 32.0, |ui| {
        // Tighter spacing so the advanced options and remove buttons fit beside the fields.
        ui.spacing_mut().item_spacing.x = 4.0;
        let (format_w, button, gap) = (54.0, 22.0, ui.spacing().item_spacing.x);
        let size_w = e.format.is_raster().then_some(52.0);
        let suffix_w = (ui.available_width() - size_w.map_or(0.0, |w| w + gap) - format_w - button * 2.0 - gap * 3.0).max(32.0);
        if let Some(size_w) = size_w {
            let presets: Vec<String> =
                ExportSize::SCALES.iter().map(|value| ExportSize::Scale { value: *value }.label()).chain(["512w".into(), "512h".into()]).collect();
            if let Some(s) = widgets::combo_field(ui, Id::unique(("export_size", i)), &e.size.label(), size_w, &presets)
                && ExportSize::parse(&s) != Some(e.size)
            {
                app.run("export.update", json!({"ids": ids, "index": i, "size": s}));
                active = true;
            }
        }
        if let Some(sfx) = widgets::text_field(ui, Id::unique(("export_suffix", i)), &e.suffix, suffix_w, tr("Suffix"))
            && sfx != e.suffix
        {
            app.run("export.update", json!({"ids": ids, "index": i, "suffix": sfx}));
            active = true;
        }
        let mut resp = widgets::dropdown(ui, e.format.label(), format_w, None);
        if let Some(tip) = format_tip(e.format) {
            resp = resp.on_hover_text(tip);
        }
        menu_popup(&resp).show(|ui| {
            for f in ExportFormat::ALL {
                let item = menu_row(ui, f.label(), "", 0.0, |_, _, _| {});
                let item = match format_tip(f) {
                    Some(tip) => item.on_hover_text(tip),
                    None => item,
                };
                if item.clicked() {
                    app.run("export.update", json!({"ids": ids, "index": i, "format": f.ext()}));
                    active = true;
                    ui.close();
                }
            }
        });
        let more = icons::button(ui, Icon::Dots, button, false, tr("Export settings"));
        if more.clicked() {
            active = true;
        }
        egui::Popup::from_toggle_button_response(&more)
            .id(Id::unique(("export_more", i)))
            .width(216.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                if let Some(mut params) = advanced_options(ui, e, text, file) {
                    params["ids"] = json!(ids);
                    params["index"] = json!(i);
                    app.run("export.update", params);
                    active = true;
                }
            });
        if icons::button(ui, Icon::Minus, button, false, tr("Remove export setting")).clicked() {
            app.run("export.remove", json!({"ids": ids, "index": i}));
        }
    });
    if e.format == ExportFormat::Pdf {
        print_row(app, ui, ids, i, &e.print);
    }
    if e.format == ExportFormat::Jpg && quality_row(app, ui, ids, i, e.quality()) {
        active = true;
    }
    active
}

/// A JPG setting's quality: a field from 1 to 100 (`quality`, the setting's own made safe). A typed
/// value or a finished scrub sets it, rounded and clamped, as one step. Returns whether it changed.
fn quality_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], i: usize, quality: u8) -> bool {
    let t = Tokens::get(ui.ctx());
    let mut changed = false;
    row(ui, 26.0, |ui| {
        widgets::label(ui, tr("Quality"), t.text_secondary);
        let w = (ui.available_width() - 4.0).max(48.0);
        if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
            widgets::number_field(ui, Id::unique(("export_quality", i)), Lead::Named(tr("Quality")), Some(f64::from(quality)), "", w, 1.0)
            && let Some(q) = clamp_quality(v)
            && q != quality
        {
            app.run("export.update", json!({"ids": ids, "index": i, "quality": q}));
            changed = true;
        }
    });
    changed
}

/// A typed or scrubbed quality as the setting takes it: a whole number from 1 to 100 (None for
/// what isn't a number).
fn clamp_quality(v: f64) -> Option<u8> {
    v.is_finite().then(|| v.round().clamp(1.0, 100.0) as u8)
}

/// What a format's short label doesn't say ("XML" is an Android Vector Drawable), for its tooltip.
pub(crate) fn format_tip(f: ExportFormat) -> Option<&'static str> {
    match f {
        ExportFormat::VectorDrawable => Some(tr("Android Vector Drawable")),
        _ => None,
    }
}

/// The Android Vector Drawable compatibility modes, as the advanced options list them.
/// Best effort approximates what the format can't draw (with a warning), exact only leaves it out
/// (with a warning), ignore leaves it out silently.
const VD_COMPAT: [(VdCompat, &str); 3] =
    [(VdCompat::BestEffort, tr_noop("Best effort")), (VdCompat::Exact, tr_noop("Exact only")), (VdCompat::Ignore, tr_noop("Ignore unsupported"))];

/// The PDF image qualities, as the advanced options list them.
const PDF_QUALITY: [(PdfImageQuality, &str); 3] =
    [(PdfImageQuality::Low, tr_noop("Low")), (PdfImageQuality::Medium, tr_noop("Medium")), (PdfImageQuality::High, tr_noop("High"))];

/// A setting's advanced options: ignore overlapping layers (`contentsOnly`), include bounding box
/// for text layers (and for any setting that has it on, so it can be turned off); for SVG outline
/// text, the id attribute and simplified strokes; for XML (Android Vector Drawable) the id attribute
/// (as `android:name`) and the compatibility mode; for PDF the image quality; for PNG, JPG and WebP
/// the color profile (`file` is the document's). Returns the changed option as command params.
fn advanced_options(ui: &mut Ui, e: &ExportSetting, text: bool, file: ColorProfile) -> Option<Value> {
    let mut out = None;
    let mut option = |ui: &mut Ui, key: &str, on: bool, label: &str| {
        if widgets::checkbox(ui, on, label) {
            out = Some(json!({ key: !on }));
        }
    };
    option(ui, "contentsOnly", e.contents_only, tr("Ignore overlapping layers"));
    if text || e.include_bounding_box {
        option(ui, "includeBoundingBox", e.include_bounding_box, tr("Include bounding box"));
    }
    if e.format == ExportFormat::Svg {
        option(ui, "svgOutlineText", e.svg_outline_text, tr("Outline text"));
        option(ui, "svgIdAttribute", e.svg_id_attribute, tr("Include id attribute"));
        option(ui, "svgSimplifyStroke", e.svg_simplify_stroke, tr("Simplify stroke"));
    }
    if e.format == ExportFormat::VectorDrawable {
        option(ui, "svgIdAttribute", e.svg_id_attribute, tr("Include id attribute"));
        ui.add_space(4.0);
        widgets::label(ui, tr("Compatibility"), Tokens::get(ui.ctx()).text_secondary);
        for (mode, label) in VD_COMPAT {
            let on = e.vd_compat == mode;
            if widgets::radio(ui, on, tr(label)) && !on {
                out = Some(json!({"vdCompat": mode.key()}));
            }
        }
    }
    if e.format == ExportFormat::Pdf {
        ui.add_space(4.0);
        widgets::label(ui, tr("Image quality"), Tokens::get(ui.ctx()).text_secondary);
        for (q, label) in PDF_QUALITY {
            let on = e.pdf_quality == q;
            if widgets::radio(ui, on, tr(label)) && !on {
                out = Some(json!({"pdfQuality": q.key()}));
            }
        }
    }
    if e.format.is_raster() {
        ui.add_space(4.0);
        widgets::label(ui, tr("Color profile"), Tokens::get(ui.ctx()).text_secondary);
        for p in ExportColorProfile::ALL {
            let on = e.color_profile == p;
            if widgets::radio(ui, on, &color_profile_label(p, file)) && !on {
                out = Some(json!({"colorProfile": p.key()}));
            }
        }
    }
    out
}

/// How the advanced options name an export color profile: "Same as file (Display P3)" names the
/// profile of `file`, the document's.
fn color_profile_label(p: ExportColorProfile, file: ColorProfile) -> String {
    match p {
        ExportColorProfile::SameAsFile => trf("Same as file ({profile})", &[("profile", &file.label())]),
        p => p.resolve(file).label().to_string(),
    }
}

/// A PDF setting's print settings: a summary row that opens them.
fn print_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], i: usize, p: &PrintSettings) {
    let t = Tokens::get(ui.ctx());
    row(ui, 26.0, |ui| {
        let open_id = Id::unique(("export_print", i));
        let open = egui::Popup::is_id_open(ui.ctx(), open_id);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), FIELD_H), Sense::click());
        if resp.hovered() || open {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        let label = ui.painter().layout(print_summary(p), regular(11.0), t.text_secondary, r.width() - 32.0);
        ui.painter().galley(pos2(r.min.x + 8.0, r.center().y - label.size().y / 2.0), label, t.text_secondary);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.max.x - 12.0, r.center().y), vec2(14.0, 14.0)), Icon::Dots, t.icon_secondary);
        egui::Popup::from_toggle_button_response(&resp.on_hover_text(tr("PDF print settings")))
            .id(open_id)
            .width(216.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                if let Some(next) = print_options(ui, Id::unique(("export_print_fields", i)), p) {
                    let mut params = print_params(&next);
                    params["ids"] = json!(ids);
                    params["index"] = json!(i);
                    app.run("export.update", params);
                }
            });
    });
}

/// "3 mm bleed, crop marks, CMYK" (or "RGB, no bleed").
fn print_summary(p: &PrintSettings) -> String {
    let mut parts = Vec::new();
    if p.bleed() > 0.0 {
        parts.push(trf("{length} bleed", &[("length", &PrintSettings::length_label(p.bleed()))]));
    }
    if p.crop_marks {
        parts.push(tr("crop marks").to_string());
    }
    if p.bleed_marks && p.bleed() > 0.0 {
        parts.push(tr("bleed marks").to_string());
    }
    parts.push(match (p.cmyk, p.writes_output_intent()) {
        (true, true) => tr("CMYK with its profile").to_string(),
        (true, false) => "CMYK".to_string(),
        _ => "RGB".to_string(),
    });
    if p.bleed() <= 0.0 && !p.marks() {
        parts.push(tr("no bleed").to_string());
    }
    let s = parts.join(", ");
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or(s)
}

/// PDF print options: bleed (typed with a unit: "3 mm", "0.125 in", "9 pt"; anything else keeps
/// the bleed), crop and bleed marks, CMYK colour and, with CMYK, its profile embedded as the
/// output intent. Returns the options when one changed.
pub(crate) fn print_options(ui: &mut Ui, id: Id, p: &PrintSettings) -> Option<PrintSettings> {
    let t = Tokens::get(ui.ctx());
    let mut next = *p;
    ui.horizontal(|ui| {
        widgets::label(ui, tr("Bleed"), t.text_secondary);
        let w = (ui.available_width() - 4.0).max(48.0);
        if let Some(b) = widgets::text_field(ui, id.with("bleed"), &PrintSettings::length_label(p.bleed()), w, "0 mm")
            .and_then(|v| PrintSettings::parse_length(&v))
            .filter(|b| *b <= PrintSettings::MAX_BLEED)
        {
            next.bleed = b;
        }
    });
    for (on, label) in [(&mut next.crop_marks, tr("Crop marks")), (&mut next.bleed_marks, tr("Bleed marks")), (&mut next.cmyk, tr("CMYK colour"))] {
        if widgets::checkbox(ui, *on, label) {
            *on = !*on;
        }
    }
    if next.cmyk && widgets::checkbox(ui, next.output_intent, tr("Embed CMYK profile")) {
        next.output_intent = !next.output_intent;
    }
    // Turning CMYK off drops its profile too.
    if p.cmyk && !next.cmyk {
        next.output_intent = false;
    }
    if p.bleed_marks && p.bleed() <= 0.0 {
        widgets::label(ui, tr("Bleed marks need a bleed"), t.text_secondary);
    }
    (next != *p).then_some(next)
}

/// Print options as command params (`bleed`, `cropMarks`, `bleedMarks`, `cmyk`, `outputIntent`).
pub(crate) fn print_params(p: &PrintSettings) -> Value {
    json!({"bleed": p.bleed(), "cropMarks": p.crop_marks, "bleedMarks": p.bleed_marks, "cmyk": p.cmyk, "outputIntent": p.writes_output_intent()})
}

/// `file.export` params for `setting`: its size, format and options (PDF: its print options).
pub(crate) fn setting_params(setting: &ExportSetting) -> Value {
    let mut params = serde_json::to_value(setting).unwrap_or_else(|_| json!({}));
    if let Value::Object(m) = &mut params {
        m.remove("print");
        m.remove("suffix");
        if setting.format == ExportFormat::Pdf
            && let Value::Object(p) = print_params(&setting.print)
        {
            m.extend(p);
        }
    }
    params
}

/// The rendered preview, cached per layer, preview-affecting options, and document revision.
#[derive(Clone)]
struct PreviewTex {
    id: NodeId,
    format: ExportFormat,
    contents_only: bool,
    include_bounding_box: bool,
    revision: u64,
    at: f64,
    tex: Option<egui::TextureHandle>,
}

fn setting_short_label(i: usize, e: &ExportSetting) -> String {
    if e.format.is_raster() { format!("{}: {} {}", i + 1, e.size.label(), e.format.label()) } else { format!("{}: {}", i + 1, e.format.label()) }
}

/// A "Preview" disclosure row; open, it shows the layer as the active export setting exports it.
fn preview(app: &mut FigApp, ui: &mut Ui, doc: &Document, id: NodeId, settings: &[ExportSetting], preview_idx: &mut usize) {
    let t = Tokens::get(ui.ctx());
    let mut open = app.ui.export_thumb;
    let active_idx = if settings.is_empty() { 0 } else { (*preview_idx).min(settings.len() - 1) };
    *preview_idx = active_idx;
    let setting = settings.get(active_idx).cloned().or_else(|| doc.node(id).and_then(|n| n.exports.first()).cloned()).unwrap_or_default();
    row(ui, 28.0, |ui| {
        let selector_w = if settings.len() > 1 { 80.0 } else { 0.0 };
        let toggle_w = (ui.available_width() - selector_w).max(40.0);
        let (r, resp) = ui.allocate_exact_size(vec2(toggle_w, FIELD_H), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        let rtl = crate::widgets::rtl(ui);
        let icon = match (open, rtl) {
            (true, _) => Icon::Chevron,
            (false, false) => Icon::ChevronRight,
            (false, true) => Icon::ChevronLeft,
        };
        let x = |at: f32| crate::widgets::flip_x(rtl, r, at);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(x(r.min.x + 8.0), r.center().y), vec2(12.0, 12.0)), icon, t.icon_secondary);
        let align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
        ui.painter().text(pos2(x(r.min.x + 20.0), r.center().y), align, tr("Preview"), regular(11.0), t.text);
        if resp.clicked() {
            open = !open;
        }
        if settings.len() > 1 {
            let resp = widgets::dropdown(ui, &setting_short_label(active_idx, &setting), selector_w - 4.0, None);
            menu_popup(&resp).show(|ui| {
                for (i, s) in settings.iter().enumerate() {
                    if crate::right::menu_check(ui, i == active_idx, &setting_short_label(i, s), "") {
                        *preview_idx = i;
                        ui.close();
                    }
                }
            });
        }
    });
    app.ui.export_thumb = open;
    if !open {
        return;
    }
    let revision = app.session.ds().map(|d| d.revision).unwrap_or(0);
    let now = ui.input(|i| i.time);
    let cache_id = Id::unique("export_preview_tex");
    let cached: Option<PreviewTex> = ui.data(|d| d.get_temp(cache_id));
    let same_opts = |c: &PreviewTex| {
        c.id == id && c.format == setting.format && c.contents_only == setting.contents_only && c.include_bounding_box == setting.include_bounding_box
    };
    let stale = cached.as_ref().is_none_or(|c| !same_opts(c) || c.revision != revision);
    let due = cached.as_ref().is_none_or(|c| !same_opts(c) || now - c.at >= PREVIEW_REFRESH);
    let tex = match cached {
        Some(c) if !stale || !due => {
            if stale {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(PREVIEW_REFRESH));
            }
            c.tex
        }
        _ => {
            let px = ui.available_width() * ui.ctx().pixels_per_point();
            // The preview leaves out what the export does (fills hidden from exports).
            let tex = crate::assets_panel::thumbnail_for_setting(ui.ctx(), &doc.for_export(), id, &setting, px);
            ui.data_mut(|d| {
                d.insert_temp(
                    cache_id,
                    PreviewTex {
                        id,
                        format: setting.format,
                        contents_only: setting.contents_only,
                        include_bounding_box: setting.include_bounding_box,
                        revision,
                        at: now,
                        tex: tex.clone(),
                    },
                )
            });
            tex
        }
    };
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, PREVIEW_H + 8.0), Sense::hover());
    // The section's margins: 16 in from the left, 8 from the right — not 16 on both sides.
    let frame = Rect::from_min_max(pos2(r.min.x + widgets::PAD, r.min.y), pos2(r.max.x - widgets::PAD_RIGHT, r.max.y - 8.0));
    widgets::checker(&ui.painter().with_clip_rect(frame), frame, 8.0);
    ui.painter().rect_stroke(frame, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
    if let Some(tex) = tex {
        let [tw, th] = tex.size().map(|v| v.max(1) as f32);
        // Fit the box, never past the texture's own pixels.
        let k = ((frame.width() - 16.0) / tw).min((frame.height() - 16.0) / th).min(1.0 / ui.ctx().pixels_per_point().max(0.5)).max(0.0);
        let img = Rect::from_center_size(frame.center(), vec2(tw * k, th * k));
        ui.painter().image(tex.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
}

/// A full-width outlined button row; true when clicked.
pub(crate) fn wide_button(ui: &mut Ui, label: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let mut clicked = false;
    row(ui, 40.0, |ui| {
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(vec2(w, FIELD_H), Sense::click());
        crate::a11y::named_button(&resp, label);
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
        // One line inside the button: a long layer name ends with an ellipsis and shows in full on
        // hover (#1650).
        let shown = widgets::elide(ui, &label.replace(['\r', '\n'], " "), w - 16.0);
        let galley = ui.painter().layout_no_wrap(shown.clone(), regular(11.0), t.text);
        ui.painter().galley(r.center() - galley.size() / 2.0, galley, t.text);
        let resp = if shown == label { resp } else { resp.on_hover_text(label) };
        clicked = resp.clicked();
    });
    clicked
}

/// Export `ids` with their export settings (`assets`: the Inspect tab's assets in and under them):
/// one file through a save dialog, several into a folder.
pub(crate) fn export_layers(app: &mut FigApp, ids: &[NodeId], assets: bool) {
    let jobs = match app.session.doc() {
        Ok(doc) if assets => figcraft_engine::devinspect::asset_jobs(doc, ids),
        Ok(doc) => export_jobs(doc, ids),
        Err(_) => return,
    };
    match jobs.as_slice() {
        [] => {}
        // The suggested name keeps only the file's own name (a layer's folders apply to folders).
        [one] => save_one(app, &[one.id], &one.setting, one.file.rsplit('/').next().unwrap_or(&one.file)),
        _ => export_files(app, json!({"ids": ids, "assets": assets})),
    }
}

/// Run `file.exportLayers` with `params` into a folder the user picks. No folders in the browser,
/// and it lets a page start one download at a time: the files arrive together as one zip (#969).
pub(crate) fn export_files(app: &mut FigApp, params: Value) {
    export_files_if(app, params, |_, _| true);
}

/// [`export_files`], written only when `still` holds just before writing (after the folder is
/// picked): what was confirmed may have changed while the picker was open. `still` may bring the
/// parameters up to date with the file as it is then.
pub(crate) fn export_files_if(app: &mut FigApp, mut params: Value, still: impl FnOnce(&mut FigApp, &mut Value) -> bool + 'static) {
    let layout = params.get("layout").is_some();
    if app.services.downloads() {
        if !still(app, &mut params) {
            return;
        }
        let name = format!("{}.zip", app.session.doc().map_or("Export", |d| d.name.as_str()));
        params["zip"] = json!(true);
        if let Some(r) = app.run("file.exportLayers", params)
            && app.download(&name, &r)
        {
            exported_toast(app, &r, layout);
        }
        return;
    }
    // The layers are this file's: picking the folder can take a while, and another file may be
    // open by then.
    let Some(doc) = open_file(app) else { return };
    app.pick_folder(tr("Export"), move |app, dir| {
        if moved_on(app, doc) {
            return;
        }
        if !still(app, &mut params) {
            return;
        }
        params["dir"] = json!(dir.to_string_lossy());
        // Files of the same resources in their other form are only removed once the person agrees.
        let Some(files) = replaced_files(app, &params) else { return };
        if !files.is_empty() {
            let plan = planned_files(app, &params);
            app.ui.export_replace = Some(ExportReplace { params, files, doc, plan });
            return;
        }
        if let Some(r) = app.run("file.exportLayers", params) {
            exported_toast(app, &r, layout);
        }
    });
}

/// What a `file.exportLayers` result `r` wrote. With a `layout`, the layers the engine's file
/// limit left out come first; Android Vector Drawables say what they changed or left out, and
/// the outdated files a layout replaced (once the person agreed) are counted.
fn exported_toast(app: &mut FigApp, r: &Value, layout: bool) {
    let files = r["files"].as_array().map_or(&[][..], Vec::as_slice);
    let left_out = if layout { r["skipped"].as_u64().unwrap_or(0) as usize } else { 0 };
    let changed = files.iter().any(|f| f["warnings"].as_array().is_some_and(|w| !w.is_empty()));
    let msg = if left_out > 0 {
        trn("{n} layers were left out: too many files for one export", left_out, &[])
    } else if changed {
        trn("Exported {n} files; some content was changed or left out", files.len(), &[])
    } else {
        trn("Exported {n} files", files.len(), &[])
    };
    // Android files of the other form of a resource, removed with `replace`.
    let removed = r["removed"].as_array().map_or(0, Vec::len);
    app.toast(if removed > 0 { format!("{msg}; {}", trn("removed {n} outdated files of the same resources", removed, &[])) } else { msg });
}

/// Export `ids` together as one file with `setting`, through a save dialog suggesting `file`.
pub(crate) fn save_one(app: &mut FigApp, ids: &[NodeId], setting: &ExportSetting, file: &str) {
    save_one_if(app, ids, setting, file, |_| true);
}

/// [`save_one`], written only when `still` holds just before writing (after the file is picked):
/// what was confirmed may have changed while the save dialog was open.
pub(crate) fn save_one_if(app: &mut FigApp, ids: &[NodeId], setting: &ExportSetting, file: &str, still: impl FnOnce(&mut FigApp) -> bool + 'static) {
    let ext = setting.format.ext();
    let mut params = setting_params(setting);
    params["ids"] = json!(ids);
    if app.services.downloads() {
        if !still(app) {
            return;
        }
        if let Some(r) = app.run("file.export", params)
            && app.download(file, &r)
        {
            app.toast(trf("Exported {name}", &[("name", &file)]));
        }
        return;
    }
    app.pick_save(tr("Export"), file, &[ext], move |app, p| {
        if !still(app) {
            return;
        }
        params["path"] = json!(p.to_string_lossy());
        if let Some(r) = app.run("file.export", params) {
            let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            // Android Vector Drawables say what they changed or left out.
            app.toast(match r["warnings"].as_array().map_or(0, Vec::len) {
                0 => trf("Exported {name}", &[("name", &name)]),
                n => trn("Exported {name}; {n} kinds of content were changed or left out", n, &[("name", &name)]),
            });
        }
    });
}

/// The file name a one-off export of `ids` suggests: the first layer's name (or `fallback`) with
/// the setting's suffix.
pub(crate) fn suggested_name(doc: &Document, ids: &[NodeId], setting: &ExportSetting, fallback: &str) -> String {
    let name = ids.first().and_then(|i| doc.node(*i)).map_or(fallback, |n| n.name.as_str());
    format!("{name}{}.{}", setting.file_suffix(), setting.format.ext())
}

/// The page's Export section: the whole page as one PNG.
pub fn page_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId) {
    widgets::section_header(ui, tr("Export"), &[], false);
    if wide_button(ui, tr("Export page as PNG")) {
        let all: Vec<NodeId> = doc.node(page).map(|p| p.children.clone()).unwrap_or_default();
        let setting = ExportSetting::default();
        let page_name = doc.node(page).map_or(tr("Page"), |p| p.name.as_str());
        let file = format!("{page_name}.{}", setting.format.ext());
        save_one(app, &all, &setting, &file);
    }
}
