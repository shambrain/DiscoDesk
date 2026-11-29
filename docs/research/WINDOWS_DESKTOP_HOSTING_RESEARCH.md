# Windows desktop wallpaper hosting — research

**Status:** research complete; findings below are sourced, and the chosen architecture is
recorded in `docs/ADR/0015`. Anything the sources do not state is labelled.

Scope: how a DiscoDesk renderer can present *behind* the Windows desktop icons while the
desktop stays usable, and what can break.

---

## 1. What Microsoft documents

`IDesktopWallpaper` is the documented wallpaper API.

- "Provides methods for managing the desktop wallpaper."
  <https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nn-shobjidl_core-idesktopwallpaper>
- It exposes 16 methods, all image-file oriented: `GetWallpaper`/`SetWallpaper`,
  `GetMonitorDevicePathAt`/`GetMonitorDevicePathCount`/`GetMonitorRECT`,
  `GetPosition`/`SetPosition`, `GetSlideshow`/`SetSlideshow`/`GetSlideshowOptions`/
  `SetSlideshowOptions`, `GetStatus`, `Enable`, `AdvanceSlideshow`,
  `GetBackgroundColor`/`SetBackgroundColor`.
- `SetWallpaper` takes a **path**: "The full path of the wallpaper image file."
  <https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-idesktopwallpaper-setwallpaper>
- The fallback API is the same idea: `SystemParametersInfo(SPI_SETDESKWALLPAPER)` takes a
  file path; `SPI_GETDESKWALLPAPER` "Retrieves the full path of the bitmap file for the
  desktop wallpaper."
  <https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-systemparametersinfoa>

**Conclusion (documented, by absence):** no Win32 API renders into, or hands a surface to,
the desktop background layer. Every documented route replaces a still image. A live scene
must therefore either rewrite the wallpaper image continuously (documented, but it flashes,
fights the shell and writes the user's file) or place a window inside the desktop's window
stack.

Useful documented handles:

- `GetShellWindow` — "Retrieves a handle to the Shell's desktop window."
  <https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getshellwindow>
- `FindWindowEx` with a NULL parent searches "windows that are child windows of the
  desktop", and searches **only direct children**.
  <https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-findwindowexw>

## 2. Progman / WorkerW / SHELLDLL_DefView are not a documented contract

Microsoft does not document `Progman`, `WorkerW`, `SHELLDLL_DefView` as a wallpaper-hosting
mechanism, does not document the `0x052C` message, and does not document their z-order.

The class names appear only incidentally in the UI Automation proxy table
(<https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-clientsideprovider>),
which establishes that the classes exist, not what they do.

A Microsoft Q&A answer describes the live-wallpaper hierarchy as "not officially documented
by MS", and a 2024 reply reports the `0x052C` technique failing on Windows 11 24H2:
<https://learn.microsoft.com/en-us/answers/questions/1383241/need-more-details-about-making-a-live-wallpaper-on>

**Status: undocumented / observed behaviour.** It must be treated as a compatibility risk
with a fallback, never as an API.

## 3. Cross-process parenting: documented consequences

`SetParent`:
"Changes the parent window of the specified child window." It does **not** modify
`WS_CHILD`/`WS_POPUP` styles, so the caller must set them.
<https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setparent>

The documented DPI table matters more than anything else here:

| Operation | Windows 10 1703+ |
|---|---|
| `SetParent` in-process | **Fails** with `ERROR_INVALID_STATE` |
| `SetParent` cross-process | **Forced reset of the child window's process DPI awareness** |

> "Unexpected behavior or errors may occur if hWndNewParent and hWndChild are running in
> different DPI awareness modes."

Child-window semantics that follow from the documented model
(<https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features>):

- "Destroyed → Destroyed before the parent window is destroyed" — an Explorer restart
  destroys the host window.
- "Moved → Moved with the parent window's client area"; "No part of a child window ever
  appears outside the borders of its parent window."
- A child "receives all input from this area" unless it declines hit-testing.
- Input queues are per-thread; `AttachThreadInput` is the only documented join, and it
  cannot cross desktops.

Message-only windows "do not receive broadcast messages", so a `HWND_MESSAGE` window can
never observe `WM_SETTINGCHANGE`/`WM_DISPLAYCHANGE`.

## 4. Lifecycle notifications

- `WM_DISPLAYCHANGE`: "sent to all windows when the display resolution has changed"; it
  carries only virtual-screen width/height and bpp — no monitor ids or DPI. "This message
  is only sent to top-level windows. For all other windows it is posted."
  <https://learn.microsoft.com/en-us/windows/win32/gdi/wm-displaychange>
- `WM_SETTINGCHANGE`: "sent to all top-level windows when the SystemParametersInfo function
  changes a system-wide setting"; `lParam` "does not usually indicate which specific system
  parameter changed", so the receiver must re-read what it cares about.
  <https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-settingchange>
- Monitor enumeration: `EnumDisplayMonitors` with a NULL DC enumerates the virtual screen;
  `GetMonitorInfo` gives per-monitor rectangles.
  <https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enumdisplaymonitors>
- DXGI has no change event in the documented reference; `IDXGIFactory1::IsCurrent` is a
  poll-and-re-enumerate hint.
  <https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgifactory1-iscurrent>

**Consequence:** lifecycle must be driven by a hidden *top-level* window (a child gets no
broadcasts and a message-only window gets nothing), then re-enumerated, not inferred from a
notification payload.

## 5. Swap chain on a child HWND

`DXGI_SWAP_CHAIN_DESC.OutputWindow` "must not be NULL"; `Windowed` TRUE is normal windowed
presentation.
<https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_swap_chain_desc>

Documented constraints: one flip-model swap chain per HWND at a time; Session 0 returns
`DXGI_ERROR_NOT_CURRENTLY_AVAILABLE`; `Present` may return `DXGI_STATUS_OCCLUDED`.
<https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgifactory2-createswapchainforhwnd>

There is **no documented prohibition on child HWNDs**, and no documented statement that it
is supported. It works in practice (wgpu's DX12 backend calls
`CreateSwapChainForHwnd` with whatever HWND the surface was created from).

## 6. wgpu surface creation and its safety contract

- `SurfaceTargetUnsafe::from_window(window: &impl HasWindowHandle) -> Result<Self, _>` is
  `unsafe`:

  > "`window` must outlive the resulting surface target (and subsequently the surface
  > created for this target)."
  > <https://docs.rs/wgpu/latest/wgpu/enum.SurfaceTargetUnsafe.html>

- `Win32WindowHandle` carries a `NonZeroIsize` HWND and states: "It is assumed that the
  Win32 handle belongs to the current thread."
  <https://docs.rs/raw-window-handle/latest/raw_window_handle/struct.Win32WindowHandle.html>

- The dangerous property: `WindowHandle`'s pointer guarantees explicitly exclude window IDs,
  so a **destroyed HWND still compiles** and surfaces as a DXGI failure later. Ownership must
  be enforced by the host type: the window must outlive the surface, and a dead window must
  invalidate the surface before it is used.

## 7. What other engines report (behaviour only)

Lively is the most mature Windows wallpaper engine and is **GPL-3.0**, so nothing from its
code may be copied into this MIT/Apache-2.0-intended project; only its documented behaviour
is used here.

- Fullscreen playback is paused based on heuristics; exclusive-fullscreen games can make the
  wallpaper disappear.
  <https://github.com/lively-community/lively> and
  <https://github.com/lively-community/lively/wiki/Performance>
- Explorer restart is a known failure mode they had to add recovery for, including a logged
  `failed to set parent, HRESULT:1400` and a `WM_TASKBARCREATED`-triggered recovery.
  <https://github.com/rocksdanister/lively/issues/438>
- A DWM crash is not recovered: "Wallpaper program will crash if dwm crash."
  <https://github.com/rocksdanister/lively/issues/2283>
- Windows slideshow + sleep could leave no wallpaper; the proposed fix was to watch for
  WorkerW destruction.
  <https://github.com/rocksdanister/lively/issues/802>
- Windows 11 24H2 required a core rewrite and had a wallpaper restart loop.
  <https://github.com/lively-community/lively/releases>

**Licence conclusion:** GPL-3.0 code cannot be combined with a permissively licensed
product. The technique predates Lively (the 2014 "draw behind desktop icons" articles), so
an independent implementation from observed behaviour and documented APIs carries no
obligation. No Lively code, constants or struct layouts are used in DiscoDesk.

## 8. Measured on this machine

The research predicts shell variance; this machine demonstrates it. Observed with
`crates/dd-platform/examples/desktop_tree.rs`:

> **Correction 2026-11-29 (later).** The observations below were made with `0x052C`
> parameters `(0, 0)` and `(0xD, 0)`, which this build accepts and ignores, and with a
> renderer that never presented its swap chain. `(0xD, 1)` does create the full-screen
> wallpaper `WorkerW`, and with `Queue::present` called the desktop composites the host.
> The paragraph is kept as the record of the first pass; `docs/GATE3_ROOT_CAUSE.md` has
> the corrected measurements.

- Windows 10 19045, single monitor 3840×2160 at 200 % scaling.
- `Progman` exists, visible, with `SHELLDLL_DefView` as a **direct child** (icons).
- `SendMessageTimeoutW(Progman, 0x052C, …)` returns success for both `wParam` 0 and 0xD, but
  **no full-screen `WorkerW` appears** — not before and not after an Explorer restart.
- The numerous `WorkerW` windows that do exist are 129×36 or 0×0 placeholders owned by
  Explorer *and by other applications* (Chromium uses the class for message windows). A
  naive "first WorkerW after Progman" therefore attaches to an unrelated 129×36 window.
- A host window parented to `Progman` is created, visible by `IsWindowVisible`, full size,
  and **is not composited** on screen (no pixels appear).
- A top-level host window is composited, and at both "below Progman" and `HWND_BOTTOM` it
  covers the desktop icons.
- The desktop is customised by third-party shell software: `PecoFence` fences, a Tauri
  "Fancy Toolbar"/"Dock/Taskbar", and a Tauri "Window Manager" are running.

**Interpretation:** on a vanilla Windows 10/11 shell, the classic WorkerW layer is what a
host window must attach to. On this machine that layer is not created, and the desktop's
visible background is not composed from `Progman`'s children, so neither documented nor
observed placement produces a window behind the icons. That is an environment fact, not a
conclusion about the technique in general.

## 9. Candidate approaches

| Approach | Documented? | Verdict |
|---|---|---|
| Rewrite the wallpaper file continuously | Yes, `IDesktopWallpaper`/`SPI_SETDESKWALLPAPER` | Rejected: writes the user's file, flashes, fights slideshow, cannot reach 60 fps |
| Child window of the WorkerW below the icons | No | **Chosen where available** — the standard technique; must be validated per shell |
| Child window of `Progman` | Partly (`SetParent` is documented, the layering is not) | Fallback only; works where `Progman` itself paints the wallpaper (later measured on this machine) |
| Top-level window behind `Progman` | No | Rejected here: covers the icons on this shell |
| Top-level window at the bottom of the z-order | No | Rejected here: same result |
| Host inside a third-party shell (PecoFence/Seelen) | No | Rejected: depends on private software |
| Separate host process | n/a | Not required by Gate 3 but strongly indicated by §3 (documented DPI reset) — recorded as the follow-up if a surface must be parented cross-process |

## 10. Risks carried into the design

1. **Parent lifetime.** Explorer owns the parent; a restart destroys the host. Recovery must
   rebuild window → swap chain → surface and be rate limited.
2. **Documented DPI reset** when parenting cross-process. The host must re-read sizes after
   parenting and must not assume it stayed per-monitor aware.
3. **Shell variance.** No contract, and this machine is proof. Hosting must be optional,
   report failure precisely, and leave the normal wallpaper untouched.
4. **Windows 11 24H2** changed the layer; `0x052C` is reported unreliable there.
5. **Input.** The host must decline hit-testing and must never be topmost or activatable.
6. **Slideshow and wallpaper changes** can tear the layer down; detection is required.
7. **Stale HWND → surface.** The surface must be destroyed before the window.
8. **Licence.** No GPL code, no copyleft dependencies; study behaviour only.
