import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';

const CONTENT_DIR = join(__dirname, '../../content');

function mdxFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) {
      return mdxFiles(path);
    }
    return name.endsWith('.mdx') ? [path] : [];
  });
}

/** Prose lines with `{word}` outside code: MDX reads them as JS and the build fails. */
function bareBraces(source: string): string[] {
  const found: string[] = [];
  let fenced = false;
  for (const line of source.split('\n')) {
    if (line.trimStart().startsWith('```')) {
      fenced = !fenced;
      continue;
    }
    if (fenced) {
      continue;
    }
    const prose = line.replace(/`[^`]*`/g, '');
    if (/(^|[^\\])\{[a-zA-Z_][\w-]*\}/.test(prose) && !/^\s*[<{]|=\{/.test(prose)) {
      found.push(line.trim());
    }
  }
  return found;
}

describe('MDX prose', () => {
  it('flags a bare {placeholder} but not code or JSX', () => {
    expect(bareBraces('Allow {client} to go')).toEqual(['Allow {client} to go']);
    expect(bareBraces('Use `{client}` here')).toEqual([]);
    expect(bareBraces('```\n{client}\n```')).toEqual([]);
    expect(bareBraces('<Card title={title} />')).toEqual([]);
  });

  it('has no bare {placeholder} in any page', () => {
    const offenders = mdxFiles(CONTENT_DIR).flatMap((file) =>
      bareBraces(readFileSync(file, 'utf8')).map(
        (line) => `${relative(CONTENT_DIR, file)}: ${line}`,
      ),
    );
    expect(offenders).toEqual([]);
  });
});
