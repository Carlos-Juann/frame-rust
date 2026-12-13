//! Clean-room Wallpaper Engine particle simulator and instanced `wgpu` renderer (Stage S4).
//!
//! Supports `sphererandom`/`boxrandom` emitters, standard initializers (`lifetimerandom`,
//! `sizerandom`, `alpharandom`, `colorrandom`, `velocityrandom`, `turbulentvelocityrandom`,
//! `rotationrandom`, `angularvelocityrandom`), operators (`movement`, `angularmovement`,
//! `alphafade`, `sizechange`, `colorchange`, `oscillate*`, `turbulence`, `vortex`),
//! `sprite` & `spritetrail` renderers, and `.tex` `TEXS` spritesheet frame animation.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::mem::size_of;
use std::sync::Arc;

use frame_pkg::{TexFile, TexSpriteFrame};
use frame_scene::{
    MaterialDefinition, ParticleDefinition, ParticleEntry, ParticleInstanceOverride,
};
use serde_json::Value;

use crate::assets::SceneAssetSource;
use crate::context::GpuContext;
use crate::texture::GpuTexture;

/// Instanced WGSL shader rendering rotated `sprite` billboards and velocity-stretched `spritetrail` quads.
const PARTICLE_WGSL: &str = r#"
struct ParticleUniforms {
    mvp: mat4x4<f32>,
    tint: vec4<f32>,   // rgb = layer color * brightness, a = layer alpha
    params: vec4<f32>, // x = channel_mode (0=RGBA, 1=R8 alpha, 2=RG88 luma+alpha)
};

@group(0) @binding(0) var<uniform> u: ParticleUniforms;
@group(0) @binding(1) var p_tex: texture_2d<f32>;
@group(0) @binding(2) var p_smp: sampler;

struct InstIn {
    @location(0) pos_rot: vec4<f32>,      // xyz = local pos, w = unused/flags
    @location(1) axis_size: vec4<f32>,    // xy = unit right/up basis (cos, sin), z = width, w = height
    @location(2) color_rgba: vec4<f32>,   // rgba
    @location(3) uv_rect: vec4<f32>,      // u0, v0, u1, v1
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: InstIn) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5,  0.5),
        vec2<f32>(-0.5, -0.5),
        vec2<f32>( 0.5, -0.5),
        vec2<f32>(-0.5,  0.5),
        vec2<f32>( 0.5, -0.5),
        vec2<f32>( 0.5,  0.5),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
    );

    let c = corners[vid];
    let dir = inst.axis_size.xy; // unit "up" direction along trail or rotated sprite axis
    let right = vec2<f32>(dir.y, -dir.x);
    let offset_2d = right * (c.x * inst.axis_size.z) + dir * (c.y * inst.axis_size.w);
    let local_pos = vec3<f32>(
        inst.pos_rot.x + offset_2d.x,
        inst.pos_rot.y + offset_2d.y,
        inst.pos_rot.z,
    );

    var out: VsOut;
    out.pos = u.mvp * vec4<f32>(local_pos, 1.0);
    let uv01 = uvs[vid];
    out.uv = vec2<f32>(
        mix(inst.uv_rect.x, inst.uv_rect.z, uv01.x),
        mix(inst.uv_rect.y, inst.uv_rect.w, uv01.y),
    );
    out.color = inst.color_rgba * u.tint;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let raw = textureSample(p_tex, p_smp, in.uv);
    var tex_c = raw;
    if (u.params.x > 1.5) {
        // RG88: luminance in R, alpha in G
        tex_c = vec4<f32>(raw.r, raw.r, raw.r, raw.g);
    } else if (u.params.x > 0.5) {
        // R8: white RGB with alpha in R
        tex_c = vec4<f32>(1.0, 1.0, 1.0, raw.r);
    }
    return tex_c * in.color;
}
"#;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ParticleUniforms {
    mvp: [f32; 16],
    tint: [f32; 4],
    params: [f32; 4],
}

impl ParticleUniforms {
    fn as_bytes(&self) -> &[u8] {
        // SAFETY: `ParticleUniforms` is `#[repr(C)]` containing strictly `f32` arrays with no padding.
        unsafe {
            std::slice::from_raw_parts(std::ptr::from_ref(self).cast::<u8>(), size_of::<Self>())
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct ParticleInstance {
    pos_rot: [f32; 4],
    axis_size: [f32; 4],
    color_rgba: [f32; 4],
    uv_rect: [f32; 4],
}

impl ParticleInstance {
    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 16,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 32,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 48,
                shader_location: 3,
            },
        ],
    };

    fn slice_as_bytes(items: &[Self]) -> &[u8] {
        // SAFETY: `ParticleInstance` is `#[repr(C)]` containing strictly `[f32; 4]` arrays.
        unsafe {
            std::slice::from_raw_parts(items.as_ptr().cast::<u8>(), std::mem::size_of_val(items))
        }
    }
}

/// Fast deterministic xorshift64 PRNG for repeatable particle simulation.
#[derive(Debug, Clone)]
struct FastRng(u64);

impl FastRng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1) ^ 0x9E37_79B9_7F4A_7C15)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn f01(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f01()
    }
}

#[derive(Debug, Clone)]
struct LiveParticle {
    pos: [f32; 3],
    vel: [f32; 3],
    rot_z: f32,
    ang_vel_z: f32,
    base_size: f32,
    size: f32,
    base_alpha: f32,
    alpha: f32,
    base_color: [f32; 3],
    color: [f32; 3],
    age: f32,
    lifetime: f32,
    seed: f32,
    frame_seed: usize,
}

#[derive(Debug, Clone)]
enum EmitterKind {
    SphereRandom {
        origin: [f32; 3],
        directions: [f32; 3],
        dist_min: [f32; 3],
        dist_max: [f32; 3],
        rate: f32,
        instantaneous: u32,
    },
    BoxRandom {
        origin: [f32; 3],
        directions: [f32; 3],
        dist_min: [f32; 3],
        dist_max: [f32; 3],
        rate: f32,
        instantaneous: u32,
    },
}

#[derive(Debug, Clone, Copy)]
enum RendererKind {
    Sprite,
    SpriteTrail {
        length: f32,
        min_length: f32,
        max_length: f32,
    },
}

struct ParticleSimState {
    particles: Vec<LiveParticle>,
    emit_accum: Vec<f32>,
    did_burst: bool,
    sim_time: f32,
    last_render_time: Option<f32>,
    rng: FastRng,
    scratch_instances: Vec<ParticleInstance>,
}

/// Prepared GPU + CPU particle system attached to a `SceneRenderer`.
pub struct ParticleLayer {
    /// Human-readable layer name.
    pub name: String,
    /// Object world origin `[x, y, z]`.
    pub origin: [f32; 3],
    /// Object scale `[sx, sy, sz]`.
    pub scale: [f32; 3],
    /// Object Euler angles `[rx, ry, rz]`.
    pub angles: [f32; 3],
    /// Accumulated parent transform (column-major 4×4).
    pub parent_transform: [f32; 16],
    /// Parallax depth factor `[px, py]`.
    pub parallax_depth: [f32; 2],
    /// Layer tint RGB.
    pub color: [f32; 3],
    /// Layer brightness multiplier.
    pub brightness: f32,
    /// Layer opacity multiplier.
    pub alpha: f32,

    max_count: usize,
    count_mult: f32,
    avg_lifetime: f32,
    speed_mult: f32,
    lifetime_mult: f32,
    size_mult: f32,
    alpha_mult: f32,
    rate_mult: f32,
    tex_aspect: f32,
    perspective: bool,
    camera_z: f32,
    color_override: Option<[f32; 3]>,
    /// Optional `USERCOLORBLEND` two-color palette `(color1, color2)` from `mat_pass.usershadervalues`.
    user_color_blend: Option<([f32; 3], [f32; 3])>,
    seq_multiplier: f32,
    random_frame: bool,
    emitters: Vec<EmitterKind>,
    initializers: Vec<ParticleEntry>,
    operators: Vec<ParticleEntry>,
    renderer_kind: RendererKind,
    sprite_uv_frames: Vec<[f32; 4]>,
    default_uv_rect: [f32; 4],
    channel_mode: f32,

    state: RefCell<ParticleSimState>,
    bgl: Arc<wgpu::BindGroupLayout>,
    pipeline: Arc<wgpu::RenderPipeline>,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    texture: Arc<GpuTexture>,
}

impl ParticleLayer {
    /// Loads a `particles/*.json` preset (and its material/texture) and prepares its GPU resources.
    #[allow(clippy::too_many_arguments)]
    pub fn load(
        gpu: &GpuContext,
        assets: &SceneAssetSource,
        name: String,
        particle_path: &str,
        origin: [f32; 3],
        scale: [f32; 3],
        angles: [f32; 3],
        parent_transform: [f32; 16],
        parallax_depth: [f32; 2],
        color: [f32; 3],
        brightness: f32,
        alpha: f32,
        instance_override: Option<&Value>,
        user_props: &BTreeMap<String, Value>,
        ortho_height: f32,
        perspective_fov_deg: f32,
        target_format: wgpu::TextureFormat,
        depth_stencil: Option<wgpu::DepthStencilState>,
        fallback_white: &Arc<GpuTexture>,
        seed: u64,
    ) -> Option<(Self, bool)> {
        let json = assets.read_text(particle_path)?;
        let def = ParticleDefinition::parse_str(&json).ok()?;
        let ov = ParticleInstanceOverride::from_json(instance_override, user_props);

        // Load material & texture (including optional TEXS spritesheet UV frames).
        let mat_pass = def
            .material
            .as_deref()
            .and_then(|p| assets.read_text(p))
            .and_then(|txt| MaterialDefinition::parse_str(&txt).ok())
            .and_then(|m| m.passes.into_iter().next())
            .unwrap_or_default();

        // Resolve `mat_pass.usershadervalues` (`{ "<user_prop_key>": "<shader_material_key>" }`).
        let mut effective_color = color;
        let mut user_c1: Option<[f32; 3]> = None;
        let mut user_c2: Option<[f32; 3]> = None;
        for (prop_key, mat_key) in &mat_pass.usershadervalues {
            let Some(rgb) = user_props
                .get(prop_key)
                .and_then(Value::as_str)
                .and_then(frame_scene::parse_vec3_str)
            else {
                continue;
            };
            match mat_key.to_ascii_lowercase().as_str() {
                "tint" | "color" => {
                    effective_color = [
                        effective_color[0] * rgb[0],
                        effective_color[1] * rgb[1],
                        effective_color[2] * rgb[2],
                    ];
                }
                "color1" => user_c1 = Some(rgb),
                "color2" => user_c2 = Some(rgb),
                _ => {}
            }
        }
        let has_user_color_blend = mat_pass.combos.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("USERCOLORBLEND")
                && matches!(v, Value::Number(n) if n.as_i64().unwrap_or(0) != 0)
        });
        let user_color_blend = if has_user_color_blend || (user_c1.is_some() && user_c2.is_some()) {
            Some((user_c1.unwrap_or([1.0; 3]), user_c2.unwrap_or([1.0; 3])))
        } else {
            None
        };

        let mut sprite_uv_frames: Vec<[f32; 4]> = Vec::new();
        let mut first_frame_aspect: Option<f32> = None;
        let mut uploaded_bc = false;
        let texture = mat_pass
            .textures
            .first()
            .and_then(|t| t.as_deref())
            .and_then(|tref| assets.read_texture_bytes(tref))
            .and_then(|(resolved, bytes)| {
                let tf = TexFile::from_bytes(&bytes).ok()?;
                if let Some(sheet) = &tf.spritesheet {
                    let tw = tf.header.texture_width.max(1) as f32;
                    let th = tf.header.texture_height.max(1) as f32;
                    for f in &sheet.frames {
                        if first_frame_aspect.is_none() {
                            let fw = f.width.abs().max(f.width_y.abs()).max(1.0);
                            let fh = f.height.abs().max(f.height_x.abs()).max(1.0);
                            first_frame_aspect = Some((fh / fw).clamp(0.1, 10.0));
                        }
                        sprite_uv_frames.push(sprite_frame_to_uv_rect(f, tw, th));
                    }
                }
                let gpu_tex = GpuTexture::from_tex_file(gpu, &tf, &resolved).ok()?;
                uploaded_bc = gpu_tex.is_bc_compressed;
                Some(Arc::new(gpu_tex))
            })
            .unwrap_or_else(|| Arc::clone(fallback_white));

        let tex_aspect = first_frame_aspect.unwrap_or_else(|| {
            (texture.image_size.1 as f32 / texture.image_size.0.max(1) as f32).clamp(0.1, 10.0)
        });
        let perspective = (def.flags.unwrap_or(0) & 4) != 0;
        // Perspective camera distance from the scene's `perspectiveoverridefov` (or `fov`, default 50°):
        // `camera_z = ortho_h / (2 * tan(fov_y / 2))`.
        let half_fov_rad = (perspective_fov_deg.clamp(10.0, 160.0) * 0.5).to_radians();
        let camera_z = (ortho_height.max(64.0) / (2.0 * half_fov_rad.tan())).max(120.0);

        let default_uv_rect = [0.0, 0.0, texture.uv_scale[0], texture.uv_scale[1]];

        let base_max = def.maxcount.unwrap_or(128).clamp(1, 4096) as f32;
        let max_count = ((base_max * ov.count).round() as usize).clamp(1, 4096);
        let avg_lifetime = def
            .initializer
            .iter()
            .find(|i| i.name == "lifetimerandom")
            .map_or(3.0, |i| {
                let lo = i.get_f32("min").unwrap_or(1.0);
                let hi = i.get_f32("max").unwrap_or(lo);
                0.5 * (lo + hi)
            })
            .max(0.05)
            * ov.lifetime.max(0.05);

        let emitters = parse_emitters(&def.emitter);
        if emitters.is_empty() {
            return None;
        }
        let renderer_kind = parse_renderer(&def.renderer);

        let shader = gpu
            .device()
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("we-particle-shader"),
                source: wgpu::ShaderSource::Wgsl(PARTICLE_WGSL.into()),
            });

        let bgl = Arc::new(gpu.device().create_bind_group_layout(
            &wgpu::BindGroupLayoutDescriptor {
                label: Some("we-particle-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            },
        ));

        let uniform_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some(&format!("particle-ubo-{name}")),
            size: size_of::<ParticleUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&format!("particle-bg-{name}")),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&texture.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&texture.sampler),
                },
            ],
        });

        let pl = gpu
            .device()
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("we-particle-pl"),
                bind_group_layouts: &[Some(bgl.as_ref())],
                immediate_size: 0,
            });

        let blend = particle_blend_state(mat_pass.blending.as_deref());
        let pipeline = Arc::new(gpu.device().create_render_pipeline(
            &wgpu::RenderPipelineDescriptor {
                label: Some(&format!("we-particle-rp-{name}")),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(ParticleInstance::LAYOUT)],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target_format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            },
        ));

        let instance_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some(&format!("particle-inst-{name}")),
            size: (max_count * size_of::<ParticleInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let channel_mode = match texture.format {
            wgpu::TextureFormat::R8Unorm => 1.0,
            wgpu::TextureFormat::Rg8Unorm => 2.0,
            _ => 0.0,
        };
        let emit_len = emitters.len();
        let layer = Self {
            name,
            origin,
            scale,
            angles,
            parent_transform,
            parallax_depth,
            color: effective_color,
            brightness,
            alpha,
            max_count,
            count_mult: ov.count.max(0.01),
            avg_lifetime,
            speed_mult: ov.speed,
            lifetime_mult: ov.lifetime,
            size_mult: ov.size,
            alpha_mult: ov.alpha,
            rate_mult: ov.rate,
            tex_aspect,
            perspective,
            camera_z,
            color_override: ov.color_override,
            user_color_blend,
            seq_multiplier: def.sequencemultiplier.unwrap_or(1.0).max(0.01),
            random_frame: def
                .animationmode
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case("randomframe")),
            emitters,
            initializers: def.initializer,
            operators: def.operator,
            renderer_kind,
            sprite_uv_frames,
            default_uv_rect,
            channel_mode,
            state: RefCell::new(ParticleSimState {
                particles: Vec::with_capacity(max_count),
                emit_accum: vec![0.0; emit_len],
                did_burst: false,
                sim_time: 0.0,
                last_render_time: None,
                rng: FastRng::new(seed),
                scratch_instances: Vec::with_capacity(max_count),
            }),
            bgl,
            pipeline,
            uniform_buffer,
            bind_group,
            instance_buffer,
            texture,
        };

        // Pre-warm continuous emitters (`rate > 0`) across one lifetime so rain/snow/fog is evenly
        // populated at t=0; burst-only emitters (`rate == 0`) respect `starttime` directly.
        let has_continuous_emitter = layer.emitters.iter().any(|e| match e {
            EmitterKind::SphereRandom { rate, .. } | EmitterKind::BoxRandom { rate, .. } => {
                *rate > 0.0
            }
        });
        let prewarm = if has_continuous_emitter {
            def.starttime
                .unwrap_or(0.0)
                .max(avg_lifetime.clamp(0.5, 4.0))
                .clamp(0.5, 12.0)
        } else {
            def.starttime.unwrap_or(0.0).clamp(0.0, 12.0)
        };
        if prewarm > 0.0 {
            layer.advance_by(prewarm);
        } else {
            // Trigger instantaneous bursts at t=0 without advancing positions.
            layer.step_once(0.0);
        }

        Some((layer, uploaded_bc))
    }

    /// Spawns a fresh runtime particle instance sharing this template's compiled pipeline and texture
    /// (used for `thisScene.createLayer('particles/*.json')` dynamic bursts).
    #[must_use]
    pub fn spawn_instance(
        &self,
        gpu: &GpuContext,
        name: String,
        spawn_time: f32,
        seed: u64,
    ) -> Self {
        let uniform_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some(&format!("particle-dyn-ubo-{name}")),
            size: size_of::<ParticleUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&format!("particle-dyn-bg-{name}")),
            layout: self.bgl.as_ref(),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.texture.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.texture.sampler),
                },
            ],
        });
        let instance_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some(&format!("particle-dyn-inst-{name}")),
            size: (self.max_count * size_of::<ParticleInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let inst = Self {
            name,
            origin: [0.0; 3],
            scale: [1.0; 3],
            angles: [0.0; 3],
            parent_transform: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ],
            parallax_depth: [0.0; 2],
            color: self.color,
            brightness: self.brightness,
            alpha: self.alpha,
            max_count: self.max_count,
            count_mult: self.count_mult,
            avg_lifetime: self.avg_lifetime,
            speed_mult: self.speed_mult,
            lifetime_mult: self.lifetime_mult,
            size_mult: self.size_mult,
            alpha_mult: self.alpha_mult,
            rate_mult: self.rate_mult,
            tex_aspect: self.tex_aspect,
            perspective: self.perspective,
            camera_z: self.camera_z,
            color_override: self.color_override,
            user_color_blend: self.user_color_blend,
            seq_multiplier: self.seq_multiplier,
            random_frame: self.random_frame,
            emitters: self.emitters.clone(),
            initializers: self.initializers.clone(),
            operators: self.operators.clone(),
            renderer_kind: self.renderer_kind,
            sprite_uv_frames: self.sprite_uv_frames.clone(),
            default_uv_rect: self.default_uv_rect,
            channel_mode: self.channel_mode,
            state: RefCell::new(ParticleSimState {
                particles: Vec::with_capacity(self.max_count.min(64)),
                emit_accum: vec![0.0; self.emitters.len()],
                did_burst: false,
                sim_time: 0.0,
                last_render_time: Some(spawn_time),
                rng: FastRng::new(seed),
                scratch_instances: Vec::with_capacity(self.max_count.min(64)),
            }),
            bgl: Arc::clone(&self.bgl),
            pipeline: Arc::clone(&self.pipeline),
            uniform_buffer,
            bind_group,
            instance_buffer,
            texture: Arc::clone(&self.texture),
        };
        inst.step_once(0.0);
        inst
    }

    /// Advances the particle simulation to `time_sec` and uploads active instances to the GPU.
    /// Returns the number of live instances ready to draw.
    pub fn update_and_upload(&self, gpu: &GpuContext, mvp: [f32; 16], time_sec: f32) -> u32 {
        let dt_total = {
            let mut st = self.state.borrow_mut();
            let dt = match st.last_render_time {
                None => time_sec.clamp(0.0, 10.0),
                Some(prev) => {
                    if time_sec >= prev {
                        (time_sec - prev).min(0.25)
                    } else {
                        0.0
                    }
                }
            };
            st.last_render_time = Some(time_sec);
            dt
        };

        if dt_total > 0.0 {
            self.advance_by(dt_total);
        }

        let ubo = ParticleUniforms {
            mvp,
            tint: [
                self.color[0] * self.brightness,
                self.color[1] * self.brightness,
                self.color[2] * self.brightness,
                self.alpha * self.alpha_mult,
            ],
            params: [self.channel_mode, 0.0, 0.0, 0.0],
        };
        gpu.queue()
            .write_buffer(&self.uniform_buffer, 0, ubo.as_bytes());

        let mut st = self.state.borrow_mut();
        let ParticleSimState {
            particles,
            scratch_instances,
            ..
        } = &mut *st;
        scratch_instances.clear();

        let frame_count = self.sprite_uv_frames.len();
        for p in particles.iter() {
            if p.alpha <= 0.001 || p.size <= 1e-5 {
                continue;
            }
            // In Wallpaper Engine, `sizerandom` specifies a half-scale particle size (`size * 0.5`)
            // in local emitter space; scaling by `0.5` aligns fog, light shafts, leaves, fireflies,
            // and raindrops with real WE proportions.
            let half_size = p.size * 0.5;
            let (dir_x, dir_y, mut width, mut height) = match self.renderer_kind {
                RendererKind::Sprite => {
                    let (s, c) = p.rot_z.sin_cos();
                    (s, c, half_size, half_size * self.tex_aspect)
                }
                RendererKind::SpriteTrail {
                    length,
                    min_length,
                    max_length,
                } => {
                    let raw_speed = (p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]).sqrt();
                    let (dx, dy) = if raw_speed > 1e-3 {
                        (p.vel[0] / raw_speed, p.vel[1] / raw_speed)
                    } else {
                        (0.0, 1.0)
                    };
                    // WE `spritetrail` (`ComputeParticleTrailTangents` + `ComputeParticlePosition`):
                    // shares the same `in_ParticleSize = size * 0.5` basis as `Sprite`, stretching
                    // along the effective velocity (`raw_speed * speed_mult * length * tex_aspect`).
                    let eff_speed = raw_speed * self.speed_mult.max(0.01);
                    let up_scale = (eff_speed * length)
                        .min(max_length)
                        .max(min_length.max(1.0));
                    (dx, dy, half_size, half_size * up_scale * self.tex_aspect)
                }
            };

            let mut inst_alpha = p.alpha;
            let (px, py, pz) = if self.perspective {
                // True perspective projection using `camera_z = ortho_h / (2 * tan(fov_y / 2))`.
                // Cull particles behind the camera near plane and apply a smooth near-plane fade
                // instead of clamping behind-camera Z onto a flat plane.
                let depth = self.camera_z - p.pos[2];
                let near_clip = (self.camera_z * 0.08).max(24.0);
                if depth <= near_clip {
                    continue;
                }
                let near_fade_end = near_clip * 2.75;
                let near_fade =
                    ((depth - near_clip) / (near_fade_end - near_clip).max(1.0)).clamp(0.0, 1.0);
                let persp = (self.camera_z / depth).clamp(0.25, 10.0);
                width *= persp;
                height *= persp;
                inst_alpha *= near_fade;
                (p.pos[0] * persp, p.pos[1] * persp, 0.0)
            } else {
                (p.pos[0], p.pos[1], p.pos[2])
            };

            let uv_rect = if frame_count > 0 {
                let idx = if self.random_frame {
                    p.frame_seed % frame_count
                } else {
                    let frac = (p.age / p.lifetime.max(1e-4)) * self.seq_multiplier;
                    ((frac * frame_count as f32) as usize) % frame_count
                };
                self.sprite_uv_frames[idx]
            } else {
                self.default_uv_rect
            };

            let final_rgb = if let Some((c1, c2)) = self.user_color_blend {
                let t = p.color[0].clamp(0.0, 1.0);
                [
                    c1[0] + (c2[0] - c1[0]) * t,
                    c1[1] + (c2[1] - c1[1]) * t,
                    c1[2] + (c2[2] - c1[2]) * t,
                ]
            } else {
                p.color
            };
            if self.user_color_blend.is_some() {
                inst_alpha *= 0.5;
            }
            scratch_instances.push(ParticleInstance {
                pos_rot: [px, py, pz, 0.0],
                axis_size: [dir_x, dir_y, width, height],
                color_rgba: [final_rgb[0], final_rgb[1], final_rgb[2], inst_alpha],
                uv_rect,
            });
        }

        let count = scratch_instances.len().min(self.max_count);
        if count > 0 {
            gpu.queue().write_buffer(
                &self.instance_buffer,
                0,
                ParticleInstance::slice_as_bytes(&scratch_instances[..count]),
            );
        }
        count as u32
    }

    /// Records the instanced draw call into an active render pass.
    pub fn record_draw<'a>(&'a self, rpass: &mut wgpu::RenderPass<'a>, instance_count: u32) {
        if instance_count == 0 {
            return;
        }
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, &self.bind_group, &[]);
        rpass.set_vertex_buffer(0, self.instance_buffer.slice(..));
        rpass.draw(0..6, 0..instance_count);
    }

    fn advance_by(&self, mut total_dt: f32) {
        const MAX_STEP: f32 = 1.0 / 30.0;
        while total_dt > 1e-5 {
            let step = total_dt.min(MAX_STEP);
            total_dt -= step;
            self.step_once(step * self.speed_mult.max(0.01));
        }
    }

    fn step_once(&self, dt: f32) {
        let mut st = self.state.borrow_mut();
        st.sim_time += dt;
        let sim_time = st.sim_time;

        // 1. Emit new particles.
        let do_burst = !st.did_burst;
        st.did_burst = true;
        for (idx, emitter) in self.emitters.iter().enumerate() {
            let (rate, burst) = match emitter {
                EmitterKind::SphereRandom {
                    rate,
                    instantaneous,
                    ..
                }
                | EmitterKind::BoxRandom {
                    rate,
                    instantaneous,
                    ..
                } => {
                    // Scale emission rate by `count_mult` and cap steady-state rate to `max_count / avg_lifetime`
                    // so high-rate / low-maxcount systems (like `rainperspective` with `count=0.1`) stream
                    // continuously instead of bursting to full capacity and stalling into pulsing waves.
                    let desired = *rate * self.rate_mult * self.count_mult;
                    let steady_cap = (self.max_count as f32 / self.avg_lifetime.max(0.1)) * 0.98;
                    let eff_rate = desired.min(steady_cap.max(1.0));
                    (eff_rate, if do_burst { *instantaneous } else { 0 })
                }
            };
            st.emit_accum[idx] += rate * dt;
            let to_spawn = (st.emit_accum[idx].floor() as u32).saturating_add(burst);
            st.emit_accum[idx] -= st.emit_accum[idx].floor();

            for _ in 0..to_spawn {
                if st.particles.len() >= self.max_count {
                    break;
                }
                let p = self.spawn_particle(emitter, &mut st.rng);
                st.particles.push(p);
            }
        }

        // 2. Integrate operators & age particles.
        for p in &mut st.particles {
            p.age += dt;
            let u = (p.age / p.lifetime.max(1e-4)).clamp(0.0, 1.0);
            p.alpha = p.base_alpha;
            p.size = p.base_size;
            p.color = p.base_color;

            for op in &self.operators {
                match op.name.as_str() {
                    "movement" => {
                        let grav = op.get_vec3("gravity").unwrap_or([0.0; 3]);
                        let drag = op.get_f32("drag").unwrap_or(0.0).max(0.0);
                        let damp = (1.0 - drag * dt).clamp(0.0, 1.0);
                        for i in 0..3 {
                            p.vel[i] = (p.vel[i] + grav[i] * dt) * damp;
                            p.pos[i] += p.vel[i] * dt;
                        }
                    }
                    "angularmovement" => {
                        let force = op.get_vec3("force").unwrap_or([0.0; 3]);
                        let drag = op.get_f32("drag").unwrap_or(0.0).max(0.0);
                        let damp = (1.0 - drag * dt).clamp(0.0, 1.0);
                        p.ang_vel_z = (p.ang_vel_z + force[2] * dt) * damp;
                        p.rot_z += p.ang_vel_z * dt;
                    }
                    "alphafade" => {
                        let fade_in = op.get_f32("fadeintime").unwrap_or(0.5);
                        let fade_out = op.get_f32("fadeouttime").unwrap_or(0.5);
                        let mut mult = 1.0f32;
                        if fade_in > 1e-4 && u < fade_in {
                            mult *= (u / fade_in).clamp(0.0, 1.0);
                        }
                        if fade_out < 1.0 - 1e-4 && u > fade_out {
                            mult *= ((1.0 - u) / (1.0 - fade_out)).clamp(0.0, 1.0);
                        }
                        p.alpha *= mult;
                    }
                    "sizechange" => {
                        let t0 = op.get_f32("starttime").unwrap_or(0.0);
                        let t1 = op.get_f32("endtime").unwrap_or(1.0).max(t0 + 1e-4);
                        let v0 = op.get_f32("startvalue").unwrap_or(1.0);
                        let v1 = op.get_f32("endvalue").unwrap_or(1.0);
                        let k = ((u - t0) / (t1 - t0)).clamp(0.0, 1.0);
                        p.size *= v0 + (v1 - v0) * k;
                    }
                    "colorchange" => {
                        let t0 = op.get_f32("starttime").unwrap_or(0.0);
                        let t1 = op.get_f32("endtime").unwrap_or(1.0).max(t0 + 1e-4);
                        let c0 = op.get_color_rgb("startvalue").unwrap_or(p.base_color);
                        let c1 = op.get_color_rgb("endvalue").unwrap_or(p.base_color);
                        let k = ((u - t0) / (t1 - t0)).clamp(0.0, 1.0);
                        for i in 0..3 {
                            p.color[i] = c0[i] + (c1[i] - c0[i]) * k;
                        }
                    }
                    "oscillatealpha" => {
                        let freq = op.get_f32("frequencymin").unwrap_or(1.0);
                        let smin = op.get_f32("scalemin").unwrap_or(0.0);
                        let smax = op.get_f32("scalemax").unwrap_or(1.0);
                        let wave = 0.5 + 0.5 * (sim_time * freq * TAU + p.seed * TAU).sin();
                        p.alpha *= smin + (smax - smin) * wave;
                    }
                    "oscillatesize" => {
                        let freq = op.get_f32("frequencymin").unwrap_or(1.0);
                        let smin = op.get_f32("scalemin").unwrap_or(0.8);
                        let smax = op.get_f32("scalemax").unwrap_or(1.2);
                        let wave = 0.5 + 0.5 * (sim_time * freq * TAU + p.seed * TAU).sin();
                        p.size *= smin + (smax - smin) * wave;
                    }
                    "oscillateposition" => {
                        let freq = op.get_f32("frequencymin").unwrap_or(0.5);
                        let scale = op.get_f32("scalemin").unwrap_or(20.0);
                        let t = sim_time * freq * TAU + p.seed * TAU;
                        p.pos[0] += t.cos() * scale * dt;
                        p.pos[1] += (t * 0.7).sin() * scale * dt;
                    }
                    "turbulence" => {
                        let speed = op.get_f32("speedmin").unwrap_or(50.0);
                        let scale = op.get_f32("scale").unwrap_or(0.01);
                        let ts = op.get_f32("timescale").unwrap_or(1.0);
                        let nx = (p.pos[1] * scale + sim_time * ts + p.seed * 13.7).sin();
                        let ny = (p.pos[0] * scale - sim_time * ts + p.seed * 7.3).cos();
                        p.vel[0] += nx * speed * dt;
                        p.vel[1] += ny * speed * dt;
                    }
                    "vortex" => {
                        let off = op.get_vec3("offset").unwrap_or([0.0; 3]);
                        let speed = op.get_f32("speedinner").unwrap_or(50.0);
                        let dx = p.pos[0] - off[0];
                        let dy = p.pos[1] - off[1];
                        let dist = (dx * dx + dy * dy).sqrt().max(1.0);
                        p.vel[0] += (-dy / dist) * speed * dt;
                        p.vel[1] += (dx / dist) * speed * dt;
                    }
                    _ => {}
                }
            }
        }

        // 3. Remove expired particles.
        st.particles.retain(|p| p.age < p.lifetime);
    }

    fn spawn_particle(&self, emitter: &EmitterKind, rng: &mut FastRng) -> LiveParticle {
        let pos = match emitter {
            EmitterKind::SphereRandom {
                origin,
                directions,
                dist_min,
                dist_max,
                ..
            } => {
                let theta = rng.range(0.0, TAU);
                let u = rng.range(-1.0, 1.0);
                let sin_phi = (1.0 - u * u).max(0.0).sqrt();
                let dir = [sin_phi * theta.cos(), sin_phi * theta.sin(), u];
                // Uniform 3D spherical volume sampling (`cbrt`) when Z spread is active;
                // uniform 2D disc sampling (`sqrt`) for flat XY emitters.
                let r_frac = if directions[2].abs() > 1e-4 && dist_max[2].abs() > 1e-4 {
                    rng.f01().cbrt()
                } else {
                    rng.f01().sqrt()
                };
                [
                    origin[0]
                        + dir[0]
                            * directions[0]
                            * (dist_min[0] + (dist_max[0] - dist_min[0]) * r_frac),
                    origin[1]
                        + dir[1]
                            * directions[1]
                            * (dist_min[1] + (dist_max[1] - dist_min[1]) * r_frac),
                    origin[2]
                        + dir[2]
                            * directions[2]
                            * (dist_min[2] + (dist_max[2] - dist_min[2]) * r_frac),
                ]
            }
            EmitterKind::BoxRandom {
                origin,
                directions,
                dist_min,
                dist_max,
                ..
            } => {
                let mut out = *origin;
                for i in 0..3 {
                    let sign = if rng.f01() < 0.5 { -1.0 } else { 1.0 };
                    let mag = rng.range(dist_min[i], dist_max[i]);
                    out[i] += sign * mag * directions[i];
                }
                out
            }
        };

        let mut lifetime = 3.0f32;
        let mut size = 32.0f32;
        let mut alpha = 1.0f32;
        let mut color = [1.0f32; 3];
        let mut vel = [0.0f32; 3];
        let mut rot_z = 0.0f32;
        let mut ang_vel_z = 0.0f32;

        for init in &self.initializers {
            match init.name.as_str() {
                "lifetimerandom" => {
                    let lo = init.get_f32("min").unwrap_or(1.0);
                    let hi = init.get_f32("max").unwrap_or(lo);
                    lifetime = rng.range(lo, hi).max(0.05);
                }
                "sizerandom" => {
                    let lo = init.get_f32("min").unwrap_or(20.0);
                    let hi = init.get_f32("max").unwrap_or(lo);
                    size = rng.range(lo, hi).max(1e-4);
                }
                "alpharandom" => {
                    let lo = init.get_f32("min").unwrap_or(0.0);
                    let hi = init.get_f32("max").unwrap_or(1.0);
                    alpha = rng.range(lo, hi).clamp(0.0, 1.0);
                }
                "colorrandom" => {
                    let c0 = init.get_color_rgb("min").unwrap_or([1.0; 3]);
                    let c1 = init.get_color_rgb("max").unwrap_or(c0);
                    let k = rng.f01();
                    for i in 0..3 {
                        color[i] = c0[i] + (c1[i] - c0[i]) * k;
                    }
                }
                "velocityrandom" => {
                    let v0 = init.get_vec3("min").unwrap_or([0.0; 3]);
                    let v1 = init.get_vec3("max").unwrap_or(v0);
                    for i in 0..3 {
                        vel[i] += rng.range(v0[i], v1[i]);
                    }
                }
                "turbulentvelocityrandom" => {
                    let smin = init.get_f32("speedmin").unwrap_or(20.0);
                    let smax = init.get_f32("speedmax").unwrap_or(smin);
                    let spd = rng.range(smin, smax);
                    let ang = rng.range(0.0, TAU);
                    vel[0] += ang.cos() * spd;
                    vel[1] += ang.sin() * spd;
                }
                "rotationrandom" => {
                    let lo = init.get_vec3("min").map_or(0.0, |v| v[2]);
                    let hi = init.get_vec3("max").map_or(TAU, |v| v[2]);
                    rot_z = rng.range(lo, hi);
                }
                "angularvelocityrandom" => {
                    let v0 = init.get_vec3("min").map_or(0.0, |v| v[2]);
                    let v1 = init.get_vec3("max").map_or(v0, |v| v[2]);
                    ang_vel_z = rng.range(v0, v1);
                }
                _ => {}
            }
        }

        if let Some(ov_c) = self.color_override {
            color = ov_c;
        }
        lifetime = (lifetime * self.lifetime_mult).max(0.05);
        size = (size * self.size_mult).max(1e-4);

        LiveParticle {
            pos,
            vel,
            rot_z,
            ang_vel_z,
            base_size: size,
            size,
            base_alpha: alpha,
            alpha,
            base_color: color,
            color,
            age: 0.0,
            lifetime,
            seed: rng.f01(),
            frame_seed: rng.next_u64() as usize,
        }
    }
}

fn parse_emitters(entries: &[ParticleEntry]) -> Vec<EmitterKind> {
    let mut out = Vec::new();
    for e in entries {
        let origin = e.get_vec3("origin").unwrap_or([0.0; 3]);
        let directions = e.get_vec3("directions").unwrap_or([1.0, 1.0, 0.0]);
        let dist_min = e.get_vec3("distancemin").unwrap_or([0.0; 3]);
        let dist_max = e.get_vec3("distancemax").unwrap_or([256.0, 256.0, 0.0]);
        let rate = e.get_f32("rate").unwrap_or(10.0).max(0.0);
        let instantaneous = e.get_f32("instantaneous").unwrap_or(0.0).max(0.0) as u32;
        if e.name.eq_ignore_ascii_case("boxrandom") {
            out.push(EmitterKind::BoxRandom {
                origin,
                directions,
                dist_min,
                dist_max,
                rate,
                instantaneous,
            });
        } else {
            out.push(EmitterKind::SphereRandom {
                origin,
                directions,
                dist_min,
                dist_max,
                rate,
                instantaneous,
            });
        }
    }
    out
}

fn parse_renderer(entries: &[ParticleEntry]) -> RendererKind {
    for r in entries {
        if r.name.eq_ignore_ascii_case("spritetrail") {
            let length = r.get_f32("length").unwrap_or(0.01).max(0.0001);
            let min_length = r.get_f32("minlength").unwrap_or(0.0).max(0.0);
            let max_length = r.get_f32("maxlength").unwrap_or(100.0).max(1.0);
            return RendererKind::SpriteTrail {
                length,
                min_length,
                max_length,
            };
        }
    }
    RendererKind::Sprite
}

fn sprite_frame_to_uv_rect(frame: &TexSpriteFrame, tex_w: f32, tex_h: f32) -> [f32; 4] {
    let u0 = (frame.x / tex_w).clamp(0.0, 1.0);
    let v0 = (frame.y / tex_h).clamp(0.0, 1.0);
    let w = (frame.width.abs().max(frame.width_y.abs()) / tex_w).clamp(1e-4, 1.0);
    let h = (frame.height.abs().max(frame.height_x.abs()) / tex_h).clamp(1e-4, 1.0);
    [u0, v0, (u0 + w).min(1.0), (v0 + h).min(1.0)]
}

fn particle_blend_state(blending: Option<&str>) -> wgpu::BlendState {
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
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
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
