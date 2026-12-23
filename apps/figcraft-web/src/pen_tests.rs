//! Which pointer events bring pen pressure to the canvas.

use crate::pen::Phase::{Down, End, Move};
use crate::pen::{PenPressure, Phase};

/// The pressures a sequence of `(pointer type, phase, pressure)` events reports.
fn run(events: &[(&str, Phase, f32)]) -> Vec<Option<f32>> {
    let mut press = PenPressure::default();
    events.iter().map(|(t, phase, p)| press.event(t, *phase, *p)).collect()
}

/// What waits for the next frame after `events`.
fn pending(events: &[(&str, Phase, f32)]) -> Option<f32> {
    let mut press = PenPressure::default();
    for (t, phase, p) in events {
        press.event(t, *phase, *p);
    }
    press.take()
}

#[test]
fn a_pen_reports_its_pressure() {
    assert_eq!(run(&[("pen", Down, 0.3), ("pen", Move, 1.0), ("pen", Move, 0.01)]), [Some(0.3), Some(1.0), Some(0.01)]);
    assert_eq!(run(&[("pen", Down, 1.4)]), [Some(1.0)], "clamped to 1");
    assert_eq!(pending(&[("pen", Down, 0.3), ("pen", Move, 0.8)]), Some(0.8), "the latest waits for the frame");
}

#[test]
fn a_frame_takes_the_pressure_once() {
    let mut press = PenPressure::default();
    press.event("pen", Down, 0.4);
    assert_eq!(press.take(), Some(0.4));
    assert_eq!(press.take(), None);
}

#[test]
fn a_pressure_sensitive_pen_keeps_0_5_along_its_press() {
    let pressures = run(&[("pen", Down, 0.3), ("pen", Move, 0.4), ("pen", Move, 0.5), ("pen", Move, 0.6), ("pen", Move, 0.5)]);
    assert_eq!(pressures, [Some(0.3), Some(0.4), Some(0.5), Some(0.6), Some(0.5)]);
}

#[test]
fn a_pen_with_no_real_pressure_reports_none() {
    assert_eq!(run(&[("pen", Move, 0.0)]), [None], "in the air");
    assert_eq!(run(&[("pen", Down, 0.5), ("pen", Move, 0.5), ("pen", Move, 0.5)]), [None, None, None], "pressed, without a pressure sensor");
    assert_eq!(run(&[("pen", Down, 0.5), ("pen", Move, 0.0), ("pen", Move, 0.5)]), [None, None, None], "0 before any real pressure");
    assert_eq!(run(&[("pen", Down, -0.2), ("pen", Move, f32::NAN), ("pen", Move, f32::INFINITY)]), [None, None, None]);
}

#[test]
fn a_pressure_sensitive_pen_tapers_to_zero_while_pressed() {
    assert_eq!(run(&[("pen", Down, 0.6), ("pen", Move, 0.2), ("pen", Move, 0.0)]), [Some(0.6), Some(0.2), Some(0.0)]);
    assert_eq!(pending(&[("pen", Down, 0.6), ("pen", Move, 0.0)]), Some(0.0), "a real zero waits for the frame");
    // Once the pen lifts, 0 is the air again.
    assert_eq!(run(&[("pen", Down, 0.6), ("pen", End, 0.0), ("pen", Move, 0.0)]), [Some(0.6), None, None]);
}

#[test]
fn the_release_keeps_the_last_pressure_for_its_frame() {
    // A move and the release between two frames: the frame that ends the stroke takes the move's.
    assert_eq!(pending(&[("pen", Down, 0.2), ("pen", Move, 0.9), ("pen", End, 0.0)]), Some(0.9));
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", End, 0.0)]), Some(0.8), "cancelled or released");
}

#[test]
fn a_new_press_starts_afresh() {
    // A pressure-sensitive press, then a press of a pen reporting only 0.5.
    assert_eq!(run(&[("pen", Down, 0.7), ("pen", Move, 0.5), ("pen", Down, 0.5), ("pen", Move, 0.5)]), [Some(0.7), Some(0.5), None, None]);
    // A mouse in between ends the pen's press too.
    assert_eq!(run(&[("pen", Down, 0.7), ("mouse", Move, 0.0), ("pen", Move, 0.5)]), [Some(0.7), None, None]);
}

#[test]
fn pen_pressure_waiting_for_a_frame_never_reaches_a_mouse_press() {
    // A pen press, then a mouse press before the frame took the pen's pressure.
    assert_eq!(pending(&[("pen", Down, 0.8), ("mouse", Down, 0.5)]), None);
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", Move, 0.9), ("mouse", Down, 0.5), ("mouse", Move, 0.5)]), None);
    // Nor a press after the pen's press was cancelled or ended.
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", End, 0.0), ("mouse", Down, 0.5)]), None);
    assert_eq!(pending(&[("pen", Down, 0.8), ("pen", End, 0.0), ("pen", Down, 0.5)]), None, "a new pen press");
    // A finger's press clears it too: its force comes with its touch.
    assert_eq!(pending(&[("pen", Down, 0.8), ("touch", Down, 0.3)]), None);
}

#[test]
fn a_mouse_and_a_finger_report_none() {
    // A pressed mouse reports 0.5, a finger its touch's force, which the touch event brings itself.
    for p in [0.0, 0.3, 0.5, 1.0] {
        for phase in [Down, Move, End] {
            assert_eq!(run(&[("mouse", phase, p)]), [None]);
            assert_eq!(run(&[("touch", phase, p)]), [None]);
            assert_eq!(run(&[("", phase, p)]), [None], "an unknown pointer");
            assert_eq!(pending(&[("mouse", phase, p), ("touch", phase, p)]), None);
        }
    }
}
