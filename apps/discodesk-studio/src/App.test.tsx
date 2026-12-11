import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';

vi.mock('./api', () => ({
  fetchEngineStatus: vi.fn(),
  fetchAudioTelemetry: vi.fn(),
  fetchEndpoint: vi.fn(),
  disconnectFromEngine: vi.fn(),
  fetchWallpapers: vi.fn(),
  fetchWallpaperAnalysis: vi.fn(),
  fetchRenderTelemetry: vi.fn(),
  fetchPreviewFrame: vi.fn(),
  fetchVisualizerFrame: vi.fn(),
  selectWallpaper: vi.fn(),
  analyzeWallpaper: vi.fn(),
  saveRenderSettings: vi.fn(),
  startDesktopHost: vi.fn(),
  stopDesktopHost: vi.fn(),
  fetchDesktopHostStatus: vi.fn(),
  fetchDockStatus: vi.fn(),
  startDock: vi.fn(),
  stopDock: vi.fn(),
  saveDockSettings: vi.fn(),
}));

import App from './App';
import {
  analyzeWallpaper,
  disconnectFromEngine,
  fetchAudioTelemetry,
  fetchEndpoint,
  fetchEngineStatus,
  fetchPreviewFrame,
  fetchRenderTelemetry,
  fetchVisualizerFrame,
  fetchWallpaperAnalysis,
  fetchWallpapers,
  saveRenderSettings,
  selectWallpaper,
  startDesktopHost,
  stopDesktopHost,
  fetchDesktopHostStatus,
  fetchDockStatus,
  startDock,
  stopDock,
  saveDockSettings,
} from './api';

const mockedStatus = vi.mocked(fetchEngineStatus);
const mockedAudio = vi.mocked(fetchAudioTelemetry);
const mockedEndpoint = vi.mocked(fetchEndpoint);
const mockedDisconnect = vi.mocked(disconnectFromEngine);
const mockedWallpapers = vi.mocked(fetchWallpapers);
const mockedAnalysis = vi.mocked(fetchWallpaperAnalysis);
const mockedRender = vi.mocked(fetchRenderTelemetry);
const mockedPreview = vi.mocked(fetchPreviewFrame);
const mockedVisualizer = vi.mocked(fetchVisualizerFrame);
const mockedSelect = vi.mocked(selectWallpaper);
const mockedAnalyze = vi.mocked(analyzeWallpaper);
const mockedSaveSettings = vi.mocked(saveRenderSettings);
const mockedHostStatus = vi.mocked(fetchDesktopHostStatus);
const mockedHostStart = vi.mocked(startDesktopHost);
const mockedHostStop = vi.mocked(stopDesktopHost);
const mockedDockStatus = vi.mocked(fetchDockStatus);
const mockedDockStart = vi.mocked(startDock);
const mockedDockStop = vi.mocked(stopDock);
const mockedDockSave = vi.mocked(saveDockSettings);

const audioPayload = {
  engineState: 'AudioActive',
  audio: {
    state: 'streaming',
    backend: 'wasapi-loopback',
    deviceName: 'OUT 1-2 (test device)',
    sampleRate: 44100,
    channels: 2,
    encoding: 'f32',
    bands: undefined,
    stats: { packets: 42, droppedSamples: 0, restarts: 0, lastError: null },
    dspLastMicros: 30,
    dspMaxMicros: 60,
    dspFrames: 100,
    hopRateHz: 43.07,
    frame: {
      loudnessDbfs: -14.5,
      levelRms: 0.19,
      levelPeak: 0.49,
      spectralFlux: 0.2,
      onset: true,
      bands: [0.1, 0.8, 0.6, 0.7, 0.2, 0.5],
      bandEnvelopes: [0.1, 0.75, 0.55, 0.65, 0.18, 0.45],
    },
  },
};

const connectedPayload = {
  kind: 'connected',
  status: {
    state: 'IdleReady',
    engineVersion: '0.1.0',
    protocolVersion: 1,
    uptimeMs: 65000,
    surfaceCount: 0,
    isRunning: true,
    paused: false,
  },
};

const wallpaperPayload = {
  backend: 'windows-idesktopwallpaper',
  slideshow: 'disabled',
  monitors: [{ monitorId: 'DISPLAY1', width: 3840, height: 2160, attached: true }],
  sources: [{ path: 'C:\\\\pics\\\\a.jpg', monitors: ['DISPLAY1'] }],
  selected: { path: 'C:\\\\pics\\\\a.jpg', monitorId: 'DISPLAY1' },
  hosting: { wallpaperHosting: false },
};

const analysisPayload = {
  state: 'ready',
  cache: 'hit',
  error: null,
  loadMs: 240,
  analysis: {
    source: { sha256: 'abc', width: 4124, height: 2626, format: 'jpg' },
    method: 'heuristic',
    depth: { source: 'heuristic', confidence: 45 },
    confidence: 61,
    palette: ['#282828', '#d83888'],
    protectedFraction: 0.2,
    particleSafeFraction: 0.44,
  },
};

const renderPayload = {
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
  frameTiming: { samples: 12, p50Micros: 1340, p95Micros: 11313 },
  audio: { silent: false, stale: false },
};

const hostPayload = {
  running: true,
  visible: true,
  frames: 42,
  error: null,
  adapter: { name: 'AMD Radeon RX 6700 XT' },
  monitors: [
    {
      monitorId: 'DISPLAY1',
      path: 'C:\\pics\\a.jpg',
      width: 3840,
      height: 2160,
      frames: 42,
      alive: true,
      dedicatedLayer: true,
    },
  ],
  events: ['host windows created'],
};

const previewPayload = {
  image: 'data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQ==',
  width: 1280,
  height: 814,
  jpegBytes: 4096,
  frameIndex: 3,
  reused: false,
};

const dockSettings = {
  enabledOnStart: false,
  edge: 'bottom',
  monitorId: null,
  width: 560,
  height: 92,
  scale: 1,
  offsetX: 0,
  offsetY: 0,
  margin: 14,
  cornerRadius: 24,
  opacity: 0.94,
  accent: [0.03, 0.85, 0.91],
  showVisualizer: true,
  autoHide: false,
  visualizer: { style: 'classic-bars' },
};

const dockPayload = {
  running: true,
  x: 1440,
  top: 1283,
  width: 560,
  height: 92,
  frames: 219,
  occluded: 0,
  uptimeMs: 5200,
  frameMicros: 15496,
  adapter: { name: 'Dock test adapter' },
  error: null,
  events: ['dock starting', 'dock window created'],
  settings: dockSettings,
};

beforeEach(() => {
  mockedStatus.mockReset();
  mockedAudio.mockReset();
  mockedEndpoint.mockReset();
  mockedDisconnect.mockReset();
  mockedWallpapers.mockReset();
  mockedAnalysis.mockReset();
  mockedRender.mockReset();
  mockedPreview.mockReset();
  mockedVisualizer.mockReset();
  mockedSelect.mockReset();
  mockedAnalyze.mockReset();
  mockedSaveSettings.mockReset();
  mockedHostStatus.mockReset();
  mockedHostStart.mockReset();
  mockedHostStop.mockReset();
  mockedHostStatus.mockResolvedValue(hostPayload);
  mockedHostStart.mockResolvedValue(hostPayload);
  mockedHostStop.mockResolvedValue({ ...hostPayload, running: false, monitors: [] });
  mockedAudio.mockResolvedValue(audioPayload);
  mockedWallpapers.mockResolvedValue(wallpaperPayload);
  mockedAnalysis.mockResolvedValue(analysisPayload);
  mockedRender.mockResolvedValue(renderPayload);
  mockedPreview.mockResolvedValue(previewPayload);
  mockedVisualizer.mockResolvedValue({
    image: `data:image/jpeg;base64,${'A'.repeat(300)}`,
    width: 640,
    height: 360,
    style: 'Classic Bars',
    styleId: 0,
  });
  mockedSelect.mockResolvedValue(analysisPayload);
  mockedAnalyze.mockResolvedValue(analysisPayload);
  mockedSaveSettings.mockResolvedValue(renderPayload);
  mockedEndpoint.mockResolvedValue(String.raw`\\.\pipe\discodesk-engine-test`);
  mockedDisconnect.mockResolvedValue(undefined);
  mockedDockStatus.mockReset();
  mockedDockStart.mockReset();
  mockedDockStop.mockReset();
  mockedDockSave.mockReset();
  mockedDockStatus.mockResolvedValue(dockPayload);
  mockedDockStart.mockResolvedValue(dockPayload);
  mockedDockStop.mockResolvedValue({ ...dockPayload, running: false, frames: 0, width: 0, height: 0 });
  mockedDockSave.mockResolvedValue(dockPayload);
});

afterEach(() => {
  cleanup();
});

describe('App', () => {
  it('renders the loading state before any status arrives', () => {
    // A promise that never settles keeps the component in its initial state.
    mockedStatus.mockReturnValue(new Promise(() => undefined));

    render(<App />);

    expect(screen.getByText('Checking the engine')).toBeInTheDocument();
    expect(screen.getByText('Engine state')).toBeInTheDocument();
    expect(screen.getByText('unavailable while disconnected')).toBeInTheDocument();
  });

  it('renders the connected state and the engine details', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Engine connected')).toBeInTheDocument();
    });
    expect(screen.getByText('IdleReady')).toBeInTheDocument();
    expect(screen.getByText('0.1.0')).toBeInTheDocument();
    expect(screen.getByText('1m 5s')).toBeInTheDocument();
    // The status region advertises the machine-readable kind for styling and
    // tests, never as the only carrier of meaning.
    const region = screen.getByText('Engine connected').closest('.status');
    expect(region?.getAttribute('data-kind')).toBe('connected');
  });

  it('renders the disconnected state when the engine is absent', async () => {
    mockedStatus.mockResolvedValue({ kind: 'unavailable', detail: 'pipe not found' });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Engine not running')).toBeInTheDocument();
    });
    expect(screen.getByText('pipe not found')).toBeInTheDocument();
    const region = screen.getByText('Engine not running').closest('.status');
    expect(region?.getAttribute('data-kind')).toBe('unavailable');
    expect(region?.getAttribute('data-reachable')).toBe('false');
  });

  it('renders live audio telemetry with all six bands', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Audio')).toBeInTheDocument();
    });
    expect(screen.getByText('OUT 1-2 (test device)')).toBeInTheDocument();
    expect(screen.getByText(/44100 Hz/)).toBeInTheDocument();
    for (const label of [
      'Sub-bass',
      'Punch',
      'Warmth',
      'Presence',
      'Brilliance',
      'Air',
    ]) {
      expect(screen.getByText(label)).toBeInTheDocument();
    }
    // The value is exposed as text, not only as a bar width.
    expect(screen.getByText('0.75')).toBeInTheDocument();
    expect(screen.getByText(/-14\.5 dBFS/)).toBeInTheDocument();
    expect(screen.getByText(/onset/)).toBeInTheDocument();
  });

  it('renders audio as unavailable when the telemetry request fails', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);
    mockedAudio.mockRejectedValue(new Error('no audio'));

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Audio unavailable')).toBeInTheDocument();
    });
  });

  it('renders a version mismatch with both protocol numbers', async () => {
    mockedStatus.mockResolvedValue({ kind: 'protocolMismatch', expected: 1, found: 9 });

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText('Version mismatch')).toBeInTheDocument();
    });
    expect(screen.getByText(/speaks protocol 9/)).toBeInTheDocument();
  });

  it('renders a bridge failure when invoke rejects', async () => {
    mockedStatus.mockRejectedValue(new Error('command unavailable'));

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText(/could not reach the engine bridge/i)).toBeInTheDocument();
    });
    expect(screen.getByText('command unavailable')).toBeInTheDocument();
  });

  it('releases the connection when the Studio unmounts', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);

    const { unmount } = render(<App />);
    await waitFor(() => {
      expect(screen.getByText('Engine connected')).toBeInTheDocument();
    });

    unmount();

    expect(mockedDisconnect).toHaveBeenCalledTimes(1);
  });

  it('never claims the engine is connected when the status call fails', async () => {
    mockedStatus.mockRejectedValue(new Error('boom'));

    render(<App />);

    await waitFor(() => {
      expect(screen.getByText(/could not reach the engine bridge/i)).toBeInTheDocument();
    });
    expect(screen.queryByText('Engine connected')).not.toBeInTheDocument();
  });
  it('shows the engine-rendered preview and the real adapter', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);

    render(<App />);

    const image = await screen.findByAltText(
      'The desktop wallpaper, rendered by the DiscoDesk engine',
    );
    expect(image.getAttribute('src')).toMatch(/^data:image\/jpeg;base64,/);
    expect(screen.getByText(/AMD Radeon RX 6700 XT/)).toBeInTheDocument();
    expect(screen.getByText(/61% confidence/)).toBeInTheDocument();
    expect(screen.getByText(/reused from cache/)).toBeInTheDocument();
  });

  it('says desktop hosting is not part of this milestone', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);

    render(<App />);

    await screen.findByAltText('The desktop wallpaper, rendered by the DiscoDesk engine');
    expect(screen.getByText(/next milestone/)).toBeInTheDocument();
  });

  it('sends a control change to the engine once it settles', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);

    render(<App />);

    const reduced = await screen.findByLabelText('Reduced motion');
    reduced.click();

    await waitFor(() => {
      expect(mockedSaveSettings).toHaveBeenCalled();
    });
    const settings = mockedSaveSettings.mock.calls.at(-1)?.[0];
    expect(settings?.reducedMotion).toBe(true);
  });

  it('reports the dock the engine placed, frames included', async () => {
    mockedStatus.mockResolvedValue(connectedPayload);

    render(<App />);

    expect(await screen.findByText(/1440,1283/)).toBeInTheDocument();
    expect(screen.getByText(/219/)).toBeInTheDocument();
    // The panel must not claim visibility: the engine cannot prove it.
    expect(screen.getByText(/only a screen capture/i)).toBeInTheDocument();
  });
});