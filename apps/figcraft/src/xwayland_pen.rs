//! A pen on a Wayland desktop opens the window through XWayland (#1180).
//!
//! Wayland compositors give a pen only to clients that bind the tablet protocol (`zwp_tablet_v2`),
//! which winit 0.30 doesn't, and GNOME's Mutter and KWin (since Plasma 6.3) don't turn the pen into
//! pointer input for such a client: the pen moves the compositor's cursor but the window gets no
//! motion or presses. XWayland binds the protocol and hands the pen to X11 windows as a pointer, so
//! with a pen attached as the app starts, the window opens there. `FIGCRAFT_NATIVE_WAYLAND=1` keeps
//! native Wayland.
//!
//! Adapted from TextureCraft's `apps/texturecraft/src/xwayland_pen.rs` (storytold/texturecraft, itself
//! from PhotoCraft's `tablet.rs` and `linux_libs.rs`; MIT OR Apache-2.0), with the X socket read
//! through the standard library. See the repository's NOTICE.
//!
//! The same connection answers whether Shift is held as the app starts on X11
//! ([`x11_shift_held`], `crate::start_shift`).

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use x11rb_protocol::connect::Connect;
use x11rb_protocol::protocol::xproto::Setup;
use x11rb_protocol::xauth::{Family, get_auth};

/// Set (and not `0`) to keep native Wayland with a pen attached
const NATIVE_WAYLAND_VARIABLE: &str = "FIGCRAFT_NATIVE_WAYLAND";

/// `BTN_TOOL_PEN` (linux/input-event-codes.h): the key a tablet's stylus, a pen display's or a
/// pen-enabled touchscreen's pen reports
const BTN_TOOL_PEN: u32 = 0x140;

/// `ABS_X` and `ABS_Y` (linux/input-event-codes.h): the absolute axes every pen reports
const ABS_X: u32 = 0x00;
const ABS_Y: u32 = 0x01;

/// What winit 0.30 loads at run time for an X11 window: Xlib, Xlib-xcb, xcb, Xcursor, XInput2 and
/// xkbcommon with its X11 part
const X11_LIBRARIES: &[&str] =
    &["libX11.so.6", "libX11-xcb.so.1", "libxcb.so.1", "libXcursor.so.1", "libXi.so.6", "libxkbcommon.so.0", "libxkbcommon-x11.so.0"];

/// How long the X server may take to accept a client before the window stays on Wayland
const X11_SETUP_TIMEOUT: Duration = Duration::from_secs(1);

/// Whether the window opens through XWayland: a pen is attached on a Wayland desktop, and XWayland
/// has the libraries winit loads and accepts an X11 client.
pub fn opens_through_xwayland() -> bool {
    let var = |name: &str| std::env::var(name).ok();
    let pen = || std::fs::read_to_string("/proc/bus/input/devices").is_ok_and(|devices| has_pen(&devices));
    let opens = pen_needs_xwayland(var, pen, |display| x11_libraries_available() && x_server_accepts(display));
    if opens {
        log::info!("pen found: opening the window through XWayland, where the pen works ({NATIVE_WAYLAND_VARIABLE}=1 keeps Wayland)");
    }
    opens
}

/// [`opens_through_xwayland`]'s decision. winit picks Wayland when `WAYLAND_DISPLAY` or
/// `WAYLAND_SOCKET` is set; XWayland needs `DISPLAY`. The system probes run only on Wayland.
fn pen_needs_xwayland(var: impl Fn(&str) -> Option<String>, pen: impl FnOnce() -> bool, xwayland_ready: impl FnOnce(&str) -> bool) -> bool {
    let set = |name: &str| var(name).is_some_and(|value| !value.is_empty());
    let wayland = set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET");
    let keeps_wayland = var(NATIVE_WAYLAND_VARIABLE).is_some_and(|value| !value.is_empty() && value != "0");
    wayland && !keeps_wayland && var("DISPLAY").filter(|display| !display.is_empty()).is_some_and(|display| pen() && xwayland_ready(&display))
}

/// winit commits to the backend it is told to use, so X11 is chosen only once the X server has
/// accepted a client. The check runs on its own thread: connecting to a socket whose backlog is
/// full would block the start otherwise.
fn x_server_accepts(display: &str) -> bool {
    let Some((display_number, screen)) = local_display(display) else {
        return false;
    };
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("xwayland-probe".into()).spawn(move || {
        let accepted = connect_local_x_server(display_number).is_some_and(|socket| {
            let (name, data) = get_auth(Family::LOCAL, &auth_hostname(), display_number).ok().flatten().unwrap_or_default();
            let (setup, request) = Connect::with_authorization(name, data);
            exchange_x11_setup(socket, setup, &request, screen)
        });
        // The receiver is gone when the start stopped waiting: nothing to tell.
        let _ = sender.send(accepted);
    });
    if let Err(e) = spawned {
        log::warn!("xwayland probe: can't start the thread: {e}");
        return false;
    }
    receiver.recv_timeout(X11_SETUP_TIMEOUT + Duration::from_millis(250)).unwrap_or_else(|e| {
        log::info!("xwayland probe: the probe got no answer: {e}");
        false
    })
}

/// The host name Xauthority entries for local displays are keyed by: `XAUTHLOCALHOSTNAME`, else the
/// kernel's.
fn auth_hostname() -> Vec<u8> {
    std::env::var_os("XAUTHLOCALHOSTNAME").map(|name| name.into_encoded_bytes()).unwrap_or_else(|| {
        match std::fs::read_to_string("/proc/sys/kernel/hostname") {
            Ok(name) => name.trim().as_bytes().to_vec(),
            Err(e) => {
                log::info!("xwayland probe: can't read the host name: {e}");
                Vec::new()
            }
        }
    })
}

/// The display and screen of a local X server such as `:0`, `:0.0`, `unix:0` or `unix/:0`.
fn local_display(display: &str) -> Option<(u16, usize)> {
    let display = display.strip_prefix("unix/").unwrap_or(display);
    let local = display.strip_prefix(':').or_else(|| display.strip_prefix("unix:"))?;
    let (display_number, screen) = local.split_once('.').unwrap_or((local, "0"));
    Some((display_number.parse().ok()?, screen.parse().ok()?))
}

/// The local X server's socket: the abstract one first, as Xlib does on Linux, then the file.
fn connect_local_x_server(display_number: u16) -> Option<UnixStream> {
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::net::SocketAddr;

    let path = format!("/tmp/.X11-unix/X{display_number}");
    [SocketAddr::from_abstract_name(path.as_bytes()), SocketAddr::from_pathname(&path)]
        .into_iter()
        .find_map(|address| UnixStream::connect_addr(&address.ok()?).ok())
}

/// Send the connection setup and read the reply: accepted, with the screen `DISPLAY` names.
fn exchange_x11_setup(mut socket: UnixStream, setup: Connect, request: &[u8], screen: usize) -> bool {
    read_x11_setup(&mut socket, setup, request).is_some_and(|reply| screen < reply.roots.len())
}

/// Send the connection setup and read the reply, within [`X11_SETUP_TIMEOUT`]: the server's setup
/// when it accepted the client.
fn read_x11_setup(socket: &mut UnixStream, mut setup: Connect, request: &[u8]) -> Option<Setup> {
    let start = Instant::now();
    if socket.set_write_timeout(Some(X11_SETUP_TIMEOUT)).is_err() || socket.write_all(request).is_err() {
        return None;
    }
    while !setup.buffer().is_empty() {
        let remaining = X11_SETUP_TIMEOUT.saturating_sub(start.elapsed());
        if remaining.is_zero() || socket.set_read_timeout(Some(remaining)).is_err() {
            return None;
        }
        let received = socket.read(setup.buffer()).ok().filter(|&n| n > 0)?;
        if setup.advance(received) {
            break;
        }
    }
    setup.into_setup().ok()
}

/// How long asking an X server whether Shift is held may hold up the start
const SHIFT_QUERY_TIMEOUT: Duration = Duration::from_millis(500);

/// Is Shift held on the X server `display` names, as its pointer's modifier state on the screen's
/// root window says (`QueryPointer`)? `None` when the server can't be asked or doesn't answer in
/// time; the question runs on its own thread for that, as [`x_server_accepts`] does.
pub fn x11_shift_held(display: &str) -> Option<bool> {
    let (display_number, screen) = local_display(display)?;
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("x11-shift".into()).spawn(move || {
        let held = connect_local_x_server(display_number).and_then(|mut socket| {
            let (name, data) = get_auth(Family::LOCAL, &auth_hostname(), display_number).ok().flatten().unwrap_or_default();
            let (setup, request) = Connect::with_authorization(name, data);
            let root = read_x11_setup(&mut socket, setup, &request)?.roots.get(screen)?.root;
            query_shift(&mut socket, root)
        });
        // The receiver is gone when the start stopped waiting: nothing to tell.
        let _ = sender.send(held);
    });
    if let Err(e) = spawned {
        log::warn!("shift at start: can't start the thread: {e}");
        return None;
    }
    receiver.recv_timeout(SHIFT_QUERY_TIMEOUT).unwrap_or_else(|e| {
        log::info!("shift at start: the X server gave no answer: {e}");
        None
    })
}

/// Ask a set-up X connection for the pointer's state on `root`: is Shift among its modifiers?
fn query_shift(socket: &mut UnixStream, root: u32) -> Option<bool> {
    use x11rb_protocol::protocol::xproto::{KeyButMask, QueryPointerReply, QueryPointerRequest};
    use x11rb_protocol::x11_utils::TryParse as _;

    /// An X reply's fixed size; `QueryPointer`'s has nothing after it.
    const REPLY_BYTES: usize = 32;
    let (pieces, _) = QueryPointerRequest { window: root }.serialize();
    socket.set_read_timeout(Some(SHIFT_QUERY_TIMEOUT)).ok()?;
    socket.write_all(&pieces.concat()).ok()?;
    let mut reply = [0u8; REPLY_BYTES];
    socket.read_exact(&mut reply).ok()?;
    // An error (0) instead of the reply (1): no answer. No events were asked for, so none come first.
    if reply[0] != 1 {
        return None;
    }
    let (reply, _) = QueryPointerReply::try_parse(&reply).ok()?;
    Some(reply.mask.contains(KeyButMask::SHIFT))
}

/// Is a pen among the input devices `/proc/bus/input/devices` lists? A pen's `B: KEY=` bitmap has
/// `BTN_TOOL_PEN` and its `B: ABS=` bitmap has `ABS_X` and `ABS_Y`, as libinput asks of a tablet
/// tool. The key alone isn't enough: a virtual keyboard made with uinput claims every key code.
fn has_pen(devices: &str) -> bool {
    devices.split("\n\n").any(|device| {
        let bitmap = |name: &str| device.lines().find_map(|line| line.strip_prefix(name));
        bitmap("B: KEY=").is_some_and(|keys| bit_set(keys, BTN_TOOL_PEN))
            && bitmap("B: ABS=").is_some_and(|axes| bit_set(axes, ABS_X) && bit_set(axes, ABS_Y))
    })
}

/// Bit `bit` of a `/proc/bus/input/devices` bitmap: hex words of the kernel's `long`, most
/// significant first. Short or malformed bitmaps have no bits set.
fn bit_set(bitmap: &str, bit: u32) -> bool {
    let word_bits = usize::BITS;
    let word = usize::try_from(bit / word_bits).unwrap_or(usize::MAX);
    bitmap
        .split_whitespace()
        .rev()
        .nth(word)
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .is_some_and(|value| (value >> (bit % word_bits)) & 1 == 1)
}

/// Are the libraries an X11 window needs installed? The linker cache (`ldconfig -p`) or the usual
/// library directories must list each; one that can't be found counts as missing.
fn x11_libraries_available() -> bool {
    libraries_found(linker_cache().as_deref(), &library_dirs(std::env::var("LD_LIBRARY_PATH").ok().as_deref()))
}

/// [`x11_libraries_available`] from the linker cache's listing and the library directories
fn libraries_found(cache: Option<&str>, dirs: &[PathBuf]) -> bool {
    X11_LIBRARIES.iter().all(|soname| cache.is_some_and(|cache| ldconfig_has(cache, soname)) || dirs.iter().any(|dir| dir.join(soname).exists()))
}

/// `ldconfig -p` in English (it is parsed), from where distributions put it
fn linker_cache() -> Option<String> {
    ["/sbin/ldconfig", "/usr/sbin/ldconfig", "ldconfig"].into_iter().find_map(|command| {
        let output = std::process::Command::new(command).arg("-p").env("LC_ALL", "C").output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    })
}

/// Does an `ldconfig -p` listing have `soname` for this build's architecture? Lines look like
/// `\tlibXi.so.6 (libc6,x86-64) => /lib/x86_64-linux-gnu/libXi.so.6`.
fn ldconfig_has(cache: &str, soname: &str) -> bool {
    let architecture = if cfg!(target_arch = "x86_64") {
        Some("x86-64")
    } else if cfg!(target_arch = "aarch64") {
        Some("AArch64")
    } else {
        None
    };
    cache.lines().any(|line| {
        let Some((name, rest)) = line.trim_start().split_once(' ') else {
            return false;
        };
        let flags = rest.split_once('(').and_then(|(_, after)| after.split_once(')')).map_or("", |(flags, _)| flags);
        name == soname && architecture.is_none_or(|tag| flags.split(',').any(|flag| flag.trim() == tag))
    })
}

/// `LD_LIBRARY_PATH`, then the usual system and Flatpak library directories
fn library_dirs(ld_library_path: Option<&str>) -> Vec<PathBuf> {
    let triplet = if cfg!(target_arch = "aarch64") { "aarch64-linux-gnu" } else { "x86_64-linux-gnu" };
    let mut dirs: Vec<PathBuf> =
        ld_library_path.into_iter().flat_map(|value| value.split(':')).filter(|dir| !dir.is_empty()).map(PathBuf::from).collect();
    dirs.extend(["/app/lib", "/usr/local/lib", "/usr/lib64", "/lib64", "/usr/lib", "/lib"].map(PathBuf::from));
    dirs.extend([Path::new("/usr/lib").join(triplet), Path::new("/lib").join(triplet)]);
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    // Capabilities from /proc/bus/input/devices for a touchpad and a Wacom pen
    const TOUCHPAD: &str = "N: Name=\"SYNA2B33:00 06CB:CE26 Touchpad\"\nB: KEY=e520 10000 0 0 0 0\nB: ABS=2e0800000000003\n";
    const PEN: &str = "N: Name=\"Wacom Intuos Pro M Pen\"\nB: KEY=1c03 0 0 0 0 0\nB: ABS=1000f000003\n";
    // A uinput keyboard claims the pen key but reports no axes
    const VIRTUAL_KEYBOARD: &str = "N: Name=\"Virtual Keyboard\"\nB: EV=20013\nB: KEY=ffffffffff 0 7ffffff000301ff 1000f7fffffff 7fe001fffff000f 7ffffffffffffff ffffffff0003fdff 7fff8fff00ff03ff 1ffffffffffff07 ffffffffffffffff ffffffffffefffff fffffffffffffffe\n";

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name: &str| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_string())
    }

    #[test]
    fn a_pen_is_a_device_with_the_pen_key_and_absolute_axes() {
        assert!(has_pen(&format!("{TOUCHPAD}\n{PEN}")));
        assert!(!has_pen(TOUCHPAD), "a touchpad is no pen");
        assert!(!has_pen(&format!("{VIRTUAL_KEYBOARD}\n{TOUCHPAD}")), "a keyboard claiming the pen key has no pen axes");
        assert!(!has_pen("B: KEY=zz 0 0 0 0 0\nB: ABS=3\n"), "a malformed bitmap is no pen");
    }

    #[test]
    fn a_pen_on_wayland_opens_the_window_through_xwayland() {
        const WAYLAND: &[(&str, &str)] = &[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")];
        assert!(pen_needs_xwayland(env(WAYLAND), || true, |display| display == ":0"));
        assert!(!pen_needs_xwayland(env(WAYLAND), || false, |_| true), "no pen");
        assert!(!pen_needs_xwayland(env(WAYLAND), || true, |_| false), "XWayland can't run the window");
        assert!(!pen_needs_xwayland(env(&[("WAYLAND_DISPLAY", "wayland-0")]), || true, |_| true), "no XWayland");
        assert!(
            !pen_needs_xwayland(env(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0"), (NATIVE_WAYLAND_VARIABLE, "1")]), || true, |_| true),
            "kept"
        );
        assert!(pen_needs_xwayland(env(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0"), (NATIVE_WAYLAND_VARIABLE, "0")]), || true, |_| true));
        assert!(
            !pen_needs_xwayland(env(&[("DISPLAY", ":0")]), || panic!("probed off Wayland"), |_| panic!("probed off Wayland")),
            "X11 already has the pen"
        );
        assert_eq!(
            [":1.2", "unix:0", "unix/:1", "remote:0", "unix/remote:0", "tcp/:0", ":0.bad"].map(local_display),
            [Some((1, 2)), Some((0, 0)), Some((1, 0)), None, None, None, None]
        );
    }

    const BYTES_PER_X11_WORD: usize = 4;

    /// An X server's setup reply accepting the client, with one screen
    fn accepted_setup() -> Vec<u8> {
        use x11rb_protocol::protocol::xproto::{Screen, Setup};
        use x11rb_protocol::x11_utils::Serialize as _;

        const REPLY_HEADER_BYTES: usize = 8;
        let mut accepted = Setup { status: 1, protocol_major_version: 11, roots: vec![Screen::default()], ..Default::default() };
        accepted.length = u16::try_from((accepted.serialize().len() - REPLY_HEADER_BYTES) / BYTES_PER_X11_WORD).unwrap_or(u16::MAX);
        accepted.serialize()
    }

    #[test]
    fn a_pen_keeps_wayland_when_the_x_server_rejects_the_client() -> std::io::Result<()> {
        use x11rb_protocol::protocol::xproto::SetupFailed;
        use x11rb_protocol::x11_utils::Serialize as _;

        let reason = b"Setup denied".to_vec();
        let length = u16::try_from(reason.len() / BYTES_PER_X11_WORD).unwrap_or(u16::MAX);
        let rejected = SetupFailed { protocol_major_version: 11, length, reason, ..Default::default() };

        // (reply, screen asked for, opens through XWayland)
        for (reply, screen, opens) in [(rejected.serialize(), 0, false), (accepted_setup(), 1, false), (accepted_setup(), 0, true)] {
            let (client, mut server) = UnixStream::pair()?;
            server.write_all(&reply)?;
            let (setup, request) = Connect::with_authorization(Vec::new(), Vec::new());
            assert_eq!(exchange_x11_setup(client, setup, &request, screen), opens);
        }
        Ok(())
    }

    #[test]
    fn the_probe_reaches_an_x_server_on_the_display_socket() -> std::io::Result<()> {
        use std::os::linux::net::SocketAddrExt as _;
        use std::os::unix::net::{SocketAddr, UnixListener};

        // An abstract socket, the first one the probe tries, so the test touches no files.
        let display = 4000 + u16::try_from(std::process::id() % 1000).unwrap_or(0);
        let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(format!("/tmp/.X11-unix/X{display}"))?)?;
        let server = std::thread::spawn(move || -> std::io::Result<()> {
            let (mut client, _) = listener.accept()?;
            client.write_all(&accepted_setup())?;
            // Stay open until the probe has read the reply and hung up.
            std::io::copy(&mut client, &mut std::io::sink()).map(drop)
        });
        assert!(x_server_accepts(&format!(":{display}")));
        server.join().map_err(|_| std::io::Error::other("the fake X server panicked"))??;
        assert!(!x_server_accepts(&format!(":{}", display + 1000)), "no X server on that display");
        assert!(!x_server_accepts("remote:0"), "only a local display is probed");
        Ok(())
    }

    /// A `QueryPointer` reply as the server sends it: x11rb-protocol serializes its fields only
    /// (28 bytes), and the wire reply is padded to an X reply's 32.
    fn query_pointer_reply(mask: x11rb_protocol::protocol::xproto::KeyButMask) -> Vec<u8> {
        use x11rb_protocol::protocol::xproto::QueryPointerReply;
        use x11rb_protocol::x11_utils::Serialize as _;

        const REPLY_BYTES: usize = 32;
        let mut reply = QueryPointerReply { same_screen: true, sequence: 1, mask, ..Default::default() }.serialize().to_vec();
        reply.resize(REPLY_BYTES.max(reply.len()), 0);
        reply
    }

    #[test]
    fn shift_is_read_from_the_pointers_modifier_state() -> std::io::Result<()> {
        use x11rb_protocol::protocol::xproto::KeyButMask;

        let reply = query_pointer_reply;
        assert_eq!(reply(KeyButMask::SHIFT).len(), 32, "a full wire reply");
        let mut error = reply(KeyButMask::SHIFT);
        error[0] = 0;
        // (what the server answers, Shift held)
        for (answer, held) in [
            (reply(KeyButMask::SHIFT | KeyButMask::BUTTON1), Some(true)),
            (reply(KeyButMask::CONTROL), Some(false)),
            (error, None),
            (Vec::new(), None),
        ] {
            let (mut client, mut server) = UnixStream::pair()?;
            server.write_all(&answer)?;
            server.shutdown(std::net::Shutdown::Write)?;
            assert_eq!(query_shift(&mut client, 0x100), held);
            drop(client);
            let mut request = Vec::new();
            server.read_to_end(&mut request)?;
            assert_eq!(request.first(), Some(&38), "a QueryPointer request");
        }
        Ok(())
    }

    #[test]
    fn the_shift_query_reaches_an_x_server_on_the_display_socket() -> std::io::Result<()> {
        use std::os::linux::net::SocketAddrExt as _;
        use std::os::unix::net::{SocketAddr, UnixListener};
        use x11rb_protocol::protocol::xproto::KeyButMask;

        // Away from the displays the pen probe's test binds and asks (4000 to 5999).
        let display = 7000 + u16::try_from(std::process::id() % 1000).unwrap_or(0);
        let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(format!("/tmp/.X11-unix/X{display}"))?)?;
        let server = std::thread::spawn(move || -> std::io::Result<()> {
            let (mut client, _) = listener.accept()?;
            client.write_all(&accepted_setup())?;
            client.write_all(&query_pointer_reply(KeyButMask::SHIFT))?;
            std::io::copy(&mut client, &mut std::io::sink()).map(drop)
        });
        assert_eq!(x11_shift_held(&format!(":{display}")), Some(true));
        server.join().map_err(|_| std::io::Error::other("the fake X server panicked"))??;
        assert_eq!(x11_shift_held(&format!(":{}", display + 1000)), None, "no X server on that display");
        assert_eq!(x11_shift_held("remote:0"), None, "only a local display is asked");
        Ok(())
    }

    #[test]
    fn the_linker_cache_counts_a_library_built_for_this_architecture() {
        let cache = concat!(
            "3 libs found in cache `/etc/ld.so.cache'\n",
            "\tlibXi.so.6 (libc6,x86-64) => /lib/x86_64-linux-gnu/libXi.so.6\n",
            "\tlibXi.so.6 (libc6,AArch64) => /lib/aarch64-linux-gnu/libXi.so.6\n",
            "\tlibX11.so.6 (libc6) => /usr/lib32/libX11.so.6\n",
        );
        assert!(ldconfig_has(cache, "libXi.so.6"));
        assert!(!ldconfig_has(cache, "libXcursor.so.1"), "not installed");
        if cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            assert!(!ldconfig_has(cache, "libX11.so.6"), "a 32-bit copy can't load into this build");
        }
        let dirs = library_dirs(Some("/opt/x11::/opt/more"));
        assert_eq!(dirs[..2], [PathBuf::from("/opt/x11"), PathBuf::from("/opt/more")], "LD_LIBRARY_PATH comes first, empty entries dropped");
        assert!(dirs.contains(&PathBuf::from("/usr/lib")));
    }

    #[test]
    fn each_x11_library_is_found_in_the_linker_cache_or_a_library_directory() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("figcraft-xwayland-libs-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let (first, rest) = X11_LIBRARIES.split_first().unwrap_or((&"", &[]));
        for soname in rest {
            std::fs::write(dir.join(soname), b"")?;
        }
        let dirs = [dir.clone()];
        let cached = format!("\t{first} (libc6,x86-64,AArch64) => /usr/lib/{first}\n");
        let found = [libraries_found(Some(&cached), &dirs), libraries_found(None, &dirs), libraries_found(Some(&cached), &[])];
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(found, [true, false, false], "the cache and the directories together, not either alone");
        Ok(())
    }

    #[test]
    #[cfg(target_env = "gnu")]
    fn the_system_linker_cache_reads_as_the_lookup_expects() {
        // Where ldconfig runs, its real listing must parse: a glibc build's libc is in every one.
        if let Some(cache) = linker_cache() {
            assert!(ldconfig_has(&cache, "libc.so.6"), "libc missing from `ldconfig -p`");
        }
    }
}
