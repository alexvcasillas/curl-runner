import { expect, test } from '@playwright/test';

const PAGES = [
  { path: '/docs/features/retry-mechanism', h1: 'Retry failed requests' },
  { path: '/docs/installation', h1: 'Install curl-runner' },
  { path: '/features/retry-mechanism', h1: 'Flaky networks shouldn’t fail your suite.' },
  { path: '/downloads', h1: 'One binary. Every platform.' },
];

for (const { path, h1 } of PAGES) {
  test(`${path} opens with its h1`, async ({ page }) => {
    const response = await page.goto(path);
    expect(response?.status()).toBe(200);
    await expect(page.locator('h1').first()).toHaveText(h1);
  });
}

const LINKS = [
  { from: '/docs/features/retry-mechanism', to: ['/docs/installation', '/docs/quick-start'] },
  { from: '/docs/installation', to: ['/docs/quick-start', '/docs/features/retry-mechanism'] },
  {
    from: '/features/retry-mechanism',
    to: ['/docs/installation', '/docs/quick-start', '/docs/features/retry-mechanism'],
  },
  { from: '/downloads', to: ['/docs/installation'] },
];

for (const { from, to } of LINKS) {
  test(`${from} links resolve`, async ({ page, request }) => {
    await page.goto(from);
    for (const href of to) {
      await expect(
        page.locator(`main a[href="${href}"], article a[href="${href}"]`).first(),
      ).toBeVisible();
      const res = await request.get(href);
      expect(res.status(), href).toBe(200);
    }
  });
}
