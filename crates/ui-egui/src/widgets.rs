//! Figma-style compact controls: number fields with scrub labels, text fields, dropdowns,
//! segmented buttons, colour swatches and section headers.

use crate::controls::EditorUi as _;
use egui::{Align2, Color32, CornerRadius, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::a11y::{self, Tip};
pub use crate::field_math::{Rel, Typed, eval, parse, stepped};
use crate::i18n::{tr, tr_noop};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
pub(crate) mod board_picker;
pub mod colorpicker;
pub mod field_math;
pub mod field_wheel;
pub mod font_preview;
pub(crate) mod plugin_tile;
pub(crate) mod rounded;
pub mod style_picker;
pub mod video_fill;

pub const ROW_H: f32 = 32.0;
pub const FIELD_H: f32 = 24.0;
pub const PAD: f32 = 16.0;
/// Vertical padding below a section divider: `12 pt` plus the `~4 pt` above an `11 pt` title
/// inside [`SECTION_HEADER_H`] (`16 pt`) puts the title `16 pt` below the rule.
pub const SECTION_PAD: f32 = 12.0;
/// Vertical padding above a section divider after populated content: `12 pt` plus a `32 pt` row's
/// `4 pt` bottom inset puts the last `24 pt` field `16 pt` above the rule, matching the `16 pt` top.
pub const SECTION_PAD_BOTTOM: f32 = 12.0;
/// Height of a panel section header band: `16 pt` leaves `~4 pt` below the title so a `32 pt` row
/// (`4 pt` top inset) or `13 pt` sublabel sits `8 pt` below the title.
pub const SECTION_HEADER_H: f32 = 16.0;
/// A section's right margin: 8. The panel's grid is `16 | 88 | 8 | 88 | 8 | 24 | 8`: a 240 pt
/// panel, its content 16 in from the left and 8 from the right, two 88 pt columns, an 8 pt gutter
/// between them and 8 + 24 + 8 for the buttons at a row's end. FigCraft's own: the columns are
/// equal, and the buttons sit on the same 24 pt rhythm as the icon buttons the panel already has.
pub const PAD_RIGHT: f32 = 8.0;
/// Between the panel's grid columns.
pub const GUTTER: f32 = 8.0;

/// What a numeric field's label shows: text ("X") or an icon with the field's name (for screen
/// readers: an icon doesn't say which property it is).
#[derive(Clone, Copy)]
pub enum Lead<'a> {
    Text(&'a str),
    Icon(Icon, &'a str),
    None,
    /// No lead, only a name for screen readers (the label is beside the field).
    Named(&'a str),
}

impl Lead<'_> {
    /// The field's name for screen readers ("W" is "Width").
    pub fn name(&self) -> &str {
        match self {
            Lead::Text("W") => tr("Width"),
            Lead::Text("H") => tr("Height"),
            Lead::Text(s) => s,
            Lead::Icon(_, name) | Lead::Named(name) => name,
            Lead::None => "",
        }
    }
}

/// What a number field shows when it has no single value, and whether that word types 0.
#[derive(Clone, Copy)]
pub enum Empty<'a> {
    /// Dim text that is only a label ("Mixed", or "Auto" where 0 means something else).
    Text(&'a str),
    /// Auto, in the UI's language: 0 is the field's automatic value, so the word types 0.
    Auto,
}

impl<'a> Empty<'a> {
    /// The text shown when the field has no value.
    fn text(self) -> &'a str {
        match self {
            Empty::Text(s) => s,
            Empty::Auto => tr("Auto"),
        }
    }
}

/// Result of a field edit.
pub enum FieldEdit {
    /// Committed a new value (Enter, Tab or focus loss; an arrow key's step).
    Set(f64),
    /// Scrubbed by dragging the label (live; `.1` is true when the drag ended).
    Scrub(f64, bool),
}

/// Result of a number field that also accepts variable formula text (such as `{radius/control} + 4`).
pub enum NumberOrFormula {
    Edit(FieldEdit),
    Formula(String),
}

/// What a field over several layers gives ([`number_field_mixed`]): one value for all of them, or
/// (while it shows no single value: "Mixed") an edit relative to each layer's own (`+10`, `*2`, an
/// arrow key's step).
pub enum Edit {
    All(FieldEdit),
    Each(Rel),
    /// A scrub of no single value: each layer moves this far from the value it had when the scrub
    /// began (live; `.1` is true when the drag ended).
    EachScrub(f64, bool),
}

impl Edit {
    /// For a field that has no value per layer to work from: `+10` is 10, as typed into an empty
    /// field, and other relative edits are nothing.
    pub fn settled(self) -> Option<FieldEdit> {
        match self {
            Edit::All(e) => Some(e),
            Edit::Each(Rel::Add(v)) => Some(FieldEdit::Set(v)),
            Edit::Each(_) | Edit::EachScrub(..) => None,
        }
    }
}

/// The nudge amounts the arrow keys step pixel fields by (plain, with Shift): the preferences'
/// small and big nudge. Set once a frame.
pub fn set_nudge(ctx: &egui::Context, small: f64, big: f64) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("field_nudge"), (small, big)));
}

/// What an arrow key (with Shift: `.1`) and a pixel of scrubbing step a field by: a field in
/// pixels (no unit, whole steps) takes the nudge preferences from the keys, every other field
/// its own step and ten of them (1% and 10% of opacity, 1° and 10° of rotation).
fn key_steps(ctx: &egui::Context, suffix: &str, step: f64) -> (f64, f64) {
    let nudge =
        ctx.data(|d| d.get_temp::<(f64, f64)>(Id::unique("field_nudge"))).filter(|(s, b)| s.is_finite() && b.is_finite() && *s > 0.0 && *b > 0.0);
    match nudge {
        Some(n) if suffix.is_empty() && step == 1.0 => n,
        _ => (step, step * 10.0),
    }
}

/// The steps a point of scrubbing moves a field by: half, as measured in Figma (12.2 px moved X
/// by 6, 61.2 px by 31).
pub const SCRUB_STEPS_PER_POINT: f64 = 0.5;

/// How far a scrub of `dx` points moves a value whose field steps by `step`: half a step a point
/// ([`SCRUB_STEPS_PER_POINT`]), ten times that with Shift (5 steps a point), a tenth of that with Alt (0.05 steps a point, fine).
pub fn scrub_amount(dx: f64, step: f64, shift: bool, alt: bool) -> f64 {
    dx * step
        * SCRUB_STEPS_PER_POINT
        * match (shift, alt) {
            (true, false) => 10.0,
            (false, true) => 0.1,
            _ => 1.0,
        }
}

/// How far above where a scrub began the pointer has to be for the fast speed (points); the same
/// below for the slow one and twice that for the slowest.
pub const SCRUB_BAND: f64 = 100.0;

/// The scrubbing speed by the pointer's height, `rise` points above where the scrub began (below
/// when negative): a factor on the scrub and the notice for it. Higher on the screen is faster,
/// lower is slower, in four speeds (2x, 1x, 1/2 and 1/4).
pub fn scrub_speed(rise: f64) -> (f64, &'static str) {
    if rise > SCRUB_BAND {
        (2.0, tr_noop("Scrubbing at 2x"))
    } else if rise < -2.0 * SCRUB_BAND {
        (0.25, tr_noop("Scrubbing at 1/4"))
    } else if rise < -SCRUB_BAND {
        (0.5, tr_noop("Scrubbing at 1/2"))
    } else {
        (1.0, tr_noop("Scrubbing at 1x"))
    }
}

/// Where a scrub leaves the notice of a changed speed for the window to show as a toast.
pub fn scrub_notice_id() -> Id {
    Id::unique("scrub_speed_notice")
}

/// Where a scrub notes the last frame it moved a value in ([`scrubbing`]).
fn scrubbing_id() -> Id {
    Id::unique("scrubbing_frame")
}

/// Whether a field is being scrubbed, this frame or the last (the panels may draw before or after
/// the canvas): the canvas hides the selection's frame meanwhile, so the value shows on the layer.
pub(crate) fn scrubbing(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<u64>(scrubbing_id())).is_some_and(|f| f + 1 >= ctx.cumulative_frame_nr())
}

/// The value a scrub that began at `from` and has moved `amount` (see [`scrub_amount`]) shows:
/// whole steps of `quantum` away from where it began.
pub fn scrubbed(from: f64, amount: f64, quantum: f64) -> f64 {
    if quantum > 0.0 && quantum.is_finite() { stepped(from, (amount / quantum).round(), quantum) } else { from }
}

/// How near an edge of the screen (points) the pointer is wrapped to the opposite one while
/// scrubbing, and how far inside that edge it lands (so it isn't at the edge again at once).
const WRAP_EDGE: f32 = 2.0;
const WRAP_LAND: f32 = 6.0;
/// How long (seconds) a jump of the pointer the scrub asked for may take to land: one that hasn't
/// by then (the platform didn't move the pointer) is given up, and the scrub may ask again.
pub(crate) const WRAP_WAIT: f64 = 0.5;
/// How near where a jump sent it (points) a pointer that left the window has to come back for the
/// jump to have landed: a hand's move in the frame it lands, no more.
pub(crate) const WRAP_NEAR: f32 = 16.0;

/// Where the screens there are, for the scrubs of the frame to wrap the pointer on, are kept.
fn screens_id() -> Id {
    Id::unique("scrub_wrap_screens")
}

/// The screens there are for the scrubs to wrap the pointer on (desktop), from `screens`
/// (`[x, y, width, height]`, as the app looks them up: in the main window's points); with none
/// (the browser, headless) nothing wraps. Kept in pixels, so each window measures them with its
/// own scale (a window on a screen of another scale than the main one's). Only the main window's
/// frame sets them, and only as a new list comes (the app looks the screens up in that same frame,
/// with the main window's scale then): a list kept from an earlier look-up keeps the pixels it was
/// measured in, though the main window's scale has changed since.
pub(crate) fn set_screens(ctx: &egui::Context, screens: &[[f32; 4]]) {
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return;
    }
    if ctx.data(|d| d.get_temp::<(Vec<[f32; 4]>, Vec<Rect>)>(screens_id())).is_some_and(|(list, _)| list == screens) {
        return;
    }
    let ppp = ctx.pixels_per_point();
    let rects: Vec<Rect> = screens
        .iter()
        .map(|&[x, y, w, h]| Rect::from_min_size(pos2(x * ppp, y * ppp), vec2(w * ppp, h * ppp)))
        .filter(|r| r.is_finite() && r.width() > 0.0 && r.height() > 0.0)
        .collect();
    ctx.data_mut(|d| d.insert_temp(screens_id(), (screens.to_vec(), rects)));
}

/// The screens the scrubs wrap the pointer on, in pixels ([`set_screens`]).
pub(crate) fn screens(ctx: &egui::Context) -> Vec<Rect> {
    ctx.data(|d| d.get_temp::<(Vec<[f32; 4]>, Vec<Rect>)>(screens_id())).map(|(_, rects)| rects).unwrap_or_default()
}

/// The screen of `screens` (pixels) that the pointer at `at` (in the window whose inside is
/// `inner`, both in that window's points at `ppp` pixels a point) is on, in the window's points:
/// the one it is in, else the one the window's middle is in. None when there is no such screen
/// (or it is too small to wrap on).
pub(crate) fn screen_of(screens: &[Rect], ppp: f32, inner: Rect, at: egui::Pos2) -> Option<Rect> {
    if !(ppp.is_finite() && ppp > 0.0) {
        return None;
    }
    let points = |s: &Rect| Rect::from_min_max(pos2(s.min.x / ppp, s.min.y / ppp), pos2(s.max.x / ppp, s.max.y / ppp));
    let on = |p: egui::Pos2| screens.iter().map(points).find(|s| s.contains(p));
    on(at + inner.min.to_vec2())
        .or_else(|| on(inner.center()))
        .filter(|s| s.width() > 2.0 * WRAP_LAND && s.height() > 2.0 * WRAP_LAND)
        .map(|s| s.translate(-inner.min.to_vec2()))
}

/// Where the pointer at `at`, moving by `dir`, is wrapped to on `screen`: to the opposite side
/// of each edge it is at and moving towards. None when it is at no such edge.
pub(crate) fn wrap_target(screen: Rect, at: egui::Pos2, dir: egui::Vec2) -> Option<egui::Pos2> {
    let axis = |at: f32, dir: f32, min: f32, max: f32| {
        if dir < 0.0 && at <= min + WRAP_EDGE {
            max - WRAP_LAND
        } else if dir > 0.0 && at >= max - WRAP_EDGE {
            min + WRAP_LAND
        } else {
            at
        }
    };
    let to = pos2(axis(at.x, dir.x, screen.min.x, screen.max.x), axis(at.y, dir.y, screen.min.y, screen.max.y));
    (to != at).then_some(to)
}

/// A jump of the pointer a scrub asked for: from `from` to `to` (window points), asked at `asked`
/// (seconds); `gone`: the pointer has left the window since. An axis it has landed on has `from`
/// equal to `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Jump {
    pub from: egui::Pos2,
    pub to: egui::Pos2,
    pub asked: f64,
    pub gone: bool,
}

/// A frame of a scrub that asked for `jump`, the pointer now at `at` (None: not in the window),
/// moved by `delta` (egui's, zero where the move isn't continuous), at `now` (seconds): the move
/// of the hand, how far the jump moved the pointer on the axes it landed on this frame, and what
/// of the jump is still to land.
///
/// An axis has landed when the pointer is nearer where it was sent than where it was and got
/// there in one go: this frame's move has the jump in it (more than half of it, which no hand
/// moves in a frame), or, having left the window (no continuous move to tell by), the pointer is
/// back right where it was sent (within [`WRAP_NEAR`]) in the frame it comes back, not just on
/// that side nor there only later. So a hand that
/// moves back past the middle after a jump that never happened, in the window or out of it and
/// back, isn't taken for it. The move it lands with is the jump and the hand's (none of the
/// hand's where egui saw no continuous move). A jump that hasn't landed within [`WRAP_WAIT`] (the
/// platform didn't move the pointer) is given up, and no move after that is taken for it.
pub(crate) fn land(jump: Option<Jump>, at: Option<egui::Pos2>, delta: egui::Vec2, now: f64) -> (egui::Vec2, egui::Vec2, Option<Jump>) {
    let Some(mut jump) = jump.filter(|j| now - j.asked < WRAP_WAIT) else { return (delta, egui::Vec2::ZERO, None) };
    let (mut hand, mut landed) = (delta, egui::Vec2::ZERO);
    let Some(at) = at else {
        jump.gone = true;
        return (hand, landed, Some(jump));
    };
    // Only the frame it comes back in tells by where it is: after that it is the hand's again.
    let back_there = std::mem::take(&mut jump.gone) && at.distance(jump.to) <= WRAP_NEAR;
    for a in 0..2 {
        let j = jump.to[a] - jump.from[a];
        let in_move = (delta[a] - j).abs() < delta[a].abs();
        if j != 0.0 && (at[a] - jump.to[a]).abs() < (at[a] - jump.from[a]).abs() && (in_move || back_there) {
            landed[a] = j;
            hand[a] = if in_move { delta[a] - j } else { 0.0 };
            jump.from[a] = jump.to[a];
        }
    }
    (hand, landed, (jump.from != jump.to).then_some(jump))
}

/// The shared label-scrub gesture, including changing modifier rates and raw edge motion.
/// Callers supply the hit area and apply live values until the final `Scrub(_, true)`. `fine_on_alt`:
/// Alt gives tenths (off where Alt is what makes the drag a scrub at all).
pub(crate) fn scrub(ui: &Ui, id: Id, response: &Response, value: Option<f64>, step: f64, fine_on_alt: bool) -> Option<FieldEdit> {
    value?;
    scrub_mixed(ui, id, response, value, step, fine_on_alt).map(|(e, _)| e)
}

/// [`scrub`] that also scrubs a field showing no single value ("Mixed"): from 0, the value then
/// being how far each layer moves from its own; `.1` is true for such a scrub (as it began).
fn scrub_mixed(ui: &Ui, id: Id, response: &Response, value: Option<f64>, step: f64, fine_on_alt: bool) -> Option<(FieldEdit, bool)> {
    // Where the scrub began and how far it has taken the value (the modifiers can change on
    // the way: each stretch counts at its own rate).
    let scrub_id = id.with("scrub");
    if response.dragged() || response.drag_stopped() {
        let began = response.drag_started();
        let (v0, mut amount, last_speed, last_rise, mixed): (f64, f64, &'static str, f64, bool) =
            ui.data(|d| d.get_temp(scrub_id)).filter(|_| !began).unwrap_or((value.unwrap_or(0.0), 0.0, "", 0.0, value.is_none()));
        // The pointer wrapped to the other side of the screen on the way (desktop): how far it
        // has been moved by the jumps that landed, and a jump asked for that hasn't yet.
        let wrap_id = id.with("scrub_wrap");
        let (mut offset, pending): (egui::Vec2, Option<Jump>) = ui.data(|d| d.get_temp(wrap_id)).filter(|_| !began).unwrap_or_default();
        let screens = screens(ui.ctx());
        let (dx, rise, shift, alt, pending, wrap, now) = ui.input(|i| {
            let p = &i.pointer;
            // The move of the hand this frame: a jump of the pointer to the other side is no move.
            let (delta, landed, still) = land(pending, p.hover_pos(), p.delta(), i.time);
            offset += landed;
            // As it begins: all the way from the press (a drag is one only after a few points).
            let moved = if began { p.hover_pos().zip(p.press_origin()).map_or(0.0, |(at, from)| at.x - from.x) } else { delta.x };
            // With the pointer stopped at the edge of the screen (or of a window that fills
            // it) the mouse's own motion goes on, where the platform reports it: the scrub
            // does too. Elsewhere the scrub just stops there.
            let raw = p.motion().map_or(egui::Vec2::ZERO, |m| m / i.pixels_per_point);
            let at_edge = moved == 0.0 && p.hover_pos().is_none_or(|at| at.x <= 1.0 || at.x >= i.content_rect().max.x - 1.0);
            let dx = if at_edge { raw.x } else { moved };
            // How far above where the scrub began the pointer is, as if it had never wrapped: the
            // speed (`scrub_speed`). Gone from the window this frame, the pointer's last position
            // still counts (a move and the leaving in one frame); None once egui has no position for it.
            let rise = p.hover_pos().or(p.interact_pos()).zip(p.press_origin()).map(|(at, from)| f64::from(from.y - (at.y - offset.y)));
            // On the desktop, a pointer at an edge of the screen it moves towards goes over to the
            // opposite edge, so the scrub goes on and the pointer stays in sight (the browser
            // can't move it).
            let dir = vec2(dx, if delta.y == 0.0 { raw.y } else { delta.y });
            let wrap = (!cfg!(target_arch = "wasm32") && still.is_none() && !began)
                .then(|| {
                    let (inner, at) = (i.viewport().inner_rect?, p.hover_pos()?);
                    wrap_target(screen_of(&screens, i.pixels_per_point, inner, at)?, at, dir).map(|to| (at, to))
                })
                .flatten();
            (f64::from(dx), rise, i.modifiers.shift, i.modifiers.alt && fine_on_alt, still, wrap, i.time)
        });
        let pending = match wrap {
            Some((from, to)) if response.dragged() => {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CursorPosition(to));
                Some(Jump { from, to, asked: now, gone: false })
            }
            _ => pending,
        };
        ui.data_mut(|d| d.insert_temp(wrap_id, (offset, pending)));
        // Gone from the window (egui says so, the button still down), the pointer keeps the speed
        // it had rather than falling back to the usual one.
        let rise = rise.unwrap_or(last_rise);
        let (speed, notice) = scrub_speed(rise);
        // The frame the button goes up moves nothing: the scrub ends where the last one left it.
        if response.dragged() {
            let frame = ui.ctx().cumulative_frame_nr();
            ui.data_mut(|d| d.insert_temp(scrubbing_id(), frame));
            amount += scrub_amount(dx, step, shift, alt) * speed;
            // A change of speed is said once (not the usual speed a scrub starts at).
            if notice != last_speed && !(last_speed.is_empty() && speed == 1.0) {
                ui.data_mut(|d| d.insert_temp(scrub_notice_id(), notice));
            }
            ui.data_mut(|d| d.insert_temp(scrub_id, (v0, amount, notice, rise, mixed)));
        }
        let quantum = if alt { step * 0.1 } else { step };
        return Some((FieldEdit::Scrub(scrubbed(v0, amount, quantum), response.drag_stopped()), mixed));
    }
    None
}

/// A number field's scrub: by its label, or by the field itself (`field`, while Alt makes the drag
/// a scrub there, so it is not the fine rate). With no single value ("Mixed") each layer moves by
/// the scrubbed amount from its own.
fn field_scrub(ui: &Ui, id: Id, lead: &Response, field: Option<&Response>, value: Option<f64>, step: f64) -> Option<Edit> {
    let (edit, mixed) = scrub_mixed(ui, id, lead, value, step, true).or_else(|| field.and_then(|f| scrub_mixed(ui, id, f, value, step, false)))?;
    Some(match edit {
        FieldEdit::Scrub(by, done) if mixed => Edit::EachScrub(by, done),
        e => Edit::All(e),
    })
}

pub(crate) fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-9 { format!("{}", r.round() as i64) } else { format!("{r}") }
}

/// [`fmt_num`] as language `code` writes it (a decimal comma in German or French). A number field
/// reads either separator back ([`parse`]), so editing it keeps the value.
pub(crate) fn fmt_num_in(v: f64, code: &str) -> String {
    crate::i18n::local_numbers_in(&fmt_num(v), code)
}

/// [`fmt_num_in`] the language the UI shows: how number fields show their values.
pub(crate) fn fmt_num_local(v: f64) -> String {
    fmt_num_in(v, crate::i18n::current_code())
}

/// Format `v` with a fixed number of fractional digits in the active UI locale.
pub(crate) fn fmt_num_fixed_local(v: f64, decimals: usize) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let scale = 10f64.powi(decimals as i32);
    let r = (v * scale).round() / scale;
    let r = if r == 0.0 { 0.0 } else { r };
    crate::i18n::local_numbers_in(&format!("{r:.decimals$}"), crate::i18n::current_code())
}

/// What a number field's variable button did.
pub enum BindEvent {
    /// Open the variable picker below this point.
    Open(egui::Pos2),
    /// Detach the bound variable.
    Detach,
}

/// A number field `width` wide. `value` None shows "Mixed". `suffix` (e.g. "%" or "°") is shown
/// after the number. Typing supports simple math (`10+5`, `*2`).
pub fn number_field(ui: &mut Ui, id: Id, lead: Lead, value: Option<f64>, suffix: &str, width: f32, step: f64) -> Option<FieldEdit> {
    number_field_mixed(ui, id, lead, value, suffix, width, step)?.settled()
}

/// [`number_field`] with its value right-aligned inside the box (for stacked numeric columns).
pub fn number_field_right(ui: &mut Ui, id: Id, lead: Lead, value: Option<f64>, suffix: &str, width: f32, step: f64) -> Option<FieldEdit> {
    number_field_impl(ui, id, lead, value, suffix, width, step, None, Empty::Text(tr("Mixed")), true, None).0?.settled()
}

/// [`number_field_right`] preserving `decimals` fractional digits in both idle and editing text.
#[allow(clippy::too_many_arguments)]
pub fn number_field_right_fixed(
    ui: &mut Ui,
    id: Id,
    lead: Lead,
    value: Option<f64>,
    suffix: &str,
    width: f32,
    step: f64,
    decimals: usize,
) -> Option<FieldEdit> {
    number_field_impl(ui, id, lead, value, suffix, width, step, None, Empty::Text(tr("Mixed")), true, Some(decimals)).0?.settled()
}

/// Ask number field `id` to open for typing on its next frame, its text selected (a tool that
/// opens with its field focused, such as Scale). An edit left over from when the field was last
/// shown (it went away with the keyboard on it) is dropped first, or the request would be ignored.
pub fn request_edit(ui: &Ui, id: Id) {
    ui.data_mut(|d| {
        d.remove::<String>(id.with("editing"));
        d.insert_temp(id.with("beginedit"), true);
    });
}

/// Ask the number field whose editor is `editor` (the widget with the keyboard while it is edited)
/// to open for typing this frame only: a field that had the keyboard before a presentation came to
/// the front. A field not drawn this frame (its panel hidden) ignores the request when it shows.
pub fn reopen_editor(ctx: &egui::Context, editor: Id) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(editor.with("reopen"), frame));
}

/// Whether number field `id` was asked to open this frame ([`request_edit`], [`reopen_editor`]).
/// Either request is spent by reading it.
fn edit_requested(ui: &Ui, id: Id) -> bool {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data_mut(|d| {
        let asked = d.remove_temp::<bool>(id.with("beginedit")).unwrap_or(false);
        asked || d.remove_temp::<u64>(id.with("te").with("reopen")) == Some(frame)
    })
}

/// Whether the edit of number field `id` began with a Cmd/Ctrl-click. A padding field edited
/// that way sets every side (Guide to auto layout, Keyboard shortcut guide).
pub fn edit_began_with_command(ui: &Ui, id: Id) -> bool {
    ui.data(|d| d.get_temp::<bool>(id.with("cmdstart"))).unwrap_or(false)
}

/// [`number_field`] over several layers: without a single value (`value` None, "Mixed") a relative
/// edit comes back as one for each layer ([`Edit::Each`]).
pub fn number_field_mixed(ui: &mut Ui, id: Id, lead: Lead, value: Option<f64>, suffix: &str, width: f32, step: f64) -> Option<Edit> {
    number_field_bindable(ui, id, lead, value, suffix, width, step, None, Empty::Text(tr("Mixed"))).0
}

/// [`number_field`] that shows `empty` (dim) for no value instead of "Mixed" (e.g. "Auto"): there
/// is no value to edit relative to, so `+4` is 4.
pub fn number_field_or(ui: &mut Ui, id: Id, value: Option<f64>, empty: &str, width: f32, step: f64) -> Option<FieldEdit> {
    number_field_impl(ui, id, Lead::None, value, "", width, step, None, Empty::Text(empty), false, None).0?.settled()
}

/// [`number_field`] that also hands back formula text containing `{` or `}` (such as
/// `{radius/control} + 4`) when it isn't a plain number or arithmetic expression.
pub fn number_field_or_formula(ui: &mut Ui, id: Id, lead: Lead, value: Option<f64>, width: f32, step: f64) -> Option<NumberOrFormula> {
    let (edit, _, formula) = number_field_impl(ui, id, lead, value, "", width, step, None, Empty::Text(tr("Mixed")), false, None);
    if let Some(f) = formula {
        return Some(NumberOrFormula::Formula(f));
    }
    edit?.settled().map(NumberOrFormula::Edit)
}

/// [`number_field`] that can bind a variable: `binding` None = not bindable, `Some(None)` = shows
/// a variable button on hover, `Some(Some(name))` = bound (shows the name; click to change, the
/// detach button unbinds). No value shows `empty` ("Mixed", "Auto"); [`Empty::Auto`] also takes
/// the word for Auto as 0.
pub fn number_field_bindable(
    ui: &mut Ui,
    id: Id,
    lead: Lead,
    value: Option<f64>,
    suffix: &str,
    width: f32,
    step: f64,
    binding: Option<Option<&str>>,
    empty: Empty<'_>,
) -> (Option<Edit>, Option<BindEvent>) {
    let (edit, bind, _) = number_field_impl(ui, id, lead, value, suffix, width, step, binding, empty, false, None);
    (edit, bind)
}

/// A save admitted for another document cannot make this reused field commit its cached draft.
/// Drop only this editor's transient state, before a natural focus-loss branch can read it.
fn cancel_retargeted_field_save(ui: &mut Ui, id: Id) {
    let editor = id.with("te");
    if !crate::shortcuts::take_field_save_cancellation(ui.ctx(), editor) {
        return;
    }
    let select_all = select_all_id(editor);
    ui.data_mut(|d| {
        d.remove::<String>(id);
        d.remove::<String>(id.with("editing"));
        d.remove::<String>(id.with("kept"));
        d.remove::<String>(id.with("buf"));
        d.remove::<bool>(id.with("selectall"));
        d.remove::<bool>(select_all);
        d.remove::<egui::text_edit::TextEditState>(editor);
    });
    ui.memory_mut(|m| m.surrender_focus(editor));
}

/// A snapshot of the active document and selection generation.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SelectionSnapshot {
    pub(crate) doc_uid: Option<u64>,
    pub(crate) selection: Vec<figcraft_doc::NodeId>,
    pub(crate) generation: u64,
}

pub(crate) fn update_selection_snapshot(ctx: &egui::Context, doc_uid: Option<u64>, selection: Vec<figcraft_doc::NodeId>) {
    let sel_id = egui::Id::unique("app_current_selection");
    let prev: Option<SelectionSnapshot> = ctx.data(|d| d.get_temp(sel_id));
    let generation = match prev {
        Some(ref p) if p.doc_uid == doc_uid && p.selection == selection => p.generation,
        Some(ref p) => p.generation.wrapping_add(1),
        None => 1,
    };
    ctx.data_mut(|d| {
        d.insert_temp(sel_id, SelectionSnapshot { doc_uid, selection, generation });
    });
}

/// Drop a field draft when the active selection, document, or layer value has changed since the edit began.
fn sync_field_owner(ui: &mut Ui, id: Id, current_val: Option<f64>, fixed_decimals: Option<usize>) -> (Option<String>, Option<SelectionSnapshot>) {
    let editing_id = id.with("editing");
    let owner_id = id.with("owner_sel");
    let owner_val_id = id.with("owner_val");
    let sel_id = egui::Id::unique("app_current_selection");
    let cur_snap: Option<SelectionSnapshot> = ui.data(|d| d.get_temp(sel_id));
    let owner_snap: Option<SelectionSnapshot> = ui.data(|d| d.get_temp(owner_id));
    let owner_val: Option<Option<f64>> = ui.data(|d| d.get_temp(owner_val_id));
    let mut editing: Option<String> = ui.data(|d| d.get_temp(editing_id));

    let selection_changed = editing.is_some()
        && match (&cur_snap, &owner_snap) {
            (Some(cur), Some(owner)) => cur != owner,
            _ => false,
        };

    // The frame after an arrow step, the field takes the value as the layer stored it: clamped to
    // its range (Up at 100%) or rounded to single precision (a fill's opacity), not as stepped (#3048).
    // Any other value is a change from elsewhere, and the check below ends the edit. The draft is
    // replaced by the stored value, so a change from elsewhere that a step could also explain is
    // shown, and committing the field leaves it as it is: the step was already applied, so nothing
    // is left pending until the field is typed in again (a Cmd/Ctrl-begun padding edit would
    // otherwise write the adopted side to every side).
    let kept_id = id.with("kept");
    let stepped_from: Option<Option<f64>> = ui.data_mut(|d| d.remove_temp(id.with("adopt")));
    if let Some(before) = stepped_from
        && let Some(Some(nv)) = owner_val
        && let Some(c) = current_val.filter(|&c| stored_from_step(before, nv, c, fixed_decimals))
        && !selection_changed
        && let Some(text) = editing.as_mut()
        && ui.data(|d| d.get_temp::<String>(kept_id)).as_deref() == Some(text.as_str())
    {
        let shown = fixed_decimals.map_or_else(|| fmt_num_local(c), |d| fmt_num_fixed_local(c, d));
        ui.data_mut(|d| {
            d.insert_temp(owner_val_id, current_val);
            d.remove::<bool>(id.with("edited"));
            if *text != shown {
                *text = shown.clone();
                d.insert_temp(editing_id, shown.clone());
                d.insert_temp(kept_id, shown);
                d.insert_temp(id.with("selectall"), true);
            }
        });
        return (editing, cur_snap);
    }

    let value_changed = editing.is_some() && owner_val.is_some_and(|was| was != current_val);

    if selection_changed || value_changed {
        ui.data_mut(|d| {
            d.remove::<String>(editing_id);
            d.remove::<String>(id.with("kept"));
            d.remove::<SelectionSnapshot>(owner_id);
            d.remove::<Option<f64>>(owner_val_id);
            d.remove::<bool>(id.with("selectall"));
            d.remove::<bool>(id.with("cmdstart"));
            d.remove::<bool>(id.with("edited"));
        });
        ui.memory_mut(|m| m.surrender_focus(id.with("te")));
        editing = None;
    }
    (editing, cur_snap)
}

/// Whether `stored` is what a layer can keep for a step from `before` to `stepped`: a value
/// between the two (a clamp toward the range) or `stepped` rounded to `fixed_decimals`, give or
/// take single precision's rounding.
fn stored_from_step(before: Option<f64>, stepped: f64, stored: f64, fixed_decimals: Option<usize>) -> bool {
    let rounded = fixed_decimals.map(|d| {
        let scale = 10_f64.powi(d.min(15) as i32);
        (stepped * scale).round() / scale
    });
    let mut lo = stepped;
    let mut hi = stepped;
    if let Some(b) = before {
        lo = lo.min(b);
        hi = hi.max(b);
    }
    if let Some(r) = rounded {
        lo = lo.min(r);
        hi = hi.max(r);
    }
    let slack = f64::from(f32::EPSILON) * lo.abs().max(hi.abs());
    (lo - slack..=hi + slack).contains(&stored)
}

/// Drop a text field draft when the active selection, document, or string value has changed since the edit began.
fn sync_text_field_owner(ui: &mut Ui, id: Id, current_val: &str) -> (Option<String>, Option<SelectionSnapshot>) {
    let editing_id = id.with("editing");
    let owner_id = id.with("owner_sel");
    let owner_text_id = id.with("owner_text");
    let sel_id = egui::Id::unique("app_current_selection");
    let cur_snap: Option<SelectionSnapshot> = ui.data(|d| d.get_temp(sel_id));
    let owner_snap: Option<SelectionSnapshot> = ui.data(|d| d.get_temp(owner_id));
    let owner_text: Option<String> = ui.data(|d| d.get_temp(owner_text_id));
    let mut editing: Option<String> = ui.data(|d| d.get_temp(editing_id));

    let selection_changed = editing.is_some()
        && match (&cur_snap, &owner_snap) {
            (Some(cur), Some(owner)) => cur != owner,
            _ => false,
        };

    let value_changed = editing.is_some() && owner_text.as_deref().is_some_and(|t| t != current_val);

    if selection_changed || value_changed {
        ui.data_mut(|d| {
            d.remove::<String>(editing_id);
            d.remove::<SelectionSnapshot>(owner_id);
            d.remove::<String>(owner_text_id);
        });
        ui.memory_mut(|m| m.surrender_focus(id.with("te")));
        editing = None;
    }
    (editing, cur_snap)
}

/// Discard an editor's active draft and surrender focus.
fn clear_field_editor(ui: &mut Ui, id: Id) {
    forget_field_draft(ui.ctx(), id);
    ui.memory_mut(|m| m.surrender_focus(id.with("te")));
}

/// Paint a lead label or icon for a number field.
fn paint_number_field_lead(ui: &mut Ui, lead: &Lead, lead_rect: Rect, rect: Rect, lead_w: f32, lead_resp: &egui::Response, t: &Tokens) {
    match lead {
        Lead::Text(s) => {
            // Whole points: egui rounds wrap width to GUI_ROUNDING, which wraps a fractional label column.
            let galley = crate::bidi::name_galley(ui.painter(), s, regular(11.0), t.text_secondary, (lead_w - 12.0).ceil());
            // A label cut short shows whole on hover.
            if galley.elided {
                lead_resp.clone().on_hover_text(*s);
            }
            ui.painter().galley(pos2(lead_rect.min.x + 8.0, rect.center().y - galley.size().y / 2.0), galley, t.text_secondary);
        }
        Lead::Icon(i, _) => {
            icons::paint(ui.painter(), Rect::from_center_size(lead_rect.center() + vec2(1.0, 0.0), vec2(14.0, 14.0)), *i, t.icon_secondary);
        }
        Lead::None | Lead::Named(_) => {}
    }
}

/// Paint an idle number field's formatted value, left- or right-aligned inside `edit_rect`.
#[allow(clippy::too_many_arguments)]
fn paint_number_field_value(
    ui: &Ui,
    rect: Rect,
    edit_rect: Rect,
    value: Option<f64>,
    suffix: &str,
    empty: &str,
    right_align: bool,
    fixed_decimals: Option<usize>,
    t: &Tokens,
) {
    let s = match value {
        Some(v) => {
            let num = match fixed_decimals {
                Some(d) => fmt_num_fixed_local(v, d),
                None => fmt_num_local(v),
            };
            format!("{num}{suffix}")
        }
        None => empty.to_string(),
    };
    let col = if value.is_some() { t.text } else { t.text_secondary };
    if right_align {
        let avail = (edit_rect.width() - 6.0).max(0.0);
        let galley = ui.painter().layout_no_wrap(s.clone(), regular(11.0), col);
        if galley.size().x <= avail {
            ui.painter().galley(pos2(rect.max.x - 6.0 - galley.size().x, rect.center().y - galley.size().y / 2.0), galley, col);
        } else {
            crate::bidi::paint_name(ui.painter(), pos2(edit_rect.min.x, rect.center().y), &s, regular(11.0), col, avail);
        }
    } else {
        // A value too long for its room ends in "…", so a cut number never reads as another.
        crate::bidi::paint_name(ui.painter(), pos2(edit_rect.min.x, rect.center().y), &s, regular(11.0), col, edit_rect.width());
    }
}

/// Implement the shared number field: label/icon lead, scrubbing, keyboard stepping and
/// typing, select-all when a click starts editing, bindable values and deferred-save
/// cancellation; returns an edit and/or bind event.
#[allow(clippy::too_many_arguments)]
fn number_field_impl(
    ui: &mut Ui,
    id: Id,
    lead: Lead,
    value: Option<f64>,
    suffix: &str,
    width: f32,
    step: f64,
    binding: Option<Option<&str>>,
    empty: Empty<'_>,
    right_align: bool,
    fixed_decimals: Option<usize>,
) -> (Option<Edit>, Option<BindEvent>, Option<String>) {
    cancel_retargeted_field_save(ui, id);
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    if let Some(Some(name)) = binding {
        return (None, bound_field(ui, id, lead, rect, name), None);
    }
    let mut out: Option<Edit> = None;
    let mut formula_out: Option<String> = None;
    let lead_w = match lead {
        Lead::None | Lead::Named(_) => 6.0,
        Lead::Text(s) => text_lead_width(ui, s, width),
        Lead::Icon(..) => 24.0,
    };
    let lead_rect = Rect::from_min_size(rect.min, vec2(lead_w, FIELD_H));
    let edit_rect = Rect::from_min_max(pos2(rect.min.x + lead_w, rect.min.y), rect.max);
    let editing_id = id.with("editing");
    let owner_id = id.with("owner_sel");
    let (mut editing, cur_snap) = sync_field_owner(ui, id, value, fixed_decimals);
    // Alt held over the field scrubs it too, as the label always does: "hover the input field
    // itself and hold down the modifier key" (Adjust alignment, rotation, position, and
    // dimensions). The field senses drags only while Alt is held, or while a scrub begun that way
    // goes on (Alt released or not), so a plain press or a touch swipe on it stays the scroll
    // area's; egui assigns a press by the frame before it, so Alt is held over the field before
    // the press, as a hand does. Alt as the drag begins is what makes it a scrub.
    let field_id = id.with("field");
    let alt_now = ui.input(|i| i.modifiers.alt);
    let scrubbing_id = id.with("altscrub");
    let scrubbing = ui.data(|d| d.get_temp::<bool>(scrubbing_id)).unwrap_or(false);
    let sense = if editing.is_none() && (alt_now || scrubbing) { Sense::click_and_drag() } else { field_sense(editing.is_some()) };
    let field_resp = ui.interact(edit_rect, field_id, sense);
    let alt_scrub = editing.is_none() && if field_resp.drag_started() { alt_now } else { scrubbing };
    ui.data_mut(|d| d.insert_temp(scrubbing_id, alt_scrub && field_resp.dragged() && !field_resp.drag_stopped()));
    a11y::number(&field_resp, lead.name(), value, suffix, empty.text());
    a11y::ring_around(ui, rect, &field_resp);
    // The label scrubs with the pointer; the keyboard stops at the value only.
    let lead_resp = ui.interact(lead_rect, id.with("lead"), Sense::CLICK | Sense::DRAG);
    let hovered = field_resp.hovered() || lead_resp.hovered() || editing.is_some();
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    if editing.is_some() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.focus), StrokeKind::Inside);
    } else if hovered {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), StrokeKind::Inside);
    }
    paint_number_field_lead(ui, &lead, lead_rect, rect, lead_w, &lead_resp, &t);
    if lead_resp.hovered() || lead_resp.dragged() || (alt_now && editing.is_none() && field_resp.hovered()) || (alt_scrub && field_resp.dragged()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if let Some(edit) = field_scrub(ui, id, &lead_resp, alt_scrub.then_some(&field_resp), value, step) {
        out = Some(edit);
    }
    let (key_step, key_big) = key_steps(ui.ctx(), suffix, step);
    // The keyboard is on the field (also in a window that isn't in front: keys reach one only
    // through the control channel then).
    let on_field = ui.memory(|m| m.has_focus(field_resp.id));
    let over = ui.rect_contains_pointer(rect);
    // What ArrowUp or ArrowDown pressed this frame steps by (Shift: the big step), or the scroll
    // wheel over the field when Preferences ask for it.
    let arrow_step = |ui: &Ui| {
        ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key: egui::Key::ArrowUp, pressed: true, modifiers, .. } => Some(if modifiers.shift { key_big } else { key_step }),
                egui::Event::Key { key: egui::Key::ArrowDown, pressed: true, modifiers, .. } => {
                    Some(-if modifiers.shift { key_big } else { key_step })
                }
                _ => None,
            })
        })
        .or_else(|| over.then(|| field_wheel::step(ui, id, key_step, key_big)).flatten())
    };
    // A relative edit of no single value goes to each layer's own.
    let set = |v: f64| Edit::All(FieldEdit::Set(v));
    // With the keyboard on the field (Tab) and nothing typed yet, the arrows step it as it is.
    if editing.is_none()
        && on_field
        && let Some(by) = arrow_step(ui)
    {
        out = Some(value.map_or(Edit::Each(Rel::Add(by)), |v| set(stepped(v, 1.0, by))));
    }
    // Typing on a field the keyboard reached (Tab) edits it: the editor takes the typed text.
    let typed_now = editing.is_none() && on_field && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_))));
    let requested = edit_requested(ui, id);
    let started = editing.is_none() && ((field_resp.clicked() && !alt_now) || typed_now || requested);
    // The text the field would commit to no effect: what it showed when the edit began, or the
    // value the arrows last stepped it to.
    let kept_id = id.with("kept");
    // Whether Cmd/Ctrl was held while the button was down on the field: a click's modifier is
    // read on its press, so letting go of the key before the release still counts.
    let cmd_press_id = id.with("cmdpress");
    let cmd_held_before = ui.data(|d| d.get_temp::<bool>(cmd_press_id)).unwrap_or(false);
    let (cmd_pressed, any_down) = ui.input(|i| (field_resp.is_pointer_button_down_on() && i.modifiers.command, i.pointer.any_down()));
    ui.data_mut(|d| d.insert_temp(cmd_press_id, cmd_pressed || (cmd_held_before && any_down)));
    let fmt_val = |v: f64| match fixed_decimals {
        Some(d) => fmt_num_fixed_local(v, d),
        None => fmt_num_local(v),
    };
    if started {
        editing = Some(if typed_now { String::new() } else { value.map(fmt_val).unwrap_or_default() });
        // Whether Cmd/Ctrl was held on the click that began the edit: a padding field then sets
        // every side ([`edit_began_with_command`]). The flag lives as long as the edit.
        let with_command = !typed_now && (cmd_pressed || cmd_held_before || ui.input(|i| i.modifiers.command));
        ui.data_mut(|d| {
            d.insert_temp(editing_id, editing.clone().unwrap_or_default());
            d.insert_temp(kept_id, value.map(fmt_val).unwrap_or_default());
            if let Some(ref s) = cur_snap {
                d.insert_temp(owner_id, s.clone());
            }
            d.insert_temp(id.with("owner_val"), value);
            d.insert_temp(id.with("selectall"), !typed_now);
            d.insert_temp(id.with("cmdstart"), with_command);
            d.remove::<bool>(id.with("edited"));
        });
        ui.memory_mut(|m| m.request_focus(id.with("te")));
    } else if editing.is_none() {
        // No edit under way: an arrow step on the focused field is its own side's.
        ui.data_mut(|d| d.remove::<bool>(id.with("cmdstart")));
    }
    match editing {
        Some(mut text) => {
            let edit_area = if right_align { Rect::from_min_max(edit_rect.min, pos2(edit_rect.max.x - 6.0, edit_rect.max.y)) } else { edit_rect };
            let te = egui::TextEdit::singleline(&mut text)
                .id(id.with("te"))
                .frame(egui::Frame::NONE)
                .font(regular(11.0))
                .desired_width((edit_rect.width() - 6.0).max(8.0))
                .align(if right_align { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER });
            // TextEdit already reserves the theme's 24 pt interaction height. Insetting its
            // top would move its baseline below the centered value painted while idle.
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_area));
            let r = child.add(te);
            if r.changed() {
                // Typing (the same value again included) is what lets a Cmd/Ctrl-begun edit commit
                // to every side; a field left as it was commits nothing.
                ui.data_mut(|d| d.insert_temp(id.with("edited"), true));
            }
            a11y::own_focus(&r);
            keep_focus(&r, started);
            crate::shortcuts::release_field_for_save(&r);
            if ui.data(|d| d.get_temp::<bool>(id.with("selectall"))).unwrap_or(false)
                && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id.with("te"))
            {
                let ccursor = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
                state.cursor.set_char_range(Some(ccursor));
                state.store(ui.ctx(), id.with("te"));
                ui.data_mut(|d| d.remove::<bool>(id.with("selectall")));
            }
            // The Enter that started the edit (from the keyboard) doesn't end it.
            let enter = !started && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if ui.memory(|m| m.has_focus(r.id))
                && let Some(by) = arrow_step(ui)
            {
                // From what is typed (arithmetic too); no single value: each layer's own steps.
                match typed_number(&text, value, suffix, empty) {
                    Some(Edit::All(FieldEdit::Set(v))) => {
                        let nv = stepped(v, 1.0, by);
                        text = fmt_val(nv);
                        // The stepped value stays selected: typing replaces it.
                        ui.data_mut(|d| {
                            d.insert_temp(kept_id, text.clone());
                            d.insert_temp(id.with("owner_val"), Some(nv));
                            d.insert_temp(id.with("adopt"), value);
                            d.insert_temp(id.with("selectall"), true);
                            d.insert_temp(id.with("edited"), true);
                        });
                        out = Some(set(nv));
                    }
                    _ if value.is_none() => out = Some(Edit::Each(Rel::Add(by))),
                    _ => {}
                }
            }
            if esc {
                // Back to what it was: nothing is committed. The Escape ends this edit only.
                a11y::spend_escape(ui);
                clear_field_editor(ui, id);
            } else if r.lost_focus() || enter {
                let (e, f) = finish_number_or_formula(ui, id, &text, value, suffix, empty);
                if let Some(e) = e {
                    out = Some(e);
                }
                if let Some(f) = f {
                    formula_out = Some(f);
                }
            } else if !r.ctx.memory(|m| m.has_focus(r.id)) && !started {
                clear_field_editor(ui, id);
            } else {
                ui.data_mut(|d| d.insert_temp(editing_id, text));
            }
        }
        None => {
            paint_number_field_value(ui, rect, edit_rect, value, suffix, empty.text(), right_align, fixed_decimals, &t);
        }
    }
    // The variable button shows while the pointer is over a bindable field.
    let mut bind = None;
    if binding.is_some() && ui.data(|d| d.get_temp::<String>(editing_id)).is_none() {
        let br = Rect::from_center_size(pos2(rect.max.x - 11.0, rect.center().y), vec2(18.0, 18.0));
        let bresp = ui.interact(br, id.with("bind"), Sense::click());
        if bresp.has_focus() || rect.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(egui::Pos2::new(f32::NAN, f32::NAN))) {
            if bresp.hovered() {
                ui.painter().rect_filled(br, CornerRadius::same(4), t.hover);
            }
            icons::paint(ui.painter(), br.shrink(3.0), Icon::Variable, t.icon_secondary);
        }
        let bresp = bresp.tip(tr("Apply variable"));
        if bresp.clicked() {
            bind = Some(BindEvent::Open(rect.left_bottom()));
        }
    }
    (out, bind, formula_out)
}

/// The width a text label takes at the start of a field `field_w` wide: the label as drawn plus
/// its padding, leaving the value room for a few characters (a longer label ends in an ellipsis).
pub(crate) fn text_lead_width(ui: &Ui, label: &str, field_w: f32) -> f32 {
    let text = ui.painter().layout_no_wrap(label.to_string(), regular(11.0), Color32::PLACEHOLDER).size().x;
    (12.0 + text).min(field_w - 32.0).max(24.0)
}

/// A field bound to a variable: the lead, then the variable's name in a chip; the chip opens the
/// picker and the detach button unbinds.
/// A field showing the variable `name` bound to it in `rect`: click to change, detach to unbind.
pub fn bound_field(ui: &mut Ui, id: Id, lead: Lead, rect: Rect, name: &str) -> Option<BindEvent> {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(rect, id.with("bound"), Sense::click());
    a11y::combo(&resp, lead.name(), name, false);
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    if resp.hovered() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), StrokeKind::Inside);
    }
    let lead_w = match lead {
        Lead::None | Lead::Named(_) => 4.0,
        Lead::Text(s) => {
            let w = text_lead_width(ui, s, rect.width());
            crate::bidi::paint_name(ui.painter(), pos2(rect.min.x + 8.0, rect.center().y), s, regular(11.0), t.text_secondary, w - 12.0);
            w
        }
        Lead::Icon(i, _) => {
            icons::paint(ui.painter(), Rect::from_center_size(pos2(rect.min.x + 13.0, rect.center().y), vec2(14.0, 14.0)), i, t.icon_secondary);
            24.0
        }
    };
    let dr = Rect::from_center_size(pos2(rect.max.x - 11.0, rect.center().y), vec2(18.0, 18.0));
    let chip = Rect::from_min_max(pos2(rect.min.x + lead_w - 2.0, rect.min.y + 3.0), pos2(dr.min.x - 2.0, rect.max.y - 3.0));
    ui.painter().rect_filled(chip, CornerRadius::same(4), t.hover);
    ui.painter().rect_stroke(chip, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
    // Grouped names ("size/card") show their last part; the tooltip has the full name.
    let short = name.rsplit('/').next().unwrap_or(name);
    let galley = ui.painter().layout_no_wrap(short.to_string(), regular(11.0), t.text);
    ui.painter().with_clip_rect(chip.shrink2(vec2(5.0, 0.0))).galley(pos2(chip.min.x + 5.0, chip.center().y - galley.size().y / 2.0), galley, t.text);
    let dresp = ui.interact(dr, id.with("detach"), Sense::click()).tip(tr("Detach variable"));
    if resp.hovered() || dresp.hovered() || dresp.has_focus() {
        if dresp.hovered() {
            ui.painter().rect_filled(dr, CornerRadius::same(4), t.hover);
        }
        icons::paint(ui.painter(), dr.shrink(3.0), Icon::Detach, t.icon_secondary);
    }
    if dresp.clicked() {
        return Some(BindEvent::Detach);
    }
    let resp = resp.on_hover_text(name);
    resp.clicked().then(|| BindEvent::Open(rect.left_bottom()))
}

/// A text field that commits on Enter / focus loss. Returns the new text when committed.
pub fn text_field(ui: &mut Ui, id: Id, value: &str, width: f32, placeholder: &str) -> Option<String> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    text_field_in(ui, id, value, rect, placeholder, placeholder, false)
}

/// [`text_field`] without a placeholder, named `name` for screen readers (its label is beside it).
pub fn text_field_named(ui: &mut Ui, id: Id, value: &str, width: f32, name: &str) -> Option<String> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    text_field_in(ui, id, value, rect, "", name, false)
}

/// [`text_field_named`] for a secret (a server key): it shows dots, typing included, and screen
/// readers hear dots too.
pub fn secret_field_named(ui: &mut Ui, id: Id, value: &str, width: f32, name: &str) -> Option<String> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    text_field_in(ui, id, value, rect, "", name, true)
}

/// A multi-line text field across the panel (descriptions, notes) that commits when it loses
/// focus: returns the new text then, when it changed. The draft lives only while it has focus.
pub fn multiline_field(ui: &mut Ui, id: Id, value: &str, hint: &str, rows: usize) -> Option<String> {
    multiline_in(ui, id, value, hint, rows, regular(11.0))
}

/// [`multiline_field`] for code, in a monospace font.
pub fn code_field(ui: &mut Ui, id: Id, value: &str, hint: &str, rows: usize) -> Option<String> {
    multiline_in(ui, id, value, hint, rows, egui::FontId::monospace(11.0))
}

/// What multiline field `id` holds while it has focus (its text not yet committed).
pub fn multiline_draft(ui: &Ui, id: Id) -> Option<String> {
    ui.memory(|m| m.has_focus(id.with("te"))).then(|| ui.data(|d| d.get_temp(id.with("editing")))).flatten()
}

fn typed_number(text: &str, value: Option<f64>, suffix: &str, empty: Empty<'_>) -> Option<Edit> {
    let set = |v: f64| Edit::All(FieldEdit::Set(v));
    if matches!(empty, Empty::Auto) && (text.trim() == empty.text() || text.trim().eq_ignore_ascii_case("auto")) {
        return Some(set(0.0));
    }
    match (parse(text, suffix == "%")?, value) {
        (Typed::Value(v), _) => Some(set(v)),
        (Typed::Rel(r), Some(cur)) => r.apply(cur).map(set),
        (Typed::Rel(r), None) => Some(Edit::Each(r)),
    }
}

/// The value currently typed into a unitless field, for a live preview before the edit settles.
pub(crate) fn number_draft(ui: &Ui, id: Id, value: f64) -> Option<f64> {
    let text = multiline_draft(ui, id)?;
    if ui.data(|d| d.get_temp::<String>(id.with("kept"))).as_ref() == Some(&text) {
        return None;
    }
    match typed_number(&text, Some(value), "", Empty::Text(""))? {
        Edit::All(FieldEdit::Set(v)) => Some(v),
        _ => None,
    }
}

fn finish_number_edit(ui: &mut Ui, id: Id, text: &str, value: Option<f64>, suffix: &str, empty: Empty<'_>) -> Option<Edit> {
    finish_number_or_formula(ui, id, text, value, suffix, empty).0
}

fn finish_number_or_formula(ui: &mut Ui, id: Id, text: &str, value: Option<f64>, suffix: &str, empty: Empty<'_>) -> (Option<Edit>, Option<String>) {
    // An unchanged (possibly rounded) display is never written back. A Cmd/Ctrl-begun edit
    // retyped as it was still applies the value to the other sides of a padding field.
    let changed = ui.data(|d| {
        text != d.get_temp::<String>(id.with("kept")).unwrap_or_default()
            || (d.get_temp::<bool>(id.with("cmdstart")) == Some(true) && d.get_temp::<bool>(id.with("edited")) == Some(true))
    });
    clear_field_editor(ui, id);
    if !changed {
        return (None, None);
    }
    match typed_number(text, value, suffix, empty) {
        Some(e) => (Some(e), None),
        None if text.contains('{') || text.contains('}') => (None, Some(text.trim().to_string())),
        None => (None, None),
    }
}

/// Take and clear a pending number-field draft if its document/selection and value owner still
/// match and it differs from the field's `"kept"` display text, parsing it with the shared numeric
/// parser (supporting relative edits, decimal commas, and arithmetic). Returns `None` when no
/// draft exists, when the owner no longer matches, when the text was untouched, or when it cannot
/// be parsed.
pub(crate) fn take_number_draft(ctx: &egui::Context, id: Id, current: f64, suffix: &str) -> Option<f64> {
    let text = ctx.data(|d| d.get_temp::<String>(id.with("editing")))?;
    let kept = ctx.data(|d| d.get_temp::<String>(id.with("kept"))).unwrap_or_default();
    let cur_snap: Option<SelectionSnapshot> = ctx.data(|d| d.get_temp(egui::Id::unique("app_current_selection")));
    let owner_snap: Option<SelectionSnapshot> = ctx.data(|d| d.get_temp(id.with("owner_sel")));
    let owner_val: Option<Option<f64>> = ctx.data(|d| d.get_temp(id.with("owner_val")));
    forget_field_draft(ctx, id);
    let selection_changed = matches!((&cur_snap, &owner_snap), (Some(cur), Some(owner)) if cur != owner);
    let value_changed = owner_val.is_some_and(|was| was != Some(current));
    if selection_changed || value_changed {
        ctx.memory_mut(|m| m.surrender_focus(id.with("te")));
        return None;
    }
    if text == kept {
        return None;
    }
    match typed_number(&text, Some(current), suffix, Empty::Text(""))? {
        Edit::All(FieldEdit::Set(v)) => Some(v),
        _ => None,
    }
}

/// Take and clear a pending text-field draft if its document/selection and string owner still
/// match `current` and the text changed. Returns `None` when no draft exists, when the owner no
/// longer matches, or when the draft is unchanged.
pub(crate) fn take_text_draft(ctx: &egui::Context, id: Id, current: &str) -> Option<String> {
    let text = ctx.data(|d| d.get_temp::<String>(id.with("editing")))?;
    let cur_snap: Option<SelectionSnapshot> = ctx.data(|d| d.get_temp(egui::Id::unique("app_current_selection")));
    let owner_snap: Option<SelectionSnapshot> = ctx.data(|d| d.get_temp(id.with("owner_sel")));
    let owner_text: Option<String> = ctx.data(|d| d.get_temp(id.with("owner_text")));
    forget_field_draft(ctx, id);
    let selection_changed = matches!((&cur_snap, &owner_snap), (Some(cur), Some(owner)) if cur != owner);
    let value_changed = owner_text.as_deref().is_some_and(|t| t != current);
    if selection_changed || value_changed {
        ctx.memory_mut(|m| m.surrender_focus(id.with("te")));
        return None;
    }
    if text == current {
        return None;
    }
    Some(text)
}

/// Commit the focused number field when a press lands outside it, before the click's handler can
/// remove it from this frame's layout (another layer, page, file or tab).
pub(crate) fn commit_number_draft(ui: &mut Ui, id: Id, value: impl FnOnce() -> Option<f64>, suffix: &str) -> Option<Edit> {
    let editor = ui.ctx().read_response(id.with("te"))?;
    // From the events: a press released in the same frame leaves no press origin. What is typed
    // before it in this frame is the field's too, though the field won't draw to take it.
    let (press, before) = ui.input(|i| {
        let at = i.events.iter().position(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. }))?;
        let egui::Event::PointerButton { pos, .. } = i.events[at] else { return None };
        Some((pos, i.events[..at].to_vec()))
    })?;
    if (!editor.has_focus() && !editor.lost_focus()) || editor.rect.contains(press) {
        return None;
    }
    let value = value();
    let text = sync_field_owner(ui, id, value, None).0?;
    let cursor = egui::TextEdit::load_state(ui.ctx(), id.with("te")).and_then(|s| s.cursor.char_range());
    let ctx = ui.ctx().clone();
    let replayed = replay_typing(text, cursor.map(|r| (r.secondary.index.into(), r.primary.index.into())), &before, |t| ctx.copy_text(t));
    let Some(text) = replayed else {
        // Escape before the press drops the edit, as in the field.
        clear_field_editor(ui, id);
        return None;
    };
    finish_number_edit(ui, id, &text, value, suffix, Empty::Text(tr("Mixed")))
}

/// Apply the typing in `events` to a one-line field's `text` with its selection `(anchor, caret)`
/// (in characters; None: the caret at the end): text, paste, cut and copy (their text goes to
/// `copy`), Backspace and Delete (by word and to the line's end too), Left, Right, Home, End and
/// Select all. None: Escape cancelled the edit.
// shortcut: word-wise moves go by character, and Up/Down steps are not replayed; replay those if a field's click-away needs them.
pub(crate) fn replay_typing(text: String, cursor: Option<(usize, usize)>, events: &[egui::Event], mut copy: impl FnMut(String)) -> Option<String> {
    let mut chars: Vec<char> = text.chars().collect();
    let (mut anchor, mut caret) = cursor.unwrap_or((chars.len(), chars.len()));
    (anchor, caret) = (anchor.min(chars.len()), caret.min(chars.len()));
    for e in events {
        let (lo, hi) = (anchor.min(caret), anchor.max(caret));
        // Typing replaces the selection; the caret follows what it put in.
        let put = |chars: &mut Vec<char>, by: &str| {
            chars.splice(lo..hi, by.chars());
            lo + by.chars().count()
        };
        match e {
            egui::Event::Text(t) | egui::Event::Paste(t) => caret = put(&mut chars, t),
            egui::Event::Cut | egui::Event::Copy => {
                if lo < hi {
                    copy(chars[lo..hi].iter().collect());
                }
                if matches!(e, egui::Event::Copy) {
                    continue;
                }
                caret = put(&mut chars, "");
            }
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let len = chars.len();
                let to = match key {
                    egui::Key::Escape => return None,
                    // As the editor deletes: Cmd to the line's start or end, Alt or Ctrl a word.
                    egui::Key::Backspace if modifiers.mac_cmd => {
                        chars.drain(..hi);
                        0
                    }
                    egui::Key::Delete if modifiers.mac_cmd => {
                        chars.truncate(lo);
                        lo
                    }
                    egui::Key::Backspace | egui::Key::Delete if lo == hi => {
                        use egui::TextBuffer as _;
                        let mut s: String = chars.iter().collect();
                        let at = egui::text::CCursor::new(lo);
                        let to = match (key, modifiers.alt || modifiers.ctrl) {
                            (egui::Key::Backspace, true) => s.delete_previous_word(at),
                            (egui::Key::Backspace, false) => s.delete_previous_char(at),
                            (_, true) => s.delete_next_word(at),
                            (_, false) => s.delete_next_char(at),
                        };
                        chars = s.chars().collect();
                        to.index.into()
                    }
                    egui::Key::Backspace | egui::Key::Delete => put(&mut chars, ""),
                    egui::Key::A if modifiers.command => {
                        (anchor, caret) = (0, len);
                        continue;
                    }
                    egui::Key::ArrowLeft if lo != hi && !modifiers.shift => lo,
                    egui::Key::ArrowRight if lo != hi && !modifiers.shift => hi,
                    egui::Key::ArrowLeft => caret.saturating_sub(1),
                    egui::Key::ArrowRight => (caret + 1).min(len),
                    egui::Key::Home => 0,
                    egui::Key::End => len,
                    _ => continue,
                };
                let moving = matches!(key, egui::Key::ArrowLeft | egui::Key::ArrowRight | egui::Key::Home | egui::Key::End);
                caret = to;
                if !(moving && modifiers.shift) {
                    anchor = to;
                }
                continue;
            }
            _ => continue,
        }
        anchor = caret;
    }
    Some(chars.into_iter().collect())
}

/// Drop what text, number or multiline field `id` holds unsaved: a focus lost after this commits
/// nothing, and with focus kept it starts again from its value.
pub fn forget_field_draft(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove::<String>(id.with("editing"));
        d.remove::<String>(id.with("kept"));
        d.remove::<SelectionSnapshot>(id.with("owner_sel"));
        d.remove::<Option<f64>>(id.with("owner_val"));
        d.remove::<Option<f64>>(id.with("adopt"));
        d.remove::<String>(id.with("owner_text"));
        d.remove::<bool>(id.with("selectall"));
        d.remove::<bool>(id.with("edited"));
    });
}

fn multiline_in(ui: &mut Ui, id: Id, value: &str, hint: &str, rows: usize, font: egui::FontId) -> Option<String> {
    cancel_retargeted_field_save(ui, id);
    let t = Tokens::get(ui.ctx());
    let te = id.with("te");
    let focused = ui.memory(|m| m.has_focus(te));
    // A draft is dropped when the selection or the value it was typed over changes (another
    // layer's field). It is kept only while the field has focus: one the field held last frame
    // lost the focus before the field was drawn (Tab, a click on the canvas), and still commits;
    // one from a field that was hidden meanwhile was never seen leaving, and is dropped.
    let (draft, snap) = sync_text_field_owner(ui, id, value);
    let frame = ui.ctx().cumulative_frame_nr();
    let held = ui.data(|d| d.get_temp::<u64>(id.with("held"))).is_some_and(|f| f + 1 == frame);
    let left = !focused && held && draft.is_some();
    let mut text = if focused || left { draft.clone().unwrap_or_else(|| value.to_string()) } else { value.to_string() };
    let mut done = left;
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let w = ui.available_width() - PAD;
        let r = egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(5)).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut text)
                    .id(te)
                    .frame(egui::Frame::NONE)
                    .font(font)
                    .hint_text(hint)
                    .desired_rows(rows)
                    .desired_width(w - 12.0),
            )
        });
        crate::shortcuts::release_field_for_save(&r.inner);
        done |= r.inner.lost_focus();
    });
    if done {
        clear_field_editor(ui, id);
        return (text != value).then_some(text);
    }
    if ui.memory(|m| m.has_focus(te)) {
        ui.data_mut(|d| {
            if draft.is_none() {
                if let Some(s) = snap {
                    d.insert_temp(id.with("owner_sel"), s);
                }
                d.insert_temp(id.with("owner_text"), value.to_string());
            }
            d.insert_temp(id.with("editing"), text);
            d.insert_temp(id.with("held"), frame);
        });
    } else {
        clear_field_editor(ui, id);
    }
    None
}

/// An editable field with a menu of `options` behind the chevron at its right (export sizes…).
/// Returns the typed text (on Enter / focus loss) or the option picked.
pub fn combo_field(ui: &mut Ui, id: Id, value: &str, width: f32, options: &[String]) -> Option<String> {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    let mut out = text_field_in(ui, id, value, rect, "", "", false);
    // The chevron sits on top of the field's right end.
    let chev = Rect::from_min_max(pos2(rect.max.x - 18.0, rect.min.y), rect.max);
    let resp = ui.interact(chev, id.with("menu"), Sense::click());
    a11y::combo(&resp, tr("Presets"), value, a11y::menu_open(&resp));
    if resp.hovered() {
        ui.painter().rect_filled(chev.shrink(2.0), CornerRadius::same(4), t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(chev.center(), vec2(12.0, 12.0)), Icon::Chevron, t.icon_secondary);
    crate::right::menu_popup(&resp).show(|ui| {
        for o in options {
            if crate::right::menu_item(ui, o, "") {
                out = Some(o.clone());
                ui.close();
            }
        }
    });
    out
}

/// An editable text field for a variable formula (such as `{radius/control} + 4`), showing an
/// optional dim `badge` (`= 12`) at its right while idle. `value` is `(shown, edit_value)`: while
/// idle the field paints `shown`, while editing it starts from `edit_value` so rounded display
/// literals and disambiguated variable tokens keep their exact values across edits. Starts editing
/// on click, Enter/Space or direct typing while focused; Escape cancels and restores focus to the
/// field; Enter or focus loss returns the committed text.
pub fn formula_field(
    ui: &mut Ui,
    id: Id,
    (shown, edit_value): (&str, &str),
    badge: Option<&str>,
    width: f32,
    name: &str,
    tooltip: &str,
) -> Option<String> {
    cancel_retargeted_field_save(ui, id);
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    let editing_id = id.with("editing");
    let owner_id = id.with("owner_sel");
    let (mut editing, cur_snap) = sync_text_field_owner(ui, id, edit_value);
    let resp = ui.interact(rect, id.with("click"), field_sense(editing.is_some()));
    let a11y_value = match badge {
        Some(b) => format!("{shown} {b}"),
        None => shown.to_string(),
    };
    a11y::text(&resp, name, &a11y_value);
    a11y::ring_around(ui, rect, &resp);
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    if editing.is_some() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.focus), StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), StrokeKind::Inside);
    }
    let on_field = ui.memory(|m| m.has_focus(resp.id));
    let typed_now = editing.is_none() && on_field && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_))));
    let started = editing.is_none() && (resp.clicked() || typed_now);
    if started {
        editing = Some(if typed_now { String::new() } else { edit_value.to_string() });
        ui.data_mut(|d| {
            d.insert_temp(editing_id, editing.clone().unwrap_or_default());
            if let Some(ref s) = cur_snap {
                d.insert_temp(owner_id, s.clone());
            }
            d.insert_temp(id.with("owner_text"), edit_value.to_string());
        });
        ui.memory_mut(|m| m.request_focus(id.with("te")));
        if !typed_now {
            select_all_next(ui, id.with("te"), edit_value);
        }
    }
    let mut out = None;
    match editing {
        Some(mut text) => {
            let r = field_editor(ui, rect, id.with("te"), &mut text, "", false);
            a11y::text(&r, name, &text);
            a11y::own_focus(&r);
            keep_focus(&r, started);
            crate::shortcuts::release_field_for_save(&r);
            let enter = !started && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if esc {
                a11y::spend_escape(ui);
                clear_field_editor(ui, id);
                ui.memory_mut(|m| m.request_focus(resp.id));
            } else if r.lost_focus() || enter {
                out = Some(text);
                clear_field_editor(ui, id);
            } else if !r.ctx.memory(|m| m.has_focus(r.id)) && !started {
                clear_field_editor(ui, id);
            } else {
                ui.data_mut(|d| d.insert_temp(editing_id, text));
            }
        }
        None => {
            let mut right_pad = 8.0;
            if let Some(b) = badge {
                let bw = ui.painter().layout_no_wrap(b.to_string(), regular(11.0), t.text_secondary).size().x;
                if rect.width() - bw >= 64.0 {
                    ui.painter().text(pos2(rect.max.x - 8.0, rect.center().y), Align2::RIGHT_CENTER, b, regular(11.0), t.text_secondary);
                    right_pad = bw + 14.0;
                }
            }
            let avail = (rect.width() - 8.0 - right_pad).max(0.0);
            let fitted = elide(ui, shown, avail);
            let clip = Rect::from_min_max(pos2(rect.min.x + 8.0, rect.min.y), pos2((rect.max.x - right_pad).max(rect.min.x + 8.0), rect.max.y));
            ui.painter().with_clip_rect(clip).text(pos2(rect.min.x + 8.0, rect.center().y), Align2::LEFT_CENTER, &fitted, regular(11.0), t.text);
            if !tooltip.is_empty() {
                resp.on_hover_text(tooltip);
            }
        }
    }
    out
}

/// [`text_field`] drawn into `rect`; `name` names it for screen readers.
fn text_field_in(ui: &mut Ui, id: Id, value: &str, rect: Rect, placeholder: &str, name: &str, secret: bool) -> Option<String> {
    cancel_retargeted_field_save(ui, id);
    let t = Tokens::get(ui.ctx());
    let editing_id = id.with("editing");
    let owner_id = id.with("owner_sel");
    let (mut editing, cur_snap) = sync_text_field_owner(ui, id, value);
    let resp = ui.interact(rect, id.with("click"), field_sense(editing.is_some()));
    let shown = if secret { std::borrow::Cow::Owned("•".repeat(value.chars().count())) } else { std::borrow::Cow::Borrowed(value) };
    a11y::text(&resp, name, &shown);
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    if editing.is_some() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.focus), StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), StrokeKind::Inside);
    }
    let started = editing.is_none() && resp.clicked();
    if started {
        editing = Some(value.to_string());
        if let Some(ref s) = cur_snap {
            ui.data_mut(|d| {
                d.insert_temp(owner_id, s.clone());
                d.insert_temp(id.with("owner_text"), value.to_string());
            });
        }
        ui.memory_mut(|m| m.request_focus(id.with("te")));
        select_all_next(ui, id.with("te"), value);
    }
    let mut out = None;
    match editing {
        Some(mut text) => {
            let r = field_editor(ui, rect, id.with("te"), &mut text, "", secret);
            a11y::own_focus(&r);
            keep_focus(&r, started);
            crate::shortcuts::release_field_for_save(&r);
            let enter = !started && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if esc {
                // The Escape ends this edit only (not the popover the field sits in).
                a11y::spend_escape(ui);
                clear_field_editor(ui, id);
            } else if r.lost_focus() || enter {
                out = Some(text);
                clear_field_editor(ui, id);
            } else if !r.ctx.memory(|m| m.has_focus(r.id)) && !started {
                clear_field_editor(ui, id);
            } else {
                ui.data_mut(|d| d.insert_temp(editing_id, text));
            }
        }
        None => {
            let (s, col) = if value.is_empty() { (placeholder, t.text_tertiary) } else { (&*shown, t.text) };
            // Long text ends in an ellipsis inside the field; hovering shows the whole value (not
            // of a secret one: that is a key).
            let fitted = elide(ui, s, rect.width() - 16.0);
            let painter = ui.painter().with_clip_rect(rect.shrink2(vec2(8.0, 0.0)));
            painter.text(pos2(rect.min.x + 8.0, rect.center().y), Align2::LEFT_CENTER, &fitted, regular(11.0), col);
            if fitted != s && !secret && !value.is_empty() {
                resp.on_hover_text(value);
            }
        }
    }
    out
}

/// The editor inside a field's `rect`: one line of text in the field's font, without a frame of
/// its own (the field draws it), showing `hint` while empty; `password` shows dots. Its text sits
/// in the middle of `rect`, so give it the field's whole height: the theme's least height for an
/// editor is more than a line of text, and in a box of one line's height the text hangs below the
/// middle (#1703).
pub(crate) fn field_editor(ui: &mut Ui, rect: Rect, id: Id, text: &mut String, hint: &str, password: bool) -> Response {
    field_editor_aligned(ui, rect, id, text, hint, password, Align2::LEFT_CENTER)
}

/// [`field_editor`] with its text (and hint) at `align`.
fn field_editor_aligned(ui: &mut Ui, rect: Rect, id: Id, text: &mut String, hint: &str, password: bool, align: Align2) -> Response {
    let t = Tokens::get(ui.ctx());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 0.0))));
    let r = child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .frame(egui::Frame::NONE)
            .password(password)
            .align(align)
            .font(regular(11.0))
            .hint_text(egui::RichText::new(hint).font(regular(11.0)).color(t.text_tertiary))
            .desired_width(rect.width() - 16.0)
            .min_size(vec2(0.0, rect.height())),
    );
    select_all_on_focus(ui, &r, text);
    r
}

/// A search field's look in `field`: its background, a magnifier and the editor after it; the
/// accent outline while it has the keyboard. Mirrored (right to left), the magnifier is at the
/// field's right end and the text reads from there.
pub(crate) fn search_box(ui: &mut Ui, field: Rect, id: Id, text: &mut String, hint: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let rtl = rtl(ui);
    ui.painter().rect_filled(field, CornerRadius::same(5), t.field);
    let glass = Rect::from_center_size(pos2(flip_x(rtl, field, field.min.x + 12.0), field.center().y), vec2(12.0, 12.0));
    icons::paint(ui.painter(), glass, Icon::Search, t.icon_secondary);
    let editor = flip_rect(rtl, field, Rect::from_min_max(pos2(field.min.x + 16.0, field.min.y), field.max));
    let align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    let r = field_editor_aligned(ui, editor, id, text, hint, false, align);
    if r.has_focus() {
        ui.painter().rect_stroke(field, CornerRadius::same(5), Stroke::new(1.0, t.focus), egui::StrokeKind::Inside);
    }
    r
}

/// A text field that is typed into in place: `text` changes as it is typed (the caller decides
/// what Enter does). As tall as a button and drawn like [`text_field`], so the two line up in a
/// row. Returns the editor's response (name it for screen readers with `a11y::text`).
pub fn text_input(ui: &mut Ui, id: Id, text: &mut String, width: f32, hint: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    let r = field_editor(ui, rect, id, text, hint, false);
    if r.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.focus), StrokeKind::Inside);
    } else if ui.rect_contains_pointer(rect) {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), StrokeKind::Inside);
    }
    r
}

/// What a field that opens an editor on a click senses itself. While the editor is open, the
/// editor is the field's one Tab stop.
pub(crate) fn field_sense(editing: bool) -> Sense {
    if editing { Sense::CLICK } else { Sense::click() }
}

/// Focus for a field's editor that appears on the click that starts editing: egui takes focus
/// away from a widget a click lands outside of, and a widget that is new this frame isn't under
/// the pointer yet, so the focus is asked for again once it exists.
fn keep_focus(r: &Response, started: bool) {
    if started && !r.has_focus() {
        r.request_focus();
    }
}

/// Selects all of a one-line editor's `text` when it gains the keyboard (a click, Tab or a focus
/// request), so what is typed replaces the value, as in Figma's fields. Call it after adding the
/// editor (`r` is its response). egui puts the caret where the press landed, so the selection is
/// laid again until the button is released; a drag from the press selects what it covers instead.
pub fn select_all_on_focus(ui: &Ui, r: &Response, text: &str) {
    let pending = select_all_id(r.id);
    if r.gained_focus() {
        ui.data_mut(|d| d.insert_temp(pending, true));
    }
    if !ui.data(|d| d.get_temp::<bool>(pending)).unwrap_or(false) {
        return;
    }
    // Not focused yet (the click that starts an edit can land before the editor exists): wait.
    if !r.has_focus() {
        return;
    }
    let (down, dragged) = ui.input(|i| (i.pointer.any_down(), i.pointer.total_drag_delta().is_some_and(|d| d.length() > 6.0)));
    if down && dragged {
        ui.data_mut(|d| d.remove::<bool>(pending));
        return;
    }
    // A key typed in the frame the edit started already replaced the selection laid beforehand.
    if r.changed() {
        ui.data_mut(|d| d.remove::<bool>(pending));
        return;
    }
    select_all(ui, r.id, text);
    ui.ctx().request_repaint();
    if !down {
        ui.data_mut(|d| d.remove::<bool>(pending));
    }
}

/// Has [`select_all_on_focus`] select all of editor `te_id` from now on (an edit that starts
/// with the editor already focused, which then gains no focus). Call it before adding the editor:
/// the text is selected at once, so a key typed in the frame the edit starts (the frame after a
/// double-click or F2 is often the one with the first key) replaces it.
pub(crate) fn select_all_next(ui: &Ui, te_id: Id, text: &str) {
    ui.data_mut(|d| d.insert_temp(select_all_id(te_id), true));
    select_all(ui, te_id, text);
}

/// Selects all of `text` in editor `te_id`.
fn select_all(ui: &Ui, te_id: Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), te_id).unwrap_or_default();
    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ui.ctx(), te_id);
}

fn select_all_id(te_id: Id) -> Id {
    te_id.with("select_all_on_focus")
}

/// A table column header in `cell` that sorts by its column: `label` `pad` from the left, bold with
/// an arrow (up ascending, down descending) while the table is sorted by it (`sorted` =
/// Some(descending)). Sort when the response is clicked.
pub fn sort_header(ui: &mut Ui, cell: Rect, id: Id, label: &str, pad: f32, sorted: Option<bool>) -> Response {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(cell, id, Sense::click());
    a11y::column_header(&resp, label, sorted);
    if resp.hovered() {
        ui.painter().rect_filled(cell, CornerRadius::same(4), t.hover);
    }
    let (font, color) = if sorted.is_some() { (semibold(11.0), t.text) } else { (regular(11.0), t.text_secondary) };
    let text = Rect::from_min_max(pos2(cell.min.x + pad, cell.min.y), pos2(cell.max.x - if sorted.is_some() { 18.0 } else { 4.0 }, cell.max.y));
    let shown = elide_font(ui, label, text.width(), font.clone());
    let end = ui.painter().text(text.left_center(), Align2::LEFT_CENTER, &shown, font, color).max.x;
    if let Some(descending) = sorted {
        let icon = if descending { Icon::Chevron } else { Icon::ChevronUp };
        icons::paint(ui.painter(), Rect::from_center_size(pos2(end + 10.0, cell.center().y), vec2(10.0, 10.0)), icon, t.icon_secondary);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(cell, CornerRadius::same(4), Stroke::new(2.0, t.focus), StrokeKind::Outside);
    }
    if shown != label { resp.on_hover_text(label) } else { resp }
}

/// What a dropdown shows before its label.
#[derive(Clone, Copy)]
pub enum DropLead {
    Icon(Icon),
    /// A colour dot (a category's colour).
    Dot(Color32),
}

/// A dropdown-looking button showing `label`; returns the response (open a menu on click).
pub fn dropdown(ui: &mut Ui, label: &str, width: f32, lead: Option<Icon>) -> Response {
    dropdown_lead(ui, label, width, lead.map(DropLead::Icon))
}

/// [`dropdown`] with an icon or a colour dot before the label.
pub fn dropdown_lead(ui: &mut Ui, label: &str, width: f32, lead: Option<DropLead>) -> Response {
    dropdown_in(ui, label, width, lead, false)
}

/// [`dropdown`] laid out from the start edge inside too: mirrored (a right-to-left UI), its icon and
/// label read from the right and its chevron is on the left; otherwise it is a [`dropdown`].
pub fn start_dropdown(ui: &mut Ui, label: &str, width: f32, lead: Option<Icon>) -> Response {
    let rtl = rtl(ui);
    dropdown_in(ui, label, width, lead.map(DropLead::Icon), rtl)
}

/// A dropdown, its inside mirrored when `rtl`.
fn dropdown_in(ui: &mut Ui, label: &str, width: f32, lead: Option<DropLead>, rtl: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = dropdown_frame(ui, label, width, rtl);
    // Laid out from the left, each x mirrored across the field when `rtl`.
    let mut x = rect.min.x + 8.0;
    match lead {
        Some(DropLead::Icon(i)) => {
            let at = pos2(flip_x(rtl, rect, x + 6.0), rect.center().y);
            icons::paint(ui.painter(), Rect::from_center_size(at, vec2(14.0, 14.0)), i, t.icon_secondary);
            x += 18.0;
        }
        Some(DropLead::Dot(c)) => {
            ui.painter().circle_filled(pos2(flip_x(rtl, rect, x + 5.0), rect.center().y), 4.5, c);
            x += 16.0;
        }
        None => {}
    }
    // One line: a label longer than the field (a variable font style like "SemiBold SemiCondensed",
    // a long translation) ends with an ellipsis and shows in full on hover.
    let shown = elide(ui, label, rect.max.x - x - 20.0);
    let galley = ui.painter().layout_no_wrap(shown.clone(), regular(11.0), t.text);
    let gx = if rtl { flip_x(true, rect, x) - galley.size().x } else { x };
    ui.painter().galley(pos2(gx, rect.center().y - galley.size().y / 2.0), galley, t.text);
    if shown != label { resp.on_hover_text(label) } else { resp }
}

/// [`dropdown`] that shows a drawing in place of its label (a width profile's or a brush's shape):
/// `art` gets the whole label area, so nothing is drawn over it. `label` stays its accessible name
/// and shows on hover.
pub fn dropdown_art(ui: &mut Ui, label: &str, width: f32, art: impl FnOnce(&egui::Painter, Rect)) -> Response {
    let (rect, resp) = dropdown_frame(ui, label, width, false);
    art(ui.painter(), Rect::from_min_max(pos2(rect.min.x + 8.0, rect.center().y - 5.0), pos2(rect.max.x - 20.0, rect.center().y + 5.0)));
    resp.on_hover_text(label)
}

/// A dropdown's field, hover border and chevron (on the left when `rtl`), named `label`; the
/// caller fills the label area.
fn dropdown_frame(ui: &mut Ui, label: &str, width: f32, rtl: bool) -> (Rect, Response) {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::click());
    a11y::combo(&resp, "", label, a11y::menu_open(&resp));
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    if resp.hovered() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), StrokeKind::Inside);
    }
    let chevron = pos2(flip_x(rtl, rect, rect.max.x - 10.0), rect.center().y);
    icons::paint(ui.painter(), Rect::from_center_size(chevron, vec2(12.0, 12.0)), Icon::Chevron, t.icon_secondary);
    (rect, resp)
}

/// `s` shortened with an ellipsis to fit `max_w` on one line at the UI's 11 px.
pub fn elide(ui: &Ui, s: &str, max_w: f32) -> String {
    elide_font(ui, s, max_w, regular(11.0))
}

/// [`elide`] in `font`.
pub fn elide_font(ui: &Ui, s: &str, max_w: f32, font: egui::FontId) -> String {
    elide_with(ui, s, max_w, font, |chars, n| format!("{}…", chars.iter().take(n).collect::<String>().trim_end()))
}

/// [`elide_font`] cut at its start, keeping its end: a path keeps its file and the folders
/// nearest it.
pub fn elide_start_font(ui: &Ui, s: &str, max_w: f32, font: egui::FontId) -> String {
    elide_with(ui, s, max_w, font, |chars, n| format!("…{}", chars[chars.len() - n..].iter().collect::<String>().trim_start()))
}

/// `s` if it fits `max_w` in `font`, else the longest `shortened(chars, n)` (keeping `n` of its
/// characters, 0 < n < all) that fits, else "…". Keeping more characters never makes it narrower,
/// so the longest is found by halving: a name of thousands of characters (#1650) lays out about a
/// dozen candidates, not one per character, on every frame.
fn elide_with(ui: &Ui, s: &str, max_w: f32, font: egui::FontId, shortened: impl Fn(&[char], usize) -> String) -> String {
    let fits = |s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x <= max_w;
    if fits(s) {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    // Keeping `fit` characters fits (0: nothing kept yet); keeping `over` doesn't (all of them).
    let (mut fit, mut over) = (0, chars.len());
    while over - fit > 1 {
        let mid = fit + (over - fit) / 2;
        if fits(&shortened(&chars, mid)) {
            fit = mid;
        } else {
            over = mid;
        }
    }
    if fit == 0 { "…".into() } else { shortened(&chars, fit) }
}

/// A row of icon buttons; returns the index clicked. The order stays as given in a mirrored
/// window (alignment and direction buttons point where they act).
pub fn segmented(ui: &mut Ui, items: &[(Icon, &str)], active: Option<usize>, cell: f32) -> Option<usize> {
    segmented_in(ui, items, active, cell, false)
}

/// [`segmented`] running from the start edge: mirrored (a right-to-left UI), the first item is at
/// the right end. The items keep their order and indices, so they are read and tabbed through
/// first to last either way.
pub fn start_segmented(ui: &mut Ui, items: &[(Icon, &str)], active: Option<usize>, cell: f32) -> Option<usize> {
    let rtl = rtl(ui);
    segmented_in(ui, items, active, cell, rtl)
}

fn segmented_in(ui: &mut Ui, items: &[(Icon, &str)], active: Option<usize>, cell: f32, rtl: bool) -> Option<usize> {
    let names: Vec<&str> = items.iter().map(|(_, tip)| *tip).collect();
    segments(ui, &names, active, cell, true, rtl, |ui, r, i, on, t| {
        if let Some((icon, _)) = items.get(i) {
            icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), *icon, if on { t.icon } else { t.icon_secondary });
        }
    })
}

/// A choice between a few labelled options across the available width (the active one raised);
/// returns the index clicked. A label too long for its cell ends with an ellipsis.
pub fn segmented_text(ui: &mut Ui, labels: &[&str], active: usize) -> Option<usize> {
    segmented_text_in(ui, labels, active, false)
}

/// [`segmented_text`] running from the start edge, as [`start_segmented`].
pub fn start_segmented_text(ui: &mut Ui, labels: &[&str], active: usize) -> Option<usize> {
    let rtl = rtl(ui);
    segmented_text_in(ui, labels, active, rtl)
}

fn segmented_text_in(ui: &mut Ui, labels: &[&str], active: usize, rtl: bool) -> Option<usize> {
    let cell = (ui.available_width() / labels.len().max(1) as f32).floor();
    segments(ui, labels, Some(active), cell, false, rtl, |ui, r, i, on, t| {
        let label = labels.get(i).copied().unwrap_or_default();
        let font = if on { semibold(11.0) } else { regular(11.0) };
        let shown = elide_font(ui, label, r.width() - 12.0, font.clone());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, shown, font, if on { t.text } else { t.text_secondary });
    })
}

/// The cells of a segmented control, each `cell` wide and named by `names` (shown on hover when
/// `tips`), drawn by `paint(ui, cell, index, active, tokens)`; returns the index clicked. When
/// `rtl`, the first cell is at the right end; cells are still added first to last.
fn segments(
    ui: &mut Ui,
    names: &[&str],
    active: Option<usize>,
    cell: f32,
    tips: bool,
    rtl: bool,
    paint: impl Fn(&Ui, Rect, usize, bool, &Tokens),
) -> Option<usize> {
    let t = Tokens::get(ui.ctx());
    let w = cell * names.len() as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(w, FIELD_H), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    let mut out = None;
    for (i, name) in names.iter().enumerate() {
        let r = flip_rect(rtl, rect, Rect::from_min_size(pos2(rect.min.x + i as f32 * cell, rect.min.y), vec2(cell, FIELD_H)));
        let mut resp = ui.interact(r, ui.scope_id().with(("seg", i, *name)), Sense::click());
        if tips {
            resp = resp.on_hover_text(*name);
        }
        a11y::toggle(&resp, name, active == Some(i));
        if active == Some(i) {
            ui.painter().rect_filled(r.shrink(2.0), CornerRadius::same(4), t.panel);
            ui.painter().rect_stroke(r.shrink(2.0), CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
        } else if resp.hovered() {
            ui.painter().rect_filled(r.shrink(2.0), CornerRadius::same(4), t.hover);
        }
        paint(ui, r, i, active == Some(i), &t);
        if resp.clicked() {
            out = Some(i);
        }
    }
    out
}

/// A row that shows or hides what is under it: a chevron and `label`; returns whether it was
/// clicked.
pub fn disclosure(ui: &mut Ui, label: &str, open: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let rtl = rtl(ui);
    let galley = ui.painter().layout_no_wrap(label.to_string(), regular(11.0), t.text_secondary);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 22.0, FIELD_H), Sense::click());
    a11y::disclosure(&resp, label, open);
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    let chevron = Rect::from_center_size(pos2(flip_x(rtl, rect, rect.min.x + 8.0), rect.center().y), vec2(10.0, 10.0));
    icons::paint(ui.painter(), chevron, disclosure_icon(open, rtl), t.icon_secondary);
    let x = if rtl { rect.max.x - 18.0 - galley.size().x } else { rect.min.x + 18.0 };
    ui.painter().galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, t.text_secondary);
    resp.clicked()
}

/// A disclosure's chevron: down when open, else pointing to the end, right (left when `rtl`).
pub fn disclosure_icon(open: bool, rtl: bool) -> Icon {
    match (open, rtl) {
        (true, _) => Icon::Chevron,
        (false, true) => Icon::ChevronLeft,
        (false, false) => Icon::ChevronRight,
    }
}

/// Whether the panels lay out right to left: a mirrored window (a right-to-left UI language sets
/// egui's `Style::right_to_left`), where a row starts at its right end.
pub fn rtl(ui: &Ui) -> bool {
    ui.style().right_to_left
}

/// `x`, measured from `within`'s left edge, mirrored to the same distance from its right edge
/// when `rtl`.
pub fn flip_x(rtl: bool, within: Rect, x: f32) -> f32 {
    if rtl { within.min.x + within.max.x - x } else { x }
}

/// `r` mirrored inside `within` when `rtl` (see [`flip_x`]).
pub fn flip_rect(rtl: bool, within: Rect, r: Rect) -> Rect {
    if rtl { Rect::from_x_y_ranges(flip_x(true, within, r.max.x)..=flip_x(true, within, r.min.x), r.y_range()) } else { r }
}

/// Text anchored at its start edge: its left, or its right when `rtl`.
pub fn start_align(rtl: bool) -> Align2 {
    if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }
}

/// A row of controls `inset` in from the start edge, running from it: `ui.horizontal` from the
/// left, or from right to left when mirrored.
pub fn start_row<R>(ui: &mut Ui, inset: f32, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let body = |ui: &mut Ui| {
        ui.add_space(inset);
        add(ui)
    };
    if rtl(ui) {
        let size = vec2(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), body)
    } else {
        ui.horizontal(body)
    }
}

/// `add` (a label, a caption) in a top-down `ui`, at its start edge: as it is on the left, or on
/// the right when mirrored.
pub fn at_start<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if rtl(ui) { ui.with_layout(egui::Layout::top_down(egui::Align::Max), add).inner } else { add(ui) }
}

/// A section header ("Fill", "Stroke"…) with optional right-side icon buttons; returns which
/// button was clicked. `dim` greys the title (empty sections).
pub fn section_header(ui: &mut Ui, title: &str, buttons: &[(Icon, &str)], dim: bool) -> Option<usize> {
    section_header_resp(ui, title, buttons, dim).0
}

/// [`section_header`], with the header's own response for a right-click menu.
pub fn section_header_resp(ui: &mut Ui, title: &str, buttons: &[(Icon, &str)], dim: bool) -> (Option<usize>, egui::Response) {
    let t = Tokens::get(ui.ctx());
    let rtl = rtl(ui);
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, SECTION_HEADER_H), Sense::click());
    // Only an empty section's header acts as its `+` button; elsewhere it is a right-click target
    // alone, so it keeps the normal cursor.
    if resp.hovered() && !dim {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
    }
    ui.painter().text(
        pos2(flip_x(rtl, rect, rect.min.x + PAD), rect.center().y - 0.5),
        if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER },
        title,
        semibold(11.0),
        if dim { t.text_secondary } else { t.text },
    );
    let mut out = None;
    let mut x = rect.max.x - PAD_RIGHT;
    for (i, (icon, tip)) in buttons.iter().enumerate().rev() {
        let r = flip_rect(rtl, rect, Rect::from_min_size(pos2(x - 24.0, rect.center().y - 12.0), vec2(24.0, 24.0)));
        let resp = ui.interact(r, ui.scope_id().with(("hdr", title, i)), Sense::click()).tip(*tip);
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        icons::paint(ui.painter(), icon_glyph_rect(r), *icon, t.icon);
        if resp.clicked() {
            out = Some(i);
        }
        x -= 28.0;
    }
    // An empty section's whole header adds its item, not only its `+` button.
    if out.is_none() && dim && resp.clicked() {
        out = buttons.iter().position(|(icon, _)| *icon == Icon::Plus);
    }
    mark_section_header(ui, rect.max.y);
    (out, resp)
}

fn section_header_bottom_id(ui: &Ui) -> Id {
    Id::unique("figcraft_section_header_bottom").with(ui.layer_id())
}

/// Record a custom header's bottom y so the next [`section_separator`] can tell whether the
/// section stayed empty (centered `8 pt` bottom) or had rows below it (`12 pt` bottom to match
/// the `16 pt` optical top margin).
pub fn mark_section_header(ui: &mut Ui, bottom_y: f32) {
    let id = section_header_bottom_id(ui);
    ui.data_mut(|d| d.insert_temp(id, bottom_y));
}

/// Runs `add` as the group of buttons at a row's right end: two 24 pt buttons 4 pt apart, the last
/// of them ending at the section's 8 pt margin, whatever the row has before it. (The columns around
/// them keep the 8 pt gutter.)
pub fn tight_end<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    tight_end_n(ui, 2, add)
}

/// `tight_end` for a group of `count` 24 pt buttons.
pub fn tight_end_n<R>(ui: &mut Ui, count: usize, add: impl FnOnce(&mut Ui) -> R) -> R {
    let group = 24.0 * count as f32 + 4.0 * count.saturating_sub(1) as f32;
    let avail = ui.available_rect_before_wrap();
    // Mirrored, the row ends on the left and its buttons run from right to left.
    let (rect, layout) = if rtl(ui) {
        (Rect::from_min_max(avail.min, pos2((avail.min.x + group).min(avail.max.x), avail.max.y)), egui::Layout::right_to_left(egui::Align::Center))
    } else {
        (Rect::from_min_max(pos2((avail.max.x - group).max(avail.min.x), avail.min.y), avail.max), egui::Layout::left_to_right(egui::Align::Center))
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    child.spacing_mut().item_spacing.x = 4.0;
    // The row already gave the group its height (`block` allocated it): the cursor moves on only
    // past the group's width, so the next row keeps the row's own height.
    add(&mut child)
}

/// Inset of the glyph inside a 24 pt icon button: a 16 pt glyph, the icons' native size and what
/// `icons::button` draws (a fill row's eye), so every 24 pt icon button in the panels matches it
/// (section header buttons included).
pub const ICON_BUTTON_INSET: f32 = 4.0;

/// The rect a 24 pt icon button paints its glyph in.
pub fn icon_glyph_rect(button: Rect) -> Rect {
    button.shrink(ICON_BUTTON_INSET)
}

/// An icon button at `rect` (hover highlight, tooltip); true when clicked.
pub fn icon_button_at(ui: &mut Ui, id: Id, rect: Rect, icon: Icon, tip: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(rect, id, Sense::click()).tip(tip);
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), icon_glyph_rect(rect), icon, t.icon);
    resp.clicked()
}

/// A 24×24 icon button laid out in place; true when clicked.
pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    let id = ui.scope_id().with(("icon_button", tip));
    icon_button_at(ui, id, rect, icon, tip)
}

/// A bar floating at the top centre of the `canvas` area (a version preview, the focus view):
/// `add` lays out its contents in a row.
pub fn canvas_banner<R>(ctx: &egui::Context, id: Id, canvas: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::get(ctx);
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(pos2(canvas.center().x, canvas.min.y + 12.0))
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(t.panel)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(CornerRadius::same(8))
                .shadow(egui::epaint::Shadow { offset: [0, 2], blur: 12, spread: 0, color: t.shadow })
                .inner_margin(egui::Margin { left: 14, right: 8, top: 8, bottom: 8 })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        add(ui)
                    })
                    .inner
                })
                .inner
        })
        .inner
}

/// Where a dragged row will land: an accent line across `x0..x1` at `y`.
pub fn insertion_line(painter: &egui::Painter, x0: f32, x1: f32, y: f32) {
    let t = Tokens::get(painter.ctx());
    painter.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(2.0, crate::theme::accent_over(&t, t.panel)));
}

/// What a drag carries, following the pointer at `at`: `galley` in a small outlined box above
/// everything else, with the grabbing hand.
pub fn drag_ghost(ctx: &egui::Context, at: egui::Pos2, galley: std::sync::Arc<egui::Galley>) {
    let t = Tokens::get(ctx);
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("drag_ghost")));
    let r = Rect::from_min_size(at + vec2(14.0, 10.0), galley.size() + vec2(16.0, 8.0));
    painter.rect_filled(r, CornerRadius::same(5), t.panel);
    painter.rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, crate::theme::accent_over(&t, t.panel)), StrokeKind::Inside);
    painter.galley(r.min + vec2(8.0, 4.0), galley, t.text);
}

pub fn separator(ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
    ui.painter().line_segment([rect.left_center(), rect.right_center()], Stroke::new(1.0, t.border));
}

/// A panel section divider: [`SECTION_PAD`] + `2 pt` (`14 pt`) above the `1 pt` rule after an
/// empty header (centering empty sections optically at `~16 pt` top and bottom), or
/// [`SECTION_PAD_BOTTOM`] (`12 pt`) after populated content (so a `32 pt` row's `4 pt` inset +
/// `12 pt` = `16 pt`, matching the `16 pt` optical top above the next section's title), and
/// [`SECTION_PAD`] (`12 pt`) below the rule.
pub fn section_separator(ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let id = section_header_bottom_id(ui);
    let empty = ui
        .data_mut(|d| {
            let prev = d.get_temp::<f32>(id);
            d.remove::<f32>(id);
            prev
        })
        .is_some_and(|y| ui.cursor().top() <= y + 0.5);
    let above = if empty { SECTION_PAD + 2.0 } else { SECTION_PAD_BOTTOM };
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, above + 1.0 + SECTION_PAD), Sense::hover());
    let y = rect.min.y + above + 0.5;
    ui.painter().line_segment([pos2(rect.min.x, y), pos2(rect.max.x, y)], Stroke::new(1.0, t.border));
}

/// Paint a checkerboard (transparency) in `rect`.
pub fn checker(painter: &egui::Painter, rect: Rect, cell: f32) {
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::WHITE);
    let nx = (rect.width() / cell).ceil() as i32;
    let ny = (rect.height() / cell).ceil() as i32;
    for y in 0..ny {
        for x in 0..nx {
            if (x + y) % 2 == 0 {
                continue;
            }
            let r = Rect::from_min_size(pos2(rect.min.x + x as f32 * cell, rect.min.y + y as f32 * cell), vec2(cell, cell)).intersect(rect);
            painter.rect_filled(r, CornerRadius::ZERO, Color32::from_gray(0xE6));
        }
    }
}

/// Paint a checkerboard (transparency) clipped to the rounded rectangle `(rect, radius)`.
pub fn checker_rounded(painter: &egui::Painter, rect: Rect, cell: f32, radius: f32) {
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    if r <= 1e-4 {
        checker(&painter.with_clip_rect(rect), rect, cell);
        return;
    }
    painter.rect_filled(rect, CornerRadius::same(r.round() as u8), Color32::WHITE);
    let clip = rounded::rounded_rect_points(rect, r);
    let gray = Color32::from_gray(0xE6);
    let nx = (rect.width() / cell).ceil() as i32;
    let ny = (rect.height() / cell).ceil() as i32;
    for y in 0..ny {
        for x in 0..nx {
            if (x + y) % 2 == 0 {
                continue;
            }
            let sub = Rect::from_min_size(pos2(rect.min.x + x as f32 * cell, rect.min.y + y as f32 * cell), vec2(cell, cell)).intersect(rect);
            if !sub.is_positive() {
                continue;
            }
            if rounded::touches_corner(sub, rect, r) {
                let pts = rounded::clip_rect_against_poly(sub, &clip);
                if pts.len() >= 3 {
                    painter.add(egui::Shape::convex_polygon(pts, gray, Stroke::NONE));
                }
            } else {
                painter.rect_filled(sub, CornerRadius::ZERO, gray);
            }
        }
    }
}

/// Shared sidebar paint control: one background, a 16 pt swatch,
/// caller-provided colour content, and a separated, scrubbable opacity field.
/// The caller owns picker routing and commands; this widget only draws and reports edits.
pub fn paint_field(
    ui: &mut Ui,
    id: Id,
    opacity_id: Id,
    paint: &figcraft_color::Paint,
    width: f32,
    content: impl FnOnce(&mut Ui, Rect),
) -> (Response, Option<FieldEdit>) {
    let (swatch, opacity) = paint_field_of(ui, id, opacity_id, Some(paint), (Some(f64::from(paint.opacity) * 100.0), None), width, content);
    (swatch, opacity.and_then(Edit::settled))
}

/// A [`paint_field`] over paints that may differ: `paint` None (no single paint) leaves the swatch
/// empty. `opacity` is the opacity field's value in % (None shows "Mixed", whose relative edits,
/// an arrow key's step, a scrub or `+10`, come back for each paint to make from its own value
/// ([`number_field_mixed`]); a typed value is one for all of them) and, when it can't be edited
/// there, why: the field is then disabled and says so on hover.
pub fn paint_field_of(
    ui: &mut Ui,
    id: Id,
    opacity_id: Id,
    paint: Option<&figcraft_color::Paint>,
    opacity: (Option<f64>, Option<&str>),
    width: f32,
    content: impl FnOnce(&mut Ui, Rect),
) -> (Response, Option<Edit>) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(5), t.field);
    let sw = Rect::from_min_size(pos2(r.min.x + 4.0, r.center().y - 8.0), vec2(16.0, 16.0));
    match paint {
        Some(p) => paint_swatch(ui.painter(), sw, p),
        None => {
            ui.painter().rect_stroke(sw, CornerRadius::same(2), Stroke::new(1.0, t.border_strong), egui::StrokeKind::Inside);
        }
    }
    let swatch = ui.interact(sw.expand(2.0), id, Sense::click()).tip(tr("Edit colour"));
    let value = match paint {
        _ if !a11y::active(&swatch.ctx) => String::new(),
        Some(p) => paint_name(p),
        None => tr("Mixed").into(),
    };
    a11y::color(&swatch, tr("Edit colour"), &value);
    let text_r = Rect::from_min_max(pos2(sw.max.x + 8.0, r.min.y), pos2(r.max.x - 52.0, r.max.y));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text_r));
    content(&mut child, text_r);
    let op_r = Rect::from_min_max(pos2(r.max.x - 48.0, r.min.y), r.max);
    ui.painter().line_segment([pos2(op_r.min.x, r.min.y + 4.0), pos2(op_r.min.x, r.max.y - 4.0)], Stroke::new(1.0, t.panel));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(op_r));
    let (value, off) = opacity;
    let field = child.add_enabled_ui(off.is_none(), |ui| number_field_mixed(ui, opacity_id, Lead::Named(tr("Opacity")), value, "%", 48.0, 1.0));
    if let Some(why) = off {
        field.response.on_disabled_hover_text(why);
    }
    (swatch, field.inner.filter(|_| off.is_none()))
}

/// A paint swatch (with checkerboard under transparent colours).
pub fn swatch(ui: &mut Ui, paint: &figcraft_color::Paint, size: f32) -> Response {
    swatch_named(ui, paint, size, tr("Color"))
}

/// A horizontal slider over `range` named `name` for screen readers, with a tick at `mark`.
/// `value` None = mixed (no knob). Returns the new value (None = double-click: back to the
/// default) and whether the gesture ended.
pub fn slider(
    ui: &mut Ui,
    id: Id,
    range: std::ops::RangeInclusive<f64>,
    mark: Option<f64>,
    value: Option<f64>,
    width: f32,
    name: &str,
) -> Option<(Option<f64>, bool)> {
    let t = Tokens::get(ui.ctx());
    let (min, max) = (*range.start(), *range.end());
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    a11y::slider(&resp, name, value, min, max);
    let track = Rect::from_center_size(rect.center(), vec2(width - 12.0, 4.0));
    let span = (max - min).max(1e-9);
    let x_of = |v: f64| track.min.x + ((v - min) / span).clamp(0.0, 1.0) as f32 * track.width();
    let p = ui.painter();
    p.rect_filled(track, CornerRadius::same(2), t.border);
    if let Some(m) = mark {
        let dx = x_of(m);
        p.line_segment([pos2(dx, track.min.y - 3.0), pos2(dx, track.max.y + 3.0)], Stroke::new(1.0, t.border_strong));
    }
    if let Some(v) = value {
        let x = x_of(v);
        p.rect_filled(Rect::from_min_max(track.min, pos2(x, track.max.y)), CornerRadius::same(2), t.accent);
        p.circle_filled(pos2(x, track.center().y), 6.0, Color32::WHITE);
        let ring = if resp.hovered() || resp.dragged() { crate::theme::accent_over(&t, t.panel) } else { t.border_strong };
        p.circle_stroke(pos2(x, track.center().y), 6.0, Stroke::new(1.0, ring));
    }
    if resp.has_focus() {
        p.rect_stroke(rect, CornerRadius::same(5), Stroke::new(2.0, t.focus), StrokeKind::Inside);
    }
    if resp.double_clicked() {
        return Some((None, true));
    }
    if let Some(v) = slider_keys(ui, &resp, value, min, max) {
        return Some((Some(v), true));
    }
    if (resp.dragged() || resp.clicked() || resp.drag_started())
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let f = f64::from(((pos.x - track.min.x) / track.width().max(1.0)).clamp(0.0, 1.0));
        return Some((Some(min + f * span), resp.drag_stopped() || resp.clicked()));
    }
    if resp.drag_stopped() {
        return value.map(|v| (Some(v), true));
    }
    None
}

/// What the keys do to a [`slider`] that has the keyboard: the left and down arrows take a
/// twentieth of the range off, the right and up arrows add one (a hundredth with Shift), Home and
/// End go to either end. A mixed value moves from the start. The arrows stay with the slider
/// instead of moving the keyboard elsewhere, the first one after the slider took the keyboard
/// included.
fn slider_keys(ui: &Ui, resp: &Response, value: Option<f64>, min: f64, max: f64) -> Option<f64> {
    if !resp.has_focus() {
        return None;
    }
    ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
    let now = value.unwrap_or(min);
    let mut arrows = 0;
    let to = ui.input_mut(|i| {
        let step = (max - min) / if i.modifiers.shift { 100.0 } else { 20.0 };
        use egui::Key;
        let mods = i.modifiers;
        let steps = [(Key::ArrowLeft, -1.0), (Key::ArrowDown, -1.0), (Key::ArrowRight, 1.0), (Key::ArrowUp, 1.0)]
            .into_iter()
            .map(|(key, dir)| {
                let n = i.count_and_consume_key(mods, key);
                arrows += n;
                n as f64 * dir
            })
            .sum::<f64>();
        let to = if i.consume_key(mods, Key::Home) {
            min
        } else if i.consume_key(mods, Key::End) {
            max
        } else if steps != 0.0 {
            now + steps * step
        } else {
            return None;
        };
        Some(to.clamp(min, max))
    });
    // The lock only holds from the frame after the slider took the keyboard (by Tab, say): an
    // arrow pressed before that is the slider's too, so the move to the next control it would
    // also make is called off.
    if arrows > 0 {
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }
    to
}

/// [`swatch`] with the screen reader's name for the field it belongs to, so a panel's swatches
/// are told apart from every other colour control (and from each other).
pub fn swatch_named(ui: &mut Ui, paint: &figcraft_color::Paint, size: f32, label: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    // The value is only spelled out while a screen reader reads the tree.
    let value = if a11y::active(&resp.ctx) { paint_name(paint) } else { String::new() };
    a11y::color(&resp, label, &value);
    paint_swatch(ui.painter(), rect, paint);
    resp
}

/// A paint as a screen reader says it: "#FF0000", "#FF0000 50%", "Gradient", "Image", "Pattern".
pub fn paint_name(paint: &figcraft_color::Paint) -> String {
    use figcraft_color::PaintKind;
    match &paint.kind {
        PaintKind::Solid { color } => {
            let hex = color.to_hex();
            let alpha = color.a * paint.opacity;
            if alpha < 0.999 { format!("{hex} {}%", (alpha * 100.0).round()) } else { hex }
        }
        PaintKind::Gradient(_) => tr("Gradient").into(),
        PaintKind::Image(_) => tr("Image").into(),
        PaintKind::Pattern(_) => tr("Pattern").into(),
    }
}

pub fn paint_swatch(painter: &egui::Painter, rect: Rect, paint: &figcraft_color::Paint) {
    let t = Tokens::get(painter.ctx());
    use figcraft_color::PaintKind;
    const R: u8 = 2;
    let radius = CornerRadius::same(R);
    match &paint.kind {
        PaintKind::Solid { color } => {
            // Left half opaque, right half with alpha (like Figma's swatches).
            let c = crate::theme::doc_c32(painter.ctx(), color.with_alpha(color.a * paint.opacity));
            let opaque = crate::theme::doc_c32(painter.ctx(), color.with_alpha(1.0));
            let is_opaque = paint.opacity >= 0.999 && color.a >= 0.999;
            if !is_opaque {
                checker_rounded(painter, rect, rect.width() / 4.0, f32::from(R));
            }
            let left_r = CornerRadius { nw: R, sw: R, ne: 0, se: 0 };
            let right_r = CornerRadius { nw: 0, sw: 0, ne: R, se: R };
            painter.rect_filled(Rect::from_min_max(rect.min, pos2(rect.center().x, rect.max.y)), left_r, opaque);
            painter.rect_filled(Rect::from_min_max(pos2(rect.center().x, rect.min.y), rect.max), right_r, c);
            if is_opaque {
                painter.rect_filled(rect, radius, opaque);
            }
        }
        PaintKind::Gradient(g) => {
            checker_rounded(painter, rect, rect.width() / 4.0, f32::from(R));
            let mesh = rounded::gradient_strip_mesh(rect, f32::from(R), 16, |u| crate::theme::doc_c32(painter.ctx(), g.sample(u)));
            painter.add(mesh);
        }
        PaintKind::Image(_) | PaintKind::Pattern(_) => {
            let icon = if matches!(paint.kind, PaintKind::Image(_)) { Icon::Image } else { Icon::ViewGrid };
            painter.rect_filled(rect, radius, Color32::from_gray(0xB3));
            icons::paint(painter, rect.shrink(2.0), icon, Color32::WHITE);
        }
    }
    painter.rect_stroke(rect, radius, Stroke::new(1.0, t.border), StrokeKind::Inside);
}

/// A small checkbox with label.
pub fn checkbox(ui: &mut Ui, on: bool, label: &str) -> bool {
    checkbox_tri_in(ui, None, Some(on), label)
}

/// [`checkbox`] with an explicit widget `id` so virtualized offscreen controls keep the same ID
/// when they scroll into view.
pub(crate) fn checkbox_with_id(ui: &mut Ui, id: Id, on: bool, label: &str) -> bool {
    checkbox_tri_in(ui, Some(id), Some(on), label)
}

/// A checkbox that can show a mixed state (`None`: a dash, for a setting that differs across a
/// selection); returns whether it was clicked.
pub fn checkbox_tri(ui: &mut Ui, state: Option<bool>, label: &str) -> bool {
    checkbox_tri_in(ui, None, state, label)
}

fn checkbox_tri_in(ui: &mut Ui, id: Option<Id>, state: Option<bool>, label: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let (auto_id, rect) = ui.allocate_space(vec2(ui.available_width().min(200.0), FIELD_H));
    let resp = ui.interact(rect, id.unwrap_or(auto_id), Sense::click());
    a11y::checkbox_tri(&resp, label, state);
    let rtl = rtl(ui);
    let b = flip_rect(rtl, rect, Rect::from_min_size(pos2(rect.min.x, rect.center().y - 7.0), vec2(14.0, 14.0)));
    if state != Some(false) {
        crate::theme::accent_box(ui.painter(), &t, b, CornerRadius::same(3), t.accent);
        icons::paint(ui.painter(), b.shrink(1.5), if state.is_some() { Icon::Check } else { Icon::Minus }, t.accent_on);
    } else {
        ui.painter().rect_stroke(b, CornerRadius::same(3), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
    }
    let (x, align) = if rtl { (b.min.x - 8.0, Align2::RIGHT_CENTER) } else { (b.max.x + 8.0, Align2::LEFT_CENTER) };
    ui.painter().text(pos2(x, rect.center().y), align, label, regular(11.0), t.text);
    resp.clicked()
}

/// A radio button with label; returns whether it was clicked.
pub fn radio(ui: &mut Ui, on: bool, label: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().min(240.0), FIELD_H), Sense::click());
    a11y::radio(&resp, label, on);
    let rtl = rtl(ui);
    let c = pos2(flip_x(rtl, rect, rect.min.x + 7.0), rect.center().y);
    if on {
        ui.painter().circle(c, 7.0, t.accent, Stroke::new(1.0, t.accent_edge));
        ui.painter().circle_filled(c, 2.5, t.accent_on);
    } else {
        ui.painter().circle_stroke(c, 6.5, Stroke::new(1.0, if resp.hovered() { crate::theme::accent_over(&t, t.panel) } else { t.border_strong }));
    }
    let align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    ui.painter().text(pos2(flip_x(rtl, rect, rect.min.x + 22.0), rect.center().y), align, label, regular(11.0), t.text);
    resp.clicked()
}

/// A text button: `primary` is filled with the accent colour, otherwise outlined. A disabled
/// button is grey with dim text (still readable) and never reports clicks.
pub fn button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let galley = ui.painter().layout_no_wrap(label.to_string(), regular(11.0), t.text);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, FIELD_H), sense);
    a11y::button(&resp, label);
    let (fill, text) = match (enabled, primary, resp.hovered()) {
        (false, true, _) => (t.field, t.text_tertiary),
        (false, false, _) => (Color32::TRANSPARENT, t.text_tertiary),
        (true, true, false) => (t.accent, t.accent_on),
        (true, true, true) => (t.accent_hover, t.accent_on),
        (true, false, false) => (Color32::TRANSPARENT, t.text),
        (true, false, true) => (t.hover, t.text),
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), fill);
    if !primary {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
    } else if enabled {
        // An accent as light (or dark) as the panel keeps the button's shape with an edge.
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.accent_edge), StrokeKind::Inside);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, regular(11.0), text);
    resp
}

/// Text in a row.
pub fn label(ui: &mut Ui, text: &str, color: Color32) {
    ui.caption(egui::RichText::new(text).font(regular(11.0)).color(color));
}

/// [`label`] with an explicit widget `id` so virtualized offscreen labels keep the same AccessKit
/// identity when they scroll into view.
pub(crate) fn label_with_id(ui: &mut Ui, id: Id, text: &str, color: Color32) {
    ui.add(crate::controls::Caption::new(egui::RichText::new(text).font(regular(11.0)).color(color)).id(id));
}

/// Text shown in `rect` that turns into an editor on click (or when its editor has focus, e.g.
/// after a double-click rename). Returns the new text on Enter / focus loss.
pub fn text_field_inline(ui: &mut Ui, id: Id, value: &str, rect: Rect, font: egui::FontId) -> Option<String> {
    text_field_inline_in(ui, id, value, rect, font, tr("Name"), false)
}

/// [`text_field_inline`] for a value of the selected layers (a hex field), named `name` for
/// screen readers while shown and while edited. An edit begun for one selection is dropped,
/// uncommitted, once the selection or the value changes: the field may be drawn for other layers,
/// or another item, by then.
pub fn text_field_inline_named(ui: &mut Ui, id: Id, value: &str, rect: Rect, font: egui::FontId, name: &str) -> Option<String> {
    text_field_inline_in(ui, id, value, rect, font, name, true)
}

/// [`text_field_inline`] named `name`; `owned`: its edit belongs to the selection it began on.
fn text_field_inline_in(ui: &mut Ui, id: Id, value: &str, rect: Rect, font: egui::FontId, name: &str, owned: bool) -> Option<String> {
    cancel_retargeted_field_save(ui, id);
    let t = Tokens::get(ui.ctx());
    let te_id = id.with("te");
    let buf_id = id.with("buf");
    let owner_id = id.with("owner_sel");
    let selection: Option<SelectionSnapshot> = ui.data(|d| d.get_temp(egui::Id::unique("app_current_selection")));
    let mut focused = ui.memory(|m| m.has_focus(te_id));
    let mut buf: Option<String> = ui.data(|d| d.get_temp(buf_id));
    let owner_text_id = id.with("owner_text");
    if owned && (buf.is_some() || focused) {
        let owner: Option<SelectionSnapshot> = ui.data(|d| d.get_temp(owner_id));
        let owner_text: Option<String> = ui.data(|d| d.get_temp(owner_text_id));
        // Another selection, or the value changed under the edit (another grid moved into its
        // place, an edit from elsewhere): the draft was for something else.
        if owner.is_some_and(|o| Some(o) != selection) || owner_text.is_some_and(|t| t != value) {
            ui.data_mut(|d| {
                d.remove::<String>(buf_id);
                d.remove::<SelectionSnapshot>(owner_id);
                d.remove::<String>(owner_text_id);
            });
            ui.memory_mut(|m| m.surrender_focus(te_id));
            (buf, focused) = (None, false);
        }
    }
    let resp = ui.interact(rect, id.with("click"), field_sense(buf.is_some() || focused));
    a11y::text(&resp, name, value);
    let started = buf.is_none() && (focused || resp.clicked());
    if started {
        buf = Some(value.to_string());
        ui.memory_mut(|m| m.request_focus(te_id));
        select_all_next(ui, te_id, value);
        if owned {
            ui.data_mut(|d| {
                if let Some(s) = selection {
                    d.insert_temp(owner_id, s);
                }
                d.insert_temp(owner_text_id, value.to_string());
            });
        }
    }
    match buf {
        Some(mut text) => {
            ui.painter().rect_filled(rect.expand(2.0), CornerRadius::same(4), t.panel);
            ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same(4), Stroke::new(1.0, t.focus), StrokeKind::Inside);
            // The editor is at least the theme's field height; centred on a shorter row it
            // keeps its text on the row's middle line instead of hanging below it (#2318).
            let edit = Rect::from_center_size(rect.center(), vec2(rect.width(), rect.height().max(FIELD_H)));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit));
            let r = crate::bidi::single_line(&mut child, te_id, &mut text, font, rect.width());
            // The editor that takes the keyboard goes by the field's name too.
            a11y::text(&r, name, &text);
            a11y::own_focus(&r);
            keep_focus(&r, started);
            crate::shortcuts::release_field_for_save(&r);
            // A rename or a hex edit starts with the whole text selected.
            select_all_on_focus(ui, &r, &text);
            // The Enter that started the edit (from the keyboard) doesn't end it.
            let enter = !started && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if esc {
                a11y::spend_escape(ui);
                ui.data_mut(|d| d.remove::<String>(buf_id));
                ui.memory_mut(|m| m.surrender_focus(te_id));
                None
            } else if r.lost_focus() || enter {
                ui.data_mut(|d| d.remove::<String>(buf_id));
                ui.memory_mut(|m| m.surrender_focus(te_id));
                renamed(&text, value).then_some(text)
            } else if !r.ctx.memory(|m| m.has_focus(te_id)) && !started {
                ui.data_mut(|d| d.remove::<String>(buf_id));
                ui.memory_mut(|m| m.surrender_focus(te_id));
                None
            } else {
                ui.data_mut(|d| d.insert_temp(buf_id, text));
                None
            }
        }
        None => {
            if resp.hovered() {
                ui.painter().rect_filled(rect.expand(2.0), CornerRadius::same(4), t.hover);
            }
            let rtl = rtl(ui);
            let start = if rtl { rect.right_center() } else { rect.left_center() };
            crate::bidi::paint_name_from(ui.painter(), start, rtl, value, font, t.text, rect.width());
            None
        }
    }
}

/// [`text_field_inline`] for a rename in progress: it takes the keyboard, with the whole name
/// selected, when `start`, and the rename is over once it lets go. Returns the new name once
/// committed and whether the rename goes on.
pub fn rename_field(ui: &mut Ui, id: Id, value: &str, rect: Rect, font: egui::FontId, start: bool) -> (Option<String>, bool) {
    let te_id = id.with("te");
    if start {
        ui.data_mut(|d| d.remove::<String>(id.with("buf")));
        ui.memory_mut(|m| m.request_focus(te_id));
    }
    let out = text_field_inline(ui, id, value, rect, font);
    let open = out.is_none() && ui.memory(|m| m.has_focus(te_id));
    (out, open)
}

/// The new name of a [`rename_field`] that let go of the keyboard before it drew this frame (a
/// press elsewhere took it), as a click elsewhere commits it: for a caller that has to act on it
/// before what the press does. Its edit is taken, so the field ends without a second commit when
/// it next draws. `None` while it keeps the keyboard, holds no edit, or kept the name.
pub fn take_released_rename(ctx: &egui::Context, id: Id, value: &str) -> Option<String> {
    let te_id = id.with("te");
    // A save refused for this field drops its edit when it draws (`cancel_retargeted_field_save`).
    if ctx.memory(|m| m.has_focus(te_id)) || crate::shortcuts::field_save_cancelled(ctx, te_id) {
        return None;
    }
    let text = ctx.data_mut(|d| d.remove_temp::<String>(id.with("buf")))?;
    renamed(&text, value).then_some(text)
}

/// Whether an inline field's `text` commits over `value`: changed, and not blank.
fn renamed(text: &str, value: &str) -> bool {
    text != value && !text.trim().is_empty()
}

/// Tab (`Some(false)`) or Shift+Tab (`Some(true)`) pressed this frame, taken from the input and
/// from egui's focus traversal, for a field that moves on to the next item itself.
pub fn take_tab(ui: &Ui) -> Option<bool> {
    let back = ui.input_mut(|i| {
        if i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab) {
            Some(true)
        } else {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Tab).then_some(false)
        }
    })?;
    ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    Some(back)
}

/// The width of a settings row's control column.
pub const SETTING_CONTROL: f32 = 120.0;

/// A row in a settings popover: its label on the left, as wide as the row leaves, and one control
/// on the right, [`SETTING_CONTROL`] points wide (the sides swap in a mirrored window). Rows stack
/// vertically; this is the horizontal part only.
pub fn setting_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::get(ui.ctx());
    let rtl = rtl(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let control = Rect::from_min_size(pos2(rect.max.x - SETTING_CONTROL, rect.center().y - FIELD_H / 2.0), vec2(SETTING_CONTROL, FIELD_H));
    let shown = elide_font(ui, label, (control.min.x - rect.min.x - 8.0).max(0.0), regular(11.0));
    let (at, align) = if rtl { (rect.max.x, Align2::RIGHT_CENTER) } else { (rect.min.x, Align2::LEFT_CENTER) };
    ui.painter().text(pos2(at, rect.center().y), align, shown, regular(11.0), t.text_secondary);
    let control = flip_rect(rtl, rect, control);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(control).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing = vec2(8.0, 0.0);
    add(&mut child);
}

/// A short secondary note (an empty list's hint) that wraps inside the panel's side padding.
pub fn note(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(PAD as i8, 6)).show(ui, |ui| {
        ui.add(crate::controls::Caption::new(egui::RichText::new(text).font(regular(11.0)).color(color)).wrap());
    });
}

/// A small grey label above a row of fields ("Position", "Dimensions"…). With two labels the
/// second starts at the second field column.
pub fn sublabels(ui: &mut Ui, a: &str, b: Option<&str>) {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 13.0), Sense::hover());
    let col = col_width(w);
    // Each label fits its column on one line (long translations end with an ellipsis, in full on hover).
    let a_w = if b.is_some() { col } else { w - PAD - PAD_RIGHT };
    for (i, (text, x, max_w)) in [(a, PAD, a_w)].into_iter().chain(b.map(|b| (b, PAD + col + GUTTER, w - col - GUTTER - PAD - PAD_RIGHT))).enumerate()
    {
        let shown = elide_font(ui, text, max_w, regular(10.0));
        // Mirrored, each label starts at its column's right edge.
        let align = if rtl(ui) { Align2::RIGHT_BOTTOM } else { Align2::LEFT_BOTTOM };
        let at = ui.painter().text(pos2(flip_x(rtl(ui), r, r.min.x + x), r.max.y), align, &shown, regular(10.0), t.text_secondary);
        if shown != text {
            ui.interact(at, ui.scope_id().with(("sublabel", i)), Sense::hover()).on_hover_text(text);
        }
    }
}

/// Width of one of the two field columns in a panel `w` wide (leaving the icon column).
pub fn col_width(w: f32) -> f32 {
    ((w - PAD - PAD_RIGHT - GUTTER * 2.0 - 24.0) / 2.0).max(40.0)
}

#[cfg(test)]
mod step_tests {
    use super::stored_from_step;

    #[test]
    fn stored_from_step_accepts_fixed_decimal_rounding() {
        assert!(stored_from_step(Some(0.0), 4.66, 4.7, Some(1)));
        assert!(stored_from_step(Some(0.0), -4.66, -4.7, Some(1)));
        assert!(stored_from_step(None, 4.66, 4.7, Some(1)));
        assert!(!stored_from_step(Some(0.0), 4.66, 4.8, Some(1)));
        assert!(!stored_from_step(Some(0.0), 4.66, 4.7, None));
    }
}

#[cfg(test)]
mod section_spacing_tests {
    use figcraft_engine::Session;
    use serde_json::json;

    use crate::layers_drag_tests::Ui;
    use crate::live_tests::flat;
    use crate::theme::Tokens;

    fn right_panel_dividers(shapes: &[egui::Shape], min_x: f32) -> Vec<f32> {
        let mut ys: Vec<f32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points: [a, b], .. } if (a.y - b.y).abs() < 0.5 && a.x >= min_x && (b.x - a.x).abs() >= 180.0 => Some(a.y),
                _ => None,
            })
            .collect();
        ys.sort_by(f32::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        ys
    }

    fn text_rect(shapes: &[egui::Shape], min_x: f32, label: &str) -> egui::Rect {
        shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.pos.x >= min_x && t.galley.text() == label => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text {label:?} in right panel"))
    }

    #[test]
    fn populated_and_empty_inspector_sections_have_balanced_margins() {
        let mut s = Session::new();
        let id =
            s.execute("node.create", &json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap()["id"].as_u64().unwrap();
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let shapes = flat(&u.frame_output(vec![]).shapes);
        let t = Tokens::get(&u.ctx);

        // Right panel sits on the right edge of the 1440pt viewport.
        let min_x = 1180.0;
        let divs = right_panel_dividers(&shapes, min_x);

        // Populated section: Fill (has one default fill row).
        let fill_hdr = text_rect(&shapes, min_x, "Fill");
        let div_above_fill = *divs.iter().rev().find(|&&y| y < fill_hdr.min.y).expect("divider above Fill");
        let div_below_fill = *divs.iter().find(|&&y| y > fill_hdr.max.y).expect("divider below Fill");
        let fill_row_bottom = shapes
            .iter()
            .filter_map(|sh| match sh {
                egui::Shape::Rect(r)
                    if r.fill == t.field && r.rect.min.x >= min_x && r.rect.min.y > fill_hdr.min.y && r.rect.max.y < div_below_fill =>
                {
                    Some(r.rect.max.y)
                }
                _ => None,
            })
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(fill_row_bottom.is_finite(), "Fill section should render a field row");

        let fill_top_gap = fill_hdr.min.y - div_above_fill;
        let fill_bottom_gap = div_below_fill - fill_row_bottom;
        assert!(
            (fill_top_gap - fill_bottom_gap).abs() <= 3.0,
            "Fill top ({fill_top_gap:.1}pt) and bottom ({fill_bottom_gap:.1}pt) margins should stay balanced"
        );
        assert!(fill_bottom_gap >= 14.0, "Fill bottom margin ({fill_bottom_gap:.1}pt) should not collapse");

        // Empty section: Stroke (no strokes on a fresh rectangle).
        let stroke_hdr = text_rect(&shapes, min_x, "Stroke");
        let div_above_stroke = *divs.iter().rev().find(|&&y| y < stroke_hdr.min.y).expect("divider above Stroke");
        let div_below_stroke = *divs.iter().find(|&&y| y > stroke_hdr.max.y).expect("divider below Stroke");
        let stroke_top_gap = stroke_hdr.min.y - div_above_stroke;
        let stroke_bottom_gap = div_below_stroke - stroke_hdr.max.y;
        assert!(
            (stroke_top_gap - stroke_bottom_gap).abs() <= 3.0,
            "Empty Stroke top ({stroke_top_gap:.1}pt) and bottom ({stroke_bottom_gap:.1}pt) margins should stay balanced"
        );
    }

    #[test]
    fn video_filled_top_level_rectangle_has_single_divider_before_video_playback() {
        let mut s = Session::new();
        let id =
            s.execute("node.create", &json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap()["id"].as_u64().unwrap();
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let doc = s.doc_mut().unwrap();
        let clip = figcraft_format::add_image(doc, figcraft_format::video::test_clip(&[30, 220]).unwrap()).unwrap().0;
        doc.get_mut(figcraft_doc::NodeId(id)).unwrap().fills = vec![figcraft_color::Paint::image(clip, figcraft_color::ImageScaleMode::Fill)];
        let mut u = Ui::new(s);
        u.app.ui.right_tab = crate::state::RightTab::Prototype;
        let shapes = flat(&u.frame_output(vec![]).shapes);
        let min_x = 1180.0;
        let divs = right_panel_dividers(&shapes, min_x);
        let interactions = text_rect(&shapes, min_x, "Interactions");
        let playback = text_rect(&shapes, min_x, "Video playback");
        let between: Vec<f32> = divs.into_iter().filter(|&y| y > interactions.max.y && y < playback.min.y).collect();
        assert_eq!(between.len(), 1, "expected a single divider between Interactions and Video playback, got {between:?}");
    }

    #[test]
    fn instance_heading_matches_shared_section_top_gap() {
        let mut s = Session::new();
        let rect = s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 40})).unwrap()["id"].as_u64().unwrap();
        let comp = s.execute("component.create", &json!({"ids": [rect]})).unwrap()["id"].as_u64().unwrap();
        let inst = s.execute("instance.create", &json!({"component": comp, "x": 200, "y": 0})).unwrap()["id"].as_u64().unwrap();
        s.execute("select.set", &json!({"ids": [inst]})).unwrap();
        let mut u = Ui::new(s);
        let shapes = flat(&u.frame_output(vec![]).shapes);
        let min_x = 1180.0;
        let divs = right_panel_dividers(&shapes, min_x);

        let pos_hdr = text_rect(&shapes, min_x, "Position");
        let div_above_pos = *divs.iter().rev().find(|&&y| y < pos_hdr.min.y).expect("divider above Position");
        let pos_top_gap = pos_hdr.min.y - div_above_pos;

        // The top selection header also reads "Instance"; the section header is the lower one.
        let mut inst_rects: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) if t.pos.x >= min_x && t.galley.text() == "Instance" => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
            .collect();
        inst_rects.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        assert!(inst_rects.len() >= 2, "expected both selection header and Instance section header, got {inst_rects:?}");
        let inst_hdr = *inst_rects.last().unwrap();
        let div_above_inst = *divs.iter().rev().find(|&&y| y < inst_hdr.min.y).expect("divider above Instance");
        let inst_top_gap = inst_hdr.min.y - div_above_inst;

        assert!((inst_top_gap - pos_top_gap).abs() <= 0.5, "Instance top gap ({inst_top_gap:.1}pt) should match Position ({pos_top_gap:.1}pt)");
    }

    #[test]
    fn markdown_heading_to_field_gap_matches_standard_section() {
        let mut s = Session::new();
        let doc_id = s.execute("node.create", &json!({"type": "document", "markdown": "# Heading\n\nBody"})).unwrap()["id"].as_u64().unwrap();
        let rect_id =
            s.execute("node.create", &json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap()["id"].as_u64().unwrap();

        s.execute("select.set", &json!({"ids": [doc_id]})).unwrap();
        let mut u = Ui::new(s);
        let md_shapes = flat(&u.frame_output(vec![]).shapes);
        let t = Tokens::get(&u.ctx);
        let min_x = 1180.0;
        let md_divs = right_panel_dividers(&md_shapes, min_x);
        let md_hdr = text_rect(&md_shapes, min_x, "Markdown");
        let div_below_md = *md_divs.iter().find(|&&y| y > md_hdr.max.y).expect("divider below Markdown");
        let md_field_top = md_shapes
            .iter()
            .filter_map(|sh| match sh {
                egui::Shape::Rect(r) if r.fill == t.field && r.rect.min.x >= min_x && r.rect.min.y > md_hdr.min.y && r.rect.max.y < div_below_md => {
                    Some(r.rect.min.y)
                }
                _ => None,
            })
            .fold(f32::INFINITY, f32::min);
        assert!(md_field_top.is_finite(), "Markdown section should render a field");

        u.app.session.execute("select.set", &json!({"ids": [rect_id]})).unwrap();
        let rect_shapes = flat(&u.frame_output(vec![]).shapes);
        let rect_divs = right_panel_dividers(&rect_shapes, min_x);
        let fill_hdr = text_rect(&rect_shapes, min_x, "Fill");
        let div_below_fill = *rect_divs.iter().find(|&&y| y > fill_hdr.max.y).expect("divider below Fill");
        let fill_field_top = rect_shapes
            .iter()
            .filter_map(|sh| match sh {
                egui::Shape::Rect(r)
                    if r.fill == t.field && r.rect.min.x >= min_x && r.rect.min.y > fill_hdr.min.y && r.rect.max.y < div_below_fill =>
                {
                    Some(r.rect.min.y)
                }
                _ => None,
            })
            .fold(f32::INFINITY, f32::min);
        assert!(fill_field_top.is_finite(), "Fill section should render a field");

        let md_gap = md_field_top - md_hdr.max.y;
        let fill_gap = fill_field_top - fill_hdr.max.y;
        assert!((md_gap - fill_gap).abs() <= 1.0, "Markdown heading-to-field gap ({md_gap:.1}pt) should match Fill ({fill_gap:.1}pt)");
    }
}
