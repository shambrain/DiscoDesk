# ADR-0014: Renderer ownership, GPU integration and the Studio preview

- **Status:** Accepted
- **Date:** 2026-11-28
- **Deciders:** discodesk-lead, systems-architect, graphics-engineer, tauri-ui-engineer
- **Gate:** 2

## Context

Gate 2 needs a real `wgpu` renderer driven by real analysis and real audio, visible
from the Studio. Three questions had no obvious answer and would be expensive to
change later:

1. **Which process owns the GPU device?** The architecture names `dd-renderer`
   inside `discodesk-engine`, but Gate 2 has no desktop host, so there is no window
   to present on yet.
2. **How does the Studio show what the renderer produced** without reimplementing
   the shader in a canvas?
3. **Does on-demand preview rendering fit the "no unnecessary work" rule** when the
   engine is supposed to keep running with nothing attached?

## Decision

1. **The engine owns the device and renders offscreen.** `dd-renderer` creates its
   `wgpu::Instance`/`Adapter`/`Device` lazily on the first preview request, renders
   into an `Rgba8UnormSrgb` texture, and copies it back to a host buffer. There is no
   surface and no swapchain, because a surface with no window on it would be
   decoration. Gate 3 adds the desktop host and can reuse the same pipeline with a
   surface target.
2. **The Studio displays encoded frames, not a re-implementation.** `GetPreviewFrame`
   returns one JPEG (base64) rendered by the engine, which the Studio shows in an
   `<img>`. The alternative — a WebGL/canvas approximation — would be a different
   renderer that merely looks similar, and the mission forbids presenting it as the
   actual one. The frame is labelled "Engine renderer" in the UI with its frame index
   and dimensions.
3. **Rendering is on demand and rate-limited.** No frame is rendered unless one is
   requested, and at most once per configured frame interval. The engine coalesces
   requests and reuses the last frame, so an engine with no Studio attached does no
   GPU work at all. This is the only honest way to meet "no unnecessary work while
   static" before a desktop host exists.
4. **`PROTOCOL_VERSION` stays 1.** The seven new commands are additive; an older
   client never sends them and an older engine answers `UnknownCommand`.

## Rejected

- **A second renderer in the WebView.** Different pipeline, different maths, and a
  preview that would not be evidence of the engine's output.
- **A dedicated preview process.** It would need its own device, its own copy of the
  analysis and its own reconnect logic, to show what the engine already has.
- **A shared-memory/NT-handle frame transport.** The extra machinery buys latency a
  wallpaper preview does not need; an encoded frame at ≤ 8 fps is ~400 KiB and
  comfortably inside the 1 MiB IPC frame limit. Raw RGBA would be 4–5 MiB and would
  require changing the frame contract.
- **Continuous rendering with the frame dropped.** Wasteful on a laptop and it would
  make "static scene" telemetry meaningless.

## Consequences

- Easier: one renderer, one shader, one set of measurements; the same code path can
  gain a surface in Gate 3 without moving ownership.
- Easier: the Studio stays a thin client. It cannot drift from the renderer.
- Harder: preview latency is bounded by JPEG encode + base64 + IPC. At 1280 px wide
  a frame is ~410 KiB and is produced in ~3.4 ms of CPU plus the encode; the Studio
  polls at 120 ms while motion is on.
- Harder: the frame is a snapshot, not a composited desktop surface. The UI says so.
- Now forbidden: claiming the Windows desktop is animated (Gate 3); sending raw
  frames over IPC; rendering continuously with no consumer.

## Verification

- `cargo test -p dd-renderer -- --ignored` renders on the real adapter and asserts
  determinism, resize and readback.
- `scripts/gate2-diagnostic.ps1` discovers the live wallpaper, analyses it, fetches
  frames and checks the desktop hash is unchanged.
- Measured on AMD Radeon RX 6700 XT (DX12): p50 **3.37 ms** per frame at 1280×814,
  first frame **19.6 ms** including pipeline creation, upload **2.4 ms** for a
  43.3 MB texture.

## References

- `docs/RENDERING.md`, `docs/IMAGE_PIPELINE.md`, `docs/IPC_PROTOCOL.md` §6.3.
- `ARCHITECTURE.md` §4 (process model), §9 (GPU renderer).
