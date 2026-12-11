# Project Progress

## Current Phase
- **Milestone: Phase 1 + Phase 2** — Implementation Complete (awaiting owner live desktop verification & external `libmpv-2.dll` + video fixture for live Phase 2 benchmark)

## Completed
- **Phase 0**: Cargo workspace scaffolding (10 crates + `xtask`), governance docs (`AGENTS.md`, `DECISIONS.md`, `docs/PROGRESS.md`, `docs/MANUAL_TESTS.md`), and all 6 research documents (`licenses.md`, `desktop-embedding.md`, `we-content-types.md`, `reference-implementations.md`, `scene-roadmap.md`, `test-strategy.md`).
- **Phase 1 — 24H2 Embedding & `wgpu` De-Risk**:
  - Built Win32 RAII layer (`OwnedHwnd`, `WindowClassGuard`, `OwnedWindowDc`, `OwnedBrush`, `WtsSessionNotifyGuard`, `PowerNotifyGuard`), Per-Monitor V2 DPI, multi-monitor enumeration & negative-coordinate `MapWindowPoints` mapping, dual-path Windows 11 24H2 `Raised Desktop` + classic `WorkerW` probing, and `Synthetic24h2Host`.
  - Ran empirical 5-case swapchain matrix (`frame-tools bench-wgpu-24h2`) on Windows 11 Build 26200 + AMD Radeon 780M iGPU; verified `DX12 DxgiFromVisual` (DirectComposition) + `WS_EX_NOREDIRECTIONBITMAP` + `PowerPreference::LowPower` (keeps RTX 4070 asleep!). Recorded findings in `docs/research/24h2-wgpu-experiment.md` and `DECISIONS.md` (`ADR-007`).
- **Phase 1 — Full Multi-Monitor Host & Animated Color MVP**:
  - Implemented per-monitor fullscreen detection (`DWMWA_EXTENDED_FRAME_BOUNDS` + `DWMWA_CLOAKED` + `SHQueryUserNotificationState`), Battery Saver (`GetSystemPowerStatus` + `GUID_POWER_SAVING_STATUS`), session lock (`WTSRegisterSessionNotification`), async Raw Input cursor forwarding (`RIDEV_INPUTSINK`), Explorer restart recovery (`TaskbarCreated`), hotplug reconciliation (`WM_DISPLAYCHANGE`/`WM_DPICHANGED`), `DeviceLost` recovery, and kernel-sleep frame pacing (`MsgWaitForMultipleObjectsEx`).
  - Added `frame-tools run-color` and verified end-to-end (`run-color --synthetic --seconds 2 --fps 30` -> 51 frames cleanly rendered & restored).
- **Phase 2 — Video Wallpaper (`frame-scene` + `frame-video` + `frame-tools`)**:
  - Implemented clean-room `project.json` loader (case-insensitive `WallpaperType`, path-traversal protection) and Steam `libraryfolders.vdf` parser in `frame-scene`.
  - Implemented MIT/Apache-2.0 thin dynamic `libloading` FFI wrapper for `libmpv` API v2.x (`crates/video/src/mpv_ffi.rs`), zero-copy D3D11VA `VideoPlayer` (`vo=gpu-next`, `gpu-api=d3d11`, `hwdec=d3d11va`, `d3d11va-zero-copy=yes`), scaling modes (`fill`/`fit`/`stretch`/`center`), and runtime stats telemetry (`hwdec-current`, FPS, dropped frames).
  - Wired `frame-tools run-video` (multi-monitor independent playback + per-monitor fullscreen/battery pause + hotplug) and `frame-tools bench-video`.
  - Documented `libmpv` Windows design in `docs/research/libmpv-windows-design.md` and `DECISIONS.md` (`ADR-008`).

## Next Up (Requires Owner Input / Manual Desktop Run)
1. Owner executes Phase 1 commands from `docs/MANUAL_TESTS.md` (`probe-desktop`, `test-gdi-embed`, `run-color`) on live Windows desktop and confirms Z-order behind icons, multi-monitor, DPI, and fullscreen pause.
2. Owner places an LGPL-2.1 `libmpv-2.dll` in `third_party/mpv/libmpv-2.dll` and a small video fixture in `tests/fixtures/video/sample_video/`, then runs `bench-video` and `run-video` (or lets agent run `bench-video` once files are placed).
3. After Milestone sign-off -> plan & get approval for **Phase 3 (Web & Application Wallpapers)** or **Phase 4 (`.pkg` / `.tex` + Scene Roadmap Stage S0/S1)**.

## Known Bugs & Open Risks
- **Sandboxed agent desktop isolation**: Agent commands run on a non-interactive desktop (`EnumWindows` sees 4 windows), so live Explorer `Progman` Z-order behind real desktop icons could only be verified structurally via `Synthetic24h2Host` and requires owner confirmation via `docs/MANUAL_TESTS.md`.
- **Live `libmpv` playback unexecuted**: No `libmpv-2.dll` or `.mp4` fixture exists on disk yet; `frame-video` is unit-tested and compiled cleanly, but live D3D11VA playback and `bench-video` measurements are pending those two files.
- **24H2 `mpv` `wid` child-style edge case**: Need live verification whether `mpv` `wid` on 24H2 prefers `--child-style dcomp` (`WS_EX_NOREDIRECTIONBITMAP`) or `--child-style layered` (`WS_EX_LAYERED`) when hosted under live Explorer `Progman`.
