import type { ReactElement } from 'react';
import { prerenderToNodeStream } from 'react-dom/static.node';
import { describe, expect, it } from 'vitest';
import CurlToYamlPage, { metadata as curlMeta } from '@/app/(marketing)/tools/curl-to-yaml/page';
import ToolsPage, { metadata as toolsMeta } from '@/app/(marketing)/tools/page';
import PostmanToYamlPage, {
  metadata as postmanMeta,
} from '@/app/(marketing)/tools/postman-to-yaml/page';
import { TOOLS } from '@/lib/tools';

async function html(page: ReactElement) {
  const { prelude } = await prerenderToNodeStream(page);
  const chunks: Buffer[] = [];
  for await (const c of prelude) {
    chunks.push(Buffer.from(c));
  }
  return Buffer.concat(chunks).toString('utf8');
}

describe('/tools pages', () => {
  it('have distinct titles, descriptions and canonical URLs', () => {
    const metas = [toolsMeta, curlMeta, postmanMeta];
    expect(new Set(metas.map((m) => JSON.stringify(m.title))).size).toBe(3);
    expect(new Set(metas.map((m) => m.description)).size).toBe(3);
    expect(metas.map((m) => m.alternates?.canonical)).toEqual([
      'https://www.curl-runner.com/tools',
      'https://www.curl-runner.com/tools/curl-to-yaml',
      'https://www.curl-runner.com/tools/postman-to-yaml',
    ]);
  });

  it('index links every tool', async () => {
    const page = await html(<ToolsPage />);
    for (const t of TOOLS) {
      expect(page).toContain(`href="${t.href}"`);
    }
  });

  it.each([
    ['curl', CurlToYamlPage, 'convert curl', '/docs/features/convert'],
    ['postman', PostmanToYamlPage, 'convert postman', '/docs/features/postman-import'],
  ])(
    '%s page has one h1, the privacy note, run steps and docs link',
    async (_, Page, cmd, docs) => {
      const page = await html(<Page />);
      expect(page.match(/<h1/g)).toHaveLength(1);
      expect(page).toContain('never uploaded, logged or stored');
      expect(page).toContain(cmd);
      expect(page).toContain(`href="${docs}"`);
      expect(page).toContain('href="/docs/quick-start"');
    },
  );

  it('copy has no em dashes or curly quotes', async () => {
    for (const Page of [ToolsPage, CurlToYamlPage, PostmanToYamlPage]) {
      expect(await html(<Page />)).not.toMatch(/[—’“”]/);
    }
  });
});
