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

## Pending Decisions (Require Owner Input / Later Benchmarks)
- **PD-001 (Phase 0/1)**: Project license (`MIT OR Apache-2.0` placeholder currently in `Cargo.toml`) — confirm preferred license with owner.
- **PD-002 (Phase 1)**: Win32 bindings crate (`windows` vs `windows-sys`) and window creation (`winit` vs raw Win32 HWND in `desktop-host`).
- **PD-003 (Phase 2)**: `libmpv` distribution/linking strategy on Windows (`libmpv2` crate + dynamic `libmpv-2.dll` vs alternative crate/packaging; note LGPL/GPL build flags of `libmpv`).
- **PD-004 (Phase 3+)**: WebView2 wrapper (`wry` vs `webview2-com`).
- **PD-005 (Phase 4+)**: SceneScript JS engine (`boa_engine` vs `rquickjs` — decide via benchmark in SceneScript phase).
- **PD-006 (Later)**: UI framework (`egui` vs Tauri — decide when starting `frame-ui`).
