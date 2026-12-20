//! Classification of a multi-file selection in the "Import Wallpaper File" dialog.
//!
//! A single file keeps its historical behaviour (anything the user picks is imported, archives
//! are extracted, executables are accepted). When **several** files are picked at once, only the
//! kinds that are safe to process together are imported; the rest are skipped and reported so the
//! user can import them one at a time. This module is pure (no I/O) so it is unit-testable on any
//! host; `frame-ui` applies the resulting [`BatchPlan`].

use std::path::{Path, PathBuf};

use crate::config::normalize_wallpaper_key;

/// Why a file was left out of a multi-file import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// `.zip` / `.7z`: extracted synchronously on the UI thread (one large archive freezes the
    /// window, several in a row freeze it for the sum), may render a Live2D preview through a
    /// helper process, and may contain executables.
    Archive,
    /// `.exe`: an Application wallpaper runs arbitrary code on the desktop, so it is never
    /// imported as a side effect of a bulk selection.
    Executable,
    /// Not a wallpaper file this importer recognizes (for example a stray `.json` or `.txt`).
    Unsupported,
}

impl SkipReason {
    /// Short human-readable explanation shown to the user.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Archive => "archive, import it on its own",
            Self::Executable => "application, import it on its own",
            Self::Unsupported => "unsupported type",
        }
    }
}

/// A file excluded from the batch and the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedFile {
    /// Original path chosen by the user.
    pub path: PathBuf,
    /// Why it was excluded.
    pub reason: SkipReason,
}

/// Result of classifying a multi-file selection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchPlan {
    /// Wallpaper paths to import, in selection order, deduplicated. Entries that identify a
    /// wallpaper by a manifest (`project.json`, `scene.json`, `*.pkg`) are replaced by their
    /// parent folder, exactly like the single-file import does.
    pub import: Vec<PathBuf>,
    /// Files that were left out.
    pub skipped: Vec<SkippedFile>,
    /// Number of selected files that resolved to a wallpaper already present earlier in the same
    /// selection (for example `project.json` and `scene.pkg` of the same folder).
    pub duplicates: usize,
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Classifies one file: `Ok(import_target)` or `Err(reason)`.
fn classify(path: &Path) -> Result<PathBuf, SkipReason> {
    let name = lower_name(path);
    if has_ext(path, &["zip", "7z"]) {
        return Err(SkipReason::Archive);
    }
    if has_ext(path, &["exe"]) {
        return Err(SkipReason::Executable);
    }
    // Manifest files stand for the wallpaper folder that contains them.
    if name == "project.json" || name == "scene.json" || has_ext(path, &["pkg"]) {
        return Ok(path
            .parent()
            .map_or_else(|| path.to_path_buf(), Path::to_path_buf));
    }
    if name.ends_with(".model3.json") {
        return Ok(path.to_path_buf());
    }
    const SAFE: &[&str] = &[
        "mp4", "mkv", "webm", "mov", "avi", "gif", "png", "jpg", "jpeg", "webp", "bmp", "html",
        "htm", "glsl", "frag",
    ];
    if has_ext(path, SAFE) {
        return Ok(path.to_path_buf());
    }
    Err(SkipReason::Unsupported)
}

/// Splits a multi-file selection into the wallpapers to import and the files to skip.
#[must_use]
pub fn plan_batch(files: &[PathBuf]) -> BatchPlan {
    let mut plan = BatchPlan::default();
    let mut seen: Vec<String> = Vec::new();
    for file in files {
        match classify(file) {
            Ok(target) => {
                let key = normalize_wallpaper_key(&target);
                if seen.contains(&key) {
                    plan.duplicates += 1;
                } else {
                    seen.push(key);
                    plan.import.push(target);
                }
            }
            Err(reason) => plan.skipped.push(SkippedFile {
                path: file.clone(),
                reason,
            }),
        }
    }
    plan
}

/// Builds the one-line summary shown after a batch import. `added` is the number of wallpapers
/// that were new to the library; `plan` is what [`plan_batch`] returned.
#[must_use]
pub fn summarize(plan: &BatchPlan, added: usize) -> String {
    let already = plan.import.len().saturating_sub(added);
    let mut msg = if plan.import.is_empty() {
        "Nothing imported".to_string()
    } else if already == 0 {
        format!(
            "Imported {added} wallpaper{}",
            if added == 1 { "" } else { "s" }
        )
    } else {
        format!("Imported {added} new, {already} already in library")
    };
    if !plan.skipped.is_empty() {
        const SHOWN: usize = 3;
        let names: Vec<String> = plan
            .skipped
            .iter()
            .take(SHOWN)
            .map(|s| {
                let n = s
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file");
                format!("{n} ({})", s.reason.label())
            })
            .collect();
        msg.push_str(&format!(
            ". Skipped {}: {}",
            plan.skipped.len(),
            names.join(", ")
        ));
        if plan.skipped.len() > SHOWN {
            msg.push_str(&format!(" and {} more", plan.skipped.len() - SHOWN));
        }
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn plain_media_files_are_all_imported_in_order() {
        let plan = plan_batch(&[
            p("C:/w/a.mp4"),
            p("C:/w/b.MKV"),
            p("C:/w/c.png"),
            p("C:/w/d.html"),
        ]);
        assert_eq!(plan.import.len(), 4);
        assert_eq!(plan.import[0], p("C:/w/a.mp4"));
        assert!(plan.skipped.is_empty());
    }

    #[test]
    fn archives_and_executables_are_skipped_from_a_batch() {
        let plan = plan_batch(&[
            p("C:/w/a.mp4"),
            p("C:/w/pack.ZIP"),
            p("C:/w/pack.7z"),
            p("C:/w/tool.exe"),
        ]);
        assert_eq!(plan.import, vec![p("C:/w/a.mp4")]);
        assert_eq!(plan.skipped.len(), 3);
        assert_eq!(plan.skipped[0].reason, SkipReason::Archive);
        assert_eq!(plan.skipped[1].reason, SkipReason::Archive);
        assert_eq!(plan.skipped[2].reason, SkipReason::Executable);
    }

    #[test]
    fn manifests_collapse_to_their_folder_without_duplicates() {
        let plan = plan_batch(&[
            p("C:/we/123/project.json"),
            p("C:/we/123/scene.pkg"),
            p("C:/we/456/project.json"),
        ]);
        assert_eq!(plan.import, vec![p("C:/we/123"), p("C:/we/456")]);
        assert_eq!(plan.duplicates, 1);
        assert!(plan.skipped.is_empty());
    }

    #[test]
    fn live2d_model_and_shader_files_are_kept_as_files() {
        let plan = plan_batch(&[
            p("C:/m/hiyori.model3.json"),
            p("C:/s/plasma.glsl"),
            p("C:/s/x.frag"),
        ]);
        assert_eq!(plan.import.len(), 3);
        assert_eq!(plan.import[0], p("C:/m/hiyori.model3.json"));
    }

    #[test]
    fn unknown_types_and_stray_json_are_skipped() {
        let plan = plan_batch(&[
            p("C:/w/notes.txt"),
            p("C:/w/settings.json"),
            p("C:/w/noext"),
        ]);
        assert!(plan.import.is_empty());
        assert!(
            plan.skipped
                .iter()
                .all(|s| s.reason == SkipReason::Unsupported)
        );
        assert_eq!(plan.skipped.len(), 3);
    }

    #[test]
    fn same_file_selected_with_different_case_counts_once() {
        let plan = plan_batch(&[p("C:/W/Clip.mp4"), p("c:/w/clip.MP4")]);
        assert_eq!(plan.import.len(), 1);
        assert_eq!(plan.duplicates, 1);
    }

    #[test]
    fn summary_reports_imported_already_present_and_skipped() {
        let plan = plan_batch(&[p("C:/w/a.mp4"), p("C:/w/b.mp4"), p("C:/w/p.zip")]);
        assert_eq!(
            summarize(&plan, 2),
            "Imported 2 wallpapers. Skipped 1: p.zip (archive, import it on its own)"
        );
        assert_eq!(
            summarize(&plan, 1),
            "Imported 1 new, 1 already in library. Skipped 1: p.zip (archive, import it on its own)"
        );
        let only_skipped = plan_batch(&[p("C:/w/t.exe")]);
        assert!(summarize(&only_skipped, 0).starts_with("Nothing imported. Skipped 1: t.exe"));
    }

    #[test]
    fn summary_truncates_a_long_skip_list() {
        let files: Vec<PathBuf> = (0..6).map(|i| p(&format!("C:/w/a{i}.zip"))).collect();
        let msg = summarize(&plan_batch(&files), 0);
        assert!(msg.contains("Skipped 6:"), "{msg}");
        assert!(msg.ends_with("and 3 more"), "{msg}");
    }
}
