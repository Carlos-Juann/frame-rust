<p align="center">
  <img src="crates/ui/assets/logo.png" alt="frame-rust logo" width="96" />
</p>

<h1 align="center">frame-rust</h1>

<p align="center">
  A clean-room Windows 10/11 live wallpaper engine written in Rust, targeting behavioral parity with Wallpaper Engine at a fraction of the memory and GPU footprint.
</p>

<p align="center">
  <a href="https://github.com/aliumutidiz/frame-rust/releases/latest"><img src="https://img.shields.io/badge/release-v1.0.0-2ea043.svg" alt="Release: v1.0.0" /></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License: MIT OR Apache-2.0" /></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%2F%2011%20(incl.%2024H2)-0078D4.svg" alt="Platform: Windows 10/11" />
  <img src="https://img.shields.io/badge/rust-edition%202024-orange.svg" alt="Rust Edition 2024" />
  <img src="https://img.shields.io/badge/gpu-DX12%20DirectComposition%20(wgpu)-2ea043.svg" alt="DX12 DirectComposition" />
</p>

---

`frame-rust` plays Wallpaper Engine **Scene** (2D and 3D `.pkg`/`.tex`/`.mdl`/`scene.json`), **Video**, **Web**, and **Application** wallpapers behind Windows desktop icons—including Windows 11 24H2's raised-desktop compositor—while prioritizing low RAM usage, iGPU-first scheduling, and zero idle overhead when fullscreen or maximized windows are active.

> **v1.0.0 Stable Release:** Download the per-user Windows installer (**`frame-rust-v1.0.0-win64-setup.msi`**) or portable archive from [GitHub Releases](https://github.com/aliumutidiz/frame-rust/releases/latest). Includes a built-in **Free Open Catalog** (1-click MIT interactive wallpapers, no Steam required), full Wallpaper Engine Scene/Video/Web/Application playback (verified across 28/28 Scene wallpapers with `230/230` WE shaders translated and `0` fallbacks), and automatic update checks.
>
> **No proprietary assets bundled:** This repository contains zero Wallpaper Engine shaders, presets, or binaries. Stock shaders and Steam Workshop wallpapers are loaded at runtime from your own legal Steam Wallpaper Engine installation.

---

## Benchmarks

Measured on **Windows 11 Pro Build 26200** (`AMD Ryzen 9 8945H`, `AMD Radeon 780M` iGPU, `RTX 4070` dGPU idle at `0%`), **1920x1080 @ 30 FPS**, stripped `thin`-LTO release build (`cargo build --release -p frame-ui -p frame-tools`).

<p align="center">
  <img src="docs/assets/benchmark-memory.svg" alt="frame-rust vs Wallpaper Engine Memory Footprint (Working Set and Private Commit)" width="860" />
</p>

<p align="center">
  <img src="docs/assets/benchmark-gpu.svg" alt="frame-rust GPU Engine Load and Cold Scene Load Latency" width="860" />
</p>

### Live Scene Memory & Load Time

| Scene Workload (Steam Workshop) | Working Set RAM | Private Commit | Cold Load (`1080p`) | Shaders Translated |
| --- | ---: | ---: | ---: | --- |
| **In The Early Morning Forest** (`1959836574`, 11 particle systems) | **18.3 MB** | 145.2 MB | 261 ms | `1 / 1` (`fallback=0`) |
| **Cat with Headphones on Roof** (`3477054430`, 4× 3D `.mdl`, `Depth32Float`) | **31.4 MB** | 169.8 MB | 314 ms | `8 / 8` (`fallback=0`) |
| **LoFi/Chill — Cozy Dreams** (`2447397404`, 27 effects, clock, MP3) | **36.7 MB** | 242.0 MB | 353 ms | `27 / 27` (`fallback=0`) |
| **Stray Feline** (`3085606089`, 9 effects / 15 passes, 21-bone puppet, WASAPI FFT, SMTC) | **44.9 MB** | 226.0 MB | 527 ms | `20 / 20` (`fallback=0`) |
| *Baseline: Wallpaper Engine `wallpaper64.exe` (same machine, Stray Feline)* | *202.3 MB* | *308.6 MB* | — | *Native* |

### System Overhead & Binary Footprint

| Component / Condition | Measured Value | Notes |
| --- | ---: | --- |
| `frame-ui.exe` closed to system tray | **10.7 MB** WS / **2.0 MB** Private | WebView2 destroyed on close (**0 MB** browser RAM); instant reopen from tray |
| Fullscreen or maximized app active | **0% GPU** | Automatic per-monitor pause (plus Windows Battery Saver & workstation lock) |
| Discrete GPU usage on hybrid laptops | **0% dGPU** | Defaults to `wgpu::PowerPreference::LowPower` (iGPU); `--high-perf` optional |
| `frame-ui.exe` (stripped thin-LTO binary) | **1.74 MB** | Native Win32 window + WinHttp Workshop client + custom dark tray menu |
| `frame-tools.exe` (stripped thin-LTO binary) | **13.89 MB** | DX12 `wgpu`, `naga`, `rquickjs`, `rodio`, `fontdue`, WASAPI, SMTC, `libmpv` FFI |
| Stock WE GLSL shader corpus (`assets/shaders`) | **441 / 458 (96.3%)** | Translated via clean-room GLSL 450 -> `naga` -> WGSL with zero C++ compiler deps |
| SceneScript JS engine (`rquickjs` vs `boa_engine`) | **0.35 µs / call** | 5.2× faster than `boa_engine` (`1.85 µs / call`) on our internal benchmark (`ADR-014`) |

<details>
<summary>Methodology &amp; how to reproduce locally</summary>

1. Build release binaries:
   ```powershell
   cargo build --release -p frame-ui -p frame-tools
   ```
2. Measure cold load + shader translation on any installed Workshop scene:
   ```powershell
   .\target\release\frame-tools.exe render-scene "C:\Program Files (x86)\Steam\steamapps\workshop\content\431960\3085606089" --out tests\output\bench.png --size 1920x1080 --time 1.0
   ```
3. Measure steady-state Working Set & Private Commit at 30 FPS:
   ```powershell
   .\target\release\frame-tools.exe run-wallpaper 3085606089 --fps 30 --no-pause --no-tray --seconds 10
   ```
   (Use `--synthetic` when benchmarking in a headless/non-interactive session without `Progman`.)
4. Measure tray-idle UI footprint:
   ```powershell
   .\target\release\frame-ui.exe --minimized --no-restore
   ```

</details>

### Where the Efficiency Comes From

- **Zero-copy compressed GPU textures**: `.tex` assets using `BC1`/`BC2`/`BC3` (DXT1/3/5) upload directly into hardware block-compressed VRAM instead of expanding 4–8× into `RGBA8`.
- **Shared render target pooling**: Effect ping-pong buffers and intermediate FBOs are pooled by `(width, height, format)` and sized to the active monitor viewport rather than raw multi-monitor canvas dimensions.
- **Byte-exact UBO dirty-skip**: Uniform buffers are packed into a single reusable scratch slice and skip `queue.write_buffer` whenever the packed bytes are unchanged from the previous frame.
- **On-demand `Depth32Float` and subsystems**: Depth buffers allocate only for scenes with 3D `.mdl` meshes (`0` extra VRAM for 2D scenes); WASAPI loopback capture, Windows SMTC, `rquickjs`, and `rodio` sound threads spin up only when a wallpaper actually uses them.
- **On-demand desktop UI**: Closing `frame-ui` to the system tray drops the WebView2 instance completely and trims the host working set (`SetProcessWorkingSetSize`), leaving `2.0 MB` private RAM while wallpapers run in a Win32 Job-Object-isolated worker.
- **Thin-LTO stripped binaries**: `[profile.release]` uses `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, and `strip = "symbols"`.

---

## Supported Content & Parity Status

| Wallpaper Type | Implementation | Status |
| --- | --- | --- |
| **Scene (2D)** | Clean-room `.pkg` (`PKGV####`), `.tex` (`TEXV`/`TEXB0001–0004`, LZ4, BC1–BC3, R8/RG88, multi-page `TEXS` spritesheets, Media Foundation MP4 `.tex`), multi-pass `effect.json` FBO graphs, CPU/instanced & custom-shader particles (`sprite` & `spritetrail`), `.mdl` skeletal puppet warp (`SKINNING`), `fontdue` text layers, interactive `rquickjs` SceneScript (`cursorDown`/`cursorUp`/`cursorMove`, `thisScene.createLayer`, cross-layer `getLayer` mutations, `localStorage`), WASAPI 2048-pt stereo FFT, Windows SMTC media metadata, `rodio` ambient sound, bloom | Verified (`28/28` scenes, `230/230` WE shaders, `0` fallbacks) |
| **Scene (3D)** | `MDLV0004`/`0014`/`0017`/`0019`/`0023`/`0026` multi-submesh loader, universal right-handed 3D camera rotation & animated `camera.paths`, planar floor reflections (`_rt_Reflection`), on-demand `Depth32Float` + shadow maps, camera-relative `sprite` billboards (`billboard4`), pre-baked `.tex` mipmaps, `#require LightingV1` direct PBR 4-light shading, normal/emissive/PBR masks, distance fog, JSONC materials, `usershadervalues` & `USERCOLORBLEND` | Verified (`SCENESSAO` & multi-light shadow atlas optional) |
| **Video & Image** | Thin LGPL-safe dynamic `libmpv-2.dll` loader (`libloading`) with D3D11VA zero-copy hardware decoding (`gpu-next`) and `fill`/`fit`/`stretch`/`center` scaling | Working (requires user-supplied `libmpv-2.dll`) |
| **Web** | Child WebView2 (`wry`) over `https://frame.localhost/` with WE JS API preload shim (`wallpaperPropertyListener`, audio listener, SMTC media events, directory queries, `--mute-audio`) | Working |
| **Application** | Child `.exe` window reparenting behind desktop icons inside a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Win32 Job Object (zero orphaned processes on exit) | Working |

### Desktop Manager (`frame-ui`)

- Native Win32 GUI window (`windows_subsystem = "windows"`, zero CMD flash, Windows 11 Mica/rounded corners, live DWM accent adaptation, mixed-DPI `WM_DPICHANGED`, native `IFileOpenDialog` file/folder pickers).
- Wallpaper Engine–style single-row folder-tab bar (`Installed`, `Discover`, `Favorites`, `Import`, `Displays`, `Settings`) and collapsible **Filter Results** sidebar (`Type`, `Age Rating`, `Resolution`, `Genre`, `Audio`, `Customizable`, **Hide Anime**).
- Dual-source **Discover** browser: built-in **Free Open Catalog** (MIT interactive live wallpapers with 1-click install, zero Steam needed) + live **Steam Workshop** browser (`ShellExecuteW` + Browser fallback + live download watcher).
- Built-in **Auto-Updater** (GitHub Releases SemVer check + direct `.msi` download/upgrade), Windows Start-with-Windows toggle, and rolling file diagnostics (`%LOCALAPPDATA%\frame-rust\logs\`).
- Per-wallpaper **Audio Mute & Volume**, dynamic `project.json` **Properties** editor, independent per-monitor workers, **Playlist Auto-Cycle**, and a cropped copper-`F` system tray icon with custom dark popup menu.

---

## Workspace Architecture

```text
frame-rust/
├── crates/
│   ├── desktop-host/  Win32 Progman/WorkerW embedding (Win 10 & 11 24H2), DPI, pause policy,
│   │                  app embedding (Job Objects), matte-dark owner-drawn system tray
│   ├── pkg/           Clean-room .pkg archive, .tex texture (LZ4/BC1-3/TEXS), and .mdl mesh/rig parsers
│   ├── scene/         Serde models for project.json, scene.json, materials, effects, particles,
│   │                  Steam library scanner, atomic %APPDATA% settings persistence
│   ├── render/        wgpu DX12/Vulkan renderer, WE GLSL->naga->WGSL translator, multi-pass FBO pool,
│   │                  instanced particles, skeletal puppet warp, 3D Depth32Float PBR, fontdue text
│   ├── script/        rquickjs SceneScript sandbox (WEMath/WEColor/WEVector, audio/media hooks, loop guards)
│   ├── audio/         WASAPI loopback 2048-pt stereo FFT, WinRT SMTC media monitor, rodio scene sound
│   ├── video/         Dynamic libloading FFI wrapper for LGPL libmpv-2.dll (D3D11VA zero-copy)
│   ├── web/           WebView2 child host + WE Web API JS compatibility shim
│   ├── ui/            Native Win32 + on-demand WebView2 manager, WinHttp Workshop client, worker supervisor
│   └── tools/         CLI worker & diagnostics (run-wallpaper, render-scene, compare, pkg-extract, tex-to-png)
├── xtask/             Workspace CI runner (`cargo xtask ci`: fmt-check, clippy -D warnings, test)
└── docs/              Clean-room format specs (docs/formats/), architecture research, manual test checklists
```

---

## Quick Start

### Prerequisites

- **Windows 10 or Windows 11** (including **24H2**).
- **Wallpaper Engine** installed via Steam (auto-detected via `libraryfolders.vdf`; override anytime in Settings or via `--we-assets <path>`).
- *(Optional, for video wallpapers)* Place an LGPL build of `libmpv-2.dll` in `third_party/mpv/` or next to the executables.

### Option 1: Portable Release (No Rust Required)

1. Download `frame-rust-v0.1.0-alpha-win64.zip` from **GitHub Releases** and extract both `frame-ui.exe` and `frame-tools.exe` into the same folder.
2. Double-click `frame-ui.exe` to open the desktop manager (or run `frame-ui.exe --minimized` to start directly in the system tray).

### Option 2: Build from Source

Requires the **Rust** stable toolchain (`rust-toolchain.toml` pinned, edition 2024) + MSVC Build Tools:

```powershell
# Build both the desktop GUI and isolated wallpaper worker
cargo build --release -p frame-ui -p frame-tools

# Launch the desktop manager (auto-resumes your saved wallpaper)
.\target\release\frame-ui.exe

# Or start directly in the system tray (2 MB private RAM, 0 MB WebView2)
.\target\release\frame-ui.exe --minimized
```

### CLI Examples (`frame-tools`)

```powershell
# List all discovered Steam Workshop and local wallpapers
.\target\release\frame-tools.exe list-library

# Launch any wallpaper by Steam Workshop ID, title, or path (and save as default)
.\target\release\frame-tools.exe run-wallpaper 3085606089 --fps 30 --save

# Run independent wallpapers on specific displays
.\target\release\frame-tools.exe run-wallpaper 3477054430 --monitor \\.\DISPLAY1 --fps 30

# Render a scene frame off-screen and diff it against a reference screenshot (PSNR / SSIM / heatmap)
.\target\release\frame-tools.exe render-scene <scene-dir> --out tests/output/cand.png --size 1920x1080
.\target\release\frame-tools.exe compare reference.png tests/output/cand.png --diff-out tests/output/diff.png

# Inspect .pkg archives, convert .tex files to PNG, or audit WE shader translation
.\target\release\frame-tools.exe pkg-extract scene.pkg out_dir
.\target\release\frame-tools.exe tex-to-png material.tex out_dir
.\target\release\frame-tools.exe shader-audit
```

### Development & Quality Gates

Every change in this workspace must pass formatting, strict clippy (`unsafe_op_in_unsafe_fn = "deny"`, `clippy::undocumented_unsafe_blocks = "deny"`), and all unit tests:

```powershell
cargo xtask ci
```

---

## Clean-Room Policy & License

- **Clean-room format implementation**: All binary parsers (`.pkg`, `.tex`, `.mdl`) and shader translation rules are written from scratch in Rust based on independent format notes under [`docs/formats/`](docs/formats/). No GPL-licensed code is copied or translated (see [`docs/research/licenses.md`](docs/research/licenses.md)).
- **No proprietary assets**: This repository contains zero Wallpaper Engine assets, shaders, or workshop files. All tests run on synthetic fixtures generated in code.
- **Dual-licensed** under either of:
  - Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE))
  - MIT License ([`LICENSE-MIT`](LICENSE-MIT))

at your option.
