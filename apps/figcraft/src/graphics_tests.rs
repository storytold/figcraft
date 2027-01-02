//! The graphics attempts: no Vulkan on Windows at first (a faulting Vulkan driver crashed the app
//! as its window opened), never OpenGL beside Direct3D 12 there (its hidden window hung the app on
//! an input language change, #2264), another backend and then lower requirements when the graphics
//! fail before the first frame (#965, #1438), and never more starts than attempts.

use std::process::Command;
use std::time::Duration;

use eframe::egui_wgpu::{WgpuConfiguration, WgpuError, WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu::{AdapterInfo, Backend, Backends, DeviceType, Dx12Compiler, Dx12SwapchainKind, InstanceFlags, PowerPreference};

use crate::control_server::bind;
use crate::graphics::{
    ATTEMPT_ENV, Attempt, Display, Plan, STARTUP_FRAMES, WARP_ENV, apply, attempts, caught, choose, current, display_gpu, follow_monitors,
    monitor_gpu, names, next, port_wait, restart_command,
};

/// What eframe offers when `WGPU_BACKEND` isn't set.
const DEFAULTS: Backends = Backends::PRIMARY.union(Backends::GL);

const fn normal(backends: Backends) -> Attempt {
    Attempt { backends, lower: false, fast: false }
}

const fn fast(backends: Backends) -> Attempt {
    Attempt { backends, lower: false, fast: true }
}

const fn lower(backends: Backends) -> Attempt {
    Attempt { backends, lower: true, fast: false }
}

#[test]
fn windows_starts_on_direct3d_then_the_other_gpu_then_vulkan_then_opengl_then_lower_requirements() {
    let list = attempts(None, true, false, DEFAULTS);
    assert_eq!(
        list,
        [normal(Backends::DX12), fast(Backends::DX12), normal(Backends::VULKAN), normal(Backends::GL), lower(Backends::DX12), lower(Backends::GL)]
    );
    assert!(!list[0].backends.contains(Backends::VULKAN), "a Vulkan driver that faults can't be picked at first");
}

#[test]
fn windows_never_starts_opengl_beside_direct3d_but_still_falls_back_to_it() {
    let list = attempts(None, true, false, DEFAULTS);
    for attempt in &list {
        assert!(!attempt.backends.contains(Backends::DX12 | Backends::GL), "OpenGL's hidden window hangs a Direct3D 12 start: {attempt:?}");
    }
    assert!(list.iter().any(|a| a.backends.contains(Backends::VULKAN)), "Vulkan is still tried");
    assert!(list.iter().any(|a| a.backends.contains(Backends::GL) && !a.lower), "OpenGL is still tried");
    assert!(list.iter().any(|a| a.backends.contains(Backends::GL) && a.lower), "and with lower requirements");
}

#[test]
fn linux_falls_back_to_the_other_gpu_then_opengl_then_lower_requirements() {
    assert_eq!(attempts(None, false, false, DEFAULTS), [normal(DEFAULTS), fast(DEFAULTS), normal(Backends::GL), lower(DEFAULTS)]);
    // OpenGL alone is tried once.
    assert_eq!(attempts(None, false, false, Backends::GL), [normal(Backends::GL), fast(Backends::GL), lower(Backends::GL)]);
}

#[test]
fn macos_has_no_opengl_so_it_tries_the_other_gpu_then_lower_requirements() {
    assert_eq!(attempts(None, false, true, DEFAULTS), [normal(DEFAULTS), fast(DEFAULTS), lower(DEFAULTS)]);
    assert_eq!(attempts(None, false, true, Backends::METAL), [normal(Backends::METAL), fast(Backends::METAL), lower(Backends::METAL)]);
}

#[test]
fn wgpu_backend_names_the_one_attempt_on_every_system() {
    for (windows, macos) in [(true, false), (false, false), (false, true)] {
        for asked in [Backends::VULKAN, Backends::DX12, Backends::GL, Backends::VULKAN | Backends::GL] {
            assert_eq!(attempts(Some(asked), windows, macos, DEFAULTS), [normal(asked)], "windows: {windows}, macos: {macos}");
        }
    }
}

#[test]
fn the_attempt_comes_from_the_restart_and_stays_in_range() {
    assert_eq!(current(None, 4), 0);
    assert_eq!(current(Some("2"), 4), 2);
    assert_eq!(current(Some(" 1 "), 4), 1);
    assert_eq!(current(Some("9"), 4), 3, "past the end is the last");
    assert_eq!(current(Some("-1"), 4), 0);
    assert_eq!(current(Some("junk"), 4), 0);
    assert_eq!(current(Some("1"), 0), 0);
}

#[test]
fn only_a_graphics_failure_while_starting_up_starts_again_and_never_past_the_last_attempt() {
    assert_eq!(next(0, 4, true, 0), Some(1));
    assert_eq!(next(2, 4, true, STARTUP_FRAMES - 1), Some(3));
    assert_eq!(next(3, 4, true, 0), None, "the last attempt ends it");
    assert_eq!(next(0, 1, true, 0), None, "WGPU_BACKEND's one attempt ends it");
    assert_eq!(next(0, 4, false, 0), None, "not the graphics");
    assert_eq!(next(0, 4, true, STARTUP_FRAMES), None, "the window ran");
    // Following the restarts from the first start ends within the list.
    for count in 1..6 {
        let starts = std::iter::successors(Some(0), |&a| next(a, count, true, 0)).count();
        assert_eq!(starts, count);
    }
}

#[test]
fn the_message_names_the_apis_this_build_has() {
    let windows = attempts(None, true, false, DEFAULTS);
    assert_eq!(names(&windows, Backends::all()), "Direct3D 12, Vulkan, OpenGL");
    let linux = attempts(None, false, false, DEFAULTS);
    assert_eq!(names(&linux, Backends::VULKAN | Backends::GL), "Vulkan, OpenGL");
    let macos = attempts(None, false, true, DEFAULTS);
    assert_eq!(names(&macos, Backends::METAL), "Metal");
}

fn create_new(options: &WgpuConfiguration) -> Option<&WgpuSetupCreateNew> {
    match &options.wgpu_setup {
        WgpuSetup::CreateNew(create) => Some(create),
        WgpuSetup::Existing(_) => None,
    }
}

#[test]
fn every_attempt_compiles_with_fxc_and_leaves_the_indirect_validation_out() {
    for attempt in [normal(Backends::DX12), fast(Backends::VULKAN), lower(Backends::METAL)] {
        let mut options = WgpuConfiguration::default();
        apply(&mut options, attempt);
        let create = create_new(&options).expect("eframe creates the instance");
        assert_eq!(create.instance_descriptor.backends, attempt.backends);
        if std::env::var_os("WGPU_DX12_COMPILER").is_none() {
            assert!(matches!(create.instance_descriptor.backend_options.dx12.shader_compiler, Dx12Compiler::Fxc));
        }
        if std::env::var_os("WGPU_DX12_PRESENTATION_SYSTEM").is_none() {
            // A window swap chain stretches a restored window's picture a pixel shorter (#1915).
            assert_eq!(create.instance_descriptor.backend_options.dx12.presentation_system, Dx12SwapchainKind::DxgiFromVisual);
        }
        if std::env::var_os("WGPU_VALIDATION_INDIRECT_CALL").is_none() {
            assert!(!create.instance_descriptor.flags.contains(InstanceFlags::VALIDATION_INDIRECT_CALL));
        }
        if let Some(preference) = PowerPreference::from_env() {
            assert_eq!(create.power_preference, preference);
        } else {
            // The high-performance GPU of a laptop with two drew garbage under nouveau (#316), but
            // it is still tried when the power-saving one fails.
            let want = if attempt.fast { PowerPreference::HighPerformance } else { PowerPreference::LowPower };
            assert_eq!(create.power_preference, want);
        }
    }
}

#[test]
fn a_start_again_waits_for_the_control_port_the_ending_app_still_holds() {
    let held = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
    let port = held.local_addr().expect("its address").port();
    let busy = bind(port, Duration::ZERO).expect_err("the port is held");
    assert_eq!(busy.kind(), std::io::ErrorKind::AddrInUse);
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
    });
    assert!(bind(port, Duration::from_secs(10)).is_ok(), "bound once the other app let go");
    release.join().expect("released");
    if std::env::var_os(ATTEMPT_ENV).is_none() {
        assert_eq!(port_wait(), Duration::ZERO, "a first start doesn't wait");
    }
}

#[test]
fn a_failure_that_starts_nothing_again_ends_with_the_error() {
    if std::env::var_os(ATTEMPT_ENV).is_some() {
        return;
    }
    let mut options = WgpuConfiguration::default();
    let plan = Plan::configure(&mut options);
    assert!(plan.finish(Ok(()), 0, true).is_ok());
    // A failure that isn't the graphics', and a graphics failure once the window ran: no restart.
    assert!(plan.finish(Err(eframe::Error::AppCreation("no app".into())), 0, true).is_err());
    let graphics = eframe::Error::Wgpu(WgpuError::NoSurfaceFormatsAvailable);
    assert!(plan.finish(Err(graphics), STARTUP_FRAMES, true).is_err());
}

/// Direct3D 12's software adapter.
fn warp() -> AdapterInfo {
    AdapterInfo::new(DeviceType::Cpu, Backend::Dx12)
}

/// A Windows start where `WGPU_BACKEND` chose nothing.
fn windows_start(attempt: Option<&str>, after_warp: bool) -> Plan {
    Plan::new(None, true, false, DEFAULTS, attempt, after_warp)
}

fn app_failed() -> eframe::Error {
    eframe::Error::AppCreation("no app".into())
}

/// Whether `finish` ends well after `error` before the first frame, and the starts it made.
fn finish(plan: &Plan, error: eframe::Error) -> (bool, Vec<(usize, bool)>) {
    let mut starts = Vec::new();
    let ok = plan
        .finish_with(Err(error), 0, true, |attempt, warp| {
            starts.push((attempt, warp));
            Ok(())
        })
        .is_ok();
    (ok, starts)
}

#[test]
fn only_a_first_windows_start_on_direct3d_software_starts_again() {
    let plan = windows_start(None, false);
    assert!(plan.opened(&warp()).is_err(), "WARP draws on the processor");
    for gpu in [DeviceType::DiscreteGpu, DeviceType::IntegratedGpu, DeviceType::Other] {
        assert!(plan.opened(&AdapterInfo::new(gpu, Backend::Dx12)).is_ok(), "a Direct3D 12 GPU stays: {gpu:?}");
    }
    assert!(plan.opened(&AdapterInfo::new(DeviceType::Cpu, Backend::Gl)).is_ok(), "another backend's software renderer has nothing better to go to");
    // The last answer is the one `finish` acts on: a window on a GPU starts nothing again.
    assert_eq!(finish(&plan, app_failed()), (false, vec![]));
    let others = [
        ("not Windows", Plan::new(None, false, false, DEFAULTS, None, false)),
        ("WGPU_BACKEND chose", Plan::new(Some(Backends::DX12), true, false, DEFAULTS, None, false)),
        ("a fallback attempt", windows_start(Some("1"), false)),
        ("already started again", windows_start(None, true)),
    ];
    for (why, plan) in &others {
        assert!(plan.opened(&warp()).is_ok(), "{why}");
    }
}

#[test]
fn a_start_after_warp_offers_opengl_beside_direct3d_only_on_windows() {
    let first = windows_start(None, false).attempt().expect("an attempt");
    let again = windows_start(None, true).attempt().expect("an attempt");
    assert!(!first.backends.contains(Backends::GL), "OpenGL's hidden window hangs a Direct3D 12 start");
    assert_eq!(again.backends, first.backends | Backends::GL, "the GPU's OpenGL driver draws");
    for (requested, windows) in [(None, false), (Some(Backends::DX12), true)] {
        let first = Plan::new(requested, windows, false, DEFAULTS, None, false).attempt();
        assert_eq!(Plan::new(requested, windows, false, DEFAULTS, None, true).attempt(), first, "{requested:?}, windows: {windows}");
    }
}

#[test]
fn a_window_on_warp_starts_again_with_opengl_offered_or_says_why_it_ended() {
    let plan = windows_start(None, false);
    assert!(plan.opened(&warp()).is_err());
    assert_eq!(finish(&plan, app_failed()), (true, vec![(0, true)]), "the same attempt, after WARP");
    let cannot = plan.finish_with(Err(app_failed()), 0, true, |_, _| Err(std::io::Error::other("no executable")));
    assert!(cannot.is_err(), "the window's error when it can't start again");
}

#[test]
fn a_graphics_failure_while_starting_up_starts_the_next_attempt() {
    let plan = Plan::new(None, false, false, DEFAULTS, None, false);
    assert_eq!(finish(&plan, eframe::Error::Wgpu(WgpuError::NoSurfaceFormatsAvailable)), (true, vec![(1, false)]));
}

#[test]
fn an_unsupported_surface_at_startup_retries_the_gpu() {
    let plan = Plan::new(None, false, false, DEFAULTS, None, false);
    // Payload of egui-wgpu's Option::expect when the adapter loses the surface.
    let surface = || "The surface isn't supported by this adapter".to_owned();
    let error = caught(Err(Box::new(surface())), 0).expect_err("unsupported startup surface");
    assert_eq!(finish(&plan, error), (true, vec![(1, false)]));
    assert!(std::panic::catch_unwind(|| caught(Err(Box::new(surface())), STARTUP_FRAMES)).is_err());
    let unrelated = std::panic::catch_unwind(|| caught(Err(Box::new(42_u32)), 0)).expect_err("unrelated panic propagates");
    assert_eq!(unrelated.downcast_ref::<u32>(), Some(&42));
}

const NVIDIA: (u32, u32) = (0x10de, 0x1c03);
const AMD: (u32, u32) = (0x1002, 0x1636);

/// A `/sys/class/drm` with `cards` (name, PCI ids or none) and `connectors` (name, status).
fn drm(name: &str, cards: &[(&str, Option<(u32, u32)>)], connectors: &[(&str, &str)]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-drm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (card, ids) in cards {
        let device = dir.join(card).join("device");
        std::fs::create_dir_all(&device).expect("card");
        if let Some((vendor, id)) = ids {
            std::fs::write(device.join("vendor"), format!("0x{vendor:04x}\n")).expect("vendor");
            std::fs::write(device.join("device"), format!("0x{id:04x}\n")).expect("device");
        }
    }
    for (connector, status) in connectors {
        std::fs::create_dir_all(dir.join(connector)).expect("connector");
        std::fs::write(dir.join(connector).join("status"), format!("{status}\n")).expect("status");
    }
    std::fs::create_dir_all(dir.join("renderD128")).expect("render node");
    dir
}

#[test]
fn the_monitor_gpu_is_the_one_card_with_a_monitor_connected() {
    let cards = [("card0", Some(NVIDIA)), ("card1", Some(AMD))];
    // A desktop whose NVIDIA card drives the monitors and whose processor's graphics drive none (#3265).
    let desktop = drm("desktop", &cards, &[("card0-DP-1", "connected"), ("card0-HDMI-A-1", "connected"), ("card1-HDMI-A-2", "disconnected")]);
    assert_eq!(monitor_gpu(&desktop), Some(NVIDIA));
    // A laptop whose panel hangs off the power-saving GPU (#316).
    let laptop = drm("laptop", &cards, &[("card0-HDMI-A-1", "disconnected"), ("card1-eDP-1", "connected")]);
    assert_eq!(monitor_gpu(&laptop), Some(AMD));
    let both = drm("both", &cards, &[("card0-DP-1", "connected"), ("card1-eDP-1", "connected")]);
    assert_eq!(monitor_gpu(&both), None, "monitors on two GPUs choose neither");
    let none = drm("none", &cards, &[("card0-DP-1", "disconnected"), ("card1-eDP-1", "unknown")]);
    assert_eq!(monitor_gpu(&none), None);
    // A USB dock's card has no PCI device: it doesn't make the monitors ambiguous.
    let dock = drm("dock", &[("card0", Some(NVIDIA)), ("card2", None)], &[("card0-DP-1", "connected"), ("card2-DVI-I-1", "connected")]);
    assert_eq!(monitor_gpu(&dock), Some(NVIDIA));
    // Two cards of one model can't be told apart among the adapters, whichever drives the monitors.
    let twins = [("card0", Some(NVIDIA)), ("card1", Some(NVIDIA))];
    let twin_monitors = drm("twins", &twins, &[("card0-DP-1", "connected"), ("card1-DP-2", "connected")]);
    assert_eq!(monitor_gpu(&twin_monitors), None, "two identical cards with monitors");
    let one_twin = drm("one-twin", &twins, &[("card0-DP-1", "connected"), ("card1-DP-2", "disconnected")]);
    assert_eq!(monitor_gpu(&one_twin), None, "monitors on one of two identical cards");
    assert_eq!(monitor_gpu(&desktop.join("missing")), None, "no DRM devices");
    for dir in [desktop, laptop, both, none, dock, twin_monitors, one_twin] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn the_windows_monitor_gpu_is_the_one_card_with_a_display_on_the_desktop() {
    let nvidia = "PCI\\VEN_10DE&DEV_1C03&SUBSYS_41A81458&REV_A1";
    let amd = "PCI\\VEN_1002&DEV_1636&SUBSYS_D0001458&REV_C1";
    // An output of a card: its device id, the card's registry GUID, the output, whether attached.
    let output = |id: &str, card: u8, output: u8, attached: bool| Display {
        id: id.to_owned(),
        key: format!("\\Registry\\Machine\\System\\CurrentControlSet\\Control\\Video\\{{0000000{card}-0000-0000-0000-000000000000}}\\000{output}"),
        attached,
    };
    // A desktop whose card drives the monitors while the processor's graphics drive none: drawn on
    // the processor's graphics, the canvas was black (#3812). A virtual display doesn't count.
    let desktop = [
        output(nvidia, 1, 0, true),
        output(nvidia, 1, 1, false),
        output(nvidia, 1, 2, true),
        output(amd, 2, 0, false),
        output("Root\\MetaVirtualScreenDriver", 3, 0, true),
    ];
    assert_eq!(display_gpu(&desktop), Some(NVIDIA));
    // A laptop whose panel hangs off the power-saving GPU (#316); the ids' case doesn't matter.
    assert_eq!(display_gpu(&[output(nvidia, 1, 0, false), output("pci\\ven_1002&dev_1636", 2, 0, true)]), Some(AMD));
    assert_eq!(display_gpu(&[output(nvidia, 1, 0, true), output(amd, 2, 0, true)]), None, "monitors on two GPUs choose neither");
    assert_eq!(display_gpu(&[output(nvidia, 1, 0, false), output(amd, 2, 0, false)]), None);
    assert_eq!(display_gpu(&[output("RDPUDD Chained DD", 1, 0, true)]), None, "a remote session's display");
    assert_eq!(display_gpu(&[]), None);
    // Two cards of one model can't be told apart among the adapters, whichever drives the monitors.
    let twins = [output(nvidia, 1, 0, true), output(nvidia, 2, 0, true), output(amd, 3, 0, false)];
    assert_eq!(display_gpu(&twins), None, "two identical cards with monitors");
    let one_twin = [output(nvidia, 1, 0, true), output(nvidia, 2, 0, false), output(amd, 3, 0, false)];
    assert_eq!(display_gpu(&one_twin), None, "monitors on one of two identical cards");
}

fn adapter(device_type: DeviceType, backend: Backend, (vendor, device): (u32, u32)) -> AdapterInfo {
    AdapterInfo { vendor, device, ..AdapterInfo::new(device_type, backend) }
}

#[test]
fn the_window_draws_on_the_gpu_that_drives_the_monitors() {
    let adapters = [
        adapter(DeviceType::IntegratedGpu, Backend::Vulkan, AMD),
        adapter(DeviceType::DiscreteGpu, Backend::Vulkan, NVIDIA),
        adapter(DeviceType::Cpu, Backend::Vulkan, (0x10005, 0)),
        adapter(DeviceType::DiscreteGpu, Backend::Gl, (0x10de, 0)),
    ];
    let low = PowerPreference::LowPower;
    assert_eq!(choose(&adapters, Some(NVIDIA), low, false), Some(1), "the compositor's GPU, not the power-saving one (#3265)");
    assert_eq!(choose(&adapters, Some(AMD), low, false), Some(0), "a laptop's panel on the power-saving GPU keeps it (#316)");
    assert_eq!(choose(&adapters, None, low, false), Some(0), "unknown monitors: the power-saving GPU");
    assert_eq!(choose(&adapters, Some((0x8086, 0x9a49)), low, false), Some(0), "no adapter on the monitors' GPU");
    assert_eq!(choose(&adapters, None, PowerPreference::HighPerformance, false), Some(1));
    // An OpenGL adapter without a device id never counts as the monitors' GPU.
    assert_eq!(choose(&adapters[2..], Some((0x10de, 0)), low, false), Some(1), "ranked by kind instead");
    assert_eq!(choose(&adapters[2..3], Some(NVIDIA), low, false), Some(0), "the processor when nothing else can show the window");
    assert_eq!(choose(&[], Some(NVIDIA), low, false), None);
}

#[test]
fn the_start_after_a_failure_tries_the_gpu_the_first_start_did_not() {
    let adapters = [adapter(DeviceType::IntegratedGpu, Backend::Vulkan, AMD), adapter(DeviceType::DiscreteGpu, Backend::Vulkan, NVIDIA)];
    let high = PowerPreference::HighPerformance;
    // The discrete GPU drives the monitors: the first start took it, the next takes the integrated one.
    assert_eq!(choose(&adapters, Some(NVIDIA), PowerPreference::LowPower, false), Some(1));
    assert_eq!(choose(&adapters, Some(NVIDIA), high, true), Some(0), "not the discrete GPU that just failed");
    // The integrated GPU drives the monitors (#316): the first start took it, the next the discrete one.
    assert_eq!(choose(&adapters, Some(AMD), PowerPreference::LowPower, false), Some(0));
    assert_eq!(choose(&adapters, Some(AMD), high, true), Some(1), "not the integrated GPU that just failed");
    // With only the monitors' GPU it is tried again rather than nothing.
    assert_eq!(choose(&adapters[1..], Some(NVIDIA), high, true), Some(0));
    // Direct3D 12 also lists WARP, which draws on the processor: no other GPU to try, so the
    // monitors' GPU again, and the attempts after it (Vulkan, OpenGL) still come.
    let warp = adapter(DeviceType::Cpu, Backend::Dx12, (0x1414, 0x8c));
    let one_gpu = [warp.clone(), adapter(DeviceType::DiscreteGpu, Backend::Dx12, NVIDIA)];
    assert_eq!(choose(&one_gpu, Some(NVIDIA), high, true), Some(1), "not the processor");
    let both = [warp, adapter(DeviceType::DiscreteGpu, Backend::Dx12, NVIDIA), adapter(DeviceType::IntegratedGpu, Backend::Dx12, AMD)];
    assert_eq!(choose(&both, Some(NVIDIA), high, true), Some(2), "the other hardware GPU, not the processor");
}

#[test]
fn following_the_monitors_keeps_the_power_preference_for_the_rest() {
    for attempt in [normal(Backends::VULKAN), fast(Backends::VULKAN)] {
        let mut options = WgpuConfiguration::default();
        apply(&mut options, attempt);
        follow_monitors(&mut options, NVIDIA, attempt.fast);
        let create = create_new(&options).expect("eframe creates the instance");
        assert!(create.native_adapter_selector.is_some(), "the adapter is chosen among those that show the window");
        if std::env::var_os("WGPU_POWER_PREF").is_none() {
            let want = if attempt.fast { PowerPreference::HighPerformance } else { PowerPreference::LowPower };
            assert_eq!(create.power_preference, want);
        }
    }
}

fn env(command: &Command, key: &str) -> Option<String> {
    command.get_envs().find(|&(k, _)| k == key).and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned())
}

#[test]
fn a_start_again_keeps_the_arguments_and_names_its_attempt() {
    let command = restart_command(2, true).expect("this test's executable");
    assert!(command.get_args().map(ToOwned::to_owned).eq(std::env::args_os().skip(1)), "the same arguments");
    assert_eq!(env(&command, ATTEMPT_ENV).as_deref(), Some("2"));
    assert!(env(&command, WARP_ENV).is_some(), "after a window on WARP");
    let command = restart_command(1, false).expect("this test's executable");
    assert_eq!(env(&command, ATTEMPT_ENV).as_deref(), Some("1"));
    assert!(env(&command, WARP_ENV).is_none(), "a fallback start offers only its attempt's backends");
}
