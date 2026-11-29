# Brand: icon, palette and theme

**Source artwork:** `Icons and Style/DiscoDesk_main_icon.png` (420x448, RGB). The icon is a
bold "D" whose stroke carries a cyan → violet → pink → orange gradient around a near-black
ground, with a white waveform and sparkles in the counter.

The app icon is generated from that file by `scripts/brand/make-icons.ps1`; the palette in
`--brand-*` tokens is sampled from it, not invented.

---

## 1. Colour tokens

Sampled by quantising the icon (2 px grid, 8-level buckets) and reading landmarks.

| Token | Hex | Where it comes from | Use |
|---|---|---|---|
| `--brand-cyan` | `#08D8E8` | dominant saturated colour, top-left stroke | accent, links, focus rings |
| `--brand-violet` | `#A852D7` | right-hand stroke | secondary accent, gradients |
| `--brand-pink` | `#F2507A` | lower transition | emphasis, visualizer secondary |
| `--brand-orange` | `#FE8439` | bottom-left stroke | warm accent, warnings-adjacent highlights |
| `--brand-ink` | `#050507` | icon background | dark surface base |

The icon also uses white `#F8F8F8` for the waveform; the UI uses `--text` instead of pure
white so long reading sessions stay comfortable.

### Contrast rules

- On the dark surface (`#0B0B10`): cyan, violet, pink and orange all clear 4.5:1 for text
  and are safe for focus rings.
- On light surfaces the neon tokens fail contrast (cyan on white is about 1.9:1), so the
  light theme substitutes darker equivalents (`#007A88`, `#6F2A9E`, `#B4511A`). The brand
  gradient in the wordmark follows the same rule.
- No status is ever communicated by colour alone: every state also has text and a marker.

## 2. Theme

The Studio is dark-first, matching the icon's near-black ground. Light mode remains
available through `prefers-color-scheme: light` with the darker accent set.

- Surfaces step in tone (`--surface` → `--surface-raised`), never in hue.
- The brand gradient appears only on the wordmark and the logo ring, never behind body
  text or controls.
- Radii stay at 10 px; the icon's rounded "D" is reflected in the 10 px logo tile.
- Motion stays restrained, consistent with the product's visual-comfort rules
  (`docs/RENDERING.md` §motion budget).

## 3. Visualizer palette

The visualizer defaults use the icon palette so the Studio, the dock and the desktop
share one identity:

| Role | Hex | Settings value (sRGB 0..1) |
|---|---|---|
| primary | `#08D8E8` | `[0.03, 0.85, 0.91]` |
| secondary | `#A852D7` | `[0.66, 0.32, 0.84]` |
| warm (per-style variants) | `#FE8439` | `[1.00, 0.52, 0.22]` |
| pink (per-style variants) | `#F2507A` | `[0.95, 0.31, 0.48]` |

Per-style presets may shift these for readability, but cyan/violet is the default pair.

## 4. Files

| File | Purpose |
|---|---|
| `apps/discodesk-studio/src-tauri/icons/*` | Windows app icon, taskbar and Explorer icon (`icon.ico`, PNG ladder) |
| `apps/discodesk-studio/public/brand-icon.png` | In-app logo mark (128 px and 256 px retina) |
| `scripts/brand/make-icons.ps1` | Regenerates the icon set from the source PNG |
| `docs/BRAND.md` | This document |

## 5. Rebuilding the icons

```powershell
powershell -File scripts/brand/make-icons.ps1
```

The script pads the 420x448 artwork to a square black canvas, resizes with high-quality
bicubic sampling, writes the PNG ladder and writes a multi-resolution `icon.ico` with
PNG-compressed 16/24/32/48/64/128/256 frames. Tauri embeds the `.ico` as the executable
resource and uses the PNGs for window and installer icons.
