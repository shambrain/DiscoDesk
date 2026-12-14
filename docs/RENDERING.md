# Rendering — GPU canvas, motion budget and audio mapping

**Status:** implemented, automated-tested and hardware-tested on this machine.
No desktop host exists yet; see §8.

Code: `crates/dd-renderer` (`settings.rs`, `audio.rs`, `maps.rs`, `renderer.rs`,
`shaders/wallpaper.wgsl`). Decision record: `docs/ADR/0014`.

---

## 1. What the renderer is given

| Input | Source | Units |
|---|---|---|
| Wallpaper | decoded by `dd-analysis`, uploaded as `Rgba8UnormSrgb` | 8-bit sRGB, source resolution |
| `maps_a` | `RenderMaps` from the analysis | R luminance, G depth, B saliency, A protect |
| `maps_b` | `RenderMaps` | R particle-safe, G highlight, B edge |
| Uniforms | `RenderSettings` → `MotionBudget`, `VisualResponse` | 0..1, radians, seconds |
| Size | `RenderSettings::preview_size(source)` | even pixels, long edge by quality |

PCM never reaches this crate. Audio arrives as the six normalised bands and
envelopes the DSP already produces (`docs/IPC_PROTOCOL.md` §6.2).

## 2. The object scene path

When the analysis produced extractable objects, the upload also carries:

| Input | Source | Notes |
|---|---|---|
| Background plate | `dd-analysis` composite | source resolution, objects removed and holes filled |
| Label plane | analysis detail plane | `R8Unorm`, 1024 long edge, **nearest** sampling only |
| Object records | scene + composite | at most 8, back-to-front, with layer and eligibility |

The shader has two paths:

- **Whole-image** (no scene): unchanged — depth-driven parallax, breathing, light and
  particles. A wallpaper without an extracted object still renders exactly as before.
- **Object scene**: the background plate is the base. Each object is sampled from the
  original wallpaper at its own offset and drawn in back-to-front order, so a nearer object
  wins where objects overlap. Ownership is binary: a blended edge mixed the reconstructed
  fill into the object boundary and left a visible dotted outline at rest, so the shader draws
  the object's original pixels wherever the label matches.

Offsets are computed once per frame on the CPU and uploaded: a per-object phase derived from
the stable label index (golden-angle spacing) gives deterministic variation without per-frame
randomness, the layer scales foreground/middle/background motion, and every vector is clamped
to the same reviewed 2% parallax budget. The background drifts at 22% of that budget so the
scene has a "camera" without any object moving identically. Ineligible or protected objects
receive a zero offset, and `reduced_motion` zeroes them all.

The label index is never interpolated: the pipeline binds a dedicated nearest sampler, and a
`R8Unorm` value is recovered with `round(value * 255)`. Missing scene data binds a 1x1 black
plate and a 1x1 zero label plane, and the whole-image path runs instead.

Shader compilation is captured in a validation scope and returned as a typed error, so a bad
shader is reported instead of aborting the process.

Measured on the reference supra wallpaper at 1280x720 (DirectML, 6 cutouts): the zero-motion
preview differs from the source by a mean of **5.5/255** per channel, which includes JPEG
quality 82 and the discrete mask boundary; the CPU static recomposition outside the feathered
band is exact. The GPU object test moves one object and asserts that its former position shows
the reconstructed background, not a duplicate.

## 3. The shader, term by term

One full-screen triangle, one wallpaper sample and three mask samples per pixel.

1. **Cover crop** — `cover_uv` shrinks the sampled range on the axis that overflows,
   so the wallpaper fills the frame without stretching. A 30:1 panorama is cropped,
   never squashed.
2. **Parallax** — `motion.xy × depth_bias × freedom`, where `freedom` falls from 1 to
   0.05 as `protect` rises past 0.35. The budget caps `motion.xy` at **2 % of the
   image**; the offset direction orbits with a slow phase.
3. **Audio push** — `(bass − 0.6 × mid) × parallax_x × 0.8 × freedom`: a fraction of
   the same 2 % budget, not a separate motion.
4. **Breathing** — a 1 % scale about the centre, plus a sub-pixel drift, at 0.23 rad/s.
5. **Light** — `(energy × 0.045 + bass × 0.020 + onset × 0.030) × intensity × freedom`,
   clamped to **+8 %**. No darkening term, so nothing pumps.
6. **Glow** — only where the image is already bright, `≤ +5 %`.
7. **Particles** — one per cell in a 30×17 grid, drifting upward, faded at cell edges
   so they cannot pop, masked by `particle_safe > 0.45` and by `protect`, amplitude
   `particles × intensity`.

Everything is multiplied by `intensity`. With `intensity = 0` every term is zero and
the output is the source image at its cover crop.

## 4. The motion budget

Settings are runtime state at Gate 2 (nothing is persisted yet) and every value is
clamped, with NaN/infinity refused rather than clamped:

| Setting | Default | Effect at 1.0 |
|---|---|---|
| `motionEnabled` | true | master switch; off ⇒ `MotionBudget::default()` |
| `reducedMotion` | false | parallax, breathing and particles **zero**; audio light capped at 12 % |
| `intensity` | 0.45 | scales every term |
| `parallax` | 0.35 | ≤ 2 % of the image at intensity 1 |
| `breathing` | 0.30 | ≤ 1 % scale at intensity 1 |
| `particles` | 0.25 | ≤ 0.1125 effective at the default intensity |
| `frameRateLimit` | 60 | 15 / 24 / 30 / 60 only |
| `quality` | balanced | long edge 640 / 1280 / 1920 |

Reduced motion is subtractive only: it cannot add motion, and it still shows a hint
that audio is connected.

## 5. Audio mapping

`dd-renderer::audio` receives the contract's fields and produces a smoothed response:

- **Targets**: `energy = smoothedLevel` (fallback RMS), `bass = 0.6·env0 + 0.4·env1`,
  `mid = mean(env2, env3, env4)`, `treble = 0.4·env4 + 0.6·env5`.
- **Smoothing**: one-pole, attack 60 ms, release 400 ms, recomputed from the real
  frame delta — so 30 fps and 60 fps behave the same in time.
- **Slew limit**: 2.5 units/second absolute, so a spike cannot move a value by more
  than `2.5 × dt`.
- **Transients**: the onset flag raises a pulse that decays with a 120 ms constant;
  an onset during silence is ignored, and a 140 ms cooldown stops a sustained onset
  stream from retriggering every frame.
- **Staleness**: no update for 250 ms ⇒ treated as silence. A stopped player, a
  removed device or a disconnected engine all decay instead of freezing.
- **Hostile input**: NaN/infinity in any field becomes 0 before it can reach a uniform.
- **Profiles**: Calm, Balanced, Expressive and Custom scale parallax, breathing, particles,
  audio gain and the three layer gains before the hard caps are applied. Calm halves the
  displacement; Expressive raises it 1.6× but can never exceed the reviewed 2% parallax and
  1% breathing caps. Custom uses the explicit slider values unchanged.

Seventeen unit tests cover silence, transients, the onset cooldown, decay to zero, stale
audio, clamping, determinism, profile ordering and the no-NaN guarantee.

Measured live on the reference machine (WASAPI loopback of a BEHRINGER UMC 202HD): with
capture stopped the smoothed response is `energy 0.000`; with capture streaming the device's
own noise produced `energy 0.160, bass 0.733, treble 0.565`; stopping capture decayed it to
`energy 0.003, bass 0.013, treble 0.010` with `silent: true`. A synthetic 60 Hz versus 4 kHz
tone did **not** separate into distinct bands on that loopback device — both produced
broadband band values — so band separation is evidenced by unit tests, not by that run.

## 6. Frame pacing and cost

- **Offscreen only.** No surface, no swapchain, no vsync at Gate 2 (there is no window
  to present on). A frame is produced when one is requested.
- **Rate limit**: one render per `frame_interval`; faster requests reuse the cached
  frame and report `reused: true` with an age.
- **Resize**: the target texture is recreated only when the requested size changes.
- **Uploads**: once per wallpaper change; 43.3 MB for the 4124×2626 source, measured
  at **2.4 ms**.
- **Failure**: an uncaptured GPU error or device loss is surfaced as
  `RenderError::DeviceLost`/`DeviceError`; the engine drops the device, re-reads the
  wallpaper (cache hit), re-uploads and reports the failure instead of silently
  rendering black forever.

### Measured

Host: Windows 10 19045, **AMD Radeon RX 6700 XT**, DX12, driver 32.0.21045.29003.
Preview 1280×814 (balanced) of a 4124×2626 wallpaper.

| Metric | Value |
|---|---|
| p50 frame (submit + readback) | **3.37 ms** |
| p95 frame | 19.6 ms (first frame: pipeline creation) |
| Upload | 2.4 ms / 43.3 MB |
| Preview JPEG | ~410 KiB at q82, 1280×814 |
| Encoded-frame ceiling | 640 KiB, else quality drops once, then an explicit error |

These are **CPU-side** numbers for one frame on one adapter. They are not a claim
about total system GPU utilisation, and no other hardware has been measured.

### Object path, measured after the AI scene landed

Reference 5120×2880 supra wallpaper, 12 scene objects, 6 cutouts, 45% of the frame
reconstructed, expressive profile (2% parallax cap), preview 1920×1080:

| Metric | Value |
|---|---|
| p50 frame (submit + readback) | **2.46 ms** |
| p95 frame | **3.01 ms** |
| Worst frame | 14.71 ms |
| Wallpaper upload | 22.2 ms / 59.0 MB |
| Cached load (decode + composite rebuild) | **1067 ms** |
| Composite build | 453-478 ms |
| Cached maps + segmentation time reported by the analysis | 650.9 ms |

The object path costs one background-plate sample plus one label and one wallpaper sample per
moving object (six here) and stays inside a 60 fps budget at 1080p. The cached load still
rebuilds the composite, because the full-resolution background plate is derived data that is
not stored in the analysis cache; that is the dominant cost of switching back to a wallpaper.
GPU memory is bounded by two full-resolution RGBA textures plus the maps and the detail label
plane (about 120 MB for this source), not by the frame rate.

## 7. Studio preview

`docs/ADR/0014` explains why the Studio shows engine-rendered frames rather than a
canvas. The panel shows the image, its dimensions, frame index, adapter, frame
timings, cache status, confidence, protection fractions and audio state, and tells
the user when desktop hosting is not part of this milestone.

## 8. Controls, and what they actually change

| Control | Effect |
|---|---|
| Wallpaper source (multi-monitor only) | `SelectWallpaper` → re-analysis → new textures |
| Motion on/off | `motionEnabled` → zero motion budget |
| Reduced motion | removes parallax, breathing, particles |
| Reaction / Parallax / Breathing / Particles | 0..1 sliders, debounced 180 ms, applied to the live renderer |
| Motion profile | Calm / Balanced / Expressive / Custom scales the sliders before the caps |
| Frame rate | 15/24/30/60, changes the render interval |
| Preview quality | changes the preview size (measured: balanced → 1280×814, high → 1920×1222) |
| Re-analyse | `AnalyzeWallpaper` with `CacheMode::Recompute` |
| Restore defaults | resets the whole settings object |

Sliders are disabled when motion is off, because they would otherwise do nothing.

The same settings are reachable without the UI, for diagnostics:

```powershell
discodesk-telemetry --render                       # current settings and motion budget
discodesk-telemetry --reduced-motion on            # applies, then prints the telemetry
discodesk-telemetry --motion off
```

## 9. What this is not

- **No desktop host.** The Windows wallpaper is not replaced and `GetPlatformCapabilities`
  still reports `wallpaperHosting: false`. Gate 3 owns the WorkerW/host integration.
- **No model.** Depth is the labelled heuristic; confidence is capped at 65 and
  parallax is correspondingly small.
- **No beat tracking.** Onset pulses are spectral-flux transients, not tempo.
- **No total GPU utilisation claim.** The numbers in §5 are per-frame CPU timings on
  one adapter, with GPU execution included only because the readback blocks.

## 10. Troubleshooting

| Symptom | Meaning |
|---|---|
| "engine renderer unavailable: no graphics adapter" | no D3D12 adapter and no WARP fallback; the rest of the engine still works |
| Preview panel says "software rendering" | WARP or a CPU adapter; motion is slower but correct |
| `device lost` in the adapter row | the engine recreated the device; if it repeats, check the driver |
| "the wallpaper is still being analysed" | the analysis thread has not finished; the panel retries |
| "the wallpaper changed on disk; select it again" | the file's SHA-256 no longer matches what was loaded |
| "frame is N bytes at the lowest quality" | the encoder could not fit one IPC frame; lower the quality level |
