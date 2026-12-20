# Security Policy

## Supported Versions

Security fixes are applied to the latest `2.x` release on `main`.

## Reporting a Vulnerability

If you find a security issue (for example, path traversal in archive/package extraction, unsafe IPC handling, script injection in the UI, or Win32 privilege issues), please **do not open a public issue**.

Report it privately using [GitHub Security Advisories](https://github.com/aliumutidiz/frame-rust/security/advisories/new). Include steps to reproduce and the affected version so it can be verified and patched quickly.

## Release Integrity

- Official Windows installers (`.msi`) and portable archives (`.zip`) are built and uploaded directly by GitHub Actions from tagged commits on `main`.
- Every release includes a `SHA256SUMS.txt` file for verifying downloads.
- Bundled third-party `libmpv-2.dll` binaries are pinned to a specific LGPL release and verified by SHA-256 during packaging.

## Build Policy

All official executables (`frame-rust.exe`, `frame-tools.exe`, the MSI installer and the portable ZIP) are built exclusively by GitHub Actions (`.github/workflows/release.yml`) on GitHub-hosted runners, with build-provenance attestation. Release assets are accompanied by `SHA256SUMS.txt`. Binaries built anywhere else are not official distributions. See `docs/SECURITY_HARDENING.md` for details.

## Update Policy

frame-rust's update check is **notify-only**: it queries the GitHub Releases API over HTTPS and, when a newer version exists, shows a notice. It never downloads, writes or runs installers. Updating is a manual step: open the releases page and verify the download against `SHA256SUMS.txt` before installing.

## Application Wallpapers

Application (`.exe`) wallpapers are ordinary programs with the privileges of the current user. frame-rust asks for explicit confirmation (default answer: No) every time it is about to launch one; there is no option to skip that prompt.
