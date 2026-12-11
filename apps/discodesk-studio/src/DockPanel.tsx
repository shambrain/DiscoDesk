import { useCallback, useEffect, useRef, useState } from 'react';
import { fetchDockStatus, saveDockSettings, startDock, stopDock } from './api';
import {
  DOCK_EDGES,
  describeDockPlacement,
  readDockStatus,
  type DockSettings,
  type DockStatusView,
} from './dock';
import { VISUALIZER_STYLES } from './visualizer';

/** How often the panel refreshes the dock status while it is idle. */
const POLL_MS = 2000;

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * DiscoDock controls.
 *
 * The panel reports what the engine returned: a running dock, its position and how many
 * frames it presented. It never claims the dock is visible — only a screen capture can
 * settle that — and it never starts the dock on its own.
 */
export default function DockPanel(): React.JSX.Element {
  const [status, setStatus] = useState<DockStatusView | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const busyRef = useRef(false);

  const apply = useCallback((raw: unknown) => {
    setStatus(readDockStatus(raw));
  }, []);

  useEffect(() => {
    let cancelled = false;
    const load = async (): Promise<void> => {
      if (busyRef.current) {
        return;
      }
      try {
        const raw = await fetchDockStatus();
        if (!cancelled) {
          setNote(null);
          apply(raw);
        }
      } catch (error) {
        if (!cancelled) {
          setNote(message(error));
        }
      }
    };
    void load();
    const interval = window.setInterval(() => {
      void load();
    }, POLL_MS);
    return () => {
      cancelled = true;
      window.clearInterval(interval);
    };
  }, [apply]);

  const run = useCallback(
    async (action: () => Promise<unknown>) => {
      busyRef.current = true;
      setBusy(true);
      setNote(null);
      try {
        apply(await action());
      } catch (error) {
        setNote(message(error));
      } finally {
        busyRef.current = false;
        setBusy(false);
      }
    },
    [apply],
  );

  const patch = useCallback(
    (next: Partial<DockSettings>) => {
      const settings = status?.settings;
      if (settings === undefined) {
        return;
      }
      void run(() => saveDockSettings({ ...settings, ...next }));
    },
    [run, status],
  );

  const running = status?.running ?? false;
  const settings = status?.settings;
  const style = settings?.visualizer.style ?? VISUALIZER_STYLES[0]?.id ?? 'classic-bars';

  return (
    <section className="dock" aria-labelledby="dock-heading">
      <div className="dock__head">
        <div>
          <h2 className="dock__title" id="dock-heading">
            DiscoDock
          </h2>
          <p className="dock__hint">
            A topmost bar at the edge of the screen with the visualizer inside it. The
            engine reports where it placed the window and how many frames it presented;
            only a screen capture can show that it is visible.
          </p>
        </div>
        <div className="dock__actions">
          <button
            type="button"
            className="button"
            disabled={busy || running}
            onClick={() => void run(startDock)}
          >
            Show dock
          </button>
          <button
            type="button"
            className="button button--quiet"
            disabled={busy || !running}
            onClick={() => void run(stopDock)}
          >
            Hide dock
          </button>
        </div>
      </div>

      {settings ? (
        <div className="dock__controls">
          <label className="dock__field">
            <span>Edge</span>
            <select
              value={settings.edge}
              disabled={busy}
              onChange={(event) => patch({ edge: event.target.value as DockSettings['edge'] })}
              aria-label="Dock edge"
            >
              {DOCK_EDGES.map((edge) => (
                <option key={edge.id} value={edge.id}>
                  {edge.label}
                </option>
              ))}
            </select>
          </label>

          <label className="dock__field">
            <span>Style</span>
            <select
              value={style}
              disabled={busy}
              onChange={(event) =>
                patch({
                  visualizer: { ...settings.visualizer, style: event.target.value },
                })
              }
              aria-label="Dock visualizer style"
            >
              {VISUALIZER_STYLES.map((option) => (
                <option key={option.id} value={option.id}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>

          <label className="dock__toggle">
            <input
              type="checkbox"
              checked={settings.showVisualizer}
              disabled={busy}
              onChange={(event) => patch({ showVisualizer: event.target.checked })}
            />
            Visualizer
          </label>

          <label className="dock__toggle">
            <input
              type="checkbox"
              checked={settings.enabledOnStart}
              disabled={busy}
              onChange={(event) => patch({ enabledOnStart: event.target.checked })}
            />
            Open with the engine
          </label>
        </div>
      ) : null}

      <dl className="details__list dock__metrics">
        <div className="details__row">
          <dt>State</dt>
          <dd>{status === null ? 'asking the engine…' : running ? 'running' : 'stopped'}</dd>
        </div>
        <div className="details__row">
          <dt>Placement</dt>
          <dd className="mono">{status ? describeDockPlacement(status) : 'unknown'}</dd>
        </div>
        <div className="details__row">
          <dt>Frames / occluded</dt>
          <dd>
            {status?.frames ?? 0} / {status?.occluded ?? 0}
            {status && status.frameMicros > 0 ? (
              <span className="dock__timing"> · {status.frameMicros} µs per frame</span>
            ) : null}
          </dd>
        </div>
        <div className="details__row">
          <dt>Adapter</dt>
          <dd>{status?.adapter ?? 'no device yet'}</dd>
        </div>
      </dl>

      {status?.error ? <p className="dock__error">{status.error}</p> : null}
      {note ? <p className="dock__error">{note}</p> : null}

      {status && status.events.length > 0 ? (
        <ul className="dock__events" aria-label="Dock events">
          {status.events.slice(-3).map((event, index) => (
            <li key={`${index}-${event}`}>{event}</li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
