//! Preferences ▸ Scroll over a focused number field to change it (`pref.wheelStepsFields`, off by
//! default, #286): the scroll wheel over the number field that has the keyboard steps it as the
//! arrow keys do (up adds, Shift the big step). A field without the keyboard never takes the wheel,
//! so the panels scroll as before.

use egui::{Event, Id, Ui, Vec2};

/// Points of trackpad scrolling that make one step (a field's height).
const POINTS_PER_STEP: f32 = 24.0;

fn pref_id() -> Id {
    Id::unique("field_wheel_steps")
}

/// Whether the wheel steps focused fields (the preference). Set once a frame.
pub fn set_on(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(pref_id(), on));
}

pub(crate) fn enabled(ui: &Ui) -> bool {
    ui.data(|d| d.get_temp::<bool>(pref_id())).unwrap_or(false)
}

/// What the scroll this frame steps the focused field `id` under the pointer by: `small` a notch
/// (or [`POINTS_PER_STEP`] of trackpad scrolling), `big` with Shift; `None` when it doesn't. While
/// it does, the scroll is the field's: the panel under it doesn't move.
pub(super) fn step(ui: &Ui, id: Id, small: f64, big: f64) -> Option<f64> {
    if !enabled(ui) {
        return None;
    }
    let carried_id = id.with("wheel_points");
    let mut points: f32 = ui.data(|d| d.get_temp(carried_id)).unwrap_or(0.0);
    let mut by = 0.0;
    ui.ctx().input_mut(|i| {
        for e in &i.events {
            let Event::MouseWheel { unit, source, delta, modifiers, .. } = e else { continue };
            // Shift turns a wheel sideways on some systems.
            let d = if delta.y != 0.0 { delta.y } else { delta.x };
            let notches = if crate::canvas::input::is_mouse_wheel(*source, *unit) {
                d.signum()
            } else {
                points += d;
                let whole = (points / POINTS_PER_STEP).trunc();
                points -= whole * POINTS_PER_STEP;
                whole
            };
            by += f64::from(notches) * if modifiers.shift { big } else { small };
        }
        // The scroll (and what smooth scrolling still has to give) is the field's.
        i.smooth_scroll_delta = Vec2::ZERO;
    });
    ui.data_mut(|d| d.insert_temp(carried_id, points));
    (by != 0.0).then_some(by)
}
