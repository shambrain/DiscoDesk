/**
 * The model registry as the Studio shows it.
 *
 * Nothing here invents a state: an unknown field is `undefined`, and a model the engine did not
 * report is absent. The engine is the only source of activation and provider facts.
 */

export interface ModelFileView {
  name: string;
  sizeBytes: number;
  sha256: string;
}

export interface ModelVariantView {
  id: string;
  label: string;
  note: string;
  totalBytes: number;
  state: string;
  bytesPresent?: number;
  bytesExpected?: number;
  files: ModelFileView[];
}

export interface ModelView {
  id: string;
  name: string;
  purpose: string;
  role: string;
  required: boolean;
  revision: string;
  upstream: string;
  license: {
    code?: string;
    weights?: string;
    commercialUse?: boolean;
    redistribution?: boolean;
  };
  active: boolean;
  provider?: string;
  error?: string;
  variants: ModelVariantView[];
}

export interface ModelsView {
  root?: string;
  warmedUp: boolean;
  models: ModelView[];
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function number(source: Record<string, unknown>, key: string): number | undefined {
  const value = source[key];
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function string(source: Record<string, unknown>, key: string): string | undefined {
  const value = source[key];
  return typeof value === 'string' ? value : undefined;
}

function readFile(raw: unknown): ModelFileView | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const name = string(raw, 'name');
  const sizeBytes = number(raw, 'sizeBytes');
  const sha256 = string(raw, 'sha256');
  if (name === undefined || sizeBytes === undefined || sha256 === undefined) {
    return undefined;
  }
  return { name, sizeBytes, sha256 };
}

function readVariant(raw: unknown): ModelVariantView | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const id = string(raw, 'id');
  if (id === undefined) {
    return undefined;
  }
  return {
    id,
    label: string(raw, 'label') ?? id,
    note: string(raw, 'note') ?? '',
    totalBytes: number(raw, 'totalBytes') ?? 0,
    state: string(raw, 'state') ?? 'unknown',
    bytesPresent: number(raw, 'bytesPresent'),
    bytesExpected: number(raw, 'bytesExpected'),
    files: Array.isArray(raw.files)
      ? raw.files
          .map(readFile)
          .filter((file): file is ModelFileView => file !== undefined)
      : [],
  };
}

function readModel(raw: unknown): ModelView | undefined {
  if (!isRecord(raw)) {
    return undefined;
  }
  const id = string(raw, 'id');
  if (id === undefined) {
    return undefined;
  }
  const license = isRecord(raw.license) ? raw.license : {};
  return {
    id,
    name: string(raw, 'name') ?? id,
    purpose: string(raw, 'purpose') ?? '',
    role: string(raw, 'role') ?? 'unknown',
    required: raw.required === true,
    revision: string(raw, 'revision') ?? '',
    upstream: string(raw, 'upstream') ?? '',
    license: {
      code: string(license, 'code'),
      weights: string(license, 'weights'),
      commercialUse:
        typeof license.commercialUse === 'boolean' ? license.commercialUse : undefined,
      redistribution:
        typeof license.redistribution === 'boolean' ? license.redistribution : undefined,
    },
    active: raw.active === true,
    provider: string(raw, 'provider'),
    error: string(raw, 'error'),
    variants: Array.isArray(raw.variants)
      ? raw.variants
          .map(readVariant)
          .filter((variant): variant is ModelVariantView => variant !== undefined)
      : [],
  };
}

/** Validates the model report. Unknown shapes become an empty list, never a fake model. */
export function describeModels(raw: unknown): ModelsView {
  if (!isRecord(raw)) {
    return { warmedUp: false, models: [] };
  }
  return {
    root: string(raw, 'root'),
    warmedUp: raw.warmedUp === true,
    models: Array.isArray(raw.models)
      ? raw.models
          .map(readModel)
          .filter((model): model is ModelView => model !== undefined)
      : [],
  };
}

/** Bytes as a short human string. */
export function formatBytes(bytes: number): string {
  if (bytes <= 0) {
    return '0 B';
  }
  const units = ['B', 'KiB', 'MiB', 'GiB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(unit === 0 ? 0 : 1)} ${units[unit]}`;
}
