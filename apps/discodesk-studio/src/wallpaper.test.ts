/**
 * Tests for the wallpaper/analysis/render/preview translation.
 *
 * The payloads here are the shapes the engine actually sends (see
 * `docs/IPC_PROTOCOL.md` §6.2 and the Gate 2 payloads), trimmed to what each case
 * needs. Nothing is asserted about the React tree: that is `App.test.tsx`.
 */
import { describe, expect, it } from 'vitest';
import {
  defaultRenderSettings,
  describeHost,
  describeAnalysis,
  describeControlError,
  describePreview,
  describeRender,
  describeWallpapers,
  shortenPath,
  type RenderSettings,
} from './wallpaper';

describe('shortenPath', () => {
  it('keeps the last two segments', () => {
    expect(shortenPath('C:\\Users\\Someone\\Pictures\\Art\\a.jpg')).toBe('Art/a.jpg');
    expect(shortenPath('/home/someone/pics/a.png')).toBe('pics/a.png');
  });

  it('leaves a short path alone', () => {
    expect(shortenPath('a.jpg')).toBe('a.jpg');
  });
});

describe('describeWallpapers', () => {
  it('reports distinct sources with their monitors', () => {
    const view = describeWallpapers({
      backend: 'windows-idesktopwallpaper',
      slideshow: 'disabled',
      monitors: [
        { monitorId: 'DISPLAY1', width: 3840, height: 2160, attached: true },
        { monitorId: 'DISPLAY2', width: 0, height: 0, attached: false },
      ],
      sources: [
        { path: 'C:\\pics\\a.jpg', monitors: ['DISPLAY1'] },
        { path: 'C:\\pics\\b.jpg', monitors: ['DISPLAY2'] },
      ],
      hosting: { wallpaperHosting: false },
      selected: null,
    });
    expect(view.kind).toBe('ready');
    expect(view.sources).toHaveLength(2);
    expect(view.sources[0]?.shortPath).toBe('pics/a.jpg');
    expect(view.monitors.filter((monitor) => monitor.attached)).toHaveLength(1);
    // Gate 2 must not claim desktop hosting.
    expect(view.hosting).toBe(false);
  });

  it('reports a solid-colour desktop as empty rather than pretending', () => {
    const view = describeWallpapers({
      monitors: [{ monitorId: 'DISPLAY1', width: 1920, height: 1080, attached: true }],
      sources: [],
      hosting: { wallpaperHosting: false },
    });
    expect(view.kind).toBe('empty');
    expect(view.sources).toHaveLength(0);
  });

  it('reports an unusable payload without inventing sources', () => {
    const view = describeWallpapers('not an object');
    expect(view.kind).toBe('unavailable');
    expect(view.sources).toHaveLength(0);
    expect(view.detail).toBeTruthy();
  });
});

describe('describeAnalysis', () => {
  it('reports a cache hit and the heuristic depth honestly', () => {
    const view = describeAnalysis({
      state: 'ready',
      cache: 'hit',
      loadMs: 240,
      error: null,
      analysis: {
        source: { sha256: 'abc', width: 4124, height: 2626, format: 'jpg' },
        method: 'heuristic',
        depth: { source: 'heuristic', confidence: 45 },
        confidence: 61,
        palette: ['#282828', '#d83888'],
        protectedFraction: 0.2,
        particleSafeFraction: 0.44,
      },
    });
    expect(view.kind).toBe('ready');
    expect(view.cache).toBe('hit');
    expect(view.confidence).toBe(61);
    expect(view.method).toBe('heuristic');
    expect(view.depthSource).toBe('heuristic');
    expect(view.dimensions).toBe('4124 × 2626');
    expect(view.palette).toEqual(['#282828', '#d83888']);
    expect(view.detail).toContain('reused from cache');
  });

  it('surfaces a failure message instead of a blank panel', () => {
    const view = describeAnalysis({ state: 'failed', error: 'the image is empty' });
    expect(view.kind).toBe('failed');
    expect(view.detail).toBe('the image is empty');
  });

  it('reads scene objects and rejects a malformed one', () => {
    const view = describeAnalysis({
      state: 'ready',
      analysis: {
        scene: {
          source: 'model',
          modelId: 'slimsam-77-uniform',
          objects: [
            {
              id: 1,
              labelIndex: 1,
              label: 'object',
              confidence: 88,
              bbox: [2, 1, 6, 3],
              areaFraction: 0.25,
              meanDepth: 200,
              medianDepth: 205,
              depthP10: 190,
              depthP90: 210,
              depthCoverage: 96,
              protected: false,
              layer: 'foreground',
              layerConfidence: 81,
              motion: 'eligible',
              visible: true,
            },
            { id: 0, bbox: 'nope' },
          ],
          occlusion: [
            { front: 2, back: 1, confidence: 74, resolved: true, overlapFraction: 0.18 },
            { front: 3, back: 3 },
          ],
        },
      },
    });
    expect(view.scene.kind).toBe('model');
    expect(view.scene.modelId).toBe('slimsam-77-uniform');
    expect(view.scene.objects).toHaveLength(1);
    const object = view.scene.objects[0];
    expect(object?.bbox).toEqual([2, 1, 6, 3]);
    expect(object?.meanDepth).toBe(200);
    expect(object?.medianDepth).toBe(205);
    expect(object?.layer).toBe('foreground');
    expect(object?.motion).toBe('eligible');
    expect(view.scene.occlusion).toHaveLength(1);
    expect(view.scene.occlusion[0]?.front).toBe(2);
  });

  it('falls back to an uncertain layer and static motion for unknown values', () => {
    const view = describeAnalysis({
      state: 'ready',
      analysis: {
        scene: {
          source: 'model',
          objects: [
            {
              id: 1,
              bbox: [0, 0, 2, 2],
              layer: 'something-new',
              motion: 'teleporting',
            },
          ],
        },
      },
    });
    expect(view.scene.objects[0]?.layer).toBe('uncertain');
    expect(view.scene.objects[0]?.motion).toBe('uncertainLayer');
    expect(view.scene.objects[0]?.visible).toBe(true);
    expect(view.scene.occlusion).toEqual([]);
  });

  it('reads the composite report and attaches extraction state to objects', () => {
    const view = describeAnalysis({
      state: 'ready',
      analysis: {
        scene: {
          source: 'model',
          objects: [
            {
              id: 1,
              bbox: [0, 0, 4, 4],
              motion: 'eligible',
              layer: 'foreground',
            },
          ],
        },
        composite: {
          holeFraction: 0.12,
          staticMeanError: 1.5,
          staticMaxError: 240,
          staticOutsideMaxError: 0,
          buildMicros: 250000,
          layers: 1,
          objects: [
            {
              id: 1,
              extracted: false,
              areaFraction: 0.12,
              holeFraction: 0,
              reason: 'the hole is too large to reconstruct safely',
            },
            { id: 0 },
          ],
        },
      },
    });
    expect(view.composite?.layers).toBe(1);
    expect(view.composite?.buildMs).toBe(250);
    expect(view.composite?.objects).toHaveLength(1);
    expect(view.scene.objects[0]?.extracted).toBe(false);
    expect(view.scene.objects[0]?.extractionReason).toContain('too large');
  });

  it('ignores a composite report that is not an object', () => {
    const view = describeAnalysis({ state: 'ready', analysis: { scene: {}, composite: 'nope' } });
    expect(view.composite).toBeUndefined();
  });
  it('reads stored corrections and rejects a malformed record', () => {
    const sha = 'ab'.repeat(32);
    const view = describeAnalysis({
      state: 'ready',
      analysis: { scene: {} },
      corrections: {
        version: 1,
        sourceSha256: sha,
        objects: [
          {
            id: 2,
            visible: true,
            protected: true,
            layer: 'foreground',
            motionEnabled: false,
            intensity: 0.4,
          },
          { id: 0 },
        ],
      },
    });
    expect(view.corrections?.sourceSha256).toBe(sha);
    expect(view.corrections?.objects).toHaveLength(1);
    expect(view.corrections?.objects[0]?.protected).toBe(true);
    expect(view.corrections?.objects[0]?.motionEnabled).toBe(false);
    expect(view.corrections?.objects[0]?.intensity).toBe(0.4);

    const bad = describeAnalysis({
      state: 'ready',
      analysis: { scene: {} },
      corrections: { version: 1, sourceSha256: 'nope', objects: [] },
    });
    expect(bad.corrections).toBeUndefined();
  });

  it('accepts only a real PNG preview and ignores anything else', () => {
    const png = 'data:image/png;base64,' + 'A'.repeat(64);
    const good = describeAnalysis({ state: 'ready', analysis: { scene: {}, scenePreview: png } });
    expect(good.scene.preview).toBe(png);
    const bad = describeAnalysis({
      state: 'ready',
      analysis: { scene: {}, scenePreview: 'https://example.com/x.png' },
    });
    expect(bad.scene.preview).toBeUndefined();
  });

  it('carries analysis warnings so a model fallback is visible', () => {
    const view = describeAnalysis({
      state: 'ready',
      cache: 'miss',
      analysis: {
        confidence: 41,
        warnings: [
          'the depth model depth-anything-v2-small did not produce a plane; the deterministic heuristic was used',
        ],
      },
    });
    expect(view.warnings).toHaveLength(1);
    expect(view.warnings[0]).toContain('did not produce a plane');
  });

  it('tolerates a missing analysis body', () => {
    const view = describeAnalysis({ state: 'analyzing', analysis: null });
    expect(view.kind).toBe('analyzing');
    expect(view.palette).toEqual([]);
  });

  it('reports an unknown state as unavailable', () => {
    const view = describeAnalysis({ state: 'something-new' });
    expect(view.kind).toBe('unavailable');
  });
});

describe('describeRender', () => {
  it('reports the actual adapter and timings, in milliseconds', () => {
    const view = describeRender({
      state: 'ready',
      gpuReady: true,
      deviceLost: false,
      error: null,
      adapter: {
        name: 'AMD Radeon RX 6700 XT',
        backend: 'Dx12',
        deviceType: 'DiscreteGpu',
        softwareFallback: false,
      },
      upload: { uploadMicros: 2400 },
      frameTiming: { samples: 40, p50Micros: 1340, p95Micros: 11313 },
      audio: { silent: false, stale: false },
    });
    expect(view.adapterName).toBe('AMD Radeon RX 6700 XT');
    expect(view.backend).toBe('Dx12');
    expect(view.softwareFallback).toBe(false);
    expect(view.p50Ms).toBeCloseTo(1.34, 2);
    expect(view.p95Ms).toBeCloseTo(11.31, 2);
    expect(view.uploadMs).toBeCloseTo(2.4, 2);
    expect(view.audioSilent).toBe(false);
  });

  it('marks a software adapter so the UI can say so', () => {
    const view = describeRender({
      state: 'ready',
      gpuReady: true,
      adapter: { name: 'Microsoft Basic Render', softwareFallback: true },
    });
    expect(view.softwareFallback).toBe(true);
  });

  it('reports no adapter yet without failing', () => {
    const view = describeRender({ state: 'ready', gpuReady: false, adapter: null });
    expect(view.kind).toBe('ready');
    expect(view.gpuReady).toBe(false);
    expect(view.adapterName).toBeUndefined();
  });
});

describe('describePreview', () => {
  const frame = {
    image: 'data:image/jpeg;base64,/9j/4AAQSkZJRg==',
    width: 1280,
    height: 814,
    jpegBytes: 409386,
    frameIndex: 7,
    reused: false,
  };

  it('accepts a JPEG data URL from the engine', () => {
    const view = describePreview(frame);
    expect(view.kind).toBe('frame');
    expect(view.src?.startsWith('data:image/jpeg;base64,')).toBe(true);
    expect(view.frameIndex).toBe(7);
  });

  it('rejects anything that is not the engine renderer frame', () => {
    for (const image of ['', 'https://example.com/a.jpg', 'data:image/png;base64,AAAA']) {
      const view = describePreview({ image });
      expect(view.kind).toBe('error');
      expect(view.detail).toBeTruthy();
    }
  });

  it('reports a missing payload as an error, not a blank image', () => {
    expect(describePreview(null).kind).toBe('error');
  });
});

describe('describeHost', () => {
  const hosting = {
    running: true,
    visible: true,
    frames: 120,
    adapter: { name: 'AMD Radeon RX 6700 XT' },
    error: null,
    monitors: [
      { monitorId: 'M1', path: 'C:\\pics\\a.jpg', width: 3840, height: 2160, frames: 120, alive: true, dedicatedLayer: true },
    ],
    events: ['adapter: AMD Radeon RX 6700 XT', 'host windows created'],
  };

  it('reports hosting only when the shell composites a dedicated layer', () => {
    const view = describeHost(hosting);
    expect(view.kind).toBe('hosting');
    expect(view.visible).toBe(true);
    expect(view.monitors[0]?.shortPath).toBe('pics/a.jpg');
    expect(view.monitors[0]?.frames).toBe(120);
  });

  it('does not claim hosting when the window exists but is not composited', () => {
    const view = describeHost({
      ...hosting,
      visible: false,
      monitors: [{ ...hosting.monitors[0], dedicatedLayer: false }],
    });
    expect(view.kind).toBe('degraded');
    expect(view.label).toMatch(/not compositing/i);
    expect(view.detail).toBeTruthy();
  });

  it('reports stopped and starting states honestly', () => {
    expect(describeHost({ running: false, visible: false, monitors: [] }).kind).toBe('idle');
    expect(describeHost({ running: true, visible: false, monitors: [] }).kind).toBe('starting');
    expect(describeHost(null).kind).toBe('unavailable');
  });

  it('surfaces an engine error', () => {
    const view = describeHost({ running: true, error: 'no monitor rectangle', monitors: [] });
    expect(view.kind).toBe('error');
    expect(view.detail).toBe('no monitor rectangle');
  });
});

describe('defaultRenderSettings', () => {
  it('matches the engine defaults and stays inside the protocol ranges', () => {
    const settings: RenderSettings = defaultRenderSettings;
    for (const value of [
      settings.intensity,
      settings.parallax,
      settings.breathing,
      settings.particles,
    ]) {
      expect(value).toBeGreaterThanOrEqual(0);
      expect(value).toBeLessThanOrEqual(1);
    }
    expect([15, 24, 30, 60]).toContain(settings.frameRateLimit);
    expect(['low', 'balanced', 'high']).toContain(settings.quality);
  });
});

describe('describeControlError', () => {
  it('turns an Error and a string into a message', () => {
    expect(describeControlError(new Error('nope'))).toBe('nope');
    expect(describeControlError('also nope')).toBe('also nope');
    expect(describeControlError({ weird: true })).toBeTruthy();
  });
});
