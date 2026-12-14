//! Persistent user configuration (`%APPDATA%\frame-rust\settings.json`) with atomic writes.
//!
//! Stores global engine preferences (FPS, audio volume/mute, pause policy, GPU preference,
//! extra library folders) alongside per-monitor wallpaper assignments and per-wallpaper
//! `project.json` user property overrides.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current configuration schema version.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// Per-wallpaper playback audio override stored under `AppSettings::wallpaper_audio`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WallpaperAudioOverride {
    /// Mute this specific wallpaper's audio/music while keeping global audio unmuted.
    #[serde(default)]
    pub muted: bool,
    /// Optional per-wallpaper volume percentage (`0..=100`); `None` inherits `master_volume`.
    #[serde(default)]
    pub volume: Option<u8>,
}

/// Wallpaper assignment and per-wallpaper user property overrides for one display.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MonitorWallpaperAssignment {
    /// Directory (or direct entry file) of the assigned wallpaper.
    pub wallpaper_path: PathBuf,
    /// Optional user overrides for `project.json` `general.properties` (key -> JSON value).
    #[serde(default)]
    pub property_overrides: BTreeMap<String, Value>,
}

/// Top-level persistent `frame-rust` configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    /// Schema version for forward migrations.
    pub version: u32,
    /// Quality preset identifier (`"low"`, `"medium"`, `"high"`, `"ultra"`, or `"custom"`).
    pub quality_preset: String,
    /// Target live wallpaper framerate (`1..=240`, default `30`).
    pub target_fps: u32,
    /// Off-screen render resolution scale percentage (`50`, `75`, or `100`, default `100`).
    pub render_scale_percent: u8,
    /// Particle density / count percentage (`25..=100`, default `100`).
    pub particle_density_percent: u8,
    /// Enable scene post-processing bloom (`general.bloom`, default `true`).
    pub bloom_enabled: bool,
    /// Real-time 3D shadow map quality (`"off"`, `"medium"`, or `"high"`, default `"high"`).
    pub shadow_quality: String,
    /// Enable planar 3D floor reflections (`_rt_Reflection`, default `true`).
    pub reflections_enabled: bool,
    /// Enable on-demand half-res 3D screen-space ambient occlusion (`SCENESSAO`, default `true`).
    pub ssao_enabled: bool,
    /// Master volume percentage (`0..=100`, default `100`).
    pub master_volume: u8,
    /// Global audio mute toggle (default `false`).
    pub muted: bool,
    /// Pause rendering and sound when a fullscreen application covers a monitor.
    pub pause_on_fullscreen: bool,
    /// Pause rendering and sound when a maximized window covers a monitor.
    pub pause_on_maximized: bool,
    /// Pause when Windows Battery Saver is active.
    pub pause_on_battery_saver: bool,
    /// Prefer high-performance discrete GPU instead of `LowPower` iGPU (default `false`).
    pub high_perf_gpu: bool,
    /// Minimize UI window to system tray instead of exiting when clicking Close (`X`, default `true`).
    pub close_to_tray: bool,
    /// Launch `frame-ui --minimized` automatically when signing into Windows (default `false`).
    pub start_with_windows: bool,
    /// Automatically check GitHub Releases for newer `frame-rust` versions on startup (default `true`).
    pub check_for_updates: bool,
    /// Whether the user has completed or skipped the first-run setup wizard.
    pub onboarding_completed: bool,
    /// Whether the user has dismissed the Steam Workshop first-visit info guide.
    pub workshop_notice_dismissed: bool,
    /// Automatic playlist wallpaper rotation interval in minutes (`0` = disabled).
    pub playlist_interval_minutes: u32,
    /// Rotate only through Favorite wallpapers when playlist auto-cycle is enabled.
    pub playlist_favorites_only: bool,
    /// Pick next playlist wallpaper randomly instead of sequentially.
    pub playlist_shuffle: bool,
    /// Favorite wallpaper normalized keys (`normalize_wallpaper_key`).
    #[serde(default)]
    pub favorites: Vec<String>,
    /// Optional manual override for Wallpaper Engine's `assets/` directory.
    pub we_assets_override: Option<PathBuf>,
    /// Additional user wallpaper folders scanned alongside Steam Workshop.
    pub extra_library_dirs: Vec<PathBuf>,
    /// Standalone external wallpaper files/folders imported directly by the user
    /// (`.mp4`, `.mkv`, `.webm`, `.gif`, `.png`, `.jpg`, `.html`, `.exe`, `scene.pkg`).
    #[serde(default)]
    pub imported_wallpapers: Vec<PathBuf>,
    /// Per-monitor wallpaper assignments keyed by Windows display device name
    /// (e.g. `\\.\DISPLAY1`) or `"default"` fallback.
    pub monitors: BTreeMap<String, MonitorWallpaperAssignment>,
    /// Persistent per-wallpaper user property overrides keyed by normalized wallpaper path
    /// (lowercase forward-slash path) so customizations survive switching between wallpapers.
    #[serde(default)]
    pub wallpaper_properties: BTreeMap<String, BTreeMap<String, Value>>,
    /// Persistent per-wallpaper playback audio overrides (mute & optional volume) keyed by
    /// normalized wallpaper path.
    #[serde(default)]
    pub wallpaper_audio: BTreeMap<String, WallpaperAudioOverride>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: SETTINGS_SCHEMA_VERSION,
            quality_preset: "high".to_string(),
            target_fps: 30,
            render_scale_percent: 100,
            particle_density_percent: 100,
            bloom_enabled: true,
            shadow_quality: "high".to_string(),
            reflections_enabled: true,
            ssao_enabled: true,
            master_volume: 100,
            muted: false,
            pause_on_fullscreen: true,
            pause_on_maximized: true,
            pause_on_battery_saver: true,
            high_perf_gpu: false,
            close_to_tray: true,
            start_with_windows: false,
            check_for_updates: true,
            onboarding_completed: false,
            workshop_notice_dismissed: false,
            playlist_interval_minutes: 0,
            playlist_favorites_only: false,
            playlist_shuffle: true,
            favorites: Vec::new(),
            we_assets_override: None,
            extra_library_dirs: Vec::new(),
            imported_wallpapers: Vec::new(),
            monitors: BTreeMap::new(),
            wallpaper_properties: BTreeMap::new(),
            wallpaper_audio: BTreeMap::new(),
        }
    }
}

impl AppSettings {
    /// Returns the default per-user Windows config path (`%APPDATA%\frame-rust\settings.json`).
    #[must_use]
    pub fn default_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA")
            && !appdata.trim().is_empty()
        {
            return PathBuf::from(appdata)
                .join("frame-rust")
                .join("settings.json");
        }
        PathBuf::from("frame-rust-settings.json")
    }

    /// Loads settings from `path`, returning [`Self::default`] if the file does not exist yet.
    pub fn load_or_default(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read settings `{}`: {e}", path.display()))?;
        let mut parsed: Self = serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse settings `{}`: {e}", path.display()))?;
        parsed.sanitize();
        Ok(parsed)
    }

    /// Serializes these settings as pretty-printed JSON.
    pub fn to_pretty_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("failed to serialize settings: {e}"))
    }

    /// Saves settings atomically (`write .tmp` -> `rename`) so a crash never leaves half-written JSON.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create config dir `{}`: {e}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("failed to serialize settings: {e}"))?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json).map_err(|e| {
            format!(
                "failed to write temp settings `{}`: {e}",
                tmp_path.display()
            )
        })?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp_path, path)
            .map_err(|e| format!("failed to commit settings `{}`: {e}", path.display()))?;
        Ok(())
    }

    /// Assigns `wallpaper_path` to `monitor_key` (e.g. `\\.\DISPLAY1` or `"default"`), preserving
    /// existing property overrides if the same wallpaper is re-assigned.
    pub fn set_monitor_wallpaper(
        &mut self,
        monitor_key: impl Into<String>,
        wallpaper_path: PathBuf,
    ) {
        let key = monitor_key.into();
        let entry = self.monitors.entry(key).or_default();
        if entry.wallpaper_path != wallpaper_path {
            entry.wallpaper_path = wallpaper_path;
            entry.property_overrides.clear();
        }
    }

    /// Resolves the assignment for `monitor_device`, falling back to `"default"`.
    #[must_use]
    pub fn assignment_for_monitor(
        &self,
        monitor_device: &str,
    ) -> Option<&MonitorWallpaperAssignment> {
        self.monitors
            .get(monitor_device)
            .or_else(|| self.monitors.get("default"))
    }

    /// Returns merged user property overrides for `wallpaper_path` (checking both
    /// `wallpaper_properties` and any matching monitor assignment).
    #[must_use]
    pub fn property_overrides_for_path(&self, wallpaper_path: &Path) -> BTreeMap<String, Value> {
        let key = normalize_wallpaper_key(wallpaper_path);
        let mut merged = BTreeMap::new();
        for assignment in self.monitors.values() {
            if normalize_wallpaper_key(&assignment.wallpaper_path) == key {
                for (k, v) in &assignment.property_overrides {
                    merged.insert(k.clone(), v.clone());
                }
            }
        }
        if let Some(saved) = self.wallpaper_properties.get(&key) {
            for (k, v) in saved {
                merged.insert(k.clone(), v.clone());
            }
        }
        merged
    }

    /// Saves per-wallpaper property overrides for `wallpaper_path` and mirrors them onto
    /// any monitor currently assigned to that wallpaper.
    pub fn set_property_overrides_for_path(
        &mut self,
        wallpaper_path: &Path,
        overrides: BTreeMap<String, Value>,
    ) {
        let key = normalize_wallpaper_key(wallpaper_path);
        if overrides.is_empty() {
            self.wallpaper_properties.remove(&key);
        } else {
            self.wallpaper_properties
                .insert(key.clone(), overrides.clone());
        }
        for assignment in self.monitors.values_mut() {
            if normalize_wallpaper_key(&assignment.wallpaper_path) == key {
                assignment.property_overrides = overrides.clone();
            }
        }
    }

    /// Returns the saved per-wallpaper audio override for `wallpaper_path` (default unmuted / inherit volume).
    #[must_use]
    pub fn audio_override_for_path(&self, wallpaper_path: &Path) -> WallpaperAudioOverride {
        let key = normalize_wallpaper_key(wallpaper_path);
        self.wallpaper_audio.get(&key).cloned().unwrap_or_default()
    }

    /// Saves per-wallpaper audio mute and optional volume override for `wallpaper_path`.
    pub fn set_audio_override_for_path(
        &mut self,
        wallpaper_path: &Path,
        muted: bool,
        volume: Option<u8>,
    ) {
        let key = normalize_wallpaper_key(wallpaper_path);
        let clamped_vol = volume.map(|v| v.min(100));
        if !muted && clamped_vol.is_none() {
            self.wallpaper_audio.remove(&key);
        } else {
            self.wallpaper_audio.insert(
                key,
                WallpaperAudioOverride {
                    muted,
                    volume: clamped_vol,
                },
            );
        }
    }

    /// Resolves effective `(volume_0_to_100, muted)` for `wallpaper_path`, merging global and
    /// per-wallpaper audio settings.
    #[must_use]
    pub fn effective_audio_for_path(&self, wallpaper_path: &Path) -> (u8, bool) {
        let ov = self.audio_override_for_path(wallpaper_path);
        let eff_vol = ov.volume.unwrap_or(self.master_volume).min(100);
        let eff_muted = self.muted || ov.muted || eff_vol == 0;
        (eff_vol, eff_muted)
    }

    /// Toggles `wallpaper_path` in the persistent favorites list and returns the new favorite state.
    pub fn toggle_favorite(&mut self, wallpaper_path: &Path) -> bool {
        let key = normalize_wallpaper_key(wallpaper_path);
        if let Some(pos) = self.favorites.iter().position(|k| k == &key) {
            self.favorites.remove(pos);
            false
        } else {
            self.favorites.push(key);
            true
        }
    }

    /// Returns `true` if `wallpaper_path` is marked as a favorite.
    #[must_use]
    pub fn is_favorite(&self, wallpaper_path: &Path) -> bool {
        let key = normalize_wallpaper_key(wallpaper_path);
        self.favorites.iter().any(|k| k == &key)
    }

    /// Adds a standalone external wallpaper file or folder to `imported_wallpapers` (deduplicated).
    pub fn add_imported_wallpaper(&mut self, path: PathBuf) -> bool {
        let key = normalize_wallpaper_key(&path);
        if self
            .imported_wallpapers
            .iter()
            .any(|p| normalize_wallpaper_key(p) == key)
        {
            return false;
        }
        self.imported_wallpapers.push(path);
        true
    }

    /// Removes an imported external wallpaper entry by path.
    pub fn remove_imported_wallpaper(&mut self, path: &Path) -> bool {
        let key = normalize_wallpaper_key(path);
        let before = self.imported_wallpapers.len();
        self.imported_wallpapers
            .retain(|p| normalize_wallpaper_key(p) != key);
        self.imported_wallpapers.len() != before
    }

    /// Clamps numeric fields and normalizes quality/shadow strings into valid ranges.
    pub fn sanitize(&mut self) {
        self.target_fps = self.target_fps.clamp(1, 240);
        self.render_scale_percent = self.render_scale_percent.clamp(50, 100);
        self.particle_density_percent = self.particle_density_percent.clamp(25, 100);
        let qp = self.quality_preset.to_ascii_lowercase();
        self.quality_preset = match qp.as_str() {
            "low" | "medium" | "high" | "ultra" | "custom" => qp,
            _ => "high".to_string(),
        };
        let sq = self.shadow_quality.to_ascii_lowercase();
        self.shadow_quality = match sq.as_str() {
            "off" | "medium" | "high" => sq,
            _ => "high".to_string(),
        };
        self.master_volume = self.master_volume.min(100);
        for ov in self.wallpaper_audio.values_mut() {
            if let Some(v) = ov.volume.as_mut() {
                *v = (*v).min(100);
            }
        }
        if self.version == 0 {
            self.version = SETTINGS_SCHEMA_VERSION;
        }
    }
}

/// Normalizes a filesystem path into a case-insensitive forward-slash lookup key.
#[must_use]
pub fn normalize_wallpaper_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim().trim_end_matches(['\\', '/']).replace('\\', "/");
    trimmed.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_settings_atomically_and_clamps_invalid_values() {
        let tmp = std::env::temp_dir().join("frame_rust_settings_roundtrip_test.json");
        let _ = fs::remove_file(&tmp);

        let mut cfg = AppSettings {
            target_fps: 60,
            master_volume: 45,
            muted: false,
            ..AppSettings::default()
        };
        cfg.set_monitor_wallpaper(r"\\.\DISPLAY1", PathBuf::from(r"C:\Wallpapers\cat"));
        cfg.monitors
            .get_mut(r"\\.\DISPLAY1")
            .unwrap()
            .property_overrides
            .insert("rain".to_string(), Value::Bool(false));

        cfg.save(&tmp).expect("atomic save");
        let loaded = AppSettings::load_or_default(&tmp).expect("load saved");
        assert_eq!(loaded, cfg);
        assert_eq!(
            loaded
                .assignment_for_monitor(r"\\.\DISPLAY1")
                .unwrap()
                .property_overrides
                .get("rain"),
            Some(&Value::Bool(false))
        );

        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn per_wallpaper_audio_override_merges_with_global_settings() {
        let mut cfg = AppSettings {
            master_volume: 80,
            muted: false,
            ..AppSettings::default()
        };
        let wp = Path::new(r"C:\Wallpapers\music_cat");
        assert_eq!(cfg.effective_audio_for_path(wp), (80, false));

        cfg.set_audio_override_for_path(wp, true, Some(35));
        assert_eq!(cfg.effective_audio_for_path(wp), (35, true));

        cfg.set_audio_override_for_path(wp, false, Some(35));
        assert_eq!(cfg.effective_audio_for_path(wp), (35, false));

        cfg.muted = true;
        assert_eq!(cfg.effective_audio_for_path(wp), (35, true));

        cfg.set_audio_override_for_path(wp, false, None);
        assert!(cfg.wallpaper_audio.is_empty());
    }
}
