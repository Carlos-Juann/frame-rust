//! SceneScript JavaScript runtime (engine choice between `boa_engine` and
//! `rquickjs` to be decided via benchmark).

/// Returns the crate identifier for smoke testing the workspace layout.
#[must_use]
pub const fn crate_name() -> &'static str {
    "frame-script"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_smoke_test() {
        assert_eq!(crate_name(), "frame-script");
    }
}
