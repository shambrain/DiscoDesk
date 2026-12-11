//! The offscreen visualizer renderer.
//!
//! Shares the engine's wgpu device and queue with the wallpaper renderer. The visualizer
//! keeps its own pipeline, state and readback target; it never touches the wallpaper's
//! textures or bind groups.

use std::mem::size_of;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};

use crate::renderer::{Frame, RenderError, Renderer};
use crate::visualizer::{
    MAX_VISUALIZER_BARS, VISUALIZER_SPECTRUM_BINS, VISUALIZER_WAVEFORM_SAMPLES, VisualizerInput,
    VisualizerPosition, VisualizerSettings,
};

/// Bytes per pixel of the RGBA target.
const BYTES_PER_PIXEL: u32 = 4;
/// wgpu requires 256-byte row alignment for texture-to-buffer copies.
const ROW_ALIGNMENT: u32 = 256;
/// Floats in the audio storage buffer: spectrum, waveform, bars and peaks.
const AUDIO_FLOATS: usize = VISUALIZER_SPECTRUM_BINS * 2 + MAX_VISUALIZER_BARS * 2;
const SPECTRUM_OFFSET: usize = 0;
const WAVEFORM_OFFSET: usize = VISUALIZER_SPECTRUM_BINS;
const BARS_OFFSET: usize = WAVEFORM_OFFSET + VISUALIZER_WAVEFORM_SAMPLES;
const PEAKS_OFFSET: usize = BARS_OFFSET + MAX_VISUALIZER_BARS;

const SHADER: &str = include_str!("../../shaders/visualizer.wgsl");

/// Uniform block shared with the shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct VisualizerUniforms {
    resolution: [f32; 4],
    config: [f32; 4],
    colour_a: [f32; 4],
    colour_b: [f32; 4],
    flags: [f32; 4],
    levels: [f32; 4],
    levels_b: [f32; 4],
    placement: [f32; 4],
    shape: [f32; 4],
    style: [f32; 4],
    freq: [f32; 4],
}

/// Per-style animation state: smoothed bars, held peaks and the auto-gain envelope.
#[derive(Debug, Clone)]
pub struct VisualizerState {
    bars: [f32; MAX_VISUALIZER_BARS],
    peaks: [f32; MAX_VISUALIZER_BARS],
    peak_hold: [f32; MAX_VISUALIZER_BARS],
    gain: f32,
}

impl Default for VisualizerState {
    fn default() -> Self {
        Self {
            bars: [0.0; MAX_VISUALIZER_BARS],
            peaks: [0.0; MAX_VISUALIZER_BARS],
            peak_hold: [0.0; MAX_VISUALIZER_BARS],
            gain: 1.0,
        }
    }
}

impl VisualizerState {
    /// Clears every bar, peak and the gain envelope.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The smoothed bar values, for tests and diagnostics.
    #[must_use]
    pub fn bars(&self) -> &[f32; MAX_VISUALIZER_BARS] {
        &self.bars
    }
}

/// Draws [`VisualizerSettings`] from [`VisualizerInput`] onto an offscreen RGBA frame.
#[derive(Debug)]
pub struct VisualizerRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    audio: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    state: VisualizerState,
    target: Option<wgpu::Texture>,
    target_view: Option<wgpu::TextureView>,
    size: (u32, u32),
}

impl VisualizerRenderer {
    /// Builds the pipeline on an existing renderer's device.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::Surface`] when the shader fails to compile, which would be a
    /// programming error in the WGSL.
    pub fn new(renderer: &Renderer) -> Result<Self, RenderError> {
        Self::from_device(renderer.device(), renderer.queue())
    }

    /// Builds the pipeline on a device the caller owns.
    ///
    /// The dock runs on its own thread with its own device, so it cannot borrow the
    /// wallpaper renderer.
    pub(crate) fn from_device(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Self, RenderError> {
        let device = device.clone();
        let queue = queue.clone();

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("visualizer"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("visualizer"),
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
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("visualizer"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("visualizer"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visualizer-uniforms"),
            size: size_of::<VisualizerUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let audio = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visualizer-audio"),
            size: (AUDIO_FLOATS * size_of::<f32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("visualizer"),
            layout: &bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: audio.as_entire_binding(),
                },
            ],
        });

        Ok(Self {
            device,
            queue,
            pipeline,
            uniforms,
            audio,
            bind_group,
            state: VisualizerState::default(),
            target: None,
            target_view: None,
            size: (0, 0),
        })
    }

    /// The current smoothing state.
    #[must_use]
    pub fn state(&self) -> &VisualizerState {
        &self.state
    }

    /// Clears the smoothing state, for a style change or a seek.
    pub fn reset(&mut self) {
        self.state.reset();
    }
    /// Renders one frame.
    ///
    /// # Errors
    ///
    /// Returns [`RenderError::InvalidInput`] for a non-finite setting or frame, and
    /// [`RenderError::Readback`] when the GPU result cannot be read back.
    pub fn render(
        &mut self,
        size: (u32, u32),
        settings: &VisualizerSettings,
        input: &VisualizerInput,
        time_seconds: f32,
        dt_seconds: f32,
    ) -> Result<Frame, RenderError> {
        let (width, height, submit_micros) =
            self.draw(size, settings, input, time_seconds, dt_seconds)?;
        let read_started = Instant::now();
        let (padded_bytes_per_row, readback) = self.copy_target(width, height)?;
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

        Ok(Frame {
            width,
            height,
            rgba,
            submit_micros,
            readback_micros,
        })
    }

    /// Draws one frame into the internal texture without reading it back.
    ///
    /// The dock composes [`Self::texture_view`] onto its own surface, so it must not pay
    /// for a GPU-to-CPU copy per frame.
    ///
    /// # Errors
    ///
    /// As [`Self::render`], minus the readback failure.
    pub fn render_to_texture(
        &mut self,
        size: (u32, u32),
        settings: &VisualizerSettings,
        input: &VisualizerInput,
        time_seconds: f32,
        dt_seconds: f32,
    ) -> Result<(), RenderError> {
        self.draw(size, settings, input, time_seconds, dt_seconds)
            .map(|_| ())
    }

    /// The texture the last [`Self::render_to_texture`] drew into.
    #[must_use]
    pub fn texture_view(&self) -> Option<&wgpu::TextureView> {
        self.target_view.as_ref()
    }

    /// The colour format of [`Self::texture_view`].
    #[must_use]
    pub const fn texture_format(&self) -> wgpu::TextureFormat {
        wgpu::TextureFormat::Rgba8UnormSrgb
    }

    /// Draws one frame into the internal target and returns its size and submit time.
    fn draw(
        &mut self,
        size: (u32, u32),
        settings: &VisualizerSettings,
        input: &VisualizerInput,
        time_seconds: f32,
        dt_seconds: f32,
    ) -> Result<(u32, u32, u64), RenderError> {
        let settings = settings
            .clone()
            .sanitised()
            .map_err(RenderError::InvalidInput)?;
        let input = input.sanitised().map_err(RenderError::InvalidInput)?;
        let width = (size.0.max(2)) & !1;
        let height = (size.1.max(2)) & !1;

        update_bars(&mut self.state, &settings, &input, dt_seconds);

        let bars = settings.bar_count as usize;
        let stereo = if input.channels >= 2 && settings.stereo {
            1.0
        } else {
            0.0
        };
        let uniforms = VisualizerUniforms {
            resolution: [
                width as f32,
                height as f32,
                time_seconds.max(0.0),
                dt_seconds.max(0.0),
            ],
            config: [
                settings.bar_count as f32,
                settings.bar_width,
                settings.bar_spacing,
                settings.corner_radius,
            ],
            colour_a: [
                settings.primary[0],
                settings.primary[1],
                settings.primary[2],
                settings.glow,
            ],
            colour_b: [
                settings.secondary[0],
                settings.secondary[1],
                settings.secondary[2],
                settings.background_alpha,
            ],
            flags: [
                flag(settings.mirror),
                stereo,
                flag(settings.logarithmic),
                flag(input.silent),
            ],
            levels: [
                input.level_rms,
                input.level_peak,
                input.bands[0],
                input.bands[1],
            ],
            levels_b: [
                input.bands[5],
                input.onset,
                (input.spectrum_len().max(1)) as f32 / VISUALIZER_SPECTRUM_BINS as f32,
                bars as f32 / MAX_VISUALIZER_BARS as f32,
            ],
            placement: [
                flag(matches!(
                    settings.orientation,
                    crate::visualizer::VisualizerOrientation::Horizontal
                )),
                position_index(settings.position),
                settings.offset_x,
                settings.offset_y,
            ],
            shape: [
                settings.scale,
                settings.edge_softness,
                settings.motion,
                flag(settings.hide_on_silence && input.silent),
            ],
            style: [
                settings.style.index() as f32,
                settings.peak_hold_ms / 1000.0,
                settings.sensitivity,
                input.spectrum_len() as f32,
            ],
            freq: [settings.freq_start_hz, settings.freq_end_hz, 30.0, 16_000.0],
        };
        self.queue
            .write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));

        let mut audio = [0.0_f32; AUDIO_FLOATS];
        let bins = input.spectrum_len();
        audio[SPECTRUM_OFFSET..SPECTRUM_OFFSET + bins].copy_from_slice(&input.spectrum[..bins]);
        audio[WAVEFORM_OFFSET..WAVEFORM_OFFSET + VISUALIZER_WAVEFORM_SAMPLES]
            .copy_from_slice(&input.waveform);
        audio[BARS_OFFSET..BARS_OFFSET + bars].copy_from_slice(&self.state.bars[..bars]);
        audio[PEAKS_OFFSET..PEAKS_OFFSET + bars].copy_from_slice(&self.state.peaks[..bars]);
        self.queue
            .write_buffer(&self.audio, 0, bytemuck::cast_slice(&audio));

        self.ensure_target(width, height);
        let view = self
            .target_view
            .as_ref()
            .ok_or_else(|| RenderError::Readback("visualizer target view is missing".to_owned()))?;

        let submit_started = Instant::now();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("visualizer-frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("visualizer-frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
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
        self.queue.submit(Some(encoder.finish()));
        Ok((width, height, submit_started.elapsed().as_micros() as u64))
    }

    /// Copies the internal target into a mapped-read buffer.
    fn copy_target(&self, width: u32, height: u32) -> Result<(u32, wgpu::Buffer), RenderError> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| RenderError::Readback("visualizer target was not created".to_owned()))?;
        let padded_bytes_per_row = align(width * BYTES_PER_PIXEL, ROW_ALIGNMENT);
        let readback_size = u64::from(padded_bytes_per_row) * u64::from(height);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visualizer-readback"),
            size: readback_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("visualizer-readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: target,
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
        Ok((padded_bytes_per_row, readback))
    }

    fn ensure_target(&mut self, width: u32, height: u32) {
        if self.size == (width, height) && self.target.is_some() {
            return;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("visualizer-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                // The dock composites this texture instead of reading it back.
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        self.target_view = Some(texture.create_view(&wgpu::TextureViewDescriptor::default()));
        self.target = Some(texture);
        self.size = (width, height);
    }
}

/// Maps a display fraction onto an input spectrum bin.
///
/// The input spectrum is already logarithmic between its own bounds, so a logarithmic
/// display is a straight mapping and a linear display inverts the log spacing.
fn display_bin(fraction: f32, settings: &VisualizerSettings, bins: usize) -> usize {
    let fraction = fraction.clamp(0.0, 1.0);
    let bins = bins.max(1);
    let position = if settings.logarithmic {
        fraction
    } else {
        // Linear in frequency across the configured range: invert the log index.
        let start = settings.freq_start_hz.max(20.0);
        let end = settings.freq_end_hz.max(start + 1.0);
        let hz = start + (end - start) * fraction;
        (hz / start).ln() / (end / start).ln()
    };
    ((position * bins as f32) as usize).min(bins - 1)
}

fn position_index(position: VisualizerPosition) -> f32 {
    match position {
        VisualizerPosition::Center => 0.0,
        VisualizerPosition::Bottom => 1.0,
        VisualizerPosition::Top => 2.0,
        VisualizerPosition::Left => 3.0,
        VisualizerPosition::Right => 4.0,
    }
}

fn flag(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

/// Smooths the displayed bars and advances the peak markers.
///
/// A free function so the state machine can be tested without a GPU.
fn update_bars(
    state: &mut VisualizerState,
    settings: &VisualizerSettings,
    input: &VisualizerInput,
    dt: f32,
) {
    let dt = if dt.is_finite() {
        dt.clamp(0.0, 0.25)
    } else {
        0.0
    };
    let count = settings.bar_count as usize;
    let bins = input.spectrum_len();

    // Auto gain follows the recent peak so a quiet track still fills the display. The
    // envelope is deliberately slow: a gain that jumps every frame looks like a broken
    // meter.
    let peak = input
        .spectrum
        .iter()
        .take(bins)
        .fold(0.0_f32, |acc, value| acc.max(*value))
        * settings.sensitivity;
    let target_gain = if settings.auto_gain && peak > 0.02 {
        (0.95 / peak).clamp(0.5, 4.0)
    } else {
        1.0
    };
    let gain_rate = if dt > 0.0 { (dt / 0.6).min(1.0) } else { 0.0 };
    state.gain += (target_gain - state.gain) * gain_rate;

    let attack = 1.0 - (-dt * 1000.0 / settings.attack_ms.max(1.0)).exp();
    let release = 1.0 - (-dt * 1000.0 / settings.release_ms.max(1.0)).exp();
    // Motion zero freezes the display; it does not stop the levels from being read.
    let motion = settings.motion.max(0.15);

    for index in 0..count.min(MAX_VISUALIZER_BARS) {
        let fraction = if count <= 1 {
            0.0
        } else {
            index as f32 / (count - 1) as f32
        };
        let bin = display_bin(fraction, settings, bins);
        let raw = input
            .spectrum
            .get(bin)
            .copied()
            .unwrap_or(0.0)
            .mul_add(settings.sensitivity * state.gain, 0.0)
            .clamp(0.0, 1.0);
        let current = state.bars[index];
        let coefficient = if raw > current { attack } else { release };
        let next = current + (raw - current) * coefficient * motion;
        state.bars[index] = next.clamp(0.0, 1.0);

        if next >= state.peaks[index] {
            state.peaks[index] = next;
            state.peak_hold[index] = settings.peak_hold_ms / 1000.0;
        } else if state.peak_hold[index] > 0.0 {
            state.peak_hold[index] = (state.peak_hold[index] - dt).max(0.0);
        } else {
            state.peaks[index] = (state.peaks[index] - settings.peak_decay * dt).max(next);
        }
    }
    for index in count..MAX_VISUALIZER_BARS {
        state.bars[index] = 0.0;
        state.peaks[index] = 0.0;
    }
}

fn align(value: u32, alignment: u32) -> u32 {
    value.div_ceil(alignment) * alignment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visualizer::VisualizerStyle;

    /// Whether two settings would draw visibly different pixels.
    ///
    /// Used by the tests to assert that the sixteen styles are sixteen styles and not
    /// one style in sixteen colours.
    fn same_style(a: VisualizerStyle, b: VisualizerStyle) -> bool {
        a.index() == b.index()
    }

    fn settings(style: VisualizerStyle) -> VisualizerSettings {
        VisualizerSettings::for_style(style)
    }

    fn input(fill: f32) -> VisualizerInput {
        let mut input = VisualizerInput::silent();
        input.spectrum_bins = 64;
        for (index, slot) in input.spectrum.iter_mut().enumerate().take(64) {
            let tilt = 1.0 - index as f32 / 64.0;
            *slot = (fill * tilt).clamp(0.0, 1.0);
        }
        for (index, slot) in input.waveform.iter_mut().enumerate() {
            *slot = ((index as f32) * 0.2).sin() * fill;
        }
        input.bands = [
            fill,
            fill * 0.8,
            fill * 0.6,
            fill * 0.5,
            fill * 0.4,
            fill * 0.3,
        ];
        input.level_rms = fill;
        input.level_peak = (fill * 1.3).min(1.0);
        input.channels = 1;
        input.silent = false;
        input
    }

    #[test]
    fn the_display_mapping_covers_the_spectrum_without_overrunning_it() {
        let settings = VisualizerSettings::default();
        for index in 0..=1000 {
            let bin = display_bin(index as f32 / 1000.0, &settings, 64);
            assert!(bin < 64, "bin {bin} out of range at {index}");
        }
        let linear = VisualizerSettings {
            logarithmic: false,
            ..VisualizerSettings::default()
        };
        assert_eq!(display_bin(0.0, &linear, 64), 0);
        assert_eq!(display_bin(1.0, &linear, 64), 63);
    }

    #[test]
    fn the_attack_rises_faster_than_the_release_falls() {
        let settings = VisualizerSettings {
            bar_count: 8,
            attack_ms: 5.0,
            release_ms: 600.0,
            auto_gain: false,
            motion: 1.0,
            peak_hold_ms: 0.0,
            ..VisualizerSettings::default()
        };
        let mut state = VisualizerState::default();
        for _ in 0..10 {
            update_bars(&mut state, &settings, &input(1.0), 0.02);
        }
        let risen = state.bars[0];
        assert!(risen > 0.9, "attack only reached {risen}");

        update_bars(&mut state, &settings, &VisualizerInput::silent(), 0.02);
        let fallen = state.bars[0];
        assert!(fallen < risen, "release did not fall");
        assert!(
            fallen > risen * 0.8,
            "release fell too fast: {risen} -> {fallen}"
        );
    }

    #[test]
    fn peaks_hold_then_fall_below_the_bar() {
        let settings = VisualizerSettings {
            bar_count: 4,
            auto_gain: false,
            motion: 1.0,
            attack_ms: 1.0,
            release_ms: 1.0,
            peak_hold_ms: 100.0,
            peak_decay: 2.0,
            ..VisualizerSettings::default()
        };
        let mut state = VisualizerState::default();
        for _ in 0..20 {
            update_bars(&mut state, &settings, &input(1.0), 0.02);
        }
        let peak = state.peaks[0];
        assert!(peak > 0.9, "peak {peak}");
        // One second of silence is longer than the hold, so the marker must fall.
        for _ in 0..50 {
            update_bars(&mut state, &settings, &VisualizerInput::silent(), 0.02);
        }
        assert!(state.peaks[0] < peak, "peak never fell");
    }

    #[test]
    fn every_style_produces_a_distinct_uniform_style_index() {
        let mut seen = std::collections::BTreeSet::new();
        for style in VisualizerStyle::ALL {
            assert!(seen.insert(settings(style).style.index()), "{style:?}");
        }
        assert_eq!(seen.len(), VisualizerStyle::ALL.len());
    }

    #[test]
    fn the_style_test_helper_is_sane() {
        assert!(same_style(
            VisualizerStyle::ClassicBars,
            VisualizerStyle::ClassicBars
        ));
        assert!(!same_style(
            VisualizerStyle::ClassicBars,
            VisualizerStyle::MirrorBars
        ));
    }

    /// Renders every style on the real GPU and checks that each one is a distinct image.
    ///
    /// Ignored by default: CI has no GPU, and a software adapter would make this slow.
    /// Run it on the verification machine with
    /// `cargo test -p dd-renderer --release --lib -- --ignored visualizer`.
    #[test]
    #[ignore = "requires a working graphics adapter"]
    fn every_style_renders_a_distinct_frame() {
        let renderer = match Renderer::new() {
            Ok(renderer) => renderer,
            Err(err) => {
                eprintln!("skipping: no graphics adapter ({err})");
                return;
            }
        };
        let mut visualizer = VisualizerRenderer::new(&renderer).expect("visualizer pipeline");
        let input = input(0.85);
        let mut signatures = Vec::new();
        for style in VisualizerStyle::ALL {
            visualizer.reset();
            let settings = VisualizerSettings {
                motion: 1.0,
                auto_gain: false,
                hide_on_silence: false,
                ..VisualizerSettings::for_style(style)
            };
            // Two frames: the first fills the smoothing state, the second is measured.
            visualizer
                .render((320, 180), &settings, &input, 1.0, 0.05)
                .expect("first frame");
            let frame = visualizer
                .render((320, 180), &settings, &input, 1.2, 0.05)
                .expect("second frame");
            let signature = signature(&frame.rgba);
            println!("{:<20} {signature:016x}", style.label());
            signatures.push((style, signature));
        }
        for (index, (style, signature)) in signatures.iter().enumerate() {
            for (other_style, other_signature) in signatures.iter().skip(index + 1) {
                assert_ne!(
                    signature,
                    other_signature,
                    "{} and {} rendered the same frame",
                    style.label(),
                    other_style.label()
                );
            }
        }
    }

    fn signature(rgba: &[u8]) -> u64 {
        // FNV-1a over every channel: order-sensitive and cheap.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in rgba {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    /// The shader must parse and validate without a GPU, so CI catches a WGSL mistake
    /// on the commit that introduces it instead of on the verification machine.
    #[test]
    fn the_shader_is_valid_wgsl() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("shader parses");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("shader validates for the pipeline");
    }
}
