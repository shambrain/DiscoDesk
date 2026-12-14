# AI inference: ONNX Runtime, providers and the depth adapter

**Status:** Depth Anything V2 Small is implemented, measured and wired into the engine's
analysis pipeline. Segmentation, the scene representation and the Studio AI workspace are
not. Everything below was measured on the reference machine on 2026-12-11.

Specification: `docs/amendments/2026-12-11_AI_WALLPAPER_INTELLIGENCE.md`. Assets:
`docs/AI_MODEL_REGISTRY.md`. Model facts: `docs/research/AI_WALLPAPER_MODEL_EVALUATION.md`.

---

## 1. Runtime

| Fact | Value |
|---|---|
| Binding | `ort` 2.0.0-rc.15, pinned exactly, `default-features = false`, features `std`, `download-binaries`, `copy-dylibs` |
| Runtime | ONNX Runtime 1.31.0, downloaded by `ort-sys` at build time from the pinned CDN artefact with a SHA-256 in `dist.tsv` |
| Windows provider | DirectML (`ort/directml`, static ORT build plus `DirectML.dll`) |
| Fallback | CPU execution provider, always available |
| Environment | one per process (`ort::init`); `dd-inference` owns it and initialises it once |

`dd-inference` is the only crate that links ONNX Runtime. It does not download models; it
consumes a verified file from `dd-models`. No inference runs in the render loop or the audio
callback.

## 2. Provider selection and the two traps

`Provider::candidates()` lists DirectML on Windows builds with the feature, then CPU.
`DepthAnything::open_best` tries them in order. Two behaviours had to be handled explicitly:

1. **`ort` fails silently by default.** An execution provider whose registration fails is
   logged and skipped, and the session quietly runs on CPU. `dd-inference` builds every
   DirectML dispatch with `.error_on_failure()`, so a provider that cannot attach is an error
   the engine logs and falls back from *knowingly*, not a silent CPU session.
2. **`DirectML.dll` must be next to the executable.** `copy-dylibs` places it in
   `target/<profile>`, which is where the engine and Studio binaries live, but not in
   `target/<profile>/examples`. Without the DLL the DirectML provider fails with
   `887A0004` (DXGI feature level unsupported), which reads like a GPU problem rather than a
   missing file. The diagnostic probe copies it beside its own exe.

ONNX Runtime's own log is the only trustworthy placement evidence. With the DLL present and
`error_on_failure`, the runtime reports:

```
Node(s) placed on [DmlExecutionProvider]. Number of nodes: 433
Node(s) placed on [CPUExecutionProvider]. Number of nodes: 57
```

433 of 490 nodes on DirectML; the remainder are shape/resize nodes ORT assigns to CPU. A
session that merely *loads* proves nothing, which is why the probe records this line.

## 3. The depth adapter

`dd_inference::DepthAnything` implements `dd_analysis::DepthEstimator`:

- **Preprocessing**: fit into 518x518 preserving aspect ratio, replicate edge pixels into the
  bar (a 21:9 wallpaper is letterboxed, not squashed), rescale 1/255, mean
  `[0.485, 0.456, 0.406]`, std `[0.229, 0.224, 0.225]`, NCHW.
- **Output**: `predicted_depth` is relative inverse depth. The valid rectangle is cropped,
  normalised per image to 0..=255 (255 = nearer) and bilinearly resampled onto the analysis
  grid. It is never reported as metric distance and carries no object identity.
- **Identity**: `model_id = depth-anything-v2-small`, `model_version` = the manifest revision
  (`4472b736...`), so the analysis cache key changes with the checkpoint.
- **Trust**: the adapter reports 78; the pipeline combines that with image terms and allows a
  model result up to 92 (the heuristic keeps its 65 cap).
- **Failure**: any error becomes an `AnalysisError`, which the pipeline turns into the
  heuristic plane plus `meta.warnings` naming the model.

## 4. Measurements

Reference machine: Windows 10 Pro 19045.7846, Ryzen 5 7600X, RX 6700 XT (DX12), 64 GB.

| Measurement | DirectML | CPU |
|---|---|---|
| Session load in the engine (cold start) | **423 ms** | - |
| Warm inference, map-sized input (320x180 → 518x518) | **56.1 ms mean** (min 52.1, max 61.1, n=10) | 249.7 ms mean (min 232.9, max 279.8, n=10) |
| Warm inference, 420x448 input | 67.5 ms (n=2) | ~306 ms |
| First inference after load | 172 ms | 252 ms |
| Full analysis of a 5120x2880 JPEG (`analysisMicros`) | **85.3 ms** | 15.2 ms (heuristic, no model) |
| Output range on the reference wallpaper | 0..=255, mean 71.5 | identical mean 71.5 |

The full-analysis figure includes `build_maps` (~15 ms) and the adapter; the inference share is
the ~56 ms above. Both providers produced the same depth plane statistics for the same image,
which is the expected fp32 behaviour; the plane was also inspected visually
(`%TEMP%\discodesk-gate3-audio-desktop\depth-map-gpu.png`: the car is clearly nearer than the
garage).

## 5. Engine integration

- `RenderService::new` opens the depth model when it is installed in the model store and the
  file is present at the pinned revision; otherwise analysis stays heuristic. The adapter is
  shared with the analysis worker, so a job does not reload the graph.
- The startup log records `depth model ready provider=DirectMLExecutionProvider
  model=depth-anything-v2-small loaded_ms=423`.
- A live engine analysis of the reference wallpaper reports `method: model`,
  `depth.source: model`, `modelId: depth-anything-v2-small`, `confidence: 92`, no warnings.
- With the model directory moved away, the same flow reports `method: heuristic`,
  `heuristic-luminance-v1`, no warnings, and stays fast. Removing the model is a supported
  state, not an error.
- Unit tests skip model loading (`cfg!(test)`), so the test suite never needs a 95 MiB model,
  a GPU or the DirectML runtime; the model path is covered by the probe and the live run.

## 6. Distribution consequences

- The engine binary now links ONNX Runtime statically (the release exe grows substantially)
  and needs `DirectML.dll` beside it for the GPU provider. The installer/package must ship
  that file; without it the adapter falls back to CPU with a logged reason.
- `cargo deny` covers the new crates; `third-party notices` were regenerated.
- A build-time download of ONNX Runtime remains (from the pinned pyke CDN artefact). A release
  pipeline must either allow that download with the recorded hash or vendor the artefact.

## 7. Segmentation: SlimSAM-77 measured against EfficientSAM-Ti

`dd_inference::SlimSam` and `dd_inference::EfficientSam` both implement automatic proposals
from a 10x10 point grid (100 prompts), share the 1024 letterbox/normalisation, and return
filtered masks with a predicted IoU, area and box. Filtering rejects low IoU (<0.55), tiny or
full-frame masks, dedupes above 0.6 mask IoU and caps at 12 proposals. Area and overlap are
measured on the 256x256 decoder mask, so the filter cost does not scale with wallpaper
resolution.

Measured on the reference machine (5120x2880 car wallpaper, DirectML):

| | SlimSAM-77 | EfficientSAM-Ti |
|---|---|---|
| Session load | 599-652 ms | 507-697 ms |
| Warm total | **587 ms** (encoder 174, decoder 364, filter ~49) | 867-931 ms (encoder 180, decoder 674-787) |
| Decoder batching | many prompts per call (`point_batch_size`) | one prompt set per call, 100 calls |
| Proposals kept | **12** | 0-2 usable, depending on coordinate convention |
| Visual result | car, wheel, door, ceiling, floor and pillars segmented | degenerate full-width slivers |

Three coordinate conventions were tried for EfficientSAM's `batched_point_coords` (padded
1024 pixels, normalised 0..1, unpadded resized pixels); none produced masks that follow the
prompt, and the best-IoU mask is often an all-negative "nothing here" mask. The split export's
prompt path is therefore not usable with the documented interface, and SlimSAM stays the
default. This is a measured rejection, not a preference; an EfficientSAM export with a working
prompt path is welcome to be re-tested.

Mask quality has no ground truth here: the proposal overlay
(`%TEMP%\discodesk-gate3-audio-desktop\slimsam-supra.png`) was inspected visually and the
segmentation is coherent (the car's body, a wheel, a door, the ceiling band, the floor and
columns). That is evidence of plausibility, not an IoU score against annotations.

## 8. The scene representation

The pipeline turns proposals into a versioned scene, not just a mask list. Schema version 2:

```jsonc
"scene": {
  "version": 2,
  "source": "model",            // model | user | none
  "modelId": "slimsam-77-uniform",
  "modelVersion": "5850ab45...",
  "objects": [{
    "id": 1,                    // stable identity, not a texture index
    "labelIndex": 1,            // the value painted into the label plane
    "label": "object",          // class-agnostic until a classifier exists
    "confidence": 96,
    "bbox": [0, 32, 320, 180],
    "areaFraction": 0.388,
    "meanDepth": 150,           // valid mask samples only; 0 = no evidence
    "medianDepth": 154,         // robust statistics
    "depthP10": 88, "depthP90": 212,
    "depthCoverage": 99,        // percent of mask pixels with depth evidence
    "protected": false,
    "layer": "foreground",      // foreground | middle | background | uncertain
    "layerConfidence": 78,
    "motion": "eligible",       // eligible | protected | uncertainLayer |
                                // lowConfidence | sparseDepth | tooLarge
    "visible": true,
    "source": "model"
  }],
  "occlusion": [{
    "front": 2, "back": 1,      // measured front-to-back order
    "confidence": 74,
    "resolved": true,           // false = overlap reported, order not decided
    "overlapFraction": 0.18
  }]
}
```

### Depth convention

`0` means **no depth evidence**; `1..=255` is relative inverse depth, larger = nearer. It is
never metric distance and never comparable between unrelated images. Every object statistic is
computed over valid samples only and reports `depthCoverage`, so a plane of zeros produces
`uncertain` layers instead of a confident wrong order. A global spread (p95 − p05) below 24 is
treated as "no usable ordering".

### Layer assignment

Layers are compositing/motion layers, not semantic classes. An object is placed by its median
depth relative to the scene's interquartile centre: at least one margin (12% of the p05–p95
spread, minimum 10) nearer is `foreground`, the same amount farther is `background`, otherwise
`middle`. A region covering more than 55% of the frame is the environment: it is `background`
unless it sits at the near extreme (p95 − margin). Area is never used to promote an object to a
nearer layer. Missing, flat or sparse depth (`coverage < 35`) is `uncertain`.

### Label-plane contract

- `0` is background; `1..=255` is a **label index**, mapped to a stable id by
  `SceneObject.labelIndex`. Stable ids are `u16` and are not assumed to fit in a texture.
- Sampling is nearest-neighbour only: a label index must never be interpolated.
- Contested pixels are owned deterministically by mask confidence, then nearer median depth,
  then smaller area, then lower id. The result does not depend on proposal-array order.
- The overlap graph is built from a single per-pixel coverage pass, compares object medians,
  reports `resolved: false` when evidence is weak, and is kept acyclic by a
  confidence-ordered insertion pass.

- The cache container is version 2 with eight planes; the cache key includes the segmenter id
  and version, so installing or swapping a segmenter cannot reuse an old scene.
- A failing segmenter is a warning plus an empty scene, never a failed analysis.
- The engine also sends a PNG of the label plane (`scenePreview`, a base64 data URL, ~10 KB at
  320x204) and the Studio renders it above the object list. Measured: 9,946 base64 bytes for
  7 objects on the reference wallpaper.

Measured integration (engine, both models installed, DirectML): sessions opened in 429 ms
(depth) and 732 ms (segmenter); the first analysis of the reference wallpaper produced
`method=model`, `depth=model`, `scene.source=model`, **7 objects**, no warnings, in 1.48 s of
compute. That figure includes the segmenter's cold inference; the probe's warm figure is
587 ms. The engine does not warm the sessions at startup yet, so the first analysis after
launch pays that cost once.

Large proposals are background regions (one covers 80% of the frame); the scene reports them
honestly rather than pretending they are foreground subjects.

## 9. Object extraction and background reconstruction

A scene is not animatable until the pixels behind an extracted object exist. `dd_analysis::
composite` builds a real compositing representation from the decoded source, the detail label
plane and the scene:

- **Background plate** — the source with every extracted object removed and its holes filled.
- **Cutout layers** — one bbox-sized RGBA layer per extracted object, alpha feathered over 2
  source pixels.
- **Quality records** — per object: extracted or not, area, hole share, and the reason.

Extraction is limited to objects the scene marked `eligible` and visible. A hole budget of
45% of the frame is shared across objects; an object that does not fit stays static rather
than animating over an invented background. A region covering most of the frame is never
extracted.

The fill is a bounded multi-scale diffusion at the detail resolution (weighted pyramid push,
bilinear pull, 24 smoothing iterations), then bilinear upsampling into the hole and a four-pass
smoothing of the boundary band. It produces a plausible continuation of the surroundings; it
does **not** recover texture and it is not a generative inpainting model. Thin structures over
a textured background are the weak case, and that is stated rather than hidden.

Static recomposition is measured on every build: pasting the cutouts back at their original
positions is compared with the source. `staticOutsideMaxError` is the worst difference outside
the feathered band and is **0** — recomposition is exact wherever an object is fully opaque or
absent. `staticMeanError` includes the deliberately blended band.

Measured on the reference 5120x2880 wallpaper (DirectML, both models installed): 7 scene
objects, **6 cutouts**, 14.1% of the frame reconstructed, composite build **287-313 ms**,
`staticMeanError 0.02-0.03`, `staticOutsideMaxError 0`. The 79.7% background proposal was not
extracted. Diagnostic PNGs (background plate, static recomposition, original, detail labels)
are written only when `DD_DUMP_COMPOSITE` names a directory.

## 10. User corrections

Corrections are stored separately from the model result, keyed by the **source image SHA-256** and
the **stable object id**. The analysis pipeline applies them after segmentation and folds a
corrections revision into the cache key, so an edit cannot reuse the pre-edit scene.

A correction may change visibility, protection, the compositing layer, whether an object may
move, and its motion intensity. Protection always wins over a motion request. A correction that
names an object the new scene does not contain is reported as stale and ignored; it is never
transferred to a different object by position or area.

Files live under `%LOCALAPPDATA%\DiscoDesk\corrections\<sha256>.json`. Writes go to a temporary
file, `sync_all`, then rename, so a crash cannot leave a half-written record. An unreadable or
malformed record is treated as "no corrections" and reported; it never blocks the wallpaper.

The Studio exposes these as per-object controls with client-side undo/redo and "reset to AI",
and the engine re-analyses on save because the revision changed the key.

**Not implemented yet:** painting and erasing a mask. The editor changes object attributes, not
pixels; the AI mask remains the only mask. That is why acceptance gate AI-S7 is partial.

## 11. Not done

- Audio-to-object motion profiles (calm/balanced/expressive/custom) and the Studio mask editor
  are not implemented yet. The renderer already accepts per-object eligibility and intensity,
  but the scene sends a fixed 1.0 and only the global intensity/parallax controls exist.
- Reconstruction quality: the fill is smooth diffusion. There is no measured texture fidelity
  metric beyond the static recomposition and the hole share, and no automatic per-object
  downgrade when a fill looks flat over a busy background.
- Semantic labels: every object is `"object"`; no classifier has been selected or licensed.
- Manual mask correction, object selection and mask overlays in the Studio. The panel lists the
  scene objects with confidence, layer, depth statistics, motion state and extraction state, and
  lets the user change visibility, protection, layer, motion and intensity with undo/redo and
  reset-to-AI. Painting or erasing mask pixels is not implemented.
- A user-visible provider/quality setting; today the models are used when installed.
- Model installation and removal from the Studio. The manager reports real state, digests,
  provider and errors, but does not download or delete anything yet.
- Hash verification on demand (the manager reports the pinned digest and the on-disk length, not
  a recomputed hash of every installed file).
- Model download UI and first-run acquisition (the local models were installed by copying the
  verified downloads, not by a silent network fetch inside the app).
- Session warm-up at startup, so the first analysis does not pay the cold inference.
- Lighting intelligence and any desktop-host audio-reactive acceptance for the AI path.
