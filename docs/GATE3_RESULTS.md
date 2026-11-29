# Gate 3 results

**Status: partially delivered.** The hosting subsystem is implemented and integrated; the
desktop on this machine does not composite it, and this document records exactly what was
observed rather than what was hoped for.

Labels: **IMPLEMENTED**, **AUTOMATED-TESTED**, **HARDWARE-TESTED**, **VISUALLY-VERIFIED**,
**NOT-VERIFIED**, **BLOCKED-ENVIRONMENT**.

---

## 1. Research

`docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md` — primary sources with quotations:
`IDesktopWallpaper`, `FindWindowEx`, `SetParent` (including the documented DPI reset),
`WM_DISPLAYCHANGE`/`WM_SETTINGCHANGE`, DXGI swap-chain constraints, wgpu's
`SurfaceTargetUnsafe` contract, and Lively's own reported failure modes (licence:
GPL-3.0 — behaviour studied, no code copied).

Key finding: **there is no documented API that renders into the desktop background**, and
`Progman`/`WorkerW`/`0x052C` are undocumented shell behaviour.

## 2. Implemented

| Item | State |
|---|---|
| Shell discovery (Explorer-owned, size-validated `WorkerW`; `Progman` fallback) | **IMPLEMENTED**, **AUTOMATED-TESTED** (guards, empty rect), **HARDWARE-TESTED** (window created) |
| Host window: child of the desktop layer, `HTTRANSPARENT`, `WS_EX_NOACTIVATE`, bottom of siblings | **IMPLEMENTED**, **HARDWARE-TESTED** (created, full size, alive) |
| Shared pipeline + per-monitor swap chains on one device | **IMPLEMENTED**, **AUTOMATED-TESTED** (pipeline refactor keeps 38 tests green; surface API refuses null/empty) |
| Engine host thread: sessions, paced rendering, parent checks, rate-limited rehost | **IMPLEMENTED**, status/unit tested |
| Wallpaper change detection (digest every 5 s, cache reused) | **IMPLEMENTED** |
| Device-loss exit path | **IMPLEMENTED**, **NOT-VERIFIED** on hardware |
| IPC: `StartDesktopHost`, `StopDesktopHost`, `GetDesktopHostStatus` | **IMPLEMENTED**, **AUTOMATED-TESTED** |
| Studio desktop panel (start/stop, per-monitor state, events, honest "not composited") | **IMPLEMENTED**, **AUTOMATED-TESTED** (5 view-model tests, 59 frontend tests) |
| Telemetry CLI host flags | **IMPLEMENTED** |
| `scripts/gate3-diagnostic.ps1` (screenshots, hashes, start/stop, report) | **IMPLEMENTED** |

## 2b. Two engine defects found by running it, both fixed

1. **The desktop surface format differs from the offscreen one.** The surface reports
   `Bgra8UnormSrgb` while the preview target is `Rgba8UnormSrgb`; drawing the shared
   pipeline into it failed validation. Each `DesktopView` now builds the same
   `WallpaperPipeline` for *its* format (same shader, same layouts), and the offscreen
   path is unchanged.
2. **A GPU validation error aborted the whole engine.** Nothing captured uncaptured wgpu
   errors, and `panic = "abort"` means the process died, taking audio and IPC with it.
   The device now installs an `on_uncaptured_error` handler that records the error, and
   `check_device` surfaces it as `DeviceError` for the host to recover from.

## 2c. A working host session (not composited)

With the display at 3440x1440, `StartDesktopHost` produced a real session:

```text
adapter: AMD Radeon RX 6700 XT (Dx12)
monitor: ...XMI34B1...  host 3440x1440, wallpaper 4124x2626, 2 ms upload
frames: 5 after ~4 s   (presentation is throttled because the window is not visible)
visible: false   dedicatedLayer: false
```

So window creation, device creation, upload, surface configuration and presentation all
run. What does not happen on this machine is the shell compositing the window into the
desktop.

## 3. Real desktop attempt — what the screen showed

Windows 10 19045, 3840×2160 at 200 %, one attached display, wallpaper
`wallhaven-lywpjl.jpg` (4124×2626, sha256 `132191b1…`, unchanged throughout).

Three placements were tried, each captured with a DPI-aware full-screen screenshot:

| Placement | Result |
|---|---|
| Child of the `WorkerW` after `Progman` (classic technique) | No such full-screen `WorkerW` exists; the naive lookup attached to a 129×36 window owned by another app, and nothing appeared |
| Child of `Progman`, bottom and top of its children | Window created and `IsWindowVisible`, full size; **no pixels composited** |
| Top-level `WS_POPUP` below `Progman` / at `HWND_BOTTOM` | Composited, but it **covers the desktop icons** |

`0x052C` returns success with both `wParam` 0 and 0xD, before and after an Explorer
restart, and still no wallpaper layer appears.

The machine's desktop is customised: `PecoFence` fences, `Seelen UI` (Tauri dock/toolbar)
and `Windhawk`. It was then tested again with that shell **stopped**: `seelen-ui`,
`pecofence` and its watchdog were exited and Explorer restarted, so the standard Windows
shell was in charge. The result did not change.

A second discovery from that pass: the machine runs with **desktop icons hidden**
(`HKCU\...\Advanced\HideIcons = 1`, because PecoFence draws them). The wallpaper layer is
built around the icon view, so `HideIcons` was set to `0`, the change applied and Explorer
restarted. Icons appeared, and `0x052C` still produced no full-screen `WorkerW`.

A fourth attempt parented the host window into `SHELLDLL_DefView` itself, below its icon
list (some builds paint the wallpaper there). It was not composited either.

The evidence supports one conclusion:

> On this installation, the desktop is a DWM-composited surface: no `WorkerW` wallpaper
> layer is created, and child windows of `Progman`/`SHELLDLL_DefView` are not composited.
> Window creation, sizing, visibility, device creation, upload and presentation all work;
> being *behind the icons* does not happen here.

The environment was restored afterwards: `Seelen UI`, `PecoFence` (with its watchdog) and
`HideIcons = 1` are back, and the desktop screenshot confirms the fences and dock are as
they were.

**Result: BLOCKED-ENVIRONMENT for the "desktop displays the animated wallpaper" criterion.**

Screenshots and logs are under `%TEMP%\discodesk-gate3-diagnostic\`:
`probe-desktop.png`, `probe-progman.png`, `probe-top.png`, `probe-toplevel.png`,
`probe-toplevel-bottom.png`, `probe-child-plain.png`, and the `host_probe*.log` files.

## 3b. Root cause (read this before concluding anything about the technique)

A read-only audit found the actual blocker: this installation has Group Policy
**`NoActiveDesktop = 1`** (plus `NoComponents`/`NoAddingComponents = 1`), which disables
the desktop component model the shell uses to create the wallpaper `WorkerW` layer.
`Progman` is a legacy, non-topmost, non-`NOREDIRECTIONBITMAP` window with no `WorkerW`
child, and a top-level window lands directly *above* it rather than between wallpaper and
icons. Full evidence, every placement and the z-order dump:
`docs/GATE3_ROOT_CAUSE.md`.

Owner authorisation was given for one controlled experiment. Findings:

- `NoActiveDesktop = 0` plus a fresh Explorer did **not** create the layer.
- With the policy off, icons shown, `Seelen UI`/`PecoFence` paused and Explorer restarted,
  the layer still did not exist for `(0,0)` / `(0xD,0)`.
- **`0x052C` with `wParam = 0xD, lParam = 1` did split the desktop** (a visible top-level
  `WorkerW` owning `SHELLDLL_DefView`, plus a full-screen `WorkerW` child of `Progman`).
- After the split, a host window at the bottom of either `WorkerW` was still not visible
  beyond a few edge pixels: the wallpaper is composed above GDI children in that layout.

Everything was restored afterwards (`NoActiveDesktop = 1`, `HideIcons = 1`, Seelen UI,
PecoFence and its watchdog relaunched), verified by screenshot. The wallpaper file was
never modified.

## 4. What was not run, and why

- The host was **not started** through `StartDesktopHost` on the live desktop during this
  session: the machine was in active use (a full-screen video kept returning), and starting
  the host would place a black window over it. Earlier placement experiments already
  restarted Explorer once; further disruption was not justified without the user's
  agreement.
- Consequently there are **no frame-rate or GPU numbers for desktop hosting**. The only
  performance figures in the repository are Gate 2's offscreen measurements.
- Multi-monitor hosting, Explorer-restart recovery and wallpaper-change reload are
  implemented but **NOT-VERIFIED** on hardware (one attached display; no safe restart while
  the session is in use).

## 5. Gates 0–2 regression

- Rust: **352 tests** pass (`6` ignored hardware tests run deliberately).
- Frontend: **59 tests**, `tsc` clean.
- `scripts/check.ps1` and CI status are recorded in the completion report.

## 6. Honest summary

The delta this gate adds is real software: a native host subsystem, shared GPU pipeline,
surface rendering, engine orchestration, IPC, Studio controls, monitoring and diagnostics.
On this machine the desktop is not animated, and the repository says so in the status, the
docs and this file. The next step is validation on a vanilla shell, then the separate host
process the DPI evidence argues for.
