<p align="center">
  <img src="crates/ui/assets/logo.png" alt="frame-rust logo" width="96" />
</p>

<h1 align="center">frame-rust</h1>

<p align="center">
  A clean-room Windows 10/11 live wallpaper engine written in Rust, targeting behavioral parity with Wallpaper Engine at a fraction of the memory and GPU footprint.
</p>

<p align="center">
  <a href="https://github.com/aliumutidiz/frame-rust/releases/latest"><img src="https://img.shields.io/github/v/release/aliumutidiz/frame-rust?color=2ea043&label=release" alt="Latest Release" /></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License: MIT OR Apache-2.0" /></a>
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%2F%2011%20(incl.%2024H2)-0078D4.svg" alt="Platform: Windows 10/11" />
  <img src="https://img.shields.io/badge/rust-edition%202024-orange.svg" alt="Rust Edition 2024" />
  <img src="https://img.shields.io/badge/gpu-DX12%20DirectComposition%20(wgpu)-2ea043.svg" alt="DX12 DirectComposition" />
</p>

---

`frame-rust` plays Wallpaper Engine **Scene** (2D and 3D `.pkg`/`.tex`/`.mdl`/`scene.json`), **Video**, **Web**, **Live2D** (`.model3.json`), and **Application** wallpapers behind Windows desktop icons—including Windows 11 24H2's raised-desktop compositor—while prioritizing low RAM usage, iGPU-first scheduling, and zero idle overhead when fullscreen or maximized windows are active.

<p align="center">
  <img src="docs/assets/screenshot-ui.png" alt="frame-rust desktop wallpaper manager running on Windows 11" width="900" />
</p>

---

## Download & Install

1. Download the latest **Windows Installer (`.msi`)** or **Portable `.zip`** from **[GitHub Releases](https://github.com/aliumutidiz/frame-rust/releases/latest)**.
2. Run **`frame-rust`** — no Rust toolchain, no C++ redistributables, and no manual DLL setup required (an LGPL-2.1 `libmpv-2.dll` is bundled for hardware-accelerated video playback).

- **Works immediately without Steam:** Browse the built-in **Free Open Catalog**, **Wallhaven (4K)**, **NASA Live**, and **Wikimedia Loops**, or **Drag & Drop** any local video, image, GIF, HTML page, `.exe`, or **Live2D `.model3.json`** model straight onto the window.
- **Steam Workshop ready:** If you own Wallpaper Engine on Steam, `frame-rust` automatically detects your Steam library and loads your subscribed Workshop wallpapers and stock shaders at runtime.
- **No proprietary assets bundled:** This repository contains zero Wallpaper Engine shaders, presets, or Live2D Cubism binaries.

---

## Benchmarks

Measured on **Windows 11 Pro Build 26200** (`AMD Ryzen 9 8945H`, `AMD Radeon 780M` iGPU, `RTX 4070` dGPU idle at `0%`), **1920x1080 @ 30 FPS**, stripped `thin`-LTO release build.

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

### System Overhead & Engine Metrics

| Component / Condition | Measured Value | Notes |
| --- | ---: | --- |
| `frame-rust` closed to system tray | **10.7 MB** WS / **2.0 MB** Private | WebView2 destroyed on close (**0 MB** browser RAM); instant reopen from tray |
| Fullscreen or maximized app active | **0% GPU** | Automatic per-monitor pause (plus laptop battery, Battery Saver & lock screen) |
| Discrete GPU usage on hybrid laptops | **0% dGPU** | Defaults to `wgpu::PowerPreference::LowPower` (iGPU); high-perf mode optional |
| Stock WE GLSL shader corpus (`assets/shaders`) | **488 / 488 (100%)** | Clean-room GLSL 450 → `naga` → WGSL translation with persistent disk shader cache |
| SceneScript JS runtime (`rquickjs`) | **0.35 µs / call** | 5.2× faster than `boa_engine` (`1.85 µs / call`) on our internal benchmark |
| Web wallpaper GPU overhead (`30 FPS` cap) | **-70% WebView2 / -77% DWM** | Timer-paced `rAF` throttling + zero-flash frame freeze while paused |

<details>
<summary>How the efficiency is achieved &amp; how to reproduce benchmarks locally</summary>

- **Zero-copy block-compressed VRAM**: `.tex` assets using `BC1`/`BC2`/`BC3` (DXT1/3/5) upload directly into compressed GPU textures instead of expanding 4–8× into `RGBA8`.
- **Shared FBO pooling & dirty-skip UBOs**: Effect ping-pong render targets are pooled by `(width, height, format)` at viewport scale, and uniform buffers skip `queue.write_buffer` when packed bytes are unchanged.
- **Persistent WGSL shader cache & parallel `.tex` decoding**: Translated shaders are cached under `%LOCALAPPDATA%\frame-rust\shader-cache\` and textures decode concurrently across CPU cores.
- **Zero-gap overlap hotswap**: Replacement workers pre-render frame 1 hidden before swapping in, eliminating desktop flicker on wallpaper switches.
- **On-demand desktop UI**: Closing the manager window destroys WebView2 completely (`0 MB` browser RAM) while the isolated worker keeps rendering behind icons.

Reproduce locally:
```powershell
cargo build --release -p frame-ui -p frame-tools
.\target\release\frame-tools.exe render-scene "<workshop-dir>\3085606089" --out tests\output\bench.png --size 1920x1080 --time 1.0
.\target\release\frame-tools.exe run-wallpaper 3085606089 --fps 30 --no-pause --no-tray --seconds 10
.\target\release\frame-ui.exe --minimized --no-restore
```

</details>

---

## Supported Wallpaper Formats

| Format | Highlights |
| --- | --- |
| **Scene (2D & 3D)** | Clean-room `.pkg`, `.tex` (LZ4/BC1–3/TEXS/MP4), and `.mdl` parsers; multi-pass `effect.json` graphs, persistent temporal FBOs (`cursorripple`), GPU/refractive particles, skeletal puppet warp & texture channelmaps, cubic Bezier timelines, 3D PBR + 4-light shadow atlas + planar reflections + optional SSAO, `rquickjs` SceneScript, WASAPI 2048-pt stereo FFT, Windows SMTC media metadata, and Workshop Presets. |
| **Video & Image** | Hardware-accelerated D3D11VA decoding via bundled LGPL-2.1 `libmpv-2.dll` (`MP4`, `MKV`, `WebM`, `MOV`, `AVI`, `GIF`, `PNG`, `JPG`, `WebP`) with automatic zero-DLL WebView2 fallback, alignment (`cover`/`contain`/`stretch`/`center`), and `0.25×–2.0×` playback speed. |
| **Web (HTML/JS)** | Sandboxed WebView2 host over `https://frame.localhost/` with Wallpaper Engine JS API compatibility (`wallpaperPropertyListener`, audio spectrum listener, SMTC media events, directory queries) and FPS-capped `rAF` throttling. |
| **Live2D (Cubism 3/4/5)** | Native pure-Rust `.model3.json` / `.moc3` renderer (`mocari` MIT + `wgpu` DX12) with 4-channel RGBA clipping masks, premultiplied Normal/Additive/Multiplicative blending, cursor head/eye tracking (`LookAt`), breathing, eye blink, physics, idle loops, and click hit-area motions. |
| **Application (`.exe`)** | Embeds standalone Windows apps behind desktop icons inside a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so nothing is ever left orphaned on exit. |

## Desktop Manager (`frame-rust`)

- **Native Windows 11 feel**: Mica titlebar, live DWM accent colors, mixed-DPI support, single-instance focus, and a custom dark system tray menu.
- **Smart Pause & Per-App Rules**: Pause automatically on fullscreen/maximized windows, laptop battery, or Battery Saver; configure per-`.exe` `Pause`, `KeepRunning`, or `Mute` overrides; auto-mute when another app plays audio.
- **Multi-Monitor & Playlists**: Independent **Per-Monitor**, **Clone**, and **Span** display modes, named custom playlists with timed auto-cycle, and global hotkeys (`Ctrl+Alt+P` Pause, `Ctrl+Alt+M` Mute, `Ctrl+Alt+N` Next).
- **Quality Presets & First-Run Wizard**: 1-click `Low / Medium / High / Ultra` presets controlling FPS cap, render scale, particle density, bloom, shadows, reflections, and SSAO.
- **Built-in Auto-Updater**: Checks GitHub Releases, shows release notes with live download progress, and upgrades cleanly via `.msi`.

---

## Building from Source & CLI

Requires Windows 10/11, the **Rust** stable toolchain (`rust-toolchain.toml`, Edition 2024), and MSVC Build Tools:

```powershell
# Build both the desktop manager (frame-ui) and isolated wallpaper worker (frame-tools)
cargo build --release -p frame-ui -p frame-tools

# Launch the desktop manager (or --minimized to start straight in the system tray)
.\target\release\frame-ui.exe
```

<details>
<summary>CLI commands (<code>frame-tools</code>) &amp; Workspace Architecture</summary>

```powershell
# List discovered Steam Workshop and local wallpapers
.\target\release\frame-tools.exe list-library

# Launch any Scene, Video, Web, Live2D, or Application wallpaper (by Workshop ID, title, or path)
.\target\release\frame-tools.exe run-wallpaper 3085606089 --fps 30 --save
.\target\release\frame-tools.exe run-live2d path\to\Model.model3.json --fps 30

# Render a Scene or Live2D frame off-screen and compare against a reference PNG
.\target\release\frame-tools.exe render-scene <scene-dir> --out tests\output\cand.png --size 1920x1080
.\target\release\frame-tools.exe render-live2d <model3-or-dir> --out tests\output\live2d.png
.\target\release\frame-tools.exe compare reference.png tests\output\cand.png --diff-out tests\output\diff.png

# Inspect .pkg / .tex files or audit WE shader translation
.\target\release\frame-tools.exe pkg-extract scene.pkg out_dir
.\target\release\frame-tools.exe tex-to-png material.tex out_dir
.\target\release\frame-tools.exe shader-audit

# Run full workspace CI gates (fmt-check, clippy -D warnings, tests)
cargo xtask ci
```

```text
frame-rust/
├── crates/
│   ├── desktop-host/  Win32 Progman/WorkerW embedding (Win 10 & 11 24H2), DPI, pause policy,
│   │                  app embedding (Job Objects), owner-drawn dark system tray
│   ├── pkg/           Clean-room .pkg archive, .tex texture (LZ4/BC1-3/TEXS), and .mdl mesh/rig parsers
│   ├── scene/         Serde models for project.json, scene.json, materials, effects, particles,
│   │                  Steam library scanner, atomic %APPDATA% settings persistence
│   ├── render/        wgpu DX12/Vulkan renderer, WE GLSL->naga->WGSL translator, multi-pass FBO pool,
│   │                  instanced particles, skeletal puppet warp, 3D PBR, Live2D (mocari), fontdue text
│   ├── script/        rquickjs SceneScript sandbox (WEMath/WEColor/WEVector, audio/media hooks, loop guards)
│   ├── audio/         WASAPI loopback 2048-pt stereo FFT, WinRT SMTC media monitor, rodio scene sound
│   ├── video/         Dynamic libloading FFI wrapper for LGPL libmpv-2.dll (D3D11VA zero-copy)
│   ├── web/           WebView2 child host, WE Web API JS compatibility shim, zero-DLL media host
│   ├── ui/            Native Win32 + on-demand WebView2 manager, WinHttp Discover/Workshop client, supervisor
│   └── tools/         CLI worker & diagnostics (run-wallpaper, run-live2d, render-scene, compare, shader-audit)
├── installer/         WiX v5 per-user Windows Installer (.msi)
├── xtask/             Workspace CI runner (`cargo xtask ci`)
└── docs/              Clean-room format specs (docs/formats/), architecture research, manual test checklists
```

</details>

---

## Clean-Room Policy & License

- **Clean-room implementation**: All binary parsers (`.pkg`, `.tex`, `.mdl`) and shader translation rules are written from scratch in Rust based on independent format notes under [`docs/formats/`](docs/formats/). No GPL-licensed code is copied or translated (see [`docs/research/licenses.md`](docs/research/licenses.md)).
- **No proprietary assets**: Zero Wallpaper Engine shaders, workshop items, or Live2D Cubism SDK binaries are bundled or redistributed.
- **Dual-licensed** under either of:
  - Apache License, Version 2.0 ([`LICENSE-APACHE`](LICENSE-APACHE))
  - MIT License ([`LICENSE-MIT`](LICENSE-MIT))

at your option.
