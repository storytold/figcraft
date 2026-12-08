//! The ink bar: while the Pencil, Marker or Highlighter is the tool, its colour and stroke weight
//! float above the bottom toolbar, so they are chosen before drawing (#2395; `tool.ink`). Each
//! tool keeps its own for the session. Five widths sit beside the weight field, and the Marker's
//! and Highlighter's bar starts with up to three saved pens (#2641; `tool.pens`), kept with the
//! preferences: a click draws with one, its context menu saves the ink in hand over it or removes
//! it. While the Eraser is the tool, the bar offers its two modes
//! and the point eraser's sizes instead (#2641; `tool.eraser`).

use egui::{CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use figcraft_engine::ToolId;
use figcraft_engine::board::{ERASER_SIZES, EraserMode, INK_COLORS, INK_WEIGHTS, InkPen, MAX_PENS, active_pen, ink_widths};
use serde_json::json;

use crate::FigApp;
use crate::a11y::{self, Region};
use crate::board_bar::{GAP, Mark, SWATCH, bar, color_label, divider, paint_choice, paint_wheel, place};
use crate::colorpicker::PickerTarget;
use crate::i18n::{tr, tr_noop, trf};
use crate::icons::Icon;
use crate::theme::{Tokens, accent_mark};
use crate::toolbar::tool_cell;
use crate::widgets::{self, Lead};

/// The stroke weight field's width.
const FIELD_W: f32 = 72.0;
const HEIGHT: f32 = 40.0;

/// The ink bar above the toolbar pill at `pill`, while the tool draws ink and no flyout (which
/// opens where the bar sits) is open.
pub(crate) fn show(app: &mut FigApp, ui: &Ui, pill: Rect) {
    let tool = app.session.tool.tool;
    if app.ui.tool_flyout.is_some() {
        return;
    }
    if tool == ToolId::Eraser {
        eraser(app, ui, pill);
        return;
    }
    let Some(ink) = app.session.tool.ink(tool) else { return };
    let t = Tokens::get(ui.ctx());
    // The Pencil's own colour (black, or white on a dark page or frame) comes first.
    let auto = tool == ToolId::Pencil;
    let chips = INK_COLORS.len() + 1 + usize::from(auto);
    // Saved pens are board ink: the Marker's and Highlighter's bar shows them, then a cell that
    // saves the ink in hand while a slot is free.
    let pens = (tool != ToolId::Pencil).then(|| app.session.prefs.ink_pens.clone());
    let widths = ink_widths(tool);
    // The pens, the colours, then the widths and the weight field: each group goes on a row of its
    // own when it doesn't fit the canvas beside the one before, so every control stays on screen.
    let mut groups = Vec::with_capacity(3);
    if let Some(p) = &pens {
        groups.push(group(p.len() + usize::from(p.len() < MAX_PENS), CELL));
    }
    groups.extend([group(chips, SWATCH), group(widths.len(), CELL) + 8.0 + FIELD_W]);
    let canvas = app.canvas.rect;
    let (rows, width) = flow(&groups, canvas.width() - 16.0);
    let size = vec2(width, HEIGHT * rows.last().map_or(1.0, |r| *r as f32 + 1.0));
    let at = pos2(place(pill, size, canvas).x, pill.min.y - 8.0 - size.y);
    egui::Area::new(Id::unique("ink_bar")).fixed_pos(at).order(egui::Order::Middle).show(ui.ctx(), |ui| {
        let rect = bar(ui, size, &t);
        a11y::area(&mut app.ui.nav, Region::Toolbar, rect);
        let (mut x, mut cy) = next_group(ui, &t, rect, &rows, 0, 0.0);
        if let Some(pens) = &pens {
            x = pen_slots(app, ui, &t, pens, x, cy);
            (x, cy) = next_group(ui, &t, rect, &rows, 1, x);
        }
        // One swatch from `x`: hovered it lifts, the ink's own is ringed.
        let mut chip = |ui: &mut Ui, key: usize, label: &str, on: bool| {
            let r = Rect::from_center_size(pos2(x + SWATCH / 2.0, cy), vec2(SWATCH, SWATCH));
            let resp = ui.interact(r, ui.scope_id().with(("ink", key)), Sense::click()).on_hover_text(label);
            a11y::toggle(&resp, label, on);
            if on {
                ui.painter().rect_stroke(r.expand(3.0), CornerRadius::same(7), Stroke::new(2.0, accent_mark(&t, t.panel)), StrokeKind::Inside);
            } else if resp.hovered() {
                ui.painter().rect_filled(r.expand(2.0), CornerRadius::same(6), t.hover);
            }
            x += SWATCH + GAP;
            (resp, r)
        };
        let mut chosen = None;
        if auto {
            let (resp, r) = chip(ui, 0, tr("Auto: black, or white on a dark background"), ink.color.is_none());
            let (black, white) = (crate::theme::c32(figcraft_engine::tools::PENCIL_STROKE.0), egui::Color32::WHITE);
            let p = ui.painter();
            p.rect_filled(r, CornerRadius::same(4), white);
            p.rect_filled(Rect::from_min_max(r.min, pos2(r.center().x, r.max.y)), CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }, black);
            p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
            if resp.clicked() {
                chosen = Some("auto");
            }
        }
        for (i, (name, c)) in INK_COLORS.iter().enumerate() {
            let (resp, r) = chip(ui, i + 1, tr(color_label(name)), ink.color == Some(*c));
            paint_choice(ui.painter(), r, &Mark::Color(*c), t.icon);
            // Outlined so a dark ink still reads against the dark bar.
            ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
            if resp.clicked() {
                chosen = Some(*name);
            }
        }
        let custom = ink.color.is_some_and(|c| !INK_COLORS.iter().any(|(_, k)| *k == c));
        let (resp, r) = chip(ui, INK_COLORS.len() + 1, tr("Edit colour"), custom);
        paint_wheel(ui.painter(), r.center(), SWATCH / 2.0 - 1.0);
        app.picker_control(PickerTarget::Ink { tool }, &resp);
        if let Some(color) = chosen {
            app.run("tool.ink", json!({"tool": tool.id(), "color": color}));
        }
        let (mut x, cy) = next_group(ui, &t, rect, &rows, groups.len() - 1, x);
        for (i, w) in widths.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, cy - CELL / 2.0), vec2(CELL, CELL));
            if choice(ui, &t, r, ("ink_width", i), tr(WIDTH_LABELS[i]), (ink.weight - w).abs() < 1e-9).clicked() {
                app.run("tool.ink", json!({"tool": tool.id(), "weight": w}));
            }
            ui.painter().circle_filled(r.center(), DOT_RADII[i], t.icon);
            x += CELL + GAP;
        }
        let x = divider(ui, &t, x - GAP, cy);
        let field = Rect::from_min_size(pos2(x, cy - 12.0), vec2(FIELD_W, 24.0));
        let edit = ui
            .scope_builder(UiBuilder::new().max_rect(field), |ui| {
                widgets::number_field(
                    ui,
                    Id::unique(("ink_weight", tool.id())),
                    Lead::Icon(Icon::Menu, tr("Stroke weight")),
                    Some(ink.weight),
                    "",
                    FIELD_W,
                    1.0,
                )
            })
            .inner;
        let (lo, hi) = (*INK_WEIGHTS.start(), *INK_WEIGHTS.end());
        app.field_run(edit, "tool.ink", |v| json!({"tool": tool.id(), "weight": v.clamp(lo, hi)}));
    });
}

/// A cell of the eraser bar, and of the ink bar's widths and pens.
const CELL: f32 = 28.0;

/// The five widths' names, finest first, and the dots that stand for them.
const WIDTH_LABELS: [&str; 5] = [tr_noop("Extra fine"), tr_noop("Fine"), tr_noop("Medium"), tr_noop("Thick"), tr_noop("Extra thick")];
const DOT_RADII: [f32; 5] = [1.5, 2.5, 4.0, 5.5, 7.5];

/// How wide `n` cells `w` wide are, with the gaps between them.
fn group(n: usize, w: f32) -> f32 {
    n as f32 * (w + GAP) - GAP
}

/// Rows for groups `groups` wide, each row padded 8 at its ends and 8 between its groups: a group
/// goes on the next row when it would make its row wider than `room`. Each group's row, and the
/// widest row's width.
fn flow(groups: &[f32], room: f32) -> (Vec<usize>, f32) {
    let mut rows = Vec::with_capacity(groups.len());
    // `end`: where the row's last group ends, from the bar's left edge.
    let (mut row, mut end, mut widest) = (0, 0.0_f32, 0.0_f32);
    for (i, g) in groups.iter().enumerate() {
        let start = if i == 0 { 8.0 } else { end + 8.0 };
        if i > 0 && start + g + 8.0 > room {
            row += 1;
            end = 8.0 + g;
        } else {
            end = start + g;
        }
        rows.push(row);
        widest = widest.max(end + 8.0);
    }
    (rows, widest)
}

/// Where group `k` of the bar at `rect` starts, the one before it ending at `x` (its last cell
/// and the gap after it): after a divider on the same row, or at the start of its own row. With
/// the row's middle.
fn next_group(ui: &Ui, t: &Tokens, rect: Rect, rows: &[usize], k: usize, x: f32) -> (f32, f32) {
    let row = rows.get(k).copied().unwrap_or(0);
    let cy = rect.min.y + HEIGHT * (row as f32 + 0.5);
    if k > 0 && rows.get(k - 1) == Some(&row) { (divider(ui, t, x - GAP, cy), cy) } else { (rect.min.x + 8.0, cy) }
}

/// A choice cell at `r`: ringed in the accent while `on`, lit while hovered.
fn choice(ui: &mut Ui, t: &Tokens, r: Rect, salt: impl egui::AsIdSalt, label: &str, on: bool) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(salt), Sense::click()).on_hover_text(label);
    a11y::toggle(&resp, label, on);
    if on {
        ui.painter().rect_stroke(r.shrink(1.0), CornerRadius::same(6), Stroke::new(2.0, accent_mark(t, t.panel)), StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(6), t.hover);
    }
    resp
}

/// The saved pens from `x` (the one in hand ringed), then a cell that saves the ink in hand while
/// a slot is free; where the next cell would start. A pen's context menu saves the ink in
/// hand over it or removes it.
fn pen_slots(app: &mut FigApp, ui: &mut Ui, t: &Tokens, pens: &[InkPen], mut x: f32, cy: f32) -> f32 {
    let active = active_pen(pens, &app.session.tool);
    let mut run = None;
    for (i, pen) in pens.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, cy - CELL / 2.0), vec2(CELL, CELL));
        let tool = if pen.highlighter { tr("Highlighter") } else { tr("Marker") };
        let label = trf("Pen {n}: {tool}", &[("n", &(i + 1)), ("tool", &tool)]);
        let resp = choice(ui, t, r, ("ink_pen", i), &label, active == Some(i));
        paint_pen(ui.painter(), r, pen, t);
        if resp.clicked() {
            run = Some(json!({"use": i + 1}));
        }
        crate::right::context_popup(&resp).show(|ui| {
            // The ink in hand already kept as a pen isn't saved twice.
            if active.is_none() && crate::right::menu_item(ui, tr("Save the current ink here"), "") {
                run = Some(json!({"save": i + 1}));
            }
            if crate::right::menu_item(ui, tr("Remove pen"), "") {
                run = Some(json!({"remove": i + 1}));
            }
        });
        x += CELL + GAP;
    }
    if pens.len() < MAX_PENS {
        let r = Rect::from_min_size(pos2(x, cy - CELL / 2.0), vec2(CELL, CELL));
        if tool_cell(ui, t, r, "ink_pen_save", Icon::Plus, false, tr("Save the current ink as a pen")).clicked() {
            run = Some(json!({"save": true}));
        }
        x += CELL + GAP;
    }
    if let Some(params) = run {
        app.run("tool.pens", params);
    }
    x
}

/// A saved pen in the cell `r`: a dot in its colour (a Highlighter's square and see-through, as its
/// ink is) as large as its width is among its tool's, outlined so dark ink reads on the bar.
fn paint_pen(p: &egui::Painter, r: Rect, pen: &InkPen, t: &Tokens) {
    let widths = ink_widths(pen.tool());
    let i = widths.iter().position(|w| *w >= pen.weight).unwrap_or(widths.len() - 1);
    let radius = DOT_RADII[i].max(3.0) + 1.0;
    let c = pen.color;
    let fill = crate::theme::c32(if pen.highlighter { c.with_alpha(c.a * 0.6) } else { c });
    let outline = Stroke::new(1.0, t.border);
    if pen.highlighter {
        let sq = Rect::from_center_size(r.center(), vec2(radius * 2.0, radius * 2.0));
        p.rect_filled(sq, CornerRadius::same(2), fill);
        p.rect_stroke(sq, CornerRadius::same(2), outline, StrokeKind::Outside);
    } else {
        p.circle(r.center(), radius, fill, outline);
    }
}

/// The eraser bar above the toolbar pill at `pill`: the stroke and point erasers and, for the point
/// eraser, its sizes (a dot for each, growing).
fn eraser(app: &mut FigApp, ui: &Ui, pill: Rect) {
    let t = Tokens::get(ui.ctx());
    let board = &app.session.tool.board;
    let (mode, size) = (board.eraser, board.eraser_size);
    let point = mode == EraserMode::Point;
    let cells = 2 + if point { ERASER_SIZES.len() } else { 0 };
    let width = 8.0 + cells as f32 * (CELL + GAP) - GAP + if point { 8.0 } else { 0.0 } + 8.0;
    let at = pos2(pill.center().x - width / 2.0, pill.min.y - 8.0 - HEIGHT);
    egui::Area::new(Id::unique("eraser_bar")).fixed_pos(at).order(egui::Order::Middle).show(ui.ctx(), |ui| {
        let rect = bar(ui, vec2(width, HEIGHT), &t);
        a11y::area(&mut app.ui.nav, Region::Toolbar, rect);
        let cy = rect.center().y;
        let mut chosen = None;
        for (i, (m, icon, tip)) in
            [(EraserMode::Stroke, Icon::Eraser, tr("Stroke eraser")), (EraserMode::Point, Icon::Cut, tr("Point eraser"))].into_iter().enumerate()
        {
            if tool_cell(ui, &t, eraser_cell(rect, i), ("eraser_mode", m.id()), icon, mode == m, tip).clicked() {
                chosen = Some(json!({"mode": m.id()}));
            }
        }
        if point {
            divider(ui, &t, eraser_cell(rect, 1).max.x + 4.0, cy);
            for (i, (name, reach)) in ERASER_SIZES.into_iter().enumerate() {
                let r = eraser_cell(rect, 2 + i);
                let resp = choice(ui, &t, r, ("eraser_size", name), tr(size_label(name)), (reach - size).abs() < 1e-9);
                // Growing dots: the sizes reach 4, 10 and 20 points, more than a cell shows.
                ui.painter().circle_filled(r.center(), 3.0 + 3.0 * i as f32, t.icon);
                if resp.clicked() {
                    chosen = Some(json!({"size": name}));
                }
            }
        }
        if let Some(params) = chosen {
            app.run("tool.eraser", params);
        }
    });
}

/// Cell `i` of the eraser bar whose box is `bar`: the two modes, then past a divider the sizes.
pub(crate) fn eraser_cell(bar: Rect, i: usize) -> Rect {
    let after = if i >= 2 { 8.0 } else { 0.0 };
    Rect::from_min_size(pos2(bar.min.x + 8.0 + after + i as f32 * (CELL + GAP), bar.center().y - CELL / 2.0), vec2(CELL, CELL))
}

/// A point eraser size's name as the UI says it.
fn size_label(name: &str) -> &'static str {
    match name {
        "small" => tr_noop("Small"),
        "large" => tr_noop("Large"),
        _ => tr_noop("Medium"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ratio;

    #[test]
    fn the_chosen_width_stays_ringed_when_the_accent_is_the_bars_colour() {
        for base in [Tokens::light(), Tokens::dark()] {
            let t = base.with_accent(base.panel);
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx, t);
            let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(28.0, 28.0));
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                choice(ui, &t, r, "width", "Thin", true);
            });
            out.textures_delta.clear();
            let ring = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(x) if x.stroke.width >= 2.0 => Some(x.stroke.color),
                _ => None,
            });
            let ring = ring.expect("the chosen cell is ringed");
            assert!(ratio(ring, t.panel) >= 3.0, "dark {}: the ring {ring:?} on the bar {:?}", t.dark, t.panel);
        }
    }
}
