//! Windows desktop wallpaper window hosting (Progman/WorkerW embedding,
//! multi-monitor lifecycle, DPI handling, fullscreen/battery pause, and input forwarding).

pub mod embed;
pub mod error;
pub mod host;
pub mod input;
pub mod monitor;
pub mod pause;
pub mod raii;
pub mod window;

pub use embed::{
    DesktopEmbedTarget, DesktopHierarchySnapshot, EmbeddingMode, SurfaceCompositionHint,
    attach_window_to_desktop, inspect_desktop_hierarchy, list_top_level_shell_windows,
    probe_and_prepare_desktop, refresh_desktop_surface,
};
pub use error::{DesktopHostError, Result};
pub use host::{DesktopHost, DesktopHostConfig, HostFrameEvents};
pub use input::{
    CursorSnapshot, project_cursor_to_monitors, register_raw_mouse_input, sample_cursor_snapshot,
};
pub use monitor::{
    DEFAULT_DPI, MonitorInfo, MonitorTopologyDiff, PixelRect, enable_per_monitor_dpi_awareness,
    enumerate_monitors, map_screen_rect_to_parent,
};
pub use pause::{
    FullscreenPauseScope, PausePolicy, PauseReason, PauseSignals, evaluate_pause_states,
    query_battery_saver_active, sample_live_pause_signals,
};
pub use window::{EmbeddedWindowInspection, Synthetic24h2Host, WallpaperWindow};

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
