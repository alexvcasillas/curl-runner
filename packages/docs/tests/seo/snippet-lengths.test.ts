import type { Metadata } from 'next';
import { describe, expect, it } from 'vitest';
import { generateMetadata as alternativeMetadata } from '@/app/(marketing)/alternatives/[tool]/page';
import { metadata as alternativesIndex } from '@/app/(marketing)/alternatives/page';
import { generateMetadata as blogMetadata } from '@/app/(marketing)/blog/[slug]/page';
import { metadata as blogIndex } from '@/app/(marketing)/blog/page';
import { metadata as changelog } from '@/app/(marketing)/changelog/page';
import { metadata as collections } from '@/app/(marketing)/collections/page';
import { metadata as downloads } from '@/app/(marketing)/downloads/page';
import { generateMetadata as featureMetadata } from '@/app/(marketing)/features/[slug]/page';
import { metadata as featuresIndex } from '@/app/(marketing)/features/page';
import { metadata as home } from '@/app/(marketing)/page';
import { metadata as privacy } from '@/app/(marketing)/privacy/page';
import { metadata as terms } from '@/app/(marketing)/terms/page';
import { metadata as curlToYaml } from '@/app/(marketing)/tools/curl-to-yaml/page';
import { metadata as toolsIndex } from '@/app/(marketing)/tools/page';
import { metadata as postmanToYaml } from '@/app/(marketing)/tools/postman-to-yaml/page';
import { metadata as toolsDatabase } from '@/app/(marketing)/tools-database/page';
import { metadata as ciUseCase } from '@/app/(marketing)/use-cases/ci-api-testing/page';
import { metadata as localUseCase } from '@/app/(marketing)/use-cases/local-api-testing/page';
import { generateMetadata as docsMetadata } from '@/app/docs/[[...slug]]/page';
import { ALTERNATIVE_PAGES } from '@/lib/alternative-pages';
import { getPosts } from '@/lib/blog';
import { getAllFeatures } from '@/lib/features-data';
import { source } from '@/lib/source';

// Google cuts titles at about 60 characters and descriptions at about 160.
const MAX_TITLE = 60;
const MAX_DESCRIPTION = 160;
const TEMPLATE = '%s — curl-runner';

/** The <title> a page renders: absolute titles as is, plain ones through the root template. */
function renderedTitle(meta: Metadata): string {
  const { title } = meta;
  if (typeof title === 'string') {
    return TEMPLATE.replace('%s', title);
  }
  if (title && 'absolute' in title && title.absolute) {
    return title.absolute;
  }
  throw new Error(`no title in ${JSON.stringify(meta)}`);
}

async function allPages(): Promise<[string, Metadata][]> {
  const pages: [string, Metadata][] = [
    ['/', home],
    ['/features', featuresIndex],
    ['/alternatives', alternativesIndex],
    ['/tools', toolsIndex],
    ['/tools/curl-to-yaml', curlToYaml],
    ['/tools/postman-to-yaml', postmanToYaml],
    ['/use-cases/local-api-testing', localUseCase],
    ['/use-cases/ci-api-testing', ciUseCase],
    ['/collections', collections],
    ['/downloads', downloads],
    ['/tools-database', toolsDatabase],
    ['/changelog', changelog],
    ['/blog', blogIndex],
    ['/privacy', privacy],
    ['/terms', terms],
  ];
  for (const f of getAllFeatures()) {
    pages.push([
      `/features/${f.slug}`,
      await featureMetadata({ params: Promise.resolve({ slug: f.slug }) }),
    ]);
  }
  for (const a of ALTERNATIVE_PAGES) {
    pages.push([
      `/alternatives/${a.slug}`,
      await alternativeMetadata({ params: Promise.resolve({ tool: a.slug }) }),
    ]);
  }
  for (const d of source.getPages()) {
    pages.push([d.url, await docsMetadata({ params: Promise.resolve({ slug: d.slugs }) })]);
  }
  for (const p of getPosts()) {
    pages.push([
      `/blog/${p.slug}`,
      await blogMetadata({ params: Promise.resolve({ slug: p.slug }) }),
    ]);
  }
  return pages;
}

describe('search snippets', () => {
  it('keeps every page title within 60 characters', async () => {
    const long = (await allPages())
      .map(([path, meta]) => [path, renderedTitle(meta)] as const)
      .filter(([, title]) => title.length > MAX_TITLE)
      .map(([path, title]) => `${path} (${title.length}): ${title}`);
    expect(long).toEqual([]);
  });

  it('keeps every page description between 50 and 160 characters', async () => {
    const bad = (await allPages())
      .map(([path, meta]) => [path, String(meta.description ?? '')] as const)
      .filter(([, d]) => d.length < 50 || d.length > MAX_DESCRIPTION)
      .map(([path, d]) => `${path} (${d.length}): ${d}`);
    expect(bad).toEqual([]);
  });

  it('uses the meta description for search and social, not the longer page lead', async () => {
    const studio = await featureMetadata({ params: Promise.resolve({ slug: 'studio' }) });
    expect(studio.description).toBe(studio.openGraph?.description);
    expect(String(studio.description).length).toBeLessThanOrEqual(MAX_DESCRIPTION);
  });
});
