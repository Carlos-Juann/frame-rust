//! Safe Win32 RAII `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` auto-start manager.
//!
//! Never modifies the Windows Registry unless the user explicitly toggles **Start with Windows**
//! in Settings and saves.

use std::path::Path;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::PCWSTR;

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "frame-rust";

/// RAII wrapper around an opened Win32 `HKEY`.
struct OwnedRegKey(HKEY);

impl Drop for OwnedRegKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was successfully opened by `RegOpenKeyExW` and is owned here.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Formats the quoted Windows `Run` command line launching `exe_path` directly into the tray.
#[must_use]
pub fn format_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\" --minimized", exe_path.display())
}

/// Returns `true` if `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\frame-rust` is present.
#[must_use]
pub fn is_autostart_enabled() -> bool {
    let subkey = encode_wide(RUN_SUBKEY);
    let mut raw = HKEY::default();
    // SAFETY: `subkey` is NUL-terminated UTF-16 and `raw` receives the opened key handle.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_QUERY_VALUE,
            &mut raw,
        )
    };
    if status.is_err() {
        return false;
    }
    let key = OwnedRegKey(raw);
    let name = encode_wide(VALUE_NAME);
    let mut byte_len = 0u32;
    // SAFETY: Querying value presence/size with `None` data pointer is documented Win32 behavior.
    let q = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(name.as_ptr()),
            None,
            None,
            None,
            Some(&mut byte_len),
        )
    };
    q.is_ok() && byte_len > 2
}

/// Enables or disables automatic startup under `HKCU\...\Run` for the current `frame-ui` executable.
pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    let subkey = encode_wide(RUN_SUBKEY);
    let mut raw = HKEY::default();
    // SAFETY: `subkey` is NUL-terminated UTF-16 and `raw` receives the opened key handle.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut raw,
        )
    };
    if status.is_err() {
        return Err(format!("Failed to open HKCU Run registry key: {status:?}"));
    }
    let key = OwnedRegKey(raw);
    let name = encode_wide(VALUE_NAME);

    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Failed to locate frame-ui executable path: {e}"))?;
        let cmd = format_autostart_command(&exe);
        let wide = encode_wide(&cmd);
        let bytes =
            // SAFETY: `wide` is a valid aligned `Vec<u16>` slice reinterpreted as little-endian bytes for `REG_SZ`.
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
        // SAFETY: `key.0` is open with `KEY_SET_VALUE`, `name` is NUL-terminated, and `bytes` is NUL-terminated UTF-16.
        let res =
            unsafe { RegSetValueExW(key.0, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes)) };
        if res.is_err() {
            return Err(format!(
                "Failed to write HKCU Run auto-start entry: {res:?}"
            ));
        }
    } else {
        // SAFETY: `key.0` is open with `KEY_SET_VALUE` and `name` is NUL-terminated UTF-16.
        let res = unsafe { RegDeleteValueW(key.0, PCWSTR(name.as_ptr())) };
        // Deleting a non-existent value (`ERROR_FILE_NOT_FOUND = 2`) is already disabled.
        if res.is_err() && res.0 != 2 {
            return Err(format!(
                "Failed to remove HKCU Run auto-start entry: {res:?}"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_quoted_minimized_autostart_command() {
        let cmd = format_autostart_command(Path::new(r"C:\Program Files\frame-rust\frame-ui.exe"));
        assert_eq!(
            cmd,
            r#""C:\Program Files\frame-rust\frame-ui.exe" --minimized"#
        );
    }

    #[test]
    fn read_only_autostart_query_succeeds_without_modifying_registry() {
        let _ = is_autostart_enabled();
    }
}
