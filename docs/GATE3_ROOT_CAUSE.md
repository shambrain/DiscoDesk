# Gate 3 root cause: why the desktop stayed black, and what fixed it

**Verdict (corrected 2026-11-29, later on the same day):** the host placement was fine. The
desktop was black because **the swap chain was never presented**. wgpu 30 discards a
`SurfaceTexture` when it is dropped unless `Queue::present` is called, so the engine
reported hundreds of "presented" frames while the window kept showing its GDI background.
A second, smaller error was a misread style bit: the wallpaper `WorkerW` was believed to be
`WS_EX_LAYERED` when it is not, which made an earlier pass place the host in the wrong
window and record the wrong conclusion.

Both are fixed and verified against real desktop pixels and real system audio. The earlier
sections of this file are kept because they document the measurements that led here; where
they are wrong, they say so inline.

---

## 1. Host facts

| Item | Value |
|---|---|
| OS | Microsoft Windows 10 Pro, version 10.0.19045, build **19045.7846** (22H2), console session |
| Explorer | **10.0.19041.6159** |
| Display | 3440x1440 at 150 % scaling (physical pixels in a per-monitor-aware process), 60 Hz |
| GPU | AMD Radeon RX 6700 XT, driver 32.0.21045.29003, Dx12 backend |
| Shell extras | Seelen UI, PecoFence + watchdog, Windhawk (all left running) |
| Desktop wallpaper at test time | `wallhaven-lywpjl.jpg`, 4124x2626, sha256 `132191b1...f1cd6` (slideshow with one image) |

## 2. Direct3D/DXGI present: the actual blocker

Before the fix, with the host window created, alive and full size:

```text
frames: 4 after 3 s, 63 after ~30 s            (~1 frame per second)
lastFrameMicros: 1 007 455                     (a fixed ~1 s inside render+present)
occluded: 0                                    (the swap chain was not being refused)
desktop: black                                  (the window's GDI background, not a frame)
```

`occluded: 0` ruled out DXGI's occlusion path. A standalone probe that presented the same
`DesktopRenderer` to a plain top-level window reproduced the 1 s per frame exactly, which
ruled out the desktop parent and the shader. Reading the wgpu 30 source settled it:

```rust
// wgpu-30.0.2/src/api/surface_texture.rs
impl Drop for SurfaceTexture {
    fn drop(&mut self) {
        if !self.presented {
            self.detail.texture_discard();   // <- the frame is thrown away
        }
    }
}
```

`DesktopView::render` dropped the acquired texture instead of calling
`Queue::present`. The frame counter incremented, nothing reached the screen, and the swap
chain's buffer accounting throttled the next acquire to roughly once a second.

The fix is one line, plus the comment that had the wrong claim in it:

```rust
self.gpu.queue().submit(Some(encoder.finish()));
// `Queue::present` is the wgpu 30 presentation point. Dropping a `SurfaceTexture`
// without calling it discards the frame.
self.gpu.queue().present(frame);
```

After the fix, the same standalone probe presents **177 frames in 3 s** (15.4 ms average,
vsync-locked 60 Hz), and the desktop host reports **0.64-0.73 ms** per render+present at
30-60 fps with `occluded: 0`.

## 3. The style-bit misread (`WS_EX_LAYERED`)

`WS_EX_LAYERED` is `0x00080000`. The wallpaper `WorkerW` on this machine has
`ex = 0x080000A0`, which is `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT` —
**not** layered. An earlier pass read `0x08000000` as "layered", concluded that a layered
parent could not composite children, and moved the host to `Progman` at `HWND_TOP` while
recording that placement as the fix. The magenta probe still worked, but for the ordinary
reason: the host was already in the classic position.

The corrected hierarchy, measured with `desktop_tree` (z-order index 0 = topmost):

```text
idx 716  WorkerW   top-level, visible, full screen, CONTAINS SHELLDLL_DefView   <- icons
idx 717  WorkerW   top-level, visible, full screen, WS_EX_NOACTIVATE|TOOLWINDOW|TRANSPARENT
                   owner = Progman                                             <- wallpaper
idx 718  Progman   top-level, visible, full screen
```

so the icon layer is a separate top-level window *above* the wallpaper layer, and a child
of the wallpaper layer is behind the icons by construction. The host is a child of
`WorkerW` 717 at `HWND_BOTTOM` of its siblings; `desktop_tree` shows it as
`DiscoDeskWallpaperHost ... parent=12588998 vis=true`.

## 4. The `0x052C` split (unchanged by the correction)

On this build, `0x052C` with **`wParam = 0xD, lParam = 1`** restructures the desktop:

```text
WorkerW  (top level, visible, full screen)  <- gains SHELLDLL_DefView
WorkerW  (top level, visible, full screen, owned by Progman)  <- wallpaper layer
Progman
```

`(0, 0)` and `(0xD, 0)` are accepted and produce no change; `(0xD, 1)` produces the split
within one message. That is why `desktop_window()` tries `(0xD, 1)` first. The `NoActiveDesktop = 1`
policy on this machine does not prevent this split.

## 5. Desktop pixels, not internal state

`visible` in the engine status stays a claim gate: it is `false` with
`compositing: "not-verified"`, because internal counters cannot prove what the compositor
shows. The proof is a screenshot compared against the source image.

Measured 2026-11-29, Windows wallpaper `wallhaven-lywpjl.jpg` (geese), host asked to render
`wallhaven-ogwd9l.png` (a different image), motion off, intensity 1:

| Screen point | Source pixel | Desktop pixel | Delta |
|---|---|---|---|
| (60, 1370) | 189,126,98 | 189,126,98 | 0 |
| (700, 1400) | 197,148,83 | 197,148,83 | 0 |
| (1500, 1370) | 120,68,105 | 120,68,105 | 0 |
| (2300, 1400) | 133,76,107 | 133,76,107 | 0 |
| (3100, 1370) | 79,46,89 | 79,46,89 | 0 |
| (200, 20) | 61,42,80 | 61,42,80 | 0 |
| (900, 20) | 58,39,75 | 58,39,75 | 0 |
| (2700, 20) | 62,43,81 | 62,43,81 | 0 |
| (3300, 20) | 60,41,78 | 60,41,78 | 0 |

Worst channel delta **0** at nine points across the desktop, on an image that is *not* the
Windows wallpaper. The desktop is showing the host's render.

With motion on and intensity 1.0, the same comparison shows the shader's work: deltas of
2-12 per point, all in the `+` direction at the moment of capture, matching the live
audio lift.

## 6. Real system audio

Capture: WASAPI loopback on the default output (`OUT 1-2 (BEHRINGER UMC 202HD 192k)`),
44.1 kHz stereo, `streaming`, no dropped samples or restarts.

Band routing, measured by playing one tone at a time and reading the six band envelopes:

| Tone | band 0 | band 1 | band 2 | band 3 | band 4 | band 5 |
|---|---|---|---|---|---|---|
| 40 Hz | **0.851** | 0.761 | 0.619 | 0.554 | 0.500 | 0.464 |
| 100 Hz | 0.570 | **0.871** | 0.680 | 0.585 | 0.575 | 0.499 |
| 250 Hz | 0.559 | 0.686 | **0.877** | 0.600 | 0.543 | 0.544 |
| 1 kHz | 0.564 | 0.699 | 0.660 | **0.860** | 0.546 | 0.545 |
| 4 kHz | 0.551 | 0.684 | 0.643 | 0.578 | **0.858** | 0.530 |
| 8 kHz | 0.499 | 0.608 | 0.568 | 0.492 | 0.440 | **0.862** |

The shader path was measured separately (`cargo run -p dd-renderer --example audio_response_probe`):
a silent response and a full-scale response differ by **+3.74 % mean brightness** and by up
to 231 of 255 on individual channels (the parallax displacement). That ceiling is by
design: the uniform lift is clamped to 8 % linear.

On the desktop, with the real loopback feed and live music:

| Measurement | Result |
|---|---|
| Desktop strip brightness vs smoothed energy, 24 samples, live music | correlation **0.454** |
| Same vs bass | correlation **0.507** |
| Deskop strip brightness, 100 Hz tone over the music: quiet vs tone | **+0.37** mean levels, correlation **0.689** |

The response is deliberately small (a few levels out of 255); the product's brief is a
restrained scene, not a visualiser. The engine now reports the exact smoothed values the
shader received per monitor (`audioBass`, `audioEnergy`, `audioOnset`), so this is
inspectable rather than asserted.

## 7. Every placement attempted, and its corrected result

| # | Placement | Result |
|---|---|---|
| 1 | `SendMessageTimeout(Progman, 0x052C, 0, 0)` | accepted, no split |
| 2 | `0x052C` with `wParam = 0xD` | accepted, no split |
| 3 | Child of `Progman`, bottom of siblings | window exists; **black because nothing was presented** (now fixed) |
| 4 | Child of `Progman`, top of siblings | same; the earlier "sliver" was an unpresented window |
| 5 | Child of `SHELLDLL_DefView` | same |
| 6 | Top-level window inserted after `Progman` | composited, but above the icons; rejected |
| 7 | **Child of the full-screen `WorkerW` owned by `Progman`** | **composited, behind the icon layer - the placement in use** |

## 8. Icons over the wallpaper (verified)

With the owner's authorisation, `HideIcons` was cleared for one capture and restored:

- **Writing it before closing Explorer does not work.** Explorer persists its own view
  state during shutdown and overwrites `HideIcons` within a second. The sequence that works
  is: stop Explorer, wait, write `HideIcons = 0`, start Explorer.
- The capture shows the full icon grid over the hosted image (`desktop-icons-acceptance.png`),
  while the Windows wallpaper is a different image, so the icons are above the host and the
  host is above the shell wallpaper.
- The restore uses `WM_COMMAND 0x7402` to `SHELLDLL_DefView`, the same toggle as the
  desktop context menu; `desktop_tree` then reports `SysListView32 vis=false` and
  `HideIcons = 1`.

## 9. What still needs hardware

- Multi-monitor hosting, Explorer-restart recovery, device-loss recovery and a long soak are
  implemented but **NOT-VERIFIED** (one attached display).
