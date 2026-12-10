//! Holding Shift while the app starts does what `--fresh` does: the Home screen opens without the
//! windows and tabs from last time, which stay on offer (`session.restore`, Restore last session).
//!
//! The key is read once, before the first window opens: on Windows from the keyboard's state now,
//! on macOS from the current modifier flags and on X11 from the pointer's modifier state on the
//! root window. Where the state can't be read (Wayland, which tells a client its keys only once
//! one of its windows has focus) the start is as it would be without the key.

/// Does this run start without the last session? `--fresh` does; otherwise Shift held as it starts
/// does. `shift` is asked only without `--fresh`, and says `None` where the key can't be read.
pub fn starts_fresh(fresh: bool, shift: impl FnOnce() -> Option<bool>) -> bool {
    if fresh {
        return true;
    }
    let held = shift() == Some(true);
    if held {
        log::info!("Shift held at start: opening the Home screen without the last session");
    }
    held
}

/// Is Shift held now? `None` where this system can't tell.
#[cfg(target_os = "windows")]
pub fn shift_held() -> Option<bool> {
    Some(winsafe::GetAsyncKeyState(winsafe::co::VK::SHIFT))
}

/// Is Shift held now? `None` where this system can't tell.
#[cfg(target_os = "macos")]
pub fn shift_held() -> Option<bool> {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags};
    Some(NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Shift))
}

/// Is Shift held now? `None` where this system can't tell: on Wayland, and when the X server
/// can't be asked.
#[cfg(target_os = "linux")]
pub fn shift_held() -> Option<bool> {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    // winit opens the window on Wayland when either is set; XWayland knows the keys only while one
    // of its own windows has focus, so its answer would be no answer.
    if var("WAYLAND_DISPLAY").is_some() || var("WAYLAND_SOCKET").is_some() {
        return None;
    }
    crate::xwayland_pen::x11_shift_held(&var("DISPLAY")?)
}

/// Is Shift held now? `None` where this system can't tell.
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn shift_held() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::starts_fresh;

    #[test]
    fn shift_held_at_start_starts_fresh_as_the_flag_does() {
        assert!(starts_fresh(false, || Some(true)), "Shift held");
        assert!(!starts_fresh(false, || Some(false)), "Shift not held");
        assert!(!starts_fresh(false, || None), "where the key can't be read, nothing changes");
        assert!(starts_fresh(true, || None), "--fresh alone");
        assert!(starts_fresh(true, || panic!("the key is read only without --fresh")), "--fresh doesn't read the key");
    }

    #[test]
    fn the_key_is_read_once() {
        let mut reads = 0;
        starts_fresh(false, || {
            reads += 1;
            Some(false)
        });
        assert_eq!(reads, 1);
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn windows_and_macos_can_tell_whether_shift_is_held() {
        assert!(super::shift_held().is_some());
    }
}
