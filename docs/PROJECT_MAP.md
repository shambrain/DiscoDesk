# DiscoDesk project map

Use this map to navigate without loading the entire architecture and research corpus for every bounded task.

## Start here
- docs/VISUAL_STUDIO_WORKFLOW.md - Visual Studio Open Folder, MSVC/SDK setup, debugging and commit helpers.
- docs/VISUAL_STUDIO_DEBUGGING.md - exact procedure for an interactive Studio debug session.
- docs/GATE0_PLAN.md - what Gate 0 builds, what it refuses to build, and how each item is proven.
- docs/IPC_PROTOCOL.md - the engine/Studio wire contract: framing, envelopes, commands, error codes, security.
- docs/ADR/ - accepted architecture decisions with rationale and verification.
- docs/LICENSING_DECISION.md - licence options and obligations; awaiting an owner decision.
- docs/AUDIO_PIPELINE.md - Gate 1 signal path, maths, real-time rules and measurements.
- docs/IMAGE_PIPELINE.md - Gate 2 discovery, ingestion, analysis maps, cache format and what a cache hit really saves.
- docs/RENDERING.md - Gate 2 renderer terms, motion budget, audio mapping, frame pacing, measurements and troubleshooting.
- docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md - sourced findings, documented vs undocumented shell behaviour, risks.
- docs/WINDOWS_DESKTOP_HOSTING.md - Gate 3 host placement, lifecycle, safety and what this machine showed.
- docs/GATE3_PLAN.md and docs/GATE3_RESULTS.md - Gate 3 scope and the honest outcome.
- docs/GATE3_ROOT_CAUSE.md - the swap-chain present and style-bit defects behind the black desktop, and the measured fix.
- docs/AUDIO_VISUALIZER_SPEC.md - Phase 4 visualizer renderer, styles, settings, IPC and limits.
- docs/amendments/2026-12-11_AI_WALLPAPER_INTELLIGENCE.md - binding Gate AI amendment: analyse once, animate at frame rate, pinned assets, licence before code.
- docs/research/AI_WALLPAPER_MODEL_EVALUATION.md - model candidates, verified licences, pinned revisions and what is not yet measured.
- docs/AI_MODEL_REGISTRY.md - model manifest schema, on-disk layout, acquisition guarantees and Gate AI-1 evidence.
- docs/AI_MODEL_LICENSING.md - code-vs-weight licences, attribution, rejected models (FastSAM AGPL, MobileSAM unpinned) and the review procedure.
- docs/AI_INFERENCE.md - ONNX Runtime, DirectML provider traps, the depth adapter and the measured timings.
- docs/research/DCOMP_HOSTING_SPIKE.md - DirectComposition verdict: E_ACCESSDENIED on the shell window.
- docs/PLATFORM_SUPPORT.md - measured host baseline and per-platform capability status.
- docs/BRAND.md - app icon source, palette tokens, theme rules and visualizer colours.

## Crate map (Gate 0)

| Path | Responsibility | Status |
|---|---|---|
| `crates/dd-ipc` | Framing, envelopes, command/error contract, named-pipe + UDS transports, **shared endpoint derivation** | Implemented, tested |
| `crates/dd-core` | Authoritative state machine, lifecycle, typed engine error | Implemented, tested |
| `crates/dd-diagnostics` | Privacy-preserving structured events, path redaction, rotating log | Implemented, tested |
| `crates/dd-dsp` | Deterministic FFT, six bands, flux, onsets, envelopes | Implemented, tested |
| `crates/dd-audio` | WASAPI system loopback, ring, capture stats, recovery | Implemented, tested |
| `crates/dd-platform` | Read-only desktop wallpaper discovery, host capability reporting, native windows (desktop host, dock popup) | Implemented, tested |
| `crates/dd-analysis` | Guarded decode, deterministic visual maps, versioned analysis cache | Implemented, tested |
| `crates/dd-renderer` | Offscreen wgpu renderer, WGSL shaders, motion budget, audio mapping, sixteen visualizer styles, dock chrome + composite | Implemented, tested |
| `crates/dd-dock` | Dock settings, pure layout, atomic versioned persistence | Implemented, tested |
| `crates/dd-models` | Pinned model manifest, SHA-256 verification, resumable atomic acquisition | Implemented, tested; wired into the engine's model lookup |
| `crates/dd-inference` | ONNX Runtime, provider selection and the Depth Anything V2 Small adapter | Implemented, tested, measured on GPU and CPU |
| `apps/discodesk-engine` | Background engine binary: IPC server, audio ownership, wallpaper pipeline, renderer | Implemented, tested |
| `apps/discodesk-telemetry` | Telemetry CLI over IPC | Implemented, tested |
| `apps/discodesk-studio/src-tauri` | Tauri v2 shell, `EngineClient`, fifteen IPC commands, `--probe` mode | Implemented, tested |
| `apps/discodesk-studio/src` | React 19 + TypeScript control UI: status, audio panel, wallpaper preview and controls, visualizer and DiscoDock panels | Implemented, tested |
| `dd-package`, `dd-steam`, `dd-desktop-automation` | Deferred to their gates | **Must not exist** (enforced by `scripts/check.ps1`) |

## Task-to-section map

| Concern | Architecture reference | Specialist |
|---|---|---|
| Product/stack/runtime/processes | Sections 1–5 | systems-architect |
| Local IPC contract | Section 4 and docs/IPC_PROTOCOL.md | systems-architect, rust-engineer |
| Audio capture | Section 6 | audio-dsp-engineer, platform-engineer |
| DSP/features | Section 7 | audio-dsp-engineer |
| Image analysis/cache | Section 8 | image-intelligence-engineer |
| GPU renderer | Section 9 | graphics-engineer |
| Desktop host adapters | Section 10 | platform-engineer |
| Engine state/lifecycle | Section 11 | systems-architect, rust-engineer |
| .ddpkg/Workshop | Sections 12, 14 | steam-distribution-engineer |
| Studio UX | Section 13 and Addendum A9 | tauri-ui-engineer, product-ux-designer |
| Performance/testing | Sections 15–16 | qa-performance-reviewer |
| Roadmap | Section 17 | discodesk-lead |
| Wand/watcher/presets/notifications | Addendum A and docs/DESKTOP_EXPERIENCE_SPEC.md | desktop-experience-engineer |
| Harness/model routing | docs/AI_TOOLING_DECISION.md | discodesk-lead, research-licensing-auditor |
| Windows build/debug tooling | docs/VISUAL_STUDIO_WORKFLOW.md | platform-engineer, rust-engineer |
| Studio process and IPC client | docs/ADR/0011 and docs/IPC_PROTOCOL.md | tauri-ui-engineer, systems-architect |
| Dependency versions and licences | RESEARCH.md §16, docs/ADR/0012 | research-licensing-auditor |

## Work rules
1. Inspect current files and state before editing.
2. Read only the relevant sections for bounded tasks.
3. Read the full architecture/research corpus only for deliberate system-wide review.
4. Search symbols/tests before opening large source files.
5. Update this map when crate/spec ownership changes.
6. A planned module is not evidence that code exists.
7. Verify a crate's real status in `docs/IMPLEMENTATION_STATE.md`, not in this table's intent.
