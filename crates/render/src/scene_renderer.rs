//! Stage S2 static layered Wallpaper Engine scene renderer backed by `wgpu` and
//! `we_shader` (clean-room WE shader -> GLSL 450 -> `naga` -> WGSL translation).
//!
//! Supports both deterministic off-screen PNG rendering (`render_to_png`) for visual
//! parity verification and live multi-monitor swapchain presentation (`SceneMonitorSurface`).

use std::collections::{BTreeMap, HashMap};
use std::mem::size_of;
use std::path::Path;
use std::sync::Arc;

use frame_pkg::TexFile;
use frame_scene::{
    DynamicValue, MaterialDefinition, MaterialPass, ModelDefinition, SceneDocument, SceneObject,
    SceneObjectKind, parse_vec2_str, parse_vec3_str,
};
use serde_json::Value;

use crate::assets::SceneAssetSource;
use crate::context::GpuContext;
use crate::error::{RenderError, Result, SurfaceAcquireFailure};
use crate::texture::GpuTexture;
use crate::we_shader::{ReflectedUniform, TranslatedShader, translate_we_shader_pair};

/// Built-in fallback clean-room WGSL sprite shader used when a scene references a shader
/// unavailable on disk (e.g., synthetic tests without a local Steam WE installation).
const FALLBACK_SPRITE_VERT_WE: &str = r#"
uniform mat4 g_ModelViewProjectionMatrix;
attribute vec3 a_Position;
attribute vec2 a_TexCoord;
varying vec2 v_TexCoord;

void main() {
    gl_Position = mul(vec4(a_Position, 1.0), g_ModelViewProjectionMatrix);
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

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SceneVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    normal: [f32; 3],
    color: [f32; 4],
}

impl SceneVertex {
    fn build_attributes(attr_locations: &BTreeMap<String, u32>) -> Vec<wgpu::VertexAttribute> {
        let mut attrs = Vec::with_capacity(attr_locations.len().max(2));
        for (name, &loc) in attr_locations {
            let (format, offset) = match name.as_str() {
                "a_Position" => (wgpu::VertexFormat::Float32x3, 0),
                "a_TexCoord" => (wgpu::VertexFormat::Float32x2, 12),
                "a_Normal" => (wgpu::VertexFormat::Float32x3, 20),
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
    /// Number of layers that fell back to the built-in sprite shader (e.g., WE assets missing).
    pub fallback_shaders_used: usize,
}

struct PreparedLayer {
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
    fullscreen: bool,
    vertex_buffer: wgpu::Buffer,
    pipeline: Arc<wgpu::RenderPipeline>,
    vs_meta: TranslatedShader,
    fs_meta: TranslatedShader,
    vs_ubo: Option<wgpu::Buffer>,
    fs_ubo: Option<wgpu::Buffer>,
    vs_bind_group: wgpu::BindGroup,
    fs_bind_group: wgpu::BindGroup,
    textures: Vec<Arc<GpuTexture>>,
    constant_values: BTreeMap<String, Value>,
}

/// Multi-layer static scene renderer targeting a fixed `wgpu::TextureFormat`.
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
    layers: Vec<PreparedLayer>,
    report: SceneLoadReport,
}

impl SceneRenderer {
    /// Convenience constructor for headless off-screen rendering (`Rgba8Unorm`).
    pub fn load_offscreen(gpu: &GpuContext, assets: &SceneAssetSource) -> Result<Self> {
        Self::load(gpu, assets, wgpu::TextureFormat::Rgba8Unorm)
    }

    /// Loads `scene.json`, models, materials, textures, and WE shaders from `assets` and
    /// prepares GPU pipelines/buffers for `target_format`.
    pub fn load(
        gpu: &GpuContext,
        assets: &SceneAssetSource,
        target_format: wgpu::TextureFormat,
    ) -> Result<Self> {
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
        let mut bc_textures = 0usize;
        let mut uncompressed_textures = 0usize;
        let mut we_shaders_compiled = 0usize;
        let mut fallback_shaders_used = 0usize;
        let mut skipped_layers = Vec::new();
        let mut layers = Vec::new();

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
            if obj.kind() != SceneObjectKind::ImageOrModel {
                skipped_layers.push(format!("[{idx}] {:?} (kind={:?})", obj.name, obj.kind()));
                continue;
            }

            let (model_def, mat_pass) = load_object_model_and_pass(obj, assets);
            let is_compose_model = obj.image.as_deref().is_some_and(|p| {
                let low = p.to_ascii_lowercase();
                low.contains("composelayer") || low.contains("fullscreenlayer")
            });
            let uses_rt_primary = mat_pass
                .textures
                .first()
                .and_then(|t| t.as_deref())
                .is_some_and(|t| t.starts_with("_rt_") || t.starts_with("_alias_"));
            if is_compose_model
                || uses_rt_primary
                || (obj.fullscreen == Some(true)
                    && obj.solid != Some(true)
                    && mat_pass.textures.is_empty())
            {
                skipped_layers.push(format!(
                    "[{idx}] {:?} (composition/_rt_ layer; deferred to Stage S3)",
                    obj.name
                ));
                continue;
            }
            let mut layer_textures: Vec<Arc<GpuTexture>> = Vec::new();
            for tex_slot in &mat_pass.textures {
                if let Some(tex_ref) = tex_slot {
                    if let Some(cached) = tex_cache.get(tex_ref) {
                        layer_textures.push(Arc::clone(cached));
                    } else if let Some((resolved_path, bytes)) = assets.read_texture_bytes(tex_ref)
                    {
                        match TexFile::from_bytes(&bytes)
                            .map_err(|e| RenderError::TextureUpload(e.to_string()))
                            .and_then(|tf| GpuTexture::from_tex_file(gpu, &tf, &resolved_path))
                        {
                            Ok(gpu_tex) => {
                                if gpu_tex.is_bc_compressed {
                                    bc_textures += 1;
                                } else {
                                    uncompressed_textures += 1;
                                }
                                let arc = Arc::new(gpu_tex);
                                tex_cache.insert(tex_ref.clone(), Arc::clone(&arc));
                                layer_textures.push(arc);
                            }
                            Err(err) => {
                                tracing::warn!(
                                    layer = %obj.name,
                                    texture = %tex_ref,
                                    error = %err,
                                    "failed to upload texture; substituting white fallback"
                                );
                                layer_textures.push(Arc::clone(&fallback_white));
                            }
                        }
                    } else {
                        layer_textures.push(Arc::clone(&fallback_white));
                    }
                } else {
                    layer_textures.push(Arc::clone(&fallback_white));
                }
            }
            if layer_textures.is_empty() {
                layer_textures.push(Arc::clone(&fallback_white));
            }

            let primary_tex = &layer_textures[0];
            let quad_size =
                resolve_layer_size(obj, model_def.as_ref(), primary_tex, ortho_w, ortho_h);
            let quad_verts = build_aligned_quad(
                quad_size[0],
                quad_size[1],
                obj.alignment.as_deref(),
                primary_tex.uv_scale,
            );
            let vertex_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("layer-vb-{}", obj.name)),
                size: (quad_verts.len() * size_of::<SceneVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue()
                .write_buffer(&vertex_buffer, 0, SceneVertex::slice_as_bytes(&quad_verts));

            // Translate WE shader (or fall back cleanly to built-in sprite shader).
            let (vs_meta, fs_meta, used_we_shader) = compile_pass_shader_pair(&mat_pass, assets)?;
            if used_we_shader {
                we_shaders_compiled += 1;
            } else {
                fallback_shaders_used += 1;
            }

            let (vs_layout, vs_ubo, vs_bind_group) = create_stage_bindings(
                gpu.device(),
                &vs_meta,
                wgpu::ShaderStages::VERTEX,
                &layer_textures,
                &fallback_white,
            );
            let (fs_layout, fs_ubo, fs_bind_group) = create_stage_bindings(
                gpu.device(),
                &fs_meta,
                wgpu::ShaderStages::FRAGMENT,
                &layer_textures,
                &fallback_white,
            );

            let vs_module = gpu
                .device()
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(&format!("we-vs-{}", obj.name)),
                    source: wgpu::ShaderSource::Wgsl(vs_meta.wgsl.clone().into()),
                });
            let fs_module = gpu
                .device()
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(&format!("we-fs-{}", obj.name)),
                    source: wgpu::ShaderSource::Wgsl(fs_meta.wgsl.clone().into()),
                });

            let pipeline_layout =
                gpu.device()
                    .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some(&format!("we-pl-{}", obj.name)),
                        bind_group_layouts: &[Some(&vs_layout), Some(&fs_layout)],
                        immediate_size: 0,
                    });

            let blend = blend_state_from_we(mat_pass.blending.as_deref());
            let cull_mode = match mat_pass.cullmode.as_deref() {
                Some("normal") => Some(wgpu::Face::Back),
                _ => None,
            };

            let vert_attrs = SceneVertex::build_attributes(&vs_meta.attribute_locations);
            let vert_layout = wgpu::VertexBufferLayout {
                array_stride: size_of::<SceneVertex>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &vert_attrs,
            };

            let pipeline = gpu
                .device()
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(&format!("we-rp-{}", obj.name)),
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
            let fullscreen = obj.fullscreen.unwrap_or(false);

            layers.push(PreparedLayer {
                name: obj.name.clone(),
                origin,
                scale,
                angles,
                parent_transform,
                parallax_depth,
                color,
                brightness,
                alpha,
                fullscreen,
                vertex_buffer,
                pipeline: Arc::new(pipeline),
                vs_meta,
                fs_meta,
                vs_ubo,
                fs_ubo,
                vs_bind_group,
                fs_bind_group,
                textures: layer_textures,
                constant_values: mat_pass.constantshadervalues.clone(),
            });
        }

        let report = SceneLoadReport {
            ortho_size: (ortho_w, ortho_h),
            rendered_layers: layers.len(),
            skipped_layers,
            bc_textures,
            uncompressed_textures,
            we_shaders_compiled,
            fallback_shaders_used,
        };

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
            layers,
            report,
        })
    }

    /// Returns the load summary report (rendered vs skipped layers, BC upload counts, etc.).
    #[must_use]
    pub const fn report(&self) -> &SceneLoadReport {
        &self.report
    }

    /// Returns the `wgpu::TextureFormat` this renderer's pipelines were built for.
    #[must_use]
    pub const fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Encodes and submits one full scene frame into `target_view`.
    pub fn render_to_view(
        &self,
        gpu: &GpuContext,
        target_view: &wgpu::TextureView,
        viewport_width: u32,
        viewport_height: u32,
        time_sec: f32,
        cursor_norm: Option<(f32, f32)>,
    ) {
        let vw = viewport_width.max(1) as f32;
        let vh = viewport_height.max(1) as f32;

        // Compute cover-scaled orthographic projection matching Wallpaper Engine's default
        // aspect-preserving fill behavior.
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

        // Update layer UBOs before recording the render pass.
        for layer in &self.layers {
            let model = if layer.fullscreen {
                Mat4::translate(cx, cy, 0.0)
            } else {
                let px = layer.origin[0] + parallax_dx * layer.parallax_depth[0];
                let py = layer.origin[1] + parallax_dy * layer.parallax_depth[1];
                let local = Mat4::mul(
                    Mat4::translate(px, py, layer.origin[2]),
                    Mat4::mul(
                        Mat4::rotate_euler_xyz(layer.angles[0], layer.angles[1], layer.angles[2]),
                        Mat4::scale(layer.scale[0], layer.scale[1], layer.scale[2]),
                    ),
                );
                Mat4::mul(layer.parent_transform, local)
            };
            let mvp = Mat4::mul(vp, model);
            let ctx = UniformEvalContext {
                mvp,
                model,
                vp,
                color: layer.color,
                brightness: layer.brightness,
                alpha: layer.alpha,
                time_sec,
                viewport: [vw, vh],
                pointer: [mouse_x, 1.0 - mouse_y],
                textures: &layer.textures,
                constants: &layer.constant_values,
            };

            if let Some(ubo) = &layer.vs_ubo {
                let bytes = pack_uniform_buffer(
                    &layer.vs_meta.uniforms,
                    layer.vs_meta.uniform_buffer_size,
                    &ctx,
                );
                gpu.queue().write_buffer(ubo, 0, &bytes);
            }
            if let Some(ubo) = &layer.fs_ubo {
                let bytes = pack_uniform_buffer(
                    &layer.fs_meta.uniforms,
                    layer.fs_meta.uniform_buffer_size,
                    &ctx,
                );
                gpu.queue().write_buffer(ubo, 0, &bytes);
            }
        }

        {
            let load_op = if self.clear_enabled {
                wgpu::LoadOp::Clear(self.clear_color)
            } else {
                wgpu::LoadOp::Load
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene-main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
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

            for layer in &self.layers {
                pass.set_pipeline(&layer.pipeline);
                pass.set_bind_group(0, &layer.vs_bind_group, &[]);
                pass.set_bind_group(1, &layer.fs_bind_group, &[]);
                pass.set_vertex_buffer(0, layer.vertex_buffer.slice(..));
                pass.draw(0..6, 0..1);
            }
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

struct UniformEvalContext<'a> {
    mvp: Mat4,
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
}

fn pack_uniform_buffer(
    uniforms: &[ReflectedUniform],
    total_size: u32,
    ctx: &UniformEvalContext<'_>,
) -> Vec<u8> {
    let buf_len = (total_size as usize).max(16);
    let mut buf = vec![0u8; buf_len];

    for u in uniforms {
        let off = u.offset as usize;
        if off >= buf.len() {
            continue;
        }
        match u.name.as_str() {
            "g_ModelViewProjectionMatrix" => write_bytes(&mut buf, off, ctx.mvp.as_bytes()),
            "g_ModelMatrix" | "g_AltModelMatrix" => {
                write_bytes(&mut buf, off, ctx.model.as_bytes())
            }
            "g_ViewProjectionMatrix" | "g_AltViewProjectionMatrix" => {
                write_bytes(&mut buf, off, ctx.vp.as_bytes())
            }
            "g_Texture0Rotation" => write_f32s(&mut buf, off, &[1.0, 0.0, 0.0, 1.0]),
            "g_Texture0Translation" => write_f32s(&mut buf, off, &[0.0, 0.0]),
            "g_Color4" => write_f32s(
                &mut buf,
                off,
                &[
                    ctx.color[0] * ctx.brightness,
                    ctx.color[1] * ctx.brightness,
                    ctx.color[2] * ctx.brightness,
                    ctx.alpha,
                ],
            ),
            "g_Brightness" => write_f32s(&mut buf, off, &[ctx.brightness]),
            "g_UserAlpha" => write_f32s(&mut buf, off, &[ctx.alpha]),
            "g_Time" => write_f32s(&mut buf, off, &[ctx.time_sec]),
            "g_Screen" => write_f32s(
                &mut buf,
                off,
                &[
                    ctx.viewport[0],
                    ctx.viewport[1],
                    ctx.viewport[0] / ctx.viewport[1].max(1.0),
                ],
            ),
            "g_PointerPosition" => write_f32s(&mut buf, off, &ctx.pointer),
            name if name.starts_with("g_Texture") && name.ends_with("Resolution") => {
                let slot = name
                    .trim_start_matches("g_Texture")
                    .trim_end_matches("Resolution")
                    .parse::<usize>()
                    .unwrap_or(0);
                if let Some(tex) = ctx.textures.get(slot) {
                    write_f32s(&mut buf, off, &tex.we_resolution_vec4());
                }
            }
            other => {
                // Check pass `constantshadervalues` (matching either exact name or suffix after `u_`/`g_`).
                let val = ctx.constants.get(other).or_else(|| {
                    other
                        .strip_prefix("u_")
                        .or_else(|| other.strip_prefix("g_"))
                        .and_then(|s| ctx.constants.get(s))
                });
                if let Some(v) = val {
                    write_json_uniform(&mut buf, off, &u.glsl_type, v);
                }
            }
        }
    }

    buf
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

fn write_json_uniform(dst: &mut [u8], offset: usize, glsl_type: &str, val: &Value) {
    match val {
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                write_f32s(dst, offset, &[f as f32]);
            }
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
) -> Result<(TranslatedShader, TranslatedShader, bool)> {
    let mut combos: BTreeMap<String, i64> = BTreeMap::new();
    for (k, v) in &pass.combos {
        let iv = match v {
            Value::Number(n) => n.as_i64().unwrap_or(0),
            Value::Bool(b) => i64::from(*b),
            _ => 0,
        };
        combos.insert(k.clone(), iv);
    }
    // Stage S2 renders unlit static layers; ensure Stage S3/S6 combos that require
    // offscreen shadow/reflection/backbuffer render targets stay off for now.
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
                // Guard against inter-stage varying mismatches (e.g. FS expecting a varying not emitted by VS).
                let all_fs_varyings_provided = fs
                    .varying_locations
                    .keys()
                    .all(|k| vs.varying_locations.contains_key(k));
                if all_fs_varyings_provided {
                    return Ok((vs, fs, true));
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
        &BTreeMap::new(),
        |_| None,
    )
    .map_err(|e| RenderError::ShaderCompile(format!("fallback sprite shader failed: {e}")))?;
    Ok((vs, fs, false))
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

fn build_aligned_quad(
    w: f32,
    h: f32,
    alignment: Option<&str>,
    uv_scale: [f32; 2],
) -> [SceneVertex; 6] {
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

    let u1 = uv_scale[0];
    let v1 = uv_scale[1];

    // Counter-clockwise triangles; top edge (+y) samples v=0, bottom edge (-y) samples v=v1.
    let normal = [0.0, 0.0, 1.0];
    let color = [1.0, 1.0, 1.0, 1.0];
    let tl = SceneVertex {
        pos: [x0, y1, 0.0],
        uv: [0.0, 0.0],
        normal,
        color,
    };
    let tr = SceneVertex {
        pos: [x1, y1, 0.0],
        uv: [u1, 0.0],
        normal,
        color,
    };
    let br = SceneVertex {
        pos: [x1, y0, 0.0],
        uv: [u1, v1],
        normal,
        color,
    };
    let bl = SceneVertex {
        pos: [x0, y0, 0.0],
        uv: [0.0, v1],
        normal,
        color,
    };
    [tl, bl, br, tl, br, tr]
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

        // Corner pixel (2, 2) should be pure green background (0, ~200, 0).
        let corner_idx = (2 * 64 + 2) * 4;
        assert!(rgba[corner_idx] < 5);
        assert!((rgba[corner_idx + 1] as i32 - 200).abs() <= 2);
        assert!(rgba[corner_idx + 2] < 5);

        // Center pixel (32, 32) should be 50% red blended over green (~100, ~100, 0).
        let center_idx = (32 * 64 + 32) * 4;
        assert!((rgba[center_idx] as i32 - 100).abs() <= 3);
        assert!((rgba[center_idx + 1] as i32 - 100).abs() <= 3);
        assert!(rgba[center_idx + 2] < 5);
    }
}
