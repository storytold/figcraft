//! Which pointer events bring pen pressure to the canvas.

use crate::pen::pressure;

#[test]
fn a_pen_reports_its_pressure() {
    assert_eq!(pressure("pen", 0.3), Some(0.3));
    assert_eq!(pressure("pen", 1.0), Some(1.0));
    assert_eq!(pressure("pen", 0.01), Some(0.01));
    assert_eq!(pressure("pen", 1.4), Some(1.0), "clamped to 1");
}

#[test]
fn a_pen_with_no_real_pressure_reports_none() {
    assert_eq!(pressure("pen", 0.0), None, "in the air");
    assert_eq!(pressure("pen", 0.5), None, "pressed, without a pressure sensor");
    assert_eq!(pressure("pen", -0.2), None);
    assert_eq!(pressure("pen", f32::NAN), None);
    assert_eq!(pressure("pen", f32::INFINITY), None);
}

#[test]
fn a_mouse_and_a_finger_report_none() {
    // A pressed mouse reports 0.5, a finger its touch's force, which the touch event brings itself.
    for p in [0.0, 0.3, 0.5, 1.0] {
        assert_eq!(pressure("mouse", p), None);
        assert_eq!(pressure("touch", p), None);
        assert_eq!(pressure("", p), None, "an unknown pointer");
    }
}
