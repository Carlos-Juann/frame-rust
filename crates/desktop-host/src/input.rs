//! Asynchronous Raw Input (`RIDEV_INPUTSINK`) mouse tracking and monitor-local
//! coordinate projection for wallpapers sitting behind desktop icons.

use std::mem::size_of;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RegisterRawInputDevices};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetCursorPos, WindowFromPoint};

use crate::error::{Result, win32_err};
use crate::monitor::MonitorInfo;

/// HID Generic Desktop Page (`0x01`).
const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
/// HID Generic Mouse Usage (`0x02`).
const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;

/// Latest cursor position projected onto the matching monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorSnapshot {
    /// Device name of the monitor currently containing the cursor.
    pub monitor_device: String,
    /// Cursor position in virtual desktop screen pixels.
    pub screen_xy: (i32, i32),
    /// Cursor position in monitor-local physical pixels.
    pub local_px: (i32, i32),
    /// Normalized cursor position in `[0.0, 1.0] x [0.0, 1.0]`.
    pub normalized_xy: (f32, f32),
    /// Whether the window directly under the cursor belongs to the desktop shell
    /// (`SysListView32`, `SHELLDLL_DefView`, `WorkerW`, `Progman`).
    pub over_desktop: bool,
}

/// Registers asynchronous background raw mouse input (`RIDEV_INPUTSINK`) on `observer_hwnd`.
///
/// Unlike `WH_MOUSE_LL`, Raw Input never blocks the system cursor thread and cannot be
/// silently detached by Windows' `LowLevelHooksTimeout`.
pub fn register_raw_mouse_input(observer_hwnd: HWND) -> Result<()> {
    let device = RAWINPUTDEVICE {
        usUsagePage: HID_USAGE_PAGE_GENERIC,
        usUsage: HID_USAGE_GENERIC_MOUSE,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: observer_hwnd,
    };

    // SAFETY: `device` is a properly initialized single-element slice targeting `observer_hwnd`.
    unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) }
        .map_err(|e| win32_err("RegisterRawInputDevices", e))
}

/// Reads the current virtual cursor coordinates and projects them onto `monitors`.
#[must_use]
pub fn sample_cursor_snapshot(monitors: &[MonitorInfo]) -> Option<CursorSnapshot> {
    let mut pt = POINT::default();
    // SAFETY: `pt` is valid writable memory for `GetCursorPos`.
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return None;
    }

    let over_desktop = is_point_over_desktop(pt);
    project_cursor_to_monitors(pt.x, pt.y, over_desktop, monitors)
}

/// Pure projection of virtual screen `(x, y)` onto the containing monitor in `monitors`.
#[must_use]
pub fn project_cursor_to_monitors(
    screen_x: i32,
    screen_y: i32,
    over_desktop: bool,
    monitors: &[MonitorInfo],
) -> Option<CursorSnapshot> {
    let mon = monitors
        .iter()
        .find(|m| m.bounds.contains_point(screen_x, screen_y))?;

    let local_x = screen_x - mon.bounds.left;
    let local_y = screen_y - mon.bounds.top;
    let w = mon.bounds.width().max(1) as f32;
    let h = mon.bounds.height().max(1) as f32;
    let norm_x = (local_x as f32 / w).clamp(0.0, 1.0);
    let norm_y = (local_y as f32 / h).clamp(0.0, 1.0);

    Some(CursorSnapshot {
        monitor_device: mon.device_name.clone(),
        screen_xy: (screen_x, screen_y),
        local_px: (local_x, local_y),
        normalized_xy: (norm_x, norm_y),
        over_desktop,
    })
}

/// Samples the current and latched primary mouse button state via `GetAsyncKeyState(VK_LBUTTON)`.
///
/// Returns `(is_currently_down, pressed_since_last_poll)` so fast taps between wallpaper render
/// ticks are never missed.
#[must_use]
pub fn poll_left_mouse_button() -> (bool, bool) {
    // SAFETY: `GetAsyncKeyState` is a pure read-only Win32 key-state query taking a virtual-key code.
    let state = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) };
    let is_down = state < 0;
    let was_pressed = (state & 1) != 0;
    (is_down, was_pressed)
}

fn is_point_over_desktop(pt: POINT) -> bool {
    // SAFETY: `WindowFromPoint` returns the window under `pt` (or null).
    let hwnd = unsafe { WindowFromPoint(pt) };
    if hwnd.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is valid writable UTF-16 memory.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    let cls = String::from_utf16_lossy(&buf[..len]);
    matches!(
        cls.as_str(),
        "SysListView32" | "SHELLDLL_DefView" | "WorkerW" | "Progman" | "DirectUIHWND"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::PixelRect;

    #[test]
    fn projects_negative_monitor_cursor_coordinates_accurately() {
        let monitors = vec![
            MonitorInfo {
                device_name: "LEFT".to_string(),
                handle: 1,
                bounds: PixelRect::new(-1920, 0, 0, 1080),
                work_area: PixelRect::new(-1920, 0, 0, 1080),
                dpi_x: 96,
                dpi_y: 96,
                is_primary: false,
            },
            MonitorInfo {
                device_name: "PRIMARY".to_string(),
                handle: 2,
                bounds: PixelRect::new(0, 0, 2560, 1440),
                work_area: PixelRect::new(0, 0, 2560, 1440),
                dpi_x: 144,
                dpi_y: 144,
                is_primary: true,
            },
        ];

        let left_snap = project_cursor_to_monitors(-960, 540, true, &monitors)
            .expect("should hit left monitor");
        assert_eq!(left_snap.monitor_device, "LEFT");
        assert_eq!(left_snap.local_px, (960, 540));
        assert!((left_snap.normalized_xy.0 - 0.5).abs() < 1e-4);
        assert!((left_snap.normalized_xy.1 - 0.5).abs() < 1e-4);

        let right_snap = project_cursor_to_monitors(1280, 720, false, &monitors)
            .expect("should hit primary monitor");
        assert_eq!(right_snap.monitor_device, "PRIMARY");
        assert!(!right_snap.over_desktop);
    }
}
