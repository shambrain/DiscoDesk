# DiscoDesk implementation state

**Last updated:** 2026-12-11
**Status:** Gates 0-3 **met**. Gate 1 (audio capture + deterministic DSP + telemetry) and
Gate 2 (wallpaper discovery, analysis + cache, wgpu renderer, Studio preview) are
**implemented and measured on real hardware**; see §8 and §9. Gate 3 hosts the desktop
wallpaper and is **visually verified on this machine**; see §10.

Every number below was produced by running the command in §3. Nothing is inferred from
the fact that a crate compiles.

---

## 1. Repository baseline

- [x] Product concept and scope documented.
- [x] Research and architecture documents added.
- [x] OpenCode project instructions and specialist agents added.
- [x] Reusable project skills added.
- [x] Rust workspace scaffolded and building.
- [x] Local IPC contract implemented (framing, envelopes, named pipe + UDS, error codes).
- [x] Engine state machine and lifecycle implemented.
- [x] Privacy-preserving diagnostics implemented.
- [x] `discodesk-engine` binary implemented and verified over a real pipe.
- [x] **`discodesk-studio` Tauri v2 application implemented** (Rust backend + React UI).
- [x] **Studio ↔ engine communication verified with both real binaries.**
- [x] **Closing the Studio verified not to stop the engine.**
- [x] Visual Studio 2026 Open Folder integration verified, including Studio build/debug.
- [x] Gate 0 CI defined (frontend, format, lint, test, build, Tauri build, audit).
- [x] Licence and advisory gate executed locally (`cargo deny check all`, exit 0).
- [x] **GitHub Actions observed green for the engine/IPC/Visual Studio commit
      `af59646`** — all four jobs passed (format+lint, test, build, dependency audit).
      Run: <https://github.com/shambrain/DiscoDesk/actions/runs/46019416540>
- [x] **GitHub Actions observed green for the Studio implementation at `6e58c93`** — all
      five jobs passed, including the Studio frontend job, the Tauri Windows build, both
      smoke tests and the dependency audit.
      Run: <https://github.com/shambrain/DiscoDesk/actions/runs/46058125294>
- [x] **GitHub Actions observed green for the Gate 1 implementation at `8ce619f`** — all
      five jobs plus the extended IPC smoke (audio commands and the telemetry CLI).
      Run: <https://github.com/shambrain/DiscoDesk/actions/runs/46142411477>
- [x] **Deterministic Studio shutdown** — explicit exit on `WindowEvent::CloseRequested`;
      measured 270 ms connected / 279 ms disconnected, exit code 0, engine unaffected.
- [x] **Licensing decision prepared** — `docs/LICENSING_DECISION.md`; the licence itself
      remains an owner decision and is not selected.
- [ ] **Interactive Visual Studio debugger session** — procedure, binaries, PDBs and launch
      profiles verified; the session itself awaits a human at the IDE
      (`docs/VISUAL_STUDIO_DEBUGGING.md`).
- [x] Audio capture implemented (WASAPI shared-mode system loopback). Gate 1.
- [x] DSP implemented and validated (six zones, flux, onsets, envelopes). Gate 1.
- [x] Telemetry CLI reading live state from the engine over IPC. Gate 1.
- [x] Studio audio panel showing real capture and DSP state. Gate 1.
- [x] wgpu preview renderer implemented and measured. Gate 2.
- [x] Image analysis and cache implemented. Gate 2.
- [x] Windows wallpaper discovery (read-only) implemented. Gate 2.
- [x] Studio wallpaper panel with engine-rendered preview and working controls. Gate 2.
- [x] Windows desktop wallpaper host implemented and tested. Gate 3 (§10).
- [ ] macOS native adapters implemented and tested. Gate 7.
- [ ] Linux desktop adapters implemented and tested. Gate 8.
- [ ] `.ddpkg` package format implemented and validated. M3.
- [ ] Steam Workshop integration implemented. M3.

---

## 2. What exists

| Path | Contents | Verified by |
|---|---|---|
| `crates/dd-ipc` | 10-byte frame codec (`DDF1` + version + length), 1 MiB bound asserted before allocation, JSON envelopes, 16 stable error codes, command enum, **shared endpoint derivation**, Windows named pipe with a protected DACL, Unix domain socket | 56 unit tests |
| `crates/dd-core` | `EngineState` (all 16 states from `ARCHITECTURE.md` §11 declared; 4 reachable at Gate 0), explicit transition table, `Engine` with idempotent start/stop | 26 unit tests |
| `crates/dd-diagnostics` | `DiagnosticEvent`, `EventSink`, `BoundedEventBuffer`, path redaction and hashing, opt-in rotating log | 18 unit tests + 1 doctest |
| `apps/discodesk-engine` | CLI, IPC server, command dispatch, clean shutdown | 5 unit tests + process smoke |
| `apps/discodesk-studio/src-tauri` | Tauri v2 shell, `EngineClient` with an injectable `Connector`, three commands (`engine_status`, `engine_endpoint`, `engine_disconnect`), headless `--probe` mode | 18 unit tests |
| `apps/discodesk-studio/src` + `ui` | React 19 + TypeScript control UI: connection/lifecycle states, engine details, bounded polling | 28 frontend tests |

**Deliberately absent:** `dd-audio`, `dd-dsp`, `dd-analysis`, `dd-renderer`, `dd-package`,
`dd-steam`, `dd-platform` (including `crates/dd-platform/src/windows`).
`scripts/check.ps1` and CI fail if a deferred crate directory appears.

The Studio contains **no** audio capture, DSP, renderer, wallpaper hosting or package code,
and does not depend on any future engine crate. Its only engine dependency is `dd-ipc`.

---

## 3. Verification evidence

Host: Windows 10 build 19045, Rust 1.100.0 `x86_64-pc-windows-msvc`, MSVC 14.52.37025,
Windows SDK 10.0.26100.0, Node 26.12.1, WebView2 158.0.4370.33.

### 3.1 Canonical check

```powershell
powershell -ExecutionPolicy Bypass -File scripts/check.ps1
```

Exit code 0. Steps, in order:

| Step | Result |
|---|---|
| Deferred-crate guard | ok: no deferred crate directories present |
| Unbounded-channel guard | ok: no unbounded channels |
| Studio frontend (typecheck, tests, production build) | **28 tests passed**, typecheck clean, Vite build 225 kB JS / 2.8 kB CSS |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | pass, **0 warnings** |
| `cargo test --workspace --all-features` | **125 passed, 0 failed, 0 ignored** (+1 doctest) |
| `cargo build --workspace` | pass |
| IPC smoke test | **passed**, 20/20 assertions |
| Studio launch smoke test | **passed**, 11/11 assertions |
| `cargo deny check all` | **exit 0** |

Rust test counts by crate: `dd-core` 26, `dd-diagnostics` 18, `dd-ipc` 58,
`discodesk-engine` 5, `discodesk-studio` 18 → **125**, plus 1 doctest.

### 3.2 Builds

| Command | Result |
|---|---|
| `cargo build --workspace` | pass |
| `cargo build --workspace --release` | pass |
| `Invoke-DiscoDeskVS.ps1 -Action BuildDebug` | pass |
| `Invoke-DiscoDeskVS.ps1 -Action BuildSymbols` | pass (`release-with-symbols`) |
| `Invoke-DiscoDeskVS.ps1 -Action BuildStudio` | pass (frontend + debug binary) |
| `Invoke-DiscoDeskVS.ps1 -Action BuildStudioSymbols` | pass |
| `npx tauri build` (Studio) | pass, 2 m 05 s, produced `target/release/discodesk-studio.exe` |

Artifacts and symbols:

| Path | Size |
|---|---|
| `target/debug/discodesk-engine.exe` | 4,816,384 B |
| `target/debug/discodesk_engine.pdb` | 39,563,264 B |
| `target/release-with-symbols/discodesk-engine.exe` | 1,370,624 B |
| `target/release-with-symbols/discodesk_engine.pdb` | 20,631,552 B |
| `target/debug/discodesk-studio.exe` | 12,758,528 B |
| `target/debug/discodesk_studio.pdb` | 111,489,024 B |
| `target/release-with-symbols/discodesk-studio.exe` | 4,535,296 B |
| `target/release-with-symbols/discodesk_studio.pdb` | 66,236,416 B |

> Rust names PDBs after the **underscored** crate name (`discodesk_engine.pdb`,
> `discodesk_studio.pdb`), not the binary name. A check for `discodesk-engine.pdb`
> reports a false negative.

### 3.3 IPC end-to-end (`scripts/ipc-smoke.ps1`)

Starts the real engine, runs the real Studio binary's `--probe` against it, then drives the
protocol from the outside. 20/20 assertions passed, including:

- `--version`, readiness line, `Studio --probe` exit code 0
- Studio reports `kind: connected`, `status.state: IdleReady`, protocol agreement
- frame version, `request_id` echo, `surfaceCount: 0`
- `GetAudioSources` → 1015 (`NotImplemented`) naming Gate 1
- unknown command → 1006 with the connection kept open
- `ShutdownEngine` acknowledged, engine exit code 0

### 3.4 Studio launch lifecycle (`scripts/studio-smoke.ps1`)

11/11 assertions passed locally (interactive desktop present):

| Assertion | Result |
|---|---|
| Engine reports readiness | ok |
| Studio process starts | ok |
| Studio creates a visible window | ok (title `DiscoDesk Studio`) |
| Window title identifies the Studio | ok |
| Studio process exits after the window closed | ok (exit 0) |
| **Engine is STILL running after the Studio closed** | ok |
| A fresh Studio probe still reaches the engine | ok (exit 0, `connected`) |
| Engine answers after the Studio closed | ok |
| Engine exits after `ShutdownEngine` | ok |
| Engine exit code | 0 |

This is the executable form of `docs/ADR/0001`.

**Close latency varies by environment.** Locally the process exits about 270 ms after the
close. On the hosted runner the same assertion passes, but the process takes noticeably
longer to actually terminate: the CI annotations recorded **7.4 s connected** and **2.6 s
disconnected**, both with exit code 0 and no warning annotation. The explicit
`exit(0)` removes the *liveness* dependency on WebView2 teardown, but the webview still has
to unwind before the process image goes away. This is recorded rather than smoothed over:
the test asserts "gone within 15 s, exit code 0", not a fixed latency.

**Environment handling, and two corrected assumptions.** Two things were initially
inferred wrongly and then corrected from evidence rather than left as guesses. Job logs on
this repository require authentication, so the script was instrumented to emit check-run
annotations, which are readable through the API.

*First*: the initial CI failure was assumed to mean the runner had no desktop. The
annotations disproved it:

```
studio-smoke: desktopDetected=True userInteractive=True windowAssertions=enabled
studio-smoke: after window wait - hasExited=False mainWindowHandle=197014 title='DiscoDesk Studio'
```

The window appears on the runner, with the right title. The remaining difference is that
`WM_CLOSE` does not end the process there within the wait, whereas locally it exits with
code 0. The test had therefore conflated "the OS delivered a close promptly" with the
invariant it actually exists to protect.

Current behaviour, which is the honest one:

- The window assertions run wherever a desktop exists and are reported as **SKIPPED** (never
  passed) where one does not.
- The close step attempts a graceful close, waits 15 s, then terminates the process.
  A lingering graceful close emits a **warning** annotation so it stays visible; it is not
  a silent pass and not a hard failure, because whether WM_CLOSE completes promptly is an
  environment property.
- What *is* enforced everywhere is the invariant: the Studio process is gone, and the
  engine is **still running and still answering** afterwards.
- Locally the graceful path is asserted strictly, including exit code 0.

The window timeout is also 60 s rather than 30 s, because a cold first launch makes WebView2
create its runtime profile. Nothing uses `continue-on-error`.

### 3.5 Dependency licence and advisory gate

```powershell
cargo deny check all
```

`cargo-deny 0.22.1`, **exit 0**. Warnings only:

| Warning | Count | Meaning |
|---|---|---|
| `license-not-encountered` | 4 | allow-list entries no crate currently uses |
| `duplicate` | 5 | e.g. `syn` 2.0 and 3.0 in the proc-macro ecosystem |

`[graph] targets = ["x86_64-pc-windows-msvc"]` scopes the audit to the only shipped
target; macOS/Linux triples must be added with Gates 7/8.
`MPL-2.0` is present in the Tauri chain (`cssparser`, `selectors`, `dtoa-short`,
`option-ext`); obligations are recorded in `docs/ADR/0012`.

### 3.6 Visual Studio environment

`-Action Doctor` exit 0: Build Tools 2026 `18.12.1`, MSVC `14.52.37025`, `cl`, `link`,
`msbuild`, `cmake`, Windows SDK 10.0.26100.0, Rust 1.100.0 MSVC, WebView2 158.0.4370.33,
IDE `C:\Program Files\Microsoft Visual Studio\18\Insiders`, engine entry point present.

### 3.7 Continuous integration

| Run | Commit | Result |
|---|---|---|
| [46019416540](https://github.com/shambrain/DiscoDesk/actions/runs/46019416540) | `af59646` (engine, IPC, VS tooling) | **success** — format+lint, test, build, dependency audit |
| [46056620205](https://github.com/shambrain/DiscoDesk/actions/runs/46056620205) | `87f8030` (SID endpoint) | **failure** — only `Studio launch smoke test`; `tauri build` and the IPC smoke passed |
| [46058125294](https://github.com/shambrain/DiscoDesk/actions/runs/46058125294) | `6e58c93` | **success** — all five jobs |
| [46062818178](https://github.com/shambrain/DiscoDesk/actions/runs/46062818178) | `77d9f08` | **failure** — only `Studio launch smoke test`; annotations show the window appeared (`mainWindowHandle=197014`, correct title) and the failure was the graceful-close wait |
| [46063754028](https://github.com/shambrain/DiscoDesk/actions/runs/46063754028) | `4f7f0a2` | **success** — all five jobs, `0 skipped assertion(s)`, and no graceful-close warning, so the close completed within the wait on that run |
| CodeQL `5c90e10` … `6e58c93` | — | **success** |

The documentation commit that records this table does not alter code; its own run is
tracked separately and is not asserted here.

Two runs were needed to get the smoke test right, and both failures were real signals
about the test rather than about the product: the first because job logs are not readable
without authentication (so the script was instrumented), the second because the test
asserted OS close timing instead of the lifecycle invariant.

**Observed variability, recorded deliberately:** the Studio's graceful close completes
within the wait on some runner runs (`4f7f0a2`, no warning) and not others (`77d9f08`,
where the window had appeared correctly and the process lingered). Locally it exits with
code 0 every time. Recommended follow-up: handle `WindowEvent::CloseRequested` and call
`app_handle().exit(0)` so shutdown does not depend on WebView2 teardown timing.

`5c90e10`'s run was cancelled by this repository's own `concurrency: cancel-in-progress`
when the following commit was pushed; four of its five jobs had already passed.

### 3.8 Clean-checkout reproducibility

A fresh clone of commit `5c90e10` — no `target/`, no `node_modules/`, no `dist/` — ran the
canonical script end to end and exited **0**: guards, frontend install/typecheck/tests/build,
fmt, clippy, the full test suite, build, both smoke tests and `cargo deny check all`.

This validates the documented ordering requirement: the frontend must be built before any
cargo command that touches the studio crate.

### 3.9 Not verified

| Item | Status |
|---|---|
| GitHub Actions green for the Studio implementation | **Verified** — `6e58c93`, run 46058125294, all five jobs |
| Interactive debugger session (breakpoints, call stack) | **AWAITING HUMAN.** Binaries, matching PDBs (with embedded Rust source paths) and launch profiles are verified; the procedure is in `docs/VISUAL_STUDIO_DEBUGGING.md`. No interactive result is claimed. |
| Studio window creation in CI | **Verified** on the hosted runner — annotation recorded `desktopDetected=True` and `0 skipped assertion(s)`. |
| CPU/memory profiling | **NOT VERIFIED.** No profiling session was run; no performance numbers are claimed anywhere. |
| macOS / Linux | **NOT IMPLEMENTED** (Gates 7/8). |
| Ctrl-C graceful shutdown of the engine | **NOT IMPLEMENTED.** The documented stop path is `ShutdownEngine`. |
| Studio console window hidden in windowed mode | **NOT IMPLEMENTED.** The console subsystem stays attached so `--probe` can write to stdout. |

---

## 4. Gate 0 acceptance status

| Directive §9 criterion | Status |
|---|---|
| Check/build/test on the actual supported Windows target | **Met** — §3.1, §3.2 |
| CI reproduces the same commands | **Met** — green at `af59646` and `6e58c93` |
| **Engine and Studio are separate processes** | **Met** — §3.3, §3.4 |
| IPC ownership, versioning, permissions, error behaviour documented | **Met** — `docs/IPC_PROTOCOL.md` |
| IPC behaviour covered by tests | **Met** — frame/envelope/command/ACL, plus both process smoke tests |
| No unbounded background task | **Met** — no async runtime in the engine; one interval and one in-flight guard in the UI; guards in `check.ps1` |
| No placeholder marked complete | **Met** — deferred crates absent; capability probes report `unknown` |
| Format/lint/test/security configuration | **Met** |
| Licence and third-party notices with verified contents | **Met** — generated from `cargo deny list` |
| `PLATFORM_SUPPORT.md` | **Met** — measured matrix |
| Fixture conventions and integration harness | **Met** — two smoke scripts driving real binaries |

**Gate 0 is met.** Every acceptance item in `OPENCODE_MASTER_DIRECTIVE.md` §9 now has
recorded evidence, including a green GitHub Actions run covering the Studio
(`46058125294`). Gate 1 (audio capture and DSP) may begin.

---

## 5. Defects found and fixed during this work

Grouped by cause; each compiled cleanly or was invisible to a compile-only check.

**Engine / IPC**
1. `frame.rs` had `};` where `});` was required — `dd-ipc` had never compiled.
2. `transport/mod.rs` did not declare its `windows`/`unix` submodules.
3. `SetEffectSettingsPayload` derived `Eq` while containing `f32`.
4. `windows.rs` targeted a different `windows`-crate API (22 errors); rewritten against the
   vendored 0.62.2 bindings.
5. `tracing-subscriber` was missing the `env-filter` feature.
6. `build_file_writer` dropped the `WorkerGuard` from `non_blocking`, which would have
   silently stopped the log writer.
7. Pipe created with `nMaxInstances = 1`, so the replacement listening instance could not
   be created and the accepted connection was dropped.
8. `DisconnectNamedPipe` in `Drop` discards unread data, losing the `ShutdownEngine`
   acknowledgement.
9. The engine closed the connection after an unknown command; the contract keeps it open.
10. A client process exiting surfaced as `ERROR_BROKEN_PIPE` and was logged as a warning;
    it is a normal disconnect and now maps to `PeerClosed`.

**Tooling and policy**
11. `deny.toml` did not match cargo-deny 0.22.1: `licenses.unknown`/`licenses.deny` were
    removed upstream, and `advisories.unmaintained`/`unsound` take scopes, not lint levels.
12. `[licenses.private] ignore` did not apply because the crates lacked `publish = false`.
13. Intra-workspace `path` dependencies had no `version`, which is an implicit `*`.
14. `rustfmt.toml` used `newline_style = "Windows"` while `.gitattributes` forces `eol=lf`,
    so `cargo fmt --check` failed on a fresh checkout. Switched to `Unix`.
15. `clippy.toml` contained keys that are hard errors (`max-file-size`, `fix`).
16. `[graph]` audited the entire cross-platform graph, reporting a Linux-only `glib`
    unsoundness we cannot act on; scoped to the shipped target.

**Visual Studio**
17. `VsDevCmd` environment import was broken: PowerShell re-quoted the nested `cmd /s /c`
    argument, and `ExitCode` was read after `Dispose()`.
18. Build/Rebuild Open Folder tasks used `type: launch` with `contextType: build`, making
    VS treat them as debug targets.

**Studio**
19. **Two competing endpoint derivations** (engine: `USERNAME`; transport: SID + pid). The
    SID+pid form is unguessable to another process, so the Studio could never have found
    the engine. Consolidated into `dd_ipc::endpoint`.
20. Scripted test responses hard-coded `request_id: 1` while the client correctly
    incremented, which is why the fixtures were wrong, not the client.
21. `tauri-build` requires `icons/icon.ico` for the Windows resource file even with
    bundling disabled; a provisional icon was generated and is disclosed in the notices.
22. **The endpoint name was derived from `USERNAME`**, which was empty in this project's
    own development shell, silently collapsing every account onto
    `discodesk-engine-default`. Verified empirically by running the binaries. The segment
    is now a hash of the account SID from the process token, and confirmed invariant under
    `USERNAME=''`, `'Alice'` and `'SomeoneElse'`.
23. **The Studio launch smoke test conflated the OS close with the invariant.** It failed
    twice on CI at two different points, and job logs require authentication, so the script
    was instrumented to emit check-run annotations. Those showed the window *does* appear on
    the runner with the correct title, and that `WM_CLOSE` simply does not end the process
    within the wait there, while locally it exits with code 0. The step now asserts what
    actually matters (the process is gone, the engine survives and still answers), performs
    a bounded graceful close with a terminate fallback, and surfaces a lingering close as a
    **warning** annotation rather than a false pass or a false failure. Window assertions
    remain environment-gated: skipped where there is no desktop, never reported as passed.

---

## 6. What must happen next, in order

1. Perform one interactive Visual Studio debug session against `discodesk-studio.exe`
   (breakpoint, call stack, PDB load) and record it as evidence — procedure and verified
   prerequisites are in `docs/VISUAL_STUDIO_DEBUGGING.md`.
2. Decide the project licence (`docs/LICENSING_DECISION.md`, `docs/GATE0_PLAN.md` D1).
   Engineering continues meanwhile; distribution stays blocked until it is decided.
3. Begin Gate 1: WASAPI system/output loopback, deterministic DSP, and the telemetry CLI.

---

## 7. Newly specified (not implemented)

- [ ] M2 per-monitor wallpaper observer and authoritative reconciliation.
- [ ] M2 content-hash cache reuse on wallpaper change.
- [ ] M2 opt-in automatic reaction policy.
- [ ] M2 native Magic Wand with tray/keyboard fallback.
- [ ] M2 native local notifications with cooldown/deduplication.
- [ ] M3 editable local creator presets and .ddpreset.
- [ ] M3 Steam Workshop preset publishing/subscription.
- [ ] Calm Studio design system and full accessibility review.

These remain unchecked and deferred until M1 Windows MVP stabilization.

---

## 8. Gate 1 — audio capture, DSP and telemetry

**Status: implemented and measured.** Details of the signal path and the maths are in
`docs/AUDIO_PIPELINE.md`; the design decision is `docs/ADR/0013`.

### 8.1 What exists

| Path | Contents | Tests |
|---|---|---|
| `crates/dd-dsp` | radix-2 FFT (verified against a naive DFT), Hann window, six band zones, dBFS normalisation, positive spectral flux, refractory onset detection, hop-derived envelopes, analytic critically damped spring | 56 |
| `crates/dd-audio` | `WAVEFORMATEX` parsing, PCM-to-mono for f32/i16/i32/u8, bounded SPSC ring, capture stats, WASAPI loopback backend, capture/DSP threads with recovery | 36 + 4 ignored hardware |
| `apps/discodesk-telemetry` | CLI reading live telemetry over IPC; `--json`, `--watch`, `--interval`, `--count`, `--start`, `--stop` | 2 |
| Studio audio panel | device, format, six level meters with printed values, level, onset, counters, DSP timing | 35 frontend |

### 8.2 Measured on this host

Windows 10 19045, device `OUT 1-2 (4- BEHRINGER UMC 202HD 192k)`, **44.1 kHz, 2 ch, f32**.

| Scenario | Result |
|---|---|
| Rendered silence | bands exactly `[0,0,0,0,0,0]`, −120 dBFS |
| Pure 1 kHz at 0.5 amplitude | presence **0.86**, every other band **0.00** |
| 100 Hz + 1 kHz + 8 kHz mix | punch 0.79, presence 0.76, air 0.68 |
| ~4 s capture | 417 packets, 183,897 samples, **0 dropped**, 0 restarts |
| DSP per hop (release) | 24–30 µs typical, **55 µs worst** |
| DSP per hop (debug) | 300–600 µs typical, 1.47 ms worst |
| Hop budget | 21.3 ms @48 kHz, 23.2 ms @44.1 kHz |
| Runtime stop (join both threads) | 4–15 ms |
| After playback stops | presence 0.86 → 0.07 → 0.00, state `Silent` |

Release DSP is well under 1% of one core for analysis. No claim is made for other
hardware, rates or channel counts.

### 8.3 Protocol

`GetAudioTelemetry`, `StartAudio`, `StopAudio` are additive; `PROTOCOL_VERSION` stays 1
because an older client never sends them and an older engine answers `UnknownCommand`.
Payload documented in `docs/IPC_PROTOCOL.md` §6.2. PCM never crosses IPC.

### 8.4 Two defects found only by running it

1. **Envelopes froze when playback stopped.** WASAPI loopback delivers no packets during
   silence, so the DSP stopped receiving hops. The engine now synthesises silence
   proportional to elapsed time after a 100 ms gap.
2. **Concurrent loopback opens were unreliable.** Four hardware tests in parallel each
   opened a client; one reported `Unavailable`, while the same test serially reached
   `Streaming`. The tests serialise themselves; the product opens exactly one client.

### 8.4b Clean-checkout reproducibility

A fresh clone of `8ce619f` with no `target/`, `node_modules/` or `dist/` ran
`scripts/check.ps1` end to end and exited **0**: guards, frontend install/typecheck/tests/
build, fmt, clippy, 220 tests, build, both smoke tests and `cargo deny`. Gate 1 is
reproducible from a clean clone, not only from an incrementally built tree.

### 8.5 Not implemented at Gate 1

- Per-application capture (`GetAudioSources`/`SetAudioSource` refuse, naming Gate 6). This
  host is build 19045, below the documented 20348 threshold.
- Beat/tempo estimation. Spectral flux is an onset feature, not a beat tracker.
- A long low-frequency FFT path; sub-bass resolution remains the 2048-point limit.
- Adaptive percentile normalisation and channel weighting.

### 8.6 Gate 1 acceptance

| Criterion | Status |
|---|---|
| Real WASAPI system/output loopback works | **Met** — measured |
| Device lifecycle and recovery | **Implemented, NOT exercised on hardware.** The 2 s identity poll, invalidation retry and bounded backoff exist and are unit-tested, but no default-endpoint switch or physical disconnect was performed on this host, so recovery is not claimed as verified. |
| Deterministic six-band DSP | **Met** — 56 tests, bitwise determinism |
| Spectral flux and transient detection | **Met** — relative flux, refractory |
| Time-correct smoothing | **Met** — coefficients from the actual hop |
| Engine owns audio processing | **Met** — `AudioRuntime` lives in the engine |
| Real telemetry CLI through existing IPC | **Met** |
| Studio displays actual telemetry | **Met** |
| Deterministic and hardware tests pass | **Met** — 220 tests, 4 hardware tests run deliberately |
| Full CI green | **Met** — run [46142411477](https://github.com/shambrain/DiscoDesk/actions/runs/46142411477), all five jobs, `0 skipped assertion(s)` |
| CodeQL green | **Met** — run [46142411476](https://github.com/shambrain/DiscoDesk/actions/runs/46142411476) |
---

## 9. Gate 2 — wallpaper analysis, GPU renderer and Studio preview

**Status: implemented and measured on this machine.** Signal path and maths:
`docs/IMAGE_PIPELINE.md`, `docs/RENDERING.md`. Decisions: `docs/ADR/0014`.

### 9.1 What exists

| Path | Contents | Tests |
|---|---|---|
| `crates/dd-platform` | read-only `IDesktopWallpaper` discovery (MTA, per-monitor, slideshow, solid colour, detached monitors), host capability reporting | 10 |
| `crates/dd-analysis` | guarded decode (80 MP budget from the header), box downsample, seven deterministic planes, palette, versioned content-addressed cache (atomic writes, checksum, 256 MiB LRU) | 55 |
| `crates/dd-renderer` | `wgpu` offscreen renderer, WGSL shader, motion budget, audio mapping, JPEG preview encoding | 37 + 1 ignored GPU test |
| `discodesk-engine` | discovery → analysis thread → upload → on-demand render; seven new commands | 11 |
| `discodesk-telemetry` | `--wallpapers/--analysis/--render/--preview-dir/--shutdown` | 2 |
| Studio | wallpaper panel: engine-rendered preview, source selection, re-analyse, motion/reduced-motion, four sliders, fps and quality, cache/confidence/adapter/frame timing | 55 frontend |

`scripts/gate2-diagnostic.ps1` runs the whole path against the live desktop and writes
`report.json` plus preview JPEGs outside the repository.

### 9.2 The real wallpaper on this machine

| Field | Value |
|---|---|
| Discovery | `IDesktopWallpaper`: 2 monitor ids, 1 attached, slideshow state `enabled` |
| Source | `…/MillionDollarBills/wallhaven-lywpjl.jpg` (redacted to two segments in the UI) |
| SHA-256 | `132191b1ac9e4f560301269eb781d89ffe36b9c015f82685db528cb0814f1cd6` |
| Decoded | **4124 × 2626**, JPEG, 7,061,949 bytes, orientation 1 |
| Analysis | pipeline v3, maps 320×204, confidence **61**, depth `heuristic` (45) |
| Protection | **20.5 %** protected, **44.4 %** particle-safe |
| Cache | first load **miss**, next process start **hit** (`loadMs` 1092) |
| Preview | 1280×814 JPEG ~410 KiB, frames advancing |

Cache, analysis and preview were verified through the real IPC path with the real
engine; the preview was rendered by the real adapter.

### 9.3 Renderer, measured

Windows 10 19045, **AMD Radeon RX 6700 XT**, DX12, driver 32.0.21045.29003,
hardware adapter (`softwareFallback: false`).

| Metric | Value |
|---|---|
| p50 frame (submit + readback) | **3.37 ms** at 1280×814 |
| p95 frame | 19.6 ms (first frame, pipeline creation) |
| Upload | 2.4 ms for a 43.3 MB texture |
| Preview encode | JPEG q82, ~410 KiB |
| Audio DSP during the same session | p50 19–32 µs, one **15.6 ms** startup outlier, 0 dropped of 83,439 packets |
| Steady state, 240 frames | **p50 1.90 ms, p95 2.21 ms, worst 5.83 ms** |
| Working set, 300 preview frames | 16.7 MB before the GPU, **224.8 MB** after the first 60, flat to ±0.5 MB across the next 240 |
| Render fidelity vs source | luminance correlation **0.986**, mean absolute difference **1.7 %** (JPEG plus the instantaneous parallax offset) |

The earlier p50/p95 (3.37 / 19.6 ms) came from a six-frame run that included device
and pipeline creation; the steady-state numbers above are the ones to quote.

The audio outlier is recorded, not smoothed over: it is the first hop after process
start, well inside the 23 ms hop budget but 500× the steady state.

### 9.4 Defects found by running it

1. **The release Studio served no UI at all.** `cargo build --release` did not enable
   Tauri's embedded-asset feature, so the webview navigated to the Vite dev URL and
   showed "can't reach this page". Every previous Studio smoke test only asserted that
   a window existed, so this had been invisible since Gate 0. Fixed by making
   `custom-protocol` a default feature; verified by capturing the running window.
2. **Subject protection was effectively zero.** The absolute `edge/255` threshold
   protected 0.003 % of a soft-edged wallpaper. Detail is now measured against the
   image's own 90th-percentile edge magnitude with a floor and a knee: 20.5 % on the
   same image, with tests pinning both a checkerboard (protected) and a gradient
   (not).
3. **The Gate 2 invoke handler list was incomplete** in one edit; eight commands were
   compiled but not registered. Found by checking the window rather than the build.

### 9.4b Reduced motion and motion-off, verified on the engine

Through `discodesk-telemetry --reduced-motion/--motion` against the live engine:

| Setting | parallax | breathing | particles | audio gain | any motion |
|---|---|---|---|---|---|
| baseline | 0.00315 | 0.00135 | 0.1125 | 0.45 | true |
| reduced motion | **0** | **0** | **0** | 0.054 | **false** |
| motion off | **0** | **0** | **0** | **0** | **false** |
| restored | 0.00315 | 0.00135 | 0.1125 | 0.45 | true |

### 9.5 Deliberately not claimed

- **Desktop wallpaper behind the icons.** Gate 3 composites the host's frames on the
  desktop (§10), including one owner-authorised capture with the icon grid drawn over it.
  This machine normally hides desktop icons, and that state was restored.
- **A depth model.** None is bundled, downloaded or referenced. Depth is the labelled
  heuristic and confidence is capped at 65.
- **Cache speed.** A hit skips map building (~13 ms) but not the JPEG decode or the
  texture upload; `loadMs` is 1092 on this 4124×2626 image. Reported as measured.
- **Multi-monitor and slideshow behaviour on hardware.** The provider handles both and
  unit tests cover the shapes, but this machine exposes one attached display and a
  static image, so a real per-monitor difference and a real slideshow advance were
  not exercised.
- **Device-loss recovery.** Implemented (drop, reload, re-upload, report) but not
  induced on hardware; there is no supported way to force a TDR from a test.
- **Long-run memory.** 300 preview frames stayed flat at 224.8 MB, which is evidence
  of no per-frame leak, not a multi-hour soak test.
- **Any performance claim on other GPUs, resolutions or drivers.**

### 9.6 Gate 2 acceptance

| Criterion | Status |
|---|---|
| Gate 0 and Gate 1 behaviour intact | **Met** — their tests still pass; audio untouched except a read-only input mapping |
| Windows discovers the displayed wallpaper | **Met** — real discovery, hash matched the file |
| Multi-monitor and slideshow handled | **Implemented, AUTOMATED-TESTED only** (one attached display here) |
| Real wallpaper through the production ingestion pipeline | **Met** |
| Local analysis produces validated output or a labelled fallback | **Met** — heuristic, labelled, confidence capped |
| Cache works across repeated loads | **Met** — miss then hit across processes |
| Real wgpu renderer displays the wallpaper | **Met** — HARDWARE-TESTED |
| Renderer integrated with Studio | **Met** — VISUALLY-VERIFIED from a captured window |
| Controls change real renderer settings | **Met** — quality change altered the frame from 1280×814 to 1920×1222 |
| Six-band audio drives visual behaviour | **Met** — same mapping the DSP feeds; silence/stale/onset tested |
| Silence, transients, source loss behave | **Met** — 16 mapping tests; live silence and decay observed |
| Reduced motion and conservative defaults | **Met** — reduced motion zeroes displacement; defaults are 0.45/0.35/0.30/0.25 |
| Real current-wallpaper preview tested here | **Met** — `scripts/gate2-diagnostic.ps1`, all checks passed |
| Adapter and performance recorded | **Met** — §9.3 |
| Automated tests and CI pass | **Pending this commit's CI run**; a clean clone of `61c7520` with no `target/`, `node_modules/` or `dist/` ran `scripts/check.ps1` to exit 0 |
| Visual Studio build/debug integration intact | **Met for build; debugger session still awaits a human** |
| Documentation and execution-state updated | **Met** |
| No wallpaper, private data or diagnostics committed | **Met** — diagnostics under `%TEMP%`, wallpaper untouched |
---

## 10. Gate 3 — Windows desktop hosting

**Status: implemented, integrated, and visually verified on this machine.** The desktop
renders the pipeline's frames behind the icon layer. Evidence: `docs/GATE3_RESULTS.md` and
`docs/GATE3_ROOT_CAUSE.md`; architecture: `docs/ADR/0015`; research:
`docs/research/WINDOWS_DESKTOP_HOSTING_RESEARCH.md`.

### 10.1 What exists

| Path | Contents | Evidence |
|---|---|---|
| `crates/dd-platform/src/desktop_host.rs` | Shell discovery with validation and fallback, host window, message pump, lifecycle flags, DPI awareness | 20 tests; **HARDWARE-TESTED** window creation |
| `crates/dd-renderer/src/{pipeline,surface}.rs` | One shared pipeline; per-monitor swap chains on one device | 38 tests; surface API guards |
| `apps/discodesk-engine/src/desktop.rs` | Host thread, monitor sessions, paced rendering, parent checks, rate-limited rehost, wallpaper digest monitoring | status/monitor/event tests |
| IPC + Studio | `StartDesktopHost`, `StopDesktopHost`, `GetDesktopHostStatus`; panel with start/stop, per-monitor state and events | protocol tests; 59 frontend tests |
| `scripts/gate3-diagnostic.ps1` | Baseline/hosting/after screenshots, hashes, start/stop, report | runnable |

### 10.2 Measured on this machine

| Observation | Result |
|---|---|
| Display | 3440×1440 at 150 %, one attached display, 60 Hz, RX 6700 XT (Dx12), console session |
| Host window | created, full size, `IsWindowVisible`, parent alive, destroyed cleanly |
| `0x052C` | `(0xD, 1)` splits the desktop and creates the wallpaper `WorkerW`; `(0,0)` and `(0xD,0)` are accepted and ignored |
| Wallpaper `WorkerW` | top-level, owned by `Progman`, `ex = 0x080000A0` (`NOACTIVATE|TOOLWINDOW|TRANSPARENT`), **not** `WS_EX_LAYERED` |
| Host placement | child of that `WorkerW`, bottom of its siblings; the icon `WorkerW` is a separate top-level window above it |
| Desktop pixels | nine points matched the host's source image exactly (delta 0) while the Windows wallpaper was a different image |
| Frames | 0.64-0.73 ms per render+present, 30-60 fps, `occluded: 0`; standalone surface probe 177 frames / 3 s |
| Real audio | WASAPI loopback; six bands route to their own tone; brightness tracks bass/energy; shader probe +3.74 % mean from silence to full-scale |
| Shell customisation | `PecoFence` fences, `Seelen UI` dock/toolbar, `Windhawk` - all left running |

Four engine defects were found and fixed in the process: the desktop surface's
`Bgra8UnormSrgb` target rejected the offscreen pipeline (each view now builds the same
pipeline for its own format), an uncaptured wgpu validation error aborted the entire engine
under `panic = "abort"` (the device now records it and `check_device` surfaces it), the swap
chain was never presented (wgpu 30 discards a `SurfaceTexture` dropped without
`Queue::present`, which was the black-desktop root cause), and a selected wallpaper change
did not rehost while hosting (the selected source is now compared on the same 5 s timer as
the desktop digest).

**Correction to the earlier root cause:** Group Policy `NoActiveDesktop = 1` is present, but
it does not prevent the `(0xD, 1)` split, and the "not composited" observations were
unpresented swap chains. Details and the style-bit misread:
`docs/GATE3_ROOT_CAUSE.md`. The policy was not changed.

**Conclusion:** the criterion "the actual Windows desktop displays the animated wallpaper,
behind the icons" is **VISUALLY-VERIFIED**.

### 10.3 Deliberately not claimed

- Multi-monitor hosting, Explorer-restart recovery and wallpaper-change reload on real
  hardware (implemented, not exercised).
- Fullscreen/battery/sleep suspension and a soak test (not implemented).
- Cross-process host isolation (recommended by the documented DPI reset; not done).

### 10.4 Gate 3 acceptance

| Criterion | Status |
|---|---|
| Gates 0–2 intact | **Met** — their tests pass |
| Host subsystem, surfaces, orchestration | **Met** — IMPLEMENTED, AUTOMATED-TESTED, HARDWARE-TESTED |
| Studio controls and honest status | **Met** — AUTOMATED-TESTED |
| Desktop displays the animation | **Met** — VISUALLY-VERIFIED (nine-point pixel match) |
| Audio drives desktop movement | **Met** — measured against WASAPI loopback |
| Desktop interaction preserved | **Met** — child below the icon view, `HTTRANSPARENT`, no topmost; icons drawn over the host in `desktop-icons-acceptance.png` |
| Studio closes without stopping playback | **Met by architecture** (host lives in the engine); not visually confirmed |
| Engine shutdown/restart | **Met** — stop joins the host thread; not visually confirmed |
| Wallpaper files/configuration unchanged | **Met** — read-only APIs only; a test and the diagnostic verify hashes |
| Reduced motion / motion off | **Met for the preview** (measured); the host uses the same budget |
| Performance measured | **Met** — per-monitor `lastFrameMicros`, frame counts, 0.64-0.73 ms |
| CI and CodeQL | **Met for the previous code state** — CI [46241546148](https://github.com/shambrain/DiscoDesk/actions/runs/46241546148), CodeQL [46241546158](https://github.com/shambrain/DiscoDesk/actions/runs/46241546158); this change's runs are in the completion report |

Icon acceptance: after the owner authorised clearing `HideIcons` for one capture, the
icon grid was photographed over the hosted image and the setting restored. The sequence and
the Explorer-shutdown overwrite are recorded in `docs/GATE3_RESULTS.md` §6.

---

## 11. Phase 4 — native audio visualizers

**Status: renderer, settings, IPC, diagnostic CLI and the Studio panel implemented and
tested.** Specification:
`docs/AUDIO_VISUALIZER_SPEC.md`.

### 11.1 What exists

| Path | Contents | Evidence |
|---|---|---|
| `crates/dd-dsp/src/spectrum.rs` | Log-spaced spectrum (32/64/96/128, default 64), decimation, centroid/rolloff, all allocation-free | 10 tests |
| `crates/dd-dsp/src/engine.rs` | `FeatureFrame` now carries spectrum, waveform, centroid and rolloff | 65 tests in the crate |
| `crates/dd-renderer/src/visualizer/` | `VisualizerStyle` (16), `VisualizerSettings`, `VisualizerInput`, `VisualizerRenderer` on the shared device | 13 tests + 2 GPU tests |
| `crates/dd-renderer/shaders/visualizer.wgsl` | All sixteen styles, one full-screen pass | validated by naga in CI |
| `GetVisualizerFrame` IPC | 64..=1920 x 64..=1080 JPEG, same 640 KiB limit as the preview | protocol tests |
| `discodesk-telemetry --visualizer` | Writes every style (or `--style`) as JPEG | run against live audio |
| Studio Visualizer panel | Style picker, live toggle, engine-rendered `<img>` at 640x360, 250 ms single-flight polling | 68 frontend tests; captured live |
| `environment` gallery example | `cargo run -p dd-renderer --example visualizer_gallery -- <dir>` | 16 PNGs |

### 11.2 Measured

- All sixteen styles render distinct frames on the RX 6700 XT (FNV hash of every channel
  differs pairwise); gallery mean luminance 20-93, none black.
- Live WASAPI audio over IPC: two consecutive `classic-bars` frames at 640x360 differ in
  shape with the music; JPEG 7-15 KB.
- Per-frame cost at 640x360 over IPC (3 frames per style, live audio): GPU submit
  **63-100 µs** per style; readback **525-827 µs** including `map_async` and polling.
  The first frame of a style also carries shader/state warm-up (classic-bars averaged
  556 µs submit). These are measured, not budgeted.
- `the_shader_is_valid_wgsl` parses and validates the shader without a GPU, so CI catches
  WGSL errors; the GPU style test is ignored unless a real adapter exists.

### 11.3 Not done in this step

- **DiscoDock consumer.** Phase 5: the dock now renders this visualizer
  (`docs/DISCODOCK_SPEC.md`); its transport controls and now-playing metadata are not
  implemented.
- **Real stereo channels.** The DSP analyses the mono mix; `Stereo Scope` and `Phase Scope`
  say so in the spec and draw one honest trace.
- **Album-art palette mode.** Accepted by the settings, not yet sourced (now-playing work).
- **Curve editor.** Sensitivity/gain/attack/release exist; the shared input-to-effect curve
  editor is Phase 6 Studio work.
- **Settings persistence.** The panel holds its choice for the session; saving presets is
  Phase 6 (versioned settings and migrations).

---

## 12. Phase 5 — DiscoDock

**Status: the dock window, its renderer, settings persistence, IPC and the Studio panel are
implemented, unit-tested and verified on this machine; media metadata and transport controls
are not implemented.** Specification: `docs/DISCODOCK_SPEC.md`.

### 12.1 What exists

| Path | Contents | Evidence |
|---|---|---|
| `crates/dd-dock` | `DockSettings`, pure `DockLayout`, versioned atomic `DockStore` | 21 tests |
| `crates/dd-platform/src/dock_window.rs` | Topmost `WS_EX_NOACTIVATE` popup, rounded region, message pump | `dock_probe` example places it |
| `crates/dd-renderer/src/dock.rs` | Chrome + visualizer composite on one swap chain | 56 crate tests, both shaders naga-validated |
| `apps/discodesk-engine/src/dock.rs` | `DockService`: owning thread, status snapshot, work-area polling, recovery | 4 tests + live run |
| IPC | `StartDock`, `StopDock`, `GetDockStatus`, `SetDockSettings` | dispatcher test over `Command::all()` |
| `discodesk-telemetry --dock-*` | diagnostic client for every dock command | used for every measurement below |
| Studio `DockPanel` | start/stop, edge, style, "open with the engine", status | 78 frontend tests; captured |

### 12.2 Measured on this machine

- Placement: `x=1440, top=1283, 560×92` on 3440×1440 with a 51 px taskbar — centred on the
  **work area**, not the monitor, so it clears the taskbar.
- `frames=219`, `occluded=0`, `frameMicros≈15 496` over 4 s at a 60 Hz FIFO swap chain.
- The window is topmost, visible, not DWM-cloaked, and is the window `WindowFromPoint`
  returns at its centre.
- Live system audio drives the band: `%TEMP%\discodesk-gate3-audio-desktop\dock-live-final.png`.
- A synthetic-spectrum probe drives the band without audio:
  `cargo run -p dd-renderer --example dock_surface_probe`.

### 12.3 Not done in this phase

- **Media metadata and transport controls.** No now-playing, album art, seek or play/pause.
  The window answers `HTTRANSPARENT` until those exist.
- **Multi-monitor placement.** `monitorId` is stored; the dock always anchors to the primary
  monitor's work area.
- **Offsets, scale and `autoHide` UI.** Validated and persisted, no controls.
- **Occlusion recovery footage.** `occluded` stayed 0 in every run, so a real occluding
  window has not exercised that path.

---

## 13. Gate AI - model intelligence

**Status: Gate AI-1's registry and acquisition are implemented and measured; inference,
scene integration, Studio surfaces and desktop validation have not started.** Binding scope:
`docs/amendments/2026-12-11_AI_WALLPAPER_INTELLIGENCE.md`.

### 13.1 What exists

| Path | Contents | Evidence |
|---|---|---|
| `docs/amendments/2026-12-11_AI_WALLPAPER_INTELLIGENCE.md` | Binding Gate AI rules and phase order | cross-referenced from `PROJECT_MAP.md` |
| `docs/research/AI_WALLPAPER_MODEL_EVALUATION.md` | Candidate models with verified code/weight licences, pinned revisions, sizes and digests | every licence read from GitHub/HF APIs on 2026-12-11 |
| `crates/dd-models/manifest.json` | Depth Anything V2 Small (4 variants) and SlimSAM-77 (3 variants), each file pinned to a 40-hex revision and a SHA-256 | validated by `cargo test -p dd-models` |
| `crates/dd-models` | Manifest validation, store layout, hashing, `Fetcher` trait, resumable/atomic installer, `FileFetcher`, `HttpFetcher` | 21 unit tests + 2 network tests |
| `crates/dd-models/examples/install.rs` | Download/verify diagnostic with progress | used for the measurements below |
| `crates/dd-inference` | ONNX Runtime runtime, provider selection, Depth Anything V2 Small adapter implementing `dd_analysis::DepthEstimator` | 7 tests + live GPU/CPU probe |
| `docs/AI_INFERENCE.md` | Runtime, provider traps, adapter contract and measured timings | measured on this machine |

### 13.2 Measured on this machine

- Real pinned download: Depth Anything V2 Small FP32, 99,060,839 bytes, SHA-256
  `afb6a5c2...1df10c` verified, **32.15 s at 2.94 MiB/s**.
- Real resume: a 41,943,040-byte `.part` completed and verified in **193.44 s** (the link was
  slow at that moment; the tool reports transferred bytes rather than implying a constant rate).
- HTTPS range request: offset 10 returns exactly the tail (28 bytes) of the pinned
  `config.json`, proving `206` handling.
- Refusals covered by tests: unpinned URL, non-redistributable weights, bad digest, unsafe file
  name, missing default variant, duplicate model, unknown variant, a wrong digest leaving no
  file, cancel calling no transport, an oversized partial being discarded.
- The `dd-analysis` depth seam now does what it claimed: the injected estimator's plane is
  resampled onto the map grid and used, a model may report confidence up to 92, a failed model
  falls back to the heuristic with `meta.warnings` naming it, and the model identity still
  keys the cache. `PIPELINE_VERSION` is 4. Three new tests cover the model plane, the fallback
  and the cache key; `cargo test -p dd-analysis` is 57 passing.
- **Real depth inference runs and is wired into the engine.** ONNX Runtime 1.31 via `ort`
  2.0.0-rc.15: session load 423 ms, warm inference at the map-sized input **56.1 ms on
  DirectML** versus 249.7 ms on CPU (n=10), 433/490 nodes on DirectML, 57/490 shape/resize
  nodes on CPU as ONNX Runtime reports. A full model analysis of a 5120x2880 wallpaper is
  85.3 ms of compute versus 15.2 ms for the heuristic. Two provider traps are documented and
  handled: `ort` fails silently to CPU unless `.error_on_failure()` is used, and `DirectML.dll`
  must be beside the executable or DirectML fails with `887A0004`.
- Live engine evidence: `method: model`, `depth.source: model`,
  `modelId: depth-anything-v2-small`, `confidence: 92`, no warnings; removing the model
  directory returns `method: heuristic` with no warnings and no failure.
- The depth plane was inspected: the reference car wallpaper produces a coherent map (car
  nearer than the garage), written as `%TEMP%\discodesk-gate3-audio-desktop\depth-map-gpu.png`.
- **Segmentation probes implemented and measured.** SlimSAM-77 automatic proposals (100 point
  prompts) on the reference 5120x2880 wallpaper: 12 kept masks in 587 ms warm on DirectML
  (encoder 174 ms, batched decoder 364 ms), with the car, a wheel, a door, the ceiling band, the
  floor and columns segmented in the inspected overlay. EfficientSAM-Ti was measured on the
  same image and rejected: its split export needed one decoder call per prompt (674-787 ms),
  and three coordinate conventions produced 0-2 degenerate proposals instead of masks that
  follow the prompt. Segmentation is not yet behind the analysis pipeline seam.
- **Scene representation and Studio view implemented.** SlimSAM now implements
  `dd_analysis::ObjectSegmenter`; proposals become a versioned scene (object records plus an
  eighth label plane, cache container v2, segmenter identity in the cache key). Live engine
  analysis of the reference wallpaper: `method=model`, `scene.source=model`,
  `slimsam-77-uniform`, **7 objects**, no warnings, 1.48 s of compute including cold inference.
  The Studio parses and lists the scene (id, confidence, area, mean depth, protection); 80
  frontend tests pass.
- **Scene contract v2 (BUILD A).** The scene now carries the canonical depth convention
  (`0` = no evidence, `1..=255` far..near), robust per-object statistics (median, p10, p90,
  valid-pixel coverage), deterministic label ownership by confidence → depth → area → id,
  a measured and acyclic overlap graph, and foreground/middle/background/uncertain layers with
  a layer confidence. Motion eligibility is an explicit enum (`eligible`, `protected`,
  `uncertainLayer`, `lowConfidence`, `sparseDepth`, `tooLarge`) so the Studio can say why an
  object will not move. `PIPELINE_VERSION` is 6. 78 `dd-analysis` tests pass, including
  ownership independence from proposal order, uncertain depth, demotion of large regions,
  resolved and unresolved overlaps, and a cycle check on the occlusion graph. The Studio shows
  layer, depth quantiles, coverage, motion state and the resolved-overlap count (82 frontend
  tests).
- **Object extraction and background reconstruction (BUILD B).** `dd_analysis::composite`
  produces a background plate (source minus extracted objects, holes filled), bbox-sized RGBA
  cutouts with a 2 px feathered alpha, and per-object quality records. Extraction is limited to
  visible `eligible` objects under a 45% hole budget. The fill is a multi-scale diffusion at the
  detail resolution with bilinear pull and 24 smoothing passes; it does not recover texture.
  Static recomposition is measured on every build: `staticOutsideMaxError` is **0** on the
  reference wallpaper. Measured live: 6 cutouts, 14.1% reconstructed, 287-313 ms build,
  `staticMeanError` 0.02-0.03. 12 composite tests (static recomposition, no duplicate after
  moving, large/hidden/protected objects, gradient fill error 12.75/255, layer geometry).
  `PIPELINE_VERSION` 7, cache container 2, masks now run at a 1024-long-edge detail resolution
  with a cached detail label plane.
- **Object-aware rendering (BUILD C).** The renderer now uploads a reconstructed background
  plate, a nearest-sampled detail label plane and up to 8 object records. The shader's object
  path composites each object from the original image at its own bounded offset, back to front,
  over the background plate; the whole-image path is unchanged when no scene exists. Per-object
  offsets use a deterministic golden-angle phase per label index, layer scaling
  (foreground 1.0, middle 0.45, background 0.18), the same 2% parallax cap, and a 22% background
  drift. Binary label ownership replaced a blended coverage ramp after the blended version left
  a visible dotted outline at rest on the reference wallpaper. Shader compilation is captured in
  a validation scope and reported as a typed error. Measured: zero-motion supra preview differs
  from the source by mean 5.5/255 at JPEG 82; the new GPU test moves one object and proves the
  reconstructed background shows where it was (3 ignored GPU tests pass on the RX 6700 XT).
- **Music-reactive motion profiles (BUILD D, partial).** `RenderSettings` now carries a
  `MotionProfile` (Calm/Balanced/Expressive/Custom) that scales parallax, breathing, particles,
  audio gain and per-layer gains before the hard caps; the renderer reads the per-layer gains
  from the budget instead of a fixed constant. `VisualResponse` gained a 140 ms onset cooldown so
  a sustained transient stream cannot retrigger every frame. The profile is part of the IPC
  payload (`profile`, default `custom` for an older client) and a Studio selector. 63 renderer
  tests pass, including profile ordering, cap enforcement and the cooldown. Live WASAPI loopback
  (BEHRINGER UMC 202HD): capture stopped → response 0.000; capture streaming → energy 0.160,
  bass 0.733, treble 0.565; capture stopped again → energy 0.003, bass 0.013, treble 0.010,
  `silent=true`. A synthetic 60 Hz vs 4 kHz tone did not separate into distinct bands on that
  device (broadband values for both), so per-band separation remains unit-tested rather than
  live-demonstrated on this hardware.
- **Non-destructive scene corrections (BUILD E, partial).** Corrections are a separate record
  keyed by source SHA-256 and stable object id, applied after segmentation, with their revision
  folded into the cache key. A correction can change visibility, protection, layer, motion and
  intensity; protection wins over a motion request; a stale id is reported and ignored. Files
  are written atomically under `%LOCALAPPDATA%\DiscoDesk\corrections`. The Studio has per-object
  controls, client-side undo/redo and reset-to-AI. Live verification on the reference wallpaper:
  protect + foreground + motion-off applied (`protected=true`, `layer=foreground`,
  `motion=userDisabled`), survived a full engine restart, and reset returned to
  (`protected=false`, `layer=background`, `motion=eligible`). Mask painting/erasing is **not**
  implemented; AI-S7 is partial.
- **Model manager and warm-up (BUILD F, partial).** `GetModelStatus` reports each manifest model's
  role, revision, license, variants, per-file sizes and digests, on-disk state, active flag,
  execution provider and open error. Live: both models `installed` at the exact byte counts
  (depth 99,060,839; SlimSAM 39,833,906) and `active` on `DirectMLExecutionProvider`, warmed up
  on a background thread at startup. A Studio Models panel shows the same facts. Explicit
  install/removal and hash verification actions are not wired to the UI yet.
- **Performance on the target hardware (BUILD G, partial).** Reference 5120×2880 supra, 12
  objects / 6 cutouts / 45% reconstructed, expressive profile, 1920×1080 preview: frame p50
  **2.46 ms**, p95 **3.01 ms**, worst 14.71 ms; wallpaper upload 22.2 ms / 59.0 MB; cached load
  1067 ms (decode + 453-478 ms composite rebuild); cached analysis compute 650.9 ms. The 45%
  reconstructed case also showed the hole-budget guard skipping four large proposals. Not yet
  measured: CPU/GPU memory via a profiler, full-corpus quality metrics, audio-response latency
  end to end. The composite is rebuilt on a cache hit because the full-resolution plate is not
  cached.
- **Desktop hosting re-checked (BUILD H, blocked).** On the reference machine the host starts,
  creates one surface for the 3440×1440 display, uploads the 5120×2880 wallpaper in 3 ms and
  presents **203 frames in 6 s**, then stops cleanly with no orphan engine process. But the
  status reports `visible: false`, `compositing: "not-verified"` and `dedicatedLayer: false`, so
  the animated image is **not** verified behind the desktop icons under the current shell
  (Seelen UI / PecoFence / Windhawk). This matches the earlier Gate 3 blocker; AI-S10 stays
  blocked and is not claimed.

### 13.3 Not done

- No engine or Studio wiring: no download UI, no first-run acquisition, no progress display,
  no remove/update/rollback flow.
- No layer assignment, semantic labels, manual mask editing or motion use of the scene yet.
- No lighting intelligence, motion mapping or desktop validation for the AI path.
- No user-visible provider or analysis-quality control; the model is used when installed.
- `meta.warnings` is carried over IPC and rendered by the Studio, but no model failure has been
  exercised through the engine yet (only through pipeline tests).

### 13.4 Exact next task

Assign scene objects to foreground / middle / background layers from `meanDepth`, `areaFraction`
and overlap, then let the renderer sample the label plane so motion can be bounded per object
(the depth and segmentation paths are measured and should not be disturbed). After that, the
Studio mask overlay and manual correction, and a session warm-up at startup.