//! DiscoDesk GPU renderer.
//!
//! # What it does
//!
//! Takes one wallpaper image, the analysis maps produced for it, and a smoothed
//! audio response, and renders one frame offscreen:
//!
//! * cover-cropped so the wallpaper is never stretched;
//! * a parallax offset of at most 2% of the image, driven by the depth map and
//!   suppressed where the analysis says movement is unwelcome;
//! * a breathing scale of at most 1%;
//! * a light and glow response capped at +8% brightness;
//! * particles only over dark, quiet, unprotected areas.
//!
//! # What it deliberately does not do
//!
//! * No window creation and no desktop placement here. This crate renders; the
//!   Windows host in `dd-platform` owns the window and the swap chain.
//! * No AI depth. The depth input is the labelled heuristic from `dd-analysis`.
//! * No raw audio. It receives normalised bands and envelopes only.
//!
//! # Example
//!
//! ```no_run
//! use dd_renderer::{AudioInput, RenderSettings, Renderer, SourceImage, VisualResponse};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut renderer = Renderer::new()?;
//! let settings = RenderSettings::default().sanitised()?;
//! let image = SourceImage::from_rgb8(1, 1, &[10, 20, 30])?;
//! let maps = dd_renderer::RenderMaps::from_visual_maps(&dd_analysis::build_maps(&[10, 20, 30], 1, 1))?;
//! renderer.set_wallpaper(&image, &maps, None)?;
//! let mut response = VisualResponse::default();
//! response.update(&AudioInput::silent(), 1.0 / 60.0);
//! let frame = renderer.render((320, 180), &settings, settings.motion_budget(), &response, 0.0, 1.0 / 60.0)?;
//! println!("{}x{}", frame.width, frame.height);
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

pub mod audio;
pub mod dock;
pub mod maps;
mod pipeline;
pub mod renderer;
pub mod scene;
pub mod settings;
pub mod surface;
pub mod visualizer;

pub use audio::{AudioInput, Band, STALE_AFTER_MS, VisualResponse};
pub use dock::{DockChrome, DockRenderer};
pub use maps::RenderMaps;
pub use renderer::{AdapterSummary, Frame, RenderError, Renderer, SourceImage, UploadStats};
pub use scene::{LabelPlane, MAX_RENDER_OBJECTS, RenderLayer, RenderObject, SceneUpload};
pub use settings::{FRAME_RATE_CHOICES, MotionBudget, MotionProfile, Quality, RenderSettings};
pub use surface::{DesktopRenderer, DesktopView};
pub use visualizer::{
    MAX_VISUALIZER_BARS, VISUALIZER_SPECTRUM_BINS, VISUALIZER_STYLE_COUNT,
    VISUALIZER_WAVEFORM_SAMPLES, VisualizerInput, VisualizerOrientation, VisualizerPosition,
    VisualizerRenderer, VisualizerSettings, VisualizerState, VisualizerStyle,
};
