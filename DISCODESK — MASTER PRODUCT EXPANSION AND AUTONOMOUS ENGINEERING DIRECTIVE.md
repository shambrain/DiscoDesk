# DISCODESK — MASTER PRODUCT EXPANSION AND AUTONOMOUS ENGINEERING DIRECTIVE

## Windows desktop hosting · AI wallpaper intelligence · Music engine · DiscoDock · Visualizers · Studio · Creator ecosystem

**Repository:** https://github.com/shambrain/DiscoDesk  
**Starting main HEAD:** `3aac5790cb2cb846dd7704fd26137a3c108772b3`  
**Primary OS:** Windows 10 / Windows 11 x64  
**Development environment:** Visual Studio 2026 Community, MSVC Build Tools 2026, Rust 1.100.0, Windows SDK  
**Core architecture:** Rust + Tauri v2 + React + TypeScript + wgpu/WGSL  
**Product:** DiscoDesk  
**Music dock:** DiscoDock  
**Creator package:** `.ddpkg`

---

# 0. MANDATE

You are not preparing another research document and stopping.

You are the engineering team responsible for turning DiscoDesk into a working, commercial-quality, local-first desktop music environment.

The owner wants real programming, working native functionality, real hardware tests, visual evidence, profiling, and continuously integrated results.

You must:

1. Investigate the unresolved Windows desktop-hosting problem using new evidence.
2. Make the actual desktop wallpaper visibly animate.
3. Connect the existing live WASAPI audio pipeline to the actual visible desktop wallpaper.
4. Implement genuine AI-assisted image depth and segmentation.
5. Build a native music-responsive dock called DiscoDock.
6. Add a substantial library of real-time audio visualizers.
7. Expand the Studio into a comprehensive visual/audio creation environment.
8. Implement automatic desktop conflict detection and understandable user notifications.
9. Design and implement a portable creator package format.
10. Prepare optional Steam Workshop distribution.
11. Keep the architecture modular, testable, documented, local-first and commercially licensable.

**Do not claim success based on code compiling, a window existing, a preview rendering, a model downloading, or a shader running. Verify the actual user-facing result.**

Do not stop after:
- Producing a plan.
- Creating empty crates.
- Adding types and interfaces without implementations.
- Adding mock visualizers.
- Adding placeholder AI.
- Writing a future roadmap.
- Running unit tests without hardware validation where hardware validation is required.

Implement meaningful working vertical slices continuously.

If one route is blocked, continue independent engineering work while investigating the blocker. Do not repeatedly rediscover already established facts.

## 0.1 Autonomous work rules

Use the existing specialist agents and configured models. Delegate independent research, implementation and review tasks, with clear file ownership to prevent concurrent changes to the same code.

Do not wait for the owner between independently executable engineering tasks.

Do not insert artificial sleeps, indefinite polling, or unnecessary pauses into development scripts.

Do not create busy loops to consume CPU or GPU resources. Efficient scheduling and resource-aware software are requirements, not optional optimizations.

Use the available machine resources intelligently for:
- Parallel source research.
- Compiling and testing.
- Model evaluation.
- GPU inference benchmarks.
- GPU rendering benchmarks.
- Desktop integration tests.
- Image-quality comparisons.

The software should use acceleration when beneficial, but it must never make the desktop unusable to process an image.

When the owner must perform an action that cannot be automated safely, record the exact blocker and continue other independent work.

---

# 1. PRESERVE THE EXISTING REPOSITORY

Before making changes:

1. Fetch origin.
2. Inspect the actual current HEAD.
3. Verify the working tree.
4. Verify recent CI and CodeQL results.
5. Read AGENTS.md.
6. Read OPENCODE_MASTER_DIRECTIVE.md.
7. Read ARCHITECTURE.md and RESEARCH.md.
8. Read the complete relevant Gate 0–3 documentation.
9. Inspect the current audio, DSP, analysis, renderer, IPC, platform and Studio implementations.
10. Inspect the latest DirectComposition experiment and every diagnostic script.

Do not assume the supplied starting SHA is still HEAD when execution begins.

## Preserve

- All existing functioning Rust modules.
- Existing IPC protocol guarantees.
- Named-pipe security.
- Existing WASAPI capture and device lifecycle.
- The six-band DSP and its tests.
- Existing renderer and shaders.
- Image analysis and cache.
- Desktop discovery and current host implementation.
- Tauri Studio.
- Visual Studio integration.
- Existing agents, skills and model routing.
- Historical Gate 0–3 measurements.
- Existing Git history and branches.

Never:
- Reset user work.
- Force-push.
- Delete existing documentation to create a shorter replacement.
- Replace real code with simplified examples.
- Remove failing tests to make CI pass.
- Modify the user's wallpaper image destructively.
- Disable Seelen UI, PecoFence, Windhawk or their watchdogs without permission.
- Change Windows policy or registry settings without explicit authorization.
- Terminate Explorer without an authorized, documented experiment.
- Install a third-party driver or inject into Explorer as a shortcut.

## 1.1 Reconcile the documentation

An initial repository audit has identified inconsistent historical status statements.

For example, README.md describes delivered Gate 1 and Gate 2 functionality and a partially delivered Gate 3, while some older sections of IMPLEMENTATION_STATE.md and OPENCODE_MASTER_DIRECTIVE.md still contain pre-implementation status language.

Resolve these contradictions additively.

Preserve historical measurements and earlier decisions. Mark superseded status text as historical where necessary. Publish one authoritative current implementation state.

Append this directive to the existing engineering documentation. Do not replace the master directive with a shorter document.

Create or maintain:

- docs/MASTER_PRODUCT_EXPANSION.md
- docs/PRODUCT_ROADMAP.md
- docs/COMPETITIVE_RESEARCH_2026.md
- docs/AI_IMAGE_INTELLIGENCE.md
- docs/DISCODOCK_SPEC.md
- docs/AUDIO_VISUALIZER_SPEC.md
- docs/DESKTOP_COMPATIBILITY.md
- docs/CREATOR_ECOSYSTEM.md
- docs/PERFORMANCE_BUDGET.md
- docs/IMPLEMENTATION_STATE.md

Only create files that do not already exist. Extend existing documents where appropriate.

---

# 2. GATE 3 — ACTUAL WINDOWS DESKTOP COMPOSITING

**This is the immediate top engineering priority.**

The owner's machine:

- Windows 10 Pro/Enterprise 22H2.
- Build 19045.7846.
- AMD Radeon RX 6700 XT 12 GB.
- AMD integrated graphics also present.
- 32 GB system memory.
- Explorer, Seelen UI, PecoFence and its watchdog.
- Existing wallpaper: rediscover it before testing.
- Existing wallpaper must remain unchanged.

## 2.1 Already established facts

The following are not hypotheses:

- The engine creates a real wgpu desktop surface.
- The RX 6700 XT adapter can initialize.
- Wallpaper upload succeeds.
- Frames are produced and presented.
- A normal top-level window is composited, but it covers the desktop content.
- Several parent/child arrangements inside the observed desktop windows produced no useful full-screen wallpaper.
- `(0,0)` by itself did not produce the observed split.
- `(0xD,0)` by itself did not produce the observed split.
- `(0xD,1)` produced a changed desktop structure.
- In that structure, a full-screen top-level WorkerW owns SHELLDLL_DefView, while Progman gained a WorkerW child.
- Placing the host at the bottom of either tested WorkerW still resulted in only a screen-edge sliver.
- DirectComposition CreateTargetForHwnd against the Explorer desktop HWND failed with E_ACCESSDENIED.
- The DirectComposition route documented in docs/research/DCOMP_HOSTING_SPIKE.md is closed for that architecture.
- The host's `visible` field must remain false until real desktop pixels establish visibility.
- The Group Policy and desktop customizations were restored after the previous tests.

Do not repeat the DirectComposition probe as though it were a new solution.

Do not repeat identical WorkerW placement experiments without a new hypothesis.

## 2.2 New high-priority lead: test the combined message sequence

Investigate this exact upstream implementation:

https://github.com/eaengle/WallpaperPlatform

Source:
https://github.com/eaengle/WallpaperPlatform/blob/master/DesktopHelper.cs

License: MIT, subject to independent verification of the exact revision and included dependencies.

It is a relatively new project. Its claimed success is not proof that it works on this machine.

However, its implementation performs two consecutive messages:

```cpp
SendMessageTimeout(
    progman,
    0x052C,
    (WPARAM)0xD,
    (LPARAM)0x1,
    SMTO_NORMAL,
    1000,
    &result
);

SendMessageTimeout(
    progman,
    0x052C,
    (WPARAM)0,
    (LPARAM)0,
    SMTO_NORMAL,
    1000,
    &result
);
```

The owner has tested these parameter pairs independently. The combined sequence must be measured separately.

### Required experiment

A. Capture the existing desktop state before testing.

B. Resolve the real Progman HWND. Never message HWND zero.

C. Enumerate and record every top-level WorkerW and every direct child WorkerW.

D. Record the current complete window hierarchy before changing anything.

E. Send `(0xD,1)` once.

F. Re-enumerate all windows and record the changed hierarchy.

G. Send `(0,0)` once, to the same validated Progman HWND.

H. Re-enumerate immediately and again after bounded, measured intervals.

I. Compare the resulting top-level and child WorkerW arrangements with the prior states.

Do not use arbitrary repeated messages or message flooding.

### Critical distinction

The upstream project describes:

- Windows 11: WorkerW directly under Progman.
- Windows 10: a top-level WorkerW below the icon-layer WorkerW.

Its source first attempts to find a WorkerW child of Progman, then falls back to enumerating top-level WorkerW windows following the one containing SHELLDLL_DefView.

Do not simply choose the first WorkerW returned by FindWindowEx.

The current machine already has a WorkerW child under Progman after the raised-desktop split. That child is not automatically proven to be the usable wallpaper surface.

Enumerate the complete top-level ordering and determine whether the combined message sequence produces an additional WorkerW sibling or another usable desktop layer.

Test the actual candidate that is structurally below the icon layer, not an arbitrary similarly named WorkerW.

Record:

- HWND.
- Class name.
- Parent HWND.
- Owner process ID and thread ID.
- Screen rectangle.
- Visibility.
- Window style and extended style.
- Top-level Z-order index.
- Parent/child/sibling relationship.
- DWM cloaking state.
- Whether it contains SHELLDLL_DefView.
- Whether it is below or above the wallpaper and icon layers.
- Whether it is Explorer-owned.
- Whether PecoFence and Seelen windows overlap it.

### Required implementation

Once a measured candidate is found:

1. Implement it as a separately testable hosting strategy.
2. Preserve the existing discovery strategy.
3. Identify strategies by explicit type.
4. Validate target HWNDs before attachment.
5. Revalidate the parent before each frame.
6. Handle Explorer restart and parent destruction.
7. Preserve correct per-monitor DPI and physical-pixel sizing.
8. Preserve input transparency and desktop icon interaction.
9. Drop GPU surfaces before destroying the HWND.
10. Implement deterministic recovery and status reporting.

Do not select a target solely because its class name is WorkerW.

## 2.3 Additional Windows host research

If the combined sequence fails, investigate the complete Windows desktop composition architecture.

Use:
- Official Windows SDK documentation.
- Microsoft shell and DWM references.
- Current Lively and Wallpaper Engine architecture studies.
- Recently updated independent Windows wallpaper hosts.
- Window-band diagnostics where APIs are available.
- Actual HWND and DWM measurements.
- Windows 10 versus Windows 11 differences.

Evaluate possible routes without assuming they are supported:

- A different top-level WorkerW sibling.
- Raised-desktop layout.
- Distinct top-level host ownership.
- Correct cross-process SetParent and DPI behavior.
- Shell notification and Explorer restart lifecycle.
- Window band and Z-order diagnostics.
- Documented alternatives where available.

Do not use DLL injection into Explorer as the default solution.

Do not claim a supported Windows API exists unless the documentation establishes it.

Do not use IDesktopWallpaper::SetWallpaper repeatedly to replace images at frame rate. It sets a wallpaper file path; it is not a streaming animation interface.

Official reference:

https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-idesktopwallpaper-setwallpaper

## 2.4 Preserve the actual desktop

The existing desktop environment is part of the test, not something to remove so that DiscoDesk appears to work.

Initially test with:

- Seelen UI active.
- PecoFence active.
- PecoFence watchdog active.
- Existing registry and Group Policy values unchanged.
- Existing wallpaper unchanged.

The dock and fences should remain usable.

Do not automatically assume that another dock is a wallpaper-host conflict. They occupy different conceptual layers.

If one narrowly scoped diagnostic requires temporarily pausing an application, do not silently do it. Record the reason and continue other work.

## 2.5 Real compositing acceptance

A successful `CreateWindow`, successful `Present`, nonzero frame count, or valid surface is not sufficient.

Acceptance requires:

- Real desktop screenshot with the animated wallpaper visible behind icons.
- Icons clickable.
- PecoFence still usable.
- Seelen dock still usable.
- Taskbar and Start menu functional.
- Right-click desktop menu functional.
- No full-screen top-level overlay covering desktop icons.
- No persistent screen-edge sliver.
- Correct position across the complete monitor.
- Correct mixed-DPI behavior.
- Correct Explorer restart recovery.

Capture actual desktop frames and compare them with the rendered wallpaper.

If a host cannot be shown in the actual desktop composition, report that accurately and continue exploring other approaches.

## 2.6 Live music acceptance

The owner reports that music is already playing.

Immediately after the first successful actual desktop composition:

1. Use the existing system WASAPI loopback stream.
2. Identify the actual default render endpoint.
3. Confirm non-silent sample packets arrive.
4. Confirm the existing six bands change with the music.
5. Confirm audio feature frames reach the actual desktop renderer.
6. Confirm the renderer's motion state changes.
7. Confirm new desktop pixels change accordingly.
8. Capture a screenshot series of the actual desktop while the music plays.
9. Record frame timestamps, band values and visible response timing.

Do not use a static Studio preview as evidence that the desktop responds to music.

Do not write raw PCM to disk. Keep diagnostic data to levels, band features, timestamps, hashes and rendered output.

If the endpoint shows silence despite ongoing playback, diagnose:

- Wrong default endpoint.
- Exclusive-mode playback.
- Endpoint changes.
- Muted or disabled devices.
- Capture initialization failure.
- Device invalidation.
- Sample-rate conversion.
- Audio staleness.
- A disconnected engine or IPC stream.

Use deterministic tones only when needed to isolate frequency mapping. The owner's existing music playback is the primary real-world integration test.

### Frequencies to verify

- 40 Hz.
- 100 Hz.
- 250 Hz.
- 1 kHz.
- 4 kHz.
- 8 kHz.

Measure silence, steady tones, mixed tones, transients and actual music.

Gate 3 is not complete until actual desktop composition and audio-reactive desktop behavior are both proven.

---

# 3. AI WALLPAPER INTELLIGENCE — REAL MODELS, REAL MASKS

The current heuristic image planes are a useful baseline, but they are not semantic AI segmentation or true geometric depth.

Upgrade them.

## 3.1 Target workflow

```text
Windows wallpaper discovered
        |
        v
Source image hash verified
        |
        v
Existing analysis cache checked
        |
        +---- cache hit ----> Reuse analysis
        |
        v
Image preprocessing
        |
        +---- depth estimation
        |
        +---- foreground segmentation
        |
        +---- semantic object detection
        |
        +---- saliency and subject protection
        |
        v
Confidence evaluation
        |
        v
Depth + segmentation + protection maps
        |
        v
Automatic visual recipe
        |
        v
GPU rendering
        |
        v
Music-reactive desktop
```

AI inference runs when a wallpaper changes or when the user requests reanalysis.

Never run image inference inside the live render loop or real-time audio callback.

## 3.2 Model candidates to evaluate

### A. Depth Anything V2 Small

Official repository:

https://github.com/DepthAnything/Depth-Anything-V2

ONNX model candidate:

https://huggingface.co/onnx-community/depth-anything-v2-small

The Small model is Apache-2.0. Base/Large/Giant checkpoints have different, non-commercial licensing terms. Do not redistribute those larger checkpoints in the paid product without a separate license.

Evaluate:
- Relative depth consistency.
- Edge preservation.
- Portrait behavior.
- Anime and illustration behavior.
- City and architecture behavior.
- Landscape behavior.
- Object separation.
- 4K input handling.
- GPU versus CPU inference time.

### B. SAM 2

Official repository:

https://github.com/facebookresearch/sam2

SAM 2 code and checkpoints are Apache-2.0.

Use it as a candidate for accurate object segmentation and refinement, not as an unconditional requirement for every image.

Investigate the cost of automatic mask generation, ONNX export, memory, inference time and hardware compatibility.

### C. BiRefNet

Official source:

https://github.com/ZhengPeng7/BiRefNet

Evaluate the MIT-licensed model and checkpoint variants, including ONNX export quality and actual commercial redistribution terms at the pinned revision.

Do not assume all exported variants share the same license or exact model behavior.

### D. U²-Net small

Candidate ONNX:

https://huggingface.co/nfa04/u2netp-onnx

Apache-2.0, approximately 4.6 MB.

Evaluate it as an inexpensive fallback, not as the final high-quality masking solution.

### E. DAViD

https://github.com/microsoft/DAViD

Evaluate the MIT-licensed soft foreground segmentation model for human subjects.

It is intended for prominent human foreground segmentation. It is not a general-purpose object segmentation solution.

### F. BEN2

https://github.com/PramaLLC/BEN2

Evaluate the publicly available base model and verify the exact checkpoint's commercial-use terms and ONNX conversion.

Do not assume that an API-only commercial model is the same as the publicly available checkpoint.

## 3.3 Licensing restrictions

Do not bundle:

- Non-commercial Depth Anything checkpoints.
- Non-commercial background-removal weights.
- BRIA RMBG checkpoints without commercial permission.
- Unreviewed Hugging Face exports.
- Unclear training or model-weight licensing.

Maintain an explicit model inventory:

```text
Model ID
Upstream project
Pinned revision
Checkpoint URL
SHA-256
Code license
Weights license
Commercial redistribution status
Required notices
ONNX opset
Expected input tensor
Expected output tensor
Supported execution providers
Measured VRAM
Measured RAM
Measured inference time
Fallback model
```

Every model must pass model-card and weight-license review before distribution.

## 3.4 Runtime selection

The owner's machine is Windows 10 build 19045.

Research and implement a Windows-compatible inference path rather than blindly using a Windows 11-only feature.

Preferred evaluation:

- ONNX Runtime C API through a safe Rust integration.
- DirectML GPU execution provider on Windows 10 when validated.
- CPU fallback.
- Windows ML integration on newer Windows 11 systems where appropriate.
- Capability-driven provider selection.

Microsoft states that DirectML remains supported but is in sustained engineering; Windows ML is the preferred new Windows development route. Windows 10 and newer systems have different execution-provider capabilities.

References:

https://onnxruntime.ai/docs/get-started/with-windows.html

https://onnxruntime.ai/docs/execution-providers/DirectML-ExecutionProvider.html

Do not require an NVIDIA GPU or CUDA.

Test the RX 6700 XT specifically.

Provide a safe provider fallback if DirectML device creation or inference fails.

## 3.5 Model acquisition and storage

Implement a proper model manager.

- Download approved models automatically on first feature use.
- Show progress, model size and verified source.
- Verify SHA-256 before accepting weights.
- Use pinned immutable revisions.
- Support interrupted downloads.
- Use temporary files and atomic installation.
- Detect corruption.
- Maintain a local model cache.
- Support offline operation after download.
- Allow users to disable automatic model downloads.
- Never upload wallpapers or masks to a cloud service.

Store models below the application-local data directory, not inside the Git repository.

Never commit model weights.

## 3.6 Automatic masking quality

For every supported wallpaper, automatically produce:

1. Depth map.
2. Subject/foreground segmentation.
3. Continuous alpha mask where available.
4. Background/foreground distinction.
5. Saliency protection.
6. Text and detail protection.
7. Edge-aware mask refinement.
8. Confidence and uncertainty values.
9. Particle-safe regions.
10. A suggested visual response recipe.

Do not pretend a single binary foreground mask is enough.

Combine depth, segmentation, saliency and visual protection information.

Support manual corrections:
- Add to mask.
- Remove from mask.
- Protect region.
- Exclude region.
- Feather edges.
- Adjust depth strength.
- Invert depth.
- Refine boundaries.
- Restore the original analysis.

Support multiple separated subjects.

Do not shift important text or logos.

Do not invent hidden background pixels as though they were present in the original source. Use conservative motion, edge-aware filling and optional user-controlled effects.

No generative inpainting by default.

## 3.7 Analysis evaluation

Create a repeatable benchmark set of varied images:

- Portraits.
- Landscapes.
- Anime.
- Illustrations.
- Cars and machinery.
- Buildings.
- Architecture.
- Abstract art.
- Typography-heavy wallpapers.
- Dark images.
- High-contrast images.
- Multiple-subject scenes.
- Wallpapers with ambiguous boundaries.

Measure:
- Segmentation IoU where ground truth exists.
- Boundary accuracy.
- Depth rank consistency.
- Edge artifacts.
- Human visual quality.
- Analysis latency.
- Model memory.
- Cache reuse.
- GPU contention.

Never describe masking as perfect. Report measured quality and confidence.

---

# 4. AUDIO ENGINE — PRODUCER-GRADE MUSIC INTELLIGENCE

The existing engine has a working WASAPI loopback and DSP pipeline.

The current documented path includes:
- WASAPI system loopback.
- A 2048-sample FFT.
- 1024-sample hops.
- Hann window.
- Six frequency zones.
- RMS and peak.
- Spectral flux.
- Onset detection.
- Attack/release envelopes.
- Silence decay.
- Device lifecycle handling.

Preserve the working pipeline and extend it.

Reference:
https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording

## 4.1 Shared feature engine

Do not create a separate audio capture process for the dock, wallpaper, visualizers and Studio.

One audio capture/DSP pipeline must feed all visual consumers.

Extend the internal feature representation to include:

- Six existing broad musical zones.
- High-resolution logarithmic spectrum.
- RMS.
- Peak.
- Onset strength.
- Spectral flux.
- Spectral centroid.
- Spectral rolloff.
- Low-frequency energy.
- Midrange energy.
- High-frequency energy.
- Attack and release state.
- Beat estimate.
- Beat confidence.
- BPM estimate and confidence.
- Stereo left/right levels.
- Stereo balance.
- Stereo correlation.
- Optional waveform samples.
- Audio source identity.
- Capture health and staleness.

Do not imply that six FFT bands identify individual instruments or vocals.

Do not advertise stem separation unless an actual validated source-separation model exists.

## 4.2 High-resolution spectrum

Add a configurable spectrum representation with a sensible default of 64 logarithmically spaced frequency bins.

Evaluate:
- 32 bins.
- 64 bins.
- 96 bins.
- 128 bins.

Support useful FFT/window choices such as 2048, 4096 and 8192 where the measured latency/performance trade-off justifies them.

The current 2048-point FFT has limited low-frequency resolution. Investigate a multi-resolution or dedicated low-frequency path so bass movement is not artificially unstable.

All outputs must be normalized consistently.

Keep the capture callback bounded and allocation-free.

Use preallocated buffers.

Do not copy raw PCM through Studio IPC.

Expose only compact feature data needed by consumers.

## 4.3 Music behavior

Distinguish:
- Continuous amplitude.
- Beat/onset events.
- Bass transients.
- Sustained bass.
- Midrange presence.
- High-frequency detail.
- Changes in overall energy.

Provide independent mapping curves for:
- Wallpaper parallax.
- Wallpaper breathing.
- Light energy.
- Glow.
- Particle motion.
- Dock bounce.
- Spectrum bars.
- Peak hold.
- Orb pulses.
- Waveform.

Create a curve editor for input-to-effect mapping.

Users must be able to adjust:
- Sensitivity.
- Gain.
- Attack.
- Release.
- Peak decay.
- Onset strength.
- Frequency range.
- Minimum activity threshold.
- Maximum movement.
- Overall intensity.

Use adaptive smoothness, not random motion.

## 4.4 Audio source management

Support:

- Automatically follow Windows' default playback endpoint.
- Explicit output device selection.
- Device changes.
- USB audio interface changes.
- Device unplug/reconnect.
- Sample-rate changes.
- Audio-session status.
- Silent state.
- Exclusive-mode warnings.
- Source-selection diagnostics.

Investigate per-application audio capture.

Important compatibility condition: Microsoft's process-loopback activation API has a documented minimum client build of 20348. The owner's Windows 10 build 19045 does not meet that minimum.

Do not advertise process-loopback capture as available on this machine until another supported route is independently verified.

Reference:

https://learn.microsoft.com/en-us/windows/win32/api/audioclientactivationparams/ne-audioclientactivationparams-audioclient_activation_type

System loopback remains the default compatibility path.

## 4.5 Now Playing information

Use Windows Global System Media Transport Controls.

Reference:

https://learn.microsoft.com/en-us/uwp/api/windows.media.control.globalsystemmediatransportcontrolssessionmanager

Support where published:
- Application name.
- Track title.
- Artist.
- Album.
- Album artwork.
- Playback state.
- Position and duration.
- Play/pause.
- Previous/next.
- Seek.
- Playback event notifications.

Do not assume every player publishes all metadata or supports every playback operation.

Do not scrape DRM or private player data.

Use event-driven updates where possible.

Cache album artwork locally with size limits and safe decoding.

Extract album-art palettes for optional visual themes.

---

# 5. NATIVE AUDIO VISUALIZER ENGINE

Create a proper reusable visualizer renderer.

It must consume the same audio feature frames used by the wallpaper and dock.

The renderer should not need its own WASAPI capture.

Investigate established Windows visualizer implementations for feature design, not as code to copy.

Reference projects:
- https://github.com/diqezit/SpectrumCpp
- https://github.com/vadondaniel/audio-visualizer
- https://github.com/omerbb/vis
- https://docs.rainmeter.net/manual/plugins/audiolevel/

## 5.1 Required visualizer styles

Implement original, configurable versions of:

1. Classic Bars.
2. Peak Matrix.
3. Plasma Thread.
4. Pulse Orb.
5. Waveform.
6. Circular Spectrum.
7. Spectrum Ribbon.
8. Mountain/Area.
9. Waterfall.
10. Mirror Bars.
11. Stereo Scope.
12. VU Meter.
13. Phase Scope.
14. Particle Spectrum.
15. Aurora Spectrum.
16. LED Matrix.

Do not produce sixteen copies of the same bars with different colours.

Each style must have its own rendering behavior.

## 5.2 Individual settings

Expose:

- Orientation.
- Position.
- Offset X/Y.
- Width and height.
- Bar count.
- Bar width.
- Bar spacing.
- Bar corner radius.
- Peak-hold behavior.
- Peak decay.
- Attack and release.
- Sensitivity.
- Auto gain.
- Frequency start/end.
- Linear or logarithmic scale.
- Stereo or mono.
- Mirroring.
- Interpolation method.
- Gradient.
- Primary/secondary colours.
- Album-art colour mode.
- Background transparency.
- Glow intensity.
- Edge softness.
- Refresh rate.
- Rendering quality.
- Motion intensity.
- Hide on silence.

Allow a live preview of the selected style.

Remember user settings between launches.

Provide starter presets without preventing manual configuration.

## 5.3 Rendering implementation

Use Rust and the existing wgpu architecture first.

Use WGSL for effects where suitable.

Use native Windows APIs such as Direct2D only where a measured integration benefit justifies a focused C++ interoperability component.

Keep the visualizer styles reusable:

```text
AudioFeatureFrame
        |
        v
VisualizerSettings
        |
        v
VisualizerRenderer
        |
        +---- Studio preview
        |
        +---- DiscoDock
        |
        +---- Floating visualizer
        |
        +---- Future wallpaper overlays
```

No duplicated DSP.

No uncontrolled allocation per frame.

No unbounded message queues.

---

# 6. DISCODOCK — THE SECOND MAIN PRODUCT

DiscoDock must be a real Windows dock, not a mockup inside Studio.

It should compete with the desktop experience of Seelen UI and ObjectDock while being unmistakably music-centric.

The key difference is the shared music engine.

When music plays, DiscoDock responds subtly:
- The music surface breathes.
- Album art can move or glow.
- The spectrum reacts.
- Peak markers rise and fall.
- The dock can subtly bounce on an onset.
- The media pill expands for relevant information.
- Track changes transition smoothly.

The user must control the strength of every motion.

## 6.1 Architecture

Create a separate native dock window and a clear process/lifecycle contract.

Evaluate a dedicated `discodesk-dock` native executable managed by the existing engine.

The dock must:
- Continue when the Studio is closed.
- Use existing engine IPC.
- Use the shared audio feature stream.
- Reuse renderer components.
- Recover when the engine restarts.
- Survive Explorer restarts.
- Support independent show/hide.
- Be independently testable.

Do not make Tauri WebView the high-frequency wallpaper or dock renderer.

Use the existing Rust and wgpu stack unless profiling establishes a clear advantage for a dedicated Direct2D implementation.

## 6.2 Dock layout and behavior

Support:

- Bottom dock.
- Top dock.
- Left dock.
- Right dock.
- User-defined positioning.
- Per-monitor selection.
- Multi-monitor behavior.
- X/Y offsets.
- Scale.
- Size.
- Spacing.
- Rounded and squared styles.
- Transparency.
- Blur where supported.
- Auto-hide.
- Reveal-on-hover.
- Optional magnification.
- Pinning.
- Drag-and-drop reordering.
- Application groups.
- Running-app indicators.
- Launchers.
- Keyboard navigation.
- Context menus.
- Drag-and-drop files.
- Custom icon packs.
- Custom themes.

Do not automatically replace or disable the Windows taskbar.

Default mode must coexist with the standard taskbar and third-party docks.

A future taskbar-replacement mode may be optional and must be independently reversible.

## 6.3 Music-first dock

This is the defining DiscoDock feature.

Create an embedded Now Playing surface with:

- Album artwork.
- Track title.
- Artist.
- Album.
- Play/pause.
- Previous.
- Next.
- Seek position.
- Progress bar.
- Remaining time.
- Optional playback queue.
- Spectrum visualization.
- Waveform visualization.
- Album-art reactive accent.
- Expand/collapse animation.
- Optional lyrics panel where valid sources are available.

The user must choose whether the media surface is:

- Always integrated into the dock.
- A compact module.
- A separate pill.
- A detachable floating music panel.
- Hidden when nothing is playing.

## 6.4 Dock spectrum

The spectrum must fit the dock perfectly.

Users must be able to:
- Enable/disable the spectrum.
- Choose any visualizer style.
- Position it relative to the dock.
- Configure X/Y offsets.
- Adjust available width and height.
- Set frequency range.
- Set bar count.
- Adjust sensitivity and smoothing.
- Change the animation style.
- Select colors.
- Use album-art colors.
- Set transparency and glow.
- Choose mono or stereo behavior.
- Hide when silent.
- Select a refresh-rate limit.

Provide a dedicated live settings preview with resize handles or numeric offset controls.

Recommended visual styles to prioritize:

**Classic Bars:** Elegant frequency bars with smooth attack and decay.

**Peak Matrix:** Discrete LED columns with independent peak markers.

**Plasma Thread:** A smooth energy-driven line with controlled fluid motion.

**Pulse Orb:** Circular spectrum and beat-driven radial pulses.

**Spectrum Ribbon:** A thin, connected frequency ribbon suitable for narrow dock layouts.

**Waveform:** Actual waveform-derived visual motion, not fake sine waves.

**Mountain:** Filled spectral energy landscape.

**Waterfall:** Frequency history.

**Stereo Scope:** Independent left and right channels.

The visualizer must react to the music actually playing, not an artificial timer.

## 6.5 Dynamic Island-inspired media experience

Study current Windhawk Dynamic Island 1.4.0 and other current independent implementations.

Reference:
https://windhawk.net/mods/dynamic-island-for-windows

Study these interaction patterns and independently design original DiscoDock implementations:

- Compact media pill.
- Expanded media panel.
- Album-art changes.
- Audio waveform.
- Audio spectrum.
- Lyrics panel.
- Playback controls.
- Animated track changes.
- Album artwork transitions.
- Theme presets.
- Light and dark themes.
- Custom fonts.
- Custom positioning.
- X/Y offsets.
- Size scale.
- Per-monitor placement.
- Animation speed.
- Smooth, default, bouncy and snappy animation profiles.
- Refresh-rate controls.
- Expand-on-hover.
- Pin-open mode.
- Volume flyout.
- Default playback-device changes.
- Calendar module.
- Clock.
- Notification module.
- Battery and power module.
- Clipboard module.
- Optional system-performance module.
- Optional weather module.
- Do Not Disturb integration where supported.

Do not reproduce proprietary artwork, branding or source code.

Study publicly observable behavior and implement original components.

All optional modules must be switchable.

The music experience remains the center of DiscoDock. Do not clutter it with every possible Windows widget.

---

# 7. EXPAND THE STUDIO INTO A REAL CREATION ENVIRONMENT

The Studio must become the central place for managing the user's desktop experience.

Retain Tauri v2, React and TypeScript.

Use FigCraft for UI planning, interaction design, component consistency and design reviews. It is not a replacement runtime renderer.

Proposed Studio sections:

## 7.1 Home

- Current wallpaper.
- Active monitor.
- Music status.
- Audio source.
- Current visual preset.
- AI analysis status.
- Host status.
- DiscoDock status.
- Resource utilization.
- Conflict notifications.

One-click actions:
- Make It React.
- Open Wallpaper Studio.
- Open Audio Studio.
- Open DiscoDock.
- Open Visualizer Studio.

## 7.2 Wallpaper Studio

- Current wallpaper discovery.
- Image import.
- Image preview.
- Automatic AI analysis.
- Depth visualization.
- Segmentation visualization.
- Mask refinement.
- Subject protection.
- Depth strength.
- Motion controls.
- Particle controls.
- Lighting effects.
- Palette.
- Audio mapping curves.
- Multi-monitor selection.
- Profile assignment.

Provide a visual comparison between:
- Original.
- Depth map.
- Segmentation.
- Protection map.
- Final render.

## 7.3 Audio Studio

- Current endpoint.
- Available endpoints.
- Audio signal health.
- RMS and peak meters.
- Six broad frequency bands.
- High-resolution spectrum.
- Stereo channels.
- Beat/onset detection.
- Source selection.
- Capture latency.
- Capture health.
- Device-change history.
- Live audio diagnostics.

## 7.4 Visualizer Studio

- Visualizer gallery.
- Live preview.
- Style editor.
- Position and offset configuration.
- Color editor.
- Spectrum configuration.
- Animation tuning.
- Peak behavior.
- Preset saving.
- Dock integration preview.

## 7.5 DiscoDock Studio

- Dock positioning.
- Size and spacing.
- Icon management.
- App groups.
- Media surface.
- Embedded spectrum.
- Theme configuration.
- Auto-hide behavior.
- Multi-monitor rules.
- Animation profile.
- Active module management.

## 7.6 Desktop Compatibility

- Detected wallpaper engines.
- Detected docks.
- Shell modification state.
- Desktop window hierarchy diagnostic.
- Audio endpoint compatibility.
- GPU compatibility.
- Model execution provider.
- Known conflict explanation.
- Suggested safe remediation.
- Export diagnostic report.

## 7.7 Presets and creators

- Local preset library.
- Import/export.
- Preview.
- Duplicate.
- Edit.
- Reset.
- Validate.
- Author metadata.
- Version history.
- License information.

All settings must persist across application restarts.

Use versioned settings and migrations.

---

# 8. MAGIC WAND AND AUTOMATIC DESKTOP INTELLIGENCE

The Magic Wand remains important, but it is not the only feature.

Provide a small desktop Magic Wand control.

Its purpose:

1. Detect current wallpaper.
2. Detect active monitor.
3. Look up analysis cache.
4. Run approved AI analysis if needed.
5. Produce a suggested visual recipe.
6. Apply it to the desktop host.
7. Follow the active audio source.
8. Remember the user's preferred recipe.

Provide manual correction and an immediate restore-original option.

Never modify the original wallpaper image.

## 8.1 Automatic wallpaper observer

Monitor wallpaper changes.

Handle:
- Windows wallpaper replacement.
- Different wallpapers per monitor.
- Slideshow changes.
- Wallpaper path change.
- Wallpaper content change at the same path.
- Wallpaper removal.
- Solid-color desktop.
- Display connection.
- Display removal.
- Resolution change.
- DPI change.

Use file hashes rather than relying solely on path strings.

Reuse analysis when the same image returns.

Do not run duplicate inference jobs for the same content.

## 8.2 Automatic profiles

Allow profiles such as:

- Ambient.
- Cinematic.
- Minimal.
- Bass-heavy.
- Soft atmospheric.
- Studio.
- High-energy.
- Night.
- Low-power.

Each profile stores actual effect mappings, not just names.

Allow per-wallpaper defaults and global defaults.

---

# 9. AUTOMATIC CONFLICT DETECTION

This is a permanent product capability.

DiscoDesk must understand the environment in which it is operating.

The application should diagnose conflicts before users encounter invisible wallpapers, missing spectra, hidden docks or unexplained CPU usage.

## 9.1 Detect competing wallpaper hosts

Investigate and identify where possible:

- Wallpaper Engine.
- Lively Wallpaper.
- DeskScapes.
- Other desktop wallpaper hosts.
- WebView2 wallpaper applications.
- Custom wallpaper renderers.

Use actual process identity, executable path, publisher/signature where available, window class, process metadata and relevant installation evidence.

Never identify a product solely because an arbitrary process contains the word wallpaper.

## 9.2 Detect dock and shell environments

Identify known or observable:

- Seelen UI.
- ObjectDock.
- Winstep Nexus.
- Windows taskbar.
- PecoFence.
- Windhawk.
- Rainmeter.
- Explorer customization tools.

Differentiate:

- True wallpaper-host conflicts.
- Visual overlap.
- Dock placement conflicts.
- Taskbar replacement.
- Window Z-order conflicts.
- Audio capture conflicts.
- Unsupported shell modifications.

A dock existing is not automatically a wallpaper conflict.

## 9.3 Detect audio conflicts

Check:

- Default endpoint changes.
- Device unplug/reconnect.
- Exclusive audio mode.
- Audio driver updates.
- Silent endpoint.
- Multiple capture attempts.
- Process-loopback capability.
- Stale audio features.
- Missing media metadata.
- Audio-session failure.

## 9.4 Detect rendering and policy problems

Where possible detect:

- Unsupported Windows build.
- Missing expected desktop layer.
- Hidden desktop icons.
- Explorer not running.
- Explorer restart.
- Invalid host parent.
- DWM failure.
- GPU reset.
- Incompatible adapter.
- Unsupported mixed-DPI environment.
- Fullscreen foreground application.
- Battery/power constraints.
- Model provider unavailable.

## 9.5 Notification behavior

Notifications must be clear and actionable.

Example:

**Another wallpaper engine detected**

"Wallpaper Engine is currently active. Multiple wallpaper hosts may compete for desktop rendering. DiscoDesk can coexist in Studio preview mode, but only one host should own the active desktop wallpaper layer."

Offer:
- Continue in preview.
- Keep both applications running and diagnose.
- Pause one host manually.
- Open compatibility documentation.

Do not automatically terminate or disable another application.

Avoid repetitive notifications.

Deduplicate by conflict identity and state transition.

Keep diagnostics local.

---

# 10. CREATOR ECOSYSTEM — DDPKG

Design a versioned portable `.ddpkg` package.

One package should be capable of describing an entire music-reactive desktop experience.

Potential contents:

```text
MyDiscoDeck.ddpkg
    manifest.json
    preview.png
    thumbnail.png

    wallpaper/
        wallpaper-reference.json
        visual-recipe.json

    analysis/
        depth-map
        subject-mask
        protection-map
        palette.json

    audio/
        frequency-mapping.json
        response-curves.json
        beat-profile.json

    visualizers/
        spectrum.json
        waveform.json
        orb.json

    dock/
        layout.json
        theme.json
        module-presets.json

    shaders/
        optional-wgsl/

    metadata/
        creator.json
        license.json
        dependencies.json
```

The format must be:
- Versioned.
- Portable.
- Hash-verified.
- Importable offline.
- Exportable offline.
- Validatable.
- Migratable.
- Compatible with Steam Workshop later.

Do not package the original user's personal wallpaper unless the creator explicitly includes it and has redistribution rights.

Support two important types:

1. Preset-only package: describes settings and effects for the user's own wallpaper.
2. Complete creator package: includes redistributable assets, effects, artwork and metadata.

## 10.1 Package safety

Validate:
- ZIP path traversal.
- Symlinks.
- Absolute paths.
- Unexpected executable files.
- Decompression bombs.
- Oversized images.
- Duplicate IDs.
- Dependency cycles.
- Unsupported manifest versions.
- Invalid WGSL.
- Invalid JSON.
- Missing licenses.
- Malicious metadata.
- Untrusted remote URLs.

Version one should use declarative settings and validated shaders.

Do not execute arbitrary third-party JavaScript from a downloaded preset.

A future script/plugin system must use explicit capability permissions and sandboxing.

## 10.2 Steam Workshop

Create a separate optional integration module.

Investigate:
- Steamworks UGC APIs.
- Upload.
- Update.
- Preview image.
- Tags.
- Descriptions.
- Creator identity.
- Subscription.
- Download.
- Update detection.
- Version migrations.
- Ratings/favorites where supported.

Reference:
https://partner.steamgames.com/doc/features/workshop

The application must remain functional offline without Steam.

Do not invent an App ID or pretend an upload has succeeded without real credentials and a real Steamworks test environment.

The owner has not made the final product licensing decision. Preserve that as an explicit release gate.

---

# 11. MORE FEATURES WORTH DESIGNING

Think beyond a basic animated wallpaper and dock.

Evaluate these as modules with priorities and dependencies.

## 11.1 Producer and audiophile tools

- Real-time high-resolution spectrum.
- Stereo balance.
- Phase correlation.
- L/R waveform.
- VU meters.
- Peak meters.
- True peak investigation.
- Momentary loudness.
- Short-term loudness.
- Integrated loudness where justified.
- Spectrogram.
- Frequency range selection.
- Octave bands.
- Custom EQ curves.
- Reference listening mode.
- Bass activity visualizer.
- Beat timeline.
- Onset history.
- Track information.
- Album-art color extraction.
- Track-change preset automation.

Do not imply DiscoDesk processes or masters the audio. These are analysis and visualization tools.

## 11.2 Ambient desktop features

- Wallpaper-specific visual recipes.
- Music-aware background lighting.
- Album-art-inspired theme changes.
- Subtle particle environments.
- Scene transitions.
- Music pause/resume behavior.
- Track-specific presets.
- Different profiles per application.
- Different profiles per monitor.
- Time-of-day themes.
- Night mode.
- Fullscreen suspension.
- Low-power mode.

## 11.3 Dock productivity features

- Pinned apps.
- Grouped apps.
- Workspace switching.
- Media activity.
- Volume control.
- Brightness flyout where supported.
- Battery status.
- Notification summary.
- Optional calendar.
- Clock.
- Optional weather.
- System resource cards.
- Custom icon themes.
- Dock layout export.
- Hotkeys.
- Multiple dock layouts.

Keep music at the center.

## 11.4 Creator features

- Visualizer preset editor.
- Audio response curve editor.
- Wallpaper recipe editor.
- Mask editor.
- Depth editor.
- Color palette editor.
- Shader preview.
- Package validator.
- Creator metadata.
- Preset versioning.
- Community rating and discovery.
- Local collection organization.
- Remixing and attribution.

---

# 12. VISUAL COMFORT, PERCEPTION AND ACCESSIBILITY

The goal is a visually beautiful and musically synchronized environment, not uncontrolled movement.

There is no single ideal reaction curve for every person or piece of music.

Use measured defaults and give users control.

Research:
- Cross-modal audio/visual synchronization.
- Rhythm entrainment.
- Visual attention.
- Motion perception.
- Vestibular sensitivity.
- Animation fatigue.
- Contrast perception.
- Color accessibility.
- Frequency-to-visual mapping.

One recent 2026 VR study found that music and rhythmic visual motion changed participants' movement perception and comfort. It is not direct proof of desktop-wallpaper comfort; treat it as motivation for further validation, not a universal rule.

Reference:
https://pubmed.ncbi.nlm.nih.gov/41867666/

Accessibility reference:
https://www.w3.org/WAI/WCAG22/Understanding/animation-from-interactions

## Required defaults

- Subtle movement.
- Low-amplitude bass response.
- Smooth rather than abrupt acceleration.
- No full-screen strobing.
- No uncontrolled camera shake.
- No default chromatic distortion.
- No aggressive screen flashing.
- No excessive particles.
- No continuous high-frequency flickering.
- No strong parallax around protected subjects.
- No sudden change in overall image brightness.

Provide:

- Global motion-off.
- Reduced-motion mode.
- Per-effect disable.
- Intensity.
- Sensitivity.
- Maximum parallax.
- Maximum brightness response.
- Optional visualizer-only mode.
- Color-vision-friendly palettes.
- High-contrast UI.
- Keyboard navigation.
- Proper UI scaling.
- Screen-reader labels where applicable.

Reduced motion must affect the actual desktop host and DiscoDock, not only the Studio preview.

---

# 13. RESOURCE MANAGEMENT

The owner wants DiscoDesk to make effective use of hardware, including GPU acceleration and parallel inference.

Implement intelligent resource scheduling.

### During image analysis

Use hardware acceleration where measured beneficial.

Allow a user-configurable analysis quality level.

Run model inference outside the playback and rendering loop.

Cache everything reusable.

### During active playback

Prioritize:
1. Low-latency audio capture.
2. Predictable DSP.
3. Stable render cadence.
4. Low-allocation IPC.
5. Smooth animation.

Do not let an AI analysis job cause audible or visual interruption.

### During inactivity

- Suspend wallpaper rendering when appropriate.
- Reduce dock activity when hidden.
- Park render threads where possible.
- Avoid redundant audio analysis.
- Stop expensive visualizer frames when the user hides them.
- Recover automatically on resume.

### Performance modes

Provide:

- Eco.
- Balanced.
- High Quality.
- Custom.

Measure:

- CPU per process.
- GPU utilization.
- GPU memory.
- System memory.
- Inference latency.
- Frame time.
- Missed frames.
- Audio processing latency.
- Device recovery time.
- Power behavior.

Do not claim the application is lightweight until measured.

The user's machine is an important test target:

- Ryzen 5 7600X.
- RX 6700 XT 12 GB.
- 32 GB RAM.

Do not optimize solely for that GPU. Keep AMD, Intel and NVIDIA capability detection.

---

# 14. WINDOWS-NATIVE ENGINEERING AND VISUAL STUDIO

Cargo remains the authoritative Rust build system.

Visual Studio is the native IDE, debugger, profiler and Windows SDK integration.

Use Visual Studio for:
- C++ interop diagnostics.
- Win32 window inspection.
- COM debugging.
- Native crash analysis.
- GPU profiling when available.
- Symbols and PDB inspection.
- Windows SDK verification.
- Build comparison.

Rust is the primary implementation language.

Use C++ only when an actual Windows native API or library integration is clearer, safer or demonstrably necessary.

Keep C++ components small, documented and isolated behind stable interfaces.

Do not introduce assembly language without profiler evidence that a critical path needs it.

Every native boundary needs:
- Explicit ownership.
- Error conversion.
- RAII.
- Correct thread affinity.
- Bounds checking.
- Safe shutdown.
- Unit tests where possible.
- Native integration tests.

Run Visual Studio-specific diagnostics through the repository's existing helper scripts.

Use the existing MSVC 2026 toolchain.

Do not install another Rust toolchain unnecessarily.

---

# 15. ARCHITECTURAL BOUNDARIES

Preserve the existing product architecture:

```text
                         DISCODESK STUDIO
                        Tauri + React + TS
                                |
                                |
                        Versioned local IPC
                                |
                                v
                         DISCODESK ENGINE
                                |
          +---------------------+--------------------+
          |                     |                    |
          v                     v                    v
      dd-audio               dd-analysis          dd-platform
          |                     |                    |
          v                     v                    v
       dd-dsp            dd-image-intelligence    Windows Host
          |                     |                    |
          +---------------------+--------------------+
                                |
                                v
                           dd-renderer
                                |
                     +----------+----------+
                     |                     |
                     v                     v
                Wallpaper              Visualizers
                                           |
                                           v
                                       DiscoDock
                                           |
                                           v
                                     Native Window
```

Suggested module boundaries, subject to architecture review:

- `dd-audio`: existing capture.
- `dd-dsp`: existing DSP plus expanded feature frames.
- `dd-analysis`: decoding, cache and deterministic image analysis.
- `dd-image-intelligence`: ONNX models, segmentation and depth inference.
- `dd-renderer`: wallpaper and visualizer rendering.
- `dd-platform`: native desktop and dock windows.
- `dd-dock`: dock state, layout, modules and interaction.
- `dd-compat`: environment detection and conflict classification.
- `dd-package`: `.ddpkg`.
- `dd-steam`: optional Steam Workshop integration.

Do not create crates merely to satisfy this diagram. Reuse or extend existing modules where that produces a cleaner architecture.

The Studio is not the renderer.

The desktop wallpaper is not a Studio window.

The dock is not a Studio WebView.

The audio engine is shared by all three.

---

# 16. TESTING AND ACCEPTANCE MATRIX

Every completed feature needs evidence.

## Gate A — actual wallpaper

- [ ] Combined WorkerW message sequence measured.
- [ ] Full HWND hierarchy recorded.
- [ ] Correct icon-layer relationship identified.
- [ ] Host visible behind icons.
- [ ] PecoFence functional.
- [ ] Seelen UI functional.
- [ ] Taskbar functional.
- [ ] Desktop context menu functional.
- [ ] No top-level icon-covering overlay.
- [ ] Current music produces real desktop movement.
- [ ] Screenshot evidence recorded.
- [ ] Audio-to-visible latency measured.
- [ ] Silence returns to the correct static state.
- [ ] Original desktop restored after every diagnostic.

## Gate B — AI wallpaper intelligence

- [ ] Approved model downloaded.
- [ ] Checksum validated.
- [ ] License recorded.
- [ ] ONNX inference works.
- [ ] DirectML GPU test completed where supported.
- [ ] CPU fallback completed.
- [ ] Depth map validated.
- [ ] Subject mask validated.
- [ ] Protection map validated.
- [ ] Cache hit verified.
- [ ] Wallpaper changes trigger reanalysis.
- [ ] Manual mask correction works.
- [ ] No AI inference in render loop.
- [ ] Image quality benchmark recorded.

## Gate C — audio intelligence

- [ ] Existing loopback remains stable.
- [ ] Default device detection works.
- [ ] Endpoint switching works.
- [ ] Silence handling works.
- [ ] Expanded log spectrum verified.
- [ ] Stereo channels verified.
- [ ] Beat/onset behavior measured.
- [ ] No unbounded audio queues.
- [ ] No PCM file recording.
- [ ] Feature frames reach every visual consumer.
- [ ] Audio device removal is recoverable.

## Gate D — visualizers

- [ ] Every implemented visualizer has distinct output.
- [ ] Actual audio drives its visualization.
- [ ] Smoothing settings work.
- [ ] Offsets work.
- [ ] Style presets persist.
- [ ] Reduced motion works.
- [ ] Silence behavior works.
- [ ] Frame-time tests completed.
- [ ] Studio and Dock use the same visualizer implementation.

## Gate E — DiscoDock

- [ ] Native dock window works.
- [ ] Studio may close while dock remains active.
- [ ] Dock uses shared audio features.
- [ ] Current music animates the dock.
- [ ] Embedded spectrum works.
- [ ] Media metadata works when published.
- [ ] Play/pause works when supported.
- [ ] Position and offset settings work.
- [ ] Multiple monitors work.
- [ ] Existing taskbar remains functional.
- [ ] Seelen/PecoFence coexistence tested.
- [ ] Auto-hide recovery works.
- [ ] Dock can be disabled without affecting the engine.

## Gate F — compatibility

- [ ] Competing wallpaper engine detection.
- [ ] Third-party dock detection.
- [ ] Shell modification detection.
- [ ] Audio endpoint conflict detection.
- [ ] GPU capability detection.
- [ ] Clear compatibility diagnostics.
- [ ] User-facing notifications.
- [ ] No automatic application termination.
- [ ] No unauthorized registry changes.
- [ ] No false conflict alerts.

## Gate G — creator ecosystem

- [ ] `.ddpkg` schema defined.
- [ ] Package import.
- [ ] Package export.
- [ ] Hash validation.
- [ ] Malformed-package rejection.
- [ ] License manifest.
- [ ] Version migration.
- [ ] Preview rendering.
- [ ] Offline package operation.
- [ ] Steam adapter tested where credentials permit.

---

# 17. COMPETITIVE RESEARCH — KEEP IT CURRENT

Do not rely only on old research in the repository.

Re-evaluate the market using current 2026 sources and source repositories.

Inspect:

### Wallpaper engines
- Wallpaper Engine.
- Lively Wallpaper.
- DeskScapes.
- WallpaperPlatform.
- Current independent Windows wallpaper hosts.

### Docks and desktop environments
- Seelen UI.
- ObjectDock.
- Winstep Nexus.
- Windhawk mods.
- Rainmeter.
- Windows taskbar customization projects.

### Audio visualizers
- SpectrumCpp.
- SpectrumNet.
- Desktop Audio Visualizer Plus.
- Lumen.
- Windhawk Dynamic Island.
- Rainmeter AudioLevel.
- New WASAPI/D3D11/D2D/wgpu visualizers.

### Current references

https://github.com/eaengle/WallpaperPlatform

https://github.com/diqezit/SpectrumCpp

https://github.com/CarlFox98/signal-audio-visualizer

https://github.com/vadondaniel/audio-visualizer

https://github.com/klerikdust/lumen

https://windhawk.net/mods/dynamic-island-for-windows

https://docs.rainmeter.net/manual/plugins/audiolevel/

https://github.com/eythaann/Seelen-UI/issues

https://www.reddit.com/r/wallpaperengine/

https://www.reddit.com/r/Rainmeter/

https://www.reddit.com/r/Windows11/

Study:
- Feature requests.
- User complaints.
- Audio-device selection failures.
- Missing metadata.
- High CPU/GPU.
- Wallpaper startup problems.
- Multi-monitor bugs.
- Dock visibility issues.
- Auto-hide problems.
- Window stacking.
- Visualizer customization.
- Unwanted animation.
- Resource consumption.
- Accessibility.

Use actual recent issue dates.

Do not mistake a small number of Reddit comments for universal market research.

Record the evidence and why each product improvement matters.

---

# 18. EXECUTION ORDER

Work in parallel where safe, but keep the following acceptance order.

## Phase 1 — Windows wallpaper breakthrough

Immediately investigate the combined WorkerW sequence and the precise top-level sibling topology.

Run the real desktop capture and live-audio experiment if a usable layer is found.

Do not spend time repeating the closed DComp route.

While the hosting investigation proceeds, independent agents may work on AI model evaluation and the visualizer design/implementation without modifying shared hosting files.

## Phase 2 — real AI wallpaper analysis

Implement the model manager, model execution, cache, depth inference, segmentation and mask-quality evaluation.

Use the actual wallpaper source and a separate test set.

## Phase 3 — expanded audio intelligence

Extend DSP and shared audio feature frames without disrupting the existing capture pipeline.

Add the real high-resolution visualizer data.

## Phase 4 — native visualizers

Build the actual renderer styles.

Connect Studio preview to the same implementation.

Connect DiscoDock once available.

## Phase 5 — DiscoDock vertical slice

Deliver:

- Native dock.
- Music metadata.
- Playback controls.
- Audio-responsive animation.
- Embedded spectrum.
- Position and offsets.
- User settings.
- Persistent state.

Test while Seelen UI and PecoFence remain active.

## Phase 6 — Studio expansion

Add the Wallpaper, Audio, Visualizer, DiscoDock, Compatibility and Presets workspaces.

Ensure every control changes actual engine state.

## Phase 7 — Magic Wand and automatic desktop observer

Automate wallpaper analysis and application.

Add conflict detection and notifications.

## Phase 8 — creator packages and Workshop

Implement `.ddpkg` safely.

Add optional Steam integration after the app identity and Steamworks dependencies are confirmed.

## Phase 9 — wider platform support

Only after the Windows experience is proven:

- macOS native adapter.
- Linux native adapter.
- Platform capability probing.
- Honest per-platform feature parity.

---

# 19. REQUIRED WORKING STANDARDS

For every implementation:

1. Write real production code.
2. Add tests.
3. Run format.
4. Run strict Clippy.
5. Run workspace tests.
6. Run frontend tests and typecheck.
7. Build release binaries.
8. Test actual IPC.
9. Test actual Studio behavior.
10. Test hardware-sensitive behavior on real hardware.
11. Profile before optimizing.
12. Update documentation.
13. Commit in logical increments.

Use conventional commits.

Never claim a task passed when only a mock test passed.

For every important capability state whether it is:

- Implemented.
- Unit-tested.
- Integration-tested.
- Hardware-tested.
- Visually verified.
- Not verified.
- Blocked by environment.

Keep evidence under a dedicated temporary diagnostics directory. Do not commit personal wallpapers, raw audio, model weight files, personal process dumps or private machine details.

Use the existing canonical `scripts/check.ps1` as the authoritative baseline and extend it thoughtfully.

Do not make a test suite slower or less reliable simply to increase its apparent coverage.

---

# 20. FINAL PRODUCT EXPECTATION

DiscoDesk must feel like one coherent product.

A user should be able to:

1. Install DiscoDesk.
2. Select their current desktop wallpaper.
3. Have AI analyze its depth and foreground automatically.
4. Correct masks when needed.
5. Enable music reaction.
6. Play music in Spotify, YouTube, Apple Music, Tidal or another supported player.
7. See the actual desktop wallpaper respond naturally.
8. See DiscoDock respond to the same music.
9. Use an embedded spectrum in the dock.
10. Change the spectrum style and position.
11. Control music without opening the player.
12. Customize the desktop experience in Studio.
13. Save complete visual profiles.
14. Package their own desktop experience.
15. Share and discover creator packages.
16. Detect and understand compatibility conflicts.
17. Keep the application running locally without a cloud dependency.

A wallpaper's original artwork must remain recognizable.

The product must not feel like a chaotic music visualizer pasted over the desktop.

The music response should be intelligent, controlled and visually pleasing.

**The ultimate goal is not to create another wallpaper utility. It is to create a complete music-aware desktop environment for people who care about music, visuals and customization.**

Start by verifying the repository and executing Phase 1. Do not stop after reporting research findings. Continue into the independent implementation phases and deliver working, tested slices.

At every stage, preserve the user's working desktop and report exactly what the actual machine has demonstrated.