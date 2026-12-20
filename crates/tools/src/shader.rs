//! Shadertoy-style shader wallpaper runner (`run-shader`).
//!
//! A shader wallpaper is one `.glsl` / `.frag` file defining
//! `void mainImage(out vec4 fragColor, in vec2 fragCoord)`. See `docs/SHADER_WALLPAPERS.md`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use frame_desktop_host::{
    DesktopHost, DesktopHostConfig, FullscreenPauseScope, PausePolicy, SurfaceCompositionHint,
    SystemTrayIcon, TrayCommand, enable_per_monitor_dpi_awareness, local_date_parts,
    trim_process_working_set,
};
use frame_render::{
    Dx12PresentationMode, GpuContext, GpuContextConfig, GpuPowerProfile, GraphicsBackendPreference,
    MouseTracker, RenderError, SceneMonitorSurface, ShadertoyInputs, ShadertoyRenderer,
    SurfaceAcquireFailure, compile_shadertoy_to_wgsl, date_vec4,
};
use frame_scene::{AppSettings, WallpaperProject, WallpaperType};

use crate::{has_flag, install_ctrlc_flag, parse_opt_u64_flag, parse_str_flag, parse_u64_flag};

/// Resolves the shader source file from a direct file path or a wallpaper folder.
fn resolve_shader_path(input: &Path) -> Result<(PathBuf, Option<WallpaperProject>), String> {
    if input.is_file() {
        let project = input
            .parent()
            .and_then(|dir| WallpaperProject::load_from_dir(dir).ok());
        return Ok((input.to_path_buf(), project));
    }
    if input.is_dir()
        && let Some(proj) = WallpaperProject::load_or_infer_from_dir(input)
        && proj.wallpaper_type() == WallpaperType::Shader
    {
        let entry = proj.resolve_entry_path(input).map_err(|e| e.to_string())?;
        if entry.is_file() {
            return Ok((entry, Some(proj)));
        }
    }
    Err(format!(
        "No shader (`.glsl` / `.frag`) found at `{}`",
        input.display()
    ))
}

fn read_shader_source(path: &Path) -> Result<String, String> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read shader `{}`: {e}", path.display()))?;
    // Fail early (before touching the desktop) with a message that points at the user's lines.
    compile_shadertoy_to_wgsl(&src).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(src)
}

struct ShaderRenderBundle {
    // Drop surfaces & renderer before gpu!
    surfaces: HashMap<String, SceneMonitorSurface>,
    renderer: ShadertoyRenderer,
    /// Mirror axes applied to every monitor surface (also to monitors plugged in later).
    mirror: (bool, bool),
    gpu: GpuContext,
}

impl ShaderRenderBundle {
    fn build(
        host: &DesktopHost,
        gpu_cfg: GpuContextConfig,
        source: &str,
        mirror: (bool, bool),
    ) -> Result<Self, String> {
        let instance = GpuContext::create_instance(gpu_cfg);
        let first_win = host
            .windows()
            .first()
            .ok_or_else(|| "no monitor windows created by DesktopHost".to_string())?;

        // SAFETY: `surfaces` are always dropped before `DesktopHost` drops windows.
        let first_surface = unsafe { GpuContext::create_surface_for_window(&instance, first_win) }
            .map_err(|e| e.to_string())?;
        let gpu =
            GpuContext::new(instance, Some(&first_surface), gpu_cfg).map_err(|e| e.to_string())?;

        let mut surfaces = HashMap::new();
        let first_dev = first_win.monitor().device_name.clone();
        let first_ms = SceneMonitorSurface::new(
            &gpu,
            first_surface,
            first_win.monitor().bounds.width().max(1),
            first_win.monitor().bounds.height().max(1),
        )
        .map_err(|e| e.to_string())?;
        let target_format = first_ms.format();
        surfaces.insert(first_dev, first_ms);

        for win in host.windows().iter().skip(1) {
            let dev = win.monitor().device_name.clone();
            let mw = win.monitor().bounds.width().max(1);
            let mh = win.monitor().bounds.height().max(1);
            // SAFETY: `surfaces` are always dropped before `DesktopHost` drops windows.
            let surf = unsafe { GpuContext::create_surface_for_window(gpu.instance(), win) }
                .map_err(|e| e.to_string())?;
            let ms = SceneMonitorSurface::new(&gpu, surf, mw, mh).map_err(|e| e.to_string())?;
            surfaces.insert(dev, ms);
        }

        let renderer =
            ShadertoyRenderer::new(&gpu, source, target_format).map_err(|e| e.to_string())?;
        trim_process_working_set();
        for ms in surfaces.values_mut() {
            ms.set_mirror(mirror.0, mirror.1);
        }

        Ok(Self {
            surfaces,
            renderer,
            mirror,
            gpu,
        })
    }

    fn sync_with_host(&mut self, host: &DesktopHost) -> Result<(), String> {
        let active: HashMap<&str, (u32, u32)> = host
            .windows()
            .iter()
            .map(|w| {
                (
                    w.monitor().device_name.as_str(),
                    (
                        w.monitor().bounds.width().max(1),
                        w.monitor().bounds.height().max(1),
                    ),
                )
            })
            .collect();
        self.surfaces
            .retain(|dev, _| active.contains_key(dev.as_str()));

        for win in host.windows() {
            let dev = &win.monitor().device_name;
            let mw = win.monitor().bounds.width().max(1);
            let mh = win.monitor().bounds.height().max(1);
            if let Some(existing) = self.surfaces.get_mut(dev) {
                existing.resize(&self.gpu, mw, mh);
            } else {
                // SAFETY: `surfaces` are always dropped before `DesktopHost` drops windows.
                let surf =
                    unsafe { GpuContext::create_surface_for_window(self.gpu.instance(), win) }
                        .map_err(|e| e.to_string())?;
                let mut ms =
                    SceneMonitorSurface::new(&self.gpu, surf, mw, mh).map_err(|e| e.to_string())?;
                ms.set_mirror(self.mirror.0, self.mirror.1);
                self.surfaces.insert(dev.clone(), ms);
            }
        }
        Ok(())
    }
}

/// `frame-tools run-shader <shader.glsl|dir> [--fps 30] [--speed 1.0] [--seconds N] [--high-perf]
/// [--no-pause] [--no-tray] [--monitor NAME] [--span]`
pub(crate) fn cmd_run_shader(args: &[String]) -> Result<(), String> {
    let input = args
        .first()
        .filter(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .ok_or_else(|| {
            "Usage: frame-tools run-shader <shader.glsl|dir> [--fps 30] [--speed 1.0] [--seconds N] [--high-perf] [--no-pause] [--no-tray]"
                .to_string()
        })?;

    let (shader_path, project) = resolve_shader_path(&input)?;
    let mut source = read_shader_source(&shader_path)?;

    let fps = parse_u64_flag(args, "--fps", 30).clamp(1, 240) as u32;
    let speed: f32 = parse_str_flag(args, "--speed")
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(1.0)
        .clamp(0.0, 4.0);
    let max_seconds = parse_opt_u64_flag(args, "--seconds");
    let synthetic = has_flag(args, "--synthetic");
    let no_pause = has_flag(args, "--no-pause") || synthetic;
    let no_tray = has_flag(args, "--no-tray") || synthetic;
    let high_perf = has_flag(args, "--high-perf");

    let saved_settings =
        AppSettings::load_or_default(&AppSettings::default_path()).unwrap_or_default();
    let mirror = crate::mirror_axes_for(&saved_settings, &input);

    let dpi_status = enable_per_monitor_dpi_awareness();
    let stop_flag = install_ctrlc_flag()?;

    let pause_policy = if no_pause {
        PausePolicy::disabled()
    } else {
        crate::build_pause_policy(&saved_settings, FullscreenPauseScope::PerMonitor)
    };

    let mut host = DesktopHost::new(DesktopHostConfig {
        composition_hint: SurfaceCompositionHint::DirectCompositionChild,
        pause_policy,
        enable_raw_mouse_input: true,
        synthetic_host: synthetic,
        target_monitor: parse_str_flag(args, "--monitor").map(str::to_string),
        span_all_monitors: has_flag(args, "--span"),
        start_hidden: true,
    })
    .map_err(|e| e.to_string())?;

    let gpu_cfg = GpuContextConfig {
        backend: GraphicsBackendPreference::Dx12,
        power_profile: if high_perf {
            GpuPowerProfile::HighPerformance
        } else {
            GpuPowerProfile::LowPower
        },
        dx12_presentation: Dx12PresentationMode::DirectCompositionVisual,
        allow_software_fallback: false,
    };

    let mut bundle = ShaderRenderBundle::build(&host, gpu_cfg, &source, mirror)?;
    let title = project
        .as_ref()
        .map(|p| p.title.trim())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .or_else(|| {
            shader_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "Shader".to_string());
    let mut tray = if !no_tray {
        SystemTrayIcon::new(&format!("frame-rust — {title}")).ok()
    } else {
        None
    };

    println!("=== frame-rust Shader Wallpaper Runner ===");
    println!("Shader       : {}", shader_path.display());
    println!("DPI          : {dpi_status:?}");
    println!("Host Mode    : {:?}", host.embed_target().mode);
    println!(
        "GPU          : {} ({:?}, format={:?})",
        bundle.gpu.summary().name,
        bundle.gpu.summary().backend,
        bundle.renderer.target_format()
    );
    println!(
        "Target FPS   : {fps} | Speed: {speed:.2}x | Monitors: {}",
        host.windows().len()
    );

    if let Some(ev) = parse_str_flag(args, "--ready-event") {
        frame_desktop_host::signal_named_event(ev);
    }
    frame_desktop_host::lower_process_priority_below_normal();

    let pause_poll_interval = Duration::from_millis(500);
    let mut last_pause_check = Instant::now() - pause_poll_interval;
    let mut last_step = Instant::now();
    let mut next_frame = Instant::now();
    let start = Instant::now();
    let mut manual_paused = false;
    let mut was_all_paused = false;
    let mut windows_revealed = false;
    let mut rendered_frames: u64 = 0;
    // Shader time only advances while frames are actually produced, so a pause (fullscreen app,
    // battery, RDP) resumes the animation where it stopped instead of jumping ahead.
    let mut shader_time: f32 = 0.0;
    let mut frame_index: u32 = 0;
    let mut smoothed_fps: f32 = fps as f32;
    let mut mice: HashMap<String, MouseTracker> = HashMap::new();

    while !stop_flag.load(Ordering::Acquire) {
        let ev = loop {
            if stop_flag.load(Ordering::Acquire) {
                break None;
            }
            if let Some(limit) = max_seconds
                && start.elapsed() >= Duration::from_secs(limit)
            {
                break None;
            }

            if let Some(ref mut t) = tray {
                for cmd in t.poll_commands() {
                    match cmd {
                        TrayCommand::OpenUi
                        | TrayCommand::NextWallpaper
                        | TrayCommand::ToggleMute => {}
                        TrayCommand::TogglePause => {
                            manual_paused = !manual_paused;
                            t.update_status(
                                manual_paused,
                                false,
                                &format!(
                                    "frame-rust — {title}{}",
                                    if manual_paused { " (Paused)" } else { "" }
                                ),
                            );
                        }
                        TrayCommand::Reload => {
                            // Re-read the file so edits show up without restarting. A broken edit
                            // keeps the previous shader running and reports the error.
                            match read_shader_source(&shader_path) {
                                Ok(new_src) => match ShadertoyRenderer::new(
                                    &bundle.gpu,
                                    &new_src,
                                    bundle.renderer.target_format(),
                                ) {
                                    Ok(r) => {
                                        bundle.renderer = r;
                                        source = new_src;
                                        println!("Shader reloaded.");
                                    }
                                    Err(e) => eprintln!("Reload failed (keeping old shader): {e}"),
                                },
                                Err(e) => eprintln!("Reload failed (keeping old shader): {e}"),
                            }
                        }
                        TrayCommand::Exit => {
                            stop_flag.store(true, Ordering::Release);
                        }
                    }
                }
            }

            let check_pause = last_pause_check.elapsed() >= pause_poll_interval;
            if check_pause {
                last_pause_check = Instant::now();
            }
            let ev = host.poll_events(check_pause).map_err(|e| e.to_string())?;
            if ev.quit_requested {
                break None;
            }
            if !ev.topology_diff.is_empty() {
                bundle.sync_with_host(&host)?;
            }

            let all_paused = manual_paused
                || (!ev.pause_states.is_empty() && ev.pause_states.values().all(|r| r.is_paused()));
            // Paint 1 initial frame before pausing so the desktop is never blank on maximized start.
            if all_paused && windows_revealed {
                if !was_all_paused {
                    was_all_paused = true;
                    bundle.gpu.wait_idle();
                    trim_process_working_set();
                }
                last_step = Instant::now();
                host.wait_for_events(500);
                next_frame = Instant::now();
                continue;
            }
            was_all_paused = false;

            let now = Instant::now();
            if now >= next_frame || !windows_revealed {
                break Some(ev);
            }
            let wait_ms = (next_frame - now).as_millis().min(250) as u32;
            if wait_ms > 0 {
                host.wait_for_events(wait_ms);
            } else {
                std::thread::yield_now();
            }
        };

        let Some(ev) = ev else {
            break;
        };

        let now = Instant::now();
        // Battery eco mode may lower the frame rate while running on battery power.
        let frame_period = crate::effective_frame_interval(u64::from(fps), ev.fps_cap);
        next_frame = (next_frame + frame_period).max(now);

        let real_dt = now.duration_since(last_step).as_secs_f32().min(0.25);
        last_step = now;
        shader_time += real_dt * speed;
        if real_dt > 0.0 {
            smoothed_fps = smoothed_fps * 0.9 + (1.0 / real_dt) * 0.1;
        }

        let (left_down_raw, _pressed) = frame_desktop_host::poll_left_mouse_button();
        let cursor = host.sample_cursor_now().cloned();
        let (year, month1, day, day_seconds) = local_date_parts();
        let date = date_vec4(year, month1, day, day_seconds);

        let mut need_rebuild = false;
        for win in host.windows() {
            let dev = &win.monitor().device_name;
            if windows_revealed && ev.pause_states.get(dev).is_some_and(|r| r.is_paused()) {
                continue;
            }
            let Some(ms) = bundle.surfaces.get(dev) else {
                continue;
            };
            let (w, h) = ms.size();
            let resolution = [w as f32, h as f32];

            let on_this_monitor = cursor.as_ref().filter(|c| c.monitor_device == *dev);
            // The picture is shown mirrored, so the pointer is mirrored too and effects that
            // follow the cursor stay under it.
            let (flip_x, flip_y) = ms.mirror();
            let cursor_norm = on_this_monitor.map(|c| {
                let (x, y) = c.normalized_xy;
                (
                    if flip_x { 1.0 - x } else { x },
                    if flip_y { 1.0 - y } else { y },
                )
            });
            // Only clicks that land on the desktop count, not clicks in other applications.
            let left_down = left_down_raw && on_this_monitor.is_some_and(|c| c.over_desktop);
            let mouse =
                mice.entry(dev.clone())
                    .or_default()
                    .update(cursor_norm, left_down, resolution);

            let inputs = ShadertoyInputs {
                resolution,
                time: shader_time,
                time_delta: real_dt * speed,
                frame: frame_index,
                frame_rate: smoothed_fps,
                mouse,
                date,
            };
            match ms.render_with(&bundle.gpu, |view, _, _| {
                bundle.renderer.render_to_view(&bundle.gpu, view, &inputs);
            }) {
                Ok(()) => rendered_frames += 1,
                Err(RenderError::SurfaceAcquire(SurfaceAcquireFailure::Lost)) => {
                    need_rebuild = true;
                    break;
                }
                Err(RenderError::SurfaceAcquire(
                    SurfaceAcquireFailure::Timeout | SurfaceAcquireFailure::Outdated,
                )) => {}
                Err(err) => return Err(err.to_string()),
            }
        }
        frame_index = frame_index.wrapping_add(1);
        if !windows_revealed {
            host.reveal_windows();
            windows_revealed = true;
        }
        if need_rebuild {
            bundle = ShaderRenderBundle::build(&host, gpu_cfg, &source, mirror)?;
        }
    }

    drop(bundle);
    drop(tray);
    drop(host);
    println!(
        "Clean shader shutdown complete: rendered_frames={rendered_frames}, elapsed={:.2}s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
