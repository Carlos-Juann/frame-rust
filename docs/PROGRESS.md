# Project Progress

## Current Phase
- **Milestone: Phase 4a (`.pkg`/`.tex`/`scene.json`) + Phase 3 (Web Wallpaper)** — Code Complete & Verified on Synthetic Fixtures + Live WebView2 (`test-web-shim`); awaiting real local fixtures under `tests/fixtures/scene/` and `tests/fixtures/web/` (and Phase 1/2 manual feedback).

## Completed
- **Phase 0**: Workspace skeleton (10 crates + `xtask`), governance docs, license audit, and research docs.
- **Phase 1**: Win32 RAII `frame-desktop-host` (24H2 Raised Desktop + classic WorkerW, multi-monitor, Per-Monitor V2 DPI, fullscreen/battery/lock pause, async Raw Input cursor forwarding, Explorer restart recovery) + `frame-render` DX12 DirectComposition `LowPower` iGPU animated color MVP (`run-color`, verified on Windows 11 Build 26200).
- **Phase 2**: `frame-scene` `project.json` + Steam VDF loader, `frame-video` thin LGPL-safe `libloading` `libmpv` D3D11VA zero-copy player (`run-video`, `bench-video`).
- **Phase 4a**:
  - Clean-room specs written in `docs/formats/pkg.md`, `docs/formats/tex.md`, `docs/formats/scene-json.md`.
  - Implemented `frame-pkg`: `PKGV0001`/`PKGV0002` parser & safe extractor, `TEXV0001–0005` / `TEXI0001` / `TEXB0001–0004` / `TEXS0001–0003` parser, LZ4 block decompression (`lz4_flex`), clean-room BC1/BC2/BC3 (DXT1/DXT3/DXT5) + RGBA8888 + RG88 + R8 + embedded PNG/JPEG/GIF/WebP PNG export, with explicit `UnsupportedTexFormat` & unknown flag reporting.
  - Implemented `frame-scene`: `scene.json`, `models/*.json`, `materials/*.json`, `effects[]`, and `DynamicValue` (literal/user/script/animation) serde models with strict `unknown_fields` auditing.
  - Added `frame-tools pkg-extract`, `tex-to-png`, and `scene-dump` CLI commands (verified end-to-end on synthetic `.pkg`/`.tex`/`scene.json`).
- **Phase 3**:
  - Chose `wry v0.58.2` (`ADR-009`), implemented `frame-web` with secure local HTTPS custom protocol (`https://frame.localhost/`), full WE Web JS API preload shim (`wallpaperPropertyListener`, `wallpaperRegisterAudioListener`, `wallpaperRegisterMedia*Listener`, `wallpaperRequestRandomFileForProperty`, `getUserMedia` block), pause/visibility toggle, and mouse-move forwarding.
  - Added `frame-tools run-web` and `test-web-shim`; verified live WebView2 + WE API IPC round-trip on Windows 11 Build 26200 (`dom_ready=true, random_file_ipc=true, pushed_audio_and_media=true`).

## Next Up
1. Address any bugs/findings from the owner's Phase 1/2 real desktop & video tests (highest priority once received).
2. Run `pkg-extract`, `tex-to-png`, `scene-dump`, and `run-web` against the owner's real fixtures once placed under `tests/fixtures/scene/` and `tests/fixtures/web/`, fixing any real-world format edge cases immediately.
3. Proceed to **Phase 4b (Stage S1: WE Shader -> `naga`/`wgpu` translation prototype)** and **WASAPI `frame-audio` loopback FFT** after approval.

## Known Bugs & Open Risks
- **`tests/fixtures/scene/` and `tests/fixtures/web/` were empty** during this session (only `README.md` present), so real Steam Workshop `.pkg`/`.tex`/`scene.json` and real Workshop web wallpaper edge cases have not been exercised yet.
- **`.tex` formats not yet decoded to PNG**: `TEXB0004` embedded MP4 streams and GPU formats beyond `{0=RGBA8888, 4=DXT5, 6=DXT3, 7=DXT1, 8=RG88, 9=R8}` (e.g., BC7/ETC2/HDR float formats) are parsed and explicitly flagged as unsupported until encountered in real fixtures.
- **Live WebView2 on 24H2 `Progman` child style**: `test-web-shim` ran cleanly on `Synthetic24h2Host` with `WS_EX_LAYERED`; real live `Progman` Z-order behind desktop icons needs confirmation via `docs/MANUAL_TESTS.md` (with `--child-style dcomp` as fallback option).
- **Web Audio & Media live feeds**: `frame-web` exposes `push_audio_spectrum` and `push_media_*`, ready to wire to `frame-audio` (WASAPI loopback FFT) and Windows SMTC (`GlobalSystemMediaTransportControls`) in the audio/media step.
