import { expect, test } from '@playwright/test';

const PAGES = [
  '/',
  '/features/retry-mechanism',
  '/alternatives',
  '/use-cases/local-api-testing',
  '/use-cases/ci-api-testing',
  '/alternatives/postman',
  '/alternatives/insomnia',
  '/alternatives/bruno',
  '/alternatives/curl',
  '/downloads',
  '/tools/curl-to-yaml',
  '/tools/postman-to-yaml',
  '/tools-database',
  '/changelog',
  '/blog',
  '/blog/testing-in-the-agent-era',
  '/docs/quick-start',
];

test.use({ viewport: { width: 390, height: 844 } });

for (const path of PAGES) {
  test(`${path} has no horizontal scroll at 390px`, async ({ page }) => {
    await page.goto(path);
    const { scrollWidth, innerWidth } = await page.evaluate(() => ({
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
    }));
    expect(scrollWidth).toBeLessThanOrEqual(innerWidth);
  });
}

for (const path of ['/', '/docs/quick-start']) {
  test(`${path} marketing header stays compact at 390px`, async ({ page }) => {
    await page.goto(path);
    const height = await page.evaluate(
      () => document.querySelector('header')?.getBoundingClientRect().height ?? 0,
    );
    expect(height).toBeLessThanOrEqual(130);
  });
}
