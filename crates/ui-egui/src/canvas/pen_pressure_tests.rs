//! Pen pressure handed over by the shell (`CanvasState::set_pen_pressure`, the browser's pointer
//! events): the Pencil records it as the stroke's width profile, a touch force of the same frame
//! wins over it, and without it the stroke keeps its constant width.

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, TouchDeviceId, TouchId, TouchPhase, vec2};
use figcraft_doc::NodeKind;
use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, NoServices};

struct Canvas {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
}

impl Canvas {
    fn new() -> Self {
        let mut c = Self { ctx: crate::framework::headless_context(), app: FigApp::new(Session::new(), Box::new(NoServices)), time: 0.0 };
        for _ in 0..3 {
            c.frame(vec![], None);
        }
        c.app.run("tool.set", json!({"tool": "pencil"}));
        c
    }

    fn at(&self, dx: f32) -> Pos2 {
        let r = self.app.canvas.rect;
        let c = if r.is_positive() { r.center() } else { Pos2::new(720.0, 450.0) };
        c + vec2(dx - 100.0, (dx / 20.0).sin() * 20.0)
    }

    /// One frame with `events`; `pen` is what the shell read from its pointer events.
    fn frame(&mut self, events: Vec<Event>, pen: Option<f32>) {
        self.time += 1.0 / 60.0;
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        let app = &mut self.app;
        app.before_input(&self.ctx);
        app.canvas.set_pen_pressure(pen);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        out.textures_delta.clear();
    }

    /// A Pencil stroke across 200 points of the canvas; `pressure(i)` gives each frame's pen
    /// pressure and `touch(i)` a touch force sent in the same frame.
    fn stroke(&mut self, pressure: impl Fn(u32) -> Option<f32>, touch: impl Fn(u32) -> Option<f32>) {
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let touched = |pos, i, phase| touch(i).map(|f| Event::Touch { device_id: TouchDeviceId(0), id: TouchId(0), phase, pos, force: Some(f) });
        let p0 = self.at(0.0);
        let mut first = vec![Event::PointerMoved(p0), button(p0, true)];
        first.extend(touched(p0, 0, TouchPhase::Start));
        self.frame(first, pressure(0));
        for i in 1..=20 {
            let p = self.at(i as f32 * 10.0);
            let mut events = vec![Event::PointerMoved(p)];
            events.extend(touched(p, i, TouchPhase::Move));
            self.frame(events, pressure(i));
        }
        let end = self.at(200.0);
        self.frame(vec![button(end, false)], None);
        self.frame(vec![], None);
    }

    /// The width scales of the last vector drawn at `t` along it, if it has a width profile.
    fn scales(&self, t: &[f64]) -> Option<Vec<f64>> {
        let doc = self.app.session.doc().unwrap();
        let n = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Vector { .. })).max_by_key(|n| n.id).expect("a pencil stroke");
        n.stroke.profile().map(|p| t.iter().map(|t| p.scale_at(*t)).collect())
    }

    /// The width profile of the last vector drawn, as `(start, end)` scales.
    fn last_profile(&self) -> Option<(f64, f64)> {
        self.scales(&[0.0, 1.0]).map(|s| (s[0], s[1]))
    }
}

#[test]
fn a_pen_in_pointer_events_draws_a_varying_width() {
    let mut c = Canvas::new();
    c.stroke(|i| Some(0.1 + 0.045 * i as f32), |_| None);
    let (start, end) = c.last_profile().expect("pressure recorded");
    assert!(start < 0.5 && end > 1.5, "light to hard: {start} → {end}");
}

#[test]
fn without_pen_pressure_the_width_stays_constant() {
    let mut c = Canvas::new();
    c.stroke(|_| None, |_| None);
    assert_eq!(c.last_profile(), None, "a mouse: a plain stroke");
    // A negative value, or one that is not a number, reports no pressure either.
    c.stroke(|i| Some(if i % 2 == 0 { -0.3 } else { f32::NAN }), |_| None);
    assert_eq!(c.last_profile(), None);
}

#[test]
fn a_pen_lifting_to_zero_tapers_to_a_hairline() {
    let mut c = Canvas::new();
    // Hard, then as light as the pen senses for the last stretch.
    c.stroke(|i| Some(if i < 15 { 0.8 } else { 0.0 }), |_| None);
    let s = c.scales(&[0.25, 1.0]).expect("pressure recorded");
    assert!(s[0] > 1.5 && s[1] < 0.2, "hard, then a hairline: {s:?}");
}

#[test]
fn a_move_and_the_release_in_one_frame_end_at_the_moves_pressure() {
    let mut c = Canvas::new();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let p0 = c.at(0.0);
    c.frame(vec![Event::PointerMoved(p0), button(p0, true)], Some(0.2));
    for i in 1..20 {
        let p = c.at(i as f32 * 10.0);
        c.frame(vec![Event::PointerMoved(p)], Some(0.2));
    }
    // The last move presses hard and the pen lifts before the next frame.
    let end = c.at(200.0);
    c.frame(vec![Event::PointerMoved(end), button(end, false)], Some(1.0));
    c.frame(vec![], None);
    let (start, end) = c.last_profile().expect("pressure recorded");
    assert!(start < 0.5 && end > 1.5, "light, then the last move's hard end: {start} → {end}");
}

#[test]
fn pen_pressure_outside_a_press_stays_out_of_a_later_mouse_stroke() {
    let mut c = Canvas::new();
    // A pen reports pressure over the canvas without a press the canvas starts a drag from.
    for i in 0..5 {
        let p = c.at(i as f32 * 10.0);
        c.frame(vec![Event::PointerMoved(p)], Some(0.9));
    }
    c.stroke(|_| None, |_| None);
    assert_eq!(c.last_profile(), None, "the mouse stroke keeps the stroke weight");
}

#[test]
fn a_touch_force_in_the_same_frame_wins() {
    let mut c = Canvas::new();
    // The touch says hard to light, the pointer light to hard: the touch is the one counted
    // along the stroke.
    c.stroke(|i| Some(0.1 + 0.045 * i as f32), |i| Some(1.0 - 0.045 * i as f32));
    let s = c.scales(&[0.25, 0.5, 1.0]).expect("pressure recorded");
    assert!(s[0] > 1.3 && s[2] < 0.5 && s[0] > s[1] && s[1] > s[2], "the touch's hard to light: {s:?}");
}
