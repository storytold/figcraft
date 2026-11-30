//! The 3 × 3 origin picker: nine dots for the 3D transform's origin, row by row from the top left
//! to the bottom right. A dot sets the origin to 0, 50 or 100 percent on each axis; the dot
//! nearest the current origin is the one shown as chosen.

use egui::{CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::a11y;
use crate::i18n::{tr, tr_noop};
use crate::theme::Tokens;

/// The 3×3 origin presets: (label, x percent, y percent), row by row.
pub const PRESETS: [(&str, f64, f64); 9] = [
    (tr_noop("Top left"), 0.0, 0.0),
    (tr_noop("Top centre"), 50.0, 0.0),
    (tr_noop("Top right"), 100.0, 0.0),
    (tr_noop("Left"), 0.0, 50.0),
    (tr_noop("Centre"), 50.0, 50.0),
    (tr_noop("Right"), 100.0, 50.0),
    (tr_noop("Bottom left"), 0.0, 100.0),
    (tr_noop("Bottom centre"), 50.0, 100.0),
    (tr_noop("Bottom right"), 100.0, 100.0),
];

/// The picker's side.
const SIZE: f32 = 96.0;
/// From the picker's edge to the first dot's centre.
const PAD: f32 = 16.0;
/// Between dot centres.
const STEP: f32 = 32.0;
/// A dot's hit area: the whole cell, so the pointer does not have to find the painted dot.
const HIT: f32 = 28.0;
/// The side of the chosen dot's square.
const SELECTED: f32 = 10.0;

/// The origin `row`, `col` sets, in percent: the top left is `[0, 0]`, the centre `[50, 50]` and
/// the bottom right `[100, 100]`. Out-of-range indexes clamp to the edges.
pub fn preset(row: usize, col: usize) -> [f64; 2] {
    [col.min(2) as f64 * 50.0, row.min(2) as f64 * 50.0]
}

/// Draw a 3×3 dot picker for an origin in percent. `x`/`y` highlight the nearest preset.
/// Returns the chosen `[x, y]` when a dot is clicked or activated from the keyboard.
pub fn origin_grid(ui: &mut Ui, x: f64, y: f64) -> Option<[f64; 2]> {
    let t = Tokens::get(ui.ctx());
    let (rect, grid) = ui.allocate_exact_size(vec2(SIZE, SIZE), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(6), t.field);
    ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, t.border), StrokeKind::Inside);
    let current = nearest(x, y);
    let mut chosen = None;
    for (i, &(label, px, py)) in PRESETS.iter().enumerate() {
        let (row, col) = (i / 3, i % 3);
        let centre = pos2(rect.min.x + PAD + col as f32 * STEP, rect.min.y + PAD + row as f32 * STEP);
        let hit = Rect::from_center_size(centre, vec2(HIT, HIT));
        let resp = ui.interact(hit, grid.id.with(("origin_grid_dot", i)), Sense::click());
        a11y::toggle(&resp, tr(label), i == current);
        if resp.clicked() {
            chosen = Some([px, py]);
        }
        if i == current {
            // A square, so the chosen dot differs from the round dots in shape as well as colour.
            let square = Rect::from_center_size(centre, vec2(SELECTED, SELECTED));
            ui.painter().rect_filled(square, CornerRadius::same(2), t.accent);
            ui.painter().rect_stroke(square, CornerRadius::same(2), Stroke::new(1.0, t.accent_text), StrokeKind::Inside);
        } else {
            let (radius, colour) = if resp.hovered() { (3.0, t.icon) } else { (2.5, t.icon_secondary) };
            ui.painter().circle_filled(centre, radius, colour);
        }
    }
    chosen
}

/// The preset index nearest `x`, `y`: each axis rounds to 0, 50 or 100 (an axis that is not a
/// finite number counts as the centre, so mixed or unset values still show a dot).
fn nearest(x: f64, y: f64) -> usize {
    let axis = |v: f64| if v.is_finite() { (v / 50.0).round().clamp(0.0, 2.0) as usize } else { 1 };
    axis(y) * 3 + axis(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, UiBuilder};

    /// The centre of the dot at `row`, `col` when the picker starts at the origin.
    fn dot(row: usize, col: usize) -> Pos2 {
        pos2(PAD + col as f32 * STEP, PAD + row as f32 * STEP)
    }

    fn button(at: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
    }

    /// One headless frame of the picker at `x`/`y`, with `events`, and what it chose.
    fn draw(ctx: &Context, events: Vec<Event>, x: f64, y: f64) -> (Option<[f64; 2]>, egui::FullOutput) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(SIZE, SIZE))), events, ..Default::default() };
        let mut chosen = None;
        let mut out = ctx.run_ui(input, |ui| {
            let mut child = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(SIZE, SIZE))));
            chosen = origin_grid(&mut child, x, y);
        });
        out.textures_delta.clear();
        (chosen, out)
    }

    #[test]
    fn presets_map_row_by_row_from_top_left_to_bottom_right() {
        let labels = ["Top left", "Top centre", "Top right", "Left", "Centre", "Right", "Bottom left", "Bottom centre", "Bottom right"];
        for row in 0..3 {
            for col in 0..3 {
                let i = row * 3 + col;
                let expected = [col as f64 * 50.0, row as f64 * 50.0];
                assert_eq!(preset(row, col), expected);
                assert_eq!(PRESETS[i], (labels[i], expected[0], expected[1]));
            }
        }
        assert_eq!(preset(0, 0), [0.0, 0.0], "the top left corner");
        assert_eq!(preset(1, 1), [50.0, 50.0], "the centre");
        assert_eq!(preset(2, 2), [100.0, 100.0], "the bottom right corner");
        assert_eq!(preset(9, 9), [100.0, 100.0], "out-of-range indexes clamp to the edges");
    }

    #[test]
    fn a_click_reports_the_dot_it_lands_on() {
        let ctx = Context::default();
        let at = dot(2, 0);
        draw(&ctx, vec![], 50.0, 50.0);
        draw(&ctx, vec![Event::PointerMoved(at)], 50.0, 50.0);
        let (pressed, _) = draw(&ctx, vec![button(at, true)], 50.0, 50.0);
        assert_eq!(pressed, None, "a press alone is not a choice");
        let (released, _) = draw(&ctx, vec![button(at, false)], 50.0, 50.0);
        assert_eq!(released, Some([0.0, 100.0]));
    }

    #[test]
    fn the_keyboard_activates_the_focused_dot() {
        let ctx = Context::default();
        draw(&ctx, vec![], 50.0, 50.0);
        draw(&ctx, vec![], 50.0, 50.0);
        let (tabbed, _) = draw(&ctx, vec![key(Key::Tab)], 50.0, 50.0);
        assert_eq!(tabbed, None, "Tab only moves the keyboard");
        let (activated, _) = draw(&ctx, vec![key(Key::Enter)], 50.0, 50.0);
        assert_eq!(activated, Some([0.0, 0.0]), "the first dot, top left");
    }

    #[test]
    fn the_nearest_dot_is_the_one_highlighted() {
        let ctx = Context::default();
        let accent = Tokens::get(&ctx).accent;
        for (row, col, x, y) in
            [(0, 0, 0.0, 0.0), (0, 1, 60.0, 10.0), (0, 2, 100.0, 0.0), (1, 1, 50.0, 50.0), (2, 0, 0.0, 100.0), (2, 2, 100.0, 100.0)]
        {
            let (_, out) = draw(&ctx, vec![], x, y);
            let mut marked = Vec::new();
            for clipped in &out.shapes {
                collect_accent(&clipped.shape, accent, &mut marked);
            }
            assert_eq!(marked.len(), 1, "{x}/{y}: one current dot");
            let expected = dot(row, col);
            let got = marked[0].center();
            assert!((got - expected).length() < 0.5, "{x}/{y}: highlighted {got:?}, expected {expected:?}");
        }
        assert_eq!(nearest(-20.0, 150.0), 6, "values outside 0–100 clamp to the nearest edge dot");
    }

    fn collect_accent(shape: &egui::Shape, accent: egui::Color32, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Rect(r) if r.fill == accent => out.push(r.rect),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_accent(s, accent, out);
                }
            }
            _ => {}
        }
    }
}
