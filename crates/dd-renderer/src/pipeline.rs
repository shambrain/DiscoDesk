//! The wallpaper pipeline, shared by the offscreen preview and the desktop surface.
//!
//! Both rendering paths must use *the same* shader, the same vertex layout, the same
//! uniform layout and the same bind group. They differ only in the colour target they
//! draw into: an `Rgba8UnormSrgb` texture that is read back for the Studio preview, or
//! a swap chain image presented to a desktop window.
//!
//! Keeping this in one place is what stops the preview and the desktop from slowly
//! diverging into two renderers that merely look similar.

use wgpu::{
    BindGroup, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType,
    Buffer, BufferBindingType, ColorTargetState, ColorWrites, Device, FragmentState,
    MultisampleState, PipelineCompilationOptions, PipelineLayoutDescriptor, PrimitiveState,
    PrimitiveTopology, RenderPipeline, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderModuleDescriptor, ShaderSource, ShaderStages, TextureFormat,
    TextureSampleType, TextureView, TextureViewDimension, VertexState,
};

use crate::renderer::RenderError;

/// The WGSL source. Compiled once per device.
pub(crate) const SHADER: &str = include_str!("../shaders/wallpaper.wgsl");

/// The render pipeline plus the bind group layout and sampler it needs.
#[derive(Debug)]
pub(crate) struct WallpaperPipeline {
    pub pipeline: RenderPipeline,
    pub layout: BindGroupLayout,
    pub sampler: Sampler,
}

impl WallpaperPipeline {
    /// Builds the pipeline for a colour target format.
    ///
    /// The caller passes the format it will render into: `Rgba8UnormSrgb` offscreen, or
    /// whatever the surface prefers (an sRGB variant when the adapter offers one, so the
    /// shader's linear output is encoded exactly once).
    pub fn build(device: &Device, format: TextureFormat) -> Result<Self, RenderError> {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("wallpaper"),
            source: ShaderSource::Wgsl(SHADER.into()),
        });

        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("wallpaper"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                texture_entry(3),
                texture_entry(4),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("wallpaper"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("wallpaper"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                ..PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("wallpaper"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..SamplerDescriptor::default()
        });

        Ok(Self {
            pipeline,
            layout,
            sampler,
        })
    }

    /// Builds the bind group for one wallpaper and its analysis maps.
    pub fn bind_group(
        &self,
        device: &Device,
        uniforms: &Buffer,
        wallpaper: &TextureView,
        maps_a: &TextureView,
        maps_b: &TextureView,
    ) -> BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wallpaper"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(wallpaper),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(maps_a),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(maps_b),
                },
            ],
        })
    }
}

const fn texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
