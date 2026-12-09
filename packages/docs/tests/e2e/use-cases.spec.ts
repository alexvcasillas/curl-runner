import { expect, test } from '@playwright/test';

const PAGES = [
  { path: '/use-cases/local-api-testing', other: '/use-cases/ci-api-testing' },
  { path: '/use-cases/ci-api-testing', other: '/use-cases/local-api-testing' },
];

for (const { path, other } of PAGES) {
  test(`${path} loads with one h1`, async ({ page }) => {
    const response = await page.goto(path);
    expect(response?.status()).toBe(200);
    await expect(page.locator('h1')).toHaveCount(1);
    await expect(page.locator('h1')).toBeVisible();
    await expect(page.locator('link[rel="canonical"]')).toHaveAttribute(
      'href',
      `https://www.curl-runner.com${path}`,
    );
  });

  test(`${path} internal links work`, async ({ page, request }) => {
    await page.goto(path);
    const hrefs = await page
      .locator('main a[href^="/"]')
      .evaluateAll((els) => els.map((el) => el.getAttribute('href') as string));
    expect(hrefs).toContain(other);
    for (const href of new Set(hrefs)) {
      const response = await request.get(href);
      expect(response.status(), href).toBe(200);
    }
  });
}
