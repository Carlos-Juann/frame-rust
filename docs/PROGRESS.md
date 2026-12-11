# Project Progress

## Current Phase
- **Phase 0: Research & Scaffolding** — Complete (awaiting owner review & Phase 1 approval)

## Completed
- **Phase 0 / Step A**: Initialized Git repository on `main`; created Cargo workspace with 10 domain crates (`frame-desktop-host`, `frame-pkg`, `frame-scene`, `frame-render`, `frame-script`, `frame-web`, `frame-video`, `frame-audio`, `frame-ui`, `frame-tools`) and `xtask` (`cargo xtask ci`); added `rust-toolchain.toml`, `.gitignore` (excluding proprietary fixtures/assets), `.cargo/config.toml`, `AGENTS.md`, `DECISIONS.md`, `docs/PROGRESS.md`, `docs/MANUAL_TESTS.md`, `docs/formats/README.md`, and `tests/fixtures/README.md`.
- **Phase 0 / Step B**: Wrote `docs/research/desktop-embedding.md` covering Windows 10 & Windows 11 24H2 (`Raised Desktop` / `Progman` + `WS_EX_NOREDIRECTIONBITMAP` + `SHELLDLL_DefView` / `WorkerW`), multi-monitor coordinate mapping, `PerMonitorV2` DPI, Raw Input forwarding, fullscreen/battery-saver pausing, and fallback strategy.
- **Phase 0 / Step C**: Wrote `docs/research/we-content-types.md` covering Steam AppID `431960` disk layout, Windows registry + `libraryfolders.vdf` discovery, all 4 wallpaper types, `project.json` property schema, and WE's official Web Wallpaper JS API.
- **Phase 0 / Step D**: Wrote `docs/research/reference-implementations.md` and `docs/research/licenses.md` auditing `linux-wallpaperengine` (GPL-3.0), `RePKG` (MIT), and `Lively Wallpaper` (GPL-3.0), clean-room boundaries, and mapping `linux-wallpaperengine`'s render pipeline onto our Rust crates.
- **Phase 0 / Step E**: Wrote `docs/research/scene-roadmap.md` with risk-ordered scene stages (`S0`–`S7`), relative effort estimates, and quantitative visual parity verification against real Wallpaper Engine (PSNR/SSIM/p99 + diff heatmap).
- **Phase 0 / Step F**: Wrote `docs/research/test-strategy.md` detailing autonomous tests, manual verification split, and exact `tests/fixtures/` layout needed from the owner.

## Next Up (Requires Owner Approval)
- **Phase 1: `desktop-host` MVP** — Embed one window per monitor behind desktop icons (supporting both Windows 11 24H2 Raised Desktop and classic WorkerW), Per-Monitor V2 DPI, multi-monitor coordinate mapping, monitor hotplug / Explorer restart handling, fullscreen + battery saver pause, basic mouse move forwarding, rendering an animated color via `wgpu` (or minimal surface), verified on the owner's real desktop via `docs/MANUAL_TESTS.md`.
- **Phase 2: Video Wallpaper (`frame-video`)** — Hardware-accelerated looping video playback via `libmpv` hosted inside `frame-desktop-host`, with scaling modes, audio mute/volume, and fullscreen auto-pause.

## Known Bugs & Open Risks
- No feature code implemented yet.
- **Windows 11 24H2 + `wgpu` swapchain interaction**: Need to empirically verify in Phase 1 whether `WS_EX_LAYERED` + `wgpu` HWND swapchain works cleanly under `Progman` on 24H2, or if DirectComposition (`CreateSwapChainForComposition`) is required.
- **`libmpv` licensing & packaging (Phase 2)**: Many Windows `libmpv` prebuilts enable GPL codecs/filters, and the `libmpv2` crate is LGPL-2.1; requires owner decision before Phase 2.
- **WE shader translation to `naga`/`wgpu` (Phase 4+)**: Highest technical risk in the project; scheduled as Stage S1 right after `.pkg`/`.tex` parsing.
