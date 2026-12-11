//! Data model for `project.json`, `scene.json`, materials, effects,
//! particle systems, puppet rigs, and Steam library resolution.

pub mod project;
pub mod steam;

pub use project::{
    ComboOption, ProjectError, ProjectGeneral, ProjectProperty, Result, WallpaperProject,
    WallpaperType,
};
pub use steam::{WALLPAPER_ENGINE_APP_ID, WallpaperEnginePaths, parse_steam_library_paths};

/// Returns the crate identifier for smoke testing the workspace layout.
#[must_use]
pub const fn crate_name() -> &'static str {
    "frame-scene"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_smoke_test() {
        assert_eq!(crate_name(), "frame-scene");
    }
}
