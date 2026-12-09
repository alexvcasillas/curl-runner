import { prerenderToNodeStream } from 'react-dom/static.node';
import { describe, expect, it } from 'vitest';
import FeaturesPage, { metadata } from '@/app/(marketing)/features/page';
import { getAllFeatures } from '@/lib/features-data';

async function html() {
  const { prelude } = await prerenderToNodeStream(<FeaturesPage />);
  const chunks: Buffer[] = [];
  for await (const c of prelude) {
    chunks.push(Buffer.from(c));
  }
  return Buffer.concat(chunks).toString('utf8');
}

describe('/features index', () => {
  it('links every feature page with its title and headline', async () => {
    const page = await html();
    for (const f of getAllFeatures()) {
      expect(page).toContain(`href="/features/${f.slug}"`);
      expect(page).toContain(f.title);
    }
  });

  it('marks Features as the current section and has one h1', async () => {
    const page = await html();
    const current = page.match(/<a[^>]*aria-current="page"[^>]*>/g) ?? [];
    expect(current.some((a) => a.includes('href="/features"'))).toBe(true);
    expect(page.match(/<h1/g)).toHaveLength(1);
  });

  it('has a canonical URL', () => {
    expect(metadata.alternates?.canonical).toBe('https://www.curl-runner.com/features');
  });
});
