# Image pipeline — discovery, ingestion, analysis and cache

**Status:** implemented and measured on this machine. Everything below describes
code that runs; nothing here is planned work presented as fact.

Code: `crates/dd-platform` (discovery), `crates/dd-analysis` (decode, maps, cache).
Renderer consumption: `docs/RENDERING.md`.

---

## 1. Discovery: what is Windows actually showing?

`dd-platform::wallpaper` asks the Shell `IDesktopWallpaper` COM service, in an MTA,
for each monitor:

```text
CoInitializeEx(MTA)                     -> RAII guard, uninitialises only if it initialised
CoCreateInstance(DesktopWallpaper)      -> read-only service handle
GetStatus()                             -> slideshow state
GetMonitorDevicePathCount()             -> how many monitor ids exist
GetMonitorDevicePathAt(i)               -> stable monitor id
GetMonitorRECT(id)                      -> attached? area in virtual-screen coordinates
GetWallpaper(id)                        -> the path the shell is painting
```

Then `distinct_sources()` collapses identical paths while keeping the monitor list,
and `snapshot_digest()` hashes monitor ids and paths so a re-query that returns the
same answer is recognisable as "no change".

### Read-only, by construction

There is no code path that calls `SetWallpaper`, `SetPosition`, `SetSlideshow`,
`Advance` or `Enable`. A test reads the module's own source and fails if any of those
strings appear. The diagnostic script re-reads the wallpaper and its SHA-256 before
and after the run and fails if either changed.

### Registry values are not the source of truth

`HKCU\Control Panel\Desktop\Wallpaper` is a cached value: it can name a file the
shell is not painting, and it cannot express per-monitor wallpapers. It is not used.
If `IDesktopWallpaper` is unavailable the provider returns a typed error; there is
no silently "close enough" fallback.

### Cases handled

| Case | Behaviour |
|---|---|
| One image on every display | one source, all monitor ids attached to it |
| Different image per display | one source per path, each with its monitors |
| Slideshow | `slideshow: enabled/slideshow`, per-monitor query used (a global `NULL` query is not trusted) |
| Solid colour | empty path, `kind: solidColor`, `distinctSources: []` |
| Detached monitor | `GetMonitorRECT` gives zero area, `attached: false`, excluded from sources |
| Changed between discovery and load | the file is read once, re-statted, and rejected with `SourceChanged` if length or mtime moved during the read |
| COM/API failure | typed error naming the stage; the engine keeps running without a wallpaper |

Monitor enumeration order is **not** treated as "primary first". The UI shows the
source list; when there is more than one it asks which to use.

## 2. Ingestion

```text
stat (refuse non-file, empty, > 64 MiB)
  -> read bytes
  -> stat again (SourceChanged if the file moved)
  -> SHA-256
  -> cache lookup by content key
  -> decode (header dimensions checked against an 80 MP budget BEFORE allocation)
  -> downsample by box average to the analysis width (320 default)
  -> build maps
```

- **Path handling**: `std::path` and `std::fs`, which are UTF-16 safe on Windows.
  Long paths work when the OS allows them; the code does not re-encode or normalise.
- **Format support**: JPEG, PNG and WebP, as built in `image 0.25.10`. Anything else
  is `UnsupportedFormat`, not a crash.
- **Orientation**: EXIF orientation is applied to the decoded buffer in memory, so
  analysis and rendering agree; the file is never rewritten.
- **Colour**: everything is decoded to 8-bit sRGB `RGB8`, uploaded as an sRGB
  texture, and linearised by the GPU at sample time. No colour management beyond
  sRGB is claimed: an image with a non-sRGB ICC profile is decoded by its raw values.
- **Corrupt/truncated**: a specific `DecodeFailed`; the engine reports it and keeps
  serving audio.

## 3. Analysis

Seven 8-bit planes at 320 wide (aspect-preserving, `320×204` for this wallpaper):

| Plane | What it is | What it is not |
|---|---|---|
| `luminance` | Rec. 709 luma | — |
| `edge` | Sobel magnitude | feature detection |
| `highlight` | bright **and** locally contrasty | semantic highlights |
| `saliency` | centre weight + contrast + brightness | subject detection |
| `depth` | blurred luminance, brighter/smoother = nearer | recovered geometry |
| `particle_safe` | dark, flat, low-attention | "sky detection" |
| `protect` | detail and specular brightness, normalised to the image's own 90th-percentile edge magnitude | face/text detection |

An eighth plane, `labels`, carries scene object ids (`0` = background). It is not one of the
seven the renderer samples; it travels beside them in the result and the cache so the
motion layer can adopt it without changing the wallpaper shader contract.

Plus: dominant colours (4-bit-per-channel histogram, ties broken by bin index),
mean luminance, contrast (std deviation), protected fraction and particle-safe
fraction, and a confidence value. The heuristic caps that value at **65**; a real depth
model is allowed up to **92**, because a model may be more trustworthy than a
luminance proxy but never certain.

### The depth seam is now real

`AnalysisPipeline` calls the injected `DepthEstimator` for every analysis. Its plane is
resampled to the map grid (nearest neighbour, so an occlusion boundary is not blurred
into a slope) and becomes the `depth` plane; the heuristic is used only when no estimator
is injected. A model that fails is not fatal: the heuristic plane is used, `method` and
`depth.source` fall back to `heuristic`, and `meta.warnings` says which model failed and
why. `PIPELINE_VERSION` is **5**; the depth and segmenter identities remain part of the cache key,
so switching estimators never mixes outputs.

Depth Anything V2 Small is wired in: `crates/dd-inference` opens the installed checkpoint on
ONNX Runtime (DirectML when it attaches, CPU otherwise) and the engine injects it into every
analysis. Measured warm inference is 56.1 ms on DirectML versus 249.7 ms on CPU at the
map-sized input; a full analysis of a 5120x2880 wallpaper is 85.3 ms of compute. When the
model is absent or fails, the engine reports `method: heuristic` and analysis continues, so
the renderer contract is unchanged either way. Details and the two provider traps:
`docs/AI_INFERENCE.md`.

### Protection is relative, and that mattered

The first real run protected **0.003 %** of pixels: an absolute `edge/255` threshold
never fires on soft artwork. Detail is now compared to the image's own 90th-percentile
edge magnitude, with a floor of 24 and a knee at 6 so a flat gradient is not treated
as maximally detailed. The same wallpaper now reports **20.5 % protected** and
**44.4 % particle-safe**, and a checkerboard/smooth-gradient test pins both ends.

Saliency is deliberately excluded from `protect`: its centre-weighting makes most
photographs "important" everywhere, which would stop all motion rather than protect
a face.

## 4. Cache

- **Location**: `%LOCALAPPDATA%\DiscoDesk\cache\analysis` (never in the repository).
- **Key**: SHA-256 of the source bytes + pipeline version + settings fingerprint +
  depth model id/version + segmenter model id/version. Not the path, so moving a file still
  hits and two files named `wallpaper.jpg` do not collide.
- **Container**: magic `DDAA`, container version (2), pipeline version, metadata length,
  payload length, JSON metadata, eight planes (seven visual maps plus the scene label plane),
  SHA-256 over everything before the checksum.
- **Writes**: temporary file, `sync_all`, rename. A crash leaves a `.tmp`, never a
  half-entry.
- **Reads**: magic, versions, declared lengths against the payload, checksum. Anything
  wrong is `CacheRejected` and treated as a miss, then replaced.
- **Bounds**: 256 MiB, LRU by modification time, only inside the cache directory.
  The user's artwork is never deleted.

### What the cache actually saves (measured, honestly)

On a 4124×2626 / 7.07 MB JPEG:

| Load | Result |
|---|---|
| First (cold) | `cache=miss`, maps computed |
| Second process start | `cache=hit`, `loadMs=1092` |

A hit skips map building (~13 ms of CPU) but **not** the JPEG decode, because the
renderer needs the pixels for its texture. The second load is dominated by decoding
7 MB and uploading 43.3 MB to the GPU. This is recorded rather than described as a
fast cache: keeping the decoded RGBA resident would trade ~43 MB of RAM for that
second of CPU, and that trade-off is deferred.

## 5. Failure states the Studio can show

`idle`, `analyzing`, `ready`, `failed` plus a message. The message never contains the
image contents. A missing file, a directory, an empty file, a 40 000×40 000 header,
garbage bytes and a truncated JPEG all produce a specific error and are covered by
tests.
