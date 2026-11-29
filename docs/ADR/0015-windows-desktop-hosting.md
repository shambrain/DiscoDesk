# ADR-0015: Windows desktop hosting architecture

- **Status:** Accepted
- **Date:** 2026-11-28
- **Deciders:** discodesk-lead, systems-architect, platform-engineer, graphics-engineer
- **Gate:** 3

> **Update 2026-11-29 (later):** the host now composites on the measured machine. The first
> pass misread `WS_EX_NOACTIVATE` (0x08000000) as `WS_EX_LAYERED` (0x00080000) and never
> called `Queue::present`, so it recorded a placement change and an environment block that
> were not real. The decisions below stand; the "not composited" wording in decision 2 is
> historical. Measured evidence: `docs/GATE3_ROOT_CAUSE.md` and `docs/GATE3_RESULTS.md`.

## Context

Gate 2 renders offscreen and shows the result in the Studio. Gate 3 must put the same
rendered scene behind the Windows desktop icons, keep the desktop usable, and survive
Explorer restarts — using only what Windows actually offers.

The research (`docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md`) establishes that
Microsoft documents **no** API for rendering into the desktop background: the documented
surface is image files plus slideshow policy. The only real mechanism is a window placed
inside the shell's desktop window tree, which is undocumented and shell-dependent.

## Decision

1. **A host window in the shell's desktop stack, not a rewritten wallpaper file.** The
   host looks for the `WorkerW` window that Explorer creates behind the icons
   (`0x052C`), validates it (Explorer-owned, at least 640×480, not the window holding
   `SHELLDLL_DefView`), and parents a child window into it. This avoids continuously
   writing the user's wallpaper file and is the only route to real animation.
2. **Validated discovery, explicit fallback, no pretence.** If no dedicated layer
   exists, the host falls back to `Progman` and reports
   `dedicatedLayer: false`. The status exposes `visible` only when a dedicated layer is
   actually hosting, so the UI can say "window created, not composited" instead of
   claiming the desktop is animated.
3. **One device, one pipeline, one surface per monitor.** `dd-renderer::DesktopRenderer`
   owns a single instance/device/pipeline (`WallpaperPipeline`, shared with the offscreen
   preview) and creates `DesktopView`s, each a swap chain plus its own wallpaper and
   maps. Two monitors never mean two devices or two shaders.
4. **A dedicated host thread.** Windows messages and swap chains belong to the thread
   that created them. The engine's IPC thread only reads a status snapshot, so a slow or
   hung shell cannot block a client, and a client cannot stall rendering.
5. **Lifecycle from a real top-level window.** A child window never receives
   `WM_SETTINGCHANGE`, and a message-only window receives no broadcasts at all
   (documented). The host therefore relies on per-iteration `IsWindow` checks for the
   parent and a rate-limited rebuild (2 s) rather than a notification it cannot receive.
6. **Safety ordering is structural.** `MonitorSession` declares `view` before `host`, so
   Rust drops the surface before the window. A destroyed parent invalidates the surface
   one iteration later, never mid-frame.
7. **Opt-in.** Nothing is placed behind the icons until `StartDesktopHost` is sent.
   Starting the engine never changes the desktop.

## Rejected

- **Rewriting the wallpaper image at frame rate.** Documented, but it writes the user's
  file, flashes, fights slideshow, and cannot reach 60 fps.
- **A top-level window at the bottom of the Z-order.** Measured on this machine: it
  covers the desktop including the icons.
- **A second renderer in the Studio.** Would not be the engine's output.
- **Copying Lively's implementation.** Lively is GPL-3.0; the technique is older than
  Lively and is implemented here from documented APIs and observed behaviour.
- **A separate host process (for now).** The research documents that cross-process
  parenting forcibly resets the *child's* process DPI awareness. That argues for a
  separate host process eventually; it is not required to deliver Gate 3 and is recorded
  as the next structural step.

## Consequences

- Easier: the desktop scene and the Studio preview cannot drift; they share the pipeline.
- Easier: the host can be stopped and restarted without touching audio, analysis or the
  Studio.
- Harder: hosting depends on undocumented shell behaviour and must be validated per
  shell. On this machine's customised shell, no dedicated layer is produced, and the
  host reports that instead of animating.
- Harder: the engine process pays the documented DPI reset when parenting cross-process.
  The host re-reads sizes after parenting and reports `dedicatedLayer` per monitor.
- Now forbidden: claiming wallpaper hosting when `visible` is false; rendering to a
  surface whose window is gone; blocking the audio or IPC thread on presentation.

## Verification

- `dd-platform`: 20 tests, including the shell-independent discovery guards and an
  ignored test that creates and destroys a real host window.
- `dd-engine`: host status, monitor rectangle and event tests; the host thread's
  frame/loop code is exercised by the diagnostics script.
- `scripts/gate3-diagnostic.ps1`: starts and stops hosting through IPC, records screenshots
  and wallpaper hashes, and records visibility as observed rather than assumed.

## References

- `docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md`
- `docs/WINDOWS_DESKTOP_HOSTING.md`, `docs/GATE3_RESULTS.md`
