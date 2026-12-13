//! Power-efficiency pause/throttle detection: per-monitor fullscreen apps,
//! Windows Battery Saver, and locked desktop sessions.

use std::collections::HashSet;
use std::mem::size_of;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetForegroundWindow,
    GetLayeredWindowAttributes, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic,
    IsWindowVisible, IsZoomed, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, WS_DISABLED,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

use crate::monitor::{MonitorInfo, PixelRect};

/// Controls whether a fullscreen window pauses only its own monitor or all monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullscreenPauseScope {
    /// Pause only the monitor covered by the fullscreen app (optimal for multi-monitor).
    PerMonitor,
    /// Pause every monitor whenever any display has a fullscreen app.
    AllMonitors,
}

/// Configuration for automatic rendering pause to minimize idle/gaming resource usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PausePolicy {
    /// Pause when a fullscreen app covers the monitor(s).
    pub pause_on_fullscreen: bool,
    /// Pause when any normal application window is maximized on the monitor(s)
    /// (matches Wallpaper Engine's default "Other application maximized: Pause").
    pub pause_on_maximized: bool,
    /// Fullscreen / maximized pause scope.
    pub fullscreen_scope: FullscreenPauseScope,
    /// Pause rendering when Windows Battery Saver / Energy Saver is active.
    pub pause_on_battery_saver: bool,
    /// Pause rendering when the user session is locked (`Win+L`).
    pub pause_on_session_lock: bool,
    /// Pixel tolerance when checking if a borderless window covers a monitor.
    pub fullscreen_tolerance_px: i32,
}

impl Default for PausePolicy {
    fn default() -> Self {
        Self {
            pause_on_fullscreen: true,
            pause_on_maximized: true,
            fullscreen_scope: FullscreenPauseScope::PerMonitor,
            pause_on_battery_saver: true,
            pause_on_session_lock: true,
            fullscreen_tolerance_px: 2,
        }
    }
}

impl PausePolicy {
    /// Disables all automatic pause triggers (useful for diagnostics and benchmarks).
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            pause_on_fullscreen: false,
            pause_on_maximized: false,
            fullscreen_scope: FullscreenPauseScope::PerMonitor,
            pause_on_battery_saver: false,
            pause_on_session_lock: false,
            fullscreen_tolerance_px: 2,
        }
    }
}

/// Reason a monitor is currently paused (or active).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    /// Not paused; actively rendering.
    Active,
    /// Windows session is locked.
    SessionLocked,
    /// Windows Battery Saver is enabled.
    BatterySaver,
    /// Exclusive D3D/presentation fullscreen app detected via `SHQueryUserNotificationState`.
    ExclusiveFullscreen,
    /// Foreground window covers this monitor's bounds (borderless fullscreen).
    BorderlessFullscreen,
    /// A visible non-shell window is maximized (`IsZoomed` or covers work area) on this monitor.
    MaximizedWindow,
}

impl PauseReason {
    /// Returns `true` if rendering should be paused.
    #[must_use]
    pub const fn is_paused(self) -> bool {
        !matches!(self, Self::Active)
    }
}

/// Pure-logic evaluator of pause state given snapshots of system signals.
#[derive(Debug, Clone)]
pub struct PauseSignals {
    /// Whether the Windows session is locked.
    pub session_locked: bool,
    /// Whether Windows Battery Saver is active.
    pub battery_saver_active: bool,
    /// Whether Windows reports global exclusive fullscreen (`QUNS_RUNNING_D3D_FULL_SCREEN` etc.).
    pub exclusive_fullscreen: bool,
    /// Optional foreground window `(HMONITOR as isize, window_rect)` if non-shell & uncloaked.
    pub foreground_window: Option<(isize, PixelRect)>,
    /// Monitor handles (`HMONITOR as isize`) that currently host a visible maximized window.
    pub maximized_monitors: Vec<isize>,
}

/// Evaluates per-monitor `PauseReason` from collected `PauseSignals` and `PausePolicy`.
#[must_use]
pub fn evaluate_pause_states(
    monitors: &[MonitorInfo],
    signals: &PauseSignals,
    policy: PausePolicy,
) -> Vec<(String, PauseReason)> {
    if policy.pause_on_session_lock && signals.session_locked {
        return monitors
            .iter()
            .map(|m| (m.device_name.clone(), PauseReason::SessionLocked))
            .collect();
    }

    if policy.pause_on_battery_saver && signals.battery_saver_active {
        return monitors
            .iter()
            .map(|m| (m.device_name.clone(), PauseReason::BatterySaver))
            .collect();
    }

    let any_borderless = policy.pause_on_fullscreen
        && signals.foreground_window.is_some_and(|(fg_mon, fg_rect)| {
            monitors.iter().any(|m| {
                m.handle == fg_mon
                    && m.bounds
                        .is_covered_by(fg_rect, policy.fullscreen_tolerance_px)
            })
        });
    let any_maximized = policy.pause_on_maximized && !signals.maximized_monitors.is_empty();

    monitors
        .iter()
        .map(|m| {
            let reason = if policy.pause_on_fullscreen && signals.exclusive_fullscreen {
                match policy.fullscreen_scope {
                    FullscreenPauseScope::AllMonitors => PauseReason::ExclusiveFullscreen,
                    FullscreenPauseScope::PerMonitor => {
                        if let Some((fg_mon, _)) = signals.foreground_window {
                            if fg_mon == m.handle {
                                PauseReason::ExclusiveFullscreen
                            } else {
                                PauseReason::Active
                            }
                        } else {
                            PauseReason::ExclusiveFullscreen
                        }
                    }
                }
            } else if any_borderless {
                match policy.fullscreen_scope {
                    FullscreenPauseScope::AllMonitors => PauseReason::BorderlessFullscreen,
                    FullscreenPauseScope::PerMonitor => {
                        if let Some((fg_mon, fg_rect)) = signals.foreground_window
                            && fg_mon == m.handle
                            && m.bounds
                                .is_covered_by(fg_rect, policy.fullscreen_tolerance_px)
                        {
                            PauseReason::BorderlessFullscreen
                        } else if policy.pause_on_maximized
                            && signals.maximized_monitors.contains(&m.handle)
                        {
                            PauseReason::MaximizedWindow
                        } else {
                            PauseReason::Active
                        }
                    }
                }
            } else if any_maximized {
                match policy.fullscreen_scope {
                    FullscreenPauseScope::AllMonitors => PauseReason::MaximizedWindow,
                    FullscreenPauseScope::PerMonitor => {
                        if signals.maximized_monitors.contains(&m.handle) {
                            PauseReason::MaximizedWindow
                        } else {
                            PauseReason::Active
                        }
                    }
                }
            } else {
                PauseReason::Active
            };
            (m.device_name.clone(), reason)
        })
        .collect()
}

/// Queries live Windows Battery Saver status via `GetSystemPowerStatus`.
#[must_use]
pub fn query_battery_saver_active() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is valid writable memory for `GetSystemPowerStatus`.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() {
        // `SystemStatusFlag == 1` indicates Battery Saver is ON.
        return status.SystemStatusFlag == 1;
    }
    false
}

/// Collects live fullscreen + power signals from Win32/DWM, ignoring Explorer desktop
/// windows and any window handles in `ignored_hwnds` (our own wallpaper/observer windows).
#[must_use]
pub fn sample_live_pause_signals(
    session_locked: bool,
    ignored_hwnds: &HashSet<isize>,
) -> PauseSignals {
    let battery_saver_active = query_battery_saver_active();

    // SAFETY: `SHQueryUserNotificationState` is a pure read-only Shell query.
    // Intentionally excludes `QUNS_BUSY` (which produces false positives on Windows 11
    // non-fullscreen/background states); borderless fullscreen is handled per-monitor
    // via `DWMWA_EXTENDED_FRAME_BOUNDS` below.
    let exclusive_fullscreen = unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| {
        state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE
    });

    let foreground_window = sample_foreground_window(ignored_hwnds);
    let maximized_monitors = sample_maximized_monitors(ignored_hwnds);

    PauseSignals {
        session_locked,
        battery_saver_active,
        exclusive_fullscreen,
        foreground_window,
        maximized_monitors,
    }
}

fn is_shell_or_desktop_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "SHELLDLL_DefView"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "DummyDWMListenerWindow"
            | "EdgeUiInputTopWndClass"
            | "MultitaskingViewFrame"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "Xaml_WindowedPopupClass"
            | "TopLevelWindowForOverflowXamlIsland"
            | "ForegroundStaging"
            | "SysDragImage"
            | "Shell_InputSwitchTopLevelWindow"
            | "ApplicationManager_DesktopShellWindow"
            | "Windows.UI.Input.InputSite.WindowClass"
            | "TaskListThumbnailWnd"
            | "NativeHWNDHost"
            | "Ghost"
    )
}

fn query_window_dwm_bounds(hwnd: HWND) -> Option<PixelRect> {
    let mut rect = RECT::default();
    // SAFETY: Querying `DWMWA_EXTENDED_FRAME_BOUNDS` into `RECT`.
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut rect).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if !dwm_ok {
        // SAFETY: Fallback to `GetWindowRect` if DWM bounds unavailable.
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    }
    Some(PixelRect::from(rect))
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: Querying 4-byte `DWMWA_CLOAKED` attribute on `hwnd`.
    let res = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    res.is_ok() && cloaked != 0
}

fn sample_maximized_monitors(ignored_hwnds: &HashSet<isize>) -> Vec<isize> {
    struct EnumCtx<'a> {
        ignored: &'a HashSet<isize>,
        monitors: Vec<isize>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to `EnumCtx` alive for the synchronous `EnumWindows` call.
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx<'_>) };
        if hwnd.0.is_null() || ctx.ignored.contains(&(hwnd.0 as isize)) {
            return BOOL(1);
        }

        // SAFETY: Read-only window visibility and minimized state checks.
        let visible_and_open =
            unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
        if !visible_and_open || is_window_cloaked(hwnd) {
            return BOOL(1);
        }

        let mut cls_buf = [0u16; 128];
        // SAFETY: `cls_buf` is valid writable UTF-16 memory.
        let len = unsafe { GetClassNameW(hwnd, &mut cls_buf) } as usize;
        let cls = String::from_utf16_lossy(&cls_buf[..len]);
        if is_shell_or_desktop_class(&cls) {
            return BOOL(1);
        }

        // SAFETY: Read-only style & owner queries on valid top-level `hwnd`.
        let (style, ex_style, has_owner) = unsafe {
            let s = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
            (s, ex, !owner.0.is_null())
        };
        // Ignore disabled windows, owned popups/drag ghosts, and tool/no-activate/click-through overlays
        // (even if Windows reports `IsZoomed` on a full-monitor Snap/overlay host).
        let is_overlay_tool =
            (ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0)) != 0;
        if (style & WS_DISABLED.0) != 0 || has_owner || is_overlay_tool {
            return BOOL(1);
        }
        // Ignore invisible/nearly-transparent layered overlays (e.g., Windows 11 Snap Assist / drag host).
        if (ex_style & WS_EX_LAYERED.0) != 0 {
            let mut alpha: u8 = 255;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            // SAFETY: Valid writable out-pointers for `GetLayeredWindowAttributes`.
            if unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)) }
                .is_ok()
                && (flags.0 & LWA_ALPHA.0) != 0
                && alpha < 16
            {
                return BOOL(1);
            }
        }

        let Some(rect) = query_window_dwm_bounds(hwnd) else {
            return BOOL(1);
        };
        if rect.width() < 200 || rect.height() < 200 {
            return BOOL(1);
        }

        // SAFETY: Query monitor hosting this window.
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if hmon.0.is_null() {
            return BOOL(1);
        }

        // Verify the window actually covers the monitor's work area (with a 6px border tolerance)
        // even when `IsZoomed` is true — prevents false pauses while dragging/snapping or on
        // partially restored windows.
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `mi.cbSize` is initialized to `size_of::<MONITORINFO>()`.
        let covers_work_area = if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
            let work = PixelRect::from(mi.rcWork);
            let zoomed = unsafe {
                // SAFETY: Read-only Win32 maximized state query on valid top-level `hwnd`.
                IsZoomed(hwnd).as_bool()
            };
            if zoomed {
                work.is_covered_by(rect, 12)
            } else {
                work.is_covered_by(rect, 4)
            }
        } else {
            false
        };

        if covers_work_area {
            let h = hmon.0 as isize;
            if !ctx.monitors.contains(&h) {
                ctx.monitors.push(h);
            }
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        ignored: ignored_hwnds,
        monitors: Vec::new(),
    };
    // SAFETY: `ctx` lives on the stack for the duration of synchronous `EnumWindows`.
    let _ = unsafe { EnumWindows(Some(enum_cb), LPARAM((&raw mut ctx) as isize)) };
    ctx.monitors
}

fn sample_foreground_window(ignored_hwnds: &HashSet<isize>) -> Option<(isize, PixelRect)> {
    // SAFETY: `GetForegroundWindow` returns the current foreground HWND or null.
    let fg: HWND = unsafe { GetForegroundWindow() };
    if fg.0.is_null() || ignored_hwnds.contains(&(fg.0 as isize)) {
        return None;
    }

    // SAFETY: Checking visibility and minimized state on valid `fg`.
    unsafe {
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return None;
        }
    }

    // Ignore cloaked UWP/background windows.
    let mut cloaked: u32 = 0;
    // SAFETY: Querying 4-byte `DWMWA_CLOAKED` attribute on `fg`.
    let cloaked_res = unsafe {
        DwmGetWindowAttribute(
            fg,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    if cloaked_res.is_ok() && cloaked != 0 {
        return None;
    }

    // Ignore Explorer shell desktop windows (`Progman`, `WorkerW`, `SHELLDLL_DefView`, taskbar).
    let mut cls_buf = [0u16; 128];
    // SAFETY: `cls_buf` is valid writable UTF-16 memory.
    let len = unsafe { GetClassNameW(fg, &mut cls_buf) } as usize;
    let cls = String::from_utf16_lossy(&cls_buf[..len]);
    if matches!(
        cls.as_str(),
        "Progman" | "WorkerW" | "SHELLDLL_DefView" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return None;
    }

    // Prefer DWM extended frame bounds (accurate without invisible drop-shadow borders).
    let mut rect = RECT::default();
    // SAFETY: Querying `DWMWA_EXTENDED_FRAME_BOUNDS` into `RECT`.
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            fg,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut rect).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if !dwm_ok {
        // SAFETY: Fallback to `GetWindowRect` if DWM bounds unavailable.
        unsafe { GetWindowRect(fg, &mut rect) }.ok()?;
    }

    // SAFETY: Finding which monitor contains `fg`.
    let hmon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
    if hmon.0.is_null() {
        return None;
    }

    Some((hmon.0 as isize, PixelRect::from(rect)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(name: &str, handle: isize, rect: PixelRect) -> MonitorInfo {
        MonitorInfo {
            device_name: name.to_string(),
            handle,
            bounds: rect,
            work_area: rect,
            dpi_x: 96,
            dpi_y: 96,
            is_primary: handle == 1,
        }
    }

    #[test]
    fn per_monitor_borderless_pauses_only_covered_display() {
        let monitors = vec![
            mon("DISPLAY1", 1, PixelRect::new(0, 0, 1920, 1080)),
            mon("DISPLAY2", 2, PixelRect::new(1920, 0, 3840, 1080)),
        ];
        let signals = PauseSignals {
            session_locked: false,
            battery_saver_active: false,
            exclusive_fullscreen: false,
            foreground_window: Some((1, PixelRect::new(0, 0, 1920, 1080))),
            maximized_monitors: vec![],
        };
        let states = evaluate_pause_states(&monitors, &signals, PausePolicy::default());
        assert_eq!(states[0].1, PauseReason::BorderlessFullscreen);
        assert_eq!(states[1].1, PauseReason::Active);
    }

    #[test]
    fn per_monitor_maximized_window_pauses_only_that_monitor() {
        let monitors = vec![
            mon("DISPLAY1", 1, PixelRect::new(0, 0, 1920, 1080)),
            mon("DISPLAY2", 2, PixelRect::new(1920, 0, 3840, 1080)),
        ];
        let signals = PauseSignals {
            session_locked: false,
            battery_saver_active: false,
            exclusive_fullscreen: false,
            foreground_window: None,
            maximized_monitors: vec![1],
        };
        let states = evaluate_pause_states(&monitors, &signals, PausePolicy::default());
        assert_eq!(states[0].1, PauseReason::MaximizedWindow);
        assert_eq!(states[1].1, PauseReason::Active);

        let all_policy = PausePolicy {
            fullscreen_scope: FullscreenPauseScope::AllMonitors,
            ..PausePolicy::default()
        };
        let all_states = evaluate_pause_states(&monitors, &signals, all_policy);
        assert!(
            all_states
                .iter()
                .all(|(_, r)| *r == PauseReason::MaximizedWindow)
        );
    }

    #[test]
    fn battery_saver_and_session_lock_pause_all_monitors() {
        let monitors = vec![
            mon("DISPLAY1", 1, PixelRect::new(0, 0, 1920, 1080)),
            mon("DISPLAY2", 2, PixelRect::new(1920, 0, 3840, 1080)),
        ];
        let battery = PauseSignals {
            session_locked: false,
            battery_saver_active: true,
            exclusive_fullscreen: false,
            foreground_window: None,
            maximized_monitors: vec![],
        };
        let states = evaluate_pause_states(&monitors, &battery, PausePolicy::default());
        assert!(states.iter().all(|(_, r)| *r == PauseReason::BatterySaver));

        let locked = PauseSignals {
            session_locked: true,
            battery_saver_active: false,
            exclusive_fullscreen: false,
            foreground_window: None,
            maximized_monitors: vec![],
        };
        let states = evaluate_pause_states(&monitors, &locked, PausePolicy::default());
        assert!(states.iter().all(|(_, r)| *r == PauseReason::SessionLocked));
    }
}
