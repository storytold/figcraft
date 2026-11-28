//! The browser version leaves camera raw development out (#2720); native builds keep all of it.
//! These run natively, so they check the desktop side of the switch and the wording the browser
//! version shows.

use crate::raw;

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn native_builds_open_every_camera_raw_extension() {
    const { assert!(raw::SUPPORTED) };
    assert_eq!(raw::openable_extensions(), raw::EXTENSIONS);
    assert!(raw::openable_extensions().iter().all(|e| raw::is_extension(e)));
}

#[test]
fn the_browser_refusal_points_at_the_desktop_app() {
    let message = raw::unavailable().to_string();
    assert!(message.contains("camera raw"), "{message}");
    assert!(message.contains("desktop app"), "{message}");
}
