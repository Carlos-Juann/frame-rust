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
    /// Fullscreen model quad flag (e.g. `models/cloudsbg.json`).
    #[serde(default)]
    pub fullscreen: Option<bool>,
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
    /// Parses a material JSON document from a string slice (tolerating WE `//` line comments).
    pub fn parse_str(json: &str) -> std::result::Result<Self, serde_json::Error> {
        if json.contains("//") {
            let cleaned = strip_json_line_comments(json);
            serde_json::from_str(&cleaned)
        } else {
            serde_json::from_str(json)
        }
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
    /// Mapping from shader material key -> `project.json` user property key.
    #[serde(default)]
    pub usershadervalues: BTreeMap<String, String>,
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

/// Strips `//` line comments outside quoted JSON strings (used in a few stock WE materials like
/// `fantasticcar/materials/glass.json`).
fn strip_json_line_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.lines() {
        let mut in_str = false;
        let mut escaped = false;
        let bytes = line.as_bytes();
        let mut cut = line.len();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_str = false;
                }
            } else if b == b'"' {
                in_str = true;
            } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                cut = i;
                break;
            }
            i += 1;
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}

/// Parsed `effects/<name>/effect.json` multi-pass shader effect graph.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct EffectDefinition {
    /// Format version integer.
    #[serde(default)]
    pub version: Option<u32>,
    /// Display name or localization key.
    #[serde(default)]
    pub name: Option<String>,
    /// Ordered effect shader passes.
    #[serde(default)]
    pub passes: Vec<EffectPassSpec>,
    /// Named offscreen render targets (`_rt_*`) allocated for this effect.
    #[serde(default)]
    pub fbos: Vec<EffectFboSpec>,
    /// Optional replacement key.
    #[serde(default)]
    pub replacementkey: Option<String>,
    /// Optional dependency paths.
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// All unmodeled effect fields.
    #[serde(flatten)]
    pub unknown_fields: BTreeMap<String, Value>,
}

impl EffectDefinition {
    /// Parses an `effect.json` string.
    pub fn parse_str(json: &str) -> std::result::Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}

/// One pass inside `effect.json`'s `passes[]` array.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct EffectPassSpec {
    /// Path to `materials/effects/*.json`.
    #[serde(default)]
    pub material: Option<String>,
    /// Optional named FBO output target (e.g. `"_rt_HalfCompoBuffer1"`); `None` writes to layer output.
    #[serde(default)]
    pub target: Option<String>,
    /// Explicit texture slot bindings (`previous` or named `_rt_*` FBOs).
    #[serde(default)]
    pub bind: Vec<EffectPassBind>,
    /// Optional combo overrides.
    #[serde(default)]
    pub combos: BTreeMap<String, Value>,
    /// Optional uniform constant overrides.
    #[serde(default)]
    pub constantshadervalues: BTreeMap<String, Value>,
    /// Optional texture overrides.
    #[serde(default)]
    pub textures: Vec<Option<String>>,
    /// Optional command (`copy` etc.).
    #[serde(default)]
    pub command: Option<String>,
    /// Optional source FBO for `command: "copy"`.
    #[serde(default)]
    pub source: Option<String>,
    /// All unmodeled pass fields.
    #[serde(flatten)]
    pub unknown_fields: BTreeMap<String, Value>,
}

/// Texture binding entry inside `effect.json`'s `passes[i].bind[]`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct EffectPassBind {
    /// Source texture/FBO name (`"previous"` or `"_rt_..."`).
    #[serde(default)]
    pub name: String,
    /// Target sampler slot index (`0` -> `g_Texture0`, `1` -> `g_Texture1`, ...).
    #[serde(default)]
    pub index: usize,
}

/// Intermediate offscreen framebuffer declaration inside `effect.json`'s `fbos[]`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct EffectFboSpec {
    /// Logical FBO name (e.g. `"_rt_HalfCompoBuffer1"`).
    #[serde(default)]
    pub name: String,
    /// Resolution divisor relative to layer size (`2` = half width & height, `4` = quarter, `1` = full).
    #[serde(default)]
    pub scale: Option<f32>,
    /// Pixel format hint (e.g. `"rgba_backbuffer"`, `"rgba8888"`, `"rgba16161616f"`).
    #[serde(default)]
    pub format: Option<String>,
    /// Whether this FBO is unique/persistent across frames (e.g. fluid simulation / ripples).
    #[serde(default)]
    pub unique: Option<bool>,
    /// All unmodeled FBO fields.
    #[serde(flatten)]
    pub unknown_fields: BTreeMap<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_pass_effect_json_with_fbos_and_binds() {
        let json = r#"{
            "version": 1,
            "name": "shine",
            "passes": [
                {
                    "material": "materials/effects/shine_downsample2.json",
                    "target": "_rt_HalfCompoBuffer1",
                    "bind": [{ "name": "previous", "index": 0 }]
                },
                {
                    "material": "materials/effects/shine_combine.json",
                    "bind": [
                        { "name": "_rt_HalfCompoBuffer1", "index": 0 },
                        { "name": "previous", "index": 1 }
                    ]
                }
            ],
            "fbos": [
                { "name": "_rt_HalfCompoBuffer1", "scale": 2, "format": "rgba_backbuffer" }
            ]
        }"#;
        let eff = EffectDefinition::parse_str(json).expect("parse effect.json");
        assert_eq!(eff.passes.len(), 2);
        assert_eq!(
            eff.passes[0].target.as_deref(),
            Some("_rt_HalfCompoBuffer1")
        );
        assert_eq!(eff.passes[1].bind.len(), 2);
        assert_eq!(eff.passes[1].bind[1].name, "previous");
        assert_eq!(eff.passes[1].bind[1].index, 1);
        assert_eq!(eff.fbos.len(), 1);
        assert_eq!(eff.fbos[0].scale, Some(2.0));
    }

    #[test]
    fn parses_material_json_with_jsonc_line_comments() {
        let jsonc = r#"{
            "passes": [
                {
                    "blending": "translucent", // trailing comment
                    "shader": "glass",
                    // full line comment
                    "textures": ["http://example.invalid/keep_url_slashes"]
                }
            ]
        }"#;
        let mat = MaterialDefinition::parse_str(jsonc).expect("parse JSONC material");
        assert_eq!(mat.passes.len(), 1);
        assert_eq!(mat.passes[0].shader.as_deref(), Some("glass"));
        assert_eq!(
            mat.passes[0].textures[0].as_deref(),
            Some("http://example.invalid/keep_url_slashes")
        );
    }
}
