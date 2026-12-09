//! Which pointer events bring pen pressure to the canvas.

use crate::pen::PenPressure;

/// The pressures a sequence of `(pointer type, down, pressure)` events hands over.
fn run(events: &[(&str, bool, f32)]) -> Vec<Option<f32>> {
    let mut press = PenPressure::default();
    events.iter().map(|(t, down, p)| press.event(t, *down, *p)).collect()
}

#[test]
fn a_pen_reports_its_pressure() {
    assert_eq!(run(&[("pen", true, 0.3), ("pen", false, 1.0), ("pen", false, 0.01)]), [Some(0.3), Some(1.0), Some(0.01)]);
    assert_eq!(run(&[("pen", true, 1.4)]), [Some(1.0)], "clamped to 1");
}

#[test]
fn a_pressure_sensitive_pen_keeps_0_5_along_its_press() {
    let pressures = run(&[("pen", true, 0.3), ("pen", false, 0.4), ("pen", false, 0.5), ("pen", false, 0.6), ("pen", false, 0.5)]);
    assert_eq!(pressures, [Some(0.3), Some(0.4), Some(0.5), Some(0.6), Some(0.5)]);
}

#[test]
fn a_pen_with_no_real_pressure_reports_none() {
    assert_eq!(run(&[("pen", false, 0.0)]), [None], "in the air");
    assert_eq!(run(&[("pen", true, 0.5), ("pen", false, 0.5), ("pen", false, 0.5)]), [None, None, None], "pressed, without a pressure sensor");
    assert_eq!(run(&[("pen", true, -0.2), ("pen", false, f32::NAN), ("pen", false, f32::INFINITY)]), [None, None, None]);
}

#[test]
fn a_new_press_starts_afresh() {
    // A pressure-sensitive press, then a press of a pen reporting only 0.5.
    assert_eq!(run(&[("pen", true, 0.7), ("pen", false, 0.5), ("pen", true, 0.5), ("pen", false, 0.5)]), [Some(0.7), Some(0.5), None, None]);
    // A mouse in between ends the pen's press too.
    assert_eq!(run(&[("pen", true, 0.7), ("mouse", false, 0.0), ("pen", false, 0.5)]), [Some(0.7), None, None]);
}

#[test]
fn a_mouse_and_a_finger_report_none() {
    // A pressed mouse reports 0.5, a finger its touch's force, which the touch event brings itself.
    for p in [0.0, 0.3, 0.5, 1.0] {
        for down in [true, false] {
            assert_eq!(run(&[("mouse", down, p)]), [None]);
            assert_eq!(run(&[("touch", down, p)]), [None]);
            assert_eq!(run(&[("", down, p)]), [None], "an unknown pointer");
        }
    }
}
