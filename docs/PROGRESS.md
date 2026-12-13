# Project Progress

## Current Phase
- **Milestone: Phase 4d (Stage S4 Particle Systems + Stage S5 `.mdl` Puppet Mesh & Skeletal Animation)** — Complete & Verified visually and live on AMD Radeon 780M iGPU across `2447397404` (Lofi Cabin: 27 effects + rain & leaves particles), `1959836574` (11-particle Forest: light shafts, fog, fireflies, leaves), and `3085606089` (Stray Feline: 21-bone `.mdl` puppet assembly + blinking/ear/breathing/head-sway animation + `iris`/`foliagesway` effects + rain particles). Awaiting owner's live desktop verification before starting Phase 4e.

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
    - Verified visually & on live DX12 on `3085606089` (Stray Feline: `Cat 5_puppet.mdl`, 21 bones, 11 animation clips, `genericimage4` with `fallback=0`, `puppets=1`, `particles=2`, `effects=4`; cat assembled cleanly with blinking eyelids, ear twitches, whisker sway, breathing, head sway, and steady rain; `55 frames in 2.05s` @ 30 FPS on AMD Radeon 780M iGPU).

## Next Up
1. Owner live desktop verification of Phase 4d scenes (`2447397404`, `1959836574`, and `3085606089` Stray Feline).
2. **Phase 4e (Next Milestone — after owner feedback)**:
   - **WASAPI Loopback Audio Capture + FFT (`frame-audio`)** exposing WE's 128-band stereo spectrum to both Web wallpapers (`wallpaperRegisterAudioListener`) and Scene shaders/effects.
   - **Stage S7 SceneScript (`frame-script`)** (`boa_engine` vs `rquickjs` short benchmark -> `DECISIONS.md`) + **Text layers (`kind=Text`)** + **Puppet `puppettexturechannels` (`Blink Texture`) & Workshop HLSL shader compatibility fixes** (`bool * float`, `float = texture(...)` implicit `.r`).

## Known Bugs & Open Risks
- **Still deferred to later stages (explicitly skipped & reported)**:
  - **Text layers (`kind=Text`)**, **Dynamic lights (`kind=Light`)**, **3D camera/perspective `.mdl` scenes** (e.g. `3477054430`), **SceneScript**, and **WASAPI Audio FFT** -> Phase 4e+.
  - **Puppet secondary channelmap pass (`puppettexturechannels`, e.g., `Cat 5_channelmap.json`)**: parsed into `MdlFile::submeshes[1]`, deferred until texture-channel blending pass is wired.
- **Third-party Workshop HLSL quirks**: Some community Workshop shaders (e.g., `Simple_Audio_Bars`, `bokeh_blur` `bool * float`, `sharpen_filter` `float mask = texture(...)`, `color_grading` `mix` overload) are caught safely by `naga` / `wgpu` validation error scopes and reported in `effects_skipped` without crashing.
