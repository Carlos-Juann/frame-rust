# Reference Project & Dependency License Audit

This file records the verified license of every external project we study and flags licensing implications for planned runtime dependencies. Always check a project's `LICENSE` before studying or depending on it.

Last verified: **2026-12-11**.

---

## 1. Reference Projects Studied (Clean-Room Policy)

| Project | Repository / Source | Verified License | Clean-Room Rules for `frame-rust` |
|---|---|---|---|
| **linux-wallpaperengine** | https://github.com/Almamu/linux-wallpaperengine | **GPL-3.0** | **DO NOT copy, adapt, or translate any source code.** Only read conceptually to understand file formats, shader conventions, and render pipeline architecture; write our own specs under `docs/formats/` first, then implement from scratch in Rust. |
| **Lively Wallpaper** | https://github.com/rocksdanister/lively | **GPL-3.0** | **DO NOT copy or translate any source code.** Study public issues and Win32 concepts (e.g., Windows 11 24H2 `Progman`/`WorkerW` hierarchy and Raw Input forwarding) only; implement our own Win32 RAII layer from Microsoft Learn docs and our own research notes. |
| **RePKG** | https://github.com/notscuffed/repkg | **MIT** | Permissive license, **but we still apply our clean-room workflow**: document `.pkg` and `.tex` binary formats in our own words under `docs/formats/` and implement idiomatic Rust parsers in `frame-pkg` from those notes. |
| **Wallpaper Engine Official Docs** | https://docs.wallpaperengine.io/ | Proprietary (documentation public for creators) | Read for documented `project.json`, Web API, SceneScript, and shader syntax behavior. **Never bundle or copy** any Wallpaper Engine binaries, shaders, effects, or assets into this repository. |
| **Gerald Degeneve's Desktop Embedding Article** | https://www.codeproject.com/Articles/856020/Draw-Behind-Desktop-Icons-in-Windows-plus | CPOL (Code Project Open License) | Read conceptually for the `0x052C` `Progman`/`WorkerW` technique; do not copy code snippets verbatim. |

---

## 2. Planned Dependency License Watch-List (For Future Phases)

Before adding any crate via `cargo add`, verify its exact version and license on `crates.io` / `docs.rs` and record the decision in `DECISIONS.md`.

| Planned Component | Candidate Crates / Libraries | Expected License | Important Licensing Notes |
|---|---|---|---|
| Win32 / COM bindings | `windows` or `windows-sys` | MIT OR Apache-2.0 | Permissive; safe for any project license. |
| GPU / Shader translation | `wgpu`, `naga` | MIT OR Apache-2.0 | Permissive; core graphics stack. |
| Video playback (Phase 2) | `libmpv` (C library) + `libmpv2` (Rust crate) | `libmpv`: **LGPL-2.1+** (ONLY if built with GPL disabled; many Windows prebuilts enable GPL codecs/filters!) / `libmpv2`: **LGPL-2.1** | **Requires owner decision!** Dynamic linking to an LGPL-only `mpv-2.dll` is required to avoid GPL copyleft, AND statically linking an LGPL Rust wrapper crate (`libmpv2`) has LGPL relinking/notice obligations unless we write our own thin MIT/Apache FFI binding loaded dynamically via `libloading` against an LGPL `mpv-2.dll`. |
| WebView2 host (Phase 3) | `wry` or `webview2-com` | `wry`: Apache-2.0 OR MIT / `webview2-com`: MIT | Permissive; WebView2 runtime ships with Windows 10/11. |
| SceneScript JS engine | `boa_engine` vs `rquickjs` | `boa_engine`: Unlicense OR MIT / `rquickjs` + QuickJS: MIT | Both permissive; choose via benchmark in SceneScript phase. |
| UI Framework (later) | `egui` / `eframe` vs `tauri` | MIT OR Apache-2.0 | Both permissive; owner decision deferred. |

> **Action Item for Owner**: Confirm the target license for `frame-rust` itself (currently placeholder `MIT OR Apache-2.0` in root `Cargo.toml`) and note the `libmpv` LGPL vs GPL build distinction before Phase 2 starts.
