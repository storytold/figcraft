//! Linux Wayland without a loadable cursor theme (#1578).
//!
//! Without the compositor's cursor-shape protocol (GNOME 46 and others), winit draws the pointer
//! from an Xcursor theme itself. When the theme can't give the cursor winit asks for (no theme in
//! a Flatpak sandbox that can't see the host's, a dangling `default` theme, an old theme without
//! `move`), winit sets nothing and the pointer stays as it was, so once the canvas hides it under
//! a drawn cursor (the rotate arrows, the crosshair) it doesn't come back. There the canvas keeps
//! the system pointer visible instead.

/// Is this a Wayland session where winit can't load every system cursor the canvas returns to
/// after hiding the pointer?
#[cfg(target_os = "linux")]
pub fn missing() -> bool {
    // The lookup winit's Wayland pointer makes (wayland-cursor over xcursor).
    let missing = missing_with(
        |n| std::env::var_os(n),
        |name| {
            let theme = xcursor::CursorTheme::load(name);
            // A file that doesn't parse fails in winit too.
            move |icon: &str| theme.load_icon(icon).and_then(|p| std::fs::read(p).ok()).is_some_and(|d| xcursor::parser::parse_xcursor(&d).is_some())
        },
    );
    if missing {
        log::warn!("the cursor theme lacks system cursors: the canvas keeps the system pointer visible beside its drawn cursors");
    }
    missing
}

/// Elsewhere the system pointer always comes back.
#[cfg(not(target_os = "linux"))]
pub fn missing() -> bool {
    false
}

/// [`missing`], from the environment `var` and `theme(name)`, which tells whether the theme
/// `name` has a cursor file.
#[cfg(target_os = "linux")]
fn missing_with<F: Fn(&str) -> bool>(var: impl Fn(&str) -> Option<std::ffi::OsString>, theme: impl FnOnce(&str) -> F) -> bool {
    use winit::window::CursorIcon as C;
    // Every system cursor the interface asks for (egui's, as egui-winit names them), the frame's
    // edge strips' eight resize arrows among them.
    const ASKED: [C; 23] = [
        C::Default,
        C::Move,
        C::EwResize,
        C::NsResize,
        C::NwseResize,
        C::NeswResize,
        C::Grab,
        C::Grabbing,
        C::Text,
        C::Copy,
        C::Pointer,
        C::NotAllowed,
        C::ZoomIn,
        C::ZoomOut,
        C::Crosshair,
        C::NResize,
        C::SResize,
        C::EResize,
        C::WResize,
        C::NeResize,
        C::NwResize,
        C::SeResize,
        C::SwResize,
    ];
    let var = |n: &str| var(n).filter(|v| !v.is_empty());
    if var("WAYLAND_DISPLAY").is_none() && var("WAYLAND_SOCKET").is_none() {
        return false;
    }
    let name = var("XCURSOR_THEME").and_then(|t| t.into_string().ok()).unwrap_or_else(|| "default".into());
    let has = theme(&name);
    // winit tries each cursor's name, then its aliases.
    !ASKED.iter().all(|c| std::iter::once(c.name()).chain(c.alt_names().iter().copied()).any(&has))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::missing_with;
    use std::ffi::OsString;

    fn wayland(n: &str) -> Option<OsString> {
        (n == "WAYLAND_DISPLAY").then(|| "wayland-0".into())
    }

    #[test]
    fn the_pointer_hides_only_where_every_cursor_it_returns_to_loads() {
        let full = |_: &str| |_: &str| true;
        assert!(!missing_with(wayland, full), "a full theme");
        assert!(missing_with(wayland, |_: &str| |_: &str| false), "no theme");
        // An old theme with `fleur` but no `move` (which has no alias winit tries).
        assert!(missing_with(wayland, |_: &str| |i: &str| i != "move"), "a theme without move");
        assert!(!missing_with(wayland, |_: &str| |i: &str| i != "default"), "the arrow by its alias");
        assert!(!missing_with(|_| None, |_: &str| |_: &str| false), "not Wayland");
    }
}
