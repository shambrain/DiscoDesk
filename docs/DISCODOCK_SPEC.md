# DiscoDock

A compact, topmost bar at the edge of the screen that carries the audio visualizer -- and,
later, transport controls and the current track.

Status is recorded per item below. **Implemented** means the code exists and its unit and
integration tests pass; **Hardware-verified** means it was run on the reference machine
(Windows 10 Pro 19045.7846, 3440x1440 @ 60 Hz, RX 6700 XT on DX12) with Seelen UI, PecoFence
and Windhawk running; **Visually-verified** means a screen capture of the real desktop shows
it. Nothing here is claimed from the fact that a crate compiles.

---

## 1. Invariants

1. The dock is a normal top-level popup that the engine owns. It is **not** a taskbar
   replacement, does not register as an app window (`WS_EX_TOOLWINDOW`), and never takes
   focus (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`).
2. It never touches the wallpaper. It does not call `IDesktopWallpaper`, does not parent
   itself to `WorkerW`, and does not change the desktop layout.
3. Until transport controls exist, hit testing answers `HTTRANSPARENT`: a dock that is
   visible but cannot do anything must not swallow desktop clicks.
4. Visibility is a claim gate. The engine reports that a window exists, its rectangle and
   its presented frame count; it never reports "visible". Only a capture proves that.
5. Settings are declarative data validated by the engine. A corrupt or hand-edited file
   falls back to defaults and says so in the event list.
6. No frame-rate `SetWallpaper`, no strobing, no synthetic "spectrum" that is not the
   captured audio.

## 2. Pieces

| Path | Responsibility |
|---|---|
| `crates/dd-dock/src/settings.rs` | `DockSettings` (edge, size, scale, offsets, margin, radius, opacity, accent, visualizer, `enabledOnStart`, `autoHide`), sanitising and the persisted schema version. |
| `crates/dd-dock/src/layout.rs` | Pure placement: monitor area + settings -> `DockLayout { x, y, width, height }` for each edge and axis. |
| `crates/dd-dock/src/store.rs` | Versioned JSON persistence, atomic replace through a per-write temporary file. |
| `crates/dd-platform/src/dock_window.rs` | The HWND: class registration, rounded region (`SetWindowRgn`), topmost placement, message pump, `client_size`. |
| `crates/dd-renderer/src/dock.rs` | `DockRenderer`: one device, one swap chain, the chrome pipeline and the visualizer composite. |
| `crates/dd-renderer/shaders/dock_chrome.wgsl` | Rounded card, accent edge, top wash. |
| `crates/dd-renderer/shaders/dock_layer.wgsl` | Samples the visualizer texture into an inset, rounded band. |
| `apps/discodesk-engine/src/dock.rs` | `DockService`: the owning thread, status snapshot, settings persistence, monitor work-area polling, recovery. |
| `apps/discodesk-studio/src/DockPanel.tsx` | Start/stop, edge, style, "open with the engine", status readout. |

The dock thread owns the window, the device and the frame loop. The IPC thread only reads a
status snapshot and writes settings, so a slow or stuck compositor cannot block a client and
a client cannot stall the dock's frames.

## 3. Layout

`DockLayout::compute(area, settings)` places the dock against the **work area**
(`GetMonitorInfoW().rcWork`), so it sits above the taskbar rather than under it. The
fallback to the full monitor exists only for the case where the work area cannot be read.
The work area is re-read every 2 s so a taskbar or resolution change is picked up without
restarting the dock.

Defaults: 560 x 92 physical pixels, 14 px margin, bottom edge, 24 px corner radius, 0.94
opacity, brand cyan accent `[0.03, 0.85, 0.91]` (sRGB 0..1, the same units the visualizer
settings use).

## 4. Rendering

One frame is:

1. the visualizer rendered into its own `Rgba8UnormSrgb` texture at the **inset** size
   (`window - 10 % of the height` of padding, floor 6 px, ceiling 14 px), and
2. the swap chain cleared to black, the chrome drawn with a full-screen triangle, then the
   visualizer texture composited into the inset with a rounded mask.

The visualizer's own `backgroundAlpha` is forced to `0` in the dock: the chrome *is* the
background, so a second backdrop would hide the accent edge and lighten the card.

Chrome colours are written as **linear** values in the shader; the sRGB target encodes them
once. `0.0055` therefore displays as roughly `#121219`, not mid-grey.

## 5. Persistence

`%LOCALAPPDATA%\DiscoDesk\dock.json`, version 1:

```json
{ "version": 1, "dock": { "edge": "bottom", "width": 560, "height": 92, ... } }
```

Writes go to `dock.json.<pid>.<sequence>.tmp` and are renamed into place, so a crash cannot
leave a half-written file and two engine instances cannot rename each other's temporary.

## 6. IPC

| Command | Payload | Result |
|---|---|---|
| `StartDock` | - | the dock status |
| `StopDock` | - | the dock status |
| `GetDockStatus` | - | the dock status |
| `SetDockSettings` | `{ "settings": { ... } }` | the dock status after the change |

The status carries `running`, `x`, `top`, `width`, `height`, `frames`, `occluded`,
`uptimeMs`, `frameMicros`, `adapter`, `error`, the complete `settings` and a bounded event
list. `settings` is validated by the engine (serde schema + finite checks); `SetDockSettings`
refuses an unknown field.

## 7. Verification

### 7.1 Implemented and unit-tested

- `dd-dock`: 21 tests -- layout for every edge, sanitising, versioned round trip, malformed
  JSON, newer-format refusal, NaN refusal, concurrent writers.
- `dd-renderer`: 56 tests, including both dock shaders parsed and validated by naga
  (without a GPU, so CI catches WGSL errors).
- `discodesk-engine`: dispatcher tests cover all four commands; `StartDock` is skipped in the
  dispatcher test because it would put a real window on the developer's desktop.

### 7.2 Hardware-verified on this machine

- The dock window is created and placed by the engine thread: `x=1440, top=1283,
  560x92` on a 3440x1440 desktop with a 51 px taskbar -- i.e. centred on the work area, not
  on the full monitor. 219 frames in 4 s, `occluded=0`, ~15.5 ms per frame with a 60 Hz
  FIFO swap chain.
- The window is topmost, visible, not DWM-cloaked, and is the window hit-tested at its
  centre (`WindowFromPoint`), with `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`.
- A synthetic-spectrum probe (`cargo run -p dd-renderer --example dock_surface_probe`) draws
  the chrome and the visualizer band and presents them; the capture shows the cyan edge, the
  near-black card and the inset band.
- With live system audio the engine's own dock shows the bars: the capture at
  `%TEMP%\discodesk-gate3-audio-desktop\dock-live-final.png` is the running engine, no probe.
- `StartDock`/`StopDock`/`GetDockStatus`/`SetDockSettings` were exercised through
  `discodesk-telemetry --dock-*` against the real engine.

### 7.3 Visually-verified

- `%TEMP%\discodesk-gate3-audio-desktop\dock-live-final.png`: the dock over the live desktop,
  bars driven by the machine's system audio, above the taskbar.
- `studio-dock-panel.png`: the Studio panel in the release build, showing the dock running at
  `bottom` (560x92 at 1440,1283), 547 frames presented, 0 occluded.

### 7.4 Not verified

- Multi-monitor placement: `monitorId` is stored but the dock always anchors to the primary
  monitor.
- Display scale changes during a run: the surface follows the client size, but no
  mixed-DPI scenario has been captured.
- `autoHide`, offsets and scale are persisted and validated but have no UI and no hardware
  footage.
- Occlusion recovery: `occluded` stayed 0, so the "swap chain refused" path was not
  exercised by a real occluding window.
- Media metadata, transport controls and album art: not implemented.

### 7.5 Known limitation: one client is served at a time

The engine answers one connection at a time. The Studio holds its connection for the life of
its window, so a diagnostic client such as `discodesk-telemetry` cannot be served while the
Studio is open; with a stale handle still held (a WebView2 child can keep the inherited pipe
handle after its parent is killed) the listener even reports `All pipe instances are busy`
and the open connection blocks everything behind it. The dock does not depend on this, but a
future client does; serving connections concurrently is a follow-up change.

## 8. Diagnostic capture

```
# Show the dock, read its status, capture the strip above the taskbar
target\release\discodesk-telemetry.exe --dock-start
ffmpeg -f lavfi -i "ddagrab=output_idx=0:framerate=10" -frames:v 1 \
       -vf "hwdownload,format=bgra" -y dock.png
```

`ddagrab` (Desktop Duplication) is used rather than GDI `BitBlt`: a topmost window with a
flip-model swap chain can be promoted to an overlay plane that GDI captures as black.

## 9. Defects found while building this slice

| Symptom | Cause | Fix |
|---|---|---|
| The whole window was black, even the clear colour | The visualizer target lacked `TEXTURE_BINDING`, so the composite's bind group was invalid and wgpu invalidated the entire command buffer | Added the usage; a validation scope on the first frames now reports this class of error instead of a black window |
| The card covered only the left two thirds of the window | The full-screen triangle's UVs were `0..3`, compressing the panel by 1.5x | UVs `0..2`, which maps NDC `-1..1` to `0..1` |
| `dock.json` writes failed with "file not found" under parallel test binaries | Two writers shared one temporary file name | Per-write temporary name (`pid` + sequence), plus a concurrency test |
| The dock sat on top of the taskbar | Placement used `rcMonitor` | Placement uses `rcWork` |
