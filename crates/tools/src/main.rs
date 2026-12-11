//! Developer CLI utilities (desktop embedding probes, GPU swapchain
//! benchmarks, animated color runner, video runner, and future format tools).

use std::env;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use frame_desktop_host::{
    MonitorInfo, PixelRect, SurfaceCompositionHint, Synthetic24h2Host, WallpaperWindow,
    enable_per_monitor_dpi_awareness, enumerate_monitors, inspect_desktop_hierarchy,
    list_top_level_shell_windows, probe_and_prepare_desktop, refresh_desktop_surface,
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
            let secs = parse_seconds_arg(&args[1..], 2);
            cmd_test_gdi_embed(secs)
        }
        "bench-wgpu-24h2" => cmd_bench_wgpu_24h2(),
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

fn parse_seconds_arg(args: &[String], default_secs: u64) -> u64 {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--seconds"
            && let Some(val) = iter.next()
            && let Ok(parsed) = val.parse::<u64>()
        {
            return parsed;
        }
    }
    default_secs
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
        // SAFETY: `mon_surface` is explicitly dropped before `win` at the end of this loop iteration.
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

        // Test live resize to 1920x1080 + 2 more frames.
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

        // Drop surface strictly before `win` so HWND outlives swapchain.
        drop(mon_surface);
        drop(pipeline);
        drop(gpu);
        drop(win);
    }

    Ok(())
}

fn print_help() {
    eprintln!(
        "Usage: frame-tools <command>\n\n\
         Commands:\n  \
           probe-desktop               Inspect monitors & Progman/WorkerW hierarchy\n  \
           test-gdi-embed [--seconds N] Embed solid GDI window(s) behind icons for N seconds"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_smoke_test() {
        assert_eq!(env!("CARGO_PKG_NAME"), "frame-tools");
        assert_eq!(parse_seconds_arg(&["--seconds".into(), "5".into()], 2), 5);
        assert_eq!(parse_seconds_arg(&[], 2), 2);
    }
}
