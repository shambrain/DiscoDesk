# AI model registry

**Status:** implemented in `crates/dd-models` (21 unit tests + 2 network tests), not yet
wired to the engine or Studio. Gate AI-1 evidence is recorded at the end.
**Date:** 2026-12-11. Research: `docs/research/AI_WALLPAPER_MODEL_EVALUATION.md`.
Licensing: `docs/AI_MODEL_LICENSING.md`.

---

## 1. What the registry is

`crates/dd-models` owns four questions and nothing else:

1. **Which** model files DiscoDesk may use (`manifest.json`, embedded in the binary).
2. **From where**, pinned to an immutable upstream revision (`/resolve/<40-hex>/…`).
3. **Whether the bytes are the pinned ones** (SHA-256 + exact size).
4. **How they arrive safely** (resumable, cancellable, atomic, size-bounded).

Inference is not in this crate. The analysis adapter (next phase) asks the registry for an
installed variant's directory and opens the ONNX session there. Nothing downloads from the
render loop or from a model adapter.

## 2. Manifest schema

```jsonc
{
  "schemaVersion": 1,
  "updated": "2026-12-11",
  "models": [{
    "id": "depth-anything-v2-small",
    "name": "Depth Anything V2 Small",
    "purpose": "Relative depth estimation for scene geometry, parallax and layer ordering",
    "role": "depth",                  // depth | segmentation | matting
    "required": true,
    "defaultVariant": "fp32",
    "upstream": "https://github.com/DepthAnything/Depth-Anything-V2",
    "repository": "onnx-community/depth-anything-v2-small",
    "revision": "4472b736…",          // 40-hex, must appear in every URL
    "license": { "code": "Apache-2.0", "weights": "Apache-2.0",
                 "commercialUse": true, "redistribution": true, "attribution": "…" },
    "input":  { "name": "pixel_values", "shape": [1,3,518,518], "normalisation": "…", "resize": "…" },
    "output": { "name": "predicted_depth", "semantics": "relative inverse depth…" },
    "variants": [
      { "id": "fp32", "label": "FP32 (default)", "note": "…",
        "files": [{ "name": "model.onnx", "url": "https://…/resolve/<revision>/onnx/model.onnx",
                    "sha256": "afb6…", "sizeBytes": 99060839 }] }
    ]
  }]
}
```

Validation runs at parse time and refuses, with a message:

- a schema version this build does not know;
- a model id that is not a lowercase slug, or a duplicate;
- weights with no stated licence, or `commercialUse`/`redistribution` false;
- a revision that is not 40 lowercase hex;
- a URL that is not HTTPS or does not contain `/resolve/<revision>/`;
- a digest that is not 64 lowercase hex, a size of zero, a file name containing a separator
  or `..`;
- a default variant that does not exist.

A manifest that fails validation cannot be embedded in a release; the unit tests parse the
shipped file, so a bad edit fails `cargo test`, not a user's download.

## 3. Current models

| Model | Role | Variant | Download | Licence (weights) | Revision |
|---|---|---|---|---|---|
| Depth Anything V2 Small | depth | `fp32` (default) | 94.5 MiB | Apache-2.0 | `4472b736…b93d` |
| Depth Anything V2 Small | depth | `fp16` | 47.3 MiB | Apache-2.0 | same |
| Depth Anything V2 Small | depth | `int8`, `q4f16` | 26.0 / 18.2 MiB | Apache-2.0 | same |
| SlimSAM-77 uniform | segmentation | `fp32` (default) | 39.8 MiB (2 files) | Apache-2.0 | `5850ab45…e26a0` |
| SlimSAM-77 uniform | segmentation | `fp16` / `int8` | 20.7 / 13.8 MiB | Apache-2.0 | same |

Exact bytes, digests and URLs are in `crates/dd-models/manifest.json`; the table is a
summary and must not be used as the identity of a file.

## 4. On-disk layout

```
%LOCALAPPDATA%\DiscoDesk\models\
  depth-anything-v2-small\
    4472b7362082ad9968fee890ca0f1e5aca36b93d\
      model.onnx
  slimsam-77-uniform\
    5850ab45f587c112167512ffef949107115e26a0\
      vision_encoder.onnx
      prompt_encoder_mask_decoder.onnx
```

- The revision is a path component, so an update installs beside the old files and a
  rollback is a directory swap.
- A download in progress is `<file>.part`; it is never visible as `<file>` until it hashes.
- `ModelStore::remove(model)` deletes every revision of a model (used by the future
  "remove model" action and by tests).

## 5. Acquisition guarantees

| Situation | Behaviour |
|---|---|
| Fresh install | streams to `.part`, hashes while writing, `sync_all`, rename to final |
| Resume | `.part` length is the resume offset; the prefix is re-hashed first |
| Corrupt resume | digest mismatch discards the partial and retries once from zero |
| Partial longer than pinned | discarded before the transfer starts |
| Server ignores `Range` (200) | restart from zero rather than append misaligned bytes |
| `416 Range Not Satisfiable` | restart from zero |
| Server sends more than the pinned size | refused mid-stream (`InvalidData`) |
| Cancel | `.part` is kept, `ModelError::Cancelled` is returned, no final file |
| Already installed and valid | hash-verified and reused; the transport is not called |
| Already installed but wrong bytes | deleted and reinstalled |

The transport is a trait (`Fetcher`): `FileFetcher` for tests/offline mirrors and
`HttpFetcher` for HTTPS (ureq 3.6, `https_only`, 30 s connect, 60 s per-read stall budget,
no global timeout so a large model on a slow link is legitimate).

## 6. Diagnostics

```powershell
# Install (or resume) a pinned variant into a scratch directory and verify it
cargo run --release -p dd-models --example install -- depth-anything-v2-small fp32 %TEMP%\discodesk-models
```

The tool prints revision, licences, size, per-file SHA-256, the starting state
(`Missing`/`Partial`/`Installed`/`Corrupt`), progress, the transferred bytes, the measured
throughput, and re-verifies the files from disk at the end.

## 7. Gate AI-1 evidence (this machine, 2026-12-11)

Reference machine: Windows 10 Pro 19045.7846, RX 6700 XT, 3440x1440.

| Check | Result |
|---|---|
| Manifest parses and validates | 9 unit tests over the shipped manifest |
| Unpinned URL / bad digest / bad licence / unsafe name refused | 6 negative unit tests |
| Checksum and size verification | `verify_detects_a_wrong_digest_and_a_missing_file` |
| Corrupt resume heals | `a_corrupt_partial_is_discarded_and_refetched_from_zero` (asserts offsets `1024, 0`) |
| Cancel keeps nothing and calls no transport | `cancelling_before_start_keeps_nothing_and_did_not_call_the_transport` |
| Installed file is not refetched | `an_already_installed_file_is_not_fetched_again` |
| Real pinned download | Depth Anything V2 Small FP32, 99,060,839 bytes, SHA-256 verified, **32.15 s (2.94 MiB/s)** |
| Real resume | prepared a 41,943,040-byte `.part`, completed and verified, **193.44 s** (network-limited; the tool reports it honestly) |
| HTTPS range request | `a_ranged_request_returns_only_the_tail`: offset 10 → 28 bytes, equal to the tail |
| Network test | `a_pinned_small_file_arrives_intact`: pinned `config.json` downloads and parses |

**Not yet done:** engine/Studio wiring (no download button, no progress UI, no automatic
first-run acquisition), model removal UI, update/rollback flow, and any inference. Those are
Gate AI-1's product surface and Phase B/C work, not evidence gaps in the registry itself.

## 8. Adding a model

1. Verify code **and weight** licences, commit revision and SHA-256 upstream
   (`docs/AI_MODEL_LICENSING.md`).
2. Add the entry with a default variant and per-file digests from the upstream tree API.
3. Run `cargo test -p dd-models`; the shipped manifest is validated by the test suite.
4. Install it once with the example tool and record the measured time and size here.
5. Only then may the analysis adapter reference the model id.
