//! WASAPI loopback audio capture and FFT spectrum extraction matching
//! Wallpaper Engine's 128-band stereo audio array format.

/// Returns the crate identifier for smoke testing the workspace layout.
#[must_use]
pub const fn crate_name() -> &'static str {
    "frame-audio"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_smoke_test() {
        assert_eq!(crate_name(), "frame-audio");
    }
}
