//! Notify-only update checker backed by GitHub Releases (`aliumutidiz/frame-rust`).
//!
//! This module only **checks** whether a newer release exists (one HTTPS `GET` to
//! `api.github.com`) and reports the version and a short summary of the release notes.
//! It never downloads installers, never writes update files to disk, and never launches
//! external installers or helper scripts. When an update is available the user decides whether
//! to open the project's releases page in their browser and install it manually.

use std::ffi::c_void;

use serde::{Deserialize, Serialize};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
};
use windows::core::PCWSTR;

/// GitHub repository owner queried for release information.
pub const GITHUB_REPO_OWNER: &str = "aliumutidiz";
/// GitHub repository name queried for release information.
pub const GITHUB_REPO_NAME: &str = "frame-rust";
/// Current compiled application version (`Cargo.toml`).
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Upper bound for the GitHub release metadata response (the JSON is a few KiB in practice).
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// Fixed URL of the releases page opened when the user chooses to get the update.
///
/// Built from [`GITHUB_REPO_OWNER`] / [`GITHUB_REPO_NAME`] and never taken from the network
/// response, so remote metadata cannot redirect the user to an arbitrary address.
#[must_use]
pub fn update_page_url() -> String {
    format!("https://github.com/{GITHUB_REPO_OWNER}/{GITHUB_REPO_NAME}/releases/latest")
}

/// Result of checking GitHub Releases for a newer version.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    /// Currently running application version (e.g. `"1.0.0"`).
    pub current_version: String,
    /// Latest release tag reported by GitHub (e.g. `"v1.1.0"`).
    pub latest_version: Option<String>,
    /// True strictly when `latest_version > current_version`.
    pub update_available: bool,
    /// Short human-readable summary of release notes (plain text).
    pub release_notes: String,
    /// Non-empty when the network check failed.
    pub error: Option<String>,
}

impl UpdateCheckResult {
    fn empty(current_version: &str) -> Self {
        Self {
            current_version: current_version.to_string(),
            latest_version: None,
            update_available: false,
            release_notes: String::new(),
            error: None,
        }
    }

    fn failed(current_version: &str, error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::empty(current_version)
        }
    }
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
}

/// Parsed SemVer core + pre-release flag (`major.minor.patch[-pre]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemVer {
    /// Major version component.
    pub major: u32,
    /// Minor version component.
    pub minor: u32,
    /// Patch version component.
    pub patch: u32,
    /// True if a `-alpha`/`-beta`/`-rc` suffix was present.
    pub is_prerelease: bool,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch, !self.is_prerelease).cmp(&(
            other.major,
            other.minor,
            other.patch,
            !other.is_prerelease,
        ))
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Parses a SemVer string such as `"v1.0.0"`, `"0.2.1-beta"`, or `"1.2.3"`.
#[must_use]
pub fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, is_prerelease) = match trimmed.split_once('-') {
        Some((c, _)) => (c, true),
        None => (trimmed, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some(SemVer {
        major,
        minor,
        patch,
        is_prerelease,
    })
}

/// Queries GitHub Releases API for the latest official `frame-rust` release.
///
/// Notify-only: the result carries a version string and release notes, nothing downloadable.
#[must_use]
pub fn check_for_updates() -> UpdateCheckResult {
    let path = format!("/repos/{GITHUB_REPO_OWNER}/{GITHUB_REPO_NAME}/releases/latest");
    match winhttp_https_get_bytes("api.github.com", &path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            parse_github_release_json(&text, CURRENT_VERSION)
        }
        Err(err) => UpdateCheckResult::failed(CURRENT_VERSION, err),
    }
}

/// Parses a GitHub Releases API JSON payload and compares it against `current_version`.
#[must_use]
pub fn parse_github_release_json(json: &str, current_version: &str) -> UpdateCheckResult {
    let parsed: GithubRelease = match serde_json::from_str(json) {
        Ok(r) => r,
        Err(err) => {
            return UpdateCheckResult::failed(
                current_version,
                format!("failed to parse GitHub release metadata: {err}"),
            );
        }
    };

    if parsed.draft {
        return UpdateCheckResult::empty(current_version);
    }

    let current_sv = parse_semver(current_version);
    let latest_sv = parse_semver(&parsed.tag_name).map(|mut sv| {
        if parsed.prerelease {
            sv.is_prerelease = true;
        }
        sv
    });
    let update_available = match (current_sv, latest_sv) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    };

    let summary_notes: String = parsed
        .body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(8)
        .collect::<Vec<_>>()
        .join("\n");

    UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version: Some(parsed.tag_name),
        update_available,
        release_notes: summary_notes,
        error: None,
    }
}

struct OwnedWinHttp(*mut c_void);

impl OwnedWinHttp {
    fn new(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }
}

impl Drop for OwnedWinHttp {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Valid WinHTTP handle closed once on drop.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Performs a single HTTPS `GET https://{host}{path}` (port 443, default WinHTTP redirect
/// policy, which refuses HTTPS -> HTTP downgrades) and returns at most [`MAX_RESPONSE_BYTES`].
fn winhttp_https_get_bytes(host: &str, path: &str) -> Result<Vec<u8>, String> {
    let ua = encode_wide(concat!(
        "frame-rust/",
        env!("CARGO_PKG_VERSION"),
        " (Windows NT 10.0; Win64; x64)"
    ));
    let host_w = encode_wide(host);
    let verb_w = encode_wide("GET");
    let path_w = encode_wide(path);

    // SAFETY: Standard WinHTTP session -> connection -> HTTPS request wrapped in RAII handles.
    let session = OwnedWinHttp::new(unsafe {
        WinHttpOpen(
            PCWSTR::from_raw(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })
    .ok_or_else(|| "WinHttpOpen failed".to_string())?;

    // SAFETY: Valid WinHTTP session handle and NUL-terminated UTF-16 host string.
    let connect = OwnedWinHttp::new(unsafe {
        WinHttpConnect(session.0, PCWSTR::from_raw(host_w.as_ptr()), 443, 0)
    })
    .ok_or_else(|| format!("WinHttpConnect({host}) failed"))?;

    // SAFETY: Valid WinHTTP connection handle; HTTPS flag enabled.
    let request = OwnedWinHttp::new(unsafe {
        WinHttpOpenRequest(
            connect.0,
            PCWSTR::from_raw(verb_w.as_ptr()),
            PCWSTR::from_raw(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })
    .ok_or_else(|| "WinHttpOpenRequest failed".to_string())?;

    let hdr = encode_wide("Accept: application/vnd.github+json\r\n");
    // SAFETY: Valid WinHTTP request handle and UTF-16 header slice.
    unsafe {
        let _ = WinHttpAddRequestHeaders(request.0, &hdr[..hdr.len() - 1], 0);
    }

    // SAFETY: Sends prepared HTTPS GET request and awaits response headers.
    unsafe {
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)
            .map_err(|e| format!("HTTPS request failed: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("HTTPS response failed: {e}"))?;
    }

    const CHUNK_CAP: usize = 32 * 1024;
    let mut out: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; CHUNK_CAP];
    loop {
        let mut avail: u32 = 0;
        // SAFETY: Valid request handle and writable `avail`.
        unsafe {
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(CHUNK_CAP);
        if out.len().saturating_add(to_read) > MAX_RESPONSE_BYTES {
            return Err("update metadata response exceeded the 1 MiB safety limit".to_string());
        }
        let mut read: u32 = 0;
        // SAFETY: Valid buffer slice for `to_read` bytes.
        unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                to_read as u32,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_handles_prerelease_and_major_bumps() {
        let beta = parse_semver("v0.2.1-beta").unwrap();
        let stable_same = parse_semver("0.2.1").unwrap();
        let v1 = parse_semver("v1.0.0").unwrap();
        let v1_1 = parse_semver("1.1.0").unwrap();

        assert!(stable_same > beta);
        assert!(v1 > stable_same);
        assert!(v1_1 > v1);
    }

    #[test]
    fn parses_github_release_payload_and_reports_notify_only_result() {
        let sample = r###"{
            "tag_name": "v1.1.0",
            "html_url": "https://evil.example.com/ignored",
            "body": "## Highlights\n- Faster startup\n- New shaders",
            "prerelease": false,
            "draft": false,
            "assets": [
                {
                    "name": "frame-rust-v1.1.0-win64-setup.msi",
                    "browser_download_url": "https://evil.example.com/a.msi",
                    "size": 6098944
                }
            ]
        }"###;
        let res = parse_github_release_json(sample, "1.0.0");
        assert!(res.update_available);
        assert_eq!(res.latest_version.as_deref(), Some("v1.1.0"));
        assert!(res.release_notes.contains("Faster startup"));
        assert!(res.error.is_none());

        let up_to_date = parse_github_release_json(sample, "1.1.0");
        assert!(!up_to_date.update_available);
    }

    #[test]
    fn serialized_result_never_exposes_download_or_remote_urls() {
        let sample = r#"{
            "tag_name": "v9.9.9",
            "html_url": "https://evil.example.com/page",
            "assets": [{ "name": "x.msi", "browser_download_url": "https://evil.example.com/x.msi" }]
        }"#;
        let res = parse_github_release_json(sample, "1.0.0");
        let json = serde_json::to_string(&res).unwrap();
        assert!(!json.contains("evil.example.com"));
        assert!(!json.contains(".msi"));
    }

    #[test]
    fn draft_and_malformed_payloads_do_not_report_updates() {
        let draft = r#"{ "tag_name": "v9.0.0", "draft": true }"#;
        assert!(!parse_github_release_json(draft, "1.0.0").update_available);

        let bad = parse_github_release_json("not json", "1.0.0");
        assert!(!bad.update_available);
        assert!(bad.error.is_some());
    }

    #[test]
    fn update_page_url_is_fixed_github_releases_page() {
        assert_eq!(
            update_page_url(),
            "https://github.com/aliumutidiz/frame-rust/releases/latest"
        );
    }
}
