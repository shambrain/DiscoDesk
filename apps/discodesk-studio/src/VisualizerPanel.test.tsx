import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';

vi.mock('./api', () => ({
  fetchVisualizerFrame: vi.fn(),
}));

import VisualizerPanel from './VisualizerPanel';
import { fetchVisualizerFrame } from './api';

const mockedFrame = vi.mocked(fetchVisualizerFrame);

const frame = {
  image: `data:image/jpeg;base64,${'A'.repeat(300)}`,
  width: 640,
  height: 360,
  style: 'Classic Bars',
  styleId: 0,
};

beforeEach(() => {
  mockedFrame.mockReset();
  mockedFrame.mockResolvedValue(frame);
});

afterEach(() => {
  cleanup();
  vi.clearAllTimers();
});

describe('VisualizerPanel', () => {
  it('shows the frame the engine rendered', async () => {
    render(<VisualizerPanel />);
    const image = await screen.findByRole('img', { name: /classic bars frame/i });
    expect(image.getAttribute('src')).toBe(frame.image);
    expect(image.getAttribute('width')).toBe('640');
    expect(image.getAttribute('height')).toBe('360');
  });

  it('requests the style the user picks', async () => {
    render(<VisualizerPanel />);
    await screen.findByRole('img');
    fireEvent.change(screen.getByLabelText('Visualizer style'), {
      target: { value: 'pulse-orb' },
    });
    await waitFor(() => {
      const styles = mockedFrame.mock.calls.map((call) => call[0].style);
      expect(styles).toContain('pulse-orb');
    });
  });

  it('explains a failed frame instead of showing a broken image', async () => {
    mockedFrame.mockResolvedValue({ image: 'not-a-frame', width: 0, height: 0 });
    render(<VisualizerPanel />);
    expect(await screen.findByText(/could not render this style/i)).toBeTruthy();
    expect(screen.queryByRole('img')).toBeNull();
  });

  it('stops asking for frames when paused', async () => {
    render(<VisualizerPanel />);
    await screen.findByRole('img');
    fireEvent.click(screen.getByLabelText('Live'));
    const callsAfterPause = mockedFrame.mock.calls.length;
    await new Promise((resolve) => setTimeout(resolve, 600));
    expect(mockedFrame.mock.calls.length).toBe(callsAfterPause);
    expect(screen.getByText(/paused/i)).toBeTruthy();
  });
});
