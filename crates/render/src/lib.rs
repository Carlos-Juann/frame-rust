//! `wgpu` rendering pipeline, multi-pass effects, render targets, and
//! Wallpaper Engine shader translation via `naga`.

/// Returns the crate identifier for smoke testing the workspace layout.
#[must_use]
pub const fn crate_name() -> &'static str {
    "frame-render"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_smoke_test() {
        assert_eq!(crate_name(), "frame-render");
    }
}
