//! Developer CLI utilities (desktop embedding probes, GPU swapchain
//! benchmarks, Phase 1 animated color runner, Phase 2 video runner, and future format tools).

use std::collections::HashMap;
use std::env;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use frame_desktop_host::{
    DesktopHost, DesktopHostConfig, FullscreenPauseScope, MonitorInfo, PausePolicy, PixelRect,
    SurfaceCompositionHint, Synthetic24h2Host, WallpaperWindow, enable_per_monitor_dpi_awareness,
    enumerate_monitors, inspect_desktop_hierarchy, list_top_level_shell_windows,
    probe_and_prepare_desktop, refresh_desktop_surface,
};
use frame_render::{
    AnimatedColorPipeline, Dx12PresentationMode, GpuContext, GpuContextConfig, GpuPowerProfile,
    GraphicsBackendPreference, MonitorSurface,
};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");

    let result = match cmd {
        "probe-desktop" => cmd_probe_desktop(),
        "test-gdi-embed" => {
            let secs = parse_u64_flag(&args[1..], "--seconds", 2);
            cmd_test_gdi_embed(secs)
        }
        "bench-wgpu-24h2" => cmd_bench_wgpu_24h2(),
        "run-color" => cmd_run_color(&args[1..]),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        other => {
            eprintln!("Unknown subcommand: {other}");
            print_help();
            Err(format!("unknown command: {other}"))
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn parse_u64_flag(args: &[String], flag: &str, default_val: u64) -> u64 {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag
            && let Some(val) = iter.next()
            && let Ok(parsed) = val.parse::<u64>()
        {
            return parsed;
        }
    }
    default_val
}

fn parse_opt_u64_flag(args: &[String], flag: &str) -> Option<u64> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag
            && let Some(val) = iter.next()
            && let Ok(parsed) = val.parse::<u64>()
        {
            return Some(parsed);
        }
    }
    None
}

fn parse_str_flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag
            && let Some(val) = iter.next()
        {
            return Some(val.as_str());
        }
    }
    None
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn install_ctrlc_flag() -> Result<Arc<AtomicBool>, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_handler = Arc::clone(&stop);
    ctrlc::set_handler(move || {
        stop_handler.store(true, Ordering::Release);
    })
    .map_err(|e| format!("failed to install Ctrl-C handler: {e}"))?;
    Ok(stop)
}

fn cmd_probe_desktop() -> Result<(), String> {
    let dpi_set = enable_per_monitor_dpi_awareness();
    println!("PerMonitorV2 DPI awareness enabled: {dpi_set}");

    let monitors = enumerate_monitors().map_err(|e| e.to_string())?;
    println!("Active monitors ({}):", monitors.len());
    for m in &monitors {
        println!(
            "  {} [primary={}] bounds=({}, {})..({}, {}) [{}x{}] dpi={}x{} ({:.0}%)",
            m.device_name,
            m.is_primary,
            m.bounds.left,
            m.bounds.top,
            m.bounds.right,
            m.bounds.bottom,
            m.bounds.width(),
            m.bounds.height(),
            m.dpi_x,
            m.dpi_y,
            m.scale_factor() * 100.0
        );
    }

    let (total_top, shell_wins) = list_top_level_shell_windows();
    println!("\nTop-level windows visible: {total_top}");
    for (hwnd, cls) in &shell_wins {
        println!("  0x{hwnd:X} {cls}");
    }

    println!("\n--- Before 0x052C ---");
    let before = inspect_desktop_hierarchy().map_err(|e| e.to_string())?;
    print!("{before}");

    println!("\n--- After probe_and_prepare_desktop() ---");
    let target = probe_and_prepare_desktop().map_err(|e| e.to_string())?;
    println!("Selected embedding mode: {:?}", target.mode);
    println!("Target parent HWND: 0x{:X}", target.parent_hwnd.0 as isize);
    println!(
        "Target insert_after HWND: {:?}",
        target
            .insert_after_hwnd
            .map(|h| format!("0x{:X}", h.0 as isize))
    );
    print!("{}", target.snapshot);
    Ok(())
}

fn cmd_test_gdi_embed(seconds: u64) -> Result<(), String> {
    let _ = enable_per_monitor_dpi_awareness();
    let monitors = enumerate_monitors().map_err(|e| e.to_string())?;
    let target = probe_and_prepare_desktop().map_err(|e| e.to_string())?;

    println!(
        "Embedding {} GDI test window(s) via {:?} for {seconds}s...",
        monitors.len(),
        target.mode
    );

    let mut windows = Vec::with_capacity(monitors.len());
    for (idx, mon) in monitors.into_iter().enumerate() {
        let win =
            WallpaperWindow::create_embedded(mon, &target, SurfaceCompositionHint::LayeredChild)
                .map_err(|e| e.to_string())?;
        let r = if idx % 2 == 0 { 32 } else { 20 };
        let g = if idx % 2 == 0 { 110 } else { 150 };
        let b = if idx % 2 == 0 { 180 } else { 110 };
        win.fill_solid_gdi(r, g, b).map_err(|e| e.to_string())?;

        let state = win.inspect_live_state();
        println!(
            "  Monitor {} -> HWND=0x{:X} parent={:?} prev_z={:?} screen_rect={:?} local_rect={:?}",
            win.monitor().device_name,
            state.hwnd,
            state.parent.map(|h| format!("0x{h:X}")),
            state.prev_in_z_order.map(|h| format!("0x{h:X}")),
            state.screen_rect,
            win.local_rect(),
        );
        windows.push(win);
    }

    thread::sleep(Duration::from_secs(seconds));
    drop(windows);
    refresh_desktop_surface(target.parent_hwnd);
    println!("Cleaned up embedded GDI windows and refreshed desktop surface.");
    Ok(())
}

fn cmd_bench_wgpu_24h2() -> Result<(), String> {
    let _ = enable_per_monitor_dpi_awareness();
    let bounds = PixelRect::new(0, 0, 1280, 720);
    let synthetic = Synthetic24h2Host::create(bounds).map_err(|e| e.to_string())?;
    let target = synthetic.as_embed_target();

    let cases = [
        (
            "A: DX12 DxgiFromVisual (DirectComposition) + DirectCompositionChild (WS_EX_NOREDIRECTIONBITMAP)",
            GraphicsBackendPreference::Dx12,
            Dx12PresentationMode::DirectCompositionVisual,
            SurfaceCompositionHint::DirectCompositionChild,
        ),
        (
            "B: DX12 DxgiFromVisual (DirectComposition) + LayeredChild (WS_EX_LAYERED)",
            GraphicsBackendPreference::Dx12,
            Dx12PresentationMode::DirectCompositionVisual,
            SurfaceCompositionHint::LayeredChild,
        ),
        (
            "C: DX12 DxgiFromHwnd + LayeredChild (WS_EX_LAYERED)",
            GraphicsBackendPreference::Dx12,
            Dx12PresentationMode::HwndSwapchain,
            SurfaceCompositionHint::LayeredChild,
        ),
        (
            "D: DX12 DxgiFromHwnd + DirectCompositionChild (WS_EX_NOREDIRECTIONBITMAP)",
            GraphicsBackendPreference::Dx12,
            Dx12PresentationMode::HwndSwapchain,
            SurfaceCompositionHint::DirectCompositionChild,
        ),
        (
            "E: Vulkan + LayeredChild (WS_EX_LAYERED)",
            GraphicsBackendPreference::Vulkan,
            Dx12PresentationMode::HwndSwapchain,
            SurfaceCompositionHint::LayeredChild,
        ),
    ];

    println!("=== Windows 11 24H2 Swapchain x Child-Style Empirical Matrix ===");
    println!(
        "Synthetic 24H2 parent=0x{:X} (WS_EX_NOREDIRECTIONBITMAP), overlay=0x{:X} (WS_EX_LAYERED)\n",
        synthetic.parent_hwnd_isize(),
        synthetic.overlay_hwnd_isize()
    );

    for (label, backend, pres_mode, comp_hint) in cases {
        println!("[{label}]");
        let mon = MonitorInfo {
            device_name: "SYNTHETIC_DISPLAY1".to_string(),
            handle: 1,
            bounds,
            work_area: bounds,
            dpi_x: 96,
            dpi_y: 96,
            is_primary: true,
        };
        let win = match WallpaperWindow::create_embedded(mon, &target, comp_hint) {
            Ok(w) => w,
            Err(err) => {
                println!("  FAIL create_embedded: {err}\n");
                continue;
            }
        };
        let live = win.inspect_live_state();
        let z_ok = live.parent == Some(synthetic.parent_hwnd_isize())
            && live.prev_in_z_order == Some(synthetic.overlay_hwnd_isize());
        println!(
            "  Embed Z-order behind overlay: {z_ok} (parent={:?}, prev_z={:?})",
            live.parent.map(|h| format!("0x{h:X}")),
            live.prev_in_z_order.map(|h| format!("0x{h:X}")),
        );

        let cfg = GpuContextConfig {
            backend,
            dx12_presentation: pres_mode,
            power_profile: GpuPowerProfile::LowPower,
            allow_software_fallback: true,
        };
        let instance = GpuContext::create_instance(cfg);
        // SAFETY: `mon_surface` is explicitly dropped before `win` at the end of this iteration.
        let raw_surface = match unsafe { GpuContext::create_surface_for_window(&instance, &win) } {
            Ok(s) => s,
            Err(err) => {
                println!("  FAIL create_surface: {err}\n");
                continue;
            }
        };
        let gpu = match GpuContext::new(instance, Some(&raw_surface), cfg) {
            Ok(g) => g,
            Err(err) => {
                println!("  FAIL GpuContext::new: {err}\n");
                drop(raw_surface);
                continue;
            }
        };
        let summary = gpu.summary();
        println!(
            "  Adapter: {} ({:?}, {:?})",
            summary.name, summary.backend, summary.device_type
        );

        let config_preview = match gpu.build_surface_config(&raw_surface, 1280, 720) {
            Ok(c) => c,
            Err(err) => {
                println!("  FAIL build_surface_config: {err}\n");
                drop(raw_surface);
                continue;
            }
        };
        let pipeline = AnimatedColorPipeline::new(gpu.device(), config_preview.format);
        let mut mon_surface = match MonitorSurface::new(&gpu, &pipeline, raw_surface, 1280, 720, 0)
        {
            Ok(s) => s,
            Err(err) => {
                println!("  FAIL MonitorSurface::new: {err}\n");
                continue;
            }
        };

        let frames = 30usize;
        let t0 = Instant::now();
        let mut render_ok = true;
        for i in 0..frames {
            if let Err(err) = mon_surface.render_animated_frame(
                &gpu,
                &pipeline,
                i as f32 * 0.016,
                Some((0.5, 0.5)),
            ) {
                println!("  FAIL render frame {i}: {err}");
                render_ok = false;
                break;
            }
        }
        let elapsed = t0.elapsed();

        mon_surface.resize(&gpu, 1920, 1080);
        let resize_ok = mon_surface
            .render_animated_frame(&gpu, &pipeline, 1.0, Some((0.25, 0.75)))
            .is_ok();

        println!(
            "  Result: render_ok={render_ok}, resize_ok={resize_ok}, device_lost={}, avg_frame={:.2} ms (format={:?})\n",
            gpu.is_device_lost(),
            elapsed.as_secs_f64() * 1000.0 / frames as f64,
            mon_surface.format()
        );

        drop(mon_surface);
        drop(pipeline);
        drop(gpu);
        drop(win);
    }

    Ok(())
}

struct RenderBundle {
    gpu: GpuContext,
    pipeline: AnimatedColorPipeline,
    surfaces: HashMap<String, MonitorSurface>,
}

impl RenderBundle {
    fn build(host: &DesktopHost, gpu_cfg: GpuContextConfig) -> Result<Self, String> {
        let windows = host.windows();
        let first_win = windows
            .first()
            .ok_or_else(|| "DesktopHost has no monitor windows".to_string())?;

        let instance = GpuContext::create_instance(gpu_cfg);
        // SAFETY: `RenderBundle` is always dropped before `DesktopHost` (and cleared on hotplug
        // before removed windows are dropped).
        let first_surface = unsafe { GpuContext::create_surface_for_window(&instance, first_win) }
            .map_err(|e| e.to_string())?;
        let gpu =
            GpuContext::new(instance, Some(&first_surface), gpu_cfg).map_err(|e| e.to_string())?;
        let first_cfg = gpu
            .build_surface_config(
                &first_surface,
                first_win.monitor().bounds.width(),
                first_win.monitor().bounds.height(),
            )
            .map_err(|e| e.to_string())?;
        let pipeline = AnimatedColorPipeline::new(gpu.device(), first_cfg.format);

        let mut surfaces = HashMap::with_capacity(windows.len());
        let first_ms = MonitorSurface::new(
            &gpu,
            &pipeline,
            first_surface,
            first_win.monitor().bounds.width(),
            first_win.monitor().bounds.height(),
            0,
        )
        .map_err(|e| e.to_string())?;
        surfaces.insert(first_win.monitor().device_name.clone(), first_ms);

        for (idx, win) in windows.iter().enumerate().skip(1) {
            // SAFETY: `surfaces` is strictly dropped before `host` drops its windows.
            let surf = unsafe { GpuContext::create_surface_for_window(gpu.instance(), win) }
                .map_err(|e| e.to_string())?;
            let ms = MonitorSurface::new(
                &gpu,
                &pipeline,
                surf,
                win.monitor().bounds.width(),
                win.monitor().bounds.height(),
                idx,
            )
            .map_err(|e| e.to_string())?;
            surfaces.insert(win.monitor().device_name.clone(), ms);
        }

        Ok(Self {
            gpu,
            pipeline,
            surfaces,
        })
    }

    fn sync_with_host(&mut self, host: &DesktopHost) -> Result<(), String> {
        let active_names: HashMap<&str, (usize, &WallpaperWindow)> = host
            .windows()
            .iter()
            .enumerate()
            .map(|(i, w)| (w.monitor().device_name.as_str(), (i, w)))
            .collect();

        self.surfaces
            .retain(|name, _| active_names.contains_key(name.as_str()));

        for (name, (idx, win)) in active_names {
            let w = win.monitor().bounds.width();
            let h = win.monitor().bounds.height();
            if let Some(ms) = self.surfaces.get_mut(name) {
                ms.resize(&self.gpu, w, h);
            } else {
                // SAFETY: `self.surfaces` is cleared before `host` drops windows.
                let surf =
                    unsafe { GpuContext::create_surface_for_window(self.gpu.instance(), win) }
                        .map_err(|e| e.to_string())?;
                let ms = MonitorSurface::new(&self.gpu, &self.pipeline, surf, w, h, idx)
                    .map_err(|e| e.to_string())?;
                self.surfaces.insert(name.to_string(), ms);
            }
        }
        Ok(())
    }
}

fn cmd_run_color(args: &[String]) -> Result<(), String> {
    let fps = parse_u64_flag(args, "--fps", 30).clamp(1, 240);
    let max_seconds = parse_opt_u64_flag(args, "--seconds");
    let synthetic = has_flag(args, "--synthetic");

    let dx12_presentation = match parse_str_flag(args, "--presentation").unwrap_or("visual") {
        "visual" => Dx12PresentationMode::DirectCompositionVisual,
        "hwnd" => Dx12PresentationMode::HwndSwapchain,
        other => {
            return Err(format!(
                "invalid --presentation `{other}` (use visual|hwnd)"
            ));
        }
    };
    let composition_hint = match parse_str_flag(args, "--child-style").unwrap_or("dcomp") {
        "dcomp" => SurfaceCompositionHint::DirectCompositionChild,
        "layered" => SurfaceCompositionHint::LayeredChild,
        other => {
            return Err(format!(
                "invalid --child-style `{other}` (use dcomp|layered)"
            ));
        }
    };
    let fullscreen_scope = match parse_str_flag(args, "--pause-mode").unwrap_or("per-monitor") {
        "per-monitor" => FullscreenPauseScope::PerMonitor,
        "all" => FullscreenPauseScope::AllMonitors,
        other => {
            return Err(format!(
                "invalid --pause-mode `{other}` (use per-monitor|all)"
            ));
        }
    };

    let pause_policy = if has_flag(args, "--no-pause") || synthetic {
        PausePolicy::disabled()
    } else {
        PausePolicy {
            fullscreen_scope,
            ..PausePolicy::default()
        }
    };

    let stop = install_ctrlc_flag()?;

    let host_cfg = DesktopHostConfig {
        composition_hint,
        pause_policy,
        enable_raw_mouse_input: true,
        synthetic_host: synthetic,
    };
    let mut host = DesktopHost::new(host_cfg).map_err(|e| e.to_string())?;

    let gpu_cfg = GpuContextConfig {
        backend: GraphicsBackendPreference::Dx12,
        dx12_presentation,
        power_profile: GpuPowerProfile::LowPower,
        allow_software_fallback: true,
    };
    let mut bundle = RenderBundle::build(&host, gpu_cfg)?;

    println!(
        "frame-rust Phase 1 animated wallpaper running ({} monitor(s), mode={:?}, adapter={} [{:?}], target={} FPS, initial_pause={:?}). Press Ctrl-C to stop.",
        host.windows().len(),
        host.embed_target().mode,
        bundle.gpu.summary().name,
        bundle.gpu.summary().device_type,
        fps,
        host.pause_states(),
    );

    let frame_interval = Duration::from_secs_f64(1.0 / fps as f64);
    let pause_poll_interval = Duration::from_millis(500);
    let start = Instant::now();
    let mut last_pause_check = Instant::now();
    let mut rendered_frames: u64 = 0;

    while !stop.load(Ordering::Acquire) {
        if let Some(secs) = max_seconds
            && start.elapsed() >= Duration::from_secs(secs)
        {
            break;
        }

        let frame_start = Instant::now();
        let check_pause = last_pause_check.elapsed() >= pause_poll_interval;
        if check_pause {
            last_pause_check = frame_start;
        }

        let events = host.poll_events(check_pause).map_err(|e| e.to_string())?;
        if events.quit_requested {
            break;
        }

        if !events.topology_diff.is_empty() || events.explorer_reattached {
            bundle.sync_with_host(&host)?;
        }

        if bundle.gpu.is_device_lost() {
            println!("GPU device lost detected; recreating GPU context and swapchains...");
            drop(bundle);
            bundle = RenderBundle::build(&host, gpu_cfg)?;
        }

        if events.all_monitors_paused() {
            // Zero GPU submission and kernel-level sleep when every monitor is paused.
            host.wait_for_events(250);
            continue;
        }

        let elapsed_sec = start.elapsed().as_secs_f32();
        let cursor = host.last_cursor().cloned();

        for win in host.windows() {
            let name = &win.monitor().device_name;
            let paused = events.pause_states.get(name).is_some_and(|r| r.is_paused());
            if paused {
                continue;
            }
            let cursor_norm = cursor.as_ref().and_then(|c| {
                if c.monitor_device == *name {
                    Some(c.normalized_xy)
                } else {
                    None
                }
            });
            if let Some(surface) = bundle.surfaces.get(name)
                && let Err(err) = surface.render_animated_frame(
                    &bundle.gpu,
                    &bundle.pipeline,
                    elapsed_sec,
                    cursor_norm,
                )
            {
                eprintln!("Render warning on {name}: {err}");
            }
        }
        rendered_frames += 1;

        let spent = frame_start.elapsed();
        if let Some(remaining) = frame_interval.checked_sub(spent) {
            let wait_ms = remaining.as_millis().min(u128::from(u32::MAX)) as u32;
            if wait_ms > 0 {
                host.wait_for_events(wait_ms);
            }
        }
    }

    // Strict drop ordering: GPU surfaces MUST drop before DesktopHost destroys HWNDs!
    drop(bundle);
    drop(host);
    println!(
        "Stopped cleanly after {:.2}s ({rendered_frames} frame ticks). Desktop surface restored.",
        start.elapsed().as_secs_f32()
    );
    Ok(())
}

fn print_help() {
    eprintln!(
        "Usage: frame-tools <command> [options]\n\n\
         Commands:\n  \
           probe-desktop               Inspect monitors & Progman/WorkerW hierarchy\n  \
           test-gdi-embed [--seconds N] Embed solid GDI window(s) behind icons for N seconds\n  \
           bench-wgpu-24h2             Benchmark DX12/DirectComposition/Vulkan swapchains on 24H2 harness\n  \
           run-color [options]         Run Phase 1 multi-monitor animated color wallpaper\n    \
             --fps N                   Target frame rate (default: 30)\n    \
             --seconds N               Auto-exit after N seconds (default: run until Ctrl-C)\n    \
             --presentation visual|hwnd DX12 swapchain mode (default: visual)\n    \
             --child-style dcomp|layered 24H2 child style (default: dcomp)\n    \
             --pause-mode per-monitor|all Fullscreen pause scope (default: per-monitor)\n    \
             --synthetic               Use synthetic 24H2 host window (for sandboxed testing)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_flag_parsing_works() {
        let args = vec![
            "--seconds".to_string(),
            "5".to_string(),
            "--presentation".to_string(),
            "hwnd".to_string(),
            "--synthetic".to_string(),
        ];
        assert_eq!(parse_u64_flag(&args, "--seconds", 2), 5);
        assert_eq!(parse_opt_u64_flag(&args, "--seconds"), Some(5));
        assert_eq!(parse_opt_u64_flag(&args, "--fps"), None);
        assert_eq!(parse_str_flag(&args, "--presentation"), Some("hwnd"));
        assert!(has_flag(&args, "--synthetic"));
        assert!(!has_flag(&args, "--missing"));
    }
}
