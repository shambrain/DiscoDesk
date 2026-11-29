# DirectComposition hosting spike

**Question:** can the engine use DirectComposition to composite the wallpaper behind the
desktop icons on this machine?

**Answer: no.** `IDCompositionDevice::CreateTargetForHwnd` on the shell's desktop window
fails with **`E_ACCESSDENIED` (0x80070005)** because the window belongs to `explorer.exe`,
not to the calling process. DirectComposition targets are process-local.

---

## What was run

`crates/dd-platform/examples/dcomp_probe.rs`, on Windows 10 Pro 22H2 (19045.7846):

```text
desktop window: HWND(0x36905ee)         (the wallpaper layer the host targets)
d3d11 device created
dcomp device created
CreateTargetForHwnd: FAILED: Access is denied. (0x80070005)
```

The probe creates a D3D11 device, gets `IDXGIDevice`, calls `DCompositionCreateDevice`,
and then attempts `CreateTargetForHwnd(desktop, false)`. It stops at the refusal; no
composition target exists, nothing is drawn, and no desktop state is touched.

## Why

A DirectComposition target binds a composition surface to a window. DWM resolves that
binding through the **owning process** of the HWND. A different process cannot take over
another application's window composition — that would let any local program draw into any
window. The API enforces this with `E_ACCESSDENIED` rather than a documented "same process
only" paragraph, which is why it had to be measured.

Consequences:

- DComp cannot put a visual into `Progman` / `WorkerW` / `SHELLDLL_DefView`.
- DComp inside a window **we own** would only compose our own client area; it does not
  change where that window sits in the desktop stack, so it cannot move a host window
  behind the icons when the shell does not composite that window.
- The rest of the Gate 3 evidence already shows that the wallpaper is composed above GDI
  child windows in the split layout (`docs/GATE3_ROOT_CAUSE.md`), so a DComp visual inside
  our child window would be in the same position as our GDI content.

## What would still be possible

| Route | Status |
|---|---|
| A separate host **process** with DComp | Does not help: the window is still ours, and the target must be our HWND, which does not change desktop z-order |
| A window owned by Explorer (a shell extension / plugin) | Out of scope: requires injecting into or extending the shell; not a supported product architecture |
| `IDesktopWallpaper::SetWallpaper` at frame rate | Rejected: rewrites the user's configuration and cannot animate |
| Windows 11 24H2+ desktop API | Not applicable to this Windows 10 host; no documented third-party desktop-composition API exists |

## Verdict for Gate 3

DirectComposition **cannot** host the wallpaper visibly on this machine. The blocker is
the shell's composition model plus the process boundary, not our renderer, and it is
recorded rather than worked around with a fake fallback.

`cargo run -p dd-platform --example dcomp_probe` reproduces the measurement.
