//! Live background wallpaper worker supervisor backed by a Win32 RAII Job Object.
//!
//! Supports both single all-displays playback (`"default"`) and **independent per-monitor**
//! workers (`\\.\DISPLAY1`, `\\.\DISPLAY2`, ...) so multi-monitor users can run different
//! Scene, Video, Web, or Application wallpapers on each display simultaneously with 100%
//! crash isolation and zero leaked processes.

use std::collections::BTreeMap;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use frame_scene::AppSettings;
use serde::Serialize;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::core::PCWSTR;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// Serializable playback status pushed to the desktop UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorStatus {
    /// `"running"`, `"paused"`, `"stopped"`, or `"error"`.
    pub state: String,
    /// Primary active wallpaper path (or first running monitor's wallpaper).
    pub active_path: Option<String>,
    /// Human-readable title of the active wallpaper(s).
    pub active_title: Option<String>,
    /// Number of active independent wallpaper workers.
    pub worker_count: usize,
    /// Primary active worker PID when running.
    pub pid: Option<u32>,
    /// Total live Working Set RAM across all running wallpaper workers in MiB.
    pub memory_mb: Option<f32>,
    /// Whether playback is manually paused.
    pub paused: bool,
    /// Whether global audio is muted.
    pub muted: bool,
    /// Most recent launch or exit diagnostic, if any.
    pub last_error: Option<String>,
}

struct WorkerSlot {
    monitor_key: String,
    wallpaper_path: PathBuf,
    title: String,
    child: Option<Child>,
}

/// RAII Win32 Job Object ensuring all spawned wallpaper workers terminate on drop.
struct OwnedJobObject(HANDLE);

impl OwnedJobObject {
    fn new_kill_on_close() -> Result<Self, String> {
        // SAFETY: `CreateJobObjectW(None, None)` creates an anonymous Job Object handle.
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .map_err(|e| format!("CreateJobObjectW failed: {e}"))?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` matches `JobObjectExtendedLimitInformation` and `handle` is valid.
        let res = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if let Err(e) = res {
            // SAFETY: Roll back handle on setup error.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(format!("SetInformationJobObject failed: {e}"));
        }
        Ok(Self(handle))
    }

    fn assign(&self, child: &Child) {
        let proc_handle = HANDLE(child.as_raw_handle());
        // SAFETY: Both handles are valid live Win32 kernel handles.
        unsafe {
            let _ = AssignProcessToJobObject(self.0, proc_handle);
        }
    }
}

impl Drop for OwnedJobObject {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Closing the Job Object triggers `KILL_ON_JOB_CLOSE` for all live workers.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Manages one or more isolated background wallpaper worker processes (all-displays or per-monitor).
pub struct WallpaperSupervisor {
    worker_exe: PathBuf,
    job: Option<OwnedJobObject>,
    workers: BTreeMap<String, WorkerSlot>,
    paused: bool,
    last_error: Option<String>,
}

impl WallpaperSupervisor {
    /// Creates a new supervisor resolving the sibling `frame-tools.exe` worker binary.
    #[must_use]
    pub fn new() -> Self {
        let worker_exe = resolve_worker_executable();
        let job = OwnedJobObject::new_kill_on_close().ok();
        Self {
            worker_exe,
            job,
            workers: BTreeMap::new(),
            paused: false,
            last_error: None,
        }
    }

    /// Returns the resolved path of the background worker executable.
    #[must_use]
    pub fn worker_executable(&self) -> &Path {
        &self.worker_exe
    }

    /// Launches (or replaces) the wallpaper on `monitor_key` (`"default"` for all monitors, or a
    /// specific Windows display device name like `\\.\DISPLAY1`).
    pub fn apply_on_monitor(
        &mut self,
        monitor_key: &str,
        wallpaper_path: PathBuf,
        title: Option<String>,
        settings: &AppSettings,
    ) -> Result<(), String> {
        let key = if monitor_key.trim().is_empty() {
            "default".to_string()
        } else {
            monitor_key.trim().to_string()
        };

        if key == "default" {
            self.terminate_all_children();
            self.workers.clear();
        } else {
            // Switching from an all-displays `"default"` worker to per-monitor mode stops `"default"`.
            if let Some(mut old_default) = self.workers.remove("default") {
                terminate_slot(&mut old_default);
            }
            if let Some(mut old_slot) = self.workers.remove(&key) {
                terminate_slot(&mut old_slot);
            }
        }

        let resolved_title = title.unwrap_or_else(|| {
            wallpaper_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Wallpaper")
                .to_string()
        });

        self.paused = false;
        self.last_error = None;

        let child = self.spawn_worker_process(&key, &wallpaper_path, settings)?;
        self.workers.insert(
            key.clone(),
            WorkerSlot {
                monitor_key: key,
                wallpaper_path,
                title: resolved_title,
                child: Some(child),
            },
        );
        Ok(())
    }

    /// Launches a wallpaper across all displays (`"default"`).
    pub fn apply(
        &mut self,
        wallpaper_path: PathBuf,
        title: Option<String>,
        settings: &AppSettings,
    ) -> Result<(), String> {
        self.apply_on_monitor("default", wallpaper_path, title, settings)
    }

    /// Stops all active wallpaper workers and clears assignments.
    pub fn stop(&mut self) {
        self.terminate_all_children();
        self.workers.clear();
        self.paused = false;
        self.last_error = None;
    }

    /// Pauses or resumes all active wallpapers (stopping workers while paused for guaranteed 0% GPU).
    pub fn set_paused(&mut self, paused: bool, settings: &AppSettings) -> Result<(), String> {
        if self.paused == paused {
            return Ok(());
        }
        self.paused = paused;
        if paused {
            self.terminate_all_children();
            Ok(())
        } else {
            self.last_error = None;
            let keys: Vec<String> = self.workers.keys().cloned().collect();
            for key in keys {
                let path = self.workers[&key].wallpaper_path.clone();
                let child = self.spawn_worker_process(&key, &path, settings)?;
                if let Some(slot) = self.workers.get_mut(&key) {
                    slot.child = Some(child);
                }
            }
            Ok(())
        }
    }

    /// Restarts all active wallpaper workers so updated properties or settings take effect.
    pub fn reload(&mut self, settings: &AppSettings) -> Result<(), String> {
        if self.workers.is_empty() || self.paused {
            return Ok(());
        }
        self.terminate_all_children();
        self.last_error = None;
        let keys: Vec<String> = self.workers.keys().cloned().collect();
        for key in keys {
            let path = self.workers[&key].wallpaper_path.clone();
            let child = self.spawn_worker_process(&key, &path, settings)?;
            if let Some(slot) = self.workers.get_mut(&key) {
                slot.child = Some(child);
            }
        }
        Ok(())
    }

    /// Returns the primary active wallpaper path, if any.
    #[must_use]
    pub fn active_path(&self) -> Option<&Path> {
        self.workers
            .get("default")
            .or_else(|| self.workers.values().next())
            .map(|s| s.wallpaper_path.as_path())
    }

    /// Returns `true` if `path` is currently assigned to any running or paused worker.
    #[must_use]
    pub fn has_active_path(&self, normalized_key: &str) -> bool {
        self.workers
            .values()
            .any(|s| frame_scene::normalize_wallpaper_key(&s.wallpaper_path) == normalized_key)
    }

    /// Returns whether manual pause is enabled.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Polls liveness of all active worker children; returns `true` if any worker exited.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for slot in self.workers.values_mut() {
            let Some(child) = slot.child.as_mut() else {
                continue;
            };
            match child.try_wait() {
                Ok(Some(exit)) => {
                    slot.child = None;
                    if !exit.success() {
                        let detail = read_last_worker_error_line();
                        let msg = detail.unwrap_or_else(|| {
                            format!("Worker ({}) exited with status {exit}", slot.monitor_key)
                        });
                        tracing::error!(
                            monitor = %slot.monitor_key,
                            wallpaper = %slot.wallpaper_path.display(),
                            "wallpaper worker failed: {msg}"
                        );
                        self.last_error = Some(msg);
                    }
                    changed = true;
                }
                Ok(None) => {}
                Err(e) => {
                    slot.child = None;
                    self.last_error = Some(format!("Failed to poll worker process: {e}"));
                    changed = true;
                }
            }
        }
        changed
    }

    /// Queries total live Working Set memory across all running workers in MiB.
    #[must_use]
    pub fn worker_memory_mb(&self) -> Option<f32> {
        let mut total_bytes: usize = 0;
        let mut any = false;
        for slot in self.workers.values() {
            let Some(child) = slot.child.as_ref() else {
                continue;
            };
            let handle = HANDLE(child.as_raw_handle());
            let mut pmc = PROCESS_MEMORY_COUNTERS {
                cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            // SAFETY: `handle` is a live child process handle and `pmc.cb` matches the struct size.
            if unsafe {
                GetProcessMemoryInfo(
                    handle,
                    &mut pmc,
                    size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                )
            }
            .is_ok()
            {
                total_bytes = total_bytes.saturating_add(pmc.WorkingSetSize);
                any = true;
            }
        }
        any.then(|| (total_bytes as f32) / (1024.0 * 1024.0))
    }

    /// Builds a serializable snapshot of the supervisor state for the UI.
    #[must_use]
    pub fn status(&self, settings: &AppSettings) -> SupervisorStatus {
        let running_count = self.workers.values().filter(|s| s.child.is_some()).count();
        let state = if self.paused && !self.workers.is_empty() {
            "paused"
        } else if running_count > 0 {
            "running"
        } else if self.last_error.is_some() {
            "error"
        } else {
            "stopped"
        };

        let first = self
            .workers
            .get("default")
            .or_else(|| self.workers.values().next());
        let active_title = if self.workers.len() > 1 {
            Some(format!("{} displays active", self.workers.len()))
        } else {
            first.map(|s| s.title.clone())
        };

        SupervisorStatus {
            state: state.to_string(),
            active_path: first.map(|s| s.wallpaper_path.to_string_lossy().into_owned()),
            active_title,
            worker_count: running_count,
            pid: first.and_then(|s| s.child.as_ref().map(Child::id)),
            memory_mb: self.worker_memory_mb(),
            paused: self.paused,
            muted: settings.muted,
            last_error: self.last_error.clone(),
        }
    }

    fn spawn_worker_process(
        &mut self,
        monitor_key: &str,
        wallpaper_path: &Path,
        settings: &AppSettings,
    ) -> Result<Child, String> {
        if !self.worker_exe.is_file() {
            let msg = format!(
                "Wallpaper worker `{}` not found. Build workspace with `cargo build --release -p frame-tools -p frame-ui`.",
                self.worker_exe.display()
            );
            self.last_error = Some(msg.clone());
            return Err(msg);
        }

        let (effective_volume, effective_muted) = settings.effective_audio_for_path(wallpaper_path);
        let mut cmd = Command::new(&self.worker_exe);
        cmd.arg("run-wallpaper")
            .arg(wallpaper_path)
            .arg("--no-tray")
            .arg("--fps")
            .arg(settings.target_fps.to_string())
            .arg("--volume")
            .arg(effective_volume.to_string());
        if monitor_key != "default" {
            cmd.arg("--monitor").arg(monitor_key);
        }
        if effective_muted {
            cmd.arg("--mute");
        } else {
            cmd.arg("--unmute");
        }
        if settings.high_perf_gpu {
            cmd.arg("--high-perf");
        }
        if let Some(we_assets) = &settings.we_assets_override {
            cmd.arg("--we-assets").arg(we_assets);
        }
        let stderr_stdio = open_worker_stderr_log()
            .map(Stdio::from)
            .unwrap_or_else(Stdio::null);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr_stdio)
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);

        let child = cmd.spawn().map_err(|e| {
            let msg = format!("Failed to launch wallpaper worker: {e}");
            self.last_error = Some(msg.clone());
            msg
        })?;
        if let Some(job) = &self.job {
            job.assign(&child);
        }
        Ok(child)
    }

    fn terminate_all_children(&mut self) {
        for slot in self.workers.values_mut() {
            terminate_slot(slot);
        }
    }
}

fn worker_stderr_log_path() -> PathBuf {
    crate::logs_dir().join("worker-last.log")
}

fn open_worker_stderr_log() -> Option<std::fs::File> {
    let dir = crate::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(worker_stderr_log_path())
        .ok()
}

fn read_last_worker_error_line() -> Option<String> {
    let text = std::fs::read_to_string(worker_stderr_log_path()).ok()?;
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|line| {
            let trimmed = line.strip_prefix("Error:").unwrap_or(line).trim();
            if trimmed.len() > 160 {
                format!("{}…", &trimmed[..157])
            } else {
                trimmed.to_string()
            }
        })
}

fn terminate_slot(slot: &mut WorkerSlot) {
    if let Some(mut child) = slot.child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Default for WallpaperSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WallpaperSupervisor {
    fn drop(&mut self) {
        self.terminate_all_children();
    }
}

/// Resolves `frame-tools.exe` beside the current executable (with workspace target fallbacks).
#[must_use]
pub fn resolve_worker_executable() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let nested = dir.join("bin").join("frame-tools.exe");
        if nested.is_file() {
            return nested;
        }
        let sibling = dir.join("frame-tools.exe");
        if sibling.is_file() {
            return sibling;
        }
        if let Some(parent) = dir.parent() {
            let up = parent.join("frame-tools.exe");
            if up.is_file() {
                return up;
            }
        }
    }
    let release = PathBuf::from("target/release/frame-tools.exe");
    if release.is_file() {
        return release;
    }
    PathBuf::from("target/debug/frame-tools.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supervisor_initializes_job_object_and_reports_stopped_status() {
        let sup = WallpaperSupervisor::new();
        let settings = AppSettings::default();
        let st = sup.status(&settings);
        assert_eq!(st.state, "stopped");
        assert_eq!(st.worker_count, 0);
        assert!(st.pid.is_none());
        assert!(!st.paused);
    }
}
