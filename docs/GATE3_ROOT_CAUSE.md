# Gate 3 root cause: why the desktop does not composite the host here

**Verdict:** the host implementation is not the blocker. This Windows installation has
Group Policy **`NoActiveDesktop = 1`**, which disables the desktop component model that
Explorer uses to create the wallpaper `WorkerW` layer that every Windows wallpaper host
attaches to. Without that layer there is nothing to parent into and nothing for the shell
to composite our surface through.

This setting has **not** been changed. It requires owner authorisation (Phase 5).

---

## 1. Host facts

| Item | Value |
|---|---|
| OS | Microsoft Windows 10 Pro, version 10.0.19045, build **19045.7846** (22H2) |
| Explorer | **10.0.19041.6159** |
| DWM | `dwm.exe` running |
| Display | \\.\DISPLAY1, 3440×1440, 150 % scaling (physical coords in a per-monitor-aware process) |
| GPUs | AMD Radeon RX 6700 XT (driver 32.0.21045.29003), AMD Radeon(TM) Graphics, Virtual Display Driver 11.30.4.434 |
| Wallpaper | `…/MillionDollarBills/wallhaven-lywpjl.jpg`, 7,061,949 bytes, sha256 `132191b1…f1cd6`, unchanged |

## 2. Desktop hierarchy as measured

`Progman` (hwnd 655862 process-local at the time):

- `style = 0x96000000` → `WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS`
- `exstyle = 0x00000080` → `WS_EX_TOOLWINDOW`
- **not topmost**, **no `WS_EX_NOREDIRECTIONBITMAP`** → this is the legacy, not raised-desktop, layout
- children: `SHELLDLL_DefView` (visible, full screen) → `SysListView32` → `SysHeader32`
- **no `WorkerW` child**, and no full-screen top-level `WorkerW` exists

Top-level `WorkerW` windows that do exist are 129×36 or 0×0 placeholders owned by Explorer
and by unrelated applications (Chromium uses the class for message windows).

## 3. Group Policy — the finding

Read-only queries:

```text
HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\ActiveDesktop
    NoAddingComponents = 1
    NoComponents       = 1
HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer
    NoActiveDesktop         = 1
    NoActiveDesktopChanges  = 1
    ForceActiveDesktopOn    = 0
```

`NoActiveDesktop = 1` disables the Active Desktop component model on the machine. That is
the component model the shell uses to build the separate desktop/wallpaper window stack.
With it disabled, `0x052C` is accepted (`SendMessageTimeout` returns success) but no
wallpaper layer is created, which is exactly what was measured.

## 3b. The parameter pair DID matter (measured after the policy test)

On this build, `0x052C` with **`wParam = 0xD, lParam = 1`** restructures the desktop:

```text
WorkerW  (top level, visible, full screen)
  SHELLDLL_DefView
WorkerW  (child of Progman, visible, full screen)
Progman
```

`(0, 0)` and `(0xD, 0)` were accepted by the message pump (return value 1, result 0) and
produced **no** change; `(0xD, 1)` produced the split within one message. Waiting five
seconds after the other pairs did not change anything, so this is a parameter difference,
not a timing artefact.

The host discovery now tries `(0xD, 1)` first and understands both resulting layouts.

What still does not work after the split: a host window parented at the bottom of either
WorkerW is still not visible (a few pixels at the screen edge show). The desktop wallpaper
is composed above GDI child windows in this layout, so placing a child window inside the
desktop surface cannot show through. That is a composition behaviour, not a placement bug.

## 3c. SOLVED: where the host must sit (measured 2026-11-29)

A complete hierarchy dump after the split shows why every earlier placement failed, and
one placement that works:

```text
idx 746  WorkerW  top-level, visible, full screen, CONTAINS SHELLDLL_DefView   <- icons
idx 747  WorkerW  child of Progman, visible, full screen, WS_EX_LAYERED        <- wallpaper
idx 748  Progman
```

The wallpaper is a **layered child of Progman**, and the icons live in a *separate
top-level* `WorkerW`. Placing the host at the **bottom** of Progman's children put it
behind the layered wallpaper (hence the sliver). Placing it at the **top** of Progman's
children puts it between the wallpaper and the icons.

Verified with the magenta probe: the host's pixels now cover the whole desktop and appear
**behind normal application windows** (`probe-above-wallpaper.png`), which is the wallpaper
layer. `desktop_window()` now returns the placement, and `HostWindow::create` uses
`HWND_TOP` only when the wallpaper layer is layered and `SHELLDLL_DefView` is not a child
of the same parent.

## 4. Every placement attempted, and its measured result

| # | Placement | Result | Evidence |
|---|---|---|---|
| 1 | `SendMessageTimeout(Progman, 0x052C, 0, 0)` then WorkerW sibling | no full-screen WorkerW appears | `desktop_tree --spawn` |
| 2 | `0x052C` with `wParam = 0xD` | same | `desktop_tree --spawn` |
| 3 | Child of `Progman`, bottom of siblings | window exists, `IsWindowVisible`, full size, **no pixels composited** | `host_probe`, screenshot |
| 4 | Child of `Progman`, top of siblings | same | `host_probe --top` |
| 5 | Child of `SHELLDLL_DefView`, below the icon list | same | `host_probe` (DefView fallback) |
| 6 | Top-level window inserted after `Progman` | composited, but sits **directly above** Progman, covering the desktop layer | z-order: our window index 715, Progman 716 |
| 7 | Top-level window at `HWND_BOTTOM` | same position above Progman | z-order dump |

## 5. Why no top-level placement can work here

Measured z-order (0 = topmost):

```text
 26  Shell_TrayWnd
 …
715  DiscoDeskTopLevelProbe
716  Progman
```

`Progman` is the bottom-most window in the normal band. Our window is placed immediately
above it, and Progman owns `SHELLDLL_DefView` and the icon list as children. A top-level
window therefore cannot be *between* the wallpaper and the icons: it is above both the
wallpaper and the icons, or (if placed behind Progman) invisible behind them. A child of
`Progman`/`DefView` is painted over by their background (`PaintDesktop`), which is why it
never appeared.

The standard technique needs the shell to create a `WorkerW` **below** `Progman` whose
content shows through a transparent `DefView`. With `NoActiveDesktop = 1` that window is
never created, so there is nothing to attach to.

## 6. What this means for acceptance

- The host subsystem, surface rendering, engine orchestration, IPC and Studio controls are
  implemented and run (device, 3440×1440 surface, 2 ms upload, frames presenting).
- **Desktop compositing is not achieved on this host**, and the audio-reactive desktop
  test consequently cannot be run here.
- The status correctly reports `dedicatedLayer: false`, `visible: false`.

## 7. The one experiment that would settle it

Set `NoActiveDesktop = 0` (and optionally remove `NoComponents`/`NoAddingComponents`),
apply policy, restart Explorer, and repeat `desktop_tree --spawn`. If a full-screen
`WorkerW` appears, the host should composite immediately with no code change, and the full
audio-reactive test matrix can then run.

This changes a Group Policy value on the machine and requires **explicit owner
authorisation**. The exact restore action would be recorded before the change
(`NoActiveDesktop = 1`), and the change is reversible by setting the value back and
restarting Explorer.

## 7b. DirectComposition spike

`IDCompositionDevice::CreateTargetForHwnd` on the shell's desktop window fails with
`E_ACCESSDENIED` (0x80070005): a composition target is bound to a window through its owning
process, so another process cannot draw into Explorer's desktop. Measured with
`cargo run -p dd-platform --example dcomp_probe`; details in
`docs/research/DCOMP_HOSTING_SPIKE.md`. This closes the DirectComposition route.

## 8. Read-only alternatives investigated

- Raised-desktop topology (`WS_EX_NOREDIRECTIONBITMAP` Progman): not present on this host.
- `Progman` child `WorkerW`: absent.
- Top-level placement: measured impossible (§5).
- `DirectComposition` desktop layer: no documented API for third-party desktop wallpaper
  composition.
- `IDesktopWallpaper::SetWallpaper` at frame rate: rejected by the directive and by design;
  it rewrites the user's configuration and cannot animate.

Nothing else in the supported architecture can composite a surface behind the icons on a
shell that does not build the wallpaper layer.
