/**
 * DiscoDock view model.
 *
 * The Studio shows only what the engine reported; every field is validated here so a
 * malformed status becomes a visible state instead of a wrong claim about the desktop.
 */

export type DockEdge = 'bottom' | 'top' | 'left' | 'right';

export const DOCK_EDGES: { id: DockEdge; label: string }[] = [
  { id: 'bottom', label: 'Bottom' },
  { id: 'top', label: 'Top' },
  { id: 'left', label: 'Left' },
  { id: 'right', label: 'Right' },
];

export interface DockSettings {
  enabledOnStart: boolean;
  edge: DockEdge;
  width: number;
  height: number;
  margin: number;
  cornerRadius: number;
  opacity: number;
  accent: [number, number, number];
  showVisualizer: boolean;
  visualizer: { style?: string } & Record<string, unknown>;
  /** Fields the panel does not edit are carried through untouched. */
  [key: string]: unknown;
}

export interface DockStatusView {
  kind: 'ready' | 'failed';
  running: boolean;
  /** Left edge in physical pixels. */
  x: number;
  /** Top edge in physical pixels. */
  top: number;
  width: number;
  height: number;
  frames: number;
  occluded: number;
  uptimeMs: number;
  frameMicros: number;
  adapter?: string;
  error?: string;
  events: string[];
  settings?: DockSettings;
  /** Set when the response was not a dock status at all. */
  detail?: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function readNumber(record: Record<string, unknown>, key: string): number | undefined {
  const value = record[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function readBoolean(record: Record<string, unknown>, key: string): boolean | undefined {
  const value = record[key];
  return typeof value === 'boolean' ? value : undefined;
}

function isEdge(value: unknown): value is DockEdge {
  return value === 'bottom' || value === 'top' || value === 'left' || value === 'right';
}

/** Validates the settings object the engine sends inside a dock status. */
export function readDockSettings(raw: unknown): DockSettings | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const edge = raw.edge;
  const width = readNumber(raw, 'width');
  const height = readNumber(raw, 'height');
  const opacity = readNumber(raw, 'opacity');
  if (!isEdge(edge) || width === undefined || height === undefined || opacity === undefined) {
    return undefined;
  }
  const accent = raw.accent;
  if (!Array.isArray(accent) || accent.length !== 3 || !accent.every((v) => typeof v === 'number')) {
    return undefined;
  }
  const visualizer = isRecord(raw.visualizer) ? raw.visualizer : {};
  return {
    ...raw,
    enabledOnStart: readBoolean(raw, 'enabledOnStart') ?? false,
    edge,
    width,
    height,
    margin: readNumber(raw, 'margin') ?? 0,
    cornerRadius: readNumber(raw, 'cornerRadius') ?? 0,
    opacity,
    accent: accent as [number, number, number],
    showVisualizer: readBoolean(raw, 'showVisualizer') ?? true,
    visualizer: visualizer as DockSettings['visualizer'],
  };
}

/**
 * Validates one `GetDockStatus` result.
 *
 * A missing field is a failure, not a zero: the panel must not report a dock at 0,0
 * that does not exist.
 */
export function readDockStatus(raw: unknown): DockStatusView {
  if (!isRecord(raw)) {
    return { ...emptyStatus(), kind: 'failed', detail: 'the engine returned no dock status' };
  }
  const running = readBoolean(raw, 'running');
  const x = readNumber(raw, 'x');
  const top = readNumber(raw, 'top');
  const width = readNumber(raw, 'width');
  const height = readNumber(raw, 'height');
  if (running === undefined || x === undefined || top === undefined) {
    return { ...emptyStatus(), kind: 'failed', detail: 'the dock status has no position' };
  }
  const error = typeof raw.error === 'string' ? raw.error : undefined;
  const adapter = isRecord(raw.adapter)
    ? typeof raw.adapter.name === 'string'
      ? raw.adapter.name
      : undefined
    : undefined;
  const events = Array.isArray(raw.events)
    ? raw.events.filter((event): event is string => typeof event === 'string')
    : [];
  return {
    kind: 'ready',
    running,
    x,
    top,
    width: width ?? 0,
    height: height ?? 0,
    frames: readNumber(raw, 'frames') ?? 0,
    occluded: readNumber(raw, 'occluded') ?? 0,
    uptimeMs: readNumber(raw, 'uptimeMs') ?? 0,
    frameMicros: readNumber(raw, 'frameMicros') ?? 0,
    adapter,
    error,
    events,
    settings: readDockSettings(raw.settings),
  };
}

function emptyStatus(): DockStatusView {
  return {
    kind: 'ready',
    running: false,
    x: 0,
    top: 0,
    width: 0,
    height: 0,
    frames: 0,
    occluded: 0,
    uptimeMs: 0,
    frameMicros: 0,
    events: [],
  };
}

/** A one-line description of where the dock is, without claiming it is visible. */
export function describeDockPlacement(status: DockStatusView): string {
  if (!status.running || status.width === 0) {
    return 'not placed';
  }
  return `${status.settings?.edge ?? 'edge'} · ${status.width}×${status.height} at ${status.x},${status.top}`;
}
