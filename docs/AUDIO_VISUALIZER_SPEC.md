# Audio visualizer specification

**Status:** the renderer, the settings model, the IPC command, the diagnostic CLI, the
Studio panel and the DiscoDock consumer are implemented and tested; the dock's transport
controls and now-playing metadata are not.

Related: `docs/AUDIO_PIPELINE.md` (features), `docs/RENDERING.md` (wallpaper pipeline),
`docs/GATE3_ROOT_CAUSE.md` (the swap-chain and desktop work this builds on).

---

## 1. What a visualizer consumes

One audio frame, produced once by the capture/DSP path and shared by every consumer:

```text
WASAPI loopback -> ring -> DspEngine -> FeatureFrame
                                        |  six bands + envelopes
                                        |  log spectrum (32/64/96/128 bins, default 64)
                                        |  decimated waveform (64 samples)
                                        |  RMS, peak, spectral flux, onset
                                        |  spectral centroid and 85 % rolloff
                                        v
                              VisualizerInput  (renderer units)
                                        v
                        VisualizerRenderer (one wgpu device)
                          +-- Studio preview (GetVisualizerFrame)
                          +-- DiscoDock (Phase 5)
                          +-- floating visualizer (later)
```

No consumer captures audio, runs its own FFT, or re-implements a style. The engine's
`AudioService::visualizer_input` is the single conversion point.

### Honest limits

- The capture path analyses the **mono system mix**. `VisualizerInput::channels` is 1 on
  this build, so `Stereo Scope` and `Phase Scope` draw a single trace and the mono
  diagonal respectively. They do not fabricate a second channel; a real stereo path is a
  later audio-engine change.
- The spectrum is normalised FFT energy per logarithmic range, not calibrated SPL and not
  instrument stems. No style claims stem separation, beat detection or BPM.
- The spectrum is coarse at the low end because a 2048-point FFT at 48 kHz has ~23 Hz
  bins; `SpectrumMap` never borrows a neighbouring bin to hide that.

## 2. Styles

All sixteen are implemented in `crates/dd-renderer/shaders/visualizer.wgsl` and each has
its own geometry:

| # | Style | Drawing |
|---|---|---|
| 0 | Classic Bars | Rounded bars from the anchor, gradient by frequency, peak markers |
| 1 | Peak Matrix | Dot matrix; cells light below the level, white dots mark peaks |
| 2 | Plasma Thread | Three smooth spectrum polylines with glow and cycling colour |
| 3 | Pulse Orb | Ring pulsing on bass and onset, radial spectrum spikes |
| 4 | Waveform | Oscilloscope trace with glow and a centre line |
| 5 | Circular Spectrum | Bars wrapped around a ring |
| 6 | Spectrum Ribbon | Filled ribbon between the spectrum and its mirror |
| 7 | Mountain | Filled silhouette under the spectrum, stars above the ridge |
| 8 | Waterfall | Per-bin falling heads with short trails |
| 9 | Mirror Bars | Bars mirrored around the horizontal centre |
| 10 | Stereo Scope | One trace per channel (one while the source is mono) |
| 11 | VU Meter | Segmented meter, green-to-red scale, peak marker |
| 12 | Phase Scope | Lissajous; the mono diagonal until stereo exists |
| 13 | Particle Spectrum | Rising particles per bin, density from level |
| 14 | Aurora | Vertical curtains hanging from a spectrum-driven wavy edge |
| 15 | LED Matrix | Quantised LED grid with scanline dimming |

The ignored GPU test `every_style_renders_a_distinct_frame` renders all sixteen and
asserts pairwise different frames; `the_shader_is_valid_wgsl` validates the WGSL without a
GPU so CI catches a shader mistake on the commit that introduces it.

## 3. Settings

`VisualizerSettings` (serde, camelCase, defaults per style) covers the directive's list:
bar count/width/spacing/corner radius, peak hold and decay, attack/release, sensitivity,
auto gain, frequency start/end, log or linear axis, stereo/mono, mirror, orientation,
position and offsets, scale, primary/secondary colours, album-art mode (accepted; the
album-art palette arrives with the now-playing work), background alpha, glow, edge
softness, refresh rate, quality, motion and hide-on-silence.

`sanitised()` clamps ranges and **rejects** non-finite values instead of replacing them: a
NaN uniform is not a user choice.

Smoothing is in the renderer, not the DSP: attack/release per bar, peak hold, peak decay
and a slow auto-gain envelope. Analysis cadence and display interpolation are separate.

## 4. IPC

`GetVisualizerFrame`:

```json
{ "settings": { "style": "pulse-orb", "glow": 0.4 },
  "width": 640, "height": 360, "quality": 82 }
```

The result carries a `data:image/jpeg;base64,...` image plus `width`, `height`,
`jpegBytes`, `jpegQuality`, `style` and `styleId`. Width and height are range-checked
(64..=1920 and 64..=1080); the frame-size limit is the same 640 KiB as the wallpaper
preview.

`discodesk-telemetry --visualizer <dir> [--style <name>] [--frames N]` writes the frames
as JPEG for review; it never touches a GPU.

## 5. Performance and safety

- One wgpu device: the visualizer pipeline is built on the wallpaper renderer's device and
  dropped when that device is rebuilt.
- Measured at 640x360 with live audio on an RX 6700 XT: GPU submit **63-100 µs** per
  style, readback **525-827 µs** (`map_async` plus poll). The IPC response carries
  `submitMicros` and `readbackMicros` so this is reproducible rather than asserted.
- The audio storage buffer is a fixed 448 floats; the uniform block is fixed; no
  allocation happens per frame beyond the JPEG/readback buffers the renderer already owns.
- Values are clamped and non-finite frames are refused before they reach a uniform.
- Rendering a visualizer does not require a wallpaper to be selected; the engine creates a
  device for it if the wallpaper renderer does not exist yet.
- `motion = 0` freezes animation but still reads the levels; `hide_on_silence` renders an
  empty (transparent) frame.
