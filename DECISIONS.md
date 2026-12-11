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

## Pending Decisions (Require Owner Input / Later Benchmarks)
- **PD-003 (Phase 2)**: `libmpv` rendering path (`wid` + `vo=gpu-next`/`gpu-api=d3d11`/`hwdec=d3d11va` vs render API) and LGPL-only dynamic `libloading` loader — to be benchmarked and recorded in Phase 2.
- **PD-004 (Phase 3+)**: WebView2 wrapper (`wry` vs `webview2-com`).
- **PD-005 (Phase 4+)**: SceneScript JS engine (`boa_engine` vs `rquickjs` — decide via benchmark in SceneScript phase).
- **PD-006 (Later)**: UI framework (`egui` vs Tauri — decide when starting `frame-ui`).
