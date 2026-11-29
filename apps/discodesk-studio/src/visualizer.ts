/**
 * Visualizer view model.
 *
 * The Studio only ever displays what the engine returned. The data URL is checked
 * here so a malformed response becomes a visible state instead of a broken image.
 */

export interface VisualizerStyleOption {
  id: string;
  label: string;
}

/**
 * The sixteen styles, in the engine's menu order.
 *
 * Kept in the frontend because a picker must work while the engine is offline.
 * The engine rejects an unknown id, so a stale entry fails visibly.
 */
export const VISUALIZER_STYLES: VisualizerStyleOption[] = [
  { id: 'classic-bars', label: 'Classic Bars' },
  { id: 'peak-matrix', label: 'Peak Matrix' },
  { id: 'plasma-thread', label: 'Plasma Thread' },
  { id: 'pulse-orb', label: 'Pulse Orb' },
  { id: 'waveform', label: 'Waveform' },
  { id: 'circular-spectrum', label: 'Circular Spectrum' },
  { id: 'spectrum-ribbon', label: 'Spectrum Ribbon' },
  { id: 'mountain-area', label: 'Mountain' },
  { id: 'waterfall', label: 'Waterfall' },
  { id: 'mirror-bars', label: 'Mirror Bars' },
  { id: 'stereo-scope', label: 'Stereo Scope (mono source)' },
  { id: 'vu-meter', label: 'VU Meter' },
  { id: 'phase-scope', label: 'Phase Scope (mono source)' },
  { id: 'particle-spectrum', label: 'Particle Spectrum' },
  { id: 'aurora-spectrum', label: 'Aurora' },
  { id: 'led-matrix', label: 'LED Matrix' },
];

export interface VisualizerFrameView {
  kind: 'ready' | 'unavailable' | 'failed';
  image?: string;
  detail?: string;
  style?: string;
  width?: number;
  height?: number;
}

const JPEG_PREFIX = 'data:image/jpeg;base64,';

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function readNumber(record: Record<string, unknown>, key: string): number | undefined {
  const value = record[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function readString(record: Record<string, unknown>, key: string): string | undefined {
  const value = record[key];
  return typeof value === 'string' ? value : undefined;
}

/** Validates one `GetVisualizerFrame` result. */
export function readVisualizerFrame(raw: unknown): VisualizerFrameView {
  if (!isRecord(raw)) {
    return { kind: 'failed', detail: 'the engine returned no visualizer frame' };
  }
  const image = readString(raw, 'image');
  if (image === undefined || !image.startsWith(JPEG_PREFIX) || image.length < 256) {
    return { kind: 'failed', detail: 'the frame was not a JPEG data URL' };
  }
  const width = readNumber(raw, 'width');
  const height = readNumber(raw, 'height');
  if (width === undefined || height === undefined || width < 2 || height < 2) {
    return { kind: 'failed', detail: 'the frame has no usable size' };
  }
  return {
    kind: 'ready',
    image,
    style: readString(raw, 'style'),
    width,
    height,
  };
}
