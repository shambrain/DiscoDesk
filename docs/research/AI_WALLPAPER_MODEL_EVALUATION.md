# AI wallpaper model evaluation

**Status:** Phase A research, updated 2026-12-11. Every licence and size below was read from
the upstream source named beside it on 2026-12-11. **No DiscoDesk inference benchmark has
run yet**; the measurement column says so explicitly instead of estimating.

Scope: the models DiscoDesk needs for scene understanding, not a general survey. A model is
admissible only if its *weights* are redistributable for a commercial product and can be
pinned to an immutable revision with a SHA-256.

---

## 1. Decision summary

| Role | Default candidate | Why | Blocking issue |
|---|---|---|---|
| Relative depth | Depth Anything V2 **Small**, ONNX (Apache-2.0) | Apache-2.0 code and weights, official ONNX export, 94.5 MiB FP32 / 47.3 MiB FP16 | none for licensing; GPU latency unmeasured |
| Class-agnostic object proposals | **SlimSAM-77 uniform** ONNX (Apache-2.0) | Apache-2.0 weights, ONNX export split into vision encoder + prompt encoder/mask decoder, 39.8 MiB total | mask quality on wallpapers unmeasured |
| Alternative proposals | MobileSAM | smallest encoder (5 M params) | weights are in the Apache-2.0 repo but with **no separate checkpoint licence statement**, no hosted ONNX (needs PyTorch conversion, single combined model) |
| Alternative proposals | EfficientSAM-Ti | Apache-2.0, **official ONNX in-repo (39.4 MB)** and an official HF Space | unmeasured quality; the next head-to-head with SlimSAM |
| Alternative proposals (excluded) | FastSAM | fast | **AGPL-3.0** code and weights; incompatible with this product's distribution |
| Optional high-quality segmentation | SAM 2 / 2.1 Hiera Tiny | Apache-2.0 weights | 148.7 MiB, no official ONNX export; conversion cost |
| Optional soft matting | BiRefNet / BiRefNet_lite | MIT | 423.9 / 169.4 MiB; too heavy for a default path |
| Portrait matting | MODNet | Apache-2.0 | portrait-specific; not a scene segmenter |

The default proposal generator therefore moves from the directive's initial MobileSAM
suggestion to SlimSAM-77, **only because of the weight-licence and pinning requirement**;
quality is still an open measurement, and MobileSAM can be reinstated if an immutable,
licensed weight artifact is published.

---

## 2. Depth Anything V2 Small

| Fact | Value | Source |
|---|---|---|
| Upstream | `github.com/DepthAnything/Depth-Anything-V2` | repository |
| Code licence | Apache-2.0 | GitHub licence API for the repository |
| Small weights licence | `apache-2.0` | HF model card `depth-anything/Depth-Anything-V2-Small-hf`, revision `5426e4f0f36572d16453bbda7a8389317b1bef99` |
| Base / Large weights | **CC-BY-NC-4.0** per the upstream model cards; excluded from a commercial release | HF model cards (see the licence report) |
| ONNX source | `huggingface.co/onnx-community/depth-anything-v2-small`, revision `4472b7362082ad9968fee890ca0f1e5aca36b93d` | HF API |
| ONNX files (SHA-256 = HF LFS object id) | `onnx/model.onnx` 99,060,839 B `afb6a5c2...1df10c`; `model_fp16.onnx` 49,642,442 B `2df6223f...d0f5b04`; `model_int8.onnx` 27,258,801 B `01aa7a23...c6b9001`; `model_q4f16.onnx` 19,126,267 B `eca72971...73f9bf1e` | HF tree API |
| Preprocessing | 518x518, rescale 1/255, mean `[0.485, 0.456, 0.406]`, std `[0.229, 0.224, 0.225]`, keep aspect ratio, multiple of 14, bicubic | `preprocessor_config.json` |
| Output | relative inverse depth (larger = nearer); not metric | model card |
| DiscoDesk benchmark | **not yet run** | - |

Why Small: it is the only checkpoint in the family whose weights are Apache-2.0, and 94.5 MiB
FP32 is already at the upper end of what a background analysis step may download. FP16 and
INT8 variants exist; they must be benchmarked and quality-checked on the RX 6700 XT before
becoming defaults. A smaller file is not automatically faster.

## 3. SlimSAM-77 uniform (selected class-agnostic proposals)

| Fact | Value | Source |
|---|---|---|
| Upstream | `github.com/facebookresearch/slimsam` (SAM distillation) | repository |
| Weights licence | `apache-2.0` | HF `nielsr/slimsam-77-uniform`, revision `2a2699253149cf2eaf4097f9ff925ce41df4a2b9` |
| ONNX source | `huggingface.co/Xenova/slimsam-77-uniform`, revision `5850ab45f587c112167512ffef949107115e26a0` | HF API |
| ONNX split | `vision_encoder.onnx` 23,276,014 B `9f843327...fd366d0`; `prompt_encoder_mask_decoder.onnx` 16,557,892 B `f4514391...4943b5bb`; FP16 12.2 + 8.6 MiB; INT8 8.9 + 4.9 MiB | HF tree API |
| Interface | SAM promptable decoder: encoder once per image, then N point/box prompts | transformers.js / SAM |
| DiscoDesk benchmark | **not yet run** | - |

The split export is the reason it is attractive for automatic proposals: encode the image
once, then ask the decoder about a grid of points and keep the masks that survive filtering.
It is class-agnostic by construction, so no class list is implied.

## 4. MobileSAM

| Fact | Value | Source |
|---|---|---|
| Upstream | `github.com/ChaoningZhang/MobileSAM` | repository |
| Code licence | Apache-2.0 | GitHub licence API |
| Encoder | TinyViT (`vit_t`), 5 M parameters; 9.66 M for the whole model | README |
| ONNX | supported through `scripts/export_onnx_model.py`, which needs the `.pt` checkpoint and PyTorch; the export is one combined encoder/decoder | README |
| Weight artefact | `weights/mobile_sam.pt`, 38.8 MB, **committed inside the Apache-2.0 repository** | GitHub contents API |
| Separate checkpoint licence statement | **none**; Apache-2.0 applies to the checkpoint by inference, not by an explicit weights statement | repository |
| Third-party mirror | `dhkim2810/MobileSAM` declares `mit`, which contradicts upstream and is not relied on | HF model card |
| DiscoDesk benchmark | not run | - |

The earlier version of this report said the weights were only a Google Drive download with no
licence. That was wrong: the checkpoint is in the repository. The remaining reasons not to
ship it are operational and legal-precision ones: no upstream ONNX artefact exists (we would
have to convert with PyTorch and re-host the result), the export is a single model that
re-encodes per prompt, and the checkpoint has no explicit licence statement that we can cite
to a reviewer. SlimSAM-77 and EfficientSAM both avoid all three.

## 5. FastSAM

Code and weights are **AGPL-3.0**: the repository `LICENSE` is AGPL-3.0, and the README's
claim that the model is Apache-2.0 contradicts its own licence file. The weights are derived
from YOLOv8 checkpoints, and Ultralytics YOLOv8 is AGPL-3.0. An ONNX export does not change
either fact. Excluded from all default and optional shipping paths; research notes only.

## 6. SAM 2 / SAM 2.1 Hiera Tiny (optional reference)

`facebook/sam2-hiera-tiny` and `facebook/sam2.1-hiera-tiny` are `apache-2.0`
(revisions `7c218bea...`, `de431c40...`) at 148.6-148.8 MiB per checkpoint. No official ONNX
export is published; producing one is a conversion project with its own operator-support
risk. Not a default dependency, but a legitimate higher-quality reference for evaluating
whether the small proposal model is good enough.

## 7. BiRefNet and MODNet (refinement, optional)

| Model | Licence | Checkpoint | Note |
|---|---|---|---|
| BiRefNet | MIT | 423.9 MiB safetensors (`ZhengPeng7/BiRefNet`, rev `e2bf8e44...`) | high quality, heavy |
| BiRefNet_lite | MIT | 169.4 MiB (`ZhengPeng7/BiRefNet_lite`, rev `aa62cd87...`) | the "lite" variant is not tiny; optional only |
| MODNet | Apache-2.0 | portrait matting checkpoint | portrait-only; not a scene segmenter |

The default refinement path is deterministic and free: guided/edge-aware filtering plus
morphological closing on the masks. A learned matte is an opt-in quality tier, never a
mandatory 169-424 MiB download.

## 8. EfficientSAM

Apache-2.0 repository, and — contrary to the first pass of this report — an **official ONNX
artefact exists**: `weights/efficient_sam_vitt.onnx` (39.4 MB) in the repository, plus the
official Hugging Face Space `yunyangx/EfficientSAM` (revision `d8dbb1ee`, card
`license: apache-2.0`) with `efficientsam_ti.onnx` (39.4 MB) and split encoder/decoder files.
It is the same size class as SlimSAM-77 and a genuine candidate; the choice between them must
come from measured masks on the wallpaper set, not from reputation. Not in the manifest yet.

## 8b. BiRefNet and DirectML

BiRefNet's official ONNX release uses DeformConv at opset 22. The DirectML execution provider
supports up to opset 20 and explicitly excludes DeformConv, so the model would either run on
CPU or need per-operator partitioning with the CPU fallback. That is a real cost for an
optional matting tier and is another reason the default refinement is deterministic filtering.

## 9. Runtime

| Fact | Value | Source |
|---|---|---|
| ONNX Runtime licence | MIT | GitHub licence API |
| Latest stable release | v1.32.0, 2026-11-13 | GitHub releases API |
| DirectML EP | Windows 10 1903+ with DirectX 12; **sustained engineering**, opset up to 20, DeformConv excluded, no concurrent `Run()` on one session | ONNX Runtime DirectML docs |
| Windows ML | in-box on Windows 10 1809+; automatic provider selection is Win11 24H2+ only | Microsoft docs |
| Rust binding | `ort` 2.0.0-rc.15 (2026-10-19), MIT OR Apache-2.0, MSRV 1.92 (this workspace declares 1.100), `directml` feature, prebuilt ONNX Runtime 1.31.0 downloaded from a CDN at build time | crates.io + `ort` repository |
| Risk | `ort` has no stable release; its build-time binary download must be pinned or vendored for reproducible CI | crates.io |

The runtime decision is recorded in `docs/AI_MODEL_REGISTRY.md`. A release candidate
dependency is acceptable for a research phase but must be pinned exactly and reviewed before
a shipping release; the provider abstraction is kept behind `dd-models` so the engine does not
import ORT types directly.

## 10. What has **not** been measured

- Inference latency, memory and quality of any model on the RX 6700 XT.
- Whether DirectML provides a real speedup at 518x518 or is dominated by transfer cost.
- Mask quality on the fourteen wallpaper categories in the directive.
- FP16/INT8 quality deltas.
- Download throughput and resume behaviour from the pinned HF URLs (the checksums are known;
  a real download has not been executed in this phase).

Those measurements belong to Gate AI-2/G/G and are recorded in
`docs/IMPLEMENTATION_STATE.md` only when they exist.

## 11. Open questions that need measurement, not opinion

1. Is SlimSAM-77 good enough on hair, foliage and thin structures, or does the product need
   BiRefNet_lite as an opt-in tier?
2. Does a 518x518 depth inference on DirectML beat a 320x320 CPU inference for a one-off
   wallpaper analysis once transfer and session setup are included?
3. How many proposal points does automatic mask generation need before filtering produces
   useful scene objects on a 4K wallpaper?
4. Does depth-guided layer separation improve directionality enough to justify the depth model,
   or is the current heuristic sufficient for the first animation tier?

## 12. Sources

- https://github.com/DepthAnything/Depth-Anything-V2 (licence API)
- https://huggingface.co/depth-anything/Depth-Anything-V2-Small-hf
- https://huggingface.co/onnx-community/depth-anything-v2-small (tree API, SHA-256)
- https://github.com/ChaoningZhang/MobileSAM
- https://huggingface.co/Xenova/slimsam-77-uniform (tree API, SHA-256)
- https://huggingface.co/nielsr/slimsam-77-uniform
- https://github.com/CASIA-LMC-Lab/FastSAM
- https://huggingface.co/facebook/sam2-hiera-tiny
- https://github.com/ZhengPeng7/BiRefNet
- https://github.com/ZHKKKe/MODNet
- https://github.com/yformer/EfficientSAM
- https://github.com/microsoft/onnxruntime/releases/tag/v1.32.0
- https://crates.io/crates/ort
