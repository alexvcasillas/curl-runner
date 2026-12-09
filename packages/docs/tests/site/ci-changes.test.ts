import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

const script = resolve(__dirname, '../../../../scripts/ci-changes.sh');
const ALL = '["ubuntu-latest","macos-latest","windows-latest"]';

function run(files: string[], ...args: string[]): Record<string, string> {
  const res = spawnSync('sh', [script, ...args], { input: files.join('\n'), encoding: 'utf8' });
  expect(res.status).toBe(0);
  return Object.fromEntries(
    res.stdout
      .trim()
      .split('\n')
      .map((line) => {
        const eq = line.indexOf('=');
        return [line.slice(0, eq), line.slice(eq + 1)];
      }),
  );
}

describe('scripts/ci-changes.sh', () => {
  it('runs everything with --all', () => {
    expect(run([], '--all')).toEqual({
      rust: 'true',
      docs: 'true',
      js: 'true',
      'rust-os': ALL,
      'stub-os': '[]',
    });
  });

  it('runs Rust on every OS when a crate changes, and skips lint', () => {
    const out = run(['crates/curl-runner/src/main.rs']);
    expect(out).toMatchObject({ rust: 'true', js: 'false', 'rust-os': ALL, 'stub-os': '[]' });
  });

  it.each([
    'Cargo.toml',
    'Cargo.lock',
    'rust-toolchain.toml',
    '.github/workflows/tests.yml',
    'scripts/ci-changes.sh',
    'scripts/build-converters.sh',
    'crates/curl-runner-wasm/src/lib.rs',
  ])('treats %s as a Rust change', (file) => {
    expect(run([file]).rust).toBe('true');
  });

  it('runs only the ubuntu job for docs-only changes and stubs macOS and Windows', () => {
    const out = run(['packages/docs/app/page.tsx', 'packages/docs/content/docs/index.mdx']);
    expect(out).toEqual({
      rust: 'false',
      docs: 'true',
      js: 'true',
      'rust-os': '["ubuntu-latest"]',
      'stub-os': '["macos-latest","windows-latest"]',
    });
  });

  it('stubs every Rust check for cloud-only changes', () => {
    const out = run(['packages/cloud/src/app.tsx']);
    expect(out).toMatchObject({ rust: 'false', docs: 'false', js: 'true', 'rust-os': '[]' });
    expect(out['stub-os']).toBe(ALL);
  });

  it('skips lint and Rust for changeset-only changes', () => {
    expect(run(['.changeset/quiet-dogs.md'])).toMatchObject({
      rust: 'false',
      js: 'false',
      'rust-os': '[]',
    });
  });

  it('runs both for a version PR that bumps Cargo.toml and package.json', () => {
    expect(run(['Cargo.toml', 'packages/cli/package.json'])).toMatchObject({
      rust: 'true',
      js: 'true',
    });
  });

  it('ignores blank lines and a missing trailing newline', () => {
    expect(run(['', 'crates/x/src/lib.rs']).rust).toBe('true');
  });
});
