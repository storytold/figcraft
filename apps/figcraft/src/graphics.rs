//! Which graphics API draws the window, and what happens when it can't.
//!
//! eframe offers wgpu every backend it was built with, and between equal GPUs wgpu takes Vulkan
//! first, on Windows too. A Vulkan driver that faults there takes the app down as the window opens:
//! an access violation inside the vendor's driver, which no guard of ours can catch (seen on a laptop
//! with two AMD GPUs whose drivers were years apart). Direct3D 12 is part of Windows, so on Windows
//! wgpu is offered Direct3D 12 alone at first.
//!
//! Not OpenGL beside it: wgpu's OpenGL backend on Windows makes a hidden window on a thread of its
//! own that handles no window messages, as soon as the instance is created, whichever backend then
//! draws. Windows hands an input language change (Alt+Shift or Win+Space to a Russian layout,
//! #2264) to every thread of the app with a window, so the main window waited on that hidden one
//! and the app hung.
//!
//! Except where Direct3D 12 has no GPU, only its software adapter (WARP): a GPU with no Direct3D 12
//! driver (Intel Haswell, which wgpu leaves out of Direct3D 12, and older ones). WARP draws on the
//! processor, which took every core of an older machine and made the app lag (#2774). Asking
//! Direct3D 12 for its adapters before the window opens took half a second on every start, so the
//! app learns it from the adapter the window opened on: on WARP it starts again with [`WARP_ENV`]
//! set, and wgpu is offered OpenGL beside Direct3D 12, as before #2264, so the GPU's OpenGL driver
//! draws. Such a start can still hang on an input language change.
//!
//! Two shader compilers lost the device before the window opened ("Parent device is lost", #965,
//! #1438), both on wgpu's indirect-call validation shaders, which wgpu compiles with every device:
//! Direct3D 12 took the first `dxcompiler.dll` on the search path, another program's, and failed
//! on the missing `dxil.dll` beside it; Metal's Intel compiler aborts on them on older Macs. So
//! Direct3D 12 compiles with FXC, which is part of Windows, and the validation shaders are left
//! out: FigCraft draws nothing indirectly, so they would check nothing.
//!
//! Direct3D 12 presents through a composition visual rather than a swap chain on the window
//! itself (#1915, #2339). The window draws its own frame, and while it is not maximized the system
//! keeps its client area a pixel shorter than the window's surface; a window swap chain stretches
//! the picture to fit, which blurs every line of text and every hairline. A visual shows the
//! picture pixel for pixel (its last row falls outside the window), so a restored window is as sharp
//! as a maximized one.
//!
//! When the graphics still fail before the window's first frame, the app starts again with the
//! next of its [`attempts`]: the first backends on the high-performance GPU (for a power-saving
//! GPU whose driver fails, below); on Windows Vulkan, then OpenGL; elsewhere OpenGL; then the first
//! backends again with lower requirements (macOS has no OpenGL in wgpu, so
//! that is its only other try); and on Windows last OpenGL with lower requirements, each on its own
//! so that OpenGL starts only when Direct3D 12 failed. An OpenGL start on Windows can still hang on
//! an input language change. The attempts are a fixed list, so this ends; the message the last one
//! shows names what was tried. An unsupported surface reported by egui-wgpu as a panic during
//! startup follows the same retry path (see [`caught`]).
//!
//! Every other start asks for the power-saving GPU: the canvas is drawn on the processor and the GPU only
//! shows the window, so a faster GPU gains nothing. eframe's default, the high-performance GPU,
//! took the discrete GPU of a laptop with two, and its driver (nouveau on Linux) covered the
//! window in repeated patterns (#316).
//!
//! On Linux the window draws on the GPU that drives the monitors when one GPU drives them all,
//! whichever it is ([`monitor_gpu`], [`choose`]). The compositor composites there, and buffers drawn
//! on another GPU have to be handed to it: KWin on a desktop whose NVIDIA card drives the monitors
//! refused those of the processor's AMD graphics, the window's surface was lost and the app ended
//! before any fallback could run (#3265). A laptop whose panel hangs off its power-saving GPU still
//! draws there (#316). With monitors on several GPUs, on two cards of the same model, or none
//! found, the power-saving GPU draws. When one GPU drives them, the high-performance start after a
//! failure takes another GPU than that one, so it still tries the GPU the first start didn't.
//!
//! Windows does the same from its display devices ([`display_gpu`]): on a desktop whose monitors
//! are on a graphics card, the power-saving GPU was the processor's graphics, and the window drawn
//! there showed its interface but a black canvas (#3812).
//!
//! `WGPU_BACKEND` (`dx12`, `vulkan`, `gl`, `metal`) still names the backend on every system, and
//! is then the one attempt. `WGPU_DX12_COMPILER`, `WGPU_DX12_PRESENTATION_SYSTEM`,
//! `WGPU_VALIDATION_INDIRECT_CALL` and `WGPU_POWER_PREF` still choose the compiler, the
//! presentation, the validation and the GPU; with `WGPU_POWER_PREF` set the monitors don't choose.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
use eframe::wgpu::{self, AdapterInfo, Backends, DeviceType, Dx12Compiler, Dx12SwapchainKind, InstanceFlags, Limits, PowerPreference};

/// Which of the [`attempts`] this start is: set by the app itself when it starts again.
pub const ATTEMPT_ENV: &str = "FIGCRAFT_GRAPHICS_ATTEMPT";

/// Set by the app when it starts again because Direct3D 12 drew on WARP (see the module docs).
pub const WARP_ENV: &str = "FIGCRAFT_GRAPHICS_WARP";

/// Frames drawn before a failure below which the window was still starting up: the second frame
/// begins once the first was presented.
pub const STARTUP_FRAMES: u64 = 2;

/// Direct3D 12 alone: an OpenGL instance beside it hangs the window on an input language change
/// (see the module docs).
const WINDOWS: Backends = Backends::DX12;

/// Where Linux lists its graphics cards and their monitor connectors.
const DRM: &str = "/sys/class/drm";

/// A GPU by its PCI vendor and device ids, as wgpu reports them for Vulkan.
pub type PciId = (u32, u32);

/// The graphics APIs by name, in the order the startup message lists them.
const NAMES: [(Backends, &str); 4] =
    [(Backends::DX12, "Direct3D 12"), (Backends::METAL, "Metal"), (Backends::VULKAN, "Vulkan"), (Backends::GL, "OpenGL")];

/// One way of starting the graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempt {
    /// The backends wgpu chooses from.
    pub backends: Backends,
    /// Only the device limits OpenGL ES 3 hardware has.
    pub lower: bool,
    /// The high-performance GPU instead of the power-saving one.
    pub fast: bool,
}

/// The ways to start, in order: only `WGPU_BACKEND`'s backends (`requested`) when it is set;
/// otherwise [`WINDOWS`] on Windows, else eframe's `defaults`, then those on the high-performance
/// GPU, then Vulkan on Windows, OpenGL
/// except on macOS, those first backends again with lower requirements, and on Windows OpenGL with
/// lower requirements.
pub fn attempts(requested: Option<Backends>, windows: bool, macos: bool, defaults: Backends) -> Vec<Attempt> {
    let normal = |backends| Attempt { backends, lower: false, fast: false };
    if let Some(requested) = requested {
        return vec![normal(requested)];
    }
    let first = if windows { WINDOWS } else { defaults };
    let mut list = vec![normal(first), Attempt { fast: true, ..normal(first) }];
    if windows {
        list.push(normal(Backends::VULKAN));
    }
    if !macos && first != Backends::GL {
        list.push(normal(Backends::GL));
    }
    list.push(Attempt { lower: true, ..normal(first) });
    if windows {
        list.push(Attempt { lower: true, ..normal(Backends::GL) });
    }
    list
}

/// Which of `count` attempts this start is, from [`ATTEMPT_ENV`] (`value`): the first when it is
/// unset or not a number, the last when it is past the end.
pub fn current(value: Option<&str>, count: usize) -> usize {
    value.and_then(|v| v.trim().parse().ok()).unwrap_or(0).min(count.saturating_sub(1))
}

/// The attempt to start again with after `attempt` of `count` ended: the next one, when the
/// graphics failed (`graphics_failed`) before the window's first frame and one is left.
pub fn next(attempt: usize, count: usize, graphics_failed: bool, frames: u64) -> Option<usize> {
    let next = attempt + 1;
    (graphics_failed && frames < STARTUP_FRAMES && next < count).then_some(next)
}

/// How long this start waits for its control port: one started again ([`ATTEMPT_ENV`]) starts
/// beside the app that is ending, which still holds it for a moment.
pub fn port_wait() -> Duration {
    if std::env::var_os(ATTEMPT_ENV).is_some() { Duration::from_secs(5) } else { Duration::ZERO }
}

/// The graphics APIs `attempts` tried among those this build has (`built`), by name.
pub fn names(attempts: &[Attempt], built: Backends) -> String {
    let tried = attempts.iter().fold(Backends::empty(), |all, a| all | a.backends) & built;
    NAMES.iter().filter(|(b, _)| tried.contains(*b)).map(|(_, name)| *name).collect::<Vec<_>>().join(", ")
}

/// Set up `options` for `attempt` (see the module docs).
pub fn apply(options: &mut WgpuConfiguration, attempt: Attempt) {
    let WgpuSetup::CreateNew(create) = &mut options.wgpu_setup else { return };
    let instance = &mut create.instance_descriptor;
    instance.backends = attempt.backends;
    instance.backend_options.dx12.shader_compiler = Dx12Compiler::from_env().unwrap_or(Dx12Compiler::Fxc);
    instance.backend_options.dx12.presentation_system = Dx12SwapchainKind::from_env().unwrap_or(Dx12SwapchainKind::DxgiFromVisual);
    instance.flags = instance.flags.difference(InstanceFlags::VALIDATION_INDIRECT_CALL).with_env();
    let gpu = if attempt.fast { PowerPreference::HighPerformance } else { PowerPreference::LowPower };
    create.power_preference = PowerPreference::from_env().unwrap_or(gpu);
    if attempt.lower {
        create.device_descriptor = Arc::new(|adapter| wgpu::DeviceDescriptor {
            label: Some("egui wgpu device"),
            // The window's surface still needs textures as large as the adapter allows.
            required_limits: Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        });
    }
}

/// The one GPU that drives the connected monitors, from the DRM devices under `drm`
/// (`/sys/class/drm`): each connector (`card1-DP-2`) says whether a monitor is connected, and its
/// card's PCI device names the GPU. None when no GPU or several do; cards that aren't PCI devices
/// (USB docks, the firmware's frame buffer) are left out.
pub fn monitor_gpu(drm: &Path) -> Option<PciId> {
    let hex = |path: &Path| {
        let text = std::fs::read_to_string(path).ok()?;
        u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
    };
    // Every PCI card by name, and the cards with a monitor connected.
    let mut cards = BTreeMap::new();
    let mut connected = BTreeSet::new();
    for entry in std::fs::read_dir(drm).ok()?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with("card")) else { continue };
        match name.split_once('-') {
            Some((card, _connector)) => {
                if std::fs::read_to_string(entry.path().join("status")).is_ok_and(|s| s.trim() == "connected") {
                    connected.insert(card.to_owned());
                }
            }
            None => {
                let device = entry.path().join("device");
                if let (Some(vendor), Some(id)) = (hex(&device.join("vendor")), hex(&device.join("device"))) {
                    cards.insert(name.to_owned(), (vendor, id));
                }
            }
        }
    }
    let mut driving = connected.iter().filter_map(|card| cards.get(card));
    let gpu = match (driving.next(), driving.next()) {
        (Some(&gpu), None) => gpu,
        _ => return None,
    };
    // Two cards of the same model can't be told apart among wgpu's adapters.
    (cards.values().filter(|&&ids| ids == gpu).count() == 1).then_some(gpu)
}

/// One of Windows' display devices (a GPU's output): its device id
/// (`PCI\VEN_10DE&DEV_2C05&SUBSYS_…`), its registry key (`…\Control\Video\{GUID}\0001`: the GUID
/// names the GPU, the last part the output) and whether it is part of the desktop.
pub struct Display {
    pub id: String,
    pub key: String,
    pub attached: bool,
}

/// The one GPU that drives the desktop's monitors on Windows, from its display devices
/// ([`desktop_displays`]). Displays that aren't PCI devices (a virtual or remote display) are left
/// out. None when no GPU or several do, or when another card is of the same model, which wgpu's
/// adapters can't tell apart (as [`monitor_gpu`] on Linux).
pub fn display_gpu(displays: &[Display]) -> Option<PciId> {
    let pci = |id: &str| {
        let id = id.to_ascii_uppercase();
        let fields = id.strip_prefix("PCI\\")?;
        let field = |name: &str| fields.split(['&', '\\']).find_map(|f| f.strip_prefix(name)).and_then(|hex| u32::from_str_radix(hex, 16).ok());
        Some((field("VEN_")?, field("DEV_")?))
    };
    // Every PCI card by its registry key without the output, and the cards with a display on the desktop.
    let mut cards = BTreeMap::new();
    let mut driving = BTreeSet::new();
    for display in displays {
        let Some(ids) = pci(&display.id) else { continue };
        let card = display.key.rsplit_once('\\').map_or(display.key.as_str(), |(card, _output)| card).to_ascii_uppercase();
        if display.attached {
            driving.insert(card.clone());
        }
        cards.insert(card, ids);
    }
    let mut driving = driving.iter().filter_map(|card| cards.get(card));
    let gpu = match (driving.next(), driving.next()) {
        (Some(&gpu), None) => gpu,
        _ => return None,
    };
    (cards.values().filter(|&&ids| ids == gpu).count() == 1).then_some(gpu)
}

/// Windows' display devices; none when Windows can't list them all, so the power preference
/// chooses. Not a mirroring driver's display, which isn't one the window shows on.
#[cfg(windows)]
fn desktop_displays() -> Vec<Display> {
    use winsafe::co::DISPLAY_DEVICE;
    // An error doesn't move winsafe's iterator on to the next display: stop at the first.
    winsafe::EnumDisplayDevices(None, None)
        .map(|d| {
            d.map(|d| Display {
                id: d.DeviceID(),
                key: d.DeviceKey(),
                attached: d.StateFlags.has(DISPLAY_DEVICE::ATTACHED_TO_DESKTOP) && !d.StateFlags.has(DISPLAY_DEVICE::MIRRORING_DRIVER),
            })
        })
        .collect::<Result<_, _>>()
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn desktop_displays() -> Vec<Display> {
    Vec::new()
}

/// The one GPU that drives the monitors: on Windows from its display devices ([`display_gpu`]),
/// elsewhere from the DRM devices ([`monitor_gpu`]).
fn monitors_gpu() -> Option<PciId> {
    if cfg!(windows) { display_gpu(&desktop_displays()) } else { monitor_gpu(Path::new(DRM)) }
}

/// Which of `adapters` draws the window: the first on the GPU that drives the monitors
/// (`monitors`, [`monitor_gpu`]), otherwise the first of the kind `preference` asks for, ranked as
/// wgpu ranks them. With `other` (the high-performance start after one failed) the first of that
/// kind that isn't on the monitors' GPU, so the start after a failure tries the other GPU whichever
/// drives the monitors; the monitors' GPU when there is no other. The processor (Direct3D 12's
/// WARP, llvmpipe) is no other GPU: a start after a failure that drew there would keep drawing on
/// the processor instead of trying the next backend. None when there are no adapters.
pub fn choose(adapters: &[AdapterInfo], monitors: Option<PciId>, preference: PowerPreference, other: bool) -> Option<usize> {
    let on_monitors = |a: &AdapterInfo| monitors.is_some_and(|(vendor, device)| device != 0 && a.vendor == vendor && a.device == device);
    let another_gpu = |a: &AdapterInfo| !on_monitors(a) && a.device_type != DeviceType::Cpu;
    let others = adapters.iter().any(another_gpu);
    if !other && let Some(i) = adapters.iter().position(on_monitors) {
        return Some(i);
    }
    let rank = |a: &AdapterInfo| match (a.device_type, preference) {
        (DeviceType::DiscreteGpu, PowerPreference::HighPerformance) => 0,
        (DeviceType::IntegratedGpu, PowerPreference::HighPerformance) => 1,
        (DeviceType::IntegratedGpu, _) => 0,
        (DeviceType::DiscreteGpu, _) => 1,
        (DeviceType::Other, _) => 2,
        (DeviceType::VirtualGpu, _) => 3,
        (DeviceType::Cpu, _) => 4,
    };
    adapters.iter().enumerate().filter(|(_, a)| !(other && others) || another_gpu(a)).min_by_key(|(_, a)| rank(a)).map(|(i, _)| i)
}

/// Draw on `monitors`, the GPU that drives the monitors ([`monitor_gpu`]), among the adapters that
/// can show the window's surface; on the GPU the power preference names when none is on it. With
/// `other` (the high-performance start after one failed) on another GPU than the monitors' one.
pub fn follow_monitors(options: &mut WgpuConfiguration, monitors: PciId, other: bool) {
    let WgpuSetup::CreateNew(create) = &mut options.wgpu_setup else { return };
    let preference = create.power_preference;
    create.native_adapter_selector = Some(Arc::new(move |adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>| {
        let usable: Vec<&wgpu::Adapter> = adapters.iter().filter(|a| surface.is_none_or(|s| a.is_surface_supported(s))).collect();
        let infos: Vec<AdapterInfo> = usable.iter().map(|a| a.get_info()).collect();
        let chosen = choose(&infos, Some(monitors), preference, other).ok_or_else(|| "no GPU can show the window".to_owned())?;
        Ok(usable[chosen].clone())
    }));
}

/// The attempts of this run and which one it is.
pub struct Plan {
    attempts: Vec<Attempt>,
    current: usize,
    /// Whether a window opened on WARP starts the app again with OpenGL offered: only the first
    /// start on Windows, when `WGPU_BACKEND` chose nothing and it isn't that start again already.
    leaves_warp: bool,
    /// The window opened on WARP and the app starts again ([`Self::opened`]).
    on_warp: Cell<bool>,
}

impl Plan {
    /// Set up `options` for this start's attempt.
    pub fn configure(options: &mut WgpuConfiguration) -> Self {
        let defaults = match &options.wgpu_setup {
            WgpuSetup::CreateNew(create) => create.instance_descriptor.backends,
            WgpuSetup::Existing(_) => Backends::all(),
        };
        let attempt = std::env::var(ATTEMPT_ENV).ok();
        let plan = Self::new(
            Backends::from_env(),
            cfg!(windows),
            cfg!(target_os = "macos"),
            defaults,
            attempt.as_deref(),
            std::env::var_os(WARP_ENV).is_some(),
        );
        if let Some(attempt) = plan.attempt() {
            apply(options, attempt);
            // `WGPU_POWER_PREF` wins; the high-performance attempt tries the GPU the first didn't.
            if cfg!(any(target_os = "linux", windows)) && std::env::var_os("WGPU_POWER_PREF").is_none() {
                match monitors_gpu() {
                    Some(gpu @ (vendor, device)) => {
                        log::info!("graphics: the monitors are on {vendor:04x}:{device:04x}");
                        follow_monitors(options, gpu, attempt.fast);
                    }
                    None => log::info!("graphics: no one GPU drives the monitors; drawing on the power-saving one"),
                }
            }
        }
        plan
    }

    /// The [`attempts`] for `requested`, `windows`, `macos` and `defaults` (as there), which one
    /// [`ATTEMPT_ENV`] (`attempt`) names, and whether this start follows a window on WARP
    /// (`after_warp`, [`WARP_ENV`]): OpenGL is then offered beside Direct3D 12 at first.
    pub fn new(requested: Option<Backends>, windows: bool, macos: bool, defaults: Backends, attempt: Option<&str>, after_warp: bool) -> Self {
        let mut attempts = attempts(requested, windows, macos, defaults);
        let current = current(attempt, attempts.len());
        let unchosen = windows && requested.is_none();
        if unchosen
            && after_warp
            && let Some(first) = attempts.first_mut()
        {
            first.backends |= Backends::GL;
        }
        Self { attempts, current, leaves_warp: unchosen && !after_warp && current == 0, on_warp: Cell::new(false) }
    }

    /// This start's attempt.
    pub fn attempt(&self) -> Option<Attempt> {
        self.attempts.get(self.current).copied()
    }

    /// The window opened on `adapter`: which GPU draws is the first question in every report.
    /// An error when the app starts again with OpenGL offered beside Direct3D 12, because
    /// Direct3D 12 drew on WARP (see the module docs): the window's creation then ends, and
    /// [`Self::finish`] starts the app again.
    pub fn opened(&self, adapter: &wgpu::AdapterInfo) -> Result<(), &'static str> {
        let text =
            format!("graphics: drawing with {:?} on {} ({:?}, driver {})", adapter.backend, adapter.name.trim(), adapter.device_type, adapter.driver);
        if self.current == 0 {
            log::info!("{text}");
        } else {
            log::warn!("{text}, start {} of {}: {:?}", self.current + 1, self.attempts.len(), self.attempts.get(self.current));
        }
        let on_warp = self.leaves_warp && adapter.backend == wgpu::Backend::Dx12 && adapter.device_type == wgpu::DeviceType::Cpu;
        self.on_warp.set(on_warp);
        if on_warp { Err("Direct3D 12 drew on the processor (WARP): starting again with OpenGL offered") } else { Ok(()) }
    }

    /// After the window's run (`result`, after `frames` frames): start again with OpenGL offered
    /// when the window opened on WARP, or with the next attempt when the graphics failed while the
    /// window was starting up; otherwise say why it failed ([`crate::startup::failed`], `quiet` as
    /// there).
    pub fn finish(&self, result: eframe::Result, frames: u64, quiet: bool) -> eframe::Result {
        self.finish_with(result, frames, quiet, restart)
    }

    /// [`Self::finish`], starting the app again with `restart` (the attempt, and whether after a
    /// window on WARP).
    pub fn finish_with(
        &self,
        result: eframe::Result,
        frames: u64,
        quiet: bool,
        mut restart: impl FnMut(usize, bool) -> std::io::Result<()>,
    ) -> eframe::Result {
        let Err(error) = &result else { return result };
        if self.on_warp.get() {
            log::warn!("graphics: Direct3D 12 has no GPU here, only WARP; starting again with OpenGL beside it");
            match restart(self.current, true) {
                Ok(()) => return Ok(()),
                Err(e) => log::error!("graphics: starting again failed: {e}"),
            }
        }
        if let Some(next) = next(self.current, self.attempts.len(), matches!(error, eframe::Error::Wgpu(_)), frames) {
            log::warn!("graphics: {error}; starting again with {:?}", self.attempts.get(next));
            match restart(next, false) {
                Ok(()) => return Ok(()),
                Err(e) => log::error!("graphics: starting again failed: {e}"),
            }
        }
        let last = self.current > 0 && self.current + 1 == self.attempts.len();
        let tried = last.then(|| names(&self.attempts, wgpu::Instance::enabled_backend_features()));
        crate::startup::failed(error, quiet, tried.as_deref());
        result
    }
}

/// Run the native window inside an unwind boundary so [`caught`] can handle a lost startup surface.
pub fn run_native(options: eframe::NativeOptions, app: eframe::AppCreator<'_>) -> std::thread::Result<eframe::Result> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| eframe::run_native(figcraft_ui_egui::channel::name(), options, app)))
}

/// egui-wgpu calls `expect` when the window has no default surface configuration (#3723).
/// Let startup retry that failure just as it retries a returned surface error.
pub fn caught(run: std::thread::Result<eframe::Result>, frames: u64) -> eframe::Result {
    let panic = match run {
        Ok(result) => return result,
        Err(panic) => panic,
    };
    let message = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied());
    if frames < STARTUP_FRAMES && message == Some("The surface isn't supported by this adapter") {
        return Err(eframe::egui_wgpu::WgpuError::NoSurfaceFormatsAvailable.into());
    }
    std::panic::resume_unwind(panic)
}

/// The app with the same arguments as attempt `attempt`, and after a window on WARP (`warp`) with
/// [`WARP_ENV`].
pub fn restart_command(attempt: usize, warp: bool) -> std::io::Result<std::process::Command> {
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command.args(std::env::args_os().skip(1)).env(ATTEMPT_ENV, attempt.to_string());
    if warp {
        command.env(WARP_ENV, "1");
    }
    Ok(command)
}

/// Start [`restart_command`]. On Unix the new app replaces this process (an AppImage keeps its
/// files mounted), and this returns only on failure; elsewhere it starts beside this one, which then
/// exits.
fn restart(attempt: usize, warp: bool) -> std::io::Result<()> {
    log::logger().flush();
    let mut command = restart_command(attempt, warp)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    command.spawn().map(|_| ())
}
