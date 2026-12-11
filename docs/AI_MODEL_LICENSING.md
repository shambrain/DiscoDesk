# AI model licensing

**Status:** research record, 2026-12-11. Facts were read from the upstream repositories and
model cards on that date and are cited inline. This document is not legal advice; it records
what the artefacts themselves say so the product can refuse the ones that do not permit
commercial redistribution.

Rules (binding, from `docs/amendments/2026-12-11_AI_WALLPAPER_INTELLIGENCE.md`):

1. Code licence and weight licence are separate facts.
2. A model whose weights may not be redistributed does not ship.
3. An ONNX export does not change the licence of the weights.
4. Every shipped model carries attribution text in the manifest.

---

## 1. Shipped models

### Depth Anything V2 Small

| Fact | Value | Source |
|---|---|---|
| Code | Apache-2.0 | GitHub licence API, `DepthAnything/Depth-Anything-V2` |
| Small weights | `license: apache-2.0` | HF `depth-anything/Depth-Anything-V2-Small-hf`, revision `5426e4f0f36572d16453bbda7a8389317b1bef99` |
| ONNX export used | Apache-2.0 | HF `onnx-community/depth-anything-v2-small`, revision `4472b7362082ad9968fee890ca0f1e5aca36b93d`, tags include `license:apache-2.0` |
| Commercial use | yes | Apache-2.0 |
| Redistribution | yes, with attribution and licence text | Apache-2.0 |
| Attribution in manifest | "Depth Anything V2 (Yang et al.) - Apache-2.0; ONNX export by the onnx-community organisation" | `crates/dd-models/manifest.json` |

**Base and Large are excluded.** Their model cards publish CC-BY-NC-4.0, which forbids the
commercial use this product requires. They may be used for internal comparison only, never
shipped and never offered as a download.

### SlimSAM-77 uniform

| Fact | Value | Source |
|---|---|---|
| Weights (base) | `license: apache-2.0` | HF `nielsr/slimsam-77-uniform`, revision `2a2699253149cf2eaf4097f9ff925ce41df4a2b9` |
| ONNX export used | `license: apache-2.0` | HF `Xenova/slimsam-77-uniform`, revision `5850ab45f587c112167512ffef949107115e26a0` |
| Commercial use | yes | Apache-2.0 |
| Redistribution | yes, with attribution | Apache-2.0 |
| Attribution in manifest | "SlimSAM (SAM distillation) - Apache-2.0; ONNX export by Xenova" | manifest |

SlimSAM derives from SAM (Apache-2.0). The upstream `slimsam` repository and the derived
checkpoints are Apache-2.0; the SAM 2 family is separately Apache-2.0.

## 2. Rejected or not selected

### MobileSAM (`ChaoningZhang/MobileSAM`)

- Code: Apache-2.0 (GitHub licence API).
- Weights: `weights/mobile_sam.pt` (38.8 MB) is committed inside the Apache-2.0 repository.
  There is **no separate checkpoint licence statement**, so Apache-2.0 applies by inference
  rather than by an explicit weights declaration.
- A third-party Hugging Face mirror (`dhkim2810/MobileSAM`) declares `mit`; that contradicts
  upstream and is not relied on.
- ONNX: only through `scripts/export_onnx_model.py`, which needs the `.pt` checkpoint and
  PyTorch, and exports one combined encoder/decoder.

**Decision:** not shipped. Not because the repository forbids it, but because there is no
upstream ONNX artefact to pin, the conversion would be ours to host, the export re-encodes per
prompt, and no explicit checkpoint licence can be cited. SlimSAM-77 and EfficientSAM avoid all
three.

### FastSAM (`CASIA-LMC-Lab/FastSAM`)

- Code and weights: **AGPL-3.0**. The repository `LICENSE` is AGPL-3.0; the README's claim
  that the model is Apache-2.0 contradicts its own licence file. The weights derive from
  YOLOv8, which is AGPL-3.0 (Ultralytics).
- An ONNX export removes neither obligation.

**Decision:** excluded from shipping, defaults, optional downloads and presets. Research
notes only.

### SAM 2 / 2.1 Hiera Tiny

- Code: Apache-2.0; weights: `license: apache-2.0` (`facebook/sam2-hiera-tiny` rev
  `7c218bea…`, `facebook/sam2.1-hiera-tiny` rev `de431c40…`).
- 148.6-148.8 MiB per checkpoint, no official ONNX export.

**Decision:** legally acceptable, operationally heavy. Held as an optional "high quality"
reference, not a default dependency and not in the manifest yet.

### BiRefNet and BiRefNet_lite

- MIT (`ZhengPeng7/BiRefNet`, rev `e2bf8e44…`, 423.9 MiB; `BiRefNet_lite`, rev `aa62cd87…`,
  169.4 MiB; 220.2 M and 44.3 M parameters).
- The "lite" variant is not small, and the official ONNX release uses DeformConv at opset 22,
  which the DirectML provider excludes (it supports up to opset 20).

**Decision:** admissible as a CPU-side opt-in matting tier; not a default, not in the
manifest.

### MODNet

- Apache-2.0 (`ZHKKKe/MODNet`), portrait matting only.

**Decision:** not a scene segmenter; possible portrait-matte tier later.

### EfficientSAM

- Repository: Apache-2.0 (`yformer/EfficientSAM`), with an **official ONNX artefact in the
  repository** (`weights/efficient_sam_vitt.onnx`, 39.4 MB) and an official Hugging Face
  Space `yunyangx/EfficientSAM` (revision `d8dbb1ee`, card `license: apache-2.0`).

**Decision:** legally usable and a genuine alternative to SlimSAM-77; not in the manifest yet
because the mask-quality comparison has not run.

## 3. Runtime

| Component | Licence | Version | Note |
|---|---|---|---|
| ONNX Runtime | MIT | v1.32.0 (2026-11-13) | runtime binaries are redistributable under MIT |
| DirectML execution provider | MIT (part of ONNX Runtime) | ships with the runtime | Windows 10 + DX12 |
| `ort` Rust crate | MIT OR Apache-2.0 | 2.0.0-rc.15 (2026-10-19) | still a release candidate; pinned exactly, reviewed before shipping |

The `ort` crate's build fetches ONNX Runtime binaries. That download is a build-time
dependency, distinct from the user-facing model downloads; its licence (MIT) and provenance
must be recorded in the third-party notices like any other dependency.

## 4. Attribution text to ship

The product's third-party notices must include, at minimum:

- Depth Anything V2, Apache-2.0, Copyright the Depth Anything authors, plus the Apache-2.0
  licence text and the ONNX export provenance.
- SlimSAM / SAM, Apache-2.0, Copyright the SAM and SlimSAM authors, plus the licence text.
- ONNX Runtime, MIT, Copyright Microsoft Corporation.
- ONNX Runtime's DirectML provider, MIT.

The manifest carries short attribution strings so an about screen can show the same facts
that the legal notices contain.

## 5. Procedure for a new model

1. Read the model card's `license:` field **and** the repository licence; record both.
2. Read the weights host: is there an immutable revision, a SHA-256 and an explicit licence
   for the checkpoint itself?
3. Record commercial use and redistribution separately. If either is unclear, it does not ship.
4. Add the entry to `crates/dd-models/manifest.json` with exact sizes and digests and run
   `cargo test -p dd-models`.
5. Add the attribution to this document and to the product notices.
6. Record the evidence date and the URLs in this file.
