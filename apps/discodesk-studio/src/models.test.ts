import { describe, expect, it } from 'vitest';
import { describeModels, formatBytes } from './models';

describe('describeModels', () => {
  it('reads a model report and keeps the engine facts', () => {
    const view = describeModels({
      root: 'C:/models',
      warmedUp: true,
      models: [
        {
          id: 'slimsam-77-uniform',
          name: 'SlimSAM-77',
          purpose: 'object proposals',
          role: 'segmentation',
          required: false,
          revision: '5850ab45f587c112167512ffef949107115e26a0',
          upstream: 'SlimSAM',
          license: { code: 'Apache-2.0', weights: 'Apache-2.0', commercialUse: true },
          active: true,
          provider: 'DirectMLExecutionProvider',
          variants: [
            {
              id: 'uniform',
              label: 'Uniform',
              note: '',
              totalBytes: 40971520,
              state: 'installed',
              bytesPresent: 40971520,
              bytesExpected: 40971520,
              files: [
                { name: 'vision_encoder.onnx', sizeBytes: 23276014, sha256: 'abc123' },
              ],
            },
          ],
        },
        { not: 'a model' },
      ],
    });
    expect(view.warmedUp).toBe(true);
    expect(view.models).toHaveLength(1);
    const model = view.models[0];
    expect(model?.active).toBe(true);
    expect(model?.provider).toBe('DirectMLExecutionProvider');
    expect(model?.license.weights).toBe('Apache-2.0');
    expect(model?.variants[0]?.state).toBe('installed');
    expect(model?.variants[0]?.files[0]?.name).toBe('vision_encoder.onnx');
  });

  it('does not invent models from a malformed report', () => {
    expect(describeModels(null).models).toEqual([]);
    expect(describeModels({ models: 'nope' }).models).toEqual([]);
    expect(describeModels({ models: [{ id: 1 }] }).models).toEqual([]);
  });

  it('formats bytes without pretending to be exact', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1024)).toBe('1.0 KiB');
    expect(formatBytes(23_276_014)).toBe('22.2 MiB');
  });
});
