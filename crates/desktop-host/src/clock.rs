//! Local wall-clock helpers.

use windows::Win32::System::SystemInformation::GetLocalTime;

/// Returns the local date as `(year, month 1-12, day 1-31, seconds since local midnight)`.
///
/// Used for Shadertoy-style `iDate`. Seconds carry millisecond precision.
#[must_use]
pub fn local_date_parts() -> (i32, u32, u32, f32) {
    // SAFETY: `GetLocalTime` takes no arguments and returns a plain-old-data `SYSTEMTIME`.
    let st = unsafe { GetLocalTime() };
    let seconds = f32::from(st.wHour) * 3600.0
        + f32::from(st.wMinute) * 60.0
        + f32::from(st.wSecond)
        + f32::from(st.wMilliseconds) / 1000.0;
    (
        i32::from(st.wYear),
        u32::from(st.wMonth),
        u32::from(st.wDay),
        seconds,
    )
}
