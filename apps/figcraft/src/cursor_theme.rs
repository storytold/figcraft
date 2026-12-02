//! Linux Wayland without a loadable cursor theme (#1578).
//!
//! Without the compositor's cursor-shape protocol (GNOME 46 and others), winit draws the pointer
//! from an Xcursor theme itself. When no theme can be found (a Flatpak sandbox that can't see the
//! host's themes, a dangling `default` theme), winit never sets a pointer and the compositor's
//! stays, until the canvas hides it under a drawn cursor (the rotate arrows, the crosshair). Then
//! it never comes back: the canvas keeps the system pointer visible there instead.

/// Is this a Wayland session where winit can't load the arrow from the cursor theme?
#[cfg(target_os = "linux")]
pub fn missing() -> bool {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty());
    if var("WAYLAND_DISPLAY").is_none() && var("WAYLAND_SOCKET").is_none() {
        return false;
    }
    // The lookup winit's Wayland pointer makes (wayland-cursor over xcursor), for its arrow's names.
    let name = var("XCURSOR_THEME").and_then(|t| t.into_string().ok()).unwrap_or_else(|| "default".into());
    let theme = xcursor::CursorTheme::load(&name);
    let missing = theme.load_icon("default").is_none() && theme.load_icon("left_ptr").is_none();
    if missing {
        log::warn!("no cursor theme \"{name}\" found: the canvas keeps the system pointer visible beside its drawn cursors");
    }
    missing
}

/// Elsewhere the system pointer always comes back.
#[cfg(not(target_os = "linux"))]
pub fn missing() -> bool {
    false
}
