/**
 * The model manager.
 *
 * It shows what the engine actually found on disk, which model is active, which execution
 * provider opened it, and the pinned revision and digests. It does not offer install or remove
 * buttons, because those operations are not wired to the engine yet; a fake button would be
 * worse than an honest note.
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { fetchModelStatus } from './api';
import { describeControlError } from './wallpaper';
import { describeModels, formatBytes, type ModelsView } from './models';

const EMPTY: ModelsView = { warmedUp: false, models: [] };

export default function ModelPanel(): React.JSX.Element {
  const [models, setModels] = useState<ModelsView>(EMPTY);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const refresh = useCallback(async (): Promise<void> => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const raw = await fetchModelStatus();
      setModels(describeModels(raw));
      setError(null);
    } catch (cause) {
      setError(describeControlError(cause));
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      if (cancelled) {
        return;
      }
      // The first fetch is the panel's data; the interval below keeps it current.
      await refresh();
    })();
    const interval = window.setInterval(() => {
      void refresh();
    }, 5000);
    return () => {
      cancelled = true;
      window.clearInterval(interval);
    };
  }, [refresh]);

  return (
    <section className="models" aria-label="AI models">
      <div className="models__head">
        <h2 className="models__title">Models</h2>
        <span className="models__state">
          {models.warmedUp ? 'warmed up' : 'not warmed'}
        </span>
        <button type="button" className="button button--quiet" onClick={() => void refresh()}>
          {busy ? 'Reading…' : 'Refresh'}
        </button>
      </div>

      {error ? <p className="models__error">{error}</p> : null}

      {models.models.length === 0 ? (
        <p className="models__empty">
          The engine did not report any models. It may be offline, or the model manifest may be
          unavailable.
        </p>
      ) : (
        <ul className="models__list">
          {models.models.map((model) => {
            const variant = model.variants[0];
            return (
              <li className="models__model" key={model.id}>
                <div className="models__row">
                  <span className="models__name">{model.name}</span>
                  <span className="models__role">{model.role}</span>
                  <span className={model.active ? 'badge badge--ok' : 'badge'}>
                    {model.active ? `active · ${model.provider ?? 'provider unknown'}` : 'inactive'}
                  </span>
                </div>
                <p className="models__purpose">{model.purpose}</p>
                <p className="models__meta mono">
                  rev {model.revision.slice(0, 12)} · {model.id}
                  {model.license.code ? ` · code ${model.license.code}` : ''}
                  {model.license.weights ? ` · weights ${model.license.weights}` : ''}
                </p>
                {model.error ? <p className="models__error">{model.error}</p> : null}
                <ul className="models__variants">
                  {model.variants.map((entry) => (
                    <li key={entry.id} className="models__variant">
                      <span className="models__variant-label">{entry.label}</span>
                      <span className="models__variant-state">{entry.state}</span>
                      <span className="models__variant-size">
                        {formatBytes(entry.bytesPresent ?? 0)} / {formatBytes(entry.bytesExpected ?? entry.totalBytes)}
                      </span>
                      <span className="models__variant-files mono">
                        {entry.files.map((file) => `${file.name} (${file.sha256.slice(0, 10)}…)`).join(', ')}
                      </span>
                    </li>
                  ))}
                </ul>
                {variant?.note ? <p className="models__note">{variant.note}</p> : null}
              </li>
            );
          })}
        </ul>
      )}

      <p className="models__note">
        Models are activated only when installed from the pinned manifest. Installation and
        removal are not wired to the Studio yet; the engine never downloads silently.
      </p>
    </section>
  );
}
