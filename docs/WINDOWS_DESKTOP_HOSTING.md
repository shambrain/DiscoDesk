# Windows desktop hosting

**Status:** implemented in the engine, wired to the Studio and the telemetry CLI,
unit-tested, and **visually verified on this machine**: the desktop renders the pipeline's
frames behind the icon layer. Measurements and the two defects that were fixed are in §6
and `docs/GATE3_RESULTS.md`.

Decision record: `docs/ADR/0015`. Research and sources:
`docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md`.

---

## 1. What the host is

```text
IPC thread ── StartDesktopHost ──► host thread
                                   ├─ enable per-monitor DPI
                                   ├─ DesktopRenderer::new()  (one device, one pipeline)
                                   ├─ discover monitors + wallpapers (read-only)
                                   └─ per monitor:
                                        HostWindow  (child of the shell's desktop window)
                                        DesktopView (swap chain, wallpaper, maps)
                                   loop { pump messages; render due frames; verify parents }
IPC thread ◄── GetDesktopHostStatus ─ status snapshot (never blocks on the host)
```

The preview renderer and the desktop renderer use the same shader, the same
`WallpaperPipeline`, the same uniform layout and the same analysis maps. They differ only
in the target: an offscreen texture read back as JPEG, or a swap chain presented to a
window.

## 2. Placement

1. Send `0x052C` to `Progman` (measured pair: `wParam = 0xD, lParam = 1`; the others are
   kept as fallbacks). Undocumented.
2. Find an Explorer-owned top-level `WorkerW` that covers at least 640×480, does not
   contain `SHELLDLL_DefView`, and is not `WS_EX_LAYERED` (a layered window cannot composite
   children). That is the wallpaper layer; typical desktop apps also own tiny `WorkerW`
   message windows, which must be rejected.
3. Parent a `WS_CHILD` host window into it, sized to the monitor, sent to the bottom of
   the parent's children, `WS_EX_NOACTIVATE`, and `WM_NCHITTEST → HTTRANSPARENT`.
4. If step 2 finds nothing, parent into `Progman` and record `dedicatedLayer: false`.

Step 4 exists because the technique is shell behaviour, not an API. A host that cannot
place itself must say so — which it does, per monitor, in the status.

## 3. Lifecycle

| Event | What happens |
|---|---|
| Start | New host thread; device; discovery; one session per attached monitor that shows an image |
| Stop | Stop flag; loop exits; views drop (surfaces) then windows; `running: false` |
| Engine shutdown | `DesktopService::stop()` runs before audio stops, so the desktop returns first |
| Explorer restart | The parent dies, so the child dies. `is_alive()`/`parent_alive()` are checked every iteration; the session is rebuilt, rate limited to one attempt per 2 s |
| Display change | `WM_DISPLAYCHANGE` is posted to child windows; the host sets a flag and rebuilds all sessions (rects are re-read from the shell) |
| Wallpaper change | `WM_SETTINGCHANGE` reaches top-level windows only, so a change is picked up by the periodic rebuild path rather than that message; automatic monitoring is Gate 4 work |
| Device loss | The render error is recoverable; the host thread records it and exits, leaving the desktop restored rather than rendering black |
| Studio closes | Nothing happens: the host is in the engine |

## 4. What keeps the desktop usable

- The host is a **child** of the wallpaper layer, below the icon view. Clicks reach the
  icon view, which is above it.
- `WM_NCHITTEST` returns `HTTRANSPARENT`, so even if the shell reorders siblings the
  wallpaper cannot swallow a click.
- `WS_EX_NOACTIVATE`, never topmost, never a popup over applications: it cannot appear
  above a normal window, and it cannot take focus.
- No hooks, no `SetWindowsHookEx`, no input injection, no shell configuration changes.
- Stopping destroys the windows; the user's wallpaper was never modified, so it is
  visible again immediately.

## 5. Measurements and limits that are real

- One wgpu device for every monitor; one 43 MB wallpaper texture per monitor at 4K (the
  source image is dropped after upload).
- Frame pacing is the engine's existing interval (15/24/30/60), with `Fifo` presentation
  so the display refresh caps it too.
- Upload cost is the Gate 2 figure (2.4 ms for 4124×2626 on the RX 6700 XT).
- The host does **not** yet detect fullscreen applications, battery state or display
  sleep; those are Gate 3 remainder items tracked in `docs/IMPLEMENTATION_STATE.md`.

## 6. What this machine showed

Windows 10 Pro 19045.7846, 3440×1440 at 150 %, one display, 60 Hz, RX 6700 XT (Dx12), with
a customised shell (`PecoFence`, `Seelen UI`, `Windhawk`) all left running.

- `0x052C` with `(0xD, 1)` splits the desktop: the icon `WorkerW` becomes a separate
  top-level window, and a full-screen `WorkerW` owned by `Progman` becomes the wallpaper
  layer. Earlier sessions only tried `(0, 0)` and `(0xD, 0)`, which this build accepts and
  ignores.
- The wallpaper `WorkerW` reports `ex = 0x080000A0`. That is
  `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT`; `WS_EX_LAYERED` is
  `0x00080000`, so it is **not** layered. An earlier pass read the high bit as layered.
- The host window is a child of that layer, at the bottom of its siblings. `desktop_tree`
  shows it as `DiscoDeskWallpaperHost ... vis=true` under the wallpaper layer.
- **The desktop displays the rendered wallpaper.** With the Windows wallpaper set to
  `wallhaven-lywpjl.jpg` and the host rendering `wallhaven-ogwd9l.png`, nine desktop
  sample points matched the host's source image exactly (channel delta 0).
- The first working run was black and slow until `Queue::present` was called: wgpu 30
  discards a `SurfaceTexture` that is dropped without presenting. Frame timing was the
  only internal symptom (~1 s per frame, `occluded: 0`).
- Real system audio (WASAPI loopback) reaches the shader: the six bands route correctly,
  and the desktop strip's brightness tracks the smoothed bass and energy
  (`audioBass`/`audioEnergy` are in the per-monitor status).

After the fix: 0.64-0.73 ms per render+present at 30-60 fps, and a standalone surface probe
presents 177 frames in 3 s (60 Hz vsync).

The machine runs with desktop icons hidden (`HideIcons = 1`) by the user's own shell setup.
With the owner's authorisation that was cleared for one capture, which shows the icon grid
drawn over the hosted image (`desktop-icons-acceptance.png`), and then restored. See
`docs/GATE3_RESULTS.md` §6 for the exact sequence, including the Explorer-shutdown
overwrite that makes the naive registry write fail.

## 7. Troubleshooting

| Status | Meaning |
|---|---|
| `idle`, `running: false` | nothing has been started |
| `starting` | thread alive, no monitor session yet (discovery or first upload in progress) |
| `running: true`, `monitors: 0`, `error` | start failed; the message names the monitor and the reason |
| `dedicatedLayer: false` | the window exists but the shell is not compositing it as wallpaper |
| `alive: false` | the parent window died (Explorer restart); a rebuild is scheduled |
| `frames` not increasing | presentation is failing or the surface is occluded; check `error` and the engine log |
