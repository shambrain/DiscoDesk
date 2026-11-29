# Windows desktop hosting

**Status:** implemented in the engine, wired to the Studio and the telemetry CLI, and
unit-tested. **Visual verification on this machine is not achieved** — see §6 and
`docs/GATE3_RESULTS.md`. Nothing below claims otherwise.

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

1. Send `0x052C` to `Progman` (first `wParam = 0xD`, then `0`). Undocumented.
2. Find an Explorer-owned top-level `WorkerW` that covers at least 640×480 and does not
   contain `SHELLDLL_DefView`. That is the wallpaper layer; typical desktop apps also own
   tiny `WorkerW` message windows, which must be rejected.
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

Windows 10 19045, one display (3840×2160 at 200 % for most of the session, then
3440×1440 at 150 %), with a customised shell (`PecoFence`, `Seelen UI`, `Windhawk`).

- `0x052C` succeeds but **no full-screen `WorkerW` appears**, before or after an Explorer
  restart.
- A host window parented to `Progman` is created, is `IsWindowVisible`, is full size, and
  is **not composited** on screen.
- A host window parented into `SHELLDLL_DefView` below its icon list is not composited
  either.
- A top-level host window is composited and covers the icons, at `HWND_BOTTOM` too.
- With `Seelen UI` and `PecoFence` stopped and the **standard Windows shell** in charge
  (Explorer restarted), the result was identical.
- The machine normally runs with desktop icons hidden (`HideIcons = 1`). Showing them and
  restarting Explorer did **not** make the wallpaper layer appear.

A real host session does run: device created, one 3440×1440 surface, the 4124×2626
wallpaper uploaded in 2 ms, frames presenting. The shell simply does not composite the
window into the desktop.

So the host is implemented and reports `dedicatedLayer: false` here. The desktop is not
animated on this machine, and the product must not say it is. What a vanilla shell does
is not something this machine can demonstrate; that verification requires a machine with
the standard Explorer wallpaper layer.

## 7. Troubleshooting

| Status | Meaning |
|---|---|
| `idle`, `running: false` | nothing has been started |
| `starting` | thread alive, no monitor session yet (discovery or first upload in progress) |
| `running: true`, `monitors: 0`, `error` | start failed; the message names the monitor and the reason |
| `dedicatedLayer: false` | the window exists but the shell is not compositing it as wallpaper |
| `alive: false` | the parent window died (Explorer restart); a rebuild is scheduled |
| `frames` not increasing | presentation is failing or the surface is occluded; check `error` and the engine log |
