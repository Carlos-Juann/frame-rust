# Manual Test Checklists

Some behaviors cannot be reliably verified in headless or automated unit tests because they depend on the live Windows Desktop Window Manager (DWM), Explorer shell (`Progman`/`WorkerW`), physical monitors, GPU drivers, and a licensed local copy of Wallpaper Engine.

The project owner executes the relevant checklist at the end of each phase on a real Windows desktop and records Pass/Fail + OS build number.

---

## Test Environment Metadata (Fill Per Run)
- **Windows Version & Build** (`winver` / `Get-ComputerInfo`): _TBD_
- **GPU & Driver Version**: _TBD_
- **Monitor Topology** (count, resolutions, DPI scales, arrangement): _TBD_
- **Wallpaper Engine Installed Path**: _TBD_

---

## Phase 1: `desktop-host` MVP (Behind-Icons Window + Animated Color)
- [ ] **Z-Order behind icons**: Desktop icons are rendered clearly in front of the animated wallpaper window and remain clickable/draggable.
- [ ] **Windows 10 / 11 24H2 shell integrity**: `Win+D` (Show Desktop), `Alt+Tab`, Task View (`Win+Tab`), Start Menu, and Taskbar behave normally; wallpaper does not minimize on `Win+D` and does not appear in `Alt+Tab` or Taskbar.
- [ ] **Multi-monitor placement**: One window spawns per monitor, covering each monitor's exact bounds with no 1-pixel gaps, clipping, or misalignment (including monitors with negative virtual coordinates).
- [ ] **Mixed DPI scaling**: Moving/configuring monitors with different DPI scales (e.g., 100% + 125% or 150%) produces crisp full-coverage surfaces without blur or shrunk quadrants.
- [ ] **Monitor hotplug & display change**: Plugging/unplugging a monitor, changing resolution, or changing DPI scale cleanly updates or recreates wallpaper windows without crashes or orphaned windows.
- [ ] **Explorer restart recovery**: Killing and restarting `explorer.exe` via Task Manager triggers re-attachment behind desktop icons cleanly (no stuck topmost window, no leak).
- [ ] **Clean exit restoration**: Exiting the process leaves the Windows desktop wallpaper intact (or cleanly redrawn via `SystemParametersInfoW` / desktop refresh) with no frozen residual frame stuck behind icons.
- [ ] **Mouse input forwarding**: Moving the mouse over empty desktop space updates the wallpaper (e.g., color/cursor indicator responds) while icon clicks, marquee selection, and right-click desktop context menu still work normally.
- [ ] **Fullscreen pause**: Launching a borderless or exclusive fullscreen game/app pauses rendering (GPU/CPU usage drops to ~0%); leaving fullscreen resumes smoothly.
- [ ] **Battery saver / power state** (if on laptop): Enabling Battery Saver pauses rendering; disabling resumes.
- [ ] **Idle resource budget**: Measure CPU % and GPU % in Task Manager while running vs paused.

## Phase 2: Video Wallpaper (`frame-video`)
- [ ] Hardware-accelerated playback (D3D11VA/DXVA2) verified via low CPU usage and active Video Decode engine in Task Manager.
- [ ] Seamless looping with no visible black flash or frame stutter at loop boundary.
- [ ] Scaling modes (`fill`, `fit`, `stretch`, `center`) match Wallpaper Engine behavior on ultrawide / non-16:9 monitors.
- [ ] Audio mute/volume works and automatically mutes/pauses when fullscreen app runs.
- [ ] Multi-monitor independent video playback (different video per monitor) stays smooth.

## Phase 3: Web & Application Wallpapers (`frame-web`)
- [ ] Local HTML/JS wallpaper loads in WebView2 behind desktop icons with no white flash on startup.
- [ ] `window.wallpaperPropertyListener` receives initial properties and live updates from settings UI.
- [ ] `window.wallpaperRegisterAudioListener` receives live 128-value spectrum data reacting to desktop audio.
- [ ] Mouse move/click forwarding reaches web content when interacting with empty desktop space.

## Phase 4+: Scene Wallpapers (`frame-pkg`, `frame-scene`, `frame-render`, `frame-script`)
- [ ] Visual parity check: Capture reference frames from real Wallpaper Engine and compare against `frame-rust` using `frame-tools compare` (PSNR / SSIM / perceptual diff within agreed thresholds).
- [ ] Verify default WE shaders/effects load strictly from user's local Steam WE installation path (and fail gracefully with a clear message if path is missing).
- [ ] Verify GPU device lost recovery (e.g., GPU driver reset via `Win+Ctrl+Shift+B`) recreates swapchain/pipelines without crashing.
