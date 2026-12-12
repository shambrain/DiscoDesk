//! Surface rendering for the desktop host.
//!
//! # What this adds
//!
//! The offscreen [`crate::Renderer`] produces a frame in a texture and reads it back
//! for the Studio preview. This module presents the **same pipeline** to a native
//! window instead: one device, one shader, one uniform layout, one set of analysis
//! maps, many swap chains (one per monitor).
//!
//! # Safety
//!
//! `wgpu`'s `SurfaceTargetUnsafe::from_window` requires the window to outlive the
//! surface, and it cannot verify an HWND (a handle is not a pointer it can track).
//! The contract is therefore carried by the caller: [`crate::DesktopRenderer`] is
//! created on the host thread, [`DesktopView`] holds the surface, and the owner drops
//! every view **before** it destroys the window. The host implements that ordering in
//! `docs/ADR/0015`; [`DesktopView`]'s own drop order (surface first, then the window
//! owner's handle) is the invariant.
//!
//! A window destroyed underneath a live surface is a real failure mode: the shell can
//! take the parent away on an Explorer restart. The host checks
//! `HostWindow::is_alive` every iteration and drops the view before using it.

use std::mem::size_of;
use std::num::NonZeroIsize;

use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};

use crate::audio::VisualResponse;
use crate::maps::RenderMaps;
use crate::renderer::{
    RenderError, Renderer, SourceImage, Uniforms, UploadStats, create_label_texture,
    create_map_texture, create_rgba_texture, create_solid_rgba,
};
use crate::scene::{MAX_RENDER_OBJECTS, RenderObject, SceneUpload};
use crate::settings::MotionBudget;

/// One desktop surface: a swap chain plus the wallpaper and maps it draws.
pub struct DesktopView {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// The pipeline for this surface's colour format.
    ///
    /// A surface is usually `Bgra8UnormSrgb` while the offscreen target is
    /// `Rgba8UnormSrgb`, so the desktop builds the same pipeline for its own format: one
    /// implementation, two colour layouts.
    pipeline: std::sync::Arc<crate::pipeline::WallpaperPipeline>,
    uniforms: wgpu::Buffer,
    bind_group: Option<wgpu::BindGroup>,
    wallpaper_size: (u32, u32),
    maps_size: (u32, u32),
    objects: Vec<RenderObject>,
    has_background: bool,
    label_size: (u32, u32),
    frames_presented: u64,
    frames_occluded: u64,
}

impl std::fmt::Debug for DesktopView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DesktopView")
            .field("size", &(self.config.width, self.config.height))
            .field("format", &self.config.format)
            .field("wallpaper", &self.wallpaper_size)
            .field("frames_presented", &self.frames_presented)
            .finish()
    }
}

impl DesktopView {
    /// The configured surface size.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// The colour format in use.
    #[must_use]
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// How many frames this view has presented.
    #[must_use]
    pub fn frames_presented(&self) -> u64 {
        self.frames_presented
    }

    /// How many frame requests the swap chain refused because it was occluded or timed
    /// out.
    ///
    /// This separates "the compositor is not letting this window present" from "the
    /// renderer is slow", which a frame counter alone cannot.
    #[must_use]
    pub fn frames_occluded(&self) -> u64 {
        self.frames_occluded
    }

    /// Whether a wallpaper has been uploaded.
    #[must_use]
    pub fn has_wallpaper(&self) -> bool {
        self.bind_group.is_some()
    }
}

/// Owns the GPU device shared by every desktop surface.
///
/// One instance, one device, one pipeline: the surfaces differ only in their swap
/// chain and their wallpaper, exactly as the monitors do.
pub struct DesktopRenderer {
    gpu: Renderer,
}

impl std::fmt::Debug for DesktopRenderer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DesktopRenderer")
            .field("adapter", &self.gpu.adapter().name)
            .finish()
    }
}

impl DesktopRenderer {
    /// Creates the device. Adapter and fallback policy are the offscreen renderer's.
    ///
    /// # Errors
    ///
    /// As [`Renderer::new`].
    pub fn new() -> Result<Self, RenderError> {
        Ok(Self {
            gpu: Renderer::new()?,
        })
    }

    /// The adapter in use.
    #[must_use]
    pub fn adapter(&self) -> &crate::AdapterSummary {
        self.gpu.adapter()
    }

    /// Whether the device has been lost.
    #[must_use]
    pub fn is_device_lost(&self) -> bool {
        self.gpu.is_device_lost()
    }

    /// The largest texture edge the adapter accepts.
    #[must_use]
    pub fn max_texture_dimension(&self) -> u32 {
        self.gpu.max_texture_dimension()
    }

    /// Creates a surface for `hwnd`.
    ///
    /// `hwnd` must be a live window owned by this process and must outlive the
    /// returned view. The caller is responsible for destroying the view first.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Surface`] when the handle is not usable or the adapter
    /// cannot present to it, and [`RenderError::InvalidInput`] for a zero size.
    pub fn create_view(
        &self,
        hwnd: isize,
        width: u32,
        height: u32,
    ) -> Result<DesktopView, RenderError> {
        if hwnd == 0 {
            return Err(RenderError::InvalidInput(
                "the host window handle is null".to_owned(),
            ));
        }
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidInput(format!(
                "the surface size {width}x{height} is empty"
            )));
        }

        let nonzero = NonZeroIsize::new(hwnd)
            .ok_or_else(|| RenderError::Surface("the window handle is zero".to_owned()))?;
        // The display handle is supplied here rather than on the instance: the instance
        // stays headless (adding a display handle there stalled adapter creation), and
        // wgpu requires one of the two.
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::Win32(Win32WindowHandle::new(nonzero)),
        };
        // SAFETY: same contract; the surface is 'static but the host destroys it before
        // the window.
        let surface = unsafe { self.gpu.instance().create_surface_unsafe(target) }
            .map_err(|err| RenderError::Surface(err.to_string()))?;

        let capabilities = surface.get_capabilities(self.gpu.adapter_handle());
        if capabilities.formats.is_empty() {
            return Err(RenderError::Surface(
                "the surface reported no colour formats".to_owned(),
            ));
        }
        // Prefer an sRGB format so the shader's linear output is encoded once, exactly
        // as the offscreen path does.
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
            // Fifo: present on the monitor's refresh. The desktop host asks for nothing
            // faster, and a swap chain that never blocks would spin the GPU for no gain.
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: capabilities
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Opaque),
            view_formats: Vec::new(),
            desired_maximum_frame_latency: 2,
            // `Auto` reproduces wgpu's historical behaviour and never selects a
            // wide-gamut/HDR space, so the shader's sRGB assumption holds.
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(self.gpu.device(), &config);

        let uniforms = self.gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("desktop-uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let pipeline = std::sync::Arc::new(crate::pipeline::WallpaperPipeline::build(
            self.gpu.device(),
            format,
        )?);

        Ok(DesktopView {
            surface,
            config,
            pipeline,
            uniforms,
            bind_group: None,
            wallpaper_size: (0, 0),
            maps_size: (0, 0),
            objects: Vec::new(),
            has_background: false,
            label_size: (1, 1),
            frames_presented: 0,
            frames_occluded: 0,
        })
    }

    /// Uploads a wallpaper and its maps to a view, replacing anything previous.
    ///
    /// # Errors
    ///
    /// As [`Renderer::set_wallpaper`].
    pub fn upload(
        &self,
        view: &mut DesktopView,
        image: &SourceImage,
        maps: &RenderMaps,
        scene: Option<&SceneUpload>,
    ) -> Result<UploadStats, RenderError> {
        if !image.is_consistent() {
            return Err(RenderError::InvalidInput(
                "the wallpaper buffer does not match its dimensions".to_owned(),
            ));
        }
        let limit = self.gpu.max_texture_dimension();
        if image.width > limit || image.height > limit {
            return Err(RenderError::TooLarge {
                width: image.width,
                height: image.height,
                limit,
            });
        }
        let expected = maps.width as usize * maps.height as usize * 4;
        if maps.width == 0
            || maps.width as usize * maps.height as usize == 0
            || maps.maps_a.len() != expected
            || maps.maps_b.len() != expected
        {
            return Err(RenderError::InvalidInput(
                "the analysis maps do not match their declared size".to_owned(),
            ));
        }

        let started = std::time::Instant::now();
        let device = self.gpu.device();
        let queue = self.gpu.queue();

        let wallpaper = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("desktop-wallpaper"),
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
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &wallpaper,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );

        let maps_a = create_map_texture(
            device,
            queue,
            "desktop-maps-a",
            &maps.maps_a,
            maps.width,
            maps.height,
        );
        let maps_b = create_map_texture(
            device,
            queue,
            "desktop-maps-b",
            &maps.maps_b,
            maps.width,
            maps.height,
        );

        let plate = scene.and_then(|scene| scene.background.as_ref());
        let (background, has_background) = match plate.filter(|plate| plate.is_consistent()) {
            Some(plate) => (
                create_rgba_texture(device, queue, "desktop-background", plate),
                true,
            ),
            None => (
                create_solid_rgba(device, queue, "desktop-background-empty"),
                false,
            ),
        };
        let labels = scene.and_then(|scene| scene.labels.as_ref());
        let label_texture = create_label_texture(device, queue, labels);
        view.bind_group = Some(view.pipeline.bind_group(
            device,
            &view.uniforms,
            &wallpaper.create_view(&wgpu::TextureViewDescriptor::default()),
            &maps_a.create_view(&wgpu::TextureViewDescriptor::default()),
            &maps_b.create_view(&wgpu::TextureViewDescriptor::default()),
            &background.create_view(&wgpu::TextureViewDescriptor::default()),
            &label_texture.create_view(&wgpu::TextureViewDescriptor::default()),
        ));
        view.wallpaper_size = (image.width, image.height);
        view.maps_size = (maps.width, maps.height);
        view.objects = scene.map(SceneUpload::render_objects).unwrap_or_default();
        view.objects.truncate(MAX_RENDER_OBJECTS);
        view.has_background = has_background;
        view.label_size = labels.map_or((1, 1), |plane| (plane.width, plane.height));

        Ok(UploadStats {
            upload_micros: started.elapsed().as_micros() as u64,
            width: image.width,
            height: image.height,
            texture_bytes: image.rgba.len() as u64,
        })
    }

    /// Resizes a view's swap chain. Invalidate the wallpaper or not; the bind group
    /// references textures, not the target, so nothing else changes.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::InvalidInput`] for an empty size.
    pub fn resize(
        &self,
        view: &mut DesktopView,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidInput(format!(
                "the surface size {width}x{height} is empty"
            )));
        }
        if view.config.width == width && view.config.height == height {
            return Ok(());
        }
        view.config.width = width;
        view.config.height = height;
        view.surface.configure(self.gpu.device(), &view.config);
        Ok(())
    }

    /// Renders and presents one frame.
    ///
    /// A lost or outdated swap chain is reconfigured and the frame is skipped; that is
    /// a normal resize outcome, not an error. A lost device is returned so the host can
    /// rebuild.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::NoWallpaper`] before an upload, and device or surface
    /// failures otherwise.
    pub fn render(
        &self,
        view: &mut DesktopView,
        budget: MotionBudget,
        response: &VisualResponse,
        time_seconds: f32,
        dt_seconds: f32,
    ) -> Result<(), RenderError> {
        let Some(bind_group) = view.bind_group.as_ref() else {
            return Err(RenderError::NoWallpaper);
        };

        // `Suboptimal` still yields a usable texture; the next resize reconfigures.
        // `Occluded` is normal for a covered desktop layer: skip the frame rather than
        // treating it as a failure.
        let frame = match view.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                view.surface.configure(self.gpu.device(), &view.config);
                view.frames_occluded += 1;
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                view.frames_occluded += 1;
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(RenderError::Surface(
                    "the surface texture request failed validation".to_owned(),
                ));
            }
        };

        let uniforms = Uniforms::new(
            view.config.width,
            view.config.height,
            time_seconds,
            dt_seconds,
            budget,
            response,
            view.wallpaper_size,
            &view.objects,
            view.has_background,
            view.label_size,
        );
        self.gpu
            .queue()
            .write_buffer(&view.uniforms, 0, bytemuck::bytes_of(&uniforms));

        let texture_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            self.gpu
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("desktop-frame"),
                });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("desktop-frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &texture_view,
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
            pass.set_pipeline(&view.pipeline.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.gpu.queue().submit(Some(encoder.finish()));
        // `Queue::present` is the wgpu 30 presentation point. Dropping a
        // `SurfaceTexture` without calling it *discards* the frame (see its `Drop`),
        // which is exactly how a window can report presented frames and stay black.
        self.gpu.queue().present(frame);
        view.frames_presented += 1;

        self.gpu.check_gpu()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_handle_is_refused_before_any_gpu_work() {
        let renderer = match DesktopRenderer::new() {
            Ok(renderer) => renderer,
            Err(err) => {
                // No adapter on this machine: the refusal below is still meaningful
                // only with one, so skip rather than pretend.
                eprintln!("skipping: no graphics adapter ({err})");
                return;
            }
        };
        let error = renderer.create_view(0, 100, 100).expect_err("null handle");
        assert!(matches!(error, RenderError::InvalidInput(_)), "{error:?}");
    }

    #[test]
    fn an_empty_size_is_refused() {
        let renderer = match DesktopRenderer::new() {
            Ok(renderer) => renderer,
            Err(err) => {
                eprintln!("skipping: no graphics adapter ({err})");
                return;
            }
        };
        let error = renderer.create_view(1, 0, 100).expect_err("empty size");
        assert!(matches!(error, RenderError::InvalidInput(_)), "{error:?}");
    }
}
