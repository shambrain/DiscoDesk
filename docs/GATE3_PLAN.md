# Gate 3 plan and result

**Gate:** 3 — Windows desktop hosting, integration and production runtime.
**Baseline:** `a5bbef7` (Gate 2 released).

This file records the plan *and* the outcome together. The first pass closed with Gate 3
partly blocked by a misdiagnosis; the follow-up fixed the swap-chain present and the
placement analysis, and every acceptance criterion is now met on this machine.
Per-criterion evidence is in `docs/GATE3_RESULTS.md`; architecture is in
`docs/ADR/0015`.

## Scope

1. Research the Windows hosting mechanism from primary sources and record the risks
   (`docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md`).
2. Add a native host: a window in the shell's desktop stack, a swap chain per monitor, the
   existing shader and pipeline.
3. Keep the desktop usable: no input capture, no topmost window, no shell modification.
4. Lifecycle: start/stop, Explorer restart, display change, wallpaper change, engine
   shutdown, device loss.
5. Engine orchestration on its own thread; IPC commands; Studio controls; telemetry CLI
   flags; a diagnostic script that records evidence.
6. Do not regress Gates 0–2.

## What was built

| Piece | Location |
|---|---|
| Host window, shell discovery, message pump, lifecycle events | `crates/dd-platform/src/desktop_host.rs` |
| Shared pipeline + surface rendering | `crates/dd-renderer/src/{pipeline,surface}.rs` |
| Engine host thread, monitor sessions, wallpaper monitoring | `apps/discodesk-engine/src/desktop.rs` |
| `StartDesktopHost`, `StopDesktopHost`, `GetDesktopHostStatus` | `crates/dd-ipc`, engine, Tauri commands |
| Studio desktop panel | `apps/discodesk-studio/src/{WallpaperPanel.tsx,wallpaper.ts}` |
| `--host-status/--host-start/--host-stop` | `apps/discodesk-telemetry` |
| Evidence script | `scripts/gate3-diagnostic.ps1` |
| Placement diagnostics | `crates/dd-platform/examples/{desktop_tree,host_probe,toplevel_probe}.rs` |

## Not delivered on this machine

- **Visible animation behind the icons.** The shell on this machine does not create the
  wallpaper `WorkerW` layer, and neither a `Progman` child nor a top-level window at the
  bottom of the Z-order ends up behind the icons. The host reports
  `dedicatedLayer: false` instead of claiming success. Details and screenshots in
  `docs/GATE3_RESULTS.md` §4.
- **Fullscreen / battery / sleep suspension**, GPU timestamp queries and the soak test are
  not implemented; they are recorded as outstanding.
- **Cross-process isolation**: the documented DPI reset makes a separate host process the
  right long-term shape; it is not part of this change.

## Sequencing for the next pass

1. Validate placement on a vanilla Windows 10/11 shell (no third-party shell tools) and
   record the result there.
2. If the engine process pays the documented DPI reset, move the host into its own
   process with a small IPC contract.
3. Add fullscreen/occlusion suspension and a long-run soak with GPU timings.
4. Only then start the Magic Wand (Gate 4), which depends on reliable hosting plus
   presets.
