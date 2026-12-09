import { createMDX } from 'fumadocs-mdx/next';
import type { NextConfig } from 'next';

/** Sitemap paths crawlers request that this site doesn't serve. */
export const SITEMAP_GUESSES = [
  '/sitemap.html',
  '/sitemap.txt',
  '/sitemap_index.xml',
  '/sitemap-index.xml',
  '/news-sitemap.xml',
  '/news_sitemap.xml',
];

const nextConfig: NextConfig = {
  // /changelog and /rss.xml read the CLI changelog from disk; ship it with their functions
  // so hourly regenerations can read it too.
  outputFileTracingIncludes: {
    '/changelog': ['../cli/CHANGELOG.md'],
    '/rss.xml': ['../cli/CHANGELOG.md'],
  },
  images: {
    // 90 for app screenshots (components/site/Screenshot.tsx), which are mostly text.
    qualities: [75, 90],
    remotePatterns: [
      {
        protocol: 'https',
        hostname: 'github.com',
        port: '',
        pathname: '/**',
      },
    ],
  },
  async redirects() {
    return [
      // Crawlers guess other sitemap names. None exist, so send them to the real sitemap
      // instead of the 404 page, which would also count each probe as a page view.
      ...SITEMAP_GUESSES.map((source) => ({
        source,
        destination: '/sitemap.xml',
        permanent: true,
      })),
      // A link elsewhere truncated to /inst (from install.sh); it means the install page.
      { source: '/inst', destination: '/downloads', permanent: true },
    ];
  },
  // Every docs page as Markdown: /docs.md and /docs/<page>.md, rendered by app/llms.mdx.
  // /docs/index.md is the same page as /docs.md.
  async rewrites() {
    return [
      { source: '/docs.md', destination: '/llms.mdx' },
      { source: '/docs/index.md', destination: '/llms.mdx' },
      { source: '/docs/:path*.md', destination: '/llms.mdx/:path*' },
      // Blog posts the same way: /blog/<slug>.md, rendered by app/llms.blog.
      { source: '/blog/:slug.md', destination: '/llms.blog/:slug' },
    ];
  },
};

const withMDX = createMDX();

export default withMDX(nextConfig);
