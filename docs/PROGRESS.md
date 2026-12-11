# Project Progress

## Current Phase
- **Phase 0: Research & Scaffolding** — In Progress

## Completed
- Initialized Git repository on `main`.
- Created Cargo workspace skeleton with all 10 domain crates (`frame-desktop-host`, `frame-pkg`, `frame-scene`, `frame-render`, `frame-script`, `frame-web`, `frame-video`, `frame-audio`, `frame-ui`, `frame-tools`) and `xtask`.
- Added `rust-toolchain.toml`, `.gitignore` (with fixture/asset exclusions), `.cargo/config.toml`, `AGENTS.md`, `DECISIONS.md`, `docs/PROGRESS.md`, `docs/MANUAL_TESTS.md`.

## Next Up
- Complete Phase 0 research documents (`docs/research/licenses.md`, `desktop-embedding.md`, `we-content-types.md`, `reference-implementations.md`, `scene-roadmap.md`, `test-strategy.md`).
- Run `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo xtask ci`.
- Stop and await owner approval before starting **Phase 1: `desktop-host` MVP** (per-monitor window behind desktop icons rendering an animated color).

## Known Bugs & Open Risks
- No feature code implemented yet.
- Windows 11 24H2 changed Progman/WorkerW parenting behavior (`Raised Desktop` / `SHELLDLL_DefView` hierarchy); must be validated directly on the owner's Windows installation during Phase 1 manual testing.
