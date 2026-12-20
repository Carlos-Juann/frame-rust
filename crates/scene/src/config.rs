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

/// Action to take when a specific Windows application (`.exe`) is in the foreground.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppRuleAction {
    /// Pause wallpaper rendering and audio while this app is focused.
    #[default]
    Pause,
    /// Keep wallpaper running even if this app is maximized or fullscreen.
    KeepRunning,
    /// Keep wallpaper rendering but mute its audio while this app is focused.
    Mute,
}

/// Per-application playback/audio rule (matched case-insensitively by `.exe` filename).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppRule {
    /// Executable basename (e.g. `"chrome.exe"`, `"obs64.exe"`, `"vlc.exe"`).
    pub exe_name: String,
    /// Rule behavior when this application is in the foreground.
    #[serde(default)]
    pub action: AppRuleAction,
}

fn default_alignment() -> String {
    "cover".to_string()
}

fn default_mirror() -> String {
    "none".to_string()
}

/// Mirror (flip) applied to the final picture of a wallpaper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MirrorMode {
    /// No flip (default).
    #[default]
    None,
    /// Left and right swapped.
    Horizontal,
    /// Top and bottom swapped.
    Vertical,
    /// Both axes flipped (a 180° rotation of the picture).
    Both,
}

impl MirrorMode {
    /// Parses a stored / IPC string; unknown values mean [`MirrorMode::None`].
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "horizontal" | "h" | "x" | "mirror" => Self::Horizontal,
            "vertical" | "v" | "y" => Self::Vertical,
            "both" | "hv" | "xy" => Self::Both,
            _ => Self::None,
        }
    }

    /// Canonical string stored in settings and sent to the UI.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
            Self::Both => "both",
        }
    }

    /// `true` when left and right are swapped.
    #[must_use]
    pub const fn flip_x(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }

    /// `true` when top and bottom are swapped.
    #[must_use]
    pub const fn flip_y(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }
}

fn default_justify() -> String {
    "center".to_string()
}

/// Horizontal justification of a wallpaper that does not exactly fill the screen: where the
/// picture sits when `Contain`/`Center` leave empty bars, and which part survives when `Cover`
/// crops the sides. `Stretch` always fills the screen, so it has nothing to justify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JustifyMode {
    /// Picture against the left edge of the screen.
    Left,
    /// Picture centered (default, the behavior before this option existed).
    #[default]
    Center,
    /// Picture against the right edge of the screen.
    Right,
}

impl JustifyMode {
    /// Parses a stored / IPC string; unknown values mean [`JustifyMode::Center`].
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "left" | "l" | "start" => Self::Left,
            "right" | "r" | "end" => Self::Right,
            _ => Self::Center,
        }
    }

    /// Canonical string stored in settings and sent to the UI.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }

    /// Horizontal anchor in `-1.0..=1.0` (`-1` left edge, `0` centered, `1` right edge); the
    /// same convention as `libmpv`'s `video-align-x`.
    #[must_use]
    pub const fn align_x(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Center => 0.0,
            Self::Right => 1.0,
        }
    }

    /// The justification to render with when the finished picture is afterwards mirrored left to
    /// right (`flip_x`): left and right swap so the picture ends up where the user asked for it
    /// on screen.
    #[must_use]
    pub const fn for_mirrored(self, flip_x: bool) -> Self {
        match (self, flip_x) {
            (Self::Left, true) => Self::Right,
            (Self::Right, true) => Self::Left,
            _ => self,
        }
    }

    /// Offset to add to the center of a view window so that content of width `content` is seen
    /// through a window of width `visible` with this justification (works for a window that is
    /// narrower than the content, which crops the other side, and for one that is wider, which
    /// leaves empty bars). `0.0` when centered or when both widths are equal.
    #[must_use]
    pub fn view_offset(self, content: f32, visible: f32) -> f32 {
        -self.align_x() * (visible - content) * 0.5
    }

    /// NDC `x` (in `-1..=1` screen space) where the center of content that is `content_ndc`
    /// wide (`2.0` = exactly the screen) must be drawn: `0.0` centered, and the content's left
    /// or right edge against the screen edge otherwise (a crop when `content_ndc > 2`, a bar
    /// when `< 2`).
    #[must_use]
    pub fn ndc_center(self, content_ndc: f32) -> f32 {
        self.align_x() * (1.0 - content_ndc * 0.5)
    }
}

const fn default_playback_speed() -> f32 {
    1.0
}

/// Per-wallpaper display alignment and playback speed override.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WallpaperDisplayOverride {
    /// Aspect-ratio framing mode (`"cover"`, `"contain"`, `"stretch"`, `"center"`).
    #[serde(default = "default_alignment")]
    pub alignment: String,
    /// Playback / animation speed multiplier (`0.25..=2.0`, default `1.0`).
    #[serde(default = "default_playback_speed")]
    pub playback_speed: f32,
    /// Mirror effect (`"none"`, `"horizontal"`, `"vertical"`, `"both"`; default `"none"`).
    /// Use [`MirrorMode::parse`] to read it.
    #[serde(default = "default_mirror")]
    pub mirror: String,
    /// Horizontal justification (`"left"`, `"center"`, `"right"`; default `"center"`).
    /// Use [`JustifyMode::parse`] to read it.
    #[serde(default = "default_justify")]
    pub justify: String,
}

impl Default for WallpaperDisplayOverride {
    fn default() -> Self {
        Self {
            alignment: default_alignment(),
            playback_speed: default_playback_speed(),
            mirror: default_mirror(),
            justify: default_justify(),
        }
    }
}

/// User-defined named wallpaper playlist for automatic rotation and Next Wallpaper shortcuts.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamedPlaylist {
    /// Stable unique playlist identifier.
    pub id: String,
    /// User-visible playlist name.
    pub name: String,
    /// Normalized wallpaper keys (`normalize_wallpaper_key`) belonging to this playlist.
    #[serde(default)]
    pub items: Vec<String>,
}

/// What [`AppSettings::purge_wallpaper`] cleared for one wallpaper.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// It was registered in `imported_wallpapers`.
    pub imported: bool,
    /// It was a favorite.
    pub favorite: bool,
    /// Number of playlists it was removed from.
    pub playlists: usize,
    /// Number of monitor assignments dropped.
    pub monitors: usize,
    /// Number of per-wallpaper override maps dropped (properties, audio, display).
    pub overrides: usize,
    /// It was added to the hidden list.
    pub hidden: bool,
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
    /// Pause whenever running on laptop battery power (`ACLineStatus == 0`), even without Battery Saver.
    pub pause_on_battery: bool,
    /// Pause while the session is displayed through Remote Desktop (RDP) (default `true`).
    pub pause_on_remote_session: bool,
    /// Battery "eco mode": FPS cap applied while running on battery power (`0` = off, otherwise
    /// `5..=60`). Ignored when `pause_on_battery` is enabled. Applies to scene, Live2D and color
    /// wallpapers; video and web wallpapers keep their own pacing.
    pub battery_eco_fps: u32,
    /// Automatically mute wallpaper audio whenever another application is actively playing sound.
    pub mute_on_other_audio: bool,
    /// Multi-monitor layout mode (`"per_monitor"`, `"clone"`, or `"span"`).
    pub display_mode: String,
    /// Persistent default target monitor scope (`"default"` for All Displays, or a Windows
    /// display device name such as `\\.\DISPLAY1`).
    pub default_monitor: String,
    /// Enable system-wide global hotkeys (`Ctrl+Alt+P` pause, `Ctrl+Alt+M` mute, `Ctrl+Alt+N` next).
    pub global_hotkeys_enabled: bool,
    /// Per-application foreground rules (e.g., `Pause`, `KeepRunning`, `Mute` by `.exe` name).
    #[serde(default)]
    pub app_rules: Vec<AppRule>,
    /// Prefer high-performance discrete GPU instead of `LowPower` iGPU (default `false`).
    pub high_perf_gpu: bool,
    /// Minimize UI window to system tray instead of exiting when clicking Close (`X`, default `true`).
    pub close_to_tray: bool,
    /// Launch `frame-ui --minimized` automatically when signing into Windows (default `false`).
    pub start_with_windows: bool,
    /// Automatically check GitHub Releases for newer `frame-rust` versions on startup (default `true`).
    pub check_for_updates: bool,
    /// Local calendar day (`YYYY-MM-DD`) on which the "new version" popup was last shown on its
    /// own. Empty when it never was. See [`AppSettings::update_prompt_due`].
    pub update_prompt_last_day: String,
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
    /// Normalized keys of wallpapers the user removed from the Installed tab with
    /// "Remove from Installed" while their files live outside frame-rust's own folders
    /// (Steam Workshop, custom library folders, imports). They are hidden, never deleted.
    #[serde(default)]
    pub hidden_wallpapers: Vec<String>,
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
    /// Persistent per-wallpaper alignment and playback speed overrides keyed by normalized path.
    #[serde(default)]
    pub wallpaper_display: BTreeMap<String, WallpaperDisplayOverride>,
    /// Custom user-created named wallpaper playlists.
    #[serde(default)]
    pub playlists: Vec<NamedPlaylist>,
    /// Currently selected named playlist ID used for rotation and Next Wallpaper (if any).
    #[serde(default)]
    pub active_playlist_id: Option<String>,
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
            pause_on_battery: false,
            pause_on_remote_session: true,
            battery_eco_fps: 0,
            mute_on_other_audio: false,
            display_mode: "per_monitor".to_string(),
            default_monitor: "default".to_string(),
            global_hotkeys_enabled: true,
            app_rules: Vec::new(),
            high_perf_gpu: false,
            close_to_tray: true,
            start_with_windows: false,
            check_for_updates: true,
            update_prompt_last_day: String::new(),
            onboarding_completed: false,
            workshop_notice_dismissed: false,
            playlist_interval_minutes: 0,
            playlist_favorites_only: false,
            playlist_shuffle: true,
            favorites: Vec::new(),
            we_assets_override: None,
            extra_library_dirs: Vec::new(),
            imported_wallpapers: Vec::new(),
            hidden_wallpapers: Vec::new(),
            monitors: BTreeMap::new(),
            wallpaper_properties: BTreeMap::new(),
            wallpaper_audio: BTreeMap::new(),
            wallpaper_display: BTreeMap::new(),
            playlists: Vec::new(),
            active_playlist_id: None,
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

    /// Resolves the persistent global default monitor scope (`"default"` for All Displays,
    /// or a specific Windows display device name like `\\.\DISPLAY1`).
    #[must_use]
    pub fn resolved_default_monitor(&self) -> &str {
        let trimmed = self.default_monitor.trim();
        if trimmed.is_empty() {
            "default"
        } else {
            trimmed
        }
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

    /// Returns the saved per-wallpaper alignment & playback speed override (default `cover`, `1.0`).
    #[must_use]
    pub fn display_override_for_path(&self, wallpaper_path: &Path) -> WallpaperDisplayOverride {
        let key = normalize_wallpaper_key(wallpaper_path);
        self.wallpaper_display
            .get(&key)
            .cloned()
            .unwrap_or_default()
    }

    /// Returns the saved per-wallpaper display override only if the user explicitly configured one.
    #[must_use]
    pub fn explicit_display_override_for_path(
        &self,
        wallpaper_path: &Path,
    ) -> Option<WallpaperDisplayOverride> {
        let key = normalize_wallpaper_key(wallpaper_path);
        self.wallpaper_display.get(&key).cloned()
    }

    /// Saves per-wallpaper alignment (`"cover"|"contain"|"stretch"|"center"`) and playback speed
    /// (`0.25..=2.0`) override.
    pub fn set_display_override_for_path(
        &mut self,
        wallpaper_path: &Path,
        alignment: &str,
        playback_speed: f32,
    ) {
        let key = normalize_wallpaper_key(wallpaper_path);
        let previous_mirror = self
            .wallpaper_display
            .get(&key)
            .map_or_else(default_mirror, |ov| ov.mirror.clone());
        let previous_justify = self
            .wallpaper_display
            .get(&key)
            .map_or_else(default_justify, |ov| ov.justify.clone());
        let norm_align = normalize_alignment(alignment);
        let clamped_speed = if playback_speed.is_finite() {
            playback_speed.clamp(0.25, 2.0)
        } else {
            1.0
        };
        self.wallpaper_display.insert(
            key,
            WallpaperDisplayOverride {
                alignment: norm_align,
                playback_speed: clamped_speed,
                mirror: previous_mirror,
                justify: previous_justify,
            },
        );
    }

    /// Saves the per-wallpaper mirror effect (`"none"|"horizontal"|"vertical"|"both"`), keeping
    /// the saved alignment and speed (defaults when none were saved yet).
    pub fn set_display_mirror_for_path(&mut self, wallpaper_path: &Path, mirror: &str) {
        let key = normalize_wallpaper_key(wallpaper_path);
        let mode = MirrorMode::parse(mirror).as_str().to_string();
        self.wallpaper_display.entry(key).or_default().mirror = mode;
    }

    /// Saves the per-wallpaper horizontal justification (`"left"|"center"|"right"`), keeping the
    /// saved alignment, speed and mirror (defaults when none were saved yet).
    pub fn set_display_justify_for_path(&mut self, wallpaper_path: &Path, justify: &str) {
        let key = normalize_wallpaper_key(wallpaper_path);
        let mode = JustifyMode::parse(justify).as_str().to_string();
        self.wallpaper_display.entry(key).or_default().justify = mode;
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
        // Importing a wallpaper again brings it back even if it had been hidden.
        self.hidden_wallpapers.retain(|k| k != &key);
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

    /// Returns `true` when the "new version" popup may open by itself on `today`
    /// (`YYYY-MM-DD`): at most once per calendar day, however many times the window is opened.
    #[must_use]
    pub fn update_prompt_due(&self, today: &str) -> bool {
        self.update_prompt_last_day != today
    }

    /// Records that the popup was shown on `today` (`YYYY-MM-DD`).
    pub fn mark_update_prompted(&mut self, today: &str) {
        self.update_prompt_last_day = today.to_string();
    }

    /// Returns `true` when `wallpaper_path` was hidden from Installed by the user.
    #[must_use]
    pub fn is_hidden(&self, wallpaper_path: &Path) -> bool {
        let key = normalize_wallpaper_key(wallpaper_path);
        self.hidden_wallpapers.iter().any(|k| k == &key)
    }

    /// Un-hides every wallpaper previously hidden from Installed; returns how many were restored.
    pub fn clear_hidden_wallpapers(&mut self) -> usize {
        let n = self.hidden_wallpapers.len();
        self.hidden_wallpapers.clear();
        n
    }

    /// Forgets everything frame-rust stores about one wallpaper (import registration, favorite,
    /// playlist memberships, monitor assignments, property/audio/display overrides).
    ///
    /// Only settings change; no file is touched. With `hide == true` the wallpaper is also added
    /// to [`Self::hidden_wallpapers`] so a library rescan does not list it again (used for
    /// wallpapers whose files live outside frame-rust's own folders and must stay on disk).
    pub fn purge_wallpaper(&mut self, path: &Path, hide: bool) -> PurgeReport {
        let key = normalize_wallpaper_key(path);
        let mut report = PurgeReport::default();

        let before = self.imported_wallpapers.len();
        self.imported_wallpapers
            .retain(|p| normalize_wallpaper_key(p) != key);
        report.imported = before != self.imported_wallpapers.len();

        let before = self.favorites.len();
        self.favorites.retain(|k| k != &key);
        report.favorite = before != self.favorites.len();

        for pl in &mut self.playlists {
            let before = pl.items.len();
            pl.items.retain(|k| k != &key);
            report.playlists += usize::from(before != pl.items.len());
        }

        let before = self.monitors.len();
        self.monitors
            .retain(|_, m| normalize_wallpaper_key(&m.wallpaper_path) != key);
        report.monitors = before - self.monitors.len();

        report.overrides = usize::from(self.wallpaper_properties.remove(&key).is_some())
            + usize::from(self.wallpaper_audio.remove(&key).is_some())
            + usize::from(self.wallpaper_display.remove(&key).is_some());

        if hide && !self.hidden_wallpapers.iter().any(|k| k == &key) {
            self.hidden_wallpapers.push(key);
            report.hidden = true;
        }
        report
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
        if self.battery_eco_fps != 0 {
            self.battery_eco_fps = self.battery_eco_fps.clamp(5, 60);
        }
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
        let dm = self.display_mode.to_ascii_lowercase();
        self.display_mode = match dm.as_str() {
            "per_monitor" | "clone" | "span" => dm,
            _ => "per_monitor".to_string(),
        };
        for ov in self.wallpaper_display.values_mut() {
            ov.alignment = normalize_alignment(&ov.alignment);
            ov.mirror = MirrorMode::parse(&ov.mirror).as_str().to_string();
            ov.justify = JustifyMode::parse(&ov.justify).as_str().to_string();
            ov.playback_speed = if ov.playback_speed.is_finite() {
                ov.playback_speed.clamp(0.25, 2.0)
            } else {
                1.0
            };
        }
        let mut seen_exes = std::collections::HashSet::new();
        let mut clean_rules = Vec::with_capacity(self.app_rules.len());
        for rule in self.app_rules.drain(..) {
            let exe = normalize_exe_name(&rule.exe_name);
            if !exe.is_empty() && seen_exes.insert(exe.clone()) {
                clean_rules.push(AppRule {
                    exe_name: exe,
                    action: rule.action,
                });
            }
        }
        self.app_rules = clean_rules;
        self.playlists
            .retain(|pl| !pl.id.trim().is_empty() && !pl.name.trim().is_empty());
        for pl in &mut self.playlists {
            pl.id = pl.id.trim().to_string();
            pl.name = pl.name.trim().to_string();
            let mut seen = std::collections::HashSet::new();
            pl.items.retain(|k| {
                let norm = k.trim().replace('\\', "/").to_ascii_lowercase();
                !norm.is_empty() && seen.insert(norm)
            });
            for k in &mut pl.items {
                *k = k.trim().replace('\\', "/").to_ascii_lowercase();
            }
        }
        if let Some(ref active_id) = self.active_playlist_id
            && !self.playlists.iter().any(|p| &p.id == active_id)
        {
            self.active_playlist_id = None;
        }
        let dm = self.default_monitor.trim().to_string();
        self.default_monitor = if dm.is_empty() {
            "default".to_string()
        } else {
            dm
        };
        if self.version == 0 {
            self.version = SETTINGS_SCHEMA_VERSION;
        }
    }
}

fn normalize_alignment(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "contain" | "fit" => "contain".to_string(),
        "stretch" => "stretch".to_string(),
        "center" | "unscaled" => "center".to_string(),
        _ => "cover".to_string(),
    }
}

fn normalize_exe_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();
    if base.is_empty() {
        return String::new();
    }
    if base.ends_with(".exe") {
        base
    } else {
        format!("{base}.exe")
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
    fn justify_mode_parses_and_is_saved_per_wallpaper() {
        assert_eq!(JustifyMode::parse("Left"), JustifyMode::Left);
        assert_eq!(JustifyMode::parse(" RIGHT "), JustifyMode::Right);
        assert_eq!(JustifyMode::parse("center"), JustifyMode::Center);
        assert_eq!(JustifyMode::parse("garbage"), JustifyMode::Center);
        assert_eq!(JustifyMode::parse(""), JustifyMode::Center);
        assert_eq!(JustifyMode::default(), JustifyMode::Center);

        let mut cfg = AppSettings::default();
        let wp = Path::new(r"C:\WP\Justify");
        assert_eq!(cfg.display_override_for_path(wp).justify, "center");
        cfg.set_display_justify_for_path(wp, "LEFT");
        assert_eq!(cfg.display_override_for_path(wp).justify, "left");
        // Saving alignment / speed / mirror afterwards keeps the justification.
        cfg.set_display_override_for_path(wp, "contain", 1.5);
        cfg.set_display_mirror_for_path(wp, "horizontal");
        let ov = cfg.display_override_for_path(wp);
        assert_eq!(
            (ov.justify.as_str(), ov.alignment.as_str()),
            ("left", "contain")
        );
        // Garbage is normalized.
        cfg.set_display_justify_for_path(wp, "diagonal");
        assert_eq!(cfg.display_override_for_path(wp).justify, "center");
    }

    #[test]
    fn display_override_without_justify_field_loads_from_older_files() {
        let ov: WallpaperDisplayOverride =
            serde_json::from_str(r#"{"alignment":"contain","playback_speed":1.0,"mirror":"none"}"#)
                .unwrap();
        assert_eq!(ov.justify, "center");
        assert_eq!(JustifyMode::parse(&ov.justify), JustifyMode::Center);
    }

    #[test]
    fn justify_swaps_sides_only_when_the_picture_is_mirrored_afterwards() {
        assert_eq!(JustifyMode::Left.for_mirrored(true), JustifyMode::Right);
        assert_eq!(JustifyMode::Right.for_mirrored(true), JustifyMode::Left);
        assert_eq!(JustifyMode::Center.for_mirrored(true), JustifyMode::Center);
        assert_eq!(JustifyMode::Left.for_mirrored(false), JustifyMode::Left);
        assert_eq!(JustifyMode::Right.for_mirrored(false), JustifyMode::Right);
    }

    #[test]
    fn justify_view_window_math_covers_crops_and_bars() {
        let eps = 1e-3;
        // Cover on a narrow monitor: content 1920 wide, window shows 1080 -> a crop.
        let (content, vis) = (1920.0_f32, 1080.0_f32);
        let center = content * 0.5;
        // Left: window's left edge sits on the content's left edge (window spans 0..vis).
        let left = center + JustifyMode::Left.view_offset(content, vis);
        assert!((left - vis * 0.5).abs() < eps);
        let right = center + JustifyMode::Right.view_offset(content, vis);
        assert!((right - (content - vis * 0.5)).abs() < eps);
        assert!(JustifyMode::Center.view_offset(content, vis).abs() < eps);

        // Contain on a wide monitor: window 3000 wide over 1920 of content -> bars.
        let vis = 3000.0_f32;
        let left = center + JustifyMode::Left.view_offset(content, vis);
        assert!(
            (left - vis * 0.5).abs() < eps,
            "content starts at the left edge"
        );
        let right = center + JustifyMode::Right.view_offset(content, vis);
        assert!(
            (right - (content - vis * 0.5)).abs() < eps,
            "content ends at the right edge"
        );

        // Exact fit: nothing to justify.
        for m in [JustifyMode::Left, JustifyMode::Center, JustifyMode::Right] {
            assert!(m.view_offset(1920.0, 1920.0).abs() < eps);
        }
    }

    #[test]
    fn justify_ndc_center_places_content_edges_against_the_screen_edges() {
        let eps = 1e-5;
        // Bar case: content spans 1.5 of the 2.0 NDC width.
        let w = 1.5_f32;
        assert!((JustifyMode::Left.ndc_center(w) - (-1.0 + w * 0.5)).abs() < eps);
        assert!((JustifyMode::Right.ndc_center(w) - (1.0 - w * 0.5)).abs() < eps);
        assert!(JustifyMode::Center.ndc_center(w).abs() < eps);
        // Crop case: content is 3.0 wide, so its left edge (center - 1.5) must land on -1.0.
        let w = 3.0_f32;
        assert!((JustifyMode::Left.ndc_center(w) - 0.5).abs() < eps);
        assert!((JustifyMode::Right.ndc_center(w) + 0.5).abs() < eps);
        // Exact fit.
        assert!(JustifyMode::Left.ndc_center(2.0).abs() < eps);
    }

    #[test]
    fn mirror_mode_parses_flags_and_is_saved_per_wallpaper() {
        assert_eq!(MirrorMode::parse("Horizontal"), MirrorMode::Horizontal);
        assert_eq!(MirrorMode::parse(" vertical "), MirrorMode::Vertical);
        assert_eq!(MirrorMode::parse("both"), MirrorMode::Both);
        assert_eq!(MirrorMode::parse("garbage"), MirrorMode::None);
        assert_eq!(MirrorMode::parse(""), MirrorMode::None);
        assert!(MirrorMode::Horizontal.flip_x() && !MirrorMode::Horizontal.flip_y());
        assert!(!MirrorMode::Vertical.flip_x() && MirrorMode::Vertical.flip_y());
        assert!(MirrorMode::Both.flip_x() && MirrorMode::Both.flip_y());
        assert!(!MirrorMode::None.flip_x() && !MirrorMode::None.flip_y());

        let mut cfg = AppSettings::default();
        let wp = Path::new(r"C:\WP\Mirror");
        assert_eq!(cfg.display_override_for_path(wp).mirror, "none");
        cfg.set_display_mirror_for_path(wp, "HORIZONTAL");
        assert_eq!(cfg.display_override_for_path(wp).mirror, "horizontal");
        // Saving alignment / speed afterwards keeps the mirror choice.
        cfg.set_display_override_for_path(wp, "contain", 1.5);
        let ov = cfg.display_override_for_path(wp);
        assert_eq!(ov.mirror, "horizontal");
        assert_eq!(ov.alignment, "contain");
        // Garbage in the settings file is normalized on sanitize.
        cfg.set_display_mirror_for_path(wp, "sideways");
        assert_eq!(cfg.display_override_for_path(wp).mirror, "none");
    }

    #[test]
    fn display_override_without_mirror_field_loads_from_older_files() {
        let ov: WallpaperDisplayOverride =
            serde_json::from_str(r#"{"alignment":"contain","playback_speed":1.0}"#).unwrap();
        assert_eq!(ov.mirror, "none");
    }

    #[test]
    fn update_popup_is_due_once_per_calendar_day() {
        let mut s = AppSettings::default();
        assert!(s.update_prompt_due("2026-12-20"), "never shown yet");
        s.mark_update_prompted("2026-12-20");
        assert!(!s.update_prompt_due("2026-12-20"), "already shown today");
        assert!(
            !s.update_prompt_due("2026-12-20"),
            "stays suppressed all day"
        );
        assert!(s.update_prompt_due("2026-12-21"), "due again the next day");
    }

    #[test]
    fn purge_wallpaper_clears_every_trace_and_leaves_other_wallpapers_alone() {
        let target = PathBuf::from(r"C:\Wall\Cat");
        let other = PathBuf::from(r"C:\Wall\Dog");
        let tkey = normalize_wallpaper_key(&target);
        let okey = normalize_wallpaper_key(&other);

        let mut s = AppSettings::default();
        s.add_imported_wallpaper(target.clone());
        s.add_imported_wallpaper(other.clone());
        s.favorites = vec![tkey.clone(), okey.clone()];
        s.playlists = vec![
            NamedPlaylist {
                id: "a".into(),
                name: "A".into(),
                items: vec![tkey.clone(), okey.clone()],
            },
            NamedPlaylist {
                id: "b".into(),
                name: "B".into(),
                items: vec![okey.clone()],
            },
        ];
        s.set_monitor_wallpaper(r"\\.\DISPLAY1", target.clone());
        s.set_monitor_wallpaper(r"\\.\DISPLAY2", other.clone());
        s.wallpaper_properties.insert(
            tkey.clone(),
            BTreeMap::from([("x".to_string(), Value::Bool(true))]),
        );
        s.wallpaper_properties.insert(okey.clone(), BTreeMap::new());
        s.wallpaper_audio
            .insert(tkey.clone(), WallpaperAudioOverride::default());
        s.wallpaper_display
            .insert(tkey.clone(), WallpaperDisplayOverride::default());

        let rep = s.purge_wallpaper(&target, false);

        assert!(rep.imported && rep.favorite && !rep.hidden);
        assert_eq!(rep.playlists, 1);
        assert_eq!(rep.monitors, 1);
        assert_eq!(rep.overrides, 3);
        assert_eq!(s.imported_wallpapers, vec![other.clone()]);
        assert_eq!(s.favorites, vec![okey.clone()]);
        assert_eq!(s.playlists[0].items, vec![okey.clone()]);
        assert_eq!(s.playlists[1].items, vec![okey.clone()]);
        assert!(s.monitors.contains_key(r"\\.\DISPLAY2"));
        assert!(!s.monitors.contains_key(r"\\.\DISPLAY1"));
        assert!(s.wallpaper_properties.contains_key(&okey));
        assert!(!s.wallpaper_properties.contains_key(&tkey));
        assert!(s.wallpaper_audio.is_empty() && s.wallpaper_display.is_empty());
        assert!(s.hidden_wallpapers.is_empty());
    }

    #[test]
    fn purge_with_hide_keeps_it_out_of_installed_until_restored_or_reimported() {
        let path = PathBuf::from("/steam/workshop/123456");
        let mut s = AppSettings::default();
        assert!(!s.is_hidden(&path));

        let rep = s.purge_wallpaper(&path, true);
        assert!(rep.hidden);
        assert!(s.is_hidden(&path));
        // Hiding twice does not duplicate the entry.
        assert!(!s.purge_wallpaper(&path, true).hidden);
        assert_eq!(s.hidden_wallpapers.len(), 1);

        // Importing the same path again un-hides it.
        s.add_imported_wallpaper(path.clone());
        assert!(!s.is_hidden(&path));

        s.purge_wallpaper(&path, true);
        let other = PathBuf::from("/steam/workshop/999");
        s.purge_wallpaper(&other, true);
        assert_eq!(s.clear_hidden_wallpapers(), 2);
        assert!(!s.is_hidden(&path) && !s.is_hidden(&other));
    }

    #[test]
    fn hidden_wallpapers_round_trip_and_old_files_load() {
        let mut s = AppSettings::default();
        s.purge_wallpaper(Path::new("/w/a"), true);
        let json = s.to_pretty_json().unwrap();
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert!(back.is_hidden(Path::new("/w/a")));
        let legacy: AppSettings = serde_json::from_str(r#"{"target_fps":30}"#).unwrap();
        assert!(legacy.hidden_wallpapers.is_empty());
    }

    #[test]
    fn update_prompt_day_survives_a_save_and_old_files_load() {
        let tmp = std::env::temp_dir().join(format!(
            "frame_rust_update_prompt_day_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&tmp);
        let mut s = AppSettings::default();
        s.mark_update_prompted("2026-12-20");
        s.save(&tmp).unwrap();
        let back = AppSettings::load_or_default(&tmp).unwrap();
        assert!(!back.update_prompt_due("2026-12-20"));
        let _ = fs::remove_file(&tmp);

        // A settings file written before this field existed still loads (field defaults to empty).
        let legacy: AppSettings = serde_json::from_str(r#"{"target_fps":30}"#).unwrap();
        assert!(legacy.update_prompt_due("2026-12-20"));
    }

    #[test]
    fn round_trips_settings_atomically_and_clamps_invalid_values() {
        let tmp = std::env::temp_dir().join("frame_rust_settings_roundtrip_test.json");
        let _ = fs::remove_file(&tmp);

        let mut cfg = AppSettings {
            target_fps: 60,
            master_volume: 45,
            muted: false,
            default_monitor: r"\\.\DISPLAY1".to_string(),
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

    #[test]
    fn sanitizes_app_rules_display_overrides_and_playlists() {
        let mut cfg = AppSettings {
            display_mode: "SPAN".to_string(),
            pause_on_battery: true,
            mute_on_other_audio: true,
            app_rules: vec![
                AppRule {
                    exe_name: r"C:\Program Files\Chrome\Chrome.exe".to_string(),
                    action: AppRuleAction::KeepRunning,
                },
                AppRule {
                    exe_name: "chrome".to_string(),
                    action: AppRuleAction::Pause,
                },
                AppRule {
                    exe_name: "vlc".to_string(),
                    action: AppRuleAction::Mute,
                },
            ],
            playlists: vec![NamedPlaylist {
                id: "night".to_string(),
                name: "Night Chill".to_string(),
                items: vec![
                    r"C:\WP\A".to_string(),
                    "c:/wp/a".to_string(),
                    "c:/wp/b".to_string(),
                ],
            }],
            active_playlist_id: Some("missing".to_string()),
            ..AppSettings::default()
        };
        let wp = Path::new(r"C:\WP\A");
        cfg.set_display_override_for_path(wp, "fit", 3.5);
        cfg.sanitize();

        assert_eq!(cfg.display_mode, "span");
        assert_eq!(cfg.app_rules.len(), 2);
        assert_eq!(cfg.app_rules[0].exe_name, "chrome.exe");
        assert_eq!(cfg.app_rules[0].action, AppRuleAction::KeepRunning);
        assert_eq!(cfg.app_rules[1].exe_name, "vlc.exe");
        assert_eq!(cfg.app_rules[1].action, AppRuleAction::Mute);

        let disp = cfg.display_override_for_path(wp);
        assert_eq!(disp.alignment, "contain");
        assert!((disp.playback_speed - 2.0).abs() < 1e-5);
        assert_eq!(cfg.playlists[0].items, vec!["c:/wp/a", "c:/wp/b"]);
        assert!(cfg.active_playlist_id.is_none());

        cfg.set_display_override_for_path(wp, "cover", 1.0);
        let explicit = cfg.explicit_display_override_for_path(wp).unwrap();
        assert_eq!(explicit.alignment, "cover");
        assert!((explicit.playback_speed - 1.0).abs() < 1e-5);
    }

    #[test]
    fn power_settings_default_safely_when_loading_older_files() {
        let cfg: AppSettings =
            serde_json::from_str(r#"{"target_fps": 45}"#).expect("older settings file");
        assert_eq!(cfg.target_fps, 45);
        assert!(cfg.pause_on_remote_session);
        assert_eq!(cfg.battery_eco_fps, 0);
    }

    #[test]
    fn sanitize_clamps_battery_eco_fps_but_keeps_zero_as_off() {
        let mut cfg = AppSettings {
            battery_eco_fps: 1,
            ..AppSettings::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.battery_eco_fps, 5);
        cfg.battery_eco_fps = 500;
        cfg.sanitize();
        assert_eq!(cfg.battery_eco_fps, 60);
        cfg.battery_eco_fps = 0;
        cfg.sanitize();
        assert_eq!(cfg.battery_eco_fps, 0);
    }
}
