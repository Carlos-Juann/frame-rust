//! GPU side of Shadertoy-style shader wallpapers.
//!
//! The GLSL -> WGSL translation and the input packing live in [`crate::shadertoy_glsl`]; this
//! module turns the translated module into a `wgpu` render pipeline that draws one fullscreen
//! triangle per monitor.

use crate::context::GpuContext;
use crate::error::{RenderError, Result};
use crate::shadertoy_glsl::{
    FRAGMENT_ENTRY, ShadertoyInputs, UNIFORM_BYTES, VERTEX_ENTRY, compile_to_full_wgsl,
};

/// A compiled shader wallpaper, shareable across every monitor surface.
pub struct ShadertoyRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    target_format: wgpu::TextureFormat,
}

impl ShadertoyRenderer {
    /// Compiles `source` (the user's `mainImage` code) into a pipeline for `target_format`.
    ///
    /// # Errors
    /// Returns [`RenderError::ShaderCompile`] with the translator's message, which already
    /// carries line numbers relative to the user's file.
    pub fn new(gpu: &GpuContext, source: &str, target_format: wgpu::TextureFormat) -> Result<Self> {
        let wgsl =
            compile_to_full_wgsl(source).map_err(|e| RenderError::ShaderCompile(e.to_string()))?;
        let device = gpu.device();

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadertoy-wallpaper-shader"),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadertoy-wallpaper-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadertoy-wallpaper-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadertoy-wallpaper-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(VERTEX_ENTRY),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(FRAGMENT_ENTRY),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadertoy-wallpaper-inputs"),
            size: UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadertoy-wallpaper-bg"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        Ok(Self {
            pipeline,
            uniform_buffer,
            bind_group,
            target_format,
        })
    }

    /// Swapchain format this pipeline was built for.
    #[must_use]
    pub const fn target_format(&self) -> wgpu::TextureFormat {
        self.target_format
    }

    /// Draws one frame into `view`.
    ///
    /// The inputs are written right before the submit, so a single renderer can serve several
    /// monitors back to back with different `resolution` / `mouse` values.
    pub fn render_to_view(
        &self,
        gpu: &GpuContext,
        view: &wgpu::TextureView,
        inputs: &ShadertoyInputs,
    ) {
        gpu.queue()
            .write_buffer(&self.uniform_buffer, 0, &inputs.to_bytes());

        let mut encoder = gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("shadertoy-wallpaper-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadertoy-wallpaper-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::DontCare(
                            // SAFETY: the fullscreen triangle overwrites every pixel of the target.
                            unsafe { wgpu::LoadOpDontCare::enabled() },
                        ),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue().submit(std::iter::once(encoder.finish()));
    }
}
