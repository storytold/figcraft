//! Exporting: the Design panel's Export section (a row per export setting with size, suffix,
//! format and its advanced options, PDF print settings, a preview, and "Export N layers"), the
//! page's own export settings and Export button, and the export actions and print options the Export dialog shares. Every
//! change runs an `export.*` or `file.export*` command.

use std::collections::BTreeSet;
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
    if widgets::section_header(ui, tr("Export"), &[(Icon::Plus, tip)], list.is_empty()).is_some() {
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
    for (i, e) in list.iter().enumerate() {
        if setting_row(app, ui, &ids, Row { i, page: None }, e, text, doc.color_profile) {
            preview_idx = i;
        }
    }
    let Some(first) = first else { return };
    // The preview is of one asset: a multi-selection still exports, without one.
    if sel.len() == 1 {
        preview(app, ui, doc, first, &list, &mut preview_idx);
    }
    ui.data_mut(|d| d.insert_temp(preview_idx_id, preview_idx));
    let label = match (layers.len(), name) {
        (1, Some(name)) => trf("Export {name}", &[("name", &name)]),
        (k, _) => trn("Export {n} layers", k, &[]),
    };
    if wide_button(ui, &label) {
        export_layers(app, sel, false);
    }
}

/// Which export setting a row edits: its index, and the page whose own settings it shows (none:
/// the selection's). Its fields' ids carry the page, so a draft typed on one page never commits to
/// another page's setting at the same index.
#[derive(Clone, Copy)]
struct Row {
    i: usize,
    page: Option<NodeId>,
}

impl Row {
    fn id(self, name: &str) -> Id {
        let id = Id::unique((name, self.i));
        self.page.map_or(id, |p| id.with(p))
    }
}

/// One export setting: size (typed or picked; images only, SVG and PDF are vector), suffix,
/// format, advanced options and remove; a PDF's print settings or a JPG's quality under it. `text`: every layer in
/// `ids` is a text layer; `file`: the document's color profile. Returns whether the user
/// interacted with this row (to focus its preview).
fn setting_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], at: Row, e: &ExportSetting, text: bool, file: ColorProfile) -> bool {
    let i = at.i;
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
            if let Some(s) = widgets::combo_field(ui, at.id("export_size"), &e.size.label(), size_w, &presets)
                && ExportSize::parse(&s) != Some(e.size)
            {
                app.run("export.update", json!({"ids": ids, "index": i, "size": s}));
                active = true;
            }
        }
        if let Some(sfx) = widgets::text_field(ui, at.id("export_suffix"), &e.suffix, suffix_w, tr("Suffix"))
            && sfx != e.suffix
        {
            app.run("export.update", json!({"ids": ids, "index": i, "suffix": sfx}));
            active = true;
        }
        // Scoped like the fields: a menu opened on one page doesn't stay open for another's row.
        ui.push_id(at.id("export_format"), |ui| {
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
        });
        let more = icons::button(ui, Icon::Dots, button, false, tr("Export settings"));
        if more.clicked() {
            active = true;
        }
        egui::Popup::from_toggle_button_response(&more)
            .id(at.id("export_more"))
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
        print_row(app, ui, ids, at, &e.print);
    }
    if e.format == ExportFormat::Jpg && quality_row(app, ui, ids, at, e.quality()) {
        active = true;
    }
    active
}

/// A JPG setting's quality: a field from 1 to 100 (`quality`, the setting's own made safe). A typed
/// value or a finished scrub sets it, rounded and clamped, as one step. Returns whether it changed.
fn quality_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], at: Row, quality: u8) -> bool {
    let i = at.i;
    let t = Tokens::get(ui.ctx());
    let mut changed = false;
    row(ui, 26.0, |ui| {
        widgets::label(ui, tr("Quality"), t.text_secondary);
        let w = (ui.available_width() - 4.0).max(48.0);
        if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
            widgets::number_field(ui, at.id("export_quality"), Lead::Named(tr("Quality")), Some(f64::from(quality)), "", w, 1.0)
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
fn print_row(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId], at: Row, p: &PrintSettings) {
    let i = at.i;
    let t = Tokens::get(ui.ctx());
    row(ui, 26.0, |ui| {
        let open_id = at.id("export_print");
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
                if let Some(next) = print_options(ui, at.id("export_print_fields"), p) {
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
    app.pick_folder(tr("Export"), move |app, dir| {
        if !still(app, &mut params) {
            return;
        }
        params["dir"] = json!(dir.to_string_lossy());
        if let Some(r) = app.run("file.exportLayers", params) {
            exported_toast(app, &r, layout);
        }
    });
}

/// What a `file.exportLayers` result `r` wrote. With a `layout`, the layers the engine's file
/// limit left out come first; Android Vector Drawables say what they changed or left out.
fn exported_toast(app: &mut FigApp, r: &Value, layout: bool) {
    let files = r["files"].as_array().map_or(&[][..], Vec::as_slice);
    let left_out = if layout { r["skipped"].as_u64().unwrap_or(0) as usize } else { 0 };
    let changed = files.iter().any(|f| f["warnings"].as_array().is_some_and(|w| !w.is_empty()));
    // Files that couldn't be drawn (too large, say), by name, with the first one's reason.
    let failed = r["failed"].as_array().map_or(&[][..], Vec::as_slice);
    let names: Vec<&str> = failed.iter().filter_map(|f| f["name"].as_str()).collect();
    app.toast(if !names.is_empty() {
        let error = failed[0]["error"].as_str().unwrap_or_default();
        let exported = trn("Exported {n} files", files.len(), &[]);
        trf("{exported}; {names} couldn't be exported: {error}", &[("exported", &exported), ("names", &names.join(", ")), ("error", &error)])
    } else if left_out > 0 {
        trn("{n} layers were left out: too many files for one export", left_out, &[])
    } else if changed {
        trn("Exported {n} files; some content was changed or left out", files.len(), &[])
    } else {
        trn("Exported {n} files", files.len(), &[])
    });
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
            saved_toast(app, file, &r);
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
            saved_toast(app, &name, &r);
        }
    });
}

/// What a `file.export` result `r` wrote as `name`: Android Vector Drawables say what they changed
/// or left out.
fn saved_toast(app: &mut FigApp, name: &str, r: &Value) {
    app.toast(match r["warnings"].as_array().map_or(0, Vec::len) {
        0 => trf("Exported {name}", &[("name", &name)]),
        n => trn("Exported {name}; {n} kinds of content were changed or left out", n, &[("name", &name)]),
    });
}

/// The file name a one-off export of `ids` suggests: the first layer's name (or `fallback`) with
/// the setting's suffix.
pub(crate) fn suggested_name(doc: &Document, ids: &[NodeId], setting: &ExportSetting, fallback: &str) -> String {
    let name = ids.first().and_then(|i| doc.node(*i)).map_or(fallback, |n| n.name.as_str());
    format!("{name}{}.{}", setting.file_suffix(), setting.format.ext())
}

/// The page's Export section (nothing selected): the page's own export settings, saved with the
/// page and edited like a layer's (`export.*` on the page's id, so undo restores them), and a
/// button that exports the whole page with them. With none, the whole page as one PNG.
pub fn page_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId) {
    let Some(p) = doc.node(page) else { return };
    let ids = [page];
    if widgets::section_header(ui, tr("Export"), &[(Icon::Plus, tr("Add export setting"))], p.exports.is_empty()).is_some() {
        app.run("export.add", json!({"ids": ids}));
    }
    for (i, e) in p.exports.iter().enumerate() {
        setting_row(app, ui, &ids, Row { i, page: Some(page) }, e, false, doc.color_profile);
    }
    if p.exports.is_empty() {
        if wide_button(ui, tr("Export page as PNG")) {
            let setting = ExportSetting::default();
            save_one(app, &p.children, &setting, &format!("{}.{}", p.name, setting.format.ext()));
        }
    } else if wide_button(ui, &trf("Export {name}", &[("name", &p.name)])) {
        // The engine draws a page as all of its top-level layers.
        export_layers(app, &ids, false);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use base64::Engine as _;
    use figcraft_doc::NodeId;
    use figcraft_engine::Session;
    use serde_json::{Value, json};

    use super::export_layers;
    use crate::export_preview_tests::{click, labelled};
    use crate::variables_export_ui_tests::{Browser, Downloads};
    use crate::{DialogFuture, FigApp, Services};

    /// The folder picker answers `self.0`.
    struct Folder(PathBuf);

    impl Services for Folder {
        fn pick_folder(&mut self, _title: &str) -> DialogFuture {
            Box::pin(std::future::ready(Some(self.0.clone())))
        }
    }

    fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
    }

    fn suffixes(s: &Session, page: NodeId) -> Vec<String> {
        s.doc().unwrap().node(page).unwrap().exports.iter().map(|e| e.file_suffix()).collect()
    }

    /// A file saved with page A's two settings (a 2× PNG and an SVG with a suffix) over two
    /// rectangles 100 px apart, and page B's own JPG, then opened again on page A.
    fn reopened() -> (Session, NodeId, NodeId) {
        let mut s = Session::new();
        let a = s.page().unwrap();
        for x in [0, 100] {
            ex(&mut s, "shape.rectangle", json!({"x": x, "y": 0, "width": 10, "height": 10}));
        }
        ex(&mut s, "export.add", json!({"ids": [a], "setting": {"size": "2x", "format": "png"}}));
        ex(&mut s, "export.add", json!({"ids": [a], "setting": {"size": "1x", "suffix": "-vector", "format": "svg"}}));
        ex(&mut s, "page.add", json!({"name": "B"}));
        let b = s.page().unwrap();
        ex(&mut s, "export.add", json!({"ids": [b], "setting": {"format": "jpg"}}));
        let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
        let mut s = Session::new();
        ex(&mut s, "file.open", json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes), "name": "Pages.figcraft"}));
        let pages = s.doc().unwrap().pages.clone();
        ex(&mut s, "page.select", json!({"id": pages[0]}));
        (s, pages[0], pages[1])
    }

    #[test]
    fn a_page_keeps_its_own_export_settings_through_save_and_undo() {
        let (s, a, b) = reopened();
        assert_eq!(suffixes(&s, a), ["@2x", "-vector"]);
        assert_eq!(suffixes(&s, b), [""], "page B keeps its own JPG");
        let mut app = FigApp::new(s, Box::new(Folder(PathBuf::new())));
        app.run("export.update", json!({"ids": [a], "index": 1, "suffix": "-outline"}));
        assert_eq!(suffixes(&app.session, a), ["@2x", "-outline"]);
        app.run("edit.undo", json!({}));
        assert_eq!(suffixes(&app.session, a), ["@2x", "-vector"], "undo restores the previous value");
    }

    /// File > Export with nothing selected lists the current page's own files and exports them with
    /// "Export N layers", each over all of the page's artwork; on page B it lists B's instead.
    #[test]
    fn file_export_with_nothing_selected_exports_the_pages_saved_settings() {
        let dir = std::env::temp_dir().join(format!("figcraft-page-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (s, _, b) = reopened();
        assert!(s.selection().is_empty());
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.services = Box::new(Folder(dir.clone()));
        u.frame(vec![]);
        crate::menus::invoke(&mut u.app, "file.export");
        let shown = labelled(&mut u);
        for file in ["Page 1@2x.png", "Page 1-vector.svg"] {
            assert!(shown.iter().any(|(l, _)| l == file), "the dialog lists {file}: {shown:?}");
        }
        let (_, at) = shown.iter().find(|(l, _)| l.starts_with("Export 1 ")).expect("the dialog's Export N layers button");
        click(&mut u, *at);
        assert!(!u.app.ui.export_preview, "the click chose the saved settings, which closes the dialog");
        u.app.poll_dialog(&u.ctx.clone());
        let png = std::fs::read(dir.join("Page 1@2x.png")).unwrap();
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
        assert!(width >= 2 * 110, "the 2× PNG spans both rectangles: {width} px");
        let svg = std::fs::read_to_string(dir.join("Page 1-vector.svg")).unwrap();
        assert!(svg.contains("width=\"110\""), "the SVG spans both rectangles");
        let _ = std::fs::remove_dir_all(dir);
        u.app.run("page.select", json!({"id": b}));
        crate::menus::invoke(&mut u.app, "file.export");
        let shown = labelled(&mut u);
        assert!(shown.iter().any(|(l, _)| l == "B.jpg"), "page B's own setting: {shown:?}");
        assert!(!shown.iter().any(|(l, _)| l == "Page 1@2x.png"), "page A's stay with page A");
    }

    fn quick_click(u: &mut crate::layers_drag_tests::Ui, pos: egui::Pos2) {
        // The shell normally holds events after a press for the next frame. Deliver this click
        // directly to egui so both events reach the panels in the same pass.
        struct Click(Option<egui::Pos2>);
        impl egui::Plugin for Click {
            fn debug_name(&self) -> &'static str {
                "quick click"
            }

            fn input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
                if let Some(pos) = self.0.take() {
                    for pressed in [true, false] {
                        input.events.push(egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        });
                    }
                }
            }
        }
        u.frame(vec![egui::Event::PointerMoved(pos)]);
        u.ctx.add_plugin(Click(Some(pos)));
        u.frame(vec![]);
    }

    #[test]
    fn a_suffix_draft_stays_in_its_file_when_switching_tabs() {
        use egui::accesskit::Role;

        let mut s = Session::new();
        let page = s.page().unwrap();
        ex(&mut s, "export.add", json!({"ids": [page], "setting": {"suffix": "-a"}}));
        ex(&mut s, "file.new", json!({"name": "Second"}));
        assert_eq!(s.page().unwrap(), page);
        ex(&mut s, "export.add", json!({"ids": [page], "setting": {"suffix": "-b"}}));
        ex(&mut s, "doc.switch", json!({"index": 0}));
        let mut u = crate::layers_drag_tests::Ui::new(s);
        let first = crate::panel_width_tests::control(&mut u, Role::Tab, "Untitled").unwrap();
        let second = crate::panel_width_tests::control(&mut u, Role::Tab, "Second").unwrap();
        let suffix = labelled(&mut u).into_iter().find(|(l, _)| l == "-a").unwrap().1;
        click(&mut u, suffix);
        u.frame(vec![egui::Event::Text("-draft".into())]);
        assert_eq!(suffixes(&u.app.session, page), ["-a"]);
        quick_click(&mut u, second);
        assert_eq!(u.app.session.active, 1);
        assert_eq!(suffixes(&u.app.session, page), ["-b"]);
        click(&mut u, first);
        assert_eq!(u.app.session.active, 0);
        assert_eq!(suffixes(&u.app.session, page), ["-draft"]);
        u.app.run("edit.undo", json!({}));
        assert_eq!(suffixes(&u.app.session, page), ["-a"]);
    }

    #[test]
    fn a_suffix_draft_stays_on_the_page_it_was_typed_on() {
        use egui::accesskit::Role;

        for (role, target) in [(Role::ListBoxOption, "B"), (Role::Button, "Add new page")] {
            let mut s = Session::new();
            let a = s.page().unwrap();
            ex(&mut s, "export.add", json!({"ids": [a], "setting": {"suffix": "-v"}}));
            ex(&mut s, "page.add", json!({"name": "B"}));
            let b = s.page().unwrap();
            ex(&mut s, "export.add", json!({"ids": [b], "setting": {"suffix": "-v"}}));
            ex(&mut s, "page.select", json!({"id": a}));
            let mut u = crate::layers_drag_tests::Ui::new(s);
            let shown = labelled(&mut u);
            let (_, at) = shown.iter().find(|(l, _)| l == "-v").expect("page A's suffix field");
            click(&mut u, *at);
            u.frame(vec![egui::Event::Text("-draft".into())]);
            let page_row = |name: &str| shown.iter().find(|(label, _)| label == name).unwrap().1;
            let pos = crate::panel_width_tests::control(&mut u, role, target).unwrap();
            quick_click(&mut u, pos);
            let opened = u.app.session.page().unwrap();
            if target == "B" {
                assert_eq!(opened, b);
            } else {
                assert!(![a, b].contains(&opened));
                assert!(suffixes(&u.app.session, opened).is_empty());
            }
            click(&mut u, page_row("Page 1"));
            assert_eq!(u.app.session.page().unwrap(), a);
            assert_eq!(suffixes(&u.app.session, a), ["-draft"]);
            assert_eq!(suffixes(&u.app.session, b), ["-v"]);
            u.app.run("edit.undo", json!({}));
            assert_eq!(suffixes(&u.app.session, a), ["-v"]);
        }
    }

    /// A format menu opened on page A closes when page B shows instead: no choice in it can
    /// change B's setting at the same index.
    #[test]
    fn a_format_menu_stays_on_the_page_it_was_opened_on() {
        let mut s = Session::new();
        let a = s.page().unwrap();
        ex(&mut s, "export.add", json!({"ids": [a], "setting": {"format": "png"}}));
        ex(&mut s, "page.add", json!({"name": "B"}));
        let b = s.page().unwrap();
        ex(&mut s, "export.add", json!({"ids": [b], "setting": {"format": "png"}}));
        ex(&mut s, "page.select", json!({"id": a}));
        let mut u = crate::layers_drag_tests::Ui::new(s);
        let shown = labelled(&mut u);
        let (_, at) = shown.iter().find(|(l, _)| l == "PNG").expect("page A's format dropdown");
        click(&mut u, *at);
        assert!(labelled(&mut u).iter().any(|(l, _)| l == "XML"), "the menu opened on page A");
        u.app.run("page.select", json!({"id": b}));
        let shown = labelled(&mut u);
        if let Some((_, xml)) = shown.iter().find(|(l, _)| l == "XML") {
            click(&mut u, *xml);
        }
        let doc = u.app.session.doc().unwrap();
        assert_eq!(doc.node(b).unwrap().exports[0].format, figcraft_doc::ExportFormat::Png, "page B's format is unchanged");
        assert!(!shown.iter().any(|(l, _)| l == "XML"), "page A's menu closed");
    }

    /// A file too large to draw is named in the toast, and the others still arrive.
    #[test]
    fn a_page_export_names_a_file_it_could_not_draw() {
        let mut s = Session::new();
        let page = s.page().unwrap();
        for x in [0, 9000] {
            ex(&mut s, "shape.rectangle", json!({"x": x, "y": 0, "width": 10, "height": 10}));
        }
        ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "2x", "format": "png"}}));
        ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "1x", "format": "svg"}}));
        let got = Downloads::default();
        let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
        export_layers(&mut app, &[page], false);
        let got = got.lock().unwrap();
        let [(_, bytes)] = got.as_slice() else { panic!("one zip, got {}", got.len()) };
        assert!(bytes.windows(10).any(|w| w == b"Page 1.svg"), "the SVG still arrives");
        let toast = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(toast.starts_with("Exported 1 file; Page 1@2x.png couldn't be exported"), "{toast}");
    }

    /// The page's Export button is a button to screen readers, named with its visible label.
    #[test]
    fn the_page_export_button_is_named_for_screen_readers() {
        let (s, _, _) = reopened();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let out = u.frame_output(vec![]);
        let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
        assert!(
            nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Export Page 1")),
            "no button named Export Page 1"
        );
    }

    /// In the browser, one Android Vector Drawable setting on a page downloads one file, and the
    /// toast says what the drawable changed, as a save dialog's does.
    #[test]
    fn a_single_download_says_what_a_drawable_changed() {
        let mut s = Session::new();
        let page = s.page().unwrap();
        let f = crate::present_tests::id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 48, "height": 24})));
        for x in [0, 12] {
            ex(&mut s, "shape.rectangle", json!({"x": x, "y": 0, "width": 24, "height": 24, "parent": f}));
        }
        ex(&mut s, "node.set", json!({"ids": [f], "props": {"opacity": 0.5}}));
        ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "1x", "format": "xml"}}));
        let got = Downloads::default();
        let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
        export_layers(&mut app, &[page], false);
        assert_eq!(got.lock().unwrap().len(), 1);
        let toast = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(toast.contains("changed or left out"), "{toast}");
    }

    #[test]
    fn a_page_with_several_settings_downloads_as_one_zip() {
        let (s, a, _) = reopened();
        let got = Downloads::default();
        let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
        // What the page section's Export button runs.
        export_layers(&mut app, &[a], false);
        let got = got.lock().unwrap();
        let [(name, bytes)] = got.as_slice() else { panic!("one download, got {}", got.len()) };
        assert!(name.ends_with(".zip"), "{name}");
        for file in ["Page 1@2x.png", "Page 1-vector.svg"] {
            assert!(bytes.windows(file.len()).any(|w| w == file.as_bytes()), "{file} is in the zip");
        }
    }
}
