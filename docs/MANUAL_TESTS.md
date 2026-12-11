# Manual Test Checklists

Some behaviors cannot be reliably verified in headless or sandboxed agent sessions because they depend on the live interactive Windows Explorer desktop (`Progman`/`SHELLDLL_DefView`/`WorkerW`), physical monitors, GPU drivers, and external local media/DLLs.

Execute these commands from a normal Windows PowerShell terminal in `c:\Data\Projects\frame-rust` and record Pass/Fail.

---

## Test Environment Metadata (Fill Per Run)
- **Windows Version & Build**: `Windows 11 Pro 10.0.26200 (Build 26200)` (auto-detected)
- **GPUs**: `AMD Radeon 780M Graphics` (iGPU) + `NVIDIA GeForce RTX 4070 Laptop GPU` (dGPU)
- **Monitor Topology** (count, resolutions, DPI scales, arrangement): _Fill on run_
- **LGPL `libmpv-2.dll` Source & Build Date**: _Fill on run_

---

## Phase 1: `desktop-host` MVP (Behind-Icons Window + Animated Color)

### Commands to Run
```powershell
# 1. Inspect your live Windows 11 24H2 Progman/SHELLDLL_DefView/WorkerW hierarchy
cargo run -p frame-tools -- probe-desktop

# 2. Quick 3-second GDI behind-icons smoke test
cargo run -p frame-tools -- test-gdi-embed --seconds 3

# 3. Phase 1 full multi-monitor animated color wallpaper (default: DX12 DirectComposition, LowPower iGPU, 30 FPS)
cargo run --release -p frame-tools -- run-color --fps 30

# If icons disappear or canvas does not appear on live 24H2 Progman, test fallback combinations:
cargo run --release -p frame-tools -- run-color --child-style layered --presentation visual
cargo run --release -p frame-tools -- run-color --child-style layered --presentation hwnd
```

### Checklist
- [ ] **`probe-desktop` hierarchy**: Reports `Selected embedding mode: RaisedDesktopProgmanChild` (on Win 11 24H2+) and lists all connected monitors with exact physical pixel bounds and DPI %.
- [ ] **Z-Order behind icons**: Desktop icons are rendered clearly **in front of** the animated aurora gradient and remain clickable/draggable.
- [ ] **Hidden desktop icons toggle**: Right-click Desktop -> View -> uncheck "Show desktop icons" and re-check it; confirm whether wallpaper remains visible or note behavior.
- [ ] **Windows 11 24H2 shell integrity**: `Win+D` (Show Desktop), `Alt+Tab`, Task View (`Win+Tab`), Start Menu, and Taskbar behave normally; wallpaper does not minimize on `Win+D` and does not appear in `Alt+Tab` or Taskbar.
- [ ] **Multi-monitor placement**: One window spawns per monitor covering exact bounds with no 1-pixel gaps or off-by-origin shift (including monitors placed left/above primary).
- [ ] **Mixed DPI scaling**: Monitors with different DPI scales render crisp full-coverage gradients.
- [ ] **Monitor hotplug & display change**: Plugging/unplugging a monitor or changing resolution/DPI updates wallpaper windows cleanly without crashing.
- [ ] **Explorer restart recovery**: Restarting `explorer.exe` via Task Manager triggers `TaskbarCreated` re-attachment behind desktop icons cleanly.
- [ ] **Clean exit restoration (`Ctrl-C`)**: Pressing `Ctrl-C` exits cleanly and leaves the stock Windows desktop wallpaper intact with no frozen residual frame.
- [ ] **Mouse cursor reactivity**: Moving the mouse across empty desktop space moves the subtle glow under the cursor while desktop icon clicks, marquee selection, and right-click context menu continue working normally.
- [ ] **Fullscreen pause**: Launching a borderless or exclusive fullscreen game/app (or YouTube fullscreen) pauses rendering on that monitor (Task Manager GPU % drops to ~0%); leaving fullscreen resumes smoothly.
- [ ] **Battery saver / Lock screen (`Win+L`)**: Enabling Battery Saver or locking the session pauses rendering; disabling/unlocking resumes.
- [ ] **GPU & CPU efficiency check**: In Task Manager -> Performance, verify **RTX 4070 stays at 0% (asleep)** while `AMD Radeon 780M` handles rendering at minimal % and `frame-tools.exe` CPU % stays near `0.0–0.5%` (and `0.0%` while paused).

---

## Phase 2: Video Wallpaper (`frame-video`)

### Required External Files (Gitignored — Do Not Commit)
1. **LGPL-2.1 `libmpv` DLL**: Place an LGPL-only Windows x64 `libmpv-2.dll` (or `mpv-2.dll`) at:
   `c:\Data\Projects\frame-rust\third_party\mpv\libmpv-2.dll`
2. **Sample Video Wallpaper Fixture**: Place a short 5–10s looping `.mp4` or `.webm` + minimal `project.json` at:
   `c:\Data\Projects\frame-rust\tests\fixtures\video\sample_video\`
   (or pass any local `.mp4` path directly!)

### Commands to Run
```powershell
# 1. Benchmark all 4 D3D11/zero-copy/child-style combinations on synthetic 24H2 harness
cargo run --release -p frame-tools -- bench-video tests/fixtures/video/sample_video --seconds 4

# 2. Run video wallpaper live behind desktop icons (accepts either folder with project.json or direct .mp4/.webm)
cargo run --release -p frame-tools -- run-video tests/fixtures/video/sample_video --scale fill

# Optional fallback if live 24H2 Progman + mpv wid needs layered child style:
cargo run --release -p frame-tools -- run-video tests/fixtures/video/sample_video --scale fill --child-style layered

# Optional test with audio enabled and iGPU pinning:
cargo run --release -p frame-tools -- run-video tests/fixtures/video/sample_video --unmute --volume 30 --adapter "AMD Radeon 780M Graphics"
```

### Checklist
- [ ] **`bench-video` output**: Confirms `hwdec=Some("d3d11va")` and `vo=Some("gpu-next")` with `dropped=Some(0)` and no green edge lines on `gpu-next-zero-copy` (note if `gpu-next-copy` is cleaner).
- [ ] **Hardware decode efficiency**: Task Manager shows active **Video Decode** engine on iGPU, RTX 4070 stays idle (`0%`), CPU usage is minimal (`<1%`), and RAM is lower than Wallpaper Engine playing the same video.
- [ ] **Z-order behind desktop icons**: Video plays smoothly behind clickable desktop icons; `Ctrl-C` cleanly restores the desktop.
- [ ] **Seamless looping**: No black flash or stutter when the video loops back to 0:00.
- [ ] **Scaling modes**: Verify `--scale fill`, `--scale fit`, `--scale stretch`, and `--scale center` behave as expected.
- [ ] **Audio & fullscreen pause**: `--unmute` plays audio; launching a fullscreen app pauses BOTH video decoding and audio (`0%` GPU/Video Decode); exiting fullscreen resumes seamlessly.
- [ ] **Multi-monitor playback**: Video runs cleanly on all connected monitors with independent per-monitor fullscreen pause.

---

## Phase 3: Web Wallpaper (`frame-web` — WebView2 + WE JS API)

### Required Local Fixture (Gitignored — Do Not Commit)
Place a Wallpaper Engine web wallpaper folder (containing `project.json` + `index.html` and assets) at:
`c:\Data\Projects\frame-rust\tests\fixtures\web\<wallpaper_folder>\`

### Commands to Run
```powershell
# 1. Self-contained WebView2 + WE JS API round-trip check (no fixtures needed)
cargo run -p frame-tools -- test-web-shim --seconds 3

# 2. Run a real Wallpaper Engine web wallpaper behind desktop icons
cargo run --release -p frame-tools -- run-web tests/fixtures/web/<wallpaper_folder>

# Optional: test with DevTools or alternate 24H2 child style
cargo run --release -p frame-tools -- run-web tests/fixtures/web/<wallpaper_folder> --devtools
cargo run --release -p frame-tools -- run-web tests/fixtures/web/<wallpaper_folder> --child-style dcomp
```

### Checklist
- [ ] **Z-order behind icons**: Web wallpaper renders smoothly **behind** clickable Windows desktop icons with no white startup flash (`background_color = black`).
- [ ] **Assets & scripts load cleanly**: Relative JS/CSS/WebGL/image/audio assets load over `https://frame.localhost/` with zero CORS errors (verify with `--devtools` Console if anything looks off).
- [ ] **WE `wallpaperPropertyListener`**: Initial defaults from `project.json` are delivered via `applyUserProperties` + `applyGeneralProperties({ fps })` and reflected visually.
- [ ] **Mouse interaction behind icons**: Moving the mouse across empty desktop space triggers hover/parallax effects in the web wallpaper while desktop icons & right-click menu remain unbroken.
- [ ] **Fullscreen & Battery Saver pause**: Launching a fullscreen app hides/pauses WebView2 (`setPaused(true)` + visibility off) and drops CPU/GPU usage near `0%`; leaving fullscreen resumes smoothly.
- [ ] **Multi-monitor & clean exit (`Ctrl-C`)**: Spawns on all monitors, handles display resize, and restores the Windows desktop cleanly on `Ctrl-C`.

---

## Phase 4a: Scene `.pkg` / `.tex` / `scene.json` Verification

### Required Local Fixture (Gitignored — Do Not Commit)
Place a Wallpaper Engine scene wallpaper folder (containing `project.json` + `scene.pkg` or `scene.json`) at:
`c:\Data\Projects\frame-rust\tests\fixtures\scene\<wallpaper_folder>\`

### Commands to Run
```powershell
cargo run -p frame-tools -- pkg-extract tests/fixtures/scene/<wallpaper_folder>/scene.pkg tests/output/extracted
cargo run -p frame-tools -- tex-to-png tests/fixtures/scene/<wallpaper_folder>/scene.pkg tests/output/pngs
cargo run -p frame-tools -- scene-dump tests/fixtures/scene/<wallpaper_folder>
```
Verify all PNGs in `tests/output/pngs` open cleanly with correct orientation/transparency, and note any reported unsupported `.tex` format IDs or unknown JSON fields so we can add support next.

---

## Phase 4b: Stage S1/S2 Scene Shader Translation, Off-Screen Render, Compare & Live Runner

### Commands to Run
```powershell
# 1. Audit all stock WE shaders from your local Steam installation (target >95% GLSL pass rate)
cargo run --release -p frame-tools -- shader-audit

# 2. Render scene fixtures off-screen to PNG and visually inspect them
cargo run --release -p frame-tools -- render-scene tests/fixtures/scene/java_programming --out tests/output/java_render.png --size 1920x1080
cargo run --release -p frame-tools -- render-scene tests/fixtures/scene/minimalist_clock --out tests/output/minimalist_render.png --size 1920x1080

# 3. Run a scene wallpaper LIVE behind your Windows desktop icons (Ctrl-C to exit)
cargo run --release -p frame-tools -- run-scene tests/fixtures/scene/java_programming --fps 30
# Or run any Steam Workshop scene directly (e.g. multi-layer Lofi Cabin or Stray Feline):
cargo run --release -p frame-tools -- run-scene "C:\Program Files (x86)\Steam\steamapps\workshop\content\431960\2447397404" --fps 30

# 4. Visual parity comparison against a Wallpaper Engine reference screenshot
cargo run --release -p frame-tools -- compare <we_reference.png> tests/output/java_render.png --diff-out tests/output/java_diff.png
```

### Checklist
- [ ] **Z-order behind icons**: `run-scene` renders the scene wallpaper cleanly **behind** clickable Windows desktop icons on Windows 11 24H2 (all monitors).
- [ ] **Colors & orientation**: Colors, aspect-ratio cover scaling, and vertical orientation match Wallpaper Engine (no upside-down textures, no washed-out double-gamma shift).
- [ ] **Efficiency (Task Manager)**: Verify `frame-tools.exe` stays on the **iGPU** (e.g., AMD Radeon 780M — dGPU at `0%`), low CPU (`< 1–2%`), and drops near `0%` GPU when a fullscreen app/game is active.
- [ ] **Mouse parallax & clean exit**: If testing a parallax-enabled scene, moving the mouse subtly shifts depth layers while desktop icons remain clickable; `Ctrl-C` restores the desktop cleanly with no leftover black window.
- [ ] **(Optional) Visual Parity Baseline**: Capture a clean static desktop screenshot from real Wallpaper Engine (with desktop icons temporarily hidden) of a static scene and run `frame-tools compare` to record baseline SSIM / PSNR.
