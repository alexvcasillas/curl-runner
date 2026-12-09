import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { ReactElement } from 'react';
import { prerenderToNodeStream } from 'react-dom/static.node';
import { afterAll, describe, expect, it } from 'vitest';
import CiApiTestingPage, {
  metadata as ciMetadata,
} from '@/app/(marketing)/use-cases/ci-api-testing/page';
import LocalApiTestingPage, {
  metadata as localMetadata,
} from '@/app/(marketing)/use-cases/local-api-testing/page';
import { MARKETING_PAGES } from '@/lib/page-sources';
import {
  CI_EXIT_ROWS,
  CI_OTHER_EXITS,
  CI_PATH,
  CI_WORKFLOW,
  LOCAL_PATH,
  PINNED_CLI_VERSION,
  USE_CASE_EXAMPLES,
} from '@/lib/use-cases';

async function render(page: ReactElement): Promise<string> {
  const { prelude } = await prerenderToNodeStream(page);
  const chunks: Buffer[] = [];
  for await (const c of prelude) {
    chunks.push(Buffer.from(c));
  }
  return Buffer.concat(chunks).toString('utf8');
}

function hrefs(html: string): string[] {
  return [...html.matchAll(/href="([^"]+)"/g)].map((m) => m[1] as string);
}

const PAGES = [
  { name: 'local', path: LOCAL_PATH, Page: LocalApiTestingPage, meta: localMetadata },
  { name: 'ci', path: CI_PATH, Page: CiApiTestingPage, meta: ciMetadata },
];

describe.each(PAGES)('$name use-case page', ({ path, Page, meta }) => {
  it('has distinct metadata with a canonical URL', () => {
    expect(meta.alternates?.canonical).toBe(`https://www.curl-runner.com${path}`);
    expect(meta.description?.length).toBeGreaterThan(80);
    expect(meta.description?.length).toBeLessThanOrEqual(200);
    expect(JSON.stringify(meta.title)).toContain('curl-runner');
  });

  it('renders one h1 and no em dashes', async () => {
    const html = await render(<Page />);
    expect(html.match(/<h1[ >]/g)).toHaveLength(1);
    expect(html).not.toContain('—');
  });

  it('links to docs, install and the other use-case page', async () => {
    const links = hrefs(await render(<Page />));
    expect(links).toContain('/docs/quick-start');
    expect(links).toContain('/downloads');
    expect(links).toContain('/docs/installation');
    expect(links).toContain(path === LOCAL_PATH ? CI_PATH : LOCAL_PATH);
  });

  it('is in the sitemap sources', () => {
    expect(MARKETING_PAGES.map((p) => p.path)).toContain(path);
  });
});

describe('use-case metadata', () => {
  it('has different titles and descriptions', () => {
    expect(JSON.stringify(localMetadata.title)).not.toBe(JSON.stringify(ciMetadata.title));
    expect(localMetadata.description).not.toBe(ciMetadata.description);
  });
});

describe('ci page content', () => {
  it('shows every exit-code row and the pinned install command', async () => {
    const html = await render(<CiApiTestingPage />);
    for (const row of CI_EXIT_ROWS) {
      expect(html).toContain(row.command);
    }
    expect(html).toContain(`npm i -g @curl-runner/cli@${PINNED_CLI_VERSION}`);
    expect(html).toContain('/docs/features/ci-integration');
  });

  it('uses real flags in the workflow', () => {
    for (const flag of [
      '--continue-on-error',
      '--strict-exit',
      '--output-format json',
      '--output',
    ]) {
      expect(CI_WORKFLOW).toContain(flag);
    }
    expect(CI_WORKFLOW).toContain('validate --strict');
    expect(PINNED_CLI_VERSION).toMatch(/^\d+\.\d+\.\d+$/);
  });

  it('keeps the exit code table to 0 and 1', () => {
    for (const row of CI_EXIT_ROWS) {
      expect(['0', '1']).toContain(row.exit);
    }
    expect(CI_OTHER_EXITS.length).toBeGreaterThan(0);
  });
});

// Needs a built binary: CURL_RUNNER_BIN=$(which curl-runner) pnpm --filter @curl-runner/docs test use-cases
const bin = process.env.CURL_RUNNER_BIN;

describe.skipIf(!bin)('use-case YAML passes `curl-runner validate --strict`', () => {
  const dir = mkdtempSync(join(tmpdir(), 'curl-runner-use-cases-'));
  afterAll(() => rmSync(dir, { recursive: true, force: true }));

  it.each(Object.entries(USE_CASE_EXAMPLES))('%s', (name, source) => {
    const file = join(dir, name);
    writeFileSync(file, source);
    const result = spawnSync(bin as string, ['validate', '--strict', file], {
      encoding: 'utf8',
      env: { ...process.env, NO_COLOR: '1' },
    });
    expect(result.error).toBeUndefined();
    expect(result.status, `${result.stdout}\n${result.stderr}`).toBe(0);
  });
});
