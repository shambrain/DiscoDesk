//! The native dock surface.
//!
//! One wgpu device per dock thread, one swap chain, two pipelines:
//!
//! 1. the chrome (rounded panel, accent edge), and
//! 2. a 1:1 composite of the visualizer's offscreen texture.
//!
//! The visualizer itself is the same [`crate::VisualizerRenderer`] the Studio uses; the
//! dock only composes its output, so a style is never re-implemented here.

use std::mem::size_of;
use std::num::NonZeroIsize;

use bytemuck::{Pod, Zeroable};
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};

use crate::renderer::{RenderError, Renderer};
use crate::visualizer::{VisualizerInput, VisualizerRenderer, VisualizerSettings, VisualizerState};

const SHADER_CHROME: &str = include_str!("../shaders/dock_chrome.wgsl");
const SHADER_LAYER: &str = include_str!("../shaders/dock_layer.wgsl");

/// The dock panel's chrome, in the units the renderer draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockChrome {
    /// Accent colour, sRGB `0..=1`.
    pub accent: [f32; 3],
    /// Panel opacity, `0.4..=1`. With an opaque swap chain this darkens the card.
    pub opacity: f32,
    /// Corner radius in physical pixels.
    pub corner_radius: f32,
    /// Border thickness in physical pixels.
    pub border: f32,
}

impl Default for DockChrome {
    fn default() -> Self {
        Self {
            accent: [0.03, 0.85, 0.91],
            opacity: 0.94,
            corner_radius: 24.0,
            border: 1.0,
        }
    }
}

impl DockChrome {
    /// Clamps the chrome into its supported range.
    #[must_use]
    pub fn sanitised(self) -> Self {
        let accent = [
            if self.accent[0].is_finite() {
                self.accent[0].clamp(0.0, 1.0)
            } else {
                0.03
            },
            if self.accent[1].is_finite() {
                self.accent[1].clamp(0.0, 1.0)
            } else {
                0.85
            },
            if self.accent[2].is_finite() {
                self.accent[2].clamp(0.0, 1.0)
            } else {
                0.91
            },
        ];
        Self {
            accent,
            opacity: if self.opacity.is_finite() {
                self.opacity.clamp(0.4, 1.0)
            } else {
                0.94
            },
            corner_radius: if self.corner_radius.is_finite() {
                self.corner_radius.clamp(0.0, 128.0)
            } else {
                24.0
            },
            border: if self.border.is_finite() {
                self.border.clamp(0.0, 4.0)
            } else {
                1.0
            },
        }
    }
}

/// Chrome uniforms shared with `dock_chrome.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ChromeUniforms {
    resolution: [f32; 4],
    accent: [f32; 4],
    shape: [f32; 4],
}

/// Layer uniforms shared with `dock_layer.wgsl`: the inset the visualizer occupies.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LayerUniforms {
    rect: [f32; 4],
    shape: [f32; 4],
}

/// Draws the dock into a native window surface.
pub struct DockRenderer {
    gpu: Renderer,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    chrome_pipeline: wgpu::RenderPipeline,
    layer_pipeline: wgpu::RenderPipeline,
    chrome_buffer: wgpu::Buffer,
    chrome_bind: wgpu::BindGroup,
    layer_layout: wgpu::BindGroupLayout,
    layer_sampler: wgpu::Sampler,
    layer_buffer: wgpu::Buffer,
    layer_bind: Option<(u32, u32, wgpu::BindGroup)>,
    /// Frames left with a validation scope attached.
    ///
    /// `set_bind_group` with an invalid group silently invalidates the whole command
    /// buffer, which presents as a black window. The first frames therefore run inside a
    /// scope; a steady-state scope would cost a device sync per frame for no new
    /// information.
    validated_frames: u32,
    visualizer: VisualizerRenderer,
    frames: u64,
    frames_occluded: u64,
}

impl std::fmt::Debug for DockRenderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DockRenderer")
            .field("size", &(self.config.width, self.config.height))
            .field("format", &self.config.format)
            .field("frames", &self.frames)
            .field("occluded", &self.frames_occluded)
            .finish()
    }
}

impl DockRenderer {
    /// Creates a device and a surface for `hwnd`.
    ///
    /// `hwnd` must be a live window owned by this process and must outlive the renderer;
    /// the engine drops the renderer before the window.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Surface`] when the handle is rejected or the adapter cannot
    /// present to it, and [`RenderError::InvalidInput`] for a zero size.
    pub fn new(hwnd: isize, width: u32, height: u32) -> Result<Self, RenderError> {
        if hwnd == 0 {
            return Err(RenderError::InvalidInput(
                "the dock window handle is null".to_owned(),
            ));
        }
        let width = (width.max(2)) & !1;
        let height = (height.max(2)) & !1;

        let gpu = Renderer::new()?;
        let nonzero = NonZeroIsize::new(hwnd)
            .ok_or_else(|| RenderError::Surface("the window handle is zero".to_owned()))?;
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::Win32(Win32WindowHandle::new(nonzero)),
        };
        // SAFETY: the surface is 'static but the engine destroys it before the window, as
        // documented for `DesktopView`.
        let surface = unsafe { gpu.instance().create_surface_unsafe(target) }
            .map_err(|err| RenderError::Surface(err.to_string()))?;
        let capabilities = surface.get_capabilities(gpu.adapter_handle());
        if capabilities.formats.is_empty() {
            return Err(RenderError::Surface(
                "the dock surface reported no colour formats".to_owned(),
            ));
        }
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .unwrap_or(capabilities.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: capabilities
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Opaque),
            view_formats: Vec::new(),
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(gpu.device(), &config);

        // A pipeline that fails validation still submits, and the surface then stays
        // black: wgpu reports it through an error scope instead of failing the call.
        // Catching it here turns that silent failure into a reported reason.
        let validation = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);

        let chrome_shader = gpu
            .device()
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("dock-chrome"),
                source: wgpu::ShaderSource::Wgsl(SHADER_CHROME.into()),
            });
        let layer_shader = gpu
            .device()
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("dock-layer"),
                source: wgpu::ShaderSource::Wgsl(SHADER_LAYER.into()),
            });

        let chrome_layout =
            gpu.device()
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("dock-chrome"),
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
        let layer_layout =
            gpu.device()
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("dock-layer"),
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
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ],
                });

        let chrome_pipeline = create_pipeline(
            &gpu,
            &chrome_shader,
            "fs_chrome",
            &chrome_layout,
            format,
            wgpu::BlendState::ALPHA_BLENDING,
        )?;
        let layer_pipeline = create_pipeline(
            &gpu,
            &layer_shader,
            "fs_layer",
            &layer_layout,
            format,
            wgpu::BlendState::ALPHA_BLENDING,
        )?;

        let chrome_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("dock-chrome-uniforms"),
            size: size_of::<ChromeUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let chrome_bind = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dock-chrome"),
            layout: &chrome_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: chrome_buffer.as_entire_binding(),
            }],
        });
        let layer_sampler = gpu.device().create_sampler(&wgpu::SamplerDescriptor {
            label: Some("dock-layer"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let layer_buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("dock-layer-uniforms"),
            size: size_of::<LayerUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let visualizer = VisualizerRenderer::from_device(gpu.device(), gpu.queue())?;
        if let Some(error) = pollster::block_on(validation.pop()) {
            return Err(RenderError::Surface(format!(
                "the dock pipeline did not validate: {error}"
            )));
        }

        Ok(Self {
            gpu,
            surface,
            config,
            chrome_pipeline,
            layer_pipeline,
            chrome_buffer,
            chrome_bind,
            layer_layout,
            layer_sampler,
            layer_buffer,
            layer_bind: None,
            validated_frames: 0,
            visualizer,
            frames: 0,
            frames_occluded: 0,
        })
    }

    /// The configured surface size.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// How many frames this dock has presented.
    #[must_use]
    pub fn frames_presented(&self) -> u64 {
        self.frames
    }

    /// How many frame requests the swap chain refused because the dock was occluded.
    #[must_use]
    pub fn frames_occluded(&self) -> u64 {
        self.frames_occluded
    }

    /// The adapter in use.
    #[must_use]
    pub fn adapter(&self) -> &crate::AdapterSummary {
        self.gpu.adapter()
    }

    /// The visualizer state, for tests and diagnostics.
    #[must_use]
    pub fn visualizer_state(&self) -> &VisualizerState {
        self.visualizer.state()
    }

    /// Resizes the surface.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::InvalidInput`] for an empty size.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        let width = (width.max(2)) & !1;
        let height = (height.max(2)) & !1;
        if self.config.width == width && self.config.height == height {
            return Ok(());
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(self.gpu.device(), &self.config);
        self.layer_bind = None;
        Ok(())
    }

    /// Renders and presents one dock frame.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::InvalidInput`] for non-finite settings and
    /// [`RenderError::Surface`] for a surface failure.
    pub fn render(
        &mut self,
        chrome: DockChrome,
        show_visualizer: bool,
        visualizer: &VisualizerSettings,
        input: &VisualizerInput,
        time_seconds: f32,
        dt_seconds: f32,
    ) -> Result<(), RenderError> {
        let chrome = chrome.sanitised();
        let (width, height) = self.size();

        // The visualizer sits inside the chrome as an inset band: the pill keeps a visible
        // border and padding, and the band gets its own rounded corners.
        let padding = (height as f32 * 0.1).round().clamp(6.0, 14.0) as u32;
        let inner_width = width.saturating_sub(padding * 2).max(2) & !1;
        let inner_height = height.saturating_sub(padding * 2).max(2) & !1;
        let inset_x = (width - inner_width) as f32 * 0.5;
        let inset_y = (height - inner_height) as f32 * 0.5;
        let inset_radius = (chrome.corner_radius - padding as f32).max(0.0);

        if show_visualizer {
            // The chrome is the dock's background. Keeping the visualizer's own backdrop
            // would paint a second, lighter card over it and hide the accent edge.
            let mut visualizer = visualizer.clone();
            visualizer.background_alpha = 0.0;
            self.visualizer.render_to_texture(
                (inner_width, inner_height),
                &visualizer,
                input,
                time_seconds,
                dt_seconds,
            )?;
            self.ensure_layer_bind(inner_width, inner_height)?;
            let layer = LayerUniforms {
                rect: [inset_x, inset_y, inner_width as f32, inner_height as f32],
                shape: [inset_radius, 0.0, 0.0, 0.0],
            };
            self.gpu
                .queue()
                .write_buffer(&self.layer_buffer, 0, bytemuck::bytes_of(&layer));
        }

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(self.gpu.device(), &self.config);
                self.frames_occluded += 1;
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                self.frames_occluded += 1;
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(RenderError::Surface(
                    "the dock surface texture request failed validation".to_owned(),
                ));
            }
        };

        let uniforms = ChromeUniforms {
            resolution: [
                width as f32,
                height as f32,
                time_seconds.max(0.0),
                dt_seconds.max(0.0),
            ],
            accent: [
                chrome.accent[0],
                chrome.accent[1],
                chrome.accent[2],
                chrome.opacity,
            ],
            shape: [chrome.corner_radius, chrome.border, 0.0, 0.0],
        };
        self.gpu
            .queue()
            .write_buffer(&self.chrome_buffer, 0, bytemuck::bytes_of(&uniforms));

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            self.gpu
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("dock-frame"),
                });
        let scope = (self.validated_frames < 3).then(|| {
            self.gpu
                .device()
                .push_error_scope(wgpu::ErrorFilter::Validation)
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("dock-frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            pass.set_pipeline(&self.chrome_pipeline);
            pass.set_bind_group(0, &self.chrome_bind, &[]);
            pass.draw(0..3, 0..1);
            if let Some((layer_width, layer_height, bind)) = &self.layer_bind
                && (*layer_width, *layer_height) == (inner_width, inner_height)
            {
                pass.set_pipeline(&self.layer_pipeline);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.gpu.queue().submit(Some(encoder.finish()));
        self.gpu.queue().present(frame);
        if let Some(scope) = scope
            && let Some(error) = pollster::block_on(scope.pop())
        {
            return Err(RenderError::Surface(format!(
                "the dock frame was rejected: {error}"
            )));
        }
        self.validated_frames = self.validated_frames.saturating_add(1);
        self.frames += 1;
        Ok(())
    }

    fn ensure_layer_bind(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if self
            .layer_bind
            .as_ref()
            .is_some_and(|(w, h, _)| *w == width && *h == height)
        {
            return Ok(());
        }
        let view = self
            .visualizer
            .texture_view()
            .ok_or_else(|| RenderError::Surface("the visualizer layer is missing".to_owned()))?;
        let bind = self
            .gpu
            .device()
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("dock-layer"),
                layout: &self.layer_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.layer_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.layer_buffer.as_entire_binding(),
                    },
                ],
            });
        self.layer_bind = Some((width, height, bind));
        Ok(())
    }
}

fn create_pipeline(
    gpu: &Renderer,
    shader: &wgpu::ShaderModule,
    fragment: &str,
    bind_layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
) -> Result<wgpu::RenderPipeline, RenderError> {
    let layout = gpu
        .device()
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dock"),
            bind_group_layouts: &[Some(bind_layout)],
            immediate_size: 0,
        });
    Ok(gpu
        .device()
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("dock"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(fragment),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dock_shaders_are_valid_wgsl() {
        for (name, source) in [("chrome", SHADER_CHROME), ("layer", SHADER_LAYER)] {
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|err| panic!("dock {name} shader parses: {err:?}"));
            let mut validator = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            );
            validator
                .validate(&module)
                .unwrap_or_else(|err| panic!("dock {name} shader validates: {err:?}"));
        }
    }

    #[test]
    fn chrome_is_clamped_and_finite() {
        let chrome = DockChrome {
            accent: [-1.0, 2.0, f32::NAN],
            opacity: 2.0,
            corner_radius: 500.0,
            border: -3.0,
        }
        .sanitised();
        assert_eq!(chrome.accent, [0.0, 1.0, 0.91]);
        assert_eq!(chrome.opacity, 1.0);
        assert_eq!(chrome.corner_radius, 128.0);
        assert_eq!(chrome.border, 0.0);
    }

    #[test]
    fn defaults_are_unchanged_by_sanitising() {
        let chrome = DockChrome::default();
        assert_eq!(chrome.sanitised(), chrome);
    }

    #[test]
    fn a_null_handle_is_refused_before_any_gpu_work() {
        let error = DockRenderer::new(0, 560, 92).expect_err("null");
        assert!(matches!(error, RenderError::InvalidInput(_)), "{error:?}");
    }
}
