import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { beforeAll, describe, expect, it } from 'vitest';
import { CURL_EXAMPLE } from '@/components/tools/CurlToYamlTool';
import { type Converters, loadConvertersSync } from '@/lib/converters';

let c: Converters;

beforeAll(() => {
  c = loadConvertersSync(
    readFileSync(resolve(__dirname, '../../public/converters/converters.wasm')),
  );
});

describe('curl → YAML (WebAssembly)', () => {
  it('converts quoted values, headers and a JSON body', () => {
    const out = c.curlToYaml(
      `curl -X POST 'https://api.example.com/users?team=a%20b' -H 'Content-Type: application/json' -H "X-Trace: \\"quoted\\"" -d '{"name":"Ada","tags":["x"]}'`,
    );
    expect(out.ok).toBe(true);
    if (!out.ok) {
      return;
    }
    expect(out.yaml).toContain('method: POST');
    expect(out.yaml).toContain('Content-Type: application/json');
    expect(out.yaml).toContain('X-Trace:');
    expect(out.yaml).toContain('name: Ada');
  });

  it('turns the page example into a request with a curl-runner variable for the token', () => {
    const out = c.curlToYaml(CURL_EXAMPLE);
    expect(out).toMatchObject({ ok: true, warnings: [] });
    if (out.ok) {
      // biome-ignore lint/suspicious/noTemplateCurlyInString: curl-runner's variable syntax
      expect(out.yaml).toContain('token: "${API_TOKEN}"');
    }
  });

  it('reads multi-line commands with backslash continuations', () => {
    const out = c.curlToYaml(
      'curl https://api.example.com/health \\\n  -H "Accept: application/json"',
    );
    expect(out).toMatchObject({ ok: true });
    if (out.ok) {
      expect(out.yaml).toContain('Accept: application/json');
    }
  });

  it('explains input that is not a curl command', () => {
    expect(c.curlToYaml('')).toEqual({ ok: false, error: 'Paste a curl command.' });
    const wget = c.curlToYaml('wget https://example.com');
    expect(wget.ok).toBe(false);
  });

  it('reports the CLI version it comes from', () => {
    expect(c.version).toMatch(/^\d+\.\d+\.\d+/);
  });
});

describe('Postman → YAML (WebAssembly)', () => {
  const collection = JSON.stringify({
    info: {
      name: 'Pet Store',
      schema: 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json',
    },
    variable: [
      { key: 'baseUrl', value: 'https://api.example.com' },
      { key: 'apiKey', value: 'sk_live_secret' },
    ],
    auth: { type: 'bearer', bearer: [{ key: 'token', value: '{{apiKey}}' }] },
    item: [{ name: 'List pets', request: { method: 'GET', url: '{{baseUrl}}/pets' } }],
  });

  it('returns request files, .env and a report, without secret values', () => {
    const out = c.postmanToYaml(collection);
    expect(out.ok).toBe(true);
    if (!out.ok) {
      return;
    }
    expect(out.name).toBe('Pet Store');
    expect(out.folder).toBe('pet-store');
    expect(out.requests).toBe(1);
    expect(out.files).toHaveLength(1);
    expect(out.files[0].path).toMatch(/\.yaml$/);
    expect(out.files[0].yaml).toContain('/pets');
    expect(out.env).toContain('# Imported from Postman: Pet Store');
    expect(JSON.stringify(out)).not.toContain('sk_live_secret');
  });

  it('rejects other documents with a clear error', () => {
    const out = c.postmanToYaml('{"openapi":"3.1.0"}');
    expect(out).toMatchObject({ ok: false });
    if (!out.ok) {
      expect(out.error).toContain('Not a Postman collection');
    }
  });
});
