//! Data model for `project.json`, `scene.json`, materials, effects,
//! particle systems, and puppet rigs.

/// Returns the crate identifier for smoke testing the workspace layout.
#[must_use]
pub const fn crate_name() -> &'static str {
    "frame-scene"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_smoke_test() {
        assert_eq!(crate_name(), "frame-scene");
    }
}
