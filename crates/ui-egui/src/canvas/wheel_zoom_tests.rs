//! Preferences ▸ Scroll wheel zoom: a mouse wheel zooms the canvas about the pointer and
//! Cmd/Ctrl+wheel scrolls it; Shift+wheel still scrolls sideways, and trackpads and pinches are
//! unchanged. Off (the default), a wheel scrolls and Cmd/Ctrl+wheel zooms.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, Rect, TouchPhase, Vec2, vec2};
use figcraft_engine::Session;
use serde_json::json;

use super::input::{invert_zoom_factor, is_mouse_wheel, swap_wheel};
use crate::{FigApp, NoServices};

/// The view's zoom, cx and cy.
type View = (f64, f64, f64);

struct Canvas {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
    /// The pointer position injected into every frame; `None` follows the canvas centre.
    pointer: Option<Pos2>,
}

/// A notch of a mouse wheel (lines, as Windows and Linux report one) or a trackpad scroll (points).
fn wheel(unit: MouseWheelUnit, dy: f32, modifiers: Modifiers) -> Event {
    wheel_from(MouseWheelSource::Unknown, unit, dy, modifiers)
}

fn wheel_from(source: MouseWheelSource, unit: MouseWheelUnit, dy: f32, modifiers: Modifiers) -> Event {
    wheel_phase(source, unit, dy, modifiers, TouchPhase::Move)
}

fn wheel_phase(source: MouseWheelSource, unit: MouseWheelUnit, dy: f32, modifiers: Modifiers, phase: TouchPhase) -> Event {
    Event::MouseWheel { unit, source, delta: vec2(0.0, dy), phase, modifiers }
}

/// A finger gesture on a trackpad: `Start` opens it (egui ignores its delta), `Move` scrolls.
/// A bare point `Move` without `Start` is a pixel-only mouse wheel instead (#3218 review).
#[cfg(target_os = "linux")]
fn finger(dy: f32) -> Vec<Event> {
    vec![
        wheel_phase(MouseWheelSource::Unknown, MouseWheelUnit::Point, 0.0, Modifiers::NONE, TouchPhase::Start),
        wheel_phase(MouseWheelSource::Unknown, MouseWheelUnit::Point, dy, Modifiers::NONE, TouchPhase::Move),
    ]
}

impl Canvas {
    fn new(scroll_wheel_zoom: bool) -> Self {
        Self::with_invert(scroll_wheel_zoom, false)
    }

    fn with_invert(scroll_wheel_zoom: bool, invert_zoom: bool) -> Self {
        let mut c =
            Self { ctx: crate::framework::headless_context(), app: FigApp::new(Session::new(), Box::new(NoServices)), time: 0.0, pointer: None };
        c.app.run("pref.scrollWheelZoom", json!({"on": scroll_wheel_zoom}));
        c.app.run("pref.invertZoom", json!({"on": invert_zoom}));
        for _ in 0..3 {
            c.frame(vec![], Modifiers::NONE);
        }
        c
    }

    /// The middle of the canvas (of the window until the canvas is laid out).
    fn centre(&self) -> Pos2 {
        let r = self.app.canvas.rect;
        if r.is_positive() { r.center() } else { Pos2::new(720.0, 450.0) }
    }

    fn park_outside(&mut self) {
        let r = self.app.canvas.rect;
        let panel = [
            Pos2::new(5.0, 5.0),
            Pos2::new(1435.0, 895.0),
            Pos2::new(r.min.x - 5.0, r.center().y),
            Pos2::new(r.max.x + 5.0, r.center().y),
            Pos2::new(r.center().x, r.min.y - 5.0),
            Pos2::new(r.center().x, r.max.y + 5.0),
        ]
        .into_iter()
        .find(|p| !r.contains(*p))
        .unwrap_or(Pos2::new(5.0, 5.0));
        self.pointer = Some(panel);
        for _ in 0..3 {
            self.frame(vec![], Modifiers::NONE);
        }
    }

    fn frame(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
        self.time += 1.0 / 60.0;
        let at = self.pointer.unwrap_or_else(|| self.centre());
        events.splice(0..0, [Event::ModifiersChanged(modifiers), Event::PointerMoved(at)]);
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        let app = &mut self.app;
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        out.textures_delta.clear();
    }

    fn view(&self) -> View {
        self.app.session.ds().map(|d| (d.view.zoom, d.view.cx, d.view.cy)).unwrap()
    }

    fn settle(&mut self) {
        for _ in 0..80 {
            self.frame(vec![], Modifiers::NONE);
        }
    }

    /// `event` over the middle of the canvas, then frames until egui's smoothing settles; the
    /// view's (zoom, cx, cy) before and after, and the page point under the pointer before and after.
    fn gesture(&mut self, event: Event, modifiers: Modifiers) -> (View, View, (Vec2, Vec2)) {
        let view = |c: &Self| c.app.session.ds().map(|d| (d.view.zoom, d.view.cx, d.view.cy)).unwrap();
        let under = |c: &Self| {
            let p = c.app.to_page(c.centre());
            vec2(p.x as f32, p.y as f32)
        };
        let (before, at) = (view(self), under(self));
        self.frame(vec![event], modifiers);
        for _ in 0..40 {
            self.frame(vec![], modifiers);
        }
        (before, view(self), (at, under(self)))
    }

    /// A whole finger gesture (`Start` + `Move`), then frames until the view settles.
    #[cfg(target_os = "linux")]
    fn finger_gesture(&mut self, dy: f32) -> (View, View) {
        let before = self.view();
        self.frame(finger(dy), Modifiers::NONE);
        for _ in 0..40 {
            self.frame(vec![], Modifiers::NONE);
        }
        (before, self.view())
    }
}

#[test]
fn off_a_wheel_scrolls_and_cmd_or_ctrl_wheel_zooms() {
    let mut c = Canvas::new(false);
    let (a, b, _) = c.gesture(wheel(MouseWheelUnit::Line, -3.0, Modifiers::NONE), Modifiers::NONE);
    assert_eq!(a.0, b.0, "no zoom");
    assert!(b.2 > a.2 + 1.0, "scrolled down: {a:?} → {b:?}");
    let (a, b, _) = c.gesture(wheel(MouseWheelUnit::Line, 3.0, Modifiers::COMMAND), Modifiers::COMMAND);
    assert!(b.0 > a.0 * 1.05, "zoomed in: {a:?} → {b:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_touchpad_scroll_is_not_slower_than_a_mouse_wheel_notch() {
    let mut touchpad = Canvas::new(false);
    let (before, after) = touchpad.finger_gesture(-30.0);
    let mut mouse = Canvas::new(false);
    let (wheel_before, wheel_after, _) = mouse.gesture(wheel(MouseWheelUnit::Line, -1.0, Modifiers::NONE), Modifiers::NONE);
    let touchpad_distance = after.2 - before.2;
    let wheel_distance = wheel_after.2 - wheel_before.2;
    assert!(touchpad_distance > wheel_distance, "touchpad {touchpad_distance} should not be slower than one notch {wheel_distance}");
}

/// #3218 review: switching devices must not change either device's contribution to the pan.
#[cfg(target_os = "linux")]
#[test]
fn linux_switching_devices_preserves_mouse_and_touchpad_pans() {
    let line = wheel(MouseWheelUnit::Line, -1.0, Modifiers::NONE);
    let point = finger(-30.0);

    let mut mouse = Canvas::new(false);
    let (mouse_before, _, _) = mouse.gesture(line.clone(), Modifiers::NONE);
    mouse.settle();
    let mouse_distance = mouse.view().2 - mouse_before.2;
    let mut touchpad = Canvas::new(false);
    let (point_before, _) = touchpad.finger_gesture(-30.0);
    touchpad.settle();
    let point_distance = touchpad.view().2 - point_before.2;
    let expected = mouse_distance + point_distance;

    let mut cases = Vec::new();
    for (first_is_line, same_frame) in [(true, false), (true, true), (false, false), (false, true)] {
        let description = format!(
            "{} then {}; same frame: {same_frame}",
            if first_is_line { "line" } else { "finger" },
            if first_is_line { "finger" } else { "line" }
        );
        let mut mixed = Canvas::new(false);
        let before = mixed.view();
        if same_frame {
            let events = if first_is_line { [vec![line.clone()], point.clone()].concat() } else { [point.clone(), vec![line.clone()]].concat() };
            mixed.frame(events, Modifiers::NONE);
        } else if first_is_line {
            mixed.frame(vec![line.clone()], Modifiers::NONE);
            mixed.frame(point.clone(), Modifiers::NONE);
        } else {
            mixed.frame(point.clone(), Modifiers::NONE);
            mixed.frame(vec![line.clone()], Modifiers::NONE);
        }
        mixed.settle();
        let actual = mixed.view().2 - before.2;
        cases.push((description, actual));
    }
    assert!(cases.iter().all(|(_, actual)| (actual - expected).abs() < 0.5), "mixed pans should equal separate pans {expected}: {cases:?}");
}

/// #3218 review: a touchpad scroll arriving in the same frame as the pointer crosses from a panel
/// onto the canvas is accelerated from its first event, not only from the next one.
#[cfg(target_os = "linux")]
#[test]
fn linux_touchpad_scroll_to_the_canvas_is_fast_from_the_first_event() {
    let mut touchpad = Canvas::new(false);
    let mut reference = Canvas::new(false);
    touchpad.park_outside();
    reference.park_outside();
    // The pointer crosses onto both canvases in the same frame as a six-point scroll. At this
    // size egui smooths both sources identically; a Wheel-sourced point event is the gain-1
    // reference, while the finger gesture receives the canvas gain.
    touchpad.pointer = Some(touchpad.centre());
    reference.pointer = Some(reference.centre());
    let touchpad_before = touchpad.view();
    let reference_before = reference.view();
    touchpad.frame(finger(-6.0), Modifiers::NONE);
    reference.frame(vec![wheel_from(MouseWheelSource::Wheel, MouseWheelUnit::Point, -6.0, Modifiers::NONE)], Modifiers::NONE);
    let first_distance = touchpad.view().2 - touchpad_before.2;
    let reference_first = reference.view().2 - reference_before.2;
    touchpad.settle();
    reference.settle();
    let distance = touchpad.view().2 - touchpad_before.2;
    let reference_distance = reference.view().2 - reference_before.2;
    assert!(reference_first > 0.0, "the gain-1 reference must move: {reference_first}");
    assert!(
        (first_distance - 4.0 * reference_first).abs() < 0.5,
        "the first canvas frame should have the 4x gain: {first_distance} vs gain-1 reference {reference_first}"
    );
    assert!(
        (distance - 4.0 * reference_distance).abs() < 0.5,
        "the settled canvas scroll should have the 4x gain: {distance} vs gain-1 reference {reference_distance}"
    );
}

/// #3218 review: a pixel-only Wayland mouse wheel reports point deltas with `Move` and no
/// gesture `Start`. It must keep its base speed; only finger gestures get the gain.
#[cfg(target_os = "linux")]
#[test]
fn linux_pixel_only_point_wheel_keeps_its_base_speed() {
    let mut pixel = Canvas::new(false);
    let mut reference = Canvas::new(false);
    let pixel_before = pixel.view();
    let reference_before = reference.view();
    pixel.frame(vec![wheel(MouseWheelUnit::Point, -6.0, Modifiers::NONE)], Modifiers::NONE);
    reference.frame(vec![wheel_from(MouseWheelSource::Wheel, MouseWheelUnit::Point, -6.0, Modifiers::NONE)], Modifiers::NONE);
    let pixel_first = pixel.view().2 - pixel_before.2;
    let reference_first = reference.view().2 - reference_before.2;
    pixel.settle();
    reference.settle();
    let pixel_distance = pixel.view().2 - pixel_before.2;
    let reference_distance = reference.view().2 - reference_before.2;
    assert!(reference_first > 0.0 && reference_distance > 0.0, "the gain-1 reference must move: {reference_first}, {reference_distance}");
    assert!((pixel_first - reference_first).abs() < 0.5, "the first pixel-wheel frame keeps base speed: {pixel_first} vs {reference_first}");
    assert!((pixel_distance - reference_distance).abs() < 0.5, "the settled pixel wheel keeps base speed: {pixel_distance} vs {reference_distance}");
}

/// #3218 review: `Move` events inside an open finger gesture keep the gain, and after `End`
/// a bare `Move` is a pixel-only wheel at base speed again.
#[cfg(target_os = "linux")]
#[test]
fn linux_finger_moves_keep_the_gain_until_the_gesture_ends() {
    let mut c = Canvas::new(false);
    let mut reference = Canvas::new(false);

    let before = c.view();
    let reference_before = reference.view();
    c.frame(finger(-6.0), Modifiers::NONE);
    reference.frame(vec![wheel_from(MouseWheelSource::Wheel, MouseWheelUnit::Point, -6.0, Modifiers::NONE)], Modifiers::NONE);
    let first = c.view().2 - before.2;
    let reference_first = reference.view().2 - reference_before.2;

    // The same finger gesture continues: another `Move` while the gesture is open.
    let before = c.view();
    c.frame(vec![wheel(MouseWheelUnit::Point, -6.0, Modifiers::NONE)], Modifiers::NONE);
    let second = c.view().2 - before.2;

    // `End` closes the gesture; the next bare `Move` is a pixel-only wheel.
    c.frame(vec![wheel_phase(MouseWheelSource::Unknown, MouseWheelUnit::Point, 0.0, Modifiers::NONE, TouchPhase::End)], Modifiers::NONE);
    let before = c.view();
    c.frame(vec![wheel(MouseWheelUnit::Point, -6.0, Modifiers::NONE)], Modifiers::NONE);
    let after_end = c.view().2 - before.2;

    assert!(reference_first > 0.0, "the gain-1 reference must move: {reference_first}");
    assert!((first - 4.0 * reference_first).abs() < 0.5, "the gesture start keeps the gain: {first} vs {reference_first}");
    assert!((second - 4.0 * reference_first).abs() < 0.5, "moves inside the gesture keep the gain: {second} vs {reference_first}");
    assert!((after_end - reference_first).abs() < 0.5, "after End the pixel wheel is at base speed: {after_end} vs {reference_first}");
}

#[test]
fn on_a_wheel_zooms_about_the_pointer_and_cmd_or_ctrl_wheel_scrolls() {
    let mut c = Canvas::new(true);
    let (a, b, (at, after)) = c.gesture(wheel(MouseWheelUnit::Line, 3.0, Modifiers::NONE), Modifiers::NONE);
    assert!(b.0 > a.0 * 1.05, "zoomed in: {a:?} → {b:?}");
    assert!((at - after).length() < 0.5, "about the pointer: {at:?} → {after:?}");
    let (a, b, _) = c.gesture(wheel(MouseWheelUnit::Line, -3.0, Modifiers::NONE), Modifiers::NONE);
    assert!(b.0 < a.0 / 1.05, "zoomed out: {a:?} → {b:?}");
    let (a, b, _) = c.gesture(wheel(MouseWheelUnit::Line, -3.0, Modifiers::COMMAND), Modifiers::COMMAND);
    assert!((b.0 - a.0).abs() < 1e-9 && b.2 > a.2 + 1.0 && (b.1 - a.1).abs() < 1e-9, "scrolled down: {a:?} → {b:?}");
    let (a, b, _) = c.gesture(wheel(MouseWheelUnit::Line, -3.0, Modifiers::SHIFT), Modifiers::SHIFT);
    assert!((b.0 - a.0).abs() < 1e-9 && b.1 > a.1 + 1.0 && (b.2 - a.2).abs() < 1e-9, "scrolled sideways: {a:?} → {b:?}");
}

#[test]
fn on_trackpads_and_pinches_are_unchanged() {
    let mut c = Canvas::new(true);
    // A trackpad says so in its source (on Linux, a finger gesture says so with a `Start`
    // phase; a bare point `Move` is a pixel-only mouse wheel there).
    let (a, b, _) = c.gesture(wheel_from(MouseWheelSource::Trackpad, MouseWheelUnit::Point, -6.0, Modifiers::NONE), Modifiers::NONE);
    assert!((b.0 - a.0).abs() < 1e-9 && b.2 > a.2, "two fingers pan: {a:?} → {b:?}");
    let (a, b, _) = c.gesture(wheel_from(MouseWheelSource::Trackpad, MouseWheelUnit::Point, 6.0, Modifiers::COMMAND), Modifiers::COMMAND);
    assert!(b.0 > a.0, "Cmd/Ctrl+two fingers zoom: {a:?} → {b:?}");
    // A pinch right after a mouse wheel is still a pinch.
    c.gesture(wheel(MouseWheelUnit::Line, 1.0, Modifiers::NONE), Modifiers::NONE);
    let (a, b, _) = c.gesture(Event::Zoom(1.5), Modifiers::NONE);
    assert!((b.0 / a.0 - 1.5).abs() < 1e-3, "pinch: {a:?} → {b:?}");
}

#[test]
fn which_scrolls_count_as_a_mouse_wheel() {
    assert!(is_mouse_wheel(MouseWheelSource::Wheel, MouseWheelUnit::Point));
    assert!(is_mouse_wheel(MouseWheelSource::Unknown, MouseWheelUnit::Line));
    assert!(is_mouse_wheel(MouseWheelSource::Unknown, MouseWheelUnit::Page));
    assert!(!is_mouse_wheel(MouseWheelSource::Unknown, MouseWheelUnit::Point));
    assert!(!is_mouse_wheel(MouseWheelSource::Trackpad, MouseWheelUnit::Line));
    assert!(!is_mouse_wheel(MouseWheelSource::Momentum, MouseWheelUnit::Point));
}

#[test]
fn the_swap_keeps_egui_rates() {
    let speed = 1.0 / 200.0;
    // Cmd/Ctrl+wheel: egui's zoom back into the scroll it came from.
    let (s, z) = swap_wheel(Vec2::ZERO, (speed * 40.0f32).exp(), false, speed);
    assert!((s.y - 40.0).abs() < 1e-3 && s.x == 0.0 && z == 1.0);
    // A plain wheel: the zoom egui gives Cmd/Ctrl+wheel.
    let (s, z) = swap_wheel(vec2(0.0, 40.0), 1.0, false, speed);
    assert!(s == Vec2::ZERO && (z - (speed * 40.0f32).exp()).abs() < 1e-6);
    // Shift+wheel and nothing at all are left alone.
    assert_eq!(swap_wheel(vec2(40.0, 0.0), 1.0, true, speed), (vec2(40.0, 0.0), 1.0));
    assert_eq!(swap_wheel(Vec2::ZERO, 1.0, false, speed), (Vec2::ZERO, 1.0));
}

#[test]
fn invert_zoom_reverses_cmd_or_ctrl_wheel_by_the_same_factor() {
    for mods in [Modifiers::COMMAND, Modifiers::CTRL] {
        let (mut off, mut on) = (Canvas::with_invert(false, false), Canvas::with_invert(false, true));
        let (a, b, _) = off.gesture(wheel(MouseWheelUnit::Line, 3.0, mods), mods);
        let (c, d, _) = on.gesture(wheel(MouseWheelUnit::Line, 3.0, mods), mods);
        assert!(b.0 > a.0 * 1.05, "{mods:?} off zooms in: {a:?} -> {b:?}");
        assert!(d.0 < c.0 / 1.05, "{mods:?} on zooms out: {c:?} -> {d:?}");
        assert!(((b.0 / a.0) * (d.0 / c.0) - 1.0).abs() < 1e-3, "{mods:?} by the same factor");
    }
}

#[test]
fn invert_zoom_reverses_a_plain_mouse_wheel_with_scroll_wheel_zoom_on() {
    let (mut off, mut on) = (Canvas::with_invert(true, false), Canvas::with_invert(true, true));
    let (a, b, _) = off.gesture(wheel(MouseWheelUnit::Line, 3.0, Modifiers::NONE), Modifiers::NONE);
    let (c, d, _) = on.gesture(wheel(MouseWheelUnit::Line, 3.0, Modifiers::NONE), Modifiers::NONE);
    assert!(b.0 > a.0 * 1.05, "off zooms in: {a:?} -> {b:?}");
    assert!(d.0 < c.0 / 1.05, "on zooms out: {c:?} -> {d:?}");
    assert!(((b.0 / a.0) * (d.0 / c.0) - 1.0).abs() < 1e-3, "by the same factor");
}

/// Panning is never inverted: the scroll vector is the same with the preference on and off.
#[test]
fn invert_zoom_leaves_panning_unchanged() {
    // (Scroll wheel zoom, modifiers): a plain wheel without it, Cmd/Ctrl+wheel with it, Shift+wheel.
    for (swz, mods) in [(false, Modifiers::NONE), (true, Modifiers::COMMAND), (true, Modifiers::CTRL), (true, Modifiers::SHIFT)] {
        let (mut off, mut on) = (Canvas::with_invert(swz, false), Canvas::with_invert(swz, true));
        let (a, b, _) = off.gesture(wheel(MouseWheelUnit::Line, -3.0, mods), mods);
        let (c, d, _) = on.gesture(wheel(MouseWheelUnit::Line, -3.0, mods), mods);
        assert!((b.0 - a.0).abs() < 1e-9 && (d.0 - c.0).abs() < 1e-9, "{mods:?} no zoom");
        assert!(b.1 != a.1 || b.2 != a.2, "{mods:?} off pans: {a:?} -> {b:?}");
        assert!(
            ((b.1 - a.1) - (d.1 - c.1)).abs() < 1e-9 && ((b.2 - a.2) - (d.2 - c.2)).abs() < 1e-9,
            "{mods:?} same pan: {a:?} -> {b:?} vs {c:?} -> {d:?}"
        );
    }
}

#[test]
fn a_pinch_zooms_the_same_with_invert_zoom_on_and_off() {
    for (swz, invert, factor) in
        [(false, false, 1.5), (false, true, 1.5), (true, false, 1.5), (true, true, 1.5), (true, true, 0.5), (false, true, 0.5)]
    {
        let mut c = Canvas::with_invert(swz, invert);
        let (a, b, _) = c.gesture(Event::Zoom(factor), Modifiers::NONE);
        assert!((b.0 / a.0 - f64::from(factor)).abs() < 1e-3, "scroll wheel zoom {swz}, invert {invert}, x{factor}: {a:?} -> {b:?}");
    }
}

#[test]
fn the_inverted_factor_is_the_reciprocal_and_guards_bad_values() {
    assert!((invert_zoom_factor(2.0) - 0.5).abs() < 1e-6);
    assert_eq!(invert_zoom_factor(1.0), 1.0);
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let r = invert_zoom_factor(bad);
        assert!(r == bad || (r.is_nan() && bad.is_nan()), "{bad} left alone");
    }
}
