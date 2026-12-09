import { prerenderToNodeStream } from 'react-dom/static.node';
import { describe, expect, it } from 'vitest';
import AlternativePageRoute, {
  dynamicParams,
  generateMetadata,
  generateStaticParams,
} from '@/app/(marketing)/alternatives/[tool]/page';
import AlternativesPage from '@/app/(marketing)/alternatives/page';
import {
  ALTERNATIVE_PAGES,
  ALTERNATIVE_PAGES_CHECKED,
  getAlternativePage,
  PARALLEL_YAML,
  SUITE_YAML,
  WORKFLOW_YAML,
} from '@/lib/alternative-pages';

async function render(node: React.ReactNode): Promise<string> {
  const { prelude } = await prerenderToNodeStream(node);
  const chunks: Buffer[] = [];
  for await (const c of prelude) {
    chunks.push(Buffer.from(c));
  }
  return Buffer.concat(chunks).toString('utf8');
}

const SLUGS = ['postman', 'insomnia', 'bruno', 'curl'];

describe('alternative pages data', () => {
  it('covers postman, insomnia, bruno and curl', () => {
    expect(ALTERNATIVE_PAGES.map((p) => p.slug)).toEqual(SLUGS);
    expect(generateStaticParams()).toEqual(SLUGS.map((tool) => ({ tool })));
    expect(dynamicParams).toBe(false);
  });
  it('has an ISO checked date', () => {
    expect(ALTERNATIVE_PAGES_CHECKED).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  });
  it('has no em dashes, placeholders or empty cells', () => {
    const all = JSON.stringify(ALTERNATIVE_PAGES);
    expect(all).not.toContain('—');
    expect(all).not.toContain('[VERIFY]');
    for (const p of ALTERNATIVE_PAGES) {
      for (const r of p.rows) {
        expect(r.curlRunner.trim()).not.toBe('');
        expect(r.tool.trim()).not.toBe('');
      }
    }
  });
  it('has unique titles and descriptions', () => {
    expect(new Set(ALTERNATIVE_PAGES.map((p) => p.metaTitle)).size).toBe(SLUGS.length);
    expect(new Set(ALTERNATIVE_PAGES.map((p) => p.description)).size).toBe(SLUGS.length);
  });
  it('cites https sources for every page', () => {
    for (const p of ALTERNATIVE_PAGES) {
      expect(p.sources.length).toBeGreaterThan(1);
      for (const s of p.sources) {
        expect(s.url).toMatch(/^https:\/\//);
      }
    }
  });
  it('keeps the examples on the documented schema', () => {
    expect(SUITE_YAML).toContain('store:');
    expect(SUITE_YAML).toContain('Bearer ${' + 'store.token}');
    expect(SUITE_YAML).toContain('responseTime: "< 800"');
    expect(PARALLEL_YAML).toContain('execution: parallel');
    expect(WORKFLOW_YAML).toContain('curl-runner validate --strict');
    expect(WORKFLOW_YAML).toContain('npm install -g @curl-runner/cli');
    for (const y of [SUITE_YAML, PARALLEL_YAML, WORKFLOW_YAML]) {
      expect(y).not.toContain('\t');
      expect(y.endsWith('\n')).toBe(true);
    }
  });
  it('states pricing for the paid tools and the check source', () => {
    const price = (slug: string) =>
      getAlternativePage(slug)?.rows.find((r) => r.label === 'Price')?.tool;
    expect(price('postman')).toContain('$19');
    expect(price('insomnia')).toContain('$12');
    expect(price('bruno')).toContain('$6');
    expect(price('curl')).toBeUndefined();
  });
  it('explains the Postman import and its limits', () => {
    const p = getAlternativePage('postman');
    expect(p?.importSection.sample?.code).toContain('curl-runner convert postman');
    expect(JSON.stringify(p?.importSection)).toContain('Cmd+I');
    expect(JSON.stringify(p?.importSection)).toContain('scripts');
  });
});

describe('alternative page metadata', () => {
  it.each(SLUGS)('/alternatives/%s has its own title, canonical and Open Graph', async (slug) => {
    const meta = await generateMetadata({ params: Promise.resolve({ tool: slug }) });
    const title = (meta.title as { absolute: string }).absolute;
    expect(title).toContain(getAlternativePage(slug)?.tool);
    expect(meta.openGraph?.url).toBe(`https://www.curl-runner.com/alternatives/${slug}`);
    expect(meta.alternates?.canonical).toBe(`https://www.curl-runner.com/alternatives/${slug}`);
    expect(meta.description).toBe(getAlternativePage(slug)?.description);
  });
  it('returns no metadata for an unknown tool', async () => {
    expect(await generateMetadata({ params: Promise.resolve({ tool: 'nope' }) })).toEqual({});
  });
});

describe('alternative page rendering', () => {
  it.each(SLUGS)(
    '/alternatives/%s renders one h1, the table, links and no em dash',
    async (slug) => {
      const page = getAlternativePage(slug);
      const html = await render(
        await AlternativePageRoute({ params: Promise.resolve({ tool: slug }) }),
      );
      expect(html.match(/<h1[ >]/g)).toHaveLength(1);
      expect(html).toContain(page?.h1);
      expect(html).toContain('scope="col"');
      expect(html).toContain('scope="row"');
      expect(html).toContain(ALTERNATIVE_PAGES_CHECKED);
      expect(html).toContain('href="/downloads"');
      expect(html).toContain('href="/docs/quick-start"');
      expect(html).toContain('href="/alternatives"');
      expect(html).toContain('https://github.com/alexvcasillas/curl-runner/issues/new');
      for (const s of page?.sources ?? []) {
        expect(html).toContain(`href="${s.url}"`);
      }
      expect(html).not.toContain('—');
      expect(html).not.toContain('[VERIFY]');
    },
  );
});

describe('alternatives index links', () => {
  it('links every comparison page from the index', async () => {
    const html = await render(<AlternativesPage />);
    for (const slug of SLUGS) {
      expect(html).toContain(`href="/alternatives/${slug}"`);
    }
    expect(html).toMatch(/Full comparison with (<!-- -->)?Postman/);
    expect(html).toMatch(/Full comparison with (<!-- -->)?curl/);
    expect(html).not.toMatch(/Full comparison with (<!-- -->)?HTTPie/);
  });
});
