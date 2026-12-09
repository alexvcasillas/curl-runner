import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { tokenizeLine } from '@/lib/converters/highlight';
import { crc32, zip } from '@/lib/converters/zip';

describe('zip', () => {
  it('computes the standard CRC-32', () => {
    expect(crc32(new TextEncoder().encode('123456789'))).toBe(0xcbf43926);
  });

  it('writes an archive unzip can list and extract, with UTF-8 paths', () => {
    const dir = mkdtempSync(join(tmpdir(), 'zip-'));
    try {
      const file = join(dir, 'out.zip');
      writeFileSync(
        file,
        zip([
          { path: 'pet-store/pets/list-pets.yaml', content: 'request:\n  url: /pets\n' },
          { path: 'pet-store/.env', content: '# Imported\nBASE=x\n' },
          { path: 'pet-store/café.yaml', content: 'ü' },
        ]),
      );
      const test = spawnSync('unzip', ['-t', file], { encoding: 'utf8' });
      expect(test.stdout).toContain('No errors detected');
      const env = spawnSync('unzip', ['-p', file, 'pet-store/.env'], { encoding: 'utf8' });
      expect(env.stdout).toBe('# Imported\nBASE=x\n');
      const list = spawnSync('unzip', ['-Z1', file], { encoding: 'utf8' });
      expect(list.stdout.trim().split('\n')).toHaveLength(3);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it('writes a valid empty archive', () => {
    expect(zip([]).length).toBe(22);
  });
});

describe('tokenizeLine', () => {
  const kinds = (line: string) => tokenizeLine(line).map((t) => [t.kind, t.text]);

  it('round-trips every line', () => {
    for (const line of [
      'request:',
      '  - name: "a # b"',
      "  url: 'it''s'",
      '  body: {"a": 1} # trailing',
      '# full comment',
      'plain#hash',
    ]) {
      expect(
        tokenizeLine(line)
          .map((t) => t.text)
          .join(''),
      ).toBe(line);
    }
  });

  it('marks keys, strings and comments', () => {
    expect(kinds('  method: POST')).toEqual([
      ['plain', '  '],
      ['key', 'method'],
      ['plain', ':'],
      ['plain', ' POST'],
    ]);
    expect(kinds('  - name: "a # b" # note')).toEqual([
      ['plain', '  - '],
      ['key', 'name'],
      ['plain', ':'],
      ['plain', ' '],
      ['string', '"a # b"'],
      ['plain', ' '],
      ['comment', '# note'],
    ]);
    expect(kinds('url: https://x.dev/a#frag')).toEqual([
      ['key', 'url'],
      ['plain', ':'],
      ['plain', ' https://x.dev/a#frag'],
    ]);
    expect(kinds('# all comment')).toEqual([['comment', '# all comment']]);
  });
});
