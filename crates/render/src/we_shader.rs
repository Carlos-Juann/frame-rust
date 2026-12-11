//! Clean-room Wallpaper Engine shader dialect -> GLSL 450 -> `naga` IR -> WGSL translator.
//!
//! Translates WE's GLSL/HLSL hybrid (`#include`, `// [COMBO]`, `CAST2/3/4`, `mul()`,
//! `texSample2D`, `attribute`, `varying`, `gl_FragColor`, standalone `uniform`s)
//! into strict Vulkan GLSL 450 and validates + emits WGSL via `naga`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use naga::back::wgsl;
use naga::front::glsl::{self, Frontend};
use naga::valid::{Capabilities, ValidationFlags, Validator};

/// Shader pipeline stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeShaderStage {
    /// Vertex shader (`.vert`).
    Vertex,
    /// Fragment shader (`.frag`).
    Fragment,
}

/// Extracted metadata for a non-sampler uniform hoisted into `layout(std140, binding = 0)`.
#[derive(Debug, Clone, PartialEq)]
pub struct ReflectedUniform {
    /// Uniform identifier (e.g. `g_ModelViewProjectionMatrix`, `g_Time`, `g_Brightness`).
    pub name: String,
    /// GLSL type string (e.g. `mat4`, `vec4`, `float`).
    pub glsl_type: String,
    /// Optional array suffix (e.g. `[4]`).
    pub array_suffix: Option<String>,
    /// Exact byte offset inside the `std140` uniform buffer (reflected from `naga` IR).
    pub offset: u32,
    /// Exact byte size of this member (reflected from `naga` IR).
    pub size: u32,
    /// Optional `"material"` key from trailing WE JSON comment (`// {"material":"raylength",...}`).
    pub material_key: Option<String>,
    /// Optional `"default"` value from trailing WE JSON comment (`// {"default":0.4}`).
    pub default_value: Option<serde_json::Value>,
}

/// Extracted metadata for a `sampler2D`/`samplerCube` split into `(texture, sampler)` bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflectedSampler {
    /// Sampler identifier (e.g. `g_Texture0`).
    pub name: String,
    /// Bind group (`set`) index (`0` for vertex, `1` for fragment).
    pub group: u32,
    /// Binding index for `texture2D`/`textureCube`.
    pub texture_binding: u32,
    /// Binding index for `sampler`.
    pub sampler_binding: u32,
    /// Whether this binding is a cubemap (`samplerCube`).
    pub is_cube: bool,
    /// Optional `"default"` texture path from trailing WE JSON comment (e.g. `"util/noise"`).
    pub default_texture: Option<String>,
    /// Optional `"combo"` macro activated when this texture slot is bound (e.g. `"MASK"`).
    pub combo_name: Option<String>,
}

/// Lightweight sampler annotation discovered before full preprocessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplerAnnotation {
    /// Sampler slot index (`0` for `g_Texture0`, `1` for `g_Texture1`, ...).
    pub slot: usize,
    /// Optional `"combo"` macro name (e.g. `"MASK"`).
    pub combo_name: Option<String>,
    /// Optional `"default"` texture path (e.g. `"util/noise"`, `"util/clouds_256"`).
    pub default_texture: Option<String>,
}

/// Scans vertex + fragment WE shader sources for `uniform sampler2D g_TextureN; // { ... }`
/// annotations so callers can resolve default textures and texture-driven combo toggles
/// (such as `MASK=1` when slot 1 is bound) before translation.
#[must_use]
pub fn extract_sampler_annotations(vert_source: &str, frag_source: &str) -> Vec<SamplerAnnotation> {
    let mut by_slot: BTreeMap<usize, SamplerAnnotation> = BTreeMap::new();
    for src in [vert_source, frag_source] {
        for raw_line in src.lines() {
            let code_only = strip_line_comment(raw_line).trim();
            if let Some(rest) = code_only.strip_prefix("uniform ")
                && let Some((ty, name, _)) = parse_simple_decl(rest)
                && matches!(
                    ty.as_str(),
                    "sampler2D" | "samplerCube" | "sampler2DBackBuffer" | "sampler2DComparison"
                )
                && let Some(slot) = name
                    .strip_prefix("g_Texture")
                    .and_then(|s| s.parse::<usize>().ok())
            {
                let meta = parse_inline_json_comment(raw_line);
                let combo_name = meta
                    .as_ref()
                    .and_then(|v| v.get("combo"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let default_texture = meta
                    .as_ref()
                    .and_then(|v| v.get("default"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let entry = by_slot.entry(slot).or_insert_with(|| SamplerAnnotation {
                    slot,
                    combo_name: None,
                    default_texture: None,
                });
                if entry.combo_name.is_none() {
                    entry.combo_name = combo_name;
                }
                if entry.default_texture.is_none() {
                    entry.default_texture = default_texture;
                }
            }
        }
    }
    by_slot.into_values().collect()
}

/// Successfully translated and `naga`-validated shader output.
#[derive(Debug, Clone)]
pub struct TranslatedShader {
    /// Generated GLSL 450 source fed into `naga`.
    pub glsl_450: String,
    /// Validated WGSL output ready for `wgpu::ShaderSource::Wgsl`.
    pub wgsl: String,
    /// Bind group index (`0` for vertex, `1` for fragment).
    pub bind_group: u32,
    /// Non-sampler uniforms packed in binding 0 (`_WeUniforms`).
    pub uniforms: Vec<ReflectedUniform>,
    /// Total byte span of the `std140` uniform buffer (`0` if `uniforms` is empty).
    pub uniform_buffer_size: u32,
    /// Split `texture2D`/`sampler` bindings.
    pub samplers: Vec<ReflectedSampler>,
    /// Extracted `// [COMBO]` defaults.
    pub discovered_combos: BTreeMap<String, i64>,
    /// Assigned inter-stage `@location(N)` map for `varying`s (pass VS map into FS).
    pub varying_locations: BTreeMap<String, u32>,
    /// Assigned vertex input `@location(N)` map for `attribute`s (vertex stage only).
    pub attribute_locations: BTreeMap<String, u32>,
}

/// Error returned during WE shader translation or `naga` validation.
#[derive(Debug)]
pub enum ShaderTranslateError {
    /// Failed to resolve an `#include` file.
    MissingInclude(String),
    /// `naga` GLSL 450 parser error.
    GlslParse {
        /// Human-readable error message.
        message: String,
        /// Generated GLSL 450 (for diagnostics).
        glsl_450: String,
    },
    /// `naga` IR validation error.
    NagaValidate {
        /// Validation error string.
        message: String,
        /// Generated GLSL 450.
        glsl_450: String,
    },
    /// `naga` WGSL codegen error.
    WgslEmit(String),
}

impl fmt::Display for ShaderTranslateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingInclude(inc) => write!(f, "Missing shader #include `{inc}`"),
            Self::GlslParse { message, .. } => write!(f, "GLSL parse error: {message}"),
            Self::NagaValidate { message, .. } => write!(f, "naga validation error: {message}"),
            Self::WgslEmit(msg) => write!(f, "WGSL emit error: {msg}"),
        }
    }
}

impl std::error::Error for ShaderTranslateError {}

/// Translates a Wallpaper Engine shader source string into validated WGSL via `naga`.
///
/// `include_resolver` resolves `#include "foo.h"` paths against scene `.pkg` + local WE `assets/shaders/`.
pub fn translate_we_shader<F>(
    source: &str,
    stage: WeShaderStage,
    combos: &BTreeMap<String, i64>,
    varying_locations: Option<&BTreeMap<String, u32>>,
    include_resolver: F,
) -> Result<TranslatedShader, ShaderTranslateError>
where
    F: Fn(&str) -> Option<String>,
{
    // 1. Expand `#include` directives recursively & collect `// [COMBO]` default macros.
    let mut visited = HashSet::new();
    let expanded = expand_includes(source, &include_resolver, &mut visited, 0)?;

    let discovered_combos = extract_combo_defaults(&expanded);
    let mut defines: HashMap<String, i64> = HashMap::new();
    defines.insert("GLSL".to_string(), 1);
    defines.insert("HLSL".to_string(), 0);
    defines.insert("HIGHPRECISION".to_string(), 1);
    for (k, v) in &discovered_combos {
        defines.insert(k.clone(), *v);
    }
    for (k, v) in combos {
        defines.insert(k.clone(), *v);
    }

    // 2. Evaluate `#if` / `#ifdef` / `#ifndef` / `#elif` / `#else` / `#endif` conditionals
    //    so only active declarations get rewritten into UBOs / inputs / outputs.
    let active_src = preprocess_conditionals(&expanded, &mut defines);

    // 3. Rewrite legacy WE declarations (`uniform`, `attribute`, `varying`, `gl_FragColor`)
    //    into Vulkan GLSL 450 layout qualifiers.
    let bind_group = match stage {
        WeShaderStage::Vertex => 0,
        WeShaderStage::Fragment => 1,
    };
    let rewritten = rewrite_to_glsl_450(
        &active_src,
        stage,
        bind_group,
        varying_locations,
        &discovered_combos,
        combos,
    );
    let glsl_450 = rewritten.glsl;
    let mut uniforms = rewritten.uniforms;
    let samplers = rewritten.samplers;
    let final_varyings = rewritten.varying_locations;
    let attribute_locations = rewritten.attribute_locations;

    // 4. Parse GLSL 450 -> naga IR -> validate -> emit WGSL.
    let naga_stage = match stage {
        WeShaderStage::Vertex => naga::ShaderStage::Vertex,
        WeShaderStage::Fragment => naga::ShaderStage::Fragment,
    };
    let mut frontend = Frontend::default();
    let opts = glsl::Options::from(naga_stage);
    let module =
        frontend
            .parse(&opts, &glsl_450)
            .map_err(|errs| ShaderTranslateError::GlslParse {
                message: errs
                    .errors
                    .iter()
                    .take(3)
                    .map(|e| format!("{:?}: {}", e.meta, e.kind))
                    .collect::<Vec<_>>()
                    .join("; "),
                glsl_450: glsl_450.clone(),
            })?;

    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::all());
    let info = validator
        .validate(&module)
        .map_err(|err| ShaderTranslateError::NagaValidate {
            message: err.emit_to_string(&glsl_450),
            glsl_450: glsl_450.clone(),
        })?;

    // Extract exact std140 offsets and total uniform buffer span directly from naga IR.
    let uniform_buffer_size = reflect_ubo_layout(&module, &mut uniforms);

    let wgsl = wgsl::write_string(&module, &info, wgsl::WriterFlags::empty())
        .map_err(|e| ShaderTranslateError::WgslEmit(e.to_string()))?;

    Ok(TranslatedShader {
        glsl_450,
        wgsl,
        bind_group,
        uniforms,
        uniform_buffer_size,
        samplers,
        discovered_combos,
        varying_locations: final_varyings,
        attribute_locations,
    })
}

/// Convenience helper that translates a vertex + fragment shader pair while aligning
/// discovered `// [COMBO]` defaults and inter-stage `varying` `@location` indices between them.
pub fn translate_we_shader_pair<F>(
    vert_source: &str,
    frag_source: &str,
    combos: &BTreeMap<String, i64>,
    include_resolver: F,
) -> Result<(TranslatedShader, TranslatedShader), ShaderTranslateError>
where
    F: Fn(&str) -> Option<String>,
{
    // Merge `// [COMBO]` defaults across both stages so VS and FS never diverge on conditional varyings.
    let mut shared_combos = extract_combo_defaults(vert_source);
    for (k, v) in extract_combo_defaults(frag_source) {
        shared_combos.entry(k).or_insert(v);
    }
    for (k, v) in combos {
        shared_combos.insert(k.clone(), *v);
    }

    let vs = translate_we_shader(
        vert_source,
        WeShaderStage::Vertex,
        &shared_combos,
        None,
        &include_resolver,
    )?;
    let fs = translate_we_shader(
        frag_source,
        WeShaderStage::Fragment,
        &shared_combos,
        Some(&vs.varying_locations),
        &include_resolver,
    )?;
    Ok((vs, fs))
}

fn reflect_ubo_layout(module: &naga::Module, uniforms: &mut [ReflectedUniform]) -> u32 {
    if uniforms.is_empty() {
        return 0;
    }
    for (_, ty) in module.types.iter() {
        if ty.name.as_deref() == Some("_WeUniforms")
            && let naga::TypeInner::Struct { members, span } = &ty.inner
        {
            for member in members {
                if let Some(m_name) = member.name.as_deref()
                    && let Some(u) = uniforms.iter_mut().find(|u| u.name == m_name)
                {
                    u.offset = member.offset;
                    u.size = module.types[member.ty].inner.size(module.to_ctx());
                }
            }
            return *span;
        }
    }
    0
}

fn expand_includes<F>(
    source: &str,
    resolver: &F,
    visited: &mut HashSet<String>,
    depth: usize,
) -> Result<String, ShaderTranslateError>
where
    F: Fn(&str) -> Option<String>,
{
    if depth > 16 {
        return Ok(String::new());
    }
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("#include") {
            let inc = rest
                .trim()
                .trim_matches('"')
                .trim_matches('<')
                .trim_matches('>');
            if !inc.is_empty() && visited.insert(inc.to_string()) {
                let inc_src = resolver(inc)
                    .ok_or_else(|| ShaderTranslateError::MissingInclude(inc.to_string()))?;
                let expanded = expand_includes(&inc_src, resolver, visited, depth + 1)?;
                out.push_str("// --- begin include ");
                out.push_str(inc);
                out.push_str(" ---\n");
                out.push_str(&expanded);
                out.push_str("\n// --- end include ");
                out.push_str(inc);
                out.push_str(" ---\n");
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

fn extract_combo_defaults(source: &str) -> BTreeMap<String, i64> {
    let mut combos = BTreeMap::new();
    for line in source.lines() {
        if let Some(idx) = line.find("[COMBO]") {
            let after = &line[idx + "[COMBO]".len()..];
            if let Some(brace) = after.find('{')
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&after[brace..])
                && let Some(name) = val.get("combo").and_then(|v| v.as_str())
            {
                let default_val = val.get("default").and_then(|v| v.as_i64()).unwrap_or(0);
                combos.entry(name.to_string()).or_insert(default_val);
            }
        }
    }
    combos
}

struct CondFrame {
    parent_active: bool,
    branch_taken: bool,
    currently_active: bool,
}

fn preprocess_conditionals(source: &str, defines: &mut HashMap<String, i64>) -> String {
    let mut stack: Vec<CondFrame> = Vec::new();
    let mut out = String::with_capacity(source.len());

    for line in source.lines() {
        let trimmed = line.trim();
        let active = stack.last().is_none_or(|f| f.currently_active);

        if let Some(rest) = trimmed.strip_prefix("#ifdef ") {
            let sym = rest.split_whitespace().next().unwrap_or("");
            let cond = defines.contains_key(sym);
            stack.push(CondFrame {
                parent_active: active,
                branch_taken: active && cond,
                currently_active: active && cond,
            });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("#ifndef ") {
            let sym = rest.split_whitespace().next().unwrap_or("");
            let cond = !defines.contains_key(sym);
            stack.push(CondFrame {
                parent_active: active,
                branch_taken: active && cond,
                currently_active: active && cond,
            });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("#if ") {
            let cond = active && eval_pp_expr(rest, defines) != 0;
            stack.push(CondFrame {
                parent_active: active,
                branch_taken: cond,
                currently_active: cond,
            });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("#elif ") {
            if let Some(top) = stack.last_mut() {
                if top.parent_active && !top.branch_taken {
                    let cond = eval_pp_expr(rest, defines) != 0;
                    top.currently_active = cond;
                    if cond {
                        top.branch_taken = true;
                    }
                } else {
                    top.currently_active = false;
                }
            }
            continue;
        }
        if trimmed == "#else" || trimmed.starts_with("#else ") || trimmed.starts_with("#else/") {
            if let Some(top) = stack.last_mut() {
                top.currently_active = top.parent_active && !top.branch_taken;
                if top.currently_active {
                    top.branch_taken = true;
                }
            }
            continue;
        }
        if trimmed == "#endif" || trimmed.starts_with("#endif ") || trimmed.starts_with("#endif/") {
            let _ = stack.pop();
            continue;
        }

        if !active {
            continue;
        }

        // Track simple integer `#define NAME VALUE` for subsequent `#if` directives, while
        // still emitting `#define` into GLSL so value/function macros work in code.
        if let Some(rest) = trimmed.strip_prefix("#define ") {
            let mut parts = rest.split_whitespace();
            if let Some(name) = parts.next()
                && !name.contains('(')
            {
                let val = parts
                    .next()
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(1);
                defines.insert(name.to_string(), val);
            }
        } else if let Some(rest) = trimmed.strip_prefix("#undef ")
            && let Some(name) = rest.split_whitespace().next()
        {
            defines.remove(name);
        }

        // Drop legacy `#version`, `precision`, `#region`/`#endregion`, and WE `#require` directives.
        if trimmed.starts_with("#version ")
            || trimmed.starts_with("precision ")
            || trimmed.starts_with("#region")
            || trimmed.starts_with("#endregion")
            || trimmed.starts_with("#require ")
        {
            continue;
        }

        out.push_str(line);
        out.push('\n');
    }

    out
}

/// Lightweight recursive-descent integer expression evaluator for `#if` / `#elif`.
fn eval_pp_expr(expr: &str, defines: &HashMap<String, i64>) -> i64 {
    let expr_no_comment = expr.split("//").next().unwrap_or(expr);
    let tokens = tokenize_pp(expr_no_comment);
    let mut pos = 0;
    parse_or(&tokens, &mut pos, defines)
}

#[derive(Debug, PartialEq, Eq)]
enum PpTok {
    Ident(String),
    Num(i64),
    LParen,
    RParen,
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Not,
    Plus,
    Minus,
    BitOr,
    BitAnd,
}

fn tokenize_pp(s: &str) -> Vec<PpTok> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(PpTok::Ident(s[start..i].to_string()));
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'x') {
                i += 1;
            }
            let txt = &s[start..i];
            let num = if let Some(hex) = txt.strip_prefix("0x") {
                i64::from_str_radix(hex, 16).unwrap_or(0)
            } else {
                txt.parse::<i64>().unwrap_or(0)
            };
            out.push(PpTok::Num(num));
            continue;
        }
        let next = bytes.get(i + 1).copied();
        match (b, next) {
            (b'|', Some(b'|')) => {
                out.push(PpTok::Or);
                i += 2;
            }
            (b'&', Some(b'&')) => {
                out.push(PpTok::And);
                i += 2;
            }
            (b'=', Some(b'=')) => {
                out.push(PpTok::Eq);
                i += 2;
            }
            (b'!', Some(b'=')) => {
                out.push(PpTok::Ne);
                i += 2;
            }
            (b'<', Some(b'=')) => {
                out.push(PpTok::Le);
                i += 2;
            }
            (b'>', Some(b'=')) => {
                out.push(PpTok::Ge);
                i += 2;
            }
            (b'(', _) => {
                out.push(PpTok::LParen);
                i += 1;
            }
            (b')', _) => {
                out.push(PpTok::RParen);
                i += 1;
            }
            (b'!', _) => {
                out.push(PpTok::Not);
                i += 1;
            }
            (b'<', _) => {
                out.push(PpTok::Lt);
                i += 1;
            }
            (b'>', _) => {
                out.push(PpTok::Gt);
                i += 1;
            }
            (b'+', _) => {
                out.push(PpTok::Plus);
                i += 1;
            }
            (b'-', _) => {
                out.push(PpTok::Minus);
                i += 1;
            }
            (b'|', _) => {
                out.push(PpTok::BitOr);
                i += 1;
            }
            (b'&', _) => {
                out.push(PpTok::BitAnd);
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

fn parse_or(t: &[PpTok], p: &mut usize, d: &HashMap<String, i64>) -> i64 {
    let mut lhs = parse_and(t, p, d);
    while matches!(t.get(*p), Some(PpTok::Or | PpTok::BitOr)) {
        *p += 1;
        let rhs = parse_and(t, p, d);
        lhs = i64::from(lhs != 0 || rhs != 0);
    }
    lhs
}

fn parse_and(t: &[PpTok], p: &mut usize, d: &HashMap<String, i64>) -> i64 {
    let mut lhs = parse_cmp(t, p, d);
    while matches!(t.get(*p), Some(PpTok::And | PpTok::BitAnd)) {
        *p += 1;
        let rhs = parse_cmp(t, p, d);
        lhs = i64::from(lhs != 0 && rhs != 0);
    }
    lhs
}

fn parse_cmp(t: &[PpTok], p: &mut usize, d: &HashMap<String, i64>) -> i64 {
    let mut lhs = parse_add(t, p, d);
    while let Some(op) = t.get(*p) {
        match op {
            PpTok::Eq => {
                *p += 1;
                lhs = i64::from(lhs == parse_add(t, p, d));
            }
            PpTok::Ne => {
                *p += 1;
                lhs = i64::from(lhs != parse_add(t, p, d));
            }
            PpTok::Lt => {
                *p += 1;
                lhs = i64::from(lhs < parse_add(t, p, d));
            }
            PpTok::Le => {
                *p += 1;
                lhs = i64::from(lhs <= parse_add(t, p, d));
            }
            PpTok::Gt => {
                *p += 1;
                lhs = i64::from(lhs > parse_add(t, p, d));
            }
            PpTok::Ge => {
                *p += 1;
                lhs = i64::from(lhs >= parse_add(t, p, d));
            }
            _ => break,
        }
    }
    lhs
}

fn parse_add(t: &[PpTok], p: &mut usize, d: &HashMap<String, i64>) -> i64 {
    let mut lhs = parse_unary(t, p, d);
    while let Some(op) = t.get(*p) {
        match op {
            PpTok::Plus => {
                *p += 1;
                lhs = lhs.saturating_add(parse_unary(t, p, d));
            }
            PpTok::Minus => {
                *p += 1;
                lhs = lhs.saturating_sub(parse_unary(t, p, d));
            }
            _ => break,
        }
    }
    lhs
}

fn parse_unary(t: &[PpTok], p: &mut usize, d: &HashMap<String, i64>) -> i64 {
    match t.get(*p) {
        Some(PpTok::Not) => {
            *p += 1;
            i64::from(parse_unary(t, p, d) == 0)
        }
        Some(PpTok::Minus) => {
            *p += 1;
            -parse_unary(t, p, d)
        }
        Some(PpTok::LParen) => {
            *p += 1;
            let v = parse_or(t, p, d);
            if matches!(t.get(*p), Some(PpTok::RParen)) {
                *p += 1;
            }
            v
        }
        Some(PpTok::Num(n)) => {
            *p += 1;
            *n
        }
        Some(PpTok::Ident(id)) if id == "defined" => {
            *p += 1;
            let has_paren = matches!(t.get(*p), Some(PpTok::LParen));
            if has_paren {
                *p += 1;
            }
            let exists = match t.get(*p) {
                Some(PpTok::Ident(sym)) => {
                    *p += 1;
                    d.contains_key(sym)
                }
                _ => false,
            };
            if has_paren && matches!(t.get(*p), Some(PpTok::RParen)) {
                *p += 1;
            }
            i64::from(exists)
        }
        Some(PpTok::Ident(id)) => {
            *p += 1;
            d.get(id).copied().unwrap_or(0)
        }
        _ => 0,
    }
}

const WE_GLSL_450_PRELUDE: &str = r#"#version 450

#define GLSL 1
#define HLSL 0
#define HIGHPRECISION 1
#define CAST2(x) vec2(x)
#define CAST3(x) vec3(x)
#define CAST4(x) vec4(x)
#define CAST3X3(x) mat3(x)
#define frac fract
#define lerp mix
#define saturate(x) clamp((x), 0.0, 1.0)
#define atan2 atan
#define ddx dFdx
#define ddy dFdy
#define fmod mod
#define rsqrt inversesqrt
#define gl_VertexID gl_VertexIndex
#define gl_InstanceID gl_InstanceIndex

vec4 mul(vec4 v, mat4 m) { return m * v; }
vec4 mul(mat4 m, vec4 v) { return m * v; }
vec3 mul(vec3 v, mat3 m) { return m * v; }
vec3 mul(mat3 m, vec3 v) { return m * v; }
vec2 mul(vec2 v, mat2 m) { return m * v; }
vec2 mul(mat2 m, vec2 v) { return m * v; }
vec3 mul(vec4 v, mat4x3 m) { return m * v; }
vec4 mul(vec3 v, mat3x4 m) { return m * v; }
mat4 mul(mat4 a, mat4 b) { return b * a; }
mat3 mul(mat3 a, mat3 b) { return b * a; }
mat2 mul(mat2 a, mat2 b) { return b * a; }
vec2 pow(vec2 a, float b) { return pow(a, vec2(b)); }
vec3 pow(vec3 a, float b) { return pow(a, vec3(b)); }
vec4 pow(vec4 a, float b) { return pow(a, vec4(b)); }
float max(float a, int b) { return max(a, float(b)); }
float max(int a, float b) { return max(float(a), b); }
vec3 max(int a, vec3 b) { return max(vec3(float(a)), b); }
vec3 max(vec3 a, int b) { return max(a, vec3(float(b))); }
float min(float a, int b) { return min(a, float(b)); }
float min(int a, float b) { return min(float(a), b); }
vec3 min(int a, vec3 b) { return min(vec3(float(a)), b); }
vec3 min(vec3 a, int b) { return min(a, vec3(float(b))); }
"#;

struct RewrittenGlsl {
    glsl: String,
    uniforms: Vec<ReflectedUniform>,
    samplers: Vec<ReflectedSampler>,
    varying_locations: BTreeMap<String, u32>,
    attribute_locations: BTreeMap<String, u32>,
}

fn rewrite_to_glsl_450(
    src: &str,
    stage: WeShaderStage,
    bind_group: u32,
    varying_locations: Option<&BTreeMap<String, u32>>,
    discovered_combos: &BTreeMap<String, i64>,
    override_combos: &BTreeMap<String, i64>,
) -> RewrittenGlsl {
    let mut uniforms = Vec::new();
    let mut samplers = Vec::new();
    let mut next_binding: u32 = 1;
    let mut next_attr_loc: u32 = 5;
    let mut next_varying_loc: u32 = 0;
    let mut local_varying_map: BTreeMap<String, u32> =
        varying_locations.cloned().unwrap_or_default();
    if let Some(&max_loc) = local_varying_map.values().max() {
        next_varying_loc = max_loc + 1;
    }
    let mut attribute_locations: BTreeMap<String, u32> = BTreeMap::new();

    let mut sampler_decls = String::new();
    let mut body_lines = Vec::new();
    let mut inside_block_depth: i32 = 0;

    for raw_line in src.lines() {
        let code_only = strip_line_comment(raw_line).trim();
        let top_level = inside_block_depth == 0;

        if top_level && let Some(rest) = code_only.strip_prefix("uniform ") {
            if let Some((ty, name, arr)) = parse_simple_decl(rest) {
                let inline_meta = parse_inline_json_comment(raw_line);
                if matches!(
                    ty.as_str(),
                    "sampler2D" | "samplerCube" | "sampler2DBackBuffer" | "sampler2DComparison"
                ) {
                    let is_cube = ty == "samplerCube";
                    let tex_ty = if is_cube { "textureCube" } else { "texture2D" };
                    let tb = next_binding;
                    let sb = next_binding + 1;
                    next_binding += 2;
                    sampler_decls.push_str(&format!(
                        "layout(set = {bind_group}, binding = {tb}) uniform {tex_ty} {name};\n\
                         layout(set = {bind_group}, binding = {sb}) uniform sampler {name}_sampler;\n"
                    ));
                    let default_texture = inline_meta
                        .as_ref()
                        .and_then(|v| v.get("default"))
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string);
                    let combo_name = inline_meta
                        .as_ref()
                        .and_then(|v| v.get("combo"))
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string);
                    samplers.push(ReflectedSampler {
                        name,
                        group: bind_group,
                        texture_binding: tb,
                        sampler_binding: sb,
                        is_cube,
                        default_texture,
                        combo_name,
                    });
                    continue;
                }
                let material_key = inline_meta
                    .as_ref()
                    .and_then(|v| v.get("material"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let default_value = inline_meta.as_ref().and_then(|v| v.get("default")).cloned();
                uniforms.push(ReflectedUniform {
                    name,
                    glsl_type: ty,
                    array_suffix: arr,
                    offset: 0,
                    size: 0,
                    material_key,
                    default_value,
                });
                continue;
            }
        } else if top_level
            && stage == WeShaderStage::Vertex
            && let Some(rest) = code_only.strip_prefix("attribute ")
            && let Some((ty, name, arr)) = parse_simple_decl(rest)
        {
            let loc = match name.as_str() {
                "a_Position" => 0,
                "a_TexCoord" => 1,
                "a_Normal" => 2,
                "a_BlendIndices" => 3,
                "a_BlendWeights" => 4,
                _ => {
                    let l = next_attr_loc;
                    next_attr_loc += 1;
                    l
                }
            };
            attribute_locations.insert(name.clone(), loc);
            let suffix = arr.unwrap_or_default();
            body_lines.push(format!("layout(location = {loc}) in {ty} {name}{suffix};"));
            continue;
        } else if top_level
            && let Some(rest) = code_only.strip_prefix("varying ")
            && let Some((ty, name, arr)) = parse_simple_decl(rest)
        {
            // If this is a fragment shader linked against a vertex shader, and the FS declares
            // an unused/unmatched `varying` that the VS did not output (e.g. `v_Scroll` in
            // stock `waterripple.frag`), emit a zero-initialized global instead of an unmatched
            // stage input so `wgpu` pipeline linking never fails.
            if stage == WeShaderStage::Fragment
                && let Some(vs_map) = varying_locations
                && !vs_map.contains_key(&name)
            {
                let suffix = arr.unwrap_or_default();
                body_lines.push(format!("{ty} {name}{suffix};"));
                continue;
            }
            let slots = arr
                .as_deref()
                .and_then(|a| {
                    a.trim_matches(|c| c == '[' || c == ']')
                        .trim()
                        .parse::<u32>()
                        .ok()
                })
                .unwrap_or(1)
                .max(1);
            let loc = *local_varying_map.entry(name.clone()).or_insert_with(|| {
                let l = next_varying_loc;
                next_varying_loc += slots;
                l
            });
            let dir = match stage {
                WeShaderStage::Vertex => "out",
                WeShaderStage::Fragment => "in",
            };
            let suffix = arr.unwrap_or_default();
            body_lines.push(format!(
                "layout(location = {loc}) {dir} {ty} {name}{suffix};"
            ));
            continue;
        }

        for ch in code_only.chars() {
            if ch == '{' {
                inside_block_depth += 1;
            } else if ch == '}' {
                inside_block_depth = (inside_block_depth - 1).max(0);
            }
        }
        body_lines.push(raw_line.to_string());
    }

    let mut glsl = String::with_capacity(src.len() + 1024);
    glsl.push_str(WE_GLSL_450_PRELUDE);
    let mut final_combos = discovered_combos.clone();
    for (k, v) in override_combos {
        final_combos.insert(k.clone(), *v);
    }
    for (k, v) in &final_combos {
        glsl.push_str(&format!("#define {k} {v}\n"));
    }
    if stage == WeShaderStage::Fragment {
        glsl.push_str(
            "layout(location = 0) out vec4 _we_FragColor;\n#define gl_FragColor _we_FragColor\n",
        );
    }
    if !uniforms.is_empty() {
        glsl.push_str(&format!(
            "layout(std140, set = {bind_group}, binding = 0) uniform _WeUniforms {{\n"
        ));
        for u in &uniforms {
            let suffix = u.array_suffix.as_deref().unwrap_or("");
            glsl.push_str(&format!("    {} {}{};\n", u.glsl_type, u.name, suffix));
        }
        glsl.push_str("};\n");
    }
    glsl.push_str(&sampler_decls);
    let mut body = String::with_capacity(src.len());
    for line in body_lines {
        body.push_str(&line);
        body.push('\n');
    }
    let sampler_kinds: HashMap<&str, bool> = samplers
        .iter()
        .map(|s| (s.name.as_str(), s.is_cube))
        .collect();
    let rewritten_body =
        rewrite_reserved_identifiers(&rewrite_tex_sample_calls(&body, &sampler_kinds));
    glsl.push_str(&rewritten_body);

    RewrittenGlsl {
        glsl,
        uniforms,
        samplers,
        varying_locations: local_varying_map,
        attribute_locations,
    }
}

/// Renames identifiers that are legal in GLSL 120 / HLSL but reserved keywords in GLSL 450
/// (e.g., `sample` is a Vulkan/GLSL 450 interpolation qualifier).
fn rewrite_reserved_identifiers(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let (code, comment) = match line.find("//") {
            Some(idx) => (&line[..idx], &line[idx..]),
            None => (line, ""),
        };
        let bytes = code.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
                let start = i;
                while i < bytes.len() && is_ident_byte(bytes[i]) {
                    i += 1;
                }
                let ident = &code[start..i];
                let prev_is_dot = start > 0 && bytes[start - 1] == b'.';
                if !prev_is_dot && ident == "sample" {
                    out.push_str("_we_sample");
                } else {
                    out.push_str(ident);
                }
            } else {
                let ch = code[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out.push_str(comment);
        out.push('\n');
    }
    out
}

/// Rewrites `texSample2D*` / `texSample2DCube` calls without C `##` token pasting,
/// which `naga`'s GLSL preprocessor (`pp-rs`) does not support.
fn rewrite_tex_sample_calls(src: &str, sampler_kinds: &HashMap<&str, bool>) -> String {
    const CALLS: &[(&str, &str)] = &[
        ("texSample2DBackBuffer", "texture"),
        ("texSample2DGrad", "textureGrad"),
        ("texSample2DLod", "textureLod"),
        ("texSample2DBias", "texture"),
        ("texSample2DCompare", "texture"),
        ("texSample2D", "texture"),
        ("texSampleCube", "texture"),
    ];
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len() + 256);
    let mut i = 0;

    while i < bytes.len() {
        let mut matched = None;
        // Ensure we are on an identifier boundary.
        let prev_is_ident = i > 0 && is_ident_byte(bytes[i - 1]);
        if !prev_is_ident {
            for &(we_name, glsl_fn) in CALLS {
                if src[i..].starts_with(we_name) {
                    let after = i + we_name.len();
                    let next_is_ident = after < bytes.len() && is_ident_byte(bytes[after]);
                    if !next_is_ident {
                        // Look ahead past whitespace for `(`.
                        let mut k = after;
                        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                            k += 1;
                        }
                        if k < bytes.len() && bytes[k] == b'(' {
                            matched = Some((glsl_fn, k));
                            break;
                        }
                    }
                }
            }
        }

        if let Some((glsl_fn, lparen)) = matched {
            // Find the first comma at parenthesis depth 0 inside `(...)`.
            let arg_start = lparen + 1;
            let mut k = arg_start;
            let mut depth = 0usize;
            let mut first_comma = None;
            while k < bytes.len() {
                match bytes[k] {
                    b'(' => depth += 1,
                    b')' => {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    }
                    b',' if depth == 0 => {
                        first_comma = Some(k);
                        break;
                    }
                    _ => {}
                }
                k += 1;
            }
            if let Some(comma) = first_comma {
                let first_arg = src[arg_start..comma].trim();
                out.push_str(glsl_fn);
                out.push('(');
                if let Some(&is_cube) = sampler_kinds.get(first_arg) {
                    let ctor = if is_cube { "samplerCube" } else { "sampler2D" };
                    out.push_str(ctor);
                    out.push('(');
                    out.push_str(first_arg);
                    out.push_str(", ");
                    out.push_str(first_arg);
                    out.push_str("_sampler)");
                } else {
                    out.push_str(first_arg);
                }
                // Resume right at `,` so nested calls in remaining arguments are also rewritten.
                i = comma;
                continue;
            }
        }

        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn strip_line_comment(line: &str) -> &str {
    line.split("//").next().unwrap_or(line)
}

/// Parses a trailing WE JSON metadata comment on a uniform line, e.g.:
/// `uniform float g_Speed; // {"material":"speed","default":5,"range":[0.01,20]}`
fn parse_inline_json_comment(line: &str) -> Option<serde_json::Value> {
    let idx = line.find("//")?;
    let comment = line[idx + 2..].trim();
    let brace = comment.find('{')?;
    serde_json::from_str(&comment[brace..]).ok()
}

/// Parses `<type> <name>[optional_array] [= default];` from a declaration body.
fn parse_simple_decl(rest: &str) -> Option<(String, String, Option<String>)> {
    let before_semi = rest.split(';').next()?.trim();
    let before_eq = before_semi.split('=').next()?.trim();
    let mut parts = before_eq.split_whitespace();
    let mut first = parts.next()?;
    // Skip optional precision / interpolation qualifiers (`highp`, `mediump`, `lowp`, `flat`, `centroid`).
    while matches!(
        first,
        "highp" | "mediump" | "lowp" | "flat" | "centroid" | "noperspective"
    ) {
        first = parts.next()?;
    }
    let glsl_type = first.to_string();
    let name_and_arr = parts.next()?;
    if let Some(bracket) = name_and_arr.find('[') {
        let name = name_and_arr[..bracket].to_string();
        let arr = name_and_arr[bracket..].to_string();
        Some((glsl_type, name, Some(arr)))
    } else {
        Some((glsl_type, name_and_arr.to_string(), None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_typical_we_vertex_and_fragment_shader_to_valid_wgsl() {
        let vert = r#"
// [COMBO] {"combo":"EXTRA_FX","default":0}
uniform mat4 g_ModelViewProjectionMatrix;
attribute vec3 a_Position;
attribute vec2 a_TexCoord;
varying vec2 v_TexCoord;

void main() {
    gl_Position = mul(vec4(a_Position, 1.0), g_ModelViewProjectionMatrix);
    v_TexCoord = a_TexCoord;
}
"#;

        let frag = r#"
uniform sampler2D g_Texture0;
uniform float g_Brightness;
uniform float g_UserAlpha;
varying vec2 v_TexCoord;

void main() {
    vec4 c = texSample2D(g_Texture0, v_TexCoord);
    c.rgb = lerp(c.rgb, CAST3(saturate(g_Brightness)), 0.1);
    c.a *= g_UserAlpha;
    gl_FragColor = c;
}
"#;

        let combos = BTreeMap::new();
        let (vs, fs) = translate_we_shader_pair(vert, frag, &combos, |_| None)
            .expect("shader pair translates to valid WGSL");
        assert!(vs.wgsl.contains("@vertex"));
        assert_eq!(vs.bind_group, 0);
        assert_eq!(vs.uniforms.len(), 1);
        assert_eq!(vs.uniforms[0].offset, 0);
        assert_eq!(vs.uniforms[0].size, 64);
        assert_eq!(vs.uniform_buffer_size, 64);
        assert_eq!(vs.discovered_combos.get("EXTRA_FX"), Some(&0));

        assert!(fs.wgsl.contains("@fragment"));
        assert_eq!(fs.bind_group, 1);
        assert_eq!(fs.samplers.len(), 1);
        assert_eq!(fs.samplers[0].name, "g_Texture0");
        assert_eq!(fs.samplers[0].group, 1);
        assert_eq!(fs.uniforms.len(), 2);
        assert_eq!(fs.uniforms[0].offset, 0);
        assert_eq!(fs.uniforms[1].offset, 4);
        assert_eq!(
            vs.varying_locations.get("v_TexCoord"),
            fs.varying_locations.get("v_TexCoord")
        );
    }

    #[test]
    fn renames_reserved_sample_keyword_and_handles_pow_and_require() {
        let frag = r#"
// [COMBO] {"combo":"USE_POW","default":1}
#include "helper.h"
#require LightingV1
uniform sampler2D g_Texture0;
uniform float g_Power;
varying vec2 v_TexCoord;

void main() {
    vec4 sample = texSample2D(g_Texture0, v_TexCoord);
#if USE_POW
    sample.rgb = pow(abs(sample.rgb), g_Power);
#endif
    gl_FragColor = helper_tint(sample);
}
"#;
        let helper = "vec4 helper_tint(vec4 c) { return c; }";
        let combos = BTreeMap::new();
        let fs = translate_we_shader(frag, WeShaderStage::Fragment, &combos, None, |inc| {
            (inc == "helper.h").then(|| helper.to_string())
        })
        .expect("shader with sample keyword, pow(vec3, float), #include, and #require translates");
        assert!(fs.wgsl.contains("@fragment"));
    }
}
