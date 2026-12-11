# AGENTS.md — Project Rules & Working Agreements

Read this file at the start of every session before writing code or making architectural decisions.

## 1. Mission
Build a Windows 10/11 live-wallpaper engine in Rust (`frame-rust`) targeting behavioral parity with Wallpaper Engine (WE) across:
1. Video / image wallpapers
2. Web wallpapers (HTML/JS with WE's documented Web API)
3. Application wallpapers
4. Scene wallpapers (`.pkg` / `.tex` / `scene.json`, layers, multi-pass effect shaders, particles, puppet warp, lighting, SceneScript, audio reactivity)

Parity is verified by comparing rendered output against real Wallpaper Engine, never assumed.

## 2. Hard Legal & Safety Rules
- **Clean-room format implementation**: You may read public documentation and community projects (RePKG, `linux-wallpaperengine`, Lively Wallpaper, `docs.wallpaperengine.io`) to understand formats and techniques. **Do NOT copy or translate code from GPL projects** (`linux-wallpaperengine` is GPL-3.0). Always write format notes in your own words under `docs/formats/`, then implement strictly from those notes. Check every reference project's license before relying on it and record findings in `docs/research/licenses.md`.
- **No bundled WE assets**: Never bundle, copy into git, or redistribute Wallpaper Engine's assets, shaders, or default effects. Load them at runtime from the user's own WE installation (Steam library auto-detection + manual override). Keep `/tests/fixtures/*` gitignored.
- **No binary disassembly or patching**: Do not disassemble, decompile, or patch WE binaries. If you think it is required for something, stop, ask the owner, explain why, and list alternatives.
- **Unsafe & Win32 hygiene**:
  - Every `unsafe` block must have a `// SAFETY:` comment (enforced by workspace lint `clippy::undocumented_unsafe_blocks = "deny"` and `unsafe_op_in_unsafe_fn = "deny"`).
  - Wrap Win32 and COM handles in RAII types (`Drop`) so resources cannot leak.
- **Dependencies**:
  - Always add crates using `cargo add`.
  - Check current versions and APIs on `docs.rs` before writing code; never write crate API calls from memory.
  - Prefer well-maintained crates and log every non-trivial dependency choice in `DECISIONS.md`.
- **Verification honesty**: Never claim something works unless you actually ran it. Always report the exact commands executed and their observed output.

## 3. Architecture & Cross-Cutting Requirements
Cargo workspace crates (`crates/*`):
- `frame-desktop-host` (`crates/desktop-host`): per-monitor window embedding behind desktop icons (Progman/WorkerW), Windows 11 24H2 compatibility, DPI, monitor hotplug, mouse/keyboard forwarding.
- `frame-pkg` (`crates/pkg`): `.pkg` archive and `.tex` texture parser.
- `frame-scene` (`crates/scene`): serde data model for `project.json`, `scene.json`, materials, effects, particles, puppets.
- `frame-render` (`crates/render`): `wgpu` rendering pipeline, multi-pass effects, render targets, WE shader translation via `naga`.
- `frame-script` (`crates/script`): SceneScript JS runtime (`boa_engine` vs `rquickjs` benchmarked before choosing).
- `frame-web` (`crates/web`): WebView2 host + WE Web API compatibility shim.
- `frame-video` (`crates/video`): `libmpv` hardware-accelerated playback.
- `frame-audio` (`crates/audio`): WASAPI loopback capture + FFT in WE's audio array layout.
- `frame-ui` (`crates/ui`): library, settings, per-wallpaper property editor (`egui` vs Tauri decided later).
- `frame-tools` (`crates/tools`): debugging CLIs (`pkg extract`, `tex to png`, `scene dump`, `frame compare`).
- `xtask` (`xtask/`): CI automation (`cargo xtask ci`, `fmt`, `clippy`, `test`).

Design for these cross-cutting requirements from day one:
- Multi-monitor layouts (mixed resolutions, mixed DPI, negative coordinates, hotplug/display change).
- Per-monitor DPI awareness (`PerMonitorV2`).
- Pause/throttle when a fullscreen app/game is active or Windows Battery Saver is enabled.
- Low idle CPU/GPU usage.
- Graceful recovery when the GPU device is lost (`DXGI_ERROR_DEVICE_REMOVED` / `wgpu` surface loss).

## 4. Workflow Discipline
- **One phase per session**: Never start a later phase on your own.
- **Plan before coding**: Before writing code for any phase, present a short plan and wait for owner approval.
- **Mandatory quality gates after every step**:
  1. `cargo fmt --all` (and verify with `cargo fmt --all -- --check`)
  2. `cargo clippy --workspace --all-targets -- -D warnings`
  3. `cargo test --workspace`
  (Shortcut: `cargo xtask ci` runs fmt-check, clippy, and test.)
  A step is **not complete** while any of these fail.
- **Commit after each working step** with a clear, descriptive commit message.
- **Keep living docs updated**:
  - `AGENTS.md` (this file)
  - `docs/PROGRESS.md` (done / next / known bugs)
  - `DECISIONS.md` (architectural and dependency choices with rationale)
  - `docs/MANUAL_TESTS.md` (checklists for human desktop verification)
- **Resolve uncertainty empirically**: If unsure about a format or Win32/API behavior, say so and run a small experiment or unit test rather than guessing.
- **Owner decisions**: For scope changes, licensing-sensitive dependencies, or UI framework choices, present 2–3 options with a clear recommendation and wait for the owner's decision.
- **Language**: Reply to the owner in **Turkish**. Write all code, comments, commit messages, and documentation in **English**.
