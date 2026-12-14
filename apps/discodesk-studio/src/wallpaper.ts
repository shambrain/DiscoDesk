/**
 * Translation from the engine's wallpaper payloads to view models.
 *
 * Free of React and of Tauri, like `connection.ts`, so it can be tested directly.
 * Nothing here invents a value: an unknown field is reported as unknown, and a
 * payload that does not match the contract produces an explicit "unexpected"
 * state rather than a plausible-looking default.
 */

export type MotionProfileView = 'calm' | 'balanced' | 'expressive' | 'custom';

export type RenderSettings = {
  motionEnabled: boolean;
  reducedMotion: boolean;
  intensity: number;
  parallax: number;
  breathing: number;
  particles: number;
  frameRateLimit: number;
  quality: 'low' | 'balanced' | 'high';
  profile: MotionProfileView;
};

/** The defaults the engine ships with, identical to `dd_renderer::RenderSettings`. */
export const defaultRenderSettings: RenderSettings = {
  motionEnabled: true,
  reducedMotion: false,
  intensity: 0.45,
  parallax: 0.35,
  breathing: 0.3,
  particles: 0.25,
  frameRateLimit: 60,
  quality: 'balanced',
  profile: 'balanced',
};

export const FRAME_RATE_CHOICES = [15, 24, 30, 60] as const;

export interface MonitorView {
  id: string;
  width: number;
  height: number;
  attached: boolean;
}

export interface WallpaperSourceView {
  path: string;
  /** Last two path segments, for display. */
  shortPath: string;
  /** Monitor ids that show this image. */
  monitors: string[];
}

export interface WallpaperView {
  kind: 'ready' | 'empty' | 'unavailable';
  label: string;
  detail?: string;
  sources: WallpaperSourceView[];
  monitors: MonitorView[];
  selectedPath?: string;
  hosting: boolean;
}

export type SceneLayer = 'foreground' | 'middle' | 'background' | 'uncertain';
export type SceneMotion =
  | 'eligible'
  | 'protected'
  | 'uncertainLayer'
  | 'lowConfidence'
  | 'sparseDepth'
  | 'tooLarge';

export interface SceneObjectView {
  id: number;
  labelIndex: number;
  label: string;
  confidence: number;
  bbox: [number, number, number, number];
  areaFraction: number;
  meanDepth: number;
  medianDepth: number;
  depthP10: number;
  depthP90: number;
  depthCoverage: number;
  protected: boolean;
  layer: SceneLayer;
  layerConfidence: number;
  motion: SceneMotion;
  visible: boolean;
  /** Whether a cutout layer was produced. Absent when the engine sent no composite. */
  extracted?: boolean;
  /** Why no cutout was produced, when the engine reported one. */
  extractionReason?: string;
}

export interface SceneOcclusionView {
  front: number;
  back: number;
  confidence: number;
  resolved: boolean;
  overlapFraction: number;
}

export interface CompositeObjectView {
  id: number;
  extracted: boolean;
  areaFraction: number;
  holeFraction: number;
  reason: string;
}

export interface CompositeView {
  holeFraction: number;
  staticMeanError: number;
  staticMaxError: number;
  staticOutsideMaxError: number;
  buildMs: number;
  layers: number;
  objects: CompositeObjectView[];
}

export interface SceneCorrectionsView {
  sourceSha256: string;
  objects: SceneCorrection[];
}

/** One object's non-destructive user overrides. */
export interface SceneCorrection {
  id: number;
  visible?: boolean;
  protected?: boolean;
  layer?: SceneLayer;
  motionEnabled?: boolean;
  intensity?: number;
}

export interface SceneView {
  kind: 'model' | 'user' | 'none';
  modelId?: string;
  objects: SceneObjectView[];
  occlusion: SceneOcclusionView[];
  /** A data-URL PNG of the cached label plane, when the engine sent one. */
  preview?: string;
}

export interface AnalysisView {
  kind: 'ready' | 'analyzing' | 'idle' | 'failed' | 'unavailable';
  label: string;
  detail?: string;
  cache?: 'hit' | 'miss' | 'invalid';
  confidence?: number;
  method?: string;
  depthSource?: string;
  depthConfidence?: number;
  dimensions?: string;
  format?: string;
  sha256?: string;
  palette: string[];
  protectedFraction?: number;
  particleSafeFraction?: number;
  loadMs?: number;
  /**
   * Analysis warnings from the engine, e.g. a depth model that fell back to the
   * deterministic heuristic. Shown verbatim: they are the reason a result may look
   * less capable than the chosen model implies.
   */
  warnings: string[];
  /** Object proposals: class-agnostic masks with depth and protection state. */
  scene: SceneView;
  /** Extraction and background reconstruction, when the engine produced it. */
  composite?: CompositeView;
  /** Stored user corrections for this source, when the engine has any. */
  corrections?: SceneCorrectionsView;
}

export interface RenderView {
  kind: 'ready' | 'idle' | 'failed' | 'unavailable';
  adapterName?: string;
  backend?: string;
  deviceType?: string;
  softwareFallback: boolean;
  gpuReady: boolean;
  deviceLost: boolean;
  frameMs?: number;
  p50Ms?: number;
  p95Ms?: number;
  uploadMs?: number;
  samples?: number;
  audioSilent?: boolean;
  audioStale?: boolean;
  detail?: string;
}

export interface PreviewView {
  kind: 'none' | 'frame' | 'error';
  src?: string;
  width?: number;
  height?: number;
  bytes?: number;
  frameIndex?: number;
  reused?: boolean;
  detail?: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function readString(source: Record<string, unknown>, key: string): string | null {
  const value = source[key];
  return typeof value === 'string' ? value : null;
}

function readNumber(source: Record<string, unknown>, key: string): number | null {
  const value = source[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function readBoolean(source: Record<string, unknown>, key: string): boolean | null {
  const value = source[key];
  return typeof value === 'boolean' ? value : null;
}

/** The last two segments of a path, for display without the private tree. */
export function shortenPath(path: string): string {
  const parts = path.split(/[\\/]/).filter((part) => part.length > 0);
  if (parts.length <= 2) {
    return path;
  }
  return parts.slice(-2).join('/');
}

const EMPTY_WALLPAPERS: WallpaperView = {
  kind: 'unavailable',
  label: 'Wallpaper source unavailable',
  sources: [],
  monitors: [],
  hosting: false,
};

export function describeWallpapers(raw: unknown): WallpaperView {
  if (!isRecord(raw)) {
    return { ...EMPTY_WALLPAPERS, detail: 'the engine returned no wallpaper object' };
  }

  const monitors: MonitorView[] = [];
  if (Array.isArray(raw.monitors)) {
    for (const entry of raw.monitors) {
      if (!isRecord(entry)) {
        continue;
      }
      const id = readString(entry, 'monitorId');
      if (id === null) {
        continue;
      }
      monitors.push({
        id,
        width: readNumber(entry, 'width') ?? 0,
        height: readNumber(entry, 'height') ?? 0,
        attached: readBoolean(entry, 'attached') ?? false,
      });
    }
  }

  const sources: WallpaperSourceView[] = [];
  if (Array.isArray(raw.sources)) {
    for (const entry of raw.sources) {
      if (!isRecord(entry)) {
        continue;
      }
      const path = readString(entry, 'path');
      if (path === null) {
        continue;
      }
      const owners = Array.isArray(entry.monitors)
        ? entry.monitors.filter((monitor): monitor is string => typeof monitor === 'string')
        : [];
      sources.push({ path, shortPath: shortenPath(path), monitors: owners });
    }
  }

  const hosting = isRecord(raw.hosting)
    ? readBoolean(raw.hosting, 'wallpaperHosting') === true
    : false;

  const attached = monitors.filter((monitor) => monitor.attached);
  const selectedRaw = isRecord(raw.selected) ? raw.selected : null;
  const selectedPath = selectedRaw === null ? undefined : readString(selectedRaw, 'path') ?? undefined;

  if (sources.length === 0) {
    return {
      kind: 'empty',
      label: 'No image on the desktop',
      detail:
        'Windows reports a solid colour or no wallpaper on the attached displays, so there is nothing to analyse.',
      sources,
      monitors,
      hosting,
    };
  }

  return {
    kind: 'ready',
    label:
      attached.length === 1
        ? 'Desktop wallpaper discovered'
        : `${attached.length} displays discovered`,
    detail:
      sources.length === 1
        ? 'One image is shown by every attached display.'
        : `${sources.length} distinct images; choose the one to drive the scene.`,
    sources,
    monitors,
    selectedPath,
    hosting,
  };
}

const CACHE_LABELS: Record<string, string> = {
  hit: 'reused from cache',
  miss: 'analysed now',
  invalid: 'cache entry replaced',
};

/** The human label for a cache status, or null when there is none. */
export function cacheLabel(cache: AnalysisView['cache']): string | null {
  return cache === undefined ? null : CACHE_LABELS[cache] ?? null;
}

export function describeAnalysis(raw: unknown): AnalysisView {
  if (!isRecord(raw)) {
    return {
      kind: 'unavailable',
      label: 'Analysis unavailable',
      palette: [],
      warnings: [],
      scene: { kind: 'none', objects: [], occlusion: [] },
      detail: 'the engine returned no analysis object',
    };
  }

  const state = readString(raw, 'state') ?? 'unknown';
  const error = readString(raw, 'error');
  const cacheRaw = readString(raw, 'cache');
  const cache =
    cacheRaw === 'hit' || cacheRaw === 'miss' || cacheRaw === 'invalid' ? cacheRaw : undefined;
  const analysis = isRecord(raw.analysis) ? raw.analysis : null;

  const base: AnalysisView = {
    kind:
      state === 'ready'
        ? 'ready'
        : state === 'analyzing'
          ? 'analyzing'
          : state === 'failed'
            ? 'failed'
            : state === 'idle'
              ? 'idle'
              : 'unavailable',
    label:
      state === 'ready'
        ? 'Wallpaper analysed'
        : state === 'analyzing'
          ? 'Analysing the wallpaper'
          : state === 'failed'
            ? 'Analysis failed'
            : state === 'idle'
              ? 'No wallpaper selected'
              : 'Unknown analysis state',
    palette: [],
    warnings: [],
    scene: { kind: 'none', objects: [], occlusion: [] },
    cache,
    loadMs: readNumber(raw, 'loadMs') ?? undefined,
    detail: error ?? undefined,
  };

  if (cache !== undefined) {
    base.detail = [CACHE_LABELS[cache], base.detail].filter(Boolean).join(' · ');
  }

  if (analysis === null) {
    return base;
  }

  const source = isRecord(analysis.source) ? analysis.source : null;
  const depth = isRecord(analysis.depth) ? analysis.depth : null;
  const width = source === null ? null : readNumber(source, 'width');
  const height = source === null ? null : readNumber(source, 'height');

  const scene = withPreview(readScene(analysis.scene), analysis.scenePreview);
  const composite = readComposite(analysis.composite);
  return {
    ...base,
    confidence: readNumber(analysis, 'confidence') ?? undefined,
    method: readString(analysis, 'method') ?? undefined,
    depthSource: depth === null ? undefined : readString(depth, 'source') ?? undefined,
    depthConfidence: depth === null ? undefined : readNumber(depth, 'confidence') ?? undefined,
    dimensions:
      width !== null && height !== null && width > 0 ? `${width} × ${height}` : undefined,
    format: source === null ? undefined : readString(source, 'format') ?? undefined,
    sha256: source === null ? undefined : readString(source, 'sha256') ?? undefined,
    palette: Array.isArray(analysis.palette)
      ? analysis.palette.filter((entry): entry is string => typeof entry === 'string')
      : [],
    protectedFraction: readNumber(analysis, 'protectedFraction') ?? undefined,
    particleSafeFraction: readNumber(analysis, 'particleSafeFraction') ?? undefined,
    warnings: Array.isArray(analysis.warnings)
      ? analysis.warnings.filter((entry): entry is string => typeof entry === 'string')
      : [],
    scene: mergeExtraction(scene, composite),
    composite,
    corrections: readCorrections(raw.corrections),
  };
}

/** Validates one scene object from the engine. */
function readSceneObject(raw: Record<string, unknown>): SceneObjectView | undefined {
  const id = readNumber(raw, 'id');
  const bbox = raw.bbox;
  if (
    id === null ||
    !Number.isInteger(id) ||
    id < 1 ||
    !Array.isArray(bbox) ||
    bbox.length !== 4
  ) {
    return undefined;
  }
  const [left, top, right, bottom] = bbox;
  if (
    typeof left !== 'number' ||
    typeof top !== 'number' ||
    typeof right !== 'number' ||
    typeof bottom !== 'number'
  ) {
    return undefined;
  }
  return {
    id,
    labelIndex: readNumber(raw, 'labelIndex') ?? id,
    label: typeof raw.label === 'string' ? raw.label : 'object',
    confidence: readNumber(raw, 'confidence') ?? 0,
    bbox: [left, top, right, bottom],
    areaFraction: readNumber(raw, 'areaFraction') ?? 0,
    meanDepth: readNumber(raw, 'meanDepth') ?? 0,
    medianDepth: readNumber(raw, 'medianDepth') ?? readNumber(raw, 'meanDepth') ?? 0,
    depthP10: readNumber(raw, 'depthP10') ?? 0,
    depthP90: readNumber(raw, 'depthP90') ?? 0,
    depthCoverage: readNumber(raw, 'depthCoverage') ?? 0,
    protected: raw.protected === true,
    layer: readLayer(raw.layer),
    layerConfidence: readNumber(raw, 'layerConfidence') ?? 0,
    motion: readMotion(raw.motion),
    visible: raw.visible !== false,
  };
}

function readLayer(raw: unknown): SceneLayer {
  return raw === 'foreground' || raw === 'middle' || raw === 'background' || raw === 'uncertain'
    ? raw
    : 'uncertain';
}

function readMotion(raw: unknown): SceneMotion {
  return raw === 'eligible' ||
    raw === 'protected' ||
    raw === 'uncertainLayer' ||
    raw === 'lowConfidence' ||
    raw === 'sparseDepth' ||
    raw === 'tooLarge'
    ? raw
    : 'uncertainLayer';
}

function readOcclusion(raw: unknown): SceneOcclusionView | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const front = readNumber(raw, 'front');
  const back = readNumber(raw, 'back');
  if (front === null || back === null || front === back) {
    return undefined;
  }
  return {
    front,
    back,
    confidence: readNumber(raw, 'confidence') ?? 0,
    resolved: raw.resolved === true,
    overlapFraction: readNumber(raw, 'overlapFraction') ?? 0,
  };
}

/** Validates the scene the engine produced. An unknown source is shown as `none`. */
export function readScene(raw: unknown): SceneView {
  if (!isRecord(raw)) {
    return { kind: 'none', objects: [], occlusion: [] };
  }
  const source = raw.source;
  const kind = source === 'model' || source === 'user' ? source : 'none';
  const objects = Array.isArray(raw.objects)
    ? raw.objects
        .filter(isRecord)
        .map(readSceneObject)
        .filter((object): object is SceneObjectView => object !== undefined)
        .slice(0, 255)
    : [];
  const occlusion = Array.isArray(raw.occlusion)
    ? raw.occlusion
        .map(readOcclusion)
        .filter((edge): edge is SceneOcclusionView => edge !== undefined)
        .slice(0, 512)
    : [];
  return {
    kind,
    modelId: typeof raw.modelId === 'string' && raw.modelId.length > 0 ? raw.modelId : undefined,
    objects,
    occlusion,
  };
}

const PNG_PREFIX = 'data:image/png;base64,';

/** Attaches the engine's label-plane preview only when it really is a PNG data URL. */
function withPreview(scene: SceneView, raw: unknown): SceneView {
  return typeof raw === 'string' && raw.startsWith(PNG_PREFIX) && raw.length > PNG_PREFIX.length + 32
    ? { ...scene, preview: raw }
    : scene;
}

/** Reads the extraction and reconstruction report the engine produced. */
export function readComposite(raw: unknown): CompositeView | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const objects = Array.isArray(raw.objects)
    ? raw.objects
        .filter(isRecord)
        .map((object): CompositeObjectView | undefined => {
          const id = readNumber(object, 'id');
          if (id === null || !Number.isInteger(id) || id < 1) {
            return undefined;
          }
          return {
            id,
            extracted: object.extracted === true,
            areaFraction: readNumber(object, 'areaFraction') ?? 0,
            holeFraction: readNumber(object, 'holeFraction') ?? 0,
            reason: typeof object.reason === 'string' ? object.reason : '',
          };
        })
        .filter((object): object is CompositeObjectView => object !== undefined)
        .slice(0, 255)
    : [];
  return {
    holeFraction: readNumber(raw, 'holeFraction') ?? 0,
    staticMeanError: readNumber(raw, 'staticMeanError') ?? 0,
    staticMaxError: readNumber(raw, 'staticMaxError') ?? 0,
    staticOutsideMaxError: readNumber(raw, 'staticOutsideMaxError') ?? 0,
    buildMs: (readNumber(raw, 'buildMicros') ?? 0) / 1000,
    layers: readNumber(raw, 'layers') ?? 0,
    objects,
  };
}

/** Reads the stored corrections the engine reported. */
export function readCorrections(raw: unknown): SceneCorrectionsView | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const sourceSha256 = typeof raw.sourceSha256 === 'string' ? raw.sourceSha256 : '';
  if (!/^[0-9a-f]{64}$/i.test(sourceSha256)) {
    return undefined;
  }
  const objects = Array.isArray(raw.objects)
    ? raw.objects
        .filter(isRecord)
        .map(readCorrection)
        .filter((object): object is SceneCorrection => object !== undefined)
        .slice(0, 255)
    : [];
  return { sourceSha256, objects };
}

function readCorrection(raw: Record<string, unknown>): SceneCorrection | undefined {
  const id = readNumber(raw, 'id');
  if (id === null || !Number.isInteger(id) || id < 1) {
    return undefined;
  }
  const visible = raw.visible === true ? true : raw.visible === false ? false : undefined;
  const protectedFlag =
    raw.protected === true ? true : raw.protected === false ? false : undefined;
  const motionEnabled =
    raw.motionEnabled === true ? true : raw.motionEnabled === false ? false : undefined;
  const layer =
    raw.layer === 'foreground' ||
    raw.layer === 'middle' ||
    raw.layer === 'background' ||
    raw.layer === 'uncertain'
      ? raw.layer
      : undefined;
  const intensity = readNumber(raw, 'intensity');
  return {
    id,
    visible,
    protected: protectedFlag,
    layer,
    motionEnabled,
    intensity: intensity === null ? undefined : Math.min(1, Math.max(0, intensity)),
  };
}

/** Attaches per-object extraction state to the scene list. */
function mergeExtraction(scene: SceneView, composite: CompositeView | undefined): SceneView {
  if (composite === undefined || composite.objects.length === 0) {
    return scene;
  }
  const byId = new Map(composite.objects.map((object) => [object.id, object]));
  return {
    ...scene,
    objects: scene.objects.map((object) => {
      const quality = byId.get(object.id);
      return quality === undefined
        ? object
        : { ...object, extracted: quality.extracted, extractionReason: quality.reason };
    }),
  };
}

export function describeRender(raw: unknown): RenderView {
  if (!isRecord(raw)) {
    return {
      kind: 'unavailable',
      softwareFallback: false,
      gpuReady: false,
      deviceLost: false,
      detail: 'the engine returned no render telemetry',
    };
  }

  const adapter = isRecord(raw.adapter) ? raw.adapter : null;
  const timing = isRecord(raw.frameTiming) ? raw.frameTiming : null;
  const frame = isRecord(raw.frame) ? raw.frame : null;
  const audio = isRecord(raw.audio) ? raw.audio : null;
  const upload = isRecord(raw.upload) ? raw.upload : null;
  const state = readString(raw, 'state') ?? 'unknown';

  const micros = (value: number | null): number | undefined =>
    value === null ? undefined : Math.round(value / 10) / 100;

  return {
    kind:
      state === 'ready'
        ? 'ready'
        : state === 'failed'
          ? 'failed'
          : state === 'idle'
            ? 'idle'
            : 'unavailable',
    adapterName: adapter === null ? undefined : readString(adapter, 'name') ?? undefined,
    backend: adapter === null ? undefined : readString(adapter, 'backend') ?? undefined,
    deviceType: adapter === null ? undefined : readString(adapter, 'deviceType') ?? undefined,
    softwareFallback:
      adapter === null ? false : readBoolean(adapter, 'softwareFallback') === true,
    gpuReady: readBoolean(raw, 'gpuReady') === true,
    deviceLost: readBoolean(raw, 'deviceLost') === true,
    frameMs: micros(timing === null ? null : readNumber(timing, 'p50Micros')),
    p50Ms: micros(timing === null ? null : readNumber(timing, 'p50Micros')),
    p95Ms: micros(timing === null ? null : readNumber(timing, 'p95Micros')),
    uploadMs: micros(upload === null ? null : readNumber(upload, 'uploadMicros')),
    samples: timing === null ? undefined : readNumber(timing, 'samples') ?? undefined,
    audioSilent: audio === null ? undefined : readBoolean(audio, 'silent') ?? undefined,
    audioStale: audio === null ? undefined : readBoolean(audio, 'stale') ?? undefined,
    detail:
      readString(raw, 'error') ??
      (frame === null ? 'no preview frame has been requested yet' : undefined),
  };
}

/** Accepts only a JPEG data URL produced by the engine's renderer. */
export function describePreview(raw: unknown): PreviewView {
  if (!isRecord(raw)) {
    return { kind: 'error', detail: 'the engine returned no frame object' };
  }

  const image = readString(raw, 'image');
  if (image === null || !image.startsWith('data:image/jpeg;base64,')) {
    return {
      kind: 'error',
      detail: 'the engine returned something that is not a rendered JPEG frame',
    };
  }

  return {
    kind: 'frame',
    src: image,
    width: readNumber(raw, 'width') ?? undefined,
    height: readNumber(raw, 'height') ?? undefined,
    bytes: readNumber(raw, 'jpegBytes') ?? undefined,
    frameIndex: readNumber(raw, 'frameIndex') ?? undefined,
    reused: readBoolean(raw, 'reused') ?? false,
  };
}

/** A short explanation of why a control's request failed. */
export function describeControlError(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return typeof error === 'string' ? error : 'the engine did not accept the change';
}

export interface HostMonitorView {
  id: string;
  path?: string;
  shortPath?: string;
  width: number;
  height: number;
  frames: number;
  alive: boolean;
  dedicatedLayer: boolean;
}

export interface HostView {
  kind: 'idle' | 'starting' | 'hosting' | 'degraded' | 'error' | 'unavailable';
  label: string;
  detail?: string;
  running: boolean;
  /** True only when the shell is compositing a dedicated wallpaper layer. */
  visible: boolean;
  adapterName?: string;
  frames: number;
  monitors: HostMonitorView[];
  events: string[];
}

const HOST_IDLE: HostView = {
  kind: 'idle',
  label: 'Desktop animation off',
  running: false,
  visible: false,
  frames: 0,
  monitors: [],
  events: [],
};

export function describeHost(raw: unknown): HostView {
  if (!isRecord(raw)) {
    return { ...HOST_IDLE, kind: 'unavailable', label: 'Desktop host unavailable', detail: 'the engine returned no host status' };
  }
  const running = readBoolean(raw, 'running') === true;
  const visible = readBoolean(raw, 'visible') === true;
  const adapter = isRecord(raw.adapter) ? readString(raw.adapter, 'name') ?? undefined : undefined;
  const error = readString(raw, 'error') ?? undefined;
  const monitors: HostMonitorView[] = [];
  if (Array.isArray(raw.monitors)) {
    for (const entry of raw.monitors) {
      if (!isRecord(entry)) {
        continue;
      }
      const id = readString(entry, 'monitorId');
      if (id === null) {
        continue;
      }
      const path = readString(entry, 'path') ?? undefined;
      monitors.push({
        id,
        path,
        shortPath: path === undefined ? undefined : shortenPath(path),
        width: readNumber(entry, 'width') ?? 0,
        height: readNumber(entry, 'height') ?? 0,
        frames: readNumber(entry, 'frames') ?? 0,
        alive: readBoolean(entry, 'alive') === true,
        dedicatedLayer: readBoolean(entry, 'dedicatedLayer') === true,
      });
    }
  }
  const events = Array.isArray(raw.events)
    ? raw.events.filter((event): event is string => typeof event === 'string')
    : [];

  if (!running) {
    return {
      ...HOST_IDLE,
      kind: 'idle',
      label: error === undefined ? 'Desktop animation off' : 'Desktop host stopped',
      detail: error,
      monitors,
      events,
      adapterName: adapter,
    };
  }
  if (error !== undefined) {
    return { kind: 'error', label: 'Desktop host error', detail: error, running, visible, adapterName: adapter, frames: 0, monitors, events };
  }
  if (monitors.length === 0) {
    return { kind: 'starting', label: 'Desktop host starting', running, visible, adapterName: adapter, frames: 0, monitors, events };
  }
  if (!visible) {
    return {
      kind: 'degraded',
      label: 'Host window created, shell is not compositing it',
      detail:
        'This desktop does not expose the wallpaper layer the host attaches to, so the animated image stays inside the Studio preview.',
      running,
      visible,
      adapterName: adapter,
      frames: readNumber(raw, 'frames') ?? 0,
      monitors,
      events,
    };
  }
  return {
    kind: 'hosting',
    label: `Animating ${monitors.length} display${monitors.length === 1 ? '' : 's'}`,
    running,
    visible,
    adapterName: adapter,
    frames: readNumber(raw, 'frames') ?? 0,
    monitors,
    events,
  };
}