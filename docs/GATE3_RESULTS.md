# Gate 3 results

**Status: delivered and verified on hardware.** The desktop wallpaper layer is hosted by the
engine and composites behind the icon layer, and it renders the analysis-driven,
audio-responsive pipeline. Two defects found by running it (a missing swap-chain present and
a style-bit misread) are fixed; `docs/GATE3_ROOT_CAUSE.md` has the measurements.

Labels: **IMPLEMENTED**, **AUTOMATED-TESTED**, **HARDWARE-TESTED**, **VISUALLY-VERIFIED**,
**NOT-VERIFIED**, **BLOCKED-OWNER** (needs a user decision, not code).

---

## 1. What the acceptance criteria now have behind them

| Criterion | State | Evidence |
|---|---|---|
| The desktop itself shows the renderer's frames | **VISUALLY-VERIFIED** | Nine desktop points matched the source image exactly (delta 0) while the Windows wallpaper was a different image |
| The host sits behind the icon layer, not above it | **HARDWARE-TESTED** (structure) | `desktop_tree`: host is a child of the full-screen `WorkerW` (z-order 717); the icon `WorkerW` with `SHELLDLL_DefView` is 716 |
| Visible behind icons, with icons drawn | **VISUALLY-VERIFIED** | `desktop-icons-acceptance.png`: the full icon grid drawn over the hosted image, which is not the Windows wallpaper |
| Real system audio reaches the shader | **VISUALLY-VERIFIED** | WASAPI loopback; band matrix; `audioBass`/`audioEnergy` reported per monitor; desktop brightness tracks them |
| Frames at a sane rate | **HARDWARE-TESTED** | 0.64-0.73 ms per render+present; 30-60 fps; `occluded: 0` |
| Studio/telemetry control, honest status | **IMPLEMENTED**, **AUTOMATED-TESTED** | `visible` stays `false` / `compositing: "not-verified"` until a screenshot says otherwise |

## 2. The two defects, and why they mattered

1. **The swap chain was never presented.** wgpu 30 discards a `SurfaceTexture` on drop unless
   `Queue::present` is called. The host therefore drew frames it threw away: the window kept
   its black GDI background, every acquire was throttled to about 1 Hz, and the status still
   counted "presented" frames. This is the defect that made the desktop black, and it is
   invisible to every internal metric except frame timing.
2. **`WS_EX_LAYERED` was misread.** `WS_EX_LAYERED` is `0x00080000`; the wallpaper window's
   `ex = 0x080000A0` is `NOACTIVATE | TOOLWINDOW | TRANSPARENT`. An earlier pass treated it
   as layered and recorded a placement that was not the cause. The host is now placed as the
   classic technique prescribes: a child of the full-screen `WorkerW` the shell creates for
   the wallpaper.

Both are fixed in `crates/dd-renderer/src/surface.rs` and `crates/dd-platform/src/desktop_host.rs`.

## 3. Implemented and automated-tested

| Item | State |
|---|---|
| Shell discovery: Explorer-owned, size-validated `WorkerW`; layered windows rejected as parents; `Progman`/`DefView` fallbacks | **IMPLEMENTED**, **AUTOMATED-TESTED**, **HARDWARE-TESTED** |
| Host window: child of the wallpaper layer, `HTTRANSPARENT`, `WS_EX_NOACTIVATE` | **IMPLEMENTED**, **HARDWARE-TESTED** |
| Shared pipeline + per-surface swap chains on one device (per-format pipeline) | **IMPLEMENTED**, **AUTOMATED-TESTED**, **HARDWARE-TESTED** |
| Engine host thread: sessions, paced rendering, parent checks, rate-limited rehost | **IMPLEMENTED**, **HARDWARE-TESTED** |
| Wallpaper change detection (digest every 5 s) **and selected-source change** | **IMPLEMENTED**, **HARDWARE-TESTED** |
| Device-loss exit path | **IMPLEMENTED**, **NOT-VERIFIED** on hardware |
| IPC: `StartDesktopHost`, `StopDesktopHost`, `GetDesktopHostStatus` | **IMPLEMENTED**, **AUTOMATED-TESTED** |
| Per-monitor status now carries `format`, `occluded`, `lastFrameMicros`, `audioBass`, `audioEnergy`, `audioOnset` | **IMPLEMENTED**, **HARDWARE-TESTED** |
| Studio desktop panel | **IMPLEMENTED**, **AUTOMATED-TESTED** |
| Telemetry CLI: `--select`, `--host-start/--host-stop/--host-status`, `--intensity`, `--settings` | **IMPLEMENTED** |
| `scripts/gate3-diagnostic.ps1` | **IMPLEMENTED** |
| `crates/dd-renderer/examples/surface_probe.rs` (surface path in isolation) | **IMPLEMENTED**, **HARDWARE-TESTED** |
| `crates/dd-renderer/examples/audio_response_probe.rs` (shader response to audio) | **IMPLEMENTED**, **HARDWARE-TESTED** |

## 4. Measured numbers

Hardware: Windows 10 Pro 19045.7846, 3440x1440 at 150 %, 60 Hz, RX 6700 XT (Dx12), console
session, Seelen UI + PecoFence + Windhawk running.

```text
surface_probe (plain top-level window, 3 s)   177 frames, 15.4 ms average  (60 Hz vsync)
desktop host                                  lastFrameMicros 642-729, occluded 0
wallpaper upload                              2-3 ms (4124x2626 or 7680x2160 source)
analysis (cache hit)                          13 ms, pipeline v3
```

Audio (WASAPI loopback, Behringer UMC 202HD, 44.1 kHz stereo):

```text
band routing        each test tone peaked in its own band (0.85-0.88)
shader response     silent 90.16 -> loud 93.53 mean brightness (+3.74 %), max channel 231
desktop, live music correlation(brightness, energy) 0.454, correlation(brightness, bass) 0.507
desktop, 100 Hz tone over music   +0.37 mean levels, correlation 0.689
```

The shader's audio terms are capped (8 % linear lift, 2 % parallax), so a few levels out of
255 is the intended ceiling, not a measurement fault.

## 5. What was believed at the time, and why it was wrong

An earlier pass recorded Gate 3 as blocked because `NoActiveDesktop = 1` prevented the shell
from creating the wallpaper layer, and because child windows of `Progman` were "not
composited". The measurements in this repository now show:

- The `0x052C` pair `(0xD, 1)` splits the desktop on this build regardless of that policy, and
  the full-screen `WorkerW` it creates is a usable, compositing parent.
- The "not composited" observations were unpresented swap chains: the window was there, the
  frames were not.

`NoActiveDesktop` is still `1`. Nothing about Group Policy, `HideIcons`, the wallpaper
files, Explorer or the shell extras was changed for the verified run, except the one
authorised experiment whose restore is recorded in `docs/GATE3_ROOT_CAUSE.md` and
`docs/IMPLEMENTATION_STATE.md`.

## 6. Icons drawn over the wallpaper (owner-authorised, restored)

The machine runs with `HideIcons = 1`, so the icon layer is normally empty. With the owner's
authorisation it was cleared for one capture and restored afterwards:

1. Close Explorer, **wait for it to exit**, then write `HideIcons = 0` and start Explorer.
   Writing it while Explorer is still alive does not work: Explorer persists its own
   "show desktop icons" view state during shutdown and overwrites the value.
2. Start the host (which re-sends the `0x052C` split after the Explorer restart) and capture.
3. Restore with `WM_COMMAND 0x7402` to `SHELLDLL_DefView`, which is the same toggle the
   desktop context menu uses; it hides the icons and leaves `HideIcons = 1`.
   `desktop_tree` confirms `SysListView32 vis=false` afterwards.

The capture (`desktop-icons-acceptance.png`) shows the full icon grid and the taskbar drawn
over the hosted `wallhaven-ogwd9l.png` image, while the Windows wallpaper is
`wallhaven-lywpjl.jpg` - the icons are above the host, the host is above the shell's own
wallpaper.

## 7. Not verified, and why

- **Multi-monitor hosting**: one attached display.
- **Explorer restart / device loss recovery**: implemented, not exercised on hardware.
- **Long soak**: not run.

## 8. Gates 0-2 regression

Rust test suite, frontend tests and `scripts/check.ps1` results are in the completion report
for the commit that carries this file. No Gate 0-2 contract, test or document was removed.
