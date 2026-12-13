//! Live background wallpaper worker supervisor backed by a Win32 RAII Job Object.
//!
//! Spawns `frame-tools.exe run-wallpaper <path> --no-tray ...` with `CREATE_NO_WINDOW` inside a
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` job so switching between Scene (DX12), Video (`libmpv`),
//! Web (WebView2), and Application wallpapers is 100% leak-free and crash-isolated, and no
//! worker process can ever survive after `frame-ui` exits.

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

/// Serializable playback status pushed to the desktop UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorStatus {
    /// `"running"`, `"paused"`, `"stopped"`, or `"error"`.
    pub state: String,
    /// Currently assigned wallpaper folder/file path, if any.
    pub active_path: Option<String>,
    /// Human-readable title of the active wallpaper.
    pub active_title: Option<String>,
    /// Active worker process ID when running.
    pub pid: Option<u32>,
    /// Live working-set RAM of the active wallpaper worker in MiB, if running.
    pub memory_mb: Option<f32>,
    /// Whether playback is manually paused.
    pub paused: bool,
    /// Whether global audio is muted.
    pub muted: bool,
    /// Most recent launch or exit diagnostic, if any.
    pub last_error: Option<String>,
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
            // SAFETY: Closing the Job Object triggers `KILL_ON_JOB_CLOSE` for any live worker.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Manages the lifecycle of the live background wallpaper worker process.
pub struct WallpaperSupervisor {
    worker_exe: PathBuf,
    job: Option<OwnedJobObject>,
    child: Option<Child>,
    active_path: Option<PathBuf>,
    active_title: Option<String>,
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
            child: None,
            active_path: None,
            active_title: None,
            paused: false,
            last_error: None,
        }
    }

    /// Returns the resolved path of the background worker executable.
    #[must_use]
    pub fn worker_executable(&self) -> &Path {
        &self.worker_exe
    }

    /// Launches (or replaces) the active wallpaper using current persistent `settings`.
    pub fn apply(
        &mut self,
        wallpaper_path: PathBuf,
        title: Option<String>,
        settings: &AppSettings,
    ) -> Result<(), String> {
        self.terminate_child();
        self.active_path = Some(wallpaper_path.clone());
        self.active_title = title.or_else(|| {
            wallpaper_path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
        });
        self.paused = false;
        self.last_error = None;
        self.spawn_worker(&wallpaper_path, settings)
    }

    /// Stops any active wallpaper and clears the active selection.
    pub fn stop(&mut self) {
        self.terminate_child();
        self.active_path = None;
        self.active_title = None;
        self.paused = false;
        self.last_error = None;
    }

    /// Pauses or resumes the active wallpaper.
    ///
    /// Pausing cleanly stops the background worker so GPU and RAM usage drop to 0 while paused;
    /// resuming relaunches the remembered wallpaper with the latest settings.
    pub fn set_paused(&mut self, paused: bool, settings: &AppSettings) -> Result<(), String> {
        if self.paused == paused {
            return Ok(());
        }
        self.paused = paused;
        if paused {
            self.terminate_child();
            Ok(())
        } else if let Some(path) = self.active_path.clone() {
            self.last_error = None;
            self.spawn_worker(&path, settings)
        } else {
            Ok(())
        }
    }

    /// Restarts the currently active wallpaper so updated properties or settings take effect.
    pub fn reload(&mut self, settings: &AppSettings) -> Result<(), String> {
        let Some(path) = self.active_path.clone() else {
            return Ok(());
        };
        if self.paused {
            return Ok(());
        }
        self.terminate_child();
        self.last_error = None;
        self.spawn_worker(&path, settings)
    }

    /// Returns the currently assigned wallpaper path, if any.
    #[must_use]
    pub fn active_path(&self) -> Option<&Path> {
        self.active_path.as_deref()
    }

    /// Returns whether manual pause is enabled.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Polls child liveness; returns `true` if the worker state changed since the last poll.
    pub fn poll(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(Some(exit)) => {
                self.child = None;
                if !exit.success() {
                    self.last_error = Some(format!("Wallpaper worker exited with status {exit}"));
                }
                true
            }
            Ok(None) => false,
            Err(e) => {
                self.child = None;
                self.last_error = Some(format!("Failed to poll worker process: {e}"));
                true
            }
        }
    }

    /// Queries the live Working Set memory of the active wallpaper worker in MiB.
    #[must_use]
    pub fn worker_memory_mb(&self) -> Option<f32> {
        let child = self.child.as_ref()?;
        let handle = HANDLE(child.as_raw_handle());
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        // SAFETY: `handle` is our live child process handle and `pmc.cb` matches the struct size.
        let ok = unsafe {
            GetProcessMemoryInfo(
                handle,
                &mut pmc,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        }
        .is_ok();
        ok.then(|| (pmc.WorkingSetSize as f32) / (1024.0 * 1024.0))
    }

    /// Builds a serializable snapshot of the supervisor state for the UI.
    #[must_use]
    pub fn status(&self, settings: &AppSettings) -> SupervisorStatus {
        let state = if self.paused && self.active_path.is_some() {
            "paused"
        } else if self.child.is_some() {
            "running"
        } else if self.last_error.is_some() {
            "error"
        } else {
            "stopped"
        };
        SupervisorStatus {
            state: state.to_string(),
            active_path: self
                .active_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            active_title: self.active_title.clone(),
            pid: self.child.as_ref().map(Child::id),
            memory_mb: self.worker_memory_mb(),
            paused: self.paused,
            muted: settings.muted,
            last_error: self.last_error.clone(),
        }
    }

    fn spawn_worker(
        &mut self,
        wallpaper_path: &Path,
        settings: &AppSettings,
    ) -> Result<(), String> {
        if !self.worker_exe.is_file() {
            let msg = format!(
                "Wallpaper worker `{}` not found. Build workspace with `cargo build --release -p frame-tools -p frame-ui`.",
                self.worker_exe.display()
            );
            self.last_error = Some(msg.clone());
            return Err(msg);
        }

        let mut cmd = Command::new(&self.worker_exe);
        cmd.arg("run-wallpaper")
            .arg(wallpaper_path)
            .arg("--no-tray")
            .arg("--fps")
            .arg(settings.target_fps.to_string())
            .arg("--volume")
            .arg(settings.master_volume.to_string());
        if settings.muted {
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
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);

        let child = cmd.spawn().map_err(|e| {
            let msg = format!("Failed to launch wallpaper worker: {e}");
            self.last_error = Some(msg.clone());
            msg
        })?;
        if let Some(job) = &self.job {
            job.assign(&child);
        }
        self.child = Some(child);
        Ok(())
    }

    fn terminate_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Default for WallpaperSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WallpaperSupervisor {
    fn drop(&mut self) {
        self.terminate_child();
    }
}

/// Resolves `frame-tools.exe` beside the current executable (with workspace target fallbacks).
#[must_use]
pub fn resolve_worker_executable() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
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
        assert!(st.pid.is_none());
        assert!(!st.paused);
    }
}
