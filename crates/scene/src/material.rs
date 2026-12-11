//! Clean-room `serde` data model for Wallpaper Engine `models/*.json` and `materials/*.json`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Parsed `models/*.json` definition referenced by an image/model scene object.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ModelDefinition {
    /// Relative path to `materials/*.json`.
    #[serde(default)]
    pub material: Option<String>,
    /// Optional `.mdl` puppet mesh path.
    #[serde(default)]
    pub puppet: Option<String>,
    /// Auto-size flag from texture dimensions.
    #[serde(default)]
    pub autosize: Option<bool>,
    /// Explicit model width.
    #[serde(default)]
    pub width: Option<f64>,
    /// Explicit model height.
    #[serde(default)]
    pub height: Option<f64>,
    /// Optional cropping/padding flags.
    #[serde(default)]
    pub cropoffset: Option<String>,
    /// All unmodeled JSON fields (never silently discarded).
    #[serde(flatten)]
    pub unknown_fields: BTreeMap<String, Value>,
}

impl ModelDefinition {
    /// Parses a model JSON document from a string slice.
    pub fn parse_str(json: &str) -> std::result::Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Appends every unknown field path under `prefix` into `out`.
    pub fn collect_unknown_fields(&self, prefix: &str, out: &mut Vec<String>) {
        for key in self.unknown_fields.keys() {
            out.push(format!("{prefix}.{key}"));
        }
    }
}

/// Parsed `materials/*.json` definition containing one or more render passes.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct MaterialDefinition {
    /// Ordered render passes for this material.
    #[serde(default)]
    pub passes: Vec<MaterialPass>,
    /// All unmodeled top-level fields.
    #[serde(flatten)]
    pub unknown_fields: BTreeMap<String, Value>,
}

impl MaterialDefinition {
    /// Parses a material JSON document from a string slice.
    pub fn parse_str(json: &str) -> std::result::Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Appends every unknown field path under `prefix` into `out`.
    pub fn collect_unknown_fields(&self, prefix: &str, out: &mut Vec<String>) {
        for key in self.unknown_fields.keys() {
            out.push(format!("{prefix}.{key}"));
        }
        for (idx, pass) in self.passes.iter().enumerate() {
            pass.collect_unknown_fields(&format!("{prefix}.passes[{idx}]"), out);
        }
    }
}

/// A single shader pass inside `materials/*.json`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct MaterialPass {
    /// Blend mode (`normal`, `additive`, `translucent`, `multiply`, `screen`, ...).
    #[serde(default)]
    pub blending: Option<String>,
    /// Face culling mode (`nocull`, `normal`, ...).
    #[serde(default)]
    pub cullmode: Option<String>,
    /// Depth test mode (`disabled`, `enabled`, ...).
    #[serde(default)]
    pub depthtest: Option<String>,
    /// Depth write mode (`disabled`, `enabled`, ...).
    #[serde(default)]
    pub depthwrite: Option<String>,
    /// Shader base name (e.g. `"genericimage2"`, `"effects/waterwaves"`).
    #[serde(default)]
    pub shader: Option<String>,
    /// Bound texture slots (`textures[0]` = `g_Texture0`, etc.; `None` for empty slots).
    #[serde(default)]
    pub textures: Vec<Option<String>>,
    /// Shader preprocessor combo toggles (`#define NAME VALUE`).
    #[serde(default)]
    pub combos: BTreeMap<String, Value>,
    /// Uniform constant overrides.
    #[serde(default)]
    pub constantshadervalues: BTreeMap<String, Value>,
    /// Optional render target output name.
    #[serde(default)]
    pub target: Option<String>,
    /// All unmodeled pass fields.
    #[serde(flatten)]
    pub unknown_fields: BTreeMap<String, Value>,
}

impl MaterialPass {
    /// Appends every unknown field path under `prefix` into `out`.
    pub fn collect_unknown_fields(&self, prefix: &str, out: &mut Vec<String>) {
        for key in self.unknown_fields.keys() {
            out.push(format!("{prefix}.{key}"));
        }
    }
}
