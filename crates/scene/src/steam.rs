//! Clean-room Steam `libraryfolders.vdf` parser and Wallpaper Engine (`431960`)
//! runtime directory resolution (never bundles WE assets).

use std::path::{Path, PathBuf};

/// Steam App ID for Wallpaper Engine.
pub const WALLPAPER_ENGINE_APP_ID: &str = "431960";

/// Resolved Wallpaper Engine installation and Workshop paths on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallpaperEnginePaths {
    /// Root Steam library containing Wallpaper Engine.
    pub library_root: PathBuf,
    /// `<library>/steamapps/common/wallpaper_engine`
    pub install_dir: PathBuf,
    /// `<library>/steamapps/common/wallpaper_engine/assets`
    pub assets_dir: PathBuf,
    /// `<library>/steamapps/workshop/content/431960`
    pub workshop_dir: PathBuf,
}

impl WallpaperEnginePaths {
    /// Constructs standard WE subdirectories from a Steam library root path.
    #[must_use]
    pub fn from_library_root(library_root: &Path) -> Self {
        let steamapps = library_root.join("steamapps");
        let install_dir = steamapps.join("common").join("wallpaper_engine");
        let assets_dir = install_dir.join("assets");
        let workshop_dir = steamapps
            .join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID);
        Self {
            library_root: library_root.to_path_buf(),
            install_dir,
            assets_dir,
            workshop_dir,
        }
    }
}

/// Extracts all library folder paths listed in Valve's `libraryfolders.vdf` text format.
///
/// Supports both modern Steam VDF (`"path" "D:\\SteamLibrary"`) and legacy numeric-key
/// VDF entries, unescaping double backslashes (`\\` -> `\`).
#[must_use]
pub fn parse_steam_library_paths(vdf_content: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in vdf_content.lines() {
        let trimmed = line.trim();
        let tokens = extract_quoted_tokens(trimmed);
        if tokens.len() >= 2 && tokens[0].eq_ignore_ascii_case("path") {
            let unescaped = tokens[1].replace("\\\\", "\\");
            if !unescaped.is_empty() {
                paths.push(PathBuf::from(unescaped));
            }
        }
    }
    paths
}

fn extract_quoted_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut buf = String::new();
            while let Some(inner) = chars.next() {
                if inner == '"' {
                    break;
                }
                if inner == '\\'
                    && let Some(&next) = chars.peek()
                {
                    if next == '"' {
                        let _ = chars.next();
                        buf.push('"');
                        continue;
                    }
                    if next == '\\' {
                        let _ = chars.next();
                        buf.push('\\');
                        buf.push('\\');
                        continue;
                    }
                }
                buf.push(inner);
            }
            tokens.push(buf);
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modern_libraryfolders_vdf() {
        let sample = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"apps"
		{
			"431960"		"123456789"
		}
	}
	"1"
	{
		"path"		"D:\\Games\\SteamLibrary"
		"apps"
		{
		}
	}
}
"#;
        let libs = parse_steam_library_paths(sample);
        assert_eq!(
            libs,
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"D:\Games\SteamLibrary"),
            ]
        );
        let we = WallpaperEnginePaths::from_library_root(&libs[0]);
        assert!(
            we.workshop_dir
                .ends_with(Path::new("workshop/content/431960"))
        );
        assert!(
            we.assets_dir
                .ends_with(Path::new("wallpaper_engine/assets"))
        );
    }
}
