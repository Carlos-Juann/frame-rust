//! Developer CLI utilities (desktop embedding probes, GPU swapchain
//! benchmarks, animated color runner, video runner, and future format tools).

use std::env;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use frame_desktop_host::{
    SurfaceCompositionHint, WallpaperWindow, enable_per_monitor_dpi_awareness, enumerate_monitors,
    inspect_desktop_hierarchy, list_top_level_shell_windows, probe_and_prepare_desktop,
    refresh_desktop_surface,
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
