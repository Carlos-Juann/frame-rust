//! Windows desktop wallpaper window hosting (Progman/WorkerW embedding,
//! multi-monitor lifecycle, DPI handling, fullscreen/battery pause, and input forwarding).

pub mod app_embed;
pub mod embed;
pub mod error;
pub mod host;
pub mod input;
pub mod monitor;
pub mod pause;
pub mod raii;
pub mod tray;
pub mod window;

pub use app_embed::{AppWallpaperConfig, EmbeddedAppWallpaper, reparent_window_into_host};
pub use embed::{
    DesktopEmbedTarget, DesktopHierarchySnapshot, EmbeddingMode, SurfaceCompositionHint,
    attach_window_to_desktop, inspect_desktop_hierarchy, list_top_level_shell_windows,
    probe_and_prepare_desktop, refresh_desktop_surface,
};
pub use error::{DesktopHostError, Result};
pub use host::{DesktopHost, DesktopHostConfig, HostFrameEvents};
pub use input::{
    CursorSnapshot, poll_left_mouse_button, project_cursor_to_monitors, register_raw_mouse_input,
    sample_cursor_snapshot,
};
pub use monitor::{
    DEFAULT_DPI, MonitorInfo, MonitorTopologyDiff, PixelRect, enable_per_monitor_dpi_awareness,
    enumerate_monitors, map_screen_rect_to_parent,
};
pub use pause::{
    FullscreenPauseScope, PausePolicy, PauseReason, PauseSignals, evaluate_pause_states,
    query_battery_saver_active, sample_live_pause_signals,
};
pub use tray::{SystemTrayIcon, TrayCommand};
pub use window::{EmbeddedWindowInspection, Synthetic24h2Host, WallpaperWindow};

/// Hints Windows to trim unused load-time heap pages from this process's working set
/// (via `SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, 0)`).
///
/// Safe to call once after heavy one-time scene loading (`.pkg` parsing, image decoding,
/// shader compilation) has dropped its temporary buffers.
pub fn trim_process_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    // SAFETY: `GetCurrentProcess()` returns a pseudo-handle valid for the calling process,
    // and passing `usize::MAX` for both min and max sizes is the documented Win32 signal
    // asking the OS memory manager to trim unused load-time pages from the working set.
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Returns the crate identifier for smoke testing the workspace layout.
#[must_use]
pub const fn crate_name() -> &'static str {
    "frame-desktop-host"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_smoke_test() {
        assert_eq!(crate_name(), "frame-desktop-host");
    }
}
