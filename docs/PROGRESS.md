# Project Progress

## Current Phase
- **Milestone: Phase 4b (Stage S1 WE Shader Translation + Stage S2 Static Layered Scene Renderer & Visual Parity Tools)** — Complete & Verified against real Steam WE stock shaders (440/458 = 96.1% GLSL pass rate) and real multi-layer Steam Workshop scenes on AMD Radeon 780M iGPU; awaiting owner's live desktop verification of `run-scene` and next milestone approval.

## Completed
- **Phase 0**: Workspace skeleton (10 crates + `xtask`), governance docs, license audit, and research docs.
- **Phase 1**: Win32 RAII `frame-desktop-host` (24H2 Raised Desktop + classic WorkerW, multi-monitor, Per-Monitor V2 DPI, fullscreen/battery/lock pause, async Raw Input cursor forwarding, Explorer restart recovery) + `frame-render` DX12 DirectComposition `LowPower` iGPU animated color MVP (`run-color`, verified live on owner's desktop).
- **Phase 2**: `frame-scene` `project.json` + Steam VDF loader, `frame-video` thin LGPL-safe `libloading` `libmpv` D3D11VA zero-copy player (`run-video`, `bench-video` verified live at 60 FPS with `vo=gpu-next` + `hwdec=d3d11va`, verified live on owner's desktop).
- **Phase 3**: `frame-web` (`wry v0.58.2`, `ADR-009`), secure HTTPS custom protocol `https://frame.localhost/`, full WE Web JS API preload shim (`wallpaperPropertyListener`, audio/media listeners, random-file IPC, mouse forwarding), `run-web` and `test-web-shim` (verified live on owner's desktop).
- **Phase 4a**:
  - Clean-room specs in `docs/formats/pkg.md`, `docs/formats/tex.md`, `docs/formats/scene-json.md`.
  - `frame-pkg`: `PKGV####` (`PKGV0001`–`PKGV0022`) parser & safe extractor, `TEXV*` / `TEXI0001` / `TEXB0001–0004` / `TEXS0001–0003` parser, LZ4 block decompression, clean-room BC1/BC2/BC3 (DXT1/DXT3/DXT5) + RGBA8888 + RG88 + R8 + embedded PNG/JPEG/GIF/WebP PNG export, verified on real Steam Workshop `.pkg`/`.tex` archives.
  - `frame-scene`: `scene.json`, `models/*.json`, `materials/*.json`, `effects[]`, `DynamicValue`, and Steam WE auto-detection (`auto_detect_wallpaper_engine_paths` + `resolve_we_assets_dir`).
  - CLI commands: `pkg-extract`, `tex-to-png`, `scene-dump`.
- **Phase 4b (Stage S1 + Stage S2)**:
  - **Stage S1**: Clean-room WE Shader Dialect -> Vulkan GLSL 450 -> `naga v31.0.1` -> WGSL translator (`crates/render/src/we_shader.rs`) with `#include` expansion, cross-stage merged `// [COMBO]` defaults, conditional preprocessing, `texSample2D*` call rewriting (avoiding `pp-rs` `##` limitation), `sample` keyword renaming, scalar-broadcast `pow`, stage-separated bind groups (`@group(0)` VS / `@group(1)` FS), varying location alignment, and exact `naga` IR `std140` uniform offset reflection. Audited across all 464 local WE stock shaders via `frame-tools shader-audit`: **440/458 (96.1%) GLSL pass rate** (`docs/research/shader-translation-audit.md`).
  - **Stage S2**:
    - Layered virtual asset resolver (`SceneAssetSource`: `scene.pkg` -> loose scene dir -> runtime user Steam WE `assets/`).
    - Zero-copy hardware BC1/BC2/BC3 VRAM texture uploader (`GpuTexture::from_tex_file` with `Features::TEXTURE_COMPRESSION_BC`, plus RGBA8/RG8/R8 and embedded codec fallback).
    - Multi-layer `SceneRenderer` (`crates/render/src/scene_renderer.rs`) supporting orthographic cover projection, `origin`/`scale`/`angles`/`alignment`, parent-child transforms, mouse parallax, alpha/additive/multiply/screen blending, reflected WE shaders (`genericimage2`, `genericimage4`, etc.), off-screen PNG export (`render-scene`), and live multi-monitor `Unorm` DX12 DirectComposition swapchains (`run-scene`).
    - Quantitative visual parity tool (`crates/render/src/compare.rs`, `frame-tools compare`): PSNR, 8×8 luma SSIM, MAE/RMSE, O(N) p99/max per-channel error, and 4× amplified diff PNG heatmap.
    - Verified visually on real Steam Workshop scenes (`java_programming`, `minimalist_clock`, `3020594952`, `2447397404` 5-layer Lofi cabin, `3085606089` 7-layer BC3 Stray Feline — 22–89 ms load, 16–33 ms render+save in `--release`).

## Next Up
1. Owner desktop verification of Phase 4b (`run-scene`, `render-scene`, `compare`) from `docs/MANUAL_TESTS.md`.
2. **Phase 4c (Stage S3: Multi-Pass Effect Pipelines + Render Target Ping-Pong + Composition Layers)** — execute `effects/*.json` passes (`_rt_FullFrameBuffer`, `_rt_imageLayerComposite_*`, `effects/shine`, `effects/foliagesway`, `effects/waterwaves`, `effects/blur`, ACES tonemap / LUT composition layers) and verify animated frames against Wallpaper Engine captures via `frame-tools compare`.
3. **Phase 4d (WASAPI `frame-audio` Loopback FFT + Stage S4 Particles / Stage S5 Puppet Warp / Stage S7 SceneScript)**.

## Known Bugs & Open Risks
- **Stage S2 deferred layer types (explicitly skipped & reported, never silently broken)**:
  - Multi-pass effects (`effects[]`), fullscreen composition/post-processing layers (`composelayer`, `_rt_FullFrameBuffer`, bloom/tonemap), particles (`kind=Particle`), text layers (`kind=Text`), dynamic lights (`kind=Light`), 3D `.mdl` mesh layers (`model` field), and SceneScript bindings are skipped cleanly in Stage S2 and listed in `SceneLoadReport::skipped_layers` until Stages S3–S7.
- **Remaining 18 GLSL stock shader failures (out of 458)**:
  - 4 shaders require engine-synthesized `#require LightingV1` (`PerformLighting_V1`, Stage S6).
  - 6 shaders use HLSL implicit vector truncation (`vec4` passed to `vec2` param or assigned to `vec2`); can be handled in Stage S3 if required by target effects.
  - 8 shaders are shadow-caster / editor / instanced-fur / puppet-channel utilities deferred to Stages S5/S6.
- **`.tex` formats not yet decoded**: `TEXB0004` embedded MP4 streams and uncommon GPU formats beyond `{0=RGBA8888, 4=DXT5, 6=DXT3, 7=DXT1, 8=RG88, 9=R8}` are explicitly reported as unsupported.
- **Web Audio & Media live feeds**: `frame-web` exposes `push_audio_spectrum` and `push_media_*`, ready to wire to `frame-audio` (WASAPI loopback FFT) and Windows SMTC once `frame-audio` is implemented.
