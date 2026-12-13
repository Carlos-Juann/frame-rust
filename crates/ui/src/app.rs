//! Desktop UI application controller uniting the on-demand WebView2 window,
//! native Windows system tray icon, library scanner, persistent settings, and
//! [`WallpaperSupervisor`].

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use frame_desktop_host::{
    SystemTrayIcon, TrayCommand, enable_per_monitor_dpi_awareness, enumerate_monitors,
};
use frame_scene::{AppSettings, normalize_wallpaper_key, scan_wallpaper_library};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{Rect, WebView, WebViewBuilder, WebViewBuilderExtWindows};

use crate::ipc::{
    UiRequest, UiSettingsDto, UiStateSnapshot, UiToast, UiWallpaperItem, build_library_items,
    build_monitor_items, resolve_existing_dir,
};
use crate::protocol::{PreviewRegistry, UI_ENTRY_URL, UI_PROTOCOL_SCHEME, serve_ui_request};
use crate::supervisor::WallpaperSupervisor;
use crate::window::UiWindow;

/// Startup configuration for [`UiApp`].
#[derive(Debug, Clone)]
pub struct UiAppConfig {
    /// Start hidden in the system tray without creating the WebView2 UI window yet.
    pub start_minimized: bool,
    /// Enable WebView2 DevTools (`F12`) for UI debugging.
    pub devtools: bool,
    /// Auto-resume the saved default wallpaper from `settings.json` on startup.
    pub auto_resume: bool,
    /// Optional time limit in seconds (useful for automated smoke tests).
    pub max_seconds: Option<u64>,
    /// Override path for `settings.json` (defaults to `%APPDATA%\frame-rust\settings.json`).
    pub config_path: Option<PathBuf>,
}

impl Default for UiAppConfig {
    fn default() -> Self {
        Self {
            start_minimized: false,
            devtools: false,
            auto_resume: true,
            max_seconds: None,
            config_path: None,
        }
    }
}

/// RAII STA COM apartment guard required by WebView2 on the UI thread.
struct ComApartmentGuard {
    uninit: bool,
}

impl ComApartmentGuard {
    fn init_sta() -> Self {
        // SAFETY: Initializing single-threaded COM apartment on the UI thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self { uninit: hr.is_ok() }
    }
}

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: Matches successful `CoInitializeEx` on this same thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Active WebView2 UI window session.
///
/// Field drop order is critical: `webview` MUST drop before `window` so WebView2 detaches
/// cleanly before the parent Win32 HWND is destroyed. Dropping `UiSession` frees 100% of
/// UI browser memory while the tray icon and live wallpaper worker remain running.
struct UiSession {
    webview: WebView,
    window: UiWindow,
}

impl UiSession {
    fn open(
        previews: PreviewRegistry,
        ipc_inbox: Arc<Mutex<Vec<UiRequest>>>,
        devtools: bool,
    ) -> Result<Self, String> {
        let window = UiWindow::new("frame-rust — Live Wallpaper Engine", 1320, 820)?;
        let (w, h) = window.client_size();
        let bounds = Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(w, h).into(),
        };

        let webview = WebViewBuilder::new()
            .with_bounds(bounds)
            .with_background_color((17, 20, 26, 255))
            .with_devtools(devtools)
            .with_https_scheme(true)
            .with_custom_protocol(UI_PROTOCOL_SCHEME.to_string(), move |_id, req| {
                serve_ui_request(&previews, &req)
            })
            .with_ipc_handler(
                move |req| match serde_json::from_str::<UiRequest>(req.body()) {
                    Ok(parsed) => {
                        if let Ok(mut guard) = ipc_inbox.lock() {
                            guard.push(parsed);
                        }
                    }
                    Err(err) => {
                        tracing::warn!("ignoring malformed UI IPC payload: {err}");
                    }
                },
            )
            .with_url(UI_ENTRY_URL)
            .build_as_child(&window)
            .map_err(|e| format!("failed to initialize WebView2 UI: {e}"))?;

        Ok(Self { webview, window })
    }

    fn resize(&self, width: u32, height: u32) {
        let bounds = Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(width.max(1), height.max(1)).into(),
        };
        let _ = self.webview.set_bounds(bounds);
    }

    fn push_state(&self, snapshot: &UiStateSnapshot) {
        let Ok(json) = serde_json::to_string(snapshot) else {
            return;
        };
        let script = format!("window.__frameReceiveState && window.__frameReceiveState({json});");
        let _ = self.webview.evaluate_script(&script);
    }
}

/// Top-level `frame-ui` desktop manager controller.
pub struct UiApp {
    config: UiAppConfig,
    config_path: PathBuf,
    settings: AppSettings,
    library: Vec<UiWallpaperItem>,
    scanned_roots: Vec<String>,
    previews: PreviewRegistry,
    supervisor: WallpaperSupervisor,
    tray: Option<SystemTrayIcon>,
    session: Option<UiSession>,
    ipc_inbox: Arc<Mutex<Vec<UiRequest>>>,
    running: bool,
    // Dropped last so STA COM remains initialized until WebView2 and Win32 windows are torn down.
    _com: ComApartmentGuard,
}

impl UiApp {
    /// Initializes persistent settings, scans the wallpaper library, registers the system tray,
    /// and optionally opens the UI window and resumes the saved wallpaper.
    pub fn start(config: UiAppConfig) -> Result<Self, String> {
        let _ = enable_per_monitor_dpi_awareness();
        let com = ComApartmentGuard::init_sta();
        let config_path = config
            .config_path
            .clone()
            .unwrap_or_else(AppSettings::default_path);
        let settings = AppSettings::load_or_default(&config_path)?;
        let previews = PreviewRegistry::default();
        let supervisor = WallpaperSupervisor::new();
        let tray = SystemTrayIcon::new_with_ui("frame-rust — Live Wallpaper Engine").ok();
        let ipc_inbox = Arc::new(Mutex::new(Vec::new()));

        let mut app = Self {
            config,
            config_path,
            settings,
            library: Vec::new(),
            scanned_roots: Vec::new(),
            previews,
            supervisor,
            tray,
            session: None,
            ipc_inbox,
            running: true,
            _com: com,
        };

        app.rescan_library();

        if app.config.auto_resume
            && let Some(saved) = app
                .settings
                .assignment_for_monitor("default")
                .or_else(|| app.settings.monitors.values().next())
                .cloned()
            && saved.wallpaper_path.exists()
        {
            let title = app.find_title_for_path(&saved.wallpaper_path);
            if let Err(err) = app
                .supervisor
                .apply(saved.wallpaper_path, title, &app.settings)
            {
                tracing::warn!("auto-resume skipped: {err}");
            }
        }

        app.sync_tray_tooltip();

        if !app.config.start_minimized {
            app.open_or_focus_window()?;
        }

        Ok(app)
    }

    /// Runs the main Win32 + tray + IPC event loop until the user chooses Exit from the tray
    /// (or `max_seconds` expires in smoke-test mode).
    pub fn run(mut self) -> Result<(), String> {
        let started = Instant::now();

        while self.running {
            if let Some(limit) = self.config.max_seconds
                && started.elapsed() >= Duration::from_secs(limit)
            {
                break;
            }

            // 1. Pump UI window messages, resize, or close-to-tray.
            if let Some(ref session) = self.session {
                session.window.pump_messages();
                if let Some((w, h)) = session.window.take_resized() {
                    session.resize(w, h);
                }
                if session.window.take_close_requested() {
                    // Close to tray if tray icon is available; otherwise exit cleanly.
                    if self.tray.is_some() {
                        tracing::info!("closing UI window to system tray (0 MB UI RAM)");
                        self.session = None;
                    } else {
                        self.running = false;
                    }
                }
            }

            // 2. Drain IPC messages from WebView2.
            let pending_ipc: Vec<UiRequest> = self
                .ipc_inbox
                .lock()
                .map(|mut g| std::mem::take(&mut *g))
                .unwrap_or_default();
            for req in pending_ipc {
                self.handle_ipc(req);
            }

            // 3. Poll system tray menu commands.
            let tray_cmds = self
                .tray
                .as_mut()
                .map(SystemTrayIcon::poll_commands)
                .unwrap_or_default();
            for cmd in tray_cmds {
                self.handle_tray(cmd);
            }

            // 4. Poll background wallpaper worker liveness.
            if self.supervisor.poll() {
                self.sync_tray_tooltip();
                self.push_state_to_ui(None);
            }

            // Low-CPU idle sleep: responsive 16ms when UI window is open, ultra-low 60ms when minimized to tray.
            let sleep_ms = if self.session.is_some() { 12 } else { 60 };
            std::thread::sleep(Duration::from_millis(sleep_ms));
        }

        // Strict teardown order: destroy WebView2 UI -> remove tray -> terminate worker Job Object.
        self.session = None;
        self.tray = None;
        self.supervisor.stop();
        Ok(())
    }

    fn open_or_focus_window(&mut self) -> Result<(), String> {
        if let Some(ref session) = self.session {
            session.window.focus();
            return Ok(());
        }
        let session = UiSession::open(
            self.previews.clone(),
            Arc::clone(&self.ipc_inbox),
            self.config.devtools,
        )?;
        self.session = Some(session);
        Ok(())
    }

    fn rescan_library(&mut self) {
        let scan = scan_wallpaper_library(
            &self.settings.extra_library_dirs,
            self.settings.we_assets_override.as_deref(),
        );
        self.scanned_roots = scan
            .scanned_roots
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let (items, preview_map) = build_library_items(&scan, &self.settings);
        self.previews.replace_all(preview_map);
        self.library = items;
    }

    fn find_title_for_path(&self, path: &std::path::Path) -> Option<String> {
        let key = normalize_wallpaper_key(path);
        self.library
            .iter()
            .find(|w| w.norm_key == key)
            .map(|w| w.title.clone())
    }

    fn sync_tray_tooltip(&mut self) {
        let paused = self.supervisor.is_paused();
        let muted = self.settings.muted;
        let tip = match self.supervisor.active_path() {
            Some(p) => {
                let title = self
                    .find_title_for_path(p)
                    .unwrap_or_else(|| "Active Wallpaper".to_string());
                if paused {
                    format!("frame-rust — {title} (Paused)")
                } else {
                    format!("frame-rust — {title}")
                }
            }
            None => "frame-rust — Live Wallpaper Engine".to_string(),
        };
        if let Some(ref mut tray) = self.tray {
            tray.update_status(paused, muted, &tip);
        }
    }

    fn push_state_to_ui(&self, toast: Option<UiToast>) {
        let Some(ref session) = self.session else {
            return;
        };
        let monitors = enumerate_monitors().unwrap_or_default();
        let snapshot = UiStateSnapshot {
            library: self.library.clone(),
            scanned_roots: self.scanned_roots.clone(),
            monitors: build_monitor_items(&monitors, &self.settings),
            settings: UiSettingsDto::from(&self.settings),
            status: self.supervisor.status(&self.settings),
            config_path: self.config_path.to_string_lossy().into_owned(),
            toast,
        };
        session.push_state(&snapshot);
    }

    fn handle_tray(&mut self, cmd: TrayCommand) {
        match cmd {
            TrayCommand::OpenUi => {
                if let Err(err) = self.open_or_focus_window() {
                    tracing::error!("failed to reopen UI window: {err}");
                }
            }
            TrayCommand::TogglePause => {
                let next = !self.supervisor.is_paused();
                let res = self.supervisor.set_paused(next, &self.settings);
                self.sync_tray_tooltip();
                let toast = match res {
                    Ok(()) => Some(UiToast {
                        kind: "info".into(),
                        message: if next {
                            "Wallpaper paused (0% GPU)".into()
                        } else {
                            "Wallpaper resumed".into()
                        },
                    }),
                    Err(e) => Some(UiToast {
                        kind: "error".into(),
                        message: e,
                    }),
                };
                self.push_state_to_ui(toast);
            }
            TrayCommand::ToggleMute => {
                self.settings.muted = !self.settings.muted;
                let _ = self.settings.save(&self.config_path);
                let _ = self.supervisor.reload(&self.settings);
                self.sync_tray_tooltip();
                self.push_state_to_ui(Some(UiToast {
                    kind: "info".into(),
                    message: if self.settings.muted {
                        "Audio muted".into()
                    } else {
                        "Audio unmuted".into()
                    },
                }));
            }
            TrayCommand::Reload => {
                let res = self.supervisor.reload(&self.settings);
                self.sync_tray_tooltip();
                let toast = match res {
                    Ok(()) => Some(UiToast {
                        kind: "ok".into(),
                        message: "Wallpaper reloaded".into(),
                    }),
                    Err(e) => Some(UiToast {
                        kind: "error".into(),
                        message: e,
                    }),
                };
                self.push_state_to_ui(toast);
            }
            TrayCommand::Exit => {
                self.running = false;
            }
        }
    }

    fn handle_ipc(&mut self, req: UiRequest) {
        match req {
            UiRequest::Bootstrap => {
                self.push_state_to_ui(None);
            }
            UiRequest::RefreshLibrary => {
                self.rescan_library();
                self.push_state_to_ui(Some(UiToast {
                    kind: "ok".into(),
                    message: format!("Library refreshed ({} wallpapers)", self.library.len()),
                }));
            }
            UiRequest::ApplyWallpaper {
                path,
                title,
                monitor_key,
                save_default,
            } => {
                let wp_path = PathBuf::from(&path);
                if save_default.unwrap_or(true) {
                    let key = monitor_key.unwrap_or_else(|| "default".to_string());
                    self.settings.set_monitor_wallpaper(key, wp_path.clone());
                    let _ = self.settings.save(&self.config_path);
                }
                let res = self
                    .supervisor
                    .apply(wp_path, title.clone(), &self.settings);
                self.sync_tray_tooltip();
                let toast = match res {
                    Ok(()) => Some(UiToast {
                        kind: "ok".into(),
                        message: format!("Applied {}", title.as_deref().unwrap_or("wallpaper")),
                    }),
                    Err(e) => Some(UiToast {
                        kind: "error".into(),
                        message: e,
                    }),
                };
                self.push_state_to_ui(toast);
            }
            UiRequest::StopWallpaper => {
                self.supervisor.stop();
                self.sync_tray_tooltip();
                self.push_state_to_ui(Some(UiToast {
                    kind: "info".into(),
                    message: "Wallpaper stopped".into(),
                }));
            }
            UiRequest::TogglePause => self.handle_tray(TrayCommand::TogglePause),
            UiRequest::ToggleMute => self.handle_tray(TrayCommand::ToggleMute),
            UiRequest::ReloadWallpaper => self.handle_tray(TrayCommand::Reload),
            UiRequest::SaveWallpaperProperties {
                path,
                overrides,
                apply_now,
            } => {
                let wp_path = PathBuf::from(&path);
                self.settings
                    .set_property_overrides_for_path(&wp_path, overrides);
                let save_res = self.settings.save(&self.config_path);
                self.sync_library_overrides();

                let mut reload_err = None;
                if apply_now.unwrap_or(true)
                    && self.supervisor.active_path().is_some_and(|a| {
                        normalize_wallpaper_key(a) == normalize_wallpaper_key(&wp_path)
                    })
                    && let Err(e) = self.supervisor.reload(&self.settings)
                {
                    reload_err = Some(e);
                }

                let toast = if let Err(e) = save_res {
                    Some(UiToast {
                        kind: "error".into(),
                        message: e,
                    })
                } else if let Some(e) = reload_err {
                    Some(UiToast {
                        kind: "error".into(),
                        message: e,
                    })
                } else {
                    Some(UiToast {
                        kind: "ok".into(),
                        message: "Wallpaper properties saved".into(),
                    })
                };
                self.push_state_to_ui(toast);
            }
            UiRequest::ResetWallpaperProperties { path, apply_now } => {
                let wp_path = PathBuf::from(&path);
                self.settings
                    .set_property_overrides_for_path(&wp_path, BTreeMap::new());
                let _ = self.settings.save(&self.config_path);
                self.sync_library_overrides();
                if apply_now.unwrap_or(true)
                    && self.supervisor.active_path().is_some_and(|a| {
                        normalize_wallpaper_key(a) == normalize_wallpaper_key(&wp_path)
                    })
                {
                    let _ = self.supervisor.reload(&self.settings);
                }
                self.push_state_to_ui(Some(UiToast {
                    kind: "info".into(),
                    message: "Properties reset to defaults".into(),
                }));
            }
            UiRequest::SaveSettings {
                target_fps,
                master_volume,
                muted,
                pause_on_fullscreen,
                pause_on_maximized,
                pause_on_battery_saver,
                high_perf_gpu,
                we_assets_override,
                extra_library_dirs,
            } => {
                let old_extra = self.settings.extra_library_dirs.clone();
                let old_assets = self.settings.we_assets_override.clone();

                self.settings.target_fps = target_fps.clamp(1, 240);
                self.settings.master_volume = master_volume.min(100);
                self.settings.muted = muted;
                self.settings.pause_on_fullscreen = pause_on_fullscreen;
                self.settings.pause_on_maximized = pause_on_maximized;
                self.settings.pause_on_battery_saver = pause_on_battery_saver;
                self.settings.high_perf_gpu = high_perf_gpu;
                self.settings.we_assets_override = we_assets_override
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from);
                self.settings.extra_library_dirs = extra_library_dirs
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .collect();

                let save_res = self.settings.save(&self.config_path);
                if old_extra != self.settings.extra_library_dirs
                    || old_assets != self.settings.we_assets_override
                {
                    self.rescan_library();
                }
                let reload_res = self.supervisor.reload(&self.settings);
                self.sync_tray_tooltip();

                let toast = match (save_res, reload_res) {
                    (Err(e), _) | (_, Err(e)) => Some(UiToast {
                        kind: "error".into(),
                        message: e,
                    }),
                    (Ok(()), Ok(())) => Some(UiToast {
                        kind: "ok".into(),
                        message: "Settings saved and applied".into(),
                    }),
                };
                self.push_state_to_ui(toast);
            }
            UiRequest::OpenFolder { path } => {
                if let Some(dir) = resolve_existing_dir(&path) {
                    let _ = Command::new("explorer.exe").arg(dir).spawn();
                } else {
                    self.push_state_to_ui(Some(UiToast {
                        kind: "error".into(),
                        message: format!("Folder not found: {path}"),
                    }));
                }
            }
        }
    }

    fn sync_library_overrides(&mut self) {
        for item in &mut self.library {
            item.overrides = self
                .settings
                .property_overrides_for_path(std::path::Path::new(&item.path));
        }
    }
}
