// Files (relative to this package) each public page's content comes from. They date the
// sitemap's lastmod, which in turn picks the URLs pinged to IndexNow.

/** The CLI changelog: a new release changes the pages that show release data. */
const CLI_CHANGELOG = '../cli/CHANGELOG.md';

/** Marketing routes and their sources. */
export const MARKETING_PAGES: { path: string; sources: string[] }[] = [
  { path: '', sources: ['app/(marketing)/page.tsx', 'lib/home-features.ts'] },
  { path: '/features', sources: ['app/(marketing)/features/page.tsx', 'lib/features-data.ts'] },
  {
    path: '/alternatives',
    sources: ['app/(marketing)/alternatives/page.tsx', 'lib/alternatives.ts'],
  },
  { path: '/tools', sources: ['app/(marketing)/tools/page.tsx'] },
  {
    path: '/tools/curl-to-yaml',
    sources: ['app/(marketing)/tools/curl-to-yaml/page.tsx', 'components/tools/CurlToYamlTool.tsx'],
  },
  {
    path: '/tools/postman-to-yaml',
    sources: [
      'app/(marketing)/tools/postman-to-yaml/page.tsx',
      'components/tools/PostmanToYamlTool.tsx',
    ],
  },
  {
    path: '/use-cases/local-api-testing',
    sources: ['app/(marketing)/use-cases/local-api-testing/page.tsx', 'lib/use-cases.ts'],
  },
  {
    path: '/use-cases/ci-api-testing',
    sources: ['app/(marketing)/use-cases/ci-api-testing/page.tsx', 'lib/use-cases.ts'],
  },
  ...['postman', 'insomnia', 'bruno', 'curl'].map((slug) => ({
    path: `/alternatives/${slug}`,
    sources: [
      'app/(marketing)/alternatives/[tool]/page.tsx',
      'lib/alternative-pages.ts',
      'lib/alternatives.ts',
    ],
  })),
  { path: '/collections', sources: ['app/(marketing)/collections/page.tsx', 'lib/gallery.ts'] },
  { path: '/downloads', sources: ['app/(marketing)/downloads/page.tsx', CLI_CHANGELOG] },
  { path: '/tools-database', sources: ['app/(marketing)/tools-database/page.tsx', CLI_CHANGELOG] },
  { path: '/changelog', sources: ['app/(marketing)/changelog/page.tsx', CLI_CHANGELOG] },
  // The sitemap adds every post's MDX file: a new post changes the index.
  { path: '/blog', sources: ['app/(marketing)/blog/page.tsx'] },
  { path: '/privacy', sources: ['app/(marketing)/privacy/page.tsx', 'lib/legal.ts'] },
  { path: '/terms', sources: ['app/(marketing)/terms/page.tsx', 'lib/legal.ts'] },
];

export const FEATURE_SOURCES = ['app/(marketing)/features/[slug]/page.tsx', 'lib/features-data.ts'];

export const DOCS_CONTENT_DIR = 'content/docs';

export const BLOG_POST_SOURCES = ['app/(marketing)/blog/[slug]/page.tsx'];
