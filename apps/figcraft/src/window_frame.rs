//! Keeps the custom (undecorated) title bar windows truly borderless on Windows (#1343).
//!
//! winit 0.30 gives an undecorated window the `WS_CAPTION | WS_BORDER` styles and hides the
//! non-client area by spreading the client rect over it (`WM_NCCALCSIZE`). On some systems the
//! desktop compositor still reserves that frame for the window surface: the content is drawn about
//! 30 px low (a black band above it) while the pointer keeps the un-offset client coordinates, so
//! clicks land on something other than what is drawn under them.
//!
//! winit 0.27 omitted those styles for undecorated windows and had no offset. [`WindowFrame`]
//! restores that: it strips `WS_CAPTION` and `WS_BORDER` from every window of this process that
//! draws its own title bar, and has Windows recalculate the frame. winit puts the styles back
//! whenever it changes the window flags (maximize, restore, ...), so the step runs every frame; it
//! reads each style and writes only when it differs, so it costs next to nothing. Without the
//! caption Windows maximizes a window over the whole monitor, taskbar included, so the step also
//! moves a maximized window back into the monitor's work area (#2782), its invisible sizing border
//! past the area's edges so that what is seen of it fills the area (#3350). A window that goes full
//! screen while maximized stays maximized, and winit then keeps its client area inside the work
//! area, leaving a black band where the taskbar was; the step un-maximizes it (#2941).
//!
//! An undecorated window that isn't maximized and has winit's drop shadow gets its client area
//! moved a pixel down, which leaves a thin line along the top of the screen in full screen (#3769).
//! egui-winit only turns the shadow off for a window that opens in full screen, or when its
//! decorations are set, so [`WindowFrame::sync_shadows`] sets them again (unchanged) whenever a
//! window goes in or out of full screen.
//!
//! The same fix is in DesignCraft (#2139) and PhotoCraft (#2401). The long-term fix is in winit
//! (storytold/winit#17); this module goes when the pinned winit has it.
//!
//! The Windows calls go through safe `winsafe` wrappers (the workspace forbids `unsafe`). Which
//! windows are ours is found by enumerating the UI thread's top-level windows of winit's window
//! class: winit creates every window on its event-loop thread, the one that runs the step, so the
//! main window and every other window opened later are covered alike, a file dialog or message box
//! is left alone, and the rest of the desktop's windows are never visited (#2778).

use egui::ViewportIdSet;

/// `WS_BORDER`.
#[cfg(any(windows, test))]
const WS_BORDER: u32 = 0x0080_0000;
/// `WS_CAPTION`, which already includes `WS_BORDER`.
#[cfg(any(windows, test))]
const WS_CAPTION: u32 = 0x00C0_0000;
/// `WS_SYSMENU`, which winit gives every window but a full-screen one.
#[cfg(any(windows, test))]
const WS_SYSMENU: u32 = 0x0008_0000;
/// `WS_MAXIMIZE`.
#[cfg(any(windows, test))]
const WS_MAXIMIZE: u32 = 0x0100_0000;

/// `style` without the OS title bar and frame (`WS_CAPTION`, `WS_BORDER`). The sizing border
/// (`WS_THICKFRAME`) and the window buttons stay, so edge resizing, Aero snap and the system menu
/// keep working, as they did with winit 0.27's undecorated windows. A full-screen window (no
/// `WS_SYSMENU`) also loses `WS_MAXIMIZE`: winit fits a maximized window's client area to the
/// monitor's work area, so one that went full screen while maximized left the taskbar's strip
/// black (#2941). Leaving full screen restores the placement winit saved, maximized again.
#[cfg(any(windows, test))]
pub fn borderless_style(style: u32) -> u32 {
    let full_screen = style & WS_SYSMENU == 0;
    style & !(WS_CAPTION | WS_BORDER | if full_screen { WS_MAXIMIZE } else { 0 })
}

/// The thickest invisible sizing border taken as real (pixels a side); a larger or negative
/// reading is a window in mid-change, and none is used.
#[cfg(any(windows, test))]
const MAX_BORDER: i32 = 64;

/// Where a maximized borderless window goes on a monitor, as `[left, top, right, bottom]`, so
/// that what can be seen of it fills the work area and the taskbar stays visible. Windows
/// maximizes a window without `WS_CAPTION` over the whole monitor instead, covering the taskbar
/// (#2782). The window keeps its sizing border (`WS_THICKFRAME`), which the compositor leaves
/// invisible: `border` is how thick it is on each side (`[left, top, right, bottom]`), and the
/// window reaches that far past the work area, as a maximized window with the system's frame
/// does, or its visible part would stop that far short of the screen's edges (#3350). When the
/// work area is the whole monitor (an auto-hidden taskbar), the window's bottom stays a row above
/// the monitor's: the shell takes a window without a caption whose rect covers the whole monitor
/// for a full-screen one and then won't bring the hidden taskbar up. It compares the window's rect,
/// invisible border included, so that border can't reach past the bottom there, and the visible
/// part ends the border and a row above the screen's bottom edge, as it did before (#2782).
#[cfg(any(windows, test))]
pub fn maximized_rect(monitor: [i32; 4], work: [i32; 4], border: [i32; 4]) -> [i32; 4] {
    let [bl, bt, br, bb] = border.map(|b| if (0..=MAX_BORDER).contains(&b) { b } else { 0 });
    let [l, t, r, b] = work;
    if work == monitor { [l - bl, t - bt, r + br, b - 1] } else { [l - bl, t - bt, r + br, b + bb] }
}

/// Which maximized windows have had their DWM frame refreshed after entering the maximized
/// state, so each entry is refreshed once and a later restore + remaximize is refreshed again.
/// A window is eligible only while it is visible, in the foreground, and the input is idle: a
/// session can restore a window maximized while it is still hidden for its first paint
/// (refreshing it would show the unpainted surface), and the refresh's minimize/restore
/// activates the next window for the moment it runs, so refreshing an inactive window would
/// take focus from the window the user switched to, and refreshing while keys or the pointer
/// are held would let the transient focus loss clear held shortcut state or cancel a pending
/// area selection. An ineligible window stays eligible and is refreshed on a later frame once
/// it is visible, foreground, and idle.
#[cfg(any(windows, test))]
#[derive(Default)]
struct MaximizeRefreshTracker {
    refreshed: Vec<usize>,
}

#[cfg(any(windows, test))]
impl MaximizeRefreshTracker {
    /// Whether `window` (by handle) should have its maximized frame refreshed now.
    fn poll(&mut self, window: usize, zoomed: bool, visible: bool, foreground: bool, idle: bool) -> bool {
        if !zoomed {
            self.refreshed.retain(|&done| done != window);
            return false;
        }
        if self.refreshed.contains(&window) || !visible || !foreground || !idle {
            return false;
        }
        self.refreshed.push(window);
        true
    }

    /// Forgets windows the enumeration no longer sees, so a closed window's handle
    /// cannot suppress the refresh of a later window that reuses it.
    fn forget_missing(&mut self, seen: &[usize]) {
        self.refreshed.retain(|done| seen.contains(done));
    }
}

/// Whether egui's input is idle: no key down, no primary pointer button down, and no modifier
/// held. Starts from the previous frame's input state (`ctx.input` inside the raw-input hook
/// still holds it) and replays this frame's raw events over it, so a click's release in the
/// same batch that brought the maximize counts as up. Read from egui's own state, never from
/// OS key polling: the frame refresh may only run while this holds, so the transient focus
/// loss it causes clears nothing (`WindowFocused(false)` clears held modifiers and cancels a
/// pending area selection, neither of which can exist while idle) and cancels no drag.
pub fn input_idle(ctx: &egui::Context, raw_input: &egui::RawInput) -> bool {
    ctx.input(|input| {
        let mut keys_down = input.keys_down.clone();
        let mut primary_down = input.pointer.primary_down();
        let mut modifiers = input.modifiers;
        for event in &raw_input.events {
            match event {
                egui::Event::Key { key, pressed, .. } => {
                    if *pressed {
                        keys_down.insert(*key);
                    } else {
                        keys_down.remove(key);
                    }
                }
                egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed, .. } => primary_down = *pressed,
                egui::Event::ModifiersChanged(m) => modifiers = *m,
                _ => {}
            }
        }
        keys_down.is_empty() && !primary_down && modifiers == egui::Modifiers::default()
    })
}

/// Removes the self-inflicted focus pair a frame refresh just caused from `events`: the
/// `WindowFocused(false)` of the minimize and the empty `ModifiersChanged` winit sends with
/// it, up to the matching `WindowFocused(true)` of the restore, when the window is focused
/// again by the time the batch is read (`focused_now`). The refresh runs synchronously
/// (minimize, then restore, in one call), so the pair always arrives together in the next
/// batch with focus already back; a `WindowFocused(false)` with no regain in the batch, or a
/// window that is no longer focused, is a real focus loss and is left untouched. Returns
/// whether a pair was removed. Runs in the raw-input hook, before any frame code reads the
/// events, so no focus-loss event reaches egui or the app for a refresh.
fn swallow_self_focus_pair(events: &mut Vec<egui::Event>, focused_now: bool) -> bool {
    if !focused_now {
        return false;
    }
    let Some(lost) = events.iter().position(|e| matches!(e, egui::Event::WindowFocused(false))) else {
        return false;
    };
    let Some(gained) = events[lost..].iter().position(|e| matches!(e, egui::Event::WindowFocused(true))).map(|i| i + lost) else {
        return false;
    };
    // winit sends the empty modifiers just before the loss, so the removal reaches back over
    // the empty modifier changes contiguous with it.
    let mut start = lost;
    while start > 0 && matches!(&events[start - 1], egui::Event::ModifiersChanged(m) if *m == egui::Modifiers::default()) {
        start -= 1;
    }
    let mut index = 0;
    events.retain(|e| {
        let keep = !(index == lost
            || (start..=gained).contains(&index)
                && (matches!(e, egui::Event::ModifiersChanged(m) if *m == egui::Modifiers::default())
                    || (lost < index && matches!(e, egui::Event::PointerGone))));
        index += 1;
        keep
    });
    true
}

/// The per-frame step that keeps the windows borderless; a no-op where the OS draws the frame
/// (macOS, Linux, the BSDs), where the app uses the system title bar, and in the browser.
pub struct WindowFrame {
    step: Option<Box<dyn FnMut(bool) -> bool>>,
    /// The windows that were full screen when [`Self::sync_shadows`] last looked.
    full_screen: ViewportIdSet,
    /// The last step refreshed a window, so the next batch's self-inflicted focus pair is
    /// swallowed before the frame reads it (see [`swallow_self_focus_pair`]).
    swallow_focus: bool,
}

impl WindowFrame {
    /// The step for an app whose windows draw their own title bar when `custom_titlebar`.
    pub fn new(custom_titlebar: bool) -> Self {
        Self { step: platform::step(custom_titlebar), full_screen: ViewportIdSet::default(), swallow_focus: false }
    }

    /// Run the step; call it once per frame, before the frame is laid out. `input_idle` is
    /// whether egui's input is idle this frame (see [`input_idle`]): a refresh only runs
    /// while it holds. Any focus pair the previous frame's refresh caused is removed from
    /// `raw_input` first, so it never reaches the frame.
    pub fn run(&mut self, raw_input: &mut egui::RawInput, input_idle: bool) {
        if self.swallow_focus {
            let focused_now = raw_input.viewports.get(&raw_input.viewport_id).and_then(|info| info.focused) == Some(true);
            if swallow_self_focus_pair(&mut raw_input.events, focused_now) {
                self.swallow_focus = false;
            } else if !focused_now || raw_input.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))) {
                // A real, unregained focus loss: its later regain is its own, not the
                // refresh's, so stop waiting for the refresh's pair.
                self.swallow_focus = false;
            }
            // Otherwise the pair has not arrived yet; keep waiting for the next batch.
        }
        if let Some(step) = self.step.as_mut()
            && step(input_idle)
        {
            self.swallow_focus = true;
        }
    }

    /// Refresh the shadow when a custom-title-bar window enters or leaves full screen.
    pub fn sync_shadows(&mut self, ctx: &egui::Context, raw: &egui::RawInput) {
        if self.step.is_none() {
            return;
        }
        self.full_screen.retain(|id| raw.viewports.contains_key(id));
        for (&id, info) in &raw.viewports {
            let changed = match info.fullscreen {
                Some(true) => self.full_screen.insert(id),
                Some(false) => self.full_screen.remove(&id),
                None => continue,
            };
            if changed {
                // Every window is undecorated here; egui-winit sets the shadow from the
                // full-screen state as it applies this.
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Decorations(false));
            }
        }
    }

    #[cfg(test)]
    fn with_step(step: Box<dyn FnMut(bool) -> bool>) -> Self {
        Self { step: Some(step), full_screen: ViewportIdSet::default(), swallow_focus: false }
    }
}

#[cfg(windows)]
mod platform {
    use winsafe::{DwmAttr, HWND, HwndPlace, POINT, RECT, SIZE, co};

    /// winit's window class (`WindowAttributes`' default `class_name`).
    const WINIT_CLASS: &str = "Window Class";

    /// A step that strips the frame styles from the calling thread's winit windows each call, or
    /// `None` when the app uses the system title bar (the windows are decorated).
    pub fn step(custom_titlebar: bool) -> Option<Box<dyn FnMut(bool) -> bool>> {
        if !custom_titlebar {
            return None;
        }
        let mut tracker = super::MaximizeRefreshTracker::default();
        let mut seen: Vec<usize> = Vec::new();
        Some(Box::new(move |input_idle| {
            let mut cycled = false;
            seen.clear();
            let foreground = HWND::GetForegroundWindow().map(|fg| fg.ptr() as usize);
            // Only this thread's windows: enumerating the whole desktop each frame cost several
            // percent of the UI thread (#2778). The windows are handed over as real `HWND`s.
            let _ = winsafe::EnumThreadWindows(winsafe::GetCurrentThreadId(), |hwnd| {
                if matches!(hwnd.GetClassName().as_deref(), Ok(WINIT_CLASS)) {
                    strip(&hwnd);
                    let id = hwnd.ptr() as usize;
                    seen.push(id);
                    // winit's maximize path (SW_MAXIMIZE + SWP_FRAMECHANGED) leaves DWM's
                    // 1px non-client frame on the top/left edges; a transition-disabled
                    // minimize/restore forces DWM to rebuild the maximized frame cleanly.
                    // The tracker defers this while the window is hidden, not foreground, or
                    // the input is not idle.
                    if tracker.poll(id, hwnd.IsZoomed(), hwnd.IsWindowVisible(), foreground == Some(id), input_idle) {
                        cycled = true;
                        let _ = hwnd.DwmSetWindowAttribute(DwmAttr::TransitionsForceDisabled(true));
                        hwnd.ShowWindow(co::SW::MINIMIZE);
                        hwnd.ShowWindow(co::SW::RESTORE);
                        // Minimizing handed the top spot to the next window; restoring alone
                        // does not always take it back (the other window stays on top of the
                        // maximized one), so raise this window explicitly.
                        let _ = hwnd.BringWindowToTop();
                        let _ = hwnd.SetForegroundWindow();
                        let _ = hwnd.DwmSetWindowAttribute(DwmAttr::TransitionsForceDisabled(false));
                    }
                }
                true
            });
            tracker.forget_missing(&seen);
            cycled
        }))
    }

    /// Removes the styles [`super::borderless_style`] drops and has Windows recalculate the frame;
    /// a no-op once they are gone.
    fn strip(hwnd: &HWND) {
        fit_maximized(hwnd);
        let style = hwnd.style();
        // The decision is the tested arithmetic; the write uses the same bits as winsafe's flags.
        if super::borderless_style(style.raw()) == style.raw() {
            return;
        }
        let mut drop = co::WS::CAPTION | co::WS::BORDER;
        if !style.has(co::WS::SYSMENU) {
            drop |= co::WS::MAXIMIZE;
        }
        hwnd.set_style(style & !drop);
        let _ = hwnd.SetWindowPos(
            HwndPlace::None,
            POINT::new(),
            SIZE::new(),
            co::SWP::FRAMECHANGED | co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOZORDER | co::SWP::NOACTIVATE,
        );
    }

    /// Moves a maximized window into its monitor's work area ([`super::maximized_rect`]); a no-op
    /// once it is there. A full-screen window has no sizing border and keeps the whole monitor.
    fn fit_maximized(hwnd: &HWND) {
        if !hwnd.IsZoomed() || !hwnd.style().has(co::WS::THICKFRAME) {
            return;
        }
        let Ok(info) = hwnd.MonitorFromWindow(co::MONITOR::DEFAULTTONEAREST).GetMonitorInfo() else {
            return;
        };
        let edges = |r: RECT| [r.left, r.top, r.right, r.bottom];
        let Ok(window) = hwnd.GetWindowRect().map(edges) else {
            return;
        };
        let fit = super::maximized_rect(edges(info.rcMonitor), edges(info.rcWork), invisible_border(hwnd, window));
        if window == fit {
            return;
        }
        let [l, t, r, b] = fit;
        let _ = hwnd.SetWindowPos(HwndPlace::None, POINT::with(l, t), SIZE::with(r - l, b - t), co::SWP::NOZORDER | co::SWP::NOACTIVATE);
    }

    /// How far the compositor draws the window inside its `window` rect on each side
    /// (`[left, top, right, bottom]`): its invisible sizing border. None when it can't be read.
    fn invisible_border(hwnd: &HWND, window: [i32; 4]) -> [i32; 4] {
        match hwnd.DwmGetWindowAttribute(co::DWMWA::EXTENDED_FRAME_BOUNDS) {
            Ok(winsafe::DwmAttr::ExtendedFrameBounds(v)) => [v.left - window[0], v.top - window[1], window[2] - v.right, window[3] - v.bottom],
            _ => [0; 4],
        }
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn step(_custom_titlebar: bool) -> Option<Box<dyn FnMut(bool) -> bool>> {
        None
    }
}

#[cfg(test)]
mod window_frame_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{MaximizeRefreshTracker, WS_BORDER, WS_CAPTION, WS_MAXIMIZE, WS_SYSMENU, WindowFrame, borderless_style, maximized_rect};

    #[cfg(windows)]
    #[test]
    fn the_style_bits_match_winsafes() {
        use winsafe::co;
        assert_eq!(co::WS::CAPTION.raw(), WS_CAPTION);
        assert_eq!(co::WS::BORDER.raw(), WS_BORDER);
        assert_eq!(co::WS::SYSMENU.raw(), WS_SYSMENU);
        assert_eq!(co::WS::MAXIMIZE.raw(), WS_MAXIMIZE);
    }

    const WS_THICKFRAME: u32 = 0x0004_0000;
    const WS_MINIMIZEBOX: u32 = 0x0002_0000;
    const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;

    #[test]
    fn the_borderless_style_drops_the_caption_and_border_only() {
        let decorated = WS_CAPTION | WS_BORDER | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_VISIBLE;
        let bare = borderless_style(decorated);
        assert_eq!(bare & WS_CAPTION, 0, "caption gone");
        assert_eq!(bare & WS_BORDER, 0, "border gone");
        assert_eq!(bare & WS_THICKFRAME, WS_THICKFRAME, "edge resizing kept");
        assert_eq!(bare & (WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_SYSMENU), WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_SYSMENU, "window buttons kept");
        assert_eq!(bare & WS_VISIBLE, WS_VISIBLE, "unrelated bits kept");
    }

    #[test]
    fn an_already_borderless_style_is_unchanged_so_no_frame_change_is_made() {
        let bare = WS_THICKFRAME | WS_SYSMENU | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_VISIBLE;
        assert_eq!(borderless_style(bare), bare);
        assert_eq!(borderless_style(borderless_style(bare | WS_CAPTION)), bare);
    }

    #[test]
    fn a_full_screen_window_is_not_kept_maximized() {
        let windowed = WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_VISIBLE | WS_MAXIMIZE;
        assert_eq!(borderless_style(windowed) & WS_MAXIMIZE, WS_MAXIMIZE, "a maximized window stays maximized");
        // winit's full-screen styles: the overlapped-window bits (system menu included) are gone.
        let full = WS_CAPTION | WS_BORDER | WS_VISIBLE | WS_MAXIMIZE;
        assert_eq!(borderless_style(full) & WS_MAXIMIZE, 0, "full screen from maximized: client fills the monitor");
        assert_eq!(borderless_style(full) & WS_VISIBLE, WS_VISIBLE, "unrelated bits kept");
    }

    #[test]
    fn a_maximized_window_leaves_the_taskbar_uncovered() {
        // A 1440-pixel-high monitor with a 48-pixel taskbar along the bottom.
        let (monitor, work) = ([0, 0, 2560, 1440], [0, 0, 2560, 1392]);
        assert_eq!(maximized_rect(monitor, work, [0; 4]), work, "fills the work area, not the monitor");
        // An auto-hidden taskbar: the work area is the whole monitor, which must not be covered whole.
        let [l, t, r, b] = maximized_rect(monitor, monitor, [0; 4]);
        assert!(l >= 0 && t >= 0 && r <= 2560 && b <= 1440, "inside the monitor");
        assert!((r - l) * (b - t) < 2560 * 1440, "smaller than the monitor");
    }

    #[test]
    fn a_maximized_window_shows_no_gap_at_the_screens_edges() {
        // A 1920x1080 monitor with a 40-pixel taskbar, and a 7-pixel invisible sizing border.
        let (monitor, work, border) = ([0, 0, 1920, 1080], [0, 0, 1920, 1040], [7; 4]);
        let [l, t, r, b] = maximized_rect(monitor, work, border);
        assert_eq!([l, t, r, b], [-7, -7, 1927, 1047], "the border reaches past the work area");
        // What is seen of it (inside the border) is the work area exactly.
        assert_eq!([l + 7, t + 7, r - 7, b - 7], work);
        // On a second monitor to the left, the same.
        let (monitor, work) = ([-1920, 183, 0, 1263], [-1920, 183, 0, 1215]);
        assert_eq!(maximized_rect(monitor, work, [6, 6, 6, 6]), [-1926, 177, 6, 1221]);
    }

    #[test]
    fn with_an_auto_hidden_taskbar_the_window_never_covers_the_monitor() {
        let monitor = [0, 0, 1920, 1080];
        let [l, t, r, b] = maximized_rect(monitor, monitor, [7; 4]);
        assert_eq!([l, t, r], [-7, -7, 1927], "no gap at the left, top and right");
        assert_eq!(b, 1079, "the window's rect leaves the bottom row uncovered, so the taskbar can come up");
        // Its visible part: the work area but the border and that row at the bottom.
        assert_eq!([l + 7, t + 7, r - 7, b - 7], [0, 0, 1920, 1072]);
        // Without a border reading, only the row.
        assert_eq!(maximized_rect(monitor, monitor, [0; 4]), [0, 0, 1920, 1079]);
    }

    #[test]
    fn an_unlikely_border_reading_is_ignored() {
        let (monitor, work) = ([0, 0, 2560, 1440], [0, 0, 2560, 1392]);
        assert_eq!(maximized_rect(monitor, work, [-7, 500, 0, 7]), [0, 0, 2560, 1399]);
    }

    #[test]
    fn the_step_runs_each_time_the_frame_runs_it() {
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let mut frame = WindowFrame::with_step(Box::new(move |_| {
            n.fetch_add(1, Ordering::SeqCst);
            false
        }));
        let mut raw = egui::RawInput::default();
        for _ in 0..3 {
            frame.run(&mut raw, true);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn only_going_in_or_out_of_full_screen_resets_the_shadow() {
        let ctx = egui::Context::default();
        let mut frame = WindowFrame::with_step(Box::new(|_| false));
        let mut input = egui::RawInput::default();
        let mut refreshes_shadow = |fullscreen| {
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().fullscreen = fullscreen;
            frame.sync_shadows(&ctx, &input);
            let mut output = ctx.run_ui(input.clone(), |_| {});
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Decorations(false))
        };

        assert!(!refreshes_shadow(Some(false)));
        assert!(refreshes_shadow(Some(true)), "entering full screen removes the shadow");
        assert!(!refreshes_shadow(None));
        assert!(!refreshes_shadow(Some(true)), "staying full screen needs no frame change");
        assert!(refreshes_shadow(Some(false)), "leaving full screen restores the shadow");
        assert!(!refreshes_shadow(Some(false)));
    }

    #[test]
    fn a_hidden_maximized_window_stays_eligible_until_it_is_shown() {
        // A restored session can hold a window maximized while hidden for its first paint;
        // refreshing it then would show the unpainted surface, so it waits, then refreshes once.
        let mut tracker = MaximizeRefreshTracker::default();
        assert!(!tracker.poll(1, true, false, true, true), "hidden: not refreshed");
        assert!(!tracker.poll(1, true, false, true, true), "still hidden: still waiting");
        assert!(tracker.poll(1, true, true, true, true), "shown: refreshed");
        assert!(!tracker.poll(1, true, true, true, true), "refreshing again would need a new entry");
    }

    #[test]
    fn an_inactive_maximized_window_stays_eligible_until_it_is_foreground() {
        // The refresh's minimize/restore activates its window, so a window the user has
        // already switched away from must not be refreshed from under them.
        let mut tracker = MaximizeRefreshTracker::default();
        assert!(!tracker.poll(1, true, true, false, true), "inactive: not refreshed");
        assert!(tracker.poll(1, true, true, true, true), "foreground again: refreshed");
        assert!(!tracker.poll(1, true, true, true, true), "and only once per entry");
    }

    #[test]
    fn restoring_and_remaximizing_refreshes_again() {
        let mut tracker = MaximizeRefreshTracker::default();
        assert!(tracker.poll(1, true, true, true, true));
        assert!(!tracker.poll(1, false, true, true, true), "restored: nothing to refresh");
        assert!(tracker.poll(1, true, true, true, true), "remaximized: refreshed again");
    }

    #[test]
    fn a_window_that_disappears_is_forgotten() {
        let mut tracker = MaximizeRefreshTracker::default();
        assert!(tracker.poll(1, true, true, true, true));
        tracker.forget_missing(&[2]);
        assert!(tracker.poll(1, true, true, true, true), "a reused handle is not suppressed");
        tracker.forget_missing(&[1]);
        assert!(!tracker.poll(1, true, true, true, true), "a window still seen stays refreshed");
    }

    #[test]
    fn no_step_is_fine() {
        // Decorated windows and other platforms have no step; running must do nothing.
        let mut frame = WindowFrame::new(false);
        frame.run(&mut egui::RawInput::default(), true);
    }

    #[test]
    fn a_busy_input_maximized_window_stays_eligible_until_idle() {
        // The refresh's transient focus loss must not clear held keys or cancel a pending
        // area selection, so it waits while input is busy and refreshes once idle.
        let mut tracker = MaximizeRefreshTracker::default();
        assert!(!tracker.poll(1, true, true, true, false), "busy: not refreshed");
        assert!(tracker.poll(1, true, true, true, true), "idle: refreshed");
        assert!(!tracker.poll(1, true, true, true, true), "and only once per entry");
    }

    #[test]
    fn idle_replays_this_batch_over_last_frame() {
        // The click that maximized releases the pointer in this batch: that counts as up.
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        });
        let mut held_key = egui::RawInput::default();
        held_key.events.push(egui::Event::Key {
            key: egui::Key::Space,
            physical_key: Some(egui::Key::Space),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        });
        let _ = ctx.run_ui(raw.clone(), |_| {});
        assert!(super::input_idle(&ctx, &raw), "the release in this batch counts as up");
        assert!(!super::input_idle(&ctx, &held_key), "a key pressed in this batch is held");
    }

    #[test]
    fn the_self_inflicted_focus_pair_is_swallowed_but_a_real_loss_is_not() {
        use egui::Event;
        let empty = egui::Modifiers::default();
        let mut pair = vec![
            Event::PointerMoved(egui::Pos2::ZERO),
            Event::ModifiersChanged(empty),
            Event::WindowFocused(false),
            Event::PointerGone,
            Event::ModifiersChanged(empty),
            Event::ModifiersChanged(egui::Modifiers::SHIFT),
            Event::WindowFocused(true),
        ];
        assert!(super::swallow_self_focus_pair(&mut pair, true), "regained in the same batch: swallowed");
        assert_eq!(
            pair,
            vec![Event::PointerMoved(egui::Pos2::ZERO), Event::ModifiersChanged(egui::Modifiers::SHIFT), Event::WindowFocused(true),],
            "only the loss, its empty modifiers and the pointer-gone go"
        );

        let mut real_loss = vec![Event::WindowFocused(false)];
        assert!(!super::swallow_self_focus_pair(&mut real_loss, true), "no regain in the batch: kept");
        assert_eq!(real_loss, vec![Event::WindowFocused(false)]);

        let mut unfocused = vec![Event::WindowFocused(false), Event::WindowFocused(true)];
        assert!(!super::swallow_self_focus_pair(&mut unfocused, false), "window no longer focused: kept");
        assert_eq!(unfocused.len(), 2);
    }
}
