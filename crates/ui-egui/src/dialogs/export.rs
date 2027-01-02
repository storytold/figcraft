use super::{
    Align2, Context, CornerRadius, ExportFormat, ExportSetting, ExportSize, FigApp, Path, RichText, Sense, Stroke, Tokens, Value, export_files,
    export_jobs, export_layers, exportable_layers, json, regular, save_one, suggested_name, tr, tr_noop, trf, trn, vec2, window,
};
use crate::controls::EditorUi as _;

/// A `.fig` Save as result is an export; only native saves report that the document was saved
/// (and when its font record may be incomplete).
pub(crate) fn file_saved(app: &mut FigApp, result: &Value) {
    if result["format"] == "fig" {
        fig_exported(app, result);
    } else if result["warnings"].as_array().is_some_and(|w| !w.is_empty()) {
        // A native save warns only that its font record may be incomplete (#1025).
        app.toast(trf(
            "Saved {name}. Some fonts may be missing from the file's font record: text is bound to font variables in too many mode combinations.",
            &[("name", &result_file_name(result))],
        ));
    } else {
        app.toast(trf("Saved {name}", &[("name", &result_file_name(result))]));
    }
}

fn result_file_name(result: &Value) -> String {
    match result["path"].as_str() {
        Some(p) => Path::new(p).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        // A download (#969).
        None => result["name"].as_str().unwrap_or_default().to_owned(),
    }
}

/// The `.fig` result stays an export: native save state is unchanged, and omissions are reported,
/// counted in a toast and listed in the export report (also for the page exports: frames to PDF,
/// prototype as HTML, the animation as GIF).
pub(crate) fn fig_exported(app: &mut FigApp, result: &Value) {
    let file = result_file_name(result);
    let left_out = result["warnings"].as_array().map_or(0, Vec::len);
    app.toast(match left_out {
        0 => trf("Exported {name}", &[("name", &file)]),
        // An animation GIF changes semi-transparent pixels.
        n if result["format"] == "gif" => trn("Exported {name}; {n} kinds of content were changed or left out", n, &[("name", &file)]),
        n => trn("Exported {name}; {n} kinds of content were left out", n, &[("name", &file)]),
    });
    crate::import_report::capture_export(app, &file, result);
}

/// Save the whole file as `.fig`, or a board as `.jam` (`format`); the toast says how much was left
/// out.
fn save_fig(app: &mut FigApp, name: &str, format: &'static str) {
    let filename = format!("{name}.{format}");
    if app.services.downloads() {
        if let Some(mut r) = app.run("file.export", json!({"format": format}))
            && app.download(&filename, &r)
        {
            r["name"] = json!(filename);
            fig_exported(app, &r);
        }
        return;
    }
    app.pick_save(tr("Export"), &filename, &[format], move |app, p| {
        if let Some(r) = app.run("file.export", json!({"format": format, "path": p.to_string_lossy()})) {
            fig_exported(app, &r);
        }
    });
}

/// Save the selected stickies, or the selected table's cells, as a `.csv` file.
fn save_csv(app: &mut FigApp, name: &str, ids: Vec<figcraft_doc::NodeId>) {
    let filename = format!("{name}.csv");
    if app.services.downloads() {
        if let Some(mut r) = app.run("file.export", json!({"format": "csv", "ids": ids}))
            && app.download(&filename, &r)
        {
            r["name"] = json!(filename);
            csv_exported(app, &r);
        }
        return;
    }
    app.pick_save(tr("Export"), &filename, &["csv"], move |app, p| {
        if let Some(r) = app.run("file.export", json!({"format": "csv", "ids": ids, "path": p.to_string_lossy()})) {
            csv_exported(app, &r);
        }
    });
}

/// A CSV export keeps everything; the toast says when the CSV import can't read all of it back,
/// and the export report lists why.
fn csv_exported(app: &mut FigApp, result: &Value) {
    let file = result_file_name(result);
    if result["warnings"].as_array().is_some_and(|w| !w.is_empty()) {
        app.toast_tr(|| trf("Exported {name}. The CSV import can't read all of it back: see the export report.", &[("name", &file)]));
        crate::import_report::capture_export(app, &file, result);
    } else {
        app.toast(trf("Exported {name}", &[("name", &file)]));
    }
}

/// What the Export dialog was asked to do.
enum ExportChoice {
    /// Every layer with export settings, with those settings.
    Layers,
    #[cfg(not(target_arch = "wasm32"))]
    Watchface,
    /// The layers together as one file.
    Once(ExportSetting),
    /// The layers as PNGs in an app project's folders (`file.exportLayers {layout}`, #1689).
    App(&'static str),
    /// The whole file as `.fig` (experimental).
    Fig,
    /// A board as FigJam's `.jam` (experimental).
    Jam,
    /// A board's selected stickies or table as CSV.
    Csv,
    /// The page's Motion timeline in a format (`motion.export {format}`): json, or webm, a video;
    /// a video of one top-level frame when it names one.
    Motion(&'static str, Option<figcraft_doc::NodeId>),
}

/// The app project layouts the Export dialog offers: `layout`, its row and the files it writes.
const APP_LAYOUTS: [(&str, &str, &str); 3] = [
    ("flutter", tr_noop("Flutter: 1x, 2x and 3x"), tr_noop("name.png, 2.0x/name.png and 3.0x/name.png")),
    ("ios", tr_noop("iOS image set: 1x, 2x and 3x"), tr_noop("name.imageset/ with name.png, name@2x.png, name@3x.png and Contents.json")),
    ("android", tr_noop("Android: mdpi to xxxhdpi"), tr_noop("drawable-mdpi/ to drawable-xxxhdpi/, at 1x, 1.5x, 2x, 3x and 4x")),
];

/// The Export dialog: the layers' own export settings when they have some, and one-off presets for
/// the selection (or the page) as one file.
pub(super) fn export_dialog(app: &mut FigApp, ctx: &Context) {
    let t = Tokens::get(ctx);
    let mut open = true;
    let sel = app.session.selection();
    let Ok(ds) = app.session.ds() else {
        app.ui.export_preview = false;
        return;
    };
    let (doc, page) = (ds.doc.clone(), ds.page);
    #[cfg(not(target_arch = "wasm32"))]
    let watchface_pair = ds.selection.len() == 2 && ds.doc.kind.is_design() && !app.services.downloads();
    let board = figcraft_engine::board::is_board(&doc);
    let animated = !figcraft_doc::anim::motion::animated_nodes(&doc, page).is_empty();
    // The one selected layer, when it is a top-level frame whose animation plays: a video of it alone.
    let animated_frame = match sel[..] {
        [f] if cfg!(not(target_arch = "wasm32")) && figcraft_engine::cmd::animation::gif_frames(&doc, page).contains(&f) => Some(f),
        _ => None,
    };
    let ids = if sel.is_empty() { doc.node(page).map(|p| p.children.clone()).unwrap_or_default() } else { sel.clone() };
    // With nothing selected, every layer on the page that has export settings.
    let with_settings = if sel.is_empty() { exportable_layers(&doc, page) } else { sel };
    let jobs = export_jobs(&doc, &with_settings);
    let print = app.ui.pdf_print;
    let preset = |size: f64, format| ExportSetting { size: ExportSize::Scale { value: size }, format, print, ..Default::default() };
    let presets = [
        preset(1.0, ExportFormat::Png),
        preset(2.0, ExportFormat::Png),
        preset(3.0, ExportFormat::Png),
        preset(2.0, ExportFormat::Jpg),
        preset(2.0, ExportFormat::Webp),
        preset(1.0, ExportFormat::Svg),
        preset(1.0, ExportFormat::Pdf),
        preset(1.0, ExportFormat::VectorDrawable),
    ];
    let mut choice = None;
    // A short window or a larger interface size scrolls the rows rather than cutting them off.
    window(tr("Export"), ctx).open(&mut open).show(ctx, |ui| {
        super::scrolling_body(ui, |ui| {
            ui.set_width(320.0);
            let caption = |ui: &mut egui::Ui, s: &str| {
                ui.caption(RichText::new(s).font(regular(11.0)).color(t.text_secondary));
            };
            let divider = |ui: &mut egui::Ui| {
                ui.add_space(10.0);
                let (r, _) = ui.allocate_exact_size(vec2(320.0, 1.0), Sense::hover());
                ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(1.0, t.border));
                ui.add_space(10.0);
            };
            let row_tip = |ui: &mut egui::Ui, label: &str, tip: Option<&str>| {
                let (r, resp) = ui.allocate_exact_size(vec2(320.0, 30.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
                }
                ui.painter().text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, label, regular(12.0), t.text);
                crate::a11y::named_button(&resp, label);
                match tip {
                    Some(tip) => resp.on_hover_text(tip).clicked(),
                    None => resp.clicked(),
                }
            };
            let row = |ui: &mut egui::Ui, label: &str| row_tip(ui, label, None);
            #[cfg(not(target_arch = "wasm32"))]
            if watchface_pair {
                if row_tip(
                    ui,
                    tr("Watchface resource ZIP (HWHD09)"),
                    Some(tr("Two explicitly assigned 466 × 466 frames; native reference ZIP, not HWT")),
                ) {
                    choice = Some(ExportChoice::Watchface);
                }
                divider(ui);
            }
            if !jobs.is_empty() {
                caption(ui, tr("With the layers' export settings"));
                const SHOWN: usize = 6;
                for j in jobs.iter().take(SHOWN) {
                    ui.caption(RichText::new(&j.file).font(regular(12.0)).color(t.text));
                }
                if jobs.len() > SHOWN {
                    caption(ui, &trn("and {n} more", jobs.len() - SHOWN, &[]));
                }
                ui.add_space(6.0);
                let layers = jobs.iter().map(|j| j.id).collect::<std::collections::BTreeSet<_>>().len();
                let label = trn("Export {n} layers", layers, &[]);
                if crate::widgets::button(ui, &label, true, true).clicked() {
                    choice = Some(ExportChoice::Layers);
                }
                divider(ui);
            }
            caption(ui, &trn("{n} layers as one file", ids.len(), &[]));
            ui.add_space(4.0);
            for p in &presets {
                let label = if p.format.is_raster() { format!("{} @{}", p.format.label(), p.size.label()) } else { p.format.label().to_string() };
                if row_tip(ui, &label, crate::export_panel::format_tip(p.format)) {
                    choice = Some(ExportChoice::Once(p.clone()));
                }
            }
            // The PDF preset's print options.
            ui.add_space(6.0);
            caption(ui, tr("PDF print options"));
            if let Some(next) = crate::export_panel::print_options(ui, egui::Id::unique("export_dialog_print"), &print) {
                app.ui.pdf_print = next;
            }
            divider(ui);
            caption(ui, &trn("{n} layers as PNGs in an app project's folders", ids.len(), &[]));
            ui.add_space(4.0);
            for (layout, label, tip) in APP_LAYOUTS {
                if row_tip(ui, tr(label), Some(tr(tip))) {
                    choice = Some(ExportChoice::App(layout));
                }
            }
            divider(ui);
            if animated {
                caption(ui, tr("This page's animation"));
                ui.add_space(4.0);
                let tip = tr("Every animated layer's keyframes, easing and clips, for developers");
                if row_tip(ui, tr("Motion timeline as JSON"), Some(tip)) {
                    choice = Some(ExportChoice::Motion("json", None));
                }
                // The browser version has no video encoder: no row it would refuse.
                let tip = tr("Every frame of the timeline at its frame rate, as a WebM video");
                if cfg!(not(target_arch = "wasm32")) && row_tip(ui, tr("Motion timeline as WebM video"), Some(tip)) {
                    choice = Some(ExportChoice::Motion("webm", None));
                }
                divider(ui);
            }
            if let Some(frame) = animated_frame {
                caption(ui, tr("The selected frame's animation"));
                ui.add_space(4.0);
                let tip = tr("The selected frame alone, at its own size, every frame of the timeline at its frame rate");
                if row_tip(ui, tr("Selected frame as MP4 video"), Some(tip)) {
                    choice = Some(ExportChoice::Motion("mp4", Some(frame)));
                }
                if row_tip(ui, tr("Selected frame as WebM video"), Some(tip)) {
                    choice = Some(ExportChoice::Motion("webm", Some(frame)));
                }
                divider(ui);
            }
            if board {
                caption(ui, tr("The selection's data"));
                ui.add_space(4.0);
                let tip = tr("The selected table's cells, or a row per selected sticky with its text, colour, author and stamps");
                if row_tip(ui, tr("Stickies or table as CSV"), Some(tip)) {
                    choice = Some(ExportChoice::Csv);
                }
                divider(ui);
            }
            caption(ui, tr("The whole file"));
            ui.add_space(4.0);
            if row(ui, tr(".fig (experimental)")) {
                choice = Some(ExportChoice::Fig);
            }
            // A board also writes the whiteboard's own file, its stickies and shapes as FigJam's.
            if board && row(ui, tr(".jam (experimental)")) {
                choice = Some(ExportChoice::Jam);
            }
            caption(
                ui,
                if board {
                    tr("Other apps may not open every .jam file exported here.")
                } else {
                    tr("Other apps may not open every .fig file exported here.")
                },
            );
        })
    });
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
    let mut close = choice.is_some() || !open;
    match choice {
        #[cfg(not(target_arch = "wasm32"))]
        Some(ExportChoice::Watchface) => {
            if !super::watchface_export::begin(app) {
                close = !open;
            }
        }
        Some(ExportChoice::Layers) => export_layers(app, &with_settings, false),
        Some(ExportChoice::Once(s)) if !ids.is_empty() => save_one(app, &ids, &s, &suggested_name(&doc, &ids, &s, "Export")),
        Some(ExportChoice::App(layout)) if !ids.is_empty() => export_files(app, json!({"ids": ids, "layout": layout})),
        Some(ExportChoice::Once(_) | ExportChoice::App(_)) => app.toast(tr("Nothing to export")),
        Some(ExportChoice::Fig) => save_fig(app, &doc.name, "fig"),
        Some(ExportChoice::Jam) => save_fig(app, &doc.name, "jam"),
        Some(ExportChoice::Csv) => {
            let sel = app.session.selection();
            match figcraft_engine::board_table::csv_rows(&doc, &sel) {
                Ok(_) => save_csv(app, &doc.name, sel),
                Err(_) => app.toast_tr(|| tr("Select one table, or stickies, to export as CSV")),
            }
        }
        Some(ExportChoice::Motion(format, node)) => crate::menus::export_motion(app, format, node),
        None => {}
    }
    if close {
        app.ui.export_preview = false;
    }
}
