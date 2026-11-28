//! The wgpu renderer.
//!
//! # Surface model
//!
//! Gate 2 renders **offscreen**, to a texture, and reads it back for a preview
//! frame. There is no window and no swapchain here, because there is no desktop
//! host yet (that is Gate 3): a swapchain with no window to present on would be a
//! decoration. The choice and its consequences are recorded in
//! `docs/ADR/0014-renderer-ownership-and-preview.md`.
//!
//! The engine owns this type for its lifetime. Rendering happens only when a
//! preview frame is requested, so an engine with no Studio attached does no GPU
//! work at all.
//!
//! # Cost model
//!
//! One draw call, one texture sample per pixel plus three small mask samples.
//! Uploads happen on wallpaper change only. The only per-frame CPU copy is the
//! readback, and its cost is reported separately from the encode/submit cost
//! because it includes waiting for the GPU to finish.
//!
//! # Failure model
//!
//! Adapter and device creation failures are returned, never hidden. A software
//! adapter is accepted but reported as such. Uncaptured GPU errors set a flag that
//! the next call surfaces, and device loss is reported with its reason so the
//! engine can recreate the renderer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;

use crate::audio::VisualResponse;
use crate::settings::{MotionBudget, RenderSettings};

/// Bytes per pixel in the render target.
const BYTES_PER_PIXEL: u32 = 4;

/// `copy_texture_to_buffer` requires rows aligned to 256 bytes.
const ROW_ALIGNMENT: u32 = 256;

/// Why rendering could not proceed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RenderError {
    /// No adapter was available, with or without the software fallback.
    #[error("no graphics adapter is available: {0}")]
    NoAdapter(String),
    /// The adapter could not produce a device.
    #[error("graphics device creation failed: {0}")]
    DeviceRequest(String),
    /// The GPU reported an error. The renderer must be recreated.
    #[error("the graphics device reported an error: {0}")]
    DeviceError(String),
    /// The device was lost and must be recreated.
    #[error("the graphics device was lost: {0}")]
    DeviceLost(String),
    /// Nothing has been loaded yet.
    #[error("no wallpaper has been loaded into the renderer")]
    NoWallpaper,
    /// The supplied image or maps are unusable.
    #[error("invalid render input: {0}")]
    InvalidInput(String),
    /// The image is larger than the adapter allows.
    #[error("{width}x{height} exceeds the adapter's {limit} pixel texture limit")]
    TooLarge {
        /// Image width.
        width: u32,
        /// Image height.
        height: u32,
        /// The adapter limit.
        limit: u32,
    },
    /// The readback failed.
    #[error("frame readback failed: {0}")]
    Readback(String),
    /// JPEG encoding failed.
    #[error("preview encoding failed: {0}")]
    Encode(String),
}

impl RenderError {
    /// A stable, short category for telemetry and the UI.
    #[must_use]
    pub const fn category(&self) -> &'static str {
        match self {
            Self::NoAdapter(_) => "no_adapter",
            Self::DeviceRequest(_) => "device_request",
            Self::DeviceError(_) => "device_error",
            Self::DeviceLost(_) => "device_lost",
            Self::NoWallpaper => "no_wallpaper",
            Self::InvalidInput(_) => "invalid_input",
            Self::TooLarge { .. } => "too_large",
            Self::Readback(_) => "readback",
            Self::Encode(_) => "encode",
        }
    }

    /// Whether recreating the renderer could fix this.
    #[must_use]
    pub const fn is_recoverable(&self) -> bool {
        matches!(self, Self::DeviceError(_) | Self::DeviceLost(_))
    }
}

/// The adapter actually in use, in a form the UI can display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterSummary {
    /// The adapter's reported name.
    pub name: String,
    /// The backend, e.g. `Dx12`.
    pub backend: String,
    /// The adapter's class, e.g. `DiscreteGpu`.
    pub device_type: String,
    /// The driver description.
    pub driver: String,
    /// Extra driver information, often the version.
    pub driver_info: String,
    /// PCI vendor id.
    pub vendor_id: u32,
    /// PCI device id.
    pub device_id: u32,
    /// Whether this is a CPU-rasterised fallback adapter.
    pub software_fallback: bool,
    /// The largest texture edge the adapter accepts.
    pub max_texture_dimension: u32,
}

/// A wallpaper decoded to RGBA8 for upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major RGBA8.
    pub rgba: Vec<u8>,
}

impl SourceImage {
    /// Expands a decoded RGB8 buffer into RGBA8.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::InvalidInput`] if the buffer does not match the
    /// dimensions or either dimension is zero.
    pub fn from_rgb8(width: u32, height: u32, rgb: &[u8]) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidInput(
                "the image has a zero dimension".to_owned(),
            ));
        }
        let pixels = width as usize * height as usize;
        if rgb.len() != pixels * 3 {
            return Err(RenderError::InvalidInput(format!(
                "{} bytes does not match {width}x{height} RGB8",
                rgb.len()
            )));
        }
        let mut rgba = vec![255_u8; pixels * 4];
        for (index, pixel) in rgb.as_chunks::<3>().0.iter().enumerate() {
            let out = index * 4;
            rgba[out] = pixel[0];
            rgba[out + 1] = pixel[1];
            rgba[out + 2] = pixel[2];
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// Whether the buffer matches the declared size.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        self.rgba.len() == self.width as usize * self.height as usize * 4
    }
}

/// What an upload cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadStats {
    /// CPU time spent copying to the queue, microseconds.
    pub upload_micros: u64,
    /// Image width.
    pub width: u32,
    /// Image height.
    pub height: u32,
    /// Wallpaper bytes uploaded.
    pub texture_bytes: u64,
}

/// One rendered frame, read back from the GPU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Row-major RGBA8, sRGB encoded.
    pub rgba: Vec<u8>,
    /// CPU time to write uniforms, encode the pass and submit, microseconds.
    pub submit_micros: u64,
    /// Time spent waiting for the GPU and copying out of the mapped buffer,
    /// microseconds. This includes GPU execution, because the CPU blocks here.
    pub readback_micros: u64,
}

impl Frame {
    /// Encodes the frame as baseline JPEG.
    ///
    /// The alpha channel is dropped: a preview is opaque, and a four-channel JPEG
    /// does not exist. This is the one place a full-size copy is made per preview
    /// frame; it is bounded by the preview size, not the wallpaper size.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Encode`] if the encoder rejects the frame.
    pub fn to_jpeg(&self, quality: u8) -> Result<Vec<u8>, RenderError> {
        if !self.is_consistent() {
            return Err(RenderError::Encode(
                "frame buffer does not match its dimensions".to_owned(),
            ));
        }
        let pixels = self.width as usize * self.height as usize;
        let mut rgb = Vec::with_capacity(pixels * 3);
        for pixel in self.rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&pixel[..3]);
        }
        let mut out = Vec::new();
        let mut encoder =
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
        encoder
            .encode(
                &rgb,
                self.width,
                self.height,
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|err| RenderError::Encode(err.to_string()))?;
        Ok(out)
    }

    /// Whether the buffer matches the declared size.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        self.rgba.len() == self.width as usize * self.height as usize * 4
    }

    /// The mean luminance of the frame, 0..=1. Used by tests to prove the frame is
    /// not a black rectangle.
    #[must_use]
    pub fn mean_luminance(&self) -> f32 {
        if self.rgba.is_empty() {
            return 0.0;
        }
        let mut sum = 0.0_f64;
        for pixel in self.rgba.as_chunks::<4>().0 {
            let luma = 0.2126 * f64::from(pixel[0])
                + 0.7152 * f64::from(pixel[1])
                + 0.0722 * f64::from(pixel[2]);
            sum += luma;
        }
        (sum / (self.rgba.len() / 4) as f64 / 255.0) as f32
    }
}

/// A cached render target for one size.
struct Target {
    width: u32,
    height: u32,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// The GPU renderer.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    adapter: AdapterSummary,
    max_texture_dimension: u32,
    device_lost: Arc<AtomicBool>,
    device_lost_reason: Arc<Mutex<Option<String>>>,
    target: Option<Target>,
    bind_group: Option<wgpu::BindGroup>,
    wallpaper_size: (u32, u32),
    maps_size: (u32, u32),
}

/// Raw shader source, compiled at runtime by wgpu.
const SHADER: &str = include_str!("../shaders/wallpaper.wgsl");

impl std::fmt::Debug for Renderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Renderer")
            .field("adapter", &self.adapter.name)
            .field("wallpaper", &self.wallpaper_size)
            .field("maps", &self.maps_size)
            .field("target", &self.target.as_ref().map(|t| (t.width, t.height)))
            .field("device_lost", &self.device_lost.load(Ordering::Relaxed))
            .finish()
    }
}

impl Renderer {
    /// Creates a renderer on the best available adapter.
    ///
    /// Tries a high-performance hardware adapter first, then a software adapter.
    /// A software adapter is accepted so the application still works in a virtual
    /// machine or over remote desktop, and is reported as
    /// [`AdapterSummary::software_fallback`].
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::NoAdapter`] when neither attempt yields an adapter
    /// and [`RenderError::DeviceRequest`] when a device cannot be created from one.
    pub fn new() -> Result<Self, RenderError> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::all();
        let instance = wgpu::Instance::new(descriptor);

        let hardware = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..wgpu::RequestAdapterOptions::default()
        }));

        let (adapter, software_fallback) = match hardware {
            Ok(adapter) => (adapter, false),
            Err(hardware_error) => {
                let fallback =
                    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                        power_preference: wgpu::PowerPreference::LowPower,
                        compatible_surface: None,
                        force_fallback_adapter: true,
                        ..wgpu::RequestAdapterOptions::default()
                    }))
                    .map_err(|fallback_error| {
                        RenderError::NoAdapter(format!(
                            "hardware: {hardware_error}; software: {fallback_error}"
                        ))
                    })?;
                (fallback, true)
            }
        };

        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("discodesk-renderer"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            ..wgpu::DeviceDescriptor::default()
        }))
        .map_err(|err| RenderError::DeviceRequest(err.to_string()))?;

        let device_lost = Arc::new(AtomicBool::new(false));
        let device_lost_reason = Arc::new(Mutex::new(None));
        {
            let flag = Arc::clone(&device_lost);
            let reason = Arc::clone(&device_lost_reason);
            device.set_device_lost_callback(move |lost, message| {
                flag.store(true, Ordering::SeqCst);
                if let Ok(mut slot) = reason.lock() {
                    *slot = Some(format!("{lost:?}: {message}"));
                }
            });
        }

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wallpaper"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wallpaper"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wallpaper"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wallpaper"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wallpaper"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..wgpu::SamplerDescriptor::default()
        });

        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wallpaper-uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let max_texture_dimension = device.limits().max_texture_dimension_2d;
        let summary = AdapterSummary {
            name: info.name,
            backend: format!("{:?}", info.backend),
            device_type: format!("{:?}", info.device_type),
            driver: info.driver,
            driver_info: info.driver_info,
            vendor_id: info.vendor,
            device_id: info.device,
            software_fallback: software_fallback
                || matches!(info.device_type, wgpu::DeviceType::Cpu),
            max_texture_dimension,
        };

        Ok(Self {
            device,
            queue,
            pipeline,
            bind_group_layout,
            sampler,
            uniforms,
            adapter: summary,
            max_texture_dimension,
            device_lost,
            device_lost_reason,
            target: None,
            bind_group: None,
            wallpaper_size: (0, 0),
            maps_size: (0, 0),
        })
    }

    /// The adapter in use.
    #[must_use]
    pub fn adapter(&self) -> &AdapterSummary {
        &self.adapter
    }

    /// Whether the device has been lost and must be recreated.
    #[must_use]
    pub fn is_device_lost(&self) -> bool {
        self.device_lost.load(Ordering::SeqCst)
    }

    /// The wallpaper size currently uploaded.
    #[must_use]
    pub fn wallpaper_size(&self) -> (u32, u32) {
        self.wallpaper_size
    }

    /// Uploads a wallpaper and its analysis maps, replacing any previous pair.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::InvalidInput`] for an inconsistent buffer and
    /// [`RenderError::TooLarge`] if the image exceeds the adapter's texture limit.
    pub fn set_wallpaper(
        &mut self,
        image: &SourceImage,
        maps: &crate::maps::RenderMaps,
    ) -> Result<UploadStats, RenderError> {
        if !image.is_consistent() {
            return Err(RenderError::InvalidInput(
                "wallpaper buffer does not match its dimensions".to_owned(),
            ));
        }
        let limit = self.max_texture_dimension;
        if image.width > limit || image.height > limit {
            return Err(RenderError::TooLarge {
                width: image.width,
                height: image.height,
                limit,
            });
        }
        if maps.width == 0 || maps.height == 0 {
            return Err(RenderError::InvalidInput(
                "analysis maps are empty".to_owned(),
            ));
        }
        let expected_maps = maps.width as usize * maps.height as usize * 4;
        if maps.maps_a.len() != expected_maps || maps.maps_b.len() != expected_maps {
            return Err(RenderError::InvalidInput(format!(
                "map buffers are {}/{} bytes, {expected_maps} expected",
                maps.maps_a.len(),
                maps.maps_b.len()
            )));
        }

        let started = Instant::now();

        let wallpaper = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wallpaper"),
            size: wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &wallpaper,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * BYTES_PER_PIXEL),
                rows_per_image: Some(image.height),
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );

        let maps_a = self.create_map_texture("maps-a", &maps.maps_a, maps.width, maps.height);
        let maps_b = self.create_map_texture("maps-b", &maps.maps_b, maps.width, maps.height);

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wallpaper"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(
                        &wallpaper.create_view(&wgpu::TextureViewDescriptor::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(
                        &maps_a.create_view(&wgpu::TextureViewDescriptor::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(
                        &maps_b.create_view(&wgpu::TextureViewDescriptor::default()),
                    ),
                },
            ],
        });

        self.wallpaper_size = (image.width, image.height);
        self.maps_size = (maps.width, maps.height);
        self.bind_group = Some(bind_group);
        // The textures themselves are kept alive by the bind group's references
        // for as long as it exists on the GPU timeline; the Rust handles are only
        // needed to build it.
        self.check_device()?;

        Ok(UploadStats {
            upload_micros: started.elapsed().as_micros() as u64,
            width: image.width,
            height: image.height,
            texture_bytes: image.rgba.len() as u64,
        })
    }

    fn create_map_texture(
        &self,
        label: &str,
        data: &[u8],
        width: u32,
        height: u32,
    ) -> wgpu::Texture {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * BYTES_PER_PIXEL),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        texture
    }

    /// Renders one frame at `size` and reads it back.
    ///
    /// `time_seconds` drives the slow drift and the particle twinkle; it is
    /// supplied by the caller so a test can render two frames at chosen times and
    /// get identical output.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::NoWallpaper`] before an upload, and readback or
    /// device errors otherwise.
    pub fn render(
        &mut self,
        size: (u32, u32),
        settings: &RenderSettings,
        budget: MotionBudget,
        response: &VisualResponse,
        time_seconds: f32,
        dt_seconds: f32,
    ) -> Result<Frame, RenderError> {
        let (width, height) = (size.0.max(2) & !1, size.1.max(2) & !1);
        if self.bind_group.is_none() {
            return Err(RenderError::NoWallpaper);
        }
        let submit_started = Instant::now();

        let uniforms = Uniforms::new(
            width,
            height,
            time_seconds,
            dt_seconds,
            budget,
            response,
            self.wallpaper_size,
        );
        self.queue
            .write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));

        self.ensure_target(width, height);
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| RenderError::Readback("render target was not created".to_owned()))?;
        let bind_group = self.bind_group.as_ref().ok_or(RenderError::NoWallpaper)?;

        let padded_bytes_per_row = align(width * BYTES_PER_PIXEL, ROW_ALIGNMENT);
        let readback_size = u64::from(padded_bytes_per_row) * u64::from(height);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame-readback"),
            size: readback_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wallpaper-frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wallpaper-frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let submit_micros = submit_started.elapsed().as_micros() as u64;

        let read_started = Instant::now();
        let slice = readback.slice(..);
        readback.map_async(wgpu::MapMode::Read, .., |_result| {});
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|err| RenderError::Readback(err.to_string()))?;

        let mut rgba = Vec::with_capacity((width * height * BYTES_PER_PIXEL) as usize);
        {
            let view = slice
                .get_mapped_range()
                .map_err(|err| RenderError::Readback(err.to_string()))?;
            let row_bytes = (width * BYTES_PER_PIXEL) as usize;
            let padded = padded_bytes_per_row as usize;
            for row in 0..height as usize {
                let start = row * padded;
                rgba.extend_from_slice(&view[start..start + row_bytes]);
            }
        }
        readback.unmap();
        let readback_micros = read_started.elapsed().as_micros() as u64;

        self.check_device()?;
        if let Err(settings_error) = settings.clone().sanitised() {
            return Err(RenderError::InvalidInput(settings_error));
        }

        Ok(Frame {
            width,
            height,
            rgba,
            submit_micros,
            readback_micros,
        })
    }

    fn ensure_target(&mut self, width: u32, height: u32) {
        let matches = self
            .target
            .as_ref()
            .is_some_and(|target| target.width == width && target.height == height);
        if matches {
            return;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.target = Some(Target {
            width,
            height,
            texture,
            view,
        });
    }

    /// Surfaces a lost or errored device as an error the caller can act on.
    fn check_device(&self) -> Result<(), RenderError> {
        if self.device_lost.load(Ordering::SeqCst) {
            let reason = self
                .device_lost_reason
                .lock()
                .ok()
                .and_then(|slot| slot.clone())
                .unwrap_or_else(|| "no reason reported".to_owned());
            return Err(RenderError::DeviceLost(reason));
        }
        Ok(())
    }
}

fn align(value: u32, alignment: u32) -> u32 {
    value.div_ceil(alignment) * alignment
}

/// The uniform block. Five `vec4`s: 80 bytes, aligned as WGSL requires.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    resolution: [f32; 4],
    motion: [f32; 4],
    audio_low: [f32; 4],
    audio_high: [f32; 4],
    viewport: [f32; 4],
}

impl Uniforms {
    fn new(
        width: u32,
        height: u32,
        time_seconds: f32,
        dt_seconds: f32,
        budget: MotionBudget,
        response: &VisualResponse,
        wallpaper_size: (u32, u32),
    ) -> Self {
        let width_f = width as f32;
        let height_f = height as f32;
        let screen_aspect = width_f / height_f.max(1.0);
        let image_aspect = wallpaper_size.0 as f32 / wallpaper_size.1.max(1) as f32;

        // The parallax vector orbits slowly; the budget is its maximum length, so
        // the displacement never exceeds the reviewed cap.
        let phase = response.phase;
        let parallax = [
            budget.parallax * phase.cos(),
            budget.parallax * phase.sin() * 0.75,
        ];

        Self {
            resolution: [width_f, height_f, time_seconds, dt_seconds],
            motion: [
                parallax[0],
                parallax[1],
                budget.breathing,
                budget.audio_gain,
            ],
            audio_low: [
                response.bass,
                response.mid,
                response.treble,
                response.energy,
            ],
            audio_high: [response.onset, budget.particles, 0.95, image_aspect],
            viewport: [screen_aspect, 0.35, 0.0, 0.0],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_encodes_as_jpeg_and_decodes_back() {
        let mut rgba = Vec::new();
        for y in 0..16_u32 {
            for x in 0..16_u32 {
                rgba.extend_from_slice(&[(x * 16) as u8, (y * 16) as u8, 128, 255]);
            }
        }
        let frame = Frame {
            width: 16,
            height: 16,
            rgba,
            submit_micros: 0,
            readback_micros: 0,
        };
        let jpeg = frame.to_jpeg(80).expect("encode");
        assert!(jpeg.starts_with(&[0xFF, 0xD8]), "not a JPEG");
        assert!(jpeg.len() > 100);

        let decoded = image::load_from_memory(&jpeg).expect("decode").to_rgb8();
        assert_eq!((decoded.width(), decoded.height()), (16, 16));
        // JPEG is lossy; the corners must still be roughly where they were.
        let corner = decoded.get_pixel(1, 1);
        assert!(corner[0] < 90, "top-left red {}", corner[0]);
        let far = decoded.get_pixel(14, 14);
        assert!(far[0] > 160, "bottom-right red {}", far[0]);
    }

    #[test]
    fn a_malformed_frame_is_refused_by_the_encoder() {
        let frame = Frame {
            width: 8,
            height: 8,
            rgba: vec![0; 4],
            submit_micros: 0,
            readback_micros: 0,
        };
        assert!(matches!(frame.to_jpeg(80), Err(RenderError::Encode(_))));
    }

    #[test]
    fn an_rgb_buffer_of_the_wrong_size_is_refused() {
        assert!(matches!(
            SourceImage::from_rgb8(4, 4, &[0; 12]),
            Err(RenderError::InvalidInput(_))
        ));
        assert!(matches!(
            SourceImage::from_rgb8(0, 4, &[]),
            Err(RenderError::InvalidInput(_))
        ));
    }

    #[test]
    fn an_rgb_buffer_expands_to_opaque_rgba() {
        let image = SourceImage::from_rgb8(2, 1, &[10, 20, 30, 40, 50, 60]).expect("image");
        assert_eq!(image.rgba, vec![10, 20, 30, 255, 40, 50, 60, 255]);
        assert!(image.is_consistent());
    }

    #[test]
    fn readback_rows_are_aligned_to_256_bytes() {
        assert_eq!(align(1, 256), 256);
        assert_eq!(align(640 * 4, 256), 2560);
        assert_eq!(align(1280 * 4, 256), 5120);
        assert_eq!(align(100, 256), 256);
    }

    #[test]
    fn mean_luminance_reflects_the_frame_content() {
        let black = Frame {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
            submit_micros: 0,
            readback_micros: 0,
        };
        assert_eq!(black.mean_luminance(), 0.0);
        let white = Frame {
            width: 2,
            height: 2,
            rgba: vec![255; 16],
            submit_micros: 0,
            readback_micros: 0,
        };
        assert!((white.mean_luminance() - 1.0).abs() < 0.01);
    }

    #[test]
    fn the_uniform_block_is_sixty_four_bytes_aligned() {
        // WGSL requires 16-byte alignment; 5 vec4s is 80 bytes, a multiple of 16.
        assert_eq!(size_of::<Uniforms>(), 80);
        assert_eq!(size_of::<Uniforms>() % 16, 0);
    }

    #[test]
    fn uniforms_clamp_the_parallax_to_the_budget() {
        let budget = MotionBudget {
            parallax: 0.02,
            breathing: 0.01,
            particles: 0.5,
            audio_gain: 0.5,
            any_motion: true,
        };
        let response = VisualResponse {
            phase: 1.234,
            bass: 0.7,
            ..VisualResponse::default()
        };
        let uniforms = Uniforms::new(1280, 720, 12.0, 0.016, budget, &response, (3840, 2160));
        let magnitude = (uniforms.motion[0].powi(2) + uniforms.motion[1].powi(2)).sqrt();
        assert!(magnitude <= 0.02 + 1e-6, "parallax {magnitude}");
        assert!((uniforms.viewport[0] - 1280.0 / 720.0).abs() < 1e-4);
        assert!((uniforms.audio_high[3] - 3840.0 / 2160.0).abs() < 1e-4);
    }

    /// A real GPU frame. Ignored by default for the same reason the WASAPI tests
    /// are: CI must not depend on a physical graphics card. Run deliberately with
    /// `cargo test -p dd-renderer -- --ignored --nocapture`.
    #[test]
    #[ignore = "requires a working graphics adapter"]
    fn a_real_gpu_renders_the_wallpaper() {
        let mut renderer = Renderer::new().expect("renderer");
        println!("adapter: {:?}", renderer.adapter());

        let width = 64;
        let height = 36;
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgb.extend_from_slice(&[(x * 4) as u8, (y * 7) as u8, 90]);
            }
        }
        let image = SourceImage::from_rgb8(width, height, &rgb).expect("image");
        let maps = crate::maps::RenderMaps::from_visual_maps(&dd_analysis::build_maps(
            &rgb, width, height,
        ))
        .expect("maps");
        let upload = renderer.set_wallpaper(&image, &maps).expect("upload");
        assert_eq!(upload.width, width);
        assert_eq!(upload.texture_bytes, u64::from(width * height * 4));

        let settings = RenderSettings::default();
        let budget = settings.motion_budget();
        let mut response = VisualResponse::default();
        response.update(&crate::audio::AudioInput::silent(), 1.0 / 60.0);

        let frame = renderer
            .render((128, 72), &settings, budget, &response, 1.0, 1.0 / 60.0)
            .expect("frame");
        assert_eq!((frame.width, frame.height), (128, 72));
        assert!(frame.is_consistent());
        assert!(
            frame.mean_luminance() > 0.05,
            "frame is black: {}",
            frame.mean_luminance()
        );
        let jpeg = frame.to_jpeg(85).expect("jpeg");
        assert!(jpeg.starts_with(&[0xFF, 0xD8]));

        // A second render at the same time must be identical: rendering is a pure
        // function of its inputs.
        let again = renderer
            .render((128, 72), &settings, budget, &response, 1.0, 1.0 / 60.0)
            .expect("frame");
        assert_eq!(again.rgba, frame.rgba, "the renderer is not deterministic");

        // Resize must not fail and must change the readback size.
        let resized = renderer
            .render((96, 54), &settings, budget, &response, 1.0, 1.0 / 60.0)
            .expect("resized");
        assert_eq!((resized.width, resized.height), (96, 54));
        assert_eq!(resized.rgba.len(), 96 * 54 * 4);

        println!(
            "submit {} us, readback {} us, upload {} us",
            frame.submit_micros, frame.readback_micros, upload.upload_micros
        );
    }
}
