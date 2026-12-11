import { describe, expect, it } from 'vitest';
import { describeDockPlacement, readDockSettings, readDockStatus } from './dock';

const settings = {
  enabledOnStart: false,
  edge: 'bottom',
  width: 560,
  height: 92,
  margin: 14,
  cornerRadius: 24,
  opacity: 0.94,
  accent: [0.03, 0.85, 0.91],
  showVisualizer: true,
  visualizer: { style: 'classic-bars' },
};

const status = {
  running: true,
  x: 1440,
  top: 1283,
  width: 560,
  height: 92,
  frames: 219,
  occluded: 0,
  uptimeMs: 5200,
  frameMicros: 15496,
  adapter: { name: 'AMD Radeon RX 6700 XT' },
  error: null,
  events: ['dock starting', 'dock window created'],
  settings,
};

describe('readDockStatus', () => {
  it('reads a status the engine produced', () => {
    const view = readDockStatus(status);
    expect(view.kind).toBe('ready');
    expect(view.running).toBe(true);
    expect(view.frames).toBe(219);
    expect(view.adapter).toBe('AMD Radeon RX 6700 XT');
    expect(view.settings?.edge).toBe('bottom');
    expect(view.settings?.visualizer.style).toBe('classic-bars');
  });

  it('refuses a status without a position instead of inventing 0,0', () => {
    const view = readDockStatus({ running: true, frames: 10 });
    expect(view.kind).toBe('failed');
    expect(view.detail).toMatch(/position/);
  });

  it('drops scores and numbers that cannot be displayed', () => {
    const view = readDockStatus({ ...status, frames: Number.NaN, occluded: 'many' });
    expect(view.kind).toBe('ready');
    expect(view.frames).toBe(0);
    expect(view.occluded).toBe(0);
  });

  it('keeps an engine error visible', () => {
    const view = readDockStatus({ ...status, running: false, error: 'no monitor' });
    expect(view.running).toBe(false);
    expect(view.error).toBe('no monitor');
  });
});

describe('readDockSettings', () => {
  it('rejects an unknown edge', () => {
    expect(readDockSettings({ ...settings, edge: 'middle' })).toBeUndefined();
  });

  it('rejects a three-part accent that is not numeric', () => {
    expect(readDockSettings({ ...settings, accent: ['red', 0, 0] })).toBeUndefined();
  });

  it('fills defaults for fields a future engine may omit', () => {
    const view = readDockSettings({
      edge: 'top',
      width: 400,
      height: 80,
      opacity: 0.9,
      accent: [0, 0, 0],
    });
    expect(view?.showVisualizer).toBe(true);
    expect(view?.enabledOnStart).toBe(false);
    expect(view?.visualizer).toEqual({});
  });
});

describe('describeDockPlacement', () => {
  it('says nothing is placed when the dock is not running', () => {
    const view = readDockStatus({ ...status, running: false, width: 0 });
    expect(describeDockPlacement(view)).toBe('not placed');
  });

  it('names the edge, size and origin', () => {
    expect(describeDockPlacement(readDockStatus(status))).toBe(
      'bottom · 560×92 at 1440,1283',
    );
  });
});
