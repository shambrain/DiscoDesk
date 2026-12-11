# Engineering amendment: AI wallpaper intelligence and adaptive motion

**Date:** 2026-12-11
**Status:** binding amendment to `OPENCODE_MASTER_DIRECTIVE.md` (revision 2.0) and to
`AGENTS.md`. It adds Gate AI (Phases A-H) without replacing, renumbering or relaxing any
existing gate.
**Source:** the owner's directive of 2026-12-11, "DiscoDesk - AI Wallpaper Intelligence &
Adaptive Motion Master Execution Directive" (delivered as an untracked text file in the
repository root; that file remains the owner's copy and is not modified or committed here).

Cross-references: `docs/PROJECT_MAP.md` (module map), `docs/ARCHITECTURE.md` (system
boundaries), `docs/IMPLEMENTATION_STATE.md` (evidence ledger), `docs/IMAGE_PIPELINE.md`
(current analysis and cache), `docs/RENDERING.md` (renderer contract),
`docs/AUDIO_VISUALIZER_SPEC.md` (visualizer + dock), `docs/research/AI_WALLPAPER_MODEL_EVALUATION.md`
(model evidence), `docs/AI_MODEL_REGISTRY.md` and `docs/AI_MODEL_LICENSING.md` (asset policy).

---

## 1. What changes

DiscoDesk's analysis moves from deterministic heuristics to a **local AI scene
understanding pipeline** that produces a versioned, cacheable scene representation, and the
renderer consumes that representation at frame rate while music drives controlled motion.

The existing heuristic depth path stays as the mandatory fallback. AI is additive: no
wallpaper, GPU, network condition or license situation may leave the product unable to
render.

## 2. Binding rules (in addition to the existing directive)

1. **Analyse once, animate at frame rate.** Model inference happens at import / wallpaper
   change / explicit reanalysis. It never runs in the render loop, per frame, or from the
   audio callback.
2. **Pinned assets.** Every model file is identified by an immutable revision plus a SHA-256
   and an exact byte size. No `main`, `latest` or unversioned mirror is a production
   identity. A checksum mismatch is a hard failure, never a warning.
3. **License before code.** Code license and weight license are separate facts. A model
   whose weights may not be redistributed does not ship. AGPL weights are not compatible
   with this product's distribution model.
4. **No silent large downloads.** The user sees model name, purpose, size, license and
   source before any model download. Downloads are resumable, atomic and cancellable.
5. **Honest data types.** Depth maps, binary masks, soft alpha mattes, confidence maps,
   semantic labels and saliency maps are distinct types with distinct semantics. Relative
   depth is never described as metric distance or recovered 3D.
6. **Provider honesty.** A model loading is not proof of GPU execution. The selected
   provider, adapter and measured latency are reported; CPU fallback is explicit.
7. **Bounded resources.** Inference yields to the renderer and audio path, honours the
   reduced-motion and motion-off settings, and releases sessions when idle.
8. **Fallbacks always exist.** Model absence, provider failure, refusal, low confidence,
   unsupported operators and cancellation all fall back to the heuristic scene with a
   user-visible reason.
9. **User edits are canonical.** Manual mask corrections are stored separately from the
   model result, survive restart and are never overwritten by reanalysis.
10. **The dock, desktop host, audio engine and visualizer are not regressed.** They keep
    their acceptance gates and their evidence.

## 3. Phase order and gates

| Phase | Scope | Gate |
|---|---|---|
| A | Repository audit, model/licence research, evaluation report | evidence exists, no code claim |
| B | Model registry, secure download, ONNX Runtime, provider discovery, diagnostics | AI-1 |
| C | Depth Anything V2 Small + segmentation inference on real images | AI-2 |
| D | Scene representation, grouping, confidence, protection, lighting | AI-3 |
| E | Renderer consumption + audio-to-scene motion | AI-4 |
| F | Studio analysis workspace, model manager, mask editing | AI-5 |
| G | Performance/quality matrix on the reference machine | measured budgets |
| H | Real desktop audio-reactive verification | AI-6 |

A phase is not complete because code compiles. Each gate needs the evidence named in the
owner's directive, recorded in `docs/IMPLEMENTATION_STATE.md`.

## 4. Reference machine and constraints

- Windows 10 Pro 19045.7846, 3440x1440 @ 60 Hz, AMD RX 6700 XT (DX12), Seelen UI +
  PecoFence + Windhawk running.
- Rust workspace, Tauri v2 Studio, wgpu renderer, WASAPI loopback audio, DiscoDock.
- The GPU is shared with the renderer and the user's other applications. DirectML is the
  expected Windows 10 provider; CPU execution must work everywhere.
- macOS and Linux remain supported targets: the runtime must degrade to CPU there rather
  than assume DirectML.

## 5. Non-goals in this amendment

- No generative image synthesis, no cloud inference, no per-frame AI.
- No claim that a detector's class list equals semantic understanding.
- No automatic disabling of third-party desktop tools.
- No replacement of the existing audio capture, DSP, visualizer or dock architecture.
