//! Show usage's chart of one component's, style's or variable's insertions and detachments week by
//! week over the period chosen: one column a week, insertions rising above a middle line and
//! detachments hanging below it. Its top line is the key; pointing at a week (or stepping through
//! the weeks with ← and → while the chart has the keyboard) shows a label over it with the week's
//! first day and both counts, wrapped rather than cut short.
//! A history with nothing in it shows a line saying so instead of an empty chart.

use egui::{Align2, CornerRadius, Id, Key, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::Value;

use crate::i18n::{tr, trf, trn};
use crate::theme::{Tokens, regular};

/// Left and right inset, as the panel's rows have.
const PAD: f32 = 16.0;
/// The chart's height: its top line and the columns.
const HEIGHT: f32 = 52.0;
/// The empty state's height.
const EMPTY_HEIGHT: f32 = 20.0;

/// One week of a chart: its Monday (seconds since 1970 UTC) and its counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Week {
    pub(crate) start: u64,
    pub(crate) inserted: u64,
    pub(crate) detached: u64,
}

/// `row`'s weeks (its `weeks`) laid over the period's (`period`, the answer's `periodWeeks`), a
/// week without counts at 0. An answer without the period's weeks charts the row's own.
pub(crate) fn series(period: &Value, row: &Value) -> Vec<Week> {
    let counted: Vec<Week> = row["weeks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some(Week {
                start: w["week"].as_u64()?,
                inserted: w["insertions"].as_u64().unwrap_or(0),
                detached: w["detachments"].as_u64().unwrap_or(0),
            })
        })
        .collect();
    let Some(period) = period.as_array().filter(|p| !p.is_empty()) else {
        return counted;
    };
    let at = |start: u64| counted.iter().filter(|w| w.start == start).fold((0, 0), |a, w| (a.0 + w.inserted, a.1 + w.detached));
    period
        .iter()
        .filter_map(Value::as_u64)
        .map(|start| {
            let (inserted, detached) = at(start);
            Week { start, inserted, detached }
        })
        .collect()
}

/// The first day of the week starting at `start` (seconds since 1970 UTC), as YYYY-MM-DD.
pub(crate) fn week_day(start: u64) -> String {
    i64::try_from(start).ok().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// The label of the week `w`: its first day and its counts.
pub(crate) fn week_label(w: &Week) -> String {
    let counts = trf(
        "{insertions} · {detachments}",
        &[("insertions", &trn("{n} inserted", w.inserted as usize, &[])), ("detachments", &trn("{n} detached", w.detached as usize, &[]))],
    );
    trf("Week of {date}: {counts}", &[("date", &week_day(w.start)), ("counts", &counts)])
}

/// Draw the chart of `weeks` for the row `name`, `w` wide; `id` keeps the week the keyboard is on.
pub(crate) fn chart(ui: &mut Ui, w: f32, id: Id, name: &str, weeks: &[Week]) {
    let t = Tokens::get(ui.ctx());
    if weeks.iter().all(|w| w.inserted == 0 && w.detached == 0) {
        let (r, resp) = ui.allocate_exact_size(vec2(w, EMPTY_HEIGHT), Sense::hover());
        let text = tr("No insertions or detachments in this period");
        let shown = crate::widgets::elide_font(ui, text, w - PAD * 2.0, regular(10.0));
        ui.painter().text(pos2(r.min.x + PAD, r.center().y - 2.0), Align2::LEFT_CENTER, shown, regular(10.0), t.text_secondary);
        crate::a11y::label(&resp, text);
        return;
    }
    let (r, resp) = ui.allocate_exact_size(vec2(w, HEIGHT), Sense::hover().union(Sense::focusable_noninteractive()));
    let plot = Rect::from_min_max(pos2(r.min.x + PAD, r.min.y + 16.0), pos2(r.max.x - PAD, r.max.y - 4.0));
    let col = plot.width() / weeks.len() as f32;
    let last = weeks.len() - 1;
    // The week the keyboard is on (the latest at first), moved by ← and →.
    let mut kept = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(last).min(last);
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let (left, right) =
            ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, Key::ArrowLeft), i.consume_key(egui::Modifiers::NONE, Key::ArrowRight)));
        kept = if left {
            kept.saturating_sub(1)
        } else if right {
            (kept + 1).min(last)
        } else {
            kept
        };
        ui.data_mut(|d| d.insert_temp(id, kept));
    }
    let pointed = resp.hover_pos().filter(|p| plot.x_range().contains(p.x)).map(|p| (((p.x - plot.min.x) / col) as usize).min(last));
    let shown = pointed.or(resp.has_focus().then_some(kept));

    let painter = ui.painter_at(r);
    if let Some(i) = shown {
        let x = plot.min.x + col * i as f32;
        painter.rect_filled(Rect::from_min_max(pos2(x, plot.min.y), pos2(x + col, plot.max.y)), CornerRadius::same(2), t.hover);
    }
    let mid = plot.center().y;
    painter.line_segment([pos2(plot.min.x, mid), pos2(plot.max.x, mid)], Stroke::new(1.0, t.border_strong));
    let most = weeks.iter().map(|w| w.inserted.max(w.detached)).max().unwrap_or(1).max(1) as f32;
    let half = plot.height() / 2.0 - 1.0;
    let bar = (col * 0.6).clamp(1.0, 8.0);
    for (i, wk) in weeks.iter().enumerate() {
        let x = plot.min.x + col * (i as f32 + 0.5) - bar / 2.0;
        // A week with any count shows at least a sliver, so a 1 beside a 100 isn't lost.
        let tall = |n: u64| if n == 0 { 0.0 } else { (half * n as f32 / most).max(1.5) };
        let (up, down) = (tall(wk.inserted), tall(wk.detached));
        if up > 0.0 {
            painter.rect_filled(Rect::from_min_max(pos2(x, mid - up), pos2(x + bar, mid)), CornerRadius::same(1), t.accent);
        }
        if down > 0.0 {
            painter.rect_filled(Rect::from_min_max(pos2(x, mid), pos2(x + bar, mid + down)), CornerRadius::same(1), t.danger);
        }
    }

    // The top line: the key.
    let top = r.min.y + 8.0;
    let font = regular(10.0);
    let mut x = r.min.x + PAD;
    for (label, color, above) in [(tr("Inserted"), t.accent, true), (tr("Detached"), t.danger, false)] {
        // The key's swatch sits above or below a short line, as its bars do.
        painter.line_segment([pos2(x, top), pos2(x + 8.0, top)], Stroke::new(1.0, t.border_strong));
        let (y0, y1) = if above { (top - 4.0, top) } else { (top, top + 4.0) };
        painter.rect_filled(Rect::from_min_max(pos2(x + 2.0, y0), pos2(x + 6.0, y1)), CornerRadius::ZERO, color);
        let g = painter.text(pos2(x + 12.0, top), Align2::LEFT_CENTER, label, font.clone(), t.text_secondary);
        x = g.max.x + 12.0;
    }
    let described = shown.and_then(|i| weeks.get(i)).map(week_label);
    if let Some(text) = &described {
        week_tip(ui, id, Rect::from_min_max(r.min + vec2(PAD, 0.0), pos2(r.max.x - PAD, plot.min.y - 1.0)), text);
    }
    crate::a11y::image(&resp, &trf("{name}: insertions and detachments by week", &[("name", &name)]));
    if let Some(text) = &described {
        crate::a11y::describe(&resp, text);
    }
}

/// The label of the week shown, whole: wrapped to the width of `over` (the chart's top line) and
/// drawn above the panel, its bottom on `over`'s, so neither count is ever cut off.
fn week_tip(ui: &Ui, id: Id, over: Rect, text: &str) {
    let t = Tokens::get(ui.ctx());
    let inset = vec2(6.0, 3.0);
    let galley = ui.painter().layout(text.to_string(), regular(10.0), t.menu_text, (over.width() - inset.x * 2.0).max(20.0));
    let size = galley.size() + inset * 2.0;
    let box_ = Rect::from_min_size(pos2(over.min.x, over.max.y - size.y), size);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, id.with("week_tip")));
    painter.rect(box_, CornerRadius::same(4), t.menu, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    painter.galley(box_.min + inset, galley, t.menu_text);
}
