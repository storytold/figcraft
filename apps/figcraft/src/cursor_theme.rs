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
    // `connect_to_env` would take over an inherited socket that winit needs.
    let missing = missing_with(|n| std::env::var_os(n), theme_has)
        && (std::env::var_os("WAYLAND_SOCKET").is_some() || !shapes_offered(|| wayland_client::Connection::connect_to_env().ok()));
    if missing {
        log::warn!("the cursor theme lacks system cursors: the canvas keeps the system pointer visible beside its drawn cursors");
    }
    missing
}

/// Whether the installed theme `name` has a cursor file winit can show for each icon name.
#[cfg(target_os = "linux")]
fn theme_has(name: &str) -> impl Fn(&str) -> bool + use<> {
    let theme = xcursor::CursorTheme::load(name);
    move |icon| {
        theme
            .load_icon(icon)
            .and_then(|p| match std::fs::read(&p) {
                Ok(data) => Some(data),
                Err(error) => {
                    log::debug!("cursor theme: can't read {}: {error}", p.display());
                    None
                }
            })
            .is_some_and(|d| usable(&d))
    }
}

/// Can winit show the cursor file `data`? One that doesn't parse fails there too, and one with no
/// image panics in wayland-cursor's nearest-size pick.
#[cfg(target_os = "linux")]
fn usable(data: &[u8]) -> bool {
    xcursor::parser::parse_xcursor(data).is_some_and(|images| !images.is_empty())
}

/// Does the compositor offer the cursor-shape protocol (`wp_cursor_shape_manager_v1`)? Then winit
/// names each cursor to the compositor and never loads the theme. Read on a fresh connection from
/// `connect`, as craft-window's decoration probe does; `false` when it can't tell within 500 ms.
#[cfg(target_os = "linux")]
fn shapes_offered(connect: impl FnOnce() -> Option<wayland_client::Connection> + Send + 'static) -> bool {
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::{Event, WlRegistry};
    use wayland_client::{Connection, Dispatch, QueueHandle};

    /// The registry roundtrip needs a `Dispatch`, but no event carries state here.
    struct Registry;
    impl Dispatch<WlRegistry, GlobalListContents> for Registry {
        fn event(_: &mut Self, _: &WlRegistry, _: Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let probe = move || {
        let offered = connect()
            .and_then(|conn| registry_queue_init::<Registry>(&conn).ok())
            .is_some_and(|(globals, _)| globals.contents().with_list(|list| list.iter().any(|g| g.interface == "wp_cursor_shape_manager_v1")));
        let _ = send.send(offered);
    };
    // A stalled compositor mustn't hold up startup.
    std::thread::Builder::new().name("cursor-shape-probe".into()).spawn(probe).is_ok()
        && match receive.recv_timeout(std::time::Duration::from_millis(500)) {
            Ok(offered) => offered,
            Err(error) => {
                log::debug!("cursor-shape probe gave no answer: {error}");
                false
            }
        }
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
    use super::{missing_with, shapes_offered, theme_has, usable};
    use std::ffi::OsString;
    use std::os::unix::net::UnixStream;
    use wayland_client::Connection;

    #[test]
    fn a_theme_that_isnt_installed_has_no_cursors() {
        assert!(!theme_has("figcraft-no-such-cursor-theme")("default"));
    }

    #[test]
    fn a_compositor_that_doesnt_answer_offers_no_cursor_shapes() {
        assert!(!shapes_offered(|| None), "no compositor");
        let (ours, theirs) = UnixStream::pair().expect("socket pair");
        drop(theirs);
        assert!(!shapes_offered(|| Connection::from_socket(ours).ok()), "a closed connection");
        // A compositor that never replies mustn't hold up startup.
        let (ours, _silent) = UnixStream::pair().expect("socket pair");
        assert!(!shapes_offered(|| Connection::from_socket(ours).ok()), "a stalled compositor");
    }

    #[test]
    fn a_cursor_file_without_an_image_isnt_usable() {
        // A valid header ("Xcur", header size, version) with an empty table of contents.
        let empty = [b"Xcur".as_slice(), &16u32.to_le_bytes(), &0x1_0000u32.to_le_bytes(), &0u32.to_le_bytes()].concat();
        assert!(xcursor::parser::parse_xcursor(&empty).is_some(), "it parses");
        assert!(!usable(&empty), "but has nothing to show");
        assert!(!usable(b"not a cursor"), "garbage");
    }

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
