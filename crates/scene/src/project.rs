//! Clean-room `project.json` data model and loader for Wallpaper Engine wallpapers.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Errors returned while reading or validating a Wallpaper Engine `project.json`.
#[derive(Debug)]
pub enum ProjectError {
    /// Failed to read `project.json` from disk.
    Io {
        /// Path that failed to open/read.
        path: PathBuf,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// Invalid JSON or schema mismatch.
    Parse {
        /// Optional path for context.
        path: Option<PathBuf>,
        /// Underlying `serde_json` error.
        source: serde_json::Error,
    },
    /// The `file` entry in `project.json` is empty or attempts directory traversal.
    InvalidEntryPath(String),
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "Failed to read `{}`: {source}", path.display())
            }
            Self::Parse {
                path: Some(path),
                source,
            } => write!(f, "Failed to parse `{}`: {source}", path.display()),
            Self::Parse { path: None, source } => {
                write!(f, "Failed to parse project.json: {source}")
            }
            Self::InvalidEntryPath(p) => {
                write!(f, "Invalid or unsafe wallpaper entry path: `{p}`")
            }
        }
    }
}

impl std::error::Error for ProjectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Parse { source, .. } => Some(source),
            Self::InvalidEntryPath(_) => None,
        }
    }
}

/// Convenience result alias for `project.json` loading.
pub type Result<T> = std::result::Result<T, ProjectError>;

/// Wallpaper Engine content type (`project.json` `type` field, parsed case-insensitively).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallpaperType {
    /// Layered 2D/3D scene wallpaper (`scene.json` / `scene.pkg`).
    Scene,
    /// Video wallpaper (`.mp4`, `.webm`, `.mkv`, ...).
    Video,
    /// HTML/CSS/JS web wallpaper (`index.html`).
    Web,
    /// Standalone Windows executable wallpaper (`.exe`).
    Application,
    /// User-saved preset referencing another wallpaper.
    Preset,
    /// Unrecognized `type` value preserved for forward compatibility.
    Other(String),
}

impl WallpaperType {
    /// Parses a `project.json` `type` string case-insensitively.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "scene" => Self::Scene,
            "video" => Self::Video,
            "web" => Self::Web,
            "application" => Self::Application,
            "preset" => Self::Preset,
            _ => Self::Other(raw.to_string()),
        }
    }
}

/// Deserialized representation of Wallpaper Engine's `project.json`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WallpaperProject {
    /// Display title of the wallpaper.
    #[serde(default)]
    pub title: String,
    /// Optional human-readable description.
    #[serde(default)]
    pub description: Option<String>,
    /// Relative path to the entry file (`scene.json`, `index.html`, `video.mp4`, ...).
    #[serde(default)]
    pub file: String,
    /// Raw `type` string from `project.json` (use [`Self::wallpaper_type`] for typed matching).
    #[serde(rename = "type", default)]
    pub raw_type: String,
    /// Optional relative path to preview thumbnail (`preview.jpg` / `preview.gif`).
    #[serde(default)]
    pub preview: Option<String>,
    /// Optional content rating (`Everyone`, `Questionable`, `Mature`).
    #[serde(default)]
    pub contentrating: Option<String>,
    /// Optional tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional Steam Workshop ID (serialized as string or number in some projects).
    #[serde(default)]
    pub workshopid: Option<Value>,
    /// General capabilities and user-customizable properties.
    #[serde(default)]
    pub general: ProjectGeneral,
    /// Legacy top-level properties fallback (some older docs place `properties` at root).
    #[serde(default)]
    pub properties: HashMap<String, ProjectProperty>,
}

impl WallpaperProject {
    /// Loads and parses `<dir>/project.json`.
    pub fn load_from_dir(dir: &Path) -> Result<Self> {
        let path = dir.join("project.json");
        let content = fs::read_to_string(&path).map_err(|source| ProjectError::Io {
            path: path.clone(),
            source,
        })?;
        serde_json::from_str(&content).map_err(|source| ProjectError::Parse {
            path: Some(path),
            source,
        })
    }

    /// Parses a `project.json` string directly.
    pub fn parse_str(json: &str) -> Result<Self> {
        serde_json::from_str(json).map_err(|source| ProjectError::Parse { path: None, source })
    }

    /// Returns the typed [`WallpaperType`] parsed case-insensitively, inferring from `file`
    /// extension when legacy Wallpaper Engine `project.json` files omit `"type"` (e.g. `techno`).
    #[must_use]
    pub fn wallpaper_type(&self) -> WallpaperType {
        let parsed = WallpaperType::parse(&self.raw_type);
        if matches!(parsed, WallpaperType::Other(ref s) if s.trim().is_empty()) {
            let ext = Path::new(self.file.trim())
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            return match ext.as_str() {
                "json" | "pkg" => WallpaperType::Scene,
                "html" | "htm" => WallpaperType::Web,
                "mp4" | "mkv" | "webm" | "mov" | "avi" | "gif" => WallpaperType::Video,
                "exe" => WallpaperType::Application,
                _ => parsed,
            };
        }
        parsed
    }

    /// Returns merged user properties (preferring `general.properties` over legacy root `properties`).
    #[must_use]
    pub fn all_properties(&self) -> &HashMap<String, ProjectProperty> {
        if !self.general.properties.is_empty() {
            &self.general.properties
        } else {
            &self.properties
        }
    }

    /// Resolves `self.file` safely relative to `project_dir`, rejecting parent traversal (`..`)
    /// or rooted paths outside the wallpaper directory.
    pub fn resolve_entry_path(&self, project_dir: &Path) -> Result<PathBuf> {
        let trimmed = self.file.trim();
        if trimmed.is_empty() {
            return Err(ProjectError::InvalidEntryPath(self.file.clone()));
        }
        let rel = Path::new(trimmed);
        for comp in rel.components() {
            match comp {
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(ProjectError::InvalidEntryPath(self.file.clone()));
                }
                Component::CurDir | Component::Normal(_) => {}
            }
        }
        Ok(project_dir.join(rel))
    }
}

/// `general` block inside `project.json`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ProjectGeneral {
    /// Whether the wallpaper requests desktop audio spectrum data.
    #[serde(default)]
    pub supportsaudioprocessing: bool,
    /// Whether the wallpaper requests Windows media session metadata.
    #[serde(default)]
    pub supportsmultimedia: bool,
    /// User-customizable properties keyed by identifier.
    #[serde(default)]
    pub properties: HashMap<String, ProjectProperty>,
}

/// One user property definition inside `project.json`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProjectProperty {
    /// Display ordering integer.
    #[serde(default)]
    pub order: i32,
    /// Display label or localization key.
    #[serde(default)]
    pub text: String,
    /// Property widget type (`bool`, `color`, `slider`, `combo`, `textinput`, `text`, `file`, `directory`, `scenetexture`).
    #[serde(rename = "type", default)]
    pub property_type: String,
    /// Default value (type depends on `property_type`).
    #[serde(default)]
    pub value: Value,
    /// Optional visibility condition expression.
    #[serde(default)]
    pub condition: Option<String>,
    /// Optional numeric minimum (for `slider`).
    #[serde(default)]
    pub min: Option<f64>,
    /// Optional numeric maximum (for `slider`).
    #[serde(default)]
    pub max: Option<f64>,
    /// Optional combo dropdown options.
    #[serde(default)]
    pub options: Vec<ComboOption>,
}

/// Dropdown entry for a `combo` user property.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ComboOption {
    /// User-visible label.
    pub label: String,
    /// Underlying property value.
    pub value: Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_video_project_json_case_insensitively() {
        let raw = r#"{
            "title": "Cyber Rain Loop",
            "type": "Video",
            "file": "rain_4k.mp4",
            "preview": "preview.jpg",
            "tags": ["Cyberpunk", "Rain"],
            "general": {
                "supportsaudioprocessing": false,
                "properties": {
                    "schemecolor": {
                        "order": 0,
                        "text": "ui_browse_properties_scheme_color",
                        "type": "color",
                        "value": "0.1 0.2 0.3"
                    }
                }
            }
        }"#;

        let proj = WallpaperProject::parse_str(raw).expect("valid project.json");
        assert_eq!(proj.title, "Cyber Rain Loop");
        assert_eq!(proj.wallpaper_type(), WallpaperType::Video);
        assert_eq!(proj.all_properties().len(), 1);
        assert_eq!(
            proj.resolve_entry_path(Path::new("C:/wallpapers/123"))
                .expect("valid relative path"),
            PathBuf::from("C:/wallpapers/123/rain_4k.mp4")
        );
    }

    #[test]
    fn rejects_directory_traversal_in_entry_file() {
        let raw = r#"{ "title": "Bad", "type": "video", "file": "../../evil.mp4" }"#;
        let proj = WallpaperProject::parse_str(raw).expect("valid json");
        assert!(
            proj.resolve_entry_path(Path::new("C:/wallpapers/123"))
                .is_err()
        );
    }

    #[test]
    fn infers_wallpaper_type_from_file_extension_when_type_is_omitted() {
        let raw = r#"{ "title": "Techno", "file": "techno.json" }"#;
        let proj = WallpaperProject::parse_str(raw).expect("valid legacy project.json");
        assert_eq!(proj.wallpaper_type(), WallpaperType::Scene);
    }
}
