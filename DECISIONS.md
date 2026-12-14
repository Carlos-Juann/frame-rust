# Architecture & Dependency Decisions

Record every non-trivial architectural, tooling, or dependency choice here with date, status, alternatives considered, and rationale.

---

## ADR-001: Cargo Workspace Layout & Crate Naming
- **Date**: 2026-12-11
- **Status**: Accepted (Phase 0)
- **Decision**: Organize crates under `crates/<role>` with `frame-` package prefixes (`frame-desktop-host`, `frame-pkg`, `frame-scene`, `frame-render`, `frame-script`, `frame-web`, `frame-video`, `frame-audio`, `frame-ui`, `frame-tools`), plus a root `xtask` crate for workspace automation.
- **Rationale**:
  - Avoids crate-name collisions with external crates on crates.io (e.g., `render`, `audio`, `video`, `ui`, `web`, `pkg`).
  - Keeps folder names directly aligned with the architectural modules (`crates/desktop-host`, `crates/pkg`, etc.).
  - Enables workspace-wide lints (`unsafe_op_in_unsafe_fn = "deny"`, `clippy::undocumented_unsafe_blocks = "deny"`) to enforce Win32 safety rules automatically.
- **Alternatives Considered**: Unprefixed crate names (`pkg`, `web`, `ui`) — higher risk of namespace friction when adding external crates.

## ADR-002: Zero-Dependency `xtask` Instead of Requiring `just`
- **Date**: 2026-12-11
- **Status**: Accepted (Phase 0)
- **Decision**: Use the Cargo `xtask` pattern (`.cargo/config.toml` alias `cargo xtask <cmd>`) with only `std` to expose `fmt`, `fmt-check`, `clippy`, `test`, and `ci` commands.
- **Rationale**: `just` is not preinstalled on the development machine, whereas `cargo` is always present. `cargo xtask ci` runs identically in local Windows PowerShell and CI without extra tooling.
- **Alternatives Considered**: `justfile` (requires external `just` binary) or PowerShell scripts (less idiomatic in Rust workspaces).

## ADR-003: Runtime Loading of Wallpaper Engine Default Assets & Shaders
- **Date**: 2026-12-11
- **Status**: Accepted (Policy — Owner Requirement)
- **Decision**: Never bundle or redistribute Wallpaper Engine's stock assets, default shaders, or built-in effects. Resolve them at runtime from the user's own Steam installation of Wallpaper Engine (auto-detected via Steam registry + `libraryfolders.vdf`, with a manual path override in config).
- **Long-Term Note**: Writing clean-room replacement default effects/shaders so the engine can render scenes even without a local WE installation is explicitly deferred to a future milestone. Do not implement replacement shaders now.

## ADR-004: Rust Toolchain Channel & Edition
- **Date**: 2026-12-11
- **Status**: Accepted (Phase 0; open to owner preference on exact version pinning)
- **Decision**: Use Rust Edition 2024 (`resolver = "3"`) with `rust-toolchain.toml` set to `channel = "stable"` (verified on `rustc 1.100.1`, `x86_64-pc-windows-msvc`).
- **Rationale**: Matches the locally installed stable toolchain without forcing an extra toolchain download, while guaranteeing `rustfmt` and `clippy` components are installed.

## ADR-005: Project License (`MIT OR Apache-2.0`)
- **Date**: 2026-12-11
- **Status**: Accepted (Owner Decision)
- **Decision**: Dual-license `frame-rust` under `MIT OR Apache-2.0`.
- **Rationale**: Standard permissive Rust ecosystem license; avoids copyleft restrictions while preserving clean-room compliance.

## ADR-006: Win32 Bindings (`windows` v0.101.0) & Custom HWND RAII Layer
- **Date**: 2026-12-11
- **Status**: Accepted (Owner Decision + Phase 1)
- **Decision**: Use Microsoft's official `windows` crate with minimal feature flags and custom RAII wrappers (`OwnedHwnd`, `WindowClassGuard`, `OwnedWindowDc`, `OwnedBrush`, `WtsSessionNotifyGuard`, `PowerNotifyGuard`) in `frame-desktop-host` instead of `winit`.
- **Rationale**: Embedding child windows inside Explorer's `Progman`/`WorkerW` requires direct control over `CreateWindowExW`, `WS_CHILD`, `WS_EX_LAYERED`/`WS_EX_NOREDIRECTIONBITMAP`, `SetParent`, `SetWindowPos`, `0x052C`, `TaskbarCreated`, and `WM_INPUT`.

## ADR-007: `wgpu` DX12 DirectComposition (`DxgiFromVisual`) + `LowPower` iGPU Default
- **Date**: 2026-12-11
- **Status**: Accepted (Empirically Verified on Windows 11 Build 26200)
- **Decision**:
  - Default `frame-render` to `wgpu::Backends::DX12`, `Dx12SwapchainKind::DxgiFromVisual` (DirectComposition), `PowerPreference::LowPower`, `PresentMode::Fifo`, `desired_maximum_frame_latency = 1`, `MemoryHints::MemoryUsage`, and `WS_EX_NOREDIRECTIONBITMAP` child style (with runtime CLI override for `WS_EX_LAYERED` / `DxgiFromHwnd`).
  - Use `wgpu v31.0.1` with trimmed features (`std`, `dx12`, `vulkan`, `wgsl`).
- **Rationale**: Verified in `docs/research/24h2-wgpu-experiment.md` on Windows 11 Build 26200 (AMD Radeon 780M iGPU + NVIDIA RTX 4070 dGPU). Selecting `LowPower` keeps the discrete laptop GPU asleep; `DxgiFromVisual` + `WS_EX_NOREDIRECTIONBITMAP` avoids DWM GDI redirection bitmaps (~8 MB/monitor at 1080p, ~33 MB/monitor at 4K) and presents smoothly at 60 Hz VSync with zero device loss across resize and teardown.
- **Alternatives Considered**: `Backends::DX12 | Backends::VULKAN` (picked Vulkan by default, bypassing DirectComposition); `DxgiFromHwnd` + `WS_EX_LAYERED` (allocates GDI redirection bitmap; kept as fallback option).

## ADR-008: Phase 2 Video Playback — Thin `libloading` LGPL `libmpv` + Direct `wid` D3D11VA Zero-Copy
- **Date**: 2026-12-11
- **Status**: Accepted & Empirically Verified Live (Windows 11 Build 26200, LGPL `libmpv-2.dll` API 2.7 -> `gpu-next` + `d3d11va` @ 60.00 FPS)
- **Decision**:
  - Load `libmpv-2.dll` / `mpv-2.dll` dynamically at runtime via our own thin MIT/Apache-2.0 FFI binding (`crates/video/src/mpv_ffi.rs`, `libloading v0.9.1`) instead of statically linking the LGPL-2.1 `libmpv2` crate.
  - Render standalone video wallpapers directly onto each monitor's embedded `WallpaperWindow` HWND (`wid`) using `vo=gpu-next`, `gpu-api=d3d11`, `hwdec=d3d11va`, `d3d11va-zero-copy=yes`, `d3d11-flip=yes`, with trimmed demuxer buffers (`16MiB`), disabled player scripts/OSC/OSD, and native mpv scaling (`fill`/`fit`/`stretch`/`center`).
  - Keep `GpuNextD3d11Copy`, `GpuD3d11`, and `SoftwareFallback` selectable via `--backend` and benchmarkable via `frame-tools bench-video`.
- **Rationale**:
  - **Efficiency**: Direct `wid` + `d3d11va-zero-copy=yes` avoids creating a redundant `wgpu` device/swapchain on video-only monitors (~40–60 MB RAM saved), keeps 100% of decode + scaling on fixed-function Video Decode + iGPU shaders with zero CPU readback and zero DX11-to-DX12 interop copies, and lets the host thread sleep in the OS kernel (`MsgWaitForMultipleObjectsEx`).
  - **Licensing**: Dynamic loading of an LGPL-2.1 (`-Dgpl=false`) `libmpv-2.dll` via our MIT/Apache-2.0 loader keeps `frame-rust` cleanly under `MIT OR Apache-2.0` while letting users freely swap/upgrade `libmpv-2.dll`.
  - **Future Scene Videos**: `mpv_render_context_create` (D3D11 `render_d3d11.h` in mpv 0.42+) is deferred to Phase 4+ when video frames must be sampled as textures inside multi-pass Scene shaders.
- **Alternatives Considered**: Static `libmpv2` crate (LGPL-2.1 static link friction); OpenGL `mpv_render_context` (higher driver overhead and dGPU wake risk); Windows Media Foundation `IMFMediaEngine` (narrower codec support for WebM/VP9/AV1/MKV).

## ADR-009: Phase 3 WebView2 Wrapper (`wry` v0.58.2 vs Raw `webview2-com`)
- **Date**: 2026-12-11
- **Status**: Accepted (Empirically Verified Live on Windows 11 Build 26200)
- **Decision**: Use `wry v0.58.2` (`default-features = false, features = ["os-webview", "devtools"]`, Apache-2.0 OR MIT) with `WebViewBuilder::build_as_child(&window)`, `with_https_scheme(true)`, custom protocol `https://frame.localhost/`, `with_initialization_script`, and `with_ipc_handler`.
- **Rationale**:
  - `wry` wraps `webview2-com` cleanly on Windows while accepting our existing `WallpaperWindow` (`HasWindowHandle`) directly, eliminating ~400 lines of manual COM STA/controller/bounds boilerplate.
  - Still exposes `WebViewExtWindows` (`ICoreWebView2`, `ICoreWebView2Controller`) when we later want advanced WebView2 features such as `ICoreWebView2_3::TrySuspend()`.
  - Serving local web wallpaper folders over `https://frame.localhost/` via `with_custom_protocol` + `with_https_scheme(true)` avoids `file://` CORS failures for ES modules, WebGL textures, and `fetch()`, while strictly blocking `..` path traversal.
  - Verified live on Windows 11 Build 26200 via `frame-tools test-web-shim` (`dom_ready=true, random_file_ipc=true, pushed_audio_and_media=true`).
- **Alternatives Considered**: Raw `webview2-com` directly (high COM boilerplate and separate older `windows` crate glue without solving any problem `wry` doesn't already handle cleanly).

## ADR-010: Phase 4a Clean-Room `.pkg`/`.tex` Crates (`lz4_flex` + Minimal `image`) & Strict Unknown-Field Auditing
- **Date**: 2026-12-11
- **Status**: Accepted (Phase 4a)
- **Decision**:
  - Use pure-Rust `lz4_flex v0.14.2` (MIT, safe block decode) + minimal `image v0.25.10` (`png`, `jpeg`, `gif`, `webp` only) + our own clean-room pure-Rust BC1/BC2/BC3 (DXT1/DXT3/DXT5) block decoder in `frame-pkg`.
  - Include `#[serde(flatten)] pub unknown_fields: BTreeMap<String, Value>` on every `scene.json` / material / model / effect struct in `frame-scene` and surface every unrecognized key path in `frame-tools scene-dump`.
- **Rationale**: Pure-Rust dependencies keep Windows builds zero-C-toolchain and fast; explicit `UnsupportedTexFormat(id)` errors and unknown-field audits prevent silent format incompatibilities from hiding during real Workshop fixture testing.

## ADR-011: Phase 4b WE Shader Translation (`naga v31.0.1` GLSL 450 -> WGSL) & Zero-Copy BC VRAM Upload
- **Date**: 2026-12-11
- **Status**: Accepted (Empirically Verified: 440/458 = 96.1% GLSL stock shader pass rate; live multi-layer scene rendering on AMD Radeon 780M)
- **Decision**:
  - Translate Wallpaper Engine's GLSL/HLSL hybrid shaders cleanly in Rust (`crates/render/src/we_shader.rs`) into Vulkan GLSL 450 and compile/validate via `naga v31.0.1` (`features = ["glsl-in", "wgsl-out"]`, MIT OR Apache-2.0, matching `wgpu v31.0.1` with zero extra shader compiler binaries).
  - Separate vertex (`@group(0)`) and fragment (`@group(1)`) bind groups, align inter-stage `varying` `@location` indices + merged `// [COMBO]` defaults across shader pairs, and reflect exact `std140` uniform member offsets and buffer spans directly from `naga::Module` IR.
  - Enable `wgpu::Features::TEXTURE_COMPRESSION_BC` conditionally on hardware adapters so raw DXT1/DXT3/DXT5 `.tex` mipmaps upload straight into VRAM (`Bc1RgbaUnorm` / `Bc2RgbaUnorm` / `Bc3RgbaUnorm`) with zero CPU decompression, falling back to `frame-pkg::dxt` RGBA8 only on adapters without BC support.
  - Configure scene swapchains as non-sRGB `Unorm` (`Bgra8Unorm` / `Rgba8Unorm`) via `GpuContext::build_unorm_surface_config` so WE's sRGB-space shaders match Wallpaper Engine colors accurately without double-gamma shifting.
- **Rationale**:
  - Pure Rust (`naga` is already in `wgpu`'s dependency graph — zero C++/LLVM/shaderc/SPIRV-Cross build weight!).
  - Audited against all 464 stock `.vert`/`.frag` files in the user's Steam WE installation: **440/464 (94.8%) overall, 440/458 (96.1%) of GLSL-dialect shaders** translate, validate, and emit WGSL cleanly (see `docs/research/shader-translation-audit.md`).
  - Zero-copy BC VRAM upload reduces texture VRAM by 4×–8× and drops multi-layer scene load times to ~22–89 ms in release builds.
- **Alternatives Considered**: `shaderc` / `glslang` C++ FFI (heavy C++ build toolchain, duplicate SPIR-V -> WGSL path); hand-written WGSL replacements for every WE stock shader (cannot run Workshop custom shaders).

## ADR-012: Phase 4c Multi-Pass Effect Graph Execution, Pre-Allocated Ping-Pong RTs & Maximized Window Pause
- **Date**: 2026-12-11
- **Status**: Accepted (Verified Live on AMD Radeon 780M: 27/27 effects on Lofi Cabin, 5-pass `effects/shine`, `effects/foliagesway`, `effects/waterripple`)
- **Decision**:
  - Pre-allocate all layer ping-pong render targets (`ping_a`, `ping_b`, capped at `2048px` max side preserving aspect ratio), named effect FBOs (`fbos[]` scaled by WE's divisor `scale`), bind groups, and UBOs once at `SceneRenderer::load` time so steady-state frame rendering performs **zero per-frame GPU resource allocations**.
  - Allocate a scene-level `_rt_FullFrameBuffer` (`scene_rt`) and final blit pass **only** when a scene actually contains visible composition layers with active effects; otherwise render each layer's final effect pass directly into the monitor swapchain view.
  - Extract inline WE uniform/sampler JSON metadata comments (`// {"material":"...","default":...,"combo":"..."}`) during shader translation so pass `constantshadervalues` map automatically by `"material"` key, defaults (`g_Speed`, `g_Strength`, `util/noise`, `util/clouds_256`) populate automatically, and texture-driven combos (`MASK=1`, `NOISE=1`) activate automatically without hardcoding effect names.
  - Guard all `wgpu::Device::create_shader_module` / `create_render_pipeline` calls with `push_error_scope(ErrorFilter::Validation)` so malformed third-party Workshop shaders never panic the host and are logged cleanly into `effects_skipped`.
  - Enable `PausePolicy::pause_on_maximized = true` by default in `frame-desktop-host` (scanning visible, uncloaked, non-shell windows via `EnumWindows` + `IsZoomed` / `work_area` coverage) so maximizing Task Manager or any desktop window drops wallpaper GPU usage to `0%` on that monitor, matching Wallpaper Engine's default behavior.
- **Rationale**: Zero-allocation pre-built bind groups and selective `scene_rt` allocation keep VRAM and per-frame CPU overhead minimal while running complex 27-effect Workshop scenes smoothly on integrated GPUs.

## ADR-013: Phase 4d Instanced CPU Particle Engine (Stage S4) & Clean-Room `.mdl` Puppet GPU Skinning (Stage S5)
- **Date**: 2026-12-13
- **Status**: Accepted (Verified visually & live on AMD Radeon 780M across `2447397404` Lofi Cabin, `1959836574` 11-particle Forest, and `3085606089` Stray Feline puppet)
- **Decision**:
  - **Stage S4 Particles (`crates/render/src/particles.rs`)**: Simulate particle emitters (`sphererandom`/`boxrandom`), initializers, operators (`movement`, `angularmovement`, `alphafade`, `sizechange`, `colorchange`, `oscillate*`, `turbulence`, `vortex`), and `TEXS` spritesheet frame cycling on the CPU with a deterministic `XorShift64` PRNG and a pre-allocated GPU instance buffer (`64` bytes/instance), drawing each particle layer in **1 instanced `wgpu` draw call** interleaved in exact `scene.json` z-order. Swizzle single-channel `R8Unorm` textures as `(1, 1, 1, raw.r)` and `Rg8Unorm` as `(raw.r, raw.r, raw.r, raw.g)` to match WE's `genericparticle.frag` `ConvertTexture0Format`.
  - **Stage S5 `.mdl` Puppet Format & GPU Skinning (`crates/pkg/src/mdl.rs`, `crates/render/src/puppet.rs`, `scene_renderer.rs`)**:
    - Parse `MDLV####` (interleaved vertex attribute bitmask + `u16` indices), `MDLS####` (bone hierarchy, bind-pose local matrices, and `default_local_poses` which assemble detached sprite-atlas limbs/ears/eyes onto the character), and `MDLA####` (per-bone TRS keyframe tracks + extra tracks) strictly from `docs/formats/mdl.md`.
    - Extend `SceneVertex` (`80` bytes) with `a_BlendIndices: [u32; 4]` (`@location(3)`) and `a_BlendWeights: [f32; 4]` (`@location(4)`), and pack evaluated `world_pose[i] * inv_bind_world[i]` matrices into GLSL `std140` `mat4x3[BONECOUNT]` (`64` bytes/bone) for WE's stock `genericimage4.vert` (`SKINNING=1, BONECOUNT=N`).
    - **Puppet + Effects Execution Order (Empirically Verified on `3085606089`)**: Effect masks (`iris_mask`, `foliagesway_mask`) are authored in **unskinned texture-atlas UV space**. Therefore, when a puppet layer also has active `effects[]`, the unskinned atlas quad renders into `ping_a`, all layer effects execute in off-screen atlas space (`ping_a`/`ping_b`), and the final skinned `PassGeometry::PuppetMesh` pass samples that effect output RT directly into `SceneOutput` using `world_mvp` (avoiding both mask misalignment and local-ortho clipping).
- **Rationale**:
  - Single-draw-call instanced particles keep 11-emitter forests at `~32 ms` headless render+PNG-save (`< 1 ms` GPU draw time per frame on iGPU).
  - Running GPU skinning directly through WE's translated `genericimage4` shader guarantees behavioral parity with zero custom per-wallpaper hacks and zero per-frame GPU buffer reallocations.

## ADR-014: Phase 4e WASAPI Loopback FFT (`frame-audio`), SceneScript JS Engine (`rquickjs v0.15.0`, Resolving `PD-005`), `fontdue` Text Layers & WGSL Uniform Scalar Array Rewrite
- **Date**: 2026-12-13
- **Status**: Accepted & Empirically Verified (Windows 11 Build 26200, AMD Radeon 780M iGPU)
- **Decision**:
  1. **WASAPI Loopback Audio Capture + FFT (`frame-audio`)**: Implement a pure-Rust, zero-allocation 1024-point radix-2 Cooley-Tukey FFT (`crates/audio/src/fft.rs`) with Hann windowing and 64-band logarithmic stereo extraction (`AudioSpectrumSnapshot`, downsampled to 32/16 bands for WE `g_AudioSpectrum{16,32,64}{Left,Right}` shader uniforms and interleaved 128-band `[L0..L63, R0..R63]` for Web wallpapers) fed by a dedicated RAII Windows WASAPI loopback capture thread (`crates/audio/src/wasapi.rs`, `AUDCLNT_STREAMFLAGS_LOOPBACK`, silent-buffer sleep, `AUDCLNT_E_DEVICE_INVALIDATED` reconnect). Auto-start capture **only** when a scene (`renderer.uses_audio()`) or web wallpaper (`supportsaudioprocessing`) actually consumes audio.
  2. **SceneScript JS Engine (`PD-005` -> `rquickjs v0.15.0`, MIT)**: Choose `rquickjs v0.15.0` (QuickJS-NG) over `boa_engine v0.22.0` after an empirical release-mode benchmark on Windows MSVC running real WE Workshop scripts (`Head sway` flicker + `Clock` `new Date()`):
     - `rquickjs v0.15.0`: init `2.60 ms`, 10k `update()` calls `3.54 ms` (`0.35 µs/call` — **5.2× faster**), 1k `new Date()` local clock `3.32 µs/call`, 4 Cargo dependencies, clean MSVC build, native Windows local timezone, built-in `set_memory_limit` (`32 MiB`), `set_max_stack_size` (`512 KiB`), and `set_interrupt_handler` (`50 ms` per-call infinite-loop guard).
     - `boa_engine v0.22.0`: init `3.41 ms`, 10k `update()` calls `18.47 ms` (`1.85 µs/call`), 1k `new Date()` `4.98 µs/call`, ~150 transitive crates (`icu_*` + `temporal_rs`).
     - Instantiate `SceneScriptEngine` lazily **only** for scenes that contain scripts (zero overhead for non-scripted scenes), isolating each scripted property inside a closure factory so `scriptProperties` and top-level state never collide.
  3. **Text Layers (`fontdue v0.9.5`, MIT OR Apache-2.0 OR Zlib)**: Rasterize `kind=Text` layers into pre-allocated `Rgba8Unorm` GPU textures using pure-Rust `fontdue`, resolving fonts at runtime from `.pkg` -> scene dir -> Steam WE `assets/fonts/` -> `C:\Windows\Fonts\`. Re-rasterize and upload textures **only when the evaluated UTF-8 string changes** (zero per-frame CPU/GPU overhead for clocks and static labels).
  4. **WGSL Uniform Scalar Arrays (`we_shader.rs`)**: Rewrite `std140` scalar/vec2 uniform arrays (`array<f32, N>` -> `array<vec4<f32>, N>` with `.x`/`.xy` indexed swizzles) in emitted WGSL to satisfy WGSL's 16-byte uniform array stride rule while preserving exact `std140` byte offsets (`16` bytes/element). Unlocked `Simple_Audio_Bars` on `3085606089` (`9/9` effects, `15/15` passes, `0` skipped).
- **Alternatives Considered**: `boa_engine v0.22.0` (5.2× slower per-frame `update()` and heavier dependency graph); `cpal` (unnecessary cross-platform wrapper when we already target Windows WASAPI loopback directly via `windows v0.101.0`); `rustfft` (unneeded extra crate for a fixed 1024-pt power-of-two real FFT).

## ADR-015: RAM & GPU Efficiency Architecture (Shared `RenderTargetPool`, Tight DX12 Suballocation, Pass Batching & Zero-Copy Direct Effect Input)
- **Date**: 2026-12-13
- **Status**: Accepted & Empirically Verified on AMD Radeon 780M iGPU (Outperforming Wallpaper Engine RAM)
- **Decision**:
  1. **Tight DX12 Allocator Blocks (`crates/render/src/context.rs`)**: Switch `wgpu::MemoryHints` to `Manual { suballocated_device_memory_block_size: 4 MiB..8 MiB }` (instead of `MemoryUsage`'s `8..64 MiB` device / `4..32 MiB` host blocks) to prevent multi-dozen-MB dead DX12 heap blocks on iGPUs.
  2. **Shared `RenderTargetPool` & Monitor-Capped RTs/Textures (`scene_renderer.rs`, `texture.rs`)**:
     - Reuse one `RenderTargetPool` (`(w, h) -> [ping_a, ping_b, fbo_0, ...]`) sequentially across all layers and effects instead of allocating per-layer RTs.
     - Size `scene_rt`, pooled RTs, and oversized uncompressed non-spritesheet textures (`GpuTexture::from_tex_file_capped`) to the host's physical monitor resolution (`SceneRenderer::load_for_viewport`), and flush + `device.poll(Wait)` + `SetProcessWorkingSetSize(-1, -1)` once after dropping `SceneAssetSource`.
     - Distinguish local `composelayer` widgets (e.g. `240×75` `Simple_Audio_Bars`) from fullscreen compose layers so local widgets allocate tiny RTs and skip rendering entirely when audio is silent (`skip_when_silent`).
     - Drop `glsl_450`/`wgsl` shader source strings after `create_render_pipeline` (`CompactStageUniforms`), drop idle `TextQuadRenderer` pixel scratch buffers, and eliminate per-frame heap allocations in `pack_uniform_buffer_into` and `PuppetRig::evaluate_bones_std140_into`.
  3. **GPU Pass Batching & Zero-Copy Direct Effect Input (`scene_renderer.rs`)**:
     - Batch consecutive `SceneOutput` draws (direct layers, particles, text) into ONE `wgpu::RenderPass` (13 passes -> 1 pass on `1959836574`).
     - Use `wgpu::LoadOp::DontCare` (guarded by `// SAFETY:`) on full-coverage `NdcQuad` `REPLACE` offscreen passes and `scene_blit`.
     - Skip redundant `base_pass` copies on unpadded identity-tint layers and skip fullscreen `copy_texture_to_texture` on multi-effect compose layers by sampling `primary_tex` / `scene_rt` directly in pass 0.
     - Use a drift-free deadline frame pacer in `run-scene` (eliminating 15.6 ms timer sag).
- **Measured Before vs After (30 FPS, AMD Radeon 780M iGPU vs `wallpaper64.exe` `202.3 MB` WS / `308.6 MB` Private)**:
  - `3085606089` (Stray Feline): WS `391.8 MB -> 38.9 MB`, Private `380.6 MB -> 217.7 MB` (`-162.9 MB`), `3D GPU = 13.82%`, `150/150` frames (`30.0 FPS`).
  - `2447397404` (Lofi Cabin, 27 fx): WS `325.2 MB -> 36.4 MB`, Private `314.6 MB -> 233.9 MB` (`-80.7 MB`), load `462.6 ms -> 206.0 ms`, `150/150` frames (`30.0 FPS`).
  - `1959836574` (11-Particle Forest): WS `233.3 MB -> 18.0 MB`, Private `224.3 MB -> 139.6 MB` (`-84.7 MB`), `3D GPU = 3.80%`, `150/150` frames (`30.0 FPS`).

## ADR-016: Phase 4f — Windows SMTC Media Integration, Scene Sound Playback (`rodio v0.23.0`), Scripted Effect Uniforms, Dynamic Lights, 3D Camera & Direct Swapchain Final Pass
- **Date**: 2026-12-13
- **Status**: Accepted & Verified via CI (`73/73` tests, `0` warnings) + Live Benchmarks on AMD Radeon 780M iGPU
- **Decision**:
  1. **Windows SMTC Media Integration (`crates/audio/src/media.rs`)**: Read live OS media metadata and playback state (`Title`, `Artist`, `SubTitle`, `AlbumTitle`, `AlbumArtist`, `Stopped=0 / Playing=1 / Paused=2`) directly via WinRT `GlobalSystemMediaTransportControlsSessionManager` (`windows v0.101.0`, `MIT OR Apache-2.0`) on a low-CPU background MTA thread (`750 ms` cadence) with lock-free `AtomicU64` revision gating (`snapshot_if_changed`). Auto-start **only** when a scene (`renderer.uses_media()`) or web wallpaper (`project.general.supportsmultimedia`) subscribes to media events, dispatching to SceneScript (`mediaPropertiesChanged`, `mediaPlaybackChanged`) and WebView2 (`push_media_properties`, `push_media_playback`).
  2. **Scene Ambient Sound Layers (`crates/audio/src/sound.rs`, `rodio v0.23.0`)**: Decode embedded `.mp3`, `.ogg`/Vorbis, `.wav`, and `.flac` tracks from `kind=Sound` scene objects (`playbackmode`: `loop` / `random` / `single`, `volume`) via pure-Rust `rodio v0.23.0` (`MIT OR Apache-2.0`; default-features disabled, enabling only `playback`, `mp3`, `vorbis`, `wav`, `flac` backed by `symphonia v0.5.5` under `MPL-2.0` weak file-level copyleft, compatible with `MIT OR Apache-2.0` binaries and recorded in `docs/research/licenses.md`). Open the OS audio sink lazily only when unmuted sound tracks exist, auto-pause/resume in lockstep with `DesktopHost` monitor pause state, release track bytes immediately in `SceneRenderer::load_offscreen`, and expose `--mute` / `--volume <0..100>` CLI controls.
  3. **Scripted Effect Uniforms & `thisScene.getLayer(name)` (`scene_renderer.rs`, `frame-script`)**: Pre-register all named scene layers in `__weLayers` before script `init()` so `thisScene.getLayer(name)` and `enumerateLayers()` resolve across arbitrary z-order, and compile inline `constantshadervalues.*.script` entries (e.g. `3085606089`'s `Simple_Audio_Bars` `ui_editor_properties_opacity`) with zero-allocation per-frame evaluation overriding static constants.
  4. **Dynamic Lights (`kind=Light`) & 3D Perspective Camera**: Collect up to 4 visible `kind=Light` objects (`origin`, `color`, `intensity`, `radius`), `general.ambientcolor`, `general.skylightcolor`, `g_EyePosition`, and `std140` `mat3` `g_NormalModelMatrix` (packing `g_LightsColorPremultiplied[3]` with light 3 in `.w` to match WE's `genericimage2.frag` and `common_pbr.h`), and support `orthogonalprojection == null` perspective cameras (`Mat4::look_at_rh` + `Mat4::perspective_wgpu_rh`).
  5. **Direct Swapchain Final Pass (`PassTarget::FinalSwapchain`)**: When a scene ends in an unconditional fullscreen compose layer, compile its final pass directly for `target_format` targeting `target_view` with `LoadOp::DontCare`, eliminating the extra `scene_blit` fullscreen pass cleanly.
- **Alternatives Considered**: Using `libmpv` for scene ambient audio (overkill and requires external DLL even for pure-scene users); polling SMTC on the main render thread (risks WinRT STA/MTA stalls on frame pacing).

## ADR-017: Phase 5 — Application Wallpapers (Win32 Job Objects), Native System Tray (`Shell_NotifyIconW`), Library Discovery & Persistent Config
- **Date**: 2026-12-13
- **Status**: Accepted & Verified via CI (`77/77` tests, `0` warnings) + Live CLI/App-Embed Tests
- **Decision**:
  1. **Application Wallpapers (`crates/desktop-host/src/app_embed.rs`)**: Spawn external `type: "application"` `.exe` wallpapers inside an anonymous Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) via `windows v0.101.0` (`Win32_System_JobObjects` + `Win32_Security`, zero new external crates), discover the child's primary visible top-level window via `EnumWindows`, strip caption/border/taskbar styles (`WS_EX_APPWINDOW` -> `WS_CHILD | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`), and reparent via `SetParent` into `WallpaperWindow`. On drop, send `WM_CLOSE`, wait up to 500 ms, then terminate and close the Job Object (guaranteeing zero orphaned background `.exe` processes even on crash). Intentionally avoid `NtSuspendProcess` on pause (use `SW_HIDE`/`SW_SHOWNOACTIVATE`) to prevent deadlocking desktop-wide Win32 `SendMessage` broadcasts.
  2. **Native Windows System Tray (`crates/desktop-host/src/tray.rs`)**: Implement a pure-Win32 RAII `SystemTrayIcon` (`Shell_NotifyIconW` + `HWND_MESSAGE` + `CreatePopupMenu`/`TrackPopupMenu` with `SetForegroundWindow` + `WM_NULL` dismissal per Microsoft Learn Q135788, zero extra crates), exposing non-blocking `TrayCommand::{TogglePause, ToggleMute, Reload, Exit}` integrated into `run-scene`, `run-app`, and `run-wallpaper`.
  3. **Library Discovery & Persistent Config (`crates/scene/src/{library,config}.rs`)**:
     - `scan_wallpaper_library` discovers Steam Workshop (`431960`), user-local WE `defaultprojects` (runtime read only, never bundled), and custom folders, indexing previews, types, audio/media capability flags, and `project.json` properties.
     - `AppSettings` persists FPS, volume, mute, pause policy, GPU profile, extra library dirs, and per-monitor wallpaper + property overrides atomically (`write .tmp` -> `rename`) to `%APPDATA%\frame-rust\settings.json`.
     - Added `SceneAssetSource::with_user_property_overrides` so saved/UI-edited properties flow directly into `SceneRenderer`.
  4. **Parity Polish (`421982f`, `e38885b`)**:
     - Matched WE's `300 DPI` (`300/72`) `Text` layer `pointsize` scaling, dynamic `maxwidth`/`maxrows`/`limituseellipsis` wrapping, `horizontalalign`/`verticalalign` anchoring, and DirectWrite coverage gamma (`cov^0.72`).
     - Added NaN-safe `_we_smoothstep` in `we_shader.rs` (eliminating DX12/WGSL `smoothstep(e, e, x)` UB on `Simple_Audio_Bars`), comma-separated vector uniform parsing, transparent local compose RT clearing, `g_Color`/`g_Alpha` for `flat`/`Solid` layers, `2048`-pt FFT for sharper bass separation, and lightweight quarter-res `general.bloom` post-process (active only when `general.bloom == true`).

## ADR-018: Phase 6 — Desktop GUI (`frame-ui`) via Native Win32 Window + On-Demand `wry` (WebView2) & Job-Object Wallpaper Supervisor (Resolves PD-006)
- **Date**: 2026-12-13
- **Status**: Accepted & Implemented
- **Decision**:
  1. **UI Stack (`PD-006` resolved)**: Build `frame-ui` on a lightweight native Win32 RAII top-level window (`crates/ui/src/window.rs`, dark DWM titlebar + `HasWindowHandle`, zero `winit`/`tao` overhead) hosting an **on-demand `wry v0.58.2` (WebView2)** child view served via a custom `https://frameui.localhost/` protocol (`crates/ui/src/protocol.rs`, allow-listed `/preview/<key>` ID lookup immune to path traversal).
  2. **Why `wry` over `egui` and full Tauri**:
     - **0 MB UI RAM when closed to tray**: Closing the `frame-ui` window (`WM_CLOSE`) drops `UiSession` (`WebView` before `UiWindow`), releasing 100% of WebView2 UI browser memory while keeping the tiny system tray host + background wallpaper worker alive (mirroring Wallpaper Engine's own `ui32.exe` on-demand architecture). Reopening via tray **Open frame-rust** or double-clicking the tray icon recreates the window instantaneously.
     - **Native animated `preview.gif` thumbnails & crisp desktop craft**: Real Steam Workshop items predominantly use animated `.gif` thumbnails, which WebView2 renders natively with smooth scrolling, tabular Windows typography, and dense Wallpaper Engine–style split-pane ergonomics without pulling Tauri's 200+ crate bundle or an extra `egui`/OpenGL GPU context (`wry v0.58.2` was already in `Cargo.lock` under `Apache-2.0 OR MIT`).
  3. **Isolated Background Wallpaper Supervisor (`crates/ui/src/supervisor.rs`)**:
     - `WallpaperSupervisor` spawns `frame-tools.exe run-wallpaper <path> --no-tray ...` with `CREATE_NO_WINDOW` inside a Win32 RAII Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`).
     - Switching between DX12 Scenes, `libmpv` Videos, WebView2 Web wallpapers, and Application `.exe` wallpapers is 100% leak-free and crash-isolated, manual Pause stops the worker (`0%` GPU / `0 MB` worker RAM), and exiting `frame-ui` guarantees zero orphaned child processes.
  4. **General Particle Physics Parity (`c871c48`)**:
     - Modeled `scene.json` `general.perspectiveoverridefov` (e.g., `95°` on `3085606089`) in `frame-scene`, replaced hardcoded `50°` FOV and Z-plane clamping in `particles.rs` with true perspective projection (`camera_z = ortho_h / (2 * tan(fov_y / 2))`) + near-plane culling/soft fade, upgraded 3D `sphererandom` emitters to uniform spherical volume sampling (`cbrt`), and aligned `spritetrail` width/length with WE's `ComputeParticlePosition` (`size` full width, `minlength` support).
- **Alternatives Considered**:
  - `egui`/`eframe`: adds an OpenGL/wgpu UI context and manual GIF decoding, and is harder to polish into native Windows dense desktop typography.
  - Full Tauri v2: adds hundreds of crates and bundler scaffolding we do not need since `wry` + our own Win32 RAII host already provides full control.

## ADR-019: Final WE Parity Milestone — 3D `.mdl` Mesh & On-Demand `Depth32Float` Pipeline, Multi-Monitor Independent Workers, Filter Results Drawer & Playlist Auto-Cycle
- **Date**: 2026-12-13
- **Status**: Accepted & Verified via CI (`88/88` tests, `0` warnings) + Visual Verification on Real 3D WE Scenes (`3477054430`, `neon_sunset`, `demon_core`) and 2D Regression (`3085606089`)
- **Decision**:
  1. **Clean-Room 3D `.mdl` & On-Demand `Depth32Float` Rendering (`crates/pkg/src/mdl.rs`, `crates/render/src/{scene_renderer,we_shader,texture}.rs`)**:
     - Extended `MdlFile::from_bytes` strictly from `docs/formats/mdl.md` to support both legacy `MDLV0004` / `MDLV0014` (multi-skin `material_count`, header `model_flags` vertex layout) and modern multi-submesh `MDLV0023` / `MDLV0026` 3D models (`a_Position`, `a_Normal`, `a_Tangent4`, `a_TexCoord`).
     - Added `SceneObjectKind::Model3D` (`objects[].model`), `MaterialPass.usershadervalues`, `ModelDefinition.fullscreen`, `SceneGeneral` distance fog fields (`g_FogDistanceColor`, `g_FogDistanceParams`), ancestor visibility propagation, and WE degree<->radian conversion on SceneScript `angles`.
     - Expanded `#require LightingV1` cleanly in `we_shader.rs` into a self-contained direct Cook-Torrance PBR helper (`PerformLighting_V1`) reading `g_LightsPosition[4]` and `g_LightsColorPremultiplied[4]`, and wired `NORMALMAP`, `PBRMASKS`, `EMISSIVE_MAP`, `FOG_DIST`, and `TEX{slot}FORMAT` combos so real WE `generic4` / `generic` / `neonsun` / `neongrid` shaders translate via `naga` with zero fallbacks.
     - Allocated `wgpu::TextureFormat::Depth32Float` **strictly on-demand** (`has_depth == true` only when a scene contains `Model3D` nodes) so 2D scenes pay **0 bytes extra VRAM and 0 extra depth-pass bandwidth**.
  2. **Per-Monitor Independent Wallpaper Workers (`crates/desktop-host/src/host.rs`, `crates/tools`, `crates/ui/src/supervisor.rs`)**:
     - Added `DesktopHostConfig.target_monitor: Option<String>` and `--monitor <device>` CLI flag so `WallpaperSupervisor` can run independent isolated `frame-tools.exe` workers per monitor (`BTreeMap<String, WorkerSlot>`) inside one shared Win32 Job Object while summing live Working Set RAM across all workers.
  3. **Authentic Wallpaper Engine UI Craft (`crates/ui/assets/{index.html,styles.css,app.js}`, `crates/ui/src/workshop.rs`)**:
     - Removed duplicate in-page logo row in favor of a single-row `46px` WE folder-tab deck (`Installed / Discover / Favorites` | live pill + transport | `Import / Displays / Settings`).
     - Added WE's collapsible `236px` **"Filter Results"** left drawer (`Reset Filters`, `Show only: Approved / Audio Responsive / Customizable`, collapsible `Type`, `Age Rating`, `Resolution`, `Genre` checkboxes with `All / None`) powering both local Installed filtering and live `requiredtags[]` Steam Workshop `WinHttp` queries.
     - Added persistent **Playlist Auto-Cycle** rotation (`playlist_interval_minutes`, `playlist_favorites_only`, `playlist_shuffle`) in `AppSettings` and `frame-ui`.

## ADR-020: Release Polish — 6 Scene Parity Fixes, Per-Wallpaper Audio Controls, Dark Owner-Drawn Tray Menu, Thin-LTO & UBO Dirty-Skip
- **Date**: 2026-12-13
- **Status**: Accepted & Verified via CI (`93/93` tests, `0` warnings) + Visual Verification across 6 Real WE Wallpapers
- **Decision**:
  1. **Scene Parity Fixes (`dd13019`)**:
     - Added full single-page & multi-page `TEXS` animated image-layer spritesheet support (`g_Texture0Translation`, `g_Texture0Rotation`, per-page `BindGroup` switching, hardware BC upload) and normalized material combo keys to uppercase (fixing `3388716953` *sims cat vibing on train* and `dino_run`).
     - Respected `project.json` `"file"` JSON scene filenames (e.g. `fantasticcar.json`), stripped JSONC `//` line comments in `MaterialDefinition::parse_str`, preserved opaque destination alpha (`alpha = 1.0`) in `SCENE_BLIT_WGSL` and opaque `Model3D` passes (fixing `fantasticcar` with `we_translated=9, fallback=0`).
     - Lowered particle size floor from `0.5` to `1e-4` (fixing `neon_sunset`'s white sky caused by 1,024 tiny stars clamped to 0.5 world units).
     - Fixed `usershadervalues` direction (`prop_key -> mat_key`), wired `USERCOLORBLEND` (`color1`/`color2`) and `tint` into `particles.rs`, and sized `scene_rt` to target viewport aspect rather than ultrawide multi-monitor canvas aspect (fixing `demon_core` and `shimmering_particles`).
  2. **Per-Wallpaper Audio Mute & Volume (`0625471`)**:
     - Added persistent `AppSettings::wallpaper_audio` (`WallpaperAudioOverride { muted, volume }`), exposed inline in the right-hand **Properties** inspector for Scene, Video, and Web wallpapers.
     - Skipped spawning `SceneSoundPlayer` decoding threads completely when muted under `--no-tray`, and passed Chromium `--mute-audio` to WebView2 for muted Web wallpapers.
  3. **Cropped Copper-`F` Tray Icon + Left-Click Menu + Matte-Dark Owner-Drawn Popup (`c73c695`)**:
     - Extracted pure `F`-only `crates/ui/assets/tray.png` (`64x64`) for high legibility at `16x16` on the Windows taskbar.
     - Activated the popup menu on both `WM_LBUTTONUP` and `WM_RBUTTONUP` (keeping `WM_LBUTTONDBLCLK` to reopen UI) and rendered it using documented Win32 `MF_OWNERDRAW` + `MENUINFO(MIM_BACKGROUND | MNS_NOCHECK)` with RAII GDI brush/pen/font guards (`#15181d` matte surface, DPI-scaled ClearType Segoe UI, copper active indicators).
  4. **Safe CPU & RAM Optimizations (`fb03f9d`)**:
     - Enabled `[profile.release]` `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`.
     - Added byte-exact UBO dirty-skip (`upload_ubo_if_changed`) per `CompiledPass` to eliminate redundant DX12/Vulkan staging uploads on static layers/meshes without risk of stale state.
     - Called `trim_process_working_set()` immediately after destroying `UiSession` on close-to-tray so freed UI pages return to Windows immediately.

### ADR-021 — Road to 95%+ Parity (Dynamic `createLayer`, Media Foundation MP4 `.tex`, 3D Shadow Maps, Auto-Start & PE Icon)
- **Date**: 2026-12-13
- **Status**: Accepted
- **Decision**:
  1. **Embedded MP4 `.tex` Video Textures via Windows Media Foundation (`crates/render/src/video_tex.rs`)**:
     - Chose OS-native Windows Media Foundation (`SHCreateMemStream` -> `MFCreateMFByteStreamOnStream` -> `IMFSourceReader` with `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` -> `MFVideoFormat_RGB32`) over bundling FFmpeg or requiring `libmpv-2.dll` for scene textures. Zero extra binary size, zero external DLLs, hardware-accelerated H.264/HEVC decoding on Windows 10/11, RAII `MFStartup`/`MFShutdown` lifecycle, seamless `SetCurrentPosition(0)` looping.
  2. **On-Demand Real-Time 3D Shadow Maps (`ShadowMapPass`, `FRAME_SHADOW_MAP`)**:
     - Allocated strictly when a scene contains both `Model3D` meshes and at least one `castshadow: true` light (`0` extra VRAM on 2D and unshadowed 3D scenes). Renders up to 64 shadow-casting submeshes in a single `RenderPass` using a `256`-byte dynamic-offset UBO into a `1024×1024` `Rgba16Float` + `Depth32Float` shadow target, sampled with 9-tap PCF + slope/normal bias in `CLEAN_ROOM_LIGHTING_V1_GLSL` (`g_Texture7` + `g_ShadowMatrix`).
  3. **Dynamic Runtime `thisScene.createLayer` / `destroyLayer` / `sortLayer` & Sound Triggers (`layer.play()`)**:
     - Pre-compiles `engine.registerAsset(...)` model and particle templates during scene load so `.pkg` bytes are still dropped immediately; runtime `createLayer` spawns lightweight per-instance UBOs or fresh `ParticleLayer` bursts in exact `sortLayer` z-order.
  4. **Embedded Windows `.ico` (`winresource v0.1.34`, MIT) & Single-EXE Release Layout**:
     - Added build-time-only `winresource v0.1.34` in `crates/ui/build.rs` to embed multi-size `app.ico` and PE metadata into `frame-ui.exe`, and updated `resolve_worker_executable()` to search `bin/frame-tools.exe` first so portable releases expose a single top-level `frame-rust.exe`.

### ADR-022 — Zero-DLL Built-In Video/Image Player (`MediaWallpaperView`), Keyed DOM Reconciliation & Win32 Single-Instance Guard
- **Date**: 2026-12-14
- **Status**: Accepted & Verified via CI + Live Testing (`3854914404`, `3852059381`, `3852548067`, `3853462606`, `3852962727`, `3853088521`)
- **Decision**:
  1. **Zero-DLL Built-In Video & Image/GIF Playback (`crates/web/src/media_host.rs`)**:
     - Kept `libmpv` (`ADR-008`) as the zero-copy D3D11VA primary path when `libmpv-2.dll` is present, and added an automatic built-in fallback using WebView2 (`https://framemedia.localhost/media`) with full RFC 9110 `HTTP 206 Partial Content` 2 MiB chunk streaming (`File::seek`) so Video and Image/GIF wallpapers work out-of-the-box on clean `.msi` installations with zero external DLLs and zero full-file RAM buffering.
  2. **Win32 RAII Single-Instance Guard (`crates/ui/src/instance.rs`)**:
     - Used a per-session named mutex (`Local\frame-rust-ui-single-instance-v1`) paired with an auto-reset activation event (`Local\frame-rust-ui-activate-v1`) waited directly inside `MsgWaitForMultipleObjectsEx` (`0%` polling overhead). Secondary launches call `AllowSetForegroundWindow(ASFW_ANY)`, signal the event, and exit `0`, waking the primary UI window (even when hidden to tray).
  3. **Keyed Card DOM Reconciliation (`crates/ui/assets/app.js`)**:
     - Maintained a `Map<wp.key, HTMLElement>` (`libraryCardCache`) in `renderGrid()` so existing cards and their `<img>` elements are reordered/updated in place without tearing down the grid or scrambling thumbnails when live Workshop downloads trigger a library refresh.

### ADR-023 — LGPL-2.1 `libmpv-2.dll` Installer Bundling & Proactive Zero-Worker-Error Engine Hardening
- **Date**: 2026-12-14
- **Status**: Accepted (Owner approved Option A) & Verified via CI + 34/34 Mass Scene Audit
- **Decision**:
  1. **Bundle Official LGPL-2.1 `libmpv-2.dll` in Release Installers & ZIPs (`Option A`)**:
     - Fetch `mpv-dev-lgpl-x86_64-*.7z` (strictly `-Dgpl=false` non-v3 x64 build from `zhongfly/mpv-winbuild`) during release packaging (`scripts/build-release.ps1` and `.github/workflows/release.yml`, never committed to git) and install it to `bin/libmpv-2.dll` alongside `bin/frame-tools.exe` and `THIRD_PARTY_NOTICES.txt`.
     - Preserves `frame-rust`'s `MIT OR Apache-2.0` license under LGPL-2.1 Sections 4/6 via dynamic `libloading` loading, upstream source attribution, and full user DLL replaceability (with automatic fallback to built-in `MediaWallpaperView` if removed).
  2. **Universal JSONC + `flex` Tolerant Models & Per-Object Isolation (`crates/scene`)**:
     - Standardized every WE JSON parser (`project.json`, `scene.json`, models, materials, effects, particles) on string-aware `sanitize_jsonc` (UTF-8 BOM, `//`, `/* */`, trailing commas) + tolerant `flex` deserializers + element-by-element `vec_lenient` on `scene.json` `objects[]` so a single malformed or future-schema field/object never causes `worker error`.
     - Added `WallpaperProject::load_or_infer_from_dir` and `WallpaperType::Preset` target resolution for missing/broken `project.json` folders and preset wallpapers.
  3. **Expanded Embedded `.tex` Codecs & HLSL Compatibility**:
     - Enabled `bmp`, `tga`, `tiff`, `hdr` in `frame-pkg`'s pure-Rust `image` features, added HLSL vector/matrix type aliases (`float2/3/4`, `half2/3/4`, `static const`), `int = step/floor/...(...)`, and `int/float *= bool_var` in `we_shader.rs`, and guarded `PassTarget::FinalSwapchain` against hidden/script-toggleable trailing compose layers.

## Pending Decisions (Require Owner Input / Later Benchmarks)
- None currently open (`PD-001` through `PD-006` are all resolved).
