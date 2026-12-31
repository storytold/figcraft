//! The import report: what a successful `.fig`, REST JSON or SVG import left out or changed, shown
//! in a dialog window after the file opens, so the notes don't vanish with a toast. An export that
//! left something out (`.fig`, `.jam`, a page file) is reported in the same window.

use crate::controls::EditorUi as _;
use egui::RichText;
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, trf, trn, try_tr};
use crate::theme::{Tokens, regular};

/// A report stays small even when a damaged input produces many or very long notes.
pub const MAX_NOTES: usize = 500;
pub const MAX_NOTE_CHARS: usize = 2_000;

#[derive(Clone, Debug)]
pub struct Report {
    pub name: String,
    pub pages: Option<u64>,
    pub layers: Option<u64>,
    pub images: Option<u64>,
    /// The pages of an imported file were added to the open document.
    pub appended: bool,
    /// An SVG was placed on the current page of the open document.
    pub placed: bool,
    /// The notes are an export's: what the written file left out or changed.
    pub exported: bool,
    /// The document the report belongs to: it goes when that document closes.
    pub uid: u64,
    pub notes: Vec<String>,
    /// `notes` as the window shows them, in the UI language (worked out once, not every frame).
    pub shown: Vec<String>,
    pub note_count: usize,
}

impl Report {
    /// Only successful `file.open` and `file.import` results with import `warnings` create a report;
    /// a native file's `repairs` are shown by the engine's own message, and an SVG opened without
    /// notes has nothing to report. `params` are the command's, for the file's name.
    pub fn from_result(command: &str, params: &Value, result: &Value) -> Option<Self> {
        if !matches!(command, "file.open" | "file.openRecent" | "file.import" | "edit.pasteDesignLayers" | "edit.pasteCss" | "edit.pasteReplace") {
            return None;
        }
        let warnings = result.get("warnings").and_then(Value::as_array)?;
        // A paste is reported when something was left out or changed, as an import into the page.
        let pasted = matches!(command, "edit.pasteDesignLayers" | "edit.pasteCss" | "edit.pasteReplace");
        if pasted && warnings.is_empty() {
            return None;
        }
        let file_name = params.get("path").and_then(Value::as_str).and_then(|p| std::path::Path::new(p).file_name()).and_then(|n| n.to_str());
        if command != "file.import" && warnings.is_empty() && file_name.is_some_and(|n| n.to_ascii_lowercase().ends_with(".svg")) {
            return None;
        }
        // `file.import` of an SVG places a frame on the current page (no `pages`): its notes
        // are reported, but no pages were appended.
        let appended = command == "file.import" && result.get("pages").is_some();
        if command == "file.import" && !appended && warnings.is_empty() {
            return None;
        }
        let summary = result.get("summary");
        let count = |key: &str| summary.and_then(|s| s.get(key)).and_then(Value::as_u64);
        let name = summary
            .and_then(|s| s.get("name"))
            .and_then(Value::as_str)
            .or(file_name)
            .or_else(|| params.get("name").and_then(Value::as_str))
            .unwrap_or(if pasted { tr("Pasted design layers") } else { tr("Imported document") });
        let mut report = Self {
            name: name.chars().take(512).collect(),
            pages: count("pages"),
            layers: count("layers"),
            images: count("images"),
            appended,
            placed: (command == "file.import" && !appended) || pasted,
            exported: false,
            uid: 0,
            notes: Vec::new(),
            shown: Vec::new(),
            note_count: 0,
        };
        report.add_notes(warnings);
        Some(report)
    }

    /// What an export of the file `name` left out or changed (its result's `warnings`); `None`
    /// when it left nothing out.
    pub fn from_export(name: &str, result: &Value) -> Option<Self> {
        let warnings = result.get("warnings").and_then(Value::as_array).filter(|w| !w.is_empty())?;
        let mut report = Self {
            name: name.chars().take(512).collect(),
            pages: None,
            layers: None,
            images: None,
            appended: false,
            placed: false,
            exported: true,
            uid: 0,
            notes: Vec::new(),
            shown: Vec::new(),
            note_count: 0,
        };
        report.add_notes(warnings);
        // The writers' notes are lower-case fragments in English, shown as sentences.
        report.shown = report.shown.iter().map(|n| sentence(n)).collect();
        Some(report)
    }

    fn add_notes(&mut self, warnings: &[Value]) {
        for note in warnings.iter().filter_map(Value::as_str) {
            self.add_note(note);
        }
    }

    fn add_note(&mut self, note: &str) {
        self.note_count = self.note_count.saturating_add(1);
        if self.notes.len() < MAX_NOTES {
            let mut text: String = note.chars().take(MAX_NOTE_CHARS).collect();
            if note.chars().nth(MAX_NOTE_CHARS).is_some() {
                text.push('…');
            }
            self.shown.push(note_text(&text));
            self.notes.push(text);
        }
    }

    pub fn inspect(&self) -> Value {
        json!({"name": self.name, "pages": self.pages, "layers": self.layers, "images": self.images,
            "appended": self.appended, "placed": self.placed, "exported": self.exported, "warnings": self.notes, "warningCount": self.note_count})
    }
}

/// `note` in the UI language when the catalog has it (the importers' fixed notes: `.fig` imports
/// name "the file" where REST imports name the JSON they read); a repeat count (` (×N)`) is kept.
/// The stored notes are lower-case fragments; a known note is shown as a sentence, so its first
/// letter is capitalised here. Other notes (SVG's, say) are shown as they are.
pub(crate) fn note_text(note: &str) -> String {
    use figcraft_engine::board_table::{MAX_COLUMNS, MAX_ROWS, csv_truncated_note};
    if note == csv_truncated_note() {
        return trf("Only the first {rows} rows and {columns} columns were imported.", &[("rows", &MAX_ROWS), ("columns", &MAX_COLUMNS)]);
    }
    let translated = |base: &str| try_tr(base).map_or_else(|| base.to_owned(), sentence);
    match note.rsplit_once(" (×") {
        Some((base, count)) if count.strip_suffix(')').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) => {
            format!("{} (×{count}", translated(base))
        }
        _ => translated(note),
    }
}

/// `text` with its first letter capitalised.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// Show the report for a file the user opened or imported (menus, drops, pastes, recents, the
/// system's open event); commands from the control channel, MCP or scripts never call this.
pub fn capture(app: &mut FigApp, command: &str, params: &Value, result: &Value) {
    if let Some(report) = Report::from_result(command, params, result) {
        keep(app, report);
    }
}

/// Show what an export the user asked for, written as the file `name`, left out (`result`'s
/// `warnings`), so they can tell which content and links the written file lacks.
pub fn capture_export(app: &mut FigApp, name: &str, result: &Value) {
    if let Some(report) = Report::from_export(name, result) {
        keep(app, report);
    }
}

fn keep(app: &mut FigApp, mut report: Report) {
    report.uid = app.session.ds().map_or(0, |d| d.uid);
    app.ui.import_report = Some(report);
}

#[derive(Clone, Default)]
struct NoteHeightCache {
    list_fp: u64,
    width_bits: u32,
    ppp_bits: u32,
    font_rev: Option<egui::epaint::text::FontCacheRevision>,
    heights: Vec<Option<f32>>,
}

fn notes_fingerprint(report: &Report) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    report.uid.hash(&mut h);
    report.name.hash(&mut h);
    report.note_count.hash(&mut h);
    report.shown.hash(&mut h);
    h.finish()
}

pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    // The report goes with its document.
    if app.ui.import_report.as_ref().is_some_and(|r| !app.session.docs.iter().any(|d| d.uid == r.uid)) {
        app.ui.import_report = None;
    }
    let Some(report) = &app.ui.import_report else { return };
    let t = Tokens::get(ctx);
    let mut open = true;
    let mut close_clicked = false;
    let title = if report.exported { tr("Export report") } else { tr("Import report") };
    crate::dialogs::window(title, ctx).open(&mut open).show(ctx, |ui| {
        ui.set_width(crate::dialogs::body_width(ctx, 420.0));
        ui.caption(RichText::new(&report.name).strong());
        ui.caption(if report.exported {
            tr("Exported as a copy; this document is unchanged")
        } else if report.appended {
            tr("Pages added to the document")
        } else if report.placed {
            tr("Placed on the current page")
        } else {
            tr("Opened as a new document")
        });
        let counts: Vec<String> = [(tr("Pages"), report.pages), (tr("Layers"), report.layers), (tr("Images"), report.images)]
            .into_iter()
            .filter_map(|(label, count)| count.map(|n| format!("{label}: {n}")))
            .collect();
        if !counts.is_empty() {
            ui.caption(counts.join(" · "));
        }
        ui.add_space(8.0);
        if report.notes.is_empty() {
            ui.caption(tr("No compatibility warnings reported"));
        } else {
            ui.caption(RichText::new(tr("Compatibility notes")).strong());
            let intro = if report.exported {
                tr("The exported file can't hold everything in this document yet. The notes list what was left out or changed in it; this document is unchanged.")
            } else {
                tr(
                    "FigCraft doesn't support every feature of these files yet. The notes list what was left out or changed in the imported copy; the original file is unchanged.",
                )
            };
            ui.caption(
                RichText::new(intro)
                .color(t.text_secondary)
                .font(regular(11.0)),
            );
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("import_report_notes").max_height(260.0).show(ui, |ui| {
                let clip = ui.clip_rect();
                let width = ui.available_width();
                let gap = ui.spacing().item_spacing.y;
                let width_bits = width.to_bits();
                let ppp_bits = ui.ctx().pixels_per_point().to_bits();
                let font_rev = ui.ctx().fonts_mut(|f| f.cache_revision_and_mark_used());
                let list_fp = notes_fingerprint(report);
                let cache_id = egui::Id::unique("import_report_note_heights");
                let mut cache = ui
                    .data_mut(|d| d.remove_temp::<NoteHeightCache>(cache_id))
                    .filter(|c| {
                        c.list_fp == list_fp
                            && c.width_bits == width_bits
                            && c.ppp_bits == ppp_bits
                            && c.font_rev.as_ref() == Some(&font_rev)
                            && c.heights.len() == report.shown.len()
                    })
                    .unwrap_or_else(|| NoteHeightCache {
                        list_fp,
                        width_bits,
                        ppp_bits,
                        font_rev: Some(font_rev),
                        heights: vec![None; report.shown.len()],
                    });
                let list_id = ui.scope_id();
                for (idx, note) in report.shown.iter().enumerate() {
                    let y0 = ui.cursor().min.y;
                    if let Some(h) = cache.heights[idx]
                        && (y0 + h < clip.min.y || y0 > clip.max.y)
                    {
                        let (_, rect) = ui.allocate_space(egui::vec2(width, (h - gap).max(0.0)));
                        let resp = ui.interact(rect, list_id.with(("import-note-offscreen", idx)), egui::Sense::hover());
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), note.as_str()));
                        continue;
                    }
                    ui.scope_builder(egui::UiBuilder::new().scope_id(list_id.with(("import-note", idx))), |ui| {
                        ui.add(crate::controls::Caption::new(note).wrap());
                    });
                    ui.add_space(4.0);
                    cache.heights[idx] = Some((ui.cursor().min.y - y0).max(0.0));
                }
                ui.data_mut(|d| d.insert_temp(cache_id, cache));
            });
        }
        let omitted = report.note_count.saturating_sub(report.notes.len());
        if omitted > 0 {
            ui.caption(trn("{n} more notes omitted from this report", omitted, &[]));
        }
        ui.add_space(12.0);
        close_clicked = crate::widgets::button(ui, tr("Close"), true, true).clicked();
    });
    if !open || close_clicked {
        app.ui.import_report = None;
    }
}

pub(crate) struct FigRetry {
    pending: crate::pending_open::PendingOpen,
    partial: bool,
    // None until first draw, then the widget that had focus before the modal, if any.
    previous_focus: Option<Option<egui::Id>>,
}

pub(crate) fn offer_retry(app: &mut FigApp, command: &str, mut params: Value, partial: bool) -> bool {
    if !matches!(command, "file.open" | "file.openRecent" | "file.import") || params.get("higherFigLimits").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    let Some(source) = params.get("path").or_else(|| params.get("name")).and_then(Value::as_str) else { return false };
    let label = std::path::Path::new(source).file_name().and_then(|n| n.to_str()).unwrap_or(source).chars().take(512).collect();
    let (command, target) = if command == "file.import" && !partial {
        let Ok(ds) = app.session.ds() else { return false };
        ("file.import", Some(crate::pending_open::ImportTarget { uid: ds.uid, page: ds.page, name: ds.doc.name.clone() }))
    } else {
        // A new tab keeps the existing partial result, including any edits and appended pages.
        params = if params.get("path").is_some() {
            json!({"path": params["path"].take()})
        } else {
            json!({"name": params["name"].take(), "data": params["data"].take()})
        };
        ("file.open", None)
    };
    params["higherFigLimits"] = json!(true);
    let pending = crate::pending_open::PendingOpen { label, params, command, target, read: None, opened: None };
    app.ui.fig_import_retries.push_back(FigRetry { pending, partial, previous_focus: None });
    true
}

pub(crate) fn show_retry(app: &mut FigApp, ctx: &egui::Context) {
    let Some(retry) = app.ui.fig_import_retries.front_mut() else { return };
    let first_frame = retry.previous_focus.is_none();
    let previous_focus = ctx.memory(|m| m.focused());
    let response = egui::Modal::new(egui::Id::unique("fig_import_retry")).show(ctx, |ui| {
        ui.set_width((ui.ctx().content_rect().width() - 32.0).clamp(0.0, 420.0));
        ui.caption(egui::RichText::new(tr("Retry with higher import limits?")).heading());
        ui.caption(&retry.pending.label);
        ui.caption(if retry.partial {
            tr("Some layers were left out. Retrying opens a new tab and keeps the partial copy.")
        } else {
            tr("This file reached the import limit before it could open.")
        });
        ui.caption(tr("Retrying may use significantly more memory and take longer. Save any open work first."));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let keep_or_cancel = if retry.partial { tr("Keep partial import") } else { tr("Cancel") };
            let cancel = crate::widgets::button(ui, keep_or_cancel, false, true);
            if first_frame && ui.is_visible() {
                retry.previous_focus = Some(previous_focus);
                cancel.request_focus();
                crate::a11y::named_button(&cancel, keep_or_cancel);
            }
            let proceed = crate::widgets::button(ui, tr("Retry with higher limits"), true, true);
            for button in [&cancel, &proceed] {
                if button.has_focus() {
                    let t = Tokens::get(ctx);
                    ui.painter().rect_stroke(
                        button.rect.expand(2.0),
                        egui::CornerRadius::same(5),
                        egui::Stroke::new(2.0, t.accent_text),
                        egui::StrokeKind::Outside,
                    );
                }
            }
            (cancel.clicked(), proceed.clicked())
        })
        .inner
    });
    let (cancel, proceed) = response.inner;
    if (cancel || proceed || response.should_close())
        && let Some(retry) = app.ui.fig_import_retries.pop_front()
    {
        if let Some(focus) = retry.previous_focus.flatten() {
            ctx.memory_mut(|m| m.request_focus(focus));
        }
        if proceed {
            app.ui.pending_opens.insert(0, retry.pending);
            app.ui.pending_open_frames = 0;
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_report_notes_keep_exact_spacing_and_expose_offscreen_warnings_to_accesskit() {
        use egui::accesskit::Role as AkRole;

        let warnings: Vec<String> = (0..40).map(|i| format!("Compatibility warning number {i}")).collect();
        let (mut h, _) = crate::live_tests::Harness::new();
        h.ctx.enable_accesskit();
        capture(&mut h.app, "file.import", &json!({"path": "report.fig"}), &json!({"warnings": warnings}));
        // Run several frames so note heights are cached and offscreen notes take the virtualized skip path.
        h.frames(5);
        let out = h.frame_output(vec![]);
        let shapes = crate::live_tests::flat(&out.shapes);
        let tree = out.platform_output.accesskit_update.expect("AccessKit tree");

        // 1. Consecutive import notes are separated by one item spacing plus the 4 pt note gap.
        let note_rect = |text: &str| {
            crate::live_tests::texts(&shapes)
                .into_iter()
                .find(|(t, _, _)| t == text)
                .map(|(_, pos, size)| egui::Rect::from_min_size(pos, size))
                .unwrap_or_else(|| panic!("expected visible import warning {text:?}"))
        };
        let n0 = note_rect("Compatibility warning number 0");
        let n1 = note_rect("Compatibility warning number 1");
        let item_spacing_y = h.ctx.global_style().spacing.item_spacing.y;
        let expected_gap = item_spacing_y + 4.0;
        let actual_gap = n1.top() - n0.bottom();
        assert!(
            (actual_gap - expected_gap).abs() <= 1.5,
            "consecutive import notes must be separated by one item spacing plus 4 pt ({expected_gap} pt), got {actual_gap} pt (n0={n0:?}, n1={n1:?})"
        );

        // 2. Every warning (including offscreen warnings well past the 260 pt viewport) must exist in AccessKit.
        let label_values: Vec<&str> =
            tree.nodes.iter().filter(|(_, n)| n.role() == AkRole::Label).filter_map(|(_, n)| n.value().or(n.label())).collect();
        for warning in &warnings {
            assert!(label_values.contains(&warning.as_str()), "offscreen compatibility warning {warning:?} must be discoverable in AccessKit");
        }
    }

    #[test]
    fn import_report_invalidates_cached_heights_when_an_interior_note_changes() {
        use egui::accesskit::Role as AkRole;

        let mut first: Vec<String> = (0..40).map(|i| format!("Export warning {i}")).collect();
        let (mut h, _) = crate::live_tests::Harness::new();
        h.ctx.enable_accesskit();
        capture_export(&mut h.app, "report.fig", &json!({"warnings": first}));
        h.frames(4);

        let last_note_y = |h: &mut crate::live_tests::Harness| -> f64 {
            let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
            tree.nodes
                .iter()
                .find(|(_, n)| n.role() == AkRole::Label && n.value().or(n.label()) == Some("Export warning 39"))
                .expect("last export warning")
                .1
                .bounds()
                .expect("last warning bounds")
                .y0
        };
        let y_before = last_note_y(&mut h);

        // Replace with a second report of the same file, same count, and identical first/middle/last
        // notes, changing only an offscreen interior note (#25) to wrap onto several lines.
        first[25] = "Export warning 25 ".repeat(24);
        capture_export(&mut h.app, "report.fig", &json!({"warnings": first}));
        h.frames(2);
        let y_after = last_note_y(&mut h);
        assert!(
            y_after > y_before + 20.0,
            "a longer interior note must invalidate cached row heights immediately instead of reusing the earlier report's heights: before={y_before}, after={y_after}"
        );
    }
}
