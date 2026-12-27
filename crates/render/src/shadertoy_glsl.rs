//! Shadertoy-style fragment shader support, pure part (no GPU, no windowing).
//!
//! A *shader wallpaper* is a single GLSL file that defines
//! `void mainImage(out vec4 fragColor, in vec2 fragCoord)`, the same entry point Shadertoy's
//! "Image" tab uses. This module wraps that user code into a Vulkan-flavoured GLSL 450 fragment
//! shader, translates it to WGSL with `naga`, and packs the per-frame inputs
//! (`iResolution`, `iTime`, `iTimeDelta`, `iFrame`, `iFrameRate`, `iMouse`, `iDate`).
//!
//! Supported: everything `naga`'s GLSL front-end accepts for a single pass.
//! Not supported (explicit error, never silently ignored): `iChannel0..3` textures/buffers,
//! `iChannelTime`, `iChannelResolution`, `iSampleRate`, and multi-pass (`Buffer A..D`) shaders.
//!
//! Written from the publicly documented Shadertoy input names; no third-party code is used.

use std::fmt;

/// Number of bytes of the per-frame uniform block (`4 x vec4`).
pub const UNIFORM_BYTES: usize = 64;

/// Maximum accepted size of a shader source file.
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;

/// Names that are provided to the shader as macros over the uniform block.
const PROVIDED_INPUTS: [&str; 7] = [
    "iResolution",
    "iTime",
    "iTimeDelta",
    "iFrame",
    "iFrameRate",
    "iMouse",
    "iDate",
];

/// Inputs that exist on Shadertoy but are not implemented here.
const UNSUPPORTED_PREFIXES: [&str; 3] = ["iChannel", "iSampleRate", "iChannelTime"];

const PREFIX: &str = "#version 450
layout(set = 0, binding = 0) uniform FrameShadertoyInputs {
    vec4 _frame_res;
    vec4 _frame_mouse;
    vec4 _frame_date;
    vec4 _frame_time;
};
layout(location = 0) out vec4 _frame_out_color;
#define iResolution (_frame_res.xyz)
#define iMouse (_frame_mouse)
#define iDate (_frame_date)
#define iTime (_frame_time.x)
#define iTimeDelta (_frame_time.y)
#define iFrame (int(_frame_time.z))
#define iFrameRate (_frame_time.w)
";

const SUFFIX: &str = "
void main() {
    vec4 _frame_color = vec4(0.0, 0.0, 0.0, 1.0);
    vec2 _frame_coord = vec2(gl_FragCoord.x, _frame_res.y - gl_FragCoord.y);
    int _frame_flip = int(_frame_res.w);
    if ((_frame_flip & 1) != 0) {
        _frame_coord.x = _frame_res.x - _frame_coord.x;
    }
    if ((_frame_flip & 2) != 0) {
        _frame_coord.y = _frame_res.y - _frame_coord.y;
    }
    mainImage(_frame_color, _frame_coord);
    _frame_out_color = vec4(_frame_color.rgb, 1.0);
}
";

/// Errors produced while preparing a shader wallpaper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShadertoyError {
    /// The source is empty or larger than [`MAX_SOURCE_BYTES`].
    BadSize(usize),
    /// No `mainImage` function was found.
    MissingMainImage,
    /// The shader uses an input that is not implemented (for example `iChannel0`).
    Unsupported(String),
    /// `naga` could not parse the GLSL. Line numbers refer to the user's file.
    GlslParse(String),
    /// `naga` validation failed.
    Validate(String),
    /// WGSL code generation failed.
    WgslEmit(String),
}

impl fmt::Display for ShadertoyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadSize(n) => write!(
                f,
                "shader source must be between 1 byte and {MAX_SOURCE_BYTES} bytes (got {n})"
            ),
            Self::MissingMainImage => {
                write!(
                    f,
                    "shader must define `void mainImage(out vec4 fragColor, in vec2 fragCoord)`"
                )
            }
            Self::Unsupported(what) => write!(f, "unsupported Shadertoy feature: {what}"),
            Self::GlslParse(msg) => write!(f, "GLSL error: {msg}"),
            Self::Validate(msg) => write!(f, "shader validation error: {msg}"),
            Self::WgslEmit(msg) => write!(f, "WGSL generation error: {msg}"),
        }
    }
}

impl std::error::Error for ShadertoyError {}

/// Removes `//` and `/* */` comments, keeping line breaks so line numbers stay stable.
fn strip_comments(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                if b[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else {
            // Copy one full UTF-8 character.
            let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&src[i..i + ch_len]);
            i += ch_len;
        }
    }
    out
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Returns `true` when `ident` appears in `code` as a whole identifier.
fn contains_ident(code: &str, ident: &str) -> bool {
    find_ident_with_prefix(code, ident, false)
}

/// Returns `true` when an identifier in `code` starts with `prefix` (and is not preceded by an
/// identifier character).
fn contains_ident_prefix(code: &str, prefix: &str) -> bool {
    find_ident_with_prefix(code, prefix, true)
}

fn find_ident_with_prefix(code: &str, needle: &str, prefix_only: bool) -> bool {
    let b = code.as_bytes();
    let mut from = 0;
    while let Some(pos) = code[from..].find(needle) {
        let start = from + pos;
        let end = start + needle.len();
        let before_ok = start == 0 || !is_ident_byte(b[start - 1]);
        let after_ok = prefix_only || end >= b.len() || !is_ident_byte(b[end]);
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

/// Drops lines that only re-declare a provided input (`uniform vec3 iResolution;`) or set a
/// `#version`, which is common when a shader was copied from another tool. Line count is kept
/// (dropped lines become empty) so reported line numbers stay correct.
fn sanitize_user_source(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let t = line.trim();
        let is_version = t.starts_with("#version");
        let is_input_decl = t.starts_with("uniform")
            && t.ends_with(';')
            && PROVIDED_INPUTS.iter().any(|name| contains_ident(t, name));
        if !(is_version || is_input_decl) {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Number of lines the wrapper adds before the user's code.
#[must_use]
pub fn prefix_line_count() -> usize {
    PREFIX.matches('\n').count()
}

/// Builds the complete GLSL 450 fragment shader around the user's `mainImage` code.
///
/// # Errors
/// Fails when the source has a bad size, lacks `mainImage`, or uses an unsupported input.
pub fn wrap_user_source(src: &str) -> Result<String, ShadertoyError> {
    if src.trim().is_empty() || src.len() > MAX_SOURCE_BYTES {
        return Err(ShadertoyError::BadSize(src.len()));
    }
    let no_comments = strip_comments(src);
    if !contains_ident(&no_comments, "mainImage") {
        return Err(ShadertoyError::MissingMainImage);
    }
    for prefix in UNSUPPORTED_PREFIXES {
        if contains_ident_prefix(&no_comments, prefix) {
            return Err(ShadertoyError::Unsupported(format!(
                "`{prefix}*` (textures, buffers and audio inputs are not available yet; \
                 only a single image pass with iResolution/iTime/iTimeDelta/iFrame/iFrameRate/iMouse/iDate)"
            )));
        }
    }
    let clean = sanitize_user_source(src);
    let mut out = String::with_capacity(PREFIX.len() + clean.len() + SUFFIX.len());
    out.push_str(PREFIX);
    out.push_str(&clean);
    out.push_str(SUFFIX);
    Ok(out)
}

/// Translates a Shadertoy-style `mainImage` shader to a WGSL fragment module.
///
/// The WGSL module has one fragment entry point named `main`, reads the uniform block at
/// `@group(0) @binding(0)` and writes `@location(0)`. A separate vertex stage is required.
///
/// # Errors
/// Returns a [`ShadertoyError`] describing the first problem found.
pub fn compile_to_wgsl(src: &str) -> Result<String, ShadertoyError> {
    use naga::back::wgsl;
    use naga::front::glsl::{Frontend, Options};
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    let glsl = wrap_user_source(src)?;
    let skip = prefix_line_count();

    let mut frontend = Frontend::default();
    let opts = Options::from(naga::ShaderStage::Fragment);
    let module = frontend.parse(&opts, &glsl).map_err(|errs| {
        let msg = errs
            .errors
            .iter()
            .take(3)
            .map(|e| {
                let line = e.meta.location(&glsl).line_number as usize;
                if line > skip {
                    format!("line {}: {}", line - skip, e.kind)
                } else {
                    e.kind.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("; ");
        ShadertoyError::GlslParse(msg)
    })?;

    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    let info = validator
        .validate(&module)
        .map_err(|e| ShadertoyError::Validate(e.emit_to_string(&glsl)))?;

    wgsl::write_string(&module, &info, wgsl::WriterFlags::empty())
        .map_err(|e| ShadertoyError::WgslEmit(e.to_string()))
}

/// Vertex entry point name in the module returned by [`compile_to_full_wgsl`].
pub const VERTEX_ENTRY: &str = "vs_main";

/// Fragment entry point name in the module returned by [`compile_to_full_wgsl`].
pub const FRAGMENT_ENTRY: &str = "main";

/// Fullscreen-triangle vertex stage, appended to the translated fragment module.
const VERTEX_WGSL: &str = "
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0, 1.0),
        vec2<f32>(3.0, 1.0),
    );
    return vec4<f32>(corners[idx], 0.0, 1.0);
}
";

/// Translates the user's shader and appends the fullscreen-triangle vertex stage, producing one
/// WGSL module with entry points [`VERTEX_ENTRY`] and [`FRAGMENT_ENTRY`].
///
/// # Errors
/// Same as [`compile_to_wgsl`].
pub fn compile_to_full_wgsl(src: &str) -> Result<String, ShadertoyError> {
    let mut wgsl = compile_to_wgsl(src)?;
    wgsl.push('\n');
    wgsl.push_str(VERTEX_WGSL);
    Ok(wgsl)
}

/// Per-frame values exposed to the shader.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadertoyInputs {
    /// Viewport size in pixels (`iResolution.xy`).
    pub resolution: [f32; 2],
    /// Seconds since the wallpaper started (`iTime`).
    pub time: f32,
    /// Seconds since the previous rendered frame (`iTimeDelta`).
    pub time_delta: f32,
    /// Frame counter (`iFrame`).
    pub frame: u32,
    /// Measured frame rate (`iFrameRate`).
    pub frame_rate: f32,
    /// `iMouse` (see [`MouseTracker`]).
    pub mouse: [f32; 4],
    /// `iDate`: year, month (0-11), day (1-31), seconds since local midnight.
    pub date: [f32; 4],
    /// Show the picture mirrored horizontally / vertically.
    pub flip: [bool; 2],
}

impl ShadertoyInputs {
    /// Packs the inputs into the uniform block layout declared by the wrapper.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; UNIFORM_BYTES] {
        let floats: [f32; 16] = [
            self.resolution[0],
            self.resolution[1],
            1.0,
            f32::from(u8::from(self.flip[0]) + 2 * u8::from(self.flip[1])),
            self.mouse[0],
            self.mouse[1],
            self.mouse[2],
            self.mouse[3],
            self.date[0],
            self.date[1],
            self.date[2],
            self.date[3],
            self.time,
            self.time_delta,
            self.frame as f32,
            self.frame_rate,
        ];
        let mut out = [0_u8; UNIFORM_BYTES];
        for (i, f) in floats.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&f.to_ne_bytes());
        }
        out
    }
}

/// Builds `iDate` from a local calendar date (`month1` is 1-12, as Windows reports it).
#[must_use]
pub fn date_vec4(year: i32, month1: u32, day: u32, seconds_since_midnight: f32) -> [f32; 4] {
    [
        year as f32,
        month1.saturating_sub(1) as f32,
        day as f32,
        seconds_since_midnight,
    ]
}

/// Tracks `iMouse` following Shadertoy's convention.
///
/// * `xy`: cursor position in pixels, origin at the bottom-left.
/// * `z`: click position x while the button is held (positive), negated after release.
/// * `w`: click position y while the button has just been pressed (positive), negated otherwise.
///
/// When the cursor is not over this surface the last known values are kept.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MouseTracker {
    value: [f32; 4],
    was_down: bool,
}

impl MouseTracker {
    /// Updates the tracker. `cursor_norm` is the cursor in `[0,1]` with the origin at the
    /// top-left (as the desktop host reports it); `resolution` is the surface size in pixels.
    pub fn update(
        &mut self,
        cursor_norm: Option<(f32, f32)>,
        left_down: bool,
        resolution: [f32; 2],
    ) -> [f32; 4] {
        if let Some((nx, ny)) = cursor_norm {
            let x = nx.clamp(0.0, 1.0) * resolution[0];
            let y = (1.0 - ny.clamp(0.0, 1.0)) * resolution[1];
            self.value[0] = x;
            self.value[1] = y;
            if left_down && !self.was_down {
                self.value[2] = x;
                self.value[3] = y;
            } else if left_down {
                self.value[2] = self.value[2].abs();
                self.value[3] = -self.value[3].abs();
            } else {
                self.value[2] = -self.value[2].abs();
                self.value[3] = -self.value[3].abs();
            }
            self.was_down = left_down;
        }
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &str = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec3 col = 0.5 + 0.5 * cos(iTime + uv.xyx + vec3(0.0, 2.0, 4.0));
    fragColor = vec4(col, 1.0);
}";

    #[test]
    fn classic_shadertoy_default_shader_compiles_to_wgsl() {
        let wgsl = compile_to_wgsl(SIMPLE).expect("default shader should compile");
        assert!(
            wgsl.contains("@fragment"),
            "no fragment entry point:\n{wgsl}"
        );
        assert!(
            wgsl.contains("@group(0) @binding(0)"),
            "uniform binding missing:\n{wgsl}"
        );
        assert!(
            wgsl.contains("@location(0)"),
            "color output missing:\n{wgsl}"
        );
        assert!(
            wgsl.contains("@builtin(position)"),
            "fragcoord input missing:\n{wgsl}"
        );
    }

    #[test]
    fn bundled_example_wallpapers_compile() {
        let examples = [
            (
                "plasma",
                include_str!("../../../docs/examples/shader-wallpapers/plasma/shader.glsl"),
            ),
            (
                "aurora",
                include_str!("../../../docs/examples/shader-wallpapers/aurora/shader.glsl"),
            ),
            (
                "mouse-ripples",
                include_str!("../../../docs/examples/shader-wallpapers/mouse-ripples/shader.glsl"),
            ),
        ];
        for (name, src) in examples {
            compile_to_full_wgsl(src)
                .unwrap_or_else(|e| panic!("example `{name}` must compile: {e}"));
        }
    }

    #[test]
    fn full_module_parses_validates_and_has_both_entry_points() {
        let wgsl = compile_to_full_wgsl(SIMPLE).unwrap();
        let module = naga::front::wgsl::parse_str(&wgsl)
            .unwrap_or_else(|e| panic!("combined WGSL must parse: {}", e.emit_to_string(&wgsl)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("combined WGSL must validate without optional capabilities");
        let names: Vec<(&str, naga::ShaderStage)> = module
            .entry_points
            .iter()
            .map(|e| (e.name.as_str(), e.stage))
            .collect();
        assert!(
            names.contains(&(VERTEX_ENTRY, naga::ShaderStage::Vertex)),
            "{names:?}"
        );
        assert!(
            names.contains(&(FRAGMENT_ENTRY, naga::ShaderStage::Fragment)),
            "{names:?}"
        );
    }

    #[test]
    fn helper_functions_loops_and_defines_compile() {
        let src = "#define PI 3.14159265
float hash(vec2 p) { return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453); }
mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, -s, s, c); }
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    uv *= rot(iTime * 0.1);
    float acc = 0.0;
    for (int i = 0; i < 6; i++) {
        float fi = float(i);
        acc += hash(floor(uv * (4.0 + fi)) + fi) / (1.0 + fi);
    }
    vec3 m = vec3(iMouse.xy / iResolution.xy, float(iFrame % 60) / 60.0);
    fragColor = vec4(acc * m + 0.1 * sin(PI * iDate.w * 0.001 + iTimeDelta + iFrameRate), 1.0);
}";
        compile_to_wgsl(src).expect("shader using all inputs, helpers and a loop should compile");
    }

    #[test]
    fn redeclared_inputs_and_version_lines_are_tolerated() {
        let src = "#version 330 core
uniform vec3 iResolution;
uniform float iTime;
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    fragColor = vec4(fragCoord / iResolution.xy, 0.5 + 0.5 * sin(iTime), 1.0);
}";
        compile_to_wgsl(src).expect("redeclared inputs must be dropped, not break the build");
    }

    #[test]
    fn non_ascii_comments_and_crlf_line_endings_are_accepted() {
        let src = "// Degradé animado — colores cálidos ñandú ✨\r\n\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {\r\n\
    /* comentario\r\n   de varias líneas: áéíóú */\r\n\
    fragColor = vec4(fragCoord / iResolution.xy, 0.5, 1.0); // ¡listo!\r\n\
}\r\n";
        compile_to_wgsl(src).expect("UTF-8 comments and CRLF must not break translation");
    }

    #[test]
    fn missing_main_image_is_reported() {
        let err = compile_to_wgsl("void main() {}").unwrap_err();
        assert_eq!(err, ShadertoyError::MissingMainImage);
        // A mention only inside a comment does not count.
        let err = compile_to_wgsl("// mainImage goes here\nvoid foo() {}").unwrap_err();
        assert_eq!(err, ShadertoyError::MissingMainImage);
    }

    #[test]
    fn ichannel_inputs_are_rejected_with_a_clear_message() {
        let src =
            "void mainImage(out vec4 c, in vec2 p) { c = texture(iChannel0, p / iResolution.xy); }";
        match compile_to_wgsl(src) {
            Err(ShadertoyError::Unsupported(msg)) => assert!(msg.contains("iChannel")),
            other => panic!("expected Unsupported, got {other:?}"),
        }
        // Mentioning it in a comment is fine.
        let ok =
            "// uses no iChannel0 at all\nvoid mainImage(out vec4 c, in vec2 p) { c = vec4(1.0); }";
        compile_to_wgsl(ok).expect("comments must not trigger the unsupported check");
    }

    #[test]
    fn empty_and_oversized_sources_are_rejected() {
        assert_eq!(
            compile_to_wgsl("   \n").unwrap_err(),
            ShadertoyError::BadSize(4)
        );
        let big = "x".repeat(MAX_SOURCE_BYTES + 1);
        assert!(matches!(
            compile_to_wgsl(&big),
            Err(ShadertoyError::BadSize(_))
        ));
    }

    #[test]
    fn parse_errors_report_the_line_of_the_users_file() {
        let src = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    fragColor = vec4(1.0);
    this_function_does_not_exist(3);
}";
        match compile_to_wgsl(src) {
            Err(ShadertoyError::GlslParse(msg)) => {
                assert!(msg.contains("line 3"), "wrong line in `{msg}`");
            }
            other => panic!("expected GlslParse, got {other:?}"),
        }
    }

    #[test]
    fn fragcoord_is_flipped_to_a_bottom_left_origin() {
        let glsl = wrap_user_source(SIMPLE).unwrap();
        assert!(glsl.contains("_frame_res.y - gl_FragCoord.y"));
    }

    #[test]
    fn uniform_block_packs_16_floats_in_declared_order() {
        let inputs = ShadertoyInputs {
            resolution: [1920.0, 1080.0],
            time: 12.5,
            time_delta: 0.016,
            frame: 750,
            frame_rate: 60.0,
            mouse: [10.0, 20.0, -30.0, -40.0],
            date: date_vec4(2026, 12, 20, 3600.0),
            flip: [true, true],
        };
        let bytes = inputs.to_bytes();
        let f = |i: usize| f32::from_ne_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([f(0), f(1), f(2), f(3)], [1920.0, 1080.0, 1.0, 3.0]);
        assert_eq!([f(4), f(5), f(6), f(7)], [10.0, 20.0, -30.0, -40.0]);
        assert_eq!([f(8), f(9), f(10), f(11)], [2026.0, 11.0, 20.0, 3600.0]);
        assert_eq!([f(12), f(13), f(14), f(15)], [12.5, 0.016, 750.0, 60.0]);
    }

    #[test]
    fn mouse_follows_shadertoy_sign_convention() {
        let mut m = MouseTracker::default();
        let res = [200.0, 100.0];
        // Hover only: position tracked, click values stay non-positive.
        let v = m.update(Some((0.5, 0.25)), false, res);
        assert_eq!([v[0], v[1]], [100.0, 75.0]);
        assert!(v[2] <= 0.0 && v[3] <= 0.0);
        // Press: z and w positive and equal to the click position.
        let v = m.update(Some((0.5, 0.25)), true, res);
        assert_eq!([v[2], v[3]], [100.0, 75.0]);
        // Drag: z stays positive, w goes negative.
        let v = m.update(Some((0.75, 0.5)), true, res);
        assert_eq!([v[0], v[1]], [150.0, 50.0]);
        assert!(v[2] > 0.0 && v[3] < 0.0);
        // Release: both negative.
        let v = m.update(Some((0.75, 0.5)), false, res);
        assert!(v[2] < 0.0 && v[3] < 0.0);
        // Cursor on another monitor: last value is kept.
        let kept = m.update(None, false, res);
        assert_eq!(kept, v);
    }
}
