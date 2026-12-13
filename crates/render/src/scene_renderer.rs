//! Stage S2 + S3 layered Wallpaper Engine scene renderer backed by `wgpu` and
//! `we_shader` (clean-room WE shader -> GLSL 450 -> `naga` -> WGSL translation).
//!
//! Supports:
//! - Multi-layer orthographic compositing with transforms, parent chains, parallax, and blending.
//! - Multi-pass `effects[]` shader graphs (`effects/shine`, `effects/foliagesway`,
//!   `effects/waterwaves`, `effects/blur`, Workshop effects, etc.) with pre-allocated ping-pong
//!   and scaled FBO render targets (`_rt_HalfCompoBuffer*`, `previous`, `_rt_FullFrameBuffer`).
//! - Fullscreen composition/post-processing layers with scene framebuffer capture.
//! - Deterministic off-screen PNG export (`render_to_png`) and live multi-monitor
//!   DX12 DirectComposition swapchains (`SceneMonitorSurface`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::mem::size_of;
use std::path::Path;
use std::sync::Arc;

use frame_audio::AudioSpectrumSnapshot;
use frame_pkg::{MdlFile, TexFile};
use frame_scene::{
    DynamicValue, EffectDefinition, MaterialDefinition, MaterialPass, ModelDefinition,
    SceneDocument, SceneObject, SceneObjectKind, parse_vec2_str, parse_vec3_str,
};
use frame_script::{SceneScriptEngine, ScriptHandle, ScriptLayerInfo, ScriptValue};
use serde_json::Value;

use crate::assets::SceneAssetSource;
use crate::context::GpuContext;
use crate::error::{RenderError, Result, SurfaceAcquireFailure};
use crate::particles::ParticleLayer;
use crate::puppet::PuppetRig;
use crate::text::TextQuadRenderer;
use crate::texture::GpuTexture;
use crate::we_shader::{
    ReflectedUniform, TranslatedShader, extract_sampler_annotations, translate_we_shader_pair,
};

/// Internal off-screen render target format for ping-pong and FBO passes.
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Maximum offscreen render target dimension (preserves aspect ratio while capping VRAM).
const MAX_RT_DIM: u32 = 2048;

/// Built-in fallback clean-room WE sprite shader used when a scene references a shader
/// unavailable on disk (e.g., synthetic tests without a local Steam WE installation).
const FALLBACK_SPRITE_VERT_WE: &str = r#"
uniform mat4 g_ModelViewProjectionMatrix;
#if SKINNING
uniform mat4x3 g_Bones[BONECOUNT];
#endif
attribute vec3 a_Position;
attribute vec2 a_TexCoord;
#if SKINNING
attribute uvec4 a_BlendIndices;
attribute vec4 a_BlendWeights;
#endif
varying vec2 v_TexCoord;

void main() {
    vec3 localPos = a_Position;
#if SKINNING
    localPos = mul(vec4(localPos, 1.0),
        g_Bones[a_BlendIndices.x] * a_BlendWeights.x +
        g_Bones[a_BlendIndices.y] * a_BlendWeights.y +
        g_Bones[a_BlendIndices.z] * a_BlendWeights.z +
        g_Bones[a_BlendIndices.w] * a_BlendWeights.w);
#endif
    gl_Position = mul(vec4(localPos, 1.0), g_ModelViewProjectionMatrix);
    v_TexCoord = a_TexCoord;
}
"#;

const FALLBACK_SPRITE_FRAG_WE: &str = r#"
uniform sampler2D g_Texture0;
uniform vec4 g_Color4;
varying vec2 v_TexCoord;

void main() {
    gl_FragColor = texSample2D(g_Texture0, v_TexCoord) * g_Color4;
}
"#;

/// Fullscreen blit shader used only when composition layers require a `scene_rt` -> `target_view` copy.
const SCENE_BLIT_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_smp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 3.0,  1.0),
    );
    let p = positions[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(src_tex, src_smp, in.uv);
}
"#;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SceneVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    normal: [f32; 3],
    color: [f32; 4],
    blend_indices: [u32; 4],
    blend_weights: [f32; 4],
}

impl SceneVertex {
    fn build_attributes(attr_locations: &BTreeMap<String, u32>) -> Vec<wgpu::VertexAttribute> {
        let mut attrs = Vec::with_capacity(attr_locations.len().max(2));
        for (name, &loc) in attr_locations {
            let (format, offset) = match name.as_str() {
                "a_Position" => (wgpu::VertexFormat::Float32x3, 0),
                "a_TexCoord" => (wgpu::VertexFormat::Float32x2, 12),
                "a_Normal" => (wgpu::VertexFormat::Float32x3, 20),
                "a_BlendIndices" => (wgpu::VertexFormat::Uint32x4, 48),
                "a_BlendWeights" => (wgpu::VertexFormat::Float32x4, 64),
                _ => (wgpu::VertexFormat::Float32x4, 32),
            };
            attrs.push(wgpu::VertexAttribute {
                format,
                offset,
                shader_location: loc,
            });
        }
        if attrs.is_empty() {
            attrs.push(wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            });
            attrs.push(wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 12,
                shader_location: 1,
            });
        }
        attrs
    }

    fn slice_as_bytes(verts: &[Self]) -> &[u8] {
        // SAFETY: `SceneVertex` is `#[repr(C)]` containing strictly `[f32; N]` fields
        // with no padding bytes or uninitialized memory.
        unsafe {
            std::slice::from_raw_parts(verts.as_ptr().cast::<u8>(), std::mem::size_of_val(verts))
        }
    }
}

/// Minimal column-major 4×4 matrix matching GLSL `mat4` (`std140`) layout.
#[derive(Debug, Clone, Copy)]
struct Mat4([f32; 16]);

impl Mat4 {
    const fn identity() -> Self {
        Self([
            1.0, 0.0, 0.0, 0.0, // col 0
            0.0, 1.0, 0.0, 0.0, // col 1
            0.0, 0.0, 1.0, 0.0, // col 2
            0.0, 0.0, 0.0, 1.0, // col 3
        ])
    }

    fn mul(a: Self, b: Self) -> Self {
        let mut out = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                let mut sum = 0.0f32;
                for k in 0..4 {
                    sum += a.0[k * 4 + row] * b.0[col * 4 + k];
                }
                out[col * 4 + row] = sum;
            }
        }
        Self(out)
    }

    fn translate(x: f32, y: f32, z: f32) -> Self {
        Self([
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            x, y, z, 1.0, //
        ])
    }

    fn scale(x: f32, y: f32, z: f32) -> Self {
        Self([
            x, 0.0, 0.0, 0.0, //
            0.0, y, 0.0, 0.0, //
            0.0, 0.0, z, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ])
    }

    /// Builds an XYZ Euler rotation matrix (radians).
    fn rotate_euler_xyz(rx: f32, ry: f32, rz: f32) -> Self {
        let (sx, cx) = rx.sin_cos();
        let (sy, cy) = ry.sin_cos();
        let (sz, cz) = rz.sin_cos();

        let rot_x = Self([
            1.0, 0.0, 0.0, 0.0, //
            0.0, cx, sx, 0.0, //
            0.0, -sx, cx, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ]);
        let rot_y = Self([
            cy, 0.0, -sy, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            sy, 0.0, cy, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ]);
        let rot_z = Self([
            cz, sz, 0.0, 0.0, //
            -sz, cz, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0, //
        ]);
        Self::mul(Self::mul(rot_z, rot_y), rot_x)
    }

    /// Orthographic projection mapping `[left, right] × [bottom, top] × [near, far]`
    /// into `wgpu` clip space `[-1, 1] × [-1, 1] × [0, 1]`.
    fn ortho_wgpu(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Self {
        let rl = (right - left).max(1e-5);
        let tb = (top - bottom).max(1e-5);
        let fn_d = (far - near).max(1e-5);
        Self([
            2.0 / rl,
            0.0,
            0.0,
            0.0,
            0.0,
            2.0 / tb,
            0.0,
            0.0,
            0.0,
            0.0,
            -1.0 / fn_d,
            0.0,
            -(right + left) / rl,
            -(top + bottom) / tb,
            -near / fn_d,
            1.0,
        ])
    }

    fn as_bytes(&self) -> &[u8] {
        // SAFETY: `Mat4` wraps `[f32; 16]` with no padding bytes.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast::<u8>(), size_of::<Self>()) }
    }
}

/// Summary produced when loading a scene into [`SceneRenderer`].
#[derive(Debug, Clone)]
pub struct SceneLoadReport {
    /// Logical scene canvas dimensions `(width, height)`.
    pub ortho_size: (u32, u32),
    /// Number of visible drawable layers prepared for rendering.
    pub rendered_layers: usize,
    /// Number of layers skipped (with reasons: invisible, text, particles, sound, light, etc.).
    pub skipped_layers: Vec<String>,
    /// Number of unique textures uploaded directly as hardware BC1/BC2/BC3 blocks.
    pub bc_textures: usize,
    /// Number of unique textures uploaded as uncompressed RGBA8/RG8/R8.
    pub uncompressed_textures: usize,
    /// Number of shaders compiled from real WE shader sources vs fallback sprite shader.
    pub we_shaders_compiled: usize,
    /// Number of passes that fell back to the built-in sprite shader.
    pub fallback_shaders_used: usize,
    /// Number of layer/composition effects loaded and compiled into multi-pass pipelines.
    pub effects_loaded: usize,
    /// Total compiled effect shader passes across all layers.
    pub effect_passes_compiled: usize,
    /// Number of active particle emitter layers loaded.
    pub particles_loaded: usize,
    /// Number of `.mdl` puppet mesh layers loaded (Stage S5).
    pub puppets_loaded: usize,
    /// Number of `Text` layers loaded and rasterized via `fontdue`.
    pub texts_loaded: usize,
    /// Number of SceneScript property scripts compiled and active.
    pub scripts_loaded: usize,
    /// Any effects that could not be loaded/compiled (reported explicitly, never silent).
    pub effects_skipped: Vec<String>,
}

#[derive(Clone)]
enum PassTarget {
    /// Draw into a named or ping-pong off-screen render target (clears to transparent first).
    Offscreen(Arc<GpuTexture>),
    /// Draw into the active scene framebuffer (`scene_rt` or direct swapchain view).
    SceneOutput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PassGeometry {
    /// Skinned or static `.mdl` puppet triangle mesh (`puppet_vb` + `puppet_ib`).
    PuppetMesh,
    /// Layer's aligned quad (with `local_ortho` for offscreen or world `vp * model` for SceneOutput).
    LayerQuad,
    /// Fullscreen clip-space NDC quad (`[-1..+1, -1..+1, 0]`).
    NdcQuad,
}

/// Compact post-compilation uniform layout retained after dropping `glsl_450` / `wgsl` source strings.
struct CompactStageUniforms {
    uniforms: Vec<ReflectedUniform>,
    buffer_size: u32,
}

/// Shared pool of off-screen `Rgba8Unorm` render targets reused sequentially across layers and effects.
///
/// Because scene layers execute strictly sequentially (layer `i` finishes writing to `SceneOutput`
/// before layer `i + 1` starts), sharing `(ping_a, ping_b, fbos...)` across layers slashes RT VRAM/RAM
/// by 5×–8× on multi-effect scenes with zero aliasing.
#[derive(Default)]
struct RenderTargetPool {
    slots: HashMap<(u32, u32), Vec<Arc<GpuTexture>>>,
}

impl RenderTargetPool {
    fn get_or_alloc(&mut self, gpu: &GpuContext, w: u32, h: u32, slot: usize) -> Arc<GpuTexture> {
        let key = (w.max(1), h.max(1));
        let entry = self.slots.entry(key).or_default();
        while entry.len() <= slot {
            let idx = entry.len();
            entry.push(Arc::new(GpuTexture::render_target(
                gpu,
                key.0,
                key.1,
                OFFSCREEN_FORMAT,
                &format!("rt-pool-{}x{}-{idx}", key.0, key.1),
            )));
        }
        Arc::clone(&entry[slot])
    }
}

struct CompiledPass {
    pipeline: wgpu::RenderPipeline,
    vs_uniforms: CompactStageUniforms,
    fs_uniforms: CompactStageUniforms,
    vs_ubo: Option<wgpu::Buffer>,
    fs_ubo: Option<wgpu::Buffer>,
    vs_bind_group: wgpu::BindGroup,
    fs_bind_group: wgpu::BindGroup,
    textures: Vec<Arc<GpuTexture>>,
    constants: BTreeMap<String, Value>,
    geometry: PassGeometry,
    target: PassTarget,
    /// Optional GPU texture copy executed immediately before this pass (for `command: "copy"`).
    pre_copy: Option<(Arc<GpuTexture>, Arc<GpuTexture>)>,
}

struct ScriptedF32 {
    handle: ScriptHandle,
    current: Cell<f32>,
}

struct ScriptedBool {
    handle: ScriptHandle,
    current: Cell<bool>,
}

struct ScriptedVec3 {
    handle: ScriptHandle,
    current: Cell<[f32; 3]>,
}

struct ScriptedString {
    handle: ScriptHandle,
    current: RefCell<String>,
}

#[derive(Default)]
struct LayerScripts {
    visible: Option<ScriptedBool>,
    alpha: Option<ScriptedF32>,
    color: Option<ScriptedVec3>,
    origin: Option<ScriptedVec3>,
    scale: Option<ScriptedVec3>,
    angles: Option<ScriptedVec3>,
    text: Option<ScriptedString>,
    /// `(rig_layer_index, scripted_blend)` overrides for puppet `animationlayers[].blend`.
    puppet_blends: Vec<(usize, ScriptedF32)>,
}

struct PreparedTextLayer {
    #[allow(dead_code)]
    name: String,
    origin: [f32; 3],
    scale: [f32; 3],
    angles: [f32; 3],
    parent_transform: Mat4,
    parallax_depth: [f32; 2],
    color: [f32; 3],
    brightness: f32,
    alpha: f32,
    renderer: TextQuadRenderer,
    scripts: LayerScripts,
}

struct PreparedLayer {
    #[allow(dead_code)]
    name: String,
    origin: [f32; 3],
    scale: [f32; 3],
    angles: [f32; 3],
    parent_transform: Mat4,
    local_ortho: Mat4,
    parallax_depth: [f32; 2],
    color: [f32; 3],
    brightness: f32,
    alpha: f32,
    fullscreen: bool,
    /// True for non-fullscreen audio visualizer compose layers (e.g. `Simple_Audio_Bars`) that can
    /// be skipped cleanly when audio is silent.
    skip_when_silent: bool,
    /// If `Some(rt)`, copy the current `scene_rt` into `rt` before executing this layer's passes.
    capture_scene_into: Option<Arc<GpuTexture>>,
    vertex_buffer: wgpu::Buffer,
    /// Optional `.mdl` puppet mesh vertex/index buffers and skeletal rig evaluator (Stage S5).
    puppet_vb: Option<wgpu::Buffer>,
    puppet_ib: Option<wgpu::Buffer>,
    puppet_index_count: u32,
    puppet_rig: Option<PuppetRig>,
    scripts: LayerScripts,
    passes: Vec<CompiledPass>,
}

struct SceneBlitPass {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
}

enum SceneNode {
    Image(Box<PreparedLayer>),
    Particle(Box<ParticleLayer>),
    Text(Box<PreparedTextLayer>),
}

/// Multi-layer, multi-pass, particle, puppet, text, and SceneScript Wallpaper Engine scene renderer.
pub struct SceneRenderer {
    ortho_width: f32,
    ortho_height: f32,
    zoom: f32,
    clear_color: wgpu::Color,
    clear_enabled: bool,
    parallax_enabled: bool,
    parallax_amount: f32,
    parallax_mouse_influence: f32,
    target_format: wgpu::TextureFormat,
    ndc_quad_vb: wgpu::Buffer,
    scene_rt: Option<Arc<GpuTexture>>,
    scene_blit: Option<SceneBlitPass>,
    nodes: Vec<SceneNode>,
    uses_audio: bool,
    audio_spectrum: RefCell<AudioSpectrumSnapshot>,
    script_engine: Option<RefCell<SceneScriptEngine>>,
    last_time_sec: Cell<Option<f32>>,
    ubo_scratch: RefCell<Vec<u8>>,
    report: SceneLoadReport,
}

impl SceneRenderer {
    /// Convenience constructor for headless off-screen rendering (`Rgba8Unorm`).
    pub fn load_offscreen(gpu: &GpuContext, assets: &SceneAssetSource) -> Result<Self> {
        Self::load_for_viewport(gpu, assets, wgpu::TextureFormat::Rgba8Unorm, None)
    }

    /// Loads `scene.json`, models, materials, textures, effects, and WE shaders from `assets`
    /// and prepares all GPU pipelines, render targets, and bind groups for `target_format`.
    pub fn load(
        gpu: &GpuContext,
        assets: &SceneAssetSource,
        target_format: wgpu::TextureFormat,
    ) -> Result<Self> {
        Self::load_for_viewport(gpu, assets, target_format, None)
    }

    /// Loads a scene sized to `max_viewport` (e.g., the host's largest physical monitor resolution),
    /// capping off-screen render targets and oversized uncompressed textures to avoid wasting VRAM/RAM
    /// and fragment shader work beyond native display resolution.
    pub fn load_for_viewport(
        gpu: &GpuContext,
        assets: &SceneAssetSource,
        target_format: wgpu::TextureFormat,
        max_viewport: Option<(u32, u32)>,
    ) -> Result<Self> {
        let rt_max_dim = max_viewport.map_or(MAX_RT_DIM, |(w, h)| w.max(h).clamp(256, MAX_RT_DIM));
        let max_uncompressed_tex_dim = max_viewport.map(|(w, h)| w.max(h).max(1920));
        let scene_text = assets
            .read_text("scene.json")
            .ok_or_else(|| RenderError::SceneAsset("scene.json not found".to_string()))?;
        let doc = SceneDocument::parse_str(&scene_text)
            .map_err(|e| RenderError::SceneAsset(format!("parse scene.json: {e}")))?;
        let user_props = assets.load_user_property_defaults();

        let ortho_w = doc
            .general
            .orthogonalprojection
            .as_ref()
            .map_or(1920, |o| o.width.max(1));
        let ortho_h = doc
            .general
            .orthogonalprojection
            .as_ref()
            .map_or(1080, |o| o.height.max(1));
        let zoom = doc.general.zoom.unwrap_or(1.0).max(0.01);
        let clear_rgb = doc
            .general
            .clearcolor
            .as_ref()
            .and_then(|d| dynamic_to_vec3(d, &user_props))
            .unwrap_or([0.0, 0.0, 0.0]);
        let clear_color = wgpu::Color {
            r: f64::from(clear_rgb[0]),
            g: f64::from(clear_rgb[1]),
            b: f64::from(clear_rgb[2]),
            a: 1.0,
        };
        let clear_enabled = doc.general.clearenabled.unwrap_or(true);
        let parallax_enabled = doc
            .general
            .cameraparallax
            .as_ref()
            .and_then(|d| dynamic_to_bool(d, &user_props))
            .unwrap_or(false);
        let parallax_amount = doc
            .general
            .cameraparallaxamount
            .as_ref()
            .and_then(|d| dynamic_to_f32(d, &user_props))
            .unwrap_or(0.5);
        let parallax_mouse_influence = doc
            .general
            .cameraparallaxmouseinfluence
            .as_ref()
            .and_then(|d| dynamic_to_f32(d, &user_props))
            .unwrap_or(0.5);

        let ndc_verts = build_ndc_quad();
        let ndc_quad_vb = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene-ndc-quad-vb"),
            size: (ndc_verts.len() * size_of::<SceneVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue()
            .write_buffer(&ndc_quad_vb, 0, SceneVertex::slice_as_bytes(&ndc_verts));

        // Determine if any visible fullscreen composition layer requires capturing `_rt_FullFrameBuffer`.
        let needs_scene_rt = doc.objects.iter().any(|obj| {
            let visible = obj
                .visible
                .as_ref()
                .and_then(|d| dynamic_to_bool(d, &user_props))
                .unwrap_or(true);
            if !visible || obj.kind() != SceneObjectKind::ImageOrModel {
                return false;
            }
            let has_visible_effects = obj.effects.iter().any(|e| {
                e.visible
                    .as_ref()
                    .and_then(|d| dynamic_to_bool(d, &user_props))
                    .unwrap_or(true)
            });
            is_fullscreen_compose_object(obj, ortho_w, ortho_h) && has_visible_effects
        });

        let (scene_rt, scene_blit, scene_draw_format) = if needs_scene_rt {
            let (rt_w, rt_h) = cap_rt_dimensions_to(ortho_w, ortho_h, rt_max_dim);
            let rt = Arc::new(GpuTexture::render_target(
                gpu,
                rt_w,
                rt_h,
                OFFSCREEN_FORMAT,
                "scene-full-framebuffer",
            ));
            let blit = create_scene_blit_pass(gpu.device(), &rt, target_format);
            (Some(rt), Some(blit), OFFSCREEN_FORMAT)
        } else {
            (None, None, target_format)
        };

        let mut rt_pool = RenderTargetPool::default();

        // Index objects by ID so parent-child transform chains can be resolved cleanly.
        let obj_by_id: HashMap<u64, &SceneObject> = doc
            .objects
            .iter()
            .filter_map(|o| o.id.map(|id| (id, o)))
            .collect();

        let fallback_white = Arc::new(GpuTexture::solid_rgba(
            gpu,
            [255, 255, 255, 255],
            "we-fallback-white",
        ));
        let mut tex_cache: HashMap<String, Arc<GpuTexture>> = HashMap::new();
        let mut stats = LoadStats::default();
        let mut skipped_layers = Vec::new();
        let mut nodes: Vec<SceneNode> = Vec::new();
        let mut script_engine: Option<SceneScriptEngine> = None;

        for (idx, obj) in doc.objects.iter().enumerate() {
            let visible = obj
                .visible
                .as_ref()
                .and_then(|d| dynamic_to_bool(d, &user_props))
                .unwrap_or(true);
            if !visible {
                skipped_layers.push(format!("[{idx}] {:?} (visible=false)", obj.name));
                continue;
            }
            if obj.kind() == SceneObjectKind::Particle {
                let Some(particle_path) = obj.particle.as_deref() else {
                    skipped_layers.push(format!("[{idx}] {:?} (missing particle path)", obj.name));
                    continue;
                };
                let origin = obj
                    .origin
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([ortho_w as f32 * 0.5, ortho_h as f32 * 0.5, 0.0]);
                let scale = obj
                    .scale
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([1.0, 1.0, 1.0]);
                let angles = obj
                    .angles
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([0.0, 0.0, 0.0]);
                let parent_transform =
                    compute_parent_transform(obj.parent, &obj_by_id, &user_props);
                let parallax_depth = obj
                    .parallax_depth_camel
                    .as_deref()
                    .or(obj.parallax_depth.as_deref())
                    .and_then(parse_vec2_str)
                    .unwrap_or([0.0, 0.0]);
                let color = obj
                    .color
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([1.0, 1.0, 1.0]);
                let brightness = obj
                    .brightness
                    .as_ref()
                    .and_then(|d| dynamic_to_f32(d, &user_props))
                    .unwrap_or(1.0);
                let alpha = obj
                    .alpha
                    .as_ref()
                    .and_then(|d| dynamic_to_f32(d, &user_props))
                    .unwrap_or(1.0);
                let seed = obj.id.unwrap_or(idx as u64 + 1);
                if let Some((pl, used_bc)) = ParticleLayer::load(
                    gpu,
                    assets,
                    obj.name.clone(),
                    particle_path,
                    origin,
                    scale,
                    angles,
                    parent_transform.0,
                    parallax_depth,
                    color,
                    brightness,
                    alpha,
                    obj.instanceoverride.as_ref(),
                    &user_props,
                    ortho_h as f32,
                    scene_draw_format,
                    &fallback_white,
                    seed,
                ) {
                    stats.particles_loaded += 1;
                    if used_bc {
                        stats.bc_textures += 1;
                    } else {
                        stats.uncompressed_textures += 1;
                    }
                    nodes.push(SceneNode::Particle(Box::new(pl)));
                } else {
                    skipped_layers.push(format!(
                        "[{idx}] {:?} (particle preset `{particle_path}` unavailable or empty)",
                        obj.name
                    ));
                }
                continue;
            }
            if obj.kind() == SceneObjectKind::Text {
                let origin = obj
                    .origin
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([ortho_w as f32 * 0.5, ortho_h as f32 * 0.5, 0.0]);
                let scale = obj
                    .scale
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([1.0, 1.0, 1.0]);
                let angles = obj
                    .angles
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([0.0, 0.0, 0.0]);
                let parent_transform =
                    compute_parent_transform(obj.parent, &obj_by_id, &user_props);
                let parallax_depth = obj
                    .parallax_depth_camel
                    .as_deref()
                    .or(obj.parallax_depth.as_deref())
                    .and_then(parse_vec2_str)
                    .unwrap_or([0.0, 0.0]);
                let color = obj
                    .color
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([1.0, 1.0, 1.0]);
                let brightness = obj
                    .brightness
                    .as_ref()
                    .and_then(|d| dynamic_to_f32(d, &user_props))
                    .unwrap_or(1.0);
                let alpha = obj
                    .alpha
                    .as_ref()
                    .and_then(|d| dynamic_to_f32(d, &user_props))
                    .unwrap_or(1.0);
                let initial_text = obj
                    .text
                    .as_ref()
                    .and_then(|d| d.resolve_value(&user_props))
                    .and_then(|v| match v {
                        Value::String(s) => Some(s),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    })
                    .unwrap_or_default();

                let scripts = compile_layer_scripts(
                    &mut script_engine,
                    (ortho_w, ortho_h),
                    &user_props,
                    obj,
                    origin,
                    scale,
                    angles,
                    color,
                    alpha,
                    &initial_text,
                    None,
                    &mut stats,
                );
                let effective_text = scripts
                    .text
                    .as_ref()
                    .map(|s| s.current.borrow().clone())
                    .unwrap_or(initial_text);

                match TextQuadRenderer::new(
                    gpu,
                    scene_draw_format,
                    assets,
                    obj,
                    effective_text,
                    &user_props,
                ) {
                    Ok(renderer) => {
                        stats.texts_loaded += 1;
                        nodes.push(SceneNode::Text(Box::new(PreparedTextLayer {
                            name: obj.name.clone(),
                            origin,
                            scale,
                            angles,
                            parent_transform,
                            parallax_depth,
                            color,
                            brightness,
                            alpha,
                            renderer,
                            scripts,
                        })));
                    }
                    Err(err) => {
                        skipped_layers
                            .push(format!("[{idx}] {:?} (Text load failed: {err})", obj.name));
                    }
                }
                continue;
            }
            if obj.kind() != SceneObjectKind::ImageOrModel {
                skipped_layers.push(format!("[{idx}] {:?} (kind={:?})", obj.name, obj.kind()));
                continue;
            }

            let (model_def, mat_pass) = load_object_model_and_pass(obj, assets);
            let is_compose = is_compose_object(obj)
                || mat_pass
                    .textures
                    .first()
                    .and_then(|t| t.as_deref())
                    .is_some_and(|t| t.starts_with("_rt_") || t.starts_with("_alias_"));
            let is_fullscreen_compose =
                is_compose && is_fullscreen_compose_object(obj, ortho_w, ortho_h);

            // Collect visible effects on this layer.
            let visible_effects: Vec<&frame_scene::SceneEffect> = obj
                .effects
                .iter()
                .filter(|eff| {
                    !eff.file.is_empty()
                        && eff
                            .visible
                            .as_ref()
                            .and_then(|d| dynamic_to_bool(d, &user_props))
                            .unwrap_or(true)
                })
                .collect();

            if is_compose && visible_effects.is_empty() {
                skipped_layers.push(format!(
                    "[{idx}] {:?} (empty composition layer with no active effects)",
                    obj.name
                ));
                continue;
            }

            // Load base material textures.
            let mut base_textures: Vec<Arc<GpuTexture>> = Vec::new();
            for tex_slot in &mat_pass.textures {
                if let Some(tex_ref) = tex_slot {
                    base_textures.push(load_or_cache_texture(
                        gpu,
                        assets,
                        tex_ref,
                        &mut tex_cache,
                        &fallback_white,
                        max_uncompressed_tex_dim,
                        &mut stats,
                    ));
                } else {
                    base_textures.push(Arc::clone(&fallback_white));
                }
            }
            if base_textures.is_empty() {
                base_textures.push(Arc::clone(&fallback_white));
            }

            let primary_tex = &base_textures[0];
            let quad_size = if is_fullscreen_compose {
                [ortho_w as f32, ortho_h as f32]
            } else {
                resolve_layer_size(obj, model_def.as_ref(), primary_tex, ortho_w, ortho_h)
            };
            let (x0, x1, y0, y1) =
                aligned_bounds(quad_size[0], quad_size[1], obj.alignment.as_deref());
            let local_ortho = Mat4::ortho_wgpu(x0, x1, y0, y1, -1000.0, 1000.0);
            let quad_verts = build_quad_from_bounds(x0, x1, y0, y1, primary_tex.uv_scale);
            let vertex_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("layer-vb-{}", obj.name)),
                size: (quad_verts.len() * size_of::<SceneVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue()
                .write_buffer(&vertex_buffer, 0, SceneVertex::slice_as_bytes(&quad_verts));

            // Load optional `.mdl` puppet mesh & skeletal rig (Stage S5).
            let loaded_puppet = if !is_compose
                && let Some(mdl_path) = model_def.as_ref().and_then(|m| m.puppet.as_deref())
            {
                assets
                    .read_bytes(mdl_path)
                    .and_then(|bytes| match MdlFile::from_bytes(&bytes) {
                        Ok(mdl) => {
                            let sub = mdl.primary_submesh()?.clone();
                            if sub.vertices.is_empty() || sub.indices.is_empty() {
                                None
                            } else {
                                let rig = if sub.is_skinned() {
                                    PuppetRig::from_mdl(&mdl, &obj.animationlayers, &user_props)
                                } else {
                                    None
                                };
                                Some((sub, rig))
                            }
                        }
                        Err(err) => {
                            tracing::warn!(
                                layer = %obj.name,
                                mdl = %mdl_path,
                                error = %err,
                                "failed to parse .mdl puppet mesh; falling back to flat quad"
                            );
                            None
                        }
                    })
            } else {
                None
            };
            let has_puppet = loaded_puppet.is_some();

            // Attempt to build multi-pass effect graph if the layer has visible effects.
            let (rt_w, rt_h) = if is_fullscreen_compose {
                scene_rt.as_ref().map_or_else(
                    || cap_rt_dimensions_to(ortho_w, ortho_h, rt_max_dim),
                    |rt| rt.texture_size,
                )
            } else {
                cap_rt_dimensions_to(
                    quad_size[0].round().max(1.0) as u32,
                    quad_size[1].round().max(1.0) as u32,
                    rt_max_dim,
                )
            };

            let mut prepared_passes: Vec<CompiledPass> = Vec::new();
            let mut capture_scene_into: Option<Arc<GpuTexture>> = None;
            let mut puppet_effect_output_rt: Option<Arc<GpuTexture>> = None;

            if !visible_effects.is_empty() {
                // Reuse shared ping-pong RTs from `rt_pool` instead of allocating fresh per-layer RTs.
                let ping_a = rt_pool.get_or_alloc(gpu, rt_w, rt_h, 0);
                let ping_b = rt_pool.get_or_alloc(gpu, rt_w, rt_h, 1);

                let obj_color = obj
                    .color
                    .as_ref()
                    .and_then(|d| dynamic_to_vec3(d, &user_props))
                    .unwrap_or([1.0, 1.0, 1.0]);
                let obj_brightness = obj
                    .brightness
                    .as_ref()
                    .and_then(|d| dynamic_to_f32(d, &user_props))
                    .unwrap_or(1.0);
                let obj_alpha = obj
                    .alpha
                    .as_ref()
                    .and_then(|d| dynamic_to_f32(d, &user_props))
                    .unwrap_or(1.0);
                let simple_base_shader = mat_pass.shader.as_deref().is_none_or(|s| {
                    s.eq_ignore_ascii_case("genericimage2")
                        || s.eq_ignore_ascii_case("genericimage4")
                });
                let identity_tint = (obj_color[0] - 1.0).abs() < 1e-3
                    && (obj_color[1] - 1.0).abs() < 1e-3
                    && (obj_color[2] - 1.0).abs() < 1e-3
                    && (obj_brightness - 1.0).abs() < 1e-3
                    && (obj_alpha - 1.0).abs() < 1e-3
                    && !obj.color.as_ref().is_some_and(DynamicValue::has_script)
                    && !obj.alpha.as_ref().is_some_and(DynamicValue::has_script);
                let can_skip_base_pass = !is_compose
                    && simple_base_shader
                    && identity_tint
                    && (primary_tex.uv_scale[0] - 1.0).abs() < 1e-4
                    && (primary_tex.uv_scale[1] - 1.0).abs() < 1e-4
                    && mat_pass.constantshadervalues.is_empty();

                // Compile all valid effects into passes targeting shared ping-pong RTs.
                // - Non-compose layers with identity tint & unpadded UVs sample `primary_tex` directly
                //   in pass 0 (eliminating a full-size copy `base_pass` every frame!).
                // - Multi-pass fullscreen compose layers sample `scene_rt` directly in pass 0
                //   (eliminating a fullscreen `copy_texture_to_texture` copy every frame!).
                let (mut eff_passes, final_rt, used_direct_input) = build_layer_effect_passes(
                    gpu,
                    assets,
                    &obj.name,
                    &visible_effects,
                    &ping_a,
                    &ping_b,
                    if can_skip_base_pass {
                        Some(primary_tex)
                    } else {
                        None
                    },
                    &mut rt_pool,
                    rt_max_dim,
                    scene_rt.as_ref(),
                    (rt_w, rt_h),
                    scene_draw_format,
                    mat_pass.blending.as_deref(),
                    is_fullscreen_compose,
                    has_puppet,
                    &user_props,
                    &mut tex_cache,
                    &fallback_white,
                    max_uncompressed_tex_dim,
                    &mut stats,
                );

                if !eff_passes.is_empty() {
                    if is_fullscreen_compose {
                        if !used_direct_input {
                            // Single-pass compose layer: snapshot `scene_rt` -> `ping_a` before draw.
                            capture_scene_into = Some(Arc::clone(&ping_a));
                        }
                    } else if !is_compose && !used_direct_input {
                        // Draw base layer (unskinned atlas quad) into `ping_a` first.
                        let base_pass = compile_material_pass(
                            gpu,
                            assets,
                            &format!("base-{}", obj.name),
                            &mat_pass,
                            base_textures.clone(),
                            &user_props,
                            OFFSCREEN_FORMAT,
                            wgpu::BlendState::REPLACE,
                            PassTarget::Offscreen(Arc::clone(&ping_a)),
                            None,
                            &mut tex_cache,
                            &fallback_white,
                            &mut stats,
                        )?;
                        prepared_passes.push(base_pass);
                    }
                    prepared_passes.append(&mut eff_passes);
                    if has_puppet {
                        puppet_effect_output_rt = Some(final_rt);
                    }
                } else if is_compose {
                    skipped_layers.push(format!(
                        "[{idx}] {:?} (composition layer had no compilable effect passes)",
                        obj.name
                    ));
                    continue;
                }
            }

            let mut puppet_vb: Option<wgpu::Buffer> = None;
            let mut puppet_ib: Option<wgpu::Buffer> = None;
            let mut puppet_index_count: u32 = 0;
            let mut puppet_rig: Option<PuppetRig> = None;

            if let Some((submesh, rig)) = loaded_puppet {
                // If effects ran into an offscreen RT, that RT is already unpadded `[0..1]`;
                // otherwise apply `primary_tex.uv_scale` directly to puppet UVs.
                let uv_scale = if puppet_effect_output_rt.is_some() {
                    [1.0, 1.0]
                } else {
                    primary_tex.uv_scale
                };
                let pverts: Vec<SceneVertex> = submesh
                    .vertices
                    .iter()
                    .map(|v| SceneVertex {
                        pos: v.position,
                        uv: [v.tex_coord[0] * uv_scale[0], v.tex_coord[1] * uv_scale[1]],
                        normal: v.normal,
                        color: [1.0, 1.0, 1.0, 1.0],
                        blend_indices: v.blend_indices,
                        blend_weights: v.blend_weights,
                    })
                    .collect();

                let pvb = gpu.device().create_buffer(&wgpu::BufferDescriptor {
                    label: Some(&format!("puppet-vb-{}", obj.name)),
                    size: (pverts.len() * size_of::<SceneVertex>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                gpu.queue()
                    .write_buffer(&pvb, 0, SceneVertex::slice_as_bytes(&pverts));

                // `wgpu::Queue::write_buffer` requires 4-byte aligned byte slice length.
                let mut padded_indices = submesh.indices.clone();
                if padded_indices.len() % 2 != 0 {
                    padded_indices.push(0);
                }
                let ib_bytes: Vec<u8> = padded_indices
                    .iter()
                    .flat_map(|i| i.to_le_bytes())
                    .collect();
                let pib = gpu.device().create_buffer(&wgpu::BufferDescriptor {
                    label: Some(&format!("puppet-ib-{}", obj.name)),
                    size: ib_bytes.len() as u64,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                gpu.queue().write_buffer(&pib, 0, &ib_bytes);

                let mut puppet_mat = mat_pass.clone();
                puppet_mat.cullmode = Some("nocull".to_string());
                if let Some(ref r) = rig {
                    puppet_mat
                        .combos
                        .insert("SKINNING".to_string(), Value::from(1));
                    puppet_mat
                        .combos
                        .insert("BONECOUNT".to_string(), Value::from(r.bone_count() as u64));
                }

                let mut final_puppet_textures = base_textures;
                if let Some(eff_rt) = puppet_effect_output_rt {
                    if final_puppet_textures.is_empty() {
                        final_puppet_textures.push(eff_rt);
                    } else {
                        final_puppet_textures[0] = eff_rt;
                    }
                }

                let blend = blend_state_from_we(mat_pass.blending.as_deref());
                let puppet_pass = compile_material_pass(
                    gpu,
                    assets,
                    &format!("puppet-{}", obj.name),
                    &puppet_mat,
                    final_puppet_textures,
                    &user_props,
                    scene_draw_format,
                    blend,
                    PassTarget::SceneOutput,
                    Some(PassGeometry::PuppetMesh),
                    &mut tex_cache,
                    &fallback_white,
                    &mut stats,
                )?;
                prepared_passes.push(puppet_pass);
                puppet_vb = Some(pvb);
                puppet_ib = Some(pib);
                puppet_index_count = submesh.indices.len() as u32;
                puppet_rig = rig;
                stats.puppets_loaded += 1;
            } else if prepared_passes.is_empty() {
                // Non-puppet layer with 0 compiled effect passes: draw base quad straight to SceneOutput.
                let blend = blend_state_from_we(mat_pass.blending.as_deref());
                let base_pass = compile_material_pass(
                    gpu,
                    assets,
                    &format!("base-{}", obj.name),
                    &mat_pass,
                    base_textures,
                    &user_props,
                    scene_draw_format,
                    blend,
                    PassTarget::SceneOutput,
                    None,
                    &mut tex_cache,
                    &fallback_white,
                    &mut stats,
                )?;
                prepared_passes.push(base_pass);
            }

            let origin = obj
                .origin
                .as_ref()
                .and_then(|d| dynamic_to_vec3(d, &user_props))
                .unwrap_or([ortho_w as f32 * 0.5, ortho_h as f32 * 0.5, 0.0]);
            let scale = obj
                .scale
                .as_ref()
                .and_then(|d| dynamic_to_vec3(d, &user_props))
                .unwrap_or([1.0, 1.0, 1.0]);
            let angles = obj
                .angles
                .as_ref()
                .and_then(|d| dynamic_to_vec3(d, &user_props))
                .unwrap_or([0.0, 0.0, 0.0]);
            let parent_transform = compute_parent_transform(obj.parent, &obj_by_id, &user_props);
            let parallax_depth = obj
                .parallax_depth_camel
                .as_deref()
                .or(obj.parallax_depth.as_deref())
                .and_then(parse_vec2_str)
                .unwrap_or([0.0, 0.0]);
            let color = obj
                .color
                .as_ref()
                .and_then(|d| dynamic_to_vec3(d, &user_props))
                .unwrap_or([1.0, 1.0, 1.0]);
            let brightness = obj
                .brightness
                .as_ref()
                .and_then(|d| dynamic_to_f32(d, &user_props))
                .unwrap_or(1.0);
            let alpha = obj
                .alpha
                .as_ref()
                .and_then(|d| dynamic_to_f32(d, &user_props))
                .unwrap_or(1.0);
            let fullscreen = obj.fullscreen.unwrap_or(false) || is_fullscreen_compose;
            let layer_uses_audio = prepared_passes.iter().any(|p| {
                p.vs_uniforms
                    .uniforms
                    .iter()
                    .chain(p.fs_uniforms.uniforms.iter())
                    .any(|u| u.name.starts_with("g_AudioSpectrum"))
            });
            let skip_when_silent = is_compose && !fullscreen && layer_uses_audio;
            let scripts = compile_layer_scripts(
                &mut script_engine,
                (ortho_w, ortho_h),
                &user_props,
                obj,
                origin,
                scale,
                angles,
                color,
                alpha,
                "",
                puppet_rig.as_ref(),
                &mut stats,
            );

            nodes.push(SceneNode::Image(Box::new(PreparedLayer {
                name: obj.name.clone(),
                origin,
                scale,
                angles,
                parent_transform,
                local_ortho,
                parallax_depth,
                color,
                brightness,
                alpha,
                fullscreen,
                skip_when_silent,
                capture_scene_into,
                vertex_buffer,
                puppet_vb,
                puppet_ib,
                puppet_index_count,
                puppet_rig,
                scripts,
                passes: prepared_passes,
            })));
        }

        // Flush all texture/buffer uploads and wait once so `wgpu` reclaims load-time staging buffers.
        gpu.queue().submit(std::iter::empty());
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());

        let report = SceneLoadReport {
            ortho_size: (ortho_w, ortho_h),
            rendered_layers: nodes.len(),
            skipped_layers,
            bc_textures: stats.bc_textures,
            uncompressed_textures: stats.uncompressed_textures,
            we_shaders_compiled: stats.we_shaders_compiled,
            fallback_shaders_used: stats.fallback_shaders_used,
            effects_loaded: stats.effects_loaded,
            effect_passes_compiled: stats.effect_passes_compiled,
            particles_loaded: stats.particles_loaded,
            puppets_loaded: stats.puppets_loaded,
            texts_loaded: stats.texts_loaded,
            scripts_loaded: stats.scripts_loaded,
            effects_skipped: stats.effects_skipped,
        };

        let shader_uses_audio = nodes.iter().any(|n| match n {
            SceneNode::Image(layer) => layer.passes.iter().any(|p| {
                p.vs_uniforms
                    .uniforms
                    .iter()
                    .chain(p.fs_uniforms.uniforms.iter())
                    .any(|u| u.name.starts_with("g_AudioSpectrum"))
            }),
            SceneNode::Particle(_) | SceneNode::Text(_) => false,
        });
        let script_uses_audio = script_engine
            .as_ref()
            .is_some_and(SceneScriptEngine::uses_audio);
        let uses_audio = shader_uses_audio || script_uses_audio;

        Ok(Self {
            ortho_width: ortho_w as f32,
            ortho_height: ortho_h as f32,
            zoom,
            clear_color,
            clear_enabled,
            parallax_enabled,
            parallax_amount,
            parallax_mouse_influence,
            target_format,
            ndc_quad_vb,
            scene_rt,
            scene_blit,
            nodes,
            uses_audio,
            audio_spectrum: RefCell::new(AudioSpectrumSnapshot::SILENT),
            script_engine: script_engine.map(RefCell::new),
            last_time_sec: Cell::new(None),
            ubo_scratch: RefCell::new(Vec::with_capacity(2048)),
            report,
        })
    }

    /// Returns `true` if any compiled shader in this scene references `g_AudioSpectrum*` uniforms.
    #[must_use]
    pub const fn uses_audio(&self) -> bool {
        self.uses_audio
    }

    /// Updates the live stereo audio spectrum snapshot consumed by `g_AudioSpectrum*` shader uniforms.
    pub fn set_audio_spectrum(&self, snapshot: AudioSpectrumSnapshot) {
        *self.audio_spectrum.borrow_mut() = snapshot;
    }

    /// Returns the load summary report (layers, textures, compiled effects, skipped items).
    #[must_use]
    pub const fn report(&self) -> &SceneLoadReport {
        &self.report
    }

    /// Returns the `wgpu::TextureFormat` this renderer targets.
    #[must_use]
    pub const fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Encodes and submits one full scene frame (including all multi-pass effect graphs) into `target_view`.
    pub fn render_to_view(
        &self,
        gpu: &GpuContext,
        target_view: &wgpu::TextureView,
        viewport_width: u32,
        viewport_height: u32,
        time_sec: f32,
        cursor_norm: Option<(f32, f32)>,
    ) {
        let (scene_view, scene_w, scene_h) = if let Some(rt) = &self.scene_rt {
            (&rt.view, rt.texture_size.0, rt.texture_size.1)
        } else {
            (target_view, viewport_width.max(1), viewport_height.max(1))
        };

        let vw = scene_w as f32;
        let vh = scene_h as f32;

        // Compute cover-scaled orthographic projection matching Wallpaper Engine's default fill behavior.
        let scene_aspect = self.ortho_width / self.ortho_height;
        let view_aspect = vw / vh;
        let (mut vis_w, mut vis_h) = if view_aspect > scene_aspect {
            (self.ortho_width, self.ortho_width / view_aspect)
        } else {
            (self.ortho_height * view_aspect, self.ortho_height)
        };
        vis_w /= self.zoom;
        vis_h /= self.zoom;

        let cx = self.ortho_width * 0.5;
        let cy = self.ortho_height * 0.5;
        let (mouse_x, mouse_y) = cursor_norm.unwrap_or((0.5, 0.5));
        let parallax_dx = if self.parallax_enabled {
            (mouse_x - 0.5)
                * self.parallax_amount
                * self.parallax_mouse_influence
                * self.ortho_width
                * 0.1
        } else {
            0.0
        };
        let parallax_dy = if self.parallax_enabled {
            (0.5 - mouse_y)
                * self.parallax_amount
                * self.parallax_mouse_influence
                * self.ortho_height
                * 0.1
        } else {
            0.0
        };

        let vp = Mat4::ortho_wgpu(
            cx - vis_w * 0.5,
            cx + vis_w * 0.5,
            cy - vis_h * 0.5,
            cy + vis_h * 0.5,
            -10000.0,
            10000.0,
        );

        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scene-render-encoder"),
            });

        // Advance SceneScript engine once per frame if this scene has active scripts.
        let audio_snap = *self.audio_spectrum.borrow();
        let frametime = match self.last_time_sec.replace(Some(time_sec)) {
            Some(prev) => (time_sec - prev).clamp(0.0, 0.1),
            None => 1.0 / 60.0,
        };
        if let Some(se_cell) = &self.script_engine {
            let cursor_world = [
                mouse_x * self.ortho_width,
                (1.0 - mouse_y) * self.ortho_height,
                0.0,
            ];
            se_cell
                .borrow_mut()
                .begin_frame(frametime, time_sec, &audio_snap, cursor_world);
        }

        // Batch consecutive `SceneOutput` draws (direct layers, particles, text) into ONE `RenderPass`
        // to eliminate redundant color-target load/store flushes on the iGPU.
        enum SceneOutputDraw<'a> {
            Particle {
                layer: &'a ParticleLayer,
                count: u32,
            },
            Text {
                layer: &'a PreparedTextLayer,
            },
            ImagePass {
                layer: &'a PreparedLayer,
                pass: &'a CompiledPass,
            },
        }

        let mut pending_draws: Vec<SceneOutputDraw<'_>> = Vec::with_capacity(self.nodes.len());
        let mut scene_cleared = !self.clear_enabled;
        let mut ubo_buf = self.ubo_scratch.borrow_mut();

        let flush_scene_draws = |draws: &mut Vec<SceneOutputDraw<'_>>,
                                 enc: &mut wgpu::CommandEncoder,
                                 cleared: &mut bool,
                                 clear_color: wgpu::Color| {
            if draws.is_empty() && *cleared {
                return;
            }
            let load_op = if !*cleared {
                *cleared = true;
                wgpu::LoadOp::Clear(clear_color)
            } else {
                wgpu::LoadOp::Load
            };
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene-batched-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: load_op,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            for draw in draws.drain(..) {
                match draw {
                    SceneOutputDraw::Particle { layer, count } => {
                        layer.record_draw(&mut rpass, count);
                    }
                    SceneOutputDraw::Text { layer } => {
                        layer.renderer.record_draw(&mut rpass);
                    }
                    SceneOutputDraw::ImagePass { layer, pass } => {
                        rpass.set_pipeline(&pass.pipeline);
                        rpass.set_bind_group(0, &pass.vs_bind_group, &[]);
                        rpass.set_bind_group(1, &pass.fs_bind_group, &[]);
                        match pass.geometry {
                            PassGeometry::PuppetMesh => {
                                if let (Some(pvb), Some(pib)) = (&layer.puppet_vb, &layer.puppet_ib)
                                {
                                    rpass.set_vertex_buffer(0, pvb.slice(..));
                                    rpass
                                        .set_index_buffer(pib.slice(..), wgpu::IndexFormat::Uint16);
                                    rpass.draw_indexed(0..layer.puppet_index_count, 0, 0..1);
                                }
                            }
                            PassGeometry::LayerQuad => {
                                rpass.set_vertex_buffer(0, layer.vertex_buffer.slice(..));
                                rpass.draw(0..6, 0..1);
                            }
                            PassGeometry::NdcQuad => {
                                rpass.set_vertex_buffer(0, self.ndc_quad_vb.slice(..));
                                rpass.draw(0..6, 0..1);
                            }
                        }
                    }
                }
            }
        };

        // Update all pass UBOs and record passes/particles/text in strict scene z-order.
        for node in &self.nodes {
            let layer = match node {
                SceneNode::Particle(pl) => {
                    let px = pl.origin[0] + parallax_dx * pl.parallax_depth[0];
                    let py = pl.origin[1] + parallax_dy * pl.parallax_depth[1];
                    let local = Mat4::mul(
                        Mat4::translate(px, py, pl.origin[2]),
                        Mat4::mul(
                            Mat4::rotate_euler_xyz(pl.angles[0], pl.angles[1], pl.angles[2]),
                            Mat4::scale(pl.scale[0], pl.scale[1], pl.scale[2]),
                        ),
                    );
                    let model = Mat4::mul(Mat4(pl.parent_transform), local);
                    let world_mvp = Mat4::mul(vp, model);
                    let inst_count = pl.update_and_upload(gpu, world_mvp.0, time_sec);
                    if inst_count > 0 {
                        pending_draws.push(SceneOutputDraw::Particle {
                            layer: pl,
                            count: inst_count,
                        });
                    }
                    continue;
                }
                SceneNode::Text(tl) => {
                    let mut visible = true;
                    let mut alpha = tl.alpha;
                    let mut color = tl.color;
                    let mut origin = tl.origin;
                    let mut scale = tl.scale;
                    let mut angles = tl.angles;
                    let mut text_to_draw: Option<String> = None;

                    if let Some(se_cell) = &self.script_engine {
                        let mut se = se_cell.borrow_mut();
                        if let Some(s) = &tl.scripts.visible {
                            let v = se.update_bool(s.handle, s.current.get());
                            s.current.set(v);
                            visible = v;
                        }
                        if let Some(s) = &tl.scripts.alpha {
                            let v = se.update_f32(s.handle, s.current.get());
                            s.current.set(v);
                            alpha = v;
                        }
                        if let Some(s) = &tl.scripts.color {
                            let v = se.update_vec3(s.handle, s.current.get());
                            s.current.set(v);
                            color = v;
                        }
                        if let Some(s) = &tl.scripts.origin {
                            let v = se.update_vec3(s.handle, s.current.get());
                            s.current.set(v);
                            origin = v;
                        }
                        if let Some(s) = &tl.scripts.scale {
                            let v = se.update_vec3(s.handle, s.current.get());
                            s.current.set(v);
                            scale = v;
                        }
                        if let Some(s) = &tl.scripts.angles {
                            let v = se.update_vec3(s.handle, s.current.get());
                            s.current.set(v);
                            angles = v;
                        }
                        if let Some(s) = &tl.scripts.text {
                            let cur = s.current.borrow().clone();
                            let next = se.update_string(s.handle, &cur);
                            *s.current.borrow_mut() = next.clone();
                            text_to_draw = Some(next);
                        }
                    }

                    if !visible || alpha <= 1e-4 {
                        continue;
                    }
                    let has_pixels = match text_to_draw.as_deref() {
                        Some(s) => tl.renderer.sync_text_if_changed(gpu, s),
                        None => tl
                            .renderer
                            .sync_text_if_changed(gpu, tl.renderer.initial_text()),
                    };
                    if !has_pixels {
                        continue;
                    }

                    let px = origin[0] + parallax_dx * tl.parallax_depth[0];
                    let py = origin[1] + parallax_dy * tl.parallax_depth[1];
                    let local = Mat4::mul(
                        Mat4::translate(px, py, origin[2]),
                        Mat4::mul(
                            Mat4::rotate_euler_xyz(angles[0], angles[1], angles[2]),
                            Mat4::scale(scale[0], scale[1], scale[2]),
                        ),
                    );
                    let model = Mat4::mul(tl.parent_transform, local);
                    let world_mvp = Mat4::mul(vp, model);
                    tl.renderer
                        .upload_uniforms(gpu, world_mvp.0, color, tl.brightness, alpha);
                    pending_draws.push(SceneOutputDraw::Text { layer: tl });
                    continue;
                }
                SceneNode::Image(layer) => layer,
            };

            if layer.skip_when_silent && audio_snap.is_silent() {
                continue;
            }

            let mut layer_visible = true;
            let mut layer_alpha = layer.alpha;
            let mut layer_color = layer.color;
            let mut layer_origin = layer.origin;
            let mut layer_scale = layer.scale;
            let mut layer_angles = layer.angles;
            let mut puppet_blend_overrides: Vec<Option<f32>> = Vec::new();

            if let Some(se_cell) = &self.script_engine {
                let mut se = se_cell.borrow_mut();
                if let Some(s) = &layer.scripts.visible {
                    let v = se.update_bool(s.handle, s.current.get());
                    s.current.set(v);
                    layer_visible = v;
                }
                if let Some(s) = &layer.scripts.alpha {
                    let v = se.update_f32(s.handle, s.current.get());
                    s.current.set(v);
                    layer_alpha = v;
                }
                if let Some(s) = &layer.scripts.color {
                    let v = se.update_vec3(s.handle, s.current.get());
                    s.current.set(v);
                    layer_color = v;
                }
                if let Some(s) = &layer.scripts.origin {
                    let v = se.update_vec3(s.handle, s.current.get());
                    s.current.set(v);
                    layer_origin = v;
                }
                if let Some(s) = &layer.scripts.scale {
                    let v = se.update_vec3(s.handle, s.current.get());
                    s.current.set(v);
                    layer_scale = v;
                }
                if let Some(s) = &layer.scripts.angles {
                    let v = se.update_vec3(s.handle, s.current.get());
                    s.current.set(v);
                    layer_angles = v;
                }
                if !layer.scripts.puppet_blends.is_empty()
                    && let Some(rig) = &layer.puppet_rig
                {
                    puppet_blend_overrides.resize(rig.layer_source_indices().len(), None);
                    for (rig_idx, s) in &layer.scripts.puppet_blends {
                        let v = se.update_f32(s.handle, s.current.get());
                        s.current.set(v);
                        if let Some(slot) = puppet_blend_overrides.get_mut(*rig_idx) {
                            *slot = Some(v);
                        }
                    }
                }
            }

            if !layer_visible || (!layer.fullscreen && layer_alpha <= 1e-4) {
                continue;
            }

            let model = if layer.fullscreen {
                Mat4::translate(cx, cy, 0.0)
            } else {
                let px = layer_origin[0] + parallax_dx * layer.parallax_depth[0];
                let py = layer_origin[1] + parallax_dy * layer.parallax_depth[1];
                let local = Mat4::mul(
                    Mat4::translate(px, py, layer_origin[2]),
                    Mat4::mul(
                        Mat4::rotate_euler_xyz(layer_angles[0], layer_angles[1], layer_angles[2]),
                        Mat4::scale(layer_scale[0], layer_scale[1], layer_scale[2]),
                    ),
                );
                Mat4::mul(layer.parent_transform, local)
            };
            let world_mvp = Mat4::mul(vp, model);

            // Composition layer snapshot: flush prior scene draws before GPU-to-GPU copy.
            if let (Some(src_rt), Some(dst_rt)) = (&self.scene_rt, &layer.capture_scene_into)
                && src_rt.texture_size == dst_rt.texture_size
            {
                flush_scene_draws(
                    &mut pending_draws,
                    &mut encoder,
                    &mut scene_cleared,
                    self.clear_color,
                );
                encoder.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &src_rt.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &dst_rt.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: src_rt.texture_size.0,
                        height: src_rt.texture_size.1,
                        depth_or_array_layers: 1,
                    },
                );
            }

            let mut run_passes = |bones_slice: Option<&[u8]>| {
                for cpass in &layer.passes {
                    if let Some((src, dst)) = &cpass.pre_copy
                        && src.texture_size == dst.texture_size
                    {
                        flush_scene_draws(
                            &mut pending_draws,
                            &mut encoder,
                            &mut scene_cleared,
                            self.clear_color,
                        );
                        encoder.copy_texture_to_texture(
                            wgpu::TexelCopyTextureInfo {
                                texture: &src.texture,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            wgpu::TexelCopyTextureInfo {
                                texture: &dst.texture,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            wgpu::Extent3d {
                                width: src.texture_size.0,
                                height: src.texture_size.1,
                                depth_or_array_layers: 1,
                            },
                        );
                    }

                    let (pass_mvp, pass_viewport) = match (&cpass.target, cpass.geometry) {
                        (
                            PassTarget::Offscreen(rt),
                            PassGeometry::LayerQuad | PassGeometry::PuppetMesh,
                        ) => (
                            layer.local_ortho,
                            [rt.texture_size.0 as f32, rt.texture_size.1 as f32],
                        ),
                        (PassTarget::Offscreen(rt), PassGeometry::NdcQuad) => (
                            Mat4::identity(),
                            [rt.texture_size.0 as f32, rt.texture_size.1 as f32],
                        ),
                        (
                            PassTarget::SceneOutput,
                            PassGeometry::LayerQuad | PassGeometry::PuppetMesh,
                        ) => (world_mvp, [vw, vh]),
                        (PassTarget::SceneOutput, PassGeometry::NdcQuad) => {
                            (Mat4::identity(), [vw, vh])
                        }
                    };

                    let ctx = UniformEvalContext {
                        mvp: pass_mvp,
                        effect_mvp: world_mvp,
                        model,
                        vp,
                        color: layer_color,
                        brightness: layer.brightness,
                        alpha: layer_alpha,
                        time_sec,
                        viewport: pass_viewport,
                        pointer: [mouse_x, 1.0 - mouse_y],
                        textures: &cpass.textures,
                        constants: &cpass.constants,
                        bones_std140: bones_slice,
                        audio: &audio_snap,
                    };

                    if let Some(ubo) = &cpass.vs_ubo {
                        pack_uniform_buffer_into(
                            &cpass.vs_uniforms.uniforms,
                            cpass.vs_uniforms.buffer_size,
                            &ctx,
                            &mut ubo_buf,
                        );
                        gpu.queue().write_buffer(ubo, 0, &ubo_buf);
                    }
                    if let Some(ubo) = &cpass.fs_ubo {
                        pack_uniform_buffer_into(
                            &cpass.fs_uniforms.uniforms,
                            cpass.fs_uniforms.buffer_size,
                            &ctx,
                            &mut ubo_buf,
                        );
                        gpu.queue().write_buffer(ubo, 0, &ubo_buf);
                    }

                    match &cpass.target {
                        PassTarget::SceneOutput => {
                            pending_draws.push(SceneOutputDraw::ImagePass { layer, pass: cpass });
                        }
                        PassTarget::Offscreen(rt) => {
                            flush_scene_draws(
                                &mut pending_draws,
                                &mut encoder,
                                &mut scene_cleared,
                                self.clear_color,
                            );
                            let offscreen_load = if cpass.geometry == PassGeometry::NdcQuad {
                                // SAFETY: `PassGeometry::NdcQuad` covers 100% of the offscreen RT
                                // (`[-1..+1]`) with `BlendState::REPLACE`, overwriting every pixel
                                // without reading previous attachment contents.
                                wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() })
                            } else {
                                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                            };
                            let mut rpass =
                                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                    label: Some("scene-offscreen-pass"),
                                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                        view: &rt.view,
                                        depth_slice: None,
                                        resolve_target: None,
                                        ops: wgpu::Operations {
                                            load: offscreen_load,
                                            store: wgpu::StoreOp::Store,
                                        },
                                    })],
                                    depth_stencil_attachment: None,
                                    occlusion_query_set: None,
                                    timestamp_writes: None,
                                    multiview_mask: None,
                                });
                            rpass.set_pipeline(&cpass.pipeline);
                            rpass.set_bind_group(0, &cpass.vs_bind_group, &[]);
                            rpass.set_bind_group(1, &cpass.fs_bind_group, &[]);
                            match cpass.geometry {
                                PassGeometry::PuppetMesh => {
                                    if let (Some(pvb), Some(pib)) =
                                        (&layer.puppet_vb, &layer.puppet_ib)
                                    {
                                        rpass.set_vertex_buffer(0, pvb.slice(..));
                                        rpass.set_index_buffer(
                                            pib.slice(..),
                                            wgpu::IndexFormat::Uint16,
                                        );
                                        rpass.draw_indexed(0..layer.puppet_index_count, 0, 0..1);
                                    }
                                }
                                PassGeometry::LayerQuad => {
                                    rpass.set_vertex_buffer(0, layer.vertex_buffer.slice(..));
                                    rpass.draw(0..6, 0..1);
                                }
                                PassGeometry::NdcQuad => {
                                    rpass.set_vertex_buffer(0, self.ndc_quad_vb.slice(..));
                                    rpass.draw(0..6, 0..1);
                                }
                            }
                        }
                    }
                }
            };

            if let Some(rig) = &layer.puppet_rig {
                rig.evaluate_bones_std140_into(time_sec, &puppet_blend_overrides, |bones| {
                    run_passes(Some(bones));
                });
            } else {
                run_passes(None);
            }
        }

        // Flush any remaining batched `SceneOutput` draws (and ensure clear runs even for empty scenes).
        flush_scene_draws(
            &mut pending_draws,
            &mut encoder,
            &mut scene_cleared,
            self.clear_color,
        );

        // If the scene rendered into `scene_rt` for composition layers, blit to `target_view`.
        if let Some(blit) = &self.scene_blit {
            // SAFETY: Fullscreen triangle (`0..3`) covers 100% of `target_view` with `REPLACE`
            // blending, unconditionally overwriting every pixel.
            let blit_load = wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() });
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene-final-blit-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: blit_load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&blit.pipeline);
            rpass.set_bind_group(0, &blit.bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }

        gpu.queue().submit(Some(encoder.finish()));
    }

    /// Renders a single headless frame into an off-screen `Rgba8Unorm` texture and reads back
    /// tightly packed `width * height * 4` RGBA8 pixels.
    pub fn render_to_rgba(
        &self,
        gpu: &GpuContext,
        width: u32,
        height: u32,
        time_sec: f32,
        cursor_norm: Option<(f32, f32)>,
    ) -> Result<Vec<u8>> {
        if self.target_format != wgpu::TextureFormat::Rgba8Unorm {
            return Err(RenderError::Io(format!(
                "render_to_rgba requires SceneRenderer built for Rgba8Unorm, got {:?}",
                self.target_format
            )));
        }
        let w = width.max(1);
        let h = height.max(1);
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-offscreen-target"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());

        self.render_to_view(gpu, &view, w, h, time_sec, cursor_norm);

        let unpadded_bpr = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let buf_size = u64::from(padded_bpr) * u64::from(h);

        let readback = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene-offscreen-readback"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scene-readback-encoder"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(h),
                },
            },
            extent,
        );
        gpu.queue().submit(Some(encoder.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = gpu.device().poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|e| RenderError::Io(format!("readback channel error: {e}")))?
            .map_err(|e| RenderError::Io(format!("readback buffer map failed: {e}")))?;

        let mapped = slice
            .get_mapped_range()
            .map_err(|e| RenderError::Io(format!("get_mapped_range failed: {e}")))?;
        let mut rgba = Vec::with_capacity((unpadded_bpr as usize) * (h as usize));
        for row in 0..(h as usize) {
            let start = row * (padded_bpr as usize);
            rgba.extend_from_slice(&mapped[start..start + (unpadded_bpr as usize)]);
        }
        drop(mapped);
        readback.unmap();
        Ok(rgba)
    }

    /// Renders a headless frame and saves it to `out_path` as an 8-bit RGBA PNG.
    pub fn render_to_png(
        &self,
        gpu: &GpuContext,
        width: u32,
        height: u32,
        time_sec: f32,
        cursor_norm: Option<(f32, f32)>,
        out_path: &Path,
    ) -> Result<()> {
        let rgba = self.render_to_rgba(gpu, width, height, time_sec, cursor_norm)?;
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| RenderError::Io(format!("create output dir: {e}")))?;
        }
        let img = image::RgbaImage::from_raw(width.max(1), height.max(1), rgba)
            .ok_or_else(|| RenderError::Io("RGBA image buffer dimension mismatch".to_string()))?;
        img.save(out_path)
            .map_err(|e| RenderError::Io(format!("save PNG `{}`: {e}", out_path.display())))
    }
}

/// Manages one monitor's `wgpu::Surface` configured for `Unorm` WE scene rendering.
pub struct SceneMonitorSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

impl SceneMonitorSurface {
    /// Configures `surface` on `gpu` with a non-sRGB `Unorm` swapchain format.
    pub fn new(
        gpu: &GpuContext,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let config = gpu.build_unorm_surface_config(&surface, width, height)?;
        surface.configure(gpu.device(), &config);
        Ok(Self { surface, config })
    }

    /// Returns the active swapchain texture format.
    #[must_use]
    pub const fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Reconfigures the swapchain after a resize or DPI change.
    pub fn resize(&mut self, gpu: &GpuContext, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.config.width == w && self.config.height == h {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(gpu.device(), &self.config);
    }

    /// Reconfigures the swapchain with its current dimensions.
    pub fn reconfigure(&self, gpu: &GpuContext) {
        self.surface.configure(gpu.device(), &self.config);
    }

    /// Presents one scene frame onto this monitor's swapchain.
    pub fn render_scene_frame(
        &self,
        gpu: &GpuContext,
        renderer: &SceneRenderer,
        time_sec: f32,
        cursor_norm: Option<(f32, f32)>,
    ) -> Result<()> {
        let (frame, reconfigure_after_present) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.reconfigure(gpu);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
                    wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
                    wgpu::CurrentSurfaceTexture::Timeout
                    | wgpu::CurrentSurfaceTexture::Occluded => {
                        return Err(RenderError::SurfaceAcquire(SurfaceAcquireFailure::Timeout));
                    }
                    wgpu::CurrentSurfaceTexture::Outdated => {
                        return Err(RenderError::SurfaceAcquire(SurfaceAcquireFailure::Outdated));
                    }
                    wgpu::CurrentSurfaceTexture::Lost => {
                        return Err(RenderError::SurfaceAcquire(SurfaceAcquireFailure::Lost));
                    }
                    wgpu::CurrentSurfaceTexture::Validation => {
                        return Err(RenderError::SurfaceAcquire(
                            SurfaceAcquireFailure::Validation,
                        ));
                    }
                }
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Err(RenderError::SurfaceAcquire(SurfaceAcquireFailure::Timeout));
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(RenderError::SurfaceAcquire(
                    SurfaceAcquireFailure::Validation,
                ));
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        renderer.render_to_view(
            gpu,
            &view,
            self.config.width,
            self.config.height,
            time_sec,
            cursor_norm,
        );
        gpu.queue().present(frame);
        if reconfigure_after_present {
            self.reconfigure(gpu);
        }
        Ok(())
    }
}

#[derive(Default)]
struct LoadStats {
    bc_textures: usize,
    uncompressed_textures: usize,
    we_shaders_compiled: usize,
    fallback_shaders_used: usize,
    effects_loaded: usize,
    effect_passes_compiled: usize,
    particles_loaded: usize,
    puppets_loaded: usize,
    texts_loaded: usize,
    scripts_loaded: usize,
    effects_skipped: Vec<String>,
}

fn ensure_script_engine<'a>(
    e: &'a mut Option<SceneScriptEngine>,
    canvas_size: (u32, u32),
    user_props: &BTreeMap<String, Value>,
) -> Option<&'a mut SceneScriptEngine> {
    if e.is_none() {
        match SceneScriptEngine::new(canvas_size, user_props) {
            Ok(se) => *e = Some(se),
            Err(err) => {
                tracing::warn!("Failed to initialize SceneScriptEngine: {err}");
                return None;
            }
        }
    }
    e.as_mut()
}

#[allow(clippy::too_many_arguments)]
fn compile_layer_scripts(
    engine: &mut Option<SceneScriptEngine>,
    canvas_size: (u32, u32),
    user_props: &BTreeMap<String, Value>,
    obj: &SceneObject,
    origin: [f32; 3],
    scale: [f32; 3],
    angles: [f32; 3],
    color: [f32; 3],
    alpha: f32,
    initial_text: &str,
    puppet_rig: Option<&PuppetRig>,
    stats: &mut LoadStats,
) -> LayerScripts {
    let mut out = LayerScripts::default();
    let layer_info = ScriptLayerInfo {
        name: obj.name.clone(),
        origin,
        scale,
        angles,
        alpha,
        visible: true,
        color,
        text: initial_text.to_string(),
    };

    if let Some((src, sp)) = obj.visible.as_ref().and_then(DynamicValue::script_binding)
        && let Some(se) = ensure_script_engine(engine, canvas_size, user_props)
    {
        match se.compile_property(
            &format!("{}.visible", obj.name),
            src,
            sp,
            user_props,
            &ScriptValue::Bool(true),
            &layer_info,
        ) {
            Ok((handle, init_val)) => {
                let init_b = matches!(init_val, ScriptValue::Bool(true));
                out.visible = Some(ScriptedBool {
                    handle,
                    current: Cell::new(init_b),
                });
                stats.scripts_loaded += 1;
            }
            Err(err) => tracing::warn!("{err}"),
        }
    }

    if let Some((src, sp)) = obj.alpha.as_ref().and_then(DynamicValue::script_binding)
        && let Some(se) = ensure_script_engine(engine, canvas_size, user_props)
    {
        match se.compile_property(
            &format!("{}.alpha", obj.name),
            src,
            sp,
            user_props,
            &ScriptValue::Float(alpha),
            &layer_info,
        ) {
            Ok((handle, init_val)) => {
                let init_f = match init_val {
                    ScriptValue::Float(v) => v,
                    _ => alpha,
                };
                out.alpha = Some(ScriptedF32 {
                    handle,
                    current: Cell::new(init_f),
                });
                stats.scripts_loaded += 1;
            }
            Err(err) => tracing::warn!("{err}"),
        }
    }

    if let Some((src, sp)) = obj.color.as_ref().and_then(DynamicValue::script_binding)
        && let Some(se) = ensure_script_engine(engine, canvas_size, user_props)
    {
        match se.compile_property(
            &format!("{}.color", obj.name),
            src,
            sp,
            user_props,
            &ScriptValue::Vec3(color),
            &layer_info,
        ) {
            Ok((handle, init_val)) => {
                let init_v = match init_val {
                    ScriptValue::Vec3(v) => v,
                    _ => color,
                };
                out.color = Some(ScriptedVec3 {
                    handle,
                    current: Cell::new(init_v),
                });
                stats.scripts_loaded += 1;
            }
            Err(err) => tracing::warn!("{err}"),
        }
    }

    if let Some((src, sp)) = obj.origin.as_ref().and_then(DynamicValue::script_binding)
        && let Some(se) = ensure_script_engine(engine, canvas_size, user_props)
    {
        match se.compile_property(
            &format!("{}.origin", obj.name),
            src,
            sp,
            user_props,
            &ScriptValue::Vec3(origin),
            &layer_info,
        ) {
            Ok((handle, init_val)) => {
                let init_v = match init_val {
                    ScriptValue::Vec3(v) => v,
                    _ => origin,
                };
                out.origin = Some(ScriptedVec3 {
                    handle,
                    current: Cell::new(init_v),
                });
                stats.scripts_loaded += 1;
            }
            Err(err) => tracing::warn!("{err}"),
        }
    }

    if let Some((src, sp)) = obj.scale.as_ref().and_then(DynamicValue::script_binding)
        && let Some(se) = ensure_script_engine(engine, canvas_size, user_props)
    {
        match se.compile_property(
            &format!("{}.scale", obj.name),
            src,
            sp,
            user_props,
            &ScriptValue::Vec3(scale),
            &layer_info,
        ) {
            Ok((handle, init_val)) => {
                let init_v = match init_val {
                    ScriptValue::Vec3(v) => v,
                    _ => scale,
                };
                out.scale = Some(ScriptedVec3 {
                    handle,
                    current: Cell::new(init_v),
                });
                stats.scripts_loaded += 1;
            }
            Err(err) => tracing::warn!("{err}"),
        }
    }

    if let Some((src, sp)) = obj.angles.as_ref().and_then(DynamicValue::script_binding)
        && let Some(se) = ensure_script_engine(engine, canvas_size, user_props)
    {
        match se.compile_property(
            &format!("{}.angles", obj.name),
            src,
            sp,
            user_props,
            &ScriptValue::Vec3(angles),
            &layer_info,
        ) {
            Ok((handle, init_val)) => {
                let init_v = match init_val {
                    ScriptValue::Vec3(v) => v,
                    _ => angles,
                };
                out.angles = Some(ScriptedVec3 {
                    handle,
                    current: Cell::new(init_v),
                });
                stats.scripts_loaded += 1;
            }
            Err(err) => tracing::warn!("{err}"),
        }
    }

    if let Some((src, sp)) = obj.text.as_ref().and_then(DynamicValue::script_binding)
        && let Some(se) = ensure_script_engine(engine, canvas_size, user_props)
    {
        match se.compile_property(
            &format!("{}.text", obj.name),
            src,
            sp,
            user_props,
            &ScriptValue::String(initial_text.to_string()),
            &layer_info,
        ) {
            Ok((handle, init_val)) => {
                let init_s = match init_val {
                    ScriptValue::String(s) => s,
                    _ => initial_text.to_string(),
                };
                out.text = Some(ScriptedString {
                    handle,
                    current: RefCell::new(init_s),
                });
                stats.scripts_loaded += 1;
            }
            Err(err) => tracing::warn!("{err}"),
        }
    }

    if let Some(rig) = puppet_rig {
        for (rig_idx, src_idx) in rig.layer_source_indices().into_iter().enumerate() {
            let Some(anim_obj) = obj.animationlayers.get(src_idx).and_then(Value::as_object) else {
                continue;
            };
            let Some(blend_obj) = anim_obj.get("blend").and_then(Value::as_object) else {
                continue;
            };
            let Some(src) = blend_obj.get("script").and_then(Value::as_str) else {
                continue;
            };
            let sp = blend_obj.get("scriptproperties");
            let base = blend_obj
                .get("value")
                .and_then(Value::as_f64)
                .unwrap_or(1.0) as f32;
            let anim_name = anim_obj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("anim");
            if let Some(se) = ensure_script_engine(engine, canvas_size, user_props) {
                match se.compile_property(
                    &format!("{}.{anim_name}.blend", obj.name),
                    src,
                    sp,
                    user_props,
                    &ScriptValue::Float(base),
                    &layer_info,
                ) {
                    Ok((handle, init_val)) => {
                        let init_f = match init_val {
                            ScriptValue::Float(v) => v,
                            _ => base,
                        };
                        out.puppet_blends.push((
                            rig_idx,
                            ScriptedF32 {
                                handle,
                                current: Cell::new(init_f),
                            },
                        ));
                        stats.scripts_loaded += 1;
                    }
                    Err(err) => tracing::warn!("{err}"),
                }
            }
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn build_layer_effect_passes(
    gpu: &GpuContext,
    assets: &SceneAssetSource,
    layer_name: &str,
    visible_effects: &[&frame_scene::SceneEffect],
    ping_a: &Arc<GpuTexture>,
    ping_b: &Arc<GpuTexture>,
    direct_base_tex: Option<&Arc<GpuTexture>>,
    rt_pool: &mut RenderTargetPool,
    rt_max_dim: u32,
    scene_rt: Option<&Arc<GpuTexture>>,
    layer_rt_size: (u32, u32),
    scene_draw_format: wgpu::TextureFormat,
    layer_blending: Option<&str>,
    is_compose: bool,
    final_to_offscreen: bool,
    user_props: &BTreeMap<String, Value>,
    tex_cache: &mut HashMap<String, Arc<GpuTexture>>,
    fallback_white: &Arc<GpuTexture>,
    max_uncompressed_tex_dim: Option<u32>,
    stats: &mut LoadStats,
) -> (Vec<CompiledPass>, Arc<GpuTexture>, bool) {
    // Parse all effect definitions upfront so we know which effect is truly the final one.
    let mut parsed_effects: Vec<(&frame_scene::SceneEffect, EffectDefinition)> = Vec::new();
    for &eff in visible_effects {
        let Some(text) = assets.read_text(&eff.file) else {
            stats.effects_skipped.push(format!(
                "{layer_name}: `{}` (effect.json not found)",
                eff.file
            ));
            continue;
        };
        match EffectDefinition::parse_str(&text) {
            Ok(def) if !def.passes.is_empty() => parsed_effects.push((eff, def)),
            Ok(_) => stats
                .effects_skipped
                .push(format!("{layer_name}: `{}` (0 passes)", eff.file)),
            Err(err) => stats
                .effects_skipped
                .push(format!("{layer_name}: `{}` (parse error: {err})", eff.file)),
        }
    }

    if parsed_effects.is_empty() {
        return (Vec::new(), Arc::clone(ping_a), false);
    }

    // Determine whether pass 0 can read directly from its source texture without an extra copy pass:
    // - Non-compose layers with an unpadded `direct_base_tex` sample `direct_base_tex` -> `ping_a`
    //   (always hazard-free because `direct_base_tex` is never a render target).
    // - Multi-effect fullscreen compose layers (`parsed_effects.len() >= 2`) sample `scene_rt` -> `ping_a`
    //   in effect 0, then switch `prev_rt` to `ping_a` before the final effect writes back to `scene_rt`!
    let mut all_passes: Vec<CompiledPass> = Vec::new();
    let (mut prev_rt, mut next_rt, used_direct_input) = if let Some(base_tex) = direct_base_tex {
        (Arc::clone(base_tex), Arc::clone(ping_a), true)
    } else if is_compose
        && parsed_effects.len() >= 2
        && let Some(srt) = scene_rt
    {
        (Arc::clone(srt), Arc::clone(ping_a), true)
    } else {
        (Arc::clone(ping_a), Arc::clone(ping_b), false)
    };
    let spare_rt = Arc::clone(ping_b);
    let mut first_direct_swap = used_direct_input;
    let total_effects = parsed_effects.len();

    for (eff_idx, (scene_eff, eff_def)) in parsed_effects.into_iter().enumerate() {
        let is_last_effect = eff_idx + 1 == total_effects;

        // Reuse shared named FBOs from `rt_pool` (`slot = 2 + fbo_idx`, so slots 0/1 remain `ping_a`/`ping_b`).
        let mut fbo_map: HashMap<String, Arc<GpuTexture>> = HashMap::new();
        for (fbo_idx, fbo) in eff_def.fbos.iter().enumerate() {
            if fbo.name.is_empty() {
                continue;
            }
            let div = fbo.scale.unwrap_or(1.0).max(0.25);
            let fw = ((layer_rt_size.0 as f32 / div).round() as u32).clamp(1, rt_max_dim);
            let fh = ((layer_rt_size.1 as f32 / div).round() as u32).clamp(1, rt_max_dim);
            let rt = rt_pool.get_or_alloc(gpu, fw, fh, 2 + fbo_idx);
            fbo_map.insert(fbo.name.clone(), rt);
        }

        let mut effect_compiled_passes: Vec<CompiledPass> = Vec::new();
        let mut effect_failed_reason: Option<String> = None;
        let mut effect_wrote_ping_pong = false;
        let mut pending_copy: Option<(Arc<GpuTexture>, Arc<GpuTexture>)> = None;
        let pass_count = eff_def.passes.len();

        for (pass_idx, pass_spec) in eff_def.passes.iter().enumerate() {
            // Handle `command: "copy"` pass between named FBOs / previous.
            if pass_spec
                .command
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("copy"))
            {
                if let (Some(src_name), Some(dst_name)) =
                    (pass_spec.source.as_deref(), pass_spec.target.as_deref())
                {
                    let src = resolve_rt_ref(src_name, &prev_rt, scene_rt, &fbo_map);
                    let dst = resolve_rt_ref(dst_name, &next_rt, scene_rt, &fbo_map);
                    if let (Some(s), Some(d)) = (src, dst) {
                        pending_copy = Some((s, d));
                    }
                }
                continue;
            }

            let Some(mat_path) = pass_spec.material.as_deref() else {
                continue;
            };
            let Some(mat_text) = assets.read_effect_material_text(&scene_eff.file, mat_path) else {
                effect_failed_reason = Some(format!("missing material `{mat_path}`"));
                break;
            };
            let Ok(mat_def) = MaterialDefinition::parse_str(&mat_text) else {
                effect_failed_reason = Some(format!("invalid material JSON `{mat_path}`"));
                break;
            };
            let Some(mat_pass) = mat_def.passes.into_iter().next() else {
                effect_failed_reason = Some(format!("material `{mat_path}` has no passes"));
                break;
            };
            let Some(shader_name) = mat_pass.shader.as_deref() else {
                effect_failed_reason = Some(format!("material `{mat_path}` has no shader"));
                break;
            };
            let Some((vert_src, frag_src)) = assets.read_shader_pair(shader_name) else {
                effect_failed_reason = Some(format!("missing shader `{shader_name}`"));
                break;
            };

            let scene_override = scene_eff.passes.get(pass_idx);

            // Merge texture string references: material -> effect pass_spec -> scene_eff override.
            let max_tex_slots = mat_pass
                .textures
                .len()
                .max(pass_spec.textures.len())
                .max(scene_override.map_or(0, |o| o.textures.len()))
                .max(
                    pass_spec
                        .bind
                        .iter()
                        .map(|b| b.index + 1)
                        .max()
                        .unwrap_or(0),
                )
                .max(1);
            let mut tex_refs: Vec<Option<String>> = vec![None; max_tex_slots];
            for (i, t) in mat_pass.textures.iter().enumerate() {
                if t.is_some() {
                    tex_refs[i].clone_from(t);
                }
            }
            for (i, t) in pass_spec.textures.iter().enumerate() {
                if t.is_some() {
                    tex_refs[i].clone_from(t);
                }
            }
            if let Some(ov) = scene_override {
                for (i, t) in ov.textures.iter().enumerate() {
                    if t.is_some() {
                        tex_refs[i].clone_from(t);
                    }
                }
            }

            // Inspect shader sampler annotations (`combo`, `default`) before compiling.
            let sampler_annots = extract_sampler_annotations(&vert_src, &frag_src);
            let needed_slots = sampler_annots
                .iter()
                .map(|a| a.slot + 1)
                .max()
                .unwrap_or(0)
                .max(tex_refs.len());
            if tex_refs.len() < needed_slots {
                tex_refs.resize(needed_slots, None);
            }

            // Build merged combos.
            let mut combos: BTreeMap<String, i64> = BTreeMap::new();
            for (k, v) in &mat_pass.combos {
                combos.insert(k.clone(), json_to_combo_i64(v, user_props));
            }
            for (k, v) in &pass_spec.combos {
                combos.insert(k.clone(), json_to_combo_i64(v, user_props));
            }
            if let Some(ov) = scene_override {
                for (k, v) in &ov.combos {
                    combos.insert(k.clone(), json_to_combo_i64(v, user_props));
                }
            }

            // Resolve every texture slot into a concrete `Arc<GpuTexture>` (RT or static `.tex`).
            let mut resolved_textures: Vec<Arc<GpuTexture>> =
                vec![Arc::clone(fallback_white); tex_refs.len()];
            let mut slot_is_bound: Vec<bool> = vec![false; tex_refs.len()];

            // First, bind static texture refs / `_rt_*` refs from `tex_refs`.
            for (slot, opt_ref) in tex_refs.iter().enumerate() {
                if let Some(tref) = opt_ref {
                    if let Some(rt) = resolve_rt_ref(tref, &prev_rt, scene_rt, &fbo_map) {
                        resolved_textures[slot] = rt;
                        slot_is_bound[slot] = true;
                    } else if let Some(gpu_tex) = try_load_or_cache_texture(
                        gpu,
                        assets,
                        tref,
                        tex_cache,
                        max_uncompressed_tex_dim,
                        stats,
                    ) {
                        resolved_textures[slot] = gpu_tex;
                        slot_is_bound[slot] = true;
                    }
                }
            }

            // Next, apply explicit `pass_spec.bind` entries (e.g. `previous` -> slot 0/1, `_rt_*`).
            for b in &pass_spec.bind {
                if b.index >= resolved_textures.len() {
                    resolved_textures.resize(b.index + 1, Arc::clone(fallback_white));
                    slot_is_bound.resize(b.index + 1, false);
                }
                if let Some(rt) = resolve_rt_ref(&b.name, &prev_rt, scene_rt, &fbo_map) {
                    resolved_textures[b.index] = rt;
                    slot_is_bound[b.index] = true;
                }
            }

            // Default slot 0 to `prev_rt` if nothing was bound to slot 0 yet (standard WE single-pass effects).
            if !slot_is_bound.is_empty() && !slot_is_bound[0] {
                resolved_textures[0] = Arc::clone(&prev_rt);
                slot_is_bound[0] = true;
            }

            // Fill remaining unbound slots from inline shader `"default"` texture annotations
            // (e.g. `util/noise`, `util/clouds_256`, `_rt_FullFrameBuffer`) and activate `"combo"` flags.
            for annot in &sampler_annots {
                let slot = annot.slot;
                if slot < slot_is_bound.len()
                    && !slot_is_bound[slot]
                    && let Some(def_tex) = annot.default_texture.as_deref()
                {
                    if let Some(rt) = resolve_rt_ref(def_tex, &prev_rt, scene_rt, &fbo_map) {
                        resolved_textures[slot] = rt;
                        slot_is_bound[slot] = true;
                    } else if let Some(gpu_tex) = try_load_or_cache_texture(
                        gpu,
                        assets,
                        def_tex,
                        tex_cache,
                        max_uncompressed_tex_dim,
                        stats,
                    ) {
                        resolved_textures[slot] = gpu_tex;
                        slot_is_bound[slot] = true;
                    }
                }
                if let Some(combo_key) = &annot.combo_name {
                    let is_bound = slot < slot_is_bound.len() && slot_is_bound[slot];
                    combos
                        .entry(combo_key.clone())
                        .or_insert(i64::from(is_bound));
                }
            }

            // Disable `COPYBG` unless `scene_rt` is available.
            if scene_rt.is_none() {
                combos.insert("COPYBG".to_string(), 0);
            }

            // Merge `constantshadervalues` (resolving DynamicValue objects against `user_props`).
            let mut constants: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in &mat_pass.constantshadervalues {
                constants.insert(k.clone(), resolve_maybe_dynamic(v, user_props));
            }
            for (k, v) in &pass_spec.constantshadervalues {
                constants.insert(k.clone(), resolve_maybe_dynamic(v, user_props));
            }
            if let Some(ov) = scene_override {
                for (k, v) in &ov.constantshadervalues {
                    constants.insert(k.clone(), resolve_maybe_dynamic(v, user_props));
                }
            }

            // Translate the effect shader pair via `naga`.
            let (vs_meta, fs_meta) =
                match translate_we_shader_pair(&vert_src, &frag_src, &combos, |inc| {
                    assets.read_shader_include(inc)
                }) {
                    Ok((vs, fs)) => {
                        let varyings_ok = fs
                            .varying_locations
                            .keys()
                            .all(|k| vs.varying_locations.contains_key(k));
                        if !varyings_ok {
                            effect_failed_reason =
                                Some(format!("unmatched FS varyings in `{shader_name}`"));
                            break;
                        }
                        (vs, fs)
                    }
                    Err(err) => {
                        effect_failed_reason = Some(format!("shader `{shader_name}`: {err}"));
                        break;
                    }
                };

            // Decide output target, format, blend state, and geometry.
            let is_last_pass_of_effect = pass_idx + 1 == pass_count;
            let (pass_target, pass_format, pass_blend) = if let Some(target_name) =
                pass_spec.target.as_deref()
            {
                let Some(fbo_rt) = resolve_rt_ref(target_name, &next_rt, scene_rt, &fbo_map) else {
                    effect_failed_reason = Some(format!("unknown FBO target `{target_name}`"));
                    break;
                };
                (
                    PassTarget::Offscreen(fbo_rt),
                    OFFSCREEN_FORMAT,
                    wgpu::BlendState::REPLACE,
                )
            } else if is_last_effect && is_last_pass_of_effect && !final_to_offscreen {
                let blend = if is_compose {
                    wgpu::BlendState::REPLACE
                } else {
                    blend_state_from_we(layer_blending)
                };
                (PassTarget::SceneOutput, scene_draw_format, blend)
            } else {
                effect_wrote_ping_pong = true;
                (
                    PassTarget::Offscreen(Arc::clone(&next_rt)),
                    OFFSCREEN_FORMAT,
                    wgpu::BlendState::REPLACE,
                )
            };

            let geometry = if pass_spec.target.is_some() || !vert_uses_mvp_in_main(&vert_src) {
                PassGeometry::NdcQuad
            } else {
                PassGeometry::LayerQuad
            };

            let compiled = match build_compiled_pass(
                gpu.device(),
                &format!("eff-{layer_name}-{shader_name}"),
                vs_meta,
                fs_meta,
                resolved_textures,
                constants,
                pass_format,
                pass_blend,
                mat_pass.cullmode.as_deref(),
                geometry,
                pass_target,
                pending_copy.take(),
                fallback_white,
            ) {
                Ok(c) => c,
                Err(err) => {
                    effect_failed_reason = Some(format!("wgpu pipeline `{shader_name}`: {err}"));
                    break;
                }
            };
            effect_compiled_passes.push(compiled);
        }

        if let Some(reason) = effect_failed_reason {
            stats
                .effects_skipped
                .push(format!("{layer_name}: `{}` ({reason})", scene_eff.file));
            continue;
        }

        if !effect_compiled_passes.is_empty() {
            stats.effects_loaded += 1;
            stats.effect_passes_compiled += effect_compiled_passes.len();
            stats.we_shaders_compiled += effect_compiled_passes.len();
            all_passes.append(&mut effect_compiled_passes);
            if effect_wrote_ping_pong {
                if first_direct_swap {
                    prev_rt = Arc::clone(&next_rt);
                    next_rt = Arc::clone(&spare_rt);
                    first_direct_swap = false;
                } else {
                    std::mem::swap(&mut prev_rt, &mut next_rt);
                }
            }
        }
    }

    // Safety guarantee: if a later effect failed after an earlier effect wrote to `prev_rt`
    // (ping-pong), ensure the last pass actually writes to `SceneOutput` (unless caller
    // requested `final_to_offscreen` for a downstream puppet mesh pass)!
    if !final_to_offscreen
        && let Some(last) = all_passes.last()
        && matches!(last.target, PassTarget::Offscreen(_))
    {
        // Append a lightweight passthrough sprite draw from `prev_rt` -> `SceneOutput`.
        if let Ok((vs_meta, fs_meta)) = translate_we_shader_pair(
            FALLBACK_SPRITE_VERT_WE,
            FALLBACK_SPRITE_FRAG_WE,
            &BTreeMap::new(),
            |_| None,
        ) {
            let blend = if is_compose {
                wgpu::BlendState::REPLACE
            } else {
                blend_state_from_we(layer_blending)
            };
            if let Ok(passthrough) = build_compiled_pass(
                gpu.device(),
                &format!("eff-final-{layer_name}"),
                vs_meta,
                fs_meta,
                vec![Arc::clone(&prev_rt)],
                BTreeMap::new(),
                scene_draw_format,
                blend,
                None,
                PassGeometry::LayerQuad,
                PassTarget::SceneOutput,
                None,
                fallback_white,
            ) {
                all_passes.push(passthrough);
            }
        }
    }

    (all_passes, prev_rt, used_direct_input)
}

#[allow(clippy::too_many_arguments)]
fn compile_material_pass(
    gpu: &GpuContext,
    assets: &SceneAssetSource,
    label: &str,
    mat_pass: &MaterialPass,
    layer_textures: Vec<Arc<GpuTexture>>,
    user_props: &BTreeMap<String, Value>,
    target_format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    pass_target: PassTarget,
    geometry_override: Option<PassGeometry>,
    _tex_cache: &mut HashMap<String, Arc<GpuTexture>>,
    fallback_white: &Arc<GpuTexture>,
    stats: &mut LoadStats,
) -> Result<CompiledPass> {
    let (vs_meta, fs_meta, used_we_shader, uses_mvp) =
        compile_pass_shader_pair(mat_pass, assets, user_props)?;
    if used_we_shader {
        stats.we_shaders_compiled += 1;
    } else {
        stats.fallback_shaders_used += 1;
    }

    let mut constants = BTreeMap::new();
    for (k, v) in &mat_pass.constantshadervalues {
        constants.insert(k.clone(), resolve_maybe_dynamic(v, user_props));
    }

    let geometry = geometry_override.unwrap_or(if uses_mvp {
        PassGeometry::LayerQuad
    } else {
        PassGeometry::NdcQuad
    });

    build_compiled_pass(
        gpu.device(),
        label,
        vs_meta,
        fs_meta,
        layer_textures,
        constants,
        target_format,
        blend,
        mat_pass.cullmode.as_deref(),
        geometry,
        pass_target,
        None,
        fallback_white,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_compiled_pass(
    device: &wgpu::Device,
    label: &str,
    vs_meta: TranslatedShader,
    fs_meta: TranslatedShader,
    textures: Vec<Arc<GpuTexture>>,
    constants: BTreeMap<String, Value>,
    target_format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    cullmode: Option<&str>,
    geometry: PassGeometry,
    target: PassTarget,
    pre_copy: Option<(Arc<GpuTexture>, Arc<GpuTexture>)>,
    fallback_white: &Arc<GpuTexture>,
) -> Result<CompiledPass> {
    let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let (vs_layout, vs_ubo, vs_bind_group) = create_stage_bindings(
        device,
        &vs_meta,
        wgpu::ShaderStages::VERTEX,
        &textures,
        fallback_white,
    );
    let (fs_layout, fs_ubo, fs_bind_group) = create_stage_bindings(
        device,
        &fs_meta,
        wgpu::ShaderStages::FRAGMENT,
        &textures,
        fallback_white,
    );

    let vs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(&format!("vs-{label}")),
        source: wgpu::ShaderSource::Wgsl(vs_meta.wgsl.clone().into()),
    });
    let fs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(&format!("fs-{label}")),
        source: wgpu::ShaderSource::Wgsl(fs_meta.wgsl.clone().into()),
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(&format!("pl-{label}")),
        bind_group_layouts: &[Some(&vs_layout), Some(&fs_layout)],
        immediate_size: 0,
    });

    let cull_mode = match cullmode {
        Some("normal") => Some(wgpu::Face::Back),
        _ => None,
    };

    let vert_attrs = SceneVertex::build_attributes(&vs_meta.attribute_locations);
    let vert_layout = wgpu::VertexBufferLayout {
        array_stride: size_of::<SceneVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &vert_attrs,
    };

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(&format!("rp-{label}")),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &vs_module,
            entry_point: Some("main"),
            buffers: &[Some(vert_layout)],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &fs_module,
            entry_point: Some("main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    if let Some(err) = pollster::block_on(error_scope.pop()) {
        return Err(RenderError::ShaderCompile(err.to_string()));
    }

    Ok(CompiledPass {
        pipeline,
        vs_uniforms: CompactStageUniforms {
            uniforms: vs_meta.uniforms,
            buffer_size: vs_meta.uniform_buffer_size,
        },
        fs_uniforms: CompactStageUniforms {
            uniforms: fs_meta.uniforms,
            buffer_size: fs_meta.uniform_buffer_size,
        },
        vs_ubo,
        fs_ubo,
        vs_bind_group,
        fs_bind_group,
        textures,
        constants,
        geometry,
        target,
        pre_copy,
    })
}

fn create_scene_blit_pass(
    device: &wgpu::Device,
    scene_rt: &GpuTexture,
    target_format: wgpu::TextureFormat,
) -> SceneBlitPass {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("scene-blit-shader"),
        source: wgpu::ShaderSource::Wgsl(SCENE_BLIT_WGSL.into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scene-blit-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene-blit-bg"),
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&scene_rt.view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&scene_rt.sampler),
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("scene-blit-pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("scene-blit-rp"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    SceneBlitPass {
        pipeline,
        bind_group,
    }
}

fn resolve_rt_ref(
    name: &str,
    prev_or_next_rt: &Arc<GpuTexture>,
    scene_rt: Option<&Arc<GpuTexture>>,
    fbo_map: &HashMap<String, Arc<GpuTexture>>,
) -> Option<Arc<GpuTexture>> {
    if name.eq_ignore_ascii_case("previous") || name.starts_with("_rt_imageLayerComposite") {
        return Some(Arc::clone(prev_or_next_rt));
    }
    if name == "_rt_FullFrameBuffer" || name == "_rt_MipMappedFrameBuffer" {
        return scene_rt
            .map(Arc::clone)
            .or_else(|| Some(Arc::clone(prev_or_next_rt)));
    }
    fbo_map.get(name).map(Arc::clone)
}

fn try_load_or_cache_texture(
    gpu: &GpuContext,
    assets: &SceneAssetSource,
    tex_ref: &str,
    tex_cache: &mut HashMap<String, Arc<GpuTexture>>,
    max_uncompressed_dim: Option<u32>,
    stats: &mut LoadStats,
) -> Option<Arc<GpuTexture>> {
    if let Some(cached) = tex_cache.get(tex_ref) {
        return Some(Arc::clone(cached));
    }
    let (resolved_path, bytes) = assets.read_texture_bytes(tex_ref)?;
    match TexFile::from_bytes(&bytes)
        .map_err(|e| RenderError::TextureUpload(e.to_string()))
        .and_then(|tf| {
            GpuTexture::from_tex_file_capped(gpu, &tf, &resolved_path, max_uncompressed_dim)
        }) {
        Ok(gpu_tex) => {
            if gpu_tex.is_bc_compressed {
                stats.bc_textures += 1;
            } else {
                stats.uncompressed_textures += 1;
            }
            let arc = Arc::new(gpu_tex);
            tex_cache.insert(tex_ref.to_string(), Arc::clone(&arc));
            Some(arc)
        }
        Err(err) => {
            tracing::warn!(texture = %tex_ref, error = %err, "failed to upload texture");
            None
        }
    }
}

fn load_or_cache_texture(
    gpu: &GpuContext,
    assets: &SceneAssetSource,
    tex_ref: &str,
    tex_cache: &mut HashMap<String, Arc<GpuTexture>>,
    fallback_white: &Arc<GpuTexture>,
    max_uncompressed_dim: Option<u32>,
    stats: &mut LoadStats,
) -> Arc<GpuTexture> {
    try_load_or_cache_texture(gpu, assets, tex_ref, tex_cache, max_uncompressed_dim, stats)
        .unwrap_or_else(|| Arc::clone(fallback_white))
}

/// Checks whether a WE vertex shader's `main()` body actually transforms vertices by
/// `g_ModelViewProjectionMatrix` / `M_MVP` (vs writing `gl_Position = vec4(a_Position, 1.0)`
/// directly in clip space).
fn vert_uses_mvp_in_main(vert_src: &str) -> bool {
    let Some(main_idx) = vert_src.find("void main") else {
        return true;
    };
    let body = &vert_src[main_idx..];
    body.contains("g_ModelViewProjectionMatrix") || body.contains("M_MVP")
}

fn is_compose_object(obj: &SceneObject) -> bool {
    obj.image.as_deref().is_some_and(|p| {
        let low = p.to_ascii_lowercase();
        low.contains("composelayer")
            || low.contains("fullscreenlayer")
            || low.contains("projectlayer")
    })
}

/// Returns `true` for composition layers that cover the full framebuffer (`fullscreenlayer`,
/// `projectlayer`, or a `composelayer` matching scene ortho dimensions), and `false` for
/// small local `composelayer` widgets (e.g. a `240×75` audio bar) that do not need a full-screen RT.
fn is_fullscreen_compose_object(obj: &SceneObject, ortho_w: u32, ortho_h: u32) -> bool {
    if !is_compose_object(obj) {
        return false;
    }
    if obj.fullscreen == Some(true) {
        return true;
    }
    let low = obj.image.as_deref().unwrap_or("").to_ascii_lowercase();
    if low.contains("fullscreenlayer") || low.contains("projectlayer") {
        return true;
    }
    if let Some([w, h]) = obj.size.as_deref().and_then(parse_vec2_str) {
        return w >= ortho_w as f32 * 0.9 && h >= ortho_h as f32 * 0.9;
    }
    true
}

fn cap_rt_dimensions_to(w: u32, h: u32, max_dim: u32) -> (u32, u32) {
    let w = w.max(1);
    let h = h.max(1);
    let cap = max_dim.clamp(64, MAX_RT_DIM);
    let max_side = w.max(h);
    if max_side <= cap {
        return (w, h);
    }
    let scale = cap as f32 / max_side as f32;
    (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    )
}

struct UniformEvalContext<'a> {
    mvp: Mat4,
    effect_mvp: Mat4,
    model: Mat4,
    vp: Mat4,
    color: [f32; 3],
    brightness: f32,
    alpha: f32,
    time_sec: f32,
    viewport: [f32; 2],
    pointer: [f32; 2],
    textures: &'a [Arc<GpuTexture>],
    constants: &'a BTreeMap<String, Value>,
    bones_std140: Option<&'a [u8]>,
    audio: &'a AudioSpectrumSnapshot,
}

fn pack_uniform_buffer_into(
    uniforms: &[ReflectedUniform],
    total_size: u32,
    ctx: &UniformEvalContext<'_>,
    buf: &mut Vec<u8>,
) {
    let buf_len = (total_size as usize).max(16);
    buf.clear();
    buf.resize(buf_len, 0);

    for u in uniforms {
        let off = u.offset as usize;
        if off >= buf.len() {
            continue;
        }
        match u.name.as_str() {
            "g_ModelViewProjectionMatrix" => write_bytes(buf, off, ctx.mvp.as_bytes()),
            "g_EffectModelViewProjectionMatrix" => write_bytes(buf, off, ctx.effect_mvp.as_bytes()),
            "g_ModelMatrix" | "g_AltModelMatrix" => write_bytes(buf, off, ctx.model.as_bytes()),
            "g_ViewProjectionMatrix" | "g_AltViewProjectionMatrix" => {
                write_bytes(buf, off, ctx.vp.as_bytes())
            }
            "g_Bones" => {
                if let Some(bones) = ctx.bones_std140 {
                    let len = bones.len().min(u.size as usize);
                    write_bytes(buf, off, &bones[..len]);
                }
            }
            "g_BonesAlpha" => {
                // Default all bone skinning alpha entries to 1.0 (std140 float[] stride = 16 bytes).
                let count = (u.size as usize) / 16;
                for i in 0..count {
                    write_f32s(buf, off + i * 16, &[1.0]);
                }
            }
            "g_AudioSpectrum16Left" => {
                let (l, _) = ctx.audio.downsample_16();
                write_std140_float_array(buf, off, u.size as usize, &l);
            }
            "g_AudioSpectrum16Right" => {
                let (_, r) = ctx.audio.downsample_16();
                write_std140_float_array(buf, off, u.size as usize, &r);
            }
            "g_AudioSpectrum32Left" => {
                let (l, _) = ctx.audio.downsample_32();
                write_std140_float_array(buf, off, u.size as usize, &l);
            }
            "g_AudioSpectrum32Right" => {
                let (_, r) = ctx.audio.downsample_32();
                write_std140_float_array(buf, off, u.size as usize, &r);
            }
            "g_AudioSpectrum64Left" => {
                write_std140_float_array(buf, off, u.size as usize, &ctx.audio.left_64);
            }
            "g_AudioSpectrum64Right" => {
                write_std140_float_array(buf, off, u.size as usize, &ctx.audio.right_64);
            }
            "g_Texture0Rotation" => write_f32s(buf, off, &[1.0, 0.0, 0.0, 1.0]),
            "g_Texture0Translation" => write_f32s(buf, off, &[0.0, 0.0]),
            "g_Color4" => write_f32s(
                buf,
                off,
                &[
                    ctx.color[0] * ctx.brightness,
                    ctx.color[1] * ctx.brightness,
                    ctx.color[2] * ctx.brightness,
                    ctx.alpha,
                ],
            ),
            "g_Brightness" => write_f32s(buf, off, &[ctx.brightness]),
            "g_UserAlpha" => write_f32s(buf, off, &[ctx.alpha]),
            "g_Time" => write_f32s(buf, off, &[ctx.time_sec]),
            "g_Daytime" => write_f32s(buf, off, &[0.5]),
            "g_Frametime" => write_f32s(buf, off, &[1.0 / 60.0]),
            "g_Screen" => write_f32s(
                buf,
                off,
                &[
                    ctx.viewport[0],
                    ctx.viewport[1],
                    ctx.viewport[0] / ctx.viewport[1].max(1.0),
                ],
            ),
            "g_TexelSize" => write_f32s(
                buf,
                off,
                &[
                    1.0 / ctx.viewport[0].max(1.0),
                    1.0 / ctx.viewport[1].max(1.0),
                ],
            ),
            "g_PointerPosition" | "g_PointerPositionLast" => write_f32s(buf, off, &ctx.pointer),
            name if name.starts_with("g_Texture") && name.ends_with("Resolution") => {
                let slot = name
                    .trim_start_matches("g_Texture")
                    .trim_end_matches("Resolution")
                    .parse::<usize>()
                    .unwrap_or(0);
                if let Some(tex) = ctx.textures.get(slot) {
                    write_f32s(buf, off, &tex.we_resolution_vec4());
                } else {
                    write_f32s(buf, off, &[1.0, 1.0, 1.0, 1.0]);
                }
            }
            name if name.starts_with("g_Texture") && name.ends_with("Texel") => {
                let slot = name
                    .trim_start_matches("g_Texture")
                    .trim_end_matches("Texel")
                    .parse::<usize>()
                    .unwrap_or(0);
                if let Some(tex) = ctx.textures.get(slot) {
                    write_f32s(buf, off, &tex.we_texel_vec4());
                } else {
                    write_f32s(buf, off, &[1.0, 1.0, 1.0, 1.0]);
                }
            }
            other => {
                // Priority:
                // 1. `constantshadervalues` by inline `"material"` key (e.g. `"raylength"` -> `g_Length`)
                // 2. `constantshadervalues` by exact uniform name or stripped `u_`/`g_` suffix
                // 3. Inline shader `// {"default": ...}` metadata value!
                let val = u
                    .material_key
                    .as_deref()
                    .and_then(|mk| ctx.constants.get(mk))
                    .or_else(|| ctx.constants.get(other))
                    .or_else(|| {
                        other
                            .strip_prefix("u_")
                            .or_else(|| other.strip_prefix("g_"))
                            .and_then(|s| ctx.constants.get(s))
                    })
                    .or_else(|| {
                        other
                            .strip_prefix("u_")
                            .or_else(|| other.strip_prefix("g_"))
                            .map(str::to_ascii_lowercase)
                            .and_then(|low| ctx.constants.get(&low))
                    })
                    .or(u.default_value.as_ref());
                if let Some(v) = val {
                    write_json_uniform(buf, off, &u.glsl_type, v);
                }
            }
        }
    }
}

fn write_bytes(dst: &mut [u8], offset: usize, src: &[u8]) {
    let end = (offset + src.len()).min(dst.len());
    if end > offset {
        dst[offset..end].copy_from_slice(&src[..end - offset]);
    }
}

fn write_f32s(dst: &mut [u8], offset: usize, vals: &[f32]) {
    for (i, v) in vals.iter().enumerate() {
        write_bytes(dst, offset + i * 4, &v.to_le_bytes());
    }
}

/// Writes a GLSL `std140` `float[N]` array where each scalar element has a 16-byte stride.
fn write_std140_float_array(dst: &mut [u8], offset: usize, max_bytes: usize, vals: &[f32]) {
    let slots = (max_bytes / 16).min(vals.len());
    for (i, &v) in vals.iter().take(slots).enumerate() {
        write_bytes(dst, offset + i * 16, &v.to_le_bytes());
    }
}

fn write_json_uniform(dst: &mut [u8], offset: usize, glsl_type: &str, val: &Value) {
    match val {
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                let f32_v = f as f32;
                let count = match glsl_type {
                    "vec2" => 2,
                    "vec3" => 3,
                    "vec4" => 4,
                    _ => 1,
                };
                write_f32s(dst, offset, &vec![f32_v; count]);
            }
        }
        Value::Bool(b) => {
            write_f32s(dst, offset, &[if *b { 1.0 } else { 0.0 }]);
        }
        Value::String(s) => {
            let nums: Vec<f32> = s
                .split_whitespace()
                .filter_map(|p| p.parse::<f32>().ok())
                .collect();
            if !nums.is_empty() {
                let cap = match glsl_type {
                    "float" => 1,
                    "vec2" => 2,
                    "vec3" => 3,
                    "vec4" => 4,
                    _ => nums.len(),
                };
                write_f32s(dst, offset, &nums[..nums.len().min(cap)]);
            }
        }
        _ => {}
    }
}

fn create_stage_bindings(
    device: &wgpu::Device,
    shader: &TranslatedShader,
    visibility: wgpu::ShaderStages,
    layer_textures: &[Arc<GpuTexture>],
    fallback_white: &Arc<GpuTexture>,
) -> (wgpu::BindGroupLayout, Option<wgpu::Buffer>, wgpu::BindGroup) {
    let mut layout_entries = Vec::new();
    let ubo = if !shader.uniforms.is_empty() {
        layout_entries.push(wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let size = u64::from(shader.uniform_buffer_size.max(16));
        Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("we-stage-ubo"),
            size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }))
    } else {
        None
    };

    for s in &shader.samplers {
        layout_entries.push(wgpu::BindGroupLayoutEntry {
            binding: s.texture_binding,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: if s.is_cube {
                    wgpu::TextureViewDimension::Cube
                } else {
                    wgpu::TextureViewDimension::D2
                },
                multisampled: false,
            },
            count: None,
        });
        layout_entries.push(wgpu::BindGroupLayoutEntry {
            binding: s.sampler_binding,
            visibility,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("we-stage-bgl"),
        entries: &layout_entries,
    });

    let mut bg_entries: Vec<wgpu::BindGroupEntry<'_>> = Vec::new();
    if let Some(buf) = &ubo {
        bg_entries.push(wgpu::BindGroupEntry {
            binding: 0,
            resource: buf.as_entire_binding(),
        });
    }
    for s in &shader.samplers {
        let slot = s
            .name
            .strip_prefix("g_Texture")
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        let tex = layer_textures.get(slot).unwrap_or(fallback_white);
        bg_entries.push(wgpu::BindGroupEntry {
            binding: s.texture_binding,
            resource: wgpu::BindingResource::TextureView(&tex.view),
        });
        bg_entries.push(wgpu::BindGroupEntry {
            binding: s.sampler_binding,
            resource: wgpu::BindingResource::Sampler(&tex.sampler),
        });
    }

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("we-stage-bg"),
        layout: &layout,
        entries: &bg_entries,
    });

    (layout, ubo, bind_group)
}

fn compile_pass_shader_pair(
    pass: &MaterialPass,
    assets: &SceneAssetSource,
    user_props: &BTreeMap<String, Value>,
) -> Result<(TranslatedShader, TranslatedShader, bool, bool)> {
    let mut combos: BTreeMap<String, i64> = BTreeMap::new();
    for (k, v) in &pass.combos {
        combos.insert(k.clone(), json_to_combo_i64(v, user_props));
    }
    // Base layer pass keeps unlit defaults until Stage S6 lighting.
    combos.entry("LIGHTING".to_string()).or_insert(0);
    combos.entry("REFLECTION".to_string()).or_insert(0);
    combos.insert("BLENDMODE".to_string(), 0);

    if let Some(shader_name) = pass.shader.as_deref()
        && let Some((vert_src, frag_src)) = assets.read_shader_pair(shader_name)
    {
        match translate_we_shader_pair(&vert_src, &frag_src, &combos, |inc| {
            assets.read_shader_include(inc)
        }) {
            Ok((vs, fs)) => {
                let all_fs_varyings_provided = fs
                    .varying_locations
                    .keys()
                    .all(|k| vs.varying_locations.contains_key(k));
                if all_fs_varyings_provided {
                    return Ok((vs, fs, true, vert_uses_mvp_in_main(&vert_src)));
                }
                tracing::warn!(
                    shader = %shader_name,
                    "WE shader pair has unmatched FS varying inputs; falling back to built-in sprite shader"
                );
            }
            Err(err) => {
                tracing::warn!(
                    shader = %shader_name,
                    error = %err,
                    "WE shader translation failed; falling back to built-in sprite shader"
                );
            }
        }
    }

    let (vs, fs) = translate_we_shader_pair(
        FALLBACK_SPRITE_VERT_WE,
        FALLBACK_SPRITE_FRAG_WE,
        &combos,
        |_| None,
    )
    .map_err(|e| RenderError::ShaderCompile(format!("fallback sprite shader failed: {e}")))?;
    Ok((vs, fs, false, true))
}

fn load_object_model_and_pass(
    obj: &SceneObject,
    assets: &SceneAssetSource,
) -> (Option<ModelDefinition>, MaterialPass) {
    let model = obj
        .image
        .as_deref()
        .and_then(|p| assets.read_text(p))
        .and_then(|txt| ModelDefinition::parse_str(&txt).ok());
    let pass = model
        .as_ref()
        .and_then(|m| m.material.as_deref())
        .and_then(|p| assets.read_text(p))
        .and_then(|txt| MaterialDefinition::parse_str(&txt).ok())
        .and_then(|mat| mat.passes.into_iter().next())
        .unwrap_or_default();
    (model, pass)
}

fn resolve_layer_size(
    obj: &SceneObject,
    model: Option<&ModelDefinition>,
    primary_tex: &GpuTexture,
    ortho_w: u32,
    ortho_h: u32,
) -> [f32; 2] {
    if obj.fullscreen == Some(true) {
        return [ortho_w as f32, ortho_h as f32];
    }
    if let Some(sz) = obj.size.as_deref().and_then(parse_vec2_str)
        && sz[0] > 0.0
        && sz[1] > 0.0
    {
        return sz;
    }
    if let Some(m) = model
        && let (Some(w), Some(h)) = (m.width, m.height)
        && w > 0.0
        && h > 0.0
    {
        return [w as f32, h as f32];
    }
    [
        primary_tex.image_size.0 as f32,
        primary_tex.image_size.1 as f32,
    ]
}

fn aligned_bounds(w: f32, h: f32, alignment: Option<&str>) -> (f32, f32, f32, f32) {
    let align = alignment.unwrap_or("center").to_ascii_lowercase();
    let (x0, x1) = if align.contains("left") {
        (0.0, w)
    } else if align.contains("right") {
        (-w, 0.0)
    } else {
        (-w * 0.5, w * 0.5)
    };
    let (y0, y1) = if align.contains("bottom") {
        (0.0, h)
    } else if align.contains("top") {
        (-h, 0.0)
    } else {
        (-h * 0.5, h * 0.5)
    };
    (x0, x1, y0, y1)
}

fn build_quad_from_bounds(
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    uv_scale: [f32; 2],
) -> [SceneVertex; 6] {
    let u1 = uv_scale[0];
    let v1 = uv_scale[1];
    let normal = [0.0, 0.0, 1.0];
    let color = [1.0, 1.0, 1.0, 1.0];
    let blend_indices = [0u32; 4];
    let blend_weights = [1.0, 0.0, 0.0, 0.0];
    let tl = SceneVertex {
        pos: [x0, y1, 0.0],
        uv: [0.0, 0.0],
        normal,
        color,
        blend_indices,
        blend_weights,
    };
    let tr = SceneVertex {
        pos: [x1, y1, 0.0],
        uv: [u1, 0.0],
        normal,
        color,
        blend_indices,
        blend_weights,
    };
    let br = SceneVertex {
        pos: [x1, y0, 0.0],
        uv: [u1, v1],
        normal,
        color,
        blend_indices,
        blend_weights,
    };
    let bl = SceneVertex {
        pos: [x0, y0, 0.0],
        uv: [0.0, v1],
        normal,
        color,
        blend_indices,
        blend_weights,
    };
    [tl, bl, br, tl, br, tr]
}

fn build_ndc_quad() -> [SceneVertex; 6] {
    build_quad_from_bounds(-1.0, 1.0, -1.0, 1.0, [1.0, 1.0])
}

fn blend_state_from_we(blending: Option<&str>) -> wgpu::BlendState {
    match blending
        .unwrap_or("translucent")
        .to_ascii_lowercase()
        .as_str()
    {
        "additive" => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
        "multiply" => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        },
        "screen" => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrc,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        },
        _ => wgpu::BlendState::ALPHA_BLENDING,
    }
}

fn compute_parent_transform(
    mut parent_id: Option<u64>,
    obj_by_id: &HashMap<u64, &SceneObject>,
    user_props: &BTreeMap<String, Value>,
) -> Mat4 {
    let mut chain = Vec::new();
    let mut depth = 0usize;
    while let Some(pid) = parent_id {
        if depth >= 16 {
            break;
        }
        let Some(&p) = obj_by_id.get(&pid) else {
            break;
        };
        let o = p
            .origin
            .as_ref()
            .and_then(|d| dynamic_to_vec3(d, user_props))
            .unwrap_or([0.0; 3]);
        let s = p
            .scale
            .as_ref()
            .and_then(|d| dynamic_to_vec3(d, user_props))
            .unwrap_or([1.0; 3]);
        let a = p
            .angles
            .as_ref()
            .and_then(|d| dynamic_to_vec3(d, user_props))
            .unwrap_or([0.0; 3]);
        let m = Mat4::mul(
            Mat4::translate(o[0], o[1], o[2]),
            Mat4::mul(
                Mat4::rotate_euler_xyz(a[0], a[1], a[2]),
                Mat4::scale(s[0], s[1], s[2]),
            ),
        );
        chain.push(m);
        parent_id = p.parent;
        depth += 1;
    }
    let mut acc = Mat4::identity();
    for m in chain.into_iter().rev() {
        acc = Mat4::mul(acc, m);
    }
    acc
}

fn resolve_maybe_dynamic(val: &Value, user_props: &BTreeMap<String, Value>) -> Value {
    if val.is_object()
        && let Ok(dv) = serde_json::from_value::<DynamicValue>(val.clone())
        && let Some(resolved) = dv.resolve_value(user_props)
    {
        return resolved;
    }
    val.clone()
}

fn json_to_combo_i64(val: &Value, user_props: &BTreeMap<String, Value>) -> i64 {
    let resolved = resolve_maybe_dynamic(val, user_props);
    match resolved {
        Value::Number(n) => n.as_i64().unwrap_or(0),
        Value::Bool(b) => i64::from(b),
        Value::String(s) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn dynamic_to_bool(dv: &DynamicValue, user_props: &BTreeMap<String, Value>) -> Option<bool> {
    match dv.resolve_value(user_props)? {
        Value::Bool(b) => Some(b),
        Value::Number(n) => Some(n.as_f64().unwrap_or(0.0) != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn dynamic_to_f32(dv: &DynamicValue, user_props: &BTreeMap<String, Value>) -> Option<f32> {
    match dv.resolve_value(user_props)? {
        Value::Number(n) => n.as_f64().map(|f| f as f32),
        Value::String(s) => s.trim().parse::<f32>().ok(),
        Value::Bool(b) => Some(if b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn dynamic_to_vec3(dv: &DynamicValue, user_props: &BTreeMap<String, Value>) -> Option<[f32; 3]> {
    match dv.resolve_value(user_props)? {
        Value::String(s) => parse_vec3_str(&s),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::compare_rgba_images;
    use crate::context::GpuContextConfig;
    use frame_pkg::{PkgArchive, build_synthetic_pkg, build_synthetic_tex_v3};

    #[test]
    fn headless_scene_renderer_composites_layered_pkg_scene_accurately() {
        let cfg = GpuContextConfig::default();
        let instance = GpuContext::create_instance(cfg);
        let gpu = GpuContext::new(instance, None, cfg).expect("headless GPU context");

        // Solid green 4x4 RGBA8 background texture + solid red 4x4 texture with alpha=0.5 overlay.
        let green_tex =
            build_synthetic_tex_v3(0, 0, 4, 4, 4, 4, -1, false, &[0, 200, 0, 255].repeat(16));
        let red_tex =
            build_synthetic_tex_v3(0, 0, 4, 4, 4, 4, -1, false, &[200, 0, 0, 255].repeat(16));

        let scene_json = br#"{
            "general": {
                "orthogonalprojection": { "width": 64, "height": 64 },
                "clearcolor": "0 0 0"
            },
            "objects": [
                {
                    "id": 1,
                    "name": "BG",
                    "image": "models/bg.json",
                    "origin": "32 32 0",
                    "size": "64 64",
                    "scale": "1 1 1",
                    "alpha": 1.0
                },
                {
                    "id": 2,
                    "name": "FG",
                    "image": "models/fg.json",
                    "origin": "32 32 0",
                    "size": "32 32",
                    "scale": "1 1 1",
                    "alpha": 0.5
                }
            ]
        }"#;
        let bg_model = br#"{"material":"materials/bg.json"}"#;
        let fg_model = br#"{"material":"materials/fg.json"}"#;
        let bg_mat = br#"{"passes":[{"shader":"fallback_test","textures":["bg"]}]}"#;
        let fg_mat =
            br#"{"passes":[{"shader":"fallback_test","blending":"translucent","textures":["fg"]}]}"#;

        let pkg_bytes = build_synthetic_pkg(
            "PKGV0002",
            &[
                ("scene.json", scene_json),
                ("models/bg.json", bg_model),
                ("models/fg.json", fg_model),
                ("materials/bg.json", bg_mat),
                ("materials/fg.json", fg_mat),
                ("materials/bg.tex", &green_tex),
                ("materials/fg.tex", &red_tex),
            ],
        );
        let pkg = PkgArchive::from_bytes(pkg_bytes).unwrap();
        let assets = SceneAssetSource::from_parts(Some(pkg), None, None);

        let renderer = SceneRenderer::load(&gpu, &assets, wgpu::TextureFormat::Rgba8Unorm)
            .expect("load synthetic scene");
        assert_eq!(renderer.report().rendered_layers, 2);

        let rgba = renderer
            .render_to_rgba(&gpu, 64, 64, 0.0, None)
            .expect("render offscreen RGBA");
        assert_eq!(rgba.len(), 64 * 64 * 4);

        let corner_idx = (2 * 64 + 2) * 4;
        assert!(rgba[corner_idx] < 5);
        assert!((rgba[corner_idx + 1] as i32 - 200).abs() <= 2);
        assert!(rgba[corner_idx + 2] < 5);

        let center_idx = (32 * 64 + 32) * 4;
        assert!((rgba[center_idx] as i32 - 100).abs() <= 3);
        assert!((rgba[center_idx + 1] as i32 - 100).abs() <= 3);
        assert!(rgba[center_idx + 2] < 5);
    }

    #[test]
    fn multi_pass_effect_graph_animates_over_time_with_fbo_ping_pong() {
        let cfg = GpuContextConfig::default();
        let instance = GpuContext::create_instance(cfg);
        let gpu = GpuContext::new(instance, None, cfg).expect("headless GPU context");

        let gray_tex = build_synthetic_tex_v3(
            0,
            0,
            4,
            4,
            4,
            4,
            -1,
            false,
            &[100, 100, 100, 255].repeat(16),
        );

        let scene_json = br#"{
            "general": {
                "orthogonalprojection": { "width": 64, "height": 64 },
                "clearcolor": "0 0 0"
            },
            "objects": [{
                "id": 1,
                "name": "AnimatedLayer",
                "image": "models/bg.json",
                "origin": "32 32 0",
                "size": "64 64",
                "effects": [{
                    "file": "effects/pulse_test/effect.json",
                    "visible": true,
                    "passes": [{ "constantshadervalues": { "boost": 0.5 } }, {}]
                }]
            }]
        }"#;
        let effect_json = br#"{
            "passes": [
                {
                    "material": "materials/effects/p0.json",
                    "target": "_rt_Half",
                    "bind": [{ "name": "previous", "index": 0 }]
                },
                {
                    "material": "materials/effects/p1.json",
                    "bind": [
                        { "name": "_rt_Half", "index": 0 },
                        { "name": "previous", "index": 1 }
                    ]
                }
            ],
            "fbos": [{ "name": "_rt_Half", "scale": 2 }]
        }"#;
        let p0_mat = br#"{"passes":[{"shader":"effects/p0"}]}"#;
        let p1_mat = br#"{"passes":[{"shader":"effects/p1"}]}"#;
        let p0_vert = br#"
attribute vec3 a_Position;
attribute vec2 a_TexCoord;
varying vec2 v_TexCoord;
void main() {
    gl_Position = vec4(a_Position, 1.0);
    v_TexCoord = a_TexCoord;
}
"#;
        let p0_frag = br#"
uniform sampler2D g_Texture0;
uniform float g_Time;
uniform float g_Boost; // {"material":"boost","default":0.2}
varying vec2 v_TexCoord;
void main() {
    vec4 c = texSample2D(g_Texture0, v_TexCoord);
    c.r = saturate(c.r + g_Boost * abs(sin(g_Time)));
    gl_FragColor = c;
}
"#;
        let p1_vert = br#"
uniform mat4 g_ModelViewProjectionMatrix;
attribute vec3 a_Position;
attribute vec2 a_TexCoord;
varying vec2 v_TexCoord;
void main() {
    gl_Position = mul(vec4(a_Position, 1.0), g_ModelViewProjectionMatrix);
    v_TexCoord = a_TexCoord;
}
"#;
        let p1_frag = br#"
uniform sampler2D g_Texture0;
uniform sampler2D g_Texture1;
varying vec2 v_TexCoord;
void main() {
    vec4 fx = texSample2D(g_Texture0, v_TexCoord);
    vec4 orig = texSample2D(g_Texture1, v_TexCoord);
    gl_FragColor = mix(orig, fx, 1.0);
}
"#;

        let pkg_bytes = build_synthetic_pkg(
            "PKGV0002",
            &[
                ("scene.json", scene_json),
                ("models/bg.json", br#"{"material":"materials/bg.json"}"#),
                (
                    "materials/bg.json",
                    br#"{"passes":[{"shader":"fallback_test","textures":["bg"]}]}"#,
                ),
                ("materials/bg.tex", &gray_tex),
                ("effects/pulse_test/effect.json", effect_json),
                ("materials/effects/p0.json", p0_mat),
                ("materials/effects/p1.json", p1_mat),
                ("shaders/effects/p0.vert", p0_vert),
                ("shaders/effects/p0.frag", p0_frag),
                ("shaders/effects/p1.vert", p1_vert),
                ("shaders/effects/p1.frag", p1_frag),
            ],
        );
        let pkg = PkgArchive::from_bytes(pkg_bytes).unwrap();
        let assets = SceneAssetSource::from_parts(Some(pkg), None, None);

        let renderer = SceneRenderer::load_offscreen(&gpu, &assets).expect("load animated scene");
        assert_eq!(renderer.report().effects_loaded, 1);
        assert_eq!(renderer.report().effect_passes_compiled, 2);

        let frame_t0 = renderer.render_to_rgba(&gpu, 64, 64, 0.0, None).unwrap();
        let frame_t1 = renderer
            .render_to_rgba(&gpu, 64, 64, std::f32::consts::FRAC_PI_2, None)
            .unwrap();

        // At t=0: sin(0)=0 -> red ~100. At t=pi/2: sin(pi/2)=1 -> red ~100 + 127 = ~227!
        let center = (32 * 64 + 32) * 4;
        assert!((frame_t0[center] as i32 - 100).abs() <= 3);
        assert!(frame_t1[center] > 215);

        let diff = compare_rgba_images(64, 64, &frame_t0, &frame_t1, None).unwrap();
        assert!(diff.mae > 30.0);
    }

    #[test]
    fn particle_system_emits_and_moves_over_time_with_r8_swizzle() {
        let cfg = GpuContextConfig::default();
        let instance = GpuContext::create_instance(cfg);
        let gpu = GpuContext::new(instance, None, cfg).expect("headless GPU context");

        // R8 single-channel solid white alpha mask (format_id = 9).
        let r8_tex = build_synthetic_tex_v3(9, 0, 4, 4, 4, 4, -1, false, &[255u8; 16]);

        let scene_json = br#"{
            "general": {
                "orthogonalprojection": { "width": 64, "height": 64 },
                "clearcolor": "0 0 0"
            },
            "objects": [{
                "id": 10,
                "name": "SnowTest",
                "particle": "particles/snow.json",
                "origin": "32 32 0",
                "scale": "1 1 1",
                "visible": true
            }]
        }"#;
        let particle_json = br#"{
            "material": "materials/particle/snow.json",
            "maxcount": 32,
            "starttime": 0,
            "emitter": [{
                "name": "boxrandom",
                "origin": "0 0 0",
                "distancemin": "0 0 0",
                "distancemax": "12 12 0",
                "rate": 0,
                "instantaneous": 16
            }],
            "initializer": [
                { "name": "lifetimerandom", "min": 5.0, "max": 6.0 },
                { "name": "sizerandom", "min": 8.0, "max": 8.0 },
                { "name": "velocityrandom", "min": "12 -10 0", "max": "16 -12 0" }
            ],
            "operator": [
                { "name": "movement", "drag": 0.0, "gravity": "0 0 0" }
            ],
            "renderer": [{ "name": "sprite" }]
        }"#;
        let particle_mat = br#"{
            "passes": [{
                "blending": "additive",
                "textures": ["particle/snow"]
            }]
        }"#;

        let pkg_bytes = build_synthetic_pkg(
            "PKGV0002",
            &[
                ("scene.json", scene_json),
                ("particles/snow.json", particle_json),
                ("materials/particle/snow.json", particle_mat),
                ("materials/particle/snow.tex", &r8_tex),
            ],
        );
        let pkg = PkgArchive::from_bytes(pkg_bytes).unwrap();
        let assets = SceneAssetSource::from_parts(Some(pkg), None, None);

        let renderer = SceneRenderer::load_offscreen(&gpu, &assets).expect("load particle scene");
        assert_eq!(renderer.report().particles_loaded, 1);

        let frame_t0 = renderer.render_to_rgba(&gpu, 64, 64, 0.0, None).unwrap();
        let frame_t1 = renderer.render_to_rgba(&gpu, 64, 64, 1.0, None).unwrap();

        // Confirm R8 swizzle rendered neutral white particles (R == G == B > 100), never solid red!
        let mut bright_white_pixels = 0usize;
        for px in frame_t0.as_chunks::<4>().0 {
            if px[0] > 100 {
                assert!(
                    (px[0] as i32 - px[1] as i32).abs() <= 2
                        && (px[0] as i32 - px[2] as i32).abs() <= 2,
                    "expected neutral white from R8 particle swizzle, got RGBA={px:?}"
                );
                bright_white_pixels += 1;
            }
        }
        assert!(
            bright_white_pixels >= 16,
            "expected visible emitted particles at t=0, got {bright_white_pixels} lit pixels"
        );

        // Confirm particles moved across the frame between t=0.0 and t=1.0.
        let diff = compare_rgba_images(64, 64, &frame_t0, &frame_t1, None).unwrap();
        assert!(
            diff.mae > 1.0,
            "expected particle motion between t=0 and t=1, got mae={}",
            diff.mae
        );
    }

    #[test]
    fn puppet_mesh_assembles_atlas_and_animates_via_gpu_skinning() {
        use frame_pkg::{
            MdlBoneKeyframe, MdlVertex, SyntheticMdlAnimation, build_synthetic_puppet_mdl,
        };

        let cfg = GpuContextConfig::default();
        let instance = GpuContext::create_instance(cfg);
        let gpu = GpuContext::new(instance, None, cfg).expect("headless GPU context");

        let red_tex =
            build_synthetic_tex_v3(0, 0, 4, 4, 4, 4, -1, false, &[220, 40, 40, 255].repeat(16));

        // Quad sits in bind-pose at x in [-28, -12], y in [-8, 8] (left side of atlas),
        // controlled 100% by bone 0 (`bind_pos = (-20, 0)`).
        // `default_local_poses` moves bone 0 to `(+12, 0)` (right of center), and animation 77
        // slides bone 0 across from `(+12, 0)` to `(-12, 0)` over 1 second (30 frames @ 30 fps).
        let mk_v = |x: f32, y: f32, u: f32, v: f32| MdlVertex {
            position: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
            tex_coord: [u, v],
            tex_coord_extra: [0.0, 0.0],
            blend_indices: [0, 0, 0, 0],
            blend_weights: [1.0, 0.0, 0.0, 0.0],
        };
        let verts = vec![
            mk_v(-28.0, 8.0, 0.0, 0.0),
            mk_v(-28.0, -8.0, 0.0, 1.0),
            mk_v(-12.0, -8.0, 1.0, 1.0),
            mk_v(-12.0, 8.0, 1.0, 0.0),
        ];
        let indices = vec![0u16, 1, 2, 0, 2, 3];
        let bind_m = Mat4::translate(-20.0, 0.0, 0.0).0;
        let default_m = Mat4::translate(12.0, 0.0, 0.0).0;
        let kf_start = MdlBoneKeyframe {
            position: [12.0, 0.0, 0.0],
            rotation: [0.0; 3],
            scale: [1.0; 3],
        };
        let kf_end = MdlBoneKeyframe {
            position: [-12.0, 0.0, 0.0],
            rotation: [0.0; 3],
            scale: [1.0; 3],
        };
        let mdl_bytes = build_synthetic_puppet_mdl(
            "materials/cat.json",
            &verts,
            &indices,
            &[(-1, bind_m, default_m)],
            &[SyntheticMdlAnimation {
                id: 77,
                name: "Slide",
                mode: "single",
                fps: 1.0,
                frame_count: 1,
                bone_tracks: vec![vec![kf_start, kf_end]],
            }],
        );

        let scene_json = br#"{
            "general": {
                "orthogonalprojection": { "width": 64, "height": 64 },
                "clearcolor": "0 0 0"
            },
            "objects": [{
                "id": 1,
                "name": "PuppetCat",
                "image": "models/cat.json",
                "origin": "32 32 0",
                "size": "64 64",
                "animationlayers": [{
                    "animation": 77,
                    "additive": true,
                    "blend": 1.0,
                    "rate": 1.0,
                    "visible": true
                }]
            }]
        }"#;
        let model_json = br#"{"material":"materials/cat.json","puppet":"models/cat_puppet.mdl"}"#;
        let mat_json = br#"{"passes":[{"shader":"fallback_test","textures":["cat"]}]}"#;

        let pkg_bytes = build_synthetic_pkg(
            "PKGV0002",
            &[
                ("scene.json", scene_json),
                ("models/cat.json", model_json),
                ("models/cat_puppet.mdl", &mdl_bytes),
                ("materials/cat.json", mat_json),
                ("materials/cat.tex", &red_tex),
            ],
        );
        let pkg = PkgArchive::from_bytes(pkg_bytes).unwrap();
        let assets = SceneAssetSource::from_parts(Some(pkg), None, None);

        let renderer = SceneRenderer::load_offscreen(&gpu, &assets).expect("load puppet scene");
        assert_eq!(renderer.report().puppets_loaded, 1);

        // At t=0.0: assembled default pose centers quad at (32 + 12, 32) = (44, 32) -> right side is red!
        let frame_t0 = renderer.render_to_rgba(&gpu, 64, 64, 0.0, None).unwrap();
        let px_right_t0 = (32 * 64 + 44) * 4;
        let px_left_t0 = (32 * 64 + 20) * 4;
        assert!(
            frame_t0[px_right_t0] > 200,
            "expected puppet assembled on right at t=0, got R={}",
            frame_t0[px_right_t0]
        );
        assert!(
            frame_t0[px_left_t0] < 10,
            "expected left side empty at t=0, got R={}",
            frame_t0[px_left_t0]
        );

        // At t=1.0: animation moves bone 0 to (-12, 0) -> world (20, 32) -> left side is red!
        let frame_t1 = renderer.render_to_rgba(&gpu, 64, 64, 1.0, None).unwrap();
        assert!(
            frame_t1[px_left_t0] > 200,
            "expected puppet animated to left at t=1, got R={}",
            frame_t1[px_left_t0]
        );
        assert!(
            frame_t1[px_right_t0] < 10,
            "expected right side empty at t=1, got R={}",
            frame_t1[px_right_t0]
        );
    }

    #[test]
    fn scripted_text_layer_renders_and_updates_when_script_changes() {
        let cfg = GpuContextConfig::default();
        let instance = GpuContext::create_instance(cfg);
        let gpu = GpuContext::new(instance, None, cfg).expect("headless gpu");
        let scene_json = br#"{
            "general": {
                "clearcolor": "0 0 0",
                "orthogonalprojection": { "width": 256, "height": 128 }
            },
            "objects": [{
                "id": 1,
                "name": "LiveClock",
                "origin": "128 64 0",
                "size": "240 100",
                "pointsize": 36.0,
                "horizontalalign": "center",
                "verticalalign": "center",
                "color": "1 1 1",
                "alpha": 1.0,
                "text": {
                    "value": "00:00",
                    "script": "export function update(v) { return engine.runtime < 0.5 ? '11:11' : '88:88'; }"
                }
            }]
        }"#;
        let pkg_bytes = build_synthetic_pkg("PKGV0002", &[("scene.json", scene_json)]);
        let pkg = PkgArchive::from_bytes(pkg_bytes).unwrap();
        let assets = SceneAssetSource::from_parts(Some(pkg), None, None);

        let renderer = SceneRenderer::load_offscreen(&gpu, &assets).expect("load text scene");
        assert_eq!(renderer.report().texts_loaded, 1);
        assert_eq!(renderer.report().scripts_loaded, 1);

        let f0 = renderer.render_to_rgba(&gpu, 256, 128, 0.1, None).unwrap();
        let f1 = renderer.render_to_rgba(&gpu, 256, 128, 1.0, None).unwrap();

        let lit_f0 = f0
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 128)
            .count();
        let lit_f1 = f1
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 128)
            .count();
        assert!(
            lit_f0 > 50,
            "expected visible glyphs at t=0.1, lit={lit_f0}"
        );
        assert!(
            lit_f1 > 50,
            "expected visible glyphs at t=1.0, lit={lit_f1}"
        );
        assert_ne!(
            f0, f1,
            "expected rendered text pixels to change between '11:11' and '88:88'"
        );
    }
}
