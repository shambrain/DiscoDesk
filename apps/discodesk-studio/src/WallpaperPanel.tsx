/**
 * Wallpaper, analysis, renderer and preview, as the Studio sees them.
 *
 * The component owns two polling rates, not one: preview frames need to keep up
 * with a 60 fps renderer, while analysis and adapter data change far less often.
 * Each loop has a single in-flight guard, so a slow engine can never build a queue.
 *
 * The preview image is a JPEG the **engine produced with its real wgpu renderer**.
 * Nothing here re-implements the shader, and no CSS filter stands in for motion.
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  analyzeWallpaper,
  fetchDesktopHostStatus,
  fetchPreviewFrame,
  fetchRenderTelemetry,
  fetchWallpaperAnalysis,
  fetchWallpapers,
  saveRenderSettings,
  selectWallpaper,
  setSceneCorrections,
  startDesktopHost,
  stopDesktopHost,
} from './api';
import {
  cacheLabel,
  defaultRenderSettings,
  describeAnalysis,
  describeControlError,
  describeHost,
  describePreview,
  describeRender,
  describeWallpapers,
  FRAME_RATE_CHOICES,
  type AnalysisView,
  type HostView,
  type PreviewView,
  type RenderSettings,
  type RenderView,
  type SceneCorrection,
  type SceneLayer,
  type SceneMotion,
  type WallpaperView,
} from './wallpaper';

/** Merges one override into the correction list, dropping empty records. */
function mergeCorrection(
  list: SceneCorrection[],
  id: number,
  patch: Partial<SceneCorrection>,
): SceneCorrection[] {
  const existing = list.find((correction) => correction.id === id) ?? { id };
  const merged: SceneCorrection = { ...existing, ...patch };
  const cleaned: SceneCorrection = { id };
  if (merged.visible !== undefined) cleaned.visible = merged.visible;
  if (merged.protected !== undefined) cleaned.protected = merged.protected;
  if (merged.layer !== undefined) cleaned.layer = merged.layer;
  if (merged.motionEnabled !== undefined) cleaned.motionEnabled = merged.motionEnabled;
  if (merged.intensity !== undefined) cleaned.intensity = merged.intensity;
  const others = list.filter((correction) => correction.id !== id);
  const hasOverride = Object.keys(cleaned).length > 1;
  return (hasOverride ? [...others, cleaned] : others).sort((a, b) => a.id - b.id);
}

/** Human text for a compositing layer. These are motion layers, not semantic classes. */
function layerLabel(layer: SceneLayer): string {
  switch (layer) {
    case 'foreground':
      return 'foreground';
    case 'middle':
      return 'middle';
    case 'background':
      return 'background';
    default:
      return 'layer uncertain';
  }
}

/** Why an object is or is not allowed to move. */
function motionLabel(motion: SceneMotion): string {
  switch (motion) {
    case 'eligible':
      return 'can move';
    case 'protected':
      return 'protected';
    case 'uncertainLayer':
      return 'static: layer uncertain';
    case 'lowConfidence':
      return 'static: weak mask';
    case 'sparseDepth':
      return 'static: little depth';
    case 'tooLarge':
      return 'static: too large';
    default:
      return 'static';
  }
}

/** How often analysis, renderer and discovery are refreshed. */
const SLOW_POLL_MS = 1000;

/** How often a preview frame is requested while motion is on. */
const FAST_POLL_MS = 120;

/** How often a preview frame is requested in static or reduced-motion mode. */
const STATIC_POLL_MS = 750;

/** How long to wait after the last control change before sending it. */
const SETTINGS_DEBOUNCE_MS = 180;

const initialWallpapers: WallpaperView = {
  kind: 'unavailable',
  label: 'Wallpaper source unavailable',
  sources: [],
  monitors: [],
  hosting: false,
};

const initialAnalysis: AnalysisView = {
  kind: 'idle',
  label: 'No wallpaper selected',
  palette: [],
  warnings: [],
  scene: { kind: 'none', objects: [], occlusion: [] },
};

const initialRender: RenderView = {
  kind: 'idle',
  softwareFallback: false,
  gpuReady: false,
  deviceLost: false,
};

const initialPreview: PreviewView = { kind: 'none' };

const initialHost: HostView = {
  kind: 'idle',
  label: 'Desktop animation off',
  running: false,
  visible: false,
  frames: 0,
  monitors: [],
  events: [],
};

function percent(value: number | undefined): string {
  return value === undefined ? '—' : `${Math.round(value * 100)}%`;
}

export default function WallpaperPanel(): React.JSX.Element {
  const [wallpapers, setWallpapers] = useState<WallpaperView>(initialWallpapers);
  const [analysis, setAnalysis] = useState<AnalysisView>(initialAnalysis);
  const [render, setRender] = useState<RenderView>(initialRender);
  const [preview, setPreview] = useState<PreviewView>(initialPreview);
  const [host, setHost] = useState<HostView>(initialHost);
  const [settings, setSettings] = useState<RenderSettings>(defaultRenderSettings);
  const [controlError, setControlError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [corrections, setCorrections] = useState<SceneCorrection[]>([]);
  const [history, setHistory] = useState<SceneCorrection[][]>([]);
  const [historyIndex, setHistoryIndex] = useState(-1);

  const slowInFlight = useRef(false);
  const fastInFlight = useRef(false);
  const firstSettings = useRef(true);
  const settingsTimer = useRef<number | null>(null);
  const latestSettings = useRef(settings);

  // Slow loop: discovery, analysis and renderer telemetry.
  const pollSlow = useCallback(async (cancelled: () => boolean) => {
    if (slowInFlight.current) {
      return;
    }
    slowInFlight.current = true;
    try {
      const [wallpaperRaw, analysisRaw, renderRaw, hostRaw] = await Promise.all([
        fetchWallpapers(),
        fetchWallpaperAnalysis(),
        fetchRenderTelemetry(),
        fetchDesktopHostStatus(),
      ]);
      if (cancelled()) {
        return;
      }
      setWallpapers(describeWallpapers(wallpaperRaw));
      setAnalysis(describeAnalysis(analysisRaw));
      setRender(describeRender(renderRaw));
      setHost(describeHost(hostRaw));
    } catch (error) {
      if (!cancelled()) {
        setControlError(describeControlError(error));
      }
    } finally {
      slowInFlight.current = false;
    }
  }, []);

  // Fast loop: one preview frame at a time, coalesced by the engine.
  const pollPreview = useCallback(async (cancelled: () => boolean) => {
    if (fastInFlight.current) {
      return;
    }
    fastInFlight.current = true;
    try {
      const raw = await fetchPreviewFrame(82);
      if (!cancelled()) {
        setPreview(describePreview(raw));
      }
    } catch (error) {
      if (!cancelled()) {
        setPreview({ kind: 'none', detail: describeControlError(error) });
      }
    } finally {
      fastInFlight.current = false;
    }
  }, []);

  const interval =
    settings.motionEnabled && !settings.reducedMotion ? FAST_POLL_MS : STATIC_POLL_MS;

  useEffect(() => {
    let isCancelled = false;
    const cancelled = (): boolean => isCancelled;

    void pollSlow(cancelled);
    const slow = window.setInterval(() => {
      void pollSlow(cancelled);
    }, SLOW_POLL_MS);

    void pollPreview(cancelled);
    const fast = window.setInterval(() => {
      void pollPreview(cancelled);
    }, interval);

    return () => {
      isCancelled = true;
      window.clearInterval(slow);
      window.clearInterval(fast);
    };
  }, [pollSlow, pollPreview, interval]);

  // Send settled control changes, not every intermediate slider value.
  useEffect(() => {
    latestSettings.current = settings;
    if (firstSettings.current) {
      firstSettings.current = false;
      return;
    }
    if (settingsTimer.current !== null) {
      window.clearTimeout(settingsTimer.current);
    }
    settingsTimer.current = window.setTimeout(() => {
      settingsTimer.current = null;
      void saveRenderSettings(latestSettings.current)
        .then(() => setControlError(null))
        .catch((error: unknown) => setControlError(describeControlError(error)));
    }, SETTINGS_DEBOUNCE_MS);

    return () => {
      if (settingsTimer.current !== null) {
        window.clearTimeout(settingsTimer.current);
        settingsTimer.current = null;
      }
    };
  }, [settings]);

  const update = <K extends keyof RenderSettings>(key: K, value: RenderSettings[K]): void => {
    setSettings((current) => ({ ...current, [key]: value }));
  };

  const runControl = async (action: () => Promise<unknown>): Promise<void> => {
    setBusy(true);
    try {
      await action();
      setControlError(null);
      const [wallpaperRaw, analysisRaw, hostRaw] = await Promise.all([
        fetchWallpapers(),
        fetchWallpaperAnalysis(),
        fetchDesktopHostStatus(),
      ]);
      setWallpapers(describeWallpapers(wallpaperRaw));
      setAnalysis(describeAnalysis(analysisRaw));
      setHost(describeHost(hostRaw));
    } catch (error) {
      setControlError(describeControlError(error));
    } finally {
      setBusy(false);
    }
  };

  // --- Non-destructive scene corrections ------------------------------------------------
  //
  // The engine stores one record per source hash and re-analyses when it changes, so a
  // correction survives a restart and a reanalysis. The local history exists only for undo;
  // it is reset when the selected source changes, never when the engine confirms a save.
  const correctionSource = analysis.corrections?.sourceSha256 ?? analysis.sha256;
  const lastCorrectionSource = useRef<string | undefined>(undefined);

  useEffect(() => {
    if (analysis.sha256 === lastCorrectionSource.current) {
      return;
    }
    lastCorrectionSource.current = analysis.sha256;
    const initial = analysis.corrections?.objects ?? [];
    setCorrections(initial);
    setHistory([initial]);
    setHistoryIndex(0);
  }, [analysis.sha256, analysis.corrections]);

  const persistCorrections = useCallback(
    async (next: SceneCorrection[]): Promise<void> => {
      if (!correctionSource) {
        return;
      }
      try {
        const raw = await setSceneCorrections(correctionSource, next);
        setAnalysis(describeAnalysis(raw));
        setControlError(null);
      } catch (error) {
        setControlError(describeControlError(error));
      }
    },
    [correctionSource],
  );

  const recordCorrections = (next: SceneCorrection[]): void => {
    setCorrections(next);
    const trimmed = history.slice(0, historyIndex + 1);
    const nextHistory = [...trimmed, next];
    setHistory(nextHistory);
    setHistoryIndex(nextHistory.length - 1);
    void persistCorrections(next);
  };

  const applyCorrection = (id: number, patch: Partial<SceneCorrection> | null): void => {
    const next =
      patch === null
        ? corrections.filter((correction) => correction.id !== id)
        : mergeCorrection(corrections, id, patch);
    recordCorrections(next);
  };

  const undoCorrections = (): void => {
    if (historyIndex <= 0) {
      return;
    }
    const snapshot = history[historyIndex - 1];
    if (snapshot === undefined) {
      return;
    }
    setHistoryIndex(historyIndex - 1);
    setCorrections(snapshot);
    void persistCorrections(snapshot);
  };

  const redoCorrections = (): void => {
    if (historyIndex >= history.length - 1) {
      return;
    }
    const snapshot = history[historyIndex + 1];
    if (snapshot === undefined) {
      return;
    }
    setHistoryIndex(historyIndex + 1);
    setCorrections(snapshot);
    void persistCorrections(snapshot);
  };

  const correctionFor = (id: number): SceneCorrection | undefined =>
    corrections.find((correction) => correction.id === id);

  const selected = wallpapers.sources.find((source) => source.path === wallpapers.selectedPath);

  return (
    <section className="wallpaper" aria-label="Wallpaper preview and controls">
      <div className="wallpaper__head">
        <h2 className="wallpaper__title">Wallpaper</h2>
        <span className="wallpaper__state">{analysis.label}</span>
      </div>

      {render.softwareFallback ? (
        <p className="wallpaper__warning">
          Software rendering is in use. Motion will be slower than on a graphics card.
        </p>
      ) : null}

      <div className="preview">
        {preview.kind === 'frame' && preview.src ? (
          <img
            className="preview__image"
            src={preview.src}
            width={preview.width}
            height={preview.height}
            alt="The desktop wallpaper, rendered by the DiscoDesk engine"
          />
        ) : (
          <div className="preview__empty" role="status">
            <p>{preview.detail ?? 'Waiting for the engine to render a frame.'}</p>
          </div>
        )}
        <p className="preview__caption">
          {preview.kind === 'frame'
            ? `Engine renderer · frame ${preview.frameIndex ?? 0}${
                preview.reused ? ' (reused)' : ''
              } · ${preview.width ?? 0}×${preview.height ?? 0}`
            : 'No frame yet'}
        </p>
      </div>

      <dl className="details__list wallpaper__metrics">
        <div className="details__row">
          <dt>Source</dt>
          <dd className="mono">
            {selected ? selected.shortPath : wallpapers.selectedPath ? 'selected' : 'not selected'}
          </dd>
        </div>
        <div className="details__row">
          <dt>Image</dt>
          <dd>
            {analysis.dimensions ?? '—'}
            {analysis.format ? ` · ${analysis.format.toUpperCase()}` : ''}
          </dd>
        </div>
        <div className="details__row">
          <dt>Cache</dt>
          <dd>{cacheLabel(analysis.cache) ?? 'no result yet'}</dd>
        </div>
        <div className="details__row">
          <dt>Analysis</dt>
          <dd>
            {analysis.confidence === undefined ? '—' : `${analysis.confidence}% confidence`}
            {analysis.depthSource ? ` · depth: ${analysis.depthSource}` : ''}
          </dd>
        </div>
        <div className="details__row">
          <dt>Protection</dt>
          <dd>
            {percent(analysis.protectedFraction)} of pixels protected ·{' '}
            {percent(analysis.particleSafeFraction)} particle-safe
          </dd>
        </div>
        <div className="details__row">
          <dt>Adapter</dt>
          <dd>
            {render.adapterName ?? 'not created yet'}
            {render.backend ? ` · ${render.backend}` : ''}
            {render.deviceLost ? ' · device lost' : ''}
          </dd>
        </div>
        <div className="details__row">
          <dt>Frame time</dt>
          <dd>
            {render.p50Ms === undefined ? '—' : `${render.p50Ms.toFixed(2)} ms p50`}
            {render.p95Ms === undefined ? '' : ` · ${render.p95Ms.toFixed(2)} ms p95`}
            {render.uploadMs === undefined ? '' : ` · upload ${render.uploadMs.toFixed(1)} ms`}
          </dd>
        </div>
        <div className="details__row">
          <dt>Audio reaction</dt>
          <dd>
            {render.audioSilent === undefined
              ? 'unknown'
              : render.audioSilent
                ? 'silent'
                : render.audioStale
                  ? 'stale'
                  : 'driving the scene'}
          </dd>
        </div>
      </dl>

      {analysis.warnings.length > 0 ? (
        <ul className="analysis__warnings" aria-label="Analysis warnings">
          {analysis.warnings.map((warning) => (
            <li key={warning}>{warning}</li>
          ))}
        </ul>
      ) : null}

      {analysis.scene.objects.length > 0 ? (
        <section className="scene" aria-label="Scene objects">
          <div className="scene__head">
            <h3 className="scene__title">Scene objects</h3>
            <span className="scene__source">
              {analysis.scene.objects.length}
              {analysis.scene.kind === 'model' && analysis.scene.modelId
                ? ` · ${analysis.scene.modelId}`
                : ''}
            </span>
          </div>
          <div className="scene__actions">
            <button
              type="button"
              className="button button--quiet"
              onClick={undoCorrections}
              disabled={historyIndex <= 0}
            >
              Undo
            </button>
            <button
              type="button"
              className="button button--quiet"
              onClick={redoCorrections}
              disabled={historyIndex >= history.length - 1}
            >
              Redo
            </button>
            <span className="scene__note">
              Corrections are stored for this image and survive reanalysis.
            </span>
          </div>
          <ul className="scene__list">
            {analysis.scene.objects.map((object) => (
              <li className="scene__object" key={object.id}>
                <span className="scene__id mono">#{object.id}</span>
                <span className="scene__label">{object.label}</span>
                <span className={`scene__layer scene__layer--${object.layer}`}>
                  {layerLabel(object.layer)}
                </span>
                <span className="scene__meta">
                  {object.confidence}% · {(object.areaFraction * 100).toFixed(1)}% area · depth{' '}
                  {object.medianDepth} ({object.depthP10}–{object.depthP90}) ·{' '}
                  {object.depthCoverage}% valid
                </span>
                <span className="scene__motion">{motionLabel(object.motion)}</span>
                {object.extracted === false && object.motion === 'eligible' ? (
                  <span className="scene__extraction">
                    not extracted: {object.extractionReason || 'no cutout'}
                  </span>
                ) : null}
                <div className="scene__edit">
                  <label className="control control--toggle">
                    <input
                      type="checkbox"
                      checked={object.visible}
                      onChange={(event) =>
                        applyCorrection(object.id, { visible: event.target.checked })
                      }
                    />
                    <span>Visible</span>
                  </label>
                  <label className="control control--toggle">
                    <input
                      type="checkbox"
                      checked={object.protected}
                      onChange={(event) =>
                        applyCorrection(object.id, { protected: event.target.checked })
                      }
                    />
                    <span>Protect</span>
                  </label>
                  <label className="control">
                    <span className="control__label">Layer</span>
                    <select
                      className="control__select"
                      value={object.layer}
                      onChange={(event) =>
                        applyCorrection(object.id, {
                          layer: event.target.value as SceneLayer,
                        })
                      }
                    >
                      <option value="foreground">Foreground</option>
                      <option value="middle">Middle</option>
                      <option value="background">Background</option>
                      <option value="uncertain">Uncertain</option>
                    </select>
                  </label>
                  <label className="control control--toggle">
                    <input
                      type="checkbox"
                      checked={object.motion === 'eligible'}
                      disabled={object.protected}
                      onChange={(event) =>
                        applyCorrection(object.id, { motionEnabled: event.target.checked })
                      }
                    />
                    <span>Move</span>
                  </label>
                  <label className="slider">
                    <span className="slider__label">
                      Intensity
                      <span className="slider__value mono">
                        {(correctionFor(object.id)?.intensity ?? 1).toFixed(2)}
                      </span>
                    </span>
                    <input
                      type="range"
                      min={0}
                      max={1}
                      step={0.05}
                      value={correctionFor(object.id)?.intensity ?? 1}
                      disabled={object.motion !== 'eligible'}
                      onChange={(event) =>
                        applyCorrection(object.id, { intensity: Number(event.target.value) })
                      }
                    />
                  </label>
                  <button
                    type="button"
                    className="button button--quiet"
                    onClick={() => applyCorrection(object.id, null)}
                  >
                    Reset to AI
                  </button>
                </div>
              </li>
            ))}
          </ul>
          {analysis.scene.occlusion.length > 0 ? (
            <p className="scene__occlusion">
              {analysis.scene.occlusion.filter((edge) => edge.resolved).length} of{' '}
              {analysis.scene.occlusion.length} overlaps resolved by depth
            </p>
          ) : null}
          {analysis.composite ? (
            <p className="scene__occlusion">
              {analysis.composite.layers} cutout{analysis.composite.layers === 1 ? '' : 's'} ·{' '}
              {(analysis.composite.holeFraction * 100).toFixed(1)}% reconstructed · static error{' '}
              {analysis.composite.staticMeanError.toFixed(1)} (outside band{' '}
              {analysis.composite.staticOutsideMaxError})
            </p>
          ) : null}
        </section>
      ) : null}

      {analysis.palette.length > 0 ? (
        <ul className="palette" aria-label="Dominant colours">
          {analysis.palette.map((colour, index) => (
            <li key={`${colour}-${index}`} className="palette__swatch" style={{ background: colour }}>
              <span className="palette__value mono">{colour}</span>
            </li>
          ))}
        </ul>
      ) : null}

      {wallpapers.sources.length > 1 ? (
        <label className="control">
          <span className="control__label">Wallpaper source</span>
          <select
            className="control__select"
            value={wallpapers.selectedPath ?? ''}
            disabled={busy}
            onChange={(event) => {
              const path = event.target.value;
              void runControl(() => selectWallpaper(path, null));
            }}
          >
            {wallpapers.sources.map((source) => (
              <option key={source.path} value={source.path}>
                {source.shortPath} ({source.monitors.length} display
                {source.monitors.length === 1 ? '' : 's'})
              </option>
            ))}
          </select>
        </label>
      ) : null}

      <div className="controls">
        <label className="control">
          <span className="control__label">Motion profile</span>
          <select
            className="control__select"
            value={settings.profile}
            disabled={!settings.motionEnabled}
            onChange={(event) =>
              update('profile', event.target.value as RenderSettings['profile'])
            }
          >
            <option value="calm">Calm</option>
            <option value="balanced">Balanced</option>
            <option value="expressive">Expressive</option>
            <option value="custom">Custom</option>
          </select>
        </label>
        <label className="control control--toggle">
          <input
            type="checkbox"
            checked={settings.motionEnabled}
            onChange={(event) => update('motionEnabled', event.target.checked)}
          />
          <span>Motion</span>
        </label>
        <label className="control control--toggle">
          <input
            type="checkbox"
            checked={settings.reducedMotion}
            onChange={(event) => update('reducedMotion', event.target.checked)}
          />
          <span>Reduced motion</span>
        </label>
      </div>

      <div className="sliders">
        {(
          [
            ['intensity', 'Reaction', settings.intensity],
            ['parallax', 'Parallax', settings.parallax],
            ['breathing', 'Breathing', settings.breathing],
            ['particles', 'Particles', settings.particles],
          ] as const
        ).map(([key, label, value]) => (
          <label className="slider" key={key}>
            <span className="slider__label">
              {label}
              <span className="slider__value mono">{value.toFixed(2)}</span>
            </span>
            <input
              type="range"
              min={0}
              max={1}
              step={0.05}
              value={value}
              disabled={!settings.motionEnabled}
              onChange={(event) => update(key, Number(event.target.value))}
            />
          </label>
        ))}
      </div>

      <div className="controls">
        <label className="control">
          <span className="control__label">Frame rate</span>
          <select
            className="control__select"
            value={settings.frameRateLimit}
            onChange={(event) => update('frameRateLimit', Number(event.target.value))}
          >
            {FRAME_RATE_CHOICES.map((rate) => (
              <option key={rate} value={rate}>
                {rate} fps
              </option>
            ))}
          </select>
        </label>
        <label className="control">
          <span className="control__label">Preview quality</span>
          <select
            className="control__select"
            value={settings.quality}
            onChange={(event) =>
              update('quality', event.target.value as RenderSettings['quality'])
            }
          >
            <option value="low">Low</option>
            <option value="balanced">Balanced</option>
            <option value="high">High</option>
          </select>
        </label>
      </div>

      <div className="controls">
        <button
          type="button"
          className="button"
          disabled={busy || wallpapers.kind !== 'ready'}
          onClick={() => void runControl(() => analyzeWallpaper())}
        >
          Re-analyse
        </button>
        <button
          type="button"
          className="button button--quiet"
          disabled={busy}
          onClick={() => setSettings(defaultRenderSettings)}
        >
          Restore defaults
        </button>
      </div>

      <div className="host" data-kind={host.kind}>
        <div className="host__head">
          <h3 className="host__title">Desktop</h3>
          <span className="host__state">{host.label}</span>
        </div>
        {host.detail ? <p className="host__detail">{host.detail}</p> : null}
        {host.monitors.length > 0 ? (
          <ul className="host__monitors">
            {host.monitors.map((monitor) => (
              <li key={monitor.id} className="host__monitor">
                <span className="mono">{monitor.shortPath ?? '(no image)'}</span>
                <span className="host__monitor-meta">
                  {monitor.width}×{monitor.height} · {monitor.frames} frames
                  {monitor.alive ? '' : ' · window gone'}
                  {monitor.dedicatedLayer ? '' : ' · not on a wallpaper layer'}
                </span>
              </li>
            ))}
          </ul>
        ) : null}
        <div className="controls">
          <button
            type="button"
            className="button"
            disabled={busy || host.running}
            onClick={() => void runControl(() => startDesktopHost())}
          >
            Start desktop animation
          </button>
          <button
            type="button"
            className="button button--quiet"
            disabled={busy || !host.running}
            onClick={() => void runControl(() => stopDesktopHost())}
          >
            Stop
          </button>
        </div>
        {host.events.length > 0 ? (
          <details className="host__events">
            <summary>Host events</summary>
            <ul>
              {host.events.slice(-8).map((event, index) => (
                <li key={`${index}-${event}`} className="mono">
                  {event}
                </li>
              ))}
            </ul>
          </details>
        ) : null}
      </div>

      {analysis.detail && analysis.kind === 'failed' ? (
        <p className="wallpaper__error" role="alert">
          {analysis.detail}
        </p>
      ) : null}

      {controlError ? (
        <p className="wallpaper__error" role="alert">
          {controlError}
        </p>
      ) : null}

      {wallpapers.kind === 'empty' ? (
        <p className="wallpaper__hint">
          Set an image as your desktop background to see it here. The Studio never changes it.
        </p>
      ) : null}

      {!wallpapers.hosting ? (
        <p className="wallpaper__hint">
          This preview is the engine&apos;s renderer output. Replacing the Windows desktop itself is
          the next milestone; the wallpaper you see behind your windows is untouched.
        </p>
      ) : null}
    </section>
  );
}
