//! Power-efficiency pause/throttle detection: per-monitor fullscreen apps,
//! Windows Battery Saver, and locked desktop sessions.

use std::collections::HashSet;
use std::mem::size_of;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible,
};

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
    /// Fullscreen pause scope.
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
    /// Foreground window covers this monitor's bounds (borderless fullscreen / maximized video).
    BorderlessFullscreen,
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

    if !policy.pause_on_fullscreen {
        return monitors
            .iter()
            .map(|m| (m.device_name.clone(), PauseReason::Active))
            .collect();
    }

    let any_borderless = signals.foreground_window.is_some_and(|(fg_mon, fg_rect)| {
        monitors.iter().any(|m| {
            m.handle == fg_mon
                && m.bounds
                    .is_covered_by(fg_rect, policy.fullscreen_tolerance_px)
        })
    });

    monitors
        .iter()
        .map(|m| {
            let reason = if signals.exclusive_fullscreen {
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

    PauseSignals {
        session_locked,
        battery_saver_active,
        exclusive_fullscreen,
        foreground_window,
    }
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
        };
        let states = evaluate_pause_states(&monitors, &signals, PausePolicy::default());
        assert_eq!(states[0].1, PauseReason::BorderlessFullscreen);
        assert_eq!(states[1].1, PauseReason::Active);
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
        };
        let states = evaluate_pause_states(&monitors, &battery, PausePolicy::default());
        assert!(states.iter().all(|(_, r)| *r == PauseReason::BatterySaver));

        let locked = PauseSignals {
            session_locked: true,
            battery_saver_active: false,
            exclusive_fullscreen: false,
            foreground_window: None,
        };
        let states = evaluate_pause_states(&monitors, &locked, PausePolicy::default());
        assert!(states.iter().all(|(_, r)| *r == PauseReason::SessionLocked));
    }
}
