# Project Progress

## Current Phase
- **Milestone: Phase 4e (`frame-audio` WASAPI Loopback FFT + `frame-script` `rquickjs` SceneScript Runtime + `fontdue` `Text` Layers + Full Audio-Bar Shader Parity)** — Complete & Verified visually and via CI (`67/67` tests, `0` warnings) across `2447397404` (Lofi Cabin: live local clock `"13:35"` tilted on window pane + 27/27 effects + 2 particles), `3085606089` (Stray Feline: `9/9` effects / `15/15` passes / `0` skipped including live WASAPI `Simple_Audio_Bars`, 21-bone puppet + `"Head sway"` SceneScript, 2 text layers, 6 active scripts, `uses_audio=true`), and `1959836574` (11-particle Forest: `12/12` layers, `0` skipped, zero script/audio overhead). Awaiting owner's live desktop verification before starting the next phase.

## Completed
- **Phase 0**: Workspace skeleton (10 crates + `xtask`), governance docs, license audit, and research docs.
- **Phase 1**: Win32 RAII `frame-desktop-host` (24H2 Raised Desktop + classic WorkerW, multi-monitor, Per-Monitor V2 DPI, fullscreen + **maximized window** + battery + lock pause, async Raw Input cursor forwarding, Explorer restart recovery) + `frame-render` DX12 DirectComposition `LowPower` iGPU animated color MVP (`run-color`, verified live).
- **Phase 2**: `frame-scene` `project.json` + Steam VDF loader, `frame-video` thin LGPL-safe `libloading` `libmpv` D3D11VA zero-copy player (`run-video`, `bench-video`, verified live at 60 FPS).
- **Phase 3**: `frame-web` (`wry v0.58.2`, `ADR-009`), secure HTTPS custom protocol `https://frame.localhost/`, full WE Web JS API preload shim, `run-web` and `test-web-shim` (verified live).
- **Phase 4a**: Clean-room specs (`docs/formats/{pkg,tex,scene-json}.md`), `frame-pkg` (`PKGV####`, `TEXV*`/`TEXB0001–0004`, LZ4, BC1/BC2/BC3 + RGBA8/RG8/R8 + embedded codecs), `frame-scene` serde model with `unknown_fields` auditing, `pkg-extract`, `tex-to-png`, `scene-dump`.
- **Phase 4b (Stage S1 + S2 + Bugfixes)**:
  - Clean-room WE Shader -> Vulkan GLSL 450 -> `naga v31.0.1` -> WGSL translator (`441/464 = 95.0%` overall, **`441/458 = 96.3%` of all GLSL stock shaders**).
  - Layered `SceneAssetSource`, zero-copy hardware BC1/BC2/BC3 VRAM upload (`GpuTexture`), orthographic `SceneRenderer`, `compare` (PSNR/SSIM/p99/heatmap), `render-scene`, `run-scene`.
  - Verified live by owner: `pause_on_maximized` drops GPU usage to `0%` when maximizing Task Manager or any window.
- **Phase 4c (Stage S3 — Multi-Pass Effect Pipelines & Animated Effects)**:
  - `EffectDefinition` (`passes[]`, `bind[]`, `fbos[]`), inline WE shader JSON reflection (`"material"`, `"default"`, `"combo"`), zero-per-frame-allocation ping-pong & scaled FBO RTs, `_rt_FullFrameBuffer` composition layers, `ErrorScopeGuard` validation protection.
  - Verified live by owner on `java_programming`, `minimalist_clock`, and `3020594952` (`waterripple`).
- **Phase 4d (Stage S4 Particles + Stage S5 `.mdl` Puppet Mesh & Skeletal Animation)**:
  - **Stage S4**: Clean-room `docs/formats/particles.md`, `frame-scene::ParticleDefinition` / `ParticleInstanceOverride`, CPU particle simulator + single-draw-call instanced `wgpu` renderer (`crates/render/src/particles.rs`) supporting `sprite` & velocity-stretched `spritetrail`, `TEXS` spritesheet frame animation, `R8`/`RG88` texture channel swizzling, and exact `scene.json` z-order interleaving.
    - Verified visually on `2447397404` (2 particles: rain behind window frame + falling leaves) and `1959836574` (11 particles: light shafts, fog, fireflies, leaves, sparkles — `load=116.5 ms, render+save=32.4 ms`).
  - **Stage S5**: Clean-room `docs/formats/mdl.md`, `frame-pkg::MdlFile` (`MDLV0017`/`0019`/`0023`, `MDLS0002` with `default_local_poses`, `MDLA0005`), `crates/render/src/puppet.rs` (`PuppetRig` skeletal pose + additive/override `animationlayers` + timeline blend curve evaluator), GPU skinning (`SKINNING=1, BONECOUNT=N`, `g_Bones` `std140` `mat4x3`) in `SceneRenderer`, running layer effects in unskinned atlas space prior to the final skinned puppet mesh draw.
  - **Stage S4 + S5 Owner Visual Parity Fixes**:
    - Fixed `spritetrail` length formula (`p.size * clamp(speed * length, 1.0, max_length) * tex_aspect` matching WE `common_particles.h`), depth perspective scaling (`flags & 4`), steady-state rate capping (eliminating wave pulsing on `rainperspective` when `ov.count < 1`), `alpharandom` default `min = 0.0`, and `alphafade` default `fadeouttime = 0.5` (fixing overly bright forest fog).
    - Added generic HLSL->GLSL 450 compatibility rules in `we_shader.rs` (`mix(float, vecN, float)` overloads, `(a < b) * x -> float(a < b) * x`, `float x = texture(...) -> .r`, `vec3 fn(vec4)` wrapper overloads, `mul(mat3, vec3)` row-major matrix fix, VS `vec4` -> FS `vec2` varying width adapter, combo integer ternary `INVERT ? -> ((INVERT) != 0) ?`) + `g_TexelSize` + `projectlayer` composition recognition.
    - Verified visually & on live DX12 on `3085606089` (Stray Feline): **`effects=8 (14 passes), we_shaders=20, fallback=0`** (all visual post-processing effects including `bokeh_blur`, `ACES Tonemap`, `color_grading`, `sharpen_filter`, `lut_loader`, and `gradient_color` now run alongside elongated silky rain streaks and 21-bone GPU-skinned cat animation!).
- **Phase 4e (`frame-audio` WASAPI Loopback FFT + `frame-script` SceneScript + `Text` Layers + Particle/Shader Parity)**:
  - **Particle Visual Parity**: Aligned `in_ParticleSize = size * 0.5`, 50° vertical FOV perspective (`flags & 4`), and `spritetrail` velocity scaling (`raw_speed * speed_mult`) with Wallpaper Engine, visually restoring forest tones/leaf sizes/fireflies (`1959836574`) and snappy natural rain streaks (`3085606089`).
  - **`frame-audio` (WASAPI Loopback + 1024-pt Stereo FFT)**: Zero-allocation radix-2 FFT + Hann window + 64-band logarithmic stereo spectrum (`crates/audio/src/fft.rs`) + RAII Windows WASAPI loopback capture (`crates/audio/src/wasapi.rs`) with silent-buffer sleep & device-change reconnect. Auto-enabled only when `SceneRenderer::uses_audio()` or Web `supportsaudioprocessing` is true. Added `frame-tools probe-audio`.
  - **`frame-script` (Clean-Room WE SceneScript Runtime — `rquickjs v0.15.0`, resolving `PD-005`)**: Benchmarked `rquickjs v0.15.0` (`0.35 µs/call`, 5.2× faster, 4 crates) vs `boa_engine v0.22.0` (`1.85 µs/call`, ~150 crates). Implemented isolated per-property ES module factories with `WEMath`/`WEColor`/`WEVector`, `Vec2`/`Vec3`, `createScriptProperties()` + `scriptproperties` user-binding resolution, `engine.registerAudioBuffers()`, `engine.setTimeout`/`setInterval`, `new Date()` local time, and 32 MiB / 512 KiB / 50 ms infinite-loop sandbox guards.
  - **`Text` Layers (`crates/render/src/text.rs`, `fontdue v0.9.5`)**: Runtime font loading from `.pkg` / scene dir / Steam WE `assets/fonts/` / Windows system fonts, dirty-cached `Rgba8Unorm` GPU texture uploads (re-rasterizes only when string changes), wired into `SceneRenderer` with full transforms, alignment, and SceneScript support (`visible`, `alpha`, `color`, `origin`, `scale`, `angles`, `text`, and puppet `animationlayers[].blend`).
  - **WGSL Uniform Scalar Array Rewrite (`we_shader.rs`)**: Rewrote `std140` scalar/vec2 uniform arrays (`array<f32, N>` -> `array<vec4<f32>, N>` + `.x`/`.xy` reads) to satisfy WGSL's 16-byte uniform array stride rule, unlocking `Simple_Audio_Bars` on `3085606089` (**`9/9` effects, `15/15` passes, `0` skipped**).

## Next Up
1. Owner live desktop verification of Phase 4e (`probe-audio`, `2447397404` live clock, `3085606089` live WASAPI audio bars + cat puppet + SceneScript, `1959836574` forest, and `run-web` with live audio).
2. **Next Milestone (Phase 5 / Application Wallpapers + UI / Remaining Scene Features — after owner decision on `PD-006`)**:
   - **Windows SMTC (System Media Transport Controls) Media Integration**: Feed live playing track title/artist/playback state into SceneScript `mediaPropertiesChanged` / `mediaPlaybackChanged` and Web API `wallpaperRegisterMediaPropertiesListener` (so `3085606089` displays live Spotify/YouTube song artist & title!).
   - **Scene Sound Layers (`kind=Sound`)** & **Puppet `puppettexturechannels` (`Blink Texture`)** & **Dynamic Lights (`kind=Light`) / 3D Perspective Camera (`3477054430`)**.
   - **Application Wallpapers** & **Desktop GUI (`frame-ui`, `PD-006`: `egui` vs Tauri)**.

## Known Bugs & Open Risks
- **Still deferred to later stages (explicitly skipped & reported)**:
  - **Windows SMTC Media Integration**: Media scripts (`Artist Name`, `Media Title`) execute cleanly and stay cleanly hidden until live OS media metadata is wired.
  - **Sound layers (`kind=Sound`)**, **Dynamic lights (`kind=Light`)**, and **3D camera/perspective `.mdl` scenes** (e.g. `3477054430`).
  - **Puppet secondary channelmap pass (`puppettexturechannels`, e.g., `Cat 5_channelmap.json`)**: parsed into `MdlFile::submeshes[1]`, deferred until texture-channel blending pass is wired.
  - **SceneScript cross-layer references (`thisScene.getLayer(...)`) & effect pass uniform scripts (`constantshadervalues.*.script`)**: currently stubbed safely (`getLayer` returns `null`); per-layer and puppet-blend scripts run live.
