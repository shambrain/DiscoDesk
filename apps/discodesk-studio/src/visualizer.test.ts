import { describe, expect, it } from 'vitest';
import { VISUALIZER_STYLES, readVisualizerFrame } from './visualizer';

const validFrame = {
  image: `data:image/jpeg;base64,${'A'.repeat(300)}`,
  width: 640,
  height: 360,
  style: 'Classic Bars',
  styleId: 0,
};

describe('readVisualizerFrame', () => {
  it('accepts a frame the engine rendered', () => {
    const view = readVisualizerFrame(validFrame);
    expect(view.kind).toBe('ready');
    expect(view.image).toBe(validFrame.image);
    expect(view.width).toBe(640);
    expect(view.height).toBe(360);
    expect(view.style).toBe('Classic Bars');
  });

  it('refuses a response that is not an object', () => {
    expect(readVisualizerFrame(null).kind).toBe('failed');
    expect(readVisualizerFrame('frame').kind).toBe('failed');
  });

  it('refuses a missing or non-JPEG data URL', () => {
    expect(readVisualizerFrame({ ...validFrame, image: undefined }).kind).toBe('failed');
    expect(readVisualizerFrame({ ...validFrame, image: 'data:image/png;base64,AAAA' }).kind).toBe(
      'failed',
    );
    // A prefix with almost no payload is not a frame; the engine refuses oversized
    // frames and never sends an empty one.
    expect(readVisualizerFrame({ ...validFrame, image: 'data:image/jpeg;base64,AA' }).kind).toBe(
      'failed',
    );
  });

  it('refuses a frame without a usable size', () => {
    expect(readVisualizerFrame({ ...validFrame, width: 0 }).kind).toBe('failed');
    expect(readVisualizerFrame({ ...validFrame, height: undefined }).kind).toBe('failed');
    expect(readVisualizerFrame({ ...validFrame, width: Number.NaN }).kind).toBe('failed');
  });
});

describe('VISUALIZER_STYLES', () => {
  it('lists the sixteen styles with unique kebab-case ids', () => {
    expect(VISUALIZER_STYLES).toHaveLength(16);
    const ids = VISUALIZER_STYLES.map((style) => style.id);
    expect(new Set(ids).size).toBe(16);
    for (const id of ids) {
      expect(id).toMatch(/^[a-z0-9]+(-[a-z0-9]+)*$/);
    }
    expect(ids[0]).toBe('classic-bars');
    expect(ids[15]).toBe('led-matrix');
  });
});
