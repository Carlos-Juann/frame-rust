# Project Progress

## Current Phase
- **Milestone: Phase 4b Bugfixes + Phase 4c (Stage S3 Multi-Pass Effect Pipelines, Ping-Pong Render Targets & Animated Effects)** — Complete & Verified live against 5 real Steam Workshop scenes (`java_programming`, `minimalist_clock`, `2447397404` 27/27 effects, `3020594952` `waterripple`, `3085606089`); awaiting owner's live desktop verification of animated scenes & maximize-pause GPU drop.

## Completed
- **Phase 0**: Workspace skeleton (10 crates + `xtask`), governance docs, license audit, and research docs.
- **Phase 1**: Win32 RAII `frame-desktop-host` (24H2 Raised Desktop + classic WorkerW, multi-monitor, Per-Monitor V2 DPI, fullscreen + **maximized window** + battery + lock pause, async Raw Input cursor forwarding, Explorer restart recovery) + `frame-render` DX12 DirectComposition `LowPower` iGPU animated color MVP (`run-color`, verified live).
- **Phase 2**: `frame-scene` `project.json` + Steam VDF loader, `frame-video` thin LGPL-safe `libloading` `libmpv` D3D11VA zero-copy player (`run-video`, `bench-video`, verified live at 60 FPS).
- **Phase 3**: `frame-web` (`wry v0.58.2`, `ADR-009`), secure HTTPS custom protocol `https://frame.localhost/`, full WE Web JS API preload shim, `run-web` and `test-web-shim` (verified live).
- **Phase 4a**: Clean-room specs (`docs/formats/{pkg,tex,scene-json}.md`), `frame-pkg` (`PKGV####`, `TEXV*`/`TEXB0001–0004`, LZ4, BC1/BC2/BC3 + RGBA8/RG8/R8 + embedded codecs), `frame-scene` serde model with `unknown_fields` auditing, `pkg-extract`, `tex-to-png`, `scene-dump`.
- **Phase 4b (Stage S1 + S2 + Bugfixes)**:
  - Clean-room WE Shader -> Vulkan GLSL 450 -> `naga v31.0.1` -> WGSL translator (`441/464 = 95.0%` overall, **`441/458 = 96.3%` of all GLSL stock shaders**).
  - Layered `SceneAssetSource`, zero-copy hardware BC1/BC2/BC3 VRAM upload (`GpuTexture`), orthographic `SceneRenderer`, `compare` (PSNR/SSIM/p99/heatmap), `render-scene`, `run-scene`.
  - **Owner Feedback Fixes**:
    - Added `pause_on_maximized: true` (`IsZoomed` + `work_area` scan via `EnumWindows`) in `frame-desktop-host` so maximizing Task Manager or any window drops GPU usage to `0%`.
    - Fixed `UserPropertyBinding` (`String` or `{ name, condition }`) and `project.json` default property evaluation so hidden conditional layers (e.g. `Improved` and hidden `Solid` layers in `3085606089`) are no longer drawn.
- **Phase 4c (Stage S3 — Multi-Pass Effect Pipelines & Animated Effects)**:
  - Parsed `effects/*.json` (`EffectDefinition`, `passes[]`, `bind[]`, `fbos[]`) in `frame-scene`.
  - Reflected inline WE shader JSON annotations (`"material"`, `"default"`, `"combo"`) in `we_shader.rs` + handled unmatched unused FS varyings (`waterripple`, `waterflow`) and mixed `max`/`min` overloads (`pulse`, `nitro`).
  - Built zero-per-frame-allocation ping-pong + scaled FBO render target pipeline and fullscreen composition layer (`_rt_FullFrameBuffer`) support in `SceneRenderer`, guarded with `wgpu` validation error scopes (`ErrorScopeGuard`) so invalid Workshop shaders skip cleanly without panicking.
  - **Empirically Verified Animated Motion (`t=0.0` vs `t=2.0`, `--release`, AMD Radeon 780M)**:
    - `java_programming` (`effects/shine`, 5 passes, 2 half-res FBOs): `loaded=1, passes=5, skipped=0`, `Max diff=51/255`.
    - `minimalist_clock` (`effects/foliagesway`): `loaded=1, passes=1, skipped=0`, `Max diff=214/255, p99=62`.
    - `2447397404` (5-layer Lofi Cabin): **`loaded=27, passes=27, skipped=0` (100%)**, `Max diff=128/255`.
    - `3020594952` (Enchanted Forest `effects/waterripple`): `loaded=1, passes=1, skipped=0`, `Max diff=161/255` (masked cleanly to the lake!).
    - `3085606089` (Stray Feline): `loaded=4, passes=4`, `bc_direct=4`, conditional hidden layers skipped cleanly, zero panics.

## Next Up
1. Owner live desktop verification of animated scenes (`run-scene`) and maximized-window GPU pause (`Task Manager` maximized -> `0%` GPU).
2. **Stage S4 (Particle Systems)** & **Stage S5 (`.mdl` Puppet Mesh & Skeletal Warp — needed for `3085606089` Stray Feline ears/eyes/whiskers animation)**, followed by **WASAPI `frame-audio` Loopback FFT** and **Stage S7 SceneScript**.

## Known Bugs & Open Risks
- **Still deferred to later stages (explicitly skipped & reported)**:
  - **Particles (`kind=Particle`)**: e.g., `Rain perspective`, `Leaves`, `Fireflies` -> **Stage S4**.
  - **Puppet Meshes (`.mdl` files, e.g., `models/Cat 5_puppet.mdl` in `3085606089`)**: Puppet sprite-atlas textures currently render onto a flat quad until `.mdl` triangle mesh + bone skinning is implemented in **Stage S5**.
  - **Text layers (`kind=Text`)**, **Dynamic lights (`kind=Light`)**, **3D `.mdl` objects**, and **SceneScript** -> **Stages S5–S7**.
- **Third-party Workshop HLSL quirks**: Some community Workshop shaders (e.g., `Simple_Audio_Bars`, `bokeh_blur`, `sharpen_filter` using `bool * float` or `float x = texture(...)` implicit truncation) are caught safely by `naga` / `wgpu` validation error scopes and reported in `effects_skipped` without crashing.
