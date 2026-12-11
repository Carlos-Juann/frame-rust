//! Windows desktop wallpaper window hosting (Progman/WorkerW embedding,
//! multi-monitor lifecycle, DPI handling, and input forwarding).

pub mod embed;
pub mod error;
pub mod monitor;
pub mod raii;
pub mod window;

pub use embed::{
    DesktopEmbedTarget, DesktopHierarchySnapshot, EmbeddingMode, SurfaceCompositionHint,
    attach_window_to_desktop, inspect_desktop_hierarchy, list_top_level_shell_windows,
    probe_and_prepare_desktop, refresh_desktop_surface,
};
pub use error::{DesktopHostError, Result};
pub use monitor::{
    DEFAULT_DPI, MonitorInfo, MonitorTopologyDiff, PixelRect, enable_per_monitor_dpi_awareness,
    enumerate_monitors, map_screen_rect_to_parent,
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
