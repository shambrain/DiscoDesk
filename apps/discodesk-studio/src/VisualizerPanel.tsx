import { useEffect, useRef, useState } from 'react';
import { fetchVisualizerFrame } from './api';
import {
  VISUALIZER_STYLES,
  readVisualizerFrame,
  type VisualizerFrameView,
} from './visualizer';

/** How often the panel asks for a new frame while it is live. */
const POLL_MS = 250;
/** Requested frame size; the engine renders at this exact size. */
const FRAME_WIDTH = 640;
const FRAME_HEIGHT = 360;
/** First style in the picker, also the engine's default. */
const DEFAULT_STYLE = VISUALIZER_STYLES[0]?.id ?? 'classic-bars';

/**
 * Live visualizer preview.
 *
 * The frame is rendered by the engine's real wgpu visualizer from the live audio
 * features; this component only displays it. One request is in flight at a time,
 * and polling stops when the panel is paused or unmounted, so a slow engine can
 * never accumulate a queue of preview work.
 */
export default function VisualizerPanel(): React.JSX.Element {
  const [style, setStyle] = useState(DEFAULT_STYLE);
  const [live, setLive] = useState(true);
  const [view, setView] = useState<VisualizerFrameView>({ kind: 'unavailable' });
  const inFlight = useRef(false);

  useEffect(() => {
    if (!live) {
      return;
    }
    let cancelled = false;

    const tick = async (): Promise<void> => {
      if (inFlight.current) {
        return;
      }
      inFlight.current = true;
      try {
        const raw = await fetchVisualizerFrame({ style }, FRAME_WIDTH, FRAME_HEIGHT);
        if (!cancelled) {
          setView(readVisualizerFrame(raw));
        }
      } catch (error) {
        if (!cancelled) {
          setView({
            kind: 'failed',
            detail: error instanceof Error ? error.message : String(error),
          });
        }
      } finally {
        inFlight.current = false;
      }
    };

    void tick();
    const interval = window.setInterval(() => {
      void tick();
    }, POLL_MS);

    return () => {
      cancelled = true;
      window.clearInterval(interval);
    };
  }, [style, live]);

  return (
    <section className="visualizer" aria-labelledby="visualizer-heading">
      <div className="visualizer__head">
        <div>
          <h2 className="visualizer__title" id="visualizer-heading">
            Visualizer
          </h2>
          <p className="visualizer__hint">
            Rendered by the engine from the live system audio. Silence leaves the display
            at rest; nothing here is a placeholder.
          </p>
        </div>
        <label className="visualizer__live">
          <input
            type="checkbox"
            checked={live}
            onChange={(event) => setLive(event.target.checked)}
          />
          Live
        </label>
        {!live && <span className="visualizer__paused">Paused</span>}
      </div>

      <div className="visualizer__controls">
        <label className="visualizer__field">
          <span>Style</span>
          <select
            value={style}
            onChange={(event) => setStyle(event.target.value)}
            aria-label="Visualizer style"
          >
            {VISUALIZER_STYLES.map((option) => (
              <option key={option.id} value={option.id}>
                {option.label}
              </option>
            ))}
          </select>
        </label>
      </div>

      <div className="visualizer__stage" data-kind={view.kind}>
        {view.kind === 'ready' && view.image !== undefined ? (
          <img
            className="visualizer__frame"
            src={view.image}
            width={FRAME_WIDTH}
            height={FRAME_HEIGHT}
            alt={`${view.style ?? 'visualizer'} frame rendered from the current audio`}
          />
        ) : (
          <p className="visualizer__message">
            {view.kind === 'failed'
              ? `The engine could not render this style: ${view.detail ?? 'unknown error'}`
              : live
                ? 'Waiting for the first frameâ€¦'
                : 'Paused. Enable Live to preview the current audio.'}
          </p>
        )}
      </div>
    </section>
  );
}
